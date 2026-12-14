use crate::collector::adapters::TranscriptTurn;
use crate::config::{now_ts, workspace_hash};
use crate::protocol::types::SessionSummary;
use anyhow::Result;
use rusqlite::{params, TransactionBehavior};

use super::sqlite::SqliteStore;

pub(super) fn search_phrase(text: &str) -> Option<String> {
    let terms: Vec<_> = text.split_whitespace().filter(|term| term.chars().count() >= 3)
        .take(12).map(|term| format!("\"{}\"", term.replace('"', "\"\""))).collect();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

impl SqliteStore {
    /// Existing cues can be checked against native user turns without rewriting the library.
    pub(crate) fn keyword_source_sessions(&self, limit: usize) -> Result<Vec<(String, String, String)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "WITH recent AS (
                SELECT s.session_id, s.last_active_at FROM sessions s
                WHERE EXISTS (SELECT 1 FROM memories m WHERE m.source_session_id=s.session_id
                    AND m.status='active' AND (m.valid_to IS NULL OR m.valid_to>?1))
                  AND (
                    EXISTS (SELECT 1 FROM ingest_cursors i WHERE i.session_id=s.session_id AND i.parse_ok_count>0)
                    OR EXISTS (SELECT 1 FROM opencode_sources o WHERE o.session_id=s.session_id AND o.active=1)
                    OR EXISTS (SELECT 1 FROM external_session_sources e WHERE e.session_id=s.session_id AND e.active=1)
                    OR EXISTS (SELECT 1 FROM claude_history_sources c WHERE c.session_id=s.session_id)
                  )
                ORDER BY s.last_active_at DESC, s.session_id LIMIT ?2
            )
            SELECT recent.session_id, c.id, c.term FROM recent
            JOIN memories m ON m.source_session_id=recent.session_id
            JOIN synapses edge ON edge.dst_type='memory' AND edge.dst_id=m.id
                AND edge.src_type='cue' AND edge.edge_type='contains'
            JOIN cues c ON c.id=edge.src_id
            WHERE m.status='active' AND (m.valid_to IS NULL OR m.valid_to>?1)
            GROUP BY recent.session_id, c.id
            ORDER BY recent.last_active_at DESC, recent.session_id, c.degree DESC, c.id
            LIMIT 6000",
        )?;
        let rows = stmt.query_map(params![now_ts(), limit], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// A small sample per Agent, preferring conversations with indexed dialogue.
    pub(crate) fn source_report_samples(&self) -> Result<Vec<(String, String, usize, bool)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(&format!(
            "WITH candidates AS (
                SELECT s.session_id, s.agent_product, s.last_active_at,
                    EXISTS(SELECT 1 FROM transcript_search_rows r WHERE r.session_id=s.session_id) AS dialogue
                FROM sessions s WHERE {}
            ), ranked AS (
                SELECT *, COUNT(*) OVER (PARTITION BY agent_product) AS total,
                    ROW_NUMBER() OVER (PARTITION BY agent_product ORDER BY dialogue DESC, last_active_at DESC, session_id) AS rank
                FROM candidates
            ) SELECT agent_product, session_id, total, dialogue FROM ranked WHERE rank<=8 ORDER BY agent_product, rank",
            super::chain::HAS_NATIVE_SESSION
        ))?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn register_partial_transcript(&self, id: &str, workspace: Option<&str>, title: &str,
        source: &str, times: Option<(i64, i64)>) -> Result<bool> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM ingest_cursors WHERE session_id=?1 AND parse_ok_count>0)",
            [id], |row| row.get(0))? {
            return Ok(false);
        }
        let (started, last) = times.unwrap_or((0, 0));
        tx.execute(
            "INSERT INTO sessions(session_id,agent_product,workspace_hash,workspace_path,mission,status,started_at,last_active_at)
             VALUES(?1,'claude-code',?2,?3,?4,'idle',?5,?6)
             ON CONFLICT(session_id) DO UPDATE SET
                 workspace_hash=excluded.workspace_hash, workspace_path=excluded.workspace_path,
                 mission=excluded.mission, started_at=excluded.started_at, last_active_at=excluded.last_active_at",
            params![id, workspace_hash(workspace), workspace, title, started, last],
        )?;
        tx.execute(
            "INSERT INTO claude_history_sources(session_id,source_path) VALUES (?1,?2)
             ON CONFLICT(session_id) DO UPDATE SET source_path=excluded.source_path",
            params![id, source],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn transcript_index_current(&self, session: &str, source: &str, revision: &str) -> Result<bool> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transcript_search_state WHERE session_id=?1
                AND source_path=?2 AND revision=?3)",
            params![session, source, revision], |row| row.get(0),
        )?)
    }

    pub(crate) fn index_transcript(&self, session: &str, source: &str, revision: &str, turns: &[TranscriptTurn]) -> Result<()> {
        self.write_transcript_index(session, source, revision, turns, false)
    }

    pub(crate) fn append_transcript_index(&self, session: &str, source: &str, revision: &str, turns: &[TranscriptTurn]) -> Result<()> {
        self.write_transcript_index(session, source, revision, turns, true)
    }

    fn write_transcript_index(&self, session: &str, source: &str, revision: &str, turns: &[TranscriptTurn], append: bool) -> Result<()> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let base = if append {
            transaction.query_row(
                "SELECT MAX(turn_index) FROM transcript_search_rows WHERE session_id=?1", [session], |row| row.get::<_, Option<usize>>(0),
            )?.unwrap_or(0)
        } else {
            transaction.execute(
                "DELETE FROM session_turns_fts WHERE rowid IN (SELECT rowid FROM transcript_search_rows WHERE session_id=?1)",
                [session],
            )?;
            transaction.execute("DELETE FROM transcript_search_rows WHERE session_id=?1", [session])?;
            0
        };
        {
            let mut register = transaction.prepare(
                "INSERT INTO transcript_search_rows(session_id,turn_index) VALUES (?1,?2)",
            )?;
            let mut insert = transaction.prepare(
                "INSERT INTO session_turns_fts(rowid,session_id,turn_index,body) VALUES (?1,?2,?3,?4)",
            )?;
            for turn in turns.iter().filter(|turn| matches!(turn.role.as_str(), "user" | "assistant")) {
                let turn_index = base + turn.turn_index;
                let rowid = register.insert(params![session, turn_index])?;
                insert.execute(params![rowid, session, turn_index, turn.text])?;
            }
        }
        // Only a full, verified transcript can replace an import timestamp.
        // Commit its bounds with the search revision, never with a delta.
        if !append && revision.starts_with("dialogue-v2:") {
            let mut clock = turns.iter()
                .filter(|t| matches!(t.role.as_str(), "user" | "assistant"))
                .filter_map(|t| t.timestamp.filter(|&ts| ts > 0));
            if let Some(first) = clock.next() {
                let (start, last) = clock.fold((first, first), |(a,b), t| (a.min(t), b.max(t)));
                transaction.execute(
                    "UPDATE sessions SET started_at=?2,last_active_at=?3 WHERE session_id=?1
                     AND (started_at<>?2 OR last_active_at<>?3)",
                    params![session, start, last],
                )?;
            }
        }
        transaction.execute(
            "INSERT INTO transcript_search_state(session_id,source_path,revision) VALUES (?1,?2,?3)
             ON CONFLICT(session_id) DO UPDATE SET source_path=excluded.source_path, revision=excluded.revision",
            params![session, source, revision],
        )?;
        transaction.commit()?;
        Ok(())
    }

    pub(crate) fn raw_session_matches(&self, query: &str, workspace: Option<&str>, session: Option<&str>) -> Result<Vec<SessionSummary>> {
        let term = query.trim();
        if term.is_empty() { return Ok(Vec::new()); }
        let phrase = search_phrase(term);
        let predicate = if phrase.is_some() {
            "session_turns_fts MATCH ?1"
        } else {
            "instr(lower(session_turns_fts.body), lower(?1)) > 0"
        };
        let rank = if phrase.is_some() { "rank," } else { "" };
        let scope = workspace_hash(workspace);
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(&format!(
            "SELECT s.session_id, s.agent_product, s.workspace_path, s.mission, s.status, s.last_active_at,
                substr(session_turns_fts.body, MAX(1, instr(lower(session_turns_fts.body), lower(?4)) - 100), 360)
             FROM session_turns_fts JOIN sessions s ON s.session_id=session_turns_fts.session_id
             WHERE {predicate} AND (?2 IS NULL OR s.workspace_hash=?2)
                 AND (?3 IS NULL OR s.session_id=?3) AND {}
             ORDER BY {rank} s.last_active_at DESC, session_turns_fts.turn_index LIMIT 200",
            super::chain::HAS_NATIVE_SESSION,
        ))?;
        let anchor = term.split_whitespace().max_by_key(|token| token.chars().count()).unwrap_or(term);
        let rows = statement.query_map(params![phrase.as_deref().unwrap_or(term), scope, session, anchor], |row| {
            Ok(SessionSummary {
                session_id: row.get(0)?, agent_product: row.get(1)?, workspace_path: row.get(2)?,
                mission: row.get(3)?, status: row.get(4)?, last_active_at: row.get(5)?,
                rolling_digest: row.get(6)?,
            })
        })?;
        let mut matches = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let row = row?;
            if seen.insert(row.session_id.clone()) { matches.push(row); }
            if matches.len() == 12 { break; }
        }
        Ok(matches)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn raw_turns_are_searchable_with_no_memory_and_respect_project_scope() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, workspace) in [("claude-code:one", "D:/One"), ("qoder:other", "D:/Other")] {
            store.upsert_session(id, "qoder", Some(workspace), Some("Unrelated title"), None, "idle").unwrap();
            let turns = [TranscriptTurn {
                turn_index: 19, role: "user".into(), timestamp: None,
                text: "按原文核对数据库回滚条件，别丢细节。".into(),
            }, TranscriptTurn {
                turn_index: 20, role: "tool".into(), timestamp: None,
                text: "private tool payload".into(),
            }];
            store.index_transcript(id, "test.jsonl", "first", &turns).unwrap();
        }
        let result = store.raw_session_matches("回滚条件", Some("D:/One"), None).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].session_id, "claude-code:one");
        assert!(result[0].rolling_digest.contains("回滚条件"));
        assert_eq!(store.chain_overview(None, "回滚条件", 0).unwrap().sessions.len(), 2);
        assert_eq!(store.chain_overview(None, "回滚", 0).unwrap().sessions.len(), 2);
        assert!(store.chain_overview(None, "tool payload", 0).unwrap().sessions.is_empty());
        store.append_transcript_index("claude-code:one", "test.jsonl", "append", &[TranscriptTurn {
            turn_index: 1, role: "assistant".into(), timestamp: None, text: "Check the audit policy.".into(),
        }]).unwrap();
        assert_eq!(store.chain_overview(None, "audit policy", 0).unwrap().sessions.len(), 1);
        store.index_transcript("claude-code:one", "test.jsonl", "second", &[]).unwrap();
        assert_eq!(store.chain_overview(None, "回滚条件", 0).unwrap().sessions.len(), 1);
        assert!(store.chain_overview(None, "audit policy", 0).unwrap().sessions.is_empty());
    }

    #[test]
    fn names_index_tracks_project_and_title_changes_without_searching_dialogue() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let id = "codex:example";
        store.upsert_session(id, "codex", Some("C:\\Projects\\审计工具"), Some("Initial review"), None, "idle").unwrap();
        store.index_transcript(id, "test.jsonl", "one", &[TranscriptTurn {
            turn_index: 1, role: "user".into(), timestamp: None, text: "a separate transcript needle".into(),
        }]).unwrap();
        for term in ["审计", "C:/PROJECTS/审计工具", "Initial review"] {
            assert_eq!(store.search_session_catalog(None, term, 0, true, &[]).unwrap().sessions.len(), 1);
        }
        assert!(store.search_session_catalog(None, "transcript needle", 0, true, &[]).unwrap().sessions.is_empty());
        assert_eq!(store.search_session_catalog(None, "transcript needle", 0, false, &[]).unwrap().sessions.len(), 1);
        assert_eq!(store.search_session_catalog(None, "renamed by client", 0, true, &["example".into()]).unwrap().sessions.len(), 1);
        store.upsert_session(id, "codex", None, Some("New heading"), None, "idle").unwrap();
        assert!(store.search_session_catalog(None, "Initial review", 0, true, &[]).unwrap().sessions.is_empty());
        assert_eq!(store.search_session_catalog(None, "New heading", 0, true, &[]).unwrap().sessions.len(), 1);
    }
}
