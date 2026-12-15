use super::adapters::{
    read_transcript_row, transcript_text, transcript_timestamp, ParsedLogDelta, TranscriptTurn,
};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader, Read};
use std::path::Path;

const ADAPTER: &str = "gemini-cli";
const MAX_SNAPSHOT: u64 = 64 * 1024 * 1024;

fn conversation(path: &Path) -> io::Result<(Value, Vec<Value>)> {
    let file = File::open(path)?;
    if path.extension().is_some_and(|ext| ext == "json") {
        if file.metadata()?.len() > MAX_SNAPSHOT {
            return Err(invalid());
        }
        let mut body: Value = serde_json::from_reader(BufReader::new(file.take(MAX_SNAPSHOT + 1)))?;
        let messages = body
            .as_object_mut()
            .and_then(|object| object.remove("messages"))
            .ok_or_else(invalid)?;
        let Value::Array(messages) = messages else {
            return Err(invalid());
        };
        return Ok((body, messages));
    }
    let mut reader = BufReader::new(file);
    let mut row = Vec::new();
    if !read_transcript_row(&mut reader, &mut row)? {
        return Err(invalid());
    }
    let mut metadata: Value =
        serde_json::from_slice(row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row))?;
    if !metadata.is_object() {
        return Err(invalid());
    }
    let mut messages: Vec<Value> = Vec::new();
    while read_transcript_row(&mut reader, &mut row)? {
        let Ok(record) = serde_json::from_slice::<Value>(&row) else {
            continue;
        };
        if let Some(id) = record["$rewindTo"].as_str() {
            messages.truncate(
                messages
                    .iter()
                    .position(|item| item["id"] == id)
                    .unwrap_or(0),
            );
        } else if let Some(patch) = record["$patch"].as_object() {
            if let Some(id) = patch.get("id").and_then(Value::as_str) {
                if let Some(message) = messages.iter_mut().rev().find(|item| item["id"] == id) {
                    for field in ["content", "displayContent"] {
                        if let Some(value) = patch.get(field) {
                            message[field] = value.clone();
                        }
                    }
                }
            }
        } else if let Some(update) = record["$set"].as_object() {
            for field in ["summary", "lastUpdated"] {
                if let Some(value) = update.get(field) {
                    metadata[field] = value.clone();
                }
            }
        } else if record["id"].is_string() {
            if let Some(index) = messages.iter().rposition(|item| item["id"] == record["id"]) {
                messages[index] = record;
            } else {
                messages.push(record);
            }
        }
    }
    Ok((metadata, messages))
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid Gemini CLI session")
}

fn load(path: &Path) -> io::Result<(Value, Vec<TranscriptTurn>, String)> {
    let (metadata, messages) = conversation(path)?;
    let id = metadata["sessionId"]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(invalid)?;
    if metadata["kind"] == "subagent" {
        return Err(invalid());
    }
    let session_id = format!("{ADAPTER}:{id}");
    let mut turns = Vec::new();
    for row in messages {
        let role = match row["type"].as_str() {
            Some("user") => "user",
            Some("gemini") => "assistant",
            _ => continue,
        };
        let content = row
            .get("displayContent")
            .filter(|v| !v.is_null())
            .unwrap_or(&row["content"]);
        let parts;
        let message = if let Some(elements) = content.as_array() {
            parts = elements
                .iter()
                .filter(|part| part["thought"] != true)
                .filter_map(|part| part.as_str().or_else(|| part["text"].as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            parts.as_str()
        } else {
            content
                .as_str()
                .or_else(|| content["text"].as_str())
                .unwrap_or_default()
        };
        if let Some(text) = transcript_text(message) {
            turns.push(TranscriptTurn {
                turn_index: turns.len() + 1,
                role: role.into(),
                text,
                timestamp: transcript_timestamp(&row),
            });
        }
    }
    Ok((metadata, turns, session_id))
}

pub(super) fn read(path: &Path, id: &str) -> io::Result<Vec<TranscriptTurn>> {
    let (_, turns, session_id) = load(path)?;
    if id != session_id {
        return Err(invalid());
    }
    Ok(turns)
}

pub(super) fn parse(path: &Path, previous: u64) -> io::Result<ParsedLogDelta> {
    let source = fs::metadata(path)?;
    let mut hasher = DefaultHasher::new();
    source.len().hash(&mut hasher);
    source.modified()?.hash(&mut hasher);
    let revision = (hasher.finish() & ((1 << 52) - 1)).max(1);
    let mut parsed = ParsedLogDelta {
        session_id: String::new(),
        agent_product: ADAPTER.into(),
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
    if revision == previous {
        return Ok(parsed);
    }
    let (meta, turns, id) = load(path)?;
    parsed.session_id = id;
    if turns.is_empty() {
        return Ok(parsed);
    }
    // Gemini writes the original workspace in its project ownership marker.
    parsed.workspace_path = path
        .parent()
        .and_then(Path::parent)
        .and_then(|dir| File::open(dir.join(".project_root")).ok())
        .and_then(|file| {
            let mut root = String::new();
            file.take(4096).read_to_string(&mut root).ok()?;
            let root = root.trim();
            Path::new(root).is_absolute().then(|| root.to_owned())
        });
    parsed.mission = meta["summary"]
        .as_str()
        .and_then(transcript_text)
        .or_else(|| {
            turns
                .iter()
                .find(|turn| turn.role == "user")
                .map(|turn| turn.text.clone())
        });
    parsed.progress = turns
        .iter()
        .rev()
        .find(|turn| turn.role == "assistant")
        .map(|turn| turn.text.clone());
    let mut recorded = turns.iter().filter_map(|turn| turn.timestamp);
    parsed.times = recorded.next().map(|first| {
        recorded.fold((first, first), |(start, end), time| {
            (start.min(time), end.max(time))
        })
    });
    parsed.status = Some("idle");
    parsed.health.valid = turns.len() as i64;
    parsed.turns = turns;
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_snapshot_and_jsonl_with_visible_text_and_rewinds() {
        let root = std::env::temp_dir().join(format!("amem-gemini-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        let snapshot = root.join("session-example.json");
        fs::write(&snapshot, r#"{"sessionId":"one","messages":[{"id":"a","type":"user","content":[{"text":"Inspect the build"}]}]}"#).unwrap();
        assert_eq!(
            read(&snapshot, "gemini-cli:one").unwrap()[0].text,
            "Inspect the build"
        );
        let log = root.join("session-example.jsonl");
        fs::write(&log, concat!(
            r#"{"sessionId":"two","projectHash":"project","kind":"main"}"#, "\n",
            r#"{"id":"a","type":"user","content":"Old request"}"#, "\n",
            r#"{"$rewindTo":"a"}"#, "\n",
            r#"{"id":"b","type":"user","content":"Review the cache"}"#, "\n",
            r#"{"id":"c","type":"gemini","content":[{"text":"Private thought","thought":true},{"text":"Initial output"}]}"#, "\n",
            r#"{"$patch":{"id":"c","content":[{"text":"Cache key verified"}]}}"#, "\n"
        )).unwrap();
        let delta = parse(&log, 0).unwrap();
        assert_eq!(
            delta
                .turns
                .iter()
                .map(|turn| turn.text.as_str())
                .collect::<Vec<_>>(),
            ["Review the cache", "Cache key verified"]
        );
        assert!(read(&log, "gemini-cli:other").is_err());
        for file in [log, snapshot] {
            fs::remove_file(file).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }
}
