use super::adapters::{transcript_text, ParsedLogDelta};
use crate::protocol::types::ParseActivity;
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::{fs, io, path::Path, time::UNIX_EPOCH};

pub(super) fn summary_id(path: &Path) -> Option<&str> {
    if path.extension()? != "jsonl" {
        return None;
    }
    let key = path
        .file_stem()?
        .to_str()?
        .strip_prefix("session_memory_")?;
    (key.len() == 24 && key.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(key)
}

#[derive(Serialize)]
pub(crate) struct Summary {
    id: String,
    date: Option<String>,
    timestamp: i64,
    intent: String,
    outcome: String,
    actions: Vec<String>,
    learned: Vec<String>,
}

fn read(path: &Path) -> io::Result<Vec<Summary>> {
    let metadata = path.metadata()?;
    if metadata.len() > 4 * 1024 * 1024 || summary_id(path).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported TRAE session summary",
        ));
    }
    let bytes = fs::read(path)?;
    let fallback_time = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_else(crate::config::now_ts);
    let rows: Vec<Value> = bytes
        .split(|&byte| byte == b'\n')
        .filter_map(|line| {
            serde_json::from_slice(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)).ok()
        })
        .collect();
    let local_time = |note: &Value| {
        chrono::NaiveDateTime::parse_from_str(
            note["message_summary_time"].as_str()?,
            "%Y-%m-%d %H:%M:%S",
        )
        .ok()
        .map(|time| time.and_utc().timestamp())
    };
    let observed_time = |note: &Value| {
        note["compact_summary_meta"]["created_at_ms"]
            .as_i64()
            .filter(|time| *time > 0)
            .map(|time| time / 1000)
    };
    let offset = rows
        .iter()
        .filter_map(|note| Some(local_time(note)? - observed_time(note)?))
        .find(|offset| offset.abs() <= 14 * 3600 && *offset % 900 == 0);
    let text = |note: &Value, key: &str| {
        note[key]
            .as_str()
            .and_then(transcript_text)
            .map(|text| text.chars().take(1400).collect::<String>())
            .unwrap_or_default()
    };
    let list = |note: &Value, key: &str| {
        note[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| transcript_text(entry.as_str()?))
            .take(8)
            .map(|text| text.chars().take(500).collect::<String>())
            .collect::<Vec<_>>()
    };
    let mut notes = Vec::new();
    for note in rows {
        let intent = text(&note, "intent");
        let outcome = text(&note, "outcome");
        if intent.is_empty() && outcome.is_empty() {
            continue;
        }
        let id = note["message_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 128)
            .map(str::to_owned)
            .unwrap_or_else(|| crate::config::sha256_hex(&format!("{intent}\n{outcome}")));
        let timestamp = observed_time(&note)
            .or_else(|| Some(local_time(&note)? - offset?))
            .unwrap_or(fallback_time);
        notes.push(Summary {
            id,
            timestamp,
            intent,
            outcome,
            date: local_time(&note)
                .and_then(|_| note["message_summary_time"].as_str().map(str::to_owned)),
            actions: list(&note, "actions"),
            learned: list(&note, "learned"),
        });
    }
    notes.sort_by(|a, b| a.date.cmp(&b.date).then(a.timestamp.cmp(&b.timestamp)));
    Ok(notes)
}

pub(crate) fn read_summaries(paths: &[std::path::PathBuf], id: &str) -> Vec<Summary> {
    let Some(key) = id.strip_prefix("trae:") else {
        return Vec::new();
    };
    let mut unique = HashMap::new();
    for path in paths.iter().filter(|path| summary_id(path) == Some(key)) {
        for note in read(path).unwrap_or_default() {
            unique.entry(note.id.clone()).or_insert(note);
        }
    }
    let mut notes: Vec<_> = unique.into_values().collect();
    notes.sort_by(|a, b| {
        b.date
            .cmp(&a.date)
            .then(b.timestamp.cmp(&a.timestamp))
            .then(a.id.cmp(&b.id))
    });
    notes.truncate(50);
    notes
}

pub(super) fn parse(path: &Path, cursor: u64) -> io::Result<ParsedLogDelta> {
    let key = summary_id(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a TRAE session summary"))?;
    let metadata = path.metadata()?;
    let mut hash = DefaultHasher::new();
    "trae-summary-v2".hash(&mut hash);
    metadata.len().hash(&mut hash);
    metadata.modified()?.hash(&mut hash);
    let revision = (hash.finish() & ((1 << 52) - 1)).max(1);
    let notes = if revision == cursor {
        Vec::new()
    } else {
        read(path)?
    };
    let mission = notes
        .iter()
        .find(|note| !note.intent.is_empty())
        .map(|note| note.intent.clone());
    let progress = notes.last().map(|note| {
        if note.outcome.is_empty() {
            note.intent.clone()
        } else {
            note.outcome.clone()
        }
    });
    Ok(ParsedLogDelta {
        session_id: format!("trae:{key}"),
        agent_product: "trae".into(),
        workspace_path: workspace(path),
        mission,
        progress,
        status: (!notes.is_empty()).then_some("idle"),
        // These records are summaries created by TRAE. They never enter the original transcript or live extraction queue.
        chunks: Vec::new(),
        turns: Vec::new(),
        new_offset: revision,
        reset: cursor != 0 && cursor != revision,
        health: ParseActivity {
            valid: notes.len() as _,
            ..ParseActivity::default()
        },
        times: notes
            .first()
            .zip(notes.last())
            .map(|(first, last)| (first.timestamp.min(last.timestamp), last.timestamp)),
    })
}

pub(super) fn workspace(path: &Path) -> Option<String> {
    let project = path.parent()?.parent()?.file_name()?.to_str()?;
    let slug = project.split("--p2-").next()?;
    let name = if path
        .ancestors()
        .any(|part| part.file_name().is_some_and(|name| name == ".trae"))
    {
        "Trae"
    } else {
        "Trae CN"
    };
    super::workspace::editor_project(name, slug.strip_prefix('-').unwrap_or(slug))
}
