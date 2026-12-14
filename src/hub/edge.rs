use super::control::MachineSecret;
use crate::config::{data_dir, db_path, expand_tilde, AppConfig};
use crate::daemon::server::AppState;
use crate::engine::graph::NeuronGraph;
use crate::storage::replication::{Page, PushResult, Replication};
use anyhow::{ensure, Context, Result};
use reqwest::{redirect::Policy, Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::IpAddr;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

const SYNC_INTERVAL: Duration = Duration::from_secs(10);
const BINDING: &str = "machine.key";

#[derive(Serialize, Deserialize)]
pub struct EdgeLink {
    hub: String,
    identity: MachineSecret,
    #[serde(default)]
    allow_insecure_http: bool,
    // Absent on legacy bindings.
    #[serde(default)]
    pub(crate) sequence_base: Option<i64>,
    #[serde(skip)]
    pub(crate) sending: Arc<tokio::sync::RwLock<bool>>,
}

impl EdgeLink {
    pub(crate) fn binding_id(&self) -> String {
        crate::config::sha256_hex(&format!("{}\n{}\n{}\n{}", self.hub, self.identity.user_id,
            self.identity.machine_id, self.identity.machine_key))
    }

    // Independent Hubs may allocate identical machine IDs. Preserve the
    // original cursor key only for bindings from before the opt-in flow.
    fn cursor_key(&self) -> String {
        match self.sequence_base {
            Some(_) => format!("device:{}", self.binding_id()),
            None => self.identity.machine_id.clone(),
        }
    }

    pub(crate) fn preview(&self) -> Result<serde_json::Value> {
        let count = Replication::open(&db_path())?.pending_count(&self.cursor_key())?;
        Ok(json!({"hub":self.hub, "account":self.identity.user_id, "machine":self.identity.machine_id,
            "binding": self.binding_id(), "pending":count.min(1000), "more":count>1000}))
    }

    // Pause waits only for an in-flight request. A pending writer has priority
    // over the next batch. Also notice unbinds made by the CLI.
    async fn permit(&self) -> Option<tokio::sync::RwLockReadGuard<'_, bool>> {
        let permit = self.sending.read().await;
        if *permit && load().is_ok_and(|active| active.binding_id() == self.binding_id()) {
            Some(permit)
        } else { None }
    }
}

fn env_allow_insecure_http() -> bool {
    std::env::var("AMEM_ALLOW_INSECURE_HTTP")
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

#[derive(Deserialize)]
struct Heartbeat {
    collector_enabled: bool,
}

fn transport() -> Result<Client> {
    Ok(Client::builder()
        .timeout(Duration::from_secs(8))
        .redirect(Policy::none())
        .build()?)
}

fn hub_url(input: &str, allow_insecure_http: bool) -> Result<String> {
    let url = Url::parse(input).context("Hub address must be an HTTP URL")?;
    let loopback = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(&['[', ']'][..])
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    let allow_http = loopback || allow_insecure_http || env_allow_insecure_http();
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && allow_http),
        "Remote Hub requires HTTPS (pass --allow-insecure-http or set AMEM_ALLOW_INSECURE_HTTP=1 for HTTP IP deployments)"
    );
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url.path() == "/",
        "Use only the Hub origin"
    );
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn binding() -> PathBuf {
    data_dir().join(BINDING)
}

pub(crate) fn load() -> Result<EdgeLink> {
    let link: EdgeLink =
        serde_json::from_slice(&fs::read(binding()).context("Run amem machine enroll first")?)?;
    hub_url(&link.hub, link.allow_insecure_http)?;
    Ok(link)
}

pub fn binding_summary() -> Option<(String, String)> {
    load().ok().map(|link| (link.hub, link.identity.machine_id))
}

pub fn unbind() -> Result<()> {
    let path = binding();
    if !path.exists() {
        println!("This machine is not currently bound to any Hub.");
        return Ok(());
    }
    fs::remove_file(&path)?;
    println!("Removed local Hub binding ({}). You can now re-run `amem machine enroll`.", path.display());
    Ok(())
}

pub async fn enroll(hub: &str, code: &str, allow_insecure_http: bool) -> Result<()> {
    let allow_http = allow_insecure_http || env_allow_insecure_http();
    let hub = hub_url(hub, allow_http)?;
    let path = binding();
    ensure!(!path.exists(), "This data directory is already paired (run `amem machine unbind` first to re-pair)");
    fs::create_dir_all(data_dir())?;
    let sequence_base = Some(Replication::frontier(&db_path())?);
    let identity: MachineSecret = transport()?.post(format!("{hub}/v1/machines/enroll"))
        .json(&json!({ "code": code, "os_type": std::env::consts::OS, "arch": std::env::consts::ARCH }))
        .send().await?.error_for_status()?.json().await?;
    let id = identity.machine_id.clone();
    let body = serde_json::to_vec(&EdgeLink {
        hub,
        identity,
        allow_insecure_http: allow_http,
        sequence_base,
        sending: Default::default(),
    })?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path)?;
    file.write_all(&body)?;
    file.sync_all()?;
    println!("Paired machine {id}. Sync paused. Open amem up, then Personal settings > Projects & sync to review and enable.");
    Ok(())
}

pub(crate) async fn fetch_model_defaults(link: &EdgeLink, config_path: &Path, cfg: &mut AppConfig) -> Result<Vec<&'static str>> {
    let local = if config_path.exists() {
        serde_yaml::from_slice::<serde_yaml::Value>(&fs::read(config_path)?)?
    } else {
        serde_yaml::Value::Null
    };
    if ["llm", "embedding", "reranker"].iter().all(|group| local.get(*group).is_some()) {
        return Ok(Vec::new());
    }
    let url = format!("{}/v1/machines/model-config", link.hub);
    let parsed = Url::parse(&url)?;
    ensure!(parsed.scheme() == "https" || crate::embedding::openai_compat::is_loopback_model_url(&url),
        "Hub model credentials require HTTPS or a loopback Hub");
    let response = transport()?.get(parsed).bearer_auth(&link.identity.machine_key).send().await?;
    if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED) {
        return Ok(Vec::new());
    }
    let mut settings: super::UserModelSettings = response.error_for_status()?.json().await?;
    if local.get("llm").is_some() { settings.llm = None; }
    if local.get("embedding").is_some() { settings.embedding = None; }
    if local.get("reranker").is_some() { settings.reranker = None; }
    let mut supplied = Vec::new();
    macro_rules! isolate {
        ($name:ident) => {
            if settings.$name.is_some() {
                cfg.$name.api_key = None;
                cfg.$name.api_key_env.clear();
                supplied.push(stringify!($name));
            }
        };
    }
    isolate!(llm);
    isolate!(embedding);
    isolate!(reranker);
    super::apply_model_settings(settings, cfg);
    Ok(supplied)
}

pub fn status() -> Result<()> {
    let link = load()?;
    println!("Hub: {}\nMachine: {}", link.hub, link.identity.machine_id);
    if db_path().exists() {
        let replication = Replication::open(&db_path())?;
        if let Ok((pushed, pulled)) = replication.cursors(&link.cursor_key()) {
            println!("Push cursor: {pushed}\nPull cursor: {pulled}");
        }
    }
    Ok(())
}

pub fn setup(link: &EdgeLink) -> Result<(Replication, Arc<AtomicBool>)> {
    let replication = Replication::open(&db_path())?;
    replication.capture(&link.cursor_key(), link.sequence_base)?;
    let enabled = replication.collector_enabled(&link.cursor_key())?;
    Ok((replication, Arc::new(AtomicBool::new(enabled))))
}


async fn check_ota_update(http: &Client, link: &EdgeLink) {
    let platform = format!("{}_{}", std::env::consts::OS, std::env::consts::ARCH);
    let Ok(resp) = http
        .get(format!("{}/v1/releases/latest", link.hub))
        .timeout(Duration::from_secs(10))
        .send()
        .await
    else {
        return;
    };
    let Ok(manifest) = resp.json::<serde_json::Value>().await else {
        return;
    };
    let Some(remote_ver) = manifest.get("version").and_then(|v| v.as_str()) else {
        return;
    };
    if remote_ver.trim().is_empty() || remote_ver == env!("CARGO_PKG_VERSION") {
        return;
    }
    let Some(artifact) = manifest.get("artifacts").and_then(|a| a.get(&platform)) else {
        return;
    };
    let (Some(file), Some(expected_sha)) = (
        artifact.get("file").and_then(|v| v.as_str()),
        artifact.get("sha256").and_then(|v| v.as_str()),
    ) else {
        return;
    };
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    tracing::info!(from = env!("CARGO_PKG_VERSION"), to = remote_ver, "OTA update available; downloading...");
    let Ok(dl) = http
        .get(format!("{}/v1/releases/{file}", link.hub))
        .timeout(Duration::from_secs(120))
        .send()
        .await
    else {
        return;
    };
    let Ok(bytes) = dl.bytes().await else {
        return;
    };
    let actual_sha = {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(&bytes);
        hex::encode(h.finalize())
    };
    if !actual_sha.eq_ignore_ascii_case(expected_sha.trim()) {
        warn!(expected = expected_sha, actual = %actual_sha, "OTA SHA-256 mismatch; aborting update");
        return;
    }
    let new_path = exe_path.with_extension("new");
    let old_path = exe_path.with_extension("old");
    if fs::write(&new_path, &bytes).is_err() {
        return;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&new_path, fs::Permissions::from_mode(0o755));
    }
    let _ = fs::remove_file(&old_path);
    if fs::rename(&exe_path, &old_path).is_err() {
        let _ = fs::remove_file(&new_path);
        return;
    }
    if fs::rename(&new_path, &exe_path).is_err() {
        let _ = fs::rename(&old_path, &exe_path);
        return;
    }
    tracing::info!(version = remote_ver, "OTA binary swapped cleanly; restarting edge daemon...");
    let _ = std::process::Command::new(&exe_path).args(["edge", "start"]).spawn();
    std::process::exit(0);
}

pub async fn sync(
    link: EdgeLink,
    replication: Replication,
    allowed: Arc<AtomicBool>,
    state: AppState,
    enable_ota: bool,
) {
    let http = match transport() {
        Ok(client) => client,
        Err(cause) => {
            warn!(error = %cause, "Unable to initialize Edge sync");
            return;
        }
    };
    let mut ticks = tokio::time::interval(SYNC_INTERVAL);
    let mut ota_ticks: u64 = 0;
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        ota_ticks += 1;
        if enable_ota && (ota_ticks == 6 || ota_ticks % 180 == 0) {
            if let Some(_permit) = link.permit().await { check_ota_update(&http, &link).await; }
        }
        if let Err(cause) = sync_once(&http, &link, &replication, &allowed, &state).await {
            if cause
                .downcast_ref::<reqwest::Error>()
                .and_then(|error| error.status())
                == Some(StatusCode::UNAUTHORIZED)
            {
                allowed.store(state.cfg.collector.enabled, Ordering::Relaxed);
                warn!("Edge credentials revoked or rejected; local daemon remains available");
                break;
            }
            warn!(error = %cause, "Edge sync paused until the next retry");
        }
    }
}

async fn sync_once(
    http: &Client,
    link: &EdgeLink,
    replication: &Replication,
    allowed: &AtomicBool,
    state: &AppState,
) -> Result<()> {
    let Some(permit) = link.permit().await else { return Ok(()) };
    let machine = &link.cursor_key();
    let base = link.sequence_base.unwrap_or(0);
    let key = &link.identity.machine_key;
    let agents: Vec<_> = state
        .cfg
        .collector
        .sources
        .iter()
        .filter(|source| expand_tilde(&source.path).exists())
        .map(|source| source.adapter.as_str())
        .collect();
    let heartbeat: Heartbeat = http
        .post(format!("{}/v1/machines/heartbeat", link.hub))
        .bearer_auth(key)
        .json(&json!({ "agents": agents }))
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    drop(permit);
    replication.set_collector_enabled(machine, heartbeat.collector_enabled)?;
    allowed.store(heartbeat.collector_enabled, Ordering::Relaxed);

    for _ in 0..40 {
        let (pushed, _) = replication.cursors(machine)?;
        ensure!(pushed >= base, "sync cursor belongs to a previous registration");
        let mut pending = replication.outgoing(pushed)?;
        let Some(last) = pending.last().map(|entry| entry.seq) else {
            break;
        };
        for event in &mut pending { event.seq -= base; }
        let Some(_permit) = link.permit().await else { return Ok(()) };
        let ack: PushResult = http
            .post(format!("{}/v1/sync/push", link.hub))
            .bearer_auth(key)
            .json(&pending)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        ensure!(
            ack.acknowledged >= last - base,
            "Hub acknowledged only part of the submitted batch"
        );
        replication.acknowledge(machine, last)?;
    }

    for _ in 0..8 {
        let (_, cursor) = replication.cursors(machine)?;
        let Some(permit) = link.permit().await else { return Ok(()) };
        let page: Page = http
            .get(format!("{}/v1/sync/pull", link.hub))
            .bearer_auth(key)
            .query(&[("since_seq", cursor)])
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        drop(permit);
        if page.cursor <= cursor {
            break;
        }
        if replication.apply_page(machine, &link.identity.machine_id, page)? {
            let mut graph = state
                .graph
                .write()
                .map_err(|_| anyhow::anyhow!("graph lock poisoned"))?;
            *graph = NeuronGraph::from_snapshot(
                state
                    .store
                    .load_graph_snapshot(state.embedder.index())?,
            );
            state
                .telemetry
                .publish("sync", json!({ "direction": "pull" }));
        }
    }
    Ok(())
}
