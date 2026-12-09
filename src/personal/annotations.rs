use super::{local_source, Api};
use crate::collector::{
    adapters::{self, TranscriptTurn},
    extractor::{process, Window, MAX_CHUNKS},
};
use crate::config::{data_dir, sha256_hex, workspace_hash};
use crate::daemon::server::AppState;
use crate::embedding::openai_compat::LlmClient;
use crate::engine::graph::NeuronGraph;
use crate::prompts::PromptSource;
use crate::protocol::types::{SessionOrganizationAction, SessionOrganizationRequest, SessionOrganizationTarget, SessionSummary, SESSION_ORGANIZATION_PATH};
use crate::wiki::{distiller::organize_session_wiki, parser::session_wiki_slug};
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
        .route(SESSION_ORGANIZATION_PATH, get(session_status).post(session_start))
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
    start_annotation(state, jobs, request)
}

fn start_annotation(state: AppState, jobs: Jobs, request: Request) -> Api<(StatusCode, Json<Value>)> {
    if request
        .session_id
        .as_deref()
        .is_some_and(|id| id.is_empty() || id.len() > 2048)
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid session"));
    }
    if request.session_id.is_none() && !request.confirm_all {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm full-library model usage first",
        ));
    }
    let sessions = state
        .store
        .annotation_sessions(request.session_id.as_deref())
        .map_err(|_| unavailable())?;
    if sessions.is_empty()
        || request
            .session_id
            .as_deref()
            .is_some_and(|id| local_source(&state, id).is_none())
    {
        return Err((StatusCode::NOT_FOUND, "No local transcript to annotate"));
    }
    let mut config = state.cfg.clone();
    let extraction = config.collector.extraction_llm.get_or_insert_with(|| config.llm.clone());
    extraction.timeout_ms = extraction.timeout_ms.max(90_000);
    let model = LlmClient::for_confirmed_extraction(&config)
        .ok()
        .filter(LlmClient::can_extract_sessions)
        .ok_or((
            StatusCode::PRECONDITION_FAILED,
            "Enable a local or HTTPS language model first",
        ))?
        .with_prompts(PromptSource::new(state.llm.prompt_source().read()));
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
    tokio::spawn(run(state, model, sessions, jobs, keep_running));
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

async fn stop(Extension(jobs): Extension<Jobs>) -> Api<Json<Value>> {
    let mut job = jobs.0.lock().map_err(|_| unavailable())?;
    if let Some(flag) = &job.keep_running {
        flag.store(false, Ordering::Relaxed);
        job.status.stopping = true;
    }
    Ok(Json(json!({ "stopping": job.status.stopping })))
}

fn check_target(state: &AppState, target: &SessionOrganizationTarget) -> Api<()> {
    let id = target.session_id.trim();
    if id.is_empty() || id.len() > 2048 || id != target.session_id
        || target.workspace_path.as_ref().is_some_and(|path| path.len() > 2048 || path.trim().is_empty()) {
        return Err((StatusCode::BAD_REQUEST, "Specify exactly one valid session"));
    }
    let detail = state.store.get_session_detail(id).map_err(|_| unavailable())?
        .ok_or((StatusCode::NOT_FOUND, "Conversation not found"))?;
    if let Some(expected) = workspace_hash(target.workspace_path.as_deref()) {
        if workspace_hash(detail.session.workspace_path.as_deref()).as_deref() != Some(expected.as_str()) {
            return Err((StatusCode::NOT_FOUND, "Conversation belongs to another project"));
        }
    }
    Ok(())
}

async fn session_status(
    State(state): State<AppState>, Extension(jobs): Extension<Jobs>, Query(target): Query<SessionOrganizationTarget>,
) -> Api<Json<SessionStatus>> {
    check_target(&state, &target)?;
    let slug = session_wiki_slug(&target.session_id);
    let (wiki_slug, deleted_wiki_slug) = match state.store.wiki_row(&slug, true).map_err(|_| unavailable())? {
        Some(wiki) if wiki.rel_path.starts_with(".amem-trash/") => (None, Some(wiki.slug)),
        Some(wiki) => (Some(wiki.slug), None),
        None => (None, None),
    };
    let progress = jobs.0.lock().map_err(|_| unavailable())?.status.clone();
    let busy = progress.running;
    let job = (progress.session_id.as_deref() == Some(target.session_id.as_str())).then_some(progress);
    Ok(Json(SessionStatus { job, busy, model_ready: state.llm.is_configured(), wiki_slug, deleted_wiki_slug }))
}

async fn session_start(
    State(state): State<AppState>, Extension(jobs): Extension<Jobs>, Json(request): Json<SessionOrganizationRequest>,
) -> Api<(StatusCode, Json<Value>)> {
    check_target(&state, &request.target)?;
    if !request.confirm {
        return Err((StatusCode::PRECONDITION_REQUIRED, "Confirm model usage for this conversation"));
    }
    let session_id = request.target.session_id;
    if request.action == SessionOrganizationAction::Annotations {
        return start_annotation(state, jobs, Request { session_id: Some(session_id), confirm_all: false });
    }
    if !state.llm.is_configured() {
        return Err((StatusCode::PRECONDITION_FAILED, "Enable a language model in settings"));
    }
    {
        let mut job = jobs.0.lock().map_err(|_| unavailable())?;
        if job.status.running {
            return Err((StatusCode::CONFLICT, "Another organization job is running"));
        }
        job.status = Progress { action: SessionOrganizationAction::Wiki, running: true,
            session_id: Some(session_id.clone()), total: 1, ..Progress::default() };
    }
    tokio::spawn(run_session_wiki(state, jobs, session_id));
    Ok((StatusCode::ACCEPTED, Json(json!({ "started": true }))))
}

async fn run_session_wiki(state: AppState, jobs: Jobs, session_id: String) {
    let (outcome, notes) = match organize_session_wiki(&state.cfg, &state.store, &state.llm, &session_id).await {
        Ok(result) => (result.outcome, result.notes),
        Err(error) => {
            tracing::warn!(%error, "Session Wiki job failed");
            ("failed", 0)
        }
    };
    if outcome == "completed" || outcome == "up_to_date" {
        if let Ok(snapshot) = state.store.load_graph_snapshot(state.embedder.index()) {
            *state.graph.write().expect("graph write lock") = NeuronGraph::from_snapshot(snapshot);
        }
        state.telemetry.publish("session_updated", json!({ "session_id": session_id }));
        state.telemetry.publish("wiki_distilled", json!({ "session_id": session_id }));
    }
    let mut job = jobs.0.lock().expect("organization lock");
    job.status.running = false;
    job.status.completed = usize::from(outcome == "completed");
    job.status.memories = notes;
    job.status.outcome = Some(outcome);
}

async fn run(
    state: AppState,
    model: LlmClient,
    sessions: Vec<SessionSummary>,
    jobs: Jobs,
    keep_running: Arc<AtomicBool>,
) {
    let directory = data_dir().join("annotation-checkpoints");
    let revision = model.prompt_source().read().annotation_revision();
    let mut outcome = "completed";
    let mut error_code = None;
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
        let fingerprint = match &revision {
            Some(revision) => sha256_hex(&format!("{revision}:{}", session.session_id)),
            None => sha256_hex(&session.session_id),
        };
        let checkpoint = directory.join(format!("{fingerprint}.json"));
        if let Err(error) = annotate_session(
            &state,
            &model,
            &jobs,
            &keep_running,
            &session,
            &turns,
            &checkpoint,
        )
        .await
        {
            if keep_running.load(Ordering::Relaxed) {
                tracing::warn!(%error, "manual annotation stopped");
                outcome = "failed";
                error_code = Some(annotation_error_code(&error));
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
        if let Ok(snapshot) = state.store.load_graph_snapshot(state.embedder.index()) {
            *state.graph.write().expect("graph write lock") = NeuronGraph::from_snapshot(snapshot);
        }
    }
    let mut job = jobs.0.lock().expect("annotation lock");
    job.keep_running = None;
    job.status.running = false;
    job.status.stopping = false;
    job.status.outcome = Some(outcome);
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
        if let Some((_, status)) = message.strip_prefix("LLM_HTTP_STATUS:").and_then(|message| message.rsplit_once(" status=")) {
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

async fn annotate_session(
    state: &AppState,
    model: &LlmClient,
    jobs: &Jobs,
    keep_running: &AtomicBool,
    session: &SessionSummary,
    turns: &[TranscriptTurn],
    checkpoint: &Path,
) -> Result<()> {
    let (mut processed, mut prefix) = resume_at(checkpoint, turns)?;
    for batch in turns[processed..].chunks(MAX_CHUNKS) {
        ensure!(keep_running.load(Ordering::Relaxed), "annotation stopped");
        let mut window = Window::new(
            session.session_id.clone(),
            session.agent_product.clone(),
            session.workspace_path.clone(),
        );
        window.append(batch.iter().map(|turn| turn.text.clone()).collect());
        jobs.0.lock().expect("annotation lock").status.batches += 1;
        let count = process(model, &state.embedder, &state.store, &window, None).await?;
        jobs.0.lock().expect("annotation lock").status.memories += count;
        processed += batch.len();
        extend_prefix(&mut prefix, batch);
        save_checkpoint(checkpoint, processed, &prefix)?;
    }
    Ok(())
}
