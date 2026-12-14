use super::server::AppState;
use crate::collector::adapters::{self, TranscriptTurn};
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
    let canonical = path.canonicalize().or_else(|error| {
        if error.kind() == std::io::ErrorKind::NotFound && matches!(adapter.as_str(), "codex" | "dsh") {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            let base = name.strip_suffix(".zstd").or_else(|| name.strip_suffix(".zst")).unwrap_or(name);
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
    }).ok()?;
    crate::collector::watcher::source_roots(&state.cfg)
        .into_iter()
        .any(|(source, path)| {
            source == adapter
                && path
                    .canonicalize()
                    .is_ok_and(|root| if matches!(adapter.as_str(), "claude-history" | "opencode") {
                        canonical == root
                    } else {
                        canonical.starts_with(root)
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

pub(crate) fn is_dialogue(turn: &TranscriptTurn) -> bool {
    matches!(turn.role.as_str(), "user" | "assistant" | "agent_handoff")
        && !turn.text.trim().is_empty()
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub(crate) struct SessionReadQuery {
    pub q: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    pub context: Option<usize>,
    pub workspace_path: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SessionReadPage {
    pub session_id: String,
    #[serde(default)]
    pub partial: bool,
    pub total_turns: usize,
    pub matched_turns: Vec<usize>,
    pub next_cursor: Option<String>,
    pub turns: Vec<TurnSlice>,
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

fn slice_turn(turn: &TranscriptTurn, start: usize, limit: usize) -> TurnSlice {
    let mut chars = turn.text.chars().skip(start);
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

fn read_window(
    id: String,
    turns: Vec<TranscriptTurn>,
    query: SessionReadQuery,
) -> ReadResult<SessionReadPage> {
    let turns: Vec<_> = turns.into_iter().filter(is_dialogue).collect();
    let mut page = SessionReadPage {
        session_id: id,
        partial: false,
        total_turns: turns.len(),
        matched_turns: Vec::new(),
        next_cursor: None,
        turns: Vec::new(),
    };
    let (start_turn, start_char) = match query.cursor {
        None => (1, 0),
        Some(cursor) => cursor
            .split_once(':')
            .and_then(|(turn, offset)| {
                Some((turn.parse::<usize>().ok()?, offset.parse::<usize>().ok()?))
            })
            .filter(|(turn, _)| *turn > 0)
            .ok_or((StatusCode::BAD_REQUEST, "Invalid transcript cursor"))?,
    };
    let start = turns.partition_point(|turn| turn.turn_index < start_turn);
    let terms = query.q.unwrap_or_default().to_lowercase();
    let terms: Vec<_> = terms.split_whitespace().collect();
    if terms.is_empty() {
        let mut remaining = PAGE_CHARS;
        let limit = query.limit.unwrap_or(10).clamp(1, MAX_PAGE_TURNS);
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
        let lower = turn.text.to_lowercase();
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
        excerpts.insert(index, lower[..offset].chars().count().saturating_sub(100));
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
        if state.store.context_member(&scope, &id).map_err(|_| {
            (StatusCode::INTERNAL_SERVER_ERROR, "Could not load session owner")
        })?.is_none() {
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
        Ok(Json(page))
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "Could not read session"))?
}

#[cfg(test)]
mod tests {
    use super::*;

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
