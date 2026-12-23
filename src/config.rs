use anyhow::{bail, Context, Result};
use directories::BaseDirs;
use rand::RngCore;
use reqwest::Url;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub const EMBEDDING_DIMENSIONS: usize = 4096;
pub const EMBEDDING_MAX_DIMENSIONS: usize = 16384;
pub const EMBEDDING_MAX_BATCH_SIZE: usize = 128;
pub const RERANKER_MAX_TIMEOUT_MS: u64 = 500;

#[derive(Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct ApiKey(String);

impl ApiKey {
    pub(crate) fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ApiKey {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey([REDACTED])")
    }
}

impl Serialize for ApiKey {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str("[REDACTED]")
    }
}

#[derive(Clone, Debug)]
pub enum Credential {
    Configured(ApiKey),
    NotConfigured(&'static str),
}

impl Credential {
    pub fn is_configured(&self) -> bool {
        matches!(self, Self::Configured(_))
    }

    pub(crate) fn secret(&self) -> Option<&ApiKey> {
        match self {
            Self::Configured(secret) => Some(secret),
            Self::NotConfigured(_) => None,
        }
    }

    pub(crate) fn reason(&self) -> Option<&'static str> {
        match self {
            Self::Configured(_) => None,
            Self::NotConfigured(reason) => Some(reason),
        }
    }
}

pub fn resolve_credentials(api_key: Option<&ApiKey>, api_key_env: &str) -> Credential {
    if let Some(secret) = api_key.filter(|key| !key.as_str().trim().is_empty()) {
        return Credential::Configured(secret.clone());
    }
    if api_key_env.trim().is_empty() {
        return Credential::NotConfigured("api_key is empty and api_key_env is not set");
    }
    match std::env::var(api_key_env) {
        Ok(value) if !value.trim().is_empty() => Credential::Configured(ApiKey(value)),
        _ => Credential::NotConfigured(
            "api_key is empty and the credential environment variable is missing or empty",
        ),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    #[serde(default)]
    pub daemon: DaemonConfig,
    #[serde(default)]
    pub collector: CollectorConfig,
    #[serde(default)]
    pub embedding: EmbeddingConfig,
    #[serde(default)]
    pub reranker: RerankerConfig,
    #[serde(default)]
    pub decision: DecisionConfig,
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub wiki: WikiConfig,
    #[serde(default)]
    pub spreading: SpreadingConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonConfig {
    pub host: String,
    pub port: u16,
    pub compact_interval_secs: u64,
    pub distill_interval_secs: u64,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 47319,
            compact_interval_secs: 1800,
            distill_interval_secs: 7200,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorSource {
    pub adapter: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CollectorConfig {
    pub enabled: bool,
    pub idle_flush_secs: u64,
    pub extraction_llm: Option<LlmConfig>,
    pub remote_extraction_ca_file: Option<String>,
    #[serde(default)]
    pub sources: Vec<CollectorSource>,
}

impl Default for CollectorConfig {
    fn default() -> Self {
        let mut sources = vec![
            CollectorSource {
                adapter: "codex".to_string(),
                path: "~/.codex/sessions".to_string(),
            },
            CollectorSource {
                adapter: "codex".to_string(),
                path: "~/.codex/archived_sessions".to_string(),
            },
            CollectorSource {
                adapter: "claude-code".to_string(),
                path: "~/.claude/projects".to_string(),
            },
            CollectorSource {
                adapter: "qoder".to_string(),
                path: "~/.qoder/projects".to_string(),
            },
            CollectorSource {
                adapter: "qoder".to_string(),
                path: "~/.qoder-cn/projects".to_string(),
            },
            CollectorSource {
                adapter: "qoder".to_string(),
                path: "~/.qoderwork/projects".to_string(),
            },
            CollectorSource {
                adapter: "dsh".to_string(),
                path: "~/.dsh/sessions".to_string(),
            },
            CollectorSource {
                adapter: "dsh".to_string(),
                path: "~/.dsh/history".to_string(),
            },
            CollectorSource {
                adapter: "workbuddy".to_string(),
                path: "~/.workbuddy/projects".to_string(),
            },
            CollectorSource {
                adapter: "codebuddy".to_string(),
                path: "~/.codebuddy/projects".to_string(),
            },
            CollectorSource {
                adapter: "cursor".to_string(),
                path: "~/.cursor/projects".to_string(),
            },
            CollectorSource {
                adapter: "grok-build".to_string(),
                path: "~/.grok/agent-host-daemon/projects".to_string(),
            },
            CollectorSource {
                adapter: "pi".to_string(),
                path: "~/.pi/agent/sessions".to_string(),
            },
            CollectorSource {
                adapter: "gemini-cli".to_string(),
                path: "~/.gemini/tmp".to_string(),
            },
            CollectorSource {
                adapter: "antigravity".to_string(),
                path: "~/.gemini/antigravity/brain".to_string(),
            },
            CollectorSource {
                adapter: "antigravity".to_string(),
                path: "~/.gemini/antigravity-ide/brain".to_string(),
            },
            CollectorSource {
                adapter: "antigravity".to_string(),
                path: "~/.gemini/antigravity-cli/brain".to_string(),
            },
            CollectorSource {
                adapter: "kiro".to_string(),
                path: "~/.kiro/sessions".to_string(),
            },
            CollectorSource {
                adapter: "opencode".to_string(),
                path: "~/.local/share/opencode/opencode.db".to_string(),
            },
            CollectorSource {
                adapter: "trae-summary".to_string(),
                path: "~/.trae-cn/memory/projects".to_string(),
            },
            CollectorSource {
                adapter: "trae-summary".to_string(),
                path: "~/.trae/memory/projects".to_string(),
            },
        ];
        sources.extend(crate::collector::external::default_sources());
        sources.extend(crate::collector::project_logs::default_sources());
        if let Some(path) = std::env::var_os("OPENCODE_DB")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            sources.push(CollectorSource {
                adapter: "opencode".into(),
                path: path.to_string_lossy().into_owned(),
            });
        } else if let Some(root) = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            let path = root.join("opencode/opencode.db");
            sources.push(CollectorSource {
                adapter: "opencode".into(),
                path: path.to_string_lossy().into_owned(),
            });
        }
        if let Some(dirs) = directories::BaseDirs::new() {
            let app = dirs.config_dir();
            sources.push(CollectorSource {
                adapter: "kiro".into(),
                path: app
                    .join("Kiro/User/globalStorage/kiro.kiroagent")
                    .to_string_lossy()
                    .into_owned(),
            });
            sources.push(CollectorSource {
                adapter: "qoder".to_string(),
                path: app
                    .join("Qoder/SharedClientCache/cli/projects")
                    .to_string_lossy()
                    .into_owned(),
            });
            let gs = app.join("Code").join("User").join("globalStorage");
            sources.push(CollectorSource {
                adapter: "copilot".to_string(),
                path: app
                    .join("Code/User/workspaceStorage")
                    .to_string_lossy()
                    .into_owned(),
            });
            sources.push(CollectorSource {
                adapter: "cline".to_string(),
                path: gs
                    .join("saoudrizwan.claude-dev")
                    .join("tasks")
                    .to_string_lossy()
                    .into_owned(),
            });
            sources.push(CollectorSource {
                adapter: "roo-code".to_string(),
                path: gs
                    .join("rooveterinaryinc.roo-cline")
                    .join("tasks")
                    .to_string_lossy()
                    .into_owned(),
            });
            sources.push(CollectorSource {
                adapter: "copilot".to_string(),
                path: gs
                    .join("emptyWindowChatSessions")
                    .to_string_lossy()
                    .into_owned(),
            });
            #[cfg(target_os = "macos")]
            for (adapter, path) in [
                ("workbuddy", app.join("WorkBuddy/projects")),
                ("cursor", app.join("Cursor/User/workspaceStorage")),
                ("dsh", dirs.home_dir().join(".local/share/dsh/history")),
            ] {
                sources.push(CollectorSource {
                    adapter: adapter.into(),
                    path: path.to_string_lossy().into_owned(),
                });
            }
        }
        if let Some(kiro_home) = std::env::var_os("KIRO_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
        {
            sources.push(CollectorSource {
                adapter: "kiro".into(),
                path: kiro_home.join("sessions").to_string_lossy().into_owned(),
            });
        }
        #[cfg(target_os = "linux")]
        sources.push(CollectorSource {
            adapter: "kiro".into(),
            path: "~/.kiro-server/data/User/globalStorage/kiro.kiroagent".into(),
        });
        Self {
            enabled: true,
            idle_flush_secs: 90,
            sources,
            extraction_llm: None,
            remote_extraction_ca_file: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct EmbeddingConfig {
    pub enabled: bool,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<ApiKey>,
    pub api_key_env: String,
    pub dimensions: usize,
    pub request_dimensions: bool,
    pub batch_size: usize,
    pub timeout_ms: u64,
    pub synonym_threshold: f32,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: "Qwen/Qwen3-VL-Embedding-8B".to_string(),
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            api_key: None,
            api_key_env: "AMEM_EMBEDDING_API_KEY".to_string(),
            dimensions: EMBEDDING_DIMENSIONS,
            request_dimensions: false,
            batch_size: EMBEDDING_MAX_BATCH_SIZE,
            timeout_ms: 2000,
            synonym_threshold: 0.86,
        }
    }
}

#[derive(Clone)]
pub(crate) struct EmbeddingIndex {
    pub key: String,
    pub dimensions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RerankerConfig {
    pub enabled: bool,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<ApiKey>,
    pub api_key_env: String,
    pub timeout_ms: u64,
    pub candidate_multiplier: usize,
    pub rerank_weight: f32,
    pub coarse_weight: f32,
}

impl Default for RerankerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: "Qwen/Qwen3-VL-Reranker-8B".to_string(),
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            api_key: None,
            api_key_env: "AMEM_RERANKER_API_KEY".to_string(),
            timeout_ms: RERANKER_MAX_TIMEOUT_MS,
            candidate_multiplier: 3,
            rerank_weight: 0.7,
            coarse_weight: 0.3,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmConfig {
    pub enabled: bool,
    pub model: String,
    pub base_url: String,
    pub api_key: Option<ApiKey>,
    pub api_key_env: String,
    pub max_tokens: u32,
    pub temperature: f32,
    pub timeout_ms: u64,
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            base_url: String::new(),
            api_key: None,
            api_key_env: "AMEM_LLM_API_KEY".to_string(),
            max_tokens: 8000,
            temperature: 0.2,
            timeout_ms: 20000,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StorageConfig {
    /// User-chosen local folder for personal Markdown Wiki & attachments (never stored on remote Hub).
    pub local_vault_dir: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WikiConfig {
    pub dir: String,
    pub watch_fs: bool,
    pub distill_min_cluster: usize,
    pub git_versioning: bool,
}

impl Default for WikiConfig {
    fn default() -> Self {
        Self {
            dir: "~/.amem/wiki".to_string(),
            watch_fs: true,
            distill_min_cluster: 3,
            git_versioning: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SpreadingConfig {
    pub max_hops: usize,
    pub gamma: f32,
    pub fan_out_alpha: f32,
    pub actr_beta: f32,
    pub firing_threshold: f32,
}

impl Default for SpreadingConfig {
    fn default() -> Self {
        Self {
            max_hops: 2,
            gamma: 0.60,
            fan_out_alpha: 0.50,
            actr_beta: 0.15,
            firing_threshold: 0.35,
        }
    }
}

pub fn home_dir() -> PathBuf {
    BaseDirs::new()
        .map(|b| b.home_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn expand_tilde(path: &str) -> PathBuf {
    if let Some(stripped) = path.strip_prefix("~/") {
        home_dir().join(stripped)
    } else if path == "~" {
        home_dir()
    } else {
        PathBuf::from(path)
    }
}

pub fn data_dir_pointer_path() -> PathBuf {
    personal_home().join("data_dir.path")
}

fn personal_home() -> PathBuf {
    std::env::var("AMEM_PERSONAL_HOME")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|v| expand_tilde(v.trim()))
        .unwrap_or_else(|| home_dir().join(".amem-personal"))
}

pub fn data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AMEM_PERSONAL_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            return expand_tilde(trimmed);
        }
    }
    if let Ok(raw) = std::fs::read_to_string(data_dir_pointer_path()) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return expand_tilde(trimmed);
        }
    }
    personal_home().join("data")
}

pub fn db_path() -> PathBuf {
    data_dir().join("memory.db")
}

pub fn token_path() -> PathBuf {
    data_dir().join("daemon.token")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.yaml")
}

pub fn ensure_layout(cfg: &AppConfig) -> Result<()> {
    let dir = data_dir();
    fs::create_dir_all(&dir).with_context(|| format!("failed to create {:?}", dir))?;
    let wiki = cfg.resolved_wiki_dir();
    for sub in ["", "global", "projects", "concepts"] {
        let p = if sub.is_empty() {
            wiki.clone()
        } else {
            wiki.join(sub)
        };
        fs::create_dir_all(&p).with_context(|| format!("failed to create {:?}", p))?;
    }
    Ok(())
}

pub fn load_config() -> Result<AppConfig> {
    let cfg = load_config_from(&config_path())?;
    ensure_layout(&cfg)?;
    Ok(cfg)
}

pub fn load_config_from(path: &Path) -> Result<AppConfig> {
    if !path.exists() {
        tracing::warn!(
            path = %path.display(),
            "project YAML is missing; using safe defaults with all models disabled; copy config.example.yaml to configure models"
        );
        return Ok(AppConfig::default());
    }

    let sibling_toml = path.with_extension("toml");
    let legacy_toml = data_dir().join("config.toml");
    if sibling_toml.exists() || legacy_toml.exists() {
        tracing::warn!(
            path = %path.display(),
            "legacy TOML was not read, migrated, or merged; project YAML is the only model configuration source"
        );
    }

    let raw = fs::read_to_string(path)
        .with_context(|| format!("failed to read project YAML {}", path.display()))?;
    let cfg: AppConfig = serde_yaml::from_str(&raw)
        .with_context(|| format!("invalid project YAML {}", path.display()))?;
    cfg.validate()?;
    Ok(cfg)
}

impl AppConfig {
    pub(crate) fn extraction_llm(&self) -> &LlmConfig {
        self.collector.extraction_llm.as_ref().unwrap_or(&self.llm)
    }

    pub fn resolved_wiki_dir(&self) -> PathBuf {
        if let Ok(env_vault) = std::env::var("AMEM_PERSONAL_VAULT_DIR") {
            let trimmed = env_vault.trim();
            if !trimmed.is_empty() {
                return expand_tilde(trimmed).join("wiki");
            }
        }
        if let Some(vault) = self
            .storage
            .local_vault_dir
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
        {
            if self.wiki.dir == "~/.amem/wiki" {
                return expand_tilde(vault).join("wiki");
            }
        }
        if self.wiki.dir == "~/.amem/wiki" {
            data_dir().join("wiki")
        } else {
            expand_tilde(&self.wiki.dir)
        }
    }

    pub fn validate(&self) -> Result<()> {
        self.embedding.validate()?;
        self.reranker.validate()?;
        self.decision.validate()?;
        self.llm.validate()?;
        Ok(())
    }
}

impl EmbeddingConfig {
    pub(crate) fn index(&self) -> EmbeddingIndex {
        EmbeddingIndex {
            key: sha256_hex(&format!(
                "{}\n{}\n{}",
                self.base_url.trim_end_matches('/'),
                self.model,
                self.dimensions
            )),
            dimensions: self.dimensions,
        }
    }

    fn validate(&self) -> Result<()> {
        validate_model_endpoint("embedding", self.enabled, &self.model, &self.base_url)?;
        if !(1..=EMBEDDING_MAX_DIMENSIONS).contains(&self.dimensions) {
            bail!("embedding.dimensions must be in 1..={EMBEDDING_MAX_DIMENSIONS}");
        }
        if !(1..=EMBEDDING_MAX_BATCH_SIZE).contains(&self.batch_size) {
            bail!("embedding.batch_size must be in 1..={EMBEDDING_MAX_BATCH_SIZE}");
        }
        if self.timeout_ms == 0 {
            bail!("embedding.timeout_ms must be greater than 0");
        }
        if !self.synonym_threshold.is_finite() || !(-1.0..=1.0).contains(&self.synonym_threshold) {
            bail!("embedding.synonym_threshold must be finite and in -1..=1");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DecisionConfig {
    pub enabled: bool,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<ApiKey>,
    pub api_key_env: String,
    pub timeout_ms: u64,
}

impl Default for DecisionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: String::new(),
            model: "decision-model".into(),
            api_key: None,
            api_key_env: "AMEM_DECISION_API_KEY".into(),
            timeout_ms: 1500,
        }
    }
}

impl DecisionConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        validate_model_endpoint("decision", true, &self.model, &self.base_url)?;
        let url = Url::parse(self.base_url.trim())?;
        let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if (url.scheme() != "https" && !local)
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            bail!("decision.base_url requires HTTPS or loopback HTTP without credentials, query or fragment");
        }
        if self.model != "decision-model" || !(1..=12000).contains(&self.timeout_ms) {
            bail!("decision.model must be decision-model and decision.timeout_ms must be in 1..=12000");
        }
        Ok(())
    }
}

impl RerankerConfig {
    fn validate(&self) -> Result<()> {
        validate_model_endpoint("reranker", self.enabled, &self.model, &self.base_url)?;
        if !(1..=RERANKER_MAX_TIMEOUT_MS).contains(&self.timeout_ms) {
            bail!("reranker.timeout_ms must be in 1..={RERANKER_MAX_TIMEOUT_MS}");
        }
        if self.candidate_multiplier != 3 {
            bail!("reranker.candidate_multiplier must equal 3");
        }
        if !self.rerank_weight.is_finite() || self.rerank_weight < 0.0 {
            bail!("reranker.rerank_weight must be finite and non-negative");
        }
        if !self.coarse_weight.is_finite() || self.coarse_weight < 0.0 {
            bail!("reranker.coarse_weight must be finite and non-negative");
        }
        if ((self.rerank_weight + self.coarse_weight) - 1.0).abs() > 1e-6 {
            bail!("reranker.rerank_weight + reranker.coarse_weight must equal 1");
        }
        Ok(())
    }
}

impl LlmConfig {
    fn validate(&self) -> Result<()> {
        validate_model_endpoint("llm", self.enabled, &self.model, &self.base_url)?;
        if !(1..=8000).contains(&self.max_tokens) {
            bail!("llm.max_tokens must be in 1..=8000");
        }
        if !self.temperature.is_finite() || self.temperature < 0.0 {
            bail!("llm.temperature must be finite and non-negative");
        }
        if self.timeout_ms == 0 {
            bail!("llm.timeout_ms must be greater than 0");
        }
        Ok(())
    }
}

fn validate_model_endpoint(group: &str, enabled: bool, model: &str, base_url: &str) -> Result<()> {
    if !enabled {
        return Ok(());
    }
    if model.trim().is_empty() {
        bail!("{group}.model must not be empty");
    }
    let parsed = Url::parse(base_url.trim())
        .with_context(|| format!("{group}.base_url must be an absolute HTTP/HTTPS URL"))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        bail!("{group}.base_url must be an absolute HTTP/HTTPS URL");
    }
    Ok(())
}

pub fn load_or_create_token() -> Result<String> {
    let p = token_path();
    if p.exists() {
        let tok = fs::read_to_string(&p)?.trim().to_string();
        if !tok.is_empty() {
            return Ok(tok);
        }
    }
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut bytes = [0u8; 24];
    rand::thread_rng().fill_bytes(&mut bytes);
    let token = hex::encode(bytes);
    fs::write(&p, format!("{}\n", token))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
    }
    Ok(token)
}

pub fn workspace_hash(path: Option<&str>) -> Option<String> {
    let p = path?.trim();
    if p.is_empty() {
        return None;
    }
    let norm = Path::new(p)
        .canonicalize()
        .map(|c| c.to_string_lossy().to_string())
        .unwrap_or_else(|_| p.replace('\\', "/"));
    let mut hasher = Sha256::new();
    hasher.update(norm.as_bytes());
    let digest = hex::encode(hasher.finalize());
    Some(digest[..16].to_string())
}

pub fn sha256_hex(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn now_ts() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir()
                .join(format!("amem-config-test-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_yaml_uses_safe_defaults() {
        let temp = TempDir::new();
        let cfg = load_config_from(&temp.0.join("missing.yaml")).unwrap();
        assert!(!cfg.embedding.enabled);
        assert!(!cfg.reranker.enabled);
        assert!(!cfg.llm.enabled);
        assert_eq!(cfg.embedding.model, "Qwen/Qwen3-VL-Embedding-8B");
        assert_eq!(cfg.reranker.model, "Qwen/Qwen3-VL-Reranker-8B");
        assert!(cfg.llm.model.is_empty());
        assert_eq!(cfg.embedding.dimensions, EMBEDDING_DIMENSIONS);
    }

    #[test]
    fn yaml_example_is_complete_and_toml_is_not_merged() {
        let temp = TempDir::new();
        let yaml = temp.0.join("config.yaml");
        fs::write(&yaml, include_str!("../config.example.yaml")).unwrap();
        fs::write(
            temp.0.join("config.toml"),
            "[embedding]\nmodel = 'legacy-model-that-must-not-load'",
        )
        .unwrap();

        let cfg = load_config_from(&yaml).unwrap();
        assert_eq!(cfg.embedding.base_url, "https://api.siliconflow.cn/v1");
        assert_eq!(cfg.reranker.base_url, "https://api.siliconflow.cn/v1");
        assert_eq!(cfg.llm.base_url, "https://api.example.com/v1");
        assert_eq!(cfg.embedding.batch_size, EMBEDDING_MAX_BATCH_SIZE);
        assert_eq!(cfg.reranker.candidate_multiplier, 3);
        assert_eq!(cfg.reranker.timeout_ms, RERANKER_MAX_TIMEOUT_MS);
        assert_eq!(cfg.llm.max_tokens, 8000);
        assert_eq!(cfg.collector.sources.len(), 4);
    }

    fn expect_field_error(cfg: AppConfig, field: &str) {
        let error = cfg.validate().unwrap_err().to_string();
        assert!(
            error.contains(field),
            "error {error:?} did not contain {field:?}"
        );
    }

    #[test]
    fn validation_rejects_deterministic_boundary_violations() {
        for dimensions in [0, EMBEDDING_MAX_DIMENSIONS + 1] {
            let mut cfg = AppConfig::default();
            cfg.embedding.dimensions = dimensions;
            expect_field_error(cfg, "embedding.dimensions");
        }

        for batch_size in [0, EMBEDDING_MAX_BATCH_SIZE + 1] {
            let mut cfg = AppConfig::default();
            cfg.embedding.batch_size = batch_size;
            expect_field_error(cfg, "embedding.batch_size");
        }
        for timeout_ms in [0, RERANKER_MAX_TIMEOUT_MS + 1] {
            let mut cfg = AppConfig::default();
            cfg.reranker.timeout_ms = timeout_ms;
            expect_field_error(cfg, "reranker.timeout_ms");
        }
        for max_tokens in [0, 8001] {
            let mut cfg = AppConfig::default();
            cfg.llm.max_tokens = max_tokens;
            expect_field_error(cfg, "llm.max_tokens");
        }

        let mut cfg = AppConfig::default();
        cfg.reranker.candidate_multiplier = 2;
        expect_field_error(cfg, "reranker.candidate_multiplier");

        let mut cfg = AppConfig::default();
        cfg.reranker.rerank_weight = -0.1;
        cfg.reranker.coarse_weight = 1.1;
        expect_field_error(cfg, "reranker.rerank_weight");

        let mut cfg = AppConfig::default();
        cfg.reranker.rerank_weight = 0.8;
        cfg.reranker.coarse_weight = 0.8;
        expect_field_error(cfg, "reranker.rerank_weight");

        let mut cfg = AppConfig::default();
        cfg.embedding.enabled = true;
        cfg.embedding.model = "  ".to_string();
        expect_field_error(cfg, "embedding.model");

        let mut cfg = AppConfig::default();
        cfg.llm.enabled = true;
        cfg.llm.model = "local-chat".into();
        cfg.llm.base_url = "not-a-url".to_string();
        expect_field_error(cfg, "llm.base_url");
    }

    #[test]
    fn credentials_prefer_yaml_then_env_and_never_expose_secrets() {
        let env_name = format!("AMEM_TEST_CREDENTIAL_{}", std::process::id());
        std::env::set_var(&env_name, "env-secret");
        let yaml_key = ApiKey::from("yaml-secret");
        let resolved = resolve_credentials(Some(&yaml_key), &env_name);
        assert_eq!(resolved.secret().unwrap().as_str(), "yaml-secret");
        let debug = format!("{resolved:?}");
        assert!(!debug.contains("yaml-secret"));
        assert!(!debug.contains("env-secret"));

        let resolved = resolve_credentials(Some(&ApiKey::from("  ")), &env_name);
        assert_eq!(resolved.secret().unwrap().as_str(), "env-secret");
        std::env::remove_var(&env_name);
        assert!(!resolve_credentials(None, &env_name).is_configured());
        assert!(!resolve_credentials(None, "").is_configured());
    }
}
