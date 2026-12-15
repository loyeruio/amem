use super::{editorial, load_insights_store, save_insights_store, unavailable, Jobs};
use crate::config::now_ts;
use crate::daemon::{server::AppState, transcript};
use crate::protocol::types::AgentCommentSubmission;
use axum::{extract::State, http::StatusCode, Extension, Json};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct AgentComment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbti_code: Option<String>,
    pub comment: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub turn_index: Option<usize>,
    pub submitted_at: i64,
}

pub(super) async fn submit(
    State(state): State<AppState>,
    Extension(jobs): Extension<Jobs>,
    Json(request): Json<AgentCommentSubmission>,
) -> Result<Json<Value>, (StatusCode, &'static str)> {
    if !request.confirm {
        return Err((
            StatusCode::PRECONDITION_REQUIRED,
            "Confirm with the user before saving a comment",
        ));
    }
    let mbti_code = request
        .mbti_code
        .map(|code| code.trim().to_ascii_uppercase());
    if mbti_code.as_ref().is_some_and(|code| {
        !matches!(
            code.as_bytes(),
            [b'E' | b'I', b'N' | b'S', b'T' | b'F', b'P' | b'J']
        )
    }) {
        return Err((StatusCode::BAD_REQUEST, "Invalid collaboration archetype"));
    }
    let session_id = request.session_id.as_deref().map(str::trim);
    let owner = match session_id {
        Some("") => {
            return Err((
                StatusCode::BAD_REQUEST,
                "Omit session_id when no linked session is available",
            ))
        }
        Some(id) => Some(
            state
                .store
                .get_session_detail(id)
                .map_err(|_| unavailable())?
                .ok_or((StatusCode::NOT_FOUND, "The supplied session is not indexed"))?
                .session
                .agent_product,
        ),
        None => None,
    };
    let agent = comment_author(request.client_harness.as_deref(), owner.as_deref())?;
    if let Some(index) = request.turn_index {
        let session_id = session_id.ok_or((
            StatusCode::BAD_REQUEST,
            "A turn reference requires a session_id",
        ))?;
        let (adapter, path) = transcript::local_source(&state, session_id).ok_or((
            StatusCode::BAD_REQUEST,
            "The original source cannot verify that turn. Omit the turn to cite the session.",
        ))?;
        let turns = transcript::load_visible(&adapter, &path, session_id)?;
        if !turns
            .iter()
            .any(|turn| turn.turn_index == index && transcript::is_dialogue(turn))
        {
            return Err((
                StatusCode::BAD_REQUEST,
                "The source session does not contain that dialogue turn",
            ));
        }
    }

    let corpus = state
        .store
        .collect_profile_corpus()
        .map_err(|_| unavailable())?;
    let privacy = editorial::SharePrivacy::new(&corpus);
    let comment = validate_comment(&privacy, &request.comment)?;
    // Use the same write lock as profile synthesis and manual edits.
    let _job = jobs.0.lock().map_err(|_| unavailable())?;
    let mut store = load_insights_store();
    let already_saved = store.agent_comments.get(&agent).filter(|saved| {
        saved.comment == comment
            && saved.mbti_code == mbti_code
            && saved.session_id.as_deref() == session_id
            && saved.turn_index == request.turn_index
    });
    let changed = already_saved.is_none();
    let note = already_saved.cloned().unwrap_or_else(|| AgentComment {
        comment,
        mbti_code,
        session_id: session_id.map(str::to_owned),
        turn_index: request.turn_index,
        submitted_at: now_ts(),
    });
    if changed {
        store.agent_comments.insert(agent.clone(), note.clone());
        save_insights_store(&store).map_err(|_| unavailable())?;
        state.telemetry.publish(
            "personal_insights_updated",
            json!({ "agent_comment": agent }),
        );
    }
    Ok(Json(
        json!({ "saved": true, "changed": changed, "agent": agent, "submission": note }),
    ))
}

fn comment_author(
    caller: Option<&str>,
    owner: Option<&str>,
) -> Result<String, (StatusCode, &'static str)> {
    if let (Some(name), Some(source)) = (caller, owner) {
        if !name.eq_ignore_ascii_case(source) {
            return Err((
                StatusCode::FORBIDDEN,
                "The cited session belongs to a different Agent",
            ));
        }
    }
    let name = owner.or(caller).unwrap_or_default().trim();
    if name.is_empty()
        || name.chars().count() > 80
        || !name.chars().any(char::is_alphanumeric)
        || !name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.'))
        || ["mcp", "unknown", "constructor", "prototype", "__proto__"]
            .contains(&name.to_ascii_lowercase().as_str())
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Supply your Agent product name to sign the impression",
        ));
    }
    Ok(name.to_owned())
}

fn validate_comment(
    privacy: &editorial::SharePrivacy,
    raw: &str,
) -> Result<String, (StatusCode, &'static str)> {
    let comment = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let zh = comment.contains(['我', '你']);
    let len = comment.chars().count();
    let allowed = if zh { 16..=28 } else { 22..=86 };
    if !allowed.contains(&len) || !editorial::uses_assistant_voice(&comment, zh) {
        return Err((StatusCode::BAD_REQUEST, "Write one short complete line using I and you (16–28 characters in Chinese, 22–86 in English)"));
    }
    if raw.lines().filter(|line| !line.trim().is_empty()).count() > 1 || !privacy.safe(&comment) {
        return Err((
            StatusCode::BAD_REQUEST,
            "Use plain text and remove private identifiers, paths, or project names",
        ));
    }
    Ok(comment)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite::profile_corpus::ProfileCorpus;

    #[test]
    fn comments_can_be_signed_without_sources_and_old_source_links_survive() {
        assert_eq!(comment_author(Some("封闭助手"), None).unwrap(), "封闭助手");
        assert!(comment_author(None, None).is_err());
        assert_eq!(
            comment_author(Some("codex"), Some("claude-code"))
                .unwrap_err()
                .0,
            StatusCode::FORBIDDEN
        );
        let old: AgentComment =
            serde_json::from_value(json!({"comment":"test","session_id":"known","submitted_at":0}))
                .unwrap();
        assert_eq!(old.session_id.as_deref(), Some("known"));
        let new: AgentComment =
            serde_json::from_value(json!({"comment":"test","submitted_at":0})).unwrap();
        assert!(serde_json::to_value(new)
            .unwrap()
            .get("session_id")
            .is_none());
    }

    #[test]
    fn agent_comment_needs_first_person_and_safe_complete_copy() {
        let policy = editorial::SharePrivacy::new(&ProfileCorpus::default());
        assert_eq!(
            validate_comment(&policy, "你让我把话说清楚，我后来每次都先说结果。").unwrap(),
            "你让我把话说清楚，我后来每次都先说结果。"
        );
        assert!(validate_comment(&policy, "这位用户总是喜欢认真仔细地把事情做对。").is_err());
        assert!(validate_comment(&policy, "我看到你把说明藏在src/main.rs，外人找不到。").is_err());
        assert!(validate_comment(&policy, "我很了解你。").is_err());
    }
}
