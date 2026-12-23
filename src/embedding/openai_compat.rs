use crate::config::{
    expand_tilde, resolve_credentials, AppConfig, Credential, EmbeddingConfig, EmbeddingIndex,
    LlmConfig, EMBEDDING_MAX_BATCH_SIZE, EMBEDDING_MAX_DIMENSIONS,
};
use crate::quality::redact;
use anyhow::{anyhow, bail, ensure, Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

pub fn l2_normalize(mut v: Vec<f32>) -> Vec<f32> {
    let norm = v
        .iter()
        .map(|value| (*value as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    if norm.is_finite() && norm > 0.0 {
        for value in &mut v {
            *value = (*value as f64 / norm) as f32;
        }
    }
    v
}

pub fn f32_slice_to_bytes(v: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for &f in v {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub fn bytes_to_f32_vec(bytes: &[u8]) -> Vec<f32> {
    let (values, _) = bytes.as_chunks::<4>();
    values.iter().copied().map(f32::from_le_bytes).collect()
}

pub struct EmbeddingClient {
    cfg: EmbeddingConfig,
    index: EmbeddingIndex,
    credential: Credential,
    http: Client,
    cache: Mutex<HashMap<String, Vec<f32>>>,
}

#[derive(Serialize)]
struct EmbeddingRequest<'a> {
    model: &'a str,
    input: &'a [Cow<'a, str>],
    encoding_format: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimensions: Option<usize>,
}

#[derive(Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    embedding: Vec<f32>,
    index: usize,
}

impl EmbeddingResponse {
    fn into_vectors(self, expected_count: usize, dimensions: usize) -> Result<Vec<Vec<f32>>> {
        if self.data.len() != expected_count {
            bail!(
                "EMBEDDING_INVALID_RESPONSE: expected {expected_count} vectors, received {}",
                self.data.len()
            );
        }
        let mut ordered: Vec<Option<Vec<f32>>> = (0..expected_count).map(|_| None).collect();
        let mut seen = HashSet::with_capacity(expected_count);
        let has_segmented_indices = self.data.iter().any(|item| !seen.insert(item.index));
        if has_segmented_indices {
            const SILICONFLOW_BATCH_SIZE: usize = 8;
            for (position, item) in self.data.into_iter().enumerate() {
                let expected_index = position % SILICONFLOW_BATCH_SIZE;
                if item.index != expected_index {
                    bail!("EMBEDDING_INVALID_RESPONSE: invalid segmented vector index");
                }
                ordered[position] = Some(item.embedding);
            }
        } else {
            for item in self.data {
                if item.index >= expected_count {
                    bail!("EMBEDDING_INVALID_RESPONSE: out-of-range vector index");
                }
                ordered[item.index] = Some(item.embedding);
            }
        }

        let vectors: Vec<Vec<f32>> = ordered
            .into_iter()
            .map(|vector| {
                vector.ok_or_else(|| {
                    anyhow::anyhow!("EMBEDDING_INVALID_RESPONSE: missing vector index")
                })
            })
            .collect::<Result<_>>()?;
        for vector in &vectors {
            validate_embedding(vector, dimensions)?;
        }
        Ok(vectors.into_iter().map(l2_normalize).collect())
    }
}

pub fn validate_embedding(vector: &[f32], dimensions: usize) -> Result<()> {
    if !(1..=EMBEDDING_MAX_DIMENSIONS).contains(&dimensions) || vector.len() != dimensions {
        bail!(
            "EMBEDDING_INVALID_DIMENSION: expected {dimensions}, received {}",
            vector.len()
        );
    }
    if vector.iter().any(|value| !value.is_finite()) {
        bail!("EMBEDDING_INVALID_RESPONSE: vector contains a non-finite value");
    }
    let norm = vector
        .iter()
        .map(|value| (*value as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        bail!("EMBEDDING_INVALID_RESPONSE: vector has a zero or invalid L2 norm");
    }
    Ok(())
}

impl EmbeddingClient {
    pub fn new(cfg: EmbeddingConfig) -> Self {
        let local = is_loopback_model_url(&cfg.base_url);
        let credential = if is_ollama_url(&cfg.base_url) {
            Credential::Configured(crate::config::ApiKey::from("ollama"))
        } else {
            model_credential(cfg.api_key.as_ref(), &cfg.api_key_env, local)
        };
        let http = model_transport(cfg.timeout_ms, local)
            .build()
            .expect("valid embedding HTTP client configuration");
        Self {
            index: cfg.index(),
            cfg,
            credential,
            http,
            cache: Mutex::new(HashMap::new()),
        }
    }

    pub fn model_name(&self) -> &str {
        &self.cfg.model
    }

    pub(crate) fn index(&self) -> &EmbeddingIndex {
        &self.index
    }

    pub(crate) fn memory_index_key(&self) -> String {
        self.index.key.clone()
    }

    pub fn batch_size(&self) -> usize {
        self.cfg.batch_size.clamp(1, EMBEDDING_MAX_BATCH_SIZE)
    }

    pub fn synonym_threshold(&self) -> f32 {
        self.cfg.synonym_threshold
    }

    pub fn is_configured(&self) -> bool {
        self.cfg.enabled && self.credential.is_configured()
    }

    pub async fn embed_one(&self, text: &str) -> Result<Vec<f32>> {
        if let Some(vector) = self.cached_embedding(text) {
            return Ok(vector);
        }
        let cache_key = text.trim().to_lowercase();
        let vector = self
            .embed_batch(&[text.to_string()])
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("EMBEDDING_INVALID_RESPONSE: missing single vector"))?;
        if let Ok(mut guard) = self.cache.lock() {
            if guard.len() >= 2048 {
                guard.clear();
            }
            guard.insert(cache_key, vector.clone());
        }
        Ok(vector)
    }

    pub(crate) fn cached_embedding(&self, text: &str) -> Option<Vec<f32>> {
        self.cache
            .lock()
            .ok()?
            .get(&text.trim().to_lowercase())
            .cloned()
    }

    pub async fn embed_batch(&self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let secret = self.credential_or_error()?;
        let mut output = Vec::with_capacity(texts.len());
        for batch in texts.chunks(self.batch_size()) {
            let vectors = self.request_batch(batch, secret).await?;
            output.extend(vectors);
        }
        Ok(output)
    }

    async fn request_batch(&self, texts: &[String], secret: &str) -> Result<Vec<Vec<f32>>> {
        self.fetch_embeddings(texts, secret)
            .await?
            .into_vectors(texts.len(), self.cfg.dimensions)
    }

    // Discovery is limited to a single fixed probe and never populates the index or cache.
    pub(crate) async fn probe_dimensions(&self) -> Result<usize> {
        let secret = self.credential_or_error()?;
        let parsed = self
            .fetch_embeddings(&["Amem model connection test".to_owned()], secret)
            .await?;
        let size = parsed.data.first().map_or(0, |item| item.embedding.len());
        parsed.into_vectors(1, size)?;
        Ok(size)
    }

    async fn fetch_embeddings(&self, texts: &[String], secret: &str) -> Result<EmbeddingResponse> {
        let input: Vec<_> = texts.iter().map(|text| redact(text)).collect();
        let req = EmbeddingRequest {
            model: &self.cfg.model,
            input: &input,
            encoding_format: "float",
            dimensions: self.cfg.request_dimensions.then_some(self.cfg.dimensions),
        };
        let resp = self
            .http
            .post(format!(
                "{}/embeddings",
                self.cfg.base_url.trim_end_matches('/')
            ))
            .bearer_auth(secret)
            .json(&req)
            .send()
            .await
            .map_err(|error| transport_error("EMBEDDING", &error))?;
        if !resp.status().is_success() {
            bail!(
                "EMBEDDING_HTTP_STATUS: model={} status={}",
                self.cfg.model,
                resp.status().as_u16()
            );
        }
        let parsed = resp.json::<EmbeddingResponse>().await.map_err(|error| {
            if error.is_timeout() {
                transport_error("EMBEDDING", &error)
            } else {
                anyhow!("EMBEDDING_INVALID_RESPONSE: malformed JSON")
            }
        })?;
        Ok(parsed)
    }

    fn credential_or_error(&self) -> Result<&str> {
        if !self.cfg.enabled {
            bail!("EMBEDDING_DISABLED: embedding.enabled=false");
        }
        self.credential
            .secret()
            .map(|secret| secret.as_str())
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "EMBEDDING_NOT_CONFIGURED: {}",
                    self.credential.reason().unwrap_or("credential unavailable")
                )
            })
    }
}

fn transport_error(prefix: &str, error: &reqwest::Error) -> anyhow::Error {
    if error.is_timeout() {
        anyhow::anyhow!("{prefix}_TIMEOUT: model request exceeded its timeout")
    } else {
        anyhow::anyhow!(
            "{prefix}_TRANSPORT: model request failed before receiving a valid response"
        )
    }
}

pub struct LlmClient {
    cfg: LlmConfig,
    credential: Credential,
    http: Client,
    remote_extraction: bool,
    prompts: crate::prompts::PromptSource,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: Vec<ChatMessage<'a>>,
    max_tokens: u32,
    temperature: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    prompt_cache_key: Option<&'a str>,
}

#[derive(Serialize)]
struct ChatMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<ChatChoice>,
    usage: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatChoiceMsg,
}

#[derive(Deserialize)]
struct ChatChoiceMsg {
    content: String,
}

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
pub(crate) struct LlmUsage {
    requests: u64,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    cache_reported_input_tokens: u64,
    accounted_input_tokens: u64,
    input_budget: Option<u64>,
    #[serde(skip)]
    budget_denied: bool,
    local_cache_hits: u64,
}

tokio::task_local! {
    static TASK_LLM_USAGE: Cell<LlmUsage>;
}

pub(crate) async fn with_llm_budget<T>(
    input_budget: Option<u64>,
    task: impl Future<Output = T>,
) -> T {
    TASK_LLM_USAGE
        .scope(
            Cell::new(LlmUsage {
                input_budget,
                ..Default::default()
            }),
            task,
        )
        .await
}

#[cfg(test)]
pub(crate) async fn track_llm_usage<T>(task: impl Future<Output = T>) -> T {
    with_llm_budget(None, task).await
}
pub(crate) fn task_llm_usage() -> Option<LlmUsage> {
    TASK_LLM_USAGE.try_with(Cell::get).ok()
}

pub(crate) const INPUT_BUDGET_REACHED: &str = "INPUT_TOKEN_BUDGET_REACHED";

pub(crate) fn request_input_estimate(system: &str, input: &str) -> u64 {
    (system.len() as u64)
        .saturating_add(input.len() as u64)
        .saturating_add(64)
}

pub(crate) fn remaining_input_budget() -> Option<u64> {
    let usage = task_llm_usage()?;
    Some(if usage.budget_denied {
        0
    } else {
        usage
            .input_budget?
            .saturating_sub(usage.accounted_input_tokens)
    })
}

pub(crate) fn input_budget_denied() -> bool {
    task_llm_usage().is_some_and(|usage| usage.budget_denied)
}

pub(crate) fn reserve_model_request(estimated_input: u64) -> Result<()> {
    TASK_LLM_USAGE
        .try_with(|usage| {
            let mut total = usage.get();
            if total.budget_denied
                || total.input_budget.is_some_and(|limit| {
                    total.accounted_input_tokens.saturating_add(estimated_input) > limit
                })
            {
                total.budget_denied = true;
                usage.set(total);
                bail!(INPUT_BUDGET_REACHED);
            }
            total.requests = total.requests.saturating_add(1);
            total.accounted_input_tokens =
                total.accounted_input_tokens.saturating_add(estimated_input);
            usage.set(total);
            Ok(())
        })
        .unwrap_or(Ok(()))
}

pub(crate) fn record_model_usage(estimated_input: u64, reported: &serde_json::Value) {
    let _ = TASK_LLM_USAGE.try_with(|usage| {
        let mut total = usage.get();
        if let Some(input) = total.record(reported) {
            total.accounted_input_tokens = total
                .accounted_input_tokens
                .saturating_sub(estimated_input)
                .saturating_add(input);
        }
        usage.set(total);
    });
}

pub(crate) fn record_local_cache_hit() {
    let _ = TASK_LLM_USAGE.try_with(|usage| {
        let mut total = usage.get();
        total.local_cache_hits = total.local_cache_hits.saturating_add(1);
        usage.set(total);
    });
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[tokio::test]
    async fn budget_uses_reported_input_and_blocks_the_next_reservation() {
        with_llm_budget(Some(100), async {
            reserve_model_request(40).unwrap();
            record_model_usage(
                40,
                &serde_json::json!({"prompt_tokens": 70, "completion_tokens": 9}),
            );
            assert_eq!(remaining_input_budget(), Some(30));
            reserve_model_request(25).unwrap();
            assert_eq!(remaining_input_budget(), Some(5));
            assert_eq!(
                reserve_model_request(6).unwrap_err().to_string(),
                INPUT_BUDGET_REACHED
            );
            assert!(reserve_model_request(1).is_err());
            record_local_cache_hit();
            let usage = task_llm_usage().unwrap();
            assert_eq!(usage.requests, 2);
            assert_eq!(usage.accounted_input_tokens, 95);
            assert_eq!(usage.local_cache_hits, 1);
        })
        .await;
        assert!(task_llm_usage().is_none());
    }
}

impl LlmUsage {
    fn record(&mut self, usage: &serde_json::Value) -> Option<u64> {
        let deepseek_hit = usage["prompt_cache_hit_tokens"].as_u64();
        let input = usage["prompt_tokens"]
            .as_u64()
            .or_else(|| deepseek_hit?.checked_add(usage["prompt_cache_miss_tokens"].as_u64()?));
        let cached = usage["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or(deepseek_hit);
        Self::add(&mut self.input_tokens, input);
        Self::add(&mut self.output_tokens, usage["completion_tokens"].as_u64());
        if let (Some(input), Some(cached)) = (input, cached) {
            if cached <= input {
                Self::add(&mut self.cached_input_tokens, Some(cached));
                self.cache_reported_input_tokens =
                    self.cache_reported_input_tokens.saturating_add(input);
            }
        }
        input
    }

    fn add(total: &mut Option<u64>, count: Option<u64>) {
        if let Some(count) = count {
            *total = Some(total.unwrap_or_default().saturating_add(count));
        }
    }
}

impl LlmClient {
    pub(crate) fn configuration(&self) -> &LlmConfig {
        &self.cfg
    }
    pub fn new(cfg: LlmConfig) -> Self {
        let local = is_loopback_model_url(&cfg.base_url);
        let credential = if is_ollama_url(&cfg.base_url) {
            Credential::Configured(crate::config::ApiKey::from("ollama"))
        } else {
            model_credential(cfg.api_key.as_ref(), &cfg.api_key_env, local)
        };
        let http = model_transport(cfg.timeout_ms, local)
            .build()
            .expect("valid LLM HTTP client configuration");
        Self {
            cfg,
            credential,
            http,
            remote_extraction: false,
            prompts: crate::prompts::PromptSource::default(),
        }
    }

    pub(crate) fn with_prompts(mut self, prompts: crate::prompts::PromptSource) -> Self {
        self.prompts = prompts;
        self
    }

    pub(crate) fn prompt_source(&self) -> crate::prompts::PromptSource {
        self.prompts.clone()
    }

    pub(crate) fn for_extraction(config: &AppConfig) -> Result<Self> {
        let Some(ca_file) = config.collector.remote_extraction_ca_file.as_deref() else {
            return Ok(Self::new(config.extraction_llm().clone()));
        };
        let cfg = config
            .collector
            .extraction_llm
            .as_ref()
            .context("remote extraction requires a dedicated collector.extraction_llm")?;
        let url =
            reqwest::Url::parse(cfg.base_url.trim()).context("invalid remote extraction URL")?;
        ensure!(
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "remote extraction requires a plain HTTPS base URL"
        );
        let mut credential = resolve_credentials(cfg.api_key.as_ref(), &cfg.api_key_env);
        if !credential.is_configured()
            && cfg.base_url.trim_end_matches('/') == config.llm.base_url.trim_end_matches('/')
        {
            credential = resolve_credentials(config.llm.api_key.as_ref(), &config.llm.api_key_env);
        }
        let ca =
            std::fs::read(expand_tilde(ca_file)).context("cannot read the remote extraction CA")?;
        let certificate = if ca.starts_with(b"-----BEGIN") {
            reqwest::Certificate::from_pem(&ca)
        } else {
            reqwest::Certificate::from_der(&ca)
        }
        .context("invalid remote extraction CA certificate")?;
        let http = model_transport(cfg.timeout_ms, false)
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .add_root_certificate(certificate)
            .build()
            .context("unable to configure remote extraction transport")?;
        Ok(Self {
            cfg: cfg.clone(),
            credential,
            http,
            remote_extraction: true,
            prompts: Default::default(),
        })
    }

    pub(crate) fn can_extract_sessions(&self) -> bool {
        self.can_extract_locally() || (self.remote_extraction && self.is_configured())
    }

    pub(crate) fn for_confirmed_extraction(config: &AppConfig) -> Result<Self> {
        let cfg = config.extraction_llm().clone();
        if config.collector.remote_extraction_ca_file.is_some()
            || is_loopback_model_url(&cfg.base_url)
        {
            return Self::for_extraction(config);
        }
        let url = reqwest::Url::parse(cfg.base_url.trim()).context("invalid extraction URL")?;
        ensure!(
            url.scheme() == "https"
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "confirmed extraction requires a plain HTTPS base URL"
        );
        let credential = resolve_credentials(cfg.api_key.as_ref(), &cfg.api_key_env);
        let http = model_transport(cfg.timeout_ms, false)
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("unable to configure extraction transport")?;
        Ok(Self {
            cfg,
            credential,
            http,
            remote_extraction: true,
            prompts: Default::default(),
        })
    }

    pub(crate) fn can_extract_locally(&self) -> bool {
        self.is_configured() && is_loopback_model_url(&self.cfg.base_url)
    }

    pub fn is_configured(&self) -> bool {
        self.cfg.enabled && self.credential.is_configured()
    }

    pub(crate) fn configure_pi(&self, command: &mut Command) -> bool {
        if !self.cfg.enabled {
            return false;
        }
        let Some(key) = self.credential.secret() else {
            return false;
        };
        command
            .env("AMEM_PI_RUNTIME_MODEL", &self.cfg.model)
            .env(
                "AMEM_PI_RUNTIME_BASE_URL",
                self.cfg.base_url.trim_end_matches('/'),
            )
            .env("AMEM_PI_RUNTIME_KEY", key.as_str());
        true
    }

    pub(crate) async fn complete_pi(
        &self,
        system: &str,
        prompt: &str,
        max_tokens: u32,
        mut on_text: impl FnMut(&str),
    ) -> Result<String> {
        let script =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("harness/pi/chat-turn.js");
        let mut command = Command::new("node");
        if !self.configure_pi(&mut command) {
            bail!("Pi response runtime unavailable");
        }
        if !script.is_file() {
            return self.complete(system, prompt).await;
        }
        let child = command
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return self.complete(system, prompt).await;
            }
            Err(error) => return Err(error.into()),
        };
        let request = serde_json::to_vec(&serde_json::json!({
            "system": redact(system), "prompt": redact(prompt),
            "max_tokens": max_tokens.min(self.cfg.max_tokens),
            "stream_output": true,
        }))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("Pi stdin unavailable"))?;
        stdin.write_all(&request).await?;
        stdin.shutdown().await?;
        drop(stdin);
        #[derive(Deserialize)]
        struct PiAnswer {
            text: Option<String>,
            delta: Option<String>,
        }
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("Pi stdout unavailable"))?;
        let mut lines = BufReader::new(stdout).lines();
        let mut final_text = None;
        while let Some(line) = lines.next_line().await? {
            let answer: PiAnswer = serde_json::from_str(&line)?;
            if let Some(delta) = answer.delta {
                on_text(&delta);
            }
            if let Some(text) = answer.text {
                final_text = Some(text);
            }
        }
        if !child.wait().await?.success() {
            bail!("Pi response turn failed");
        }
        final_text
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| anyhow!("Pi returned an empty answer"))
    }

    pub async fn complete(&self, system_prompt: &str, user_prompt: &str) -> Result<String> {
        self.complete_with_cache_key(system_prompt, user_prompt, None)
            .await
    }

    pub(crate) async fn complete_with_cache_key(
        &self,
        system_prompt: &str,
        user_prompt: &str,
        cache_key: Option<&str>,
    ) -> Result<String> {
        if !self.cfg.enabled {
            bail!("LLM_DISABLED: llm.enabled=false");
        }
        let api_key = self
            .credential
            .secret()
            .map(|secret| secret.as_str())
            .ok_or_else(|| {
                anyhow!(
                    "LLM_NOT_CONFIGURED: {}",
                    self.credential.reason().unwrap_or("credential unavailable")
                )
            })?;
        let url = format!(
            "{}/chat/completions",
            self.cfg.base_url.trim_end_matches('/')
        );
        let system_prompt = redact(system_prompt);
        let user_prompt = redact(user_prompt);
        let body = ChatRequest {
            model: &self.cfg.model,
            messages: vec![
                ChatMessage {
                    role: "system",
                    content: &system_prompt,
                },
                ChatMessage {
                    role: "user",
                    content: &user_prompt,
                },
            ],
            max_tokens: self.cfg.max_tokens,
            temperature: self.cfg.temperature,
            prompt_cache_key: cache_key.filter(|_| {
                reqwest::Url::parse(&self.cfg.base_url).is_ok_and(|url| {
                    url.scheme() == "https" && url.host_str() == Some("api.openai.com")
                })
            }),
        };
        let estimated_input = request_input_estimate(&system_prompt, &user_prompt);
        reserve_model_request(estimated_input)?;
        let resp = self
            .http
            .post(url)
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .await
            .map_err(|error| transport_error("LLM", &error))?;
        if !resp.status().is_success() {
            bail!(
                "LLM_HTTP_STATUS: model={} status={}",
                self.cfg.model,
                resp.status().as_u16()
            );
        }
        let parsed = resp
            .json::<ChatResponse>()
            .await
            .map_err(|_| anyhow!("LLM_INVALID_RESPONSE: malformed JSON"))?;
        if let Some(reported) = &parsed.usage {
            record_model_usage(estimated_input, reported);
        }
        let content = parsed
            .choices
            .into_iter()
            .next()
            .map(|choice| choice.message.content)
            .ok_or_else(|| anyhow!("LLM_INVALID_RESPONSE: missing choices[0].message.content"))?;
        if content.trim().is_empty() {
            bail!("LLM_INVALID_RESPONSE: blank choices[0].message.content");
        }
        Ok(content)
    }
}

pub(crate) fn is_loopback_model_url(value: &str) -> bool {
    reqwest::Url::parse(value).ok().is_some_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.host_str().is_some_and(|host| {
                host == "localhost"
                    || host
                        .trim_matches(['[', ']'])
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            })
    })
}

pub(crate) fn is_ollama_url(value: &str) -> bool {
    is_loopback_model_url(value)
        && reqwest::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "http"
                && url.port() == Some(11434)
                && url.path().trim_end_matches('/') == "/v1"
        })
}

fn model_credential(key: Option<&crate::config::ApiKey>, env: &str, local: bool) -> Credential {
    let credential = resolve_credentials(key, env);
    if local && !credential.is_configured() {
        Credential::Configured(crate::config::ApiKey::from("local"))
    } else {
        credential
    }
}

fn model_transport(timeout_ms: u64, local: bool) -> reqwest::ClientBuilder {
    let builder = Client::builder().timeout(Duration::from_millis(timeout_ms.max(1)));
    if local {
        builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .resolve("localhost", std::net::SocketAddr::from(([127, 0, 0, 1], 0)))
    } else {
        builder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ApiKey;
    use crate::config::EMBEDDING_DIMENSIONS;
    use crate::embedding::test_support::{MockResponse, MockServer};
    use serde_json::json;

    fn vector(seed: f32, dimensions: usize) -> Vec<f32> {
        let mut vector = vec![0.0; dimensions];
        vector[0] = seed;
        vector[1] = 1.0;
        vector
    }

    #[test]
    fn stored_vectors_ignore_only_incomplete_trailing_bytes() {
        let values = [-3.25, 0.0, 1.5, 4.0, 9.75];
        let mut bytes = f32_slice_to_bytes(&values);
        let full_length = bytes.len();
        bytes.extend([0xff, 0, 0x7f]);
        for end in full_length..=bytes.len() {
            assert_eq!(bytes_to_f32_vec(&bytes[..end]), values);
        }
    }

    fn embedding_response(vectors: Vec<Vec<f32>>) -> String {
        let data: Vec<_> = vectors
            .into_iter()
            .enumerate()
            .rev()
            .map(|(index, embedding)| json!({"index": index, "embedding": embedding}))
            .collect();
        json!({"data": data}).to_string()
    }

    #[test]
    fn embedding_restores_siliconflow_segmented_batch_order() {
        let inputs: Vec<_> = (1..=19)
            .map(|seed| vector(seed as f32, EMBEDDING_DIMENSIONS))
            .collect();
        let expected: Vec<_> = inputs
            .iter()
            .map(|vector| l2_normalize(vector.clone()))
            .collect();
        let data: Vec<_> = inputs
            .iter()
            .enumerate()
            .map(|(position, embedding)| json!({"index": position % 8, "embedding": embedding}))
            .collect();
        let response: EmbeddingResponse = serde_json::from_value(json!({"data": data})).unwrap();

        let vectors = response.into_vectors(19, EMBEDDING_DIMENSIONS).unwrap();

        assert_eq!(vectors, expected);
    }

    #[tokio::test]
    async fn configured_dimensions_work_for_native_and_parameterized_models() {
        let server = MockServer::start(vec![
            MockResponse::json(200, embedding_response(vec![vector(1.0, 1024)])),
            MockResponse::json(200, embedding_response(vec![vector(1.0, 1024)])),
            MockResponse::json(200, embedding_response(vec![vector(1.0, 1536)])),
        ])
        .await;
        let config = EmbeddingConfig {
            enabled: true,
            dimensions: 1024,
            base_url: server.base_url.clone(),
            api_key: Some(ApiKey::from("test-key")),
            ..Default::default()
        };
        let native = EmbeddingClient::new(config.clone());
        let selectable = EmbeddingClient::new(EmbeddingConfig {
            request_dimensions: true,
            ..config
        });
        assert_eq!(native.embed_one("native output").await.unwrap().len(), 1024);
        assert_eq!(
            selectable
                .embed_one("requested output")
                .await
                .unwrap()
                .len(),
            1024
        );
        let error = selectable
            .embed_one("invalid output")
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("expected 1024, received 1536"));
        let requests = server.requests();
        let native: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        let selectable: serde_json::Value = serde_json::from_str(&requests[1].body).unwrap();
        assert!(native.get("dimensions").is_none());
        assert_eq!(selectable["dimensions"], 1024);
    }

    #[tokio::test]
    async fn embedding_batches_requests_and_restores_input_order() {
        let server = MockServer::start(vec![
            MockResponse::json(
                200,
                embedding_response(vec![
                    vector(2.0, EMBEDDING_DIMENSIONS),
                    vector(3.0, EMBEDDING_DIMENSIONS),
                ]),
            ),
            MockResponse::json(
                200,
                embedding_response(vec![vector(4.0, EMBEDDING_DIMENSIONS)]),
            ),
        ])
        .await;
        let cfg = EmbeddingConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some(ApiKey::from("yaml-secret")),
            batch_size: 2,
            ..Default::default()
        };
        let client = EmbeddingClient::new(cfg);

        let texts = vec![
            "first".to_string(),
            "second".to_string(),
            "third".to_string(),
        ];
        let vectors = client.embed_batch(&texts).await.unwrap();
        assert_eq!(vectors.len(), 3);
        assert_eq!(vectors[0], l2_normalize(vector(2.0, EMBEDDING_DIMENSIONS)));
        assert_eq!(vectors[1], l2_normalize(vector(3.0, EMBEDDING_DIMENSIONS)));
        assert_eq!(vectors[2], l2_normalize(vector(4.0, EMBEDDING_DIMENSIONS)));
        for vector in vectors {
            let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
            assert!((norm - 1.0).abs() < 1e-5);
        }

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert!(requests.iter().all(|request| request.method == "POST"));
        assert!(requests
            .iter()
            .all(|request| request.path == "/v1/embeddings"));
        assert!(requests
            .iter()
            .all(|request| request.authorization.as_deref() == Some("Bearer yaml-secret")));
        let first: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        let second: serde_json::Value = serde_json::from_str(&requests[1].body).unwrap();
        assert_eq!(first["model"], "Qwen/Qwen3-VL-Embedding-8B");
        assert_eq!(first["input"], json!(["first", "second"]));
        assert_eq!(second["input"], json!(["third"]));
        server.finish().await;
    }

    #[test]
    fn embedding_rejects_invalid_vectors_without_partial_results() {
        let wrong_dimension = EmbeddingResponse {
            data: vec![EmbeddingItem {
                embedding: vector(1.0, EMBEDDING_DIMENSIONS - 1),
                index: 0,
            }],
        };
        assert!(wrong_dimension
            .into_vectors(1, EMBEDDING_DIMENSIONS)
            .is_err());

        let duplicate_index = EmbeddingResponse {
            data: vec![
                EmbeddingItem {
                    embedding: vector(1.0, EMBEDDING_DIMENSIONS),
                    index: 0,
                },
                EmbeddingItem {
                    embedding: vector(2.0, EMBEDDING_DIMENSIONS),
                    index: 0,
                },
            ],
        };
        assert!(duplicate_index
            .into_vectors(2, EMBEDDING_DIMENSIONS)
            .is_err());

        let zero_norm = EmbeddingResponse {
            data: vec![EmbeddingItem {
                embedding: vec![0.0; EMBEDDING_DIMENSIONS],
                index: 0,
            }],
        };
        assert!(zero_norm.into_vectors(1, EMBEDDING_DIMENSIONS).is_err());

        let non_finite = EmbeddingResponse {
            data: vec![EmbeddingItem {
                embedding: vector(f32::NAN, EMBEDDING_DIMENSIONS),
                index: 0,
            }],
        };
        assert!(non_finite.into_vectors(1, EMBEDDING_DIMENSIONS).is_err());
    }

    #[tokio::test]
    async fn empty_embedding_input_does_not_require_credentials() {
        let client = EmbeddingClient::new(EmbeddingConfig::default());
        assert!(client.embed_batch(&[]).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn llm_aggregates_usage_for_one_task_without_assuming_cache_counts() {
        let results = [
            json!({"prompt_tokens": 100, "completion_tokens": 10, "prompt_tokens_details": {"cached_tokens": 50}}),
            json!({"prompt_cache_hit_tokens": 10, "prompt_cache_miss_tokens": 20, "completion_tokens": 4}),
            json!({"prompt_tokens": 40}),
            serde_json::Value::Null,
        ];
        let server = MockServer::start(
            results
                .into_iter()
                .map(|usage| {
                    MockResponse::json(
                        200,
                        json!({
                            "choices": [{"message": {"content": "fact"}}],
                            "usage": usage,
                        })
                        .to_string(),
                    )
                })
                .collect(),
        )
        .await;
        let client = LlmClient::new(LlmConfig {
            enabled: true,
            base_url: server.base_url.clone(),
            api_key: Some(ApiKey::from("local-test")),
            ..LlmConfig::default()
        });

        track_llm_usage(async {
            for _ in 0..4 {
                assert_eq!(
                    client
                        .complete("Extract a fact", "Example source")
                        .await
                        .unwrap(),
                    "fact"
                );
            }
            let usage = task_llm_usage().unwrap();
            assert_eq!(usage.requests, 4);
            assert_eq!(usage.input_tokens, Some(170));
            assert_eq!(usage.output_tokens, Some(14));
            assert_eq!(usage.cached_input_tokens, Some(60));
            assert_eq!(usage.cache_reported_input_tokens, 130);
        })
        .await;
        assert!(task_llm_usage().is_none());
        track_llm_usage(async {
            let usage = task_llm_usage().unwrap();
            assert_eq!(usage.requests, 0);
            assert_eq!(usage.cached_input_tokens, None);
        })
        .await;
        server.finish().await;
    }

    #[tokio::test]
    async fn llm_uses_chat_contract_and_rejects_missing_choices() {
        let server = MockServer::start(vec![
            MockResponse::json(
                200,
                json!({"choices": [{"message": {"content": "compressed memory"}}]}).to_string(),
            ),
            MockResponse::json(200, json!({"choices": []}).to_string()),
        ])
        .await;
        let cfg = LlmConfig {
            enabled: true,
            model: "mock-chat".into(),
            base_url: server.base_url.clone(),
            api_key: Some(ApiKey::from("llm-secret")),
            ..Default::default()
        };
        let client = LlmClient::new(cfg);

        assert_eq!(
            client
                .complete("system instruction", "source memory")
                .await
                .unwrap(),
            "compressed memory"
        );
        assert!(client
            .complete("system instruction", "source memory")
            .await
            .is_err());

        let requests = server.requests();
        assert_eq!(requests.len(), 2);
        assert_eq!(requests[0].path, "/v1/chat/completions");
        assert_eq!(
            requests[0].authorization.as_deref(),
            Some("Bearer llm-secret")
        );
        let body: serde_json::Value = serde_json::from_str(&requests[0].body).unwrap();
        assert_eq!(body["model"], "mock-chat");
        assert_eq!(body["max_tokens"], 8000);
        assert_eq!(body["temperature"], 0.2);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "system instruction");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "source memory");
        server.finish().await;
    }
}
