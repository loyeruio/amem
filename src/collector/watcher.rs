use crate::collector::adapters::{parse_log_delta, transcript_text};
use crate::collector::extractor::{process, process_offline, Window};
use crate::collector::queue::{read_entry, Queue, READY_LIMIT};
use crate::config::{data_dir, expand_tilde, AppConfig};
use crate::daemon::telemetry::TelemetryHub;
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::engine::graph::NeuronGraph;
use crate::prompts::PromptSource;
use crate::quality::redact;
use crate::storage::sqlite::SqliteStore;
use notify::{Event, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime};
use tracing::{info, warn};

const PENDING_LIMIT: usize = 4000;

const HISTORY_SWEEP_BATCH_SIZE: usize = 50;

fn is_log_candidate(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jsonl" | "json" | "zst" | "zstd" | "log"
    )
}

fn walk_history_dir(dir: &std::path::Path, out: &mut Vec<(std::time::SystemTime, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !matches!(
                name.as_ref(),
                "tool-results" | "file-history" | "attachments" | "debug-logs" | "node_modules"
            ) {
                walk_history_dir(&path, out);
            }
        } else if ft.is_file() && is_log_candidate(&path) {
            let mtime = fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            out.push((mtime, path));
        }
    }
}

fn collect_initial_history_files(watch_entries: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for (_, root) in watch_entries {
        walk_history_dir(root, &mut found);
    }
    found.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).collect()
}


fn queue_path(personal: bool) -> PathBuf {
    data_dir().join(if personal { "collector-live-queue" } else { "collector-queue" })
}

pub(crate) fn queue_depth(personal: bool) -> anyhow::Result<usize> {
    super::queue::depth(&queue_path(personal))
}

fn personal_live_change(
    baseline: bool,
    cursor: u64,
    reset: bool,
    newly_created: bool,
) -> bool {
    !baseline && !reset && (cursor > 0 || newly_created)
}

async fn process_ready(
    queue: Queue,
    cfg: AppConfig,
    store: SqliteStore,
    graph: Arc<RwLock<NeuronGraph>>,
    allowed: Option<Arc<AtomicBool>>,
    events: TelemetryHub,
    offline_fallback: bool,
    prompts: PromptSource,
) {
    let llm = match LlmClient::for_extraction(&cfg) {
        Ok(client) => client.with_prompts(prompts),
        Err(error) => {
            warn!(%error, "passive extraction model configuration was rejected");
            return;
        }
    };
    let embedding_index = cfg.embedding.index();
    let embedder = EmbeddingClient::new(cfg.embedding);
    if !llm.can_extract_sessions() && !offline_fallback {
        info!("Passive extraction is waiting for a configured extraction model");
        return;
    }
    info!("Passive extraction worker started");
    let mut retry: HashMap<PathBuf, (u32, Instant)> = HashMap::new();
    let mut tick = tokio::time::interval(Duration::from_secs(2));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if allowed
            .as_ref()
            .is_some_and(|capture| !capture.load(Ordering::Relaxed))
        {
            continue;
        }
        let files = match queue.ready_files() {
            Ok(files) => files,
            Err(error) => {
                warn!(%error, "passive collector could not list ready windows");
                continue;
            }
        };
        let mut blocked_sources = HashSet::new();
        for path in files {
            let origin = path
                .file_stem()
                .and_then(|name| name.to_str())
                .and_then(|name| name.split_once('-').map(|(_, origin)| origin))
                .map(str::to_owned);
            if origin
                .as_ref()
                .is_some_and(|source| blocked_sources.contains(source))
            {
                continue;
            }
            if retry
                .get(&path)
                .is_some_and(|(_, until)| *until > Instant::now())
            {
                blocked_sources.extend(origin);
                continue;
            }
            if allowed
                .as_ref()
                .is_some_and(|capture| !capture.load(Ordering::Relaxed))
            {
                break;
            }
            let result = async {
                let entry = read_entry(&path)?;
                let created = if llm.can_extract_sessions() {
                    process(&llm, &embedder, &store, &entry.window, allowed.as_deref()).await?
                } else {
                    process_offline(&store, &entry.window, allowed.as_deref())?
                };
                fs::remove_file(&path)?;
                Ok::<_, anyhow::Error>((entry.window, created))
            }
            .await;
            match result {
                Ok((window, created)) => {
                    let recovered = retry.remove(&path).is_some();
                    if created == 0 && !recovered {
                        continue;
                    }
                    if let Ok(snapshot) = store.load_graph_snapshot(&embedding_index) {
                        *graph.write().expect("graph write lock poisoned") =
                            NeuronGraph::from_snapshot(snapshot);
                    }
                    events.publish("session_updated", serde_json::json!({
                        "agent_product": window.agent, "session_id": window.session_id, "memories_created": created,
                    }));
                }
                Err(error) => {
                    blocked_sources.extend(origin);
                    let attempt = retry.get(&path).map_or(1, |(count, _)| (*count + 1).min(6));
                    let delay = Duration::from_secs(1 << attempt);
                    retry.insert(path, (attempt, Instant::now() + delay));
                    warn!(%error, retry_in_secs = delay.as_secs(), "passive extraction will retry");
                }
            }
        }
    }
}

pub fn spawn_passive_collector(
    cfg: AppConfig,
    store: SqliteStore,
    graph: Arc<RwLock<NeuronGraph>>,
    allowed: Option<Arc<AtomicBool>>,
    telemetry: TelemetryHub,
    offline_fallback: bool,
    prompts: PromptSource,
) {
    if !cfg.collector.enabled || cfg.collector.sources.is_empty() {
        return;
    }

    let watch_entries: Vec<(String, PathBuf)> = cfg
        .collector
        .sources
        .iter()
        .map(|s| (s.adapter.clone(), expand_tilde(&s.path)))
        .filter(|(_, p)| p.exists())
        .collect();

    if watch_entries.is_empty() {
        info!("passive collector: no configured agent log directories found yet");
        return;
    }

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
    let personal = offline_fallback;
    let started_at = SystemTime::now();
    let queue = match Queue::open(&queue_path(personal)) {
        Ok(queue) => queue,
        Err(error) => {
            warn!(%error, "passive collector could not open its recovery queue");
            return;
        }
    };
    let edge_mode = allowed.is_some();
    let queue_new_windows = cfg.extraction_llm().enabled || edge_mode || offline_fallback;
    let idle = Duration::from_secs(cfg.collector.idle_flush_secs.clamp(1, 86400));
    tokio::spawn(process_ready(
        queue.clone(),
        cfg,
        store.clone(),
        graph,
        allowed.clone(),
        telemetry.clone(),
        offline_fallback,
        prompts,
    ));
    tokio::spawn(async move {
        let watcher_res = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res {
                let _ = tx.send(ev);
            }
        });
        let mut watcher = match watcher_res {
            Ok(w) => w,
            Err(e) => {
                warn!("collector watcher init failed: {}", e);
                return;
            }
        };

        for (adapter, dir) in &watch_entries {
            if let Err(e) = watcher.watch(dir, RecursiveMode::Recursive) {
                warn!("collector failed to watch {} ({:?}): {}", adapter, dir, e);
            } else {
                info!("passive collector watching {} at {:?}", adapter, dir);
            }
        }

        let mut waiting: HashMap<String, (Instant, Window)> = HashMap::new();
        match queue.pending_files() {
            Ok(files) => {
                for path in files {
                    match read_entry(&path) {
                        Ok(entry) => {
                            let now = Instant::now();
                            waiting.insert(
                                entry.source,
                                (now.checked_sub(idle).unwrap_or(now), entry.window),
                            );
                        }
                        Err(error) => {
                            warn!(%error, "passive collector could not restore a pending window")
                        }
                    }
                }
            }
            Err(error) => warn!(%error, "passive collector could not list pending windows"),
        }
        let mut deferred = HashSet::new();
        let mut history_queue: std::collections::VecDeque<PathBuf> =
            collect_initial_history_files(&watch_entries).into();
        let history_total = history_queue.len();
        let mut history_done = 0usize;
        if history_total > 0 {
            info!(
                total = history_total,
                "passive collector: starting full local history sweep"
            );
        }
        let mut tick = tokio::time::interval(Duration::from_secs(idle.as_secs().min(5)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            let (paths, baseline) = if !history_queue.is_empty()
                && !allowed
                    .as_ref()
                    .is_some_and(|capture| !capture.load(Ordering::Relaxed))
            {
                let mut chunk = Vec::with_capacity(HISTORY_SWEEP_BATCH_SIZE);
                for _ in 0..HISTORY_SWEEP_BATCH_SIZE {
                    if let Some(next) = history_queue.pop_front() {
                        chunk.push(next);
                    } else {
                        break;
                    }
                }
                history_done += chunk.len();
                if history_queue.is_empty() {
                    info!(
                        scanned = history_done,
                        total = history_total,
                        "passive collector: full local history sweep completed"
                    );
                } else if history_done % 200 < HISTORY_SWEEP_BATCH_SIZE {
                    info!(
                        scanned = history_done,
                        total = history_total,
                        "passive collector: full history sweep in progress"
                    );
                }
                tokio::task::yield_now().await;
                (chunk, true)
            } else {
                tokio::select! {
                event = rx.recv() => {
                    let Some(event) = event else { break; };
                    (event.paths, false)
                }
                _ = tick.tick() => {
                    if allowed.as_ref().is_some_and(|capture| !capture.load(Ordering::Relaxed)) {
                        continue;
                    }
                    let mut due: Vec<_> = waiting.iter().filter(|(_, (last, _))| last.elapsed() >= idle)
                        .map(|(path, (last, _))| (*last, path.clone())).collect();
                    due.sort_unstable_by_key(|(last, _)| *last);
                    let available = queue.ready_files().map_or(0, |files| READY_LIMIT.saturating_sub(files.len()));
                    for (_, source) in due.into_iter().take(available) {
                        match queue.seal(&source) {
                            Ok(()) => { waiting.remove(&source); }
                            Err(error) => warn!(%error, "passive collector could not release a pending window"),
                        }
                    }
                    (deferred.drain().collect(), false)
                }
                }
            };
            if allowed
                .as_ref()
                .is_some_and(|capture| !capture.load(Ordering::Relaxed))
            {
                continue;
            }
            for path in paths {
                if !path.is_file() {
                    continue;
                }
                let Some((adapter, _)) = watch_entries
                    .iter()
                    .find(|(_, base)| path.starts_with(base))
                else {
                    continue;
                };
                let path_str = path.to_string_lossy().to_string();
                let cursor = match store.get_cursor(&path_str) {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        warn!(%adapter, %error, "collector could not read the source cursor");
                        continue;
                    }
                };
                let Ok(delta) = parse_log_delta(adapter, &path, cursor) else {
                    continue;
                };
                if delta.new_offset == cursor {
                    continue;
                }
                let codex = adapter.eq_ignore_ascii_case("codex");
                let dsh = adapter.eq_ignore_ascii_case("dsh");
                let native_index = matches!(adapter.as_str(), "copilot" | "cursor" | "trae-summary");
                let known_messages = codex || dsh || adapter.eq_ignore_ascii_case("workbuddy")
                    || adapter.eq_ignore_ascii_case("claude-code") || adapter.eq_ignore_ascii_case("grok-build")
                    || native_index;
                let observed = if known_messages {
                    delta.status.is_some()
                        || delta.mission.is_some()
                        || delta.progress.is_some()
                        || !delta.chunks.is_empty()
                } else {
                    delta.health.valid > 0 || delta.health.invalid == 0 || !delta.chunks.is_empty()
                };
                if observed {
                    let mission = delta.mission.as_deref().map(|text| {
                        redact(text)
                            .chars()
                            .take(260)
                            .collect::<String>()
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    });
                    let progress = if known_messages {
                        delta
                            .progress
                            .as_deref()
                            .or_else(|| (codex && mission.is_some()).then_some(""))
                    } else {
                        delta.chunks.last().map(String::as_str)
                    };
                    let digest =
                        progress.map(|text| redact(text).chars().take(360).collect::<String>());
                    if let Err(error) = store.observe_session_with_times(
                        &delta.session_id,
                        &delta.agent_product,
                        delta.workspace_path.as_deref(),
                        mission.as_deref(),
                        digest.as_deref(),
                        if codex || dsh {
                            delta.status
                        } else if native_index && baseline {
                            Some("idle")
                        } else {
                            Some("active")
                        },
                        delta.times,
                    ) {
                        warn!(session = %delta.session_id, %error, "collector failed to register session");
                        continue;
                    }
                    telemetry.publish(
                        "session_updated",
                        serde_json::json!({
                            "agent_product": delta.agent_product,
                            "session_id": delta.session_id,
                        }),
                    );
                }

                let newly_created = personal && !baseline && cursor == 0
                    && fs::metadata(&path).is_ok_and(|file| {
                        file.created().is_ok_and(|time| time >= started_at)
                            && file.modified().is_ok_and(|time| time >= started_at)
                    });
                let extract = queue_new_windows && (!personal
                    || personal_live_change(baseline, cursor, delta.reset, newly_created));
                let chunks = if extract && personal {
                    delta.chunks.iter().filter_map(|chunk| transcript_text(chunk)).collect()
                } else if extract { delta.chunks } else { Vec::new() };
                if !chunks.is_empty() {
                    let needs_seal = waiting.get(&path_str).is_some_and(|(_, window)| {
                        delta.reset
                            || window.session_id != delta.session_id
                            || window.would_overflow(chunks.len())
                    });
                    if needs_seal {
                        if queue
                            .ready_files()
                            .is_ok_and(|files| files.len() < READY_LIMIT)
                        {
                            match queue.seal(&path_str) {
                                Ok(()) => {
                                    waiting.remove(&path_str);
                                }
                                Err(error) => {
                                    warn!(%adapter, %error, "passive collector could not release a full window")
                                }
                            }
                        }
                        if waiting.contains_key(&path_str) {
                            if deferred.len() < PENDING_LIMIT {
                                deferred.insert(path);
                            }
                            continue;
                        }
                    }
                    if waiting.len() >= PENDING_LIMIT && !waiting.contains_key(&path_str) {
                        if deferred.len() < PENDING_LIMIT {
                            deferred.insert(path);
                        }
                        continue;
                    }
                    let mut window = waiting
                        .get(&path_str)
                        .map(|(_, window)| window.clone())
                        .unwrap_or_else(|| {
                            Window::new(
                                delta.session_id.clone(),
                                delta.agent_product.clone(),
                                delta.workspace_path.clone(),
                            )
                        });
                    if window.workspace.is_none() {
                        window.workspace = delta.workspace_path.clone();
                    }
                    window.append(chunks);
                    if let Err(error) = queue.save(&path_str, &window) {
                        warn!(%adapter, %error, "passive collector could not persist a window; source offset preserved");
                        if deferred.len() < PENDING_LIMIT {
                            deferred.insert(path);
                        }
                        continue;
                    }
                    waiting.insert(path_str.clone(), (Instant::now(), window));
                    if edge_mode && !history_queue.is_empty() {
                        if let Some((updated, _)) = waiting.get_mut(&path_str) {
                            let now = Instant::now();
                            *updated = now.checked_sub(idle).unwrap_or(now);
                        }
                    }
                }
                if delta.status == Some("idle") {
                    if let Some((updated, _)) = waiting.get_mut(&path_str) {
                        let now = Instant::now();
                        *updated = now.checked_sub(idle).unwrap_or(now);
                    }
                }
                match store.update_cursor(
                    &path_str,
                    adapter,
                    observed.then_some(delta.session_id.as_str()),
                    cursor,
                    delta.new_offset,
                    delta.reset,
                    &delta.health,
                ) {
                    Ok(Some((report, active))) => {
                        if active
                            || report.consecutive_failures
                                >= crate::protocol::types::PARSER_DRIFT_LIMIT
                        {
                            warn!(adapter = %report.adapter, source = %report.source,
                                  consecutive = report.consecutive_failures, "adapter parse drift detected");
                        }
                        telemetry.publish(
                            "collector_health",
                            serde_json::json!({
                                "active": active,
                                "source": report,
                            }),
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        warn!(%adapter, %error, "collector failed to update source cursor")
                    }
                }
            }
        }
    });
}
