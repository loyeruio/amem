use super::review_analysis::{analyze, open_question, Observations};
use super::server::AppState;
use super::transcript::{is_dialogue, load_visible, local_source};
use crate::collector::adapters::{review_codex, TranscriptTurn};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Semaphore;

const UNAVAILABLE: (StatusCode, &str) = (StatusCode::NOT_FOUND, "Project or session unavailable");
const FAILED: (StatusCode, &str) = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "Could not load this review",
);
const INVALID: (StatusCode, &str) = (StatusCode::BAD_REQUEST, "Invalid review parameters");
pub(super) static READS: Semaphore = Semaphore::const_new(1);
type Response = Result<Json<Value>, (StatusCode, &'static str)>;

#[derive(Deserialize)]
pub(super) struct Catalog {
    project: Option<String>,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    background: bool,
}
#[derive(Deserialize)]
pub(super) struct Session {
    project: String,
    session_id: String,
    before: Option<usize>,
}

pub(super) async fn overview(
    State(state): State<AppState>,
    axum::Extension(runtime): axum::Extension<crate::personal::Runtime>,
    Query(input): Query<Catalog>,
) -> Response {
    if input.offset > 1_000_000
        || input
            .project
            .as_ref()
            .is_some_and(|s| s.is_empty() || s.len() > 256)
    {
        return Err(INVALID);
    }
    tokio::task::spawn_blocking(move || {
        let projects = state
            .store
            .review_catalog(input.background)
            .map_err(|_| FAILED)?;
        let Some(id) = input.project else {
            return Ok(Json(json!({"projects":projects})));
        };
        let project = projects
            .into_iter()
            .find(|p| p.id == id)
            .ok_or(UNAVAILABLE)?;
        let mut page = state
            .store
            .review_page(&project, input.offset, input.background)
            .map_err(|_| FAILED)?;
        runtime.name_review_sessions(&state, &mut page.sessions);
        for note in &mut page.notes {
            if open_question(&note.text) {
                note.kind = "open".into()
            }
        }
        let next = page.more.then(|| input.offset + page.sessions.len());
        Ok(Json(
            json!({"project":project,"page":page,"next_offset":next}),
        ))
    })
    .await
    .map_err(|_| FAILED)?
}

// The query and review usually refer to the same large transcript. Keep one
// parsed view for the handoff. Never store raw events, command bodies or files.
use crate::storage::project_identity::ProjectIndex;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant, SystemTime};
#[path = "codex_pages.rs"]
pub(super) mod pages;
const REUSE: Duration = Duration::from_secs(30);
static RECENT: Mutex<Option<Recent>> = Mutex::new(None);

struct Recent {
    owner: Weak<ProjectIndex>,
    stamp: Stamp,
    saved: Instant,
    log: WorkLog,
    last_event: bool,
}

#[derive(Clone, PartialEq)]
struct Stamp {
    session: String,
    path: std::path::PathBuf,
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    change: (u64, i64, i64),
    samples: u64,
}

impl Stamp {
    fn read(path: &std::path::Path, session: &str) -> Option<Self> {
        Self::read_prefix(path, session, None).map(|(stamp, _)| stamp)
    }

    fn follows(&self, old: &Self) -> bool {
        if self.path.extension().is_none_or(|e| e != "jsonl")
            || self.session != old.session
            || self.path != old.path
            || self.size <= old.size
            || self.created != old.created
        {
            return false;
        }
        #[cfg(unix)]
        if self.change.0 != old.change.0 {
            return false;
        }
        #[cfg(not(unix))]
        if self.created.is_none() {
            return false;
        }
        Self::read_prefix(&self.path, &self.session, Some(old.size)).is_some_and(
            |(check, newline)| {
                newline
                    && check.samples == old.samples
                    && check.modified == self.modified
                    && check.created == self.created
            },
        )
    }

    fn read_prefix(
        path: &std::path::Path,
        session: &str,
        limit: Option<u64>,
    ) -> Option<(Self, bool)> {
        use std::hash::Hasher;
        use std::io::{Read, Seek, SeekFrom};
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        if !matches!(path.extension()?.to_str()?, "jsonl" | "zst" | "zstd") {
            return None;
        }
        // Open again even for a hit. A file can disappear or lose permission.
        let mut file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        let size = limit.unwrap_or(meta.len());
        if size > meta.len() {
            return None;
        }
        if !meta.is_file() || size < 4 * 1024 * 1024 {
            return None;
        }
        let mut digest = std::collections::hash_map::DefaultHasher::new();
        let mut block = [0u8; 4096];
        for pos in [0, size / 2, size - 4096] {
            file.seek(SeekFrom::Start(pos)).ok()?;
            file.read_exact(&mut block).ok()?;
            digest.write(&block);
        }
        Some((
            Self {
                path: path.to_owned(),
                session: session.to_owned(),
                size,
                modified: meta.modified().ok()?,
                created: meta.created().ok(),
                #[cfg(unix)]
                change: (meta.ino(), meta.ctime(), meta.ctime_nsec()),
                samples: digest.finish(),
            },
            block[4095] == b'\n',
        ))
    }
}

fn remember(
    owner: &Arc<ProjectIndex>,
    stamp: Stamp,
    log: &WorkLog,
    last_event: bool,
    saved: Instant,
) {
    if log.turns.len() > 4096
        || log
            .turns
            .iter()
            .map(|t| t.text.len() + t.role.len())
            .sum::<usize>()
            > 2 * 1024 * 1024
    {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let Ok(mut slot) = RECENT.lock() else {
        return;
    };
    let expires = REUSE.saturating_sub(saved.elapsed());
    *slot = Some(Recent {
        last_event,
        owner: Arc::downgrade(owner),
        stamp,
        saved,
        log: log.clone(),
    });
    runtime.spawn(async move {
        tokio::time::sleep(expires).await;
        if let Ok(mut slot) = RECENT.lock() {
            if slot.as_ref().is_some_and(|r| r.saved == saved) {
                *slot = None;
            }
        }
    });
}

#[derive(Clone)]
pub(super) struct WorkLog {
    pub source: &'static str,
    pub turns: Vec<TranscriptTurn>,
    pub events: Observations,
    pub partial: bool,
}

// Call only after checking session membership and obtaining the read permit.
pub(super) fn load_work(state: &AppState, session: &str) -> Result<WorkLog, &'static str> {
    let (adapter, path) = local_source(state, session).ok_or("offline")?;
    let stamp = if adapter == "codex" {
        Stamp::read(&path, session)
    } else {
        None
    };
    let previous = stamp.as_ref().and_then(|key| {
        let slot = RECENT.lock().ok()?;
        let r = slot.as_ref()?;
        (r.saved.elapsed() < REUSE
            && r.stamp.session == key.session
            && r.stamp.path == key.path
            && r.owner.ptr_eq(&Arc::downgrade(&state.store.projects)))
        .then(|| (r.stamp.clone(), r.log.clone(), r.last_event, r.saved))
    });
    let mut last_event = false;
    let mut saved = Instant::now();
    let mut offset = 0;
    let mut prefix = Vec::new();
    let mut events = Observations::default();
    if let (Some(key), Some((old, log, event, start))) = (&stamp, previous) {
        if key == &old {
            return Ok(log);
        }
        if !log.partial && key.follows(&old) {
            offset = old.size;
            last_event = event;
            saved = start;
            prefix = log.turns;
            events = log.events;
        }
    }
    let (mut turns, partial) = if stamp.is_some() && path.extension().is_some_and(|e| e == "jsonl")
    {
        crate::collector::adapters::resume_codex(
            &path,
            session,
            offset,
            prefix,
            &mut last_event,
            Some(&mut |turn, item| events.observe(turn, item)),
        )
        .ok()
    } else if adapter == "codex" {
        review_codex(&path, session, &mut |turn, item| events.observe(turn, item)).ok()
    } else {
        load_visible(&adapter, &path, session)
            .ok()
            .map(|turns| (turns, adapter == "claude-history"))
    }
    .ok_or("unreadable")?;
    turns.retain(is_dialogue);
    let log = WorkLog {
        source: if adapter == "codex" {
            "native"
        } else {
            "dialogue"
        },
        turns,
        events,
        partial,
    };
    if let Some(key) = stamp {
        if Stamp::read(&path, session).as_ref() == Some(&key) {
            remember(&state.store.projects, key, &log, last_event, saved);
        }
    }
    Ok(log)
}

pub(super) async fn tasks(State(state): State<AppState>, Query(input): Query<Session>) -> Response {
    if input.project.is_empty()
        || input.project.len() > 256
        || input.session_id.is_empty()
        || input.session_id.len() > 2048
    {
        return Err(INVALID);
    }
    // One large scan per process. Keep the permit until any cancelled blocking
    // read has actually finished. Do not hold the store lock while parsing.
    let permit = READS.acquire().await.map_err(|_| FAILED)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let session = &input.session_id;
        if !state
            .store
            .review_member(&input.project, session)
            .map_err(|_| FAILED)?
        {
            return Err(UNAVAILABLE);
        }
        let WorkLog {
            source,
            turns,
            events,
            partial,
        } = match load_work(&state, session) {
            Ok(log) => log,
            Err(reason) => return Ok(Json(json!({"source":reason,"tasks":[]}))),
        };
        let page = analyze(turns, events, partial, input.before).ok_or(INVALID)?;
        Ok(Json(json!({"source":source,
            "session_id":session, "tasks":page.tasks, "limited":page.limited,
            "total":page.total, "through":page.through, "older":page.older})))
    })
    .await
    .map_err(|_| FAILED)?
}
