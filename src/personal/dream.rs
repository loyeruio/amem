mod history;

use super::annotations;
use super::Api;
use crate::collector::extractor::extraction_prompt;
use crate::config::now_ts;
use crate::daemon::server::AppState;
use crate::embedding::openai_compat::{LlmClient, LlmUsage};
use crate::protocol::types::SessionSummary;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tokio::sync::Notify;

const CANDIDATE_LIMIT: i64 = 32;
const MIN_IDLE_MINUTES: u64 = 5;
const MAX_IDLE_MINUTES: u64 = 1440;
const MIN_INTERVAL_MINUTES: u64 = 5;
const MAX_INTERVAL_MINUTES: u64 = 1440;
const MIN_TOKENS_PER_RUN: u64 = 1_000;
const MAX_TOKENS_PER_RUN: u64 = 1_000_000;
const MIN_SESSIONS_PER_RUN: usize = 1;
const MAX_SESSIONS_PER_RUN: usize = 10;
const MIN_LOOKBACK_HOURS: u64 = 1;
const MAX_LOOKBACK_HOURS: u64 = 168;
const MAX_BACKOFF_SECS: u64 = 6 * 3600;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DreamSettings {
    pub enabled: bool,
    pub idle_minutes: u64,
    pub interval_minutes: u64,
    pub max_input_tokens_per_run: u64,
    pub max_sessions_per_run: usize,
    pub lookback_hours: u64,
    pub organize_wiki: bool,
}

impl Default for DreamSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_minutes: 15,
            interval_minutes: 30,
            max_input_tokens_per_run: 40_000,
            max_sessions_per_run: 3,
            lookback_hours: 24,
            organize_wiki: false,
        }
    }
}

impl DreamSettings {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if !(MIN_IDLE_MINUTES..=MAX_IDLE_MINUTES).contains(&self.idle_minutes) {
            return Err("Idle threshold must be between 5 and 1440 minutes");
        }
        if !(MIN_INTERVAL_MINUTES..=MAX_INTERVAL_MINUTES).contains(&self.interval_minutes) {
            return Err("Run interval must be between 5 and 1440 minutes");
        }
        if !(MIN_TOKENS_PER_RUN..=MAX_TOKENS_PER_RUN).contains(&self.max_input_tokens_per_run) {
            return Err("Per-run token budget must be between 1,000 and 1,000,000");
        }
        if !(MIN_SESSIONS_PER_RUN..=MAX_SESSIONS_PER_RUN).contains(&self.max_sessions_per_run) {
            return Err("Sessions per run must be between 1 and 10");
        }
        if !(MIN_LOOKBACK_HOURS..=MAX_LOOKBACK_HOURS).contains(&self.lookback_hours) {
            return Err("Lookback window must be between 1 and 168 hours");
        }
        Ok(())
    }
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct DreamStatus {
    pub running: bool,
    pub stopping: bool,
    pub paused: bool,
    pub next_run_at: Option<i64>,
    pub last_run_at: Option<i64>,
    pub last_outcome: Option<&'static str>,
    pub last_error_code: Option<&'static str>,
    pub last_sessions: usize,
    pub last_memories: usize,
    pub last_wikis: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_usage: Option<LlmUsage>,
    pub total_runs: u64,
    pub total_memories: u64,
    pub consecutive_failures: u32,
}

#[derive(Clone, Default)]
pub(crate) struct DreamState {
    inner: Arc<DreamInner>,
}

#[derive(Default)]
struct DreamInner {
    settings: RwLock<DreamSettings>,
    status: Mutex<DreamStatus>,
    history: Mutex<history::History>,
    wake: Notify,
    run_now: AtomicBool,
    paused: AtomicBool,
}

impl DreamState {
    pub(crate) fn load(settings: DreamSettings, root: std::path::PathBuf) -> Self {
        Self::from_history(settings, history::History::open(root))
    }

    #[cfg(test)]
    pub(crate) fn new(settings: DreamSettings) -> Self {
        Self::from_history(settings, history::History::default())
    }

    fn from_history(settings: DreamSettings, history: history::History) -> Self {
        Self {
            inner: Arc::new(DreamInner {
                settings: RwLock::new(settings),
                status: Mutex::new(DreamStatus {
                    total_runs: history.total_runs,
                    total_memories: history.total_memories,
                    ..DreamStatus::default()
                }),
                wake: Notify::new(),
                run_now: AtomicBool::new(false),
                paused: AtomicBool::new(history.paused),
                history: Mutex::new(history),
            }),
        }
    }

    pub(crate) fn settings(&self) -> DreamSettings {
        self.inner
            .settings
            .read()
            .expect("dream settings lock")
            .clone()
    }

    fn set_settings(&self, settings: DreamSettings) {
        *self.inner.settings.write().expect("dream settings lock") = settings;
    }

    pub(crate) fn status(&self) -> DreamStatus {
        let mut status = self.inner.status.lock().expect("dream status lock").clone();
        status.paused = self.inner.paused.load(Ordering::Relaxed);
        status
    }

    fn set_paused(&self, paused: bool) {
        self.inner.paused.store(paused, Ordering::Relaxed);
        let mut status = self.inner.status.lock().expect("dream status lock");
        status.paused = paused;
        if paused {
            status.next_run_at = None;
        }
        drop(status);
        let mut history = self.inner.history.lock().expect("dream history lock");
        if history.paused != paused {
            history.paused = paused;
            history.save();
        }
    }

    fn notify(&self) {
        self.inner.wake.notify_one();
    }

    fn request_run_now(&self) {
        self.inner.run_now.store(true, Ordering::Relaxed);
        self.notify();
    }
}

#[derive(Clone, Serialize)]
struct PreviewItem {
    session_id: String,
    agent: String,
    title: String,
    pending_turns: usize,
    idle_minutes: i64,
    estimated_tokens: u64,
}

#[derive(Clone, Serialize)]
struct DreamPreview {
    sessions: usize,
    estimated_requests: u64,
    estimated_input_tokens: u64,
    items: Vec<PreviewItem>,
}

struct Candidate {
    session: SessionSummary,
    pending_turns: usize,
    idle_minutes: i64,
    estimated_requests: u64,
    estimated_tokens: u64,
}

fn is_meta_lookup_session(session: &SessionSummary, pending_turns: usize) -> bool {
    let mission = session.mission.trim().to_ascii_lowercase();
    if crate::storage::overview::is_self_referential_recall_log(&mission) {
        return true;
    }
    if [
        "新会话回查实验",
        "回查实验",
        "连通性测试",
        "连通性验收",
        "只回复",
        "reply with exactly",
        "amem-codex-integration",
    ]
    .iter()
    .any(|marker| mission.contains(marker))
    {
        return true;
    }
    pending_turns <= 4
        && [
            "只要原话",
            "给我原话",
            "原话和出处",
            "原话及轮次",
            "用 amem-personal 查",
            "用amem查",
            "通过 amem 查",
            "查一下刚才",
        ]
        .iter()
        .any(|marker| mission.contains(marker))
}

fn select_candidates_at(
    state: &AppState,
    prompt: &str,
    revision: Option<&str>,
    settings: &DreamSettings,
    now: i64,
    checkpoint_root: Option<&Path>,
) -> Vec<Candidate> {
    let Ok(sessions) = state
        .store
        .recent_annotation_sessions(None, CANDIDATE_LIMIT)
    else {
        return Vec::new();
    };
    let min_idle_secs = (settings.idle_minutes as i64).saturating_mul(60);
    let max_age_secs = (settings.lookback_hours as i64).saturating_mul(3600);

    let mut within_budget = Vec::new();
    let mut overflow_fallback = None;

    for session in sessions {
        let idle_secs = now.saturating_sub(session.last_active_at);
        if idle_secs < min_idle_secs || idle_secs > max_age_secs {
            continue;
        }
        let Some((pending_turns, estimated_requests, estimated_tokens)) =
            annotations::has_pending_turns_in(state, &session, prompt, revision, checkpoint_root)
        else {
            continue;
        };
        if is_meta_lookup_session(&session, pending_turns) {
            continue;
        }
        let item = Candidate {
            session,
            pending_turns,
            idle_minutes: idle_secs / 60,
            estimated_requests,
            estimated_tokens,
        };
        if item.estimated_tokens <= settings.max_input_tokens_per_run {
            within_budget.push(item);
        } else {
            overflow_fallback.get_or_insert(item);
        }
    }

    // Prefer shorter complete sessions first within the budget so a single giant log
    // doesn't starve recent short sessions.
    within_budget.sort_by_key(|item| item.estimated_tokens);
    let mut selected = Vec::new();
    let mut remaining = settings.max_input_tokens_per_run;
    for item in within_budget {
        if selected.len() >= settings.max_sessions_per_run {
            break;
        }
        if item.estimated_tokens <= remaining {
            remaining -= item.estimated_tokens;
            selected.push(item);
        }
    }
    if selected.is_empty() {
        selected.extend(overflow_fallback);
    }
    selected
}

fn preview_at(
    state: &AppState,
    model: Option<&LlmClient>,
    settings: &DreamSettings,
    now: i64,
    checkpoint_root: Option<&Path>,
) -> DreamPreview {
    let Some(model) = model else {
        return DreamPreview {
            sessions: 0,
            estimated_requests: 0,
            estimated_input_tokens: 0,
            items: Vec::new(),
        };
    };
    let prompt = extraction_prompt(model);
    let revision = model.prompt_source().read().annotation_revision();
    let candidates = select_candidates_at(
        state,
        &prompt,
        revision.as_deref(),
        settings,
        now,
        checkpoint_root,
    );
    let estimated_requests = candidates.iter().map(|c| c.estimated_requests).sum();
    let estimated_input_tokens = candidates
        .iter()
        .map(|c| c.estimated_tokens)
        .sum::<u64>()
        .min(settings.max_input_tokens_per_run);
    let items: Vec<_> = candidates
        .into_iter()
        .map(|c| PreviewItem {
            session_id: c.session.session_id,
            agent: c.session.agent_product,
            title: c.session.mission.chars().take(96).collect(),
            pending_turns: c.pending_turns,
            idle_minutes: c.idle_minutes,
            estimated_tokens: c.estimated_tokens,
        })
        .collect();
    DreamPreview {
        sessions: items.len(),
        estimated_requests,
        estimated_input_tokens,
        items,
    }
}

async fn execute_cycle(
    state: &AppState,
    runtime: &super::Runtime,
    now: i64,
    checkpoint_root: Option<&Path>,
) -> &'static str {
    let settings = runtime.dream.settings();
    let Some(model) = annotations::build_extraction_model(state) else {
        let mut status = runtime
            .dream
            .inner
            .status
            .lock()
            .expect("dream status lock");
        status.last_run_at = Some(now);
        status.last_usage = None;
        status.last_outcome = Some("skipped_no_model");
        status.last_error_code = None;
        status.last_sessions = 0;
        status.last_memories = 0;
        status.last_wikis = 0;
        return "skipped_no_model";
    };

    let worker_state = state.clone();
    let worker_prompt = extraction_prompt(&model);
    let worker_revision = model.prompt_source().read().annotation_revision();
    let worker_settings = settings.clone();
    let root_buf = checkpoint_root.map(Path::to_path_buf);
    let candidates = tokio::task::spawn_blocking(move || {
        select_candidates_at(
            &worker_state,
            &worker_prompt,
            worker_revision.as_deref(),
            &worker_settings,
            now,
            root_buf.as_deref(),
        )
    })
    .await
    .unwrap_or_default();

    if candidates.is_empty() {
        let mut status = runtime
            .dream
            .inner
            .status
            .lock()
            .expect("dream status lock");
        status.last_run_at = Some(now);
        status.last_usage = None;
        status.last_outcome = Some("idle_nothing_pending");
        status.last_error_code = None;
        status.last_sessions = 0;
        status.last_memories = 0;
        status.last_wikis = 0;
        return "idle_nothing_pending";
    }

    {
        let mut status = runtime
            .dream
            .inner
            .status
            .lock()
            .expect("dream status lock");
        status.running = true;
        status.stopping = false;
    }

    let sessions: Vec<_> = candidates.into_iter().map(|c| c.session).collect();
    let model_name = model.configuration().model.clone();
    let batch = annotations::run_dream_sessions(
        state.clone(),
        model,
        runtime.annotations.clone(),
        sessions,
        settings.max_input_tokens_per_run,
        settings.organize_wiki,
        checkpoint_root,
    )
    .await;

    let mut receipt = None;
    let mut pause_on_auth_error = false;
    let outcome = {
        let mut status = runtime
            .dream
            .inner
            .status
            .lock()
            .expect("dream status lock");
        status.running = false;
        status.stopping = false;
        status.last_run_at = Some(now_ts());
        match batch {
            None => {
                status.last_outcome = Some("skipped_busy");
                status.last_error_code = None;
                "skipped_busy"
            }
            Some(res) => {
                status.last_outcome = Some(res.outcome);
                status.last_error_code = res.error_code;
                status.last_sessions = res.sessions_completed;
                status.last_memories = res.memories_added;
                status.last_wikis = res.wikis_updated;
                status.last_usage = res.usage;
                status.total_runs += 1;
                status.total_memories += res.memories_added as u64;
                if res.outcome == "failed" {
                    status.consecutive_failures = status.consecutive_failures.saturating_add(1);
                    if res.error_code == Some("model_auth") {
                        pause_on_auth_error = true;
                    }
                } else {
                    status.consecutive_failures = 0;
                }
                receipt = Some((status.clone(), res.sources));
                res.outcome
            }
        }
    };
    if pause_on_auth_error {
        runtime.dream.set_paused(true);
    }
    if let Some((status, sources)) = receipt {
        runtime
            .dream
            .inner
            .history
            .lock()
            .expect("dream history lock")
            .record(&status, model_name, sources);
    }
    state.telemetry.publish(
        "dream_updated",
        json!({
            "outcome": outcome,
            "status": runtime.dream.status(),
        }),
    );
    outcome
}

fn next_delay_secs(settings: &DreamSettings, status: &DreamStatus) -> u64 {
    let base = settings.interval_minutes.saturating_mul(60).max(300);
    if status.consecutive_failures == 0 {
        return base;
    }
    let shift = status.consecutive_failures.min(4);
    base.saturating_mul(1u64 << shift).min(MAX_BACKOFF_SECS)
}

pub(crate) fn spawn_loop(state: AppState, runtime: super::Runtime) {
    tokio::spawn(async move {
        // Initial delay avoids competing with startup log ingestion on boot.
        let mut due_at = now_ts() + 60;
        loop {
            let settings = runtime.dream.settings();
            let paused = runtime.dream.inner.paused.load(Ordering::Relaxed);
            let run_now = runtime.dream.inner.run_now.load(Ordering::Relaxed);

            if !run_now && settings.enabled && !paused {
                let now = now_ts();
                if now >= due_at {
                    execute_cycle(&state, &runtime, now, None).await;
                    let status = runtime.dream.status();
                    let wait_secs = next_delay_secs(&runtime.dream.settings(), &status);
                    due_at = now_ts() + wait_secs as i64;
                    continue;
                }
                {
                    let mut status = runtime
                        .dream
                        .inner
                        .status
                        .lock()
                        .expect("dream status lock");
                    status.next_run_at = Some(due_at);
                }
                let wait = Duration::from_secs((due_at - now).max(1) as u64);
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = runtime.dream.inner.wake.notified() => {}
                }
            } else if run_now {
                runtime.dream.inner.run_now.store(false, Ordering::Relaxed);
                let now = now_ts();
                execute_cycle(&state, &runtime, now, None).await;
                let status = runtime.dream.status();
                let wait_secs = next_delay_secs(&runtime.dream.settings(), &status);
                due_at = now_ts() + wait_secs as i64;
            } else {
                {
                    let mut status = runtime
                        .dream
                        .inner
                        .status
                        .lock()
                        .expect("dream status lock");
                    status.next_run_at = None;
                }
                runtime.dream.inner.wake.notified().await;
                let now = now_ts();
                due_at = now + 10;
            }
        }
    });
}

fn unavailable() -> (StatusCode, &'static str) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read dream state",
    )
}

fn model_display(state: &AppState) -> (bool, String, String) {
    let model = annotations::build_extraction_model(state);
    let ready = model.is_some();
    let cfg = model
        .as_ref()
        .map(LlmClient::configuration)
        .unwrap_or_else(|| state.cfg.extraction_llm());
    let host = reqwest::Url::parse(cfg.base_url.trim())
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_default();
    (ready, cfg.model.clone(), host)
}

fn build_response(state: &AppState, runtime: &super::Runtime, preview: DreamPreview) -> Value {
    let (model_ready, model_name, endpoint_host) = model_display(state);
    let status = runtime.dream.status();
    let history = runtime
        .dream
        .inner
        .history
        .lock()
        .expect("dream history lock");
    json!({
        "settings": runtime.dream.settings(),
        "status": status,
        "history": history.view(state),
        "history_unavailable": history.unavailable,
        "model_ready": model_ready,
        "model_name": model_name,
        "endpoint_host": endpoint_host,
        "pending_preview": preview,
    })
}

async fn get_dream(
    State(state): State<AppState>,
    Extension(runtime): Extension<super::Runtime>,
) -> Api<Json<Value>> {
    let settings = runtime.dream.settings();
    let worker_state = state.clone();
    let worker_settings = settings.clone();
    let preview = tokio::task::spawn_blocking(move || {
        let model = annotations::build_extraction_model(&worker_state);
        preview_at(
            &worker_state,
            model.as_ref(),
            &worker_settings,
            now_ts(),
            None,
        )
    })
    .await
    .map_err(|_| unavailable())?;
    Ok(Json(build_response(&state, &runtime, preview)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateDreamRequest {
    enabled: Option<bool>,
    idle_minutes: Option<u64>,
    interval_minutes: Option<u64>,
    max_input_tokens_per_run: Option<u64>,
    max_sessions_per_run: Option<usize>,
    lookback_hours: Option<u64>,
    organize_wiki: Option<bool>,
    paused: Option<bool>,
}

async fn update_dream(
    State(state): State<AppState>,
    Extension(runtime): Extension<super::Runtime>,
    Json(input): Json<UpdateDreamRequest>,
) -> Api<Json<Value>> {
    let mut next = runtime.dream.settings();
    if let Some(v) = input.enabled {
        next.enabled = v;
    }
    if let Some(v) = input.idle_minutes {
        next.idle_minutes = v;
    }
    if let Some(v) = input.interval_minutes {
        next.interval_minutes = v;
    }
    if let Some(v) = input.max_input_tokens_per_run {
        next.max_input_tokens_per_run = v;
    }
    if let Some(v) = input.max_sessions_per_run {
        next.max_sessions_per_run = v;
    }
    if let Some(v) = input.lookback_hours {
        next.lookback_hours = v;
    }
    if let Some(v) = input.organize_wiki {
        next.organize_wiki = v;
    }
    next.validate()
        .map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;

    super::save_dream_settings(&runtime, next.clone()).await?;
    runtime.dream.set_settings(next.clone());
    if let Some(paused) = input.paused {
        runtime.dream.set_paused(paused);
    } else if input.enabled == Some(true) {
        runtime.dream.set_paused(false);
    }
    runtime.dream.notify();

    let worker_state = state.clone();
    let preview = tokio::task::spawn_blocking(move || {
        let model = annotations::build_extraction_model(&worker_state);
        preview_at(&worker_state, model.as_ref(), &next, now_ts(), None)
    })
    .await
    .map_err(|_| unavailable())?;
    Ok(Json(build_response(&state, &runtime, preview)))
}

async fn run_dream(
    State(state): State<AppState>,
    Extension(runtime): Extension<super::Runtime>,
) -> Api<(StatusCode, Json<Value>)> {
    if annotations::build_extraction_model(&state).is_none() {
        return Err((
            StatusCode::PRECONDITION_FAILED,
            "Enable a local or HTTPS language model first",
        ));
    }
    {
        let status = runtime.dream.status();
        if status.running {
            return Err((
                StatusCode::CONFLICT,
                "Dream consolidation is already running",
            ));
        }
    }
    if runtime.annotations.is_running().ok_or_else(unavailable)? {
        return Err((StatusCode::CONFLICT, "Another organization job is running"));
    }
    runtime.dream.set_paused(false);
    runtime.dream.request_run_now();
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StopDreamRequest {
    pause: bool,
}

async fn stop_dream(
    Extension(runtime): Extension<super::Runtime>,
    body: Option<Json<StopDreamRequest>>,
) -> Api<Json<Value>> {
    let pause = body.is_some_and(|b| b.pause);
    if pause {
        runtime.dream.set_paused(true);
    }
    let stopping = annotations::request_stop(&runtime.annotations).ok_or_else(unavailable)?;
    if stopping {
        let mut status = runtime
            .dream
            .inner
            .status
            .lock()
            .map_err(|_| unavailable())?;
        if status.running {
            status.stopping = true;
        }
    }
    Ok(Json(json!({
        "stopping": stopping,
        "paused": runtime.dream.status().paused,
    })))
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/personal/dream", get(get_dream).put(update_dream))
        .route("/v1/personal/dream/run", post(run_dream))
        .route("/v1/personal/dream/stop", post(stop_dream))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AppConfig;
    use crate::daemon::telemetry::TelemetryHub;
    use crate::embedding::openai_compat::EmbeddingClient;
    use crate::embedding::reranker::RerankerClient;
    use crate::embedding::test_support::{MockResponse, MockServer};
    use crate::engine::graph::NeuronGraph;
    use crate::prompts::{PromptInstructions, PromptSource};
    use crate::protocol::types::PersonalContext;
    use crate::storage::sqlite::SqliteStore;
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use ulid::Ulid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("amem-dream-{name}-{}", Ulid::new()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn test_state(root: &Path, base_url: &str) -> (AppState, super::super::Runtime) {
        let mut cfg = AppConfig::default();
        cfg.storage.local_vault_dir = Some(root.to_string_lossy().into_owned());
        cfg.collector.sources.push(crate::config::CollectorSource {
            adapter: "codex".into(),
            path: root.to_string_lossy().into_owned(),
        });
        cfg.llm.enabled = true;
        cfg.llm.model = "mock-chat".into();
        cfg.llm.base_url = base_url.into();
        let store = SqliteStore::open(&root.join("memory.db")).unwrap();
        let embedder = Arc::new(EmbeddingClient::new(cfg.embedding.clone()));
        let graph =
            NeuronGraph::from_snapshot(store.load_graph_snapshot(embedder.index()).unwrap());
        let prompts = PromptSource::new(PromptInstructions::default());
        let state = AppState {
            cfg: cfg.clone(),
            token: String::new(),
            store,
            graph: Arc::new(RwLock::new(graph)),
            embedder,
            reranker: Arc::new(RerankerClient::new(cfg.reranker.clone())),
            decision: Arc::new(crate::embedding::decision::DecisionClient::new(
                cfg.decision.clone(),
            )),
            llm: Arc::new(LlmClient::new(cfg.llm.clone()).with_prompts(prompts.clone())),
            telemetry: TelemetryHub::default(),
        };
        let runtime = super::super::Runtime {
            boundaries: Default::default(),
            reload: Arc::new(Notify::new()),
            annotations: annotations::Jobs::default(),
            insights: super::super::insights::Jobs::default(),
            dream: DreamState::new(DreamSettings::default()),
            prompts,
            keyword_origins: Default::default(),
            personal_context: Arc::new(RwLock::new(PersonalContext::default())),
            session_titles: Arc::new(Mutex::new(None)),
            pending: Arc::new(Mutex::new(None)),
            edit: Arc::new(tokio::sync::Mutex::new(())),
            cfg,
            explicit_config_path: None,
        };
        (state, runtime)
    }

    fn write_codex_session(
        store: &SqliteStore,
        dir: &Path,
        session_id: &str,
        last_active_at: i64,
        turns: &[(&str, &str)],
    ) -> PathBuf {
        let stem = session_id.strip_prefix("codex:").unwrap_or(session_id);
        let file_path = dir.join(format!("{stem}.jsonl"));
        let mut lines = String::new();
        for (role, text) in turns {
            let line = json!({
                "timestamp": "2026-12-15T10:00:00Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": role,
                    "content": [{ "type": "input_text", "text": text }]
                }
            });
            lines.push_str(&line.to_string());
            lines.push('\n');
        }
        let byte_offset = lines.len() as u64;
        fs::write(&file_path, lines).unwrap();
        store
            .observe_session_with_times(
                crate::storage::sqlite::SessionObservation {
                    session_id,
                    agent_product: "codex",
                    workspace_path: Some("E:\\Projects\\Demo"),
                    mission: Some("Demo task"),
                    rolling_digest: None,
                    status: Some("idle"),
                },
                Some((last_active_at - 60, last_active_at)),
                true,
            )
            .unwrap();
        store
            .update_cursor(
                crate::storage::sqlite::CursorUpdate {
                    source_path: &file_path.to_string_lossy(),
                    adapter_name: "codex",
                    session_id: Some(session_id),
                    previous_offset: 0,
                    byte_offset,
                    reset: true,
                },
                &crate::protocol::types::ParseActivity {
                    valid: turns.len() as i64,
                    invalid: 0,
                    leading_failures: 0,
                    trailing_failures: 0,
                    longest_failure_run: 0,
                },
            )
            .unwrap();
        file_path
    }

    #[test]
    fn history_survives_restart_and_keeps_only_recent_batches() {
        let dir = TempDir::new("history");
        let state = DreamState::load(DreamSettings::default(), dir.0.clone());
        state.set_paused(true);
        for index in 1..=14 {
            let status = DreamStatus {
                last_run_at: Some(index),
                total_runs: index as u64,
                total_memories: 3,
                last_outcome: Some("completed"),
                ..DreamStatus::default()
            };
            state
                .inner
                .history
                .lock()
                .unwrap()
                .record(&status, "test".into(), Vec::new());
        }
        let reloaded = DreamState::load(DreamSettings::default(), dir.0.clone());
        assert!(reloaded.status().paused);
        assert_eq!(reloaded.status().total_runs, 14);
        assert_eq!(reloaded.status().total_memories, 3);
        let file = dir.0.join("dream-history.json");
        let content: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(content["runs"].as_array().unwrap().len(), 12);
        assert_eq!(content["runs"][0]["at"], 14);
        fs::write(&file, b"broken").unwrap();
        let broken = DreamState::load(DreamSettings::default(), dir.0.clone());
        assert!(broken.status().paused);
        assert!(broken.inner.history.lock().unwrap().unavailable);
        assert_eq!(fs::read(file).unwrap(), b"broken");
    }

    #[test]
    fn dream_settings_default_off_and_validate_bounds() {
        let defaults = DreamSettings::default();
        assert!(!defaults.enabled);
        assert!(defaults.validate().is_ok());

        let mut bad = defaults.clone();
        bad.idle_minutes = 4;
        assert!(bad.validate().is_err());

        bad = defaults.clone();
        bad.interval_minutes = 2;
        assert!(bad.validate().is_err());

        bad = defaults.clone();
        bad.max_input_tokens_per_run = 500;
        assert!(bad.validate().is_err());

        bad = defaults.clone();
        bad.max_sessions_per_run = 0;
        assert!(bad.validate().is_err());

        bad = defaults;
        bad.lookback_hours = 200;
        assert!(bad.validate().is_err());
    }

    #[test]
    fn candidate_selection_filters_active_and_expired_sessions() {
        let dir = TempDir::new("filter");
        let (state, _) = test_state(&dir.0, "http://127.0.0.1:1");
        let now = 1_800_000_000i64;
        let settings = DreamSettings {
            enabled: true,
            idle_minutes: 15,
            lookback_hours: 24,
            ..Default::default()
        };
        write_codex_session(
            &state.store,
            &dir.0,
            "codex:active-session",
            now - 5 * 60,
            &[
                ("user", "Fix build error"),
                ("assistant", "Updated Cargo.toml"),
            ],
        );
        write_codex_session(
            &state.store,
            &dir.0,
            "codex:expired-session",
            now - 30 * 3600,
            &[("user", "Old task"), ("assistant", "Done")],
        );
        write_codex_session(
            &state.store,
            &dir.0,
            "codex:eligible-session",
            now - 30 * 60,
            &[
                ("user", "Check SQLite WAL"),
                ("assistant", "WAL enabled and verified"),
            ],
        );

        let prompt = extraction_prompt(&state.llm);
        let revision = state.llm.prompt_source().read().annotation_revision();
        let candidates = select_candidates_at(
            &state,
            &prompt,
            revision.as_deref(),
            &settings,
            now,
            Some(&dir.0),
        );
        let ids: Vec<_> = candidates
            .into_iter()
            .map(|c| c.session.session_id)
            .collect();
        assert_eq!(ids, vec!["codex:eligible-session"]);
    }

    #[tokio::test]
    async fn dream_cycle_deduplicates_via_checkpoint_and_processes_only_new_turns() {
        let dir = TempDir::new("dedup");
        let quote1 = "SQLite WAL mode enabled after testing concurrent writes.";
        let quote2 = "Pinned connection pool size to 4 in config.yaml.";
        let resp1 = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "memories": [{
                            "kind": "decision",
                            "scope": "project",
                            "fact": "SQLite WAL mode enabled after testing concurrent writes",
                            "context": "concurrent writes",
                            "keywords": ["SQLite", "WAL"],
                            "source": 2,
                            "evidence": quote1
                        }]
                    }).to_string()
                }
            }]
        });
        let resp2 = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "memories": [{
                            "kind": "decision",
                            "scope": "project",
                            "fact": "Pinned connection pool size to 4 in config.yaml",
                            "context": "config.yaml",
                            "keywords": ["connection pool", "config.yaml"],
                            "source": 1,
                            "evidence": quote2
                        }]
                    }).to_string()
                }
            }]
        });
        let server = MockServer::start(vec![
            MockResponse::json(200, resp1.to_string()),
            MockResponse::json(200, resp2.to_string()),
        ])
        .await;
        let (state, runtime) = test_state(&dir.0, &server.base_url);
        let now = 1_800_000_000i64;
        let file = write_codex_session(
            &state.store,
            &dir.0,
            "codex:s1",
            now - 20 * 60,
            &[
                (
                    "user",
                    "Should we enable SQLite WAL mode for concurrent writes in the local store?",
                ),
                ("assistant", quote1),
            ],
        );

        // Cycle 1: extracts 1 memory and records checkpoint.
        let out1 = execute_cycle(&state, &runtime, now, Some(&dir.0)).await;
        assert_eq!(out1, "completed");
        assert_eq!(runtime.dream.status().last_memories, 1);

        // Cycle 2: unchanged session -> 0 pending turns, 0 HTTP calls.
        let out2 = execute_cycle(&state, &runtime, now + 1800, Some(&dir.0)).await;
        assert_eq!(out2, "idle_nothing_pending");

        // Append a new turn -> Cycle 3 sends only the new turn.
        let mut f = OpenOptions::new().append(true).open(&file).unwrap();
        writeln!(
            f,
            "{}",
            json!({
                "timestamp": "2026-12-15T10:30:00Z",
                "type": "response_item",
                "payload": {
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "input_text", "text": quote2 }]
                }
            })
        )
        .unwrap();
        f.flush().unwrap();

        let out3 = execute_cycle(&state, &runtime, now + 3600, Some(&dir.0)).await;
        assert_eq!(out3, "completed");
        assert_eq!(runtime.dream.status().last_memories, 1);
        assert_eq!(runtime.dream.status().total_memories, 2);

        let recorded = server.requests();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0]
            .body
            .contains("Should we enable SQLite WAL mode"));
        assert!(!recorded[1]
            .body
            .contains("Should we enable SQLite WAL mode"));
        assert!(recorded[1].body.contains(quote2));
        server.finish().await;
    }

    #[tokio::test]
    async fn dream_cycle_pauses_cleanly_at_input_token_budget() {
        let dir = TempDir::new("budget");
        let quote = "Batch 1 verified under tight budget.";
        let resp = json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "memories": [{
                            "kind": "fix",
                            "scope": "session",
                            "fact": "Batch 1 verified under tight budget",
                            "context": "tight budget",
                            "keywords": ["budget"],
                            "source": 2,
                            "evidence": quote
                        }]
                    }).to_string()
                }
            }]
        });
        let server = MockServer::start(vec![MockResponse::json(200, resp.to_string())]).await;
        let (state, runtime) = test_state(&dir.0, &server.base_url);

        // 25 turns -> 2 batches (MAX_CHUNKS = 20). Compute budget so batch 1 fits and batch 2 exceeds.
        let mut turns = Vec::new();
        for idx in 0..25 {
            turns.push((
                if idx % 2 == 0 { "user" } else { "assistant" },
                if idx == 1 {
                    quote
                } else {
                    "Normal conversation message."
                },
            ));
        }
        let now = 1_800_000_000i64;
        write_codex_session(
            &state.store,
            &dir.0,
            "codex:s-budget",
            now - 25 * 60,
            &turns,
        );

        let prompt = extraction_prompt(&state.llm);
        let single_turn_window =
            crate::collector::extractor::Window::new("s-budget".into(), "codex".into(), None);
        let _ = single_turn_window;
        let full = annotations::has_pending_turns_in(
            &state,
            &state.store.recent_annotation_sessions(None, 1).unwrap()[0],
            &prompt,
            state
                .llm
                .prompt_source()
                .read()
                .annotation_revision()
                .as_deref(),
            Some(&dir.0),
        )
        .unwrap();
        assert_eq!(full.1, 2); // 2 requests total
                               // Allow enough tokens for 1 batch (~half + 200), disallowing the 2nd batch.
        let tight_budget = (full.2 / 2).max(1_000) + 500;
        assert!(tight_budget < full.2);

        runtime.dream.set_settings(DreamSettings {
            enabled: true,
            max_input_tokens_per_run: tight_budget,
            ..Default::default()
        });

        let out = execute_cycle(&state, &runtime, now, Some(&dir.0)).await;
        assert_eq!(out, "budget_paused");
        assert_eq!(runtime.dream.status().last_outcome, Some("budget_paused"));
        assert_eq!(runtime.dream.status().last_memories, 1);
        assert_eq!(server.requests().len(), 1);
        server.finish().await;
    }

    #[test]
    fn candidate_selection_skips_meta_lookup_and_probe_sessions() {
        let dir = TempDir::new("meta-filter");
        let (state, _) = test_state(&dir.0, "http://127.0.0.1:1");
        let now = 1_800_000_000i64;
        let settings = DreamSettings {
            enabled: true,
            idle_minutes: 15,
            lookback_hours: 24,
            ..Default::default()
        };
        let add = |id: &str, mission: &str, turns: &[(&str, &str)]| {
            let file = write_codex_session(&state.store, &dir.0, id, now - 30 * 60, turns);
            state
                .store
                .observe_session_with_times(
                    crate::storage::sqlite::SessionObservation {
                        session_id: id,
                        agent_product: "codex",
                        workspace_path: Some("E:\\Projects\\Demo"),
                        mission: Some(mission),
                        rolling_digest: None,
                        status: Some("idle"),
                    },
                    Some((now - 31 * 60, now - 30 * 60)),
                    true,
                )
                .unwrap();
            file
        };
        add(
            "codex:quote-probe",
            "上次跟 Antigravity 聊 Amem 推广，它说我最大的误判是什么？给我原话。",
            &[("user", "给我原话"), ("assistant", "这是原话引用")],
        );
        add(
            "codex:recall-exp",
            "Amem 新会话回查实验。请给出你前后两句原话及轮次。",
            &[("user", "回查实验"), ("assistant", "实验完成")],
        );
        add(
            "codex:real-work",
            "Fix SQLite lock contention in Personal settings",
            &[
                ("user", "WAL checkpoint blocks reads"),
                ("assistant", "Set wal_autocheckpoint to 1000"),
            ],
        );

        let prompt = extraction_prompt(&state.llm);
        let revision = state.llm.prompt_source().read().annotation_revision();
        let candidates = select_candidates_at(
            &state,
            &prompt,
            revision.as_deref(),
            &settings,
            now,
            Some(&dir.0),
        );
        let ids: Vec<_> = candidates
            .into_iter()
            .map(|c| c.session.session_id)
            .collect();
        assert_eq!(ids, vec!["codex:real-work"]);
    }
}
