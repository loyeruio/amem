use crate::collector::adapters::TranscriptTurn;
use crate::config::{now_ts, workspace_hash};
use crate::protocol::types::SessionSummary;
use anyhow::Result;
use rusqlite::{params, TransactionBehavior};

use super::project_identity::missing_directory_key;
use super::sqlite::SqliteStore;

pub(super) fn search_phrase(text: &str) -> Option<String> {
    let terms: Vec<_> = text
        .split_whitespace()
        .filter(|term| term.chars().count() >= 3)
        .take(12)
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" AND "))
}

impl SqliteStore {
    // The session_names_update trigger refreshes project search. No source
    // timestamps, chat bodies, existing assignments or memory scopes change.
    pub(crate) fn fill_session_workspace(
        &self,
        id: &str,
        agent: &str,
        source: &std::path::Path,
        path: &str,
    ) -> Result<usize> {
        let Some(hash) = workspace_hash(Some(path)) else {
            return Ok(0);
        };
        let db = self.conn.lock().expect("sqlite lock poisoned");
        Ok(db.execute("UPDATE sessions SET workspace_path=?1, workspace_hash=?2
            WHERE session_id=?3 AND agent_product=?4 AND workspace_path IS NULL AND workspace_hash IS NULL
            AND (trim(mission)!='' OR EXISTS(SELECT 1 FROM transcript_search_rows r WHERE r.session_id=?3))
            AND EXISTS (SELECT 1 FROM ingest_cursors i WHERE i.session_id=?3 AND i.source_path=?5 AND i.parse_ok_count>0)",
            params![path, hash, id, agent, source.to_string_lossy()])?)
    }

    /// Existing cues can be checked against native user turns without rewriting the library.
    pub(crate) fn keyword_source_sessions(
        &self,
        limit: usize,
    ) -> Result<Vec<(String, String, String)>> {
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

    pub(crate) fn register_partial_transcript(
        &self,
        id: &str,
        workspace: Option<&str>,
        title: &str,
        source: &str,
        times: Option<(i64, i64)>,
    ) -> Result<bool> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM ingest_cursors WHERE session_id=?1 AND parse_ok_count>0)",
            [id],
            |row| row.get(0),
        )? {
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

    pub(crate) fn transcript_index_current(
        &self,
        session: &str,
        source: &str,
        revision: &str,
    ) -> Result<bool> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM transcript_search_state WHERE session_id=?1
                AND source_path=?2 AND revision=?3)",
            params![session, source, revision],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn index_transcript(
        &self,
        session: &str,
        source: &str,
        revision: &str,
        turns: &[TranscriptTurn],
    ) -> Result<()> {
        self.write_transcript_index(session, source, revision, turns, false)
    }

    pub(crate) fn append_transcript_index(
        &self,
        session: &str,
        source: &str,
        revision: &str,
        turns: &[TranscriptTurn],
    ) -> Result<()> {
        self.write_transcript_index(session, source, revision, turns, true)
    }

    fn write_transcript_index(
        &self,
        session: &str,
        source: &str,
        revision: &str,
        turns: &[TranscriptTurn],
        append: bool,
    ) -> Result<()> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let base = if append {
            transaction
                .query_row(
                    "SELECT MAX(turn_index) FROM transcript_search_rows WHERE session_id=?1",
                    [session],
                    |row| row.get::<_, Option<usize>>(0),
                )?
                .unwrap_or(0)
        } else {
            transaction.execute(
                "DELETE FROM session_turns_fts WHERE rowid IN (SELECT rowid FROM transcript_search_rows WHERE session_id=?1)",
                [session],
            )?;
            transaction.execute(
                "DELETE FROM transcript_search_rows WHERE session_id=?1",
                [session],
            )?;
            0
        };
        {
            let mut register = transaction.prepare(
                "INSERT INTO transcript_search_rows(session_id,turn_index) VALUES (?1,?2)",
            )?;
            let mut insert = transaction.prepare(
                "INSERT INTO session_turns_fts(rowid,session_id,turn_index,body) VALUES (?1,?2,?3,?4)",
            )?;
            for turn in turns
                .iter()
                .filter(|turn| matches!(turn.role.as_str(), "user" | "assistant"))
            {
                let turn_index = base + turn.turn_index;
                let rowid = register.insert(params![session, turn_index])?;
                insert.execute(params![rowid, session, turn_index, turn.text])?;
            }
        }
        // Only a full, verified transcript can replace an import timestamp.
        // Commit its bounds with the search revision, never with a delta.
        if !append && revision.starts_with("dialogue-v2:") {
            let mut clock = turns
                .iter()
                .filter(|t| matches!(t.role.as_str(), "user" | "assistant"))
                .filter_map(|t| t.timestamp.filter(|&ts| ts > 0));
            if let Some(first) = clock.next() {
                let (start, last) = clock.fold((first, first), |(a, b), t| (a.min(t), b.max(t)));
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

    #[cfg(test)]
    pub(crate) fn raw_session_matches(
        &self,
        query: &str,
        workspace: Option<&str>,
        session: Option<&str>,
    ) -> Result<Vec<SessionSummary>> {
        let plan = super::overview::PassageQuery::new(query);
        Ok(self
            .source_passages(query, &plan, workspace, session)?
            .into_iter()
            .map(|(row, _)| row)
            .collect())
    }

    pub(crate) fn source_passages(
        &self,
        query: &str,
        plan: &super::overview::PassageQuery,
        workspace: Option<&str>,
        session: Option<&str>,
    ) -> Result<Vec<(SessionSummary, Option<usize>)>> {
        let term = query.trim();
        if term.is_empty() {
            return Ok(Vec::new());
        }
        if session.is_none() && super::overview::asks_purpose(term) {
            if let Some(path) = workspace {
                return Ok(self
                    .project_overview(term, path)?
                    .into_iter()
                    .map(|row| (row, None))
                    .collect());
            }
        }
        let scope = workspace_hash(workspace);
        let scoped = scope.is_some() || session.is_some();
        let identifier = plan
            .identifier
            .as_deref()
            .filter(|_| crate::engine::lexical::has_han(term));
        let probes = plan.probes().filter(|_| scoped && identifier.is_none());
        let archived_key = workspace.and_then(missing_directory_key);
        let alternatives = if !scoped && plan.probes().is_some() {
            plan.search_alternatives()
        } else {
            Vec::new()
        };
        let phrase = search_phrase(identifier.unwrap_or(term));
        if !scoped && alternatives.is_empty() && phrase.is_none() {
            return Ok(Vec::new());
        }
        let global_candidates;
        // Trigram FTS cannot seek a one- or two-character literal. Resolve
        // permitted rowids first, instead of reading every project's text.
        let predicate = if probes.is_some() {
            // Keep older literal hits eligible even outside the recent short-word window.
            "session_turns_fts.rowid IN (
              SELECT rowid FROM (
                SELECT f.rowid FROM session_turns_fts f JOIN sessions a ON a.session_id=f.session_id
                WHERE ?5 IS NOT NULL AND f.body MATCH COALESCE(?5,'amem_no_search_term')
                    AND (?2 IS NULL OR a.workspace_hash IN (?2, ?6)) AND (?3 IS NULL OR a.session_id=?3)
                ORDER BY f.rowid DESC LIMIT 96)
              UNION ALL SELECT rowid FROM (
                SELECT r.rowid FROM (
                  SELECT session_id FROM sessions WHERE (?2 IS NULL OR workspace_hash IN (?2, ?6))
                      AND (?3 IS NULL OR session_id=?3) ORDER BY last_active_at DESC LIMIT 128
                ) a CROSS JOIN transcript_search_rows r ON r.session_id=a.session_id
                LIMIT 8192))
             AND (instr(session_turns_fts.body, ?1)>0 OR instr(session_turns_fts.body, ?4)>0)"
        } else if !alternatives.is_empty() {
            // A frequent subject cannot exhaust another fragment's budget.
            let queries = (0..alternatives.len()).map(|i| format!(
                "SELECT rowid FROM (SELECT rowid FROM session_turns_fts WHERE body MATCH ?{} ORDER BY rowid DESC LIMIT 32)", i + 8
            )).collect::<Vec<_>>().join(" UNION ALL ");
            global_candidates = format!("session_turns_fts.rowid IN ({queries})");
            &global_candidates
        } else if phrase.is_some() {
            "session_turns_fts MATCH ?1"
        } else if scope.is_some() {
            "session_turns_fts.rowid IN (
                SELECT r.rowid FROM sessions a
                JOIN transcript_search_rows r ON r.session_id=a.session_id
                WHERE a.workspace_hash IN (?2, ?6))
             AND instr(lower(session_turns_fts.body), lower(?1)) > 0"
        } else {
            "session_turns_fts.rowid IN (SELECT rowid FROM transcript_search_rows WHERE session_id=?3)
             AND instr(lower(session_turns_fts.body), lower(?1)) > 0"
        };
        let rank = if probes.is_some() {
            "(instr(session_turns_fts.body, ?1)>0 AND instr(session_turns_fts.body, ?4)>0) DESC,"
        } else if alternatives.is_empty() && phrase.is_some() {
            "rank,"
        } else {
            ""
        };
        let position = if probes.is_some() {
            "COALESCE(NULLIF(instr(session_turns_fts.body, ?4),0), instr(session_turns_fts.body, ?1))"
        } else {
            "instr(lower(session_turns_fts.body), lower(?4))"
        };
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(&format!(
            "SELECT s.session_id, s.agent_product, s.workspace_path, s.mission, s.status, s.last_active_at,
                substr(session_turns_fts.body, MAX(1, {position} - 100), 360), session_turns_fts.turn_index
             FROM session_turns_fts JOIN sessions s ON s.session_id=session_turns_fts.session_id
             WHERE {predicate} AND (?2 IS NULL OR s.workspace_hash=?2 OR (s.workspace_hash=?6 AND s.workspace_path=?7))
                 AND ((?3 IS NULL AND {}) OR s.session_id=?3) AND {}
             ORDER BY {rank} s.last_active_at DESC, session_turns_fts.turn_index DESC LIMIT 384",
            super::chain::PRIMARY_SESSION, super::chain::HAS_NATIVE_SESSION,
        ))?;
        let anchor = term
            .split_whitespace()
            .max_by_key(|token| token.chars().count())
            .unwrap_or(term);
        let anchor = if !alternatives.is_empty() {
            plan.probes().map(|(a, _)| a).unwrap_or(anchor)
        } else {
            anchor
        };
        let (needle, anchor) = probes.unwrap_or((
            phrase.as_deref().unwrap_or(term),
            identifier.unwrap_or(anchor),
        ));
        let mut bindings: Vec<&dyn rusqlite::ToSql> = vec![
            &needle,
            &scope,
            &session,
            &anchor,
            &phrase,
            &archived_key,
            &workspace,
        ];
        for fragment in &alternatives {
            bindings.push(fragment);
        }
        let rows = statement.query_map(bindings.as_slice(), |row| {
            Ok((
                row.get::<_, i64>(7)?,
                SessionSummary {
                    session_id: row.get(0)?,
                    agent_product: row.get(1)?,
                    workspace_path: row.get(2)?,
                    mission: crate::quality::mission_text(&row.get::<_, String>(3)?),
                    status: row.get(4)?,
                    last_active_at: row.get(5)?,
                    rolling_digest: row.get(6)?,
                },
            ))
        })?;
        // For an exact resource name, a reported change is stronger evidence
        // than a plan from the same conversation. Rank before deduplication.
        let mut passages = Vec::new();
        let check_coverage = probes.is_some() || identifier.is_some() || !alternatives.is_empty();
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        drop(conn);
        for (turn, mut row) in rows {
            let score = plan.score(&row.rolling_digest);
            if score == 0 && (check_coverage || !super::overview::useful(&row.rolling_digest, term))
            {
                continue;
            }
            let reported = scope.is_some()
                && Self::reported_change(identifier.unwrap_or(term), &row.rolling_digest);
            if row.mission.trim() == row.rolling_digest.trim() || plan.score(&row.mission) == 0 {
                row.mission.clear();
            }
            row.rolling_digest = format!("[turn {turn}] {}", row.rolling_digest);
            passages.push(((reported, score), row, turn));
        }
        passages.sort_by_key(|(key, ..)| std::cmp::Reverse(*key));
        let mut matches = Vec::new();
        let mut clients = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        let best = passages.first().map(|(rank, ..)| *rank);
        for (rank, mut row, turn) in passages {
            if check_coverage && Some(rank) != best {
                // A second client may mention the same subject without the question's wording.
                if scoped
                    || identifier.is_some()
                    || best.is_some_and(|(_, n)| rank.1 < n.saturating_sub(1))
                {
                    break;
                }
            }
            if seen.insert(row.session_id.clone()) {
                row.rolling_digest = crate::quality::redact(&row.rolling_digest).into_owned();
                let repeated = !scoped && !clients.insert(row.agent_product.clone());
                matches.push((rank, repeated, row, usize::try_from(turn).ok()));
            }
            if matches.len() == 12 {
                break;
            }
        }
        // Show another client's evidence first when global scores tie.
        matches.sort_by_key(|(key, repeated, ..)| (std::cmp::Reverse(*key), *repeated));
        Ok(matches
            .into_iter()
            .map(|(_, _, row, turn)| (row, turn))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn spoken_recall_keeps_older_literal_hits_and_rejects_report_echoes() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, path, text) in [
            ("history", "D:/One", "失焦回弹交互已经实现。"),
            ("unrelated", "D:/Other", "失焦回弹交互不能跨项目。"),
            ("mix", "D:/One", "已完成星图的拖拽回弹与彗尾动效。"),
            (
                "echo",
                "D:/One",
                "memory_recall(上次星图拖拽动效改了什么) 没命中",
            ),
            ("weak", "D:/One", "这个星图是用来演示的。看了什么动效？"),
            ("completed", "D:/One", "old-prod 已移除。"),
            ("other", "D:/One", "old-prod-2 已移除。"),
        ] {
            store
                .upsert_session(
                    id,
                    "qoder",
                    Some(path),
                    Some("Unrelated title"),
                    None,
                    "idle",
                )
                .unwrap();
            store
                .index_transcript(
                    id,
                    "test.jsonl",
                    "r1",
                    &[TranscriptTurn {
                        turn_index: 9,
                        role: "assistant".into(),
                        timestamp: None,
                        text: text.into(),
                    }],
                )
                .unwrap();
        }
        store.conn.lock().unwrap().execute_batch(
            "UPDATE sessions SET last_active_at=1 WHERE session_id='history';
             WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<130)
             INSERT INTO sessions(session_id, agent_product, workspace_hash,workspace_path,started_at,last_active_at)
             SELECT 'empty'||i,'qoder',workspace_hash,workspace_path,2,2 FROM sessions CROSS JOIN n WHERE session_id='history';").unwrap();
        for (query, id) in [
            ("失焦回弹交互", "history"),
            ("上次星图拖拽动效改了什么", "mix"),
            ("old-prod 路径 移除", "completed"),
        ] {
            let hits = store
                .raw_session_matches(query, Some("D:/One"), None)
                .unwrap();
            assert_eq!(hits.len(), 1, "{query}: {hits:?}");
            assert_eq!(hits[0].session_id, id);
            assert!(hits[0].rolling_digest.starts_with("[turn 9]"));
            assert!(hits[0].mission.is_empty());
        }
    }

    #[test]
    fn global_phrases_have_independent_candidate_budgets() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, path) in [("report", "D:/a"), ("other", "D:/b")] {
            store
                .upsert_session(id, "qoder", Some(path), None, None, "idle")
                .unwrap();
        }
        let turn = |index, text: &str| TranscriptTurn {
            turn_index: index,
            role: "assistant".into(),
            timestamp: None,
            text: text.to_owned(),
        };
        store
            .index_transcript(
                "report",
                "a.jsonl",
                "1",
                &[turn(1, "访客账号冻结后，操作记录依然保留。")],
            )
            .unwrap();
        let noise: Vec<_> = (1..501)
            .map(|i| turn(i, "访客账号需要修改头像。"))
            .collect();
        store
            .index_transcript("other", "b.jsonl", "1", &noise)
            .unwrap();
        let q = "访客账号冻结后操作记录还在吗";
        let found = store.raw_session_matches(q, None, None).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].session_id, "report");
        assert!(store
            .raw_session_matches(q, Some("D:/b"), None)
            .unwrap()
            .iter()
            .all(|s| s.session_id == "other"));
        assert!(store
            .raw_session_matches("账号", None, None)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn raw_turns_are_searchable_with_no_memory_and_respect_project_scope() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, workspace) in [("claude-code:one", "D:/One"), ("qoder:other", "D:/Other")] {
            store
                .upsert_session(
                    id,
                    "qoder",
                    Some(workspace),
                    Some("Unrelated title"),
                    None,
                    "idle",
                )
                .unwrap();
            let turns = [
                TranscriptTurn {
                    turn_index: 19,
                    role: "user".into(),
                    timestamp: None,
                    text: "按原文核对数据库回滚条件，别丢细节。".into(),
                },
                TranscriptTurn {
                    turn_index: 20,
                    role: "tool".into(),
                    timestamp: None,
                    text: "private tool payload".into(),
                },
            ];
            store
                .index_transcript(id, "test.jsonl", "first", &turns)
                .unwrap();
        }
        let short = store
            .raw_session_matches("回滚", Some("D:/One"), None)
            .unwrap();
        assert_eq!(short.len(), 1);
        assert_eq!(short[0].session_id, "claude-code:one");
        let exact = store
            .raw_session_matches("回滚", None, Some("qoder:other"))
            .unwrap();
        assert_eq!(exact.len(), 1);
        assert_eq!(exact[0].session_id, "qoder:other");
        assert!(store
            .raw_session_matches("回滚", Some("D:/One"), Some("qoder:other"))
            .unwrap()
            .is_empty());
        let result = store
            .raw_session_matches("回滚条件", Some("D:/One"), None)
            .unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].session_id, "claude-code:one");
        assert!(result[0].rolling_digest.contains("回滚条件"));
        assert_eq!(
            store
                .chain_overview(None, "回滚条件", 0)
                .unwrap()
                .sessions
                .len(),
            2
        );
        assert_eq!(
            store
                .chain_overview(None, "回滚", 0)
                .unwrap()
                .sessions
                .len(),
            2
        );
        assert!(store
            .chain_overview(None, "tool payload", 0)
            .unwrap()
            .sessions
            .is_empty());
        store
            .append_transcript_index(
                "claude-code:one",
                "test.jsonl",
                "append",
                &[TranscriptTurn {
                    turn_index: 1,
                    role: "assistant".into(),
                    timestamp: None,
                    text: "Check the audit policy.".into(),
                }],
            )
            .unwrap();
        assert_eq!(
            store
                .chain_overview(None, "audit policy", 0)
                .unwrap()
                .sessions
                .len(),
            1
        );
        store
            .index_transcript("claude-code:one", "test.jsonl", "second", &[])
            .unwrap();
        assert_eq!(
            store
                .chain_overview(None, "回滚条件", 0)
                .unwrap()
                .sessions
                .len(),
            1
        );
        assert!(store
            .chain_overview(None, "audit policy", 0)
            .unwrap()
            .sessions
            .is_empty());
    }

    #[test]
    fn names_index_tracks_project_and_title_changes_without_searching_dialogue() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let id = "codex:example";
        store
            .upsert_session(
                id,
                "codex",
                Some("C:\\Projects\\审计工具"),
                Some("Initial review"),
                None,
                "idle",
            )
            .unwrap();
        store
            .index_transcript(
                id,
                "test.jsonl",
                "one",
                &[TranscriptTurn {
                    turn_index: 1,
                    role: "user".into(),
                    timestamp: None,
                    text: "a separate transcript needle".into(),
                }],
            )
            .unwrap();
        for term in ["审计", "C:/PROJECTS/审计工具", "Initial review"] {
            assert_eq!(
                store
                    .search_session_catalog(None, term, 0, true, &[], false)
                    .unwrap()
                    .sessions
                    .len(),
                1
            );
        }
        assert!(store
            .search_session_catalog(None, "transcript needle", 0, true, &[], false)
            .unwrap()
            .sessions
            .is_empty());
        assert_eq!(
            store
                .search_session_catalog(None, "transcript needle", 0, false, &[], false)
                .unwrap()
                .sessions
                .len(),
            1
        );
        assert_eq!(
            store
                .search_session_catalog(
                    None,
                    "renamed by client",
                    0,
                    true,
                    &["example".into()],
                    false
                )
                .unwrap()
                .sessions
                .len(),
            1
        );
        store
            .upsert_session(id, "codex", None, Some("New heading"), None, "idle")
            .unwrap();
        assert!(store
            .search_session_catalog(None, "Initial review", 0, true, &[], false)
            .unwrap()
            .sessions
            .is_empty());
        assert_eq!(
            store
                .search_session_catalog(None, "New heading", 0, true, &[], false)
                .unwrap()
                .sessions
                .len(),
            1
        );
    }
}
