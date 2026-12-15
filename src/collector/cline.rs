use super::adapters::{transcript_text, transcript_timestamp, ParsedLogDelta, TranscriptTurn};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read};
use std::path::Path;

pub(super) const ADAPTER: &str = "cline";
const UI_FILE: &str = "ui_messages.json";
const API_FILE: &str = "api_conversation_history.json";

pub(super) fn is_source(path: &Path) -> bool {
    match path.file_name().and_then(|name| name.to_str()) {
        Some(UI_FILE) => true,
        Some(API_FILE) => !path.with_file_name(UI_FILE).is_file(),
        _ => false,
    }
}

fn session_id(path: &Path) -> io::Result<String> {
    let task = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty() && name.len() <= 128)
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Cline task has no identifier")
        })?;
    Ok(format!("{ADAPTER}:{task}"))
}

fn messages(path: &Path) -> io::Result<Vec<Value>> {
    const MAX_BYTES: u64 = 64 * 1024 * 1024;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid Cline message file",
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}

fn display_turns(rows: Vec<Value>) -> Vec<TranscriptTurn> {
    let mut turns = Vec::new();
    for (index, item) in rows.into_iter().enumerate() {
        let kind = item["type"].as_str().unwrap_or_default();
        let tag = item[kind].as_str().unwrap_or_default();
        let role = match (kind, tag) {
            ("say", "task" | "user_feedback" | "user_message") => "user",
            ("say", "text") if index == 0 => "user",
            ("say", "text" | "completion_result" | "plan_mode_response")
            | ("ask", "followup" | "completion_result") => "assistant",
            _ => continue,
        };
        let raw = item["text"].as_str().unwrap_or_default();
        let structured = (tag == "followup" || tag == "plan_mode_response")
            .then(|| serde_json::from_str::<Value>(raw).ok())
            .flatten();
        let text = structured
            .as_ref()
            .and_then(|value| {
                value["question"]
                    .as_str()
                    .or_else(|| value["response"].as_str())
            })
            .unwrap_or(raw);
        let time = item["ts"].as_i64().filter(|ts| *ts > 0).map(|ts| {
            if ts >= 100_000_000_000 {
                ts / 1000
            } else {
                ts
            }
        });
        push(&mut turns, role, text, time);
    }
    turns
}

fn api_turns(rows: Vec<Value>) -> Vec<TranscriptTurn> {
    let mut turns = Vec::new();
    for row in rows {
        let Some(role @ ("user" | "assistant")) = row["role"].as_str() else {
            continue;
        };
        let content = &row["content"];
        let text;
        let raw = if let Some(content) = content.as_str() {
            content
        } else if let Some(content) = content.as_array() {
            text = content
                .iter()
                .filter(|part| part["type"] == "text")
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n");
            &text
        } else {
            continue;
        };
        let raw = raw
            .split_once("<environment_details>")
            .map_or(raw, |(visible, _)| visible)
            .trim();
        let raw = raw
            .strip_prefix("<task>")
            .and_then(|task| task.strip_suffix("</task>"))
            .unwrap_or(raw);
        push(&mut turns, role, raw, transcript_timestamp(&row));
    }
    turns
}

fn push(turns: &mut Vec<TranscriptTurn>, role: &str, text: &str, timestamp: Option<i64>) {
    let Some(text) = transcript_text(text) else {
        return;
    };
    if turns.is_empty() && role != "user" {
        return;
    }
    if turns
        .last()
        .is_some_and(|turn| turn.role == role && turn.text == text)
    {
        return;
    }
    turns.push(TranscriptTurn {
        turn_index: turns.len() + 1,
        role: role.into(),
        text,
        timestamp,
    });
}

pub(super) fn workspace(path: &Path) -> Option<String> {
    let mut root = None;
    for row in messages(&path.with_file_name(API_FILE)).ok()? {
        if row["role"] != "user" {
            continue;
        }
        for block in row["content"].as_array().into_iter().flatten() {
            let Some(text) = block["text"].as_str().map(str::trim) else {
                continue;
            };
            if !text.starts_with("<environment_details>\n")
                && !text.starts_with("<environment_details>\r\n")
            {
                continue;
            }
            if !text.ends_with("</environment_details>") {
                continue;
            }
            for path in text.lines().filter_map(|l| {
                l.strip_prefix("# Current Working Directory (")?
                    .strip_suffix(") Files")
            }) {
                let path = super::workspace::local_path(path)?;
                if root.as_ref().is_some_and(|old| old != &path) {
                    return None;
                }
                root = Some(path);
            }
        }
    }
    root
}

fn load(path: &Path) -> io::Result<Vec<TranscriptTurn>> {
    if path.file_name().is_some_and(|name| name == UI_FILE) {
        match messages(path) {
            Ok(rows) if !rows.is_empty() => Ok(display_turns(rows)),
            Ok(_) | Err(_) => messages(&path.with_file_name(API_FILE)).map(api_turns),
        }
    } else {
        messages(path).map(api_turns)
    }
}

pub(super) fn read(path: &Path, session: &str) -> io::Result<Vec<TranscriptTurn>> {
    if session_id(path)? != session {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Log belongs to another Cline task",
        ));
    }
    load(path)
}

pub(super) fn parse(path: &Path, previous: u64) -> io::Result<ParsedLogDelta> {
    let fresh = fs::metadata(path)?;
    let mut hash = DefaultHasher::new();
    "cline-v1".hash(&mut hash);
    fresh.len().hash(&mut hash);
    fresh.modified()?.hash(&mut hash);
    let revision = (hash.finish() & ((1 << 52) - 1)).max(1);
    let turns = if revision == previous {
        Vec::new()
    } else {
        load(path)?
    };
    let fallback = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .and_then(|name| name.parse::<i64>().ok())
        .filter(|ts| *ts >= 100_000_000_000)
        .map(|ts| ts / 1000);
    let mut times = turns.iter().filter_map(|turn| turn.timestamp);
    let first = times.next().or(fallback);
    Ok(ParsedLogDelta {
        session_id: session_id(path)?,
        agent_product: ADAPTER.into(),
        workspace_path: (revision != previous).then(|| workspace(path)).flatten(),
        mission: turns.first().map(|turn| turn.text.clone()),
        progress: turns
            .iter()
            .rev()
            .find(|turn| turn.role == "assistant")
            .map(|turn| turn.text.clone()),
        status: (!turns.is_empty()).then_some("idle"),
        chunks: Vec::new(),
        new_offset: revision,
        reset: previous != 0 && previous != revision,
        health: ParseActivity {
            valid: turns.len() as i64,
            ..Default::default()
        },
        times: first.map(|start| (start, times.next_back().unwrap_or(start).max(start))),
        turns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn uses_task_prompt_and_visible_reply_without_runtime_records() {
        let rows = vec![
            json!({"type":"say","say":"text","text":"Find the broken library","ts":1739029971519_i64}),
            json!({"type":"say","say":"api_req_started","text":"system prompt"}),
            json!({"type":"say","say":"reasoning","text":"thoughts"}),
            json!({"type":"say","say":"text","text":"The library has a missing export"}),
            json!({"type":"ask","ask":"followup","text":"{\"question\":\"Update the export?\"}"}),
            json!({"type":"say","say":"user_feedback","text":"Yes, keep compatibility"}),
        ];
        let turns = display_turns(rows);
        assert_eq!(
            turns
                .iter()
                .map(|turn| turn.role.as_str())
                .collect::<Vec<_>>(),
            ["user", "assistant", "assistant", "user"]
        );
        assert_eq!(turns[0].timestamp, Some(1739029971));
        assert_eq!(turns[2].text, "Update the export?");
        assert_eq!(
            session_id(Path::new("tasks/1739029971497/ui_messages.json")).unwrap(),
            "cline:1739029971497"
        );
    }
}
