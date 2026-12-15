use anyhow::{bail, Context, Result};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use toml_edit::{value, Array, DocumentMut, Item, Table, TableLike};

const READ_TOOLS: [&str; 7] = [
    "memory_profile",
    "memory_get_prompts",
    "memory_recall",
    "memory_read_wiki",
    "session_peek",
    "session_read",
    "session_organization_status",
];

pub(crate) fn settings_dir() -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::config::expand_tilde("~/.codex"))
}

pub(crate) fn merged_mcp_config(path: &Path, executable: &str) -> Result<Option<String>> {
    let current = match fs::read_to_string(path) {
        Ok(existing) => existing,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => {
            return Err(error).with_context(|| format!("failed to read {}", path.display()))
        }
    };
    let merged = merge_mcp_config(
        current.trim_start_matches('\u{feff}'),
        executable,
        &crate::config::data_dir().to_string_lossy(),
    )
    .with_context(|| format!("cannot configure the Amem MCP server in {}", path.display()))?;
    Ok((merged != current.trim_start_matches('\u{feff}')).then_some(merged))
}

fn merge_mcp_config(text: &str, executable: &str, data_dir: &str) -> Result<String> {
    let mut config = text
        .parse::<DocumentMut>()
        .map_err(|_| anyhow::anyhow!("invalid Codex TOML"))?;
    let servers = child_table(config.as_table_mut(), "mcp_servers")?;
    let is_new = !servers.contains_key("amem");
    let server = child_table(servers, "amem")?;
    if is_new {
        server.insert("command", value(executable));
        let mut args = Array::new();
        args.push("mcp");
        server.insert("args", value(args));
        child_table(server, "env")?.insert("AMEM_DATA_DIR", value(data_dir));
    } else {
        let command = server
            .get("command")
            .and_then(Item::as_str)
            .and_then(|command| command.rsplit(['/', '\\']).next())
            .map(str::to_ascii_lowercase);
        let mcp_command = server
            .get("args")
            .and_then(Item::as_array)
            .and_then(|args| args.iter().last())
            .and_then(toml_edit::Value::as_str)
            == Some("mcp");
        if server.contains_key("url")
            || !mcp_command
            || !matches!(
                command.as_deref(),
                Some("amem" | "amem.exe" | "amem-remote-extraction.exe")
            )
        {
            bail!("the amem server name is already assigned to a different command");
        }
    }
    let tools = child_table(server, "tools")?;
    for tool in READ_TOOLS {
        let settings = child_table(tools, tool)?;
        if !settings.contains_key("approval_mode") {
            settings.insert("approval_mode", value("approve"));
        }
    }
    Ok(config.to_string())
}

fn child_table<'a>(parent: &'a mut dyn TableLike, name: &str) -> Result<&'a mut dyn TableLike> {
    if !parent.contains_key(name) {
        let mut table = Table::new();
        table.set_implicit(true);
        parent.insert(name, Item::Table(table));
    }
    parent
        .get_mut(name)
        .and_then(Item::as_table_like_mut)
        .with_context(|| format!("{name} must be a TOML table"))
}

pub(crate) fn write_config(path: &Path, text: &str) -> Result<()> {
    let dest = if path.exists() {
        path.canonicalize()?
    } else {
        path.to_path_buf()
    };
    let parent = dest.parent().context("configuration path has no parent")?;
    fs::create_dir_all(parent)?;
    let temporary = parent.join(format!(".amem-config-{}.tmp", ulid::Ulid::new()));
    let result = (|| -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        if let Ok(existing) = fs::metadata(&dest) {
            file.set_permissions(existing.permissions())?;
        }
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, &dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.with_context(|| format!("failed to save {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{merge_mcp_config, DocumentMut, READ_TOOLS};

    #[test]
    fn installer_approves_only_read_tools_and_preserves_existing_policy() {
        let current = r#"# Keep my comment
[mcp_servers.amem]
command = "D:/Amem/amem.exe"
args = ["mcp"]

[mcp_servers.amem.tools.memory_recall]
approval_mode = "prompt"

[mcp_servers.amem.tools.memory_remember]
approval_mode = "writes"
"#;
        let once = merge_mcp_config(current, "new-amem", "elsewhere").unwrap();
        let twice = merge_mcp_config(&once, "new-amem", "elsewhere").unwrap();
        assert_eq!(twice, once);
        assert!(once.contains("# Keep my comment"));
        let toml: DocumentMut = once.parse().unwrap();
        let server = &toml["mcp_servers"]["amem"];
        let tools = &server["tools"];
        assert_eq!(server["command"].as_str(), Some("D:/Amem/amem.exe"));
        assert_eq!(
            tools["memory_recall"]["approval_mode"].as_str(),
            Some("prompt")
        );
        assert_eq!(
            tools["memory_remember"]["approval_mode"].as_str(),
            Some("writes")
        );
        assert_eq!(
            tools["memory_read_wiki"]["approval_mode"].as_str(),
            Some("approve")
        );
        assert_eq!(
            tools["session_peek"]["approval_mode"].as_str(),
            Some("approve")
        );
        assert!(tools.get("memory_reinforce").is_none());
    }

    #[test]
    fn new_install_registers_amem_and_leaves_a_different_server_untrusted() {
        let written = merge_mcp_config("", "/opt/amem", "/tmp/dataset").unwrap();
        let config: DocumentMut = written.parse().unwrap();
        let server = &config["mcp_servers"]["amem"];
        assert_eq!(server["command"].as_str(), Some("/opt/amem"));
        assert_eq!(
            server["env"]["AMEM_DATA_DIR"].as_str(),
            Some("/tmp/dataset")
        );
        for tool in READ_TOOLS {
            assert_eq!(
                server["tools"][tool]["approval_mode"].as_str(),
                Some("approve")
            );
        }
        assert!(merge_mcp_config(
            "[mcp_servers.amem]\nurl='https://other.example/mcp'\n",
            "/opt/amem",
            ""
        )
        .is_err());
    }
}
