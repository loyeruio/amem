mod sample;

use super::cost::{input_budget, Estimate, DEFAULT_INPUT_BUDGET};
use super::{local_source, Api};
use crate::collector::{
    adapters::{self, TranscriptTurn},
    extractor::{estimate_extraction, extraction_prompt, process, Window, MAX_CHUNKS},
};
use crate::config::{data_dir, sha256_hex, workspace_hash};
use crate::daemon::server::reload_graph_async;
use crate::daemon::server::{execute_consolidation, AppState};
use crate::embedding::openai_compat::{
    input_budget_denied, task_llm_usage, with_llm_budget, LlmClient, LlmUsage, INPUT_BUDGET_REACHED,
};
use crate::prompts::PromptSource;
use crate::protocol::types::{
    ConsolidateRequest, SaveSessionAnnotation, SaveSessionWiki, SessionOrganizationAction,
    SessionOrganizationRequest, SessionOrganizationTarget, SessionSummary,
    SESSION_ORGANIZATION_PATH, SESSION_SAVE_ANNOTATION_PATH, SESSION_SAVE_WIKI_PATH,
};
use crate::wiki::{
    distiller::{organize_session_wiki, WikiProgress},
    parser::session_wiki_slug,
};
use anyhow::{ensure, Result};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    routing::{get, post},
    Extension, Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Clone, Default)]
pub(crate) struct Jobs(Arc<Mutex<Job>>);

impl Jobs {
    pub(super) fn is_running(&self) -> Option<bool> {
        self.0.lock().ok().map(|job| job.status.running)
    }
}

#[derive(Default)]
struct Job {
    status: Progress,
    keep_running: Option<Arc<AtomicBool>>,
}

#[derive(Clone, Default, Serialize)]
struct Progress {
    action: SessionOrganizationAction,
    running: bool,
    stopping: bool,
    session_id: Option<String>,
    completed: usize,
    total: usize,
    skipped: usize,
    batches: usize,
    memories: usize,
    outcome: Option<&'static str>,
    error_code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<LlmUsage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wiki_progress: Option<WikiProgress>,
}

#[derive(Serialize)]
struct Status {
    #[serde(flatten)]
    progress: Progress,
    indexed_sessions: usize,
    model_ready: bool,
}

#[derive(Serialize)]
struct SessionStatus {
    job: Option<Progress>,
    busy: bool,
    model_ready: bool,
    wiki_slug: Option<String>,
    deleted_wiki_slug: Option<String>,
}

#[derive(Deserialize)]
struct Request {
    session_id: Option<String>,
    #[serde(default)]
    confirm_all: bool,
    #[serde(default)]
    dry_run: bool,
    max_input_tokens_budget: Option<u64>,
}

#[derive(Serialize, Deserialize)]
struct Checkpoint {
    turns: usize,
    prefix: String,
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/personal/annotations", get(status).post(start))
        .route("/v1/personal/annotations/stop", post(stop))
        .route(
            "/v1/personal/annotations/sample",
            get(sample_info).post(sample_start),
        )
        .route(
            "/v1/personal/wiki-organization",
            get(library_status).post(library_start),
        )
        .route(
            SESSION_ORGANIZATION_PATH,
            get(session_status).post(session_start),
        )
        .route(SESSION_SAVE_ANNOTATION_PATH, post(save_agent_annotation))
        .route(SESSION_SAVE_WIKI_PATH, post(save_agent_wiki))
}

async fn library_status(Extension(jobs): Extension<Jobs>) -> Api<Json<Value>> {
    let job = jobs.0.lock().map_err(|_| unavailable())?;
    let local =
        job.status.action == SessionOrganizationAction::Wiki && job.status.session_id.is_none();
    Ok(Json(
        json!({"job": local.then_some(&job.status), "busy": job.status.running}),
    ))
}

async fn library_start(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(request): Json<Request>,
) -> Api<(StatusCode, Json<Value>)> {
    let budget = input_budget(request.max_input_tokens_budget, DEFAULT_INPUT_BUDGET)?;
    if !request.dry_run && !request.confirm_all {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm library Wiki organization first",
        ));
    }
    if request.dry_run {
        let preview = tokio::task::spawn_blocking(move || -> Result<_> {
            let (wiki_requests, wiki_tokens) = crate::wiki::distiller::estimate_library_wiki(
                &state.cfg,
                &state.store,
                &state.llm,
            )?;
            let (compact_requests, compact_tokens) =
                crate::engine::consolidator::estimate_compaction(&state.store, &state.llm)?;
            let requests = if state.llm.is_configured() {
                wiki_requests + compact_requests
            } else {
                0
            };
            let tokens = if state.llm.is_configured() {
                wiki_tokens + compact_tokens
            } else {
                0
            };
            Ok(Estimate {
                requests_min: 0,
                requests_max: requests,
                estimated_input_tokens_max: tokens,
                ..Default::default()
            }
            .preview(&state.llm, budget))
        })
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
        return Ok((
            StatusCode::OK,
            Json(serde_json::to_value(preview).map_err(|_| unavailable())?),
        ));
    }
    {
        let mut job = jobs.0.lock().map_err(|_| unavailable())?;
        if job.status.running {
            return Err((StatusCode::CONFLICT, "Another organization job is running"));
        }
        job.status = Progress {
            action: SessionOrganizationAction::Wiki,
            running: true,
            ..Progress::default()
        };
    }
    tokio::spawn(with_llm_budget(Some(budget), async move {
        let progress = |progress: &WikiProgress| {
            let mut job = jobs.0.lock().expect("Wiki organization lock");
            job.status.wiki_progress = Some(progress.clone());
            job.status.usage = task_llm_usage();
        };
        let result = execute_consolidation(
            &state,
            ConsolidateRequest {
                compact: true,
                distill: true,
            },
            Some(&progress),
        )
        .await;
        let mut job = jobs.0.lock().expect("Wiki organization lock");
        job.status.running = false;
        job.status.usage = task_llm_usage();
        job.status.outcome = Some(if input_budget_denied() {
            "budget_paused"
        } else if result.is_ok() {
            "completed"
        } else {
            "failed"
        });
        if let Ok(result) = result {
            job.status.completed = result.distilled_wikis;
        }
    }));
    Ok((StatusCode::ACCEPTED, Json(json!({"started": true}))))
}

fn unavailable() -> (StatusCode, &'static str) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not read annotation state",
    )
}

async fn status(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
) -> Api<Json<Status>> {
    let progress = jobs.0.lock().map_err(|_| unavailable())?.status.clone();
    let indexed_sessions = state
        .store
        .annotation_sessions(None)
        .map_err(|_| unavailable())?
        .len();
    let model_ready = LlmClient::for_confirmed_extraction(&state.cfg)
        .is_ok_and(|model| model.can_extract_sessions());
    Ok(Json(Status {
        progress,
        indexed_sessions,
        model_ready,
    }))
}

async fn start(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(request): Json<Request>,
) -> Api<(StatusCode, Json<Value>)> {
    start_annotation(state, jobs, request, None).await
}

// A separate endpoint makes old clients and servers fail closed. A sample
// cannot be mistaken for a confirmed full-library job.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    #[serde(default)]
    selection: Option<String>,
    #[serde(default)]
    confirm: bool,
}

const SAMPLE_CANDIDATES: usize = 24;

fn sample_rows(state: &AppState, limit: usize) -> Api<Vec<SessionSummary>> {
    Ok(state
        .store
        .recent_annotation_sessions(None, SAMPLE_CANDIDATES as i64)
        .map_err(|_| unavailable())?
        .into_iter()
        .filter(|row| local_source(state, &row.session_id).is_some())
        .take(limit)
        .collect())
}

async fn sample_info(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
) -> Api<Json<Value>> {
    let rows = sample_rows(&state, sample::LIMIT)?;
    let progress = jobs.0.lock().map_err(|_| unavailable())?.status.clone();
    let ready = LlmClient::for_confirmed_extraction(&state.cfg)
        .is_ok_and(|model| model.can_extract_sessions());
    Ok(Json(
        json!({"sessions":rows.len(), "model_ready":ready, "progress":progress}),
    ))
}

async fn sample_start(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(sample): Json<Sample>,
) -> Api<(StatusCode, Json<Value>)> {
    if sample.confirm != sample.selection.is_some() {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Preview the sample and confirm its selection",
        ));
    }
    start_annotation(
        state,
        jobs,
        Request {
            session_id: None,
            confirm_all: false,
            dry_run: !sample.confirm,
            max_input_tokens_budget: Some(sample::BUDGET),
        },
        Some(sample),
    )
    .await
}

async fn start_annotation(
    state: AppState,
    jobs: Jobs,
    request: Request,
    sample: Option<Sample>,
) -> Api<(StatusCode, Json<Value>)> {
    if request
        .session_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 2048)
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid session"));
    }
    if sample.is_none() && !request.dry_run && request.session_id.is_none() && !request.confirm_all
    {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm full-library model usage first",
        ));
    }
    let mut sessions = if sample.is_some() {
        sample_rows(&state, SAMPLE_CANDIDATES)?
    } else {
        state
            .store
            .annotation_sessions(request.session_id.as_deref())
            .map_err(|_| unavailable())?
    };
    if sessions.is_empty()
        || request
            .session_id
            .as_deref()
            .is_some_and(|id| local_source(&state, id).is_none())
    {
        return Err((StatusCode::NOT_FOUND, "No local transcript to annotate"));
    }
    if sample.is_none() && request.session_id.is_none() {
        // The registry already orders sessions by recency. Stable grouping keeps
        // that order within a project while avoiding unrelated prompt switches.
        let mut keys = std::collections::HashMap::new();
        sessions.sort_by_cached_key(|session| {
            let next = keys.len();
            session
                .workspace_path
                .as_ref()
                .map(|path| *keys.entry(path.replace('\\', "/")).or_insert(next))
                .unwrap_or(usize::MAX)
        });
    }
    let model = build_extraction_model(&state).ok_or((
        StatusCode::PRECONDITION_FAILED,
        "Enable a local or HTTPS language model first",
    ))?;
    let budget = input_budget(request.max_input_tokens_budget, DEFAULT_INPUT_BUDGET)?;
    let (sessions, model): (Vec<_>, _) = if let Some(sample) = sample {
        let worker = state.clone();
        let ((selected, estimate), model) = tokio::task::spawn_blocking(move || {
            (sample::plan(&worker, &model, sessions, budget), model)
        })
        .await
        .map_err(|_| unavailable())?;
        let target = model.configuration();
        let rows: Vec<_> = selected.iter().map(|(row, scope)| json!({
            "id":row.session_id, "agent":row.agent_product, "title":row.mission.chars().take(96).collect::<String>(),
            "updated":row.last_active_at, "partial":scope.partial,
            "processed_turns":scope.start, "sample_turns":scope.end - scope.start,
        })).collect();
        let scopes: Vec<_> = selected.iter().map(|(_, scope)| scope).collect();
        let key = sha256_hex(
            &json!([
                target.base_url,
                target.model,
                budget,
                extraction_prompt(&model),
                rows,
                scopes
            ])
            .to_string(),
        );
        if !sample.confirm {
            let mut value = serde_json::to_value(estimate.preview(&model, budget))
                .map_err(|_| unavailable())?;
            value["destination"] = json!(reqwest::Url::parse(&target.base_url)
                .map_err(|_| unavailable())?
                .origin()
                .ascii_serialization());
            value["selected"] = json!(rows);
            value["selection_status"] = json!(if selected.is_empty() {
                "empty"
            } else if selected.iter().any(|(_, scope)| scope.partial) {
                "partial"
            } else {
                "complete"
            });
            if !selected.is_empty() {
                value["selection"] = json!(key);
            }
            return Ok((StatusCode::OK, Json(value)));
        }
        if selected.is_empty() || sample.selection.as_deref() != Some(key.as_str()) {
            return Err((
                StatusCode::CONFLICT,
                "The sessions or model changed. Preview again.",
            ));
        }
        (
            selected
                .into_iter()
                .map(|(row, scope)| (row, Some(scope)))
                .collect(),
            model,
        )
    } else {
        if request.dry_run {
            let preview = tokio::task::spawn_blocking(move || {
                estimate_annotations(&state, &model, &sessions).preview(&model, budget)
            })
            .await
            .map_err(|_| unavailable())?;
            return Ok((
                StatusCode::OK,
                Json(serde_json::to_value(preview).map_err(|_| unavailable())?),
            ));
        }
        (sessions.into_iter().map(|row| (row, None)).collect(), model)
    };
    let keep_running = Arc::new(AtomicBool::new(true));
    {
        let mut job = jobs.0.lock().map_err(|_| unavailable())?;
        if job.status.running {
            return Err((StatusCode::CONFLICT, "Annotations are already running"));
        }
        job.status = Progress {
            running: true,
            session_id: request.session_id,
            total: sessions.len(),
            ..Progress::default()
        };
        job.keep_running = Some(keep_running.clone());
    }
    tokio::spawn(with_llm_budget(
        Some(budget),
        run(state, model, sessions, jobs, keep_running),
    ));
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

pub(super) fn build_extraction_model(state: &AppState) -> Option<LlmClient> {
    let mut config = state.cfg.clone();
    let extraction = config
        .collector
        .extraction_llm
        .get_or_insert_with(|| config.llm.clone());
    extraction.timeout_ms = extraction.timeout_ms.max(90_000);
    LlmClient::for_confirmed_extraction(&config)
        .ok()
        .filter(LlmClient::can_extract_sessions)
        .map(|model| model.with_prompts(PromptSource::new(state.llm.prompt_source().read())))
}

pub(super) fn checkpoint_path_in(
    root: &Path,
    session_id: &str,
    revision: Option<&str>,
) -> std::path::PathBuf {
    let key = revision.map_or_else(
        || sha256_hex(session_id),
        |revision| sha256_hex(&format!("{revision}:{session_id}")),
    );
    root.join("annotation-checkpoints")
        .join(format!("{key}.json"))
}

fn checkpoint_path(session_id: &str, revision: Option<&str>) -> std::path::PathBuf {
    checkpoint_path_in(&data_dir(), session_id, revision)
}

pub(super) fn has_pending_turns_in(
    state: &AppState,
    session: &SessionSummary,
    prompt: &str,
    revision: Option<&str>,
    checkpoint_root: Option<&Path>,
) -> Option<(usize, u64, u64)> {
    let (adapter, path) = local_source(state, &session.session_id)?;
    let mut turns = adapters::read_transcript(&adapter, &path, &session.session_id).ok()?;
    turns.retain(|turn| matches!(turn.role.as_str(), "user" | "assistant"));
    let checkpoint = checkpoint_path_in(
        checkpoint_root.unwrap_or(&data_dir()),
        &session.session_id,
        revision,
    );
    let (processed, _) = resume_at(&checkpoint, &turns).unwrap_or_default();
    if processed >= turns.len() {
        return None;
    }
    let mut requests = 0u64;
    let mut tokens = 0u64;
    for batch in turns[processed..].chunks(MAX_CHUNKS) {
        let (batch_requests, batch_tokens, _) =
            estimate_extraction(prompt, &extraction_window(session, batch));
        requests += batch_requests;
        tokens = tokens.saturating_add(batch_tokens);
    }
    if requests == 0 {
        return None;
    }
    Some((turns.len() - processed, requests, tokens))
}

fn extraction_window(session: &SessionSummary, batch: &[TranscriptTurn]) -> Window {
    let mut window = Window::new(
        session.session_id.clone(),
        session.agent_product.clone(),
        session.workspace_path.clone(),
    );
    window.append(batch.iter().filter_map(|turn| {
        if turn.role == "user" {
            adapters::user_keyword_text(&turn.text).map(|text| (text, true))
        } else {
            Some((turn.text.clone(), false))
        }
    }));
    window
}

fn estimate_annotations(
    state: &AppState,
    model: &LlmClient,
    sessions: &[SessionSummary],
) -> Estimate {
    let mut estimate = Estimate {
        chunks: Some(0),
        repeated_prefix_tokens: Some(0),
        ..Default::default()
    };
    let prompt = extraction_prompt(model);
    let revision = model.prompt_source().read().annotation_revision();
    let mut input = 0u64;
    for session in sessions {
        let remaining = local_source(state, &session.session_id).and_then(|(adapter, path)| {
            let mut turns = adapters::read_transcript(&adapter, &path, &session.session_id).ok()?;
            turns.retain(|turn| matches!(turn.role.as_str(), "user" | "assistant"));
            let checkpoint = checkpoint_path(&session.session_id, revision.as_deref());
            let (processed, _) = resume_at(&checkpoint, &turns).unwrap_or_default();
            Some((processed, turns))
        });
        let Some((processed, turns)) = remaining else {
            estimate.skipped += 1;
            continue;
        };
        let count_before = estimate.requests_max;
        for batch in turns[processed..].chunks(MAX_CHUNKS) {
            let (requests, tokens, chunks) =
                estimate_extraction(&prompt, &extraction_window(session, batch));
            estimate.requests_max += requests;
            input = input.saturating_add(tokens);
            estimate.chunks = estimate.chunks.map(|total| total + chunks);
        }
        if estimate.requests_max == count_before {
            estimate.skipped += 1;
        } else {
            estimate.sessions += 1;
        }
    }
    estimate.requests_min = estimate.requests_max;
    estimate.estimated_input_tokens_min = input;
    estimate.estimated_input_tokens_max = input;
    estimate.repeated_prefix_tokens =
        Some((prompt.len() as u64).saturating_mul(estimate.requests_max));
    estimate
}

pub(super) fn request_stop(jobs: &Jobs) -> Option<bool> {
    let mut job = jobs.0.lock().ok()?;
    if let Some(flag) = &job.keep_running {
        flag.store(false, Ordering::Relaxed);
        job.status.stopping = true;
    }
    Some(job.status.stopping)
}

async fn stop(Extension(jobs): Extension<Jobs>) -> Api<Json<Value>> {
    let stopping = request_stop(&jobs).ok_or_else(unavailable)?;
    Ok(Json(json!({ "stopping": stopping })))
}

fn check_target(state: &AppState, target: &SessionOrganizationTarget) -> Api<()> {
    let id = target.session_id.trim();
    if id.is_empty()
        || id.len() > 2048
        || id != target.session_id
        || target
            .workspace_path
            .as_ref()
            .is_some_and(|path| path.len() > 2048 || path.trim().is_empty())
    {
        return Err((StatusCode::BAD_REQUEST, "Specify exactly one valid session"));
    }
    let detail = state
        .store
        .get_session_detail(id)
        .map_err(|_| unavailable())?
        .ok_or((StatusCode::NOT_FOUND, "Conversation not found"))?;
    if let Some(expected) = workspace_hash(target.workspace_path.as_deref()) {
        if workspace_hash(detail.session.workspace_path.as_deref()).as_deref()
            != Some(expected.as_str())
        {
            return Err((
                StatusCode::NOT_FOUND,
                "Conversation belongs to another project",
            ));
        }
    }
    Ok(())
}

async fn save_agent_annotation(
    State(state): State<AppState>,
    Json(request): Json<SaveSessionAnnotation>,
) -> Api<Json<Value>> {
    if !request.confirm {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm the annotation with the user before saving",
        ));
    }
    check_target(&state, &request.target)?;
    let id = request.target.session_id;
    if local_source(&state, &id).is_some_and(|(adapter, _)| adapter == "claude-history") {
        return Err((
            StatusCode::NOT_FOUND,
            "A full source transcript is required for turn annotations",
        ));
    }
    super::annotate_turn(
        State(state),
        axum::extract::Path(id),
        Json(super::AnnotateTurnRequest {
            turn_index: request.turn_index,
            text: request.text,
            source_signature: request.source_signature,
        }),
    )
    .await
}

async fn save_agent_wiki(
    State(state): State<AppState>,
    Json(request): Json<SaveSessionWiki>,
) -> Result<Json<Value>, (StatusCode, String)> {
    if !request.confirm {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm the Wiki draft with the user before saving".into(),
        ));
    }
    check_target(&state, &request.target)
        .map_err(|(status, message)| (status, message.to_owned()))?;
    crate::wiki::editor::create_session_wiki(&state, request.target.session_id, request.content)
        .await
}

async fn session_status(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Query(target): Query<SessionOrganizationTarget>,
) -> Api<Json<SessionStatus>> {
    check_target(&state, &target)?;
    let slug = session_wiki_slug(&target.session_id);
    let (wiki_slug, deleted_wiki_slug) = match state
        .store
        .wiki_row(&slug, true)
        .map_err(|_| unavailable())?
    {
        Some(wiki) if wiki.rel_path.starts_with(".amem-trash/") => (None, Some(wiki.slug)),
        Some(wiki) => (Some(wiki.slug), None),
        None => (None, None),
    };
    let progress = jobs.0.lock().map_err(|_| unavailable())?.status.clone();
    let busy = progress.running;
    let job =
        (progress.session_id.as_deref() == Some(target.session_id.as_str())).then_some(progress);
    Ok(Json(SessionStatus {
        job,
        busy,
        model_ready: state.llm.is_configured(),
        wiki_slug,
        deleted_wiki_slug,
    }))
}

async fn session_start(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(request): Json<SessionOrganizationRequest>,
) -> Api<(StatusCode, Json<Value>)> {
    check_target(&state, &request.target)?;
    if !request.confirm && !request.dry_run {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm model usage for this conversation",
        ));
    }
    let session_id = request.target.session_id;
    if request.action == SessionOrganizationAction::Annotations {
        return start_annotation(
            state,
            jobs,
            Request {
                session_id: Some(session_id),
                confirm_all: false,
                dry_run: request.dry_run,
                max_input_tokens_budget: request.max_input_tokens_budget,
            },
            None,
        )
        .await;
    }
    if !state.llm.is_configured() {
        return Err((
            StatusCode::PRECONDITION_FAILED,
            "Enable a language model in settings",
        ));
    }
    let budget = input_budget(request.max_input_tokens_budget, DEFAULT_INPUT_BUDGET)?;
    if request.dry_run {
        let preview = crate::wiki::distiller::estimate_session_wiki(
            &state.cfg,
            &state.store,
            &state.llm,
            &session_id,
        )
        .map_err(|_| unavailable())?;
        let count = u64::from(preview > 0);
        let result = Estimate {
            sessions: usize::from(count > 0),
            requests_min: count,
            requests_max: count,
            estimated_input_tokens_min: preview,
            estimated_input_tokens_max: preview,
            ..Default::default()
        };
        return Ok((
            StatusCode::OK,
            Json(
                serde_json::to_value(result.preview(&state.llm, budget))
                    .map_err(|_| unavailable())?,
            ),
        ));
    }
    {
        let mut job = jobs.0.lock().map_err(|_| unavailable())?;
        if job.status.running {
            return Err((StatusCode::CONFLICT, "Another organization job is running"));
        }
        job.status = Progress {
            action: SessionOrganizationAction::Wiki,
            running: true,
            session_id: Some(session_id.clone()),
            total: 1,
            ..Progress::default()
        };
    }
    tokio::spawn(with_llm_budget(
        Some(budget),
        run_session_wiki(state, jobs, session_id),
    ));
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

async fn run_session_wiki(state: AppState, jobs: Jobs, session_id: String) {
    let (outcome, notes) =
        match organize_session_wiki(&state.cfg, &state.store, &state.llm, &session_id).await {
            Ok(result) => (result.outcome, result.notes),
            Err(error) if error.to_string().contains(INPUT_BUDGET_REACHED) => ("budget_paused", 0),
            Err(error) => {
                tracing::warn!(%error, "Session Wiki job failed");
                ("failed", 0)
            }
        };
    if outcome == "completed" || outcome == "up_to_date" {
        if let Err(error) = reload_graph_async(&state).await {
            tracing::warn!(%error, "Graph refresh deferred to next read");
        }
        state
            .telemetry
            .publish("session_updated", json!({ "session_id": session_id }));
        state
            .telemetry
            .publish("wiki_distilled", json!({ "session_id": session_id }));
    }
    let mut job = jobs.0.lock().expect("organization lock");
    job.status.running = false;
    job.status.completed = usize::from(outcome == "completed");
    job.status.memories = notes;
    job.status.outcome = Some(outcome);
    job.status.usage = task_llm_usage();
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct DreamSource {
    pub session_id: String,
    pub inserted: Vec<String>,
    pub completed: bool,
}

pub(super) struct DreamBatchResult {
    pub sources: Vec<DreamSource>,
    pub outcome: &'static str,
    pub error_code: Option<&'static str>,
    pub sessions_completed: usize,
    pub memories_added: usize,
    pub wikis_updated: usize,
    pub usage: Option<LlmUsage>,
}

pub(super) async fn run_dream_sessions(
    state: AppState,
    model: LlmClient,
    jobs: Jobs,
    sessions: Vec<SessionSummary>,
    budget: u64,
    organize_wiki: bool,
    checkpoint_root: Option<&Path>,
) -> Option<DreamBatchResult> {
    let keep_running = Arc::new(AtomicBool::new(true));
    {
        let mut job = jobs.0.lock().expect("annotation lock");
        if job.status.running {
            return None;
        }
        job.status = Progress {
            action: SessionOrganizationAction::Annotations,
            running: true,
            total: sessions.len(),
            ..Progress::default()
        };
        job.keep_running = Some(keep_running.clone());
    }
    let root = checkpoint_root
        .map(Path::to_path_buf)
        .unwrap_or_else(data_dir);
    let revision = model.prompt_source().read().annotation_revision();
    let result = with_llm_budget(Some(budget), async {
        let mut outcome = "completed";
        let mut error_code = None;
        let mut sessions_completed = 0usize;
        let mut wikis_updated = 0usize;
        let mut sources = Vec::new();
        for session in sessions {
            if !keep_running.load(Ordering::Relaxed) {
                break;
            }
            let Some((adapter, path)) = local_source(&state, &session.session_id) else {
                jobs.0.lock().expect("annotation lock").status.skipped += 1;
                continue;
            };
            let id = session.session_id.clone();
            let turns =
                tokio::task::spawn_blocking(move || adapters::read_transcript(&adapter, &path, &id))
                    .await;
            let Ok(Ok(mut turns)) = turns else {
                jobs.0.lock().expect("annotation lock").status.skipped += 1;
                continue;
            };
            turns.retain(|turn| matches!(turn.role.as_str(), "user" | "assistant"));
            if turns.is_empty() {
                jobs.0.lock().expect("annotation lock").status.skipped += 1;
                continue;
            }
            let before_memories = jobs.0.lock().expect("annotation lock").status.memories;
            let checkpoint = checkpoint_path_in(&root, &session.session_id, revision.as_deref());
            let (result, inserted) = crate::collector::memory_gate::with_insertions(annotate_session(
                &state,
                &model,
                &jobs,
                &keep_running,
                AnnotationSource {
                    session: &session,
                    turns: &turns,
                    checkpoint: &checkpoint,
                    scope: None,
                },
            )).await;
            sources.push(DreamSource {
                session_id: session.session_id.clone(),
                inserted,
                completed: result.is_ok() && keep_running.load(Ordering::Relaxed),
            });
            if let Err(error) = result {
                if keep_running.load(Ordering::Relaxed) {
                    tracing::warn!(%error, "dream annotation stopped");
                    if error.to_string().contains(INPUT_BUDGET_REACHED) {
                        outcome = "budget_paused";
                    } else {
                        outcome = "failed";
                        error_code = Some(annotation_error_code(&error));
                    }
                }
                break;
            }
            sessions_completed += 1;
            jobs.0.lock().expect("annotation lock").status.completed += 1;
            state.telemetry.publish(
                "session_updated",
                serde_json::json!({ "session_id": session.session_id }),
            );
            let after_memories = jobs.0.lock().expect("annotation lock").status.memories;
            if organize_wiki
                && after_memories > before_memories
                && !input_budget_denied()
                && keep_running.load(Ordering::Relaxed)
            {
                let wiki_model = if state.llm.is_configured() {
                    state.llm.as_ref()
                } else {
                    &model
                };
                match organize_session_wiki(&state.cfg, &state.store, wiki_model, &session.session_id)
                    .await
                {
                    Ok(wiki) if wiki.outcome == "completed" => {
                        wikis_updated += 1;
                        state
                            .telemetry
                            .publish("wiki_distilled", json!({ "session_id": session.session_id }));
                    }
                    Ok(_) => {}
                    Err(error) if error.to_string().contains(INPUT_BUDGET_REACHED) => {
                        outcome = "budget_paused";
                        break;
                    }
                    Err(error) => {
                        tracing::warn!(%error, session_id = %session.session_id, "dream wiki update skipped");
                    }
                }
            }
        }
        if !keep_running.load(Ordering::Relaxed) {
            outcome = "stopped";
        }
        // Include completed writes even if a later chunk failed or was stopped.
        let memories_added = sources.iter().map(|source| source.inserted.len()).sum::<usize>();
        if memories_added > 0 || wikis_updated > 0 {
            if let Err(error) = reload_graph_async(&state).await {
                tracing::warn!(%error, "Graph refresh deferred to next read");
            }
        }
        let usage = task_llm_usage();
        let mut job = jobs.0.lock().expect("annotation lock");
        job.keep_running = None;
        job.status.running = false;
        job.status.stopping = false;
        job.status.outcome = Some(outcome);
        job.status.usage = usage;
        if outcome == "failed" {
            job.status.error_code = error_code;
        }
        DreamBatchResult {
            sources,
            outcome,
            error_code,
            sessions_completed,
            memories_added,
            wikis_updated,
            usage,
        }
    })
    .await;
    Some(result)
}

async fn run(
    state: AppState,
    model: LlmClient,
    sessions: Vec<(SessionSummary, Option<sample::Scope>)>,
    jobs: Jobs,
    keep_running: Arc<AtomicBool>,
) {
    let revision = model.prompt_source().read().annotation_revision();
    let mut outcome = "completed";
    let mut error_code = None;
    for (session, scope) in sessions {
        if !keep_running.load(Ordering::Relaxed) {
            break;
        }
        let Some((adapter, path)) = local_source(&state, &session.session_id) else {
            jobs.0.lock().expect("annotation lock").status.skipped += 1;
            continue;
        };
        let id = session.session_id.clone();
        let turns =
            tokio::task::spawn_blocking(move || adapters::read_transcript(&adapter, &path, &id))
                .await;
        let Ok(Ok(mut turns)) = turns else {
            jobs.0.lock().expect("annotation lock").status.skipped += 1;
            continue;
        };
        turns.retain(|turn| matches!(turn.role.as_str(), "user" | "assistant"));
        if turns.is_empty() {
            jobs.0.lock().expect("annotation lock").status.skipped += 1;
            continue;
        }
        let checkpoint = checkpoint_path(&session.session_id, revision.as_deref());
        if let Err(error) = annotate_session(
            &state,
            &model,
            &jobs,
            &keep_running,
            AnnotationSource {
                session: &session,
                turns: &turns,
                checkpoint: &checkpoint,
                scope: scope.as_ref(),
            },
        )
        .await
        {
            if keep_running.load(Ordering::Relaxed) {
                tracing::warn!(%error, "manual annotation stopped");
                if error.to_string().contains(INPUT_BUDGET_REACHED) {
                    outcome = "budget_paused";
                } else {
                    outcome = "failed";
                    error_code = Some(annotation_error_code(&error));
                }
            }
            break;
        }
        jobs.0.lock().expect("annotation lock").status.completed += 1;
        state.telemetry.publish(
            "session_updated",
            serde_json::json!({ "session_id": session.session_id }),
        );
    }
    if !keep_running.load(Ordering::Relaxed) {
        outcome = "stopped";
    }
    let added = jobs.0.lock().expect("annotation lock").status.memories;
    if added > 0 {
        if let Err(error) = reload_graph_async(&state).await {
            tracing::warn!(%error, "Graph refresh deferred to next read");
        }
    }
    let mut job = jobs.0.lock().expect("annotation lock");
    job.keep_running = None;
    job.status.running = false;
    job.status.stopping = false;
    job.status.outcome = Some(outcome);
    job.status.usage = task_llm_usage();
    if outcome == "failed" {
        job.status.error_code = error_code;
    }
}

fn annotation_error_code(error: &anyhow::Error) -> &'static str {
    for cause in error.chain() {
        let message = cause.to_string();
        if message.starts_with("LLM_TIMEOUT:") {
            return "model_timeout";
        }
        if let Some((_, status)) = message
            .strip_prefix("LLM_HTTP_STATUS:")
            .and_then(|message| message.rsplit_once(" status="))
        {
            return match status {
                "401" | "403" => "model_auth",
                "429" => "model_rate_limit",
                _ => "model_http",
            };
        }
    }
    "annotation_failed"
}

fn extend_prefix(prefix: &mut Sha256, turns: &[TranscriptTurn]) {
    for turn in turns {
        prefix.update((turn.role.len() as u64).to_le_bytes());
        prefix.update(turn.role.as_bytes());
        prefix.update((turn.text.len() as u64).to_le_bytes());
        prefix.update(turn.text.as_bytes());
    }
}

fn resume_at(path: &Path, turns: &[TranscriptTurn]) -> Result<(usize, Sha256)> {
    let checkpoint: Checkpoint = match File::open(path) {
        Ok(file) => serde_json::from_reader(file)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok((0, Sha256::new()))
        }
        Err(error) => return Err(error.into()),
    };
    if let Some(processed) = turns.get(..checkpoint.turns) {
        let mut prefix = Sha256::new();
        extend_prefix(&mut prefix, processed);
        if hex::encode(prefix.clone().finalize()) == checkpoint.prefix {
            return Ok((checkpoint.turns, prefix));
        }
    }
    Ok((0, Sha256::new()))
}

fn save_checkpoint(path: &Path, turns: usize, prefix: &Sha256) -> Result<()> {
    let directory = path.parent().expect("checkpoint directory");
    fs::create_dir_all(directory)?;
    let temp = directory.join(format!(".{}.tmp", ulid::Ulid::new()));
    let result = (|| {
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        serde_json::to_writer(
            &mut file,
            &Checkpoint {
                turns,
                prefix: hex::encode(prefix.clone().finalize()),
            },
        )?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

struct AnnotationSource<'a> {
    session: &'a SessionSummary,
    turns: &'a [TranscriptTurn],
    checkpoint: &'a Path,
    scope: Option<&'a sample::Scope>,
}

async fn annotate_session(
    state: &AppState,
    model: &LlmClient,
    jobs: &Jobs,
    keep_running: &AtomicBool,
    source: AnnotationSource<'_>,
) -> Result<()> {
    let AnnotationSource {
        session,
        turns,
        checkpoint,
        scope,
    } = source;
    let (mut processed, mut prefix) = resume_at(checkpoint, turns)?;
    let turns = if let Some(scope) = scope {
        ensure!(
            scope.matches(processed, prefix.clone(), turns),
            "Sample changed since preview"
        );
        &turns[..scope.end]
    } else {
        turns
    };
    for batch in turns[processed..].chunks(MAX_CHUNKS) {
        ensure!(keep_running.load(Ordering::Relaxed), "annotation stopped");
        let window = extraction_window(session, batch);
        jobs.0.lock().expect("annotation lock").status.batches += 1;
        let count = match process(model, &state.embedder, &state.store, &window, None).await {
            Err(error)
                if keep_running.load(Ordering::Relaxed)
                    && (annotation_error_code(&error) == "model_timeout"
                        || error.to_string().rsplit_once(" status=").is_some_and(
                            |(message, status)| {
                                message.starts_with("LLM_HTTP_STATUS:") && status.starts_with('5')
                            },
                        )
                        || error.to_string().starts_with("LLM_INVALID_RESPONSE:")
                        || error.downcast_ref::<serde_json::Error>().is_some()) =>
            {
                // The failed batch has no checkpoint yet. Allow one retry through the same budget and cache.
                process(model, &state.embedder, &state.store, &window, None).await?
            }
            result => result?,
        };
        {
            let mut job = jobs.0.lock().expect("annotation lock");
            job.status.memories += count;
            job.status.usage = task_llm_usage();
        }
        processed += batch.len();
        extend_prefix(&mut prefix, batch);
        save_checkpoint(checkpoint, processed, &prefix)?;
        ensure!(!input_budget_denied(), INPUT_BUDGET_REACHED);
    }
    Ok(())
}
