use super::adapters::{read_transcript_row, transcript_text, transcript_timestamp, TranscriptTurn};
use crate::config::CollectorSource;
use crate::storage::sqlite::SqliteStore;
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const QCLAW: &str = "qclaw";
pub(crate) const QWEN_WORK: &str = "qwen-work";
const ADAPTERS: &[&str] = &[
    "openclaw",
    "hermes",
    "zcode",
    "mimo-code",
    "minimax-code",
    QCLAW,
    QWEN_WORK,
];

#[path = "qwen_work.rs"]
mod qwen_work;

pub(crate) fn supported(adapter: &str) -> bool {
    ADAPTERS.contains(&adapter)
}

pub(crate) fn default_sources() -> Vec<CollectorSource> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let openclaw = absolute("OPENCLAW_STATE_DIR").unwrap_or_else(|| "~/.openclaw".into());
    let hermes = absolute("HERMES_HOME").unwrap_or_else(|| {
        if cfg!(windows) {
            if let Some(local) = absolute("LOCALAPPDATA") {
                return local.join("hermes");
            }
        }
        "~/.hermes".into()
    });
    let mimo = absolute("MIMOCODE_HOME")
        .map(|path| path.join("data"))
        .unwrap_or_else(|| {
            if let Some(data) = absolute("XDG_DATA_HOME") {
                return data.join("mimocode");
            }
            if cfg!(windows) {
                if let Some(local) = absolute("LOCALAPPDATA") {
                    return local.join("mimocode");
                }
            }
            if cfg!(target_os = "macos") {
                return "~/Library/Application Support/mimocode".into();
            }
            "~/.local/share/mimocode".into()
        });
    let zcode =
        absolute("ZCODE_SESSION_DB_PATH").unwrap_or_else(|| "~/.zcode/cli/db/db.sqlite".into());
    let minimax = absolute("MINIMAX_DATA_DIR")
        .or_else(|| absolute("MAVIS_DATA_DIR"))
        .unwrap_or_else(|| {
            let profile = std::env::var("MINIMAX_PROFILE").ok().filter(|name| {
                !name.is_empty()
                    && name
                        .chars()
                        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
            });
            profile.map_or_else(
                || "~/.minimax".into(),
                |name| format!("~/.minimax-{name}").into(),
            )
        });
    let mut paths = vec![
        ("openclaw", openclaw.join("agents")),
        ("hermes", hermes.join("state.db")),
        ("hermes", hermes.join("profiles")),
        ("zcode", zcode),
        ("mimo-code", mimo),
        ("minimax-code", minimax.join("v2/sessions")),
    ];
    if cfg!(windows) && absolute("HERMES_HOME").is_none() {
        paths.extend([
            ("hermes", "~/.hermes/state.db".into()),
            ("hermes", "~/.hermes/profiles".into()),
        ]);
    }
    paths.push((QCLAW, "~/.qclaw/agents".into()));
    if let Some(root) = absolute("QCLAW_DIR") {
        paths.push((QCLAW, root));
    }
    let app_dirs = directories::BaseDirs::new();
    if let Some(base) = &app_dirs {
        for directory in [base.config_dir(), base.data_local_dir()] {
            paths.push((QCLAW, directory.join("QClaw/openclaw/agents")));
            paths.push((QCLAW, directory.join("QClaw/.qclaw/agents")));
            paths.push((QWEN_WORK, directory.join("QwenWorkCN/data/agents.db")));
        }
    }
    paths
        .into_iter()
        .map(|(adapter, path)| CollectorSource {
            adapter: adapter.into(),
            path: path.to_string_lossy().into_owned(),
        })
        .collect()
}

pub(super) fn database(adapter: &str, path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    match adapter {
        "openclaw" | QCLAW => name == "openclaw-agent.sqlite",
        QWEN_WORK => name == "agents.db",
        "hermes" => name == "state.db",
        "zcode" => name == "db.sqlite",
        "mimo-code" => {
            name == "mimocode.db" || name.starts_with("mimocode-") && name.ends_with(".db")
        }
        _ => false,
    }
}

pub(super) fn database_for_wal(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix("-wal")?;
    let database = path.with_file_name(name);
    matches!(database.extension()?.to_str()?, "db" | "sqlite" | "sqlite3").then_some(database)
}

pub(super) fn candidate(adapter: &str, root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    if relative.as_os_str().is_empty() {
        return match adapter {
            "openclaw" | QCLAW => database(adapter, path) || is_jsonl(path),
            QWEN_WORK => database(adapter, path),
            "hermes" | "zcode" | "mimo-code" => true,
            "minimax-code" => path
                .file_name()
                .is_some_and(|name| name == "messages.jsonl"),
            _ => false,
        };
    }
    let parts: Vec<_> = relative.iter().collect();
    match (adapter, parts.as_slice()) {
        ("openclaw" | QCLAW, [_, dir, _] | [dir, _]) if dir == &"agent" => database(adapter, path),
        ("openclaw" | QCLAW, [_, dir, _] | [dir, _]) if dir == &"sessions" => is_jsonl(path),
        ("openclaw" | QCLAW, [_]) if root.file_name().is_some_and(|name| name == "sessions") => {
            is_jsonl(path)
        }
        (QWEN_WORK, [dir, _]) if dir == &"data" => database(adapter, path),
        (QWEN_WORK, [_]) => database(adapter, path),
        ("hermes", [_] | [_, _]) | ("mimo-code", [_]) | ("zcode", [_]) => database(adapter, path),
        ("minimax-code", [year, month, day, session, file]) => {
            [(*year, 4), (*month, 2), (*day, 2)]
                .iter()
                .all(|(part, width)| {
                    part.to_str().is_some_and(|part| {
                        part.len() == *width && part.bytes().all(|b| b.is_ascii_digit())
                    })
                })
                && session.to_string_lossy().contains("-session_")
                && file == &"messages.jsonl"
        }
        _ => false,
    }
}

struct Session {
    id: String,
    workspace: Option<String>,
    title: Option<String>,
    times: Option<(i64, i64)>,
    revision: String,
}

impl Session {
    fn from_turns(id: String, path: &Path, turns: &[TranscriptTurn]) -> Self {
        let meta = path.metadata().ok();
        let revision = format!(
            "file-v1:{:?}",
            meta.map(|meta| (meta.len(), meta.modified().ok()))
        );
        let times =
            turns
                .iter()
                .filter_map(|turn| turn.timestamp)
                .fold(None, |times, timestamp| {
                    let (first, last) = times.unwrap_or((timestamp, timestamp));
                    Some((i64::min(first, timestamp), i64::max(last, timestamp)))
                });
        let times = times.or_else(|| {
            let epoch = path
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_secs() as i64;
            Some((epoch, epoch))
        });
        Self {
            id,
            workspace: None,
            title: None,
            times,
            revision,
        }
    }
}

fn visible_text(value: &Value) -> Option<String> {
    if let Some(text) = value.as_str() {
        return transcript_text(text);
    }
    let parts: Vec<_> = value
        .as_array()?
        .iter()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect();
    transcript_text(&parts.join(""))
}

fn visible_turn(message: &Value, timestamp: Option<i64>) -> Option<TranscriptTurn> {
    let role = message["role"].as_str()?;
    if !matches!(role, "user" | "assistant") {
        return None;
    }
    let text = visible_text(&message["content"])?;
    Some(TranscriptTurn {
        turn_index: 0,
        role: role.into(),
        text,
        timestamp: transcript_timestamp(message).or(timestamp),
    })
}

struct OpenClawEntry {
    id: Option<String>,
    parent: Option<String>,
    supersedes: Option<String>,
    turn: Option<TranscriptTurn>,
}

#[derive(Default)]
struct OpenClawTranscript {
    id: Option<String>,
    workspace: Option<String>,
    title: Option<String>,
    entries: Vec<OpenClawEntry>,
}

impl OpenClawTranscript {
    fn push(&mut self, entry: Value) {
        match entry["type"].as_str() {
            Some("session") => {
                self.id = entry["id"].as_str().map(str::to_owned);
                self.workspace = entry["cwd"]
                    .as_str()
                    .filter(|cwd| !cwd.is_empty())
                    .map(str::to_owned);
            }
            Some("session_info") => {
                self.title = entry["name"].as_str().and_then(transcript_text);
            }
            _ => {}
        }
        let id = entry["id"].as_str().map(str::to_owned);
        let turn = (entry["type"] == "message")
            .then(|| visible_turn(&entry["message"], transcript_timestamp(&entry)))
            .flatten();
        if id.is_some() || turn.is_some() {
            self.entries.push(OpenClawEntry {
                id,
                parent: entry["parentId"].as_str().map(str::to_owned),
                supersedes: entry["supersedesEntryId"].as_str().map(str::to_owned),
                turn,
            });
        }
    }

    fn turns(mut self) -> Vec<TranscriptTurn> {
        let by_id: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| entry.id.clone().map(|id| (id, index)))
            .collect();
        let selected = if by_id.is_empty() {
            (0..self.entries.len()).collect::<Vec<_>>()
        } else {
            let mut chain = Vec::new();
            let mut seen = HashSet::new();
            let mut next = self.entries.iter().rposition(|entry| entry.id.is_some());
            while let Some(index) = next.filter(|index| seen.insert(*index)) {
                chain.push(index);
                next = self.entries[index]
                    .parent
                    .as_ref()
                    .and_then(|parent| by_id.get(parent))
                    .copied();
            }
            chain.reverse();
            chain
        };
        let superseded: HashSet<_> = selected
            .iter()
            .filter_map(|index| self.entries[*index].supersedes.clone())
            .collect();
        numbered(selected.into_iter().filter_map(|index| {
            let entry = &mut self.entries[index];
            if entry.id.as_ref().is_some_and(|id| superseded.contains(id)) {
                return None;
            }
            entry.turn.take()
        }))
    }
}

fn numbered(turns: impl IntoIterator<Item = TranscriptTurn>) -> Vec<TranscriptTurn> {
    turns
        .into_iter()
        .enumerate()
        .map(|(index, mut turn)| {
            turn.turn_index = index + 1;
            turn
        })
        .collect()
}

fn jsonl(path: &Path, adapter: &str) -> Result<(Session, Vec<TranscriptTurn>)> {
    let mut reader = BufReader::new(File::open(path)?);
    let mut row = Vec::new();
    let mut openclaw = OpenClawTranscript::default();
    let mut turns = Vec::new();
    let mut seen = HashSet::new();
    while read_transcript_row(&mut reader, &mut row)? {
        // A watcher may observe a writer halfway through its latest record.
        let Ok(entry) = serde_json::from_slice::<Value>(&row) else {
            continue;
        };
        if matches!(adapter, "openclaw" | QCLAW) {
            openclaw.push(entry);
        } else if let Some(turn) = visible_turn(
            entry.get("message").unwrap_or(&entry),
            transcript_timestamp(&entry),
        ) {
            if let Some(id) = entry["message_id"]
                .as_str()
                .or_else(|| entry["message"]["id"].as_str())
            {
                if !seen.insert(id.to_owned()) {
                    continue;
                }
            }
            turns.push(turn);
        }
    }
    if matches!(adapter, "openclaw" | QCLAW) {
        let id = openclaw
            .id
            .take()
            .context("OpenClaw transcript has no session header")?;
        let workspace = openclaw.workspace.take();
        let title = openclaw.title.take();
        let turns = openclaw.turns();
        let mut session = Session::from_turns(id, path, &turns);
        session.workspace = workspace;
        session.title = title;
        return Ok((session, turns));
    }
    let directory = path
        .parent()
        .context("MiniMax Code transcript has no session directory")?;
    let manifest = directory.join("manifest.json");
    let manifest = std::fs::symlink_metadata(&manifest)
        .ok()
        .filter(|meta| meta.is_file() && meta.len() <= 64 * 1024)
        .and_then(|_| File::open(&manifest).ok())
        .and_then(|file| serde_json::from_reader::<_, Value>(file.take(64 * 1024)).ok());
    let id = manifest
        .as_ref()
        .and_then(|value| value["sessionId"].as_str())
        .filter(|id| !id.is_empty())
        .or_else(|| directory.file_name().and_then(|name| name.to_str()))
        .context("MiniMax Code transcript has no session ID")?
        .to_owned();
    let mut session = Session::from_turns(id, path, &turns);
    if let Some(started) = manifest
        .as_ref()
        .and_then(|value| value["createdAtMs"].as_i64())
    {
        let updated = manifest
            .as_ref()
            .and_then(|value| value["updatedAtMs"].as_i64())
            .unwrap_or(started);
        session.times = Some((started / 1000, updated / 1000));
    }
    Ok((session, numbered(turns)))
}

fn openclaw_read(db: &Connection, id: &str) -> Result<OpenClawTranscript> {
    let mut stmt = db.prepare(
        "SELECT event_json,event_zstd FROM transcript_events WHERE session_id=?1 ORDER BY seq",
    )?;
    let mut rows = stmt.query([id])?;
    let mut transcript = OpenClawTranscript::default();
    while let Some(row) = rows.next()? {
        let event = if let Some(json) = row.get::<_, Option<String>>(0)? {
            serde_json::from_str(&json)?
        } else if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(1)? {
            let mut json = Vec::new();
            zstd::stream::read::Decoder::new(bytes.as_slice())?
                .take((MAX_EVENT_BYTES + 1) as u64)
                .read_to_end(&mut json)?;
            ensure!(json.len() <= MAX_EVENT_BYTES, "OpenClaw event is oversized");
            serde_json::from_slice(&json)?
        } else {
            continue;
        };
        transcript.push(event);
    }
    Ok(transcript)
}

fn has_column(db: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |row| row.get(0),
    )?)
}

fn hermes_messages(db: &Connection, id: &str) -> Result<Vec<TranscriptTurn>> {
    let summary = if has_column(db, "messages", "_compressed_summary")? {
        "AND COALESCE(_compressed_summary,0)=0"
    } else {
        ""
    };
    let mut stmt = db.prepare(&format!(
        "SELECT role,content,timestamp FROM messages WHERE session_id=?1
         AND role IN ('user','assistant') AND content IS NOT NULL {summary} ORDER BY id"
    ))?;
    let mut rows = stmt.query([id])?;
    let mut turns = Vec::new();
    while let Some(row) = rows.next()? {
        let role: String = row.get(0)?;
        let text: String = row.get(1)?;
        let text = match serde_json::from_str::<Value>(&text) {
            Ok(value @ Value::Array(_))
                if value
                    .as_array()
                    .is_some_and(|parts| parts.iter().any(|part| part["type"].is_string())) =>
            {
                visible_text(&value)
            }
            _ => transcript_text(&text),
        };
        if let Some(text) = text {
            turns.push(TranscriptTurn {
                turn_index: turns.len() + 1,
                role,
                text,
                timestamp: row.get::<_, Option<f64>>(2)?.map(|time| time as i64),
            });
        }
    }
    Ok(turns)
}

fn database_sessions(db: &Transaction<'_>, adapter: &str) -> Result<Vec<Session>> {
    let sql = match adapter {
        QWEN_WORK => return qwen_work::sessions(db),
        "openclaw" | QCLAW => String::from(
            "SELECT session_id,NULL,display_name,COALESCE(started_at,created_at)/1000,
                    MAX(updated_at,COALESCE(transcript_updated_at,0))/1000,
                    max(updated_at,coalesce(transcript_updated_at,0))
             FROM session_windows WHERE EXISTS (SELECT 1 FROM transcript_events t WHERE t.session_id=session_windows.session_id)
             ORDER BY updated_at DESC"
        ),
        "hermes" => {
            let cwd = if has_column(db, "sessions", "cwd")? { "s.cwd" } else { "NULL" };
            let title = if has_column(db, "sessions", "title")? { "s.title" } else { "NULL" };
            format!("SELECT s.id,{cwd},{title},cast(s.started_at as integer),
                      cast(max(s.started_at,coalesce(s.ended_at,0),coalesce(max(m.timestamp),0)) as integer),
                      printf('%lld:%lld:%f',coalesce(max(m.id),0),count(m.id),coalesce(s.ended_at,0))
                     FROM sessions s JOIN messages m ON m.session_id=s.id AND m.role IN ('user','assistant')
                     WHERE s.source!='subagent' GROUP BY s.id ORDER BY s.started_at DESC")
        }
        _ => String::from("SELECT id,directory,title,time_created/1000,time_updated/1000,time_updated
                           FROM session WHERE parent_id IS NULL ORDER BY time_updated DESC"),
    };
    let mut stmt = db.prepare(&sql)?;
    let rows = stmt.query_map([], |row| {
        let revision = match row.get_ref(5)? {
            rusqlite::types::ValueRef::Integer(time) => time.to_string(),
            value => value.as_str()?.to_owned(),
        };
        Ok(Session {
            id: row.get(0)?,
            workspace: row.get(1)?,
            title: row.get(2)?,
            times: Some((row.get(3)?, row.get(4)?)),
            revision: format!("{adapter}-v1:{revision}"),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn database_turns(db: &Connection, adapter: &str, id: &str) -> Result<Vec<TranscriptTurn>> {
    match adapter {
        "openclaw" | QCLAW => Ok(openclaw_read(db, id)?.turns()),
        QWEN_WORK => qwen_work::turns(db, id),
        "hermes" => hermes_messages(db, id),
        _ => super::opencode::read_messages(db, id),
    }
}

fn is_jsonl(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "jsonl")
}

pub(super) fn read(path: &Path, adapter: &str, session: &str) -> Result<Vec<TranscriptTurn>> {
    let prefix = format!("{adapter}:");
    let id = session
        .strip_prefix(&prefix)
        .context("invalid external session ID")?;
    if is_jsonl(path) {
        let (session, turns) = jsonl(path, adapter)?;
        ensure!(
            session.id == id,
            "transcript does not match its indexed session"
        );
        return Ok(turns);
    }
    let db = super::opencode::open(path)?;
    if matches!(adapter, "mimo-code" | "zcode") {
        let root = db
            .query_row(
                "SELECT 1 FROM session WHERE id=?1 AND parent_id IS NULL",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        ensure!(root.is_some(), "session is unavailable");
    }
    database_turns(&db, adapter, id)
}

fn index_session(
    store: &SqliteStore,
    path: &Path,
    adapter: &str,
    session: Session,
    turns: &[TranscriptTurn],
) -> Result<bool> {
    if turns.is_empty() {
        return Ok(false);
    }
    let id = format!("{adapter}:{}", session.id);
    let path = path.to_string_lossy();
    let title = session
        .title
        .as_deref()
        .and_then(transcript_text)
        .or_else(|| {
            turns
                .iter()
                .find(|turn| turn.role == "user")
                .map(|turn| turn.text.clone())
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
            agent_product: adapter,
            workspace_path: session.workspace.as_deref(),
            mission: title.as_deref(),
            rolling_digest: progress.as_deref(),
            status: Some("idle"),
        },
        session.times,
        true,
    )?;
    store.index_transcript(&id, &path, &session.revision, turns)?;
    store.register_external_source(&id, adapter, &path)?;
    Ok(true)
}

pub(super) fn index(store: &SqliteStore, path: &Path, adapter: &str) -> Result<usize> {
    let source = path.to_string_lossy();
    if is_jsonl(path) {
        let (session, turns) = jsonl(path, adapter)?;
        let id = format!("{adapter}:{}", session.id);
        if matches!(adapter, "openclaw" | QCLAW)
            && store.session_source(&id)?.is_some_and(|(_, path)| {
                let path = Path::new(&path);
                database(adapter, path) && path.is_file()
            })
        {
            return Ok(0);
        }
        let count = usize::from(index_session(store, path, adapter, session, &turns)?);
        let present = [id];
        return Ok(count + store.reconcile_external_sessions(&source, adapter, &present[..count])?);
    }
    let db = super::opencode::open(path)?;
    let snapshot = db.unchecked_transaction()?;
    let mut present = Vec::new();
    let mut count = 0;
    for mut session in database_sessions(&snapshot, adapter)? {
        let id = format!("{adapter}:{}", session.id);
        if store.transcript_index_current(&id, &source, &session.revision)? {
            store.register_external_source(&id, adapter, &source)?;
            present.push(id);
            continue;
        }
        let turns = if matches!(adapter, "openclaw" | QCLAW) {
            let mut transcript = openclaw_read(&snapshot, &session.id)?;
            session.workspace = transcript.workspace.take();
            session.title = transcript.title.take().or(session.title);
            transcript.turns()
        } else {
            database_turns(&snapshot, adapter, &session.id)?
        };
        if index_session(store, path, adapter, session, &turns)? {
            count += 1;
            present.push(id);
        }
    }
    snapshot.commit()?;
    Ok(count + store.reconcile_external_sessions(&source, adapter, &present)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_schema_imports_mimo_and_zcode_without_merging_similar_native_ids() {
        let root = std::env::temp_dir().join(format!("amem-coding-agents-{}", ulid::Ulid::new()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(r#"
             CREATE TABLE session(id TEXT, parent_id TEXT, directory TEXT, title TEXT, time_created INT, time_updated INT);
             CREATE TABLE message(id TEXT, session_id TEXT, time_created INT, data TEXT);
             CREATE TABLE part(id TEXT, message_id TEXT, session_id TEXT, time_created INT, data TEXT);
             INSERT INTO session VALUES ('s1',NULL,'C:/Projects/Demo','Build review',100000,200000);
             INSERT INTO session VALUES ('child','s1','C:/Projects/Demo','Subagent',100000,200000);
             INSERT INTO message VALUES ('m1','s1',100000,'{"role":"user"}');
             INSERT INTO part VALUES ('p1','m1','s1',100000,'{"type":"text","text":"portable artifact"}');
             INSERT INTO part VALUES ('p2','m1','s1',100001,'{"type":"text","text":"hidden detail","synthetic":true}');
        "#).unwrap();
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for adapter in ["zcode", "mimo-code"] {
            assert_eq!(index(&store, &path, adapter).unwrap(), 1);
            assert_eq!(
                read(&path, adapter, &format!("{adapter}:s1")).unwrap()[0].text,
                "portable artifact"
            );
            assert!(read(&path, adapter, &format!("{adapter}:child")).is_err());
        }
        let hits = store
            .raw_session_matches("portable artifact", Some("C:/Projects/Demo"), None)
            .unwrap();
        assert_eq!(hits.len(), 2);
        assert!(store
            .raw_session_matches("hidden detail", None, None)
            .unwrap()
            .is_empty());
        conn.execute("DELETE FROM session", []).unwrap();
        index(&store, &path, "zcode").unwrap();
        assert!(store.session_source("zcode:s1").unwrap().is_none());
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn qclaw_reuses_openclaw_dialogue_with_its_own_brand() {
        let root = std::env::temp_dir().join(format!("amem-qclaw-{}", ulid::Ulid::new()));
        let path = root.join("main/sessions/chat.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, concat!(
            r#"{"type":"session","id":"chat","cwd":"/work/desk","timestamp":"2026-09-08T00:00:00Z"}"#, "\n",
            r#"{"type":"message","id":"u","parentId":null,"message":{"role":"user","content":[{"type":"text","text":"Office handoff"}]}}"#, "\n",
            r#"{"type":"message","id":"a","parentId":"u","message":{"role":"assistant","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"Ready to share"}]}}"#, "\n",
        )).unwrap();
        assert!(candidate(QCLAW, &root, &path));
        let store = SqliteStore::open(&root.join("amem.db")).unwrap();
        assert_eq!(index(&store, &path, QCLAW).unwrap(), 1);
        let turns = read(&path, QCLAW, "qclaw:chat").unwrap();
        assert_eq!(turns[0].text, "Office handoff");
        assert_eq!(turns[1].text, "Ready to share");
        assert!(read(&path, QCLAW, "openclaw:chat").is_err());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn qwen_work_indexes_live_wal_and_legacy_records() {
        let root = std::env::temp_dir().join(format!("amem-qwen-work-{}", ulid::Ulid::new()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("agents.db");
        let producer = Connection::open(&path).unwrap();
        producer.execute_batch(r#"
            PRAGMA journal_mode=WAL;
            CREATE TABLE projects(id TEXT, path TEXT);
            CREATE TABLE chats(id TEXT, name TEXT, project_id TEXT, worktree_path TEXT, deleted_at INTEGER, created_at INTEGER, updated_at INTEGER);
            CREATE TABLE sub_chats(id TEXT, chat_id TEXT, session_id TEXT, updated_at INTEGER, messages TEXT);
            CREATE TABLE messages(sub_chat_id TEXT, role TEXT, parts TEXT, searchable_text TEXT, sequence INTEGER);
            INSERT INTO projects VALUES('p','/work/desk');
            INSERT INTO chats VALUES('task','Office task','p','',NULL,1788846600,1788846601);
            INSERT INTO sub_chats VALUES('new','task','native',1788846601,'[]');
            INSERT INTO sub_chats VALUES('old','task',NULL,1788846601,'[{"role":"user","content":"Legacy task"}]');
            INSERT INTO messages VALUES('new','user','[{"type":"text","text":"Check the budget"}]',NULL,1);
            INSERT INTO messages VALUES('new','assistant','[{"type":"thinking","text":"private"},{"type":"output_text","text":"Budget is ready"}]',NULL,2);
        "#).unwrap();
        let store = SqliteStore::open(&root.join("amem.db")).unwrap();
        assert!(candidate(QWEN_WORK, &path, &path));
        assert_eq!(index(&store, &path, QWEN_WORK).unwrap(), 2);
        let turns = read(&path, QWEN_WORK, "qwen-work:new").unwrap();
        assert_eq!(turns[1].text, "Budget is ready");
        assert_eq!(
            read(&path, QWEN_WORK, "qwen-work:old").unwrap()[0].text,
            "Legacy task"
        );
        producer
            .execute(
                "INSERT INTO messages VALUES('new','user',NULL,'Revised budget',3)",
                [],
            )
            .unwrap();
        assert_eq!(index(&store, &path, QWEN_WORK).unwrap(), 1);
        assert_eq!(
            read(&path, QWEN_WORK, "qwen-work:new").unwrap()[2].text,
            "Revised budget"
        );
        producer
            .execute("UPDATE chats SET deleted_at=1", [])
            .unwrap();
        assert!(index(&store, &path, QWEN_WORK).unwrap() > 0);
        assert!(read(&path, QWEN_WORK, "qwen-work:new").unwrap().is_empty());
        drop(store);
        drop(producer);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn openclaw_prefers_sqlite_and_decodes_compressed_branch_transcript() {
        let root = std::env::temp_dir().join(format!("amem-claw-{}", ulid::Ulid::new()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("openclaw-agent.sqlite");
        let legacy = root.join("chat.jsonl");
        std::fs::write(&legacy, concat!(
            "{\"type\":\"session\",\"id\":\"chat\",\"cwd\":\"/work/tool\"}\n",
            "{\"type\":\"message\",\"id\":\"a\",\"parentId\":null,\"message\":{\"role\":\"user\",\"content\":\"legacy source\"}}\n",
        )).unwrap();
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        assert_eq!(index(&store, &legacy, "openclaw").unwrap(), 1);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(r#"
             CREATE TABLE session_windows(session_id TEXT,display_name TEXT,created_at INT,started_at INT,updated_at INT,transcript_updated_at INT);
             CREATE TABLE transcript_events(session_id TEXT,seq INT,event_json TEXT,event_zstd BLOB);
             INSERT INTO session_windows VALUES ('chat','Work',100000,100000,200000,210000);
             INSERT INTO transcript_events VALUES ('chat',1,'{"type":"session","id":"chat","cwd":"/work/tool"}',NULL);
             INSERT INTO transcript_events VALUES ('chat',2,'{"type":"message","id":"a","parentId":null,"message":{"role":"user","content":"cache policy"}}',NULL);
             INSERT INTO transcript_events VALUES ('chat',3,'{"type":"message","id":"b","parentId":"a","message":{"role":"assistant","content":"abandoned branch"}}',NULL);
        "#).unwrap();
        let answer = br#"{"type":"message","id":"c","parentId":"a","message":{"role":"assistant","content":[{"type":"thinking","text":"hidden reasoning"},{"type":"text","text":"verified policy"}]}}"#;
        conn.execute(
            "INSERT INTO transcript_events VALUES ('chat',4,NULL,?1)",
            [zstd::stream::encode_all(&answer[..], 0).unwrap()],
        )
        .unwrap();
        assert_eq!(index(&store, &path, "openclaw").unwrap(), 1);
        assert_eq!(index(&store, &legacy, "openclaw").unwrap(), 0);
        let turns = read(&path, "openclaw", "openclaw:chat").unwrap();
        assert_eq!(
            turns
                .iter()
                .map(|turn| turn.text.as_str())
                .collect::<Vec<_>>(),
            ["cache policy", "verified policy"]
        );
        assert_eq!(
            store
                .raw_session_matches("verified policy", Some("/work/tool"), None)
                .unwrap()
                .len(),
            1
        );
        assert!(store
            .raw_session_matches("abandoned branch", None, None)
            .unwrap()
            .is_empty());
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn hermes_wal_updates_and_minimax_native_messages_are_searchable() {
        let root = std::env::temp_dir().join(format!("amem-hermes-minimax-{}", ulid::Ulid::new()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("state.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(r#"
             PRAGMA journal_mode=WAL;
             CREATE TABLE sessions(id TEXT,source TEXT,cwd TEXT,title TEXT,started_at REAL,ended_at REAL);
             CREATE TABLE messages(id INT,session_id TEXT,role TEXT,content TEXT,timestamp REAL,_compressed_summary INT);
             INSERT INTO sessions VALUES ('h1','cli','/work/agent','Retention',200.5,NULL);
        "#).unwrap();
        conn.execute_batch(
            r#"
             INSERT INTO messages VALUES (1,'h1','user','retention policy',200.5,0);
             INSERT INTO messages VALUES (2,'h1','assistant','hidden summary',201.5,1);
             INSERT INTO messages VALUES (3,'h1','tool','hidden output',201.5,0);
        "#,
        )
        .unwrap();
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        assert_eq!(index(&store, &path, "hermes").unwrap(), 1);
        conn.execute(
            "INSERT INTO messages VALUES (4,'h1','assistant','retention approved',202.5,0)",
            [],
        )
        .unwrap();
        assert_eq!(index(&store, &path, "hermes").unwrap(), 1);
        let turns = read(&path, "hermes", "hermes:h1").unwrap();
        assert_eq!(turns.len(), 2);
        assert_eq!(turns[1].timestamp, Some(202));
        assert_eq!(
            store
                .raw_session_matches("retention approved", Some("/work/agent"), None)
                .unwrap()
                .len(),
            1
        );

        let session = root.join("2026/12/10/12-03-01-000-session_bTE");
        std::fs::create_dir_all(&session).unwrap();
        let path = session.join("messages.jsonl");
        std::fs::write(
            session.join("manifest.json"),
            r#"{"sessionId":"m1","createdAtMs":100000,"updatedAtMs":300000}"#,
        )
        .unwrap();
        std::fs::write(&path, concat!(
            "{\"message_id\":\"1\",\"message\":{\"role\":\"user\",\"content\":\"packaging policy\"}}\n",
            "{\"message_id\":\"1\",\"message\":{\"role\":\"user\",\"content\":\"packaging policy\"}}\n",
            "{\"message_id\":\"2\",\"message\":{\"role\":\"toolResult\",\"content\":\"hidden log\"}}\n",
            "{\"message_id\":\"3\",\"message\":{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Release confirmed\"}]}}\n",
        )).unwrap();
        assert!(candidate("minimax-code", &root, &path));
        assert!(!candidate(
            "minimax-code",
            &root,
            &session.join("ledger.jsonl")
        ));
        assert_eq!(index(&store, &path, "minimax-code").unwrap(), 1);
        assert_eq!(
            read(&path, "minimax-code", "minimax-code:m1")
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            store
                .raw_session_matches("packaging policy", None, None)
                .unwrap()
                .len(),
            1
        );
        assert!(store
            .raw_session_matches("hidden", None, None)
            .unwrap()
            .is_empty());
        drop(conn);
        std::fs::remove_dir_all(root).unwrap();
    }
}
