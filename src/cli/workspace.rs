use crate::config;
use anyhow::{bail, ensure, Context, Result};
use reqwest::Client;
use serde::Deserialize;
use std::fs::{self, OpenOptions, TryLockError};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;

const STARTUP_WAIT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(200);

pub(crate) async fn open(config_path: Option<PathBuf>, port: Option<u16>) -> Result<()> {
    let cfg = config::load_config_from(&config_path.clone().unwrap_or_else(config::config_path))?;
    let port = port.unwrap_or(cfg.daemon.port);
    ensure!(port != 0, "The personal web port must be nonzero.");
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    let origin = format!("http://{address}");
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()?;

    fs::create_dir_all(config::data_dir())?;
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(config::data_dir().join(".open.lock"))?;
    let deadline = Instant::now() + STARTUP_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) => {
                ensure!(
                    Instant::now() < deadline,
                    "Amem is still starting. Try amem open again."
                );
                tokio::time::sleep(POLL_INTERVAL).await;
            }
            Err(error) => return Err(error.into()),
        }
    }

    if TcpStream::connect(address).await.is_ok() {
        ensure!(
            workspace_ready(&client, &origin).await,
            "Port {port} is in use by another workspace or service. Choose a different port with amem open --port."
        );
    } else {
        let mut daemon = start_daemon(config_path.as_deref(), port)?;
        let deadline = Instant::now() + STARTUP_WAIT;
        while !workspace_ready(&client, &origin).await {
            if let Some(status) = daemon.try_wait()? {
                bail!("Amem exited with {status}. Run amem up to see the startup error.");
            }
            ensure!(
                Instant::now() < deadline,
                "Amem is still starting. Open {origin}/ when it is ready."
            );
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }
    drop(lock);
    let url = format!("{origin}/");
    println!("Amem workspace {url}");
    open_browser(&url).with_context(|| format!("Could not launch your browser. Open {url}"))
}

#[derive(Deserialize)]
struct WorkspaceMode {
    mode: String,
    version: Option<String>,
}

async fn workspace_ready(client: &Client, origin: &str) -> bool {
    let Ok(token) = fs::read_to_string(config::token_path()) else {
        return false;
    };
    let Ok(page) = client.get(origin).send().await else {
        return false;
    };
    // Check the public workspace before sending the library token to its mode endpoint.
    if !page.status().is_success()
        || !page
            .text()
            .await
            .is_ok_and(|html| html.contains("<title>Amem</title>"))
    {
        return false;
    }
    let Ok(response) = client
        .get(format!("{origin}/v1/mode"))
        .bearer_auth(token.trim())
        .send()
        .await
    else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    let Ok(workspace) = response.json::<WorkspaceMode>().await else {
        return false;
    };
    if workspace.mode != "personal" {
        return false;
    }
    let installed = env!("AMEM_DISPLAY_VERSION");
    if workspace.version.as_deref() != Some(installed) {
        eprintln!(
            "Amem CLI {installed} is opening an existing workspace at {origin} with a different or unknown version. \
             To use the installed version, finish active work, stop that service and run amem open again."
        );
    }
    true
}

fn start_daemon(config_path: Option<&Path>, port: u16) -> Result<Child> {
    let executable = std::env::current_exe()?;
    #[cfg(windows)]
    let executable = npm_runtime(executable)?;
    let mut command = Command::new(executable);
    if let Some(path) = config_path {
        command.arg("--config").arg(path);
    }
    command.arg("up").arg("--port").arg(port.to_string());
    detach(&mut command);
    command.spawn().context("Could not start Amem")
}

#[cfg(windows)]
fn npm_runtime(executable: PathBuf) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    if std::env::var_os("AMEM_NPM_LAUNCHER").is_none() {
        return Ok(executable);
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut fs::File::open(&executable)?, &mut digest)?;
    let digest = hex::encode(digest.finalize());
    let directory = config::data_dir().join("runtime");
    fs::create_dir_all(&directory)?;
    let target = directory.join(format!(
        "amem-{}-{}.exe",
        env!("AMEM_DISPLAY_VERSION"),
        &digest[..16]
    ));
    if !target.is_file() {
        let temporary = target.with_extension(format!("{}.tmp", ulid::Ulid::new()));
        let result =
            fs::copy(&executable, &temporary).and_then(|_| fs::rename(&temporary, &target));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result?;
    }
    Ok(target)
}

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut command = {
        let root =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()));
        let mut command = Command::new(root.join("System32").join("rundll32.exe"));
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/open");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = Command::new("xdg-open");
    command.arg(url);
    detach(&mut command);
    command.spawn()?;
    Ok(())
}

fn detach(command: &mut Command) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x00000200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
}
