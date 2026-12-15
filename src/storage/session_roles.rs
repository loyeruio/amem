//! Local projection only. No thread name, prompt or parent task is a role signal.
use crate::collector::adapters::{codex_rollout_stem, open_codex_rollout};
use crate::personal::codex_thread_id;
use rusqlite::{functions::FunctionFlags, Connection, OpenFlags};
use serde_json::Value;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::sync::{Arc, RwLock};

#[derive(Clone, Default)]
pub(crate) struct Roles(Arc<RwLock<HashSet<String>>>);

fn background(source: &Value) -> bool {
    matches!(source.as_str(), Some("exec" | "subagent"))
        || source.get("subagent").is_some_and(|s| !s.is_null())
}

impl Roles {
    pub(super) fn install(conn: &Connection) -> rusqlite::Result<Self> {
        let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY;
        conn.create_scalar_function(
            "amem_thread",
            1,
            flags | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| {
                let id = ctx.get::<String>(0)?;
                Ok(codex_thread_id(&id).map(str::to_owned).unwrap_or(id))
            },
        )?;
        let roles = Self::default();
        let shared = roles.clone();
        conn.create_scalar_function("amem_background", 1, flags, move |ctx| {
            Ok(shared.hidden(&ctx.get::<String>(0)?))
        })?;
        Ok(roles)
    }

    pub(crate) fn hidden(&self, session: &str) -> bool {
        codex_thread_id(session).is_some_and(|id| self.0.read().expect("roles lock").contains(id))
    }

    // Seed from the newest native metadata index in each configured Codex home.
    // The index is optional. The collector also checks authorized rollout headers.
    pub(crate) fn seed(&self, cfg: &crate::config::AppConfig) {
        for (adapter, root) in crate::collector::watcher::source_roots(cfg) {
            if adapter != "codex" || root.file_name().is_none_or(|n| n != "sessions") {
                continue;
            }
            let Some(home) = root.parent() else { continue };
            let Ok(files) = home.read_dir() else { continue };
            let Some((_, path)) = files
                .flatten()
                .filter_map(|f| {
                    let name = f.file_name();
                    let n = name
                        .to_str()?
                        .strip_prefix("state_")?
                        .strip_suffix(".sqlite")?
                        .parse::<u32>()
                        .ok()?;
                    f.file_type().ok()?.is_file().then(|| (n, f.path()))
                })
                .max_by_key(|p| p.0)
            else {
                continue;
            };
            let Ok(db) = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
                continue;
            };
            let _ = db.busy_timeout(std::time::Duration::from_millis(100));
            let Ok(mut q) = db.prepare("SELECT id,source FROM threads WHERE source IN ('exec','subagent') OR source LIKE '%subagent%'") else { continue };
            let Ok(rows) =
                q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            else {
                continue;
            };
            let mut set = self.0.write().expect("roles lock");
            for (id, raw) in rows.flatten() {
                if background(&serde_json::from_str(&raw).unwrap_or(Value::String(raw))) {
                    set.insert(id);
                }
            }
        }
    }

    pub(crate) fn observe(&self, path: &Path) {
        let Some(stem) = codex_rollout_stem(path) else {
            return;
        };
        let session = format!("codex:{stem}");
        let Some(id) = codex_thread_id(&session) else {
            return;
        };
        if self.hidden(&session) {
            return;
        }
        let Ok(reader) = open_codex_rollout(path) else {
            return;
        };
        let mut line = String::new();
        if BufReader::new(reader.take(256 * 1024))
            .read_line(&mut line)
            .is_err()
        {
            return;
        }
        let Ok(meta) = serde_json::from_str::<Value>(&line) else {
            return;
        };
        if meta["type"] == "session_meta"
            && meta["payload"]["id"] == id
            && background(&meta["payload"]["source"])
        {
            self.0.write().expect("roles lock").insert(id.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::storage::sqlite::SqliteStore;
    use serde_json::json;
    use std::path::Path;
    #[test]
    fn both_catalogs_group_only_by_native_identity_and_keep_background_access() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let dir = std::env::temp_dir().join(ulid::Ulid::new().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut ids = vec![];
        for n in 1..=5 {
            let uuid = format!("aaaaaaaa-aaaa-aaaa-aaaa-{:012}", n.min(4));
            let stem = format!("rollout-2026-12-01T14-25-2{n}-{uuid}");
            let file = dir.join(format!("{stem}.jsonl"));
            let source = match n {
                1 => json!({"subagent":{"thread_spawn":{"depth":1}}}),
                2 => json!("exec"),
                3 => json!("unknown"),
                _ => json!("vscode"),
            };
            std::fs::write(
                &file,
                json!({"type":"session_meta","payload":{"id":uuid,"source":source}}).to_string(),
            )
            .unwrap();
            store.roles.observe(&file);
            std::fs::remove_file(file).unwrap();
            let session = format!("codex:{stem}");
            store
                .upsert_session(
                    &session,
                    "codex",
                    Some("D:/Example"),
                    Some("<user_query>Same request</user_query>"),
                    None,
                    "idle",
                )
                .unwrap();
            ids.push(session);
        }
        std::fs::remove_dir(dir).unwrap();
        let listed = store.list_sessions(None, None, 20).unwrap();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().all(|r| r.mission == "Same request"));
        assert_eq!(
            store
                .get_session_detail(&ids[0])
                .unwrap()
                .unwrap()
                .session
                .mission,
            "Same request"
        );
        let main = store
            .search_session_catalog(None, "", 0, false, &[], false)
            .unwrap();
        assert_eq!(main.sessions.len(), 3); // two logs for the fourth thread
        assert_eq!(
            store
                .search_session_catalog(None, "", 0, false, &[], true)
                .unwrap()
                .sessions
                .len(),
            5
        );
        for (all, count) in [(false, 2), (true, 5)] {
            let p = store.review_catalog(all).unwrap().remove(0);
            assert_eq!(p.count as usize, count);
            let page = store.review_page(&p, 0, all).unwrap();
            assert_eq!(page.sessions.len(), count);
            assert!(store.review_member(&p.id, &ids[0]).unwrap());
        }
    }
}
