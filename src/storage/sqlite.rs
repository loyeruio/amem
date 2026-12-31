use crate::config::{now_ts, sha256_hex, workspace_hash, EmbeddingIndex};
use crate::embedding::openai_compat::{bytes_to_f32_vec, f32_slice_to_bytes, validate_embedding};
use crate::engine::actr::compute_base_activation;
use crate::engine::memory_scope::{
    mark_session_scope, older_note_is_session_local, EXTRACTED_EVIDENCE_MARKER,
};
use crate::protocol::types::*;
use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use ulid::Ulid;

#[path = "bounded.rs"]
pub(crate) mod bounded;
#[path = "content_editing.rs"]
mod content_editing;
#[path = "evidence.rs"]
pub(crate) mod evidence;
#[path = "memory_body.rs"]
pub(crate) mod memory_body;
#[path = "memory_quality.rs"]
mod memory_quality;
#[path = "personal_preferences.rs"]
mod personal_preferences;
#[path = "profile_corpus.rs"]
pub(crate) mod profile_corpus;
#[path = "project_context.rs"]
pub(crate) mod project_context;
#[path = "project_review.rs"]
pub(crate) mod project_review;
#[path = "session_notes.rs"]
mod session_notes;
#[path = "session_roles.rs"]
mod session_roles;
#[path = "turn_annotation.rs"]
mod turn_annotation;
#[path = "wiki_browse.rs"]
mod wiki_browse;
pub(crate) use memory_quality::{MemoryInput, SemanticAction, SemanticCandidate};
pub(crate) use turn_annotation::{TurnAnnotation, TURN_ANNOTATION_PREFIX};
pub(crate) use wiki_browse::{WikiConversation, WikiListing};

pub(crate) struct SessionObservation<'a> {
    pub session_id: &'a str,
    pub agent_product: &'a str,
    pub workspace_path: Option<&'a str>,
    pub mission: Option<&'a str>,
    pub rolling_digest: Option<&'a str>,
    pub status: Option<&'a str>,
}
pub(crate) struct CursorUpdate<'a> {
    pub source_path: &'a str,
    pub adapter_name: &'a str,
    pub session_id: Option<&'a str>,
    pub previous_offset: u64,
    pub byte_offset: u64,
    pub reset: bool,
}

#[derive(Debug, Clone)]
pub struct StoredMemoryRow {
    pub id: String,
    pub compact_code: String,
    pub compact_line: String,
    pub scope: String,
    pub workspace_hash: Option<String>,
    pub workspace_path: Option<String>,
    pub source_agent: String,
    pub source_session_id: Option<String>,
    pub base_activation: f32,
    pub status: String,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct StoredWikiRow {
    pub id: String,
    pub slug: String,
    pub rel_path: String,
    pub title: String,
    pub compact_summary: String,
    pub scope: String,
    pub workspace_hash: Option<String>,
    pub headings: Vec<String>,
    #[allow(dead_code)]
    pub content_sha256: String,
    pub base_activation: f32,
}

#[derive(Debug, Clone)]
pub struct StoredCueRow {
    pub id: String,
    pub term: String,
    pub norm_term: String,
    pub embedding: Option<crate::engine::graph::QuantizedVec>,
    #[allow(dead_code)]
    pub degree: u32,
}

#[derive(Debug, Clone)]
pub struct StoredSynapseRow {
    pub src_type: String,
    pub src_id: String,
    pub dst_type: String,
    pub dst_id: String,
    pub edge_type: String,
    pub weight: f32,
}

#[derive(Debug, Clone)]
pub struct GraphSnapshot {
    pub(crate) facts: FactVectors,
    pub cues: Vec<StoredCueRow>,
    pub memories: Vec<StoredMemoryRow>,
    pub wikis: Vec<StoredWikiRow>,
    pub synapses: Vec<StoredSynapseRow>,
}

// This cache belongs to the same SQLite snapshot as the visible facts. A
// paged request can only hydrate its selected primary keys, never a project scan.
#[derive(Debug, Default, Clone)]
pub(crate) struct FactVectors {
    pub model: String,
    pub items: Vec<(String, crate::engine::graph::QuantizedVec)>,
}

impl GraphSnapshot {
    pub(super) fn load_fact_vectors(
        &mut self,
        db: &Connection,
        index: &EmbeddingIndex,
    ) -> Result<()> {
        const VECTOR_BYTES: usize = 16 * 1024 * 1024;
        if self.memories.is_empty()
            || index.dimensions == 0
            || !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM memory_embeddings)",
                [],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(());
        }
        let mut stmt = db.prepare_cached(
            "SELECT embedding FROM memory_embeddings
             WHERE memory_id=?1 AND model_key=?2 AND length(embedding)=?3",
        )?;
        let mut facts = FactVectors {
            model: index.key.clone(),
            items: Vec::new(),
        };
        for memory in self.memories.iter().rev() {
            if facts.items.len() >= VECTOR_BYTES / index.dimensions {
                break;
            }
            if memory.scope != "project" || memory.status != "active" {
                continue;
            }
            let blob: Option<Vec<u8>> = stmt
                .query_row(params![memory.id, index.key, index.dimensions * 4], |row| {
                    row.get(0)
                })
                .optional()?;
            if let Some(bytes) = blob {
                let vector = bytes_to_f32_vec(&bytes);
                if validate_embedding(&vector, index.dimensions).is_ok() {
                    let mut encoded = crate::engine::graph::QuantizedVec::quantize(&vector);
                    let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
                    if norm.is_finite() && norm > 0.0 {
                        encoded.scale /= norm;
                        facts.items.push((memory.id.clone(), encoded));
                    }
                }
            }
        }
        self.facts = facts;
        Ok(())
    }
}

fn load_cues(conn: &Connection, index: &EmbeddingIndex) -> Result<Vec<StoredCueRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, term, norm_term,
                CASE WHEN embedding_dim=?1 AND embedding_model=?2 AND length(embedding)=?3
                     THEN embedding END AS vector, degree
         FROM cues",
    )?;
    let rows = stmt.query_map(
        params![
            index.dimensions as i64,
            index.key,
            (index.dimensions * std::mem::size_of::<f32>()) as i64
        ],
        |row| {
            let blob: Option<Vec<u8>> = row.get(3)?;
            let embedding = blob.and_then(|bytes| {
                let decoded = bytes_to_f32_vec(&bytes);
                validate_embedding(&decoded, index.dimensions)
                    .ok()
                    .map(|_| crate::engine::graph::QuantizedVec::quantize(&decoded))
            });
            Ok(StoredCueRow {
                id: row.get(0)?,
                term: row.get(1)?,
                norm_term: row.get(2)?,
                embedding,
                degree: row.get::<_, i64>(4)?.max(0) as u32,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn read_synapse(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredSynapseRow> {
    Ok(StoredSynapseRow {
        src_type: row.get(0)?,
        src_id: row.get(1)?,
        dst_type: row.get(2)?,
        dst_id: row.get(3)?,
        edge_type: row.get(4)?,
        weight: row.get(5)?,
    })
}

fn read_stored_memory(
    row: &rusqlite::Row<'_>,
    evidence_column: usize,
) -> rusqlite::Result<StoredMemoryRow> {
    let mut memory = StoredMemoryRow {
        id: row.get(0)?,
        compact_code: row.get(1)?,
        compact_line: row.get(2)?,
        scope: row.get(3)?,
        workspace_hash: row.get(4)?,
        workspace_path: row.get(5)?,
        source_agent: row.get(6)?,
        source_session_id: row.get(7)?,
        base_activation: row.get(8)?,
        status: row.get(9)?,
        valid_from: row.get(10)?,
        valid_to: row.get(11)?,
    };
    let evidence: Option<String> = row.get(evidence_column)?;
    if older_note_is_session_local(
        &memory.scope,
        &memory.compact_line,
        evidence.as_deref(),
        memory.source_session_id.is_some(),
    ) {
        memory.scope = "session".into();
        mark_session_scope(&mut memory.compact_code);
        mark_session_scope(&mut memory.compact_line);
    }
    Ok(memory)
}

#[derive(Debug, Clone)]
pub struct InsertMemoryOutcome {
    pub memory_id: String,
    pub deduplicated: bool,
    #[allow(dead_code)]
    pub cue_ids: Vec<(String, String)>,
    pub pending_cues: Vec<(String, String)>,
}

#[derive(Clone)]
pub struct SqliteStore {
    pub(crate) roles: session_roles::Roles,
    pub(crate) evidence_dir: Option<std::path::PathBuf>,
    pub(crate) projects: Arc<super::project_identity::ProjectIndex>,
    pub(super) conn: Arc<Mutex<Connection>>,
    pub(crate) semantic_writes: Arc<tokio::sync::Mutex<()>>,
    // One scan cursor per open library, reset on embedding space changes.
    cue_scan: Arc<Mutex<(String, usize, i64)>>,
}

impl SqliteStore {
    pub(crate) fn import_history(
        &self,
        sessions: &[super::history::HistorySession],
    ) -> Result<super::history::HistoryImport> {
        super::history::ingest(
            &mut self.conn.lock().expect("sqlite lock poisoned"),
            sessions,
        )
    }

    pub(crate) fn history_text(&self, id: &str) -> Result<Option<super::history::HistoryText>> {
        Ok(
            super::history::text(&self.conn.lock().expect("sqlite lock poisoned"), id)?.map(
                |mut entry| {
                    if let Some(note) = TurnAnnotation::from_raw(&entry.text) {
                        entry.text = format!("{}\n\n来源摘录\n{}", note.text, note.evidence);
                    }
                    entry
                },
            ),
        )
    }

    pub(crate) fn session_workspace(&self, id: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn
            .query_row(
                "SELECT workspace_path FROM sessions WHERE session_id=?1",
                [id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn quarantine_history_noise(
        &self,
        apply: bool,
    ) -> Result<super::history::NoiseReport> {
        super::history::quarantine_noise(
            &mut self.conn.lock().expect("sqlite lock poisoned"),
            apply,
        )
    }

    pub(crate) fn optimize_history_index(&self) -> Result<serde_json::Value> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let stats = || -> rusqlite::Result<(i64, i64)> {
            Ok((
                conn.query_row(
                    "SELECT COUNT(DISTINCT segid) FROM memories_fts_idx",
                    [],
                    |row| row.get(0),
                )?,
                conn.query_row("PRAGMA freelist_count", [], |row| row.get(0))?,
            ))
        };
        let (segments_before, free_pages_before) = stats()?;
        if segments_before > 1 {
            conn.execute(
                "INSERT INTO memories_fts(memories_fts) VALUES ('optimize')",
                [],
            )?;
        }
        let (segments_after, free_pages_after) = stats()?;
        Ok(serde_json::json!({
            "segments_before": segments_before,
            "segments_after": segments_after,
            "free_pages_before": free_pages_before,
            "free_pages_after": free_pages_after,
        }))
    }

    pub(crate) fn history_wiki_material(&self) -> Result<Vec<super::history::WikiMaterial>> {
        super::history::wiki_material(&self.conn.lock().expect("sqlite lock poisoned"))
    }

    pub(crate) fn link_history_wiki(&self, wiki: &str, ids: &[String], draft: bool) -> Result<()> {
        super::history::link_wiki(
            &mut self.conn.lock().expect("sqlite lock poisoned"),
            wiki,
            ids,
            draft,
        )
    }

    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut conn =
            Connection::open(path).with_context(|| format!("failed to open {:?}", path))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA cache_size = -16000;
             PRAGMA temp_store = MEMORY;
             PRAGMA wal_autocheckpoint = 1000;",
        )?;
        let migration = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let memories_exist: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'memories')",
            [],
            |row| row.get(0),
        )?;
        if memories_exist {
            let columns: Vec<String> = migration
                .prepare("PRAGMA table_info(memories)")?
                .query_map([], |row| row.get(1))?
                .collect::<std::result::Result<_, _>>()?;
            if !columns.iter().any(|column| column == "valid_from") {
                migration.execute("ALTER TABLE memories ADD COLUMN valid_from INTEGER", [])?;
            }
            if !columns.iter().any(|column| column == "valid_to") {
                migration.execute("ALTER TABLE memories ADD COLUMN valid_to INTEGER", [])?;
            }
        }
        migration.execute_batch(include_str!("schema.sql"))?;
        // Keep existing hits searchable without guessing who wrote them.
        let has_role: bool = migration.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('transcript_search_rows') WHERE name='role')",
            [],
            |row| row.get(0),
        )?;
        if !has_role {
            migration.execute(
                "ALTER TABLE transcript_search_rows ADD COLUMN role TEXT",
                [],
            )?;
        }
        memory_quality::migrate(&migration)?;
        migration.execute(
            "UPDATE memories SET valid_from = created_at WHERE valid_from IS NULL",
            [],
        )?;
        migration.commit()?;
        Ok(Self {
            roles: session_roles::Roles::install(&conn)?,
            conn: Arc::new(Mutex::new(conn)),
            semantic_writes: Arc::new(tokio::sync::Mutex::new(())),
            projects: Default::default(),
            evidence_dir: None,
            cue_scan: Default::default(),
        })
    }

    pub fn upsert_session(
        &self,
        session_id: &str,
        agent_product: &str,
        workspace_path: Option<&str>,
        mission: Option<&str>,
        rolling_digest: Option<&str>,
        status: &str,
    ) -> Result<()> {
        self.observe_session(
            session_id,
            agent_product,
            workspace_path,
            mission,
            rolling_digest.filter(|text| !text.is_empty()),
            Some(status),
        )
    }

    pub(crate) fn observe_session(
        &self,
        session_id: &str,
        agent_product: &str,
        workspace_path: Option<&str>,
        mission: Option<&str>,
        rolling_digest: Option<&str>,
        status: Option<&str>,
    ) -> Result<()> {
        self.observe_session_with_times(
            crate::storage::sqlite::SessionObservation {
                session_id,
                agent_product,
                workspace_path,
                mission,
                rolling_digest,
                status,
            },
            None,
            false,
        )
    }

    pub(crate) fn observe_session_with_times(
        &self,
        observation: SessionObservation<'_>,
        times: Option<(i64, i64)>,
        replace_observed_times: bool,
    ) -> Result<()> {
        let SessionObservation {
            session_id,
            agent_product,
            workspace_path,
            mission,
            rolling_digest,
            status,
        } = observation;
        let now = now_ts();
        let (started, last_active) = times.unwrap_or((now, now));
        let ws_hash = workspace_hash(workspace_path);
        let rolling_digest = rolling_digest.and_then(|text| {
            if text.trim().is_empty() {
                Some(String::new())
            } else {
                crate::quality::session_digest(text)
            }
        });
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        conn.execute(
            "INSERT INTO sessions (session_id, agent_product, workspace_hash, workspace_path, mission, rolling_digest, status, started_at, last_active_at)
             VALUES (?1, ?2, ?3, ?4, ?5, COALESCE(?6, ''), COALESCE(?7, 'active'), ?8, ?9)
             ON CONFLICT(session_id) DO UPDATE SET
               agent_product = excluded.agent_product,
               workspace_hash = CASE WHEN ?11 AND excluded.agent_product = 'workbuddy'
                  THEN excluded.workspace_hash ELSE COALESCE(excluded.workspace_hash, sessions.workspace_hash) END,
               workspace_path = CASE WHEN ?11 AND excluded.agent_product = 'workbuddy'
                  THEN excluded.workspace_path ELSE COALESCE(excluded.workspace_path, sessions.workspace_path) END,
               mission = CASE WHEN excluded.mission != '' THEN excluded.mission ELSE sessions.mission END,
               rolling_digest = COALESCE(?6, sessions.rolling_digest),
               status = COALESCE(?7, sessions.status),
               started_at = CASE WHEN ?10 AND ?11 THEN excluded.started_at
                 WHEN ?10 THEN MIN(sessions.started_at, excluded.started_at) ELSE sessions.started_at END,
               last_active_at = CASE WHEN ?10 AND NOT ?11 THEN MAX(sessions.last_active_at, excluded.last_active_at)
                 ELSE excluded.last_active_at END
             WHERE NOT (excluded.agent_product = 'cursor' AND sessions.agent_product = 'grok-build')
               AND (?11 OR NOT ?10 OR excluded.last_active_at >= sessions.last_active_at OR trim(sessions.mission) = '')",
            params![
                session_id,
                agent_product,
                ws_hash,
                workspace_path,
                mission.unwrap_or(""),
                rolling_digest,
                status,
                started,
                last_active,
                times.is_some(),
                replace_observed_times,
            ],
        )?;
        Ok(())
    }

    pub fn list_sessions(
        &self,
        workspace_path: Option<&str>,
        exclude_session: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionSummary>> {
        let scope = self.projects.scope(workspace_path);
        let ws_hash = (!scope.hashes.is_empty())
            .then(|| serde_json::to_string(&scope.hashes))
            .transpose()?;
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut out = Vec::new();
        let mut stmt = conn.prepare(&format!(
            "SELECT session_id, agent_product, workspace_path, mission, rolling_digest, status, last_active_at
             FROM sessions s
             WHERE {} AND {} AND (?1 IS NULL OR workspace_hash IN (SELECT value FROM json_each(?1)))
               AND (?2 IS NULL OR session_id != ?2)
             ORDER BY last_active_at DESC
             LIMIT ?3",
            super::chain::PRIMARY_SESSION, super::chain::HAS_NATIVE_SESSION,
        ))?;
        let rows = stmt.query_map(params![ws_hash, exclude_session, limit as i64], |r| {
            Ok(SessionSummary {
                session_id: r.get(0)?,
                agent_product: r.get(1)?,
                workspace_path: r.get(2)?,
                mission: crate::quality::mission_text(&r.get::<_, String>(3)?),
                rolling_digest: r.get(4)?,
                status: r.get(5)?,
                last_active_at: r.get(6)?,
            })
        })?;
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// Resolve only active, model-extracted facts still belonging to this source.
    /// The history file itself never stores copies of notes, quotes or titles.
    pub(crate) fn consolidation_preview(
        &self,
        session: &str,
        ids: &[String],
    ) -> Result<Option<serde_json::Value>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let Some((agent, title)) = conn
            .query_row(
                "SELECT agent_product,substr(mission,1,256) FROM sessions WHERE session_id=?1",
                [session],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut stmt = conn.prepare_cached(
            "SELECT raw_content FROM memories WHERE id=?1 AND source_session_id=?2
             AND ingest_mode='passive' AND status='active' AND COALESCE(valid_from,created_at)<=?3 AND (valid_to IS NULL OR valid_to>?3)",
        )?;
        let mut facts = Vec::new();
        for id in ids.iter().take(6) {
            let raw = stmt
                .query_row(params![id, session, now_ts()], |r| {
                    r.get::<_, Option<String>>(0)
                })
                .optional()?
                .flatten();
            if let Some((fact, quote)) = raw
                .as_deref()
                .and_then(|raw| raw.split_once(EXTRACTED_EVIDENCE_MARKER))
            {
                facts.push(serde_json::json!({
                    "fact": crate::quality::redact(fact).chars().take(240).collect::<String>(),
                    "quote": crate::quality::redact(quote).chars().take(240).collect::<String>(),
                }));
            }
        }
        Ok(Some(
            serde_json::json!({"agent":agent, "title":crate::quality::redact(&crate::quality::mission_text(&title)).chars().take(72).collect::<String>(), "facts":facts}),
        ))
    }

    pub fn get_session_detail(&self, session_id: &str) -> Result<Option<SessionDetailResponse>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let session = conn
            .query_row(
                "SELECT session_id, agent_product, workspace_path, mission, rolling_digest, status, last_active_at
                 FROM sessions WHERE session_id = ?1",
                params![session_id],
                |r| {
                    Ok(SessionSummary {
                        session_id: r.get(0)?,
                        agent_product: r.get(1)?,
                        workspace_path: r.get(2)?,
                        mission: crate::quality::mission_text(&r.get::<_,String>(3)?),
                        rolling_digest: r.get(4)?,
                        status: r.get(5)?,
                        last_active_at: r.get(6)?,
                    })
                },
            )
            .optional()?;
        let Some(session) = session else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(
            "SELECT id, compact_code, compact_line, scope, source_agent, source_session_id, workspace_path,
                    CASE WHEN ingest_mode='passive' AND scope IN ('global','project') AND id NOT GLOB 'history-*'
                              AND instr(raw_content, ?2)>0 THEN substr(raw_content,1,900) END
             FROM memories
             WHERE source_session_id = ?1 AND status != 'archived'
             ORDER BY created_at DESC LIMIT 15",
        )?;
        let rows = stmt.query_map(params![session_id, EXTRACTED_EVIDENCE_MARKER], |r| {
            let mut hit = MemoryHit {
                memory_id: r.get(0)?,
                score: 1.0,
                compact_code: r.get(1)?,
                compact_line: r.get(2)?,
                scope: r.get(3)?,
                source_agent: r.get(4)?,
                source_session_id: r.get(5)?,
                workspace_path: r.get(6)?,
                triggered_by: vec!["session_peek".to_string()],
            };
            let evidence: Option<String> = r.get(7)?;
            if older_note_is_session_local(&hit.scope, &hit.compact_line, evidence.as_deref(), true)
            {
                hit.scope = "session".into();
                mark_session_scope(&mut hit.compact_code);
                mark_session_scope(&mut hit.compact_line);
            }
            Ok(hit)
        })?;
        let mut recent_memories = Vec::new();
        for row in rows {
            recent_memories.push(row?);
        }
        Ok(Some(SessionDetailResponse {
            session,
            recent_memories,
        }))
    }

    pub fn chain_overview(
        &self,
        agent: Option<&str>,
        term: &str,
        offset: usize,
    ) -> Result<super::chain::ChainOverview> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        super::chain::overview(&conn, agent, term, offset)
    }

    #[cfg(test)]
    pub(crate) fn search_session_catalog(
        &self,
        agent: Option<&str>,
        term: &str,
        offset: usize,
        names_only: bool,
        native_titles: &[String],
        background: bool,
    ) -> Result<super::chain::ChainOverview> {
        self.filtered_catalog(
            crate::storage::chain::CatalogQuery {
                agent,
                term,
                offset,
                names_only,
                native_titles,
                background,
            },
            &Default::default(),
        )
    }

    pub(crate) fn filtered_catalog(
        &self,
        query: super::chain::CatalogQuery<'_>,
        filter: &super::chain::SessionFilter,
    ) -> Result<super::chain::ChainOverview> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let scope = filter.resolve(&conn, &self.projects)?;
        super::chain::search_overview(&conn, query, scope.as_deref())
    }

    pub(crate) fn cached_extraction(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn.query_row(
            "SELECT response_text FROM llm_response_cache WHERE cache_key=?1 AND created_at>=?2",
            params![key, now_ts() - 7 * 86_400], |row| row.get(0),
        ).optional()?)
    }

    pub(crate) fn cache_extraction(&self, key: &str, response: &str) -> Result<()> {
        if response.len() > 64 * 1024 {
            return Ok(());
        }
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction = conn.transaction()?;
        let now = now_ts();
        transaction.execute(
            "INSERT INTO llm_response_cache(cache_key,response_text,created_at) VALUES (?1,?2,?3)
             ON CONFLICT(cache_key) DO UPDATE SET response_text=excluded.response_text,created_at=excluded.created_at",
            params![key, response, now],
        )?;
        transaction.execute("DELETE FROM llm_response_cache WHERE created_at < ?1 OR cache_key IN (
            SELECT cache_key FROM llm_response_cache ORDER BY created_at DESC, cache_key LIMIT -1 OFFSET 512
        )", [now - 7 * 86_400])?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn recent_sessions(
        &self,
        since: i64,
        now: i64,
        limit: usize,
    ) -> Result<Vec<super::chain::RecentSession>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        super::chain::recent_sessions(&conn, since, now, limit)
    }

    pub(crate) fn continuation_evidence(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<MemoryHit>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare_cached(
            "SELECT id,compact_code,compact_line,scope,source_agent,workspace_path,
                    CASE WHEN ingest_mode='passive' AND id NOT GLOB 'history-*'
                              AND instr(raw_content, ?3)>0 THEN substr(raw_content,1,900) END
             FROM memories WHERE source_session_id=?1 AND status IN ('active','consolidated')
               AND scope IN ('global','project')
               AND COALESCE(valid_from,created_at)<=?2 AND (valid_to IS NULL OR valid_to>?2)
             ORDER BY created_at DESC,id DESC LIMIT 24",
        )?;
        let rows = stmt.query_map(params![session_id, now, EXTRACTED_EVIDENCE_MARKER], |row| {
            let hit = MemoryHit {
                memory_id: row.get(0)?,
                compact_code: row.get(1)?,
                compact_line: row.get(2)?,
                scope: row.get(3)?,
                source_agent: row.get(4)?,
                source_session_id: Some(session_id.to_owned()),
                workspace_path: row.get(5)?,
                score: 1.0,
                triggered_by: vec!["session_continuation".into()],
            };
            let evidence: Option<String> = row.get(6)?;
            Ok((!older_note_is_session_local(
                &hit.scope,
                &hit.compact_line,
                evidence.as_deref(),
                true,
            ))
            .then_some(hit))
        })?;
        let mut hits = Vec::new();
        for row in rows {
            if let Some(hit) = row? {
                hits.push(hit);
            }
            if hits.len() == 12 {
                break;
            }
        }
        Ok(hits)
    }

    pub(crate) fn recall_origins<'a>(
        &self,
        memory_ids: impl Iterator<Item = &'a str>,
    ) -> Result<HashMap<String, super::chain::RecallOrigin>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        super::chain::recall_origins(&conn, memory_ids)
    }

    pub(crate) fn progress_tail(
        &self,
        anchor: &str,
        query: &str,
        candidates: &[&str],
        now: i64,
    ) -> Result<Option<crate::protocol::types::ProgressTail>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        super::chain::progress_tail(&conn, anchor, query, candidates, now)
    }

    pub fn session_chain(
        &self,
        id: &str,
        offset: usize,
    ) -> Result<Option<super::chain::SessionChain>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        super::chain::session_chain(&conn, id, offset)
    }

    pub(crate) fn project_sessions(
        &self,
        query: &str,
        agents: &[&str],
        version: Option<&str>,
        expected_workspace: Option<&str>,
    ) -> Result<Option<super::chain::ProjectSessions>> {
        let scope = self.projects.scope(expected_workspace);
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        if let Some(group) = scope
            .hashes
            .first()
            .and_then(|key| self.projects.group(key))
        {
            return super::chain::linked_sessions(&conn, query, agents, version, group, &scope);
        }
        let mut result =
            super::chain::project_sessions(&conn, query, agents, version, expected_workspace)?;
        if let Some(project) = result.as_mut() {
            project
                .sessions
                .retain(|item| scope.allows_path(item.session.workspace_path.as_deref()));
        }
        Ok(result.filter(|project| !project.sessions.is_empty()))
    }

    pub(crate) fn evidence_time(
        &self,
        node: Option<&str>,
        at: Option<i64>,
    ) -> Result<Option<(String, i64)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let (memory, wiki) = node.map_or((None, None), |node| {
            (node.strip_prefix("memory:"), node.strip_prefix("wiki:"))
        });
        Ok(conn
            .query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', recorded, 'unixepoch'), recorded
             FROM (SELECT COALESCE(?1,
                 (SELECT created_at FROM memories WHERE id=?2),
                 (SELECT updated_at FROM wiki_pages WHERE id=?3)) AS recorded)
             WHERE recorded IS NOT NULL",
                params![at, memory, wiki],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub(crate) fn session_source(&self, session_id: &str) -> Result<Option<(String, String)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let source = conn.query_row(&format!(
            "SELECT adapter_name,source_path FROM ingest_cursors i WHERE session_id=?1 AND parse_ok_count>0
               AND (adapter_name != 'cursor' OR {})
             ORDER BY (adapter_name = 'grok-build') DESC,
                (adapter_name = 'claude-code' AND replace(source_path, char(92), '/') LIKE '%/backups/migration-%') ASC,
                updated_at DESC,source_path LIMIT 1",
            super::chain::CURSOR_TRANSCRIPT_SOURCE,
        ),
            [session_id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?;
        if source.is_some() {
            return Ok(source);
        }
        Ok(conn.query_row(
            "SELECT 'claude-history',source_path FROM claude_history_sources WHERE session_id=?1
             UNION ALL SELECT 'opencode',source_path FROM opencode_sources WHERE session_id=?1 AND active=1
             UNION ALL SELECT adapter,source_path FROM external_session_sources WHERE session_id=?1 AND active=1 LIMIT 1",
            [session_id], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional()?)
    }

    pub(crate) fn trae_summary_sources(&self, session_id: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT source_path FROM ingest_cursors
             WHERE session_id=?1 AND adapter_name='trae-summary' AND parse_ok_count>0
             ORDER BY updated_at DESC, source_path LIMIT 32",
        )?;
        let paths = stmt.query_map([session_id], |row| row.get(0))?;
        Ok(paths.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn codex_rollout_sessions(&self, rollout_id: &str) -> Result<Vec<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT DISTINCT session_id FROM ingest_cursors
             WHERE adapter_name='codex' AND parse_ok_count>0 AND (
                 lower(session_id)='codex:' || ?1
                 OR substr(lower(session_id), -37) IN ('-' || ?1, '_' || ?1)
             )
             ORDER BY session_id",
        )?;
        let ids = stmt.query_map([rollout_id], |row| row.get(0))?;
        Ok(ids.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn register_opencode_source(&self, session: &str, path: &str) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        conn.execute(
            "INSERT INTO opencode_sources(session_id,source_path) VALUES(?1,?2)
             ON CONFLICT(session_id) DO UPDATE SET source_path=excluded.source_path,active=1",
            params![session, path],
        )?;
        Ok(())
    }

    pub(crate) fn reconcile_opencode_sessions(&self, path: &str, ids: &[String]) -> Result<usize> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let ids = serde_json::to_string(ids)?;
        Ok(conn.execute(
            "UPDATE opencode_sources SET active=(session_id IN (SELECT value FROM json_each(?2)))
             WHERE source_path=?1 AND active!=(session_id IN (SELECT value FROM json_each(?2)))",
            params![path, ids],
        )?)
    }

    pub(crate) fn register_external_source(
        &self,
        session: &str,
        adapter: &str,
        path: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        conn.execute(
            "INSERT INTO external_session_sources(session_id,adapter,source_path) VALUES(?1,?2,?3)
             ON CONFLICT(session_id) DO UPDATE SET adapter=excluded.adapter,source_path=excluded.source_path,active=1
             WHERE external_session_sources.active=0 OR external_session_sources.source_path!=excluded.source_path",
            params![session, adapter, path],
        )?;
        Ok(())
    }

    pub(crate) fn reconcile_external_sessions(
        &self,
        path: &str,
        adapter: &str,
        ids: &[String],
    ) -> Result<usize> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let ids = serde_json::to_string(ids)?;
        Ok(conn.execute(
            "UPDATE external_session_sources SET active=0
             WHERE source_path=?1 AND adapter=?2 AND active=1 AND session_id NOT IN (SELECT value FROM json_each(?3))",
            params![path, adapter, ids],
        )?)
    }

    pub(crate) fn annotation_sessions(&self, id: Option<&str>) -> Result<Vec<SessionSummary>> {
        self.recent_annotation_sessions(id, -1)
    }

    pub(crate) fn recent_annotation_sessions(
        &self,
        id: Option<&str>,
        limit: i64,
    ) -> Result<Vec<SessionSummary>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(&format!(
            "SELECT s.session_id,s.agent_product,s.workspace_path,s.mission,s.rolling_digest,s.status,s.last_active_at
             FROM sessions s JOIN (
                 SELECT DISTINCT session_id FROM ingest_cursors i WHERE parse_ok_count > 0
                   AND adapter_name != 'trae-summary' AND (adapter_name != 'cursor' OR {})
                 UNION SELECT session_id FROM opencode_sources WHERE active=1
                 UNION SELECT session_id FROM external_session_sources WHERE active=1
             ) available ON available.session_id=s.session_id
             WHERE {} AND ((?1 IS NULL AND {}) OR s.session_id=?1)
             ORDER BY s.last_active_at DESC,s.session_id LIMIT ?2",
            super::chain::CURSOR_TRANSCRIPT_SOURCE,
            super::chain::HAS_NATIVE_SESSION, super::chain::PRIMARY_SESSION,
        ))?;
        let rows = stmt.query_map(params![id, limit], |row| {
            Ok(SessionSummary {
                session_id: row.get(0)?,
                agent_product: row.get(1)?,
                workspace_path: row.get(2)?,
                mission: crate::quality::mission_text(&row.get::<_, String>(3)?),
                rolling_digest: row.get(4)?,
                status: row.get(5)?,
                last_active_at: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn get_cursor(&self, source_path: &str) -> Result<u64> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let offset: Option<i64> = conn
            .query_row(
                "SELECT byte_offset FROM ingest_cursors WHERE source_path = ?1",
                params![source_path],
                |r| r.get(0),
            )
            .optional()?;
        Ok(offset.unwrap_or(0).max(0) as u64)
    }

    pub(crate) fn session_for_source(&self, path: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn
            .query_row(
                "SELECT session_id FROM ingest_cursors WHERE source_path=?1",
                [path],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    pub(crate) fn update_cursor(
        &self,
        update: CursorUpdate<'_>,
        health: &ParseActivity,
    ) -> Result<Option<(CollectorDrift, bool)>> {
        let CursorUpdate {
            source_path,
            adapter_name,
            session_id,
            previous_offset,
            byte_offset,
            reset,
        } = update;
        let now = now_ts();
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction =
            conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (stored_offset, ok, err, previous_failures): (i64, i64, i64, i64) = transaction
            .query_row(
                "SELECT byte_offset,parse_ok_count,parse_err_count,consecutive_parse_errors
                 FROM ingest_cursors WHERE source_path=?1",
                [source_path],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?
            .unwrap_or_default();
        if stored_offset.max(0) as u64 != previous_offset {
            return Ok(None);
        }
        let prefix = if reset { 0 } else { previous_failures };
        let trailing = if health.valid == 0 {
            prefix.saturating_add(health.trailing_failures)
        } else {
            health.trailing_failures
        };
        let ok = ok.saturating_add(health.valid);
        let err = err.saturating_add(health.invalid);
        transaction.execute(
            "INSERT INTO ingest_cursors (
                source_path, adapter_name, session_id, byte_offset, updated_at,
                parse_ok_count,parse_err_count,consecutive_parse_errors
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(source_path) DO UPDATE SET
               adapter_name = excluded.adapter_name,
               session_id = COALESCE(excluded.session_id, ingest_cursors.session_id),
               byte_offset = excluded.byte_offset,
               updated_at = excluded.updated_at,
               parse_ok_count = excluded.parse_ok_count,
               parse_err_count = excluded.parse_err_count,
               consecutive_parse_errors = excluded.consecutive_parse_errors",
            params![
                source_path,
                adapter_name,
                session_id,
                byte_offset as i64,
                now,
                ok,
                err,
                trailing
            ],
        )?;
        transaction.commit()?;
        let drift = trailing >= PARSER_DRIFT_LIMIT;
        let was_drift = previous_failures >= PARSER_DRIFT_LIMIT;
        let peak = health
            .longest_failure_run
            .max(prefix.saturating_add(health.leading_failures));
        let event = drift != was_drift || (!was_drift && peak >= PARSER_DRIFT_LIMIT);
        Ok(event.then(|| {
            (
                CollectorDrift {
                    adapter: adapter_name.to_owned(),
                    source: collector_source_name(source_path),
                    parse_ok_count: ok,
                    parse_err_count: err,
                    consecutive_failures: if drift || was_drift { trailing } else { peak },
                },
                drift,
            )
        }))
    }

    pub(crate) fn insert_memory_with_cues(
        &self,
        input: &MemoryInput<'_>,
    ) -> Result<InsertMemoryOutcome> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction =
            conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let result = Self::insert_memory(&transaction, input, None)?;
        transaction.commit()?;
        Ok(result)
    }

    fn insert_memory(
        conn: &Connection,
        input: &MemoryInput<'_>,
        revision_of: Option<&str>,
    ) -> Result<InsertMemoryOutcome> {
        let MemoryInput {
            compact_code,
            compact_line,
            raw_content,
            scope,
            workspace_path,
            source_agent,
            source_session_id,
            ingest_mode,
            importance,
            ..
        } = *input;
        let now = now_ts();
        let ws_hash = workspace_hash(workspace_path);
        // Preserve old dedup keys for lossless previews. A shortened preview
        // cannot establish that two explicit conclusions are identical.
        let signature = if compact_line.contains('…')
            && memory_body::MemoryBody::encoded(Some(raw_content)).is_some()
        {
            format!("{compact_line}\n{raw_content}")
        } else {
            compact_line.to_owned()
        };
        let legacy_hash = sha256_hex(&signature);
        let isolated_session =
            source_session_id.filter(|_| matches!(scope, "session" | "ephemeral"));
        let original_hash = isolated_session.map_or_else(
            || legacy_hash.clone(),
            |session| sha256_hex(&format!("{signature}\nsource-session:{session}")),
        );
        let reuse_expired_signature = if revision_of.is_some() {
            conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM memories
                    WHERE content_sha256=?1 AND scope=?2 AND workspace_hash IS ?3
                      AND (status!='active' OR valid_to<=?4))",
                params![original_hash, scope, ws_hash, now],
                |row| row.get::<_, bool>(0),
            )?
        } else {
            false
        };
        let content_hash = if let Some(prior) = revision_of.filter(|_| reuse_expired_signature) {
            sha256_hex(&format!("{compact_line}\nrevision-of:{prior}"))
        } else {
            original_hash
        };

        // Ensure session exists if provided
        if let Some(sid) = source_session_id {
            conn.execute(
                "INSERT OR IGNORE INTO sessions (session_id, agent_product, workspace_hash, workspace_path, mission, rolling_digest, status, started_at, last_active_at)
                 VALUES (?1, ?2, ?3, ?4, '', '', 'active', ?5, ?5)",
                params![sid, source_agent, ws_hash, workspace_path, now],
            )?;
        }

        let mut existing_id: Option<String> = conn
            .query_row(
                "SELECT id FROM memories
                 WHERE content_sha256 = ?1 AND scope = ?2 AND COALESCE(workspace_hash, '') = COALESCE(?3, '')",
                params![content_hash, scope, ws_hash],
                |r| r.get(0),
            )
            .optional()?;
        if let (None, Some(session)) = (&existing_id, isolated_session) {
            existing_id = conn.query_row(
                "SELECT id FROM memories WHERE content_sha256=?1 AND scope=?2 AND workspace_hash IS ?3 AND source_session_id=?4",
                params![legacy_hash, scope, ws_hash, session],
                |row| row.get(0),
            ).optional()?;
        }

        if let Some(eid) = existing_id {
            conn.execute(
                "UPDATE memories SET access_count = access_count + 1, last_accessed_at = ?1, updated_at = ?1 WHERE id = ?2",
                params![now, eid],
            )?;
            return Ok(InsertMemoryOutcome {
                memory_id: eid,
                deduplicated: true,
                cue_ids: Vec::new(),
                pending_cues: Vec::new(),
            });
        }

        let mem_id = Ulid::new().to_string();
        conn.execute(
            "INSERT INTO memories (
                id, compact_code, compact_line, raw_content, content_sha256,
                scope, workspace_hash, workspace_path, source_agent, source_session_id,
                ingest_mode, importance, base_activation, access_count,
                last_accessed_at, created_at, updated_at, status, valid_from, valid_to
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0.0, 1, ?13, ?13, ?13, 'active', ?13, NULL)",
            params![
                mem_id,
                compact_code,
                compact_line,
                raw_content,
                content_hash,
                scope,
                ws_hash,
                workspace_path,
                source_agent,
                source_session_id,
                ingest_mode,
                importance,
                now
            ],
        )?;

        Self::index_inserted_memory(conn, &mem_id, input, now)
    }

    pub(crate) fn index_inserted_memory(
        conn: &Connection,
        mem_id: &str,
        input: &MemoryInput<'_>,
        now: i64,
    ) -> Result<InsertMemoryOutcome> {
        let MemoryInput {
            compact_line,
            source_agent,
            source_session_id,
            keywords,
            ..
        } = *input;
        conn.execute(
            "INSERT INTO memories_fts (target_type, target_id, compact_text) VALUES ('memory', ?1, ?2)",
            params![mem_id, crate::engine::lexical::index_body(compact_line, workspace_hash(input.workspace_path).as_deref())],
        )?;

        conn.execute(
            "INSERT INTO activation_logs (target_type, target_id, source_agent, source_session_id, event_type, delta_weight, triggered_cues, created_at)
             VALUES ('memory', ?1, ?2, ?3, 'create', 0.0, ?4, ?5)",
            params![
                mem_id,
                source_agent,
                source_session_id,
                serde_json::to_string(keywords).unwrap_or_else(|_| "[]".to_string()),
                now
            ],
        )?;

        Self::index_memory_cues(conn, mem_id, keywords, now)
    }

    fn index_memory_cues(
        conn: &Connection,
        mem_id: &str,
        keywords: &[String],
        now: i64,
    ) -> Result<InsertMemoryOutcome> {
        let mut cue_ids: Vec<(String, String)> = Vec::new();
        let mut pending_cues: Vec<(String, String)> = Vec::new();

        for raw_kw in keywords {
            let term = raw_kw.trim();
            if term.is_empty() {
                continue;
            }
            let norm = term.to_lowercase();
            let existing_cue: Option<(String, String)> = conn
                .query_row(
                    "SELECT id, embed_status FROM cues WHERE norm_term = ?1",
                    params![norm],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            let (cue_id, is_pending) = match existing_cue {
                Some((id, st)) => (id, st != "ready"),
                None => {
                    let cid = Ulid::new().to_string();
                    conn.execute(
                        "INSERT INTO cues (id, term, norm_term, kind, degree, embed_status, created_at)
                         VALUES (?1, ?2, ?3, 'keyword', 0, 'pending', ?4)",
                        params![cid, term, norm, now],
                    )?;
                    (cid, true)
                }
            };

            // Bidirectional contains edges between cue and memory
            conn.execute(
                "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 VALUES ('cue', ?1, 'memory', ?2, 'contains', 0.85, 1, ?3)
                 ON CONFLICT DO UPDATE SET co_activation_cnt = co_activation_cnt + 1, updated_at = excluded.updated_at",
                params![cue_id, mem_id, now],
            )?;
            conn.execute(
                "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 VALUES ('memory', ?1, 'cue', ?2, 'contains', 0.65, 1, ?3)
                 ON CONFLICT DO UPDATE SET co_activation_cnt = co_activation_cnt + 1, updated_at = excluded.updated_at",
                params![mem_id, cue_id, now],
            )?;
            conn.execute(
                "UPDATE cues SET degree = degree + 1 WHERE id = ?1",
                params![cue_id],
            )?;

            if is_pending {
                pending_cues.push((cue_id.clone(), term.to_string()));
            }
            cue_ids.push((cue_id, term.to_string()));
        }

        // Co-occurrence edges among cues in the same memory
        for i in 0..cue_ids.len() {
            for j in (i + 1)..cue_ids.len() {
                let a = &cue_ids[i].0;
                let b = &cue_ids[j].0;
                for (u, v) in [(a, b), (b, a)] {
                    conn.execute(
                        "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                         VALUES ('cue', ?1, 'cue', ?2, 'co_occur', 0.35, 1, ?3)
                         ON CONFLICT DO UPDATE SET
                           weight = MIN(0.95, weight + 0.05),
                           co_activation_cnt = co_activation_cnt + 1,
                           updated_at = excluded.updated_at",
                        params![u, v, now],
                    )?;
                }
            }
        }

        Ok(InsertMemoryOutcome {
            memory_id: mem_id.to_owned(),
            deduplicated: false,
            cue_ids,
            pending_cues,
        })
    }

    pub(crate) fn take_pending_cues(
        &self,
        limit: usize,
        index: &EmbeddingIndex,
    ) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        if bounded::oversized(&conn)? {
            // The status index is in rowid order within one status.
            let mut pending = conn.prepare_cached(
                "SELECT id, term FROM cues INDEXED BY idx_cues_embed_status
                 WHERE embed_status = 'pending' ORDER BY rowid LIMIT ?1",
            )?;
            let rows = pending.query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let fresh = rows.collect::<rusqlite::Result<Vec<_>>>()?;
            if !fresh.is_empty() || limit == 0 {
                return Ok(fresh);
            }
            // A ready cue can belong to an older model. Check a bounded rowid
            // window, keeping failed or uncommitted items eligible for retry.
            let mut scan = self.cue_scan.lock().expect("cue scan poisoned");
            if scan.0 != index.key || scan.1 != index.dimensions {
                *scan = (index.key.clone(), index.dimensions, 0);
            }
            let end = conn.query_row(
                "SELECT max(rowid) FROM (SELECT rowid FROM cues WHERE rowid>?1 ORDER BY rowid LIMIT 4096)",
                [scan.2], |r| r.get::<_, Option<i64>>(0),
            )?;
            let Some(end) = end else {
                scan.2 = 0;
                return Ok(Vec::new());
            };
            let mut stale = conn.prepare_cached(
                "SELECT rowid, id, term FROM cues WHERE rowid>?1 AND rowid<=?2
                 AND (embedding IS NULL OR embedding_dim IS NOT ?3 OR embedding_model IS NOT ?4
                   OR length(embedding) != ?3*4) ORDER BY rowid LIMIT ?5",
            )?;
            let mut rows = stale.query(params![
                scan.2,
                end,
                index.dimensions,
                index.key,
                limit as i64
            ])?;
            let mut result = Vec::new();
            let mut resume = end;
            while let Some(row) = rows.next()? {
                if result.is_empty() {
                    resume = row.get::<_, i64>(0)? - 1;
                }
                result.push((row.get(1)?, row.get(2)?));
            }
            scan.2 = resume;
            return Ok(result);
        }
        let mut stmt = conn.prepare(
            "SELECT id, term FROM cues
             WHERE embed_status = 'pending'
                OR embedding IS NULL
                OR embedding_dim IS NOT ?2
                OR embedding_model IS NOT ?3
                OR length(embedding) != ?4
             ORDER BY created_at ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map(
            params![
                limit as i64,
                index.dimensions as i64,
                index.key,
                (index.dimensions * std::mem::size_of::<f32>()) as i64
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub(crate) fn save_cue_embedding_and_synonyms(
        &self,
        cue_id: &str,
        vec: &[f32],
        index: &EmbeddingIndex,
        synonyms: &[(String, f32)],
    ) -> Result<()> {
        validate_embedding(vec, index.dimensions)?;
        if index.key.trim().is_empty() {
            bail!("EMBEDDING_INVALID_MODEL: model must not be empty");
        }
        let now = now_ts();
        let blob = f32_slice_to_bytes(vec);
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        // Derived edges from a previous embedding space cannot be reused after reindexing.
        tx.execute(
            "DELETE FROM synapses WHERE edge_type='synonym' AND src_type='cue' AND dst_type='cue'
             AND (src_id=?1 OR dst_id=?1)
             AND EXISTS (SELECT 1 FROM cues WHERE id=?1 AND (embedding_model IS NOT ?2 OR embedding_dim IS NOT ?3))",
            params![cue_id, index.key, index.dimensions as i64],
        )?;
        let updated = tx.execute(
            "UPDATE cues SET embedding = ?1, embedding_dim = ?2, embedding_model = ?3, embed_status = 'ready' WHERE id = ?4",
            params![blob, index.dimensions as i64, index.key, cue_id],
        )?;
        if updated != 1 {
            bail!("cue {cue_id} does not exist; embedding transaction rolled back");
        }
        for (other_id, sim) in synonyms {
            if other_id == cue_id {
                continue;
            }
            for (u, v) in [(cue_id, other_id.as_str()), (other_id.as_str(), cue_id)] {
                tx.execute(
                    "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                     VALUES ('cue', ?1, 'cue', ?2, 'synonym', ?3, 1, ?4)
                     ON CONFLICT DO UPDATE SET weight = MAX(weight, excluded.weight), updated_at = excluded.updated_at",
                    params![u, v, sim, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn snapshot_links(&self, nodes: &[GraphNode]) -> Result<Vec<GraphLink>> {
        let visible: Vec<_> = nodes
            .iter()
            .filter_map(|node| node.id.split_once(':'))
            .collect();
        let input = serde_json::to_string(&visible)?;
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare_cached(
            "WITH visible AS MATERIALIZED (
                 SELECT json_extract(value,'$[0]') AS kind, json_extract(value,'$[1]') AS id
                 FROM json_each(?1)
             )
             SELECT edge.src_type || ':' || edge.src_id, edge.dst_type || ':' || edge.dst_id,
                    edge.edge_type, edge.weight
             FROM visible origin CROSS JOIN synapses edge INDEXED BY idx_synapses_src
             WHERE edge.src_type=origin.kind AND edge.src_id=origin.id
               AND (edge.dst_type,edge.dst_id) IN (SELECT kind,id FROM visible)",
        )?;
        let rows = stmt.query_map([input], |row| {
            Ok(GraphLink {
                source: row.get(0)?,
                target: row.get(1)?,
                edge_type: row.get(2)?,
                weight: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub(crate) fn load_graph_snapshot(&self, index: &EmbeddingIndex) -> Result<GraphSnapshot> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        if bounded::oversized(&conn)? {
            return Ok(bounded::empty());
        }
        let cues = load_cues(&conn, index)?;
        let valid_vector_cues: HashSet<_> = cues
            .iter()
            .filter(|cue| cue.embedding.is_some())
            .map(|cue| cue.id.as_str())
            .collect();

        let mut memories = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, compact_code, compact_line, scope, workspace_hash, workspace_path,
                        source_agent, source_session_id, base_activation, status, valid_from, valid_to,
                        CASE WHEN ingest_mode='passive' AND scope IN ('global','project') AND id NOT GLOB 'history-*'
                                  AND instr(raw_content, ?1)>0 THEN substr(raw_content,1,900) END
                 FROM memories WHERE status != 'archived'",
            )?;
            let rows =
                stmt.query_map([EXTRACTED_EVIDENCE_MARKER], |r| read_stored_memory(r, 12))?;
            for row in rows {
                memories.push(row?);
            }
        }

        let mut wikis = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT id, slug, rel_path, title, compact_summary, scope, workspace_hash,
                        headings_json, content_sha256, base_activation
                 FROM wiki_pages WHERE rel_path NOT GLOB '.amem-trash/*'",
            )?;
            let rows = stmt.query_map([], |r| {
                let h_json: String = r.get(7)?;
                let headings: Vec<String> = serde_json::from_str(&h_json).unwrap_or_default();
                Ok(StoredWikiRow {
                    id: r.get(0)?,
                    slug: r.get(1)?,
                    rel_path: r.get(2)?,
                    title: r.get(3)?,
                    compact_summary: r.get(4)?,
                    scope: r.get(5)?,
                    workspace_hash: r.get(6)?,
                    headings,
                    content_sha256: r.get(8)?,
                    base_activation: r.get(9)?,
                })
            })?;
            for row in rows {
                wikis.push(row?);
            }
        }

        let mut synapses = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT src_type, src_id, dst_type, dst_id, edge_type, weight
                 FROM synapses WHERE edge_type!='co_occur'",
            )?;
            let rows = stmt.query_map([], read_synapse)?;
            for row in rows {
                let row = row?;
                if row.edge_type == "synonym"
                    && !(valid_vector_cues.contains(row.src_id.as_str())
                        && valid_vector_cues.contains(row.dst_id.as_str()))
                {
                    continue;
                }
                synapses.push(row);
            }
        }

        let mut snapshot = GraphSnapshot {
            facts: FactVectors::default(),
            cues,
            memories,
            wikis,
            synapses,
        };
        snapshot.load_fact_vectors(&conn, index)?;
        Ok(snapshot)
    }

    pub(crate) fn load_cue_synapses(&self) -> Result<Vec<StoredSynapseRow>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        if bounded::oversized(&conn)? {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT src_type, src_id, dst_type, dst_id, edge_type, weight
             FROM synapses WHERE src_type='cue' AND dst_type='cue' AND edge_type!='co_occur'",
        )?;
        let rows = stmt.query_map([], read_synapse)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn recent_project_handoff(
        &self,
        workspace_hash: &str,
        source_agent: &str,
        subject: &str,
    ) -> Result<Vec<String>> {
        let now = now_ts();
        let cutoff = now - 24 * 60 * 60;
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        if bounded::oversized(&conn)? {
            return bounded::handoff(&conn, workspace_hash, source_agent, subject, cutoff, now);
        }
        let mut stmt = conn.prepare(
            "SELECT m.id FROM sessions s JOIN memories m ON m.source_session_id=s.session_id
             WHERE s.workspace_hash=?1 AND m.workspace_hash=?1 AND m.scope='project'
               AND s.agent_product<>?2 AND s.last_active_at>=?3
               AND m.status IN ('active', 'consolidated')
               AND instr(lower(s.mission), lower(?4))>0
               AND m.valid_from<=?5 AND (m.valid_to IS NULL OR m.valid_to>?5)
             ORDER BY s.last_active_at DESC, m.created_at DESC, m.id DESC LIMIT 3",
        )?;
        let rows = stmt.query_map(
            params![workspace_hash, source_agent, cutoff, subject, now],
            |r| r.get(0),
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn exact_raw_identifier(
        &self,
        identifier: &str,
        workspace: Option<&str>,
        repo: Option<&str>,
        session: Option<&str>,
    ) -> Result<Vec<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, sample FROM (
                SELECT id, substr(raw_content, 1, 8192) || char(10) || substr(raw_content, -8192) AS sample
                FROM memories
                WHERE raw_content IS NOT NULL AND status IN ('active','consolidated')
                  AND valid_from<=?5 AND (valid_to IS NULL OR valid_to>?5)
                  AND ((scope='global' AND compact_code NOT GLOB '[[]GP*R]')
                    OR (scope='project' AND (?2 IS NULL OR workspace_hash IN (?2,?3)))
                    OR (scope IN ('session','ephemeral') AND source_session_id=?4
                        AND (?2 IS NULL OR workspace_hash IN (?2,?3))))
                ORDER BY created_at DESC, id LIMIT 2000
             ) WHERE instr(lower(sample), ?1)>0 LIMIT 32",
        )?;
        let mut hits = Vec::new();
        for row in stmt.query_map(
            params![identifier, workspace, repo, session, now_ts()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )? {
            let (id, raw) = row?;
            if crate::engine::lexical::matches_keyword(&[&raw], identifier) {
                hits.push(id);
            }
        }
        Ok(hits)
    }

    pub fn fts5_search(&self, query: &str, limit: usize) -> Result<Vec<(String, String)>> {
        let tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && !('\u{4e00}'..='\u{9fff}').contains(&c))
            .filter(|s| s.chars().count() >= 2)
            .map(|s| format!("\"{}\"", s.replace('"', "")))
            .collect();
        if tokens.is_empty() {
            return Ok(Vec::new());
        }
        let fts_expr = tokens.join(" OR ");
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT target_type, target_id FROM memories_fts
             WHERE memories_fts MATCH ?1 ORDER BY rank LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_expr, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        let mut out = Vec::new();
        for pair in rows.flatten() {
            out.push(pair);
        }
        Ok(out)
    }

    pub fn record_recall_logs(
        &self,
        hits: &[(String, String)],
        source_agent: &str,
        session_id: Option<&str>,
    ) -> Result<()> {
        let now = now_ts();
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        for (target_type, target_id) in hits {
            conn.execute(
                "INSERT INTO activation_logs (target_type, target_id, source_agent, source_session_id, event_type, delta_weight, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'recall', 0.0, ?5)",
                params![target_type, target_id, source_agent, session_id, now],
            )?;
            if target_type == "memory" {
                conn.execute(
                    "UPDATE memories SET access_count = access_count + 1, last_accessed_at = ?1 WHERE id = ?2",
                    params![now, target_id],
                )?;
            }
        }
        Ok(())
    }

    pub fn update_memory(
        &self,
        id: &str,
        compact_line: Option<&str>,
        scope: Option<&str>,
        status: Option<&str>,
        importance: Option<f32>,
    ) -> Result<bool> {
        let mut db = self.conn.lock().unwrap();
        let conn = db.transaction()?;
        let existing: Option<(String, String, String, f32, Option<String>)> = conn
            .query_row(
                "SELECT compact_line, scope, status, importance, workspace_hash FROM memories WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((old_line, old_scope, old_status, old_imp, workspace)) = existing else {
            return Ok(false);
        };
        let new_line = compact_line
            .map(|s| crate::quality::redact(s.trim()).into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| old_line.clone());
        let new_scope = match scope {
            Some(s @ ("global" | "project" | "session" | "ephemeral")) => s.to_string(),
            _ => old_scope.clone(),
        };
        let new_status = match status {
            Some(s @ ("active" | "compacted" | "consolidated" | "archived")) => s.to_string(),
            _ => old_status,
        };
        let new_imp = importance.map(|v| v.clamp(0.0, 1.0)).unwrap_or(old_imp);
        let now = now_ts();
        let hash = sha256_hex(&format!("{id}:{new_line}"));
        let valid_to: Option<i64> = if new_status == "archived" {
            Some(now)
        } else {
            None
        };
        conn.execute(
            "UPDATE memories
             SET compact_line = ?2, content_sha256 = ?3, scope = ?4, status = ?5,
                 importance = ?6, valid_to = COALESCE(?7, valid_to), updated_at = ?8
             WHERE id = ?1",
            params![id, new_line, hash, new_scope, new_status, new_imp, valid_to, now],
        )?;
        conn.execute(
            "DELETE FROM memories_fts WHERE target_type = 'memory' AND target_id = ?1",
            [id],
        )?;
        if new_status != "archived" {
            conn.execute(
                "INSERT INTO memories_fts(target_type, target_id, compact_text) VALUES ('memory', ?1, ?2)",
                params![id, crate::engine::lexical::index_body(&new_line, workspace.as_deref())],
            )?;
        }
        if new_line != old_line {
            crate::storage::replication::enqueue_edited_memory(&conn, id, &new_line)?;
            let raw: Option<String> =
                conn.query_row("SELECT raw_content FROM memories WHERE id=?1", [id], |r| {
                    r.get(0)
                })?;
            let note = raw.as_deref().and_then(TurnAnnotation::from_raw);
            let text = note.as_ref().map(|n| n.text.as_str());
            let before = text.or(memory_body::MemoryBody::encoded(raw.as_deref()));
            if before.is_some() && text.is_none() {
                // A legacy preview-only edit replaces the entire visible text.
                conn.execute("UPDATE memories SET raw_content=NULL WHERE id=?1", [id])?;
            }
            conn.execute("DELETE FROM memory_embeddings WHERE memory_id=?1", [id])?;
            self.record_change(
                "memory",
                id,
                Some((&old_scope, workspace.as_deref())),
                (&evidence::memory_hash(&old_line, before), &old_line),
                (&evidence::memory_hash(&new_line, text), &new_line),
                Default::default(),
            )?;
        }
        conn.commit()?;
        Ok(true)
    }

    pub fn apply_hebbian_reinforce(
        &self,
        target_type: &str,
        target_id: &str,
        positive: bool,
        source_agent: &str,
        session_id: Option<&str>,
    ) -> Result<(usize, f32)> {
        let now = now_ts();
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let updated = if positive {
            conn.execute(
                "UPDATE synapses
                 SET weight = MIN(1.0, weight + 0.12 * (1.0 - weight)),
                     co_activation_cnt = co_activation_cnt + 1,
                     updated_at = ?1
                 WHERE (dst_type = ?2 AND dst_id = ?3) OR (src_type = ?2 AND src_id = ?3)",
                params![now, target_type, target_id],
            )?
        } else {
            conn.execute(
                "UPDATE synapses
                 SET weight = MAX(0.05, weight * 0.70),
                     updated_at = ?1
                 WHERE (dst_type = ?2 AND dst_id = ?3) OR (src_type = ?2 AND src_id = ?3)",
                params![now, target_type, target_id],
            )?
        };

        let event_type = if positive { "reinforce" } else { "penalize" };
        let delta = if positive { 0.12_f32 } else { -0.30_f32 };
        conn.execute(
            "INSERT INTO activation_logs (target_type, target_id, source_agent, source_session_id, event_type, delta_weight, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![target_type, target_id, source_agent, session_id, event_type, delta, now],
        )?;

        let mut stmt = conn.prepare(
            "SELECT created_at FROM activation_logs
             WHERE target_type = ?1 AND target_id = ?2 AND event_type != 'penalize'
             ORDER BY created_at DESC LIMIT 50",
        )?;
        let timestamps: Vec<i64> = stmt
            .query_map(params![target_type, target_id], |r| r.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        let new_b = compute_base_activation(now, &timestamps, 0.5);

        if target_type == "memory" {
            conn.execute(
                "UPDATE memories SET base_activation = ?1, last_accessed_at = ?2 WHERE id = ?3",
                params![new_b, now, target_id],
            )?;
        } else if target_type == "wiki" {
            conn.execute(
                "UPDATE wiki_pages SET base_activation = ?1 WHERE id = ?2",
                params![new_b.max(0.2), target_id],
            )?;
        }
        Ok((updated, new_b))
    }

    pub fn recompute_all_actr_and_prune(&self) -> Result<usize> {
        let now = now_ts();
        // Fix the high-water mark so a busy collector cannot prolong this pass forever.
        let through: i64 = self.conn.lock().expect("sqlite lock poisoned").query_row(
            "SELECT coalesce(max(rowid),0) FROM memories",
            [],
            |r| r.get(0),
        )?;
        let mut cursor = i64::MIN;
        while cursor < through {
            let mut conn = self.conn.lock().expect("sqlite lock poisoned");
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            {
                let mut scan = tx.prepare_cached(
                    "SELECT rowid,id,status FROM memories NOT INDEXED
                     WHERE rowid>?1 AND rowid<=?2 ORDER BY rowid LIMIT 512",
                )?;
                let rows = scan
                    .query_map(params![cursor, through], |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if rows.is_empty() {
                    break;
                }
                let mut logs = tx.prepare_cached(
                    "SELECT created_at FROM activation_logs
                     WHERE target_type='memory' AND target_id=?1 AND event_type!='penalize'
                     ORDER BY created_at DESC LIMIT 50",
                )?;
                let mut update = tx.prepare_cached(
                    "UPDATE memories SET base_activation=?1 WHERE id=?2 AND base_activation!=?1",
                )?;
                for (rowid, mid, status) in rows {
                    cursor = rowid;
                    if status != "active" {
                        continue;
                    }
                    let ts = logs
                        .query_map([&mid], |r| r.get(0))?
                        .collect::<rusqlite::Result<Vec<i64>>>()?;
                    update.execute(params![compute_base_activation(now, &ts, 0.5), mid])?;
                }
            }
            tx.commit()?;
        }
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        // Decay stale non-contains synapses older than 30 days and prune weak edges (< 0.08)
        let cutoff = now - 30 * 86400;
        conn.execute(
            "UPDATE synapses SET weight = weight * 0.92
             WHERE edge_type IN ('synonym', 'co_occur', 'temporal') AND updated_at < ?1",
            params![cutoff],
        )?;
        let pruned = conn.execute(
            "DELETE FROM synapses
             WHERE edge_type IN ('synonym', 'co_occur', 'temporal') AND weight < 0.08",
            [],
        )?;

        // Release raw_content on compacted memories older than 14 days to save disk space
        let compact_cutoff = now - 14 * 86400;
        conn.execute(
            "UPDATE memories SET raw_content = NULL
             WHERE status = 'compacted' AND updated_at < ?1 AND raw_content IS NOT NULL
               AND instr(raw_content,?2) != 1",
            params![compact_cutoff, memory_body::PREFIX],
        )?;

        Ok(pruned)
    }

    pub fn upsert_wiki_page(
        &self,
        page: &crate::wiki::parser::ParsedWikiPage,
        workspace_hash: Option<&str>,
    ) -> Result<(String, bool)> {
        let crate::wiki::parser::ParsedWikiPage {
            slug,
            content_sha256,
            compact_summary,
            ..
        } = page;
        let mut db = self.conn.lock().expect("sqlite lock poisoned");
        let tx = db.transaction()?;
        let previous = if self.evidence_dir.is_some() {
            tx.query_row(
                "SELECT id,content_sha256,compact_summary FROM wiki_pages WHERE slug=?1",
                [slug],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
        } else {
            None
        };
        let result = Self::upsert_wiki_index(&tx, page, workspace_hash)?;
        if let Some((id, hash, summary)) = previous.filter(|_| result.1) {
            self.record_change(
                "wiki",
                &id,
                None,
                (&hash, &summary),
                (content_sha256, compact_summary),
                Default::default(),
            )?;
        }
        tx.commit()?;
        Ok(result)
    }

    fn upsert_wiki_index(
        conn: &Connection,
        page: &crate::wiki::parser::ParsedWikiPage,
        workspace_hash: Option<&str>,
    ) -> Result<(String, bool)> {
        let crate::wiki::parser::ParsedWikiPage {
            slug,
            rel_path,
            title,
            compact_summary,
            scope,
            headings,
            content_sha256,
            tags,
            wikilinks,
        } = page;
        let now = now_ts();
        let existing: Option<(String, String, String)> = conn
            .query_row(
                "SELECT id, content_sha256, rel_path FROM wiki_pages WHERE slug = ?1",
                params![slug],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        if let Some((eid, old_hash, old_path)) = &existing {
            if old_hash == content_sha256 || old_path.starts_with(".amem-trash/") {
                return Ok((eid.clone(), false));
            }
            conn.execute(
                "UPDATE cues SET degree=MAX(0,degree-1) WHERE id IN (SELECT src_id FROM synapses
                WHERE src_type='cue' AND dst_type='wiki' AND dst_id=?1 AND edge_type='contains')",
                [eid],
            )?;
            conn.execute("DELETE FROM synapses WHERE src_type='cue' AND dst_type='wiki' AND dst_id=?1 AND edge_type='contains'", [eid])?;
        }

        let wiki_id = existing
            .map(|(id, _, _)| id)
            .unwrap_or_else(|| Ulid::new().to_string());
        let headings_json = serde_json::to_string(headings).unwrap_or_else(|_| "[]".to_string());

        conn.execute(
            "INSERT INTO wiki_pages (id, slug, rel_path, title, compact_summary, scope, workspace_hash, headings_json, content_sha256, base_activation, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0.45, ?10)
             ON CONFLICT(slug) DO UPDATE SET
               rel_path = excluded.rel_path,
               title = excluded.title,
               compact_summary = excluded.compact_summary,
               scope = excluded.scope,
               workspace_hash = excluded.workspace_hash,
               headings_json = excluded.headings_json,
               content_sha256 = excluded.content_sha256,
               updated_at = excluded.updated_at",
            params![
                wiki_id,
                slug,
                rel_path,
                title,
                compact_summary,
                scope,
                workspace_hash,
                headings_json,
                content_sha256,
                now
            ],
        )?;

        conn.execute(
            "DELETE FROM memories_fts WHERE target_type = 'wiki' AND target_id = ?1",
            params![wiki_id],
        )?;
        conn.execute(
            "INSERT INTO memories_fts (target_type, target_id, compact_text) VALUES ('wiki', ?1, ?2)",
            params![wiki_id, crate::engine::lexical::index_body(&format!("{} {}", title, compact_summary), workspace_hash)],
        )?;

        for tag in tags {
            let term = tag.trim();
            if term.is_empty() {
                continue;
            }
            let norm = term.to_lowercase();
            let existing_cue: Option<String> = conn
                .query_row(
                    "SELECT id FROM cues WHERE norm_term = ?1",
                    params![norm],
                    |r| r.get(0),
                )
                .optional()?;
            let cue_id = match existing_cue {
                Some(id) => id,
                None => {
                    let cid = Ulid::new().to_string();
                    conn.execute(
                        "INSERT INTO cues (id, term, norm_term, kind, degree, embed_status, created_at)
                         VALUES (?1, ?2, ?3, 'tag', 0, 'pending', ?4)",
                        params![cid, term, norm, now],
                    )?;
                    cid
                }
            };
            conn.execute(
                "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 VALUES ('cue', ?1, 'wiki', ?2, 'contains', 0.90, 1, ?3)
                 ON CONFLICT DO UPDATE SET updated_at = excluded.updated_at",
                params![cue_id, wiki_id, now],
            )?;
            conn.execute(
                "UPDATE cues SET degree = degree + 1 WHERE id = ?1",
                params![cue_id],
            )?;
        }

        // Link [[wikilinks]] to existing wiki pages
        for link in wikilinks {
            let target_id: Option<String> = conn
                .query_row(
                    "SELECT id FROM wiki_pages WHERE (slug = ?1 OR title = ?1) AND rel_path NOT GLOB '.amem-trash/*'",
                    params![link],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(tid) = target_id {
                if tid != wiki_id {
                    for (u, v) in [
                        (wiki_id.as_str(), tid.as_str()),
                        (tid.as_str(), wiki_id.as_str()),
                    ] {
                        conn.execute(
                            "INSERT INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                             VALUES ('wiki', ?1, 'wiki', ?2, 'wikilink', 0.75, 1, ?3)
                             ON CONFLICT DO UPDATE SET updated_at = excluded.updated_at",
                            params![u, v, now],
                        )?;
                    }
                }
            }
        }

        Ok((wiki_id, true))
    }

    pub(crate) fn register_session_wiki(
        &self,
        session_id: &str,
        page: &crate::wiki::parser::ParsedWikiPage,
        sources: &[&str],
    ) -> Result<Option<String>> {
        let mut db = self.conn.lock().expect("sqlite lock poisoned");
        let tx = db.transaction()?;
        let now = now_ts();
        for id in sources {
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM memories m WHERE m.id=?1 AND m.source_session_id=?2
                 AND m.scope!='ephemeral' AND (m.status='consolidated' OR
                 (m.status='active' AND m.valid_from<=?3 AND (m.valid_to IS NULL OR m.valid_to>?3)))
                 AND NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=m.id))",
                params![id, session_id, now],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(None);
            }
        }
        let owner = crate::wiki::parser::project_wiki_workspace(&page.slug);
        let (id, _) = Self::upsert_wiki_index(&tx, page, owner.as_deref())?;
        Self::link_wiki_sources(&tx, session_id, &id, sources.iter().copied())?;
        tx.commit()?;
        Ok(Some(id))
    }

    pub fn list_wiki_pages(&self) -> Result<Vec<WikiHit>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, slug, title, compact_summary, headings_json, base_activation
             FROM wiki_pages WHERE rel_path NOT GLOB '.amem-trash/*' ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let h_json: String = r.get(4)?;
            let headings: Vec<String> = serde_json::from_str(&h_json).unwrap_or_default();
            Ok(WikiHit {
                wiki_id: r.get(0)?,
                slug: r.get(1)?,
                score: r.get(5)?,
                title: r.get(2)?,
                compact_summary: r.get(3)?,
                headings,
                triggered_by: Vec::new(),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn get_wiki_by_slug(&self, slug: &str) -> Result<Option<StoredWikiRow>> {
        self.wiki_row(slug, false)
    }

    pub(crate) fn wiki_row(
        &self,
        slug: &str,
        include_trash: bool,
    ) -> Result<Option<StoredWikiRow>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        conn.query_row(
            "SELECT id, slug, rel_path, title, compact_summary, scope, workspace_hash,
                    headings_json, content_sha256, base_activation
             FROM wiki_pages WHERE slug = ?1 AND (?2 OR rel_path NOT GLOB '.amem-trash/*')",
            params![slug, include_trash],
            |r| {
                let h_json: String = r.get(7)?;
                let headings: Vec<String> = serde_json::from_str(&h_json).unwrap_or_default();
                Ok(StoredWikiRow {
                    id: r.get(0)?,
                    slug: r.get(1)?,
                    rel_path: r.get(2)?,
                    title: r.get(3)?,
                    compact_summary: r.get(4)?,
                    scope: r.get(5)?,
                    workspace_hash: r.get(6)?,
                    headings,
                    content_sha256: r.get(8)?,
                    base_activation: r.get(9)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    // Distillation and compaction use the same candidate set. A live project
    // citation consumes a candidate without ending its lifetime as a record.
    const PENDING_EVIDENCE: &'static str = "
        NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=m.id)
        AND (m.consolidated_wiki_id IS NULL OR NOT EXISTS (
            SELECT 1 FROM wiki_pages w WHERE w.id=m.consolidated_wiki_id
            AND w.scope='project' AND w.workspace_hash=m.workspace_hash
            AND w.rel_path NOT GLOB '.amem-trash/*'))";

    pub fn find_distill_clusters(
        &self,
        min_size: usize,
    ) -> Result<Vec<(String, Vec<StoredMemoryRow>)>> {
        let now = now_ts();
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(&format!(
            "SELECT m.id, m.compact_code, m.compact_line, m.scope, m.workspace_hash, m.workspace_path,
                    m.source_agent, m.source_session_id, m.base_activation, m.status,
                    m.valid_from, m.valid_to, c.norm_term,
                    CASE WHEN m.ingest_mode='passive' AND m.scope IN ('global','project')
                              AND instr(m.raw_content, ?2)>0 THEN substr(m.raw_content,1,900) END
             FROM memories m
             JOIN synapses s ON s.dst_type = 'memory' AND s.dst_id = m.id AND s.edge_type = 'contains'
             JOIN cues c ON c.id = s.src_id
             WHERE m.status = 'active' AND m.id NOT GLOB 'history-*'
               AND (m.access_count >= 2 OR m.importance >= 0.6)
               AND m.valid_from <= ?1 AND (m.valid_to IS NULL OR m.valid_to > ?1)
               AND ({})
             ORDER BY m.created_at DESC", Self::PENDING_EVIDENCE
        ))?;
        let mut by_cue: HashMap<String, Vec<StoredMemoryRow>> = HashMap::new();
        let rows = stmt.query_map(params![now, EXTRACTED_EVIDENCE_MARKER], |r| {
            let cue: String = r.get(12)?;
            Ok((cue, read_stored_memory(r, 13)?))
        })?;
        for item in rows {
            let item = item?;
            if crate::engine::preferences::is_personal_preference(
                &item.1.scope,
                &item.1.compact_code,
                &item.1.compact_line,
            ) {
                continue;
            }
            let list = by_cue.entry(item.0).or_default();
            if !list.iter().any(|m| m.id == item.1.id) {
                list.push(item.1);
            }
        }
        Ok(by_cue
            .into_iter()
            .filter(|(_, v)| v.len() >= min_size)
            .collect())
    }

    pub(crate) fn session_wiki_evidence(
        &self,
        session_id: &str,
        slug: &str,
        limit: usize,
    ) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare_cached(
            "SELECT m.id, m.compact_line FROM memories m
             WHERE m.source_session_id = ?1 AND m.scope != 'ephemeral'
               AND (m.status = 'consolidated' OR (m.status = 'active'
                    AND m.valid_from <= ?3 AND (m.valid_to IS NULL OR m.valid_to > ?3)))
               AND NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id = m.id)
               AND NOT EXISTS (SELECT 1 FROM wiki_pages w JOIN synapses s ON s.dst_id = w.id
                     WHERE w.slug = ?2 AND s.src_type = 'memory' AND s.src_id = m.id
                       AND s.dst_type = 'wiki' AND s.edge_type = 'distilled_to')
             ORDER BY m.created_at DESC, m.id LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![session_id, slug, now_ts(), limit], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn link_session_wiki_sources(
        &self,
        session_id: &str,
        wiki_id: &str,
        sources: &[String],
    ) -> Result<()> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        Self::link_wiki_sources(&tx, session_id, wiki_id, sources.iter().map(String::as_str))?;
        tx.commit()?;
        Ok(())
    }

    fn link_wiki_sources<'a>(
        conn: &Connection,
        session_id: &str,
        wiki_id: &str,
        sources: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let now = now_ts();
        for id in sources {
            conn.execute(
                "INSERT OR IGNORE INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 SELECT 'memory', id, 'wiki', ?2, 'distilled_to', 0.85, 1, ?3 FROM memories
                 WHERE id = ?1 AND source_session_id = ?4",
                params![id, wiki_id, now, session_id],
            )?;
        }
        Ok(())
    }

    pub(crate) fn current_wiki_evidence(
        &self,
        candidates: &[StoredMemoryRow],
    ) -> Result<HashSet<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let now = now_ts();
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT EXISTS(SELECT 1 FROM memories m WHERE id = ?1 AND status = 'active'
              AND scope = ?2 AND workspace_hash IS ?3 AND compact_line = ?4
              AND (access_count >= 2 OR importance >= 0.6)
              AND valid_from <= ?5 AND (valid_to IS NULL OR valid_to > ?5) AND ({}))",
            Self::PENDING_EVIDENCE
        ))?;
        let mut current = HashSet::new();
        for row in candidates {
            if stmt.query_row(
                params![row.id, row.scope, row.workspace_hash, row.compact_line, now],
                |r| r.get::<_, bool>(0),
            )? {
                current.insert(row.id.clone());
            }
        }
        Ok(current)
    }

    pub fn mark_memories_consolidated(&self, memory_ids: &[String], wiki_id: &str) -> Result<()> {
        let now = now_ts();
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        let (scope, owner): (String, Option<String>) = tx.query_row(
            "SELECT scope,workspace_hash FROM wiki_pages WHERE id=?1 AND rel_path NOT GLOB '.amem-trash/*'",
            [wiki_id], |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let project = scope == "project";
        for mid in memory_ids {
            // Only global consolidation retains the legacy lifecycle. Project
            // records keep their original dates, including explicit expiry.
            let changed = tx.execute(
                "UPDATE memories SET consolidated_wiki_id=?1,
                    status=CASE WHEN ?4 THEN status ELSE 'consolidated' END,
                    valid_to=CASE WHEN ?4 THEN valid_to ELSE ?2 END,
                    updated_at=CASE WHEN ?4 THEN updated_at ELSE ?2 END
                 WHERE id=?3 AND status='active' AND valid_from<=?2 AND (valid_to IS NULL OR valid_to>?2)
                 AND ((?4 AND scope='project' AND workspace_hash=?5) OR (NOT ?4 AND scope='global'))
                 AND NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=memories.id)",
                params![wiki_id, now, mid, project, owner],
            )?;
            if changed != 1 {
                bail!("Wiki source changed or is outside the page scope");
            }
            tx.execute(
                "INSERT OR IGNORE INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 VALUES ('memory', ?1, 'wiki', ?2, 'distilled_to', 0.85, 1, ?3)",
                params![mid, wiki_id, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_memories_compacted(&self, old_ids: &[String], parent_id: &str) -> Result<()> {
        let now = now_ts();
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        for oid in old_ids {
            conn.execute(
                "UPDATE memories SET status = 'compacted', parent_memory_id = ?1, valid_to = ?2, updated_at = ?2 WHERE id = ?3",
                params![parent_id, now, oid],
            )?;
            conn.execute(
                "INSERT OR IGNORE INTO synapses (src_type, src_id, dst_type, dst_id, edge_type, weight, co_activation_cnt, updated_at)
                 VALUES ('memory', ?1, 'memory', ?2, 'compacted_to', 0.80, 1, ?3)",
                params![oid, parent_id, now],
            )?;
        }
        Ok(())
    }

    pub(crate) fn collector_source_health(
        &self,
        settings: &crate::config::CollectorConfig,
    ) -> Result<Vec<CollectorSourceHealth>> {
        if !settings.enabled || settings.sources.is_empty() {
            return Ok(Vec::new());
        }
        let mut roots = std::collections::BTreeMap::<String, Vec<std::path::PathBuf>>::new();
        for source in &settings.sources {
            roots
                .entry(source.adapter.to_ascii_lowercase())
                .or_default()
                .push(crate::config::expand_tilde(&source.path));
        }
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT source_path, parse_ok_count, parse_err_count, updated_at
            FROM ingest_cursors WHERE lower(adapter_name)=?1",
        )?;
        let mut coverage = Vec::new();
        for (adapter, configured) in roots {
            let mut source = CollectorSourceHealth {
                available_roots: configured.iter().filter(|root| root.is_dir()).count(),
                configured_roots: configured.len(),
                adapter,
                observed_files: 0,
                parse_ok_count: 0,
                parse_err_count: 0,
                last_parse_at: None,
            };
            let mut rows = stmt.query([&source.adapter])?;
            while let Some(row) = rows.next()? {
                let path: String = row.get(0)?;
                if !configured
                    .iter()
                    .any(|root| Path::new(&path).starts_with(root))
                {
                    continue;
                }
                let parsed: i64 = row.get(1)?;
                let failed: i64 = row.get(2)?;
                if parsed == 0 && failed == 0 {
                    continue;
                }
                source.observed_files += 1;
                source.parse_ok_count = source.parse_ok_count.saturating_add(parsed);
                source.parse_err_count = source.parse_err_count.saturating_add(failed);
                source.last_parse_at = source.last_parse_at.max(row.get(3)?);
            }
            coverage.push(source);
        }
        Ok(coverage)
    }

    pub fn health_stats(&self) -> Result<HealthResponse> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let memories_active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM memories WHERE status='active' AND valid_from<=?1
             AND (valid_to IS NULL OR valid_to>?1)",
            [now_ts()],
            |r| r.get(0),
        )?;
        let wiki_pages: i64 = conn.query_row(
            "SELECT COUNT(*) FROM wiki_pages WHERE rel_path NOT GLOB '.amem-trash/*'",
            [],
            |r| r.get(0),
        )?;
        let cues_total: i64 = conn.query_row("SELECT COUNT(*) FROM cues", [], |r| r.get(0))?;
        let cues_pending_embed: i64 = conn.query_row(
            "SELECT COUNT(*) FROM cues WHERE embed_status = 'pending'",
            [],
            |r| r.get(0),
        )?;
        let synapses_total: i64 =
            conn.query_row("SELECT COUNT(*) FROM synapses", [], |r| r.get(0))?;
        let sessions_active: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE status = 'active'",
            [],
            |r| r.get(0),
        )?;
        let mut statement = conn.prepare(
            "SELECT adapter_name,source_path,parse_ok_count,parse_err_count,consecutive_parse_errors
             FROM ingest_cursors WHERE consecutive_parse_errors>=?1
             ORDER BY updated_at DESC, source_path",
        )?;
        let collector_drifts = statement
            .query_map([PARSER_DRIFT_LIMIT], |row| {
                Ok(CollectorDrift {
                    adapter: row.get(0)?,
                    source: collector_source_name(&row.get::<_, String>(1)?),
                    parse_ok_count: row.get(2)?,
                    parse_err_count: row.get(3)?,
                    consecutive_failures: row.get(4)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(HealthResponse {
            status: "ok".to_string(),
            version: Some(env!("AMEM_DISPLAY_VERSION").to_owned()),
            memories_active: memories_active as usize,
            wiki_pages: wiki_pages as usize,
            cues_total: cues_total as usize,
            cues_pending_embed: cues_pending_embed as usize,
            synapses_total: synapses_total as usize,
            sessions_active: sessions_active as usize,
            collector_drifts,
            collector_sources: Vec::new(),
            collector_pending_windows: None,
        })
    }
}

fn collector_source_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EmbeddingConfig, EMBEDDING_DIMENSIONS};

    fn vector(x: f32, y: f32) -> Vec<f32> {
        let mut vector = vec![0.0; EMBEDDING_DIMENSIONS];
        vector[0] = x;
        vector[1] = y;
        vector
    }

    fn synonym_edges(snapshot: &GraphSnapshot) -> Vec<&StoredSynapseRow> {
        snapshot
            .synapses
            .iter()
            .filter(|edge| edge.edge_type == "synonym")
            .collect()
    }

    #[test]
    fn embedding_writes_are_atomic_and_snapshots_isolate_models() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let current = EmbeddingConfig::default().index();
        let smaller = EmbeddingConfig {
            dimensions: 1024,
            ..Default::default()
        }
        .index();
        let inserted = store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "test",
                compact_line: "alpha beta memory",
                raw_content: "alpha beta memory",
                scope: "global",
                workspace_path: None,
                source_agent: "test-agent",
                source_session_id: None,
                ingest_mode: "explicit",
                importance: 1.0,
                keywords: &["alpha".to_string(), "beta".to_string()],
            })
            .unwrap();
        assert_eq!(inserted.pending_cues.len(), 2);
        let alpha = inserted.pending_cues[0].0.clone();
        let beta = inserted.pending_cues[1].0.clone();

        store
            .save_cue_embedding_and_synonyms(
                &alpha,
                &vec![0.0; EMBEDDING_DIMENSIONS - 1],
                &current,
                &[(beta.clone(), 0.95)],
            )
            .unwrap_err();
        assert_eq!(store.take_pending_cues(10, &current).unwrap().len(), 2);
        let rejected = store.load_graph_snapshot(&current).unwrap();
        assert!(rejected.cues.iter().all(|cue| cue.embedding.is_none()));
        assert!(synonym_edges(&rejected).is_empty());

        store
            .save_cue_embedding_and_synonyms(
                &alpha,
                &vector(1.0, 0.0),
                &current,
                &[(beta.clone(), 0.95)],
            )
            .unwrap();
        store
            .save_cue_embedding_and_synonyms(&beta, &vector(1.0, 0.0)[..1024], &smaller, &[])
            .unwrap();
        let snapshot = store.load_graph_snapshot(&current).unwrap();
        assert_eq!(
            snapshot
                .cues
                .iter()
                .filter(|cue| cue.embedding.is_some())
                .count(),
            1
        );
        assert!(synonym_edges(&snapshot).is_empty());
        assert_eq!(
            store.take_pending_cues(10, &current).unwrap(),
            vec![(beta.clone(), "beta".to_string())]
        );
        let small = store.load_graph_snapshot(&smaller).unwrap();
        let small_graph = crate::engine::graph::NeuronGraph::from_snapshot(small);
        assert_eq!(
            small_graph
                .top_k_similar_cues(&vector(1.0, 0.0)[..1024], 4, 0.9)
                .len(),
            1
        );
        assert!(small_graph
            .top_k_similar_cues(&vector(1.0, 0.0), 4, 0.9)
            .is_empty());

        store
            .save_cue_embedding_and_synonyms(
                &beta,
                &vector(1.0, 0.0),
                &current,
                &[(alpha.clone(), 0.95)],
            )
            .unwrap();
        let snapshot = store.load_graph_snapshot(&current).unwrap();
        let synonyms = synonym_edges(&snapshot);
        assert_eq!(synonyms.len(), 2);
        assert!(synonyms
            .iter()
            .all(|edge| { matches!(edge.src_id.as_str(), id if id == alpha || id == beta) }));
        let small = store.load_graph_snapshot(&smaller).unwrap();
        assert!(synonym_edges(&small).is_empty());
        assert!(store.take_pending_cues(10, &current).unwrap().is_empty());
    }

    #[test]
    fn replayed_sessions_keep_newer_content_unless_a_snapshot_replaces_the_clock() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let write = |mission: &str, times, replace| {
            db.observe_session_with_times(
                super::SessionObservation {
                    session_id: "snapshot",
                    agent_product: "codex",
                    workspace_path: None,
                    mission: Some(mission),
                    rolling_digest: None,
                    status: None,
                },
                Some(times),
                replace,
            )
            .unwrap();
        };
        let read = || {
            db.conn.lock().unwrap().query_row(
            "SELECT mission,started_at,last_active_at FROM sessions WHERE session_id='snapshot'",
            [],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))
        ).unwrap()
        };
        write("new", (10, 40), false);
        write("stale", (5, 20), false);
        assert_eq!(read(), ("new".into(), 10, 40));
        write("later", (30, 50), false);
        assert_eq!(read(), ("later".into(), 10, 50));
        write("authoritative", (15, 25), true);
        assert_eq!(read(), ("authoritative".into(), 15, 25));
    }

    #[test]
    fn unchanged_wiki_index_keeps_one_pending_tag_and_one_link() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let page = crate::wiki::parser::ParsedWikiPage {
            slug: "intro".into(),
            rel_path: "intro.md".into(),
            title: "Introduction".into(),
            compact_summary: "Quick start".into(),
            scope: "global".into(),
            headings: vec![],
            tags: vec!["installation".into()],
            wikilinks: vec![],
            content_sha256: "rev-a".into(),
        };
        let (id, changed) = db.upsert_wiki_page(&page, None).unwrap();
        assert!(changed);
        assert_eq!(
            db.upsert_wiki_page(&page, None).unwrap(),
            (id.clone(), false)
        );
        assert_eq!(
            db.take_pending_cues(10, &EmbeddingConfig::default().index())
                .unwrap()
                .len(),
            1
        );
        let links:i64=db.conn.lock().unwrap().query_row(
            "SELECT COUNT(*) FROM synapses WHERE dst_type='wiki' AND dst_id=?1 AND edge_type='contains'",
            [id],|r|r.get(0)
        ).unwrap();
        assert_eq!(links, 1);
    }

    #[test]
    fn upgrades_legacy_database_before_creating_validity_index() {
        let path = std::env::temp_dir().join(format!("amem-legacy-{}.db", Ulid::new()));
        let connection = Connection::open(&path).unwrap();
        let legacy_schema = include_str!("schema.sql")
            .replace(
                "    consolidated_wiki_id  TEXT REFERENCES wiki_pages(id) ON DELETE SET NULL,\n    valid_from            INTEGER,\n    valid_to              INTEGER",
                "    consolidated_wiki_id  TEXT REFERENCES wiki_pages(id) ON DELETE SET NULL",
            )
            .replace(
                "CREATE INDEX IF NOT EXISTS idx_memories_validity\n    ON memories(valid_from, valid_to);\n\n",
                "",
            );
        connection.execute_batch(&legacy_schema).unwrap();
        drop(connection);

        let store = SqliteStore::open(&path).unwrap();
        let connection = store.conn.lock().unwrap();
        let columns: Vec<String> = connection
            .prepare("PRAGMA table_info(memories)")
            .unwrap()
            .query_map([], |row| row.get(1))
            .unwrap()
            .collect::<std::result::Result<_, _>>()
            .unwrap();
        assert!(columns.iter().any(|column| column == "valid_from"));
        assert!(columns.iter().any(|column| column == "valid_to"));
        drop(connection);
        drop(store);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn session_wiki_index_rejects_foreign_citations_and_reuses_its_existing_page() {
        use crate::wiki::parser::{parse_wiki_markdown, session_wiki_slug};

        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for session in ["local-session", "foreign-session"] {
            store
                .upsert_session(session, "codex", None, None, None, "idle")
                .unwrap();
        }
        let note = TurnAnnotation {
            signature: None,
            role: None,
            turn_index: 1,
            text: "Keep the working fix".into(),
            evidence: "A source turn".into(),
        };
        let own = store
            .save_turn_annotation("local-session", &note, "first")
            .unwrap()
            .unwrap();
        let foreign = store
            .save_turn_annotation("foreign-session", &note, "other")
            .unwrap()
            .unwrap();
        let slug = session_wiki_slug("local-session");
        let path = std::path::PathBuf::from("wiki").join(format!("{slug}.md"));
        let page = parse_wiki_markdown(
            Path::new("wiki"),
            &path,
            "# A working fix\n\nVerify the result.",
        );
        assert!(store
            .register_session_wiki(
                "local-session",
                &page,
                &[&own.memory_id, &foreign.memory_id]
            )
            .unwrap()
            .is_none());
        assert!(store.wiki_row(&slug, true).unwrap().is_none());
        let wiki_id = store
            .register_session_wiki("local-session", &page, &[&own.memory_id])
            .unwrap()
            .unwrap();
        assert_eq!(
            store
                .register_session_wiki("local-session", &page, &[&own.memory_id])
                .unwrap(),
            Some(wiki_id)
        );
        assert!(store
            .session_wiki_evidence("local-session", &slug, 4)
            .unwrap()
            .is_empty());
        assert_eq!(
            store
                .session_wiki_evidence("foreign-session", &slug, 4)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn memory_validity_window_closes_when_compacted() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let old = store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "test",
                compact_line: "old memory",
                raw_content: "old memory",
                scope: "global",
                workspace_path: None,
                source_agent: "test-agent",
                source_session_id: None,
                ingest_mode: "explicit",
                importance: 1.0,
                keywords: &["validity".to_string()],
            })
            .unwrap();
        let parent = store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "test",
                compact_line: "merged memory",
                raw_content: "merged memory",
                scope: "global",
                workspace_path: None,
                source_agent: "test-agent",
                source_session_id: None,
                ingest_mode: "explicit",
                importance: 1.0,
                keywords: &["validity".to_string()],
            })
            .unwrap();
        let index = EmbeddingConfig::default().index();
        let before = store.load_graph_snapshot(&index).unwrap();
        let old_before = before
            .memories
            .iter()
            .find(|memory| memory.id == old.memory_id)
            .unwrap();
        assert!(old_before.valid_from > 0);
        assert_eq!(old_before.valid_to, None);

        store
            .mark_memories_compacted(std::slice::from_ref(&old.memory_id), &parent.memory_id)
            .unwrap();
        let after = store.load_graph_snapshot(&index).unwrap();
        let old_after = after
            .memories
            .iter()
            .find(|memory| memory.id == old.memory_id)
            .unwrap();
        assert!(old_after.valid_to.is_some());
        assert_eq!(old_after.status, "compacted");
    }
}
