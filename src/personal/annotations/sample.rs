//! Plan only pending content. The normal library job has no sample limit.
use super::{
    checkpoint_path, extend_prefix, extraction_window, local_source, resume_at, AppState, Estimate,
    LlmClient, SessionSummary, TranscriptTurn,
};
use crate::collector::{
    adapters,
    extractor::{estimate_extraction, extraction_prompt, MAX_CHUNKS},
};
use serde::Serialize;
use sha2::{Digest, Sha256};

pub(super) const LIMIT: usize = 3;
pub(super) const BUDGET: u64 = 40_000;

#[derive(Serialize)]
pub(super) struct Scope {
    pub start: usize,
    pub end: usize,
    pub partial: bool,
    digest: String,
}

impl Scope {
    pub fn matches(&self, processed: usize, prefix: Sha256, turns: &[TranscriptTurn]) -> bool {
        self.start == processed
            && turns
                .get(processed..self.end)
                .is_some_and(|batch| digest(prefix, batch) == self.digest)
    }
}

fn digest(mut prefix: Sha256, turns: &[TranscriptTurn]) -> String {
    extend_prefix(&mut prefix, turns);
    hex::encode(prefix.finalize())
}

struct Candidate {
    session: SessionSummary,
    scope: Scope,
    requests: u64,
    tokens: u64,
    chunks: u64,
}

fn candidate(
    state: &AppState,
    session: SessionSummary,
    prompt: &str,
    revision: Option<&str>,
    budget: u64,
) -> Option<Candidate> {
    let (adapter, path) = local_source(state, &session.session_id)?;
    let mut turns = adapters::read_transcript(&adapter, &path, &session.session_id).ok()?;
    turns.retain(|turn| matches!(turn.role.as_str(), "user" | "assistant"));
    let checkpoint = checkpoint_path(&session.session_id, revision);
    let (start, prefix) = resume_at(&checkpoint, &turns).ok()?;
    let (mut requests, mut tokens, mut chunks) = (0, 0u64, 0);
    let mut end = start;
    for batch in turns[start..].chunks(MAX_CHUNKS) {
        // Match the actual extraction windows. Never prorate a request or
        // advance the checkpoint past content that was not processed.
        let expected_end = end + batch.len();
        let mut part = batch;
        loop {
            let (calls, cost, count) =
                estimate_extraction(prompt, &extraction_window(&session, part));
            if cost <= budget - tokens {
                requests += calls;
                tokens += cost;
                chunks += count;
                end += part.len();
                break;
            }
            if requests > 0 || part.len() == 1 {
                break;
            }
            part = &part[..part.len() / 2];
        }
        if end < expected_end || tokens == budget {
            break;
        }
    }
    if requests == 0 {
        return None;
    }
    Some(Candidate {
        session,
        scope: Scope {
            start,
            end,
            partial: end < turns.len(),
            digest: digest(prefix, &turns[start..end]),
        },
        requests,
        tokens,
        chunks,
    })
}

pub(super) fn plan(
    state: &AppState,
    model: &LlmClient,
    mut sessions: Vec<SessionSummary>,
    budget: u64,
) -> (Vec<(SessionSummary, Scope)>, Estimate) {
    let prompt = extraction_prompt(model);
    let revision = model.prompt_source().read().annotation_revision();
    let mut selected = Vec::new();
    let mut larger = Vec::new();
    let mut fallback = None;
    let mut remaining = budget;
    // Defer large per-session logs, not shared databases. This is only an I/O
    // hint. Eligibility and the displayed cost always come from actual turns.
    sessions.sort_by_cached_key(|session| {
        local_source(state, &session.session_id).is_some_and(|(_, path)| {
            matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("jsonl" | "ndjson")
            ) && path.metadata().is_ok_and(|file| file.len() > 1024 * 1024)
        })
    });
    for session in sessions {
        let Some(item) = candidate(state, session, &prompt, revision.as_deref(), budget) else {
            continue;
        };
        if item.scope.partial {
            fallback.get_or_insert(item);
        } else if item.tokens <= budget / LIMIT as u64 {
            remaining -= item.tokens;
            selected.push(item);
            if selected.len() == LIMIT {
                break;
            }
        } else {
            larger.push(item);
        }
    }
    // Prefer complete sessions. Preserve recency for equally sized choices.
    larger.sort_by_key(|item| item.tokens);
    for item in larger {
        if selected.len() == LIMIT || item.tokens > remaining {
            break;
        }
        remaining -= item.tokens;
        selected.push(item);
    }
    if selected.is_empty() {
        selected.extend(fallback);
    }
    let requests = selected.iter().map(|item| item.requests).sum();
    let tokens = selected.iter().map(|item| item.tokens).sum();
    let estimate = Estimate {
        sessions: selected.len(),
        skipped: 0,
        requests_min: requests,
        requests_max: requests,
        chunks: Some(selected.iter().map(|item| item.chunks).sum()),
        estimated_input_tokens_min: tokens,
        estimated_input_tokens_max: tokens,
        repeated_prefix_tokens: Some(prompt.len() as u64 * requests),
    };
    (
        selected
            .into_iter()
            .map(|item| (item.session, item.scope))
            .collect(),
        estimate,
    )
}
