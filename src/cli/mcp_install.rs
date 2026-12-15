use super::codex_install;
use crate::config;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::io::ErrorKind;
use std::path::{self, Path, PathBuf};
use toml_edit::{value, Array, DocumentMut, InlineTable, Item};

const SERVER: &str = "amem-personal";
const LIBRARY: &str = "AMEM_PERSONAL_DATA_DIR";

#[derive(Clone, Copy, clap::ValueEnum)]
pub(crate) enum Agent {
    Codex,
    ClaudeCode,
    Cursor,
    GeminiCli,
    Antigravity,
    Workbuddy,
    Cline,
    RooCode,
    Trae,
    All,
}

impl Agent {
    const SUPPORTED: [Self; 9] = [
        Self::Codex,
        Self::ClaudeCode,
        Self::Cursor,
        Self::GeminiCli,
        Self::Antigravity,
        Self::Workbuddy,
        Self::Cline,
        Self::RooCode,
        Self::Trae,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
            Self::GeminiCli => "Gemini CLI",
            Self::Antigravity => "Antigravity",
            Self::Workbuddy => "WorkBuddy",
            Self::Cline => "Cline",
            Self::RooCode => "Roo Code",
            Self::Trae => "TRAE",
            Self::All => unreachable!(),
        }
    }

    fn destination(self, home: &Path) -> PathBuf {
        let app_data = || {
            #[cfg(windows)]
            {
                std::env::var_os("APPDATA")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join("AppData/Roaming"))
            }
            #[cfg(target_os = "macos")]
            {
                home.join("Library/Application Support")
            }
            #[cfg(not(any(windows, target_os = "macos")))]
            {
                std::env::var_os("XDG_CONFIG_HOME")
                    .map(PathBuf::from)
                    .filter(|path| path.is_absolute())
                    .unwrap_or_else(|| home.join(".config"))
            }
        };
        match self {
            Self::Codex => codex_install::settings_dir().join("config.toml"),
            Self::ClaudeCode => home.join(".claude.json"),
            Self::Cursor => home.join(".cursor").join("mcp.json"),
            Self::Antigravity => {
                let current = home.join(".gemini/config/mcp_config.json");
                let legacy = home.join(".gemini/antigravity/mcp_config.json");
                if !current.exists() && legacy.exists() {
                    legacy
                } else {
                    current
                }
            }
            Self::Workbuddy => home.join(".workbuddy/mcp.json"),
            Self::Cline => app_data().join(
                "Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json",
            ),
            Self::RooCode => app_data().join(
                "Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json",
            ),
            Self::Trae => {
                let base = app_data();
                let paths = ["Trae", "Trae CN", "TRAE SOLO", "TRAE SOLO CN"]
                    .map(|dir| base.join(dir).join("User/mcp.json"));
                paths
                    .iter()
                    .find(|p| p.is_file())
                    .or_else(|| paths.iter().find(|p| p.parent().is_some_and(Path::is_dir)))
                    .unwrap_or(&paths[0])
                    .clone()
            }
            Self::GeminiCli => home.join(".gemini").join("settings.json"),
            Self::All => unreachable!(),
        }
    }

    fn detected(self, file: &Path, home: &Path) -> bool {
        file.exists()
            || match self {
                Self::ClaudeCode => home.join(".claude").is_dir(),
                Self::Cline | Self::RooCode => file
                    .parent()
                    .and_then(Path::parent)
                    .is_some_and(Path::is_dir),
                _ => file.parent().is_some_and(Path::is_dir),
            }
    }
}

struct Launch {
    executable: String,
    args: Vec<String>,
    library: Option<String>,
}

fn launch(
    config_file: Option<&Path>,
    data_dir: Option<&Path>,
    port: Option<u16>,
    compact: bool,
) -> Result<Launch> {
    let executable = std::env::current_exe().context("Find the running Amem executable")?;
    let mut args = Vec::new();
    if let Some(file) = config_file {
        args.push("--config".to_owned());
        args.push(path_text(&path::absolute(file)?)?);
    }
    args.push("mcp".to_owned());
    if compact {
        args.push("--compact".into());
    }
    if let Some(port) = port {
        args.extend(["--port".into(), port.to_string()]);
    }
    let custom_home = ["AMEM_PERSONAL_DATA_DIR", "AMEM_PERSONAL_HOME"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    let library = data_dir
        .map(Path::to_path_buf)
        .or_else(|| custom_home.then(config::data_dir))
        .map(|dir| {
            path::absolute(dir)
                .map_err(anyhow::Error::from)
                .and_then(|dir| path_text(&dir))
        })
        .transpose()?;
    Ok(Launch {
        executable: path_text(&executable)?,
        args,
        library,
    })
}

pub(crate) fn snippet(
    config_file: Option<&Path>,
    data_dir: Option<&Path>,
    port: Option<u16>,
    compact: bool,
) -> Result<Value> {
    let setup = launch(config_file, data_dir, port, compact)?;
    let mut entry = json!({"command":setup.executable, "args":setup.args});
    if let Some(dir) = setup.library {
        entry["env"] = json!({(LIBRARY):dir});
    }
    Ok(json!({"mcpServers":{(SERVER):entry}}))
}

#[derive(Debug)]
struct DifferentServer;
impl std::fmt::Display for DifferentServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "A different '{SERVER}' already exists. Review that entry before installing."
        )
    }
}
impl std::error::Error for DifferentServer {}

pub(crate) fn install(
    agent: Agent,
    dry_run: bool,
    config_file: Option<&Path>,
    data_dir: Option<&Path>,
    port: Option<u16>,
    compact: bool,
    print_json: bool,
) -> Result<()> {
    if print_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&snippet(config_file, data_dir, port, compact)?)?
        );
        return Ok(());
    }
    let home = config::home_dir();
    let launch = launch(config_file, data_dir, port, compact)?;
    let agents: &[Agent] = match agent {
        Agent::All => &Agent::SUPPORTED,
        _ => std::slice::from_ref(&agent),
    };

    let mut attempted = false;
    let mut errors = Vec::new();
    for &target in agents {
        let file = target.destination(&home);
        if matches!(agent, Agent::All) && !target.detected(&file, &home) {
            continue;
        }
        attempted = true;
        match install_at(target, &file, &launch, dry_run) {
            Ok(changed) => {
                let action = match (changed, dry_run) {
                    (true, true) => "Would configure",
                    (true, false) => "Configured",
                    (false, _) => "Already configured",
                };
                println!("{action} {} in {}", target.label(), file.display());
            }
            Err(cause) if matches!(agent, Agent::All) && cause.is::<DifferentServer>() => {
                eprintln!("Skipped {} in {} · {cause}", target.label(), file.display());
            }
            Err(cause) => errors.push(format!("{} · {} · {cause}", target.label(), file.display())),
        }
    }
    ensure!(
        attempted,
        "No supported Agent settings detected. Choose a target with amem install-mcp --help."
    );
    if !errors.is_empty() {
        bail!("{}", errors.join("\n"));
    }
    if !dry_run {
        println!(
            "Reconnect amem-personal or reopen the Agent, then check session_peek in a new chat."
        );
    }
    Ok(())
}

// The browser can select a known client, never an arbitrary file or command.
pub(crate) fn detected_clients() -> Value {
    let home = config::home_dir();
    let mut files = serde_json::Map::new();
    for agent in Agent::SUPPORTED {
        let file = agent.destination(&home);
        if agent.detected(&file, &home) {
            if let Some(name) = clap::ValueEnum::to_possible_value(&agent) {
                files.insert(name.get_name().to_owned(), json!(file));
            }
        }
    }
    Value::Object(files)
}

pub(crate) fn connect_client(
    name: &str,
    compact: bool,
    expected: &Path,
    config_file: Option<&Path>,
    port: u16,
) -> Result<bool> {
    let agent = <Agent as clap::ValueEnum>::from_str(name, false).map_err(anyhow::Error::msg)?;
    ensure!(!matches!(agent, Agent::All), "Select a single client");
    let home = config::home_dir();
    let file = agent.destination(&home);
    ensure!(
        file == expected && agent.detected(&file, &home),
        "Recheck the client location"
    );
    let launch = launch(config_file, Some(&config::data_dir()), Some(port), compact)?;
    install_at(agent, &file, &launch, false)
}

pub(crate) fn guide_command(config_file: Option<&Path>, port: u16) -> Option<String> {
    let executable = std::env::current_exe().ok()?;
    let dir = path::absolute(config::data_dir()).ok()?;
    // The Windows guide targets PowerShell; Unix users can paste into their usual shell.
    let quote = |path: &Path| -> Option<String> {
        let path = path.to_str()?;
        if cfg!(windows) {
            Some(format!(
                "'{}'",
                path.replace('\'', "''")
                    .replace('‘', "‘‘")
                    .replace('’', "’’")
            ))
        } else {
            Some(format!("'{}'", path.replace('\'', "'\\''")))
        }
    };
    let mut parts = Vec::new();
    if cfg!(windows) {
        parts.push("&".into());
    }
    parts.push(quote(&executable)?);
    if let Some(file) = config_file {
        parts.push("--config".into());
        parts.push(quote(&path::absolute(file).ok()?)?);
    }
    parts.extend([
        "install-mcp".into(),
        "all".into(),
        "--port".into(),
        port.to_string(),
        "--data-dir".into(),
        quote(&dir)?,
    ]);
    Some(parts.join(" "))
}

fn path_text(path: &Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .context("The path must be valid Unicode")
}

fn install_at(agent: Agent, path: &Path, launch: &Launch, dry_run: bool) -> Result<bool> {
    let read = || match fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error).context("Read the existing Agent settings"),
    };
    let original = read()?;
    let parsed = original.trim_start_matches('\u{feff}');
    let merged = match agent {
        Agent::Codex => add_toml(parsed, launch),
        _ => add_json(parsed, launch),
    }?;
    if let Some(next) = merged {
        if !dry_run {
            ensure!(
                read()? == original,
                "Agent settings changed during installation. Try again."
            );
            codex_install::write_config(path, &next)?;
        }
        return Ok(true);
    }
    Ok(false)
}

fn same_installation(command: Option<&str>, library: Option<&str>, launch: &Launch) -> bool {
    let Some(command) = command else {
        return false;
    };
    if library.is_none() && launch.library.is_none() {
        return command == launch.executable;
    }
    let (Some(library), Some(requested)) = (library, launch.library.as_deref()) else {
        return false;
    };
    let command = Path::new(command);
    let current = Path::new(&launch.executable);
    let existing_name = command
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    command.is_absolute()
        && existing_name.to_ascii_lowercase().starts_with("amem")
        && command.parent() == current.parent()
        && Path::new(library) == Path::new(requested)
}

fn add_toml(source: &str, launch: &Launch) -> Result<Option<String>> {
    let mut config = source
        .parse::<DocumentMut>()
        .map_err(|_| anyhow::anyhow!("Invalid Codex TOML"))?;
    let servers = config["mcp_servers"]
        .or_insert(Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .context("mcp_servers must be a TOML table")?;

    for name in ["amem", SERVER] {
        let Some(entry) = servers.get(name).and_then(Item::as_table_like) else {
            continue;
        };
        let command = entry.get("command").and_then(Item::as_str);
        let args_match = entry
            .get("args")
            .and_then(Item::as_array)
            .is_some_and(|args| {
                args.iter()
                    .map(toml_edit::Value::as_str)
                    .eq(launch.args.iter().map(|arg| Some(arg.as_str())))
            });
        let library = entry
            .get("env")
            .and_then(Item::as_table_like)
            .and_then(|env| env.get(LIBRARY))
            .and_then(Item::as_str);
        if command == Some(launch.executable.as_str())
            && args_match
            && library == launch.library.as_deref()
            && !entry.contains_key("url")
        {
            return Ok(None);
        }
    }
    let mut args = Array::new();
    for arg in &launch.args {
        args.push(arg.as_str());
    }
    if let Some(existing) = servers.get_mut(SERVER) {
        let settings = existing
            .as_table_like_mut()
            .context("amem-personal must be a TOML table")?;
        let detected_library = settings
            .get("env")
            .and_then(Item::as_table_like)
            .and_then(|env| env.get(LIBRARY))
            .and_then(Item::as_str);
        ensure!(
            !settings.contains_key("url")
                && settings
                    .get("args")
                    .and_then(Item::as_array)
                    .is_some_and(|args| args.iter().any(|arg| arg.as_str() == Some("mcp")))
                && same_installation(
                    settings.get("command").and_then(Item::as_str),
                    detected_library,
                    launch
                ),
            DifferentServer
        );
        settings.insert("command", value(launch.executable.as_str()));
        settings.insert("args", value(args));
    } else {
        let mut server = toml_edit::Table::new();
        server.insert("command", value(launch.executable.as_str()));
        server.insert("args", value(args));
        if let Some(library) = &launch.library {
            let mut env = InlineTable::new();
            env.insert(LIBRARY, library.as_str().into());
            server.insert("env", value(env));
        }
        servers.insert(SERVER, Item::Table(server));
    }
    Ok(Some(config.to_string()))
}

fn add_json(source: &str, launch: &Launch) -> Result<Option<String>> {
    let mut config: Value = if source.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(source).context("Read Agent settings as JSON")?
    };
    let root = config
        .as_object_mut()
        .context("Agent settings must be a JSON object")?;
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("mcpServers must be a JSON object")?;
    let args = json!(launch.args);
    for name in ["amem", SERVER] {
        let Some(entry) = servers.get(name) else {
            continue;
        };
        if entry["command"].as_str() == Some(launch.executable.as_str())
            && entry["args"] == args
            && entry["env"][LIBRARY].as_str() == launch.library.as_deref()
            && entry.get("url").is_none()
            && matches!(entry["type"].as_str(), None | Some("stdio"))
        {
            return Ok(None);
        }
    }
    if let Some(existing) = servers.get_mut(SERVER) {
        ensure!(
            existing.get("url").is_none()
                && matches!(existing["type"].as_str(), None | Some("stdio"))
                && existing["args"]
                    .as_array()
                    .is_some_and(|args| args.iter().any(|arg| arg == "mcp"))
                && same_installation(
                    existing["command"].as_str(),
                    existing["env"][LIBRARY].as_str(),
                    launch
                ),
            DifferentServer
        );
        existing["command"] = json!(launch.executable);
        existing["args"] = args;
    } else {
        let mut entry = json!({ "command": launch.executable, "args": launch.args });
        if let Some(library) = &launch.library {
            entry["env"] = json!({ (LIBRARY): library });
        }
        servers.insert(SERVER.into(), entry);
    }
    Ok(Some(serde_json::to_string_pretty(&config)? + "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_each_agents_shape_and_keeps_existing_servers() {
        let launch = Launch {
            executable: if cfg!(windows) {
                "C:/My Programs/Amem/amem.exe"
            } else {
                "/opt/Amem/amem"
            }
            .into(),
            args: vec!["mcp".into(), "--port".into(), "47329".into()],
            library: Some("D:/My Amem".into()),
        };
        let toml = "# Keep user comments\n[mcp_servers.other]\nurl = 'https://example.test/mcp'\n";
        let merged = add_toml(toml, &launch).unwrap().unwrap();
        assert!(merged.contains("# Keep user comments"));
        assert_eq!(add_toml(&merged, &launch).unwrap(), None);
        let doc: DocumentMut = merged.parse().unwrap();
        assert_eq!(
            doc["mcp_servers"][SERVER]["env"][LIBRARY].as_str(),
            Some("D:/My Amem")
        );
        assert_eq!(
            doc["mcp_servers"]["other"]["url"].as_str(),
            Some("https://example.test/mcp")
        );

        let preset =
            r#"{"theme":"system","mcpServers":{"other":{"url":"https://example.test/mcp"}}}"#;
        let merged = add_json(preset, &launch).unwrap().unwrap();
        assert_eq!(add_json(&merged, &launch).unwrap(), None);
        let config: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(config["theme"], "system");
        assert_eq!(config["mcpServers"][SERVER]["args"], json!(launch.args));
        assert_eq!(
            config["mcpServers"]["other"]["url"],
            "https://example.test/mcp"
        );
        let old = if cfg!(windows) {
            "C:/My Programs/Amem/amem-preview.exe"
        } else {
            "/opt/Amem/amem-preview"
        };
        let same_library = format!("[mcp_servers.amem-personal]\ncommand={old:?}\nargs=['mcp']\nenabled=false\nenv={{AMEM_PERSONAL_DATA_DIR='D:/My Amem',KEEP='1'}}\n");
        let updated = add_toml(&same_library, &launch).unwrap().unwrap();
        let restored: DocumentMut = updated.parse().unwrap();
        assert_eq!(
            restored["mcp_servers"][SERVER]["enabled"].as_bool(),
            Some(false)
        );
        assert_eq!(
            restored["mcp_servers"][SERVER]["env"]["KEEP"].as_str(),
            Some("1")
        );
        assert!(add_toml(
            "[mcp_servers.amem-personal]\nurl='https://example.test/mcp'\n",
            &launch
        )
        .is_err());
        assert!(add_json(
            r#"{"mcpServers":{"amem-personal":{"url":"https://example.test/mcp"}}}"#,
            &launch
        )
        .is_err());
    }

    #[test]
    fn presets_and_client_paths_never_replace_other_servers() {
        let root = std::env::temp_dir().join(format!("amem-test-{}", ulid::Ulid::new()));
        let launch = Launch {
            executable: std::env::current_exe()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
            args: vec!["mcp".into(), "--compact".into()],
            library: Some(root.to_string_lossy().into_owned()),
        };
        assert_eq!(Agent::SUPPORTED.len(), 9);
        assert_eq!(
            Agent::Workbuddy.destination(&root),
            root.join(".workbuddy/mcp.json")
        );
        assert_eq!(
            Agent::Antigravity.destination(&root),
            root.join(".gemini/config/mcp_config.json")
        );
        for agent in Agent::SUPPORTED {
            let toml = matches!(agent, Agent::Codex);
            let source = if toml {
                "[mcp_servers.amem-personal]\nurl='https://example.invalid'\n"
            } else {
                r#"{"mcpServers":{"amem-personal":{"command":"other"}}}"#
            };
            let path = root.join("client");
            fs::create_dir_all(&root).unwrap();
            fs::write(&path, source).unwrap();
            let conflict = install_at(agent, &path, &launch, false).unwrap_err();
            assert!(conflict.is::<DifferentServer>());
            assert_eq!(fs::read_to_string(&path).unwrap(), source);
            fs::write(&path, "").unwrap();
            assert!(install_at(agent, &path, &launch, false).unwrap());
            assert!(!install_at(agent, &path, &launch, false).unwrap());
            assert!(fs::read_to_string(&path).unwrap().contains("--compact"));
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn dry_run_and_invalid_files_never_write() {
        let path =
            std::env::temp_dir().join(format!("amem-mcp-install-{}.json", ulid::Ulid::new()));
        let launch = Launch {
            executable: "/opt/amem".into(),
            args: vec!["mcp".into()],
            library: None,
        };
        assert!(install_at(Agent::Cursor, &path, &launch, true).unwrap());
        assert!(!path.exists());
        fs::write(&path, "{ not json").unwrap();
        assert!(install_at(Agent::Cursor, &path, &launch, false).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        fs::remove_file(&path).unwrap();
    }
}
