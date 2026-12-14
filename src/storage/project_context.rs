//! Bounded candidates for the read-only project tools. The indexes locate
//! candidates only. The caller rechecks note visibility and live dialogue.
use super::SqliteStore;
use crate::config::workspace_hash;
use crate::storage::project_identity::ProjectScope;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use std::collections::{BTreeMap, HashSet};

pub(crate) struct NoteHit {
    pub id: String,
    pub code: String,
    pub line: String,
    pub updated: i64,
}

#[derive(Default)]
pub(crate) struct Candidates {
    pub notes: Vec<NoteHit>,
    pub sessions: Vec<String>,
    pub wiki_ids: HashSet<String>,
    pub capped: bool,
}

fn phrase(word: &str) -> String {
    format!("\"{}\"", word.replace('"', "\"\""))
}

impl SqliteStore {
    // Owner is checked again on each drill-down. Do not use git remote
    // equality here: a shared origin is not an approved project link.
    pub(crate) fn context_member(&self, scope: &ProjectScope, id: &str) -> Result<Option<String>> {
        let row = self
            .conn
            .lock()
            .expect("sqlite lock poisoned")
            .query_row(
                "SELECT workspace_hash, workspace_path, substr(agent_product,1,72) FROM sessions
             WHERE session_id=?1 AND workspace_hash IS NOT NULL AND length(trim(workspace_path))>0",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        Ok(row
            .filter(|(key, path, _)| {
                scope.contains(Some(key)) && workspace_hash(Some(path)).as_deref() == Some(key)
            })
            .map(|(_, _, agent)| agent))
    }

    pub(crate) fn project_candidates(
        &self,
        scope: &ProjectScope,
        words: &[String],
        note_words: &[String],
    ) -> Result<Candidates> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut out = Candidates::default();
        let hashes = serde_json::to_string(&scope.hashes)?;
        let mut ids = HashSet::<String>::new();
        let mut note_index = db.prepare_cached(
            "SELECT target_id,target_type FROM memories_fts WHERE memories_fts MATCH ?1
             ORDER BY rowid DESC LIMIT 41",
        )?;
        let mut recent=db.prepare_cached(
            "SELECT id FROM memories INDEXED BY idx_memories_status_scope_ws
             WHERE status='active' AND scope='project' AND workspace_hash=?1 ORDER BY rowid DESC LIMIT 49")?;
        // Scope postings are hints. Recheck the actual memory row below,
        // including older databases without the workspace token.
        for key in &scope.hashes {
            let ws = format!("amemws{}", hex::encode(key));
            for word in note_words.iter().take(20) {
                let probe = format!("{ws} AND {}", phrase(word));
                let mut rows = note_index.query([&probe])?;
                let mut n = 0;
                while let Some(row) = rows.next()? {
                    if n == 40 {
                        out.capped = true;
                        break;
                    }
                    n += 1;
                    match row.get::<_, String>(1)?.as_str() {
                        "memory" => {
                            ids.insert(row.get(0)?);
                        }
                        "wiki" => {
                            out.wiki_ids.insert(row.get(0)?);
                        }
                        _ => {}
                    }
                }
            }
            let mut rows = recent.query([key])?;
            let mut n = 0;
            while let Some(row) = rows.next()? {
                if n == 48 {
                    out.capped = true;
                    break;
                }
                n += 1;
                ids.insert(row.get(0)?);
            }
        }
        // Older FTS entries predate workspace tokens. Probe once per term
        // across all roots, including mixed old/new indexes. Bound postings
        // before hydrating. Never return a hit on the term alone.
        let mut legacy = db.prepare_cached(
            "SELECT target_id,target_type FROM memories_fts WHERE memories_fts MATCH ?1
             ORDER BY rowid DESC LIMIT 17",
        )?;
        for word in words.iter().take(8) {
            let mut rows = legacy.query([phrase(word)])?;
            let mut n = 0;
            while let Some(row) = rows.next()? {
                if n == 16 {
                    out.capped = true;
                    break;
                }
                n += 1;
                match row.get::<_, String>(1)?.as_str() {
                    "memory" => {
                        ids.insert(row.get(0)?);
                    }
                    "wiki" => {
                        out.wiki_ids.insert(row.get(0)?);
                    }
                    _ => {}
                }
            }
        }
        let mut notes=db.prepare_cached(
            "SELECT id,compact_code,substr(compact_line,1,900),updated_at FROM memories
             WHERE id IN (SELECT value FROM json_each(?1)) AND scope='project' AND status!='archived'
             AND workspace_hash IN (SELECT value FROM json_each(?2))")?;
        out.notes = notes
            .query_map(params![serde_json::to_string(&ids)?, hashes], |r| {
                Ok(NoteHit {
                    id: r.get(0)?,
                    code: r.get(1)?,
                    line: r.get(2)?,
                    updated: r.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;

        // Trigram FTS cannot search two-character words. Never fall back to
        // scanning every transcript. Keep recent project sessions as a fallback.
        let mut matches = BTreeMap::<String, (usize, i64)>::new();
        let mut turn_index = db.prepare_cached(
            "WITH hits AS MATERIALIZED (
                SELECT session_id FROM session_turns_fts WHERE session_turns_fts MATCH ?1
                ORDER BY rowid DESC LIMIT 129)
             SELECT hits.session_id,s.last_active_at,s.workspace_hash FROM hits
             JOIN sessions s ON s.session_id=hits.session_id",
        )?;
        for word in words
            .iter()
            .filter(|word| word.chars().count() >= 3)
            .take(36)
        {
            let mut rows = turn_index.query([phrase(word)])?;
            let mut seen = HashSet::new();
            let mut n = 0;
            while let Some(row) = rows.next()? {
                n += 1;
                if n > 128 {
                    out.capped = true;
                    break;
                }
                if !scope.contains(row.get::<_, Option<String>>(2)?.as_deref()) {
                    continue;
                }
                let id: String = row.get(0)?;
                if seen.insert(id.clone()) {
                    matches.entry(id).or_default().1 = row.get(1)?;
                }
            }
            // Common terms can fill their global window before reaching an
            // older project. A rare exact reference must win that tie.
            let weight = if n > 128 {
                1
            } else {
                1 + 32 / seen.len().max(1)
            };
            for id in seen {
                matches.entry(id).or_default().0 += weight;
            }
        }
        let mut ranked: Vec<_> = matches.into_iter().collect();
        ranked.sort_by_key(|(_, scores)| std::cmp::Reverse(*scores));
        out.sessions = ranked.into_iter().map(|(id, _)| id).collect();
        // sessions has no workspace-first index. Probe the existing trigram
        // path index and recheck each owner before accepting any candidate.
        // For paths shorter than a trigram only inspect a bounded recent tail.
        let mut fallback = db.prepare_cached(
            "WITH names AS MATERIALIZED (
                SELECT rowid FROM session_names_fts WHERE session_names_fts MATCH ?1
                ORDER BY rowid DESC LIMIT 65)
             SELECT s.session_id,s.last_active_at,s.workspace_hash FROM names
             JOIN sessions s ON s.rowid=names.rowid",
        )?;
        let mut tail=db.prepare_cached(
            "SELECT session_id,last_active_at,workspace_hash FROM sessions ORDER BY rowid DESC LIMIT 65")?;
        let mut recent = Vec::new();
        for path in &scope.paths {
            let path = path.replace('\\', "/");
            let mut rows = if path.chars().count() >= 3 {
                fallback.query([phrase(&path)])?
            } else {
                tail.query([])?
            };
            let mut n = 0;
            while let Some(row) = rows.next()? {
                n += 1;
                if n > 64 {
                    out.capped = true;
                    break;
                }
                if scope.contains(row.get::<_, Option<String>>(2)?.as_deref()) {
                    recent.push((row.get::<_, i64>(1)?, row.get::<_, String>(0)?));
                }
            }
        }
        recent.sort_unstable_by_key(|(at, _)| std::cmp::Reverse(*at));
        for (_, id) in recent {
            if !out.sessions.contains(&id) {
                out.sessions.push(id);
            }
        }
        Ok(out)
    }
}
