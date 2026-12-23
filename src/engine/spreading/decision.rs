use super::{fact_text, Arc, MemoryHit, RecallRequest, Result, SessionSummary, SqliteStore};
use crate::embedding::decision::{DecisionClient, Judgment, MAX_CANDIDATES};
use crate::protocol::types::{DecisionReview, DecisionStatus};
use tokio::time::{timeout_at, Duration, Instant};

/// Carry the original deadline and eligible local alternatives until both
/// retrieval paths have finished. Neither path can spend a second request.
pub(crate) struct DecisionPass {
    client: Arc<DecisionClient>,
    deadline: Option<Instant>,
    alternatives: Vec<MemoryHit>,
}

impl DecisionPass {
    pub(crate) fn new(client: Arc<DecisionClient>) -> Self {
        Self {
            client,
            deadline: None,
            alternatives: Vec::new(),
        }
    }

    pub(super) fn allow(&mut self, req: &RecallRequest, deadline: Instant) {
        if self.client.is_configured()
            && req.deep_search
            && !req.local_only
            && req.top_k > 0
            && req.keywords.is_empty()
            && !crate::storage::overview::asks_purpose(&req.query)
        {
            self.deadline = Some(deadline);
        }
    }

    pub(crate) fn available(&self) -> bool {
        self.deadline.is_some_and(|t| {
            t.saturating_duration_since(Instant::now()) >= Duration::from_millis(80)
        })
    }

    pub(super) fn stage(&mut self, alternatives: Vec<MemoryHit>) {
        self.alternatives = alternatives;
    }

    pub(crate) async fn review(
        &mut self,
        store: &SqliteStore,
        req: &RecallRequest,
        hits: &mut Vec<MemoryHit>,
        entries: &mut Vec<SessionSummary>,
        additional: Vec<SessionSummary>,
    ) -> Result<Option<DecisionReview>> {
        if !self.available() {
            return Ok(None);
        }
        let mut excerpts = Vec::new();
        if req.include_session_excerpt {
            for entry in entries.iter().chain(&additional) {
                let text = initial_excerpt(entry);
                if text.is_empty()
                    || excerpts.iter().any(|other: &&SessionSummary| {
                        other.session_id == entry.session_id
                            && overlaps_local_context(&other.rolling_digest, text)
                    })
                {
                    continue;
                }
                excerpts.push(entry);
                if excerpts.len() == 8 {
                    break;
                }
            }
        }
        let pinned = hits
            .iter()
            .take_while(|h| h.triggered_by.iter().any(|t| t == "user_preference"))
            .count();
        let slots = req.top_k.saturating_sub(pinned);
        let mut pool = Vec::new();
        if slots > 0 {
            for hit in hits.iter().skip(pinned).chain(&self.alternatives) {
                if slots == 1 && hits.len() > pinned && hit.memory_id != hits[pinned].memory_id {
                    break;
                }
                if hit.scope == "project"
                    && !fact_text(&hit.compact_line).trim().is_empty()
                    && !pool
                        .iter()
                        .any(|h: &MemoryHit| h.memory_id == hit.memory_id)
                {
                    pool.push(hit.clone());
                    if pool.len() + excerpts.len() == MAX_CANDIDATES {
                        break;
                    }
                }
            }
            store.exclude_changed_targets(&mut pool)?;
        }
        let texts = pool
            .iter()
            .map(|h| fact_text(&h.compact_line))
            .chain(excerpts.iter().map(|entry| initial_excerpt(entry)))
            .collect::<Vec<_>>();
        if texts.is_empty() || !self.available() {
            return Ok(None);
        }
        let Some(deadline) = self.deadline.take() else {
            return Ok(None);
        };
        let start = Instant::now();
        let result = timeout_at(deadline, self.client.judge(&req.query, &texts)).await;
        let mut report = DecisionReview {
            status: DecisionStatus::Insufficient,
            candidates: texts.len(),
            elapsed_ms: start.elapsed().as_millis() as u64,
            session_id: None,
        };
        let judgment = match result {
            Ok(Ok(j)) => j,
            _ => {
                tracing::warn!("decision unavailable; preserving recall order");
                report.status = DecisionStatus::Unavailable;
                return Ok(Some(report));
            }
        };
        let (index, status) = match judgment {
            Judgment::Supported(i) if i < pool.len() => (i, DecisionStatus::Memory),
            Judgment::Supported(i) => (i, DecisionStatus::Excerpt),
            Judgment::Conflict(i) => (i, DecisionStatus::Conflict),
            Judgment::Context(i) => (i, DecisionStatus::Context),
            Judgment::Insufficient => return Ok(Some(report)),
        };
        report.status = status;
        if index < pool.len() {
            let mut eligible = hits.split_off(pinned);
            let source = apply(&mut eligible, &pool, judgment);
            hits.extend(eligible.into_iter().take(slots));
            report.session_id = source.filter(|s| entries.iter().any(|e| e.session_id == *s));
        } else {
            let selected = excerpts[index - pool.len()].clone();
            if matches!(judgment, Judgment::Supported(_)) {
                entries.retain(|s| s.session_id != selected.session_id);
                entries.insert(0, selected);
                entries.truncate(4);
                report.session_id = Some(entries[0].session_id.clone());
            } else if entries.iter().any(|e| {
                e.session_id == selected.session_id
                    && initial_excerpt(e) == initial_excerpt(&selected)
            }) {
                report.session_id = Some(selected.session_id);
            }
        }
        Ok(Some(report))
    }
}

// An FTS probe may also match the local context of a stronger hit.
// Reserve verified_context's preceding turn and two following turns even
// before the Observatory expands them, plus any replies already attached by MCP.
fn overlaps_local_context(digest: &str, candidate: &str) -> bool {
    fn turn(line: &str) -> Option<usize> {
        line.strip_prefix("[turn ")?
            .split_once("] ")?
            .0
            .parse()
            .ok()
    }
    let Some(index) = turn(candidate) else {
        return turn(digest).is_none();
    };
    let mut turns = digest.lines().filter_map(turn);
    let Some(anchor) = turns.next() else {
        return false;
    };
    (anchor.saturating_sub(1)..=anchor.saturating_add(2)).contains(&index)
        || turns.any(|i| i == index)
}

// Locally attached replies are for the caller, never a new cloud input.
fn initial_excerpt(entry: &SessionSummary) -> &str {
    entry
        .rolling_digest
        .split("\n[turn ")
        .next()
        .unwrap_or_default()
        .trim()
}

// Preserve the local leader. Non-supporting judgments may annotate an
// existing result but never promote an unverified alternative.
fn apply(hits: &mut Vec<MemoryHit>, pool: &[MemoryHit], judgment: Judgment) -> Option<String> {
    let (index, reason) = match judgment {
        Judgment::Supported(i) => (i, "decision:supported"),
        Judgment::Context(i) => (i, "decision:context"),
        Judgment::Conflict(i) => (i, "decision:conflict"),
        Judgment::Insufficient => return None,
    };
    let candidate = pool.get(index)?;
    let position = hits
        .iter()
        .position(|hit| hit.memory_id == candidate.memory_id);
    if !matches!(judgment, Judgment::Supported(_)) {
        if let Some(pos) = position {
            hits[pos].triggered_by.push(reason.into());
        }
        return candidate.source_session_id.clone();
    }
    let mut hit = position
        .map(|i| hits.remove(i))
        .unwrap_or_else(|| candidate.clone());
    hit.triggered_by.push(reason.into());
    let at = usize::from(!hits.is_empty() && position != Some(0));
    hits.insert(at, hit);
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embedding::test_support::{MockResponse, MockServer};

    #[tokio::test]
    async fn decision_is_opt_in_and_budget_is_shared_with_excerpts() {
        let server = MockServer::start(vec![MockResponse::json(
            200,
            r#"{"answers":{"pick":{"choice":"e0"},"evidence":{"choice":"context"}}}"#,
        )])
        .await;
        let client = Arc::new(DecisionClient::new(crate::config::DecisionConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some("test-only".into()),
            ..Default::default()
        }));
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut req: RecallRequest =
            serde_json::from_value(serde_json::json!({"query":"普通用户停用令牌后调用记录还在吗"}))
                .unwrap();
        let mut pass = DecisionPass::new(client.clone());
        pass.allow(&req, deadline);
        assert!(!pass.available());
        req.deep_search = true;
        req.local_only = true;
        pass.allow(&req, deadline);
        assert!(!pass.available());
        req.local_only = false;
        pass.allow(&req, Instant::now());
        assert!(!pass.available());
        pass.allow(&req, deadline);
        let mut entries = vec![SessionSummary {
            session_id: "private-id".into(),
            agent_product: "test".into(),
            workspace_path: Some("private-path".into()),
            mission: "private-mission".into(),
            rolling_digest: "[turn 1] 停用后不允许新请求".into(),
            status: "idle".into(),
            last_active_at: 0,
        }];
        req.include_session_excerpt = true;
        let store = SqliteStore::open(std::path::Path::new(":memory:")).unwrap();
        let review = pass
            .review(&store, &req, &mut Vec::new(), &mut entries, Vec::new())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(review.status, DecisionStatus::Context);
        assert_eq!(review.session_id.as_deref(), Some("private-id"));
        assert!(pass
            .review(&store, &req, &mut Vec::new(), &mut entries, Vec::new())
            .await
            .unwrap()
            .is_none());
        assert_eq!(server.requests().len(), 1);
        assert!(!server.requests()[0].body.contains("private-"));
        server.finish().await;
    }

    fn sample(id: &str) -> MemoryHit {
        MemoryHit {
            memory_id: id.into(),
            scope: "project".into(),
            compact_code: String::new(),
            compact_line: id.into(),
            source_session_id: Some(format!("source-{id}")),
            source_agent: "test".into(),
            workspace_path: None,
            triggered_by: vec![],
            score: 0.5,
        }
    }

    #[tokio::test]
    async fn only_eligible_project_evidence_reaches_the_service() {
        let server = MockServer::start(vec![MockResponse::json(
            200,
            r#"{"answers":{"pick":{"choice":"e2"},"evidence":{"choice":"supported"}}}"#,
        )])
        .await;
        let client = Arc::new(DecisionClient::new(crate::config::DecisionConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some("test-only".into()),
            ..Default::default()
        }));
        let store = SqliteStore::open(std::path::Path::new(":memory:")).unwrap();
        let mut pass = DecisionPass::new(client);
        let req: RecallRequest = serde_json::from_value(serde_json::json!({"query":"What happens to old requests after a token is disabled?","deep_search":true})).unwrap();
        pass.allow(&req, Instant::now() + Duration::from_secs(2));
        let mut hits = vec![sample("leader"), sample("second")];
        let mut private = sample("private");
        private.scope = "session".into();
        let extra = vec![private, sample("leader"), sample("other")];
        pass.stage(extra);
        pass.review(&store, &req, &mut hits, &mut Vec::new(), Vec::new())
            .await
            .unwrap();
        assert_eq!(hits[0].memory_id, "leader");
        assert_eq!(hits[1].memory_id, "other");
        let body = &server.requests()[0].body;
        assert!(!body.contains("private") && !body.contains("source-leader"));
        assert!(!pass.available());
        server.finish().await;
    }

    #[test]
    fn local_context_is_reserved_before_and_after_expansion() {
        for source in [
            "[turn 12] question",
            "[turn 12] question
[turn 18] final answer",
        ] {
            for i in 11..=14 {
                assert!(overlaps_local_context(source, &format!("[turn {i}] match")));
            }
            assert!(!overlaps_local_context(
                source,
                "[turn 2] independent result"
            ));
        }
        assert!(overlaps_local_context(
            "[turn 12] question
[turn 18] final answer",
            "[turn 18] other window"
        ));
    }

    #[tokio::test]
    async fn one_review_compares_rules_and_original_turns_without_sending_followups() {
        let server = MockServer::start(vec![MockResponse::json(
            200,
            r#"{"answers":{"pick":{"choice":"e2"},"evidence":{"choice":"supported"}}}"#,
        )])
        .await;
        let mut pass = DecisionPass::new(Arc::new(DecisionClient::new(
            crate::config::DecisionConfig {
                enabled: true,
                base_url: server.base_url.clone(),
                api_key: Some("test-only".into()),
                ..Default::default()
            },
        )));
        let req: RecallRequest = serde_json::from_value(serde_json::json!({
            "query":"Do deactivated accounts keep their logs?", "deep_search":true,"include_session_excerpt":true, "top_k":1
        })).unwrap();
        let store = SqliteStore::open(std::path::Path::new(":memory:")).unwrap();
        pass.allow(&req, Instant::now() + Duration::from_secs(2));
        let mut hits = vec![sample("related policy")];
        let session = |id: &str, text: &str| SessionSummary {
            session_id: id.into(),
            agent_product: "private-client".into(),
            workspace_path: Some("private-path".into()),
            mission: "private-task".into(),
            rolling_digest: text.into(),
            status: "idle".into(),
            last_active_at: 0,
        };
        let mut entries = vec![session(
            "lead",
            "[turn 9] Related lead\n[turn 10] private local answer",
        )];
        let other = vec![
            session("lead", "[turn 9] Different excerpt of same turn"),
            session("lead", "[turn 10] private local answer"),
            session("answer", "[turn 5] Logs remain available."),
        ];
        let review = pass
            .review(&store, &req, &mut hits, &mut entries, other)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(review.status, DecisionStatus::Excerpt);
        assert_eq!(review.candidates, 3);
        assert_eq!(hits[0].memory_id, "related policy");
        assert_eq!(entries[0].session_id, "answer");
        assert!(entries[1].rolling_digest.contains("private local answer"));
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].body.contains("Logs remain available"));
        assert!(!requests[0].body.contains("private"));
        server.finish().await;
    }

    #[test]
    fn keep_leader_promote_once_and_never_replace_on_uncertainty() {
        let pool = vec![sample("a"), sample("b"), sample("c")];
        let mut hits = pool[..2].to_vec();
        apply(&mut hits, &pool, Judgment::Supported(2));
        apply(&mut hits, &pool, Judgment::Supported(0));
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].memory_id, "a");
        assert_eq!(hits[1].memory_id, "c");
        assert_eq!(
            apply(&mut hits, &pool, Judgment::Conflict(2)).as_deref(),
            Some("source-c")
        );
        assert_eq!(
            hits[1].triggered_by,
            ["decision:supported", "decision:conflict"]
        );
        let before = serde_json::to_value(&hits).unwrap();
        apply(&mut hits, &pool, Judgment::Insufficient);
        apply(&mut hits, &pool, Judgment::Context(99));
        assert_eq!(serde_json::to_value(&hits).unwrap(), before);
    }
}
