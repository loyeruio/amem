//! Client-side Hub pairing, sync and optional account model defaults.

pub mod edge;

use crate::config::AppConfig;
use serde::Deserialize;

#[derive(Deserialize)]
struct UserModelEntry {
    enabled: bool,
    base_url: String,
    model: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Deserialize)]
struct UserModelSettings {
    #[serde(default)]
    llm: Option<UserModelEntry>,
    #[serde(default)]
    embedding: Option<UserModelEntry>,
    #[serde(default)]
    reranker: Option<UserModelEntry>,
}

fn apply_model_settings(settings: UserModelSettings, cfg: &mut AppConfig) {
    if let Some(llm) = settings.llm {
        cfg.llm.enabled = llm.enabled;
        if !llm.base_url.trim().is_empty() {
            cfg.llm.base_url = llm.base_url;
        }
        if !llm.model.trim().is_empty() {
            cfg.llm.model = llm.model;
        }
        if let Some(k) = llm.api_key.filter(|k| !k.trim().is_empty()) {
            cfg.llm.api_key = Some(crate::config::ApiKey::from(k.as_str()));
        }
        if let Some(t) = llm.timeout_ms.filter(|&t| t > 0) {
            cfg.llm.timeout_ms = t;
        }
    }
    if let Some(emb) = settings.embedding {
        cfg.embedding.enabled = emb.enabled;
        if !emb.base_url.trim().is_empty() {
            cfg.embedding.base_url = emb.base_url;
        }
        if !emb.model.trim().is_empty() {
            cfg.embedding.model = emb.model;
        }
        if let Some(k) = emb.api_key.filter(|k| !k.trim().is_empty()) {
            cfg.embedding.api_key = Some(crate::config::ApiKey::from(k.as_str()));
        }
        if let Some(t) = emb.timeout_ms.filter(|&t| t > 0) {
            cfg.embedding.timeout_ms = t;
        }
    }
    if let Some(rer) = settings.reranker {
        cfg.reranker.enabled = rer.enabled;
        if !rer.base_url.trim().is_empty() {
            cfg.reranker.base_url = rer.base_url;
        }
        if !rer.model.trim().is_empty() {
            cfg.reranker.model = rer.model;
        }
        if let Some(k) = rer.api_key.filter(|k| !k.trim().is_empty()) {
            cfg.reranker.api_key = Some(crate::config::ApiKey::from(k.as_str()));
        }
        if let Some(t) = rer.timeout_ms.filter(|&t| t > 0) {
            cfg.reranker.timeout_ms = t.min(crate::config::RERANKER_MAX_TIMEOUT_MS);
        }
    }
}
