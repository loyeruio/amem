//! Disk-backed working sets. Only hydrate a small set of stable primary keys.
//! The full graph is still used for small datasets, including the offline mode.
use super::{
    read_stored_memory, read_synapse, GraphSnapshot, SqliteStore, StoredCueRow, StoredSynapseRow,
    StoredWikiRow,
};
use crate::config::{now_ts, workspace_hash, EmbeddingIndex};
use crate::embedding::openai_compat::{bytes_to_f32_vec, validate_embedding};
use crate::engine::graph::QuantizedVec;
use crate::engine::lexical::{lookup_plan, lookup_terms};
use crate::protocol::types::{RecallRequest, SessionSummary};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};

pub(crate) fn oversized(db: &Connection) -> rusqlite::Result<bool> {
    // Each probe stops at its threshold even on the first read of an old database.
    db.query_row(
        "SELECT
        EXISTS(SELECT 1 FROM memories LIMIT 1 OFFSET 12000) OR
        EXISTS(SELECT 1 FROM cues LIMIT 1 OFFSET 12000) OR
        EXISTS(SELECT 1 FROM wiki_pages LIMIT 1 OFFSET 4000) OR
        EXISTS(SELECT 1 FROM synapses LIMIT 1 OFFSET 64000)",
        [],
        |row| row.get(0),
    )
}

pub(super) fn empty() -> GraphSnapshot {
    GraphSnapshot {
        facts: Default::default(),
        memories: vec![],
        cues: vec![],
        wikis: vec![],
        synapses: vec![],
    }
}

// Resolve a named recent task before loading any facts. A long session must not
// turn a three-item handoff into a sort over its entire history.
pub(super) fn handoff(
    db: &Connection,
    workspace: &str,
    source: &str,
    subject: &str,
    cutoff: i64,
    now: i64,
) -> Result<Vec<String>> {
    let mut recent = db.prepare_cached(
        "SELECT session_id,last_active_at FROM (
             SELECT session_id,last_active_at,workspace_hash,agent_product,mission
             FROM sessions INDEXED BY idx_sessions_status_active
             WHERE status=?1 AND last_active_at>=?2 ORDER BY last_active_at DESC LIMIT 4096
         ) WHERE workspace_hash=?3 AND agent_product!=?4 AND instr(lower(mission),lower(?5))>0 LIMIT 16")?;
    let mut sessions = Vec::new();
    for status in ["active", "idle", "closed"] {
        let rows = recent.query_map(params![status, cutoff, workspace, source, subject], |r| {
            Ok((r.get::<_, i64>(1)?, r.get::<_, String>(0)?))
        })?;
        sessions.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    sessions.sort_unstable_by(|a, b| b.cmp(a));
    let mut probe = db.prepare_cached(
        "SELECT id,created_at FROM (
            SELECT id,created_at,workspace_hash,scope,status,valid_from,valid_to
            FROM memories INDEXED BY idx_memories_session
            WHERE source_session_id=?1 ORDER BY created_at DESC LIMIT 64
        ) WHERE workspace_hash=?2 AND scope='project' AND status IN ('active','consolidated')
          AND valid_from<=?3 AND (valid_to IS NULL OR valid_to>?3)
          ORDER BY created_at DESC,id DESC LIMIT 3",
    )?;
    let mut hits = Vec::new();
    for (active, id) in sessions.into_iter().take(16) {
        let rows = probe.query_map(params![id, workspace, now], |r| {
            Ok((active, r.get::<_, i64>(1)?, r.get::<_, String>(0)?))
        })?;
        hits.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    hits.sort_unstable_by(|a, b| b.cmp(a));
    Ok(hits.into_iter().take(3).map(|(_, _, id)| id).collect())
}

#[derive(Default)]
struct Keys {
    memory: Vec<String>,
    wiki: Vec<String>,
    cue: Vec<String>,
    seen: HashSet<(String, String)>,
}

impl Keys {
    fn push(&mut self, kind: &str, id: String) {
        if !self.seen.insert((kind.to_string(), id.clone())) {
            return;
        }
        match kind {
            "memory" => self.memory.push(id),
            "wiki" => self.wiki.push(id),
            "cue" => self.cue.push(id),
            _ => {}
        }
    }

    fn neighbors(&mut self, db: &Connection, kind: &str, id: &str, limit: usize) -> Result<()> {
        let mut stmt = db.prepare_cached(
            "SELECT dst_type,dst_id FROM synapses INDEXED BY idx_synapses_src
            WHERE src_type=?1 AND src_id=?2 LIMIT ?3",
        )?;
        for row in stmt.query_map(params![kind, id, limit], |row| {
            Ok((row.get::<_, String>(0)?, row.get(1)?))
        })? {
            let (k, v) = row?;
            self.push(&k, v);
        }
        Ok(())
    }

    fn hydrate(&self, db: &Connection, model: Option<&EmbeddingIndex>) -> Result<GraphSnapshot> {
        let mut out = empty();
        let mut memories = db.prepare_cached(
            "SELECT id,compact_code,substr(compact_line,1,2400),scope,
            workspace_hash,workspace_path,source_agent,source_session_id,base_activation,status,
            coalesce(valid_from,created_at),valid_to,
            CASE WHEN ingest_mode='passive' AND scope IN ('global','project') AND id NOT GLOB 'history-*'
                AND instr(raw_content, ?2)>0 THEN substr(raw_content,1,900) END FROM memories
            WHERE id IN (SELECT value FROM json_each(?1)) AND status!='archived'",
        )?;
        for row in memories.query_map(
            params![
                serde_json::to_string(&self.memory)?,
                super::EXTRACTED_EVIDENCE_MARKER
            ],
            |r| read_stored_memory(r, 12),
        )? {
            out.memories.push(row?);
        }
        let mut pages = db.prepare_cached(
            "SELECT id,slug,rel_path,substr(title,1,256),substr(compact_summary,1,2400),
            scope,workspace_hash,content_sha256,base_activation FROM wiki_pages
            WHERE id IN (SELECT value FROM json_each(?1))",
        )?;
        for row in pages.query_map([serde_json::to_string(&self.wiki)?], |r| {
            Ok(StoredWikiRow {
                id: r.get(0)?,
                slug: r.get(1)?,
                rel_path: r.get(2)?,
                title: r.get(3)?,
                compact_summary: r.get(4)?,
                scope: r.get(5)?,
                workspace_hash: r.get(6)?,
                headings: vec![],
                content_sha256: r.get(7)?,
                base_activation: r.get(8)?,
            })
        })? {
            out.wikis.push(row?);
        }
        let mut cues=db.prepare_cached("SELECT id,substr(term,1,256),norm_term,degree,
            CASE WHEN embedding_model=?2 AND embedding_dim=?3 AND length(embedding)=?3*4 THEN embedding END
            FROM cues WHERE id IN (SELECT value FROM json_each(?1))")?;
        for row in cues.query_map(
            params![
                serde_json::to_string(&self.cue)?,
                model.map(|index| &index.key),
                model.map(|index| index.dimensions)
            ],
            |r| {
                let embedding = r.get::<_, Option<Vec<u8>>>(4)?.and_then(|bytes| {
                    let v = bytes_to_f32_vec(&bytes);
                    validate_embedding(&v, model?.dimensions)
                        .ok()
                        .map(|_| QuantizedVec::quantize(&v))
                });
                Ok(StoredCueRow {
                    id: r.get(0)?,
                    term: r.get(1)?,
                    norm_term: r.get(2)?,
                    degree: r.get(3)?,
                    embedding,
                })
            },
        )? {
            out.cues.push(row?);
        }
        Ok(out)
    }
}

// Never publish this graph: IDs, candidate lists and edges belong to this request.
impl SqliteStore {
    // Recall only needs the cited session, never a count or a scan of its entire history.
    pub(crate) fn cited_session(&self, memory: &str) -> Result<Option<SessionSummary>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        Ok(db
            .query_row(
                "SELECT s.session_id,s.agent_product,s.workspace_path,substr(s.mission,1,4096),
                substr(s.rolling_digest,1,8192),s.status,s.last_active_at
             FROM memories m JOIN sessions s ON s.session_id=m.source_session_id WHERE m.id=?1",
                [memory],
                |r| {
                    Ok(SessionSummary {
                        session_id: r.get(0)?,
                        agent_product: r.get(1)?,
                        workspace_path: r.get(2)?,
                        mission: r.get(3)?,
                        rolling_digest: r.get(4)?,
                        status: r.get(5)?,
                        last_active_at: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn recall_page(
        &self,
        req: &RecallRequest,
        model: &EmbeddingIndex,
        project_scope: &crate::storage::project_identity::ProjectScope,
        handoff: &[String],
    ) -> Result<GraphSnapshot> {
        let mut terms = req
            .keywords
            .iter()
            .take(12)
            .map(|k| k.trim().to_lowercase())
            .collect::<Vec<_>>();
        let (derived, mut anchors) = lookup_plan(&req.query);
        for kw in terms.iter().rev() {
            if !anchors.contains(kw) {
                anchors.insert(0, kw.clone());
            }
        }
        for term in derived {
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
        let ws = workspace_hash(req.workspace_path.as_deref());
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let now = now_ts();
        let mut keys = Keys::default();
        for id in handoff {
            keys.push("memory", id.clone());
        }
        // Intersect forward so FTS can seek past common postings to a rare anchor.
        // Independent reverse probes below retain recent documents too.
        let mut stmt = db.prepare_cached(
            "SELECT target_type,target_id FROM memories_fts
            WHERE memories_fts MATCH ?1 ORDER BY rowid ASC LIMIT 48",
        )?;
        let mut words = anchors
            .iter()
            .take(16)
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
            .collect::<Vec<_>>();
        // Estimate posting density from a small tail sample. A count(*) would scan
        // the whole posting list. Never turn a fallback n-gram into a required word.
        if words.len() > 1 {
            let mut sample = db.prepare_cached(
                "SELECT rowid FROM memories_fts WHERE memories_fts MATCH ?1 ORDER BY rowid DESC LIMIT 16")?;
            let mut ordered = Vec::new();
            for word in words {
                let rows = sample
                    .query_map([&word], |r| r.get::<_, i64>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if let (Some(first), Some(last)) = (rows.first(), rows.last()) {
                    ordered.push((
                        rows.len(),
                        std::cmp::Reverse(first.saturating_sub(*last)),
                        word,
                    ));
                }
            }
            ordered.sort();
            words = ordered.into_iter().map(|(_, _, word)| word).collect();
        }
        let mut probe_ids = |probe: String| -> Result<usize> {
            let mut count = 0;
            for row in stmt.query_map([probe], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
                let (kind, id) = row?;
                keys.push(&kind, id);
                count += 1;
            }
            Ok(count)
        };
        let pair = words
            .iter()
            .take(2)
            .cloned()
            .collect::<Vec<_>>()
            .join(" AND ");
        let saturated = words.len() > 1 && probe_ids(pair.clone())? == 48;
        if saturated && words.len() > 2 {
            probe_ids(words.join(" AND "))?;
        }
        for scope in &project_scope.hashes {
            let project = format!("amemws{}", hex::encode(scope));
            if saturated {
                probe_ids(format!("{project} AND {pair}"))?;
            }
            for word in words.iter().take(3) {
                probe_ids(format!("{project} AND {word}"))?;
            }
        }
        search_keys(&db, &terms, &mut keys, 48)?;
        // Expand the best document hits, not an entire project or session.
        keys.memory
            .retain(|id| !req.exclude_memory_ids.contains(id));
        keys.memory.truncate(384);
        keys.wiki.truncate(64);
        if let Some(session) = &req.session_id {
            let mut recent=db.prepare_cached("SELECT id FROM memories WHERE source_session_id=?1 ORDER BY created_at DESC LIMIT 16")?;
            for id in recent.query_map([session], |r| r.get(0))? {
                keys.push("memory", id?);
            }
        }
        let mut snap = keys.hydrate(&db, None)?;
        let same = |key: Option<&str>| project_scope.contains(key);
        snap.memories.retain(|m| {
            if req.exclude_memory_ids.contains(&m.id)
                || !matches!(m.status.as_str(), "active" | "consolidated")
                || m.valid_from > now
                || m.valid_to.is_some_and(|t| t <= now)
            {
                return false;
            }
            let here = ws.is_none() || same(m.workspace_hash.as_deref());
            match m.scope.as_str() {
                "global" => !(m.compact_code.starts_with("[GP") && m.compact_code.ends_with("R]")),
                "project" => here,
                "session" | "ephemeral" => {
                    here && req.session_id.is_some() && req.session_id == m.source_session_id
                }
                _ => false,
            }
        });
        snap.wikis
            .retain(|w| project_scope.wiki(&w.slug, &w.scope, w.workspace_hash.as_deref()));
        let mut extra = Keys::default();
        for m in snap.memories.iter().take(32) {
            extra.neighbors(&db, "memory", &m.id, 6)?;
        }
        for w in snap.wikis.iter().take(12) {
            extra.neighbors(&db, "wiki", &w.id, 6)?;
        }
        extra.memory.clear();
        extra.wiki.clear();
        for cue in &keys.cue {
            extra.push("cue", cue.clone());
        }
        extra.cue.truncate(192);
        snap.cues = extra.hydrate(&db, Some(model))?.cues;
        snap.synapses = visible_links(&db, &snap, 2048)?;
        let visible: HashSet<_> = snap
            .synapses
            .iter()
            .filter_map(|e| match (e.src_type.as_str(), e.dst_type.as_str()) {
                ("cue", "memory" | "wiki") => Some(&e.src_id),
                ("memory" | "wiki", "cue") => Some(&e.dst_id),
                _ => None,
            })
            .collect();
        snap.cues.retain(|c| visible.contains(&c.id));
        if req.deep_search && !req.local_only {
            snap.load_fact_vectors(&db, model)?;
        }
        Ok(snap)
    }
}

fn visible_links(
    db: &Connection,
    snap: &GraphSnapshot,
    budget: usize,
) -> Result<Vec<StoredSynapseRow>> {
    let mut seen = HashSet::new();
    let keys = snap
        .memories
        .iter()
        .map(|x| ("memory", x.id.as_str()))
        .chain(snap.wikis.iter().map(|x| ("wiki", x.id.as_str())))
        .chain(snap.cues.iter().map(|x| ("cue", x.id.as_str())))
        .collect::<Vec<_>>();
    seen.extend(keys.iter().copied());
    let mut links = Vec::new();
    let mut stmt = db.prepare_cached(
        "SELECT src_type,src_id,dst_type,dst_id,edge_type,weight
        FROM synapses INDEXED BY idx_synapses_src WHERE src_type=? AND src_id=? LIMIT 48",
    )?;
    for (kind, id) in keys {
        for row in stmt.query_map([kind, id], read_synapse)? {
            let edge = row?;
            if edge.edge_type != "co_occur"
                && seen.contains(&(edge.dst_type.as_str(), edge.dst_id.as_str()))
            {
                links.push(edge);
                if links.len() >= budget {
                    return Ok(links);
                }
            }
        }
    }
    Ok(links)
}

fn machine_map(db: &Connection, ids: &[String], kind: &str) -> Result<HashMap<String, String>> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut stmt = db.prepare_cached(
        "SELECT o.entity_id,o.machine_id
        FROM json_each(?1) k CROSS JOIN sync_origins o
        WHERE o.entity_type=?2 AND o.entity_id=k.value",
    )?;
    let rows = stmt.query_map(params![serde_json::to_string(ids)?, kind], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

impl SqliteStore {
    pub(crate) fn paged(&self) -> Result<bool> {
        Ok(oversized(&self.conn.lock().expect("sqlite lock poisoned"))?)
    }
    pub(crate) fn visible_origins(&self, ids: &[String]) -> Result<HashMap<String, String>> {
        machine_map(
            &self.conn.lock().expect("sqlite lock poisoned"),
            ids,
            "memory",
        )
    }
}

// Indexed FTS probes are separate so a common word cannot crowd a rare term out of the shortlist.
fn search_keys(db: &Connection, terms: &[String], keys: &mut Keys, cap: usize) -> Result<()> {
    let mut find=db.prepare_cached("SELECT target_type,target_id FROM memories_fts WHERE memories_fts MATCH ?1 ORDER BY rowid DESC LIMIT ?2")?;
    let mut cue = db.prepare_cached("SELECT id FROM cues WHERE norm_term=?1")?;
    for term in terms.iter().take(16) {
        if let Some(id) = cue
            .query_row([term], |r| r.get::<_, String>(0))
            .optional()?
        {
            keys.push("cue", id.clone());
            keys.neighbors(db, "cue", &id, cap.min(96))?;
        }
        if !term.chars().any(char::is_alphanumeric) {
            continue;
        }
        let literal = format!("\"{}\"", term.replace('"', "\"\""));
        for row in find.query_map(params![literal, cap], |r| {
            Ok((r.get::<_, String>(0)?, r.get(1)?))
        })? {
            let (kind, id) = row?;
            keys.push(&kind, id);
        }
    }
    Ok(())
}

pub(crate) struct View<'a> {
    pub scope: &'a str,
    pub workspace: Option<&'a str>,
    pub machine: Option<&'a str>,
    pub focus: Option<&'a str>,
    pub search: &'a str,
    pub limit: usize,
}

impl SqliteStore {
    pub(crate) fn graph_page(&self, view: &View<'_>) -> Result<GraphSnapshot> {
        let scope = self.projects.scope(view.workspace).with_remotes();
        let ws = scope.hashes.first();
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let n = view.limit.clamp(1, 1200);
        let mut keys = Keys::default();
        if let Some((kind, id)) = view.focus.and_then(|f| f.split_once(':')) {
            if matches!(kind, "memory" | "wiki" | "cue") {
                keys.push(kind, id.to_string());
                // Narrow views expand only from records passing the filters below.
                if ws.is_none() && view.machine.is_none() {
                    keys.neighbors(&db, kind, id, 32)?;
                }
            }
        }
        let search = view.search.trim().to_lowercase();
        let wiki = view.scope != "hippocampus";
        let hippocampus = view.scope == "all" || view.scope == "hippocampus";
        if !search.is_empty() {
            search_keys(&db, &lookup_terms(&search), &mut keys, 64)?;
            if let Some((kind, id)) = search.split_once(':') {
                keys.push(kind, id.to_string());
            }
            let mut stmt=db.prepare_cached("SELECT id FROM cues WHERE norm_term>=?1 AND norm_term<?2 ORDER BY norm_term LIMIT 32")?;
            for id in stmt.query_map(params![search, format!("{}\u{10ffff}", search)], |r| {
                r.get(0)
            })? {
                keys.push("cue", id?);
            }
        } else {
            if hippocampus {
                // Recent imports can have no cues yet. Reserve a fraction of the overview
                // for existing connections, without walking high-degree posting lists.
                if view.machine.is_none() && ws.is_none() && n >= 24 {
                    let mut sample = db.prepare_cached(
                        "SELECT src_id,dst_id FROM (
                            SELECT src_id,dst_type,dst_id FROM synapses
                            WHERE src_type='memory' ORDER BY src_id DESC LIMIT ?1
                         ) WHERE dst_type='cue' LIMIT ?2",
                    )?;
                    for row in
                        sample.query_map(params![n * 2, n / 5], |r| Ok((r.get(0)?, r.get(1)?)))?
                    {
                        let (mid, cid) = row?;
                        keys.push("memory", mid);
                        keys.push("cue", cid);
                    }
                }
                let ids = if let Some(machine) = view.machine {
                    // remote_id = machine + ':' + digest. Seek by the existing primary key,
                    // then verify machine_id. Legacy unprefixed IDs get one bounded window.
                    let mut stmt=db.prepare_cached("SELECT entity_id FROM sync_origins
                        WHERE entity_type='memory' AND machine_id=?1 AND entity_id>=?2 AND entity_id<?3
                        ORDER BY entity_id DESC LIMIT ?4")?;
                    let rows = stmt.query_map(
                        params![machine, format!("{machine}:"), format!("{machine};"), n],
                        |r| r.get(0),
                    )?;
                    let mut ids = rows.collect::<rusqlite::Result<Vec<String>>>()?;
                    if ids.len() < n {
                        let mut legacy=db.prepare_cached("SELECT entity_id FROM
                            (SELECT entity_id,machine_id FROM sync_origins WHERE entity_type='memory'
                             ORDER BY entity_id DESC LIMIT ?1)
                            WHERE machine_id=?2 AND instr(entity_id,':')=0 LIMIT ?3")?;
                        let rows = legacy
                            .query_map(params![n * 8, machine, n - ids.len()], |r| {
                                r.get::<_, String>(0)
                            })?;
                        ids.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
                    }
                    ids
                } else if ws.is_some() {
                    let mut stmt=db.prepare_cached("SELECT id FROM memories INDEXED BY idx_memories_status_scope_ws
                        WHERE status IN ('active','consolidated') AND scope='project' AND workspace_hash IN (SELECT value FROM json_each(?1)) LIMIT ?2")?;
                    let rows = stmt
                        .query_map(params![serde_json::to_string(&scope.hashes)?, n], |r| {
                            r.get(0)
                        })?;
                    rows.collect::<rusqlite::Result<Vec<String>>>()?
                } else {
                    let mut stmt=db.prepare_cached("SELECT id FROM (SELECT id,status FROM memories ORDER BY rowid DESC LIMIT ?1)
                        WHERE status!='archived' LIMIT ?2")?;
                    let rows = stmt.query_map(params![4 * n, n], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<Vec<String>>>()?
                };
                for id in ids {
                    keys.push("memory", id);
                }
            }
            if wiki && view.machine.is_none() {
                let count = if hippocampus { n / 6 } else { n };
                if ws.is_some() {
                    let mut stmt = db.prepare_cached(
                        "SELECT id FROM wiki_pages INDEXED BY idx_wiki_scope_ws
                        WHERE scope='project' AND workspace_hash IN (SELECT value FROM json_each(?1)) LIMIT ?2",
                    )?;
                    for id in stmt
                        .query_map(params![serde_json::to_string(&scope.hashes)?, count], |r| {
                            r.get(0)
                        })?
                    {
                        keys.push("wiki", id?);
                    }
                    let mut global = db.prepare_cached(
                        "SELECT id FROM wiki_pages INDEXED BY idx_wiki_scope_ws
                        WHERE scope IN ('global','concept') LIMIT ?1",
                    )?;
                    for id in global.query_map([count], |r| r.get(0))? {
                        keys.push("wiki", id?);
                    }
                } else {
                    let mut stmt = db
                        .prepare_cached("SELECT id FROM wiki_pages ORDER BY rowid DESC LIMIT ?1")?;
                    for id in stmt.query_map([count], |r| r.get(0))? {
                        keys.push("wiki", id?);
                    }
                }
            }
            if hippocampus && view.machine.is_none() && ws.is_none() {
                let mut stmt =
                    db.prepare_cached("SELECT id FROM cues ORDER BY rowid DESC LIMIT ?1")?;
                for id in stmt.query_map([n / 4], |r| r.get(0))? {
                    keys.push("cue", id?);
                }
            }
        }
        if let Some(machine) = view.machine {
            let origins = machine_map(&db, &keys.memory, "memory")?;
            keys.memory
                .retain(|id| origins.get(id).is_some_and(|m| m == machine));
            keys.cue.clear();
            keys.seen.retain(|(kind, _)| kind != "cue");
            keys.wiki.clear();
        }
        keys.memory.truncate(n);
        keys.wiki.truncate(n);
        // For narrowed views only expand from matching, visible records.
        if view.machine.is_some() || ws.is_some() {
            keys.cue.clear();
            keys.seen.retain(|(kind, _)| kind != "cue");
        }
        let mut snap = keys.hydrate(&db, None)?;
        if ws.is_some() {
            snap.memories.retain(|m| {
                m.scope == "global"
                    || (m.scope == "project" && scope.contains(m.workspace_hash.as_deref()))
            });
            snap.wikis
                .retain(|w| scope.wiki(&w.slug, &w.scope, w.workspace_hash.as_deref()));
        }
        if !hippocampus {
            snap.memories.clear();
            snap.cues.clear();
        }
        if !wiki {
            snap.wikis.clear();
        }
        if hippocampus {
            let mut extra = Keys::default();
            for m in &snap.memories {
                if extra.cue.len() >= n / 3 {
                    break;
                }
                extra.neighbors(&db, "memory", &m.id, 6)?;
            }
            extra.memory.clear();
            extra.wiki.clear();
            extra
                .cue
                .retain(|id| !keys.seen.contains(&("cue".to_owned(), id.clone())));
            snap.cues.extend(extra.hydrate(&db, None)?.cues);
        }
        snap.synapses = visible_links(&db, &snap, 4800)?;
        Ok(snap)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn scoped_candidates_exclude_expired_foreign_and_archived_rows() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let add = |label: &str, workspace: &str| {
            let line = format!("保留筛选条件 {label}");
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "[PCDF]",
                    compact_line: &line,
                    raw_content: &line,
                    scope: "project",
                    workspace_path: Some(workspace),
                    source_agent: "agent",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.6,
                    keywords: &["工单导出".into()],
                })
                .unwrap()
                .memory_id
        };
        let local = add("有效", "a");
        let expired = add("过期", "a");
        let future = add("未来", "a");
        let archived = add("归档", "a");
        add("外部", "b");
        {
            let db = store.conn.lock().unwrap();
            db.execute("UPDATE memories SET valid_to=1 WHERE id=?1", [expired])
                .unwrap();
            db.execute(
                "UPDATE memories SET valid_from=?1 WHERE id=?2",
                params![now_ts() + 3600, future],
            )
            .unwrap();
            db.execute(
                "UPDATE memories SET status='archived' WHERE id=?1",
                [archived],
            )
            .unwrap();
        }
        let req: RecallRequest =
            serde_json::from_value(serde_json::json!({"query":"工单导出","workspace_path":"a"}))
                .unwrap();
        let page = store
            .recall_page(
                &req,
                &crate::config::AppConfig::default().embedding.index(),
                &store.projects.scope(Some("a")),
                &[],
            )
            .unwrap();
        assert_eq!(page.memories.len(), 1);
        assert_eq!(page.memories[0].id, local);
        assert!(!page.synapses.is_empty());
        assert!(page
            .synapses
            .iter()
            .all(|e| e.src_id == local || e.dst_id == local));
    }

    #[test]
    fn threshold_and_maintenance_cross_multiple_batches() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        {
            let db = store.conn.lock().unwrap();
            db.execute_batch("WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<12000)
                    INSERT INTO cues(id,term,norm_term,created_at) SELECT i,i,i,i FROM seq;
                 WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1025)
                    INSERT INTO memories(id,compact_code,compact_line,content_sha256,scope,source_agent,base_activation,last_accessed_at,created_at,updated_at)
                    SELECT i,'[PCDF]',i,i,'global','agent',1,i,i,i FROM seq;").unwrap();
            assert!(!oversized(&db).unwrap());
            db.execute(
                "INSERT INTO cues(id,term,norm_term,created_at) VALUES('last','last','last',1)",
                [],
            )
            .unwrap();
        }
        assert!(store.paged().unwrap());
        assert_eq!(
            store
                .take_pending_cues(128, &crate::config::AppConfig::default().embedding.index())
                .unwrap()
                .len(),
            128
        );
        assert!(store
            .load_graph_snapshot(&crate::config::AppConfig::default().embedding.index())
            .unwrap()
            .memories
            .is_empty());
        let index = EmbeddingIndex {
            key: "current".into(),
            dimensions: 4,
        };
        store.conn.lock().unwrap().execute(
            "UPDATE cues SET embed_status='ready',embedding_model='current',embedding_dim=4,embedding=zeroblob(16)", [],
        ).unwrap();
        assert!(store.take_pending_cues(2, &index).unwrap().is_empty());
        store
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE cues SET embedding_dim=8 WHERE rowid=4097", [])
            .unwrap();
        let stale = store.take_pending_cues(2, &index).unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(store.take_pending_cues(2, &index).unwrap(), stale);
        let next = EmbeddingIndex {
            key: "other".into(),
            dimensions: 4,
        };
        assert_eq!(store.take_pending_cues(2, &next).unwrap()[0].0, "1");
        store.recompute_all_actr_and_prune().unwrap();
        assert_eq!(
            store
                .conn
                .lock()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM memories WHERE base_activation=0",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
            1025
        );
    }
}
