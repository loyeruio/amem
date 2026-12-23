use serde::{Deserialize, Serialize};

pub(crate) const PERSONAL_CONTEXT_PATH: &str = "/v1/personal/context";
pub(crate) const PERSONAL_PROMPTS_PATH: &str = "/v1/personal/prompts";
pub(crate) const SESSION_ORGANIZATION_PATH: &str = "/v1/personal/session-organization";
pub(crate) const SESSION_SAVE_ANNOTATION_PATH: &str = "/v1/personal/session-annotation";
pub(crate) const SESSION_SAVE_WIKI_PATH: &str = "/v1/personal/session-wiki";

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct PersonalContext {
    pub(crate) profile: String,
    pub(crate) guidelines: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PersonalContextUpdate {
    pub(crate) profile: Option<String>,
    pub(crate) guidelines: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SessionOrganizationAction {
    #[default]
    Annotations,
    Wiki,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SessionOrganizationTarget {
    pub(crate) session_id: String,
    pub(crate) workspace_path: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SessionOrganizationRequest {
    #[serde(flatten)]
    pub(crate) target: SessionOrganizationTarget,
    pub(crate) action: SessionOrganizationAction,
    #[serde(default)]
    pub(crate) confirm: bool,
    #[serde(default)]
    pub(crate) dry_run: bool,
    pub(crate) max_input_tokens_budget: Option<u64>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SaveSessionAnnotation {
    #[serde(flatten)]
    pub(crate) target: SessionOrganizationTarget,
    pub(crate) turn_index: usize,
    pub(crate) source_signature: String,
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) confirm: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SaveSessionWiki {
    #[serde(flatten)]
    pub(crate) target: SessionOrganizationTarget,
    pub(crate) content: String,
    #[serde(default)]
    pub(crate) confirm: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberRequest {
    pub content: String,
    #[serde(default)]
    pub preference_topic: Option<String>,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub gotcha: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default = "default_domain")]
    pub domain: String,
    #[serde(default = "default_mem_type")]
    pub mem_type: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default = "default_agent")]
    pub source_agent: String,
    #[serde(default)]
    pub source_session_id: Option<String>,
    #[serde(default = "default_ingest_mode")]
    pub ingest_mode: String,
    #[serde(default = "default_importance")]
    pub importance: f32,
}

fn default_scope() -> String {
    "project".to_string()
}
fn default_domain() -> String {
    "code".to_string()
}
fn default_mem_type() -> String {
    "knowledge".to_string()
}
fn default_agent() -> String {
    "cli".to_string()
}
fn default_ingest_mode() -> String {
    "explicit".to_string()
}
fn default_importance() -> f32 {
    0.6
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RememberResponse {
    pub memory_id: String,
    pub compact_code: String,
    pub compact_line: String,
    pub deduplicated: bool,
    pub queued_embeddings: usize,
}

/// Negative filter only. IDs are never resolved, so knowing an ID cannot grant access.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "Vec<String>")]
pub struct ExcludedMemoryIds(Vec<String>);

impl ExcludedMemoryIds {
    pub(crate) const MAX: usize = 32;

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.0
            .binary_search_by(|item| item.as_str().cmp(id))
            .is_ok()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn from_args(args: &serde_json::Value) -> serde_json::Result<Self> {
        args.get("exclude_memory_ids")
            .cloned()
            .map(serde_json::from_value)
            .transpose()
            .map(Option::unwrap_or_default)
    }
}

impl TryFrom<Vec<String>> for ExcludedMemoryIds {
    type Error = &'static str;

    fn try_from(mut ids: Vec<String>) -> Result<Self, Self::Error> {
        if ids.len() > Self::MAX
            || ids.iter().any(|id| {
                id.is_empty()
                    || id.len() > 256
                    || id.trim() != id
                    || id.chars().any(char::is_control)
            })
        {
            return Err(
                "exclude_memory_ids accepts at most 32 non-empty IDs of up to 256 bytes each",
            );
        }
        ids.sort_unstable();
        ids.dedup();
        Ok(Self(ids))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallRequest {
    #[serde(default, skip_serializing_if = "ExcludedMemoryIds::is_empty")]
    pub exclude_memory_ids: ExcludedMemoryIds,
    pub query: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default = "default_agent")]
    pub source_agent: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default = "default_top_k")]
    pub top_k: usize,
    #[serde(default = "default_wiki_top_k")]
    pub wiki_top_k: usize,
    #[serde(default)]
    pub local_only: bool,
    #[serde(default)]
    pub deep_search: bool,
    #[serde(default)]
    pub include_session_excerpt: bool,
}

fn default_top_k() -> usize {
    6
}
fn default_wiki_top_k() -> usize {
    3
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemoryHit {
    pub memory_id: String,
    pub score: f32,
    pub compact_code: String,
    pub compact_line: String,
    pub scope: String,
    pub source_agent: String,
    pub source_session_id: Option<String>,
    #[serde(serialize_with = "display_workspace")]
    pub workspace_path: Option<String>,
    pub triggered_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiHit {
    pub wiki_id: String,
    pub slug: String,
    pub score: f32,
    pub title: String,
    pub compact_summary: String,
    pub headings: Vec<String>,
    pub triggered_by: Vec<String>,
}

// Presentation only. Keep native paths (and their identity hashes) untouched.
fn shown_path(path: &str) -> std::borrow::Cow<'_, str> {
    if matches!(path.as_bytes(), [b'a'..=b'z', b':', b'/' | b'\\', ..]) {
        let mut shown = path.to_owned();
        shown[..1].make_ascii_uppercase();
        return shown.into();
    }
    path.into()
}

fn display_workspace<S: serde::Serializer>(
    value: &Option<String>,
    out: S,
) -> Result<S::Ok, S::Error> {
    value.as_deref().map(shown_path).serialize(out)
}

pub(crate) fn display_roots<S: serde::Serializer>(
    values: &[String],
    out: S,
) -> Result<S::Ok, S::Error> {
    out.collect_seq(values.iter().map(|path| shown_path(path)))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub agent_product: String,
    #[serde(serialize_with = "display_workspace")]
    pub workspace_path: Option<String>,
    pub mission: String,
    pub rolling_digest: String,
    pub status: String,
    pub last_active_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionDetailResponse {
    pub session: SessionSummary,
    pub recent_memories: Vec<MemoryHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContinuationChoice {
    pub session_id: String,
    pub agent: String,
    pub project: Option<String>,
    pub label: String,
    pub last_recorded_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ContinuationContext {
    Resume {
        session: SessionSummary,
    },
    Clarify {
        question: String,
        choices: Vec<ContinuationChoice>,
    },
    Missing {
        question: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectActivity {
    pub name: String,
    pub as_of: String,
    pub since: Option<String>,
    pub includes_older_records: bool,
    pub recorded_at: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressRecord {
    pub memory_id: String,
    pub source_agent: String,
    pub source_session_id: Option<String>,
    pub recorded_at: String,
    pub fact: String,
    pub replaced_prior: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressTail {
    pub anchor_memory_id: String,
    pub records: Vec<ProgressRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    Memory,
    Excerpt,
    Context,
    Conflict,
    Insufficient,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionReview {
    pub status: DecisionStatus,
    pub candidates: usize,
    pub elapsed_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DuplexRecallResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<DecisionReview>,
    pub memory_hits: Vec<MemoryHit>,
    pub wiki_hits: Vec<WikiHit>,
    pub peer_sessions: Vec<SessionSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuity_sessions: Vec<SessionSummary>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub session_excerpts: Vec<SessionSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_tail: Option<ProgressTail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_activity: Option<ProjectActivity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ContinuationContext>,
    pub latency_ms: u64,
    pub degraded_mode: bool,
}

#[derive(Debug, Clone)]
pub struct DuplexRecallOutcome {
    pub response: DuplexRecallResponse,
    pub trace: RecallTrace,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecallTrace {
    pub trace_id: String,
    pub created_at: i64,
    pub query: String,
    pub source_agent: String,
    pub session_id: Option<String>,
    pub workspace_path: Option<String>,
    pub latency_ms: u64,
    pub degraded_mode: bool,
    pub seeds: Vec<TraceSeed>,
    pub waves: Vec<TraceWave>,
    pub rerank: Vec<TraceRerank>,
    pub memory_hits: Vec<MemoryHit>,
    pub wiki_hits: Vec<WikiHit>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub continuity_sessions: Vec<SessionSummary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuation: Option<ContinuationContext>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceSeed {
    pub node_id: String,
    pub node_type: String,
    pub label: String,
    pub energy: f32,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceWave {
    pub hop: usize,
    pub edges: Vec<TraceEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEdge {
    pub source: String,
    pub target: String,
    pub weight: f32,
    pub propagated: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceRerank {
    pub node_id: String,
    pub node_type: String,
    pub before_rank: usize,
    pub after_rank: usize,
    pub before_score: f32,
    pub after_score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphSnapshotResponse {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<GraphLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphNode {
    pub id: String,
    pub node_type: String,
    pub label: String,
    pub layer: String,
    pub scope: Option<String>,
    pub status: Option<String>,
    pub base_activation: f32,
    pub degree: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browse_keyword: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_mentions: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_from: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub valid_to: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphLink {
    pub source: String,
    pub target: String,
    pub edge_type: String,
    pub weight: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReinforceRequest {
    #[serde(default = "default_target_type")]
    pub target_type: String,
    pub target_id: String,
    pub signal: String,
    #[serde(default = "default_agent")]
    pub source_agent: String,
    #[serde(default)]
    pub session_id: Option<String>,
}

fn default_target_type() -> String {
    "memory".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReinforceResponse {
    pub ok: bool,
    pub updated_edges: usize,
    pub new_base_activation: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookIngestRequest {
    pub agent_product: String,
    pub session_id: String,
    #[serde(default)]
    pub workspace_path: Option<String>,
    #[serde(default)]
    pub mission: Option<String>,
    pub payload: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookIngestResponse {
    pub accepted: bool,
    pub memories_created: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiReadResponse {
    pub slug: String,
    pub title: String,
    pub section: Option<String>,
    pub headings: Vec<String>,
    pub content: String,
    #[serde(default)]
    pub revision: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct MemoryEdit {
    #[serde(default)]
    pub(crate) reason: Option<String>,
    #[serde(default)]
    pub(crate) verification: Option<String>,
    pub(crate) text: String,
    pub(crate) context: Option<String>,
    pub(crate) gotcha: Option<String>,
    pub(crate) expected_revision: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct MemoryDeletion {
    pub(crate) previous_status: String,
    pub(crate) previous_valid_to: Option<i64>,
    pub(crate) archived_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsolidateRequest {
    #[serde(default = "default_true")]
    pub compact: bool,
    #[serde(default)]
    pub distill: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConsolidateResponse {
    pub embedded_cues: usize,
    pub compacted_memories: usize,
    pub distilled_wikis: usize,
    pub pruned_edges: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub memories_active: usize,
    pub wiki_pages: usize,
    pub cues_total: usize,
    pub cues_pending_embed: usize,
    pub synapses_total: usize,
    pub sessions_active: usize,
    #[serde(default)]
    pub collector_drifts: Vec<CollectorDrift>,
    #[serde(default)]
    pub collector_sources: Vec<CollectorSourceHealth>,
    #[serde(default)]
    pub collector_pending_windows: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorSourceHealth {
    pub adapter: String,
    pub configured_roots: usize,
    pub available_roots: usize,
    pub observed_files: usize,
    pub parse_ok_count: i64,
    pub parse_err_count: i64,
    pub last_parse_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorDrift {
    pub adapter: String,
    pub source: String,
    pub parse_ok_count: i64,
    pub parse_err_count: i64,
    pub consecutive_failures: i64,
}

pub(crate) const PARSER_DRIFT_LIMIT: i64 = 20;

#[derive(Debug, Clone, Default)]
pub(crate) struct ParseActivity {
    pub valid: i64,
    pub invalid: i64,
    pub leading_failures: i64,
    pub trailing_failures: i64,
    pub longest_failure_run: i64,
}

pub(crate) const AGENT_COMMENT_PATH: &str = "/v1/personal/insights/agent-comment";

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct AgentCommentSubmission {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbti_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub turn_index: Option<usize>,
    pub comment: String,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_harness: Option<String>,
}

#[cfg(test)]
mod path_display_tests {
    use super::*;
    #[test]
    fn session_output_only_normalizes_absolute_windows_volume_letters() {
        for (native, display) in [
            (r"e:\Work\Foo", r"E:\Work\Foo"),
            ("d:/dev", "D:/dev"),
            ("e:file", "e:file"),
            ("/mnt/e/x", "/mnt/e/x"),
            (r"\\host\share", r"\\host\share"),
        ] {
            let session = SessionSummary {
                session_id: "a".into(),
                agent_product: "test".into(),
                workspace_path: Some(native.into()),
                mission: String::new(),
                rolling_digest: String::new(),
                status: "idle".into(),
                last_active_at: 1,
            };
            assert_eq!(
                serde_json::to_value(&session).unwrap()["workspace_path"],
                display
            );
            assert_eq!(session.workspace_path.as_deref(), Some(native));
        }
    }
}
