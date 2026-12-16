use crate::collector::adapters::{
    indexed_jsonl, parse_log_delta, transcript_text, user_keyword_text,
};
use crate::collector::extractor::{process, process_offline, Window};
use crate::collector::project_logs;
use crate::collector::queue::{read_entry, Queue, READY_LIMIT};
use crate::config::{data_dir, expand_tilde, AppConfig};
use crate::daemon::telemetry::TelemetryHub;
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::engine::graph::refresh;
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

pub(crate) fn source_roots(cfg: &AppConfig) -> Vec<(String, PathBuf)> {
    let mut roots = Vec::new();
    for source in &cfg.collector.sources {
        let root = expand_tilde(&source.path);
        if source.adapter == "claude-code"
            && root.file_name().is_some_and(|name| name == "projects")
        {
            if let Some(profile) = root.parent() {
                roots.push((source.adapter.clone(), profile.join("backups")));
                roots.push(("claude-history".into(), profile.join("history.jsonl")));
            }
        }
        roots.push((source.adapter.clone(), root));
    }
    roots.sort_unstable();
    roots.dedup();
    roots
}

fn claude_archive(root: &std::path::Path) -> bool {
    root.file_name().is_some_and(|name| name == "backups")
}

fn source_candidate(adapter: &str, root: &std::path::Path, path: &std::path::Path) -> bool {
    if adapter == "opencode" {
        return root == path;
    }
    if project_logs::new_source(adapter) || adapter == project_logs::CODEBUDDY {
        return project_logs::candidate(adapter, root, path);
    }
    if super::external::supported(adapter) {
        return super::external::candidate(adapter, root, path);
    }
    if adapter == super::antigravity::ADAPTER {
        return path.starts_with(root) && super::antigravity::conversation_id(path).is_some();
    }
    if adapter == super::kiro::ADAPTER {
        return path.starts_with(root) && super::kiro::is_transcript(path);
    }
    if adapter == super::cline::ADAPTER {
        return path.starts_with(root) && super::cline::is_source(path);
    }
    if matches!(adapter, "cursor" | "grok-build") {
        return path.starts_with(root) && super::grok_build::session_key(path).is_some();
    }
    if adapter == "copilot" {
        return path.starts_with(root) && super::copilot::session_key(path).is_some();
    }
    if adapter == "trae-summary" {
        return path.starts_with(root) && super::trae::summary_id(path).is_some();
    }
    if adapter == "gemini-cli" {
        return path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("session-"))
            && matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("json" | "jsonl")
            )
            && (path
                .parent()
                .and_then(|dir| dir.file_name())
                .is_some_and(|name| name == "chats")
                || path == root);
    }
    if !matches!(adapter, "claude-code" | "qoder") {
        return is_log_candidate(path);
    }
    if path.extension().is_none_or(|ext| ext != "jsonl") {
        return false;
    }
    if root == path {
        return true;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let parts: Vec<_> = relative.iter().collect();
    match (adapter, parts.as_slice()) {
        ("claude-code", [migration, projects, _, _]) if claude_archive(root) => {
            migration.to_string_lossy().starts_with("migration-") && projects == &"projects"
        }
        ("claude-code", [_] | [_, _]) if !claude_archive(root) => true,
        ("qoder", [_] | [_, _]) => true,
        ("qoder", [_, dir, _]) => dir == &"transcript",
        _ => false,
    }
}

fn is_log_candidate(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jsonl" | "json" | "zst" | "zstd" | "log"
    )
}

fn walk_history_dir(
    dir: &std::path::Path,
    adapter: &str,
    out: &mut Vec<(std::time::SystemTime, PathBuf)>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let kiro = adapter == super::kiro::ADAPTER;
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
            if !(kiro && name == "snapshots")
                && !matches!(
                    name.as_ref(),
                    "tool-results" | "file-history" | "attachments" | "debug-logs" | "node_modules"
                )
            {
                walk_history_dir(&path, adapter, out);
            }
        } else if ft.is_file()
            && (if kiro {
                super::kiro::is_transcript(&path)
            } else {
                is_log_candidate(&path)
            } || super::external::supported(adapter)
                && super::external::database(adapter, &path))
        {
            let mtime = fs::metadata(&path)
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            out.push((mtime, path));
        }
    }
}

fn collect_initial_history_files(watch_entries: &[(String, PathBuf)]) -> Vec<PathBuf> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for (adapter, root) in watch_entries {
        let mut candidates = Vec::new();
        if root.is_dir() {
            walk_history_dir(root, adapter, &mut candidates);
        } else if let Ok(time) = root.metadata().and_then(|meta| meta.modified()) {
            candidates.push((time, root.clone()));
        }
        found.extend(
            candidates
                .into_iter()
                .filter(|(_, path)| source_candidate(adapter, root, path)),
        );
    }
    found.sort_unstable_by_key(|item| std::cmp::Reverse(item.0));
    found.into_iter().map(|(_, p)| p).collect()
}

fn queue_path(personal: bool) -> PathBuf {
    data_dir().join(if personal {
        "collector-live-queue"
    } else {
        "collector-queue"
    })
}

pub(crate) fn queue_depth(personal: bool) -> anyhow::Result<usize> {
    let current = super::queue::depth(&queue_path(personal))?;
    if personal && data_dir().join("machine.key").is_file() {
        return Ok(current + super::queue::depth(&queue_path(false))?);
    }
    Ok(current)
}

fn personal_live_change(baseline: bool, cursor: u64, reset: bool, newly_created: bool) -> bool {
    !baseline && !reset && (cursor > 0 || newly_created)
}

fn legacy_windows(path: &std::path::Path) -> anyhow::Result<Vec<PathBuf>> {
    let queue = Queue::open(path)?;
    let mut paths = queue.ready_files()?;
    paths.extend(queue.pending_files()?);
    Ok(paths)
}

struct ExtractionWorker {
    cfg: AppConfig,
    store: SqliteStore,
    graph: Arc<RwLock<NeuronGraph>>,
    allowed: Option<Arc<AtomicBool>>,
    events: TelemetryHub,
    offline_fallback: bool,
    prompts: PromptSource,
}

async fn process_ready(queue: Queue, worker: ExtractionWorker) {
    let ExtractionWorker {
        cfg,
        store,
        graph,
        allowed,
        events,
        offline_fallback,
        prompts,
    } = worker;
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
    // Earlier clients left sealed and unsealed windows in collector-queue. Only a
    // paired workspace with the original extraction capability may drain them.
    // Snapshot paths once. Never adopt new files written by a legacy daemon.
    let mut legacy = Vec::new();
    if offline_fallback && allowed.is_some() && queue_path(false).is_dir() {
        if llm.can_extract_sessions() {
            match legacy_windows(&queue_path(false)) {
                Ok(paths) => legacy = paths,
                Err(error) => {
                    warn!(%error, "pending extraction windows retained for retry on restart")
                }
            }
        } else {
            info!("Pending extraction windows retained until session extraction is available");
        }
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
        legacy.retain(|path| path.exists());
        let files = legacy.iter().cloned().chain(files);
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
                    refresh::invalidate(&graph);
                    if let Err(error) =
                        refresh::ensure_async(&graph, &store, &embedding_index).await
                    {
                        warn!(%error, "Graph refresh deferred to next read");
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

    let watch_entries = source_roots(&cfg);

    if watch_entries.is_empty() {
        info!("passive collector: no configured agent log directories");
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
        ExtractionWorker {
            cfg,
            store: store.clone(),
            graph,
            allowed: allowed.clone(),
            events: telemetry.clone(),
            offline_fallback,
            prompts,
        },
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

        let mut watched = HashSet::new();
        for (adapter, dir) in watch_entries.iter().filter(|(_, path)| path.exists()) {
            if let Err(e) = watcher.watch(dir, RecursiveMode::Recursive) {
                warn!("collector failed to watch {} ({:?}): {}", adapter, dir, e);
            } else {
                watched.insert(dir.clone());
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
        let initial_roots: Vec<_> = watch_entries
            .iter()
            .filter(|(_, path)| path.exists())
            .cloned()
            .collect();
        let history = collect_initial_history_files(&initial_roots);
        let mut claude_sources = preferred_claude_sources(&watch_entries, &history);
        let mut history_queue: std::collections::VecDeque<PathBuf> = history.into();
        let mut history_total = history_queue.len();
        let mut history_done = 0usize;
        let mut native_revisions: HashMap<PathBuf, _> = HashMap::new();
        if history_total > 0 {
            info!(
                total = history_total,
                "passive collector: starting full local history sweep"
            );
        }
        let mut tick = tokio::time::interval(Duration::from_secs(idle.as_secs().min(5)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut next_discovery = Instant::now() + Duration::from_secs(5);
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
                    let mut ready: Vec<_> = deferred.drain().collect();
                    if Instant::now() >= next_discovery {
                        next_discovery = Instant::now() + Duration::from_secs(5);
                        let mut new_roots = Vec::new();
                        watched.retain(|path| {
                            if path.exists() { return true; }
                            let _ = watcher.unwatch(path);
                            false
                        });
                        for (adapter, path) in &watch_entries {
                            if !watched.contains(path) && path.exists()
                                && watcher.watch(path, RecursiveMode::Recursive).is_ok()
                            {
                                watched.insert(path.clone());
                                new_roots.push((adapter.clone(), path.clone()));
                            }
                        }
                        let files = collect_initial_history_files(&new_roots);
                        if personal {
                            ready.extend(watch_entries.iter()
                                .filter(|(adapter, path)| (adapter == "opencode" || super::external::supported(adapter)) && path.is_file())
                                .filter(|(_, path)| !new_roots.iter().any(|(_, new_path)| new_path == path))
                                .map(|(_, path)| path.clone()));
                            // SQLite may only change its WAL while an agent is running.
                            ready.extend(native_revisions.keys().filter(|path| path.is_file()).cloned());
                            let removed: Vec<_> = native_revisions.keys().filter(|path| !path.is_file()).cloned().collect();
                            for path in removed {
                                native_revisions.remove(&path);
                                if let Some((adapter, _)) = watch_entries.iter().find(|(adapter, root)| {
                                    super::external::supported(adapter) && source_candidate(adapter, root, &path)
                                }) {
                                    if let Err(error) = store.reconcile_external_sessions(&path.to_string_lossy(), adapter, &[]) {
                                        warn!(%error, "could not refresh removed session source");
                                    }
                                }
                            }
                            ready.sort_unstable();
                            ready.dedup();
                        }
                        history_total += files.len();
                        history_queue.extend(files);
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
                    (ready, false)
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
                let path = super::external::database_for_wal(&path).unwrap_or(path);
                if !path.is_file() {
                    continue;
                }
                let Some((adapter, root)) = watch_entries.iter().find(|(adapter, base)| {
                    path.starts_with(base) && source_candidate(adapter, base, &path)
                }) else {
                    continue;
                };
                let external = super::external::supported(adapter);
                if matches!(adapter.as_str(), "claude-history" | "opencode") || external {
                    if personal {
                        if external
                            && !root
                                .canonicalize()
                                .ok()
                                .zip(path.canonicalize().ok())
                                .is_some_and(|(root, path)| path.starts_with(root))
                        {
                            continue;
                        }
                        let history_store = store.clone();
                        let history_path = path.clone();
                        let opencode = adapter == "opencode";
                        let revision =
                            (opencode || external).then(|| super::opencode::source_revision(&path));
                        if revision.is_some() && native_revisions.get(&path) == revision.as_ref() {
                            continue;
                        }
                        let history_adapter = adapter.clone();
                        match tokio::task::spawn_blocking(move || {
                            if external {
                                super::external::index(
                                    &history_store,
                                    &history_path,
                                    &history_adapter,
                                )
                            } else if opencode {
                                super::opencode::index_file(&history_store, &history_path)
                            } else {
                                super::claude_history::index_file(&history_store, &history_path)
                            }
                        })
                        .await
                        {
                            Ok(Ok(count)) => {
                                if let Some(revision) = revision {
                                    native_revisions.insert(path, revision);
                                }
                                if count > 0 {
                                    let agent = if external || opencode {
                                        adapter
                                    } else {
                                        "claude-code"
                                    };
                                    telemetry.publish(
                                        "session_updated",
                                        serde_json::json!({"agent_product": agent}),
                                    );
                                }
                            }
                            Ok(Err(error)) => {
                                warn!(%adapter, %error, "could not index local history")
                            }
                            _ => {}
                        }
                    }
                    continue;
                }
                let archive = adapter == "claude-code" && claude_archive(root);
                if adapter == "claude-code"
                    && !select_claude_source(&mut claude_sources, &path, archive)
                {
                    continue;
                }
                let path_str = path.to_string_lossy().to_string();
                let cursor = match store.get_cursor(&path_str) {
                    Ok(cursor) => cursor,
                    Err(error) => {
                        warn!(%adapter, %error, "collector could not read the source cursor");
                        continue;
                    }
                };
                let parse_adapter = adapter.clone();
                let parse_path = path.clone();
                let roles = (personal && adapter == "codex" && (baseline || cursor == 0))
                    .then(|| (store.roles.clone(), root.clone()));
                let repair = (baseline
                    && personal
                    && cursor > 0
                    && matches!(
                        adapter.as_str(),
                        "antigravity" | "cline" | "cursor" | "trae-summary" | "copilot"
                    ))
                .then(|| (store.clone(), root.clone()));
                let Ok(Ok(delta)) = tokio::task::spawn_blocking(move || {
                    if let Some((roles, root)) = roles {
                        if root
                            .canonicalize()
                            .ok()
                            .zip(parse_path.canonicalize().ok())
                            .is_some_and(|(root, file)| file.starts_with(root))
                        {
                            roles.observe(&parse_path);
                        }
                    }
                    let delta = parse_log_delta(&parse_adapter, &parse_path, cursor)?;
                    if let Some((db, root)) = repair {
                        if delta.new_offset == cursor
                            && !delta.session_id.is_empty()
                            && db
                                .session_workspace(&delta.session_id)
                                .is_ok_and(|v| v.is_none())
                            && root
                                .canonicalize()
                                .ok()
                                .zip(parse_path.canonicalize().ok())
                                .is_some_and(|(dir, file)| file.starts_with(dir))
                        {
                            if let Some(workspace) = delta.workspace_path.clone().or_else(|| {
                                super::workspace::from_metadata(&parse_adapter, &parse_path)
                            }) {
                                if let Err(error) = db.fill_session_workspace(
                                    &delta.session_id,
                                    &delta.agent_product,
                                    &parse_path,
                                    &workspace,
                                ) {
                                    warn!(%error, "could not restore session workspace");
                                }
                            }
                        }
                    }
                    Ok::<_, std::io::Error>(delta)
                })
                .await
                else {
                    continue;
                };
                if delta.new_offset == cursor {
                    if personal && baseline {
                        let id = if delta.session_id.is_empty() {
                            store.session_for_source(&path_str).ok().flatten()
                        } else {
                            Some(delta.session_id)
                        };
                        if let Some(id) = id {
                            refresh_transcript_search(&store, adapter, &path, &id, None).await;
                        }
                    }
                    continue;
                }
                let codex = adapter.eq_ignore_ascii_case("codex");
                let dsh = adapter.eq_ignore_ascii_case("dsh");
                let snapshot = matches!(
                    adapter.as_str(),
                    "gemini-cli"
                        | project_logs::KIMI
                        | project_logs::KIMI_WORK
                        | super::antigravity::ADAPTER
                        | super::kiro::ADAPTER
                        | super::cline::ADAPTER
                );
                let native_index =
                    snapshot || matches!(adapter.as_str(), "copilot" | "cursor" | "trae-summary");
                let known_messages = codex
                    || dsh
                    || adapter.eq_ignore_ascii_case("workbuddy")
                    || indexed_jsonl(adapter)
                    || adapter == "grok-build"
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
                    let mission = delta
                        .mission
                        .as_deref()
                        .and_then(transcript_text)
                        .map(|text| {
                            redact(&crate::quality::answer_text(&text))
                                .chars()
                                .take(260)
                                .collect::<String>()
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .filter(|s| !s.is_empty());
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
                    let full_reindex = delta.reset || cursor == 0;
                    let workspace = if adapter == "workbuddy" {
                        super::adapters::workbuddy_workspace(delta.workspace_path.as_deref())
                    } else {
                        delta.workspace_path.as_deref()
                    };
                    if let Err(error) = store.observe_session_with_times(
                        crate::storage::sqlite::SessionObservation {
                            session_id: &delta.session_id,
                            agent_product: &delta.agent_product,
                            workspace_path: workspace,
                            mission: mission.as_deref(),
                            rolling_digest: digest.as_deref(),
                            status: if codex || dsh {
                                delta.status
                            } else if native_index && baseline {
                                Some("idle")
                            } else {
                                Some("active")
                            },
                        },
                        delta.times,
                        (snapshot
                            || indexed_jsonl(adapter)
                            || adapter == "workbuddy"
                            || dialogue_clock(adapter))
                            && full_reindex,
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

                let newly_created = personal
                    && !baseline
                    && cursor == 0
                    && fs::metadata(&path).is_ok_and(|file| {
                        file.created().is_ok_and(|time| time >= started_at)
                            && file.modified().is_ok_and(|time| time >= started_at)
                    });
                let extract = !archive
                    && queue_new_windows
                    && (!personal
                        || personal_live_change(baseline, cursor, delta.reset, newly_created));
                let chunks = if extract {
                    let user_turns: HashSet<_> = delta
                        .turns
                        .iter()
                        .filter(|turn| turn.role == "user")
                        .filter_map(|turn| user_keyword_text(&turn.text))
                        .collect();
                    delta
                        .chunks
                        .into_iter()
                        .filter_map(|text| {
                            let cleaned = transcript_text(&text);
                            let user = cleaned
                                .as_ref()
                                .is_some_and(|text| user_turns.contains(text));
                            if personal || user {
                                cleaned.map(|text| (text, user))
                            } else {
                                Some((text, false))
                            }
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                };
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
                                if adapter == "workbuddy" {
                                    super::adapters::workbuddy_workspace(
                                        delta.workspace_path.as_deref(),
                                    )
                                    .map(str::to_owned)
                                } else {
                                    delta.workspace_path.clone()
                                },
                            )
                        });
                    if window.workspace.is_none() {
                        window.workspace = if adapter == "workbuddy" {
                            super::adapters::workbuddy_workspace(delta.workspace_path.as_deref())
                                .map(str::to_owned)
                        } else {
                            delta.workspace_path.clone()
                        };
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
                    crate::storage::sqlite::CursorUpdate {
                        source_path: &path_str,
                        adapter_name: adapter,
                        session_id: observed.then_some(delta.session_id.as_str()),
                        previous_offset: cursor,
                        byte_offset: delta.new_offset,
                        reset: delta.reset,
                    },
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
                let parsed_index = snapshot || indexed_jsonl(adapter);
                if personal && adapter != "trae-summary" && (observed || parsed_index) {
                    let update = parsed_index.then_some(NativeIndexDelta {
                        previous_offset: cursor,
                        offset: delta.new_offset,
                        reset: delta.reset,
                        turns: delta.turns,
                    });
                    refresh_transcript_search(&store, adapter, &path, &delta.session_id, update)
                        .await;
                }
            }
        }
    });
}

struct NativeIndexDelta {
    previous_offset: u64,
    offset: u64,
    reset: bool,
    turns: Vec<super::adapters::TranscriptTurn>,
}

// These sources previously recorded the time of import. Rebuild once on
// the next personal baseline, including logs with unchanged cursors.
fn dialogue_clock(adapter: &str) -> bool {
    matches!(adapter, "dsh" | "codex" | "grok-build" | "claude-code")
}

async fn refresh_transcript_search(
    store: &SqliteStore,
    adapter: &str,
    path: &std::path::Path,
    session: &str,
    update: Option<NativeIndexDelta>,
) {
    let store = store.clone();
    let adapter = adapter.to_owned();
    let path = path.to_owned();
    let session = session.to_owned();
    let result = tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let path_str = path.to_string_lossy();
        let Some((preferred_adapter, preferred_path)) = store.session_source(&session)? else {
            return Ok(());
        };
        if adapter != preferred_adapter || path_str != preferred_path {
            return Ok(());
        }
        if indexed_jsonl(&adapter) {
            let current_offset = store.get_cursor(&path_str)?;
            let revision = format!("native-v1:{current_offset}");
            if store.transcript_index_current(&session, &path_str, &revision)? {
                return Ok(());
            }
            if let Some(delta) = update.filter(|delta| delta.offset == current_offset) {
                if delta.reset || delta.previous_offset == 0 {
                    return store.index_transcript(&session, &path_str, &revision, &delta.turns);
                }
                if store.transcript_index_current(
                    &session,
                    &path_str,
                    &format!("native-v1:{}", delta.previous_offset),
                )? {
                    return store.append_transcript_index(
                        &session,
                        &path_str,
                        &revision,
                        &delta.turns,
                    );
                }
            }
            let baseline = parse_log_delta(&adapter, &path, 0)?;
            if baseline.session_id == session && baseline.new_offset == current_offset {
                return store.index_transcript(&session, &path_str, &revision, &baseline.turns);
            }
            return Ok(());
        }
        let metadata = path.metadata()?;
        let modified = metadata
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos();
        let version = if dialogue_clock(&adapter) {
            "dialogue-v2"
        } else {
            "1"
        };
        let revision = format!("{version}:{}:{modified}", metadata.len());
        if store.transcript_index_current(&session, &path_str, &revision)? {
            return Ok(());
        }
        if matches!(
            adapter.as_str(),
            "gemini-cli"
                | project_logs::KIMI
                | project_logs::KIMI_WORK
                | super::antigravity::ADAPTER
                | super::kiro::ADAPTER
                | super::cline::ADAPTER
        ) {
            if let Some(delta) = update {
                if delta.offset == store.get_cursor(&path_str)? {
                    return store.index_transcript(&session, &path_str, &revision, &delta.turns);
                }
            }
        }
        let turns = super::adapters::read_transcript(&adapter, &path, &session)?;
        store.index_transcript(&session, &path_str, &revision, &turns)
    })
    .await;
    if let Ok(Err(error)) = result {
        tracing::debug!(%error, "local transcript search index could not be refreshed");
    }
}

fn preferred_claude_sources(
    entries: &[(String, PathBuf)],
    paths: &[PathBuf],
) -> HashMap<std::ffi::OsString, (PathBuf, bool)> {
    let mut selected = HashMap::new();
    for path in paths {
        if let Some((_, root)) = entries.iter().find(|(adapter, root)| {
            adapter == "claude-code"
                && path.starts_with(root)
                && source_candidate(adapter, root, path)
        }) {
            select_claude_source(&mut selected, path, claude_archive(root));
        }
    }
    selected
}

fn select_claude_source(
    selected: &mut HashMap<std::ffi::OsString, (PathBuf, bool)>,
    path: &std::path::Path,
    archive: bool,
) -> bool {
    let Some(name) = path.file_name() else {
        return false;
    };
    let rank = |file: &std::path::Path, archived: bool| {
        let metadata = file.metadata().ok();
        (
            !archived,
            metadata.as_ref().map_or(0, |meta| meta.len()),
            metadata.and_then(|meta| meta.modified().ok()),
            file.to_path_buf(),
        )
    };
    if let Some((known, archived)) = selected.get(name) {
        if known == path {
            return true;
        }
        if known.is_file() && rank(known, *archived) >= rank(path, archive) {
            return false;
        }
    }
    selected.insert(name.to_owned(), (path.to_owned(), archive));
    true
}

#[cfg(test)]
mod source_tests {
    use super::*;

    #[test]
    fn old_edge_backlog_keeps_ready_before_pending_and_ignores_partial_writes() {
        let dir = std::env::temp_dir().join(format!("amem-edge-{}", ulid::Ulid::new()));
        let queue = super::Queue::open(&dir).unwrap();
        let pending = dir.join("pending").join("a.json");
        let ready = dir.join("ready").join("b.json");
        let tmp = dir.join("pending").join("a.tmp");
        for file in [&pending, &ready, &tmp] {
            std::fs::write(file, b"{}").unwrap();
        }
        assert_eq!(
            super::legacy_windows(&dir).unwrap(),
            vec![ready.clone(), pending.clone()]
        );
        assert_eq!(queue.pending_files().unwrap().len(), 1);
        for file in [pending, ready, tmp] {
            std::fs::remove_file(file).unwrap();
        }
        for path in [dir.join("ready"), dir.join("pending"), dir] {
            std::fs::remove_dir(path).unwrap();
        }
    }

    #[test]
    fn claude_scan_prefers_live_then_fullest_backup_and_ignores_sidecars() {
        let root = std::env::temp_dir().join(format!("amem-claude-sources-{}", ulid::Ulid::new()));
        let live = root.join("projects");
        let backups = root.join("backups");
        let live_session = live.join("project/root.jsonl");
        let large_copy = backups.join("migration-1/projects/project/archived.jsonl");
        let small_copy = backups.join("migration-2/projects/project/archived.jsonl");
        for (path, data) in [
            (&live_session, "one"),
            (&live.join("project/root.meta.json"), "metadata"),
            (&live.join("project/root/subagents/agent-x.jsonl"), "child"),
            (
                &backups.join("migration-1/projects/project/root.jsonl"),
                "longer copy",
            ),
            (
                &backups.join("other/projects/project/unrelated.jsonl"),
                "unrelated",
            ),
            (&large_copy, "fuller conversation"),
            (&small_copy, "shorter"),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data).unwrap();
        }
        let entries = [
            ("claude-code".to_owned(), live),
            ("claude-code".to_owned(), backups),
        ];
        let paths = collect_initial_history_files(&entries);
        assert_eq!(paths.len(), 4);
        let preferred = preferred_claude_sources(&entries, &paths);
        assert_eq!(
            preferred[std::ffi::OsStr::new("root.jsonl")],
            (live_session, false)
        );
        assert_eq!(
            preferred[std::ffi::OsStr::new("archived.jsonl")],
            (large_copy, true)
        );
        // Files are contained under this test's unique temporary directory.
        for path in [
            &small_copy,
            &preferred[std::ffi::OsStr::new("root.jsonl")].0,
        ] {
            assert!(path.starts_with(&root));
        }
        fs::remove_dir_all(root).unwrap();
    }
}
