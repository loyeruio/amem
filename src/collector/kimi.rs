use super::adapters::native_jsonl::{extend_times, source_times};
use super::adapters::{
    read_transcript_row, transcript_text, transcript_timestamp, ParsedLogDelta, TranscriptTurn,
};
use super::project_logs::KIMI_WORK;
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader};
use std::path::Path;

pub(super) fn session_key(path: &Path) -> Option<&str> {
    if path.file_name()? != "wire.jsonl" {
        return None;
    }
    let parent = path.parent()?;
    let mut session = parent;
    if parent.parent()?.file_name()? == "agents" {
        if parent.file_name()? != "main" {
            return None;
        }
        session = parent.parent()?.parent()?;
    }
    let name = session.file_name()?.to_str()?;
    let key = name.strip_prefix("session_").unwrap_or(name);
    (!key.is_empty()).then_some(key)
}

fn record_time(record: &Value) -> Option<i64> {
    transcript_timestamp(record)
        .or_else(|| {
            record["timestamp"]
                .as_f64()
                .filter(|epoch| epoch.is_finite() && *epoch > 0.0)
                .map(|epoch| epoch as i64)
        })
        .or_else(|| {
            record["created_at"]
                .as_i64()
                .filter(|&epoch| epoch >= 1000)
                .map(|epoch| epoch / 1000)
        })
}

fn text_part(value: &Value) -> Option<&str> {
    (value["type"] == "text")
        .then(|| value["text"].as_str())
        .flatten()
}

fn user_text(input: &Value) -> String {
    if let Some(text) = input.as_str() {
        return text.to_owned();
    }
    input
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text_part)
        .collect::<Vec<_>>()
        .join("\n")
}

fn push_turn(result: &mut ParsedLogDelta, role: &str, text: &str, timestamp: Option<i64>) {
    let Some(text) = transcript_text(text) else {
        return;
    };
    extend_times(&mut result.times, timestamp);
    result.turns.push(TranscriptTurn {
        turn_index: result.turns.len() + 1,
        role: role.into(),
        text,
        timestamp,
    });
}

fn load(adapter: &str, path: &Path, previous: u64, force: bool) -> io::Result<ParsedLogDelta> {
    let key = session_key(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid Kimi wire path"))?;
    if adapter == KIMI_WORK && !key.starts_with("conv-") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a Kimi Work conversation",
        ));
    }
    let file = File::open(path)?;
    let meta = file.metadata()?;
    let mut hasher = DefaultHasher::new();
    meta.len().hash(&mut hasher);
    meta.modified()?.hash(&mut hasher);
    let revision = (hasher.finish() & ((1 << 52) - 1)).max(1);
    let mut result = ParsedLogDelta {
        session_id: format!("{adapter}:{key}"),
        agent_product: adapter.into(),
        workspace_path: None,
        mission: None,
        progress: None,
        status: None,
        chunks: Vec::new(),
        new_offset: revision,
        reset: previous != 0,
        health: ParseActivity::default(),
        times: None,
        turns: Vec::new(),
    };
    if !force && previous == revision {
        return Ok(result);
    }

    let mut rows = BufReader::new(file);
    let mut row = Vec::new();
    let mut assistant = String::new();
    let mut assistant_time = None;
    while read_transcript_row(&mut rows, &mut row)? {
        let raw = row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row);
        let Ok(record) = serde_json::from_slice::<Value>(raw) else {
            continue;
        };
        let timestamp = record_time(&record);
        let event = &record["message"];
        let payload = &event["payload"];
        let loop_event = &record["event"];

        let user_input = match (record["type"].as_str(), event["type"].as_str()) {
            (Some("turn.prompt" | "turn.steer"), _) => Some(&record["input"]),
            (_, Some("TurnBegin")) => Some(&payload["user_input"]),
            _ => None,
        };
        if let Some(input) = user_input {
            push_turn(&mut result, "assistant", &assistant, assistant_time.take());
            assistant.clear();
            push_turn(&mut result, "user", &user_text(input), timestamp);
        }

        let output = match (record["type"].as_str(), event["type"].as_str()) {
            (Some("context.append_loop_event"), _) if loop_event["type"] == "content.part" => {
                text_part(&loop_event["part"])
            }
            (_, Some("ContentPart")) => text_part(payload),
            _ => None,
        };
        if let Some(text) = output {
            assistant_time = assistant_time.or(timestamp);
            assistant.push_str(text);
        }
        if event["type"] == "TurnEnd" || record["type"] == "turn.end" {
            push_turn(&mut result, "assistant", &assistant, assistant_time.take());
            assistant.clear();
        }
        if record["type"] == "config.update" {
            if let Some(cwd) = record["cwd"]
                .as_str()
                .filter(|cwd| Path::new(cwd).is_absolute())
            {
                result.workspace_path = Some(cwd.to_owned());
            }
        }
    }
    push_turn(&mut result, "assistant", &assistant, assistant_time);
    if !result.turns.is_empty() {
        result.times = source_times(result.times, path);
        result.mission = result
            .turns
            .iter()
            .find(|turn| turn.role == "user")
            .map(|turn| turn.text.chars().take(260).collect());
        result.progress = result
            .turns
            .iter()
            .rev()
            .find(|turn| turn.role == "assistant")
            .map(|turn| turn.text.chars().take(360).collect());
        result.status = Some("idle");
        result.health.valid = result.turns.len() as i64;
    }
    Ok(result)
}

pub(super) fn parse(adapter: &str, path: &Path, previous: u64) -> io::Result<ParsedLogDelta> {
    load(adapter, path, previous, false)
}

pub(super) fn read(
    adapter: &str,
    path: &Path,
    session_id: &str,
) -> io::Result<Vec<TranscriptTurn>> {
    let result = load(adapter, path, 0, true)?;
    if result.session_id != session_id {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "log belongs to another session",
        ));
    }
    Ok(result.turns)
}
