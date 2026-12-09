use super::adapters::{transcript_text, ParsedLogDelta};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::{fs, io, path::Path, time::UNIX_EPOCH};

pub(super) fn parse(path: &Path, cursor: u64) -> io::Result<ParsedLogDelta> {
    let key = path.file_stem().and_then(|stem| stem.to_str()).and_then(|stem| stem.strip_prefix("session_memory_"))
        .filter(|key| key.len() == 24 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a TRAE session summary"))?;
    let metadata = path.metadata()?;
    if metadata.len() > 4 * 1024 * 1024 || path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "unsupported TRAE session summary"));
    }
    let bytes = fs::read(path)?;
    let size = bytes.iter().rposition(|&byte| byte == b'\n').map_or(0, |end| end + 1);
    let fallback_time = metadata.modified().ok().and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64).unwrap_or_else(crate::config::now_ts);
    let mut notes = Vec::new();
    for line in bytes[..size].split(|&byte| byte == b'\n') {
        let Ok(note) = serde_json::from_slice::<Value>(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line)) else { continue };
        let Some(intent) = note["intent"].as_str().and_then(transcript_text) else { continue };
        let timestamp = note["compact_summary_meta"]["created_at_ms"].as_i64()
            .filter(|&time| time > 0).map(|time| time / 1000).unwrap_or(fallback_time);
        let outcome = note["outcome"].as_str().and_then(transcript_text).unwrap_or_default();
        notes.push((timestamp, intent, outcome));
    }
    notes.sort_by_key(|note| note.0);
    let mission = notes.first().map(|note| note.1.clone());
    let progress = notes.last().map(|note| {
        if note.2.is_empty() { note.1.clone() } else { note.2.clone() }
    });
    Ok(ParsedLogDelta {
        session_id: format!("trae:{key}"), agent_product: "trae".into(),
        workspace_path: workspace(path), mission, progress, status: None,
        // These records are summaries created by TRAE. They never enter the original transcript or live extraction queue.
        chunks: Vec::new(), turns: Vec::new(), new_offset: size as u64, reset: (size as u64) < cursor,
        health: ParseActivity { valid: notes.len() as _, ..ParseActivity::default() },
        times: notes.first().zip(notes.last()).map(|(first, last)| (first.0, last.0)),
    })
}

fn workspace(path: &Path) -> Option<String> {
    let project = path.parent()?.parent()?.file_name()?.to_str()?;
    let slug = project.split("--p2-").next()?;
    let app = directories::BaseDirs::new()?.config_dir().join("Trae CN/User/workspaceStorage");
    let mut matches = fs::read_dir(app).ok()?.flatten().filter_map(|entry| {
        let meta: Value = serde_json::from_slice(&fs::read(entry.path().join("workspace.json")).ok()?).ok()?;
        let path = reqwest::Url::parse(meta["folder"].as_str()?).ok()?.to_file_path().ok()?;
        let path = path.to_string_lossy();
        let candidate = format!("-{}", path.replace(':', "").replace(['/', '\\'], "-"));
        candidate.eq_ignore_ascii_case(slug).then(|| path.into_owned())
    });
    let exact = matches.next()?;
    matches.all(|other| other.eq_ignore_ascii_case(&exact)).then_some(exact)
}
