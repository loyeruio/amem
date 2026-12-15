use super::adapters::{transcript_text, TranscriptTurn};
use crate::storage::sqlite::SqliteStore;
use anyhow::{ensure, Result};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const PREFIX: &str = "opencode:";

pub(super) fn source_revision(path: &Path) -> [Option<(u64, SystemTime)>; 2] {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    [path, PathBuf::from(wal).as_path()].map(|path| {
        let meta = path.metadata().ok()?;
        Some((meta.len(), meta.modified().ok()?))
    })
}

pub(super) fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(Duration::from_millis(500))?;
    Ok(conn)
}

pub(super) fn read_messages(db: &Connection, id: &str) -> Result<Vec<TranscriptTurn>> {
    let mut stmt = db.prepare(
        "SELECT m.id,m.time_created,json_extract(m.data,'$.role'),json_extract(p.data,'$.text')
         FROM message m JOIN part p ON p.message_id=m.id AND p.session_id=m.session_id
         WHERE m.session_id=?1 AND json_extract(m.data,'$.role') IN ('user','assistant')
            AND json_extract(p.data,'$.type')='text'
            AND COALESCE(json_extract(p.data,'$.synthetic'),0)=0
            AND COALESCE(json_extract(p.data,'$.ignored'),0)=0
         ORDER BY m.time_created,m.id,p.time_created,p.id",
    )?;
    let mut rows = stmt.query([id])?;
    let mut turns: Vec<TranscriptTurn> = Vec::new();
    let mut previous = String::new();
    while let Some(row) = rows.next()? {
        let msg_id: String = row.get(0)?;
        let text: Option<String> = row.get(3)?;
        let Some(text) = text.as_deref().and_then(transcript_text) else {
            continue;
        };
        if msg_id == previous {
            if let Some(turn) = turns.last_mut() {
                turn.text.push('\n');
                turn.text.push_str(&text);
            }
        } else {
            turns.push(TranscriptTurn {
                turn_index: turns.len() + 1,
                role: row.get(2)?,
                text,
                timestamp: row.get::<_, Option<i64>>(1)?.map(|ms| ms / 1000),
            });
            previous = msg_id;
        }
    }
    Ok(turns)
}

pub(super) fn read(path: &Path, session: &str) -> Result<Vec<TranscriptTurn>> {
    let Some(id) = session.strip_prefix(PREFIX) else {
        anyhow::bail!("invalid OpenCode session ID")
    };
    let db = open(path)?;
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM session WHERE id=?1 AND parent_id IS NULL)",
            [id],
            |row| row.get::<_, bool>(0)
        )?,
        "OpenCode session is unavailable"
    );
    read_messages(&db, id)
}

pub(super) fn index_file(store: &SqliteStore, path: &Path) -> Result<usize> {
    let db = open(path)?;
    let mut stmt = db.prepare(
        "SELECT id,directory,title,time_created,time_updated FROM session
         WHERE parent_id IS NULL ORDER BY time_updated DESC",
    )?;
    let source = path.to_string_lossy();
    let mut rows = stmt.query([])?;
    let mut indexed = 0;
    let mut present = Vec::new();
    while let Some(row) = rows.next()? {
        let native_id: String = row.get(0)?;
        let id = format!("{PREFIX}{native_id}");
        let workspace: Option<String> = row.get(1)?;
        let title: Option<String> = row.get(2)?;
        let started: i64 = row.get(3)?;
        let updated: i64 = row.get(4)?;
        let revision = format!("opencode-v1:{updated}");
        if store.transcript_index_current(&id, &source, &revision)? {
            present.push(id);
            continue;
        }
        let turns = read_messages(&db, &native_id)?;
        if turns.is_empty() {
            continue;
        }
        let name = title
            .as_deref()
            .and_then(transcript_text)
            .or_else(|| {
                turns
                    .iter()
                    .find(|turn| turn.role == "user")
                    .map(|turn| turn.text.chars().take(240).collect())
            })
            .map(|title| title.chars().take(240).collect::<String>());
        let progress = turns
            .iter()
            .rev()
            .find(|turn| turn.role == "assistant")
            .map(|turn| turn.text.chars().take(360).collect::<String>());
        store.observe_session_with_times(
            crate::storage::sqlite::SessionObservation {
                session_id: &id,
                agent_product: "opencode",
                workspace_path: workspace.as_deref(),
                mission: name.as_deref(),
                rolling_digest: progress.as_deref(),
                status: Some("idle"),
            },
            Some((started / 1000, updated / 1000)),
            true,
        )?;
        store.register_opencode_source(&id, &source)?;
        store.index_transcript(&id, &source, &revision, &turns)?;
        present.push(id);
        indexed += 1;
    }
    let changed = store.reconcile_opencode_sessions(&source, &present)?;
    Ok(indexed + changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indexes_sqlite_session_and_only_exposes_visible_dialogue() {
        let path = std::env::temp_dir().join(format!("amem-opencode-{}.db", ulid::Ulid::new()));
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(r#"
            CREATE TABLE session(id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INT, time_updated INT);
            CREATE TABLE message(id TEXT, session_id TEXT, time_created INT, data TEXT);
            CREATE TABLE part(id TEXT, message_id TEXT, session_id TEXT, time_created INT, data TEXT);
            INSERT INTO session VALUES ('s1',NULL,'C:/Projects/Engine','Build review',100000,200000);
            INSERT INTO message VALUES ('m1','s1',100000,'{"role":"user"}');
            INSERT INTO part VALUES ('p1','m1','s1',100000,'{"type":"text","text":"cache policy"}');
            INSERT INTO part VALUES ('p2','m1','s1',100001,'{"type":"text","text":"injected metadata","synthetic":true}');
        "#).unwrap();
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        assert_eq!(index_file(&store, &path).unwrap(), 1);
        let turns = read(&path, "opencode:s1").unwrap();
        assert_eq!(turns.len(), 1);
        assert_eq!(turns[0].text, "cache policy");
        assert_eq!(
            store
                .raw_session_matches("cache policy", Some("C:/Projects/Engine"), None)
                .unwrap()
                .len(),
            1
        );
        conn.execute("DELETE FROM session", []).unwrap();
        assert_eq!(index_file(&store, &path).unwrap(), 1);
        assert!(store
            .raw_session_matches("cache policy", None, None)
            .unwrap()
            .is_empty());
        drop(conn);
        std::fs::remove_file(path).unwrap();
    }
}
