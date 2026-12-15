use crate::config::sha256_hex;
use reqwest::Url;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use crate::config::workspace_hash;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Serialize, Deserialize, Default)]
pub(crate) struct Project {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub paths: Vec<String>,
}

pub(crate) fn validate_projects(
    mut projects: Vec<Project>,
    old: &[Project],
) -> Result<Vec<Project>> {
    ensure!(projects.len() <= 128, "too many projects");
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut roots = HashSet::new();
    for item in &mut projects {
        item.name = item.name.trim().to_owned();
        ensure!(
            !item.name.is_empty()
                && item.name.chars().count() <= 64
                && !item.name.chars().any(char::is_control)
                && names.insert(item.name.to_lowercase()),
            "invalid name"
        );
        if item.id.is_empty() {
            item.id = ulid::Ulid::new().to_string();
        } else {
            ensure!(old.iter().any(|p| p.id == item.id), "unknown project");
        }
        ensure!(
            ids.insert(item.id.clone()) && (1..=16).contains(&item.paths.len()),
            "invalid project"
        );
        for root in &mut item.paths {
            *root = root.trim().to_owned();
            let path = Path::new(root);
            ensure!(
                path.is_absolute()
                    && path.parent().is_some()
                    && root.len() <= 4096
                    && !root.chars().any(char::is_control),
                "invalid path"
            );
            ensure!(
                old.iter().any(|p| p.paths.contains(root))
                    || path.is_dir() && path.canonicalize()?.parent().is_some(),
                "missing directory"
            );
            ensure!(
                roots.insert(workspace_hash(Some(root)).unwrap()),
                "duplicate root"
            );
        }
    }
    Ok(projects)
}

// Resolve once per library load. IDs and raw paths stay local and never replace
// stored evidence, so removing a mapping doesn't require rewriting history.
#[derive(Default)]
pub(crate) struct ProjectIndex {
    groups: Vec<Project>,
    by_hash: HashMap<String, usize>,
}

impl ProjectIndex {
    pub fn new(groups: Vec<Project>) -> Self {
        let mut by_hash = HashMap::new();
        for (index, group) in groups.iter().enumerate() {
            for path in &group.paths {
                if let Some(key) = workspace_hash(Some(path)) {
                    // A restored drive or symlink may now point into another group.
                    by_hash
                        .entry(key)
                        .and_modify(|i| *i = usize::MAX)
                        .or_insert(index);
                }
            }
        }
        Self { groups, by_hash }
    }

    pub(crate) fn named(&self, name: &str) -> Option<&Project> {
        self.groups.iter().find(|p| {
            p.name.eq_ignore_ascii_case(name) || name.strip_prefix("local:") == Some(&p.id)
        })
    }

    pub fn group(&self, hash: &str) -> Option<&Project> {
        self.groups.get(*self.by_hash.get(hash)?)
    }

    pub fn scope(&self, path: Option<&str>) -> ProjectScope {
        let mut scope = ProjectScope::default();
        if let Some(key) = workspace_hash(path) {
            let group = self.group(&key);
            scope.add(path.unwrap(), key);
            if let Some(group) = group {
                for other in &group.paths {
                    if let Some(hash) = workspace_hash(Some(other)) {
                        if self.group(&hash).is_some_and(|p| p.id == group.id) {
                            scope.add(other, hash);
                        }
                    }
                }
            }
        }
        scope
    }
}

/// Windows canonicalization adds a verbatim prefix while a directory
/// exists. Reconstruct that exact key only for a missing absolute drive
/// path. Callers also check the original stored spelling and local source.
pub(crate) fn missing_directory_key(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if !cfg!(windows)
        || !bytes.first().is_some_and(u8::is_ascii_alphabetic)
        || bytes.get(1..3) != Some(b":\\")
        || path[3..]
            .split('\\')
            .any(|part| matches!(part, "" | "." | "..") || part.contains(['/', ':']))
        || !matches!(Path::new(path).try_exists(), Ok(false))
    {
        return None;
    }
    Some(sha256_hex(&format!(r"\\?\{path}"))[..16].to_owned())
}

#[derive(Clone, Default)]
pub(crate) struct ProjectScope {
    pub paths: Vec<String>,
    pub hashes: Vec<String>,
    history: Vec<String>,
}

impl ProjectScope {
    fn add(&mut self, path: &str, hash: String) {
        if !self.hashes.contains(&hash) {
            self.hashes.push(hash);
            self.paths.push(path.to_owned());
        }
        let digest = sha256_hex(&path.replace('\\', "/").to_lowercase());
        self.history.push(format!("history/{}-", &digest[..14]));
    }

    pub fn with_remotes(mut self) -> Self {
        for path in &self.paths {
            if let Some(remote) = recall_repo_fingerprint(path) {
                let key = format!("repo:{remote}");
                if !self.hashes.contains(&key) {
                    self.hashes.push(key);
                }
            }
        }
        self
    }

    pub fn contains(&self, hash: Option<&str>) -> bool {
        hash.is_some_and(|key| self.hashes.iter().any(|v| v == key))
    }

    pub fn allows_path(&self, path: Option<&str>) -> bool {
        self.hashes.is_empty() || self.contains(workspace_hash(path).as_deref())
    }

    pub fn wiki(&self, slug: &str, scope: &str, hash: Option<&str>) -> bool {
        if slug.starts_with("history/") {
            return self.history.iter().any(|prefix| slug.starts_with(prefix))
                && hash.is_none_or(|key| self.contains(Some(key)));
        }
        scope != "project" || self.contains(hash)
    }
}

// Only use a config file to invalidate a cached result. Git still decides
// which remote (if any) owns a directory. Non-repositories need no child process.
fn origin_config(directory: &Path) -> Result<Option<PathBuf>, ()> {
    for parent in directory.ancestors() {
        let dot = parent.join(".git");
        if dot.try_exists().map_err(|_| ())? {
            if dot.is_dir() {
                return Ok(Some(dot.join("config")));
            }
            // Standard linked worktree. Defer unusual layouts to Git.
            let metadata = dot.metadata().map_err(|_| ())?;
            if !metadata.is_file() || metadata.len() > 4096 {
                return Err(());
            }
            let pointer = std::fs::read_to_string(dot).map_err(|_| ())?;
            let admin = parent.join(pointer.trim_end().strip_prefix("gitdir: ").ok_or(())?);
            let worktrees = admin.parent().ok_or(())?;
            let common = admin.join("commondir");
            if !worktrees.ends_with("worktrees")
                || !common
                    .metadata()
                    .is_ok_and(|file| file.is_file() && file.len() <= 64)
                || !admin.join("HEAD").is_file()
                || std::fs::read_to_string(common).map_err(|_| ())?.trim() != "../.."
            {
                return Err(());
            }
            return Ok(Some(worktrees.parent().ok_or(())?.join("config")));
        }
        if parent.join("HEAD").is_file() && parent.join("objects").is_dir() {
            return Err(()); // bare repository
        }
    }
    Ok(None)
}

// Desktop clients may inject HTTP and credential helpers for every Git command.
// They do not select the repository or change the stored remote.origin.url.
fn has_repository_overrides() -> bool {
    let Some(count) = std::env::var_os("GIT_CONFIG_COUNT") else {
        return false;
    };
    let Some(count) = count.to_str().and_then(|s| s.parse::<usize>().ok()) else {
        return true;
    };
    count > 128
        || (0..count).any(|n| {
            let Ok(key) = std::env::var(format!("GIT_CONFIG_KEY_{n}")) else {
                return true;
            };
            let section = key.split('.').next().unwrap_or_default();
            !section.eq_ignore_ascii_case("credential") && !section.eq_ignore_ascii_case("http")
        })
}

pub(crate) fn recall_repo_fingerprint(workspace: &str) -> Option<String> {
    const CACHE_LIMIT: usize = 128;
    type Fingerprints = HashMap<PathBuf, (String, Option<String>)>;
    static CACHE: OnceLock<Mutex<Fingerprints>> = OnceLock::new();

    let directory = Path::new(workspace);
    if !directory.is_dir() {
        return None;
    }
    if ["GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE", "GIT_CONFIG"]
        .iter()
        .any(|key| std::env::var_os(key).is_some())
        || has_repository_overrides()
    {
        return repo_fingerprint(workspace);
    }
    let canonical = directory.canonicalize().ok()?;
    let config = match origin_config(&canonical) {
        Ok(config) => config?,
        Err(()) => return repo_fingerprint(workspace),
    };
    if !config
        .metadata()
        .is_ok_and(|file| file.is_file() && file.len() <= 64 * 1024)
    {
        return repo_fingerprint(workspace);
    }
    let Ok(content) = std::fs::read_to_string(&config) else {
        return repo_fingerprint(workspace);
    };
    if content.to_ascii_lowercase().contains("[include") {
        return repo_fingerprint(workspace);
    }
    let digest = sha256_hex(&content);
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().ok().and_then(|entries| {
        entries
            .get(&canonical)
            .filter(|(stamp, _)| stamp == &digest)
            .map(|(_, identity)| identity.clone())
    }) {
        return hit;
    }
    let identity = repo_fingerprint(workspace);
    if let Ok(mut entries) = cache.lock() {
        if entries.len() >= CACHE_LIMIT {
            entries.clear();
        }
        entries.insert(canonical, (digest, identity.clone()));
    }
    identity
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
    // A directory basename says nothing about project ownership.
    let found = output.filter(|result| result.status.success())?;
    let identity = normalize_remote(std::str::from_utf8(&found.stdout).ok()?.trim())?;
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
    fn detects_new_repos_and_origin_changes_in_worktrees() {
        use std::{fs, process::Command};
        let base = std::env::temp_dir().join(format!("amem-linked-{}", ulid::Ulid::new()));
        let root = base.join("repo");
        let wt = base.join("branch");
        fs::create_dir_all(&root).unwrap();
        let identity = |path: &std::path::Path| recall_repo_fingerprint(path.to_str().unwrap());
        // The temp folder can itself be nested in a checkout.
        let _ = identity(&root);
        let git = |args: &[&str]| {
            assert!(Command::new("git")
                .current_dir(&root)
                .args(args)
                .output()
                .unwrap()
                .status
                .success());
        };
        git(&["init", "--quiet"]);
        assert!(identity(&root).is_none());
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.org",
            "commit",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            "test",
        ]);
        git(&["remote", "add", "origin", "https://example.org/first.git"]);
        git(&["worktree", "add", "--detach", wt.to_str().unwrap()]);
        let first = identity(&root).unwrap();
        assert_eq!(identity(&wt).unwrap(), first);
        git(&[
            "remote",
            "set-url",
            "origin",
            "https://example.org/second.git",
        ]);
        assert_ne!(identity(&wt).unwrap(), first);
        assert_eq!(identity(&root), identity(&wt));
        git(&["remote", "remove", "origin"]);
        assert!(identity(&wt).is_none());
        fs::remove_dir_all(base).unwrap();
    }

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
        let result = Command::new("git")
            .args(["init", "--quiet"])
            .arg(&directory)
            .status();
        if result
            .as_ref()
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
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

#[cfg(test)]
mod boundary_tests {
    use super::{repo_fingerprint, validate_projects, Project, ProjectIndex};
    use crate::config::{workspace_hash, AppConfig};
    use crate::protocol::types::RecallRequest;
    use crate::storage::sqlite::{bounded::View, SqliteStore};
    use std::{fs, path::Path, sync::Arc};

    #[test]
    fn duplicate_aliases_rejected_and_names_do_not_establish_ownership() {
        let root = std::env::temp_dir().join(format!("amem-identity-{}", ulid::Ulid::new()));
        let paths: Vec<_> = ["left", "right", "third"]
            .iter()
            .map(|parent| {
                let path = root.join(parent).join("same");
                fs::create_dir_all(&path).unwrap();
                path.to_string_lossy().into_owned()
            })
            .collect();
        let input = Project {
            name: "app".into(),
            paths: paths[..2].to_vec(),
            ..Project::default()
        };
        let groups = validate_projects(vec![input], &[]).unwrap();
        let mut duplicate = groups.clone();
        duplicate.push(Project {
            name: "another".into(),
            paths: vec![format!("{}/.", paths[1])],
            ..Project::default()
        });
        assert!(validate_projects(duplicate, &groups).is_err());
        assert!(repo_fingerprint(&paths[0]).is_none());
        let index = ProjectIndex::new(groups);
        let scope = index.scope(Some(&paths[1]));
        assert!(scope.allows_path(Some(&paths[0])));
        assert!(!scope.allows_path(Some(&paths[2])));
        assert!(!scope.allows_path(None));
        assert!(!scope.wiki("history/wrong-project", "global", None));
        assert!(!scope.wiki("public", "project", None));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn linked_and_unlinked_views_filter_pages_sessions_wiki_and_edges() {
        let mut store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let cue = vec!["scopeprobe".to_string()];
        for folder in ["a/same", "b/same", "c/same"] {
            let title = format!("scopeprobe {folder}");
            store
                .upsert_session(folder, "codex", Some(folder), Some(&title), None, "active")
                .unwrap();
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "[PCDF]",
                    compact_line: &title,
                    raw_content: &title,
                    scope: "project",
                    workspace_path: Some(folder),
                    source_agent: "codex",
                    source_session_id: Some(folder),
                    ingest_mode: "explicit",
                    importance: 0.6,
                    keywords: &cue,
                })
                .unwrap();
            store
                .upsert_wiki_page(
                    &crate::wiki::parser::ParsedWikiPage {
                        slug: folder.to_owned(),
                        rel_path: format!("{folder}.md").to_owned(),
                        title: title.to_owned(),
                        compact_summary: "wiki".to_owned(),
                        scope: "project".to_owned(),
                        headings: Vec::new(),
                        content_sha256: folder.to_owned(),
                        tags: cue.to_vec(),
                        wikilinks: Vec::new(),
                    },
                    workspace_hash(Some(folder)).as_deref(),
                )
                .unwrap();
        }
        let req: RecallRequest = serde_json::from_value(serde_json::json!({
            "query":"scopeprobe", "workspace_path":"a/same"
        }))
        .unwrap();
        for count in [1, 2, 1] {
            let groups = if count == 2 {
                vec![Project {
                    name: "App".into(),
                    id: "linked".into(),
                    paths: vec!["a/same".into(), "b/same".into()],
                }]
            } else {
                vec![]
            };
            store.projects = Arc::new(ProjectIndex::new(groups));
            let scope = store.projects.scope(req.workspace_path.as_deref());
            let sessions = store.list_sessions(Some("a/same"), None, 10).unwrap();
            assert_eq!(sessions.len(), count);
            assert!(sessions.iter().all(|s| s.session_id != "c/same"));
            let page = store
                .recall_page(&req, &AppConfig::default().embedding.index(), &scope, &[])
                .unwrap();
            assert_eq!(page.memories.len(), count);
            assert!(page
                .memories
                .iter()
                .all(|m| m.workspace_path.as_deref() != Some("c/same")));
            let graph = store
                .graph_page(&View {
                    scope: "all",
                    workspace: Some("a/same"),
                    machine: None,
                    focus: None,
                    search: "",
                    limit: 100,
                })
                .unwrap();
            assert_eq!(graph.memories.len(), count);
            assert_eq!(graph.wikis.len(), count);
            assert!(graph.wikis.iter().all(|page| !page.slug.starts_with("c/")));
        }
    }
}
