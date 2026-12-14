//! Owner-only feedback. This state is never added to prompts, preferences,
//! the shared profile store, memory indexing or synchronization.
use super::{
    data_dir, local_source, now_ts, save, unavailable, Api, AppState, Observation, Report,
    DIMENSIONS, FILE,
};
use crate::config::sha256_hex;
use axum::{
    extract::State,
    http::{header, StatusCode},
    response::IntoResponse,
    Json,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    sync::Mutex,
};
use ulid::Ulid;

static WRITES: Mutex<()> = Mutex::new(());
const KEEP: usize = 6;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum View {
    Consistent,
    ContextOnly,
    Changed,
    Misread,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Feedback {
    view: View,
    note: String,
    updated_at: i64,
}

impl Feedback {
    pub(super) fn allows_guidance(&self) -> bool {
        self.view == View::Consistent
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edit {
    revision: String,
    dimension: String,
    session_id: String,
    turn_index: usize,
    view: Option<View>,
    #[serde(default)]
    note: String,
    clear: bool,
}

fn read() -> anyhow::Result<Option<Report>> {
    let text = match fs::read_to_string(data_dir().join(FILE)) {
        Ok(text) => text,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut report: Report = serde_json::from_str(&text)?;
    if report.revision.is_empty() {
        report.revision = sha256_hex(&text);
    }
    for row in report.items.iter_mut().chain(&mut report.history) {
        if row.observed_at == 0 {
            row.observed_at = report.generated_at;
        }
    }
    Ok(Some(report))
}

fn for_display(state: &AppState, mut report: Report) -> Report {
    let mut availability = HashMap::new();
    for item in report.items.iter_mut().chain(&mut report.history) {
        item.available = *availability
            .entry(item.session_id.clone())
            .or_insert_with(|| local_source(state, &item.session_id).is_some());
    }
    report
}

pub(super) fn display(state: &AppState) -> Option<Report> {
    read()
        .ok()
        .flatten()
        .map(|report| for_display(state, report))
}

fn same_turn(a: &Observation, b: &Observation) -> bool {
    a.session_id == b.session_id && a.agent == b.agent && a.turn_index == b.turn_index
}

// A late import changes our sample, not the date of the event. Always retain
// the current sample. Fill the remaining slots with distinct, dated evidence.
fn combine(mut fresh: Report, old: Option<Report>) -> Report {
    let mut prior: Vec<_> = old
        .into_iter()
        .flat_map(|r| r.items.into_iter().chain(r.history))
        .collect();
    let mut counts = HashMap::new();
    let mut seen = HashSet::new();
    fresh.items.retain(|item| {
        !prior
            .iter()
            .any(|p| same_turn(item, p) && p.feedback.is_some() && p.dimension != item.dimension)
    });
    for item in &mut fresh.items {
        item.observed_at = fresh.generated_at;
        if let Some(previous) = prior
            .iter()
            .find(|p| same_turn(item, p) && p.feedback.is_some())
        {
            // Do not silently rephrase or reclassify a corrected interpretation.
            *item = previous.clone();
        }
        seen.insert((item.agent.clone(), item.session_id.clone(), item.turn_index));
        *counts.entry(item.dimension.clone()).or_insert(0usize) += 1;
    }
    prior.sort_by_key(|p| std::cmp::Reverse((p.timestamp, p.observed_at)));
    fresh.history = prior
        .into_iter()
        .filter(|p| {
            if !DIMENSIONS.contains(&p.dimension.as_str())
                || !seen.insert((p.agent.clone(), p.session_id.clone(), p.turn_index))
            {
                return false;
            }
            let count = counts.entry(p.dimension.clone()).or_default();
            *count += 1;
            *count <= KEEP
        })
        .collect();
    fresh.revision = Ulid::new().to_string();
    fresh
}

pub(super) fn publish(fresh: Report) -> anyhow::Result<()> {
    let _guard = WRITES
        .lock()
        .map_err(|_| anyhow::anyhow!("Observation lock unavailable"))?;
    // Merge at commit time, including edits made while the model was running.
    save(&combine(fresh, read()?))
}

fn apply(report: &mut Report, edit: Edit) -> Api<()> {
    if report.revision != edit.revision {
        return Err((
            StatusCode::CONFLICT,
            "Observations have changed. Reload before editing.",
        ));
    }
    let note = edit.note.trim();
    if !DIMENSIONS.contains(&edit.dimension.as_str())
        || edit.session_id.trim().is_empty()
        || edit.turn_index == 0
        || edit.clear == edit.view.is_some()
        || (edit.clear && !note.is_empty())
        || note.chars().count() > 240
        || note
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r')
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Invalid feedback or observation reference",
        ));
    }
    let selected = report
        .items
        .iter_mut()
        .chain(&mut report.history)
        .find(|r| {
            r.dimension == edit.dimension
                && r.session_id == edit.session_id
                && r.turn_index == edit.turn_index
        })
        .ok_or((StatusCode::NOT_FOUND, "Observation unavailable"))?;
    selected.feedback = edit.view.map(|view| Feedback {
        view,
        note: note.to_owned(),
        updated_at: now_ts(),
    });
    report.revision = Ulid::new().to_string();
    Ok(())
}

pub(crate) async fn feedback(
    State(state): State<AppState>,
    Json(edit): Json<Edit>,
) -> Api<impl IntoResponse> {
    let report = tokio::task::spawn_blocking(move || -> Api<Report> {
        let report = {
            let _guard = WRITES.lock().map_err(|_| unavailable())?;
            let mut report = read()
                .map_err(|_| unavailable())?
                .ok_or((StatusCode::NOT_FOUND, "No saved observations"))?;
            apply(&mut report, edit)?;
            save(&report).map_err(|_| unavailable())?;
            report
        };
        Ok(for_display(&state, report))
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(report)))
}
