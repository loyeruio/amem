use super::adapters::{transcript_text, ParsedLogDelta, TranscriptTurn};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::{
    fs,
    io::{self, BufRead, BufReader},
    path::Path,
};

// Old generic parsers stored raw offsets. Re-index their metadata once without replaying paid extraction.
const NATIVE_CURSOR: u64 = 1 << 52;
const MAX_SNAPSHOT_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn session_key(path: &Path) -> Option<&str> {
    if !matches!(
        path.parent()?.file_name()?.to_str()?,
        "chatSessions" | "emptyWindowChatSessions"
    ) || !matches!(path.extension()?.to_str()?, "json" | "jsonl")
    {
        return None;
    }
    let id = path.file_stem()?.to_str()?;
    (!id.is_empty()).then_some(id)
}

fn epoch(value: &Value) -> Option<i64> {
    value.as_i64().filter(|&value| value > 0).map(|value| {
        if value >= 100_000_000_000 {
            value / 1_000
        } else {
            value
        }
    })
}

pub(super) fn workspace(path: &Path) -> Option<String> {
    if path.parent()?.file_name()? != "chatSessions" {
        return None;
    }
    super::workspace::editor_folder(&path.parent()?.parent()?.join("workspace.json"))
}

pub(crate) fn title(path: &Path) -> Option<String> {
    let id = session_key(path)?;
    let db = rusqlite::Connection::open_with_flags(
        path.parent()?.parent()?.join("state.vscdb"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.busy_timeout(std::time::Duration::ZERO).ok()?;
    let entry: Vec<u8> = db
        .query_row(
            "SELECT CAST(value AS BLOB) FROM ItemTable WHERE key='chat.ChatSessionStore.index'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let index: Value = serde_json::from_slice(&entry).ok()?;
    index
        .get("entries")
        .unwrap_or(&index)
        .get(id)?
        .get("title")?
        .as_str()
        .map(str::to_owned)
}

fn keep_fields(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        object.retain(|key, _| fields.contains(&key.as_str()));
    }
}

fn compact_parts(value: &mut Value) {
    if let Some(parts) = value.as_array_mut() {
        for part in parts {
            match part["kind"].as_str() {
                None => keep_fields(part, &["value"]),
                Some("markdownContent") => {
                    keep_fields(part, &["kind", "content"]);
                    keep_fields(&mut part["content"], &["value"]);
                }
                _ => *part = Value::Null,
            }
        }
    }
}

fn compact_request(request: &mut Value) {
    keep_fields(request, &["message", "response", "timestamp", "modelState"]);
    if let Some(message) = request.get_mut("message") {
        keep_fields(message, &["text"]);
    }
    if let Some(response) = request.get_mut("response") {
        compact_parts(response);
    }
    if let Some(state) = request.get_mut("modelState") {
        keep_fields(state, &["completedAt"]);
    }
}

fn compact_requests(value: &mut Value) {
    if let Some(requests) = value.as_array_mut() {
        requests.iter_mut().for_each(compact_request);
    }
}

fn compact_snapshot(state: &mut Value) {
    keep_fields(state, &["creationDate", "requests"]);
    if let Some(requests) = state.get_mut("requests") {
        compact_requests(requests);
    }
}

fn apply_record(state: &mut Value, mut record: Value) {
    let kind = record["kind"].as_u64();
    let mut value = record["v"].take();
    if kind == Some(0) {
        compact_snapshot(&mut value);
        *state = value;
        return;
    }
    let Some(key) = record["k"]
        .as_array()
        .filter(|key| !key.is_empty() && key[0] == "requests")
    else {
        return;
    };
    match key.as_slice() {
        [_] => compact_requests(&mut value),
        [_, _] => compact_request(&mut value),
        [_, _, field, rest @ ..] => match (field.as_str(), rest.is_empty()) {
            (Some("response"), true) => compact_parts(&mut value),
            (Some("modelState"), true) => keep_fields(&mut value, &["completedAt"]),
            (Some("message"), true) => keep_fields(&mut value, &["text"]),
            (Some("response" | "message" | "modelState" | "timestamp"), _) => {}
            _ => return,
        },
        _ => return,
    }
    let mut target = state;
    for part in key {
        if let Some(field) = part.as_str() {
            if !target.is_object() {
                return;
            }
            target = &mut target[field];
        } else if let Some(index) = part.as_u64().and_then(|n| usize::try_from(n).ok()) {
            let Some(item) = target.get_mut(index) else {
                return;
            };
            target = item;
        } else {
            return;
        }
    }
    match kind {
        Some(1) => *target = value,
        Some(2) => {
            let Value::Array(added) = value else { return };
            if target.is_null() {
                *target = Value::Array(Vec::new());
            }
            let Some(values) = target.as_array_mut() else {
                return;
            };
            if let Some(start) = record["i"].as_u64() {
                values.truncate(start.min(values.len() as u64) as usize);
            }
            values.extend(added);
        }
        _ => {}
    }
}

fn replay(path: &Path, previous: u64) -> io::Result<(Value, Value, u64)> {
    if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
        if path.metadata()?.len() > MAX_SNAPSHOT_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Copilot snapshot exceeds the transcript limit",
            ));
        }
        let bytes = fs::read(path)?;
        let mut state: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        compact_snapshot(&mut state);
        return Ok((Value::Null, state, bytes.len() as u64));
    }
    let mut reader = BufReader::new(fs::File::open(path)?);
    let mut state = serde_json::json!({"requests": []});
    let mut before = Value::Null;
    let mut offset = 0;
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
        if previous > 0 && offset == previous {
            before = state.clone();
        }
        offset += line.len() as u64;
        if let Ok(record) =
            serde_json::from_slice(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line))
        {
            apply_record(&mut state, record);
        }
        line.clear();
    }
    Ok((before, state, offset))
}

fn conversation(state: &Value) -> Vec<TranscriptTurn> {
    let mut turns = Vec::new();
    for request in state["requests"].as_array().into_iter().flatten() {
        let user = request["message"]["text"]
            .as_str()
            .or_else(|| request["message"].as_str());
        let assistant = request["response"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| match part["kind"].as_str() {
                None => part["value"].as_str(),
                Some("markdownContent") => part["content"]["value"].as_str(),
                _ => None,
            })
            .collect::<String>();
        let time = epoch(&request["timestamp"]);
        for (role, content, timestamp) in [
            ("user", user, time),
            (
                "assistant",
                Some(assistant.as_str()),
                epoch(&request["modelState"]["completedAt"]).or(time),
            ),
        ] {
            if let Some(text) = content.and_then(transcript_text) {
                turns.push(TranscriptTurn {
                    turn_index: turns.len() + 1,
                    role: role.into(),
                    text,
                    timestamp,
                });
            }
        }
    }
    turns
}

pub(super) fn parse(path: &Path, cursor: u64) -> io::Result<ParsedLogDelta> {
    let id = session_key(path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a Copilot chat session"))?;
    let len = path.metadata()?.len();
    if cursor == NATIVE_CURSOR + len {
        return Ok(ParsedLogDelta {
            session_id: format!("copilot:{id}"),
            agent_product: "copilot".into(),
            workspace_path: None,
            mission: None,
            progress: None,
            status: None,
            chunks: Vec::new(),
            new_offset: cursor,
            reset: false,
            health: ParseActivity::default(),
            times: None,
            turns: Vec::new(),
        });
    }
    let previous = cursor
        .checked_sub(NATIVE_CURSOR)
        .filter(|&prior| prior <= len);
    let (before, state, offset) = replay(path, previous.unwrap_or(0))?;
    let turns = conversation(&state);
    let prior_turns = conversation(&before);
    let chunks = if cursor == 0 {
        turns.iter().map(|turn| turn.text.clone()).collect()
    } else if previous.is_some_and(|prior| prior < offset) && !before.is_null() {
        turns
            .iter()
            .enumerate()
            .filter_map(|(i, turn)| match prior_turns.get(i) {
                Some(old) if old.role == turn.role => turn
                    .text
                    .strip_prefix(&old.text)
                    .filter(|suffix| !suffix.trim().is_empty())
                    .map(str::to_owned),
                None => Some(turn.text.clone()),
                _ => None,
            })
            .collect()
    } else {
        Vec::new()
    };
    let mission = turns
        .iter()
        .find(|turn| turn.role == "user")
        .or_else(|| turns.first())
        .map(|turn| turn.text.clone());
    let progress = turns
        .iter()
        .rev()
        .find(|turn| turn.role == "assistant")
        .map(|turn| turn.text.clone());
    let start =
        epoch(&state["creationDate"]).or_else(|| turns.iter().find_map(|turn| turn.timestamp));
    let latest = turns
        .iter()
        .filter_map(|turn| turn.timestamp)
        .max()
        .or(start);
    Ok(ParsedLogDelta {
        session_id: format!("copilot:{id}"),
        agent_product: "copilot".into(),
        workspace_path: workspace(path),
        mission,
        progress,
        status: None,
        chunks,
        new_offset: NATIVE_CURSOR + offset,
        reset: cursor != 0 && previous.is_none(),
        health: ParseActivity {
            valid: turns.len() as _,
            ..ParseActivity::default()
        },
        times: start.zip(latest),
        turns,
    })
}
