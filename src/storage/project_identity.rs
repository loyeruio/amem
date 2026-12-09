use crate::config::sha256_hex;
use reqwest::Url;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

pub(crate) fn recall_repo_fingerprint(workspace: &str) -> Option<String> {
    const CACHE_LIMIT: usize = 128;
    type Fingerprints = HashMap<PathBuf, (String, String)>;
    static CACHE: OnceLock<Mutex<Fingerprints>> = OnceLock::new();

    let directory = Path::new(workspace);
    let config = directory.join(".git").join("config");
    // Linked worktrees and environment-selected repositories continue through Git.
    let ordinary = config.metadata().is_ok_and(|file| file.is_file() && file.len() <= 64 * 1024)
        && ["GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_CONFIG", "GIT_CONFIG_COUNT"]
            .iter().all(|key| std::env::var_os(key).is_none());
    if !ordinary {
        return repo_fingerprint(workspace);
    }
    let Ok(content) = std::fs::read_to_string(&config) else {
        return repo_fingerprint(workspace);
    };
    let digest = sha256_hex(&content);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().ok().and_then(|entries| {
        entries.get(directory).filter(|(stamp, _)| stamp == &digest).map(|(_, identity)| identity.clone())
    }) {
        return Some(hit);
    }
    let identity = repo_fingerprint(workspace)?;
    let directory_identity = directory.file_name().and_then(|name| name.to_str())
        .map(|name| sha256_hex(&format!("directory/{}", name.to_lowercase()))[..16].to_owned());
    // Retry Git when it failed or found no remote instead of caching its directory fallback.
    if directory_identity.as_deref() != Some(&identity) {
        if let Ok(mut entries) = cache.lock() {
            if entries.len() >= CACHE_LIMIT {
                entries.clear();
            }
            entries.insert(directory.to_owned(), (digest, identity.clone()));
        }
    }
    Some(identity)
}

pub fn repo_fingerprint(workspace: &str) -> Option<String> {
    let directory = Path::new(workspace);
    if !directory.is_dir() {
        return None;
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["config", "--local", "--get", "remote.origin.url"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok();
    let identity = if let Some(found) = output.filter(|result| result.status.success()) {
        normalize_remote(std::str::from_utf8(&found.stdout).ok()?.trim())?
    } else {
        format!(
            "directory/{}",
            directory.file_name()?.to_str()?.to_lowercase()
        )
    };
    Some(sha256_hex(&identity)[..16].to_owned())
}

fn normalize_remote(input: &str) -> Option<String> {
    let (host, path) = if input.contains("://") {
        let url = Url::parse(input).ok()?;
        if !matches!(url.scheme(), "http" | "https" | "ssh" | "git" | "git+ssh") {
            return None;
        }
        let host = url.host_str()?;
        let host = match url.port() {
            Some(port)
                if !matches!(
                    (url.scheme(), port),
                    ("ssh" | "git+ssh", 22) | ("git", 9418)
                ) =>
            {
                format!("{host}:{port}")
            }
            _ => host.to_owned(),
        };
        (host, url.path().to_owned())
    } else {
        let (host, path) = input.split_once(':')?;
        let host = host.rsplit('@').next()?;
        if host.contains(['/', '\\']) || host.len() < 2 || path.contains('\\') {
            return None;
        }
        (host.to_owned(), path.to_owned())
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if host.is_empty() || path.is_empty() {
        return None;
    }
    Some(format!("{}/{path}", host.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::{normalize_remote, recall_repo_fingerprint};

    #[test]
    fn normalizes_https_ssh_and_scp_clone_urls() {
        let remote = Some("github.com/team/amem".to_owned());
        for address in [
            "https://github.com/team/amem.git",
            "https://user@github.com/team/amem/",
            "ssh://git@github.com:22/team/amem.git",
            "git@github.com:team/amem.git",
        ] {
            assert_eq!(normalize_remote(address), remote);
        }
        assert_eq!(normalize_remote("file:///projects/amem"), None);
        assert_eq!(normalize_remote("E:\\Projects\\amem"), None);
    }

    #[test]
    fn recall_observes_an_origin_change_in_the_same_directory() {
        use std::{fs, process::Command};

        let directory = std::env::temp_dir().join(format!("amem-repo-{}", ulid::Ulid::new()));
        let result = Command::new("git").args(["init", "--quiet"]).arg(&directory).status();
        if result.as_ref().is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound) {
            return;
        }
        assert!(result.unwrap().success());
        let config = directory.join(".git/config");
        let original = fs::read_to_string(&config).unwrap();
        let get_identity = |project| {
            fs::write(&config, format!("{original}\n[remote \"origin\"]\n\turl = https://example.org/team/{project}.git\n")).unwrap();
            recall_repo_fingerprint(directory.to_str().unwrap()).unwrap()
        };
        let first = get_identity("one");
        let second = get_identity("two");
        fs::remove_dir_all(directory).unwrap();
        assert_ne!(first, second);
    }
}
