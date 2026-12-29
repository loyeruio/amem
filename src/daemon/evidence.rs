use super::server::AppState;
use super::transcript::{
    excerpt_position, is_dialogue, load_visible, local_source, readable_dialogue, saved_excerpt,
};
use crate::config::sha256_hex;
use crate::storage::sqlite::evidence::Evidence;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

type Reply = Result<Json<Value>, (StatusCode, &'static str)>;
const MISSING: (StatusCode, &str) = (
    StatusCode::NOT_FOUND,
    "Evidence unavailable in this context",
);
const FAILURE: (StatusCode, &str) = (StatusCode::INTERNAL_SERVER_ERROR, "Could not read evidence");

#[derive(Deserialize)]
pub(super) struct Lookup {
    memory_id: String,
    session_id: Option<String>,
    workspace_path: Option<String>,
}

pub(super) async fn agent(State(state): State<AppState>, Json(input): Json<Lookup>) -> Reply {
    lookup(state, input, false).await
}

pub(super) async fn owner(State(state): State<AppState>, Path(memory_id): Path<String>) -> Reply {
    lookup(
        state,
        Lookup {
            memory_id,
            session_id: None,
            workspace_path: None,
        },
        true,
    )
    .await
}

async fn lookup(state: AppState, input: Lookup, owner: bool) -> Reply {
    if input.memory_id.is_empty()
        || input.memory_id.len() > 256
        || input.session_id.as_ref().is_some_and(|s| s.len() > 2048)
        || input
            .workspace_path
            .as_ref()
            .is_some_and(|s| s.len() > 4096)
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid evidence parameters"));
    }
    tokio::task::spawn_blocking(move || {
        let scope = state
            .store
            .projects
            .scope(input.workspace_path.as_deref())
            .with_remotes();
        let mut item = state
            .store
            .evidence(
                &input.memory_id,
                (!owner).then_some((&scope, input.session_id.as_deref())),
            )
            .map_err(|_| FAILURE)?
            .ok_or(MISSING)?;
        if let Some(session) = item.session.as_deref() {
            // A project-scope conclusion does not by itself grant access to
            // a different workspace's original conversation.
            let path = state
                .store
                .session_workspace(session)
                .map_err(|_| FAILURE)?;
            if !owner
                && path
                    .as_deref()
                    .is_some_and(|p| scope.paths.is_empty() || !scope.allows_path(Some(p)))
            {
                item.data["session_id"] = Value::Null;
                item.data["turn_index"] = Value::Null;
                item.data["source_status"] = json!("outside_scope");
            } else if item.data["source_status"] != "offline" {
                item.data["source_status"] = json!(check(&state, &mut item, owner));
            } else if owner && item.note.is_none() && has_local_dialogue(&state, session) {
                // A synced summary can be linked to a readable local log.
                // Offer the conversation only. No inferred quotation or cursor.
                item.data["source_status"] = json!("session_only");
                item.data["recovery"] = json!("local_session");
            }
        }
        if owner {
            if let Some(hit) = state
                .telemetry
                .latest_traces()
                .into_iter()
                .find_map(|trace| {
                    trace
                        .memory_hits
                        .into_iter()
                        .find(|h| h.memory_id == input.memory_id)
                })
            {
                item.data["last_triggers"] =
                    json!(hit.triggered_by.into_iter().take(5).collect::<Vec<_>>());
            }
        }
        Ok(Json(item.data))
    })
    .await
    .map_err(|_| FAILURE)?
}

fn has_local_dialogue(state: &AppState, id: &str) -> bool {
    local_source(state, id).is_some_and(|(adapter, path)| {
        load_visible(&adapter, &path, id).is_ok_and(|turns| turns.iter().any(is_dialogue))
    })
}

fn check(state: &AppState, item: &mut Evidence, owner: bool) -> &'static str {
    let Some(id) = item.session.as_deref() else {
        return "unrecorded";
    };
    let Some((adapter, path)) = local_source(state, id) else {
        let Ok(Some((adapter, path))) = state.store.session_source(id) else {
            return if item.note.is_some() {
                "offline"
            } else {
                "session_only"
            };
        };
        let file = std::path::Path::new(&path);
        let configured = crate::collector::watcher::source_roots(&state.cfg)
            .into_iter()
            .any(|(name, root)| name == adapter && root.exists() && file.starts_with(root));
        return if configured && matches!(file.try_exists(), Ok(false)) {
            "missing"
        } else {
            "offline"
        };
    };
    let Some(note) = &item.note else {
        // Only the local workbench gets inferred navigation. Never mint a
        // verified cursor, saved turn or signature for an extracted passage.
        if owner {
            let Some(memory_id) = item.data["memory_id"].as_str() else {
                return "session_only";
            };
            let Ok(history) = state.store.history_text(memory_id) else {
                return "offline";
            };
            let Some(text) = history
                .as_ref()
                .and_then(|entry| saved_excerpt(&entry.text))
            else {
                item.data["recovery"] = json!("no_excerpt");
                return "session_only";
            };
            let Ok(turns) = load_visible(&adapter, &path, id) else {
                return "offline";
            };
            match excerpt_position(&turns, text) {
                Ok((index, _)) => {
                    let turn = &turns[index];
                    item.data["recovery"] = json!("unique");
                    item.data["recovered_turn"] = json!(turn.turn_index);
                    item.data["role"] = json!(turn.role);
                    let quote = crate::quality::redact(text);
                    item.data["quote"] = json!(quote.chars().take(900).collect::<String>());
                    item.data["quote_truncated"] = json!(quote.chars().nth(900).is_some());
                }
                Err(reason) => item.data["recovery"] = json!(reason),
            }
        }
        return "session_only";
    };
    let Ok(turns) = load_visible(&adapter, &path, id) else {
        return "offline";
    };
    let Some(turn) = turns
        .iter()
        .find(|t| t.turn_index == note.turn_index && is_dialogue(t))
    else {
        return "changed";
    };
    let Some(expected) = note.signature.as_ref() else {
        return if turn.text.starts_with(&note.evidence) {
            "legacy"
        } else {
            "changed"
        };
    };
    if &sha256_hex(&turn.text) != expected || note.role.as_deref() != Some(&turn.role) {
        return "changed";
    }
    item.data["quote"] = json!(crate::quality::redact(&turn.text)
        .chars()
        .take(900)
        .collect::<String>());
    item.data["quote_truncated"] = json!(turn.text.chars().nth(900).is_some());
    // Only issue positions that session_read can actually serve and verify.
    if adapter != "claude-history" && turn.turn_index > 0 && readable_dialogue(turn) {
        let context = turns
            .iter()
            .rev()
            .find(|prior| {
                prior.turn_index > 0
                    && prior.turn_index < turn.turn_index
                    && prior.role == "user"
                    && readable_dialogue(prior)
            })
            .unwrap_or(turn);
        item.data["read_cursor"] = json!(format!("{}:0", turn.turn_index));
        item.data["context_cursor"] = json!(format!("{}:0", context.turn_index));
        item.data["source_signature"] = json!(expected);
    }
    "matched"
}
