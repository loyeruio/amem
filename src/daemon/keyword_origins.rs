use super::{
    server::AppState,
    transcript::{load_visible, local_source},
};
use crate::collector::adapters::user_keyword_text;
use crate::quality::{contains_keyword, is_topic_keyword};
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const SESSION_LIMIT: usize = 120;
const LOG_LIMIT: u64 = 2 * 1024 * 1024;
const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const STABLE_REFRESH_INTERVAL: Duration = Duration::from_secs(300);

type Counts = HashMap<String, u32>;

#[derive(Clone, Default)]
pub(crate) struct KeywordOrigins(Arc<Mutex<Option<CheckedKeywords>>>);

struct CheckedKeywords {
    at: Instant,
    graph_size: (usize, usize),
    counts: Arc<Counts>,
}

impl KeywordOrigins {
    pub(crate) async fn counts(&self, state: &AppState) -> Arc<Counts> {
        let graph_size = {
            let graph = state.graph.read().expect("graph read lock poisoned");
            (graph.cue_terms.len(), graph.mem_meta.len())
        };
        let mut cached = self.0.lock().await;
        if let Some(old) = cached.as_ref() {
            let renewal = if old.graph_size == graph_size {
                STABLE_REFRESH_INTERVAL
            } else {
                REFRESH_INTERVAL
            };
            if old.at.elapsed() < renewal {
                return old.counts.clone();
            }
        }

        let state = state.clone();
        let counts = match tokio::task::spawn_blocking(move || count_user_mentions(&state)).await {
            Ok(Ok(counts)) => Arc::new(counts),
            _ => cached
                .as_ref()
                .map(|old| old.counts.clone())
                .unwrap_or_default(),
        };
        *cached = Some(CheckedKeywords {
            at: Instant::now(),
            graph_size,
            counts: counts.clone(),
        });
        counts
    }
}

fn count_user_mentions(state: &AppState) -> Result<Counts> {
    let mut sessions = BTreeMap::<String, Vec<(String, String)>>::new();
    for (session, cue, term) in state.store.keyword_source_sessions(SESSION_LIMIT)? {
        if is_topic_keyword(&term) {
            sessions
                .entry(session)
                .or_default()
                .push((cue, term.to_lowercase()));
        }
    }

    let mut counts = HashMap::new();
    for (session, mut keywords) in sessions {
        let Some((adapter, path)) = local_source(state, &session) else {
            continue;
        };
        if !path.metadata().is_ok_and(|meta| meta.len() <= LOG_LIMIT) {
            continue;
        }
        let Ok(turns) = load_visible(&adapter, &path, &session) else {
            continue;
        };
        for turn in turns.into_iter().filter(|turn| turn.role == "user") {
            let Some(text) = user_keyword_text(&turn.text) else {
                continue;
            };
            let mut fence = false;
            let text = text
                .lines()
                .filter(|line| {
                    let line = line.trim();
                    if line.starts_with("```") || line.starts_with("~~~") {
                        fence = !fence;
                        return false;
                    }
                    !fence
                        && line.len() <= 1400
                        && !line.starts_with(['[', '{', '<'])
                        && !line.contains("HTTP/")
                        && !line.contains("://")
                        && !line.contains(" = ")
                })
                .collect::<Vec<_>>()
                .join("\n")
                .to_lowercase();
            keywords.retain(|(cue, keyword)| {
                if contains_keyword(&text, keyword) {
                    *counts.entry(cue.clone()).or_default() += 1;
                    false
                } else {
                    true
                }
            });
            if keywords.is_empty() {
                break;
            }
        }
    }
    Ok(counts)
}
