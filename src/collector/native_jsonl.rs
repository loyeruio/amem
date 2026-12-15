use super::{
    harness_metadata, record_parse, record_workspace, transcript_text, transcript_timestamp,
    NativeAdapter, ParsedLogDelta, TranscriptTurn, TRANSCRIPT_RECORD_LIMIT,
};
use crate::collector::project_logs::{self, CODEBUDDY};
use crate::protocol::types::ParseActivity;
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

const WINDOW_BYTES: usize = 256 * 1024;

pub(in crate::collector) fn extend_times(times: &mut Option<(i64, i64)>, epoch: Option<i64>) {
    if let Some(epoch) = epoch {
        *times = Some(times.map_or((epoch, epoch), |(first, last)| {
            (first.min(epoch), last.max(epoch))
        }));
    }
}

pub(in crate::collector) fn source_times(
    times: Option<(i64, i64)>,
    path: &Path,
) -> Option<(i64, i64)> {
    times.or_else(|| {
        let modified = path.metadata().ok()?.modified().ok()?;
        let epoch = modified.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        (epoch > 0).then_some((epoch, epoch))
    })
}

pub(super) fn read(
    adapter: &str,
    path: &Path,
    offset: u64,
    transcript: bool,
) -> io::Result<ParsedLogDelta> {
    let file = File::open(path)?;
    let length = file.metadata()?.len();
    let start = if length < offset { 0 } else { offset };
    let mut reader = BufReader::with_capacity(128 * 1024, file);
    let mut result = ParsedLogDelta {
        session_id: format!(
            "{adapter}:{}",
            path.file_stem()
                .and_then(|name| name.to_str())
                .unwrap_or_default()
        ),
        agent_product: adapter.to_owned(),
        workspace_path: None,
        mission: None,
        progress: None,
        status: None,
        chunks: Vec::new(),
        new_offset: start,
        reset: start != offset,
        health: ParseActivity::default(),
        times: None,
        turns: Vec::new(),
    };
    if !transcript && start == length {
        return Ok(result);
    }
    let mut row = Vec::new();
    let mut native_id = None;
    let mut captured_bytes = 0;
    let claude = adapter == "claude-code";
    // Old cursors can point at a log whose first line is metadata. Inspect a
    // few header rows to recover the stable source ID before reading the append.
    let header_end = if start == 0 { 0 } else { start.min(256 * 1024) };
    let mut position = 0;
    while position < length {
        if position < start && position >= header_end {
            reader.seek(SeekFrom::Start(start))?;
            position = start;
        }
        let header = position < start;
        row.clear();
        let count = (&mut reader)
            .take(TRANSCRIPT_RECORD_LIMIT as u64)
            .read_until(b'\n', &mut row)?;
        if count == 0 {
            break;
        }
        position += count as u64;
        if row.last() != Some(&b'\n') {
            if count == TRANSCRIPT_RECORD_LIMIT {
                position += reader.skip_until(b'\n')? as u64;
                if !header && position < length {
                    result.new_offset = position;
                }
                continue;
            }
            if !transcript {
                break;
            }
        }
        if !header {
            result.new_offset = position;
        }
        let raw = row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row);
        if raw.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(raw) else {
            if !header {
                record_parse(&mut result.health, false);
            }
            continue;
        };
        let kind = record.get("type").and_then(Value::as_str);
        let key = if claude {
            NativeAdapter::ClaudeCode.session_key(&record, path)
        } else {
            record["sessionId"]
                .as_str()
                .filter(|id| !id.trim().is_empty())
                .map(str::to_owned)
        };
        if key
            .as_ref()
            .is_some_and(|key| native_id.as_ref().is_some_and(|id| id != key))
        {
            continue;
        }
        if native_id.is_none() {
            native_id = key;
        }
        if result.workspace_path.is_none() {
            result.workspace_path = record_workspace(&record)
                .or_else(|| record_workspace(&record["data"]))
                .map(str::to_owned);
        }
        if header {
            continue;
        }
        if !record.is_object() {
            record_parse(&mut result.health, false);
            continue;
        }
        // Valid metadata and tool traffic are expected, and don't indicate parser drift.
        record_parse(&mut result.health, true);
        if harness_metadata(&record) {
            continue;
        }
        let (role, message) = if project_logs::uses_parts(adapter, &record) {
            let message = project_logs::gemini_dialogue(&record);
            message.map_or((None, None), |(role, text)| (Some(role), Some(text)))
        } else {
            NativeAdapter::ClaudeCode.message(&record, kind)
        };
        let (Some(role), Some(text)) = (role, message.and_then(|text| transcript_text(&text)))
        else {
            continue;
        };
        let timestamp = transcript_timestamp(&record);
        extend_times(&mut result.times, timestamp);
        if !transcript {
            if role == "user" && start == 0 && result.mission.is_none() {
                result.mission = Some(text.chars().take(260).collect());
            }
            if role == "assistant" {
                result.progress = Some(text.chars().take(360).collect());
            }
            let mut end = text.len().min(WINDOW_BYTES.saturating_sub(captured_bytes));
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            if end > 0 {
                captured_bytes += end;
                result.chunks.push(text[..end].to_owned());
            }
        }
        result.turns.push(TranscriptTurn {
            turn_index: result.turns.len() + 1,
            role: role.to_owned(),
            text,
            timestamp,
        });
    }
    // Existing CodeBuddy links use the filename ID.
    if let Some(key) = native_id.filter(|_| adapter != CODEBUDDY) {
        result.session_id = format!("{adapter}:{key}");
    }
    result.times = source_times(result.times, path);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::adapters::{parse_log_delta, read_transcript};
    use std::fs::{self, OpenOptions};
    use std::io::Write;

    #[test]
    fn large_claude_log_can_read_and_tail_dialogue_after_oversized_records() {
        let path = std::env::temp_dir().join(format!("claude-large-{}.jsonl", ulid::Ulid::new()));
        let mut file = File::create(&path).unwrap();
        writeln!(file, r#"{{"type":"user","sessionId":"native-1","cwd":"E:/Work/Example","timestamp":"2026-08-01T10:00:00Z","message":{{"role":"user","content":"Start the transcript"}}}}"#).unwrap();
        let blocks = vec![b' '; 9 * 1024 * 1024];
        for _ in 0..4 {
            file.write_all(&blocks).unwrap();
            writeln!(file).unwrap();
        }
        writeln!(file, r#"{{"type":"assistant","sessionId":"native-1","timestamp":"2026-08-02T11:00:00Z","message":{{"role":"assistant","content":[{{"type":"text","text":"Blue umbrella marker"}},{{"type":"tool_use","text":"Hidden payload"}}]}}}}"#).unwrap();
        drop(file);
        let baseline = parse_log_delta("claude-code", &path, 60).unwrap();
        assert!(baseline.reset);
        assert_eq!(baseline.session_id, "claude-code:native-1");
        assert_eq!(baseline.workspace_path.as_deref(), Some("E:/Work/Example"));
        assert_eq!(
            baseline.times.unwrap().1 - baseline.times.unwrap().0,
            90_000
        );
        let turns = read_transcript("claude-code", &path, &baseline.session_id).unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].text, "Blue umbrella marker");
        let mut append = OpenOptions::new().append(true).open(&path).unwrap();
        write!(append, r#"{{"type":"user","sessionId":"native-1","message":{{"role":"user","content":"Third turn"}}}}"#).unwrap();
        assert_eq!(
            parse_log_delta("claude-code", &path, baseline.new_offset)
                .unwrap()
                .new_offset,
            baseline.new_offset
        );
        writeln!(append).unwrap();
        drop(append);
        let delta = parse_log_delta("claude-code", &path, baseline.new_offset).unwrap();
        assert_eq!(delta.chunks, ["Third turn"]);
        assert!(!delta.reset);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn qoder_jsonl_keeps_dialogue_and_ignores_hook_payloads() {
        let path = std::env::temp_dir().join(format!("qoder-{}.jsonl", ulid::Ulid::new()));
        fs::write(&path, concat!(
            r#"{"type":"session_meta","sessionId":"qoder-01","data":{"meta_type":"session_info"}}"#, "\n",
            r#"{"type":"progress","sessionId":"qoder-01","data":{"type":"hook_progress","message":"Hook details"}}"#, "\n",
            r#"{"type":"user","sessionId":"qoder-01","cwd":"D:/Project","timestamp":"2026-08-09T14:00:00Z","message":{"role":"user","content":"Explain the dependency graph"}}"#, "\n",
            r#"{"type":"assistant","sessionId":"qoder-01","message":{"role":"assistant","content":[{"type":"text","text":"The resolver uses the lockfile."},{"type":"tool_use","text":"Tool configuration"}]}}"#, "\n",
            r#"{"type":"user","sessionId":"qoder-01","message":{"role":"user","content":[{"type":"tool_result","text":"Private tool output"}]}}"#, "\n",
            r#"{"type":"assistant","sessionId":"qoder-other","message":{"role":"assistant","content":"Another session"}}"#, "\n"
        )).unwrap();
        let delta = parse_log_delta("qoder", &path, 0).unwrap();
        assert_eq!(delta.session_id, "qoder:qoder-01");
        assert_eq!(delta.workspace_path.as_deref(), Some("D:/Project"));
        assert_eq!(
            delta.chunks,
            [
                "Explain the dependency graph",
                "The resolver uses the lockfile."
            ]
        );
        assert_eq!(
            read_transcript("qoder", &path, &delta.session_id)
                .unwrap()
                .len(),
            2
        );
        assert!(read_transcript("qoder", &path, "qoder:qoder-other").is_err());
        fs::remove_file(path).unwrap();
    }
}
