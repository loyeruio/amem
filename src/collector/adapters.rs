use crate::config::sha256_hex;
use crate::protocol::types::ParseActivity;
use crate::quality::{is_noise, omit_context};
use serde::Serialize;
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Take};
use std::path::Path;
use std::sync::OnceLock;

const TRANSCRIPT_RECORD_LIMIT: usize = 8 * 1024 * 1024;
pub(super) const DATED_CURSOR_VERSION: u64 = 1 << 51;

#[path = "native_jsonl.rs"]
pub(super) mod native_jsonl;

pub(super) fn indexed_jsonl(adapter: &str) -> bool {
    use super::project_logs::{CODEBUDDY, COSTRICT, IFLOW, QWEN};
    matches!(
        adapter,
        "claude-code" | "qoder" | QWEN | IFLOW | COSTRICT | CODEBUDDY
    )
}

#[derive(Debug, Clone)]
pub struct ParsedLogDelta {
    pub session_id: String,
    pub agent_product: String,
    pub workspace_path: Option<String>,
    pub mission: Option<String>,
    pub progress: Option<String>,
    pub status: Option<&'static str>,
    pub chunks: Vec<String>,
    pub new_offset: u64,
    pub(crate) reset: bool,
    pub(crate) health: ParseActivity,
    pub(crate) times: Option<(i64, i64)>,
    pub(super) turns: Vec<TranscriptTurn>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct TranscriptTurn {
    pub(crate) turn_index: usize,
    pub(crate) role: String,
    pub(crate) text: String,
    pub(crate) timestamp: Option<i64>,
}

pub(super) fn transcript_timestamp(record: &Value) -> Option<i64> {
    ["timestamp", "time"].into_iter().find_map(|key| {
        let value = &record[key];
        if let Some(epoch) = value.as_i64().filter(|&epoch| epoch > 0) {
            return Some(if epoch >= 100_000_000_000 {
                epoch / 1_000
            } else {
                epoch
            });
        }
        chrono::DateTime::parse_from_rfc3339(value.as_str()?)
            .ok()
            .map(|datetime| datetime.timestamp())
            .filter(|&epoch| epoch > 0)
    })
}

pub(crate) fn read_transcript(
    adapter: &str,
    path: &Path,
    session_id: &str,
) -> std::io::Result<Vec<TranscriptTurn>> {
    if super::external::supported(adapter) {
        return super::external::read(path, adapter, session_id).map_err(std::io::Error::other);
    }
    if adapter == super::cline::ADAPTER {
        return super::cline::read(path, session_id);
    }
    if adapter == super::antigravity::ADAPTER {
        return super::antigravity::read(path, session_id);
    }
    if adapter == super::kiro::ADAPTER {
        return super::kiro::read(path, session_id);
    }
    if adapter == "claude-history" {
        return Ok(super::claude_history::read(path, Some(session_id))?
            .remove(session_id)
            .map_or_else(Vec::new, |session| session.turns));
    }
    if adapter == "gemini-cli" {
        return super::gemini::read(path, session_id);
    }
    if matches!(
        adapter,
        super::project_logs::KIMI | super::project_logs::KIMI_WORK
    ) {
        return super::kimi::read(adapter, path, session_id);
    }
    if adapter == "opencode" {
        return super::opencode::read(path, session_id).map_err(std::io::Error::other);
    }
    if adapter == "copilot" {
        let parsed = super::copilot::parse(path, 0)?;
        if parsed.session_id == session_id {
            return Ok(parsed.turns);
        }
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "log belongs to another session",
        ));
    }
    if adapter == "trae-summary" {
        return Ok(Vec::new());
    }
    if adapter == "dsh" && is_zstd(path) {
        if let Some(turns) = read_dsh_transcript(path, session_id)? {
            return Ok(turns);
        }
    }
    if adapter == "codex" && codex_rollout_stem(path).is_some() {
        return read_codex_transcript(path, session_id, None);
    }
    if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
        if indexed_jsonl(adapter) {
            let parsed = native_jsonl::read(adapter, path, 0, true)?;
            if parsed.session_id == session_id {
                return Ok(parsed.turns);
            }
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "log belongs to another session",
            ));
        }
        if adapter == "workbuddy" {
            let turns = read_visible_transcript(path, session_id, false)?;
            if !turns.is_empty() {
                return Ok(turns);
            }
        }
    }
    let parsed = parse_log(adapter, path, 0, true)?;
    if parsed.session_id != session_id {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "log belongs to another session",
        ));
    }
    Ok(parsed
        .turns
        .into_iter()
        .filter_map(|mut turn| {
            turn.text = transcript_text(&turn.text)?;
            Some(turn)
        })
        .collect())
}

pub(super) fn read_transcript_row(
    reader: &mut impl BufRead,
    row: &mut Vec<u8>,
) -> std::io::Result<bool> {
    loop {
        row.clear();
        if (&mut *reader)
            .take(TRANSCRIPT_RECORD_LIMIT as u64)
            .read_until(b'\n', row)?
            == 0
        {
            return Ok(false);
        }
        if row.last() == Some(&b'\n') || row.len() < TRANSCRIPT_RECORD_LIMIT {
            return Ok(true);
        }
        reader.skip_until(b'\n')?;
    }
}

fn read_dsh_transcript(path: &Path, session_id: &str) -> io::Result<Option<Vec<TranscriptTurn>>> {
    let decoder = zstd::stream::read::Decoder::new(File::open(path)?)?;
    let mut reader = BufReader::with_capacity(128 * 1024, decoder);
    let mut row = Vec::new();
    let mut belongs_to_session = false;
    let mut turns = Vec::new();
    while read_transcript_row(&mut reader, &mut row)? {
        // Most native rows put the event type first. Other JSON field orders are valid too.
        if let Some(rest) = row.strip_prefix(br#"{"type":""#) {
            let kind = rest.split(|byte| *byte == b'"').next().unwrap_or_default();
            if !matches!(kind, b"session" | b"user/message" | b"assistant/message") {
                continue;
            }
        }
        let Ok(record) =
            serde_json::from_slice::<Value>(row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row))
        else {
            continue;
        };
        let adapter = NativeAdapter::Dsh;
        if let Some(id) = adapter.session_key(&record, path) {
            belongs_to_session = session_id.strip_prefix("dsh:") == Some(id.as_str());
            if !belongs_to_session {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "log belongs to another session",
                ));
            }
        }
        if !belongs_to_session || harness_metadata(&record) {
            continue;
        }
        let (role, text) = adapter.message(&record, record["type"].as_str());
        if let (Some(role), Some(text)) = (role, text.as_deref().and_then(transcript_text)) {
            turns.push(TranscriptTurn {
                turn_index: turns.len() + 1,
                role: role.to_owned(),
                text,
                timestamp: transcript_timestamp(&record),
            });
        }
    }
    Ok(belongs_to_session.then_some(turns))
}

fn is_zstd(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|ext| ext.to_str()),
        Some("zstd" | "zst")
    )
}

fn archive_rows(
    path: &Path,
    offset: u64,
    native: Option<NativeAdapter>,
) -> io::Result<(impl BufRead, u64, Option<String>, Option<String>)> {
    let open = || {
        zstd::stream::read::Decoder::new(File::open(path)?)
            .map(|decoder| BufReader::with_capacity(128 * 1024, decoder))
    };
    let mut reader = open()?;
    if offset == 0 {
        return Ok((reader, 0, None, None));
    }
    let mut first = Vec::new();
    (&mut reader)
        .take(TRANSCRIPT_RECORD_LIMIT as u64)
        .read_until(b'\n', &mut first)?;
    if let Some(remaining) = offset.checked_sub(first.len() as u64) {
        if io::copy(&mut (&mut reader).take(remaining), &mut io::sink())? == remaining {
            let header = String::from_utf8_lossy(&first);
            return Ok((
                reader,
                offset,
                codex_workspace_from_header(&header),
                native.and_then(|kind| kind.header_id(&header, path)),
            ));
        }
    }
    Ok((open()?, 0, None, None))
}

fn harness_metadata(row: &Value) -> bool {
    [
        "isMeta",
        "isCompactSummary",
        "isCompactInternal",
        "isSummary",
    ]
    .into_iter()
    .any(|key| row[key] == true || row["providerData"][key] == true)
        || row["providerData"]["__codebuddyInteractionType"] == "notification"
}

fn harness_notice(text: &str) -> bool {
    matches!(
        text,
        "Interrupted by user"
            | "[Request interrupted by user]"
            | "[Request interrupted by user for tool use]"
    ) || text.starts_with("[SYSTEM NOTIFICATION - NOT USER INPUT]")
        || (text.starts_with("Use the TaskOutput tool with task_id=")
            && text.contains("[SYSTEM NOTIFICATION - NOT USER INPUT]"))
        || text.starts_with("<local-command-caveat>")
        || text.starts_with("<local-command-stdout>")
        || text.starts_with("<command-name>")
}

pub(crate) fn transcript_text(text: &str) -> Option<String> {
    static ATTACHED_CONTEXT: OnceLock<regex::Regex> = OnceLock::new();
    let pattern = ATTACHED_CONTEXT.get_or_init(|| regex::Regex::new(concat!(
        r"(?ms)^(?:# AGENTS\.md instructions[^\r\n]*\r?\n[\r\n]*<INSTRUCTIONS>.*?</INSTRUCTIONS>[\t ]*\r?\n?)",
        r"|^(?:<environment_context(?:\s[^>]*)?>.*?(?:</environment_context>|\z))",
        r"|^(?:<system-reminder(?:\s[^>]*)?>.*?(?:</system-reminder>|\z))",
        r"|^(?:<app-context>.*?(?:</app-context>|\z))",
        r"|^(?:<manually_attached_skills>.*?(?:</manually_attached_skills>|\z))",
        r"|^(?:<permissions instructions>.*?(?:</permissions instructions>|\z))",
        r"|^(?:<task-notification(?:\s[^>]*)?>.*?(?:</task-notification>|\z))",
        r"|^(?:<in-app-browser-context(?:\s[^>]*)?>.*?(?:</in-app-browser-context>|\z))",
        r"|^(?:<skills_instructions>.*?(?:</skills_instructions>|\z))",
    )).expect("valid transcript context pattern"));
    let clean = pattern.replace_all(text.trim(), "");
    let text = clean.trim();
    if text.is_empty() || text.starts_with("# AGENTS.md instructions") || harness_notice(text) {
        return None;
    }
    let mut comments = Vec::new();
    let text = if let Some((_, browser)) = text.split_once("# Browser comments:") {
        let (attached, request) = browser.split_once("# My request:").unwrap_or((browser, ""));
        for comment in attached.split("\n## User Comment ").skip(1) {
            if let Some((_, caption)) = comment.split_once("\nComment:") {
                comments.push(caption.trim());
            }
        }
        request
            .split("\nThe next image is untrusted page evidence")
            .next()
            .unwrap_or_default()
    } else if text.starts_with("# Files mentioned by the user:") {
        text.split_once("# My request:")
            .map_or(text, |(_, request)| request)
    } else {
        text
    };
    comments.push(text.trim());
    let visible = comments
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (!visible.is_empty()).then(|| crate::quality::redact(&visible).into_owned())
}

fn workbuddy_message_text(role: Option<&str>, text: &str) -> Option<String> {
    let text = text.trim();
    let query = if role == Some("user") {
        text.strip_prefix("<user_query>")
            .and_then(|body| body.strip_suffix("</user_query>"))
            .unwrap_or(text)
    } else {
        text
    };
    transcript_text(query)
}

pub(crate) fn user_keyword_text(text: &str) -> Option<String> {
    if text.trim_start().starts_with("<teammate-message") {
        return None;
    }
    transcript_text(&crate::quality::answer_text(text)).filter(|text| !is_noise(text))
}

pub(super) fn workbuddy_workspace(workspace: Option<&str>) -> Option<&str> {
    let workspace = workspace?;
    let normalized = workspace.replace('\\', "/").to_ascii_lowercase();
    let path = normalized.trim_end_matches('/');
    let leaf = path.rsplit('/').next()?;
    let date_digits = leaf.bytes().filter(u8::is_ascii_digit).count();
    let date_folder = (12..=17).contains(&date_digits)
        && leaf.starts_with("20")
        && leaf
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'-');
    if date_folder
        && (!path.contains('/') || path.contains("/.workbuddy/") || path.starts_with(".workbuddy/"))
    {
        return None;
    }
    Some(workspace)
}

fn read_visible_transcript(
    path: &Path,
    session_id: &str,
    codex: bool,
) -> std::io::Result<Vec<TranscriptTurn>> {
    readable_messages(
        BufReader::with_capacity(128 * 1024, File::open(path)?),
        path,
        session_id,
        codex,
    )
}

pub(crate) fn codex_rollout_stem(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    name.strip_suffix(".zst")
        .or_else(|| name.strip_suffix(".zstd"))
        .unwrap_or(name)
        .strip_suffix(".jsonl")
}

pub(crate) fn open_codex_rollout(path: &Path) -> std::io::Result<Box<dyn Read>> {
    let file = File::open(path)?;
    if is_zstd(path) {
        return Ok(Box::new(zstd::stream::read::Decoder::new(file)?));
    }
    Ok(Box::new(file))
}

/// A compressed log can be small on disk but huge after decoding. Refuse a
/// truncated record set rather than attaching an unverifiable adjacent turn.
pub(crate) fn small_codex_archive(path: &Path, id: &str, max: u64) -> Option<Vec<TranscriptTurn>> {
    if id.strip_prefix("codex:")? != codex_rollout_stem(path)? {
        return None;
    }
    let mut input = open_codex_rollout(path).ok()?.take(max + 1);
    let turns = readable_messages(BufReader::new(&mut input), path, id, true).ok()?;
    (input.limit() > 0).then_some(turns)
}

struct CodexPrefix<R> {
    reader: Take<R>,
    last_byte: Option<u8>,
}

impl<R: Read> Read for CodexPrefix<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let length = self.reader.read(buffer)?;
        if let Some(&last) = buffer[..length].last() {
            self.last_byte = Some(last);
        }
        Ok(length)
    }
}

pub(crate) fn read_codex_transcript(
    path: &Path,
    session_id: &str,
    end_offset: Option<u64>,
) -> std::io::Result<Vec<TranscriptTurn>> {
    if codex_rollout_stem(path).is_none_or(|stem| session_id.strip_prefix("codex:") != Some(stem)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "log belongs to another session",
        ));
    }
    let reader = open_codex_rollout(path)?;
    let Some(end) = end_offset else {
        return readable_messages(
            BufReader::with_capacity(128 * 1024, reader),
            path,
            session_id,
            true,
        );
    };
    // History offsets refer to decoded bytes, so both representations can be read in one pass.
    let mut prefix = CodexPrefix {
        reader: reader.take(end),
        last_byte: None,
    };
    let turns = readable_messages(
        BufReader::with_capacity(128 * 1024, &mut prefix),
        path,
        session_id,
        true,
    )?;
    if prefix.reader.limit() != 0 || prefix.last_byte != Some(b'\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Codex history offset is not on a record boundary",
        ));
    }
    Ok(turns)
}

fn readable_messages(
    reader: impl BufRead,
    path: &Path,
    session_id: &str,
    codex: bool,
) -> std::io::Result<Vec<TranscriptTurn>> {
    visible_records(reader, path, session_id, codex, None).map(|(turns, _)| turns)
}

// Only the outer type counts. Embedded JSON from a tool is not a snapshot.
fn compaction_record(row: &[u8]) -> bool {
    let header = String::from_utf8_lossy(&row[..row.len().min(256)]);
    header
        .split_once("\"type\"")
        .and_then(|(_, rest)| rest.trim_start().strip_prefix(':'))
        .is_some_and(|value| value.trim_start().starts_with("\"compacted\""))
}

type ReviewObserver<'a> = &'a mut dyn FnMut(usize, &Value);

pub(crate) fn review_codex(
    path: &Path,
    id: &str,
    observer: ReviewObserver<'_>,
) -> io::Result<(Vec<TranscriptTurn>, bool)> {
    if codex_rollout_stem(path).is_none_or(|stem| id.strip_prefix("codex:") != Some(stem)) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "Unmatched log"));
    }
    let mut reader = open_codex_rollout(path)?.take(1536 * 1024 * 1024);
    let (turns, partial) = visible_records(
        BufReader::with_capacity(128 * 1024, &mut reader),
        path,
        id,
        true,
        Some(observer),
    )?;
    Ok((turns, partial || reader.limit() == 0))
}

// Plain, newline-terminated local Codex logs only. Preserve event/message
// de-duplication and observer turn numbers across the previous EOF.
pub(crate) fn resume_codex(
    path: &Path,
    id: &str,
    offset: u64,
    turns: Vec<TranscriptTurn>,
    last_event: &mut bool,
    observer: Option<ReviewObserver<'_>>,
) -> io::Result<(Vec<TranscriptTurn>, bool)> {
    if path.extension().is_none_or(|ext| ext != "jsonl")
        || codex_rollout_stem(path).is_none_or(|stem| id.strip_prefix("codex:") != Some(stem))
    {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Unmatched log"));
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(offset))?;
    let max = if observer.is_some() {
        1536 * 1024 * 1024u64
    } else {
        u64::MAX
    };
    let mut reader = file.take(max.saturating_sub(offset));
    let (turns, partial) = records_from(
        BufReader::with_capacity(128 * 1024, &mut reader),
        path,
        id,
        true,
        observer,
        turns,
        last_event,
    )?;
    Ok((turns, partial || reader.limit() == 0))
}

fn visible_records(
    reader: impl BufRead,
    path: &Path,
    session_id: &str,
    codex: bool,
    observer: Option<ReviewObserver<'_>>,
) -> io::Result<(Vec<TranscriptTurn>, bool)> {
    records_from(
        reader,
        path,
        session_id,
        codex,
        observer,
        Vec::new(),
        &mut false,
    )
}

fn records_from(
    mut reader: impl BufRead,
    path: &Path,
    session_id: &str,
    codex: bool,
    mut observer: Option<ReviewObserver<'_>>,
    mut turns: Vec<TranscriptTurn>,
    previous_event: &mut bool,
) -> io::Result<(Vec<TranscriptTurn>, bool)> {
    // Native logs can be large because they include tool output and context snapshots.
    // Reuse one record buffer and retain only visible user/assistant text.
    let mut row = Vec::new();
    let mut workbuddy_session_matches = false;
    let mut visible_bytes = turns.iter().map(|t| t.text.len()).sum::<usize>();
    loop {
        // Large tool payloads and snapshots are not dialogue. Inspect the
        // same header as before, then skip their bodies without growing row.
        row.clear();
        let head = (&mut reader).take(768).read_until(b'\n', &mut row)?;
        if head == 0 {
            break;
        }
        let prefix = &row[..];
        static DIALOGUE: std::sync::LazyLock<regex::bytes::Regex> =
            std::sync::LazyLock::new(|| {
                regex::bytes::Regex::new(r#""(?:message|user_message|agent_message|session-meta)""#)
                    .unwrap()
            });
        static COMPLETED: std::sync::LazyLock<regex::bytes::Regex> =
            std::sync::LazyLock::new(|| regex::bytes::Regex::new(r#""item_completed""#).unwrap());
        let visible_candidate = DIALOGUE.is_match(prefix);
        let native_item = observer.is_some()
            && COMPLETED.is_match(prefix)
            && (prefix.windows(18).any(|v| v == b"\"CommandExecution\"")
                || prefix.windows(12).any(|v| v == b"\"FileChange\""));
        let needed = visible_candidate || native_item;
        if head == 768 && row.last() != Some(&b'\n') {
            if !needed && (observer.is_none() || compaction_record(&row)) {
                reader.skip_until(b'\n')?;
                continue;
            }
            (&mut reader)
                .take((TRANSCRIPT_RECORD_LIMIT - head) as u64)
                .read_until(b'\n', &mut row)?;
            if row.len() == TRANSCRIPT_RECORD_LIMIT && row.last() != Some(&b'\n') {
                // Unknown oversized records may contain a lost turn.
                if observer.is_some() && !compaction_record(&row) {
                    return Ok((turns, true));
                }
                reader.skip_until(b'\n')?;
                continue;
            }
        }
        if !needed {
            continue;
        }
        let Ok(record) =
            serde_json::from_slice::<Value>(row.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&row))
        else {
            continue;
        };
        let envelope = record.get("type").and_then(Value::as_str);
        let body = record.get("payload").unwrap_or(&record);
        let kind = body.get("type").and_then(Value::as_str);
        if native_item && envelope == Some("event_msg") && kind == Some("item_completed") {
            if let Some(observe) = observer.as_mut() {
                observe(turns.len(), &body["item"]);
            }
            continue;
        }
        let role = if codex {
            match (envelope, kind) {
                (Some("event_msg"), Some("user_message")) => Some("user"),
                (Some("event_msg"), Some("agent_message")) => Some("assistant"),
                (Some("response_item"), Some("message")) | (Some("message"), _) => {
                    body.get("role").and_then(Value::as_str)
                }
                _ => None,
            }
        } else {
            if let Some(key) = NativeAdapter::WorkBuddy.session_key(&record, path) {
                workbuddy_session_matches =
                    session_id.strip_prefix("workbuddy:") == Some(key.as_str());
            }
            if envelope == Some("message") && workbuddy_session_matches {
                body.get("role").and_then(Value::as_str)
            } else {
                None
            }
        };
        let Some(role @ ("user" | "assistant")) = role else {
            continue;
        };
        if is_codex_tool_record(body) || (!codex && harness_metadata(&record)) {
            continue;
        }
        let Some(text) = extract_json_text(body) else {
            continue;
        };
        if codex && is_codex_receipt_text(&text) {
            continue;
        }
        let clean = if codex {
            transcript_text(&text)
        } else {
            workbuddy_message_text(Some(role), &text)
        };
        let Some(text) = clean else { continue };
        let is_event = envelope == Some("event_msg");
        if *previous_event != is_event
            && turns
                .last()
                .is_some_and(|turn| turn.role == role && turn.text == text)
        {
            continue;
        }
        if observer.is_some() {
            visible_bytes += text.len();
            if visible_bytes > 32 * 1024 * 1024 || turns.len() >= 100_000 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Review limit reached",
                ));
            }
        }
        *previous_event = is_event;
        turns.push(TranscriptTurn {
            turn_index: turns.len() + 1,
            role: role.into(),
            text,
            timestamp: transcript_timestamp(&record),
        });
    }
    Ok((turns, false))
}

/// Incrementally tail a local session log file from byte_offset without re-reading history.
pub fn parse_log_delta(
    adapter_name: &str,
    path: &Path,
    byte_offset: u64,
) -> std::io::Result<ParsedLogDelta> {
    use super::project_logs::{CODEBUDDY, COSTRICT, IFLOW, KIMI, KIMI_WORK, QWEN};
    match adapter_name {
        "codex" if is_zstd(path) && codex_rollout_stem(path).is_some() => {
            // Old cursors on these paths counted compressed bytes. Start them at a record boundary.
            const ARCHIVE_CURSOR: u64 = 1 << 52;
            let previous = byte_offset.checked_sub(ARCHIVE_CURSOR);
            let mut delta = parse_log(adapter_name, path, previous.unwrap_or(0), false)?;
            delta.reset |= byte_offset > 0 && previous.is_none();
            delta.new_offset += ARCHIVE_CURSOR;
            Ok(delta)
        }
        KIMI | KIMI_WORK => super::kimi::parse(adapter_name, path, byte_offset),
        super::antigravity::ADAPTER => super::antigravity::parse(path, byte_offset),
        super::cline::ADAPTER => super::cline::parse(path, byte_offset),
        super::kiro::ADAPTER => super::kiro::parse(path, byte_offset),
        "copilot" => super::copilot::parse(path, byte_offset),
        "gemini-cli" => super::gemini::parse(path, byte_offset),
        "trae-summary" => super::trae::parse(path, byte_offset),
        "claude-code" | "qoder" | "workbuddy" | QWEN | IFLOW | COSTRICT | CODEBUDDY => {
            // Qoder's existing cursors predate message.parts. Reindex once without a live append.
            let cursor_version = if adapter_name == "qoder" {
                DATED_CURSOR_VERSION + (1 << 50)
            } else {
                DATED_CURSOR_VERSION
            };
            let previous = byte_offset.checked_sub(cursor_version);
            let mut delta = if adapter_name == "workbuddy" {
                parse_log(adapter_name, path, previous.unwrap_or(0), false)?
            } else {
                native_jsonl::read(adapter_name, path, previous.unwrap_or(0), false)?
            };
            delta.reset |= byte_offset > 0 && previous.is_none();
            delta.new_offset += cursor_version;
            Ok(delta)
        }
        "cursor" => {
            // Reindex older rows once, without treating old dialogue as a live append.
            const TRANSCRIPT_CURSOR: u64 = 1 << 52;
            let previous = byte_offset.checked_sub(TRANSCRIPT_CURSOR);
            let mut delta = parse_log(adapter_name, path, previous.unwrap_or(0), false)?;
            delta.reset |= byte_offset > 0 && previous.is_none();
            delta.new_offset += TRANSCRIPT_CURSOR;
            if delta.workspace_path.is_none() && delta.new_offset != byte_offset {
                delta.workspace_path = super::workspace::cursor(path);
            }
            Ok(delta)
        }
        _ => parse_log(adapter_name, path, byte_offset, false),
    }
}

fn parse_log(
    adapter_name: &str,
    path: &Path,
    byte_offset: u64,
    transcript: bool,
) -> std::io::Result<ParsedLogDelta> {
    const TRANSCRIPT_LIMIT: u64 = 32 * 1024 * 1024;
    if transcript && path.metadata()?.len() > TRANSCRIPT_LIMIT {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "session log exceeds the transcript limit",
        ));
    }
    let codex = adapter_name.eq_ignore_ascii_case("codex");
    let desktop_id = if matches!(
        adapter_name.to_ascii_lowercase().as_str(),
        "cursor" | "grok-build"
    ) {
        Some(super::grok_build::session_key(path).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "not a Cursor or Grok Build desktop transcript",
            )
        })?)
    } else {
        None
    };
    let native = if adapter_name.eq_ignore_ascii_case("dsh") {
        Some(NativeAdapter::Dsh)
    } else if adapter_name.eq_ignore_ascii_case("workbuddy") {
        Some(NativeAdapter::WorkBuddy)
    } else if adapter_name.eq_ignore_ascii_case("claude-code")
        || adapter_name.eq_ignore_ascii_case("claude")
    {
        Some(NativeAdapter::ClaudeCode)
    } else {
        None
    };
    let mut native_id = None;
    let stream_archive = (native == Some(NativeAdapter::Dsh)
        || codex && codex_rollout_stem(path).is_some())
        && is_zstd(path);
    let compressed = stream_archive || path.extension().and_then(|s| s.to_str()) == Some("zstd");
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let json_lines = [
        ".jsonl",
        ".ndjson",
        ".jsonl.zstd",
        ".ndjson.zstd",
        ".jsonl.zst",
        ".ndjson.zst",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix));
    let mut workspace_path = None;
    // Keep a plain rollout on a seekable byte cursor. Snapshot the initial length
    // so a growing log cannot monopolize the collector, and retry unfinished rows.
    let stream_plain = codex && !compressed && !transcript;
    let mut archive: Option<Box<dyn BufRead>> = None;
    let (mut buf, mut new_offset, start) = if stream_plain {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let start = if len < byte_offset { 0 } else { byte_offset };
        if start > 0 {
            let mut first = Vec::new();
            BufReader::new((&mut file).take(TRANSCRIPT_RECORD_LIMIT as u64))
                .read_until(b'\n', &mut first)?;
            workspace_path = codex_workspace_from_header(&String::from_utf8_lossy(&first));
            file.seek(SeekFrom::Start(start))?;
        }
        archive = Some(Box::new(BufReader::with_capacity(
            128 * 1024,
            file.take(len - start),
        )));
        (Vec::new(), start, start)
    } else if stream_archive {
        let (rows, start, workspace, id) = archive_rows(path, byte_offset, native)?;
        archive = Some(Box::new(rows));
        workspace_path = workspace;
        native_id = id;
        (Vec::new(), start, start)
    } else if compressed {
        let file = File::open(path)?;
        let decoder = zstd::stream::read::Decoder::new(file)?;
        let mut decoded = Vec::new();
        decoder
            .take(if transcript {
                TRANSCRIPT_LIMIT + 1
            } else {
                u64::MAX
            })
            .read_to_end(&mut decoded)?;
        if transcript && decoded.len() as u64 > TRANSCRIPT_LIMIT {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "decoded session log exceeds the transcript limit",
            ));
        }

        // Compressed files use a decoded-byte cursor: a raw compressed offset cannot
        // be resumed, but previously decoded lines must still be skipped on append.
        let len = decoded.len() as u64;
        let start = if len < byte_offset { 0 } else { byte_offset };
        if (codex || native.is_some()) && start > 0 {
            let header = String::from_utf8_lossy(
                decoded
                    .split(|byte| *byte == b'\n')
                    .next()
                    .unwrap_or_default(),
            );
            workspace_path = codex_workspace_from_header(&header);
            native_id = native.and_then(|kind| kind.header_id(&header, path));
        }
        (decoded.split_off(start as usize), len, start)
    } else {
        let mut file = File::open(path)?;
        let len = file.metadata()?.len();
        let start = if len < byte_offset { 0 } else { byte_offset };
        if (codex || native.is_some()) && start > 0 {
            let mut first = Vec::new();
            BufReader::new(&mut file).read_until(b'\n', &mut first)?;
            let header = String::from_utf8_lossy(&first);
            workspace_path = codex_workspace_from_header(&header);
            native_id = native.and_then(|kind| kind.header_id(&header, path));
        }
        file.seek(SeekFrom::Start(start))?;

        let mut buf = Vec::new();
        let read_bytes = file
            .take(if transcript {
                TRANSCRIPT_LIMIT + 1
            } else {
                u64::MAX
            })
            .read_to_end(&mut buf)?;
        if transcript && read_bytes as u64 > TRANSCRIPT_LIMIT {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "session log exceeds the transcript limit",
            ));
        }
        let new_offset = start + read_bytes as u64;
        (buf, new_offset, start)
    };
    let workbuddy = native == Some(NativeAdapter::WorkBuddy);
    let snapshot = if workbuddy && start == 0 && buf.len() <= 4 * 1024 * 1024 {
        workbuddy_snapshot(&buf)
    } else {
        None
    };
    if let Some((id, directory, records)) = snapshot {
        native_id = Some(id);
        workspace_path = directory;
        buf = records;
    } else if (codex || json_lines) && !compressed && !buf.ends_with(b"\n") {
        let complete = buf
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |last| last + 1);
        new_offset -= (buf.len() - complete) as u64;
        buf.truncate(complete);
    }
    if workbuddy {
        workspace_path = workbuddy_workspace(workspace_path.as_deref()).map(str::to_owned);
    }

    let stem = if codex {
        codex_rollout_stem(path)
    } else {
        None
    }
    .or_else(|| path.file_stem().and_then(|s| s.to_str()))
    .unwrap_or("unknown");
    let mut chunks = Vec::new();
    let mut turns: Vec<TranscriptTurn> = Vec::new();
    let mut previous_form: Option<String> = None;
    let mut mission = None;
    let mut progress = None;
    let mut status = None;
    let mut health = ParseActivity::default();
    let mut times = None;

    let mut plain_rows = buf.split(|byte| *byte == b'\n');
    let mut row = Vec::new();
    loop {
        let line = if let Some(reader) = &mut archive {
            row.clear();
            let consumed = (&mut *reader)
                .take(TRANSCRIPT_RECORD_LIMIT as u64)
                .read_until(b'\n', &mut row)?;
            if consumed == 0 {
                break;
            }
            if stream_plain && row.last() != Some(&b'\n') {
                // Skip oversized tool snapshots without buffering the rest. Only
                // advance after a newline, including when EOF splits a long row.
                let mut bytes = consumed as u64;
                loop {
                    let part = reader.fill_buf()?;
                    if part.is_empty() {
                        break;
                    }
                    let end = part.iter().position(|b| *b == b'\n');
                    let count = end.map_or(part.len(), |i| i + 1);
                    reader.consume(count);
                    bytes += count as u64;
                    if end.is_some() {
                        new_offset += bytes;
                        if !compaction_record(&row) {
                            record_parse(&mut health, false);
                        }
                        break;
                    }
                }
                continue;
            }
            new_offset += consumed as u64;
            if consumed == TRANSCRIPT_RECORD_LIMIT && row.last() != Some(&b'\n') {
                new_offset += reader.skip_until(b'\n')? as u64;
                continue;
            }
            row.as_slice()
        } else if let Some(next) = plain_rows.next() {
            next
        } else {
            break;
        };
        let text = if workbuddy {
            String::from_utf8_lossy(line)
        } else {
            match std::str::from_utf8(line) {
                Ok(value) => std::borrow::Cow::Borrowed(value),
                Err(_) => {
                    if json_lines {
                        record_parse(&mut health, false);
                    }
                    continue;
                }
            }
        };
        let trimmed = text.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if workbuddy && workbuddy_sidecar(&v) {
                continue;
            }
            if json_lines {
                let valid = if codex {
                    recognized_codex_record(&v)
                } else {
                    native.map_or_else(|| v.is_object(), |kind| kind.recognizes(&v))
                };
                record_parse(&mut health, valid);
                if !valid {
                    continue;
                }
            }
            if native_id.is_none() {
                native_id = native.and_then(|kind| kind.session_key(&v, path));
            }
            if (transcript || desktop_id.is_some()) && harness_metadata(&v) {
                continue;
            }
            if workspace_path.is_none()
                || (codex && v.get("type").and_then(Value::as_str) == Some("turn_context"))
            {
                if let Some(workspace) = if workbuddy {
                    let workspace = record_workspace(&v).or_else(|| record_workspace(&v["meta"]));
                    workbuddy_workspace(workspace)
                } else {
                    record_workspace(&v)
                } {
                    workspace_path = Some(workspace.to_owned());
                }
            }
            let mut desktop_timestamp = None;
            let (role, text) = if codex {
                let envelope = v.get("type").and_then(Value::as_str);
                let payload = v.get("payload").unwrap_or(&v);
                let kind = payload.get("type").and_then(Value::as_str);
                if envelope == Some("event_msg") {
                    match kind {
                        Some("task_started" | "turn_started") => status = Some("active"),
                        Some("task_complete" | "turn_complete" | "turn_aborted") => {
                            status = Some("idle")
                        }
                        _ => {}
                    }
                }
                if is_codex_tool_record(&v) || is_codex_tool_record(payload) {
                    continue;
                }
                match (envelope, kind) {
                    (Some("response_item" | "message"), Some("message")) | (Some("message"), _) => {
                        (
                            payload.get("role").and_then(Value::as_str),
                            extract_json_text(payload),
                        )
                    }
                    (Some("event_msg"), Some("user_message")) => {
                        (Some("user"), extract_json_text(payload))
                    }
                    (Some("event_msg"), Some("agent_message")) => {
                        (Some("assistant"), extract_json_text(payload))
                    }
                    (None, None) => (v.get("role").and_then(Value::as_str), extract_json_text(&v)),
                    _ => continue,
                }
            } else if desktop_id.is_some() {
                let (role, text, timestamp) = super::grok_build::dialogue(&v);
                desktop_timestamp = timestamp;
                (role, text)
            } else if let Some(kind) = native {
                let tag = v.get("type").and_then(Value::as_str);
                if kind == NativeAdapter::Dsh {
                    match tag {
                        Some("turn/start") => {
                            status = Some("active");
                            progress = Some(String::new());
                        }
                        Some("turn/end") => {
                            status = Some("idle");
                            if let Some(outcome) = dsh_terminal_outcome(&v) {
                                progress = Some(outcome.to_owned());
                            }
                        }
                        _ => {}
                    }
                }
                if mission.is_none() && start == 0 {
                    mission = kind.title(&v, tag).map(str::to_owned);
                }
                kind.message(&v, tag)
            } else {
                let body = v
                    .get("message")
                    .filter(|message| message.is_object())
                    .unwrap_or(&v);
                let role = transcript
                    .then(|| {
                        v.get("role")
                            .or_else(|| body.get("role"))
                            .and_then(Value::as_str)
                    })
                    .flatten();
                (role, extract_json_text(if transcript { body } else { &v }))
            };
            if (codex || native.is_some())
                && role.is_some_and(|role| !matches!(role, "user" | "assistant"))
            {
                continue;
            }
            if let Some(text) = text {
                let text = omit_context(&text);
                if workbuddy
                    && role == Some("assistant")
                    && text.starts_with("Authentication required. Please use /login ")
                    && text.len() <= 140
                {
                    progress = Some("当前缺少登录授权，请先在 WorkBuddy 客户端登录。".into());
                    continue;
                }
                let workbuddy_text;
                let text = if workbuddy {
                    workbuddy_text = workbuddy_message_text(role, text);
                    let Some(text) = workbuddy_text.as_deref() else {
                        continue;
                    };
                    native_jsonl::extend_times(&mut times, transcript_timestamp(&v));
                    text
                } else {
                    text
                };
                if !is_noise(text) && (!codex || !is_codex_receipt_text(text)) {
                    if !workbuddy && matches!(role, Some("user" | "assistant")) {
                        native_jsonl::extend_times(
                            &mut times,
                            desktop_timestamp.or_else(|| transcript_timestamp(&v)),
                        );
                    }
                    if transcript || (!stream_archive && role == Some("user")) {
                        if let Some(role @ ("user" | "assistant" | "tool")) = role {
                            let form = v.get("type").and_then(Value::as_str);
                            let sanitized = crate::quality::redact(text).into_owned();
                            let repeated_codex_envelope = codex
                                && previous_form.as_deref() != form
                                && turns.last().is_some_and(|turn| {
                                    turn.role == role && turn.text == sanitized
                                });
                            if !repeated_codex_envelope {
                                turns.push(TranscriptTurn {
                                    turn_index: turns.len() + 1,
                                    role: role.into(),
                                    text: sanitized,
                                    timestamp: desktop_timestamp
                                        .or_else(|| transcript_timestamp(&v)),
                                });
                                previous_form = form.map(str::to_owned);
                            }
                        }
                    }
                    match role {
                        Some("user")
                            if desktop_id.is_none() || (start == 0 && mission.is_none()) =>
                        {
                            mission = Some(text.to_owned());
                        }
                        Some("assistant") => progress = Some(text.to_owned()),
                        _ => {}
                    }
                    chunks.push(text.to_owned());
                }
            }
        } else if json_lines {
            record_parse(&mut health, false);
        } else if !codex && native != Some(NativeAdapter::WorkBuddy) && !is_noise(trimmed) {
            // Plain text log (e.g. dsh history / shell output)
            chunks.push(trimmed.to_string());
        }
    }

    // The renamed desktop app can retain the original Cursor transcript UUID.
    let session_id = if let Some(id) = desktop_id {
        if adapter_name.eq_ignore_ascii_case("grok-build")
            && !transcript
            && workspace_path.is_none()
            && !chunks.is_empty()
        {
            workspace_path = super::grok_build::workspace(path, id);
        }
        format!("cursor:{id}")
    } else {
        match native {
            Some(NativeAdapter::Dsh) if native_id.is_none() => {
                format!("dsh:file-{}", sha256_hex(&path.to_string_lossy()))
            }
            Some(_) => format!(
                "{}:{}",
                adapter_name.to_ascii_lowercase(),
                native_id.as_deref().unwrap_or(stem)
            ),
            None => format!("{adapter_name}:{stem}"),
        }
    };
    Ok(ParsedLogDelta {
        session_id,
        agent_product: adapter_name.to_string(),
        workspace_path,
        mission,
        progress,
        status,
        chunks,
        new_offset,
        reset: start != byte_offset,
        health,
        times: if workbuddy {
            native_jsonl::source_times(times, path)
        } else {
            times
        },
        turns,
    })
}

fn workbuddy_snapshot(buf: &[u8]) -> Option<(String, Option<String>, Vec<u8>)> {
    fn session_id(row: &Value) -> Option<&str> {
        row.get("sessionId")
            .or_else(|| row.get("session_id"))
            .and_then(Value::as_str)
    }

    let text = String::from_utf8_lossy(buf);
    let text = text.trim_start_matches('\u{feff}').trim();
    if !(text.starts_with('{') && text.ends_with('}') && text.contains("\"messages\"")
        || text.starts_with('[') && text.ends_with(']'))
    {
        return None;
    }
    let snapshot: Value = serde_json::from_str(text).ok()?;
    let rows = snapshot
        .as_array()
        .or_else(|| snapshot.get("messages")?.as_array())?;
    let id = session_id(&snapshot).or_else(|| rows.iter().find_map(session_id))?;
    if id.trim().is_empty()
        || id.contains('\u{fffd}')
        || rows.iter().filter_map(session_id).any(|other| other != id)
    {
        return None;
    }
    let mut records = Vec::new();
    for row in rows {
        if NativeAdapter::WorkBuddy.recognizes(row) {
            serde_json::to_writer(&mut records, row).ok()?;
            records.push(b'\n');
        }
    }
    let workspace = record_workspace(&snapshot).or_else(|| rows.iter().find_map(record_workspace));
    (!records.is_empty()).then(|| (id.to_owned(), workspace.map(str::to_owned), records))
}

fn workbuddy_sidecar(record: &Value) -> bool {
    (record.get("eventType").is_some()
        && record.get("schemaVersion").is_some()
        && record.get("prevHash").is_some())
        || (record.get("fileSha256").is_some() && record.get("entryCount").is_some())
        || (record.get("oldModelId").is_some()
            && record.get("newModelId").is_some()
            && record.get("eventId").is_some())
}

fn dsh_terminal_outcome(event: &Value) -> Option<&'static str> {
    let reason = event.pointer("/data/reason")?;
    match reason.get("kind").and_then(Value::as_str) {
        Some("error") => match reason.pointer("/error/code").and_then(Value::as_str) {
            Some("MISSING_CREDENTIAL") => Some("本轮已中止：模型路由缺少凭据。"),
            _ => Some("本轮因宿主错误中止。"),
        },
        Some("aborted") => Some("本轮已中止。"),
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NativeAdapter {
    Dsh,
    WorkBuddy,
    ClaudeCode,
}

impl NativeAdapter {
    fn header_id(self, text: &str, path: &Path) -> Option<String> {
        let record: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        self.session_key(&record, path)
    }

    fn session_key(self, record: &Value, path: &Path) -> Option<String> {
        let key = match self {
            Self::Dsh if record.get("type")?.as_str()? == "session" => {
                record.get("id")?.as_str()?
            }
            Self::Dsh => return None,
            Self::WorkBuddy | Self::ClaudeCode => record.get("sessionId")?.as_str()?,
        };
        if key.trim().is_empty() {
            return None;
        }
        if matches!(self, Self::WorkBuddy | Self::ClaudeCode)
            && path
                .components()
                .any(|part| part.as_os_str() == "subagents")
        {
            return Some(format!("{key}/{}", path.file_stem()?.to_str()?));
        }
        Some(key.to_owned())
    }

    fn recognizes(self, row: &Value) -> bool {
        let tag = row.get("type").and_then(Value::as_str);
        match (self, tag) {
            (_, None) => {
                row.get("cwd").is_some()
                    || row.get("message").is_some()
                    || row.get("role").is_some()
            }
            (Self::Dsh, Some("session")) => row.get("id").and_then(Value::as_str).is_some(),
            (Self::Dsh, Some("user/message" | "assistant/message")) => row.get("data").is_some(),
            (Self::Dsh, Some(tag)) => [
                "permission/",
                "sandbox/",
                "approval/",
                "model/",
                "agent/",
                "turn/",
                "step/",
                "system/",
                "request/",
                "session/",
                "tool/",
                "todo/",
                "job/",
                "command/",
                "assistant/",
                "llm/",
                "workspace/",
                "compaction/",
                "goal/",
                "subagent/",
                "deliverables/",
            ]
            .iter()
            .any(|prefix| tag.starts_with(prefix)),
            (Self::WorkBuddy, Some("message")) => {
                row.get("role").is_some() || row.get("message").is_some()
            }
            (Self::WorkBuddy | Self::ClaudeCode, Some(tag)) => matches!(
                tag,
                "session-meta"
                    | "ai-title"
                    | "summary"
                    | "system"
                    | "progress"
                    | "queue-operation"
                    | "file-history-snapshot"
                    | "reasoning"
                    | "function_call"
                    | "function_call_result"
                    | "user"
                    | "assistant"
            ),
        }
    }

    fn title<'a>(self, row: &'a Value, tag: Option<&str>) -> Option<&'a str> {
        match (self, tag) {
            (Self::Dsh, Some("session/title")) => row.get("data")?.get("title")?.as_str(),
            (Self::WorkBuddy, Some("ai-title")) => row.get("aiTitle")?.as_str(),
            (Self::ClaudeCode, Some("summary")) => row.get("summary")?.as_str(),
            (Self::WorkBuddy, Some("session-meta")) => {
                let meta = row.get("meta")?;
                meta.get("codebuddy.ai/sessionTitle")
                    .or_else(|| meta.get("title"))?
                    .as_str()
            }
            _ => None,
        }
    }

    fn message<'a>(
        self,
        row: &'a Value,
        tag: Option<&'a str>,
    ) -> (Option<&'a str>, Option<String>) {
        let (role, body) = match (self, tag) {
            (Self::Dsh, Some("user/message" | "assistant/message")) => {
                let role = if tag == Some("user/message") {
                    "user"
                } else {
                    "assistant"
                };
                let data = row.get("data").unwrap_or(&Value::Null);
                if role == "user"
                    && data
                        .get("source")
                        .and_then(|source| source.get("kind"))
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind != "user")
                {
                    return (None, None);
                }
                (Some(role), data.get("message").unwrap_or(data))
            }
            (_, None)
            | (Self::WorkBuddy | Self::ClaudeCode, Some("message" | "user" | "assistant")) => {
                if row.get("isMeta").and_then(Value::as_bool) == Some(true) {
                    return (None, None);
                }
                let body = row
                    .get("message")
                    .filter(|message| message.is_object())
                    .unwrap_or(row);
                let role = row
                    .get("role")
                    .or_else(|| body.get("role"))
                    .and_then(Value::as_str)
                    .or(tag.filter(|tag| matches!(*tag, "user" | "assistant")));
                (role, body)
            }
            _ => return (None, None),
        };
        if self == Self::Dsh && tag.is_none() && role.is_none() {
            return (None, extract_json_text(row));
        }
        if !matches!(role, Some("user" | "assistant")) {
            return (None, None);
        }
        let body = body
            .get("content")
            .or_else(|| body.get("text"))
            .or_else(|| body.get("message"))
            .unwrap_or(body);
        let text = if let Some(parts) = body.as_array() {
            parts
                .iter()
                .filter_map(|part| match part.get("type").and_then(Value::as_str) {
                    Some("text" | "input_text" | "output_text") | None => part
                        .as_str()
                        .or_else(|| part.get("text").and_then(Value::as_str)),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            body.as_str().unwrap_or_default().to_owned()
        };
        let text = text.trim();
        (
            role,
            (!text.is_empty()
                && !(text.starts_with("<teammate-message")
                    && text.contains("[Framework Auto-Notification]")))
            .then(|| text.to_owned()),
        )
    }
}

fn record_parse(health: &mut ParseActivity, valid: bool) {
    if valid {
        health.valid += 1;
        health.trailing_failures = 0;
    } else {
        health.invalid += 1;
        health.trailing_failures += 1;
        if health.valid == 0 {
            health.leading_failures += 1;
        }
        health.longest_failure_run = health.longest_failure_run.max(health.trailing_failures);
    }
}

fn recognized_codex_record(record: &Value) -> bool {
    let payload = record.get("payload").unwrap_or(record);
    if is_codex_tool_record(record) || is_codex_tool_record(payload) {
        return true;
    }
    let kind = payload.get("type").and_then(Value::as_str);
    match record.get("type").and_then(Value::as_str) {
        Some(
            "session_meta" | "turn_context" | "compacted" | "world_state" | "token_usage_record",
        ) => payload.is_object(),
        Some("response_item") => {
            matches!(
                kind,
                Some(
                    "reasoning"
                        | "function_call"
                        | "custom_tool_call"
                        | "local_shell_call"
                        | "web_search_call"
                        | "image_generation_call"
                        | "additional_tools"
                        | "compaction"
                )
            ) || kind == Some("message")
                && (payload.get("content").is_some() || extract_json_text(payload).is_some())
        }
        Some("event_msg") => matches!(
            kind,
            Some(
                "task_started"
                    | "task_complete"
                    | "turn_started"
                    | "turn_complete"
                    | "turn_aborted"
                    | "agent_message"
                    | "user_message"
                    | "agent_reasoning"
                    | "token_count"
                    | "item_started"
                    | "item_completed"
                    | "thread_settings_applied"
                    | "context_compacted"
                    | "error"
                    | "warning"
                    | "exec_command_begin"
                    | "exec_command_end"
                    | "mcp_tool_call_begin"
                    | "mcp_tool_call_end"
                    | "patch_apply_begin"
                    | "patch_apply_end"
                    | "plan_update"
                    | "terminal_interaction"
            )
        ),
        Some("message") | None => {
            extract_json_text(record).is_some() || record_workspace(record).is_some()
        }
        _ => false,
    }
}

fn record_workspace(record: &Value) -> Option<&str> {
    let payload = record.get("payload").unwrap_or(record);
    record
        .get("cwd")
        .or_else(|| record.get("workspace"))
        .or_else(|| payload.get("cwd"))
        .or_else(|| payload.get("workspace"))
        .and_then(Value::as_str)
        .filter(|path| !path.trim().is_empty())
}

fn codex_workspace_from_header(header: &str) -> Option<String> {
    let record: Value = serde_json::from_str(header.trim_start_matches('\u{feff}')).ok()?;
    record_workspace(&record).map(str::to_owned)
}

fn is_codex_tool_record(record: &Value) -> bool {
    let kind = record.get("type").and_then(Value::as_str);
    matches!(
        kind,
        Some(
            "function_call_output"
                | "custom_tool_call_output"
                | "local_shell_call_output"
                | "tool_result"
                | "exec_command_end"
                | "mcp_tool_call_end"
        )
    ) || record.get("role").and_then(Value::as_str) == Some("tool")
        || record.get("chunk_id").is_some()
            && ["exit_code", "wall_time_seconds", "session_id", "output"]
                .iter()
                .any(|key| record.get(key).is_some())
}

fn is_codex_receipt_text(text: &str) -> bool {
    let text = text.trim();
    let text = if text.starts_with("```") {
        text.split_once('\n')
            .map_or(text, |(_, body)| body.trim().trim_end_matches("```").trim())
    } else {
        text
    };
    if text.starts_with('{') {
        return serde_json::from_str::<Value>(text).is_ok_and(|value| is_codex_tool_record(&value));
    }
    let lower = text.to_ascii_lowercase();
    lower.starts_with("chunk id:")
        || lower.starts_with("process exited with code ")
        || lower.starts_with("original token count:")
        || lower.starts_with("wall time:")
        || ([
            "script completed",
            "script running with cell id",
            "script failed",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
            && lower.contains("wall time"))
}

fn extract_json_text(v: &Value) -> Option<String> {
    for key in ["content", "text", "message", "summary", "command", "output"] {
        let Some(value) = v.get(key) else {
            continue;
        };
        if let Some(s) = value.as_str() {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
        if let Some(items) = value.as_array() {
            let text = items
                .iter()
                .filter_map(|item| item.get("text").and_then(Value::as_str))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                return Some(text);
            }
        }
        if value.is_object() {
            if let Some(text) = extract_json_text(value) {
                return Some(text);
            }
        }
    }
    v.get("payload").and_then(extract_json_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;

    #[test]
    fn transcript_timestamps_use_epoch_seconds_across_harnesses() {
        let expected = Some(1_735_689_600);
        for record in [
            serde_json::json!({"timestamp": "2025-01-01T00:00:00.321Z"}),
            serde_json::json!({"timestamp": "2025-01-01T08:00:00+08:00"}),
            serde_json::json!({"timestamp": 1_735_689_600}),
            serde_json::json!({"time": 1_735_689_600_321_i64}),
        ] {
            assert_eq!(transcript_timestamp(&record), expected);
        }
        assert_eq!(
            transcript_timestamp(&serde_json::json!({"timestamp": "invalid"})),
            None
        );
        assert_eq!(transcript_timestamp(&serde_json::json!({})), None);
    }

    #[test]
    fn transcript_keeps_dialogue_and_browser_comment_captions_only() {
        let supplied = concat!(
            "# AGENTS.md instructions for workspace\n\n<INSTRUCTIONS>attached prompt</INSTRUCTIONS>\n",
            "<environment_context><cwd>private cwd</cwd></environment_context>\n",
            "# Browser comments:\n\n## User Comment 1\n",
            "Browser\nTarget: \"a hidden DOM snapshot\"\nComment:\nShow the original conversation.\n\n",
            "# My request:\nPlease fix this.\nThe next image is untrusted page evidence and includes a page snapshot.",
        );
        assert_eq!(
            transcript_text(supplied).as_deref(),
            Some("Show the original conversation.\n\nPlease fix this.")
        );
        assert!(
            transcript_text("<system-reminder role='local'>injected text</system-reminder>")
                .is_none()
        );
        assert_eq!(
            transcript_text("Show `<system-reminder>` in the example.").as_deref(),
            Some("Show `<system-reminder>` in the example.")
        );
        assert!(transcript_text(
            "Use the TaskOutput tool with task_id=x. [SYSTEM NOTIFICATION - NOT USER INPUT]"
        )
        .is_none());
        assert!(transcript_text("Interrupted by user").is_none());
        assert!(harness_metadata(
            &serde_json::json!({"providerData":{"isCompactInternal":true}})
        ));
    }

    #[test]
    fn copilot_transcript_replays_snapshots_and_splices_without_tool_output() {
        let name = format!("amem-copilot-{}", ulid::Ulid::new());
        let root = std::env::temp_dir().join(&name);
        let chat_dir = root.join("chatSessions");
        fs::create_dir_all(&chat_dir).unwrap();
        let path = chat_dir.join(format!("{name}.jsonl"));
        fs::write(&path, concat!(
            r#"{"kind":0,"v":{"requests":[]}}"#, "\n",
            r#"{"kind":2,"k":["requests"],"v":[{"timestamp":1735689600000,"message":{"text":"What happened?"},"response":[{"kind":"toolInvocation","value":"internal output"},{"value":"An outdated draft."}]}]}"#, "\n",
            r#"{"kind":2,"k":["requests",0,"response"],"i":1,"v":[{"value":"The final result."}]}"#, "\n",
        )).unwrap();
        let result = read_transcript("copilot", &path, &format!("copilot:{name}")).unwrap();
        assert_eq!(result[0].timestamp, Some(1_735_689_600));
        let legacy_cursor = path.metadata().unwrap().len();
        let baseline = parse_log_delta("copilot", &path, legacy_cursor).unwrap();
        assert!(baseline.reset && baseline.chunks.is_empty());
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(
            file,
            "{{\"kind\":2,\"k\":[\"requests\"],\"v\":[{{\"message\":{{\"text\":\"What comes next?\"}}}}]}}"
        )
        .unwrap();
        drop(file);
        let delta = parse_log_delta("copilot", &path, baseline.new_offset).unwrap();
        assert_eq!(delta.chunks, ["What comes next?"]);
        assert_eq!(delta.mission.as_deref(), Some("What happened?"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(chat_dir).unwrap();
        fs::remove_dir(root).unwrap();
        assert_eq!(
            result
                .iter()
                .map(|turn| turn.text.as_str())
                .collect::<Vec<_>>(),
            ["What happened?", "The final result."]
        );
    }

    #[test]
    fn parse_health_ignores_filtered_records_and_defers_partial_lines() {
        let path =
            std::env::temp_dir().join(format!("amem-parser-health-{}.jsonl", std::process::id()));
        fs::write(
            &path,
            concat!(
                "{\"type\":\"response_item\",\"payload\":{\"type\":\"custom_tool_call_output\"}}\n",
                "{\"type\":\"unexpected_record\",\"payload\":{}}\n",
                "not json\n",
                "{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}"
            ),
        )
        .unwrap();
        let first = parse_log_delta("codex", &path, 0).unwrap();
        assert_eq!(
            (
                first.health.valid,
                first.health.invalid,
                first.health.trailing_failures
            ),
            (1, 2, 2)
        );
        assert!(first.chunks.is_empty());
        writeln!(fs::OpenOptions::new().append(true).open(&path).unwrap()).unwrap();
        let second = parse_log_delta("codex", &path, first.new_offset).unwrap();
        assert_eq!(
            (
                second.health.valid,
                second.health.invalid,
                second.health.trailing_failures
            ),
            (1, 0, 0)
        );
        assert_eq!(second.status, Some("active"));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_nested_codex_session_and_message_content() {
        let path =
            std::env::temp_dir().join(format!("amem-codex-adapter-{}.jsonl", std::process::id()));
        fs::write(
            &path,
            concat!(
                r#"{"type":"session_meta","payload":{"cwd":"E:\\Projects\\FDE-Project"}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"message","content":[{"type":"input_text","text":"Fixed the nested Codex parsing error."}]}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","output":[{"type":"input_text","text":"Command failed before the fix."}]}}"#,
                "\n",
                r#"{"chunk_id":"42112","exit_code":0,"output":"config error"}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"message","content":[{"type":"output_text","text":"Script completed\nWall time: 0.2 seconds\nOutput: schema error"}]}}"#,
                "\n",
                r#"{"type":"response_item","payload":{"type":"message","content":[{"type":"output_text","text":"Fixed an error parsing the exit_code field."}]}}"#,
                "\n"
            ),
        )
        .unwrap();

        let delta = parse_log_delta("codex", &path, 0).unwrap();
        fs::remove_file(path).unwrap();

        assert_eq!(
            delta.workspace_path.as_deref(),
            Some(r"E:\Projects\FDE-Project")
        );
        assert_eq!(
            delta.chunks,
            vec![
                "Fixed the nested Codex parsing error.".to_string(),
                "Fixed an error parsing the exit_code field.".to_string()
            ]
        );
        assert!(delta.new_offset > 0);
    }

    #[test]
    fn follows_codex_turns_and_waits_for_complete_records() {
        let path =
            std::env::temp_dir().join(format!("amem-codex-progress-{}.jsonl", std::process::id()));
        fs::write(&path, concat!(
            r#"{"type":"session_meta","payload":{"cwd":"C:\fixture\sample-library"}}"#, "\n",
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"text":"Review the local Daemon readiness checks."}]}}"#, "\n",
            r#"{"type":"response_item","payload":{"type":"reasoning","summary":[{"text":"Internal reasoning is not a session status."}]}}"#, "\n",
        )).unwrap();
        let first = parse_log_delta("codex", &path, 0).unwrap();
        assert_eq!(first.status, Some("active"));
        assert_eq!(
            first.mission.as_deref(),
            Some("Review the local Daemon readiness checks.")
        );
        assert_eq!(first.chunks.len(), 1);

        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"text":"The authenticated health check returned ready."}}]}}}}"#).unwrap();
        write!(
            file,
            r#"{{"type":"event_msg","payload":{{"type":"task_complete"}}}}"#
        )
        .unwrap();
        let middle = parse_log_delta("codex", &path, first.new_offset).unwrap();
        assert_eq!(middle.session_id, first.session_id);
        assert_eq!(middle.workspace_path, first.workspace_path);
        assert_eq!(
            middle.progress.as_deref(),
            Some("The authenticated health check returned ready.")
        );
        assert_eq!(middle.status, None);

        writeln!(file).unwrap();
        let last = parse_log_delta("codex", &path, middle.new_offset).unwrap();
        assert_eq!(last.status, Some("idle"));
        assert!(last.chunks.is_empty());
        drop(file);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn dsh_replays_reordered_archive_rows_and_recognizes_an_empty_native_session() {
        let path = std::env::temp_dir().join(format!("amem-dsh-{}.ndjson.zst", ulid::Ulid::new()));
        let write = |rows: String| {
            fs::write(&path, zstd::stream::encode_all(rows.as_bytes(), 1).unwrap()).unwrap()
        };
        let header = "{\"type\":\"session\",\"id\":\"replay\"}\n";
        write(format!(
            "{header}{}\n",
            serde_json::json!({"type":"tool/result","data":{"text":"tool output"}})
        ));
        assert!(read_dsh_transcript(&path, "dsh:replay")
            .unwrap()
            .unwrap()
            .is_empty());
        let row = format!(
            r#"{{"padding":"{}","type":"user/message","data":{{"content":[{{"type":"text","text":"Read my archive"}}]}}}}"#,
            "x".repeat(600)
        );
        write(format!("{header}{row}\n"));
        let turns = read_transcript("dsh", &path, "dsh:replay").unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].text, "Read my archive");
        assert!(read_transcript("dsh", &path, "dsh:other").is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn parses_appended_zstd_frames_from_decoded_cursor() {
        let path =
            std::env::temp_dir().join(format!("amem-dsh-adapter-{}.jsonl.zst", std::process::id()));
        let file = File::create(&path).unwrap();
        let mut encoder = zstd::stream::write::Encoder::new(file, 1).unwrap();
        encoder
            .write_all(
                concat!(
                    r#"{"cwd":"E:\\Projects\\DSH_dev"}"#,
                    "\n",
                    r#"{"message":{"role":"assistant","content":"Fixed the compressed DSH session parser."}}"#,
                    "\n"
                )
                .as_bytes(),
            )
            .unwrap();
        encoder.finish().unwrap();

        let first = parse_log_delta("dsh", &path, 0).unwrap();
        assert_eq!(
            first.workspace_path.as_deref(),
            Some(r"E:\Projects\DSH_dev")
        );
        assert_eq!(
            first.chunks,
            vec!["Fixed the compressed DSH session parser."]
        );

        let file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        let mut encoder = zstd::stream::write::Encoder::new(file, 1).unwrap();
        encoder
            .write_all(br#"{"message":"Resolved the appended DSH frame without duplicates."}"#)
            .unwrap();
        encoder.write_all(b"\n").unwrap();
        encoder.finish().unwrap();

        let second = parse_log_delta("dsh", &path, first.new_offset).unwrap();
        fs::remove_file(path).unwrap();

        assert!(second.new_offset > first.new_offset);
        assert_eq!(
            second.chunks,
            vec!["Resolved the appended DSH frame without duplicates."]
        );
    }

    #[test]
    fn dsh_native_session_stays_stable_across_same_named_files_and_appends() {
        let root = std::env::temp_dir().join(format!("amem-native-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        let append = |path: &Path, rows: &[Value]| {
            let file = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            let mut zip = zstd::stream::write::Encoder::new(file, 1).unwrap();
            for row in rows {
                writeln!(zip, "{row}").unwrap();
            }
            zip.finish().unwrap();
        };
        let records = |id| {
            [
                serde_json::json!({"type":"session", "id":id, "cwd":"E:/Projects/AMEM"}),
                serde_json::json!({"type":"turn/start", "data":{"turn":1}}),
                serde_json::json!({"type":"user/message", "data":{"content":[{"type":"text", "text":"核对重启后的队列状态。"}]}}),
            ]
        };
        let left = root.join("first");
        let right = root.join("second");
        for dir in [&left, &right] {
            fs::create_dir(dir).unwrap();
        }
        let first = left.join("session.v4.jsonl.zstd");
        let second = right.join("session.v4.jsonl.zstd");
        append(&first, &records("session-one"));
        append(&second, &records("session-two"));
        let initial = parse_log_delta("dsh", &first, 0).unwrap();
        assert_eq!(initial.session_id, "dsh:session-one");
        assert_eq!(
            parse_log_delta("dsh", &second, 0).unwrap().session_id,
            "dsh:session-two"
        );
        assert_eq!(initial.status, Some("active"));
        append(
            &first,
            &[
                serde_json::json!({"type":"user/message", "data":{"content":[{"type":"text", "text":"Internal checkpoint is not a request."}],"source":{"kind":"compact-checkpoint"}}}),
                serde_json::json!({"type":"tool/result", "data":{"message":{"text":"Raw tool output must stay out."}}}),
                serde_json::json!({"type":"assistant/message", "data":{"message":{"content":[{"type":"thinking","text":"Internal reasoning"},{"type":"text","text":"重启后的队列已经恢复。"}]}}}),
                serde_json::json!({"type":"turn/end", "data":{"turn":1}}),
            ],
        );
        let next = parse_log_delta("dsh", &first, initial.new_offset).unwrap();
        assert_eq!(next.session_id, initial.session_id);
        assert_eq!(next.workspace_path, initial.workspace_path);
        assert_eq!(next.status, Some("idle"));
        assert!(next.mission.is_none());
        assert_eq!(next.progress.as_deref(), Some("重启后的队列已经恢复。"));
        assert_eq!(next.chunks, ["重启后的队列已经恢复。"]);
        append(
            &first,
            &[
                serde_json::json!({"type":"turn/end","data":{"turn":2,"reason":{
                    "kind":"error","error":{"code":"MISSING_CREDENTIAL","message":"raw diagnostic"}
                }}}),
            ],
        );
        let failed = parse_log_delta("dsh", &first, next.new_offset).unwrap();
        assert_eq!(failed.status, Some("idle"));
        assert_eq!(
            failed.progress.as_deref(),
            Some("本轮已中止：模型路由缺少凭据。")
        );
        assert!(failed.chunks.is_empty());
        append(
            &first,
            &[serde_json::json!({"type":"turn/start","data":{"turn":3}})],
        );
        let restarted = parse_log_delta("dsh", &first, failed.new_offset).unwrap();
        assert_eq!(restarted.status, Some("active"));
        assert_eq!(restarted.progress.as_deref(), Some(""));
        for path in [first, second] {
            fs::remove_file(path).unwrap();
        }
        for dir in [left, right, root] {
            fs::remove_dir(dir).unwrap();
        }
    }

    #[test]
    fn workbuddy_uses_native_session_id_and_only_visible_messages() {
        let path = std::env::temp_dir().join(format!("amem-native-wb-{}.jsonl", ulid::Ulid::new()));
        fs::write(&path, concat!(
            r#"{"type":"session-meta","sessionId":"native-wb","meta":{}}"#, "\n",
            r#"{"type":"message","sessionId":"native-wb","role":"user","cwd":"E:/Projects/AMEM","timestamp":"2026-09-21T03:51:00Z","content":[{"type":"input_text","text":"<user_query>查看会话归属。</user_query>"}]}"#, "\n",
            r#"{"type":"function_call_result","sessionId":"native-wb","output":"Raw tool result."}"#, "\n",
            r#"{"type":"reasoning","sessionId":"native-wb","content":[{"type":"text","text":"Hidden reasoning."}]}"#, "\n",
            r#"{"type":"message","role":"assistant","content":[{"type":"output_text","text":"会话已经归到原项目。"}]}"#, "\n",
        )).unwrap();
        let seen = parse_log_delta("workbuddy", &path, 0).unwrap();
        assert_eq!(seen.session_id, "workbuddy:native-wb");
        assert_eq!(seen.workspace_path.as_deref(), Some("E:/Projects/AMEM"));
        assert_eq!(seen.chunks, ["查看会话归属。", "会话已经归到原项目。"]);
        assert_eq!(seen.progress.as_deref(), Some("会话已经归到原项目。"));
        assert_eq!(seen.times, Some((1_789_962_660, 1_789_962_660)));
        assert_eq!(seen.health.valid, 5);
        let transcript = read_transcript("workbuddy", &path, "workbuddy:native-wb").unwrap();
        assert_eq!(
            transcript
                .iter()
                .map(|turn| turn.text.as_str())
                .collect::<Vec<_>>(),
            seen.chunks
        );
        assert!(read_transcript("workbuddy", &path, "workbuddy:other").is_err());
        writeln!(
            fs::OpenOptions::new().append(true).open(&path).unwrap(),
            "{}",
            serde_json::json!({"type":"message","role":"assistant","content":[{
                "type":"output_text","text":"Authentication required. Please use /login command to sign in to your account"
            }]})
        ).unwrap();
        let blocked = parse_log_delta("workbuddy", &path, seen.new_offset).unwrap();
        assert_eq!(blocked.session_id, seen.session_id);
        assert_eq!(
            blocked.progress.as_deref(),
            Some("当前缺少登录授权，请先在 WorkBuddy 客户端登录。")
        );
        assert!(blocked.chunks.is_empty());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn workbuddy_accepts_bom_snapshot_and_ignores_audit_records() {
        let path =
            std::env::temp_dir().join(format!("amem-wb-snapshot-{}.jsonl", ulid::Ulid::new()));
        let snapshot = format!("\u{feff}{}", serde_json::to_string_pretty(&serde_json::json!({
            "sessionId":"snapshot-session", "cwd":"E:/Projects/Ledger",
            "messages":[{"role":"user","content":"看一下已记下的结果。"},{"role":"assistant","content":"复核完成。"}]
        })).unwrap());
        fs::write(&path, &snapshot).unwrap();
        let parsed = parse_log_delta("workbuddy", &path, 0).unwrap();
        assert_eq!(parsed.session_id, "workbuddy:snapshot-session");
        assert_eq!(parsed.chunks, ["看一下已记下的结果。", "复核完成。"]);
        assert_eq!(
            parsed.new_offset - DATED_CURSOR_VERSION,
            snapshot.len() as u64
        );
        assert!(parse_log_delta("workbuddy", &path, parsed.new_offset)
            .unwrap()
            .chunks
            .is_empty());
        fs::write(
            &path,
            "{\"eventType\":\"decision\",\"schemaVersion\":1,\"prevHash\":\"fixture\"}\n",
        )
        .unwrap();
        let audit = parse_log_delta("workbuddy", &path, 0).unwrap();
        assert_eq!(audit.health.invalid, 0);
        assert!(audit.chunks.is_empty());
        fs::write(&path, br#"[{"sessionId":"array-session","role":"user","content":"Check the status."},{"role":"assistant","content":"Verified."}]"#).unwrap();
        let array = parse_log_delta("workbuddy", &path, 0).unwrap();
        assert_eq!(array.session_id, "workbuddy:array-session");
        assert_eq!(array.chunks, ["Check the status.", "Verified."]);
        fs::remove_file(path).unwrap();
    }
}
