//! Local run receipts. Resolve displayed text from current records, never from the receipt file.
use super::{annotations::DreamSource, AppState, DreamStatus, LlmUsage};
use crate::daemon::transcript::local_source;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::PathBuf;

const KEEP: usize = 12;

#[derive(Serialize, Deserialize)]
struct Run {
    at: i64,
    outcome: String,
    error: Option<String>,
    model: String,
    sessions: usize,
    memories: usize,
    wikis: usize,
    usage: Option<LlmUsage>,
    sources: Vec<DreamSource>,
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct History {
    pub paused: bool,
    pub total_runs: u64,
    pub total_memories: u64,
    runs: VecDeque<Run>,
    #[serde(skip)]
    path: Option<PathBuf>,
    #[serde(skip)]
    pub unavailable: bool,
}

impl History {
    pub fn open(root: PathBuf) -> Self {
        let path = root.join("dream-history.json");
        let loaded = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Self::default()),
            Err(_) => None,
        };
        match loaded {
            Some(mut history) => {
                history.runs.truncate(KEEP);
                history.path = Some(path);
                history
            }
            // Preserve unreadable history and never silently resume paid work.
            None => Self {
                paused: true,
                unavailable: true,
                ..Self::default()
            },
        }
    }

    pub fn save(&mut self) {
        if let Some(path) = &self.path {
            self.unavailable = super::super::write_local_json(path, self).is_err();
            if self.unavailable {
                tracing::warn!("Could not save local consolidation history");
            }
        }
    }

    pub fn record(&mut self, status: &DreamStatus, model: String, sources: Vec<DreamSource>) {
        self.total_runs = status.total_runs;
        self.total_memories = status.total_memories;
        self.runs.push_front(Run {
            at: status.last_run_at.unwrap_or_default(),
            outcome: status.last_outcome.unwrap_or_default().to_owned(),
            error: status.last_error_code.map(str::to_owned),
            model,
            sessions: status.last_sessions,
            memories: status.last_memories,
            wikis: status.last_wikis,
            usage: status.last_usage,
            sources,
        });
        self.runs.truncate(KEEP);
        self.save();
    }

    pub fn view(&self, state: &AppState) -> Vec<Value> {
        self.runs
            .iter()
            .map(|run| {
                let sessions = run
                    .sources
                    .iter()
                    .take(10)
                    .map(|s| {
                        let detail = local_source(state, &s.session_id).and_then(|_| {
                            state
                                .store
                                .consolidation_preview(&s.session_id, &s.inserted)
                                .ok()
                                .flatten()
                        });
                        json!({"completed":s.completed, "added":s.inserted.len(), "detail":detail})
                    })
                    .collect::<Vec<_>>();
                json!({"at":run.at, "model":run.model, "outcome":run.outcome, "error":run.error,
                "sessions":run.sessions, "memories":run.memories, "wikis":run.wikis,
                "usage":run.usage, "sources":sessions})
            })
            .collect()
    }
}
