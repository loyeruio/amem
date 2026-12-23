use super::{Api, Model, Runtime, Settings, SOURCE_CATALOG_VERSION};
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::embedding::reranker::RerankerClient;
use anyhow::Error;
use axum::{extract::State, http::StatusCode, Json};
use serde::Deserialize;
use serde_json::{json, Value};

const TEST_TIMEOUT_MS: u64 = 12_000;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ModelKind {
    Llm,
    Embedding,
    Reranker,
    Decision,
}

#[derive(Deserialize)]
pub(super) struct ModelTest {
    kind: ModelKind,
    model: Model,
    #[serde(default)]
    detect_dimensions: bool,
}

pub(super) async fn run(
    State(runtime): State<Runtime>,
    Json(request): Json<ModelTest>,
) -> Api<Json<Value>> {
    let mut config = runtime.cfg;
    let mut draft = request.model;
    draft.enabled = true;
    draft.model = draft.model.trim().to_owned();
    draft.base_url = draft.base_url.trim().trim_end_matches('/').to_owned();
    draft.api_key = draft.api_key.filter(|key| !key.trim().is_empty());
    draft.timeout_ms = Some(
        draft
            .timeout_ms
            .unwrap_or(TEST_TIMEOUT_MS)
            .min(TEST_TIMEOUT_MS),
    );

    let mut temporary = Settings {
        source_catalog_version: SOURCE_CATALOG_VERSION,
        ..Settings::default()
    };
    macro_rules! use_draft {
        ($field:ident) => {{
            if config.$field.base_url.trim().trim_end_matches('/') != draft.base_url {
                config.$field.api_key = None;
                config.$field.api_key_env.clear();
            }
            temporary.models.$field = Some(draft);
        }};
    }
    match request.kind {
        ModelKind::Llm => use_draft!(llm),
        ModelKind::Embedding => use_draft!(embedding),
        ModelKind::Reranker => use_draft!(reranker),
        ModelKind::Decision => use_draft!(decision),
    }
    temporary.apply(&mut config);
    config.validate().map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "Check the API base URL, model name, and vector dimensions.",
        )
    })?;

    let result = match request.kind {
        ModelKind::Llm => {
            config.llm.max_tokens = config.llm.max_tokens.min(256);
            LlmClient::new(config.llm)
                .complete("This is a connection test. Reply with OK.", "OK")
                .await
                .map(|_| None)
        }
        ModelKind::Embedding
            if request.detect_dimensions && !config.embedding.request_dimensions =>
        {
            EmbeddingClient::new(config.embedding)
                .probe_dimensions()
                .await
                .map(Some)
        }
        ModelKind::Embedding => EmbeddingClient::new(config.embedding)
            .embed_one("Amem model connection test")
            .await
            .map(|vector| Some(vector.len())),
        ModelKind::Decision => crate::embedding::decision::DecisionClient::new(config.decision)
            .probe()
            .await
            .map(|_| None),
        ModelKind::Reranker => RerankerClient::new(config.reranker)
            .rerank(
                "search indexing",
                &[
                    "Search indexes map terms to documents.".into(),
                    "An apple is a fruit.".into(),
                ],
            )
            .await
            .map(|_| None),
    };
    Ok(Json(match result {
        Ok(dimensions) => json!({"ok": true, "dimensions": dimensions}),
        Err(cause) => report_failure(&cause),
    }))
}

fn report_failure(cause: &Error) -> Value {
    let message = cause.to_string();
    let code = message
        .split_once(':')
        .map_or(message.as_str(), |(code, _)| code);
    if code == "EMBEDDING_INVALID_DIMENSION" {
        let actual = message
            .rsplit_once(", received ")
            .and_then(|(_, value)| value.parse::<usize>().ok());
        return json!({"ok": false, "reason": "dimensions", "dimensions": actual});
    }
    let reason = if code.ends_with("_NOT_CONFIGURED") {
        "key_required"
    } else if code.ends_with("_TIMEOUT") {
        "timeout"
    } else if code.ends_with("_TRANSPORT") {
        "unreachable"
    } else if code.ends_with("_INVALID_RESPONSE") {
        "invalid_response"
    } else if code.ends_with("_HTTP_STATUS") {
        match message
            .rsplit_once(" status=")
            .and_then(|(_, value)| value.parse::<u16>().ok())
        {
            Some(401 | 403) => "authentication",
            Some(404) => "not_found",
            Some(429) => "rate_limited",
            _ => "rejected",
        }
    } else {
        "failed"
    };
    json!({"ok": false, "reason": reason})
}

#[cfg(test)]
mod tests {
    use super::report_failure;
    use anyhow::anyhow;

    #[test]
    fn model_diagnostics_report_safe_details_only() {
        let dimensions = report_failure(&anyhow!(
            "EMBEDDING_INVALID_DIMENSION: expected 1024, received 512"
        ));
        assert_eq!(dimensions["reason"], "dimensions");
        assert_eq!(dimensions["dimensions"], 512);
        let auth = report_failure(&anyhow!("LLM_HTTP_STATUS: model=fixture status=401"));
        assert_eq!(auth["reason"], "authentication");
        assert!(!auth.to_string().contains("fixture"));
    }
}
