use crate::collector::memory_gate::fact_text;
use crate::config::{now_ts, sha256_hex, workspace_hash};
use crate::engine::compressor::extract_fallback_keywords;
use crate::quality::session_digest;
use crate::storage::history::HISTORY_PREFIX;
use crate::storage::sqlite::{MemoryInput, SqliteStore};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashSet;

#[derive(Default, Serialize)]
pub(crate) struct MemoryRecovery {
    inspected: usize,
    already_present: usize,
    ineligible: usize,
    eligible: usize,
    merged: usize,
    source_sessions_restored: usize,
}

struct ArchivedMemory {
    id: String,
    compact_code: String,
    compact_line: String,
    raw_content: Option<String>,
    content_hash: String,
    scope: String,
    workspace: Option<String>,
    workspace_hash: Option<String>,
    agent: String,
    session: Option<String>,
    ingest_mode: String,
    importance: f32,
    activation: f32,
    access_count: i64,
    last_accessed_at: i64,
    created_at: i64,
    updated_at: i64,
    status: String,
    valid_from: i64,
    valid_to: Option<i64>,
    wiki: Option<String>,
}

pub(crate) fn recover_memories(
    source: &Connection,
    destination: &Connection,
    apply: bool,
    mut sources_restored: HashSet<String>,
) -> Result<MemoryRecovery> {
    let mut columns = source.prepare("PRAGMA table_info(memories)")?;
    let columns = columns
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    if columns.is_empty() {
        return Ok(MemoryRecovery::default());
    }
    let optional = |name: &'static str, fallback: &'static str| {
        if columns.contains(name) {
            name
        } else {
            fallback
        }
    };
    let mut memories = source.prepare(&format!(
        "SELECT id,compact_code,compact_line,raw_content,content_sha256,scope,workspace_path,
           workspace_hash,source_agent,source_session_id,ingest_mode,importance,base_activation,
           created_at,status,COALESCE({},created_at),{},{},access_count,last_accessed_at,updated_at
         FROM memories ORDER BY created_at,id",
        optional("valid_from", "created_at"),
        optional("valid_to", "NULL"),
        optional("consolidated_wiki_id", "NULL"),
    ))?;
    let has_cues = source.query_row(
        "SELECT COUNT(*)=2 FROM sqlite_master WHERE type='table' AND name IN ('synapses','cues')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    let mut cue_terms = if has_cues {
        source.prepare(
            "SELECT DISTINCT c.term FROM synapses s
         JOIN cues c ON c.id=s.dst_id
         WHERE s.src_type='memory' AND s.src_id=?1 AND s.dst_type='cue' AND s.edge_type='contains'
         UNION
         SELECT DISTINCT c.term FROM synapses s
         JOIN cues c ON c.id=s.src_id
         WHERE s.dst_type='memory' AND s.dst_id=?1 AND s.src_type='cue' AND s.edge_type='contains'
         ORDER BY 1 LIMIT 20",
        )?
    } else {
        source.prepare("SELECT ?1 WHERE 0")?
    };
    let mut seen = HashSet::new();
    let mut report = MemoryRecovery::default();
    let now = now_ts();
    let rows = memories.query_map([], |row| {
        Ok(ArchivedMemory {
            id: row.get(0)?,
            compact_code: row.get(1)?,
            compact_line: row.get(2)?,
            raw_content: row.get(3)?,
            content_hash: row.get(4)?,
            scope: row.get(5)?,
            workspace: row.get(6)?,
            workspace_hash: row.get(7)?,
            agent: row.get(8)?,
            session: row.get(9)?,
            ingest_mode: row.get(10)?,
            importance: row.get(11)?,
            activation: row.get(12)?,
            created_at: row.get(13)?,
            status: row.get(14)?,
            valid_from: row.get(15)?,
            valid_to: row.get(16)?,
            wiki: row.get(17)?,
            access_count: row.get(18)?,
            last_accessed_at: row.get(19)?,
            updated_at: row.get(20)?,
        })
    })?;
    for row in rows {
        let mut row = row?;
        report.inspected += 1;
        if ignored(destination, &row, &row.content_hash)? {
            report.already_present += 1;
            continue;
        }
        if !matches!(row.status.as_str(), "active" | "consolidated")
            || !matches!(row.scope.as_str(), "global" | "project" | "session")
            || row.valid_to.is_some_and(|end| end <= now)
            || row.valid_from > now
            || row.created_at > now
            || row.created_at <= 0
            || row.id.trim().is_empty()
            || row.agent.trim().is_empty()
            || (row.scope == "session"
                && row.session.as_deref().is_none_or(|id| id.trim().is_empty()))
        {
            report.ineligible += 1;
            continue;
        }
        if row.workspace_hash.as_deref().is_none_or(str::is_empty) {
            row.workspace_hash = workspace_hash(row.workspace.as_deref());
        }
        if row.scope == "project" && row.workspace_hash.is_none() {
            report.ineligible += 1;
            continue;
        }
        let Some(line) = session_digest(&row.compact_line)
            .filter(|line| session_digest(fact_text(line)).is_some())
        else {
            report.ineligible += 1;
            continue;
        };
        let raw = row.raw_content.as_deref().and_then(session_digest);
        let digest = if line == row.compact_line && raw == row.raw_content {
            row.content_hash.clone()
        } else if row.id.starts_with(HISTORY_PREFIX) {
            sha256_hex(&format!("{}\n{}", row.id, raw.as_deref().unwrap_or(&line)))
        } else {
            sha256_hex(&line)
        };
        let signature = (
            row.scope.clone(),
            row.workspace_hash.clone(),
            digest.clone(),
        );
        if ignored(destination, &row, &digest)? || seen.contains(&signature) {
            report.already_present += 1;
            continue;
        }
        let session = row.session.as_deref().filter(|id| !id.trim().is_empty());
        if let Some(session) = session {
            let owner = destination.query_row(
                "SELECT agent_product,workspace_hash,workspace_path FROM sessions WHERE session_id=?1",
                [session], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?)),
            ).optional()?;
            if owner.as_ref().is_some_and(|(agent, hash, path)| {
                agent != &row.agent
                    || (row.scope != "global"
                        && hash.is_some()
                        && row.workspace_hash.is_some()
                        && hash != &row.workspace_hash
                        && workspace_hash(path.as_deref())
                            .zip(workspace_hash(row.workspace.as_deref()))
                            .is_none_or(|(target, archive)| target != archive))
            }) {
                report.ineligible += 1;
                continue;
            }
            if owner.is_none() && sources_restored.insert(session.to_owned()) {
                report.source_sessions_restored += 1;
                if apply {
                    destination.execute(
                        "INSERT INTO sessions(session_id,agent_product,workspace_hash,workspace_path,status,started_at,last_active_at)
                         VALUES (?1,?2,?3,?4,'closed',?5,?5)",
                        params![session, row.agent, row.workspace_hash, row.workspace, row.created_at],
                    )?;
                }
            }
        }
        seen.insert(signature);
        report.eligible += 1;
        if !apply {
            continue;
        }
        let mut keywords = cue_terms
            .query_map([&row.id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        keywords = keywords
            .iter()
            .filter_map(|term| session_digest(term))
            .collect();
        if keywords.is_empty() {
            keywords = extract_fallback_keywords(fact_text(&line), 6);
        }
        let wiki = if let Some(wiki) = row.wiki.as_deref() {
            destination.query_row(
                "SELECT id FROM wiki_pages WHERE id=?1 AND (scope!='project' OR workspace_hash=?2)",
                params![wiki, row.workspace_hash], |r| r.get::<_, String>(0),
            ).optional()?
        } else {
            None
        };
        let ingest_mode = if row.ingest_mode == "explicit" {
            "explicit"
        } else {
            "passive"
        };
        destination.execute(
            "INSERT INTO memories (
               id,compact_code,compact_line,raw_content,content_sha256,scope,workspace_hash,workspace_path,
               source_agent,source_session_id,ingest_mode,importance,base_activation,access_count,
               last_accessed_at,created_at,updated_at,status,valid_from,valid_to,consolidated_wiki_id
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
            params![row.id, row.compact_code, line, raw, digest, row.scope, row.workspace_hash, row.workspace,
                row.agent, session, ingest_mode, row.importance.clamp(0.0, 1.0), row.activation.clamp(0.0, 1.0),
                row.access_count.max(1), row.last_accessed_at.clamp(row.created_at, now), row.created_at,
                row.updated_at.clamp(row.created_at, now), row.status, row.valid_from, row.valid_to, wiki],
        )?;
        SqliteStore::index_inserted_memory(
            destination,
            &row.id,
            &MemoryInput {
                compact_code: &row.compact_code,
                compact_line: &line,
                raw_content: raw.as_deref().unwrap_or(""),
                scope: &row.scope,
                workspace_path: row.workspace.as_deref(),
                source_agent: &row.agent,
                source_session_id: session,
                ingest_mode,
                importance: row.importance,
                keywords: &keywords,
            },
            row.created_at,
        )?;
        if let Some(wiki) = wiki {
            destination.execute(
                "INSERT INTO synapses(src_type,src_id,dst_type,dst_id,edge_type,weight,updated_at)
                 VALUES ('memory',?1,'wiki',?2,'distilled_to',0.8,?3) ON CONFLICT DO NOTHING",
                params![row.id, wiki, row.created_at],
            )?;
        }
        report.merged += 1;
    }
    Ok(report)
}

fn ignored(db: &Connection, row: &ArchivedMemory, digest: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM memories WHERE id=?1
         OR (scope=?2 AND COALESCE(workspace_hash,'')=COALESCE(?3,'') AND content_sha256=?4))",
        params![row.id, row.scope, row.workspace_hash, digest],
        |r| r.get(0),
    )
}
