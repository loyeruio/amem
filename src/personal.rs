use crate::collector::adapters;
use crate::config::{self, ApiKey, AppConfig, CollectorSource};
use crate::daemon::keyword_origins::KeywordOrigins;
use crate::daemon::server::{self, AppState};
use crate::daemon::transcript::{
    excerpt_position, is_dialogue, load_visible, local_source, saved_excerpt,
};
use crate::hub::edge;
use crate::prompts::{PromptInstructions, PromptSource, PromptUpdate, MAX_PROMPT_CHARS};
use crate::protocol::types::{
    PersonalContext, PersonalContextUpdate, PERSONAL_CONTEXT_PATH, PERSONAL_PROMPTS_PATH,
};
use anyhow::{ensure, Context, Result};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::SocketAddr;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub(crate) mod annotations;
mod boundaries;
mod cost;
pub(crate) mod dream;
pub(crate) mod foil;
pub(crate) mod insights;
mod model_test;
pub(crate) mod source_report;
mod storage_usage;

include!(concat!(env!("OUT_DIR"), "/ui.rs"));

type Api<T> = std::result::Result<T, (StatusCode, &'static str)>;
const SETTINGS: &str = "personal-settings.json";
pub(crate) const MAX_PERSONAL_CONTEXT_CHARS: usize = 1_500;

type SessionTitleCache = Arc<Mutex<Option<(Instant, Arc<SessionTitles>)>>>;

#[derive(Clone)]
pub(crate) struct Runtime {
    boundaries: boundaries::Boundaries,
    pub(crate) reload: Arc<Notify>,
    pub(crate) annotations: annotations::Jobs,
    pub(crate) insights: insights::Jobs,
    pub(crate) dream: dream::DreamState,
    pub(crate) prompts: PromptSource,
    pub(crate) keyword_origins: KeywordOrigins,
    pub(crate) personal_context: Arc<RwLock<PersonalContext>>,
    session_titles: SessionTitleCache,
    pending: Arc<Mutex<Option<Change>>>,
    edit: Arc<tokio::sync::Mutex<()>>,
    cfg: AppConfig,
    explicit_config_path: Option<PathBuf>,
}

enum Change {
    Reload,
    Move(PathBuf),
}

impl Runtime {
    pub(crate) fn project_index(&self) -> Arc<crate::storage::project_identity::ProjectIndex> {
        self.boundaries.index.clone()
    }

    async fn begin_edit(&self) -> Api<tokio::sync::MutexGuard<'_, ()>> {
        let lock = self.edit.lock().await;
        if self.pending.lock().map_err(|_| failed())?.is_some() {
            return Err((StatusCode::CONFLICT, "Amem is applying a previous change"));
        }
        Ok(lock)
    }

    fn schedule(&self, change: Change) -> Api<()> {
        let mut pending = self.pending.lock().map_err(|_| failed())?;
        if pending.is_some() {
            return Err((StatusCode::CONFLICT, "Amem is applying a previous change"));
        }
        *pending = Some(change);
        let signal = self.reload.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            signal.notify_one();
        });
        Ok(())
    }
}

pub async fn start(config_path: Option<PathBuf>, port: Option<u16>) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        loop {
            let path = config_path.clone().unwrap_or_else(config::config_path);
            let mut cfg = config::load_config_from(&path)?;
            // The personal HTTP policy is only available on loopback.
            cfg.daemon.host = "127.0.0.1".into();
            cfg.daemon.port = port.unwrap_or(cfg.daemon.port);
            ensure!(cfg.daemon.port > 0, "the personal web port must be nonzero");
            let executor = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            let link = if config::data_dir().join("machine.key").exists() {
                Some(edge::load()?)
            } else {
                None
            };
            let settings = load_settings()?;
            let boundaries = executor.block_on(boundaries::Boundaries::load(
                &settings,
                link.as_ref(),
                &path,
                &mut cfg,
            ));
            cfg.validate()?;
            config::ensure_layout(&cfg)?;
            let runtime = Runtime {
                boundaries,
                reload: Arc::new(Notify::new()),
                annotations: annotations::Jobs::default(),
                insights: insights::Jobs::default(),
                dream: dream::DreamState::load(settings.dream.clone(), config::data_dir()),
                prompts: PromptSource::new(settings.prompts),
                keyword_origins: KeywordOrigins::default(),
                personal_context: Arc::new(RwLock::new(settings.personal_context)),
                session_titles: Arc::new(Mutex::new(None)),
                pending: Arc::new(Mutex::new(None)),
                edit: Arc::new(tokio::sync::Mutex::new(())),
                cfg: cfg.clone(),
                explicit_config_path: config_path.clone(),
            };
            let pending = runtime.pending.clone();
            executor.block_on(server::run_local(cfg, link, Some(runtime)))?;
            drop(executor);
            let change = pending.lock().expect("restart state").take();
            match change {
                None => return Ok(()),
                Some(Change::Reload) => {}
                Some(Change::Move(path)) => {
                    if let Err(error) = crate::cli::commands::cmd_data_migrate(&path) {
                        tracing::warn!(%error, "data migration failed; reopening existing library");
                    }
                }
            }
        }
    })
    .await?
}

#[derive(Clone)]
pub(crate) struct Access {
    port: u16,
    token: String,
}

impl Access {
    pub(crate) fn new(address: SocketAddr, token: String) -> Self {
        Self {
            port: address.port(),
            token,
        }
    }
}

pub(crate) async fn guard(State(access): State<Access>, req: Request, next: Next) -> Api<Response> {
    let headers = req.headers();
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let valid_host = host
        .parse::<axum::http::uri::Authority>()
        .ok()
        .is_some_and(|a| {
            matches!(a.host(), "127.0.0.1" | "localhost")
                && a.port_u16().unwrap_or(80) == access.port
        });
    if !valid_host {
        return Err((StatusCode::FORBIDDEN, "Loopback host required"));
    }
    let api = req.uri().path().starts_with("/v1/");
    if api {
        if headers
            .get(header::ORIGIN)
            .is_some_and(|origin| origin.as_bytes() != format!("http://{host}").as_bytes())
        {
            return Err((
                StatusCode::FORBIDDEN,
                "Origin does not match the local workspace",
            ));
        }
        let site = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok());
        if site.is_some_and(|site| site != "same-origin") {
            return Err((StatusCode::FORBIDDEN, "Cross-site access denied"));
        }
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        if site != Some("same-origin") && bearer != Some(access.token.as_str()) {
            return Err((
                StatusCode::UNAUTHORIZED,
                "Open the local workspace or use the daemon bearer token",
            ));
        }
        if !matches!(*req.method(), Method::GET | Method::HEAD)
            && site.is_some()
            && headers.get(header::ORIGIN).is_none()
        {
            return Err((
                StatusCode::FORBIDDEN,
                "Browser writes require a same-origin request",
            ));
        }
    }
    Ok(next.run(req).await)
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Settings {
    #[serde(default)]
    projects: Vec<crate::storage::project_identity::Project>,
    #[serde(default)]
    consent: Option<boundaries::Consent>,
    models: Models,
    sources: Option<Vec<CollectorSource>>,
    #[serde(default)]
    source_catalog_version: u32,
    #[serde(default)]
    pub(crate) prompts: PromptInstructions,
    #[serde(default)]
    personal_context: PersonalContext,
    #[serde(default)]
    pub(crate) dream: dream::DreamSettings,
}

const SOURCE_CATALOG_VERSION: u32 = 6;

#[derive(Clone, Default, Serialize, Deserialize)]
struct Models {
    llm: Option<Model>,
    embedding: Option<Model>,
    reranker: Option<Model>,
    decision: Option<Model>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Model {
    enabled: bool,
    model: String,
    base_url: String,
    api_key: Option<String>,
    timeout_ms: Option<u64>,
    dimensions: Option<usize>,
    request_dimensions: Option<bool>,
}

impl Settings {
    fn apply(&self, cfg: &mut AppConfig) {
        macro_rules! configure {
            ($name:ident) => {
                if let Some(model) = &self.models.$name {
                    cfg.$name.enabled = model.enabled;
                    cfg.$name.model.clone_from(&model.model);
                    if model.api_key.is_some()
                        || boundaries::endpoint(&model.base_url)
                            != boundaries::endpoint(&cfg.$name.base_url)
                    {
                        cfg.$name.api_key = model
                            .api_key
                            .as_deref()
                            .filter(|k| !k.trim().is_empty())
                            .map(ApiKey::from);
                        cfg.$name.api_key_env.clear();
                    }
                    cfg.$name.base_url.clone_from(&model.base_url);
                    if let Some(timeout) = model.timeout_ms {
                        cfg.$name.timeout_ms = timeout;
                    }
                }
            };
        }
        configure!(llm);
        configure!(embedding);
        configure!(reranker);
        configure!(decision);
        if let Some(embedding) = &self.models.embedding {
            cfg.embedding.dimensions = embedding.dimensions.unwrap_or(cfg.embedding.dimensions);
            cfg.embedding.request_dimensions = embedding
                .request_dimensions
                .unwrap_or(cfg.embedding.request_dimensions);
        }
        if let Some(sources) = &self.sources {
            cfg.collector.sources.clone_from(sources);
        }
        if self.source_catalog_version < SOURCE_CATALOG_VERSION {
            let mut existing: std::collections::HashSet<_> =
                cfg.collector.sources.iter().map(source_key).collect();
            for source in config::CollectorConfig::default()
                .sources
                .into_iter()
                .filter(|source| {
                    use crate::collector::external::{self, QCLAW, QWEN_WORK};
                    let adapter = source.adapter.as_str();
                    matches!(adapter, QCLAW | QWEN_WORK)
                        || crate::collector::project_logs::new_source(adapter)
                        || self.source_catalog_version < 5
                            && (matches!(adapter, "cline" | "trae-summary")
                                || external::supported(adapter))
                        || self.source_catalog_version < 3 && source.adapter == "kiro"
                        || self.source_catalog_version < 2 && source.adapter == "antigravity"
                        || self.source_catalog_version == 0
                            && matches!(
                                source.adapter.as_str(),
                                "qoder" | "gemini-cli" | "opencode"
                            )
                })
            {
                if existing.insert(source_key(&source)) {
                    cfg.collector.sources.push(source);
                }
            }
        }
    }
}

fn source_key(source: &CollectorSource) -> (String, Option<String>) {
    let path = config::expand_tilde(&source.path);
    (
        source.adapter.clone(),
        config::workspace_hash(path.to_str()),
    )
}

pub(crate) fn load_settings() -> Result<Settings> {
    match fs::read(config::data_dir().join(SETTINGS)) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).context("invalid personal settings")?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(error) => Err(error.into()),
    }
}

fn save_settings(settings: &Settings) -> Result<()> {
    write_local_json(&config::data_dir().join(SETTINGS), settings)
}

fn write_local_json(path: &std::path::Path, value: &impl Serialize) -> Result<()> {
    let temporary = path.with_file_name(format!(".settings-{}.tmp", ulid::Ulid::new()));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);
    let result = (|| {
        let mut file = options.open(&temporary)?;
        serde_json::to_writer(&mut file, value)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn failed() -> (StatusCode, &'static str) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "Could not update personal settings",
    )
}

pub(crate) fn routes(runtime: Runtime) -> Router {
    // Only known client pages get the shell. Missing APIs and assets must stay 404s.
    let mut pages = Router::new().route("/", get(|| async { static_file("index.html") }));
    for path in ["/chat", "/projects", "/profile", "/observatory"] {
        let shell = get(|| async { static_file("index.html") });
        pages = pages
            .route(path, shell.clone())
            .route(&format!("{path}/"), shell);
    }
    pages
        .route("/favicon.svg", get(|| async {
            (
                [(header::CONTENT_TYPE, "image/svg+xml")],
                include_bytes!("../harness/pi/ui/public/favicon.svg").as_slice(),
            )
        }))
        .route(
            "/assets/*path",
            get(|Path(path): Path<String>| async move { static_file(&format!("assets/{path}")) }),
        )
        .route(
            "/v1/mode",
            get(|| async { Json(json!({"mode":"personal","account":null,"version":env!("AMEM_DISPLAY_VERSION")})) }),
        )
        .route("/v1/personal/settings", get(settings))
        .route("/v1/personal/mcp-install", post(connect_mcp))
        .route("/v1/personal/projects", put(boundaries::save_projects))
        .route("/v1/personal/sync", get(boundaries::preview).put(boundaries::set_sync))
        .route("/v1/personal/storage-usage", get(storage_usage::read))
        .route("/v1/personal/share-foil", get(foil::read).post(foil::draw_card))
        .route(PERSONAL_CONTEXT_PATH, get(read_personal_context).put(save_personal_context))
        .route(PERSONAL_PROMPTS_PATH, get(read_prompts).put(save_prompts))
        .route("/v1/personal/models", put(models))
        .route("/v1/personal/models/test", post(model_test::run))
        .route("/v1/personal/ollama-models", get(ollama_models))
        .route("/v1/personal/ollama-embedding", post(ollama_embedding))
        .route("/v1/collector/sources", put(sources))
        .route("/v1/personal/pair", post(pair))
        .route("/v1/personal/data", post(move_data))
        .with_state(runtime)
}

const OLLAMA_API: &str = "http://127.0.0.1:11434";

async fn installed_ollama_models() -> Option<Vec<String>> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()?;
    let body = client
        .get(format!("{OLLAMA_API}/api/tags"))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json::<Value>()
        .await
        .ok()?;
    Some(
        body["models"]
            .as_array()?
            .iter()
            .filter(|item| {
                ["remote_host", "remote_model"]
                    .iter()
                    .all(|field| item[*field].as_str().is_none_or(str::is_empty))
            })
            .filter_map(|item| item["name"].as_str())
            .filter(|name| {
                !name.trim().is_empty()
                    && name.len() <= 240
                    && name
                        .rsplit_once(':')
                        .is_none_or(|(_, tag)| tag != "cloud" && !tag.ends_with("-cloud"))
            })
            .take(100)
            .map(str::to_owned)
            .collect(),
    )
}

async fn ollama_models() -> Json<Value> {
    let result = installed_ollama_models().await;
    Json(
        json!({"available": result.is_some(), "models": result.unwrap_or_default(), "base_url": format!("{OLLAMA_API}/v1")}),
    )
}

#[derive(Deserialize)]
struct OllamaEmbedding {
    model: String,
}

async fn ollama_embedding(Json(request): Json<OllamaEmbedding>) -> Api<Json<Value>> {
    if request.model.trim().is_empty() || request.model.len() > 240 {
        return Err((StatusCode::BAD_REQUEST, "Choose an installed Ollama model"));
    }
    if !installed_ollama_models()
        .await
        .is_some_and(|models| models.contains(&request.model))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Choose an installed local Ollama model",
        ));
    }
    let unavailable = (
        StatusCode::BAD_GATEWAY,
        "This Ollama model could not produce an embedding",
    );
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| unavailable)?;
    let body = client
        .post(format!("{OLLAMA_API}/api/embed"))
        .json(&json!({"model": request.model, "input": "Amem local embedding dimension check"}))
        .send()
        .await
        .map_err(|_| unavailable)?
        .error_for_status()
        .map_err(|_| unavailable)?
        .json::<Value>()
        .await
        .map_err(|_| unavailable)?;
    let dimensions = body["embeddings"][0]
        .as_array()
        .filter(|vector| vector.iter().all(Value::is_number))
        .map(Vec::len)
        .filter(|count| (1..=config::EMBEDDING_MAX_DIMENSIONS).contains(count))
        .ok_or(unavailable)?;
    Ok(Json(
        json!({"base_url": format!("{OLLAMA_API}/v1"), "dimensions": dimensions}),
    ))
}

fn static_file(path: &str) -> Response {
    let Some((_, bytes)) = UI.iter().find(|(name, _)| *name == path) else {
        return if path == "index.html" {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "Build the frontend before compiling Amem. See the README.",
            )
                .into_response()
        } else {
            StatusCode::NOT_FOUND.into_response()
        };
    };
    let mime = match path.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    };
    let cache = if path == "index.html" {
        "no-cache"
    } else {
        "public, max-age=31536000, immutable"
    };
    (
        [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, cache)],
        *bytes,
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientSelection {
    client: String,
    compact: bool,
    destination: PathBuf,
}

async fn connect_mcp(
    State(runtime): State<Runtime>,
    Json(selection): Json<ClientSelection>,
) -> Api<Json<Value>> {
    let _edit = runtime.begin_edit().await?;
    let changed = crate::cli::mcp_install::connect_client(
        &selection.client,
        selection.compact,
        &selection.destination,
        runtime.explicit_config_path.as_deref(),
        runtime.cfg.daemon.port,
    )
    .map_err(|_| {
        (
            StatusCode::CONFLICT,
            "Client settings could not be merged. Check the path and existing entry.",
        )
    })?;
    Ok(Json(json!({"changed":changed})))
}

async fn settings(State(runtime): State<Runtime>) -> (HeaderMap, Json<Value>) {
    let prompts = runtime.prompts.read();
    let context = runtime
        .personal_context
        .read()
        .expect("personal context")
        .clone();
    let cfg = runtime.cfg;
    let install_command = crate::cli::mcp_install::guide_command(
        runtime.explicit_config_path.as_deref(),
        cfg.daemon.port,
    );
    let (hub, machine) = edge::binding_summary().unzip();
    let mut headers = HeaderMap::new();
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    macro_rules! model {
        ($name:ident) => { json!({
            "enabled": cfg.$name.enabled, "model": cfg.$name.model, "base_url": if boundaries::valid_target(&cfg.$name.base_url) { &cfg.$name.base_url } else { "" },
            "source": runtime.boundaries.origins[stringify!($name)],
            "timeout_ms": cfg.$name.timeout_ms, "configured": config::resolve_credentials(cfg.$name.api_key.as_ref(), &cfg.$name.api_key_env).is_configured()
        }) };
    }
    let mut embedding = model!(embedding);
    embedding["dimensions"] = json!(cfg.embedding.dimensions);
    embedding["max_dimensions"] = json!(config::EMBEDDING_MAX_DIMENSIONS);
    embedding["request_dimensions"] = json!(cfg.embedding.request_dimensions);
    (
        headers,
        Json(json!({
            "version":env!("AMEM_DISPLAY_VERSION"),
            "data_dir":config::data_dir(), "hub":hub, "machine_id":machine, "sources":cfg.collector.sources,
            "projects":runtime.boundaries.projects, "mcp_install_command": install_command,
            "providers": crate::cli::first_run::PROVIDERS,
            "embedding_providers": [
                {"id":"openai","label":"OpenAI","base_url":"https://api.openai.com/v1",
                    "model":"text-embedding-3-small","dimensions":1536},
                {"id":"siliconflow","label":"SiliconFlow · China","base_url":"https://api.siliconflow.cn/v1",
                    "model":"Qwen/Qwen3-VL-Embedding-8B","dimensions":config::EMBEDDING_DIMENSIONS},
            ],
            "reranker_providers": [
                {"id":"jina","label":"Jina AI","base_url":"https://api.jina.ai/v1","model":"jina-reranker-v2-base-multilingual"},
                {"id":"siliconflow","label":"SiliconFlow · China","base_url":"https://api.siliconflow.cn/v1",
                    "model":"Qwen/Qwen3-VL-Reranker-8B"},
            ],
            "mcp_clients": crate::cli::mcp_install::detected_clients(),
            "mcp_config": crate::cli::mcp_install::snippet(runtime.explicit_config_path.as_deref(), Some(&config::data_dir()), Some(cfg.daemon.port), false).ok(),
            "prompts":prompts, "prompt_defaults":PromptInstructions::defaults(prompts.language), "prompt_limit":MAX_PROMPT_CHARS,
            "personal_context":context, "personal_context_limit":MAX_PERSONAL_CONTEXT_CHARS,
            "dream": runtime.dream.settings(),
            "llm":model!(llm), "embedding":embedding, "reranker":model!(reranker), "decision":model!(decision)
        })),
    )
}

async fn read_personal_context(State(runtime): State<Runtime>) -> Api<impl IntoResponse> {
    let context = runtime
        .personal_context
        .read()
        .map_err(|_| failed())?
        .clone();
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(context)))
}

pub(crate) async fn save_personal_context_value(
    runtime: &Runtime,
    context: PersonalContext,
) -> Api<PersonalContext> {
    if [&context.profile, &context.guidelines]
        .into_iter()
        .any(|value| value.chars().count() > MAX_PERSONAL_CONTEXT_CHARS)
    {
        return Err((StatusCode::BAD_REQUEST, "Personal context is too long"));
    }
    let _edit = runtime.begin_edit().await?;
    let mut stored = load_settings().map_err(|_| failed())?;
    stored.personal_context = context.clone();
    save_settings(&stored).map_err(|_| failed())?;
    *runtime.personal_context.write().map_err(|_| failed())? = context.clone();
    Ok(context)
}

async fn save_personal_context(
    State(runtime): State<Runtime>,
    Json(input): Json<PersonalContextUpdate>,
) -> Api<Json<PersonalContext>> {
    if input.profile.is_none() && input.guidelines.is_none() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Supply a profile or general guidelines",
        ));
    }
    let current = runtime
        .personal_context
        .read()
        .map_err(|_| failed())?
        .clone();
    let context = PersonalContext {
        profile: input
            .profile
            .map_or_else(|| current.profile.clone(), |text| text.trim().to_owned()),
        guidelines: input
            .guidelines
            .map_or_else(|| current.guidelines.clone(), |text| text.trim().to_owned()),
    };
    save_personal_context_value(&runtime, context)
        .await
        .map(Json)
}

async fn read_prompts(State(runtime): State<Runtime>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(runtime.prompts.read()),
    )
}

pub(crate) async fn save_dream_settings(runtime: &Runtime, dream: dream::DreamSettings) -> Api<()> {
    let _edit = runtime.begin_edit().await?;
    let mut stored = load_settings().map_err(|_| failed())?;
    stored.dream = dream;
    save_settings(&stored).map_err(|_| failed())?;
    Ok(())
}

async fn save_prompts(
    State(runtime): State<Runtime>,
    Json(update): Json<PromptUpdate>,
) -> Api<Json<PromptInstructions>> {
    let _edit = runtime.begin_edit().await?;
    let mut stored = load_settings().map_err(|_| failed())?;
    let instructions = stored.prompts.clone().updated(update).ok_or((
        StatusCode::BAD_REQUEST,
        "Each prompt must be at most 8000 characters",
    ))?;
    if stored.prompts != instructions {
        stored.prompts = instructions.clone();
        save_settings(&stored).map_err(|_| failed())?;
        runtime.prompts.replace(instructions.clone());
    }
    Ok(Json(instructions))
}

async fn models(State(runtime): State<Runtime>, Json(input): Json<Models>) -> Api<StatusCode> {
    let _edit = runtime.begin_edit().await?;
    let mut stored = load_settings().map_err(|_| failed())?;
    for (previous, update, active) in [
        (&mut stored.models.llm, input.llm, &runtime.cfg.llm.base_url),
        (
            &mut stored.models.embedding,
            input.embedding,
            &runtime.cfg.embedding.base_url,
        ),
        (
            &mut stored.models.decision,
            input.decision,
            &runtime.cfg.decision.base_url,
        ),
        (
            &mut stored.models.reranker,
            input.reranker,
            &runtime.cfg.reranker.base_url,
        ),
    ] {
        if let Some(mut updated) = update {
            updated.base_url = boundaries::endpoint(&updated.base_url).to_owned();
            if !boundaries::valid_target(&updated.base_url) {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "Use an HTTP(S) model endpoint without credentials, query or fragment",
                ));
            }
            updated.api_key = updated.api_key.filter(|v| !v.trim().is_empty());
            if updated.api_key.is_none() {
                updated.api_key = if updated.base_url == boundaries::endpoint(active) {
                    previous
                        .as_ref()
                        .filter(|old| boundaries::endpoint(&old.base_url) == updated.base_url)
                        .and_then(|model| model.api_key.clone())
                } else {
                    // Persist a clear even if a future default has this same URL.
                    Some(String::new())
                };
            }
            if let Some(previous) = previous.as_ref() {
                updated.dimensions = updated.dimensions.or(previous.dimensions);
                updated.request_dimensions =
                    updated.request_dimensions.or(previous.request_dimensions);
            }
            *previous = Some(updated);
        }
    }
    let mut cfg = runtime.cfg.clone();
    stored.apply(&mut cfg);
    cfg.validate().map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "Invalid model URL, name, timeout, or embedding dimensions",
        )
    })?;
    if cfg.decision.enabled
        && !config::resolve_credentials(cfg.decision.api_key.as_ref(), &cfg.decision.api_key_env)
            .is_configured()
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Enter the API key for this endpoint.",
        ));
    }
    save_settings(&stored).map_err(|_| failed())?;
    runtime.schedule(Change::Reload)?;
    Ok(StatusCode::ACCEPTED)
}

async fn sources(
    State(runtime): State<Runtime>,
    Json(sources): Json<Vec<CollectorSource>>,
) -> Api<StatusCode> {
    if sources.len() > 100
        || sources
            .iter()
            .any(|s| s.adapter.trim().is_empty() || s.path.trim().is_empty())
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Provide an adapter and local directory for each source",
        ));
    }
    let _edit = runtime.begin_edit().await?;
    let mut stored = load_settings().map_err(|_| failed())?;
    stored.sources = Some(sources);
    stored.source_catalog_version = SOURCE_CATALOG_VERSION;
    save_settings(&stored).map_err(|_| failed())?;
    runtime.schedule(Change::Reload)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct Pair {
    hub: String,
    code: String,
    #[serde(default)]
    allow_insecure_http: bool,
}

async fn pair(State(runtime): State<Runtime>, Json(input): Json<Pair>) -> Api<StatusCode> {
    if input.hub.len() > 1024 || input.code.len() != 36 {
        return Err((
            StatusCode::BAD_REQUEST,
            "Enter a Hub URL and a valid pairing code",
        ));
    }
    let _edit = runtime.begin_edit().await?;
    edge::enroll(&input.hub, &input.code, input.allow_insecure_http)
        .await
        .map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                "Pairing failed. Check the Hub address and pairing code.",
            )
        })?;
    runtime.schedule(Change::Reload)?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct Move {
    path: String,
}

async fn move_data(State(runtime): State<Runtime>, Json(input): Json<Move>) -> Api<StatusCode> {
    let _edit = runtime.begin_edit().await?;
    let path = config::expand_tilde(input.path.trim());
    if !path.is_absolute()
        || std::env::var_os("AMEM_PERSONAL_DATA_DIR").is_some()
        || path.starts_with(config::data_dir())
        || config::data_dir().starts_with(&path)
        || (path.exists() && fs::read_dir(&path).map_or(true, |mut files| files.next().is_some()))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "Choose a new, empty absolute directory and clear the AMEM_PERSONAL_DATA_DIR override",
        ));
    }
    runtime.schedule(Change::Move(path))?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
pub(crate) struct TranscriptQuery {
    q: Option<String>,
    memory_id: Option<String>,
    #[serde(default)]
    include_history: bool,
}

pub(crate) async fn transcript(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TranscriptQuery>,
) -> Api<Json<Value>> {
    if id.is_empty()
        || id.len() > 2048
        || query.q.as_ref().is_some_and(|q| q.len() > 512)
        || query
            .memory_id
            .as_ref()
            .is_some_and(|memory| memory.len() > 128)
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid session"));
    }
    let Some((adapter, canonical)) = local_source(&state, &id) else {
        return Err((StatusCode::NOT_FOUND, "No local transcript"));
    };
    tokio::task::spawn_blocking(move || {
        if adapter == "codex"
            && query.include_history
            && query.q.is_none()
            && query.memory_id.is_none()
        {
            let history = crate::daemon::codex_history::read(&id, &canonical, |rollout| {
                let sources = state
                    .store
                    .codex_rollout_sessions(rollout)
                    .unwrap_or_default();
                sources
                    .into_iter()
                    .find_map(|source_id| {
                        let (source_adapter, path) = local_source(&state, &source_id)?;
                        (source_adapter == "codex").then_some((source_id, path))
                    })
                    .or_else(|| crate::daemon::codex_history::find_rollout(&state.cfg, rollout))
            })
            .map_err(|_| (StatusCode::NOT_FOUND, "The session log is unavailable"))?;
            return serde_json::to_value(history)
                .map(Json)
                .map_err(|_| failed());
        }
        let turns = load_visible(&adapter, &canonical, &id)?;
        if query.q.is_none() && query.memory_id.is_none() {
            return Ok(Json(
                json!({ "turns": turns, "partial": adapter == "claude-history" }),
            ));
        }
        let mut evidence = None;
        if let Some(memory) = query.memory_id {
            let mut origins = state
                .store
                .recall_origins(std::iter::once(memory.as_str()))
                .map_err(|_| failed())?;
            if origins
                .remove(&memory)
                .and_then(|origin| origin.session)
                .is_some_and(|session| session.session.session_id == id)
            {
                evidence = state
                    .store
                    .history_text(&memory)
                    .map_err(|_| failed())?
                    .map(|text| text.text);
            }
        }
        Ok(Json(transcript_scene(
            turns,
            query.q.as_deref().unwrap_or_default(),
            evidence.as_deref(),
        )))
    })
    .await
    .map_err(|_| failed())?
}

fn transcript_scene(
    turns: Vec<adapters::TranscriptTurn>,
    query: &str,
    history: Option<&str>,
) -> Value {
    let visible: Vec<_> = turns
        .into_iter()
        .filter(|turn| {
            matches!(turn.role.as_str(), "user" | "assistant" | "agent_handoff")
                && !turn.text.is_empty()
        })
        .collect();
    let evidence_match = history
        .and_then(saved_excerpt)
        .and_then(|text| excerpt_position(&visible, text).ok())
        .map(|position| (position, "evidence"));
    let query = query.trim().to_lowercase();
    let historical =
        history.filter(|text| text.starts_with("用户\n") || text.starts_with("助手\n"));
    let in_history = |turn: &adapters::TranscriptTurn| {
        historical.is_some_and(|text| {
            turn.text.chars().take(12).count() == 12 && text.contains(turn.text.trim())
        })
    };
    let term_match = || {
        if query.is_empty() {
            return None;
        }
        visible
            .iter()
            .enumerate()
            .filter_map(|(index, turn)| {
                let lower = turn.text.to_lowercase();
                let offset = lower.find(&query)?;
                Some((index, lower[..offset].chars().count(), in_history(turn)))
            })
            .min_by_key(|(index, _, belongs)| (!belongs, visible[*index].role != "user"))
            .map(|(index, chars, _)| ((index, chars), "query"))
    };
    let evidence_match = evidence_match.map(|((index, offset), how)| {
        ((index, visible[index].text[..offset].chars().count()), how)
    });
    let history_match = || {
        visible
            .iter()
            .position(in_history)
            .map(|index| ((index, 0), "evidence"))
    };
    let Some(((anchor, offset), matched_by)) =
        evidence_match.or_else(term_match).or_else(history_match)
    else {
        return json!({ "turns": [] });
    };
    let start = anchor.saturating_sub(1);
    let end = (anchor + 2).min(visible.len());
    let preview = visible[start..end]
        .iter()
        .enumerate()
        .map(|(index, original)| {
            let mut turn = original.clone();
            let skip = if start + index == anchor {
                offset.saturating_sub(120)
            } else {
                0
            };
            let mut text = turn.text.chars().skip(skip);
            let excerpt: String = text.by_ref().take(460).collect();
            turn.text = format!(
                "{}{excerpt}{}",
                if skip > 0 { "…" } else { "" },
                if text.next().is_some() { "…" } else { "" }
            );
            turn
        })
        .collect::<Vec<_>>();
    json!({ "turns": preview, "anchor_turn": visible[anchor].turn_index, "matched_by": matched_by })
}

#[derive(Deserialize)]
pub(crate) struct AnnotateTurnRequest {
    turn_index: usize,
    source_signature: String,
    text: String,
}

pub(crate) async fn annotate_turn(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(request): Json<AnnotateTurnRequest>,
) -> Api<Json<Value>> {
    let text = request.text.trim();
    if id.is_empty()
        || id.len() > 2048
        || request.turn_index == 0
        || text.is_empty()
        || text.chars().take(1201).count() > 1200
        || request.source_signature.len() != 64
    {
        return Err((StatusCode::BAD_REQUEST, "Invalid turn annotation"));
    }
    let text = crate::quality::redact(text).into_owned();
    let (adapter, source) =
        local_source(&state, &id).ok_or((StatusCode::NOT_FOUND, "No local transcript"))?;
    let store = state.store.clone();
    let owner = id.clone();
    let receipt = tokio::task::spawn_blocking(move || {
        let turns = load_visible(&adapter, &source, &owner)?;
        let turn = turns
            .iter()
            .find(|turn| turn.turn_index == request.turn_index && is_dialogue(turn))
            .ok_or((StatusCode::NOT_FOUND, "Conversation turn not found"))?;
        if config::sha256_hex(&turn.text) != request.source_signature {
            return Err((
                StatusCode::CONFLICT,
                "Conversation changed. Reopen the source turn and try again.",
            ));
        }
        let note = crate::storage::sqlite::TurnAnnotation {
            turn_index: turn.turn_index,
            text,
            evidence: crate::quality::redact(&turn.text)
                .chars()
                .take(900)
                .collect(),
            signature: Some(request.source_signature.clone()),
            role: Some(turn.role.clone()),
        };
        store
            .save_turn_annotation(&owner, &note, &request.source_signature)
            .map_err(|_| failed())?
            .ok_or((StatusCode::NOT_FOUND, "Conversation not found"))
    })
    .await
    .map_err(|_| failed())??;
    if let Err(cause) = server::reload_graph_async(&state).await {
        tracing::warn!(%cause, "turn annotation saved; graph refresh failed");
    }
    state.telemetry.publish(
        "memory_ingested",
        json!({"memory_id":receipt.memory_id,"source":"turn_annotation"}),
    );
    state
        .telemetry
        .publish("session_updated", json!({"session_id":id}));
    Ok(Json(json!(receipt)))
}

fn codex_titles(cfg: &AppConfig) -> HashMap<String, String> {
    let mut homes = vec![config::home_dir().join(".codex")];
    if let Some(home) = std::env::var_os("CODEX_HOME") {
        homes.push(PathBuf::from(home));
    }
    for source in &cfg.collector.sources {
        if source.adapter == "codex" {
            let sessions = config::expand_tilde(&source.path);
            if sessions.file_name().is_some_and(|name| name == "sessions") {
                if let Some(home) = sessions.parent() {
                    homes.push(home.to_path_buf());
                }
            }
        }
    }
    let mut visited = std::collections::HashSet::new();
    let mut titles = HashMap::new();
    for home in homes {
        if !visited.insert(home.canonicalize().unwrap_or_else(|_| home.clone())) {
            continue;
        }
        let Ok(index) = fs::File::open(home.join("session_index.jsonl")) else {
            continue;
        };
        for line in BufReader::new(index.take(8 * 1024 * 1024))
            .lines()
            .map_while(Result::ok)
        {
            let Ok(value) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let (Some(id), Some(title)) = (value["id"].as_str(), value["thread_name"].as_str())
            else {
                continue;
            };
            if let Some(title) = native_title(title) {
                titles.insert(id.to_owned(), title);
            }
        }
    }
    titles
}

fn native_title(text: &str) -> Option<String> {
    let projected = crate::quality::answer_text(text);
    let text = projected.trim();
    if text.starts_with("<task-notification") {
        return None;
    }
    let text = crate::quality::redact(text);
    (!text.trim().is_empty()).then(|| text.trim().chars().take(240).collect())
}

fn workbuddy_titles() -> HashMap<String, String> {
    let path = config::home_dir().join(".workbuddy").join("workbuddy.db");
    let Ok(db) =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return HashMap::new();
    };
    let Ok(mut stmt) = db.prepare("SELECT id, COALESCE(NULLIF(TRIM(custom_title), ''), title) FROM sessions WHERE deleted_at IS NULL") else {
        return HashMap::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    }) else {
        return HashMap::new();
    };
    rows.filter_map(Result::ok)
        .filter_map(|(id, title)| Some((id, native_title(title.as_deref()?)?)))
        .collect()
}

struct SessionTitles {
    codex: HashMap<String, String>,
    workbuddy: HashMap<String, String>,
}

impl Runtime {
    pub(crate) fn name_review_sessions(
        &self,
        state: &AppState,
        page: &mut [crate::storage::sqlite::project_review::Work],
    ) {
        let titles = self.session_titles();
        for work in page {
            let session = json!({"session_id":work.id,"agent_product":work.agent});
            if let Some(title) = titles
                .title_for(&session)
                .or_else(|| transcript_title(state, &session))
            {
                work.title = title;
            }
        }
    }

    fn session_titles(&self) -> Arc<SessionTitles> {
        let mut cache = self
            .session_titles
            .lock()
            .expect("session titles lock poisoned");
        if let Some((checked, titles)) = cache.as_ref() {
            if checked.elapsed() < Duration::from_secs(3) {
                return titles.clone();
            }
        }
        let titles = Arc::new(SessionTitles {
            codex: codex_titles(&self.cfg),
            workbuddy: workbuddy_titles(),
        });
        *cache = Some((Instant::now(), titles.clone()));
        titles
    }
}

impl SessionTitles {
    fn matching_ids(&self, query: &str, agent: Option<&str>) -> Vec<String> {
        let query = query.to_lowercase();
        let terms: Vec<_> = query.split_whitespace().collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let matches = |name: &str| {
            let name = name.to_lowercase();
            terms.iter().all(|term| name.contains(term))
        };
        let mut ids = Vec::new();
        if agent.is_none_or(|agent| agent == "codex") {
            ids.extend(
                self.codex
                    .iter()
                    .filter(|(_, title)| matches(title))
                    .map(|(id, _)| id.clone()),
            );
        }
        if agent.is_none_or(|agent| agent == "workbuddy") {
            ids.extend(
                self.workbuddy
                    .iter()
                    .filter(|(_, title)| matches(title))
                    .map(|(id, _)| format!("workbuddy:{id}")),
            );
        }
        ids
    }

    fn title_for(&self, session: &Value) -> Option<String> {
        static NATIVE_ID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let id = session["session_id"].as_str()?;
        if session["agent_product"].as_str()? == "codex" {
            // Desktop can place a secondary rollout identifier after the thread UUID.
            let uuid = NATIVE_ID.get_or_init(|| {
                regex::Regex::new(r"(?i)[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}").unwrap()
            });
            return uuid
                .find_iter(id)
                .find_map(|token| self.codex.get(token.as_str()).cloned());
        }
        self.workbuddy.get(id.strip_prefix("workbuddy:")?).cloned()
    }
}

fn transcript_title(state: &AppState, session: &Value) -> Option<String> {
    let id = session["session_id"].as_str()?;
    if matches!(
        session["agent_product"].as_str(),
        Some("codex" | "gemini-cli" | "opencode" | "antigravity" | "kiro")
    ) {
        return None;
    }
    let (adapter, path) = local_source(state, id)?;
    if adapter == "grok-build" {
        return crate::collector::grok_build::title(&path)
            .as_deref()
            .and_then(native_title);
    }
    if adapter == "copilot" {
        return crate::collector::copilot::title(&path)
            .as_deref()
            .and_then(native_title);
    }
    if adapter == "trae-summary" {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    for line in BufReader::new(file.take(96 * 1024))
        .lines()
        .take(96)
        .map_while(Result::ok)
    {
        let Ok(row) = serde_json::from_str::<Value>(line.trim_start_matches('\u{feff}')) else {
            continue;
        };
        let explicit = matches!(
            row["type"].as_str(),
            Some("custom-title" | "session-meta" | "session_meta" | "session" | "session_start")
        );
        if let Some(title) = row["sessionTitle"]
            .as_str()
            .or_else(|| row["customTitle"].as_str())
            .or_else(|| {
                row["aiTitle"]
                    .as_str()
                    .filter(|_| row["type"] == "ai-title")
            })
            .or_else(|| {
                explicit
                    .then(|| {
                        row["title"]
                            .as_str()
                            .or_else(|| row["payload"]["title"].as_str())
                    })
                    .flatten()
            })
            .and_then(native_title)
        {
            return Some(title);
        }
    }
    None
}

pub(crate) async fn overview(
    State(state): State<AppState>,
    Extension(runtime): Extension<Runtime>,
    Query(query): Query<crate::daemon::desk::ChainQuery>,
) -> Api<Json<Value>> {
    tokio::task::spawn_blocking(move || {
        let titles = runtime.session_titles();
        let native = titles.matching_ids(
            query.q.as_deref().unwrap_or_default(),
            query.agent.as_deref(),
        );
        let index = crate::daemon::desk::search_overview(&state, &query, &native)?;
        let term = query.q.as_deref().unwrap_or_default().trim();
        let previews = (!query.names_only && !term.is_empty()).then(|| {
            state
                .store
                .transcript_previews(&index.sessions, term, query.workspace_path.is_some())
        });
        let mut value = serde_json::to_value(index).map_err(|_| failed())?;
        if let Some(sessions) = value["sessions"].as_array_mut() {
            for session in sessions {
                if let Some(result) = &previews {
                    session["transcript_preview"] = json!(result
                        .as_ref()
                        .ok()
                        .and_then(|page| page.get(session["session_id"].as_str()?)));
                }
                boundaries::Boundaries::annotate(&state.store.projects, session);
                if session["agent_product"] == "codex" {
                    if let Some(thread) = session["session_id"].as_str().and_then(codex_thread_id) {
                        session["native_thread_id"] = json!(thread);
                        session["background"] = json!(state
                            .store
                            .roles
                            .hidden(session["session_id"].as_str().unwrap_or_default()));
                    }
                }
                let title = titles.title_for(session).or_else(|| {
                    (!query.names_only)
                        .then(|| transcript_title(&state, session))
                        .flatten()
                });
                if let Some(title) = title {
                    session["native_title"] = json!(title);
                }
            }
        }
        Ok(Json(value))
    })
    .await
    .map_err(|_| failed())?
}

pub(crate) fn codex_thread_id(session: &str) -> Option<&str> {
    static ROLLOUT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = ROLLOUT.get_or_init(|| {
        regex::Regex::new(concat!(
            r"(?i)^codex:(?:rollout-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}-)?",
            r"([0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})",
            r"(?:_[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12})?$",
        ))
        .expect("valid Codex rollout name")
    });
    pattern.captures(session)?.get(1).map(|id| id.as_str())
}

pub(crate) async fn session(
    State(state): State<AppState>,
    Extension(runtime): Extension<Runtime>,
    Path(id): Path<String>,
    query: Query<crate::daemon::desk::ChainQuery>,
) -> Api<Json<Value>> {
    let Json(chain) =
        crate::daemon::desk::session(State(state.clone()), Path(id.clone()), query).await?;
    let mut value = serde_json::to_value(chain).map_err(|_| failed())?;
    value = tokio::task::spawn_blocking(move || {
        boundaries::Boundaries::annotate(&state.store.projects, &mut value["session"]);
        let source = local_source(&state, &id);
        let available = source
            .as_ref()
            .is_some_and(|(adapter, _)| adapter != "trae-summary");
        if let Some(title) = runtime
            .session_titles()
            .title_for(&value["session"])
            .or_else(|| transcript_title(&state, &value["session"]))
        {
            value["session"]["native_title"] = json!(title);
        }
        value["transcript_available"] = json!(available);
        if source
            .as_ref()
            .is_some_and(|(adapter, _)| adapter == "trae-summary")
        {
            let roots: Vec<_> = crate::collector::watcher::source_roots(&state.cfg)
                .into_iter()
                .filter(|(adapter, _)| adapter == "trae-summary")
                .filter_map(|(_, root)| root.canonicalize().ok())
                .collect();
            let paths = state
                .store
                .trae_summary_sources(&id)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|path| PathBuf::from(path).canonicalize().ok())
                .filter(|path| roots.iter().any(|root| path.starts_with(root)))
                .collect::<Vec<_>>();
            value["trae_summaries"] = json!(crate::collector::trae::read_summaries(&paths, &id));
        }
        value["transcript_partial"] =
            json!(source.is_some_and(|(adapter, _)| adapter == "claude-history"));
        value
    })
    .await
    .map_err(|_| failed())?;
    Ok(Json(value))
}

#[cfg(test)]
mod tests {
    use super::{guard, source_key, Access, Settings, SOURCE_CATALOG_VERSION};
    use crate::config::{AppConfig, CollectorSource};
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        middleware,
        routing::get,
        Router,
    };
    use tower::ServiceExt;

    #[test]
    fn existing_overrides_inherit_new_harnesses_once_and_can_remove_them() {
        let custom = CollectorSource {
            adapter: "codex".into(),
            path: "~/personal-sessions".into(),
        };
        let mut old = Settings {
            sources: Some(vec![custom.clone()]),
            ..Settings::default()
        };
        let mut cfg = AppConfig::default();
        old.apply(&mut cfg);
        for name in [
            "codex",
            "qoder",
            "gemini-cli",
            "opencode",
            "antigravity",
            "kiro",
        ] {
            assert!(cfg
                .collector
                .sources
                .iter()
                .any(|entry| entry.adapter == name));
        }
        assert!(cfg
            .collector
            .sources
            .iter()
            .any(|entry| source_key(entry) == source_key(&custom)));
        old.source_catalog_version = 1;
        old.apply(&mut cfg);
        assert!(cfg
            .collector
            .sources
            .iter()
            .any(|entry| entry.adapter == "antigravity"));
        assert!(!cfg
            .collector
            .sources
            .iter()
            .any(|entry| entry.adapter == "qoder"));
        old.source_catalog_version = 2;
        old.apply(&mut cfg);
        assert!(cfg
            .collector
            .sources
            .iter()
            .any(|entry| entry.adapter == "kiro"));
        assert!(!cfg
            .collector
            .sources
            .iter()
            .any(|entry| entry.adapter == "antigravity"));
        old.source_catalog_version = 5;
        old.apply(&mut cfg);
        for name in [
            "qwen-code",
            "kimi-code",
            "iflow",
            "costrict",
            "qclaw",
            "qwen-work",
            "kimi-work",
        ] {
            assert!(cfg
                .collector
                .sources
                .iter()
                .any(|entry| entry.adapter == name));
        }
        assert!(!cfg
            .collector
            .sources
            .iter()
            .any(|entry| entry.adapter == "openclaw"));
        old.source_catalog_version = SOURCE_CATALOG_VERSION;
        old.apply(&mut cfg);
        assert_eq!(cfg.collector.sources.len(), 1);
        assert_eq!(source_key(&cfg.collector.sources[0]), source_key(&custom));
    }

    #[tokio::test]
    async fn local_api_requires_a_same_origin_browser_or_a_bearer() {
        let app = Router::new().route("/v1/check", get(|| async {})).layer(
            middleware::from_fn_with_state(
                Access::new("127.0.0.1:47319".parse().unwrap(), "test-token".into()),
                guard,
            ),
        );
        for (host, site, token, expected) in [
            ("127.0.0.1:47319", Some("same-origin"), None, StatusCode::OK),
            (
                "127.0.0.1:47319",
                None,
                Some("Bearer test-token"),
                StatusCode::OK,
            ),
            ("127.0.0.1:47319", None, None, StatusCode::UNAUTHORIZED),
            (
                "127.0.0.1:47319",
                Some("cross-site"),
                None,
                StatusCode::FORBIDDEN,
            ),
            (
                "example.invalid:47319",
                Some("same-origin"),
                None,
                StatusCode::FORBIDDEN,
            ),
        ] {
            let mut request = Request::builder().uri("/v1/check").header("host", host);
            if let Some(site) = site {
                request = request.header("sec-fetch-site", site);
            }
            if let Some(token) = token {
                request = request.header("authorization", token);
            }
            let response = app
                .clone()
                .oneshot(request.body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), expected);
        }
    }
}
