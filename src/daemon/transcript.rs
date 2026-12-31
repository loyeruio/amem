use super::server::AppState;
use crate::collector::adapters::{self, TranscriptTurn};
use crate::protocol::types::SessionSummary;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

type ReadResult<T> = Result<T, (StatusCode, &'static str)>;

const PAGE_CHARS: usize = 8_400;
const EXCERPT_CHARS: usize = 420;
const MAX_MATCHES: usize = 4;
const MAX_PAGE_TURNS: usize = 24;

pub(crate) fn local_source(state: &AppState, id: &str) -> Option<(String, PathBuf)> {
    let (adapter, path) = state.store.session_source(id).ok().flatten()?;
    let path = PathBuf::from(path);
    let canonical = path
        .canonicalize()
        .or_else(|error| {
            if error.kind() == std::io::ErrorKind::NotFound
                && matches!(adapter.as_str(), "codex" | "dsh")
            {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                let base = name
                    .strip_suffix(".zstd")
                    .or_else(|| name.strip_suffix(".zst"))
                    .unwrap_or(name);
                if base.ends_with(".jsonl") || adapter == "dsh" && base.ends_with(".ndjson") {
                    for suffix in ["", ".zst", ".zstd"] {
                        let candidate = path.with_file_name(format!("{base}{suffix}"));
                        if candidate != path {
                            match candidate.canonicalize() {
                                Ok(found) => return Ok(found),
                                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                                Err(e) => return Err(e),
                            }
                        }
                    }
                }
            }
            Err(error)
        })
        .ok()?;
    crate::collector::watcher::source_roots(&state.cfg)
        .into_iter()
        .any(|(source, path)| {
            source == adapter
                && path.canonicalize().is_ok_and(|root| {
                    if matches!(adapter.as_str(), "claude-history" | "opencode") {
                        canonical == root
                    } else {
                        canonical.starts_with(root)
                    }
                })
        })
        .then_some((adapter, canonical))
}

pub(crate) fn load_visible(
    adapter: &str,
    path: &std::path::Path,
    id: &str,
) -> ReadResult<Vec<TranscriptTurn>> {
    let mut turns = if adapter == "codex" && adapters::codex_rollout_stem(path).is_some() {
        super::project_review::pages::read_codex_transcript(path, id, None)
    } else {
        adapters::read_transcript(adapter, path, id)
    }
    .map_err(|_| (StatusCode::NOT_FOUND, "The session log is unavailable"))?;
    if adapter == "workbuddy" {
        for turn in &mut turns {
            if turn.role != "user" {
                continue;
            }
            if let Some(rest) = turn.text.strip_prefix("<teammate-message") {
                if !rest.starts_with('>') && !rest.starts_with(char::is_whitespace) {
                    continue;
                }
                let Some((_, body)) = rest.split_once('>') else {
                    continue;
                };
                turn.role = "agent_handoff".into();
                turn.text = body
                    .trim()
                    .trim_end_matches("</teammate-message>")
                    .trim()
                    .to_owned();
            }
        }
    }
    Ok(turns)
}

// FTS indexes text, not roles. Only expand verified local questions. Avoid
// decoding large logs on every lookup. session_read remains available.
pub(crate) fn append_reply(
    entry: &mut SessionSummary,
    index: usize,
    adapter: &str,
    path: &std::path::Path,
) -> bool {
    let Some((_, text)) = entry.rolling_digest.split_once("] ") else {
        return false;
    };
    let Some(turns) = small_source(entry, adapter, path) else {
        return false;
    };
    if let Some(answer) = adjacent_reply(&turns, index, text) {
        let visible = crate::quality::answer_text(text);
        entry.rolling_digest = format!("[turn {index}] {visible}{answer}");
    }
    // A readable source is authoritative, including when the next turn is a user.
    true
}

fn small_source(
    entry: &SessionSummary,
    adapter: &str,
    path: &std::path::Path,
) -> Option<Vec<TranscriptTurn>> {
    const MAX_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
    if path
        .extension()
        .is_some_and(|ext| ext == "zst" || ext == "zstd")
    {
        return (adapter == "codex")
            .then(|| adapters::small_codex_archive(path, &entry.session_id, MAX_SOURCE_BYTES))
            .flatten();
    }
    if !path
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_SOURCE_BYTES)
    {
        return None;
    }
    load_visible(adapter, path, &entry.session_id).ok()
}

// Only a local, verifiable turn can expand. The extra context never goes
// back to the decision service and never jumps to another session.
pub(crate) fn expand_context(entry: &mut SessionSummary, adapter: &str, path: &std::path::Path) {
    if !entry.rolling_digest.starts_with("[turn ") {
        return;
    }
    if let Some(turns) = small_source(entry, adapter, path) {
        if let Some(expanded) = verified_context(&entry.rolling_digest, &turns) {
            entry.rolling_digest = expanded;
        }
    }
}

fn verified_context(digest: &str, turns: &[TranscriptTurn]) -> Option<String> {
    let (num, text) = digest.strip_prefix("[turn ")?.split_once("] ")?;
    let index = num.parse::<usize>().ok()?;
    let dialogue = turns.iter().filter(|t| is_dialogue(t)).collect::<Vec<_>>();
    let i = dialogue.iter().position(|t| t.turn_index == index)?;
    let anchor = dialogue[i];
    let excerpt = text.split("\n[turn ").next()?.trim();
    if excerpt.is_empty() || !crate::quality::redact(&anchor.text).contains(excerpt) {
        return None;
    }
    // Stay within the exchange. Do not attach the next user's unrelated task.
    let mut lines = Vec::new();
    let start = if anchor.role == "assistant" {
        i.saturating_sub(1)
    } else {
        i
    };
    for turn in &dialogue[start..(i + 3).min(dialogue.len())] {
        if turn.turn_index == index {
            lines.push(digest.to_owned());
            continue;
        }
        if turn.turn_index > index && turn.role != "assistant" {
            break;
        }
        if turn.role == "agent_handoff" || digest.contains(&format!("[turn {}]", turn.turn_index)) {
            continue;
        }
        if let Some(summary) = crate::quality::session_digest(&turn.text) {
            let snippet = crate::quality::redact(&summary)
                .chars()
                .take(160)
                .collect::<String>();
            lines.push(format!(
                "[turn {}] {}: {snippet}",
                turn.turn_index, turn.role
            ));
        }
    }
    Some(lines.join("\n"))
}

fn adjacent_reply(turns: &[TranscriptTurn], index: usize, excerpt: &str) -> Option<String> {
    let mut dialogue = turns.iter().filter(|turn| is_dialogue(turn));
    let anchor = dialogue.find(|turn| turn.turn_index == index)?;
    // Some clients split a short progress message from the final response.
    // A continuation is valid only within the same uninterrupted assistant block.
    let progress = anchor.role == "assistant"
        && anchor.text.chars().count() <= 160
        && ["我先", "先看", "我会", "正在", "I'll ", "Let me "]
            .iter()
            .any(|cue| anchor.text.contains(cue));
    if !(anchor.role == "user" || progress)
        || excerpt.is_empty()
        || !crate::quality::redact(&anchor.text).contains(excerpt)
    {
        return None;
    }
    // A progress acknowledgement may precede the actual answer. Preserve
    // the first and last reply with their own turn numbers and a shared budget.
    let mut responses = dialogue
        .take_while(|turn| turn.role == "assistant")
        .take(8)
        .filter_map(|turn| {
            crate::quality::session_digest(&turn.text).map(|text| (turn.turn_index, text))
        });
    let first = responses.next()?;
    let last = responses.last();
    let mut answer = String::new();
    for (num, text) in std::iter::once(first).chain(last) {
        let remaining = 480usize.saturating_sub(answer.chars().count());
        if remaining == 0 {
            break;
        }
        answer.push_str(&format!("\n[turn {num}] assistant: "));
        answer.extend(text.chars().take(remaining.min(320)));
    }
    Some(answer)
}

pub(crate) fn saved_excerpt(history: &str) -> Option<&str> {
    let (_, text) = history.split_once(crate::engine::memory_scope::EXTRACTED_EVIDENCE_MARKER)?;
    let text = text.trim();
    (!text.is_empty()).then_some(text)
}

// Positions belong to one source segment. Repeated text in a single turn is
// still one turn, but a second matching turn makes attribution ambiguous.
pub(crate) fn excerpt_position(
    turns: &[TranscriptTurn],
    text: &str,
) -> Result<(usize, usize), &'static str> {
    let mut matches = turns
        .iter()
        .enumerate()
        .filter(|(_, turn)| is_dialogue(turn))
        .filter_map(|(index, turn)| turn.text.find(text).map(|offset| (index, offset)));
    let first = matches.next().ok_or("not_found")?;
    if matches.next().is_some() {
        return Err("ambiguous");
    }
    Ok(first)
}

pub(crate) fn is_dialogue(turn: &TranscriptTurn) -> bool {
    matches!(turn.role.as_str(), "user" | "assistant" | "agent_handoff")
        && !turn.text.trim().is_empty()
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub(crate) struct SessionReadQuery {
    pub q: Option<String>,
    pub match_role: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    pub context: Option<usize>,
    pub order: Option<String>,
    pub tail: Option<usize>,
    pub workspace_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SessionReadPage {
    pub session_id: String,
    #[serde(default)]
    pub partial: bool,
    pub total_turns: usize,
    pub matched_turns: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_role: Option<String>,
    pub next_cursor: Option<String>,
    pub turns: Vec<TurnSlice>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_notes: Vec<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct TurnSlice {
    turn_index: usize,
    role: String,
    timestamp: Option<i64>,
    start_char: usize,
    end_char: usize,
    truncated_after: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source_signature: Option<String>,
    text: String,
}

fn visible_message(turn: &TranscriptTurn) -> std::borrow::Cow<'_, str> {
    let visible: std::borrow::Cow<str> = if turn.role == "user" {
        crate::quality::answer_text(&turn.text)
    } else {
        std::borrow::Cow::Borrowed(&turn.text)
    };
    match crate::quality::redact(&visible) {
        std::borrow::Cow::Owned(clean) => std::borrow::Cow::Owned(clean),
        _ => visible,
    }
}

fn slice_turn(turn: &TranscriptTurn, start: usize, limit: usize) -> TurnSlice {
    let visible = visible_message(turn);
    let mut chars = visible.chars().skip(start);
    let text: String = chars.by_ref().take(limit).collect();
    TurnSlice {
        turn_index: turn.turn_index,
        role: turn.role.clone(),
        timestamp: turn.timestamp,
        start_char: start,
        end_char: start + text.chars().count(),
        truncated_after: chars.next().is_some(),
        source_signature: Some(crate::config::sha256_hex(&turn.text)),
        text,
    }
}

pub(super) fn readable_dialogue(turn: &TranscriptTurn) -> bool {
    is_dialogue(turn)
        && (turn.role != "user" || !crate::quality::answer_text(&turn.text).is_empty())
}

fn read_window(
    id: String,
    turns: Vec<TranscriptTurn>,
    query: SessionReadQuery,
) -> ReadResult<SessionReadPage> {
    let descending = match query.order.as_deref().unwrap_or("asc") {
        "asc" => false,
        "desc" => true,
        _ => return Err((StatusCode::BAD_REQUEST, "order must be asc or desc")),
    };
    if query.tail.is_some_and(|n| {
        !(1..=MAX_PAGE_TURNS).contains(&n)
            || query.q.as_deref().is_some_and(|q| !q.trim().is_empty())
    }) {
        return Err((StatusCode::BAD_REQUEST, "Use tail=1..24 without query"));
    }
    if let Some(role) = query.match_role.as_deref() {
        if !matches!(role, "user" | "assistant")
            || query.q.as_deref().is_none_or(|q| q.trim().is_empty())
        {
            return Err((
                StatusCode::BAD_REQUEST,
                "match_role requires user or assistant and a search term",
            ));
        }
    }
    let mut turns: Vec<_> = turns.into_iter().filter(readable_dialogue).collect();
    let mut page = SessionReadPage {
        session_id: id,
        partial: false,
        total_turns: turns.len(),
        matched_turns: Vec::new(),
        match_role: query.match_role,
        next_cursor: None,
        turns: Vec::new(),
        related_notes: Vec::new(),
    };
    // Work in traversal order, retaining the original turn numbers and
    // forward character offsets even within a very long descending page.
    if descending {
        turns.reverse();
    }
    let turns = match query.tail {
        Some(n) if descending => &turns[..n.min(turns.len())],
        Some(n) => &turns[turns.len().saturating_sub(n)..],
        None => &turns[..],
    };
    let (start_turn, start_char) = match query.cursor {
        None => (if descending { usize::MAX } else { 1 }, 0),
        Some(cursor) => cursor
            .split_once(':')
            .and_then(|(turn, offset)| {
                Some((turn.parse::<usize>().ok()?, offset.parse::<usize>().ok()?))
            })
            .filter(|(turn, _)| *turn > 0)
            .ok_or((StatusCode::BAD_REQUEST, "Invalid transcript cursor"))?,
    };
    let start = turns.partition_point(|turn| {
        if descending {
            turn.turn_index > start_turn
        } else {
            turn.turn_index < start_turn
        }
    });
    let terms = query.q.unwrap_or_default().to_lowercase();
    let terms: Vec<_> = terms.split_whitespace().collect();
    if terms.is_empty() {
        let mut remaining = PAGE_CHARS;
        let limit = query
            .limit
            .or(query.tail)
            .unwrap_or(10)
            .clamp(1, MAX_PAGE_TURNS);
        for turn in turns.iter().skip(start) {
            let offset = if turn.turn_index == start_turn {
                start_char
            } else {
                0
            };
            if remaining == 0 || page.turns.len() >= limit {
                page.next_cursor = Some(format!("{}:{offset}", turn.turn_index));
                break;
            }
            let part = slice_turn(turn, offset, remaining);
            remaining -= part.end_char - part.start_char;
            if part.truncated_after {
                page.next_cursor = Some(format!("{}:{}", turn.turn_index, part.end_char));
            }
            if part.end_char > part.start_char {
                page.turns.push(part);
            }
            if page.next_cursor.is_some() {
                break;
            }
        }
        return Ok(page);
    }
    if start_char != 0 {
        return Err((StatusCode::BAD_REQUEST, "Use a cursor from the same search"));
    }
    let limit = query.limit.unwrap_or(3).clamp(1, MAX_MATCHES);
    let context = query.context.unwrap_or(1).min(2);
    let mut excerpts = std::collections::BTreeMap::new();
    for (index, turn) in turns.iter().enumerate().skip(start) {
        // Only matching turns consume the page limit. Keep both speakers in
        // the surrounding dialogue so a response cannot become a user quote.
        if page
            .match_role
            .as_deref()
            .is_some_and(|role| role != turn.role)
        {
            continue;
        }
        let visible = visible_message(turn);
        let lower = visible.to_lowercase();
        let Some(offset) = terms.iter().try_fold(usize::MAX, |earliest, term| {
            lower.find(term).map(|offset| earliest.min(offset))
        }) else {
            continue;
        };
        if page.matched_turns.len() == limit {
            page.next_cursor = Some(format!("{}:0", turn.turn_index));
            break;
        }
        page.matched_turns.push(turn.turn_index);
        for nearby in index.saturating_sub(context)..=(index + context).min(turns.len() - 1) {
            excerpts.entry(nearby).or_insert(0);
        }
        let at = crate::quality::source_char_offset(&visible, offset);
        excerpts.insert(index, at.saturating_sub(100));
    }
    page.turns = excerpts
        .into_iter()
        .map(|(index, offset)| slice_turn(&turns[index], offset, EXCERPT_CHARS))
        .collect();
    Ok(page)
}

pub(crate) async fn read(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<SessionReadQuery>,
) -> ReadResult<Json<SessionReadPage>> {
    if id.is_empty()
        || id.len() > 2048
        || query.q.as_ref().is_some_and(|q| q.len() > 512)
        || query
            .cursor
            .as_ref()
            .is_some_and(|cursor| cursor.len() > 48)
        || query
            .workspace_path
            .as_ref()
            .is_some_and(|path| path.len() > 2048)
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid session read parameters"));
    }
    if let Some(path) = query.workspace_path.as_deref() {
        let scope = state.store.projects.scope(Some(path));
        if state
            .store
            .context_member(&scope, &id)
            .map_err(|_| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Could not load session owner",
                )
            })?
            .is_none()
        {
            return Err((StatusCode::NOT_FOUND, "Session is not in this project"));
        }
    }
    let (adapter, source) = local_source(&state, &id).ok_or((
        StatusCode::NOT_FOUND,
        "No local transcript for this session. Use session_peek for the indexed summary.",
    ))?;
    tokio::task::spawn_blocking(move || {
        let mut page = read_window(id.clone(), load_visible(&adapter, &source, &id)?, query)?;
        page.partial = adapter == "claude-history";
        if page.partial {
            for turn in &mut page.turns {
                turn.source_signature = None;
            }
        }
        let bindings: Vec<_> = page
            .turns
            .iter()
            .map(|t| (t.turn_index, t.role.as_str(), t.source_signature.as_deref()))
            .collect();
        page.related_notes = state.store.page_notes(&id, &bindings).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load related notes",
            )
        })?;
        Ok(Json(page))
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Could not read session"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_window_observes_roles_and_source_identity() {
        let mut turns = dialogue(&[
            "原问题",
            "去查一下",
            "tool body",
            "已确认",
            "另一个问题",
            "其他内容",
        ]);
        for i in [1, 3, 5] {
            turns[i].role = "assistant".into();
        }
        turns[2].role = "tool".into();
        let answer = adjacent_reply(&turns, 1, "原问题").unwrap();
        assert!(answer.contains("[turn 2]") && answer.contains("[turn 4] assistant: 已确认"));
        for other in ["tool body", "另一个问题", "其他内容"] {
            assert!(!answer.contains(other));
        }
        assert!(adjacent_reply(&turns, 2, "去查一下").is_none());
        assert!(adjacent_reply(&turns, 1, "stale").is_none());
        turns[1].role = "agent_handoff".into();
        assert!(adjacent_reply(&turns, 1, "原问题").is_none());
    }

    #[test]
    fn progress_can_continue_but_not_cross_a_new_question() {
        let mut turns = dialogue(&["我先核对一下", "这是结论", "下一个问题", "另一个答案"]);
        for i in [0, 1, 3] {
            turns[i].role = "assistant".into();
        }
        let result = adjacent_reply(&turns, 1, "我先核对一下").unwrap();
        assert!(result.contains("这是结论"));
        assert!(!result.contains("另一个答案"));
        assert!(adjacent_reply(&turns, 1, "错误锚点").is_none());
    }

    #[test]
    fn wrappers_do_not_shift_signatures_or_leak_into_visible_offsets() {
        let mut turn = dialogue(&["<user_query>第七步</user_query>"]).remove(0);
        turn.role = "user".into();
        let page = slice_turn(&turn, 1, 2);
        assert_eq!(page.text, "七步");
        assert_eq!(page.end_char, 3);
        assert_eq!(
            page.source_signature,
            Some(crate::config::sha256_hex(&turn.text))
        );
        turn.role = "assistant".into();
        assert_eq!(visible_message(&turn), turn.text);
    }

    #[test]
    fn decision_context_stays_in_the_verified_exchange() {
        let mut turns = dialogue(&[
            "能查到记录吗",
            "正在核对",
            "只保留前一年的记录",
            "无关任务",
            "别的回答",
        ]);
        for i in [1, 2, 4] {
            turns[i].role = "assistant".into();
        }
        let around = verified_context("[turn 2] 正在核对", &turns).unwrap();
        assert!(around.contains("能查到记录吗") && around.contains("只保留前一年的记录"));
        assert!(!around.contains("无关任务"));
        let digest = "[turn 1] 能查到记录吗\n[turn 2] assistant: 正在核对";
        let expanded = verified_context(digest, &turns).unwrap();
        assert_eq!(expanded.matches("[turn 2]").count(), 1);
        assert!(verified_context("[turn 1] 其他内容", &turns).is_none());
        assert!(verified_context("unindexed", &turns).is_none());
    }

    fn dialogue(text: &[&str]) -> Vec<TranscriptTurn> {
        text.iter()
            .enumerate()
            .map(|(i, text)| TranscriptTurn {
                turn_index: i + 1,
                role: "user".into(),
                text: (*text).into(),
                timestamp: None,
            })
            .collect()
    }

    #[test]
    fn search_positions_follow_visible_characters_even_when_case_expands() {
        let prefix = "İ界".repeat(240);
        let body = format!("<user_query>{prefix} PASSWORD=example 检查范围</user_query>");
        let source = dialogue(&[&body]);
        let page = read_window(
            "one".into(),
            source.clone(),
            SessionReadQuery {
                q: Some("检查范围".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let hit = &page.turns[0];
        assert!(hit.text.ends_with("检查范围"));
        assert!(!hit.text.contains("example"));
        assert_eq!(hit.text.chars().count(), 104);
        let by_cursor = read_window(
            "one".into(),
            source,
            SessionReadQuery {
                cursor: Some(format!("1:{}", hit.start_char)),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(by_cursor.turns[0].text, hit.text);
        assert_eq!(by_cursor.turns[0].source_signature, hit.source_signature);
    }

    #[test]
    fn saved_passage_requires_one_matching_dialogue_turn() {
        let marker = crate::engine::memory_scope::EXTRACTED_EVIDENCE_MARKER;
        assert_eq!(saved_excerpt("only a summary"), None);
        assert_eq!(saved_excerpt(&format!("note{marker}  ")), None);
        let note = format!("note{marker}  改用蓝色  ");
        let text = saved_excerpt(&note).unwrap();
        let mut turns = dialogue(&["改用蓝色", "请改用蓝色，改用蓝色"]);
        assert_eq!(excerpt_position(&turns, text), Err("ambiguous"));
        turns[0].role = "tool".into();
        assert_eq!(excerpt_position(&turns, text), Ok((1, "请".len())));
        assert_eq!(excerpt_position(&turns, "改用红色"), Err("not_found"));
    }

    #[test]
    fn paging_resumes_inside_a_long_unicode_turn() {
        let long = "录屏🔎".repeat(4_000);
        let mut cursor = None;
        let mut reassembled = String::new();
        for _ in 0..3 {
            let page = read_window(
                "s".into(),
                dialogue(&[&long, "next"]),
                SessionReadQuery {
                    cursor,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(
                page.turns
                    .iter()
                    .map(|entry| entry.text.chars().count())
                    .sum::<usize>()
                    <= PAGE_CHARS
            );
            page.turns
                .iter()
                .for_each(|turn| reassembled.push_str(&turn.text));
            if page.next_cursor.is_none() {
                break;
            }
            cursor = page.next_cursor;
        }
        assert_eq!(reassembled, format!("{long}next"));
    }

    #[test]
    fn speaker_match_pages_over_real_positions_and_keeps_adjacent_replies() {
        let turns = || {
            let mut turns = dialogue(&["初次选纸", "选纸回复", "重新选纸", "选纸结果"]);
            turns[1].role = "assistant".into();
            turns[3].role = "assistant".into();
            turns
        };
        let search = |role: &str, cursor| {
            read_window(
                "s".into(),
                turns(),
                SessionReadQuery {
                    q: Some("选纸".into()),
                    match_role: Some(role.into()),
                    limit: Some(1),
                    order: Some("desc".into()),
                    cursor,
                    ..Default::default()
                },
            )
        };
        let first = search("user", None).unwrap();
        assert_eq!(first.match_role.as_deref(), Some("user"));
        assert_eq!(first.matched_turns, [3]);
        assert_eq!(
            first.turns.iter().map(|t| t.turn_index).collect::<Vec<_>>(),
            [4, 3, 2]
        );
        assert_eq!(first.turns[0].role, "assistant");
        assert_eq!(first.turns[1].role, "user");
        let last = search("user", first.next_cursor).unwrap();
        assert_eq!(last.matched_turns, [1]);
        assert!(last.next_cursor.is_none());
        assert_eq!(search("assistant", None).unwrap().matched_turns, [4]);
        assert_eq!(
            search("system", None).unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        assert!(read_window(
            "s".into(),
            turns(),
            SessionReadQuery {
                match_role: Some("user".into()),
                ..Default::default()
            }
        )
        .is_err());
    }

    #[test]
    fn search_returns_the_match_and_neighbors_without_returning_other_turns() {
        let messages = [
            "earlier",
            "录屏同步",
            "结论",
            "other topic",
            "next",
            "录屏延迟",
            "结束",
        ];
        let first = read_window(
            "s".into(),
            dialogue(&messages),
            SessionReadQuery {
                q: Some("录屏".into()),
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(first.matched_turns, [2]);
        assert_eq!(
            first
                .turns
                .iter()
                .map(|turn| turn.turn_index)
                .collect::<Vec<_>>(),
            [1, 2, 3]
        );
        let second = read_window(
            "s".into(),
            dialogue(&messages),
            SessionReadQuery {
                q: Some("录屏".into()),
                cursor: first.next_cursor,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(second.matched_turns, [6]);
        assert!(second.next_cursor.is_none());
    }
}
