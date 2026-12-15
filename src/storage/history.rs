use crate::config::{now_ts, sha256_hex, workspace_hash};
use crate::engine::compressor::{build_compact_code, format_compact_line};
pub(crate) use crate::quality::redact;
use crate::quality::{history_turns, is_noise, omit_context};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

const TURNS_PER_MEMORY: usize = 6;
pub(crate) const HISTORY_PREFIX: &str = "history-";

#[derive(Deserialize)]
pub(crate) struct HistorySession {
    pub agent: String,
    pub key: String,
    pub title: String,
    pub workspace: Option<String>,
    pub started_at: i64,
    pub updated_at: i64,
    pub turns: Vec<HistoryTurn>,
}

#[derive(Deserialize)]
pub(crate) struct HistoryTurn {
    pub role: String,
    pub text: String,
    pub timestamp: Option<i64>,
}

#[derive(Default, Serialize)]
pub(crate) struct HistoryImport {
    pub sessions: usize,
    pub turns: usize,
    pub changed_memories: usize,
}

#[derive(Serialize)]
pub(crate) struct HistoryText {
    pub id: String,
    pub line: String,
    pub text: String,
}

pub(crate) struct WikiMaterial {
    pub id: String,
    pub agent: String,
    pub session: String,
    pub title: String,
    pub workspace: String,
    pub digest: String,
    pub excerpt: String,
}

fn brief(text: &str, limit: usize) -> String {
    redact(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(limit)
        .collect()
}

pub(crate) fn project_name(workspace: Option<&str>) -> Option<&str> {
    workspace?.rsplit(['/', '\\']).find(|part| !part.is_empty())
}

pub(crate) fn ingest(conn: &mut Connection, input: &[HistorySession]) -> Result<HistoryImport> {
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut report = HistoryImport::default();
    let now = now_ts();
    {
        let mut session_insert = transaction.prepare_cached(
            "INSERT INTO sessions (session_id, agent_product, workspace_hash, workspace_path,
                                   mission, rolling_digest, status, started_at, last_active_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(session_id) DO UPDATE SET
               workspace_hash = COALESCE(excluded.workspace_hash, sessions.workspace_hash),
               workspace_path = COALESCE(excluded.workspace_path, sessions.workspace_path),
               mission = COALESCE(NULLIF(sessions.mission, ''), excluded.mission),
               rolling_digest = CASE WHEN excluded.last_active_at >= sessions.last_active_at
                  THEN excluded.rolling_digest ELSE sessions.rolling_digest END,
               status = CASE WHEN excluded.last_active_at > sessions.last_active_at
                  THEN excluded.status ELSE sessions.status END,
               started_at = MIN(sessions.started_at, excluded.started_at),
               last_active_at = MAX(sessions.last_active_at, excluded.last_active_at)",
        )?;
        let mut memory_insert = transaction.prepare_cached(
            "INSERT INTO memories (id, compact_code, compact_line, raw_content, content_sha256,
                scope, workspace_hash, workspace_path, source_agent, source_session_id, ingest_mode,
                importance, base_activation, created_at, updated_at, last_accessed_at, valid_from)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'passive', 0.58, 0.38, ?11, ?12, ?12, ?11)
             ON CONFLICT(id) DO UPDATE SET compact_line = excluded.compact_line,
                raw_content = excluded.raw_content, content_sha256 = excluded.content_sha256,
                updated_at = excluded.updated_at, workspace_hash = excluded.workspace_hash,
                workspace_path = excluded.workspace_path, scope = excluded.scope
             WHERE memories.content_sha256 != excluded.content_sha256",
        )?;
        let mut memory_lookup = transaction.prepare_cached("SELECT 1 FROM memories WHERE id=?1")?;
        let mut clear_search = transaction.prepare_cached(
            "DELETE FROM memories_fts WHERE target_type = 'memory' AND target_id = ?1",
        )?;
        let mut insert_search = transaction.prepare_cached(
            "INSERT INTO memories_fts (target_type,target_id,compact_text) VALUES ('memory',?1,?2)",
        )?;
        let mut add_cue = transaction.prepare_cached(
            "INSERT INTO cues (id,term,norm_term,degree,embed_status,created_at)
             VALUES (?1,?2,?3,0,'pending',?4) ON CONFLICT(norm_term) DO NOTHING",
        )?;
        let mut lookup_cue =
            transaction.prepare_cached("SELECT id FROM cues WHERE norm_term = ?1")?;
        let mut add_edge = transaction.prepare_cached(
            "INSERT OR IGNORE INTO synapses (src_type,src_id,dst_type,dst_id,edge_type,weight,updated_at)
             VALUES ('cue',?1,'memory',?2,'contains',0.80,?3), ('memory',?2,'cue',?1,'contains',0.60,?3)",
        )?;
        let mut add_degree =
            transaction.prepare_cached("UPDATE cues SET degree = degree + 1 WHERE id = ?1")?;

        for session in input {
            ensure!(
                !session.agent.is_empty()
                    && session.agent.len() <= 64
                    && session
                        .agent
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
                "invalid historical agent identifier"
            );
            ensure!(
                !session.key.is_empty() && session.key.len() <= 512,
                "invalid historical session identifier"
            );
            let turns: Vec<_> = session
                .turns
                .iter()
                .filter(|turn| {
                    matches!(turn.role.as_str(), "user" | "assistant")
                        && !turn.text.trim().is_empty()
                })
                .collect();
            let Some(last) = turns.iter().rev().find(|turn| !is_noise(&turn.text)) else {
                continue;
            };
            let id = format!("{}:{}", session.agent, session.key);
            let workspace = session
                .workspace
                .as_deref()
                .filter(|path| !path.trim().is_empty());
            let hash = workspace_hash(workspace);
            let scope = if workspace.is_some() {
                "project"
            } else {
                "global"
            };
            let started_at = session.started_at.max(1).min(now);
            let updated_at = session.updated_at.clamp(started_at, now);
            let status = if updated_at >= now - 24 * 3600 {
                "idle"
            } else {
                "closed"
            };
            let headline = brief(&session.title, 110);
            let digest = brief(omit_context(&last.text), 170);
            session_insert.execute(params![
                id,
                session.agent,
                hash,
                workspace,
                headline,
                digest,
                status,
                started_at,
                updated_at
            ])?;
            report.sessions += 1;
            report.turns += turns.iter().filter(|turn| !is_noise(&turn.text)).count();

            let mut keywords = vec![session.agent.clone()];
            if let Some(project) = project_name(workspace) {
                let project = brief(project, 80);
                if !project.is_empty() && !project.eq_ignore_ascii_case(&session.agent) {
                    keywords.push(project);
                }
            }
            let code = build_compact_code(scope, "code", 0.58, "summary");
            for (index, group) in turns.chunks(TURNS_PER_MEMORY).enumerate() {
                let meaningful: Vec<_> =
                    group.iter().filter(|turn| !is_noise(&turn.text)).collect();
                let Some(first) = meaningful
                    .iter()
                    .find(|turn| turn.role == "user")
                    .or(meaningful.first())
                else {
                    continue;
                };
                let raw = meaningful
                    .iter()
                    .map(|turn| {
                        let role = if turn.role == "user" {
                            "用户"
                        } else {
                            "助手"
                        };
                        format!("{role}\n{}", redact(omit_context(&turn.text)))
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                let fact = brief(omit_context(&first.text), 180);
                let line = format_compact_line(&code, &fact, None, None, None);
                let memory_id =
                    format!("{HISTORY_PREFIX}{}", sha256_hex(&format!("{id}\n{index}")));
                let content_hash = sha256_hex(&format!("{memory_id}\n{raw}"));
                let timestamp = group[0]
                    .timestamp
                    .unwrap_or(started_at)
                    .clamp(1, updated_at);
                let existing = memory_lookup.exists([&memory_id])?;
                if memory_insert.execute(params![
                    memory_id,
                    code,
                    line,
                    raw,
                    content_hash,
                    scope,
                    hash,
                    workspace,
                    session.agent,
                    id,
                    timestamp,
                    updated_at
                ])? == 0
                {
                    continue;
                }
                report.changed_memories += 1;
                if existing {
                    clear_search.execute([&memory_id])?;
                }
                insert_search.execute(params![
                    memory_id,
                    crate::engine::lexical::index_body(&raw, hash.as_deref())
                ])?;
                for term in &keywords {
                    let normalized = term.to_lowercase();
                    add_cue.execute(params![sha256_hex(&normalized), term, normalized, now])?;
                    let cue_id: String = lookup_cue.query_row([normalized], |row| row.get(0))?;
                    if add_edge.execute(params![cue_id, memory_id, now])? != 0 {
                        add_degree.execute([cue_id])?;
                    }
                }
            }
        }
    }
    transaction.commit()?;
    Ok(report)
}

pub(crate) fn text(conn: &Connection, id: &str) -> Result<Option<HistoryText>> {
    Ok(conn
        .query_row(
            "SELECT id,compact_line,COALESCE(raw_content,compact_line) FROM memories
         WHERE id=?1 AND status!='archived'",
            [id],
            |row| {
                Ok(HistoryText {
                    id: row.get(0)?,
                    line: row.get(1)?,
                    text: row.get(2)?,
                })
            },
        )
        .optional()?)
}

pub(crate) fn wiki_material(conn: &Connection) -> Result<Vec<WikiMaterial>> {
    let mut statement = conn.prepare(
        "SELECT m.id,m.source_agent,s.session_id,s.mission,COALESCE(m.workspace_path,''),
                m.content_sha256,COALESCE(m.raw_content,m.compact_line)
         FROM memories m JOIN sessions s ON s.session_id=m.source_session_id
         WHERE m.id GLOB 'history-*' AND m.status!='archived'
         ORDER BY lower(COALESCE(m.workspace_path,'')),m.source_agent,s.started_at,s.session_id,m.created_at,m.id",
    )?;
    let rows = statement.query_map([], |row| {
        let raw: String = row.get(6)?;
        let digest: String = row.get(5)?;
        let turns: Vec<_> = history_turns(&raw).collect();
        let evidence: Vec<_> = turns
            .iter()
            .copied()
            .filter(|turn| !is_noise(turn))
            .collect();
        if evidence.is_empty() {
            return Ok(None);
        }
        let (excerpt, digest) = if evidence.len() != turns.len() {
            let excerpt = brief(&evidence.join("\n"), 580);
            let digest = sha256_hex(&format!("{digest}\n{excerpt}"));
            (excerpt, digest)
        } else {
            (
                brief(&raw.chars().take(620).collect::<String>(), 580),
                digest,
            )
        };
        Ok(Some(WikiMaterial {
            id: row.get(0)?,
            agent: row.get(1)?,
            session: row.get(2)?,
            title: row.get(3)?,
            workspace: row.get(4)?,
            digest,
            excerpt,
        }))
    })?;
    Ok(rows
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect())
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct NoiseReport {
    candidates: usize,
    noisy_projections: usize,
    archived: usize,
    repaired: usize,
}

pub(crate) fn quarantine_noise(conn: &mut Connection, apply: bool) -> Result<NoiseReport> {
    let mut candidates = Vec::new();
    let mut repairs = Vec::new();
    {
        let mut statement = conn.prepare(
            "SELECT id,compact_code,compact_line,COALESCE(raw_content,compact_line),content_sha256
             FROM memories WHERE ingest_mode='passive' AND status!='archived'",
        )?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let code: String = row.get(1)?;
            let line: String = row.get(2)?;
            let raw: String = row.get(3)?;
            let digest: String = row.get(4)?;
            let mut useful = history_turns(&raw).filter(|turn| !is_noise(turn));
            if let Some(first) = useful.next() {
                if line
                    .split_once(" F:")
                    .is_some_and(|(_, fact)| is_noise(fact))
                {
                    let line = format_compact_line(&code, &brief(first, 180), None, None, None);
                    let search = std::iter::once(first)
                        .chain(useful)
                        .map(redact)
                        .collect::<Vec<_>>()
                        .join("\n");
                    repairs.push((id, digest, line, search));
                }
            } else {
                candidates.push((id, digest));
            }
        }
    }
    let mut report = NoiseReport {
        candidates: candidates.len(),
        noisy_projections: repairs.len(),
        ..Default::default()
    };
    if !apply || candidates.is_empty() && repairs.is_empty() {
        return Ok(report);
    }
    let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (id, digest) in candidates {
        report.archived += transaction.execute(
            "UPDATE memories SET status='archived' WHERE id=?1 AND content_sha256=?2 AND status!='archived'",
            params![id, digest],
        )?;
    }
    for (id, digest, line, search) in repairs {
        let updated = transaction.execute(
            "UPDATE memories SET compact_line=?3 WHERE id=?1 AND content_sha256=?2 AND status!='archived'",
            params![id, digest, line],
        )?;
        if updated != 0 {
            transaction.execute(
                "DELETE FROM memories_fts WHERE target_type='memory' AND target_id=?1",
                [&id],
            )?;
            transaction.execute(
                "INSERT INTO memories_fts(target_type,target_id,compact_text) VALUES('memory',?1,?2)",
                params![id, crate::engine::lexical::index_body(&search, None)],
            )?;
            report.repaired += 1;
        }
    }
    transaction.commit()?;
    Ok(report)
}

pub(crate) fn link_wiki(
    conn: &mut Connection,
    wiki: &str,
    ids: &[String],
    draft: bool,
) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let now = now_ts();
    let edge = if draft { "wikilink" } else { "distilled_to" };
    {
        let mut statement = tx.prepare_cached(
            "INSERT OR IGNORE INTO synapses (src_type,src_id,dst_type,dst_id,edge_type,weight,updated_at)
             VALUES ('memory',?1,'wiki',?2,?3,0.85,?4), ('wiki',?2,'memory',?1,?3,0.58,?4)",
        )?;
        let mut remove_old = tx.prepare_cached(
            "DELETE FROM synapses
             WHERE edge_type IN ('wikilink','distilled_to') AND
                ((src_type='memory' AND src_id=?1 AND dst_type='wiki'
                  AND (dst_id!=?2 OR edge_type!=?3)
                  AND dst_id IN (SELECT id FROM wiki_pages WHERE slug GLOB 'history/*'))
                 OR (src_type='wiki' AND dst_type='memory' AND dst_id=?1
                     AND (src_id!=?2 OR edge_type!=?3)
                     AND src_id IN (SELECT id FROM wiki_pages WHERE slug GLOB 'history/*')))",
        )?;
        let mut associate = tx.prepare_cached(
            "UPDATE memories SET consolidated_wiki_id=?2
             WHERE id=?1 AND COALESCE(consolidated_wiki_id,'')!=?2",
        )?;
        for id in ids {
            remove_old.execute(params![id, wiki, edge])?;
            statement.execute(params![id, wiki, edge, now])?;
            associate.execute(params![id, wiki])?;
        }
    }
    tx.commit()?;
    Ok(())
}
