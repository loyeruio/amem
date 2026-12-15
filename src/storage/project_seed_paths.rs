//! Bounded corroboration between current hits. Never infer an edge from
//! co-retrieval itself or expand an already retrieved memory a second time.
use super::{
    excerpt, fact, handoff, review_hints, semantics, ProjectScope, SqliteStore, MAX_EXCERPT,
};
use crate::quality::{omit_context, redact};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;

#[path = "project_join.rs"]
pub(super) mod join;
#[path = "project_middle.rs"]
mod middle;

struct Hit {
    id: String,
    text: String,
    basis: Value,
    origin: (String, String, String),
    passage: String,
}

impl Hit {
    // Query order is a reading aid, never evidence. Only orient symmetric
    // references. Directed tasks are excluded in peer_hit.
    fn rank(&self, query: &str) -> (u8, usize) {
        let body = fact(&self.text).to_lowercase();
        if body.contains(query) {
            return (0, 0);
        }
        if self
            .text
            .split_once(" | G:")
            .is_some_and(|(_, g)| g.to_lowercase().contains(query))
        {
            return (2, 0);
        }
        let pos = if query.chars().count() >= 6 {
            query
                .char_indices()
                .zip(query.chars().skip(1))
                .enumerate()
                .find_map(|(pos, ((i, a), b))| {
                    if !matches!(a, '一'..='鿿') || !matches!(b, '一'..='鿿') {
                        return None;
                    }
                    body.contains(&query[i..i + a.len_utf8() + b.len_utf8()])
                        .then_some(pos)
                })
        } else {
            None
        };
        (1, pos.unwrap_or(usize::MAX))
    }

    // A shared technical phrase can also be found when both endpoints
    // were retrieved directly. Require separate query spans and an exact
    // identifier that the query itself did not supply.
    fn independent_phrase(&self, other: &Hit, query: &str) -> bool {
        let ((1, left), (1, right)) = (self.rank(query), other.rank(query)) else {
            return false;
        };
        if right == usize::MAX || left.saturating_add(2) > right {
            return false;
        }
        let a = fact(&self.text);
        let b = fact(&other.text);
        let split = |c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-';
        a.split(split).any(|token| {
            token.len() >= 3
                && token.contains(|c: char| c.is_ascii_uppercase())
                && !query.contains(&token.to_lowercase())
                && b.split(split).any(|other| token == other)
        }) && super::shared_phrase(a, b)
    }

    fn compatible(&self, other: &Hit) -> bool {
        self.origin == other.origin
            && self.id != other.id
            && semantics::compatible(&self.text, &other.text)
            && handoff::owner(&self.text, false) == handoff::owner(&other.text, false)
    }

    // Only extend an exact passage by an independently named reference.
    // The search term itself would be circular supporting evidence.
    fn names(&self, other: &Hit, query: &str) -> bool {
        let rhs = fact(&other.text).to_lowercase();
        fact(&self.text)
            .to_lowercase()
            .split('「')
            .skip(1)
            .filter_map(|s| s.split_once('」'))
            .any(|(name, _)| {
                name.chars().filter(|c| c.is_alphanumeric()).count() >= 4
                    && !name.contains(query)
                    && !query.contains(name)
                    && rhs.contains(&format!("「{name}」"))
            })
    }
}

fn append(out: &mut Vec<Value>, from: &Hit, to: &Hit, path: &[Value], kind: &str) -> Vec<Value> {
    let mut next = path.to_vec();
    let strength = if path.is_empty() { 700 } else { 490 };
    next.push(json!({"from":from.id,"to":to.id,"keyword":kind,"kind":kind,"requires_review":true}));
    out.push(
        json!({"depth":next.len(),"path":next,"memory_id":to.id,"activation":strength,
        "also_current":true,"basis":to.basis,"requires_review":true,
        "text":to.text.chars().take(260).collect::<String>()}),
    );
    next
}

impl SqliteStore {
    // Caller passes the already-authorized, current hits only. Re-check before
    // reading the excerpt. It stays private; return just the typed relation.
    fn peer_hit(
        &self,
        scope: &ProjectScope,
        id: &str,
        open: fn(&str) -> bool,
        allow_observation: bool,
    ) -> Result<Option<Hit>> {
        let Some(item) = self.evidence(id, Some((scope, None)))? else {
            return Ok(None);
        };
        let e = item.data;
        if e["scope"] != "project"
            || e["state"] != "current"
            || e["basis"] == "edited"
            || e["previous"]
                .as_array()
                .is_some_and(|v| v.iter().any(|p| p["relation"] == "conflict"))
        {
            return Ok(None);
        }
        let text = redact(omit_context(e["text"].as_str().unwrap_or_default())).into_owned();
        if open(&text)
            || review_hints::review_reason(&text).is_some()
            || (review_hints::permission_claim(&text)
                && !(allow_observation && join::observation(&text)))
            || semantics::target(&text).is_some()
        {
            return Ok(None);
        }
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = db.prepare_cached(
            "SELECT workspace_hash,source_agent,source_session_id,raw_content FROM memories
             WHERE id=?1 AND status='active' AND scope='project' AND workspace_hash IS NOT NULL
               AND source_session_id<>'' AND length(raw_content)<=?2",
        )?;
        let row = stmt
            .query_row(params![id, MAX_EXCERPT], |r| {
                Ok((
                    (
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ),
                    r.get::<_, String>(3)?,
                ))
            })
            .optional()?;
        let Some((origin, raw)) = row else {
            return Ok(None);
        };
        if !scope.contains(Some(&origin.0)) {
            return Ok(None);
        }
        let Some(passage) = excerpt(Some(raw)) else {
            return Ok(None);
        };
        Ok(Some(Hit {
            id: id.to_owned(),
            text,
            basis: e["basis"].clone(),
            origin,
            passage,
        }))
    }

    pub(in super::super) fn connect_seeds(
        &self,
        scope: &ProjectScope,
        seeds: &[Value],
        query: &str,
        open: fn(&str) -> bool,
    ) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let query = query.trim().to_lowercase();
        let mut hits = Vec::new();
        for seed in seeds {
            let Some(id) = seed["memory_id"].as_str() else {
                continue;
            };
            if let Some(hit) = self.peer_hit(scope, id, open, false)? {
                hits.push(hit);
            }
        }
        hits.sort_by_cached_key(|h| h.rank(&query));
        let mut linked = HashSet::new();
        for (i, root) in hits.iter().enumerate() {
            if linked.contains(&root.id) {
                continue;
            }
            for middle in hits.iter().skip(i + 1) {
                if linked.contains(&middle.id)
                    || !root.compatible(middle)
                    || root.passage != middle.passage
                {
                    continue;
                }
                let path = append(&mut out, root, middle, &[], "same_excerpt");
                linked.insert(&root.id);
                linked.insert(&middle.id);
                for end in &hits {
                    if !linked.contains(&end.id)
                        && middle.compatible(end)
                        && root.passage != end.passage
                        && middle.names(end, &query)
                        && !root.names(end, &query)
                    {
                        append(&mut out, middle, end, &path, "shared_phrase");
                        linked.insert(&end.id);
                    }
                }
            }
        }
        // Never displace an exact passage or resolve a fork by rank.
        if out.is_empty() {
            let mut pairs = hits
                .iter()
                .enumerate()
                .flat_map(|(i, first)| hits[i + 1..].iter().map(move |second| (first, second)))
                .filter(|(a, b)| a.compatible(b) && a.independent_phrase(b, &query));
            if let Some((first, second)) = pairs.next() {
                if pairs.next().is_none() {
                    append(&mut out, first, second, &[], "shared_phrase");
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::{json, SqliteStore};
    use crate::engine::memory_scope::EXTRACTED_EVIDENCE_MARKER;
    use std::path::Path;

    const COMMON: &str =
        "此前修过扣款重试，进入账单后可以复查当天的处理记录，复查要从账单查询入口打开。";
    const OTHER: &str = "查询入口可以在单独的工作台查看，界面的图标也要和原有账单工具保持一致。";

    fn add(
        store: &SqliteStore,
        root: &str,
        agent: &str,
        sid: &str,
        line: &str,
        passage: &str,
    ) -> serde_json::Value {
        let raw = format!("{line}{EXTRACTED_EVIDENCE_MARKER}{passage}");
        let m = store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "PC5D",
                compact_line: line,
                raw_content: &raw,
                scope: "project",
                workspace_path: Some(root),
                source_agent: agent,
                source_session_id: Some(sid),
                ingest_mode: "explicit",
                importance: 0.7,
                keywords: &[],
            })
            .unwrap();
        json!({"memory_id":m.memory_id,"text":line})
    }

    #[test]
    fn direct_hits_can_form_a_bounded_path_without_repeating_or_expanding_a_seed() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let a = add(
            &db,
            "app",
            "codex",
            "s",
            "[PC5D] F:扣款重试可以复查",
            COMMON,
        );
        let b = add(
            &db,
            "app",
            "codex",
            "s",
            "[PC5D] F:通过「账单查询入口」看记录 | G:扣款重试有凭证",
            COMMON,
        );
        let c = add(
            &db,
            "app",
            "codex",
            "s",
            "[PC5D] F:「账单查询入口」单独打开",
            OTHER,
        );
        let seeds = [b.clone(), a.clone(), c.clone()];
        let search = |hops| {
            db.project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "扣款重试",
                    hops,
                    limit: 3,
                    open_question: |_| false,
                },
                &seeds,
            )
            .unwrap()
        };
        assert!(search(1).related.is_empty());
        let r = search(8);
        assert_eq!(r.depth, 2);
        assert_eq!(r.related.len(), 2);
        assert!(r
            .related
            .iter()
            .all(|v| v["also_current"] == true && v["requires_review"] == true));
        assert_eq!(r.related[1]["path"][0]["from"], a["memory_id"]);
        assert_eq!(r.related[1]["path"][1]["from"], b["memory_id"]);
        assert_eq!(r.related[1]["memory_id"], c["memory_id"]);
        assert_eq!(r.waves[0][0]["kind"], "same_excerpt");
        assert_eq!(r.waves[1][0]["kind"], "shared_phrase");
        assert!(r.checks <= 96);
        assert!(!r.related.iter().any(|v| v.to_string().contains(COMMON)));
        let circular = db
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "账单查询入口",
                    hops: 8,
                    limit: 3,
                    open_question: |_| false,
                },
                &seeds,
            )
            .unwrap();
        assert_eq!(circular.depth, 1);
        db.conn
            .lock()
            .unwrap()
            .execute(
                "UPDATE memories SET valid_to=1 WHERE id=?1",
                [b["memory_id"].as_str().unwrap()],
            )
            .unwrap();
        assert!(search(8).related.is_empty());
    }

    #[test]
    fn corroboration_does_not_hide_a_third_record_or_override_visibility() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let a = add(&db, "app", "codex", "s", "晚间通知核对", COMMON);
        let b = add(&db, "app", "codex", "s", "对账结束", COMMON);
        let c = add(&db, "app", "codex", "s", "更新文档", COMMON);
        let pair = [a.clone(), b.clone()];
        let r = db
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "晚间通知",
                    hops: 3,
                    limit: 3,
                    open_question: |_| false,
                },
                &pair,
            )
            .unwrap();
        assert_eq!(r.related.len(), 2);
        assert!(r
            .related
            .iter()
            .any(|x| x["memory_id"] == c["memory_id"] && x["path"][0]["from"] == a["memory_id"]));
        for wrong in [
            add(&db, "other", "codex", "s", "不同项目", COMMON),
            add(&db, "app", "different", "s", "另一来源", COMMON),
            add(&db, "app", "codex", "another", "不同会话", COMMON),
            add(&db, "app", "codex", "s", "历史授权曾允许执行", COMMON),
            add(&db, "app", "codex", "s", "已撤销许可", COMMON),
            add(&db, "app", "codex", "s", "晚间通知核对另一份", OTHER),
        ] {
            assert!(db
                .connect_seeds(&scope, &[a.clone(), wrong], "晚间通知", |_| false)
                .unwrap()
                .is_empty());
        }
    }

    #[test]
    fn query_order_only_orients_independently_supported_facts() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let a = add(
            &db,
            "app",
            "codex",
            "s",
            "账单导出按 KST 计算本地日期。",
            COMMON,
        );
        let b = add(
            &db,
            "app",
            "codex",
            "s",
            "退款记录按 KST 的本地日期入账。",
            OTHER,
        );
        let seeds = [b.clone(), a.clone()];
        let search = |q: &str| db.connect_seeds(&scope, &seeds, q, |_| false).unwrap();
        let x = search("账单导出和退款记录");
        assert_eq!(x.len(), 1);
        assert_eq!(x[0]["path"][0]["from"], a["memory_id"]);
        assert_eq!(x[0]["path"][0]["kind"], "shared_phrase");
        assert_eq!(
            search("退款记录和账单导出")[0]["path"][0]["from"],
            b["memory_id"]
        );
        assert!(search("本地日期").is_empty());
        assert!(search("账单导出和退款记录 KST").is_empty());
        let c = add(
            &db,
            "app",
            "codex",
            "s",
            "退款记录按 CET 的本地日期入账。",
            OTHER,
        );
        assert!(db
            .connect_seeds(&scope, &[a, c], "账单导出和退款记录", |_| false)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn both_ends_can_find_a_missing_middle_without_exposing_the_excerpt() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = db.projects.scope(Some("app"));
        let a = add(&db, "app", "codex", "s", "邮寄账单放在「归档面板」", OTHER);
        let mid = add(&db, "app", "codex", "s", "查看「归档面板」的入口", COMMON);
        let b = add(&db, "app", "codex", "s", "可以补打发票", COMMON);
        let other = add(
            &db,
            "elsewhere",
            "codex",
            "s",
            "查看「归档面板」的入口",
            COMMON,
        );
        let seeds = [b.clone(), a.clone()];
        for (question, first, last) in [
            ("邮寄账单放在哪里，之后可以补打发票吗？", &a, &b),
            ("要补打发票，怎么找邮寄账单？", &b, &a),
        ] {
            let r = db
                .project_hops(
                    crate::storage::sqlite::project_context::project_hops::Traversal {
                        scope: &scope,
                        query: question,
                        hops: 2,
                        limit: 2,
                        open_question: |_| false,
                    },
                    &seeds,
                )
                .unwrap();
            let result = r
                .related
                .iter()
                .find(|x| x["depth"] == 2 && x["memory_id"] == last["memory_id"])
                .unwrap();
            assert_eq!(result["path"][0]["from"], first["memory_id"]);
            assert_eq!(result["path"][0]["to"], mid["memory_id"]);
            assert_eq!(result["path"][1]["from"], mid["memory_id"]);
            assert_eq!(result["also_current"], true);
            assert_eq!(r.related[0]["also_current"], false);
            assert_eq!(r.waves.len(), 2);
            assert_eq!(r.waves[0][0]["to"], mid["memory_id"]);
            assert!(
                r.checks <= 96
                    && !r
                        .related
                        .iter()
                        .any(|v| v["memory_id"] == other["memory_id"]
                            || v.to_string().contains(COMMON))
            );
        }
        let verify = |q: &str| {
            db.join_evidence(&scope, &seeds, q, |_| false, &mut 0, &mut false)
                .unwrap()
        };
        assert!(verify("邮寄账单，归档面板，补打发票").is_empty());
        assert!(verify("昨天那件事情进展如何？").is_empty());
        let _other_mid = add(&db, "app", "codex", "s", "也能通过「归档面板」跳转", COMMON);
        assert!(verify("邮寄账单能不能用来补打发票？").is_empty());
    }

    #[test]
    fn joined_steps_reject_disputed_directed_and_foreign_records() {
        for (project, agent, session, line) in [
            ("app", "codex", "s", "曾经允许查「归档面板」"),
            ("app", "codex", "s", "权限已撤销「归档面板」"),
            ("app", "codex", "s", "交给客服组处理「归档面板」"),
            ("app", "codex", "s", "仅供参考「归档面板」"),
            ("app", "claude-code", "s", "查看「归档面板」的入口"),
            ("app", "codex", "other", "查看「归档面板」的入口"),
            ("other", "codex", "s", "查看「归档面板」的入口"),
        ] {
            let db = SqliteStore::open(Path::new(":memory:")).unwrap();
            let a = add(&db, "app", "codex", "s", "邮寄账单放在「归档面板」", OTHER);
            let b = add(&db, "app", "codex", "s", "可以补打发票", COMMON);
            let mid = add(&db, project, agent, session, line, COMMON);
            let scope = db.projects.scope(Some("app"));
            let r = db
                .join_evidence(
                    &scope,
                    &[a, b, mid],
                    "邮寄账单能不能用来补打发票？",
                    |_| false,
                    &mut 0,
                    &mut false,
                )
                .unwrap();
            assert!(r.is_empty(), "{line}");
        }
    }

    #[test]
    fn a_measured_limit_does_not_make_a_permission_eligible() {
        use super::join::observation;
        assert!(observation("[PC5D] F:10 GB 配额，不允许并发超额分配。"));
        assert!(!observation(
            "[PC5D] F:10 GB 配额，不允许并发，管理员允许查看。"
        ));
        assert!(!observation("[PC5D] F:10 GB 配额，允许并发提交。"));
        assert!(!observation("不允许并发超额分配。"));
    }
}
