use super::{editorial, load_insights_store, save_insights_store, unavailable, Jobs};
use crate::config::now_ts;
use crate::daemon::{server::AppState, transcript};
use crate::protocol::types::AgentCommentSubmission;
use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AgentComment {
    pub comment: String,
    pub session_id: String,
    pub turn_index: Option<usize>,
    pub submitted_at: i64,
}

pub(super) async fn submit(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(request): Json<AgentCommentSubmission>,
) -> Result<Json<Value>, (StatusCode, &'static str)> {
    if !request.confirm {
        return Err((StatusCode::PRECONDITION_REQUIRED, "Confirm with the user before saving a comment"));
    }
    let session_id = request.session_id.trim();
    if session_id.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Supply an indexed session ID from this Harness"));
    }
    let source = state.store.get_session_detail(session_id).map_err(|_| unavailable())?
        .ok_or((StatusCode::NOT_FOUND, "The source session is not indexed yet"))?;
    let agent = source.session.agent_product;
    if agent.trim().is_empty() || agent.eq_ignore_ascii_case("mcp") || agent.eq_ignore_ascii_case("unknown") {
        return Err((StatusCode::BAD_REQUEST, "The source session has no recognized Harness"));
    }
    if request.client_harness.as_deref().is_some_and(|caller| !caller.eq_ignore_ascii_case(&agent)) {
        return Err((StatusCode::FORBIDDEN, "Choose an original session from the connected Harness"));
    }
    if let Some(index) = request.turn_index {
        let (adapter, path) = transcript::local_source(&state, session_id)
            .ok_or((StatusCode::BAD_REQUEST, "The original source cannot verify that turn. Omit the turn to cite the session."))?;
        let turns = transcript::load_visible(&adapter, &path, session_id)?;
        if !turns.iter().any(|turn| turn.turn_index == index && transcript::is_dialogue(turn)) {
            return Err((StatusCode::BAD_REQUEST, "The source session does not contain that dialogue turn"));
        }
    }

    let corpus = state.store.collect_profile_corpus().map_err(|_| unavailable())?;
    let privacy = editorial::SharePrivacy::new(&corpus);
    let comment = validate_comment(&privacy, &request.comment)?;
    // Use the same write lock as profile synthesis and manual edits.
    let _job = jobs.0.lock().map_err(|_| unavailable())?;
    let mut store = load_insights_store();
    let already_saved = store.agent_comments.get(&agent).filter(|saved|
        saved.comment == comment && saved.session_id == session_id && saved.turn_index == request.turn_index);
    let changed = already_saved.is_none();
    let note = already_saved.cloned().unwrap_or_else(|| AgentComment {
        comment,
        session_id: source.session.session_id,
        turn_index: request.turn_index,
        submitted_at: now_ts(),
    });
    if changed {
        store.agent_comments.insert(agent.clone(), note.clone());
        save_insights_store(&store).map_err(|_| unavailable())?;
        state.telemetry.publish("personal_insights_updated", json!({ "agent_comment": agent }));
    }
    Ok(Json(json!({ "saved": true, "changed": changed, "agent": agent, "submission": note })))
}

fn validate_comment(privacy: &editorial::SharePrivacy, raw: &str) -> Result<String, (StatusCode, &'static str)> {
    let comment = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let zh = comment.contains(['我', '你']);
    let len = comment.chars().count();
    let allowed = if zh { 16..=28 } else { 22..=86 };
    if !allowed.contains(&len) || !editorial::uses_assistant_voice(&comment, zh) {
        return Err((StatusCode::BAD_REQUEST, "Write one short complete line using I and you (16–28 characters in Chinese, 22–86 in English)"));
    }
    if raw.lines().filter(|line| !line.trim().is_empty()).count() > 1 || !privacy.safe(&comment) {
        return Err((StatusCode::BAD_REQUEST, "Use plain text and remove private identifiers, paths, or project names"));
    }
    Ok(comment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite::profile_corpus::ProfileCorpus;

    #[test]
    fn agent_comment_needs_first_person_and_safe_complete_copy() {
        let policy = editorial::SharePrivacy::new(&ProfileCorpus::default());
        assert_eq!(validate_comment(&policy, "你让我把话说清楚，我后来每次都先说结果。").unwrap(),
            "你让我把话说清楚，我后来每次都先说结果。");
        assert!(validate_comment(&policy, "这位用户总是喜欢认真仔细地把事情做对。").is_err());
        assert!(validate_comment(&policy, "我看到你把说明藏在src/main.rs，外人找不到。").is_err());
        assert!(validate_comment(&policy, "我很了解你。").is_err());
    }
}
