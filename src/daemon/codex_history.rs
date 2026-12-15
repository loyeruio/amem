use super::project_review::pages::read_codex_transcript;
use crate::collector::adapters::{codex_rollout_stem, open_codex_rollout, TranscriptTurn};
use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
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
    let mut reader = BufReader::new(open_codex_rollout(path).ok()?.take(8 * 1024 * 1024));
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line).ok()?;
    let value: InitialRecord =
        serde_json::from_slice(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line)).ok()?;
    (value.kind == "session_meta").then_some(value.payload)
}

pub(crate) fn find_rollout(cfg: &AppConfig, rollout: &str) -> Option<(String, PathBuf)> {
    crate::collector::watcher::source_roots(cfg)
        .into_iter()
        .filter(|(adapter, _)| adapter == "codex")
        .filter_map(|(_, root)| root.canonicalize().ok())
        .find_map(|root| rollout_in(&root, rollout))
}

fn rollout_in(root: &Path, rollout: &str) -> Option<(String, PathBuf)> {
    if root.is_file() {
        return matching_rollout(root, root, rollout);
    }
    let mut pending = vec![root.to_path_buf()];
    let mut seen = HashSet::from([root.to_path_buf()]);
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_file() {
                if let Some(source) = matching_rollout(&path, root, rollout) {
                    return Some(source);
                }
            } else if kind.is_dir() && !kind.is_symlink() {
                if let Ok(canonical) = path.canonicalize() {
                    if canonical.starts_with(root) && seen.insert(canonical.clone()) {
                        pending.push(canonical);
                    }
                }
            }
        }
    }
    None
}

fn matching_rollout(path: &Path, root: &Path, rollout: &str) -> Option<(String, PathBuf)> {
    let stem = codex_rollout_stem(path)?;
    if stem != rollout
        && !stem
            .strip_suffix(rollout)
            .is_some_and(|prefix| prefix.ends_with(['-', '_']))
    {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    (canonical.starts_with(root) && codex_rollout_stem(&canonical) == Some(stem))
        .then(|| (format!("codex:{stem}"), canonical))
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
            if !source_header.id.eq_ignore_ascii_case(&thread_id)
                || !seen.insert(source_path.clone())
            {
                incomplete = true;
                break;
            }
            let Ok(turns) =
                read_codex_transcript(&source_path, &source_id, Some(base.end_byte_offset))
            else {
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
            turns.push(SourceTurn {
                turn,
                source_session_id: source_session_id.clone(),
                source_turn_index,
            });
        }
        segment_ids.push(source_session_id);
    }
    Ok(CodexHistory {
        turns,
        segment_ids,
        history_incomplete: incomplete,
    })
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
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
        let mut lines = vec![
            json!({"type":"session_meta","payload":{"id":id,"history_base":history}}).to_string(),
        ];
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
        fs::write(
            &parent,
            rollout(THREAD, None, &["First request", "Abandoned parent retry"]),
        )
        .unwrap();
        fs::write(
            &child,
            rollout(THREAD, Some(history), &["Continued request"]),
        )
        .unwrap();
        let resolve =
            |id: &str| (id == THREAD).then(|| (format!("codex:{THREAD}"), parent.clone()));
        let result = read(&format!("codex:{CHILD}"), &child, resolve).unwrap();
        assert!(!result.history_incomplete);
        assert_eq!(
            result
                .turns
                .iter()
                .map(|row| row.turn.text.as_str())
                .collect::<Vec<_>>(),
            ["First request", "Continued request"]
        );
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

    #[test]
    fn streams_compressed_rollout_as_a_source_and_as_a_history_prefix() {
        let root = std::env::temp_dir().join(format!("amem-codex-archive-{}", ulid::Ulid::new()));
        let archive_dir = root.join("2026").join("11").join("04");
        fs::create_dir_all(&archive_dir).unwrap();
        let stem = format!("rollout-{THREAD}");
        let source_id = format!("codex:{stem}");
        let parent = archive_dir.join(format!("{stem}.jsonl.zst"));
        let child = root.join(format!("{CHILD}.jsonl"));
        let prefix = rollout(THREAD, None, &["First request"]);
        let archived = rollout(THREAD, None, &["First request", "Abandoned parent retry"]);
        fs::write(
            &parent,
            zstd::stream::encode_all(archived.as_bytes(), 1).unwrap(),
        )
        .unwrap();
        let history = json!({"thread_id":THREAD,"end_byte_offset":prefix.len()});
        fs::write(
            &child,
            rollout(THREAD, Some(history), &["Continued request"]),
        )
        .unwrap();

        let archive =
            crate::collector::adapters::read_transcript("codex", &parent, &source_id).unwrap();
        assert_eq!(archive.len(), 2);
        let result = read(&format!("codex:{CHILD}"), &child, |id| {
            rollout_in(&root.canonicalize().unwrap(), id)
        })
        .unwrap();
        assert!(!result.history_incomplete);
        let messages: Vec<_> = result
            .turns
            .iter()
            .map(|item| item.turn.text.as_str())
            .collect();
        assert_eq!(messages, ["First request", "Continued request"]);
        assert_eq!(result.turns[0].source_session_id, source_id);
        assert_eq!(result.turns[0].source_turn_index, 1);
        assert!(read_codex_transcript(&parent, &source_id, Some(prefix.len() as u64 - 1)).is_err());
        assert!(
            read_codex_transcript(&parent, &source_id, Some(archived.len() as u64 + 1)).is_err()
        );
        assert!(!archive_dir.join(format!("{stem}.jsonl")).exists());

        let alternate = parent.with_extension("zstd");
        fs::rename(&parent, &alternate).unwrap();
        let delta = crate::collector::adapters::parse_log_delta("codex", &alternate, 8).unwrap();
        assert!(delta.reset);
        assert_eq!(delta.session_id, source_id);
        assert_eq!(delta.health.valid, 3);
        let tail =
            crate::collector::adapters::parse_log_delta("codex", &alternate, delta.new_offset)
                .unwrap();
        assert_eq!(tail.new_offset, delta.new_offset);
        assert_eq!(tail.health.valid, 0);
        assert_eq!(
            crate::collector::adapters::read_transcript("codex", &alternate, &source_id)
                .unwrap()
                .len(),
            2
        );
        fs::remove_file(alternate).unwrap();
        fs::remove_file(child).unwrap();
        fs::remove_dir(archive_dir).unwrap();
        fs::remove_dir(root.join("2026").join("11")).unwrap();
        fs::remove_dir(root.join("2026")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
