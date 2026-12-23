use crate::config::{resolve_credentials, Credential, RerankerConfig, RERANKER_MAX_TIMEOUT_MS};
use crate::quality::redact;
use anyhow::{bail, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::time::Duration;

pub struct RerankerClient {
    cfg: RerankerConfig,
    credential: Credential,
    http: Client,
}

#[derive(Serialize)]
struct RerankRequest<'a> {
    model: &'a str,
    query: &'a str,
    documents: &'a [Cow<'a, str>],
    top_n: usize,
}

#[derive(Deserialize)]
struct RerankResponse {
    results: Vec<RerankResult>,
}

#[derive(Deserialize)]
struct RerankResult {
    index: usize,
    relevance_score: f32,
}

impl RerankResponse {
    fn into_scores(self, expected_count: usize) -> Result<Vec<f32>> {
        if self.results.len() != expected_count {
            bail!(
                "RERANK_INVALID_RESPONSE: expected {expected_count} results, received {}",
                self.results.len()
            );
        }
        let mut ordered = vec![0.0_f32; expected_count];
        let mut seen = HashSet::with_capacity(expected_count);
        for result in self.results {
            if result.index >= expected_count || !seen.insert(result.index) {
                bail!("RERANK_INVALID_RESPONSE: out-of-range or duplicate result index");
            }
            if !result.relevance_score.is_finite() || !(0.0..=1.0).contains(&result.relevance_score)
            {
                bail!("RERANK_INVALID_RESPONSE: relevance_score must be finite and in 0..=1");
            }
            ordered[result.index] = result.relevance_score;
        }
        Ok(ordered)
    }
}

impl RerankerClient {
    pub fn new(cfg: RerankerConfig) -> Self {
        let credential = resolve_credentials(cfg.api_key.as_ref(), &cfg.api_key_env);
        let http = Client::builder()
            .timeout(Duration::from_millis(
                cfg.timeout_ms.clamp(1, RERANKER_MAX_TIMEOUT_MS),
            ))
            .build()
            .expect("valid reranker HTTP client configuration");
        Self {
            cfg,
            credential,
            http,
        }
    }

    pub fn is_configured(&self) -> bool {
        self.cfg.enabled && self.credential.is_configured()
    }

    pub fn model_name(&self) -> &str {
        &self.cfg.model
    }

    pub fn timeout_ms(&self) -> u64 {
        self.cfg.timeout_ms.clamp(1, RERANKER_MAX_TIMEOUT_MS)
    }

    pub fn candidate_multiplier(&self) -> usize {
        self.cfg.candidate_multiplier
    }

    pub fn rerank_weight(&self) -> f32 {
        self.cfg.rerank_weight
    }

    pub fn coarse_weight(&self) -> f32 {
        self.cfg.coarse_weight
    }

    pub async fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        if !self.cfg.enabled {
            bail!("RERANK_DISABLED: reranker.enabled=false");
        }
        let secret = self
            .credential
            .secret()
            .map(|secret| secret.as_str())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "RERANK_NOT_CONFIGURED: {}",
                    self.credential.reason().unwrap_or("credential unavailable")
                )
            })?;
        let query = redact(query);
        let safe_documents: Vec<_> = documents.iter().map(|text| redact(text)).collect();
        let request = RerankRequest {
            model: &self.cfg.model,
            query: &query,
            documents: &safe_documents,
            top_n: documents.len(),
        };
        let response = self
            .http
            .post(format!(
                "{}/rerank",
                self.cfg.base_url.trim_end_matches('/')
            ))
            .bearer_auth(secret)
            .json(&request)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    anyhow::anyhow!("RERANK_TIMEOUT: rerank request exceeded its timeout")
                } else {
                    anyhow::anyhow!(
                        "RERANK_TRANSPORT: rerank request failed before receiving a valid response"
                    )
                }
            })?;
        if !response.status().is_success() {
            bail!(
                "RERANK_HTTP_STATUS: model={} status={}",
                self.cfg.model,
                response.status().as_u16()
            );
        }
        let parsed = response
            .json::<RerankResponse>()
            .await
            .map_err(|_| anyhow::anyhow!("RERANK_INVALID_RESPONSE: malformed JSON"))?;
        parsed.into_scores(documents.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_document_order() {
        let response = RerankResponse {
            results: vec![
                RerankResult {
                    index: 2,
                    relevance_score: 0.25,
                },
                RerankResult {
                    index: 0,
                    relevance_score: 0.75,
                },
                RerankResult {
                    index: 1,
                    relevance_score: 0.5,
                },
            ],
        };
        assert_eq!(response.into_scores(3).unwrap(), vec![0.75, 0.5, 0.25]);
    }

    #[test]
    fn rejects_duplicate_document_index() {
        let response = RerankResponse {
            results: vec![
                RerankResult {
                    index: 0,
                    relevance_score: 0.5,
                },
                RerankResult {
                    index: 0,
                    relevance_score: 0.6,
                },
            ],
        };
        assert!(response.into_scores(2).is_err());
    }

    #[test]
    fn rejects_out_of_range_score() {
        let response = RerankResponse {
            results: vec![RerankResult {
                index: 0,
                relevance_score: 1.1,
            }],
        };
        assert!(response.into_scores(1).is_err());
    }

    #[test]
    fn rejects_missing_and_non_finite_results() {
        let missing = RerankResponse {
            results: vec![RerankResult {
                index: 0,
                relevance_score: 0.5,
            }],
        };
        assert!(missing.into_scores(2).is_err());

        let non_finite = RerankResponse {
            results: vec![RerankResult {
                index: 0,
                relevance_score: f32::NAN,
            }],
        };
        assert!(non_finite.into_scores(1).is_err());
    }

    #[tokio::test]
    async fn sends_rerank_contract_and_restores_document_order() {
        use crate::embedding::test_support::{MockResponse, MockServer};
        use serde_json::json;

        let server = MockServer::start(vec![MockResponse::json(
            200,
            json!({"results": [
                {"index": 2, "relevance_score": 0.25},
                {"index": 0, "relevance_score": 0.75},
                {"index": 1, "relevance_score": 0.5}
            ]})
            .to_string(),
        )])
        .await;
        let cfg = RerankerConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some(crate::config::ApiKey::from("rerank-secret")),
            ..Default::default()
        };
        let client = RerankerClient::new(cfg);
        let documents = vec![
            "memory".to_string(),
            "wiki one".to_string(),
            "wiki two".to_string(),
        ];

        assert_eq!(
            client.rerank("query text", &documents).await.unwrap(),
            vec![0.75, 0.5, 0.25]
        );
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].path, "/v1/rerank");
        assert_eq!(
            requests[0].authorization.as_deref(),
            Some("Bearer rerank-secret")
        );
        let body: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        assert_eq!(body["model"], "Qwen/Qwen3-VL-Reranker-8B");
        assert_eq!(body["query"], "query text");
        assert_eq!(body["documents"], json!(documents));
        assert_eq!(body["top_n"], 3);
        server.finish().await;
    }

    #[tokio::test]
    async fn timeout_returns_error_without_retrying() {
        use crate::embedding::test_support::{MockResponse, MockServer};
        use std::time::{Duration, Instant};

        // Leave enough time for a loopback connection under parallel test load.
        // The response must still arrive after the deadline for two attempts.
        const TIMEOUT_MS: u64 = 200;
        let server = MockServer::start(vec![MockResponse::delayed_json(
            200,
            "{\"results\":[]}",
            Duration::from_millis(3 * TIMEOUT_MS),
        )])
        .await;
        let cfg = RerankerConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some(crate::config::ApiKey::from("rerank-secret")),
            timeout_ms: TIMEOUT_MS,
            ..Default::default()
        };
        let client = RerankerClient::new(cfg);
        let started = Instant::now();
        let error = client
            .rerank("query", &["document".to_string()])
            .await
            .unwrap_err();
        assert!(error.to_string().contains("RERANK_TIMEOUT"));
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(2 * TIMEOUT_MS),
            "{elapsed:?}"
        );
        assert_eq!(server.requests().len(), 1);
        server.finish().await;
    }

    #[tokio::test]
    async fn empty_documents_do_not_require_credentials() {
        let client = RerankerClient::new(RerankerConfig::default());
        assert!(client.rerank("query", &[]).await.unwrap().is_empty());
    }
}
