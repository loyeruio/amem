//! Derive ownership from native metadata only. Do not infer it from text, tool
//! arguments, or reversing a lossy directory slug.
use serde_json::Value;
use std::{fs, path::Path};

pub(super) fn local_path(path: &str) -> Option<String> {
    if !Path::new(path).is_absolute()
        || path.starts_with("//")
        || path.starts_with("\\\\")
        || path.contains(['\n', '\r', '\0'])
    {
        return None;
    }
    Some(path.to_owned())
}

fn folder_uri(uri: &str) -> Option<String> {
    let url = reqwest::Url::parse(uri).ok()?;
    if url.scheme() != "file"
        || url.host_str().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    // VS Code can percent-encode the drive colon. Decode only that delimiter
    // before to_file_path so the other URL components are decoded exactly once.
    let mut uri = url.to_string();
    if uri.as_bytes().get(8).is_some_and(u8::is_ascii_alphabetic)
        && uri
            .get(9..13)
            .is_some_and(|s| s.eq_ignore_ascii_case("%3a/"))
    {
        uri.replace_range(9..12, ":");
    }
    let path = reqwest::Url::parse(&uri).ok()?.to_file_path().ok()?;
    local_path(path.to_str()?)
}

pub(super) fn editor_folder(file: &Path) -> Option<String> {
    let info = fs::symlink_metadata(file).ok()?;
    if !info.is_file() || info.len() > 65536 {
        return None;
    }
    let metadata: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    folder_uri(metadata["folder"].as_str()?)
}

pub(super) fn editor_project(app: &str, slug: &str) -> Option<String> {
    let base = directories::BaseDirs::new()?
        .config_dir()
        .join(app)
        .join("User/workspaceStorage");
    match_project(&base, slug, app != "Cursor")
}

fn match_project(base: &Path, slug: &str, trae: bool) -> Option<String> {
    let mut found: Option<String> = None;
    for entry in fs::read_dir(base).ok()? {
        let entry = entry.ok()?;
        if !entry.file_type().ok()?.is_dir() {
            continue;
        }
        let Some(path) = editor_folder(&entry.path().join("workspace.json")) else {
            continue;
        };
        let key = path.replace(':', "").replace(['/', '\\'], "-");
        if !(key.eq_ignore_ascii_case(slug)
            || (trae && key.replace('_', "-").eq_ignore_ascii_case(slug)))
        {
            continue;
        }
        if found.as_ref().is_some_and(|f| {
            if cfg!(windows) {
                !f.eq_ignore_ascii_case(&path)
            } else {
                f != &path
            }
        }) {
            return None;
        }
        found = Some(path);
    }
    found
}

pub(super) fn cursor(path: &Path) -> Option<String> {
    super::grok_build::session_key(path)?;
    editor_project("Cursor", path.ancestors().nth(3)?.file_name()?.to_str()?)
}

pub(super) fn antigravity(path: &Path) -> Option<String> {
    let id = super::antigravity::conversation_id(path)?;
    let brain = path.ancestors().nth(4)?;
    if brain.file_name()? != "brain" {
        return None;
    }
    let file = brain.parent()?.join("conversation_summaries.db");
    if !fs::symlink_metadata(&file).ok()?.is_file() {
        return None;
    }
    let db =
        rusqlite::Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    db.busy_timeout(std::time::Duration::from_millis(50)).ok()?;
    let raw:String=db.query_row("SELECT workspace_uris FROM conversation_summaries WHERE conversation_id=?1 AND length(workspace_uris)<=16384",[id],|r|r.get(0)).ok()?;
    let uris: Vec<String> = serde_json::from_str(&raw).ok()?;
    let [uri] = uris.as_slice() else { return None };
    folder_uri(uri)
}

pub(super) fn from_metadata(adapter: &str, path: &Path) -> Option<String> {
    match adapter {
        "antigravity" => antigravity(path),
        "cline" => super::cline::workspace(path),
        "copilot" => super::copilot::workspace(path),
        "trae-summary" => super::trae::workspace(path),
        "cursor" => cursor(path),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_single_root_only() {
        assert!(folder_uri("file://server/folder").is_none());
        assert!(folder_uri("vscode-remote://host/folder").is_none());
        assert!(local_path("relative/project").is_none());
        #[cfg(windows)]
        assert_eq!(folder_uri("file:///d%3A/A%20B").unwrap(), r"d:\A B");
        let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        let root = dir.join("some folder");
        let uri = reqwest::Url::from_file_path(&root).unwrap().to_string();
        let db_path = dir.join("conversation_summaries.db");
        let id = "119e1069-c869-4f26-a9d2-057fb457e1b7";
        let p = dir
            .join("brain")
            .join(id)
            .join(".system_generated/logs/transcript.jsonl");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        assert!(antigravity(&p).is_none());
        assert!(!db_path.exists());
        let db = rusqlite::Connection::open(db_path).unwrap();
        db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY,workspace_uris TEXT)").unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2)",
            [id, &serde_json::json!([uri]).to_string()],
        )
        .unwrap();
        assert_eq!(antigravity(&p).as_deref(), root.to_str());
        db.execute(
            "UPDATE conversation_summaries SET workspace_uris=?1",
            [serde_json::json!([uri, "file:///other"]).to_string()],
        )
        .unwrap();
        assert!(antigravity(&p).is_none());
        drop(db);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn no_guess_when_two_folders_share_one_slug() {
        let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        let a = dir.join("alpha-test");
        let b = dir.join("alpha").join("test");
        let key = a
            .to_string_lossy()
            .replace(':', "")
            .replace(['/', '\\'], "-");
        for (slot, path) in [("a", &a), ("b", &b)] {
            fs::create_dir_all(dir.join(slot)).unwrap();
            let uri = reqwest::Url::from_file_path(path).unwrap().to_string();
            fs::write(
                dir.join(slot).join("workspace.json"),
                serde_json::json!({"folder":uri}).to_string(),
            )
            .unwrap();
            assert_eq!(match_project(&dir, &key, false).is_some(), slot == "a");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
