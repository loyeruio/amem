use crate::collector::adapters::{read_codex_transcript, TranscriptTurn};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct InitialRecord {
    #[serde(rename = "type")]
    kind: String,
    payload: SessionHeader,
}

#[derive(Deserialize)]
struct SessionHeader {
    id: String,
    history_base: Option<HistoryBase>,
}

#[derive(Deserialize)]
struct HistoryBase {
    thread_id: String,
    end_byte_offset: u64,
}

#[derive(Serialize)]
pub(crate) struct CodexHistory {
    turns: Vec<SourceTurn>,
    pub(crate) segment_ids: Vec<String>,
    history_incomplete: bool,
}

#[derive(Serialize)]
struct SourceTurn {
    #[serde(flatten)]
    turn: TranscriptTurn,
    source_session_id: String,
    source_turn_index: usize,
}

fn header(path: &Path) -> Option<SessionHeader> {
    let mut reader = BufReader::new(File::open(path).ok()?.take(8 * 1024 * 1024));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    let value: InitialRecord =
        serde_json::from_slice(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line)).ok()?;
    (value.kind == "session_meta").then_some(value.payload)
}

pub(crate) fn read(
    session_id: &str,
    path: &Path,
    mut find_source: impl FnMut(&str) -> Option<(String, PathBuf)>,
) -> io::Result<CodexHistory> {
    let latest = read_codex_transcript(path, session_id, None)?;
    let mut segments = vec![(session_id.to_owned(), latest)];
    let mut seen = HashSet::from([path.to_path_buf()]);
    let mut incomplete = false;
    if let Some(current) = header(path) {
        let thread_id = current.id;
        let mut inherited = current.history_base;
        while let Some(base) = inherited {
            let rollout_id = base.thread_id.to_ascii_lowercase();
            if !valid_id(&rollout_id) {
                incomplete = true;
                break;
            }
            let Some((source_id, source_path)) = find_source(&rollout_id) else {
                incomplete = true;
                break;
            };
            let Some(source_header) = header(&source_path) else {
                incomplete = true;
                break;
            };
            // Only stitch rotations of the same logical thread. Forks can belong to another project.
            if !source_header.id.eq_ignore_ascii_case(&thread_id) || !seen.insert(source_path.clone()) {
                incomplete = true;
                break;
            }
            let Ok(turns) = read_codex_transcript(&source_path, &source_id, Some(base.end_byte_offset)) else {
                incomplete = true;
                break;
            };
            segments.push((source_id, turns));
            inherited = source_header.history_base;
        }
    }
    segments.reverse();
    let mut turns = Vec::new();
    let mut segment_ids = Vec::new();
    for (source_session_id, messages) in segments {
        for mut turn in messages {
            let source_turn_index = turn.turn_index;
            turn.turn_index = turns.len() + 1;
            turns.push(SourceTurn { turn, source_session_id: source_session_id.clone(), source_turn_index });
        }
        segment_ids.push(source_session_id);
    }
    Ok(CodexHistory { turns, segment_ids, history_incomplete: incomplete })
}

fn valid_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(index, byte)| {
        if [8, 13, 18, 23].contains(&index) { byte == b'-' } else { byte.is_ascii_hexdigit() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    const THREAD: &str = "11111111-1111-4111-8111-111111111111";
    const CHILD: &str = "22222222-2222-4222-8222-222222222222";

    fn rollout(id: &str, history: Option<serde_json::Value>, messages: &[&str]) -> String {
        let mut lines = vec![json!({"type":"session_meta","payload":{"id":id,"history_base":history}}).to_string()];
        lines.extend(messages.iter().map(|text| {
            json!({"type":"event_msg","payload":{"type":"user_message","message":text}}).to_string()
        }));
        lines.join("\n") + "\n"
    }

    #[test]
    fn joins_only_inherited_prefix_and_preserves_local_turn_coordinates() {
        let root = std::env::temp_dir().join(format!("amem-codex-history-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        let parent = root.join(format!("{THREAD}.jsonl"));
        let child = root.join(format!("{CHILD}.jsonl"));
        let prefix = rollout(THREAD, None, &["First request"]);
        let history = json!({"thread_id":THREAD,"end_byte_offset":prefix.len()});
        fs::write(&parent, rollout(THREAD, None, &["First request", "Abandoned parent retry"])).unwrap();
        fs::write(&child, rollout(THREAD, Some(history), &["Continued request"])).unwrap();
        let resolve = |id: &str| (id == THREAD).then(|| (format!("codex:{THREAD}"), parent.clone()));
        let result = read(&format!("codex:{CHILD}"), &child, resolve).unwrap();
        assert!(!result.history_incomplete);
        assert_eq!(result.turns.iter().map(|row| row.turn.text.as_str()).collect::<Vec<_>>(), ["First request", "Continued request"]);
        assert_eq!(result.turns[1].turn.turn_index, 2);
        assert_eq!(result.turns[1].source_turn_index, 1);
        assert_eq!(result.turns[0].source_session_id, format!("codex:{THREAD}"));
        let missing = read(&format!("codex:{CHILD}"), &child, |_| None).unwrap();
        assert!(missing.history_incomplete);
        assert_eq!(missing.turns.len(), 1);
        fs::remove_file(parent).unwrap();
        fs::remove_file(child).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
