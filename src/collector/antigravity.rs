use super::adapters::{read_transcript_row, transcript_text, ParsedLogDelta, TranscriptTurn};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::{self, File};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufReader};
use std::path::Path;

pub(super) const ADAPTER: &str = "antigravity";

pub(super) fn conversation_id(path: &Path) -> Option<&str> {
    let mut path = path.iter().rev();
    if path.next()? != "transcript.jsonl"
        || path.next()? != "logs"
        || path.next()? != ".system_generated"
    {
        return None;
    }
    let id = path.next()?.to_str()?;
    let uuid = id.len() == 36
        && id.bytes().enumerate().all(|(i, ch)| {
            if [8, 13, 18, 23].contains(&i) {
                ch == b'-'
            } else {
                ch.is_ascii_hexdigit()
            }
        });
    uuid.then_some(id)
}

fn load(path: &Path) -> io::Result<Vec<TranscriptTurn>> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    let mut turns: Vec<TranscriptTurn> = Vec::new();
    while read_transcript_row(&mut reader, &mut line)? {
        let Ok(row) =
            serde_json::from_slice::<Value>(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line))
        else {
            continue;
        };
        let Some(content) = row["content"].as_str() else {
            continue;
        };
        let (role, content) = match (row["type"].as_str(), row["source"].as_str()) {
            (Some("USER_INPUT"), Some("USER_EXPLICIT")) => {
                let request = content
                    .split_once("<USER_REQUEST>")
                    .and_then(|(_, body)| body.split_once("</USER_REQUEST>"))
                    .map(|(body, _)| body);
                let Some(request) = request.or_else(|| {
                    (!content.contains("<ADDITIONAL_METADATA>")
                        && !content.contains("<USER_REQUEST>")
                        && !content.contains("<USER_SETTINGS_CHANGE>"))
                    .then_some(content)
                }) else {
                    continue;
                };
                ("user", request)
            }
            (Some("PLANNER_RESPONSE"), Some("MODEL")) => ("assistant", content),
            _ => continue,
        };
        if let Some(text) = transcript_text(content) {
            let timestamp = row["created_at"]
                .as_str()
                .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
                .map(|value| value.timestamp());
            if role == "assistant" {
                let Some(previous) = turns.last_mut() else {
                    continue;
                };
                if previous.role == "assistant" {
                    previous.text.push_str("\n\n");
                    previous.text.push_str(&text);
                    previous.timestamp = timestamp.or(previous.timestamp);
                    continue;
                }
            }
            turns.push(TranscriptTurn {
                turn_index: turns.len() + 1,
                role: role.into(),
                text,
                timestamp,
            });
        }
    }
    Ok(turns)
}

fn title(prompt: &str) -> String {
    let mut text = prompt.trim_start();
    while let Some((_, remaining)) = text
        .strip_prefix("@[")
        .and_then(|value| value.split_once(']'))
    {
        text = remaining.trim_start();
    }
    if text.is_empty() {
        prompt.to_owned()
    } else {
        text.to_owned()
    }
}

fn identify(path: &Path) -> io::Result<String> {
    conversation_id(path)
        .map(|id| format!("{ADAPTER}:{}", id.to_ascii_lowercase()))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "Invalid Antigravity transcript path",
            )
        })
}

pub(super) fn read(path: &Path, session: &str) -> io::Result<Vec<TranscriptTurn>> {
    if identify(path)? != session {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Log belongs to another session",
        ));
    }
    load(path)
}

pub(super) fn parse(path: &Path, previous: u64) -> io::Result<ParsedLogDelta> {
    let session_id = identify(path)?;
    // Antigravity can rewrite the transcript, including previously emitted steps.
    let file = fs::metadata(path)?;
    let mut hasher = DefaultHasher::new();
    "visible-antigravity-v2".hash(&mut hasher);
    file.len().hash(&mut hasher);
    file.modified()?.hash(&mut hasher);
    let revision = (hasher.finish() & ((1 << 52) - 1)).max(1);
    let turns = if revision == previous {
        Vec::new()
    } else {
        load(path)?
    };
    let mut timestamps = turns.iter().filter_map(|turn| turn.timestamp);
    let times = timestamps.next().map(|first| {
        timestamps.fold((first, first), |(start, end), time| {
            (start.min(time), end.max(time))
        })
    });
    Ok(ParsedLogDelta {
        session_id,
        agent_product: ADAPTER.into(),
        workspace_path: (revision != previous)
            .then(|| super::workspace::antigravity(path))
            .flatten(),
        mission: turns
            .iter()
            .find(|turn| turn.role == "user")
            .map(|turn| title(&turn.text)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_explicit_messages_and_reindexes_rewritten_transcripts() {
        let root = std::env::temp_dir().join(format!("amem-agy-{}", ulid::Ulid::new()));
        let id = "a30f27d4-8f9e-46be-9822-d1662073ba30";
        let directory = root.join(id).join(".system_generated/logs");
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("transcript.jsonl");
        let first = concat!(
            r#"{"type":"PLANNER_RESPONSE","source":"MODEL","content":"Report to the calling agent."}"#,
            "\n",
            r#"{"type":"USER_INPUT","source":"USER_EXPLICIT","content":"<USER_REQUEST>@[/repo/release.md] Check the release notes.</USER_REQUEST><ADDITIONAL_METADATA>hidden workspace state</ADDITIONAL_METADATA>","created_at":"2026-12-08T06:01:00Z"}"#,
            "\n",
            r#"{"type":"SYSTEM_MESSAGE","source":"SYSTEM","content":"system policy"}"#,
            "\n",
            r#"{"type":"GENERIC","source":"MODEL","content":"tool output"}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","source":"MODEL","content":"The release notes mention the fix.","thinking":"hidden reasoning"}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","source":"MODEL","content":"It ships on Friday."}"#,
            "\n",
        );
        fs::write(&path, first).unwrap();
        let delta = parse(&path, 0).unwrap();
        assert_eq!(delta.session_id, format!("antigravity:{id}"));
        assert_eq!(delta.turns.len(), 2);
        assert_eq!(delta.mission.as_deref(), Some("Check the release notes."));
        assert_eq!(
            delta.turns[0].text,
            "@[/repo/release.md] Check the release notes."
        );
        assert_eq!(
            delta.turns[1].text,
            "The release notes mention the fix.\n\nIt ships on Friday."
        );
        assert!(delta.turns[0].timestamp.is_some());
        assert!(parse(&path, delta.new_offset).unwrap().turns.is_empty());
        fs::write(&path, first.replace("release notes", "changelog entries")).unwrap();
        assert!(parse(&path, delta.new_offset).unwrap().reset);
        assert!(read(&path, "antigravity:another-session").is_err());
        fs::remove_file(path).unwrap();
    }
}
