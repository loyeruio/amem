#[cfg(test)]
#[path = "capacity.rs"]
mod capacity;
use crate::collector::extractor::{process, Window};
use crate::collector::watcher::{queue_depth, spawn_passive_collector};
use crate::config::{db_path, load_or_create_token, now_ts, AppConfig};
use crate::daemon::desk;
use crate::daemon::telemetry::{graph_snapshot, wiki_graph, TelemetryEvent, TelemetryHub};
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::embedding::reranker::RerankerClient;
use crate::engine::compressor::{
    build_compact_code, extract_fallback_keywords, format_compact_line, is_valuable_signal,
};
use crate::engine::consolidator::{
    embed_pending_cues, run_consolidation, run_consolidation_with_progress,
};
use crate::engine::graph::refresh;
use crate::engine::graph::NeuronGraph;
use crate::engine::preferences::PreferenceTopic;
use crate::engine::spreading::{duplex_recall, DecisionPass, RecallResources};
use crate::hub::edge::{self, EdgeLink};
use crate::protocol::types::*;
use crate::quality::{omit_context, redact};
use crate::storage::overview::PassageQuery;
use crate::storage::sqlite::bounded::View;
use crate::storage::sqlite::{MemoryInput, SqliteStore};
use crate::wiki::parser::extract_section;
use crate::wiki::watcher::{spawn_wiki_watcher, sync_wiki_directory};
use anyhow::Result;
use axum::extract::{Path as AxumPath, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{body::Bytes, Extension, Json, Router};
use serde::Deserialize;
use std::collections::HashSet;
use std::convert::Infallible;
use std::fs;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_stream::wrappers::{BroadcastStream, LinesStream};
use tokio_stream::StreamExt;
use tracing::{info, warn};

#[derive(Clone)]
pub struct AppState {
    pub cfg: AppConfig,
    pub token: String,
    pub store: SqliteStore,
    pub graph: Arc<RwLock<NeuronGraph>>,
    pub embedder: Arc<EmbeddingClient>,
    pub reranker: Arc<RerankerClient>,
    pub decision: Arc<crate::embedding::decision::DecisionClient>,
    pub llm: Arc<LlmClient>,
    pub telemetry: TelemetryHub,
}

pub async fn run_daemon(cfg: AppConfig) -> Result<()> {
    run_local(cfg, None, None).await
}

async fn maintain_personal_search_index(state: AppState) {
    if !state.embedder.is_configured() {
        return;
    }
    loop {
        let delay = match embed_pending_cues(&state.store, &state.graph, &state.embedder, 24).await
        {
            Ok(count) if count > 0 => Duration::from_millis(400),
            Ok(_)
                if state
                    .store
                    .take_pending_cues(1, state.embedder.index())
                    .is_ok_and(|pending| !pending.is_empty()) =>
            {
                Duration::from_secs(8)
            }
            Ok(_) => Duration::from_secs(90),
            Err(error) => {
                warn!(%error, "personal cue indexing postponed");
                Duration::from_secs(90)
            }
        };
        tokio::time::sleep(delay).await;
    }
}

pub(crate) async fn run_local(
    cfg: AppConfig,
    link: Option<EdgeLink>,
    personal: Option<crate::personal::Runtime>,
) -> Result<()> {
    // Reject a duplicate start before spawning collectors or starting replication.
    let addr = format!("{}:{}", cfg.daemon.host, cfg.daemon.port);
    let listener =
        tokio::net::TcpListener::bind((cfg.daemon.host.as_str(), cfg.daemon.port)).await?;
    let token = load_or_create_token()?;
    let mut store = SqliteStore::open(&db_path())?;
    if let Some(runtime) = &personal {
        store.projects = runtime.project_index();
        store.roles.seed(&cfg);
        store.evidence_dir = Some(db_path().with_extension("evidence"));
    }
    let sync = link
        .map(|link| edge::setup(&link).map(|(replication, allowed)| (link, replication, allowed)))
        .transpose()?;
    let embedder = Arc::new(EmbeddingClient::new(cfg.embedding.clone()));
    let reranker = Arc::new(RerankerClient::new(cfg.reranker.clone()));
    let prompts = personal
        .as_ref()
        .map(|runtime| runtime.prompts.clone())
        .unwrap_or_default();
    let llm = Arc::new(LlmClient::new(cfg.llm.clone()).with_prompts(prompts.clone()));
    let initial_snap = store.load_graph_snapshot(embedder.index())?;
    let graph = Arc::new(RwLock::new(NeuronGraph::from_snapshot(initial_snap)));

    // Initial Wiki directory sync on boot
    let synced = sync_wiki_directory(&cfg, &store, &graph)?;
    info!("initial wiki sync completed ({} pages updated)", synced);

    let state = AppState {
        cfg: cfg.clone(),
        token,
        store: store.clone(),
        graph: graph.clone(),
        embedder: embedder.clone(),
        reranker: reranker.clone(),
        decision: Arc::new(crate::embedding::decision::DecisionClient::new(
            cfg.decision.clone(),
        )),
        llm: llm.clone(),
        telemetry: TelemetryHub::default(),
    };

    // Spawn background observers (Wiki watcher + Passive Agent Log Collector)
    spawn_wiki_watcher(cfg.clone(), store.clone(), graph.clone());
    let collector_policy = sync.as_ref().map(|(_, _, allowed)| allowed.clone());
    spawn_passive_collector(
        cfg.clone(),
        store.clone(),
        graph.clone(),
        collector_policy,
        state.telemetry.clone(),
        personal.is_some(),
        prompts,
    );
    if let Some((link, replication, allowed)) = sync {
        tokio::spawn(edge::sync(link, replication, allowed, state.clone()));
    }

    // Personal search keeps its vector index up to date independently of Wiki organization.
    let bg_state = state.clone();
    let personal_mode = personal.is_some();
    tokio::spawn(async move {
        if personal_mode {
            return maintain_personal_search_index(bg_state).await;
        }
        let interval = Duration::from_secs(bg_state.cfg.daemon.compact_interval_secs.max(60));
        let mut tick = tokio::time::interval(interval);
        let mut ticks = 0u64;
        loop {
            tick.tick().await;
            ticks += 1;
            let do_distill = ticks.is_multiple_of(4);
            if let Ok(result) = run_consolidation(
                &bg_state.cfg,
                &bg_state.store,
                &bg_state.graph,
                &bg_state.embedder,
                &bg_state.llm,
                ConsolidateRequest {
                    compact: true,
                    distill: do_distill,
                },
            )
            .await
            {
                bg_state.telemetry.publish(
                    "consolidation",
                    serde_json::json!({"scheduled": true, "result": &result}),
                );
                if result.distilled_wikis > 0 {
                    bg_state.telemetry.publish(
                        "wiki_distilled",
                        serde_json::json!({"scheduled": true, "distilled_wikis": result.distilled_wikis}),
                    );
                }
            }
        }
    });

    let app = Router::new()
        .route("/v1/health", get(handle_health))
        .route("/v1/recall", post(handle_recall))
        .route("/v1/recall/traces", get(handle_recall_traces))
        .route("/v1/graph/trace/latest", get(handle_latest_trace))
        .route("/v1/graph/snapshot", get(handle_graph_snapshot))
        .route("/v1/wiki/graph", get(handle_wiki_graph))
        .route("/v1/events/stream", get(handle_event_stream))
        .route("/v1/pi/rpc", post(handle_pi_rpc))
        .route("/v1/pi/sessions", get(handle_pi_sessions))
        .route("/v1/chat", post(desk::chat))
        .route("/v1/memory/history/:id", get(desk::history))
        .route("/v1/remember", post(handle_remember))
        .route(
            "/v1/memories/:id",
            get(handle_editable_memory)
                .patch(handle_update_memory)
                .delete(handle_delete_memory),
        )
        .route("/v1/reinforce", post(handle_reinforce))
        .route("/v1/sessions", get(handle_list_sessions))
        .route("/v1/sessions/:id", get(handle_peek_session))
        .route("/v1/sessions/:id/turns", get(super::transcript::read))
        .route("/v1/wiki", get(handle_list_wikis))
        .route("/v1/wiki/sync", post(handle_sync_wiki))
        .route("/v1/wiki-library", get(super::wiki_browser::library))
        .route("/v1/wiki-document", get(super::wiki_browser::document))
        .route(
            "/v1/wiki/*slug",
            get(handle_read_wiki)
                .patch(crate::wiki::editor::update)
                .delete(crate::wiki::editor::delete),
        )
        .route("/v1/consolidate", post(handle_consolidate))
        .route("/v1/ingest/hook", post(handle_hook_ingest));

    info!("amem daemon listening on http://{}", addr);
    if let Some(runtime) = personal {
        crate::personal::dream::spawn_loop(state.clone(), runtime.clone());
        let socket = listener.local_addr()?;
        let app = app
            .route(
                "/v1/personal/project-context",
                post(super::project_context::context),
            )
            .route(
                "/v1/personal/project-context/review",
                post(super::project_context::review),
            )
            .route(
                "/v1/personal/project-review",
                get(super::project_review::overview),
            )
            .route(
                "/v1/personal/project-review/import",
                post(crate::wiki::editor::import_topic),
            )
            .route(
                "/v1/personal/project-review/tasks",
                get(super::project_review::tasks),
            )
            .route("/v1/personal/evidence/:id", get(super::evidence::owner))
            .route("/v1/personal/evidence", post(super::evidence::agent))
            .route(
                "/v1/personal/source-report",
                get(crate::personal::source_report::read),
            )
            .route("/v1/memory/chain", get(crate::personal::overview))
            .route("/v1/memory/chain/:id", get(crate::personal::session))
            .route(
                "/v1/sessions/:id/transcript",
                get(crate::personal::transcript),
            )
            .route(
                "/v1/sessions/:id/annotations",
                post(crate::personal::annotate_turn),
            )
            .merge(crate::personal::annotations::routes())
            .merge(crate::personal::insights::routes())
            .merge(crate::personal::dream::routes())
            .with_state(state.clone())
            .merge(crate::personal::routes(runtime.clone()))
            .layer(Extension(runtime.annotations.clone()))
            .layer(Extension(runtime.insights.clone()))
            .layer(Extension(runtime.clone()))
            .layer(middleware::from_fn_with_state(
                crate::personal::Access::new(socket, state.token.clone()),
                crate::personal::guard,
            ));
        println!("Amem Personal  http://{socket}");
        tokio::select! {
            result = axum::serve(listener, app) => result?,
            _ = runtime.reload.notified() => {},
            result = tokio::signal::ctrl_c() => result?,
        }
    } else {
        let app = app
            .route("/v1/memory/chain", get(desk::overview))
            .route("/v1/memory/chain/:id", get(desk::session))
            .layer(middleware::from_fn_with_state(state.clone(), auth_guard))
            .with_state(state);
        axum::serve(listener, app).await?;
    }
    Ok(())
}

async fn handle_pi_sessions() -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)>
{
    let output = tokio::time::timeout(
        Duration::from_secs(8),
        Command::new("node")
            .arg("list-sessions.js")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("harness/pi"))
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| (StatusCode::GATEWAY_TIMEOUT, "Pi history timed out".into()))?
    .map_err(|error| internal_err(error.into()))?;
    if !output.status.success() {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "Pi history is unavailable".into(),
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map(Json)
        .map_err(|error| internal_err(error.into()))
}

async fn auth_guard(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> std::result::Result<Response, StatusCode> {
    let expected = format!("Bearer {}", state.token);
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(|v| v == expected)
        .unwrap_or(false);
    if !ok {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(next.run(req).await)
}

async fn handle_health(
    State(state): State<AppState>,
    personal: Option<Extension<crate::personal::annotations::Jobs>>,
) -> std::result::Result<Json<HealthResponse>, (StatusCode, String)> {
    let mut health = state.store.health_stats().map_err(internal_err)?;
    health.collector_sources = state
        .store
        .collector_source_health(&state.cfg.collector)
        .map_err(internal_err)?;
    if state.cfg.collector.enabled {
        health.collector_pending_windows = queue_depth(personal.is_some()).ok();
    }
    Ok(Json(health))
}

async fn handle_recall(
    State(state): State<AppState>,
    Json(req): Json<RecallRequest>,
) -> std::result::Result<Json<DuplexRecallResponse>, (StatusCode, String)> {
    if req.top_k == 0 {
        return Err((StatusCode::BAD_REQUEST, "top_k must be at least 1".into()));
    }
    let (response, _) = observed_recall(&state, &req).await.map_err(internal_err)?;
    Ok(Json(response))
}

pub(crate) async fn observed_recall(
    state: &AppState,
    req: &RecallRequest,
) -> Result<(DuplexRecallResponse, String)> {
    let started = Instant::now();
    let mut scoped = None;
    if req
        .workspace_path
        .as_deref()
        .is_none_or(|path| path.trim().is_empty())
    {
        if let Some(session) = req.session_id.as_deref() {
            if let Some(workspace) = state.store.session_workspace(session)? {
                scoped = Some(RecallRequest {
                    workspace_path: Some(workspace),
                    ..req.clone()
                });
            }
        }
    }
    let req = scoped.as_ref().unwrap_or(req);
    let observer = state.telemetry.begin_recall(req);
    let trace_id = observer.trace_id.clone();
    if let Some(outcome) = super::continuation::recall(state, req, trace_id.clone())? {
        observer.finish(outcome.trace);
        return Ok((outcome.response, trace_id));
    }
    if let Some((project, activity)) = desk::project_activity(
        state,
        &req.query,
        &[],
        req.workspace_path.as_deref(),
        req.session_id.as_deref(),
    )? {
        let sessions: Vec<_> = project
            .sessions
            .into_iter()
            .map(|item| {
                let mut session = item.session;
                session.mission = redact(super::continuation::task_mission(&session.mission))
                    .chars()
                    .take(360)
                    .collect();
                let progress = super::continuation::recorded_progress(&session.rolling_digest);
                session.rolling_digest = crate::quality::session_digest(progress)
                    .map(|text| text.chars().take(720).collect())
                    .or_else(|| {
                        item.latest_memory
                            .as_deref()
                            .and_then(crate::quality::session_digest)
                            .map(|text| {
                                format!(
                                    "关联的索引证据（会话进展摘要缺失）：{}",
                                    text.chars().take(400).collect::<String>()
                                )
                            })
                    })
                    .unwrap_or_default();
                session
            })
            .collect();
        let latency_ms = started.elapsed().as_millis() as u64;
        observer.finish(RecallTrace {
            trace_id: trace_id.clone(),
            created_at: now_ts(),
            query: req.query.clone(),
            source_agent: req.source_agent.clone(),
            session_id: req.session_id.clone(),
            workspace_path: req.workspace_path.clone(),
            latency_ms,
            degraded_mode: false,
            seeds: Vec::new(),
            waves: Vec::new(),
            rerank: Vec::new(),
            memory_hits: Vec::new(),
            wiki_hits: Vec::new(),
            continuity_sessions: sessions.clone(),
            continuation: None,
        });
        return Ok((
            DuplexRecallResponse {
                decision: None,
                memory_hits: Vec::new(),
                wiki_hits: Vec::new(),
                peer_sessions: Vec::new(),
                continuity_sessions: sessions,
                project_activity: Some(activity),
                session_excerpts: Vec::new(),
                progress_tail: None,
                continuation: None,
                latency_ms,
                degraded_mode: false,
            },
            trace_id,
        ));
    }
    let mut decision = DecisionPass::new(state.decision.clone());
    let mut outcome = duplex_recall(
        RecallResources {
            store: &state.store,
            graph: &state.graph,
            embedder: &state.embedder,
            reranker: &state.reranker,
            decision: &mut decision,
            cfg: &state.cfg.spreading,
        },
        req,
        trace_id.clone(),
        |stage| observer.report(stage),
    )
    .await?;
    let mut index_only = std::collections::HashMap::new();
    if req.include_session_excerpt {
        let plan = PassageQuery::new(&req.query);
        let workspace = req
            .workspace_path
            .as_deref()
            .filter(|path| !path.trim().is_empty());
        let purpose = crate::storage::overview::asks_purpose(&req.query);
        if !(workspace.is_some() && purpose) && (workspace.is_some() || req.session_id.is_none()) {
            outcome.response.session_excerpts =
                recall_session_excerpts(state, req, &plan, &outcome.response.memory_hits)?;
        }
        let mcp = req.source_agent == "mcp";
        let handoff = outcome.response.memory_hits.iter().any(|h| {
            h.triggered_by
                .iter()
                .any(|reason| reason == "project_handoff")
        });
        let compare = mcp && !handoff && plan.probes().is_some();
        if (outcome.response.session_excerpts.is_empty() || compare)
            && (workspace.is_some()
                || req.session_id.is_some()
                || mcp
                || req.source_agent == "observatory")
        {
            let exact_session = req.session_id.as_deref().filter(|_| workspace.is_none());
            let scope = state.store.projects.scope(workspace);
            let mut sources = Vec::new();
            for path in scope
                .paths
                .iter()
                .map(|s| Some(s.as_str()))
                .chain(workspace.is_none().then_some(None))
            {
                for (entry, turn, weight) in
                    state
                        .store
                        .source_passages(&req.query, &plan, path, exact_session)?
                {
                    if !scope.allows_path(entry.workspace_path.as_deref()) {
                        continue;
                    }
                    let Some(source) = super::transcript::local_source(state, &entry.session_id)
                    else {
                        continue;
                    };
                    sources.push((weight, entry, turn, source));
                }
            }
            // The per-scope result already accounts for revisions and adjacent
            // turns. Do not undo that ordering by re-scoring a shorter excerpt.
            sources.sort_by_key(|(score, ..)| std::cmp::Reverse(*score));
            if let Some(&(best, ..)) = sources.first() {
                let excerpts = &mut outcome.response.session_excerpts;
                // Only displace a cited digest when direct evidence is at least as strong.
                if excerpts
                    .iter()
                    .all(|s| plan.score(&s.rolling_digest) <= best)
                {
                    *excerpts = sources
                        .into_iter()
                        .take(4)
                        .map(|(_, mut entry, turn, (adapter, path))| {
                            if let Some(index) = turn.filter(|_| mcp) {
                                let verified = super::transcript::append_reply(
                                    &mut entry, index, &adapter, &path,
                                );
                                if !verified
                                    && req.query.trim().chars().count() >= 6
                                    && entry.rolling_digest.split_once("] ").is_some_and(
                                        |(_, text)| {
                                            text.trim().eq_ignore_ascii_case(req.query.trim())
                                                || (workspace.is_some()
                                                    && plan.dialogue_anchor(text)
                                                    && plan.score(text) >= 4)
                                        },
                                    )
                                {
                                    index_only.insert(
                                        entry.session_id.clone(),
                                        (entry.rolling_digest.clone(), index as i64),
                                    );
                                }
                            }
                            entry
                        })
                        .collect();
                }
                if plan.probes().is_some() && !purpose {
                    // Keep non-lexical evidence and explicit preferences. A common
                    // phrase alone should not outweigh several matching details.
                    let minimum = if compare {
                        best.min(12).div_ceil(2).max(1)
                    } else {
                        1
                    };
                    outcome.response.memory_hits.retain(|h| {
                        h.scope != "project"
                            || !h
                                .triggered_by
                                .iter()
                                .filter(|reason| {
                                    !matches!(
                                        reason.as_str(),
                                        "decision:context" | "decision:conflict"
                                    )
                                })
                                .map(String::as_str)
                                .eq(["lexical"])
                            || plan.score(&h.compact_line) >= minimum
                    });
                    outcome
                        .trace
                        .memory_hits
                        .clone_from(&outcome.response.memory_hits);
                }
            }
        }
    }
    if decision.available() {
        review_evidence(state, req, &mut outcome.response, &mut decision).await?;
        outcome
            .trace
            .memory_hits
            .clone_from(&outcome.response.memory_hits);
    }
    // Only attach unlabelled index context after model review and only if
    // the same local source anchor survived it unchanged.
    for entry in &mut outcome.response.session_excerpts {
        if let Some((anchor, turn)) = index_only.get(&entry.session_id) {
            if entry.rolling_digest != *anchor {
                continue;
            }
            let Some((_, question)) = anchor.split_once("] ") else {
                continue;
            };
            if let Some((number, next)) =
                state
                    .store
                    .indexed_followup(&entry.session_id, *turn, question)?
            {
                entry.rolling_digest.push_str(&format!(
                    "\n[turn {number}] indexed context (role unknown): {next}"
                ));
            }
        }
    }
    if crate::engine::preferences::profile_topics(&req.query).is_none() {
        record_recall(state, req, &outcome.response);
    }
    if super::continuation::seeks_later_evidence(&req.query) {
        if let Some(anchor) = outcome
            .response
            .memory_hits
            .iter()
            .find(|hit| hit.scope == "project")
        {
            let candidates = outcome
                .response
                .memory_hits
                .iter()
                .filter(|hit| hit.scope == "project")
                .take(12)
                .map(|hit| hit.memory_id.as_str())
                .collect::<Vec<_>>();
            outcome.response.progress_tail =
                state
                    .store
                    .progress_tail(&anchor.memory_id, &req.query, &candidates, now_ts())?;
        }
    }
    if req.include_session_excerpt
        || outcome.response.decision.is_some()
        || outcome.response.progress_tail.is_some()
    {
        outcome.response.latency_ms = started.elapsed().as_millis() as u64;
        outcome.trace.latency_ms = outcome.response.latency_ms;
    }
    observer.finish(outcome.trace);
    Ok((outcome.response, trace_id))
}

async fn review_evidence(
    state: &AppState,
    req: &RecallRequest,
    response: &mut DuplexRecallResponse,
    decision: &mut DecisionPass,
) -> Result<()> {
    let mut additional = Vec::new();
    if req.include_session_excerpt {
        let scope = state.store.projects.scope(req.workspace_path.as_deref());
        let plan = PassageQuery::new(&req.query);
        // Without a workspace, only an explicitly global search may
        // consider other sessions. Never widen a session-only request.
        let global = req.workspace_path.is_none() && req.session_id.is_none();
        for path in scope
            .paths
            .iter()
            .map(|s| Some(s.as_str()))
            .chain(global.then_some(None))
        {
            if !decision.available() || additional.len() >= 8 {
                break;
            }
            if let Ok(passages) = state.store.decision_passages(&plan, path) {
                additional.extend(
                    passages
                        .into_iter()
                        .filter(|entry| {
                            scope.allows_path(entry.workspace_path.as_deref())
                                && super::transcript::local_source(state, &entry.session_id)
                                    .is_some()
                        })
                        .take(8 - additional.len()),
                );
            }
        }
    }

    response.decision = decision
        .review(
            &state.store,
            req,
            &mut response.memory_hits,
            &mut response.session_excerpts,
            additional,
        )
        .await?;
    if let Some(review) = &response.decision {
        if let Some(entry) = response
            .session_excerpts
            .iter_mut()
            .find(|e| Some(&e.session_id) == review.session_id.as_ref())
        {
            if let Some((adapter, path)) = super::transcript::local_source(state, &entry.session_id)
            {
                match review.status {
                    DecisionStatus::Context | DecisionStatus::Conflict => {
                        super::transcript::expand_context(entry, &adapter, &path)
                    }
                    DecisionStatus::Excerpt
                        if req.source_agent == "mcp"
                            && !entry.rolling_digest.contains("\n[turn ") =>
                    {
                        if let Some(index) = entry
                            .rolling_digest
                            .strip_prefix("[turn ")
                            .and_then(|s| s.split_once(']'))
                            .and_then(|(s, _)| s.parse().ok())
                        {
                            super::transcript::append_reply(entry, index, &adapter, &path);
                        }
                    }
                    _ => {}
                }
            }
        }
        state
            .store
            .exclude_changed_targets(&mut response.memory_hits)?;
    }
    Ok(())
}

fn record_recall(state: &AppState, req: &RecallRequest, response: &DuplexRecallResponse) {
    let log_targets: Vec<(String, String)> = response
        .memory_hits
        .iter()
        .map(|hit| ("memory".to_string(), hit.memory_id.clone()))
        .chain(
            response
                .wiki_hits
                .iter()
                .map(|hit| ("wiki".to_string(), hit.wiki_id.clone())),
        )
        .collect();
    if !log_targets.is_empty() {
        let _ = state.store.record_recall_logs(
            &log_targets,
            &req.source_agent,
            req.session_id.as_deref(),
        );
    }
}

fn recall_session_excerpts(
    state: &AppState,
    req: &RecallRequest,
    plan: &PassageQuery,
    hits: &[MemoryHit],
) -> Result<Vec<SessionSummary>> {
    let scoped_workspace = state.store.projects.scope(req.workspace_path.as_deref());
    let hits = hits
        .iter()
        .filter(|hit| {
            !hit.triggered_by
                .iter()
                .any(|reason| reason == "user_preference")
        })
        .filter(|hit| hit.source_session_id.is_some())
        .take(6)
        .collect::<Vec<_>>();
    if hits.is_empty() {
        return Ok(Vec::new());
    }
    let mut seen = std::collections::HashSet::new();
    let mut excerpts = Vec::new();
    for hit in hits {
        let Some(mut session) = state.store.cited_session(&hit.memory_id)? else {
            continue;
        };
        if !scoped_workspace.allows_path(session.workspace_path.as_deref())
            || (scoped_workspace.hashes.is_empty()
                && session.workspace_path.is_some()
                && hit.scope != "project")
            || req.session_id.as_deref() == Some(session.session_id.as_str())
            || seen.contains(&session.session_id)
        {
            continue;
        }
        session.mission = redact(super::continuation::task_mission(&session.mission))
            .chars()
            .take(180)
            .collect();
        session.rolling_digest = crate::quality::session_digest(
            super::continuation::recorded_progress(&session.rolling_digest),
        )
        .map(|text| text.chars().take(300).collect())
        .unwrap_or_default();
        // For a handoff the scoped lookup already matched the requested
        // mission title. The progress itself rarely repeats that title.
        let handoff = hit
            .triggered_by
            .iter()
            .any(|reason| reason == "project_handoff");
        if !crate::storage::overview::useful(&session.rolling_digest, &req.query)
            || (!handoff && plan.score(&session.rolling_digest) == 0)
        {
            // The hit already carries source_session_id. Do not spend an
            // excerpt slot on an unrelated or absent progress report.
            continue;
        }
        if !handoff && plan.score(&session.mission) == 0 {
            session.mission.clear();
        }
        seen.insert(session.session_id.clone());
        excerpts.push(session);
        if excerpts.len() == 3 {
            break;
        }
    }
    Ok(excerpts)
}

async fn handle_recall_traces(State(state): State<AppState>) -> Json<Vec<RecallTrace>> {
    Json(state.telemetry.latest_traces())
}

#[derive(Deserialize, Default)]
pub(crate) struct GraphQuery {
    #[serde(default = "default_graph_scope")]
    pub scope: String,
    #[serde(default, alias = "workspace_path")]
    pub workspace: Option<String>,
    #[serde(default = "default_graph_limit")]
    pub limit: usize,
    pub focus: Option<String>,
    pub machine: Option<String>,
    pub q: Option<String>,
}

impl GraphQuery {
    pub(crate) fn valid(&self) -> bool {
        matches!(
            self.scope.as_str(),
            "all" | "hippocampus" | "neocortex" | "wiki"
        ) && self.q.as_ref().is_none_or(|s| s.len() <= 1024)
            && self.focus.as_ref().is_none_or(|s| s.len() <= 512)
            && self
                .workspace
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty() && s.len() <= 4096)
            && self
                .machine
                .as_ref()
                .is_none_or(|s| !s.trim().is_empty() && s.len() <= 256)
    }
}

fn default_graph_scope() -> String {
    "all".to_string()
}
fn default_graph_limit() -> usize {
    400
}

async fn handle_latest_trace(State(state): State<AppState>) -> Json<Option<RecallTrace>> {
    Json(state.telemetry.latest_traces().into_iter().next())
}

pub(crate) fn graph_response(
    state: &AppState,
    query: &GraphQuery,
    user_keywords: Option<&std::collections::HashMap<String, u32>>,
) -> Result<(GraphSnapshotResponse, bool)> {
    let search = query.q.as_deref().unwrap_or("").trim();
    let paged = state.store.paged()?;
    let bounded =
        paged || query.machine.is_some() || !search.is_empty() || query.workspace.is_some();
    let mut snapshot = if bounded {
        let limit = if query.limit == 0 {
            1200
        } else {
            query.limit.min(1200)
        };
        let page = state.store.graph_page(&View {
            scope: &query.scope,
            workspace: query.workspace.as_deref(),
            machine: query.machine.as_deref(),
            focus: query.focus.as_deref(),
            search,
            limit,
        })?;
        let edges = page.synapses.clone();
        let graph = NeuronGraph::from_snapshot(page);
        let mut result = graph_snapshot(
            &graph,
            &query.scope,
            None,
            limit,
            query.focus.as_deref(),
            None,
        );
        let visible: HashSet<_> = result.nodes.iter().map(|n| n.id.as_str()).collect();
        result.links = edges
            .into_iter()
            .filter_map(|edge| {
                let source = format!("{}:{}", edge.src_type, edge.src_id);
                let target = format!("{}:{}", edge.dst_type, edge.dst_id);
                (visible.contains(source.as_str()) && visible.contains(target.as_str())).then_some(
                    GraphLink {
                        source,
                        target,
                        edge_type: edge.edge_type,
                        weight: edge.weight,
                    },
                )
            })
            .take(limit * 4)
            .collect();
        result
    } else {
        refresh::ensure(&state.graph, &state.store, state.embedder.index())?;
        let mut result = {
            let graph = state.graph.read().expect("graph read lock poisoned");
            graph_snapshot(
                &graph,
                &query.scope,
                None,
                query.limit,
                query.focus.as_deref(),
                user_keywords,
            )
        };
        result.links = state.store.snapshot_links(&result.nodes)?;
        result
    };
    if bounded {
        for node in &mut snapshot.nodes {
            node.label = node.label.chars().take(180).collect();
        }
    }
    Ok((snapshot, bounded))
}

pub(crate) fn graph_json(
    state: &AppState,
    query: &GraphQuery,
    hub: bool,
    user_keywords: Option<&std::collections::HashMap<String, u32>>,
) -> Result<serde_json::Value> {
    let (snapshot, bounded) = graph_response(state, query, user_keywords)?;
    let origins = if hub {
        let ids = snapshot
            .nodes
            .iter()
            .filter_map(|n| n.id.strip_prefix("memory:").map(str::to_owned))
            .collect::<Vec<_>>();
        Some(state.store.visible_origins(&ids)?)
    } else {
        None
    };
    let mut value = serde_json::to_value(snapshot)?;
    value["bounded"] = serde_json::json!(bounded);
    if let (Some(origins), Some(nodes)) = (origins, value["nodes"].as_array_mut()) {
        for node in nodes {
            if let Some(machine) = node["id"]
                .as_str()
                .and_then(|s| s.strip_prefix("memory:"))
                .and_then(|id| origins.get(id))
            {
                node["origin_machine_id"] = serde_json::json!(machine);
            }
        }
    }
    if bounded {
        trim_graph_response(&mut value)?;
    }
    Ok(value)
}

// Account for escaped text, multibyte strings and Hub origin metadata on the wire.
fn trim_graph_response(value: &mut serde_json::Value) -> Result<()> {
    let mut remaining = 2 * 1024 * 1024 - 128; // object keys, arrays and bounded flag
    let mut buf = Vec::new();
    let mut visible = HashSet::new();
    for field in ["nodes", "links"] {
        let Some(items) = value[field].as_array_mut() else {
            continue;
        };
        let mut keep = 0;
        for i in 0..items.len() {
            let item = &items[i];
            if field == "links"
                && ["source", "target"]
                    .iter()
                    .any(|key| !item[*key].as_str().is_some_and(|id| visible.contains(id)))
            {
                continue;
            }
            buf.clear();
            serde_json::to_writer(&mut buf, item)?;
            if buf.len() + 1 > remaining {
                break;
            }
            remaining -= buf.len() + 1;
            if field == "nodes" {
                if let Some(id) = item["id"].as_str() {
                    visible.insert(id.to_owned());
                }
            }
            items.swap(i, keep);
            keep += 1;
        }
        items.truncate(keep);
    }
    Ok(())
}

async fn handle_graph_snapshot(
    State(state): State<AppState>,
    personal: Option<Extension<crate::personal::Runtime>>,
    Query(query): Query<GraphQuery>,
) -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !query.valid() || query.machine.is_some() {
        return Err((StatusCode::BAD_REQUEST, "invalid graph scope".to_string()));
    }
    let plain = query.workspace.is_none()
        && query.q.as_deref().unwrap_or("").trim().is_empty()
        && !state.store.paged().map_err(internal_err)?;
    let user_keywords = match personal.as_ref() {
        Some(runtime) if plain && matches!(query.scope.as_str(), "all" | "hippocampus") => {
            Some(runtime.keyword_origins.counts(&state).await)
        }
        _ => None,
    };
    tokio::task::spawn_blocking(move || {
        let value = graph_json(&state, &query, false, user_keywords.as_deref())?;
        if personal.is_some()
            && plain
            && query.scope == "all"
            && query.focus.is_none()
            && value["nodes"].as_array().is_some_and(Vec::is_empty)
        {
            let limit = if query.limit == 0 {
                500
            } else {
                query.limit.min(500)
            };
            let sessions = state.store.list_sessions(None, None, limit)?;
            return Ok(serde_json::to_value(super::local_skeleton::from_sessions(
                &sessions, limit,
            ))?);
        }
        Ok::<_, anyhow::Error>(value)
    })
    .await
    .map_err(|e| internal_err(e.into()))?
    .map(Json)
    .map_err(internal_err)
}

async fn handle_wiki_graph(
    State(state): State<AppState>,
) -> std::result::Result<Json<GraphSnapshotResponse>, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || {
        graph_response(
            &state,
            &GraphQuery {
                scope: "all".into(),
                limit: 500,
                ..Default::default()
            },
            None,
        )
    })
    .await
    .map_err(|e| internal_err(e.into()))?
    .map(|(s, _)| Json(wiki_graph(s)))
    .map_err(internal_err)
}

async fn handle_event_stream(
    State(state): State<AppState>,
) -> Sse<impl tokio_stream::Stream<Item = std::result::Result<Event, Infallible>>> {
    let (progress, receiver) = state.telemetry.subscribe();
    let stream = BroadcastStream::new(receiver).map(|event| {
        event.unwrap_or_else(|_| TelemetryEvent::new("recall_desync", serde_json::json!({})))
    });
    let connected = tokio_stream::once(TelemetryEvent::new("connected", serde_json::json!({})));
    let events = connected
        .chain(tokio_stream::iter(progress))
        .chain(stream)
        .map(|event| {
            let data = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
            Ok(Event::default().event(event.kind).data(data))
        });
    Sse::new(events).keep_alive(axum::response::sse::KeepAlive::default())
}

#[derive(Deserialize)]
struct PiRpcRequest {
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    persist: bool,
    session_id: Option<String>,
    command: Option<serde_json::Value>,
}

type PiStdin = Arc<tokio::sync::Mutex<tokio::process::ChildStdin>>;
static PI_STDIN: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<String, PiStdin>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

struct PiChildGuard {
    id: String,
    child: Arc<std::sync::Mutex<tokio::process::Child>>,
}

impl Drop for PiChildGuard {
    fn drop(&mut self) {
        if let Ok(mut processes) = PI_STDIN.lock() {
            processes.remove(&self.id);
        }
        if let Ok(mut child) = self.child.lock() {
            let _ = child.start_kill();
        }
    }
}

async fn handle_pi_rpc(
    State(state): State<AppState>,
    Json(req): Json<PiRpcRequest>,
) -> std::result::Result<Response, (StatusCode, String)> {
    if let Some(session_id) = req.session_id {
        let command = req.command.ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "missing Pi RPC command".to_string(),
            )
        })?;
        let stdin = PI_STDIN
            .lock()
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Pi registry poisoned".to_string(),
                )
            })?
            .get(&session_id)
            .cloned()
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    "Pi RPC session not found".to_string(),
                )
            })?;
        let mut line = serde_json::to_string(&command)
            .map_err(|error| (StatusCode::BAD_REQUEST, error.to_string()))?;
        line.push('\n');
        let mut stdin = stdin.lock().await;
        stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        stdin
            .flush()
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        return Ok(Json(serde_json::json!({"accepted": true})).into_response());
    }

    let harness_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("harness/pi");
    let mut command = Command::new("node");
    state.llm.configure_pi(&mut command);
    let mut child = command
        .arg("pio.js")
        .args(req.args)
        .env("AMEM_DATA_DIR", crate::config::data_dir())
        .env(
            "AMEM_DAEMON_URL",
            format!("http://{}:{}", state.cfg.daemon.host, state.cfg.daemon.port),
        )
        .env(
            "AMEM_PI_PERSIST_SESSION",
            if req.persist { "1" } else { "0" },
        )
        .current_dir(harness_dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let stdin = child.stdin.take().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Pi stdin unavailable".to_string(),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "Pi stdout unavailable".to_string(),
        )
    })?;
    let session_id = ulid::Ulid::new().to_string();
    PI_STDIN
        .lock()
        .map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Pi registry poisoned".to_string(),
            )
        })?
        .insert(session_id.clone(), Arc::new(tokio::sync::Mutex::new(stdin)));
    let guard = PiChildGuard {
        id: session_id.clone(),
        child: Arc::new(std::sync::Mutex::new(child)),
    };
    let stream = LinesStream::new(BufReader::new(stdout).lines()).map(move |line| {
        let _keep_alive = &guard;
        line.map(|mut line| {
            line.push('\n');
            Bytes::from(line)
        })
    });
    let process_start = tokio_stream::once(Ok::<Bytes, std::io::Error>(Bytes::from(format!(
        "{{\"type\":\"process_start\",\"session_id\":\"{session_id}\"}}\n"
    ))));
    Response::builder()
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .header("x-amem-pi-session", session_id)
        .body(axum::body::Body::from_stream(process_start.chain(stream)))
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))
}

pub(crate) async fn reload_graph_async(state: &AppState) -> anyhow::Result<()> {
    refresh::invalidate(&state.graph);
    refresh::ensure_async(&state.graph, &state.store, state.embedder.index()).await
}

async fn handle_remember(
    State(state): State<AppState>,
    Json(req): Json<RememberRequest>,
) -> std::result::Result<Json<RememberResponse>, (StatusCode, String)> {
    remember(&state, req).map(Json)
}

pub(crate) fn remember(
    state: &AppState,
    req: RememberRequest,
) -> std::result::Result<RememberResponse, (StatusCode, String)> {
    remember_with_policy(state, req, false)
}

pub(crate) fn preference_value(content: &str) -> Option<String> {
    let content = content.split_whitespace().collect::<Vec<_>>().join(" ");
    ((4..=175).contains(&content.chars().count())
        && redact(&content) == content
        && ![" | C:", " | G:", " | W:"]
            .iter()
            .any(|marker| content.contains(marker)))
    .then_some(content)
}

pub(crate) fn remember_with_policy(
    state: &AppState,
    mut req: RememberRequest,
    only_if_unset: bool,
) -> std::result::Result<RememberResponse, (StatusCode, String)> {
    let topic = req
        .preference_topic
        .as_deref()
        .map(|key| {
            PreferenceTopic::from_key(key).ok_or((
                StatusCode::BAD_REQUEST,
                "请选择写作、评审、排查、协作或开发环境偏好。".to_string(),
            ))
        })
        .transpose()?;
    if let Some(topic) = topic {
        req.content = preference_value(&req.content).ok_or((
            StatusCode::BAD_REQUEST,
            "请用 4–175 个字说明长期偏好，避免包含凭据或记忆字段标记。".into(),
        ))?;
        req.scope = "global".into();
        req.domain = "pref".into();
        req.mem_type = "rule".into();
        req.ingest_mode = "explicit".into();
        if req
            .source_session_id
            .as_deref()
            .is_none_or(|id| id.trim().is_empty())
        {
            req.source_session_id = Some(format!("preference:{}", ulid::Ulid::new()));
        }
        req.context = Some(topic.cue().into());
        req.gotcha = None;
        req.workspace_path = None;
        req.importance = 0.75;
        req.keywords = vec![topic.cue().into()];
    }
    req.content = redact(&req.content).into_owned();
    for field in [&mut req.context, &mut req.gotcha]
        .into_iter()
        .flatten()
        .chain(req.keywords.iter_mut())
    {
        *field = redact(field).into_owned();
    }
    let mut kws = req.keywords.clone();
    if kws.is_empty() {
        kws = extract_fallback_keywords(&req.content, 5);
    }
    let code = build_compact_code(&req.scope, &req.domain, req.importance, &req.mem_type);
    let line = format_compact_line(
        &code,
        &req.content,
        req.context.as_deref(),
        req.gotcha.as_deref(),
        None,
    );

    let outcome = if let Some(topic) = topic {
        state
            .store
            .write_personal_preference(
                topic,
                &MemoryInput {
                    compact_code: &code,
                    compact_line: &line,
                    raw_content: &req.content,
                    scope: &req.scope,
                    workspace_path: None,
                    source_agent: &req.source_agent,
                    source_session_id: req.source_session_id.as_deref(),
                    ingest_mode: &req.ingest_mode,
                    importance: req.importance,
                    keywords: &kws,
                },
                only_if_unset,
            )
            .map_err(internal_err)?
            .ok_or((
                StatusCode::CONFLICT,
                "已有生效偏好，需要用户明确更新。".into(),
            ))?
    } else {
        let raw = if req.ingest_mode == "explicit" {
            crate::storage::sqlite::memory_body::MemoryBody {
                full_content: req.content,
                context: req.context,
                gotcha: req.gotcha,
                incomplete_fields: vec![],
            }
            .encode()
            .map_err(internal_err)?
        } else {
            req.content
        };
        state
            .store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: &code,
                compact_line: &line,
                raw_content: &raw,
                scope: &req.scope,
                workspace_path: req.workspace_path.as_deref(),
                source_agent: &req.source_agent,
                source_session_id: req.source_session_id.as_deref(),
                ingest_mode: &req.ingest_mode,
                importance: req.importance,
                keywords: &kws,
            })
            .map_err(internal_err)?
    };

    if !outcome.deduplicated {
        refresh::invalidate(&state.graph);
    }

    let queued = outcome.pending_cues.len();
    if queued > 0 && state.embedder.is_configured() {
        let store = state.store.clone();
        let graph = state.graph.clone();
        let embedder = state.embedder.clone();
        tokio::spawn(async move {
            let _ = embed_pending_cues(&store, &graph, &embedder, 32).await;
        });
    }

    let response = RememberResponse {
        memory_id: outcome.memory_id,
        compact_code: code,
        compact_line: line,
        deduplicated: outcome.deduplicated,
        queued_embeddings: queued,
    };
    state.telemetry.publish(
        "memory_ingested",
        serde_json::json!({
            "source": "remember",
            "memory_id": response.memory_id,
            "deduplicated": response.deduplicated,
            "queued_embeddings": response.queued_embeddings,
        }),
    );
    Ok(response)
}

#[derive(Deserialize)]
struct UpdateMemoryRequest {
    compact_line: Option<String>,
    scope: Option<String>,
    status: Option<String>,
    importance: Option<f32>,
    edit: Option<MemoryEdit>,
    undo: Option<MemoryDeletion>,
}

async fn handle_editable_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)> {
    state
        .store
        .editable_memory(&id)
        .map_err(internal_err)?
        .map(|item| Json(serde_json::json!(item)))
        .ok_or((StatusCode::NOT_FOUND, "Memory not found".into()))
}

async fn handle_update_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Json(req): Json<UpdateMemoryRequest>,
) -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)> {
    let updated = if let Some(edit) = req.edit {
        if edit.text.trim().is_empty()
            || edit.text.chars().count() > 4000
            || [
                &edit.context,
                &edit.gotcha,
                &edit.reason,
                &edit.verification,
            ]
            .into_iter()
            .flatten()
            .any(|text| text.chars().count() > 400)
        {
            return Err((StatusCode::BAD_REQUEST, "Invalid memory text length".into()));
        }
        if !state
            .store
            .edit_memory_content(&id, edit)
            .map_err(internal_err)?
        {
            return Err((
                StatusCode::CONFLICT,
                "This memory changed. Reopen it and try again.".into(),
            ));
        }
        true
    } else if let Some(undo) = req.undo {
        if !matches!(
            undo.previous_status.as_str(),
            "active" | "compacted" | "consolidated"
        ) || !state
            .store
            .undo_memory_delete(&id, undo)
            .map_err(internal_err)?
        {
            return Err((
                StatusCode::CONFLICT,
                "This memory is no longer available to undo.".into(),
            ));
        }
        true
    } else {
        state
            .store
            .update_memory(
                &id,
                req.compact_line.as_deref(),
                req.scope.as_deref(),
                req.status.as_deref(),
                req.importance,
            )
            .map_err(internal_err)?
    };
    if !updated {
        return Err((StatusCode::NOT_FOUND, format!("memory not found: {id}")));
    }
    reload_graph_async(&state).await.map_err(internal_err)?;
    state
        .telemetry
        .publish("memory_updated", serde_json::json!({ "memory_id": id }));
    Ok(Json(serde_json::json!({ "ok": true, "memory_id": id })))
}

async fn handle_delete_memory(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(undo) = state.store.archive_memory(&id).map_err(internal_err)? else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("memory not found or already archived: {id}"),
        ));
    };
    reload_graph_async(&state).await.map_err(internal_err)?;
    state
        .telemetry
        .publish("memory_deleted", serde_json::json!({ "memory_id": id }));
    Ok(Json(
        serde_json::json!({ "ok": true, "memory_id": id, "status": "archived", "undo": undo }),
    ))
}

async fn handle_reinforce(
    State(state): State<AppState>,
    Json(req): Json<ReinforceRequest>,
) -> std::result::Result<Json<ReinforceResponse>, (StatusCode, String)> {
    let positive = req.signal != "negative";
    let (updated_edges, new_base_activation) = state
        .store
        .apply_hebbian_reinforce(
            &req.target_type,
            &req.target_id,
            positive,
            &req.source_agent,
            req.session_id.as_deref(),
        )
        .map_err(internal_err)?;
    reload_graph_async(&state).await.map_err(internal_err)?;
    state.telemetry.publish(
        "reinforce",
        serde_json::json!({
            "target_type": req.target_type,
            "target_id": req.target_id,
            "signal": req.signal,
            "updated_edges": updated_edges,
            "new_base_activation": new_base_activation,
        }),
    );
    Ok(Json(ReinforceResponse {
        ok: true,
        updated_edges,
        new_base_activation,
    }))
}

#[derive(Deserialize)]
struct SessionListQuery {
    workspace_path: Option<String>,
    #[serde(default)]
    all_workspaces: bool,
}

impl SessionListQuery {
    fn workspace(&self) -> std::result::Result<Option<&str>, (StatusCode, String)> {
        let path = self.workspace_path.as_deref().map(str::trim);
        if path.is_some_and(|p| p.is_empty() || p.len() > 2048 || self.all_workspaces) {
            return Err((
                StatusCode::BAD_REQUEST,
                "Invalid or conflicting workspace_path".into(),
            ));
        }
        Ok(path)
    }
}

async fn handle_list_sessions(
    State(state): State<AppState>,
    Query(q): Query<SessionListQuery>,
) -> std::result::Result<Json<Vec<SessionSummary>>, (StatusCode, String)> {
    state
        .store
        .list_sessions(q.workspace()?, None, 20)
        .map(Json)
        .map_err(internal_err)
}

async fn handle_peek_session(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    Query(q): Query<SessionListQuery>,
) -> std::result::Result<Json<SessionDetailResponse>, (StatusCode, String)> {
    let workspace = q.workspace()?;
    if workspace.is_none() && !q.all_workspaces {
        return Err((StatusCode::BAD_REQUEST,
            "Missing session scope. Reconnect the Amem MCP server or pass workspace_path or all_workspaces=true.".into()));
    }
    let missing = || (StatusCode::NOT_FOUND, "Session not found".to_owned());
    let scope = workspace.map(|path| state.store.projects.scope(Some(path)));
    if let Some(scope) = &scope {
        state
            .store
            .context_member(scope, &id)
            .map_err(internal_err)?
            .ok_or_else(missing)?;
    }
    let mut detail = state
        .store
        .get_session_detail(&id)
        .map_err(internal_err)?
        .ok_or_else(missing)?;
    if let Some(scope) = scope {
        // Check the retrieved row as well in case the source moved between reads.
        if !scope.allows_path(detail.session.workspace_path.as_deref()) {
            return Err(missing());
        }
        detail
            .recent_memories
            .retain(|m| match m.workspace_path.as_deref() {
                Some(path) => scope.allows_path(Some(path)),
                None => m.scope != "project",
            });
    }
    Ok(Json(detail))
}

async fn handle_list_wikis(
    State(state): State<AppState>,
) -> std::result::Result<Json<Vec<WikiHit>>, (StatusCode, String)> {
    state
        .store
        .list_wiki_pages()
        .map(Json)
        .map_err(internal_err)
}

#[derive(Deserialize)]
struct WikiReadQuery {
    section: Option<String>,
}

async fn handle_read_wiki(
    State(state): State<AppState>,
    AxumPath(slug): AxumPath<String>,
    Query(q): Query<WikiReadQuery>,
) -> std::result::Result<Json<WikiReadResponse>, (StatusCode, String)> {
    let clean_slug = slug.trim_start_matches('/').trim_end_matches(".md");
    let row = state
        .store
        .get_wiki_by_slug(clean_slug)
        .map_err(internal_err)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("wiki not found: {}", clean_slug),
            )
        })?;

    let full_path = state.cfg.resolved_wiki_dir().join(&row.rel_path);
    let raw = fs::read_to_string(&full_path)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let revision = crate::config::sha256_hex(&raw);
    let content = match q.section.as_deref() {
        Some(sec) => extract_section(&raw, sec).ok_or_else(|| (
            StatusCode::NOT_FOUND,
            "Wiki section not found. Use the exact heading or omit section to request the full page.".to_owned(),
        ))?,
        None => raw,
    };

    Ok(Json(WikiReadResponse {
        slug: row.slug,
        title: row.title,
        section: q.section,
        headings: row.headings,
        content,
        revision,
    }))
}

async fn handle_sync_wiki(
    State(state): State<AppState>,
) -> std::result::Result<Json<serde_json::Value>, (StatusCode, String)> {
    let updated =
        sync_wiki_directory(&state.cfg, &state.store, &state.graph).map_err(internal_err)?;
    state
        .telemetry
        .publish("wiki", serde_json::json!({ "updated_pages": updated }));
    Ok(Json(serde_json::json!({ "updated_pages": updated })))
}

async fn handle_consolidate(
    State(state): State<AppState>,
    Json(req): Json<ConsolidateRequest>,
) -> std::result::Result<Json<ConsolidateResponse>, (StatusCode, String)> {
    Ok(Json(
        execute_consolidation(&state, req, None)
            .await
            .map_err(internal_err)?,
    ))
}

pub(crate) async fn execute_consolidation(
    state: &AppState,
    req: ConsolidateRequest,
    progress: Option<&(dyn Fn(&crate::wiki::distiller::WikiProgress) + Sync)>,
) -> Result<ConsolidateResponse> {
    let result = run_consolidation_with_progress(
        &state.cfg,
        &state.store,
        &state.graph,
        &state.embedder,
        &state.llm,
        req,
        progress,
    )
    .await?;
    state.telemetry.publish(
        "consolidation",
        serde_json::json!({"scheduled": false, "result": &result}),
    );
    if result.distilled_wikis > 0 {
        state.telemetry.publish(
            "wiki_distilled",
            serde_json::json!({"scheduled": false, "distilled_wikis": result.distilled_wikis}),
        );
    }
    Ok(result)
}

async fn handle_hook_ingest(
    State(state): State<AppState>,
    Json(req): Json<HookIngestRequest>,
) -> std::result::Result<Json<HookIngestResponse>, (StatusCode, String)> {
    let payload = omit_context(&req.payload);
    let relevant = is_valuable_signal(payload);
    let prompts = state.llm.prompt_source();
    let should_extract =
        relevant || (prompts.read().uses_custom_extraction() && !crate::quality::is_noise(payload));
    let digest = relevant.then(|| {
        let progress = payload
            .rsplit_once("\n\nAssistant: ")
            .map(|(_, text)| text)
            .or_else(|| payload.strip_prefix("Assistant: "))
            .unwrap_or(payload);
        redact(progress).chars().take(500).collect::<String>()
    });
    let user_prompts = payload
        .split("\n\nUser: ")
        .last()
        .map(|text| text.strip_prefix("User: ").unwrap_or(text))
        .and_then(|text| text.split_once("\n\nAssistant: ").map(|(user, _)| user));
    let continuation_only = user_prompts.is_some_and(|user| {
        state
            .telemetry
            .is_continuation_turn(&req.agent_product, &req.session_id, user)
    });
    let mission = req
        .mission
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            (!continuation_only && payload.starts_with("User: "))
                .then_some(user_prompts)
                .flatten()
        })
        .map(|text| redact(text).chars().take(240).collect::<String>());
    state
        .store
        .upsert_session(
            &req.session_id,
            &req.agent_product,
            req.workspace_path.as_deref(),
            mission.as_deref(),
            digest.as_deref(),
            "active",
        )
        .map_err(internal_err)?;

    let mut created = 0;
    let dedicated = if should_extract
        && (state.cfg.collector.extraction_llm.is_some()
            || state.cfg.collector.remote_extraction_ca_file.is_some())
    {
        Some(
            LlmClient::for_extraction(&state.cfg)
                .map_err(internal_err)?
                .with_prompts(prompts),
        )
    } else {
        None
    };
    let extractor = dedicated.as_ref().unwrap_or(&state.llm);
    if should_extract && extractor.can_extract_sessions() {
        let mut window = Window::new(
            req.session_id.clone(),
            req.agent_product.clone(),
            req.workspace_path.clone(),
        );
        let user_text = req
            .user_text
            .as_deref()
            .filter(|text| payload.contains(text))
            .and_then(crate::collector::adapters::user_keyword_text);
        window.append(
            std::iter::once((payload.to_owned(), false)).chain(user_text.map(|text| (text, true))),
        );
        match process(extractor, &state.embedder, &state.store, &window, None).await {
            Ok(count) => created = count,
            Err(error) => warn!(agent = %req.agent_product, %error, "hook extraction rejected"),
        }
        if created != 0 {
            reload_graph_async(&state).await.map_err(internal_err)?;
        }
    }

    state.telemetry.publish(
        "memory_ingested",
        serde_json::json!({
            "source": "hook",
            "agent_product": req.agent_product,
            "session_id": req.session_id,
            "memories_created": created,
        }),
    );
    state.telemetry.publish(
        "session_updated",
        serde_json::json!({
            "agent_product": req.agent_product,
            "session_id": req.session_id,
            "memories_created": created,
        }),
    );
    Ok(Json(HookIngestResponse {
        accepted: true,
        memories_created: created,
    }))
}

fn internal_err(e: anyhow::Error) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}
