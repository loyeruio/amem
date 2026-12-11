mod control;
mod consolidation_jobs;
pub mod edge;

use crate::config::AppConfig;
use crate::daemon::server::{hub_data_routes, AppState};
use crate::daemon::telemetry::{graph_snapshot, TelemetryHub};
use crate::embedding::openai_compat::{EmbeddingClient, LlmClient};
use crate::embedding::reranker::RerankerClient;
use crate::engine::consolidator::embed_pending_hub_cues;
use crate::engine::graph::{NeuronGraph, NodeRef};
use crate::storage::replication::{Outgoing, Page, PushProjection, PushResult, Replication, BATCH_SIZE};
use crate::storage::sqlite::SqliteStore;
use crate::wiki::watcher::sync_wiki_directory;
use anyhow::{anyhow, ensure, Result};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use control::{
    Account, Control, EnrollMachine, Machine, MachineIdentity, MachinePatch, MachineSecret,
    PairCode, SESSION_TTL,
};
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::{Mutex, Semaphore};
use tower::ServiceExt;
use tower_http::compression::{CompressionLayer, CompressionLevel};
use tower_http::services::{ServeDir, ServeFile};
use tracing::{error, info, warn};

const COOKIE_HTTPS: &str = "__Host-amem_session";
const COOKIE_HTTP: &str = "amem_session";
const DEFAULT_TENANT_CACHE_SIZE: usize = 4;

fn tenant_cache_limit() -> usize {
    std::env::var("AMEM_HUB_TENANT_CACHE")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(DEFAULT_TENANT_CACHE_SIZE)
}
type ApiResult<T> = std::result::Result<T, ApiError>;

struct ApiError(StatusCode, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, self.1).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(cause: anyhow::Error) -> Self {
        error!(error = %cause, "Hub operation failed");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Hub operation failed")
    }
}

fn denied() -> ApiError {
    ApiError(StatusCode::UNAUTHORIZED, "Authentication required")
}

fn invalid() -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, "Invalid request")
}

#[derive(Clone)]
struct Hub {
    cfg: AppConfig,
    control: Control,
    root: PathBuf,
    tenants: Arc<Mutex<TenantRegistry>>,
    passwords: Arc<Semaphore>,
    consolidation_jobs: consolidation_jobs::Jobs,
    consolidation_slots: Arc<Semaphore>,
    registration_key: Option<Arc<str>>,
    dummy_hash: Arc<str>,
    login_guard: Arc<std::sync::Mutex<HashMap<String, (u32, i64)>>>,
}

#[derive(Default)]
struct TenantRegistry {
    serial: u64,
    entries: HashMap<String, (u64, Arc<Tenant>)>,
}

struct Tenant {
    state: AppState,
    replication: Replication,
    embedding: Arc<Mutex<TenantUpdate>>,
    graph_ready: AtomicBool,
}

#[derive(Default)]
struct TenantUpdate {
    wiki_synced: bool,
    cold_vectors: Option<Arc<RwLock<NeuronGraph>>>,
}

impl Tenant {
    async fn ensure_graph(self: &Arc<Self>) -> Result<()> {
        if self.graph_ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut update = self.embedding.clone().lock_owned().await;
        if self.graph_ready.load(Ordering::Acquire) {
            return Ok(());
        }
        let tenant = self.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            let state = &tenant.state;
            update.cold_vectors = None;
            let rebuilt = if update.wiki_synced {
                false
            } else {
                let changed = sync_wiki_directory(&state.cfg, &state.store, &state.graph)?;
                update.wiki_synced = true;
                changed > 0
            };
            if !rebuilt {
                let snapshot = state.store.load_graph_snapshot(state.embedder.index())?;
                let graph = NeuronGraph::from_snapshot(snapshot);
                *state.graph.write().map_err(|_| anyhow!("graph lock poisoned"))? = graph;
            }
            tenant.graph_ready.store(true, Ordering::Release);
            Ok(())
        }).await?
    }

    fn apply_replication(&self, projection: PushProjection) -> Result<()> {
        if projection.added.memories.is_empty() && projection.changed.is_empty() {
            return Ok(());
        }
        let mut guard = self.state.graph.write().map_err(|_| anyhow!("graph lock poisoned"))?;
        let graph = &mut *guard;
        if !projection.added.memories.is_empty() {
            graph.extend_snapshot(projection.added);
        }
        for changed in projection.changed {
            let Some(index) = graph.mem_id_to_idx.get(&changed.id).copied() else {
                if changed.status != "archived" {
                    self.graph_ready.store(false, Ordering::Release);
                }
                continue;
            };
            let memory = &mut graph.mem_meta[index as usize];
            if memory.compact_line != changed.line {
                graph.lexical.replace_memory_text(NodeRef::Memory(index), &memory.compact_line, &changed.line);
                memory.compact_line = changed.line;
            }
            memory.scope = changed.scope;
            memory.status = changed.status;
            memory.valid_to = changed.valid_to;
            memory.base_activation = changed.base_activation;
        }
        Ok(())
    }
}

impl Hub {
    async fn tenant(&self, user: &str) -> Result<Arc<Tenant>> {
        let mut registry = self.tenants.lock().await;
        registry.serial += 1;
        let tick = registry.serial;
        if let Some((last, tenant)) = registry.entries.get_mut(user) {
            *last = tick;
            return Ok(tenant.clone());
        }
        if registry.entries.len() >= tenant_cache_limit() {
            let oldest = registry
                .entries
                .iter()
                .filter(|(_, (_, tenant))| {
                    Arc::strong_count(tenant) == 1 && Arc::strong_count(&tenant.state.graph) == 1
                })
                .min_by_key(|(_, (last, _))| *last)
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest {
                registry.entries.remove(&id);
            }
        }
        let root = self.root.join("users").join(user);
        let mut cfg = self.cfg.clone();
        apply_user_model_overrides(&root, &mut cfg);
        cfg.wiki.dir = root.join("wiki").to_string_lossy().into_owned();
        let tenant = tokio::task::spawn_blocking(move || -> Result<_> {
            let db = root.join("memory.db");
            let store = SqliteStore::open(&db)?;
            let replication = Replication::open(&db)?;
            let embedder = Arc::new(EmbeddingClient::new(cfg.embedding.clone()));
            let reranker = Arc::new(RerankerClient::new(cfg.reranker.clone()));
            let llm = Arc::new(LlmClient::new(cfg.llm.clone()));
            Ok(Arc::new(Tenant {
                state: AppState {
                    cfg,
                    token: String::new(),
                    store,
                    graph: Arc::new(RwLock::new(NeuronGraph::default())),
                    embedder,
                    reranker,
                    llm,
                    telemetry: TelemetryHub::default(),
                },
                replication,
                embedding: Arc::new(Mutex::new(TenantUpdate::default())),
                graph_ready: AtomicBool::new(false),
            }))
        })
        .await??;
        registry
            .entries
            .insert(user.to_owned(), (tick, tenant.clone()));
        Ok(tenant)
    }

    fn account(&self, headers: &HeaderMap) -> ApiResult<Account> {
        let token = cookie(headers).ok_or_else(denied)?;
        self.control.session(token)?.ok_or_else(denied)
    }

    fn machine(&self, headers: &HeaderMap) -> ApiResult<MachineIdentity> {
        let key = headers
            .get(header::AUTHORIZATION)
            .and_then(|header| header.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|key| key.starts_with("amk_"))
            .ok_or_else(denied)?;
        self.control.machine(key)?.ok_or_else(denied)
    }

    fn password_slot(&self) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
        self.passwords
            .clone()
            .try_acquire_owned()
            .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "Retry sign-in shortly"))
    }
}

pub async fn run(cfg: AppConfig, bind: SocketAddr, root: PathBuf, ui: PathBuf) -> Result<()> {
    ensure!(
        bind.ip().is_loopback(),
        "Bind Hub to loopback and use an HTTPS reverse proxy for remote access"
    );
    let root = std::path::absolute(root)?;
    let dummy_hash =
        tokio::task::spawn_blocking(|| hash_password("unused comparison password")).await??;
    let hub = Hub {
        cfg,
        control: Control::new(&root)?,
        root,
        tenants: Default::default(),
        passwords: Arc::new(Semaphore::new(4)),
        consolidation_jobs: Default::default(),
        consolidation_slots: Arc::new(Semaphore::new(1)),
        dummy_hash: dummy_hash.into(),
        login_guard: Arc::new(std::sync::Mutex::new(HashMap::new())),
        registration_key: std::env::var("AMEM_HUB_REGISTRATION_KEY")
            .ok()
            .filter(|key| !key.is_empty())
            .map(Into::into),
    };
    let app = Router::new()
        .route_service("/", ServeFile::new(ui.join("index.html")))
        .nest_service("/assets", ServeDir::new(ui.join("assets")))
        .route("/v1/mode", get(mode))
        .route("/v1/consolidation/jobs", get(consolidation_jobs::latest).post(consolidation_jobs::start))
        .route("/v1/auth/register", post(register))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/logout", post(logout))
        .route("/v1/auth/password", post(change_password))
        .route("/v1/user/models", get(get_user_models).put(put_user_models))
        .route("/v1/user/models/test", post(test_user_model))
        .route("/v1/releases/latest", get(release_latest))
        .route("/v1/releases/:filename", get(release_download))
        .route("/v1/admin/users", get(admin_list_users))
        .route("/v1/admin/users/:id", patch(admin_patch_user))
        .route("/v1/machines", get(list_machines))
        .route("/v1/machines/enroll-code", post(enroll_code))
        .route("/v1/machines/enroll", post(enroll))
        .route("/v1/machines/heartbeat", post(heartbeat))
        .route("/v1/machines/model-config", get(machine_model_config))
        .route("/v1/machines/:id", patch(patch_machine))
        .route("/v1/machines/:id/revoke", post(revoke))
        .route("/v1/sync/push", post(push))
        .route("/v1/sync/pull", get(pull))
        .route("/v1/sync/extract", post(|| async { StatusCode::GONE }))
        .route(
            "/v1/graph/snapshot",
            get(graph).layer(CompressionLayer::new().quality(CompressionLevel::Fastest)),
        )
        .route("/v1/*path", get(tenant_route).post(tenant_route).patch(tenant_route).delete(tenant_route))
        .layer(axum::middleware::from_fn(browser_boundary))
        .with_state(hub);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!(%bind, "amem Hub listening");
    axum::serve(listener, app).await?;
    Ok(())
}

async fn browser_boundary(request: Request, next: axum::middleware::Next) -> Response {
    if request.method() != axum::http::Method::GET && request.uri().path().starts_with("/v1/") {
        let fetch_site = request
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok());
        if matches!(fetch_site, Some(site) if site != "same-origin" && site != "none") {
            return ApiError(StatusCode::FORBIDDEN, "Cross-origin request").into_response();
        }
    }
    let api = request.uri().path().starts_with("/v1/");
    let mut response = next.run(request).await;
    if api {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    }
    response
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, token)| ((name == COOKIE_HTTPS || name == COOKIE_HTTP) && token.starts_with("ams_")).then_some(token))
}

async fn mode(State(hub): State<Hub>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let account = match cookie(&headers) {
        Some(token) => hub.control.session(token)?,
        None => None,
    };
    Ok(Json(json!({ "mode": "hub", "account": account })))
}

#[derive(Deserialize)]
struct Login {
    username: String,
    password: String,
    registration_key: Option<String>,
}

fn username(input: &str) -> ApiResult<String> {
    let name = input.trim().to_lowercase();
    if (3..=128).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
    {
        Ok(name)
    } else {
        Err(invalid())
    }
}

fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|cause| anyhow!("{cause}"))
}

async fn register(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> ApiResult<impl IntoResponse> {
    let name = username(&input.username)?;
    if !(12..=256).contains(&input.password.len()) {
        return Err(invalid());
    }
    if let Some(required) = &hub.registration_key {
        if input.registration_key.as_deref() != Some(required.as_ref()) {
            return Err(ApiError(StatusCode::FORBIDDEN, "Registration key required"));
        }
    }
    let slot = hub.password_slot()?;
    let hash = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        hash_password(&input.password)
    })
    .await
    .map_err(anyhow::Error::from)??;
    let account = hub
        .control
        .insert_user(&name, &hash)?
        .ok_or(ApiError(StatusCode::CONFLICT, "Username unavailable"))?;
    session_response(&hub, &headers, account)
}

fn check_login_rate(hub: &Hub, name: &str) -> ApiResult<()> {
    let now = crate::config::now_ts();
    let mut guard = hub.login_guard.lock().expect("login guard poisoned");
    if let Some((fails, window_start)) = guard.get(name).copied() {
        if now - window_start < 60 && fails >= 8 {
            return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "Too many failed attempts; retry in 1 minute"));
        }
        if now - window_start >= 60 {
            guard.remove(name);
        }
    }
    Ok(())
}

fn record_login_result(hub: &Hub, name: &str, ok: bool) {
    let now = crate::config::now_ts();
    let mut guard = hub.login_guard.lock().expect("login guard poisoned");
    if ok {
        guard.remove(name);
    } else {
        let entry = guard.entry(name.to_owned()).or_insert((0, now));
        if now - entry.1 >= 60 {
            *entry = (1, now);
        } else {
            entry.0 = entry.0.saturating_add(1);
        }
    }
}

async fn login(State(hub): State<Hub>, headers: HeaderMap, Json(input): Json<Login>) -> ApiResult<impl IntoResponse> {
    let name = username(&input.username)?;
    if input.password.len() > 256 {
        return Err(invalid());
    }
    check_login_rate(&hub, &name)?;
    let slot = hub.password_slot()?;
    let record = hub.control.credentials(&name)?;
    let fallback = hub.dummy_hash.clone();
    let account = tokio::task::spawn_blocking(move || {
        let _slot = slot;
        let stored = record
            .as_ref()
            .map(|(_, hash)| hash.as_str())
            .unwrap_or(&fallback);
        let valid = PasswordHash::new(stored).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(input.password.as_bytes(), &hash)
                .is_ok()
        });
        record.filter(|_| valid).map(|(user, _)| user)
    })
    .await
    .map_err(anyhow::Error::from)?;
    let Some(account) = account else {
        record_login_result(&hub, &name, false);
        return Err(denied());
    };
    record_login_result(&hub, &name, true);
    session_response(&hub, &headers, account)
}

#[derive(Deserialize)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

async fn change_password(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(input): Json<PasswordChange>,
) -> ApiResult<impl IntoResponse> {
    let account = hub.account(&headers)?;
    if !(12..=256).contains(&input.new_password.len()) || input.current_password.len() > 256 {
        return Err(invalid());
    }
    let slot = hub.password_slot()?;
    let (_, stored_hash) = hub
        .control
        .credentials(&account.username)?
        .ok_or_else(denied)?;
    let new_hash = tokio::task::spawn_blocking(move || -> Result<Option<String>> {
        let _slot = slot;
        let ok = PasswordHash::new(&stored_hash).is_ok_and(|h| {
            Argon2::default()
                .verify_password(input.current_password.as_bytes(), &h)
                .is_ok()
        });
        if !ok {
            return Ok(None);
        }
        Ok(Some(hash_password(&input.new_password)?))
    })
    .await
    .map_err(anyhow::Error::from)??
    .ok_or(ApiError(StatusCode::UNAUTHORIZED, "Current password is incorrect"))?;

    hub.control.update_password(&account.user_id, &new_hash)?;
    session_response(&hub, &headers, account)
}

async fn admin_list_users(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<control::AdminUser>>> {
    let account = hub.account(&headers)?;
    if account.role != "admin" {
        return Err(ApiError(StatusCode::FORBIDDEN, "Admin role required"));
    }
    Ok(Json(hub.control.list_users()?))
}

#[derive(Deserialize)]
struct AdminUserPatch {
    active: bool,
}

async fn admin_patch_user(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Path(target_user_id): Path<String>,
    Json(input): Json<AdminUserPatch>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    if account.role != "admin" {
        return Err(ApiError(StatusCode::FORBIDDEN, "Admin role required"));
    }
    if target_user_id == account.user_id && !input.active {
        return Err(ApiError(StatusCode::BAD_REQUEST, "Cannot disable your own admin account"));
    }
    if !hub.control.set_user_status(&target_user_id, input.active)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "User not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

fn is_https_request(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.eq_ignore_ascii_case("https"))
        .unwrap_or(false)
}

fn session_response(hub: &Hub, headers: &HeaderMap, account: Account) -> ApiResult<impl IntoResponse> {
    let token = hub.control.create_session(&account)?;
    let https = is_https_request(headers);
    let (name, secure) = if https { (COOKIE_HTTPS, " Secure;") } else { (COOKIE_HTTP, "") };
    let cookie = format!(
        "{name}={token}; Path=/;{secure} HttpOnly; SameSite=Lax; Max-Age={SESSION_TTL}"
    );
    Ok(([(header::SET_COOKIE, cookie)], Json(account)))
}

async fn logout(State(hub): State<Hub>, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    if let Some(token) = cookie(&headers) {
        hub.control.end_session(token)?;
    }
    let https = is_https_request(&headers);
    let (name, secure) = if https { (COOKIE_HTTPS, " Secure;") } else { (COOKIE_HTTP, "") };
    let cookie = format!("{name}=; Path=/;{secure} HttpOnly; SameSite=Lax; Max-Age=0");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({ "ok": true }))))
}

#[derive(Deserialize)]
struct NewMachine {
    name: String,
}

fn machine_name(name: &str) -> ApiResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
        return Err(invalid());
    }
    Ok(name.to_owned())
}

async fn enroll_code(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(input): Json<NewMachine>,
) -> ApiResult<Json<PairCode>> {
    let account = hub.account(&headers)?;
    Ok(Json(hub.control.create_code(
        &account.user_id,
        &machine_name(&input.name)?,
    )?))
}

async fn enroll(
    State(hub): State<Hub>,
    Json(mut input): Json<EnrollMachine>,
) -> ApiResult<Json<MachineSecret>> {
    if input.arch.len() > 32 || input.code.len() != 36 {
        return Err(invalid());
    }
    if !matches!(input.os_type.as_str(), "windows" | "macos" | "linux") {
        input.os_type = "unknown".into();
    }
    let secret = hub.control.enroll(input)?.ok_or(ApiError(
        StatusCode::UNAUTHORIZED,
        "Invalid or expired pairing code",
    ))?;
    Ok(Json(secret))
}


#[derive(Clone, Default, Serialize, Deserialize)]
struct UserModelEntry {
    enabled: bool,
    base_url: String,
    model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    timeout_ms: Option<u64>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct UserModelSettings {
    #[serde(default)]
    llm: Option<UserModelEntry>,
    #[serde(default)]
    embedding: Option<UserModelEntry>,
    #[serde(default)]
    reranker: Option<UserModelEntry>,
}

fn user_models_path(user_root: &std::path::Path) -> PathBuf {
    user_root.join("user_models.json")
}

fn load_user_model_settings(user_root: &std::path::Path) -> Option<UserModelSettings> {
    let raw = fs::read_to_string(user_models_path(user_root)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn apply_user_model_overrides(user_root: &std::path::Path, cfg: &mut AppConfig) {
    let Some(settings) = load_user_model_settings(user_root) else {
        return;
    };
    apply_model_settings(settings, cfg);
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

async fn machine_model_config(State(hub): State<Hub>, headers: HeaderMap) -> ApiResult<impl IntoResponse> {
    let machine = hub.machine(&headers)?;
    let root = hub.root.join("users").join(machine.user_id);
    let mut settings = load_user_model_settings(&root).unwrap_or_default();
    for (entry, key, env) in [
        (&mut settings.llm, hub.cfg.llm.api_key.as_ref(), hub.cfg.llm.api_key_env.as_str()),
        (&mut settings.embedding, hub.cfg.embedding.api_key.as_ref(), hub.cfg.embedding.api_key_env.as_str()),
        (&mut settings.reranker, hub.cfg.reranker.api_key.as_ref(), hub.cfg.reranker.api_key_env.as_str()),
    ] {
        let server_key = crate::config::resolve_credentials(key, env);
        if let (Some(user), Some(server)) = (entry.as_mut(), server_key.secret()) {
            if user.api_key.as_deref().is_some_and(|value| value.trim() == server.as_str()) {
                user.api_key = None;
            }
        }
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(settings)))
}

fn mask_key(key: &str) -> String {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 4).collect();
    format!("{head}****{tail}")
}

async fn get_user_models(State(hub): State<Hub>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    let root = hub.root.join("users").join(&account.user_id);
    let has_override = user_models_path(&root).exists();
    let mut cfg = hub.cfg.clone();
    apply_user_model_overrides(&root, &mut cfg);
    Ok(Json(json!({
        "source": if has_override { "user" } else { "server_default" },
        "llm": {
            "enabled": cfg.llm.enabled,
            "base_url": cfg.llm.base_url,
            "model": cfg.llm.model,
            "has_api_key": cfg.llm.api_key.as_ref().is_some_and(|k| !k.as_str().trim().is_empty()),
            "api_key_preview": mask_key(cfg.llm.api_key.as_ref().map(|k| k.as_str()).unwrap_or("")),
            "timeout_ms": cfg.llm.timeout_ms,
        },
        "embedding": {
            "enabled": cfg.embedding.enabled,
            "base_url": cfg.embedding.base_url,
            "model": cfg.embedding.model,
            "has_api_key": cfg.embedding.api_key.as_ref().is_some_and(|k| !k.as_str().trim().is_empty()),
            "api_key_preview": mask_key(cfg.embedding.api_key.as_ref().map(|k| k.as_str()).unwrap_or("")),
            "timeout_ms": cfg.embedding.timeout_ms,
        },
        "reranker": {
            "enabled": cfg.reranker.enabled,
            "base_url": cfg.reranker.base_url,
            "model": cfg.reranker.model,
            "has_api_key": cfg.reranker.api_key.as_ref().is_some_and(|k| !k.as_str().trim().is_empty()),
            "api_key_preview": mask_key(cfg.reranker.api_key.as_ref().map(|k| k.as_str()).unwrap_or("")),
            "timeout_ms": cfg.reranker.timeout_ms,
        },
    })))
}

async fn put_user_models(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(mut input): Json<UserModelSettings>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    let root = hub.root.join("users").join(&account.user_id);
    fs::create_dir_all(&root).map_err(anyhow::Error::from)?;
    let existing = load_user_model_settings(&root).unwrap_or_default();

    let merge_key = |next: &mut Option<UserModelEntry>, prev: Option<UserModelEntry>| {
        if let Some(entry) = next.as_mut() {
            let incoming = entry.api_key.as_deref().unwrap_or("").trim();
            if incoming.is_empty() || incoming.contains("****") {
                entry.api_key = prev
                    .and_then(|p| p.api_key)
                    .filter(|k| !k.trim().is_empty());
            }
        }
    };
    merge_key(&mut input.llm, existing.llm);
    merge_key(&mut input.embedding, existing.embedding);
    merge_key(&mut input.reranker, existing.reranker);

    let serialized = serde_json::to_vec_pretty(&input).map_err(anyhow::Error::from)?;
    let path = user_models_path(&root);
    fs::write(&path, serialized).map_err(anyhow::Error::from)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }

    // Hot-reload: evict cached tenant so next request uses the new model settings immediately
    hub.tenants.lock().await.entries.remove(&account.user_id);
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct TestModelRequest {
    kind: String,
    base_url: String,
    model: String,
    api_key: Option<String>,
    timeout_ms: Option<u64>,
}

async fn test_user_model(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(input): Json<TestModelRequest>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    let root = hub.root.join("users").join(&account.user_id);
    let mut cfg = hub.cfg.clone();
    apply_user_model_overrides(&root, &mut cfg);
    let started = std::time::Instant::now();

    let res: Result<()> = match input.kind.as_str() {
        "llm" => {
            let mut c = cfg.llm.clone();
            c.enabled = true;
            if !input.base_url.trim().is_empty() { c.base_url = input.base_url; }
            if !input.model.trim().is_empty() { c.model = input.model; }
            if let Some(k) = input.api_key.filter(|k| !k.trim().is_empty()) { c.api_key = Some(crate::config::ApiKey::from(k.as_str())); }
            c.timeout_ms = input.timeout_ms.unwrap_or(15_000).clamp(1000, 30_000);
            LlmClient::new(c).complete("Reply with OK only.", "ping").await.map(|_| ())
        }
        "embedding" => {
            let mut c = cfg.embedding.clone();
            c.enabled = true;
            if !input.base_url.trim().is_empty() { c.base_url = input.base_url; }
            if !input.model.trim().is_empty() { c.model = input.model; }
            if let Some(k) = input.api_key.filter(|k| !k.trim().is_empty()) { c.api_key = Some(crate::config::ApiKey::from(k.as_str())); }
            c.timeout_ms = input.timeout_ms.unwrap_or(5_000).clamp(1000, 15_000);
            EmbeddingClient::new(c).embed_one("ping").await.map(|_| ())
        }
        "reranker" => {
            let mut c = cfg.reranker.clone();
            c.enabled = true;
            if !input.base_url.trim().is_empty() { c.base_url = input.base_url; }
            if !input.model.trim().is_empty() { c.model = input.model; }
            if let Some(k) = input.api_key.filter(|k| !k.trim().is_empty()) { c.api_key = Some(crate::config::ApiKey::from(k.as_str())); }
            c.timeout_ms = input.timeout_ms.unwrap_or(500).clamp(100, crate::config::RERANKER_MAX_TIMEOUT_MS);
            RerankerClient::new(c).rerank("ping", &["ping".to_string()]).await.map(|_| ())
        }
        _ => return Err(invalid()),
    };

    let latency_ms = started.elapsed().as_millis() as u64;
    match res {
        Ok(()) => Ok(Json(json!({ "ok": true, "latency_ms": latency_ms }))),
        Err(err) => Ok(Json(json!({ "ok": false, "latency_ms": latency_ms, "error": err.to_string() }))),
    }
}

async fn release_latest(State(hub): State<Hub>) -> ApiResult<Json<Value>> {
    let manifest = hub.root.join("releases").join("manifest.json");
    if !manifest.is_file() {
        return Ok(Json(json!({ "version": env!("CARGO_PKG_VERSION"), "artifacts": {} })));
    }
    let raw = fs::read_to_string(&manifest).map_err(anyhow::Error::from)?;
    let val: Value = serde_json::from_str(&raw).map_err(anyhow::Error::from)?;
    Ok(Json(val))
}

async fn release_download(
    State(hub): State<Hub>,
    Path(filename): Path<String>,
) -> std::result::Result<Response, ApiError> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
    {
        return Err(invalid());
    }
    let path = hub.root.join("releases").join(&filename);
    let bytes = fs::read(&path).map_err(|_| ApiError(StatusCode::NOT_FOUND, "Release file not found"))?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response())
}

async fn list_machines(
    State(hub): State<Hub>,
    headers: HeaderMap,
) -> ApiResult<Json<Vec<Machine>>> {
    let account = hub.account(&headers)?;
    Ok(Json(hub.control.machines(&account.user_id)?))
}

async fn patch_machine(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(mut input): Json<MachinePatch>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    input.name = input.name.as_deref().map(machine_name).transpose()?;
    if !hub.control.patch(&account.user_id, &id, input)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Machine not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

async fn revoke(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    if !hub.control.revoke(&account.user_id, &id)? {
        return Err(ApiError(StatusCode::NOT_FOUND, "Machine not found"));
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct Heartbeat {
    agents: Vec<String>,
}

async fn heartbeat(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(input): Json<Heartbeat>,
) -> ApiResult<Json<Value>> {
    let machine = hub.machine(&headers)?;
    if input.agents.len() > 100
        || input
            .agents
            .iter()
            .any(|agent| agent.len() > 64 || agent.chars().any(char::is_control))
    {
        return Err(invalid());
    }
    let enabled = hub
        .control
        .heartbeat(&machine, &input.agents)?
        .ok_or_else(denied)?;
    Ok(Json(json!({ "collector_enabled": enabled })))
}

async fn push(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Json(mut entries): Json<Vec<Outgoing>>,
) -> ApiResult<Json<PushResult>> {
    let machine = hub.machine(&headers)?;
    if entries.is_empty()
        || entries.len() > BATCH_SIZE
        || entries
            .iter()
            .any(|entry| entry.seq < 1 || !entry.payload.valid())
        || entries
            .windows(2)
            .any(|window| window[0].seq.checked_add(1) != Some(window[1].seq))
    {
        return Err(invalid());
    }
    for entry in &mut entries {
        entry.payload.strip_raw_session_text();
    }
    let tenant = hub.tenant(&machine.user_id).await?;
    let update = tenant.embedding.clone().lock_owned().await;
    let writer = tenant.clone();
    let response = tokio::task::spawn_blocking(move || -> ApiResult<PushResult> {
        let _update = update;
        let result = writer.state.store.serialize_external_write(|| {
            writer.replication.push(
                &machine.machine_id, &machine.os_type, entries, writer.graph_ready.load(Ordering::Acquire),
            )
        }).map_err(|cause| {
            if cause.to_string() == "non-contiguous sync batch" {
                ApiError(StatusCode::CONFLICT, "Non-contiguous sync batch")
            } else {
                cause.into()
            }
        })?;
        if let Some(projection) = result.projection {
            writer.apply_replication(projection)?;
        }
        if result.new_events {
            writer.state.telemetry.publish("sync", json!({ "machine_id": machine.machine_id }));
        }
        Ok(result.response)
    }).await.map_err(anyhow::Error::from)??;
    if tenant.state.embedder.is_configured() {
        let tenant = tenant.clone();
        tokio::spawn(async move {
            let Ok(mut update) = tenant.embedding.try_lock() else {
                return;
            };
            let state = &tenant.state;
            let graph = tenant.graph_ready.load(Ordering::Acquire).then_some(&state.graph);
            if let Err(cause) = embed_pending_hub_cues(
                &state.store, graph, &mut update.cold_vectors, &state.embedder, 64,
            ).await {
                tenant.graph_ready.store(false, Ordering::Release);
                update.cold_vectors = None;
                warn!(error = %cause, "Hub embedding batch failed");
            }
        });
    }
    Ok(Json(response))
}

#[derive(Deserialize, Default)]
struct PullQuery {
    #[serde(default)]
    since_seq: i64,
}


async fn pull(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Query(query): Query<PullQuery>,
) -> ApiResult<Json<Page>> {
    let machine = hub.machine(&headers)?;
    if query.since_seq < 0 {
        return Err(invalid());
    }
    let tenant = hub.tenant(&machine.user_id).await?;
    let page = tokio::task::spawn_blocking(move || {
        tenant.replication.pull(&machine.machine_id, query.since_seq)
    }).await.map_err(anyhow::Error::from)??;
    Ok(Json(page))
}

#[derive(Deserialize)]
struct GraphQuery {
    scope: Option<String>,
    limit: Option<usize>,
    focus: Option<String>,
}

async fn graph(
    State(hub): State<Hub>,
    headers: HeaderMap,
    Query(query): Query<GraphQuery>,
) -> ApiResult<Json<Value>> {
    let account = hub.account(&headers)?;
    let tenant = hub.tenant(&account.user_id).await?;
    tenant.ensure_graph().await?;
    let origins = tenant.replication.origins("memory")?;
    let mut snapshot = {
        let graph = tenant.state.graph.read().map_err(|_| anyhow!("graph lock poisoned"))?;
        graph_snapshot(&graph, query.scope.as_deref().unwrap_or("all"), None,
            query.limit.unwrap_or(400), query.focus.as_deref(), None)
    };
    snapshot.links = tenant.state.store.snapshot_links(&snapshot.nodes)?;
    let mut value = serde_json::to_value(snapshot).map_err(anyhow::Error::from)?;
    if let Some(nodes) = value["nodes"].as_array_mut() {
        for node in nodes {
            if let Some(machine) = node["id"]
                .as_str()
                .and_then(|id| id.strip_prefix("memory:"))
                .and_then(|id| origins.get(id))
            {
                node["origin_machine_id"] = json!(machine);
            }
        }
    }
    Ok(Json(value))
}

async fn tenant_route(State(hub): State<Hub>, mut request: Request) -> ApiResult<Response> {
    let account = hub.account(request.headers())?;
    let tenant = hub.tenant(&account.user_id).await?;
    let path = request.uri().path();
    if matches!(path, "/v1/recall" | "/v1/chat" | "/v1/wiki") || path.starts_with("/v1/wiki/") {
        tenant.ensure_graph().await?;
    }
    let _consolidation_slot = if request.method() == Method::POST
        && request.uri().path() == "/v1/consolidate"
    {
        Some(hub.consolidation_slots.clone().try_acquire_owned().map_err(|_| {
            ApiError(StatusCode::TOO_MANY_REQUESTS, "Another consolidation is running")
        })?)
    } else {
        None
    };
    // These routes replace the graph after changing SQLite. Serialize their
    // writes with replication so a replacement cannot lose committed nodes.
    let mutates_graph = request.method() == Method::POST
        && matches!(request.uri().path(), "/v1/remember" | "/v1/reinforce" | "/v1/consolidate")
        || matches!(*request.method(), Method::PATCH | Method::DELETE)
            && request.uri().path().starts_with("/v1/memories/");
    let _update = if mutates_graph
    {
        tenant.ensure_graph().await?;
        Some(tenant.embedding.lock().await)
    } else {
        None
    };
    // The inner router must extract only its own path parameters.
    request.extensions_mut().clear();
    let result = hub_data_routes()
        .with_state(tenant.state.clone())
        .oneshot(request)
        .await;
    Ok(result.unwrap_or_else(|never| match never {}))
}
