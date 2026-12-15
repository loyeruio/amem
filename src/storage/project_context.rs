//! Bounded candidates for the read-only project tools. The indexes locate
//! candidates only. The caller rechecks note visibility and live dialogue.
#[path = "project_hops.rs"]
pub(crate) mod project_hops;
pub(crate) const MAX_PROJECT_HOPS: usize = 8;

use super::SqliteStore;
use crate::config::workspace_hash;
use crate::storage::project_identity::{missing_directory_key, ProjectScope};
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
                (scope.contains(Some(key)) && workspace_hash(Some(path)).as_deref() == Some(key))
                    || (scope.paths.contains(path)
                        && missing_directory_key(path).as_ref() == Some(key))
            })
            .map(|(_, _, agent)| agent))
    }

    // unicode61 can miss a substring inside a long Han token. A second page
    // either checks a literal or supplies bounded candidates for intent ranking.
    // Never apply a text predicate before LIMIT or join a repository by name.
    pub(crate) fn older_anchor_notes(
        &self,
        scope: &ProjectScope,
        needle: &str,
    ) -> Result<Vec<NoteHit>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = db.prepare_cached(
            "SELECT id,compact_code,substr(compact_line,1,900),updated_at
             FROM memories INDEXED BY idx_memories_status_scope_ws
             WHERE status='active' AND scope='project' AND workspace_hash=?1
             ORDER BY rowid DESC LIMIT 128 OFFSET 48",
        )?;
        let mut notes = Vec::new();
        for key in &scope.hashes {
            let mut rows = stmt.query([key])?;
            while let Some(row) = rows.next()? {
                let line: String = row.get(2)?;
                if line.contains(needle) {
                    notes.push(NoteHit {
                        id: row.get(0)?,
                        code: row.get(1)?,
                        line,
                        updated: row.get(3)?,
                    });
                }
            }
        }
        Ok(notes)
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
        // unicode61 cannot find a short term inside an unsegmented Chinese
        // sentence. Use the unique normalized cue index as another seed.
        // Bound the postings first, then recheck scope and text below.
        let mut by_cue = db.prepare_cached(
            "SELECT dst_id FROM synapses INDEXED BY idx_synapses_src
             WHERE src_type='cue' AND src_id=(SELECT id FROM cues WHERE norm_term=?1)
               AND dst_type='memory' AND edge_type='contains' LIMIT 33",
        )?;
        for key in note_words.iter().filter(|k| !k.starts_with('@')).take(20) {
            let mut rows = by_cue.query([key.trim().to_lowercase()])?;
            let mut count = 0;
            while let Some(row) = rows.next()? {
                if count == 32 {
                    out.capped = true;
                    break;
                }
                ids.insert(row.get::<_, String>(0)?);
                count += 1;
            }
        }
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
        // Prefer several clues in one turn over coincidental matches
        // scattered across a long transcript. Only keep bounded IDs.
        let mut coherent = BTreeMap::<(String, i64), usize>::new();
        let mut turn_index = db.prepare_cached(
            "WITH hits AS MATERIALIZED (
                SELECT session_id,turn_index FROM session_turns_fts WHERE session_turns_fts MATCH ?1
                ORDER BY rowid DESC LIMIT 129)
             SELECT hits.session_id,s.last_active_at,s.workspace_hash,hits.turn_index FROM hits
             JOIN sessions s ON s.session_id=hits.session_id WHERE s.agent_product!='codex' OR NOT amem_background(s.session_id)",
        )?;
        for word in words
            .iter()
            .filter(|word| word.chars().count() >= 3)
            .take(36)
        {
            let mut rows = turn_index.query([phrase(word)])?;
            let mut turns = HashSet::new();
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
                turns.insert((id.clone(), row.get::<_, i64>(3)?));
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
            for pair in turns {
                *coherent.entry(pair).or_default() += weight;
            }
            for id in seen {
                matches.entry(id).or_default().0 += weight;
            }
        }
        let mut peak = BTreeMap::<String, usize>::new();
        for ((id, _), score) in coherent {
            let best = peak.entry(id).or_default();
            *best = (*best).max(score);
        }
        for (id, value) in &mut matches {
            value.0 += peak.get(id).copied().unwrap_or_default();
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
             JOIN sessions s ON s.rowid=names.rowid WHERE s.agent_product!='codex' OR NOT amem_background(s.session_id)",
        )?;
        let mut tail=db.prepare_cached(
            "SELECT session_id,last_active_at,workspace_hash FROM (SELECT session_id,last_active_at,workspace_hash,agent_product FROM sessions ORDER BY rowid DESC LIMIT 65) WHERE agent_product!='codex' OR NOT amem_background(session_id)")?;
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

#[cfg(test)]
mod cue_tests {
    use super::SqliteStore;
    use std::path::Path;

    #[test]
    fn old_unsegmented_keyword_can_start_a_project_chain() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = store.projects.scope(Some("app"));
        let add = |root: &str, text: &str, keyword: &str| {
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5D",
                    compact_line: text,
                    raw_content: text,
                    scope: "project",
                    workspace_path: Some(root),
                    source_agent: "codex",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &[keyword.to_owned()],
                })
                .unwrap()
                .memory_id
        };
        let target = add("app", "禁止只读账号修改设置", "只读账号");
        add("other", "只读账号的其他信息", "只读账号");
        for n in 0..55 {
            add("app", &format!("不相关的测试记录 {n}"), "干扰项");
        }
        let got = store
            .project_candidates(&scope, &[], &["只读账号".into()])
            .unwrap();
        assert!(got.notes.iter().any(|note| note.id == target));
        assert!(!got.notes.iter().any(|note| note.line.contains("其他信息")));
    }
}
