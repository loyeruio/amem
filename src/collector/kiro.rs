use super::adapters::{
    read_transcript_row, transcript_text, transcript_timestamp, ParsedLogDelta, TranscriptTurn,
};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};

pub(super) const ADAPTER: &str = "kiro";

#[derive(Clone, Copy)]
enum Layout {
    SessionEvents,
    CliEvents,
    WorkspaceSession,
    Execution,
}

fn layout(path: &Path) -> Option<Layout> {
    let name = path.file_name()?.to_str()?;
    let parent = path.parent()?.file_name()?.to_str()?;
    if name == "messages.jsonl" && parent.starts_with("sess_") {
        Some(Layout::SessionEvents)
    } else if parent == "cli" && name.ends_with(".jsonl") {
        Some(Layout::CliEvents)
    } else if name != "sessions.json"
        && name.ends_with(".json")
        && path.parent()?.parent()?.file_name()? == "workspace-sessions"
    {
        Some(Layout::WorkspaceSession)
    } else if name.ends_with(".chat")
        || name.len() >= 12 && name.bytes().all(|ch| ch.is_ascii_hexdigit() || ch == b'-')
    {
        Some(Layout::Execution)
    } else {
        None
    }
}

pub(super) fn is_transcript(path: &Path) -> bool {
    layout(path).is_some()
}

fn json(path: &Path) -> io::Result<Value> {
    const MAX_JSON: u64 = 64 * 1024 * 1024;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() || metadata.len() > MAX_JSON {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid Kiro session file",
        ));
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_JSON + 1)
        .read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}

fn metadata_path(path: &Path, format: Layout) -> Option<PathBuf> {
    match format {
        Layout::SessionEvents => Some(path.with_file_name("session.json")),
        Layout::CliEvents => Some(path.with_extension("json")),
        _ => None,
    }
}

fn string<'a>(record: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| record[*key].as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

fn timestamp(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .filter(|time| *time > 0)
        .map(|time| {
            if time >= 100_000_000_000 {
                time / 1000
            } else {
                time
            }
        })
        .or_else(|| {
            chrono::DateTime::parse_from_rfc3339(value.as_str()?)
                .ok()
                .map(|time| time.timestamp())
        })
}

fn text(value: &Value) -> String {
    if let Some(text) = value.as_str() {
        return text.to_owned();
    }
    let Some(parts) = value.as_array() else {
        return String::new();
    };
    parts
        .iter()
        .filter_map(|part| {
            part.as_str()
                .or_else(|| match string(part, &["type", "kind"]) {
                    Some("text" | "Text") => string(part, &["text", "data"]),
                    None => part["text"].as_str(),
                    _ => None,
                })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn push(turns: &mut Vec<TranscriptTurn>, role: &str, value: &Value, timestamp: Option<i64>) {
    static INTERNAL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let text = text(value);
    if text.trim_start().starts_with("<identity>") {
        return;
    }
    let pattern = INTERNAL.get_or_init(|| {
        regex::Regex::new(r"(?s)<(?:tool_use|tool_result)>.*?(?:</tool_use>|</tool_result>|$)")
            .unwrap()
    });
    let Some(text) = transcript_text(&pattern.replace_all(&text, "")) else {
        return;
    };
    if role == "assistant" {
        let Some(previous) = turns.last_mut() else {
            return;
        };
        if previous.role == "assistant" {
            previous.text.push_str("\n\n");
            previous.text.push_str(&text);
            previous.timestamp = timestamp.or(previous.timestamp);
            return;
        }
    }
    turns.push(TranscriptTurn {
        turn_index: turns.len() + 1,
        role: role.into(),
        text,
        timestamp,
    });
}

fn events(path: &Path, format: Layout) -> io::Result<Vec<TranscriptTurn>> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    let mut turns = Vec::new();
    while read_transcript_row(&mut reader, &mut line)? {
        let Ok(row) =
            serde_json::from_slice::<Value>(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line))
        else {
            continue;
        };
        let (role, message, time) = if matches!(format, Layout::SessionEvents) {
            let event = &row["payload"];
            let role = match event["type"].as_str() {
                Some("user") => "user",
                Some("assistant") if event["operationType"] == "Say" => "assistant",
                _ => continue,
            };
            (role, &event["content"], transcript_timestamp(&row))
        } else {
            let role = match row["kind"].as_str() {
                Some("Prompt") => "user",
                Some("AssistantMessage") => "assistant",
                _ => continue,
            };
            let event = &row["data"];
            (
                role,
                &event["content"],
                timestamp(&event["meta"]["timestamp"]),
            )
        };
        push(&mut turns, role, message, time);
    }
    Ok(turns)
}

fn messages(record: &Value) -> Vec<TranscriptTurn> {
    let mut turns = Vec::new();
    if record["executions"].is_array() && !record["history"].is_array() {
        return turns;
    }
    let entries = [
        &record["history"],
        &record["context"]["messages"],
        &record["messages"],
        &record["chat"],
        &record["conversation"],
        &record["transcript"],
    ]
    .into_iter()
    .find_map(|list| list.as_array().filter(|items| !items.is_empty()));
    for entry in entries.into_iter().flatten() {
        let message = entry.get("message").unwrap_or(entry);
        let role = match string(message, &["role"]) {
            Some("human" | "user") => "user",
            Some("bot" | "assistant") => "assistant",
            _ => continue,
        };
        let content = message
            .get("content")
            .or_else(|| message.get("entries"))
            .unwrap_or(&Value::Null);
        push(
            &mut turns,
            role,
            content,
            transcript_timestamp(entry).or_else(|| transcript_timestamp(message)),
        );
    }
    if turns.is_empty() && record["executionId"].is_string() {
        for (role, fields) in [
            ("user", ["prompt", "userMessage"]),
            ("assistant", ["response", "assistantMessage"]),
        ] {
            if let Some(value) = fields
                .iter()
                .filter_map(|field| record.get(*field))
                .find(|value| !value.is_null())
            {
                push(
                    &mut turns,
                    role,
                    value,
                    timestamp(
                        &record[if role == "user" {
                            "startTime"
                        } else {
                            "endTime"
                        }],
                    ),
                );
            }
        }
    }
    turns
}

fn identify(path: &Path, format: Layout, metadata: &Value) -> Option<String> {
    let value = match format {
        Layout::SessionEvents => path.parent()?.file_name()?.to_str()?,
        Layout::CliEvents => path.file_stem()?.to_str()?,
        Layout::WorkspaceSession => {
            string(metadata, &["sessionId"]).or_else(|| path.file_stem()?.to_str())?
        }
        Layout::Execution => {
            string(metadata, &["executionId"]).or_else(|| path.file_stem()?.to_str())?
        }
    };
    let kind = if matches!(format, Layout::Execution) {
        "execution:"
    } else {
        ""
    };
    (!value.is_empty() && value.len() <= 180).then(|| format!("{ADAPTER}:{kind}{value}"))
}

fn load(path: &Path, format: Layout) -> io::Result<(Value, Vec<TranscriptTurn>)> {
    if let Some(sidecar) = metadata_path(path, format) {
        Ok((json(&sidecar).unwrap_or(Value::Null), events(path, format)?))
    } else {
        let record = json(path)?;
        let turns = messages(&record);
        Ok((record, turns))
    }
}

pub(super) fn read(path: &Path, session: &str) -> io::Result<Vec<TranscriptTurn>> {
    let format = layout(path).ok_or_else(invalid)?;
    let (metadata, turns) = load(path, format)?;
    if identify(path, format, &metadata).as_deref() != Some(session) {
        return Err(invalid());
    }
    Ok(turns)
}

pub(super) fn parse(path: &Path, previous: u64) -> io::Result<ParsedLogDelta> {
    let format = layout(path).ok_or_else(invalid)?;
    let file = fs::metadata(path)?;
    let mut hasher = DefaultHasher::new();
    file.len().hash(&mut hasher);
    file.modified()?.hash(&mut hasher);
    if let Some(meta) = metadata_path(path, format).and_then(|path| fs::metadata(path).ok()) {
        meta.len().hash(&mut hasher);
        meta.modified().ok().hash(&mut hasher);
    }
    let revision = (hasher.finish() & ((1 << 52) - 1)).max(1);
    let (metadata, turns) = if revision == previous {
        (Value::Null, Vec::new())
    } else {
        load(path, format)?
    };
    let times = turns
        .iter()
        .filter_map(|turn| turn.timestamp)
        .fold(None, |times, value| {
            Some(times.map_or((value, value), |(start, end): (i64, i64)| {
                (start.min(value), end.max(value))
            }))
        })
        .or_else(|| {
            let meta = metadata.get("metadata").unwrap_or(&metadata);
            let start = timestamp(&meta["startTime"]).or_else(|| timestamp(&meta["created_at"]))?;
            let end = timestamp(&meta["endTime"])
                .or_else(|| timestamp(&meta["updated_at"]))
                .unwrap_or(start);
            Some((start, start.max(end)))
        });
    let workspace = metadata["workspacePaths"]
        .as_array()
        .filter(|paths| paths.len() == 1)
        .and_then(|paths| paths.first()?.as_str())
        .or_else(|| string(&metadata, &["workspaceDirectory", "cwd"]));
    Ok(ParsedLogDelta {
        session_id: if revision == previous {
            String::new()
        } else {
            identify(path, format, &metadata).ok_or_else(invalid)?
        },
        agent_product: ADAPTER.into(),
        workspace_path: workspace
            .filter(|path| Path::new(path).is_absolute())
            .map(str::to_owned),
        mission: (!turns.is_empty())
            .then(|| {
                string(&metadata, &["title"])
                    .and_then(transcript_text)
                    .or_else(|| {
                        turns
                            .iter()
                            .find(|turn| turn.role == "user")
                            .map(|turn| turn.text.clone())
                    })
            })
            .flatten(),
        progress: turns
            .iter()
            .rev()
            .find(|turn| turn.role == "assistant")
            .map(|turn| turn.text.clone()),
        status: (!turns.is_empty()).then_some("idle"),
        chunks: Vec::new(),
        new_offset: revision,
        reset: previous != 0 && revision != previous,
        health: ParseActivity {
            valid: turns.len() as i64,
            ..ParseActivity::default()
        },
        times,
        turns,
    })
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Unrecognized Kiro conversation")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ide_and_cli_messages_without_tools_or_reasoning() {
        let dir = std::env::temp_dir().join(format!("amem-kiro-{}", ulid::Ulid::new()));
        let ide = dir.join("workspace/sess_sample/messages.jsonl");
        let cli = dir.join("cli/sample.jsonl");
        for path in [&ide, &cli] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
        }
        fs::write(
            ide.with_file_name("session.json"),
            r#"{"title":"Session title"}"#,
        )
        .unwrap();
        fs::write(&ide, concat!(
            r#"{"timestamp":"2026-12-09T00:00:00Z","payload":{"type":"user","content":"What changed in the build?"}}"#, "\n",
            r#"{"payload":{"type":"assistant","operationType":"Reasoning","content":"Internal notes"}}"#, "\n",
            r#"{"payload":{"type":"tool_result","content":"Raw terminal output"}}"#, "\n",
            r#"{"timestamp":"2026-12-09T00:00:09Z","payload":{"type":"assistant","operationType":"Say","content":"The cache key changed."}}"#, "\n",
        )).unwrap();
        fs::write(&cli, concat!(
            r#"{"kind":"Prompt","data":{"content":[{"kind":"text","data":"How does this import work?"}],"meta":{"timestamp":1796774400}}}"#, "\n",
            r#"{"kind":"AssistantMessage","data":{"content":[{"kind":"toolUse","data":"Private call"},{"kind":"text","data":"It reads local sessions."}]}}"#, "\n",
        )).unwrap();
        let delta = parse(&ide, 0).unwrap();
        assert_eq!(delta.session_id, "kiro:sess_sample");
        assert_eq!(delta.mission.as_deref(), Some("Session title"));
        assert_eq!(delta.turns.len(), 2);
        assert_eq!(delta.turns[1].text, "The cache key changed.");
        assert!(delta.turns[0].timestamp.is_some());
        assert!(parse(&ide, delta.new_offset).unwrap().turns.is_empty());
        let cli_turns = read(&cli, "kiro:sample").unwrap();
        assert_eq!(cli_turns[1].text, "It reads local sessions.");
        assert!(read(&cli, "kiro:other").is_err());
    }

    #[test]
    fn accepts_legacy_transcripts_and_ignores_index_files() {
        let fixture: Value = serde_json::from_str(
            r#"{
          "executionId": "exec-1234",
          "chat": [
            {"role":"human","content":"<identity>private instructions</identity>"},
            {"role":"bot","content":"I have initialized."},
            {"role":"human","content":"How can I attach the state?"},
            {"role":"bot","content":"Add the settings. <tool_use><name>edit</name></tool_use>"}
          ]
        }"#,
        )
        .unwrap();
        let turns = messages(&fixture);
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].text, "Add the settings.");
        assert!(messages(&serde_json::json!({"executions":["fake"]})).is_empty());
        assert!(!is_transcript(Path::new(
            "workspace-sessions/project/sessions.json"
        )));
    }
}
