use crate::config::sha256_hex;
use crate::storage::project_identity::repo_fingerprint;
use crate::storage::sqlite::{GraphSnapshot, StoredCueRow, StoredMemoryRow, StoredSynapseRow};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const BATCH_SIZE: usize = 20;
const CUE_TO_MEMORY_WEIGHT: f64 = 0.85;
const MEMORY_TO_CUE_WEIGHT: f64 = 0.65;

#[derive(Clone)]
pub struct Replication(PathBuf);

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Payload {
    Session {
        id: String,
        agent: String,
        mission: String,
        digest: String,
        status: String,
        started_at: i64,
        last_active_at: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_label: Option<String>,
    },
    Memory {
        id: String,
        code: String,
        line: String,
        scope: String,
        agent: String,
        session: Option<String>,
        created_at: i64,
        valid_from: Option<i64>,
        valid_to: Option<i64>,
        keywords: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        repo_fingerprint: Option<String>,
    },
    MemoryPatch {
        id: String,
        line: String,
        scope: String,
        status: String,
        valid_to: Option<i64>,
        base_activation: f64,
        updated_at: i64,
    },
}

#[derive(Serialize, Deserialize)]
pub struct Outgoing {
    pub seq: i64,
    pub payload: Payload,
}

#[derive(Serialize, Deserialize)]
pub struct Event {
    pub hub_seq: i64,
    pub machine_id: String,
    pub os_type: String,
    pub payload: Payload,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub cursor: i64,
    pub events: Vec<Event>,
}

#[derive(Serialize, Deserialize)]
pub struct PushResult {
    pub acknowledged: i64,
}

pub(crate) struct CommittedPush {
    pub response: PushResult,
    pub projection: Option<PushProjection>,
    pub new_events: bool,
}

pub(crate) struct PushProjection {
    pub added: GraphSnapshot,
    pub changed: Vec<ReplicatedMemoryPatch>,
}

pub(crate) struct ReplicatedMemoryPatch {
    pub id: String,
    pub line: String,
    pub scope: String,
    pub status: String,
    pub valid_to: Option<i64>,
    pub base_activation: f32,
}

impl Payload {
    pub(crate) fn strip_raw_session_text(&mut self) {
        match self {
            Self::Session { mission, digest, .. } => {
                mission.clear();
                digest.clear();
            }
            Self::Memory { line, .. } | Self::MemoryPatch { line, .. } => {
                *line = crate::quality::redact(line).into_owned();
            }
        }
    }

    pub fn valid(&self) -> bool {
        let bounded = |value: &str, size| value.len() <= size && !value.contains('\0');
        let identity =
            |id: &str, agent: &str| !id.is_empty() && bounded(id, 2048) && bounded(agent, 800);
        match self {
            Self::Session {
                id,
                agent,
                mission,
                digest,
                status,
                project_label,
                ..
            } => {
                identity(id, agent)
                    && bounded(mission, 8000)
                    && bounded(digest, 16000)
                    && project_label.as_ref().is_none_or(|text| bounded(text, 400))
                    && matches!(status.as_str(), "active" | "idle" | "closed")
            }
            Self::Memory {
                id,
                code,
                line,
                scope,
                agent,
                session,
                keywords,
                repo_fingerprint,
                ..
            } => {
                identity(id, agent)
                    && bounded(code, 512)
                    && !line.is_empty()
                    && bounded(line, 48000)
                    && matches!(scope.as_str(), "global" | "project" | "session")
                    && session.as_ref().is_none_or(|id| bounded(id, 2048))
                    && repo_fingerprint.as_ref().is_none_or(|value| {
                        value.len() == 16 && value.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    && keywords.len() <= 100
                    && keywords.iter().all(|term| bounded(term, 512))
            }
            Self::MemoryPatch {
                id,
                line,
                scope,
                status,
                base_activation,
                ..
            } => {
                !id.is_empty()
                    && bounded(id, 2048)
                    && !line.is_empty()
                    && bounded(line, 48000)
                    && matches!(scope.as_str(), "global" | "project" | "session")
                    && matches!(status.as_str(), "active" | "compacted" | "consolidated" | "archived")
                    && base_activation.is_finite()
            }
        }
    }
}

impl Replication {
    pub fn open(path: &Path) -> Result<Self> {
        let replication = Self(path.to_owned());
        replication
            .connect()?
            .execute_batch(include_str!("replication.sql"))?;
        Ok(replication)
    }

    fn connect(&self) -> Result<Connection> {
        let db = Connection::open(&self.0)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=5000;")?;
        Ok(db)
    }

    /// AUTOINCREMENT survives acknowledgement of the entire queue.
    pub(crate) fn frontier(path: &Path) -> Result<i64> {
        if !path.is_file() { return Ok(0); }
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='sync_outbox')",
            [], |r| r.get::<_, bool>(0))? { return Ok(0); }
        Ok(db.query_row("SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='sync_outbox'),0)",
            [], |r| r.get(0))?)
    }

    pub(crate) fn pending_count(&self, machine: &str) -> Result<usize> {
        let (pushed, _) = self.cursors(machine)?;
        Ok(self.connect()?.query_row(
            "SELECT COUNT(*) FROM (SELECT seq FROM sync_outbox WHERE seq>?1 LIMIT 1001)",
            [pushed], |r| r.get(0))?)
    }

    pub fn capture(&self, machine: &str, base: Option<i64>) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if base.is_none() {
            ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM sync_state WHERE machine_id!=?1)
                AND NOT EXISTS(SELECT 1 FROM sync_state WHERE machine_id=?1)", [machine], |r| r.get::<_,bool>(0))?,
                "memory database is bound to another machine");
        }
        tx.execute(
            "INSERT OR IGNORE INTO sync_state(machine_id,pushed) VALUES (?1,?2)",
            params![machine, base.unwrap_or(0)],
        )?;
        tx.execute_batch(include_str!("edge_capture.sql"))?;
        tx.commit()?;
        Ok(())
    }

    pub fn cursors(&self, machine: &str) -> Result<(i64, i64)> {
        Ok(self.connect()?.query_row(
            "SELECT pushed,pulled FROM sync_state WHERE machine_id=?1",
            [machine],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    pub fn collector_enabled(&self, machine: &str) -> Result<bool> {
        Ok(self.connect()?.query_row(
            "SELECT collector_enabled FROM sync_state WHERE machine_id=?1",
            [machine],
            |r| r.get(0),
        )?)
    }

    pub fn set_collector_enabled(&self, machine: &str, enabled: bool) -> Result<()> {
        self.connect()?.execute(
            "UPDATE sync_state SET collector_enabled=?2 WHERE machine_id=?1",
            params![machine, enabled],
        )?;
        Ok(())
    }

    pub fn outgoing(&self, after: i64) -> Result<Vec<Outgoing>> {
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT seq,payload,workspace_path FROM sync_outbox WHERE seq>?1 ORDER BY seq LIMIT ?2",
        )?;
        let rows = query
            .query_map(params![after, BATCH_SIZE], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(query);
        let mut fingerprints = HashMap::new();
        rows.into_iter()
            .map(|(seq, body, workspace)| {
                let mut payload: Payload = serde_json::from_str(&body)?;
                payload.strip_raw_session_text();
                if let Some(path) = workspace {
                    match &mut payload {
                        Payload::Memory {
                            repo_fingerprint: fingerprint,
                            ..
                        } => {
                            *fingerprint = fingerprints
                                .entry(path.clone())
                                .or_insert_with(|| repo_fingerprint(&path))
                                .clone();
                        }
                        Payload::Session { project_label, .. } => {
                            *project_label = Path::new(&path)
                                .file_name()
                                .and_then(|name| name.to_str())
                                .map(|name| name.chars().take(100).collect());
                        }
                        Payload::MemoryPatch { .. } => {}
                    }
                }
                Ok(Outgoing { seq, payload })
            })
            .collect()
    }

    pub fn acknowledge(&self, machine: &str, seq: i64) -> Result<()> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE sync_state SET pushed=MAX(pushed,?2) WHERE machine_id=?1",
            params![machine, seq],
        )?;
        tx.execute("DELETE FROM sync_outbox WHERE seq<=?1", [seq])?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn push(
        &self,
        machine: &str,
        os_type: &str,
        entries: Vec<Outgoing>,
        project_graph: bool,
    ) -> Result<CommittedPush> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: i64 = tx.query_row(
            "SELECT COALESCE(MAX(producer_seq),0) FROM sync_events WHERE machine_id=?1",
            [machine],
            |r| r.get(0),
        )?;
        let mut acknowledged = previous;
        let mut projection = project_graph.then(|| PushProjection {
            added: GraphSnapshot {
                cues: Vec::new(), memories: Vec::new(), wikis: Vec::new(), synapses: Vec::new(),
            },
            changed: Vec::new(),
        });
        for entry in entries {
            if entry.seq <= previous {
                continue;
            }
            ensure!(entry.seq == acknowledged + 1, "non-contiguous sync batch");
            tx.execute("INSERT INTO sync_events(machine_id,os_type,producer_seq,payload) VALUES (?1,?2,?3,?4)",
                params![machine, os_type, entry.seq, serde_json::to_string(&entry.payload)?])?;
            apply(&tx, machine, os_type, &entry.payload, projection.as_mut().map(|updates| &mut updates.added))?;
            if let (Some(projection), Payload::MemoryPatch { id, line, scope, status, valid_to, base_activation, .. }) =
                (&mut projection, entry.payload)
            {
                projection.changed.push(ReplicatedMemoryPatch {
                    id: remote_id(machine, &id), line, scope, status, valid_to,
                    base_activation: base_activation as f32,
                });
            }
            acknowledged = entry.seq;
        }
        tx.commit()?;
        Ok(CommittedPush {
            response: PushResult { acknowledged },
            projection,
            new_events: acknowledged != previous,
        })
    }

    pub fn pull(&self, machine: &str, after: i64) -> Result<Page> {
        let db = self.connect()?;
        let mut query = db.prepare(
            "SELECT hub_seq,machine_id,os_type,CASE WHEN machine_id!=?3 THEN payload END
             FROM sync_events WHERE hub_seq>?1 ORDER BY hub_seq LIMIT ?2",
        )?;
        let rows = query.query_map(params![after, BATCH_SIZE, machine], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?;
        let mut page = Page {
            cursor: after,
            events: Vec::new(),
        };
        for row in rows {
            let (hub_seq, machine_id, os_type, body) = row?;
            page.cursor = hub_seq;
            if let Some(body) = body {
                let mut payload: Payload = serde_json::from_str(&body)?;
                payload.strip_raw_session_text();
                page.events.push(Event {
                    hub_seq,
                    machine_id,
                    os_type,
                    payload,
                });
            }
        }
        Ok(page)
    }

    pub fn apply_page(&self, cursor_key: &str, machine: &str, page: Page) -> Result<bool> {
        let mut db = self.connect()?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pulled: i64 = tx.query_row(
            "SELECT pulled FROM sync_state WHERE machine_id=?1",
            [cursor_key],
            |r| r.get(0),
        )?;
        let mut changed = false;
        for event in page
            .events
            .into_iter()
            .filter(|event| event.hub_seq > pulled && event.machine_id != machine)
        {
            apply(&tx, &event.machine_id, &event.os_type, &event.payload, None)?;
            changed = true;
        }
        tx.execute(
            "UPDATE sync_state SET pulled=MAX(pulled,?2) WHERE machine_id=?1",
            params![cursor_key, page.cursor],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    pub fn origins(&self, kind: &str) -> Result<HashMap<String, String>> {
        let db = self.connect()?;
        let mut query =
            db.prepare("SELECT entity_id,machine_id FROM sync_origins WHERE entity_type=?1")?;
        let rows = query.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

pub(crate) fn remote_id(machine: &str, original: &str) -> String {
    format!("{machine}:{}", sha256_hex(original))
}

fn apply(
    tx: &Transaction<'_>,
    machine: &str,
    os: &str,
    payload: &Payload,
    mut graph_delta: Option<&mut GraphSnapshot>,
) -> Result<()> {
    match payload {
        Payload::Session {
            id,
            agent,
            mission,
            digest,
            status,
            started_at,
            last_active_at,
            project_label,
        } => {
            let id = remote_id(machine, id);
            tx.execute("INSERT INTO sync_origins(entity_type,entity_id,machine_id,os_type,project_label) VALUES ('session',?1,?2,?3,?4)
                        ON CONFLICT(entity_type,entity_id) DO UPDATE SET project_label=COALESCE(excluded.project_label,sync_origins.project_label)",
                params![id,machine,os,project_label])?;
            tx.execute("INSERT INTO sessions(session_id,agent_product,mission,rolling_digest,status,started_at,last_active_at)
                        VALUES (?1,?2,?3,?4,?5,?6,?7)
                        ON CONFLICT(session_id) DO UPDATE SET mission=COALESCE(NULLIF(excluded.mission,''),sessions.mission),
                        rolling_digest=COALESCE(NULLIF(excluded.rolling_digest,''),sessions.rolling_digest),
                        status=excluded.status,last_active_at=excluded.last_active_at",
                params![id,agent,mission,digest,status,started_at,last_active_at])?;
        }
        Payload::Memory {
            id,
            code,
            line,
            scope,
            agent,
            session,
            created_at,
            valid_from,
            valid_to,
            keywords,
            repo_fingerprint,
        } => {
            let id = remote_id(machine, id);
            let session = session.as_ref().map(|sid| remote_id(machine, sid));
            if let Some(sid) = &session {
                tx.execute("INSERT OR IGNORE INTO sync_origins(entity_type,entity_id,machine_id,os_type) VALUES ('session',?1,?2,?3)", params![sid,machine,os])?;
                tx.execute("INSERT OR IGNORE INTO sessions(session_id,agent_product,started_at,last_active_at) VALUES (?1,?2,?3,?3)",
                    params![sid,agent,created_at])?;
            }
            tx.execute("INSERT OR IGNORE INTO sync_origins(entity_type,entity_id,machine_id,os_type) VALUES ('memory',?1,?2,?3)", params![id,machine,os])?;
            let hash = sha256_hex(&format!("{id}:{line}"));
            let workspace = repo_fingerprint
                .as_ref()
                .map(|fingerprint| format!("repo:{}", fingerprint.to_lowercase()));
            let mode = if crate::engine::preferences::is_personal_preference(scope, code, line) { "explicit" } else { "passive" };
            let added = tx.query_row("INSERT INTO memories(id,compact_code,compact_line,content_sha256,scope,source_agent,
                source_session_id,ingest_mode,created_at,updated_at,last_accessed_at,valid_from,valid_to,workspace_hash)
                VALUES (?1,?2,?3,?4,?5,?6,?7,?12,?8,?8,?8,COALESCE(?9,?8),?10,?11) ON CONFLICT(id) DO NOTHING
                RETURNING base_activation, status, valid_from",
                params![id,code,line,hash,scope,agent,session,created_at,valid_from,valid_to,workspace,mode],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).optional()?;
            let Some((base_activation, status, valid_from)) = added else {
                return Ok(());
            };
            if let Some(session) = &session {
                tx.execute("UPDATE sessions SET rolling_digest=substr(?1,1,400), last_active_at=max(last_active_at,?2)
                    WHERE session_id=?3 AND last_active_at<=?2", params![line,created_at,session])?;
            }
            tx.execute("INSERT INTO memories_fts(target_type,target_id,compact_text) VALUES ('memory',?1,?2)", params![id,crate::engine::lexical::index_body(line, workspace.as_deref())])?;
            if let Some(delta) = graph_delta.as_deref_mut() {
                delta.memories.push(StoredMemoryRow {
                    id: id.clone(),
                    compact_code: code.clone(),
                    compact_line: line.clone(),
                    scope: scope.clone(),
                    workspace_hash: workspace,
                    workspace_path: None,
                    source_agent: agent.clone(),
                    source_session_id: session,
                    base_activation,
                    status,
                    valid_from,
                    valid_to: *valid_to,
                });
            }
            let mut seen = HashSet::new();
            for keyword in keywords {
                let term = keyword.trim();
                let norm = term.to_lowercase();
                if term.is_empty() || !seen.insert(norm.clone()) {
                    continue;
                }
                tx.execute(
                    "INSERT INTO cues(id,term,norm_term,degree,created_at) VALUES (?1,?2,?3,1,?4)
                            ON CONFLICT(norm_term) DO UPDATE SET degree=degree+1",
                    params![sha256_hex(&norm), term, norm, created_at],
                )?;
                let (cue, cue_term): (String, String) = tx.query_row(
                    "SELECT id, term FROM cues WHERE norm_term=?1",
                    [&norm],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                tx.execute("INSERT INTO synapses(src_type,src_id,dst_type,dst_id,edge_type,weight,updated_at)
                            VALUES ('cue',?1,'memory',?2,'contains',?3,?5), ('memory',?2,'cue',?1,'contains',?4,?5)",
                    params![cue,id,CUE_TO_MEMORY_WEIGHT,MEMORY_TO_CUE_WEIGHT,created_at])?;
                if let Some(delta) = graph_delta.as_deref_mut() {
                    delta.cues.push(StoredCueRow {
                        id: cue.clone(),
                        term: cue_term,
                        norm_term: norm,
                        embedding: None,
                        degree: 0,
                    });
                    for (from_type, from, to_type, to, weight) in [
                        ("cue", &cue, "memory", &id, CUE_TO_MEMORY_WEIGHT),
                        ("memory", &id, "cue", &cue, MEMORY_TO_CUE_WEIGHT),
                    ] {
                        delta.synapses.push(StoredSynapseRow {
                            src_type: from_type.to_owned(),
                            src_id: from.clone(),
                            dst_type: to_type.to_owned(),
                            dst_id: to.clone(),
                            edge_type: "contains".to_owned(),
                            weight: weight as f32,
                        });
                    }
                }
            }
        }
        Payload::MemoryPatch {
            id,
            line,
            scope,
            status,
            valid_to,
            base_activation,
            updated_at,
        } => {
            let rid = remote_id(machine, id);
            let hash = sha256_hex(&format!("{rid}:{line}"));
            let changed = tx.execute(
                "UPDATE memories SET compact_line=?2, content_sha256=?3, scope=?4, status=?5,
                        valid_to=?6, base_activation=?7, updated_at=MAX(updated_at,?8)
                 WHERE id=?1",
                params![rid, line, hash, scope, status, valid_to, base_activation, updated_at],
            )?;
            if changed > 0 {
                tx.execute(
                    "DELETE FROM memories_fts WHERE target_type='memory' AND target_id=?1",
                    [&rid],
                )?;
                if status != "archived" {
                    let workspace: Option<String> = tx.query_row(
                        "SELECT workspace_hash FROM memories WHERE id=?1", [&rid], |r| r.get(0))?;
                    tx.execute(
                        "INSERT INTO memories_fts(target_type,target_id,compact_text) VALUES ('memory',?1,?2)",
                        params![rid, crate::engine::lexical::index_body(line, workspace.as_deref())],
                    )?;
                }
            }
        }
    }
    Ok(())
}
