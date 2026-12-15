use super::adapters::{read_transcript_row, transcript_text, transcript_timestamp, TranscriptTurn};
use crate::storage::sqlite::SqliteStore;
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::path::Path;

pub(super) struct HistorySession {
    pub workspace: Option<String>,
    pub turns: Vec<TranscriptTurn>,
}

pub(super) fn read(
    path: &Path,
    session: Option<&str>,
) -> io::Result<HashMap<String, HistorySession>> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut row = Vec::new();
    let mut sessions = HashMap::new();
    while read_transcript_row(&mut reader, &mut row)? {
        let Ok(record) =
            serde_json::from_slice::<Value>(row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row))
        else {
            continue;
        };
        let Some(native) = record["sessionId"].as_str().filter(|id| {
            id.len() == 36
                && id
                    .bytes()
                    .all(|byte| byte == b'-' || byte.is_ascii_hexdigit())
        }) else {
            continue;
        };
        let id = format!("claude-code:{native}");
        if session.is_some_and(|wanted| wanted != id) {
            continue;
        }
        let Some(text) = record["display"].as_str().and_then(transcript_text) else {
            continue;
        };
        let history = sessions.entry(id).or_insert_with(|| HistorySession {
            workspace: record["project"].as_str().map(str::to_owned),
            turns: Vec::new(),
        });
        history.turns.push(TranscriptTurn {
            role: "user".into(),
            turn_index: history.turns.len() + 1,
            text,
            timestamp: transcript_timestamp(&record),
        });
    }
    Ok(sessions)
}

pub(super) fn index_file(store: &SqliteStore, path: &Path) -> anyhow::Result<usize> {
    let source = path.to_string_lossy();
    let metadata = path.metadata()?;
    let modified = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let revision = format!("claude-history-v1:{}:{modified}", metadata.len());
    let sessions = read(path, None)?;
    let mut indexed = 0;
    for (id, history) in sessions {
        let mut times = history.turns.iter().filter_map(|turn| turn.timestamp);
        let range = times.next().map(|first| {
            times.fold((first, first), |(first, last), timestamp| {
                (first.min(timestamp), last.max(timestamp))
            })
        });
        let title: String = history.turns[0].text.chars().take(260).collect();
        if !store.register_partial_transcript(
            &id,
            history.workspace.as_deref(),
            &title,
            &source,
            range,
        )? {
            continue;
        }
        if !store.transcript_index_current(&id, &source, &revision)? {
            store.index_transcript(&id, &source, &revision, &history.turns)?;
            indexed += 1;
        }
    }
    Ok(indexed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::adapters::read_transcript;
    use crate::protocol::types::ParseActivity;

    #[test]
    fn partial_prompts_keep_original_time_and_yield_to_the_complete_log() {
        let path = std::env::temp_dir().join(format!("history-{}.jsonl", ulid::Ulid::new()));
        let native = "12345678-1234-1234-1234-123456789abc";
        let id = format!("claude-code:{native}");
        std::fs::write(
            &path,
            serde_json::json!({
                "sessionId": native, "display": "Recovered prompt about typography",
                "project": "E:/Project", "timestamp": 1700000000000_i64,
                "pastedContents": {"hidden": "private blob"}
            })
            .to_string(),
        )
        .unwrap();
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        assert_eq!(index_file(&store, &path).unwrap(), 1);
        let turns = read_transcript("claude-history", &path, &id).unwrap();
        assert_eq!(turns[0].timestamp, Some(1700000000));
        assert_eq!(turns[0].text, "Recovered prompt about typography");
        assert_eq!(
            store.session_source(&id).unwrap().unwrap().0,
            "claude-history"
        );
        assert!(store.annotation_sessions(Some(&id)).unwrap().is_empty());
        let health = ParseActivity {
            valid: 2,
            ..ParseActivity::default()
        };
        store
            .update_cursor(
                crate::storage::sqlite::CursorUpdate {
                    source_path: "complete.jsonl",
                    adapter_name: "claude-code",
                    session_id: Some(&id),
                    previous_offset: 0,
                    byte_offset: 100,
                    reset: false,
                },
                &health,
            )
            .unwrap();
        assert_eq!(index_file(&store, &path).unwrap(), 0);
        assert_eq!(store.session_source(&id).unwrap().unwrap().0, "claude-code");
        std::fs::remove_file(path).unwrap();
    }
}
