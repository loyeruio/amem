use crate::collector::adapters::TranscriptTurn;
use crate::config::{now_ts, workspace_hash};
use crate::protocol::types::SessionSummary;
use anyhow::Result;
use rusqlite::{params, TransactionBehavior};
use serde::Serialize;
use std::collections::HashMap;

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

#[derive(Serialize)]
pub(crate) struct TranscriptHit {
    turn_index: i64,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_char: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    truncated: bool,
}

#[derive(Default, Serialize)]
pub(crate) struct TranscriptPreview {
    hits: Vec<TranscriptHit>,
    more: bool,
}

pub(crate) const MAX_HITS: usize = 4;
pub(crate) const HIT_CHARS: usize = 128;
pub(crate) const PREVIEW_CHARS: usize = MAX_HITS * HIT_CHARS;
const REPLY_CHARS: usize = PREVIEW_CHARS / 2;

// Preserve the other hits first. A short question leaves room for its answer.
pub(crate) fn reply_allowance<'a>(other_hits: impl Iterator<Item = &'a str>) -> usize {
    let reserved: usize = other_hits
        .take(MAX_HITS - 1)
        .map(|text| text.chars().take(HIT_CHARS).count())
        .sum();
    REPLY_CHARS.min(PREVIEW_CHARS - reserved)
}

fn hit_text(body: &str, term: &str, width: usize) -> Option<(String, usize, bool)> {
    // Redact before clipping, so the edge of the window can't split a secret.
    let body = crate::quality::redact(body);
    let lower = body.to_lowercase();
    let at = lower.find(term).or_else(|| {
        term.split_whitespace()
            .filter(|token| token.chars().count() >= 3)
            .filter_map(|token| lower.find(token))
            .min()
    })?;
    // Extending the right edge of a reply must never shift the matched start.
    if body.chars().take(113).count() <= 112 {
        return Some((body.into_owned(), 0, false));
    }
    let start = crate::quality::source_char_offset(&body, at).saturating_sub(35);
    let text: String = body.chars().skip(start).take(width).collect();
    let truncated = text.len() != body.len();
    Some((text, start, truncated))
}

impl SqliteStore {
    // Only inspect sessions already selected by the filtered catalog page.
    // A bounded window keeps broad searches independent of transcript length.
    pub(crate) fn transcript_previews(
        &self,
        sessions: &[super::chain::IndexedSession],
        term: &str,
        exact_workspace: bool,
    ) -> Result<HashMap<String, TranscriptPreview>> {
        let mut previews: HashMap<_, _> = sessions
            .iter()
            .map(|s| (s.session.session_id.clone(), TranscriptPreview::default()))
            .collect();
        if sessions.is_empty() || term.is_empty() {
            return Ok(previews);
        }
        let phrase = search_phrase(term);
        let lower = term.to_lowercase();
        let width = 112.max(lower.chars().count() + 45);
        let page = serde_json::to_string(&previews.keys().collect::<Vec<_>>())?;
        // Run MATCH once per page. For one/two-character queries use only the
        // page's registered rowids. Rank identifiers before loading any bodies.
        let predicate = if phrase.is_some() {
            "body MATCH ?2 AND session_id IN (SELECT value FROM json_each(?1))"
        } else {
            "rowid IN (SELECT rowid FROM transcript_search_rows
                WHERE session_id IN (SELECT value FROM json_each(?1)))
             AND instr(lower(body), lower(?2)) > 0"
        };
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = db.prepare(&format!(
            "WITH candidates AS (
                SELECT rowid AS rid, session_id, turn_index FROM session_turns_fts WHERE {predicate}
             ), hits AS (
                SELECT c.*, r.role,
                    row_number() OVER (PARTITION BY c.session_id, r.role IS 'user'
                                       ORDER BY c.turn_index DESC) AS n
                FROM candidates c LEFT JOIN transcript_search_rows r
                    ON r.rowid=c.rid AND r.session_id=c.session_id AND r.turn_index=c.turn_index
             )
             SELECT h.session_id,h.turn_index,f.body,h.role,h.n FROM hits h
             CROSS JOIN session_turns_fts f ON f.rowid=h.rid
             WHERE h.n<=?3 ORDER BY h.session_id,h.n,h.turn_index DESC"
        ))?;
        let mut rows = statement.query(params![
            page,
            phrase.as_deref().unwrap_or(term),
            MAX_HITS + 1
        ])?;
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let Some(preview) = previews.get_mut(&id) else {
                continue;
            };
            // Some raw matches disappear when a client envelope is stripped.
            // A full candidate window cannot certify that no older hit exists.
            preview.more |= row.get::<_, usize>(4)? > MAX_HITS;
            if preview.hits.len() == MAX_HITS {
                preview.more = true;
                continue;
            }
            let body: String = row.get(2)?;
            let role: Option<String> = row.get(3)?;
            let user = role.as_deref() == Some("user");
            let visible = user.then(|| crate::quality::answer_text(&body));
            // Only the newest answer could use spare room. Clip once the other
            // matching turns are known, without fetching any additional rows.
            let candidate_width = if exact_workspace
                && preview.hits.is_empty()
                && role.as_deref() == Some("assistant")
            {
                width.max(REPLY_CHARS)
            } else {
                width
            };
            if let Some((text, start, truncated)) =
                hit_text(visible.as_deref().unwrap_or(&body), &lower, candidate_width)
            {
                // Legacy rows and handoffs can have different display wrappers at read time.
                let aligned = user || role.as_deref() == Some("assistant");
                preview.hits.push(TranscriptHit {
                    turn_index: row.get(1)?,
                    start_char: (aligned && start > 0).then_some(start),
                    truncated,
                    complete: user && !truncated && text == body && !text.contains("[REDACTED]"),
                    text,
                    role,
                });
            }
        }
        // Interleave speakers for selection only. The UI and readers still see newest first.
        for preview in previews.values_mut() {
            preview
                .hits
                .sort_unstable_by_key(|h| std::cmp::Reverse(h.turn_index));
            let Some((answer, rest)) = preview.hits.split_first_mut() else {
                continue;
            };
            if !exact_workspace || answer.role.as_deref() != Some("assistant") {
                continue;
            }
            let paired = rest.first().is_some_and(|ask| {
                ask.role.as_deref() == Some("user")
                    && ask.turn_index.checked_add(1) == Some(answer.turn_index)
            });
            let limit = if paired {
                width.max(reply_allowance(rest.iter().map(|h| h.text.as_str())))
            } else {
                width
            };
            if let Some((end, _)) = answer.text.char_indices().nth(limit) {
                answer.text.truncate(end);
                answer.truncated = true;
            }
        }
        Ok(previews)
    }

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
                AND source_path=?2 AND revision='speaker-v1:' || ?3)",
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
                "INSERT INTO transcript_search_rows(session_id,turn_index,role) VALUES (?1,?2,?3)",
            )?;
            let mut insert = transaction.prepare(
                "INSERT INTO session_turns_fts(rowid,session_id,turn_index,body) VALUES (?1,?2,?3,?4)",
            )?;
            for turn in turns
                .iter()
                .filter(|turn| matches!(turn.role.as_str(), "user" | "assistant"))
            {
                let turn_index = base + turn.turn_index;
                // Some clients transport another agent's message in a user envelope.
                let role = if turn.role == "user"
                    && turn.text.trim_start().starts_with("<teammate-message")
                {
                    "agent_handoff"
                } else {
                    &turn.role
                };
                let rowid = register.insert(params![session, turn_index, role])?;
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
            "INSERT INTO transcript_search_state(session_id,source_path,revision) VALUES (?1,?2,'speaker-v1:' || ?3)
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
            .map(|(row, _, _)| row)
            .collect())
    }

    // Use the same scoped FTS lookup for local recall and the optional decision pass.
    // A short-word scan of the newest sessions cannot cover older projects on its own.
    fn indexed_fragments(
        &self,
        plan: &super::overview::PassageQuery,
        workspace: Option<&str>,
    ) -> Result<Vec<(i64, SessionSummary)>> {
        let hash = workspace_hash(workspace);
        if workspace.is_some() && hash.is_none() {
            return Ok(Vec::new());
        }
        let terms = match &plan.identifier {
            Some(name) => vec![format!("\"{name}\"")],
            None => plan.search_alternatives(),
        };
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let archived = workspace.and_then(missing_directory_key);
        let mut passages = Vec::new();
        {
            let db = self.conn.lock().expect("sqlite lock poisoned");
            let mut stmt = db.prepare(&format!(
                "SELECT s.session_id, s.agent_product, s.workspace_path, s.status, s.last_active_at,
                    f.turn_index, substr(f.body, MAX(1, instr(lower(f.body), ?2) - 80), 240)
                 FROM session_turns_fts f JOIN sessions s ON s.session_id=f.session_id
                 WHERE f.body MATCH ?1 AND (?3 IS NULL OR s.workspace_hash=?3 OR (s.workspace_hash=?4 AND s.workspace_path=?5))
                    AND {} AND {}
                 ORDER BY f.rowid DESC LIMIT 64",
                super::chain::PRIMARY_SESSION, super::chain::HAS_NATIVE_SESSION
            ))?;
            for term in terms {
                let rows = stmt.query_map(
                    params![term, term.trim_matches('"'), hash, archived, workspace],
                    |row| {
                        Ok((
                            row.get::<_, i64>(5)?,
                            SessionSummary {
                                session_id: row.get(0)?,
                                agent_product: row.get(1)?,
                                workspace_path: row.get(2)?,
                                status: row.get(3)?,
                                last_active_at: row.get(4)?,
                                mission: String::new(),
                                rolling_digest: row.get(6)?,
                            },
                        ))
                    },
                )?;
                passages.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
            }
        }
        Ok(passages)
    }

    /// A narrow second set for the optional judge. Each indexed fragment gets
    /// its own window so a frequent subject cannot crowd out the actual question.
    pub(crate) fn decision_passages(
        &self,
        plan: &super::overview::PassageQuery,
        workspace: Option<&str>,
    ) -> Result<Vec<SessionSummary>> {
        let passages = self.indexed_fragments(plan, workspace)?;
        let mut ranked = passages
            .into_iter()
            .filter_map(|(turn, mut row)| {
                let text = &row.rolling_digest;
                let score = plan.score(text);
                let reported = plan.identifier.as_deref().is_some_and(|id| {
                    super::overview::useful(text, &plan.literal) && Self::reported_change(id, text)
                });
                if score == 0 && !reported {
                    return None;
                }
                row.rolling_digest = format!("[turn {turn}] {}", crate::quality::redact(text));
                Some(((reported, score), turn, row))
            })
            .collect::<Vec<_>>();
        ranked.sort_by_key(|(rank, ..)| std::cmp::Reverse(*rank));
        // Preserve breadth first. Use spare slots for a second independent
        // turn from long conversations. Different probes can hit the same turn.
        let mut first = Vec::new();
        let mut next = Vec::new();
        let mut turns = std::collections::HashMap::new();
        for (_, turn, row) in ranked {
            if let Some(origin) = turns.get(&row.session_id) {
                if *origin != turn
                    && plan.identifier.is_none()
                    && !next
                        .iter()
                        .any(|e: &SessionSummary| e.session_id == row.session_id)
                {
                    next.push(row);
                }
            } else {
                turns.insert(row.session_id.clone(), turn);
                first.push(row);
                if first.len() == 8 {
                    break;
                }
            }
        }
        first.extend(next.into_iter().take(8 - first.len()));
        Ok(first)
    }

    // Require the whole anchor, matching index identities and consecutive
    // turns. A known progress acknowledgement can precede the actual result.
    // Neither adjacent row has a verified speaker in the FTS index.
    pub(crate) fn indexed_followup(
        &self,
        id: &str,
        turn: i64,
        question: &str,
    ) -> Result<Option<(i64, String)>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = db.prepare(
            "SELECT n.turn_index, substr(b.body,1,1024)
             FROM transcript_search_rows r
             JOIN session_turns_fts a ON a.rowid=r.rowid AND a.session_id=r.session_id AND a.turn_index=r.turn_index
             JOIN transcript_search_rows n ON n.session_id=r.session_id AND n.turn_index BETWEEN r.turn_index+1 AND r.turn_index+2
             JOIN session_turns_fts b ON b.rowid=n.rowid AND b.session_id=n.session_id AND b.turn_index=n.turn_index
             WHERE r.session_id=?1 AND r.turn_index=?2 AND trim(a.body)=?3 COLLATE NOCASE
             ORDER BY n.turn_index LIMIT 2",
        )?;
        let rows = stmt.query_map(params![id, turn, question.trim()], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        for (offset, row) in rows.enumerate() {
            let (number, text) = row?;
            if turn.checked_add(offset as i64 + 1) != Some(number)
                || text.trim_end().ends_with(['?', '？'])
                || text.trim().eq_ignore_ascii_case(question.trim())
                || !super::overview::useful(&text, question)
            {
                return Ok(None);
            }
            if crate::quality::is_lookup_progress(&text) {
                continue;
            }
            return Ok(crate::quality::session_digest(&text)
                .filter(|text| !text.trim().is_empty() && super::overview::useful(text, question))
                .map(|text| (number, text.chars().take(320).collect())));
        }
        Ok(None)
    }

    pub(crate) fn source_passages(
        &self,
        query: &str,
        plan: &super::overview::PassageQuery,
        workspace: Option<&str>,
        session: Option<&str>,
    ) -> Result<Vec<(SessionSummary, Option<usize>, usize)>> {
        let term = query.trim();
        if term.is_empty() {
            return Ok(Vec::new());
        }
        if session.is_none() && super::overview::asks_purpose(term) {
            if let Some(path) = workspace {
                return Ok(self
                    .project_overview(term, path)?
                    .into_iter()
                    .map(|row| {
                        let weight = plan.score(&row.rolling_digest);
                        (row, None, weight)
                    })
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
        let pair = plan.label_pair().filter(|_| scoped && probes.is_none());
        let phrase = search_phrase(identifier.or(pair.as_deref()).unwrap_or(term));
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
        let check_coverage =
            probes.is_some() || identifier.is_some() || pair.is_some() || !alternatives.is_empty();
        let mut rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        drop(conn);
        if probes.is_some() && workspace.is_some() && session.is_none() {
            rows.extend(self.indexed_fragments(plan, workspace)?);
        }
        // A verbatim question alone is not evidence. Keep it as a cursor
        // only when the same conversation has a usable next turn.
        let mut repeats = std::collections::HashSet::new();
        for (turn, mut row) in rows {
            let mut score = plan.score(&row.rolling_digest);
            let anchored_question = score == 0
                && term.ends_with(['?', '？'])
                && term.chars().count() >= 6
                && row.rolling_digest.trim().eq_ignore_ascii_case(term)
                && super::overview::useful(term, term.trim_end_matches(['?', '？']))
                && repeats.len() < 12
                && repeats.insert((row.session_id.clone(), turn))
                && self
                    .indexed_followup(&row.session_id, turn, term)?
                    .is_some();
            if anchored_question {
                // Break a literal tie against a later quote of the same question.
                score = 101;
            }
            if score == 0 && (check_coverage || !super::overview::useful(&row.rolling_digest, term))
            {
                continue;
            }
            let tier = plan.concept_tier(&row.rolling_digest);
            let reported = scope.is_some()
                && Self::reported_change(identifier.unwrap_or(term), &row.rolling_digest);
            if row.mission.trim() == row.rolling_digest.trim() || plan.score(&row.mission) == 0 {
                row.mission.clear();
            }
            row.rolling_digest = format!("[turn {turn}] {}", row.rolling_digest);
            passages.push(((reported, score), tier, row, turn));
        }
        // Explicit progress notes and their results may split the search
        // terms. Ordinary questions can start a new topic: attach local
        // context after selection, without letting it change the ranking.
        passages.sort_by_key(|(key, ..)| std::cmp::Reverse(*key));
        if scope.is_some() && probes.is_some() {
            let mut checked = std::collections::HashSet::new();
            for ((_, score), tier, row, turn) in &mut passages {
                if checked.len() == 12 {
                    break;
                }
                let Some((_, text)) = row.rolling_digest.split_once("] ") else {
                    continue;
                };
                if !(4..100).contains(score)
                    || !crate::quality::is_lookup_progress(text)
                    || !checked.insert((row.session_id.clone(), *turn))
                {
                    continue;
                }
                if let Some((_, next)) = self.indexed_followup(&row.session_id, *turn, text)? {
                    let pair = format!("{text} {next}").replace(['?', '？', '。', '\n'], " ");
                    // Overlapping fragments and the length of the response must
                    // not displace another, more recent answer from this thread.
                    let concepts = plan.concept_tier(&pair);
                    if concepts > *tier {
                        *score = plan.score(&pair).clamp(*score, (*score + 2).min(99));
                        *tier = concepts;
                    }
                }
            }
            passages.sort_by_key(|(key, ..)| std::cmp::Reverse(*key));
        }
        if scoped && crate::engine::lexical::asks_latest(query) {
            // Restore lexical peers before applying per-session deduplication.
            if let Some(((false, score @ 4..=99), _, best, _)) = passages.first() {
                let score = *score;
                let lead = best.rolling_digest.clone();
                for ((_, rank), _, row, _) in &mut passages {
                    if *rank < score && plan.revision_peer(&lead, &row.rolling_digest) {
                        *rank = score;
                    }
                }
                passages.sort_by_key(|(key, _, row, turn)| {
                    std::cmp::Reverse((*key, row.last_active_at, *turn))
                });
            }
        }
        let mut matches = Vec::new();
        let mut clients = std::collections::HashSet::new();
        let mut seen = std::collections::HashSet::new();
        let best = passages.first().map(|(rank, ..)| *rank);
        let best_coverage = passages
            .iter()
            .find(|(rank, ..)| rank.1 < 100)
            .map(|(rank, tier, ..)| (*rank, *tier));
        let (target, target_tier) = if best.is_some_and(|(_, s)| s >= 100) {
            (
                best_coverage.map(|(rank, _)| rank),
                best_coverage.map(|(_, tier)| tier),
            )
        } else {
            (best, passages.first().map(|(_, tier, ..)| *tier))
        };
        for (rank, tier, mut row, turn) in passages {
            if rank.1 < 100 && check_coverage && Some(rank) != target {
                let same_concept_tier = identifier.is_none()
                    && target.is_some_and(|(rep, _)| rank.0 == rep)
                    && target_tier.is_some_and(|t| t > 0 && tier >= t);
                // A second client may mention the same subject without the question's wording.
                if !same_concept_tier
                    && (scoped
                        || identifier.is_some()
                        || target.is_some_and(|(_, n)| rank.1 < n.saturating_sub(1)))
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
            .map(|((_, weight), _, row, turn)| (row, turn, weight))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn handoff_ranks_revisions_across_sessions_but_not_other_topics() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let project = "D:/Inventory";
        for (id, at, path, line) in [
            ("old", 1, project, "返修登记后，默认发货到原地址。"),
            (
                "revision",
                2,
                project,
                "登记返修后，改为只寄到用户确认的地点。",
            ),
            ("recent", 3, project, "退货登记后，改用仓库地址。"),
            ("other", 4, "D:/Other", "返修登记后，发货地址改为总部。"),
        ] {
            store
                .upsert_session(id, "qoder", Some(path), None, None, "idle")
                .unwrap();
            store
                .index_transcript(
                    id,
                    "test.jsonl",
                    "r1",
                    &[TranscriptTurn {
                        turn_index: 1,
                        role: "user".into(),
                        timestamp: Some(at),
                        text: line.into(),
                    }],
                )
                .unwrap();
            store
                .conn
                .lock()
                .unwrap()
                .execute(
                    "UPDATE sessions SET last_active_at=?1 WHERE session_id=?2",
                    rusqlite::params![at, id],
                )
                .unwrap();
        }
        let hits = store
            .raw_session_matches(
                "帮我继续做售后。返修登记之后，最后的发货怎么处理？给我原话，写一条验收用例。",
                Some(project),
                None,
            )
            .unwrap();
        assert_eq!(
            hits.first().map(|r| r.session_id.as_str()),
            Some("revision"),
            "{hits:?}"
        );
        assert!(hits.iter().all(|r| r.session_id != "other"));
        let old = store
            .raw_session_matches("最初返修登记后默认发货到原地址吗", Some(project), None)
            .unwrap();
        assert_eq!(old[0].session_id, "old");
    }

    #[test]
    fn handoff_keeps_identifiers_and_requires_independent_shared_terms() {
        use crate::{engine::lexical::asks_latest, storage::overview::PassageQuery};
        let plan = PassageQuery::new("接着做退款，提交之后最后怎么定的？给我原话，核对 api-v2。");
        assert_eq!(plan.identifier.as_deref(), Some("api-v2"));
        assert!(!asks_latest("后来改过，我要查的是最初的约定"));
        let plan = PassageQuery::new("这次文件归档之后，最后怎么处理？请给我原话。");
        assert!(!plan.literal.contains("原话"));
        let old = "文件归档后要重复校对";
        assert!(!plan.revision_peer(old, "归档照片的尺寸改为小图"));
        assert!(!plan.revision_peer(old, "文件归档后要改为自动校对吗？"));
        assert!(!plan.revision_peer(old, "文件已改为新版。手册归档。"));
        assert!(plan.revision_peer(old, "归档文件改为自动校对。"));
        let plan = PassageQuery::new("交付材料寄送地址后来怎么定的？");
        let lead = "交付材料寄送地址是公司前台。";
        assert!(plan.revision_peer(lead, "交付材料改为线上提交。"));
        assert!(!plan.revision_peer(lead, "交付材料收到后，部门名称改为财务部。"));
    }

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
    fn decision_keeps_an_independent_turn_after_covering_distinct_sessions() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, count) in [("first", 4), ("second", 1)] {
            store
                .upsert_session(id, "qoder", Some("D:/One"), None, None, "idle")
                .unwrap();
            let turns = (1..=count)
                .map(|turn_index| TranscriptTurn {
                    turn_index,
                    role: "assistant".into(),
                    timestamp: None,
                    text: format!("仓库冻结后的下载权限，第 {turn_index} 份说明。"),
                })
                .collect::<Vec<_>>();
            store
                .index_transcript(id, "test.jsonl", "r1", &turns)
                .unwrap();
        }
        let plan = crate::storage::overview::PassageQuery::new("仓库冻结后的下载权限");
        let hits = store.decision_passages(&plan, Some("D:/One")).unwrap();
        assert_eq!(hits.len(), 3);
        assert_ne!(hits[0].session_id, hits[1].session_id);
        assert_eq!(hits[2].session_id, "first");
        assert!(hits[..2]
            .iter()
            .all(|hit| hit.session_id != "first" || hit.rolling_digest != hits[2].rolling_digest));
    }

    #[test]
    fn decision_finds_answer_outside_frequent_subject_without_crossing_projects() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, path, text) in [
            ("lead", "D:/One", "普通用户有历史调用记录查询入口。"),
            ("direct", "D:/One", "停用后无法调用，调用记录仍保留。"),
            ("other", "D:/Other", "普通用户停用令牌后调用记录一律清空。"),
            (
                "echo",
                "D:/One",
                "memory_recall(普通用户停用令牌后调用记录还在吗) 没命中",
            ),
            ("archived", "D:/One", "旧 old-prod 0.1.5 | 已移除 |"),
            ("neighbor", "D:/One", "旧 old-prod-2 已移除"),
        ] {
            store
                .upsert_session(id, "qoder", Some(path), Some("private title"), None, "idle")
                .unwrap();
            store
                .index_transcript(
                    id,
                    "test.jsonl",
                    "r1",
                    &[TranscriptTurn {
                        turn_index: 5,
                        role: "assistant".into(),
                        timestamp: None,
                        text: text.into(),
                    }],
                )
                .unwrap();
        }
        let find = |q| {
            store
                .decision_passages(
                    &crate::storage::overview::PassageQuery::new(q),
                    Some("D:/One"),
                )
                .unwrap()
        };
        let results = find("普通用户停用令牌后调用记录还在吗");
        assert!(
            results.iter().any(|e| e.session_id == "direct"),
            "{results:?}"
        );
        assert!(results
            .iter()
            .all(|e| matches!(e.session_id.as_str(), "direct" | "lead") && e.mission.is_empty()));
        let global = store
            .decision_passages(
                &crate::storage::overview::PassageQuery::new("普通用户停用令牌后调用记录还在吗"),
                None,
            )
            .unwrap();
        assert!(global.iter().any(|e| e.session_id == "direct"));
        assert!(global.iter().any(|e| e.session_id == "other"));
        let retired = find("以前那个 old-prod 后来到底留没留");
        assert_eq!(retired.len(), 1, "{retired:?}");
        assert_eq!(retired[0].session_id, "archived");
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
    fn matched_reply_uses_spare_room_without_losing_other_hits() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let id = "codex:scope";
        store
            .upsert_session(id, "codex", None, Some("Test"), None, "idle")
            .unwrap();
        let turn = |n, role: &str, text: String| TranscriptTurn {
            turn_index: n,
            role: role.into(),
            text,
            timestamp: None,
        };
        let mut rows = vec![
            turn(1, "assistant", format!("修订结果{}", "甲".repeat(400))),
            turn(2, "assistant", format!("修订结果{}", "乙".repeat(400))),
            turn(3, "user", format!("修订结果{}", "丙".repeat(64))),
            turn(
                4,
                "assistant",
                format!(
                    "修订结果 {}保留回滚。PASSWORD=example {}",
                    "丁".repeat(165),
                    "戊".repeat(300)
                ),
            ),
        ];
        store.index_transcript(id, "log", "one", &rows).unwrap();
        let page = store.chain_overview(None, "修订结果", 0).unwrap();
        let get = |q| {
            store
                .transcript_previews(&page.sessions, q, true)
                .unwrap()
                .remove(id)
                .unwrap()
        };
        let global = store
            .transcript_previews(&page.sessions, "修订结果", false)
            .unwrap();
        assert_eq!(global[id].hits[0].text.chars().count(), 112);
        let preview = get("修订结果");
        assert!(!preview.more);
        assert_eq!(
            preview
                .hits
                .iter()
                .map(|h| h.turn_index)
                .collect::<Vec<_>>(),
            [4, 3, 2, 1]
        );
        assert_eq!(
            preview
                .hits
                .iter()
                .map(|h| h.text.chars().count())
                .sum::<usize>(),
            PREVIEW_CHARS
        );
        let reply = &preview.hits[0];
        assert!(reply.text.contains("保留回滚") && !reply.text.contains("example"));
        assert!(reply.truncated && !reply.complete && preview.hits[1].complete);
        // A lone match near the right edge must keep its term after clipping.
        rows.push(turn(5, "user", "其他主题".into()));
        rows.push(turn(
            6,
            "assistant",
            format!("{}修订结果", "己".repeat(151)),
        ));
        store.index_transcript(id, "log", "two", &rows).unwrap();
        let next = get("修订结果");
        assert!(next.more);
        assert!(next.hits[0].text.ends_with("修订结果"));
        assert!(next.hits[0].text.chars().count() <= 112);
        assert!(next.hits[0].start_char.is_some());
        assert!(next.hits[1].text.chars().count() <= 112);
        assert!(get("保留回滚").hits[0].text.chars().count() <= 112);
    }

    #[test]
    fn long_preview_tracks_the_redacted_display_offset() {
        let source = format!(
            "{} PASSWORD=example {}变更范围{}",
            "İ".repeat(150),
            "中".repeat(9000),
            "尾".repeat(180)
        );
        let (text, start, truncated) = hit_text(&source, "变更范围", 112).unwrap();
        assert!(truncated && start > 8400);
        assert_eq!(text.chars().count(), 112);
        assert_eq!(
            text.chars().skip(35).take(4).collect::<String>(),
            "变更范围"
        );
        let displayed = crate::quality::redact(&source);
        assert_eq!(
            displayed.chars().skip(start).take(112).collect::<String>(),
            text
        );
        assert!(hit_text(&source, "example", 112).is_none());
        assert_eq!(
            hit_text("变更范围", "变更范围", 112),
            Some(("变更范围".into(), 0, false))
        );
        let (_, at, cut) =
            hit_text(&format!("变更范围{}", "尾".repeat(120)), "变更范围", 112).unwrap();
        assert!(cut && at == 0);
    }

    #[test]
    fn preview_balances_speakers_and_marks_only_whole_user_messages() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let id = "workbuddy:mix";
        store
            .upsert_session(id, "workbuddy", None, Some("Test"), None, "idle")
            .unwrap();
        let turn = |n, role: &str, text: &str| TranscriptTurn {
            turn_index: n,
            role: role.into(),
            timestamp: None,
            text: text.into(),
        };
        let mut rows = vec![
            turn(1, "user", "先别动回滚条件。"),
            turn(2, "user", "更新回滚条件。"),
        ];
        rows.extend((3..=9).map(|n| turn(n, "assistant", "重复回滚条件。")));
        store.index_transcript(id, "log", "one", &rows).unwrap();
        assert!(store.transcript_index_current(id, "log", "one").unwrap());
        let page = store.chain_overview(None, "回滚条件", 0).unwrap();
        for word in ["回滚", "回滚条件"] {
            let preview = &store
                .transcript_previews(&page.sessions, word, true)
                .unwrap()[id];
            assert!(preview.more);
            assert_eq!(
                preview
                    .hits
                    .iter()
                    .map(|h| (h.turn_index, h.role.as_deref(), h.complete))
                    .collect::<Vec<_>>(),
                [
                    (9, Some("assistant"), false),
                    (8, Some("assistant"), false),
                    (2, Some("user"), true),
                    (1, Some("user"), true)
                ]
            );
        }
        store
            .append_transcript_index(
                id,
                "log",
                "two",
                &[
                    turn(1, "user", "<teammate-message>原因说明</teammate-message>"),
                    turn(2, "user", &format!("原因说明{}", "长".repeat(220))),
                    turn(3, "user", "原因说明 PASSWORD=example"),
                    turn(4, "user", "<user_query>原因说明</user_query>"),
                ],
            )
            .unwrap();
        let preview = &store
            .transcript_previews(&page.sessions, "原因说明", true)
            .unwrap()[id];
        assert_eq!(preview.hits.len(), 4);
        assert_eq!(preview.hits[3].role.as_deref(), Some("agent_handoff"));
        assert_eq!(preview.hits[3].turn_index, 10);
        assert!(preview
            .hits
            .iter()
            .all(|h| !h.complete && !h.text.contains("example")));
        assert_eq!(preview.hits[0].text, "原因说明");
        let mut rows = vec![
            turn(1, "user", "早期确认"),
            turn(2, "user", "已有掩码 [REDACTED]"),
        ];
        rows.extend((3..=7).map(|n|turn(n,"user",r#"<send_user_message_question_reply>[{"question":"早期确认","answer":"好"}]</send_user_message_question_reply>"#)));
        store.index_transcript(id, "log", "two", &rows).unwrap();
        let hidden = &store
            .transcript_previews(&page.sessions, "早期确认", true)
            .unwrap()[id];
        assert!(hidden.more && hidden.hits.is_empty());
        let masked = &store
            .transcript_previews(&page.sessions, "已有掩码", true)
            .unwrap()[id];
        assert!(!masked.hits[0].complete);
        assert!(store.transcript_index_current(id, "log", "two").unwrap());
        assert!(!store.transcript_index_current(id, "log", "one").unwrap());
    }

    #[test]
    fn legacy_preview_keeps_searchable_text_until_speaker_refresh() {
        let path = std::env::temp_dir().join(format!("amem-preview-{}.db", ulid::Ulid::new()));
        let id = "qoder:legacy";
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(&include_str!("schema.sql").replace("    role TEXT,", ""))
                .unwrap();
            conn.execute_batch("INSERT INTO sessions(session_id,agent_product,status,started_at,last_active_at)
                VALUES ('qoder:legacy','qoder','idle',1,1);
                INSERT INTO transcript_search_rows(session_id,turn_index) VALUES ('qoder:legacy',1);
                INSERT INTO session_turns_fts(rowid,session_id,turn_index,body) VALUES (1,'qoder:legacy',1,'原始记录');
                INSERT INTO transcript_search_state VALUES ('qoder:legacy','log','rev');").unwrap();
        }
        {
            let store = SqliteStore::open(&path).unwrap();
            assert!(!store.transcript_index_current(id, "log", "rev").unwrap());
            let page = store.chain_overview(None, "原始记录", 0).unwrap();
            let old = &store
                .transcript_previews(&page.sessions, "原始记录", true)
                .unwrap()[id]
                .hits[0];
            assert!(old.role.is_none() && !old.complete);
            store
                .index_transcript(
                    id,
                    "log",
                    "rev",
                    &[TranscriptTurn {
                        turn_index: 1,
                        role: "user".into(),
                        timestamp: None,
                        text: "原始记录".into(),
                    }],
                )
                .unwrap();
        }
        {
            let store = SqliteStore::open(&path).unwrap();
            assert!(store.transcript_index_current(id, "log", "rev").unwrap());
            let page = store.chain_overview(None, "原始记录", 0).unwrap();
            let refreshed = &store
                .transcript_previews(&page.sessions, "原始记录", true)
                .unwrap()[id]
                .hits[0];
            assert_eq!(refreshed.role.as_deref(), Some("user"));
            assert!(refreshed.complete);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn transcript_previews_keep_only_recent_matches_from_the_current_page() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for id in ["qoder:left", "qoder:right"] {
            store
                .upsert_session(id, "qoder", None, Some("Shared"), None, "idle")
                .unwrap();
            let turns: Vec<_> = (1..=6)
                .map(|turn_index| TranscriptTurn {
                    turn_index,
                    role: "user".into(),
                    timestamp: None,
                    text: format!("{id} 记录回滚条件 {turn_index}"),
                })
                .collect();
            store
                .index_transcript(id, "source.jsonl", id, &turns)
                .unwrap();
        }
        let page = store.chain_overview(None, "回滚条件", 0).unwrap();
        assert_eq!(page.sessions.len(), 2);
        for term in ["回滚", "回滚条件"] {
            let previews = store
                .transcript_previews(&page.sessions[..1], term, true)
                .unwrap();
            assert_eq!(previews.len(), 1);
            let id = &page.sessions[0].session.session_id;
            let preview = &previews[id];
            assert!(preview.more);
            assert_eq!(
                preview
                    .hits
                    .iter()
                    .map(|hit| hit.turn_index)
                    .collect::<Vec<_>>(),
                [6, 5, 4, 3]
            );
            assert!(preview.hits.iter().all(|hit| hit.text.contains(id)));
        }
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

    #[test]
    fn progress_bridge_requires_contiguous_turns_and_beats_a_later_quote() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let q = "导入按钮为什么一直是灰色？";
        for (id, middle, last) in [
            ("wait", "让我检查一下导入界面。", 9),
            ("gap", "我先查下导入界面。", 10),
            ("topic", "先打开导出配置吗？", 9),
            ("error", "API Error: quota exceeded", 9),
        ] {
            db.upsert_session(id, "codex", Some("D:/Import"), None, None, "idle")
                .unwrap();
            let turns = [
                (7, q),
                (8, middle),
                (last, "还没有选择文件。"),
                (11, "原文是：导入按钮为什么一直是灰色？"),
            ]
            .into_iter()
            .map(|(turn_index, text)| TranscriptTurn {
                turn_index,
                role: "user".into(),
                timestamp: None,
                text: text.into(),
            })
            .collect::<Vec<_>>();
            db.index_transcript(id, "test.jsonl", "1", &turns).unwrap();
            let next = db.indexed_followup(id, 7, q).unwrap();
            if id == "wait" {
                assert_eq!(next, Some((9, "还没有选择文件。".into())));
                let hits = db.raw_session_matches(q, Some("D:/Import"), None).unwrap();
                assert!(hits[0].rolling_digest.starts_with("[turn 7]"));
            } else {
                assert!(next.is_none(), "{id}");
            }
        }
    }

    #[test]
    fn an_older_question_cannot_borrow_evidence_to_displace_the_newer_result() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        db.upsert_session("updates", "codex", Some("D:/Export"), None, None, "idle")
            .unwrap();
        let long = format!("导出工具已升级。{}", "详情见说明。".repeat(40));
        let turns = [
            "导出工具有新版本吗？",
            "共享目录的访问方式另行通知。",
            &long,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, text)| TranscriptTurn {
            turn_index: i + 1,
            role: if i == 0 { "user" } else { "assistant" }.into(),
            timestamp: None,
            text: text.into(),
        })
        .collect::<Vec<_>>();
        db.index_transcript("updates", "test.jsonl", "1", &turns)
            .unwrap();
        let hits = db
            .raw_session_matches("导出工具能不能放到共享目录", Some("D:/Export"), None)
            .unwrap();
        assert!(hits[0].rolling_digest.starts_with("[turn 3]"));
    }

    #[test]
    fn a_report_ending_in_a_clarification_is_not_a_question_anchor() {
        let plan = super::super::overview::PassageQuery::new("上传检查的结果是啥");
        assert!(plan.dialogue_anchor("上传检查怎么样？结果出来了吗"));
        assert!(!plan.dialogue_anchor("检查已通过。要继续上传吗？"));
        assert!(!plan.dialogue_anchor("检测到 2 处冲突\n确认继续上传？"));
    }

    #[test]
    fn spoken_query_keeps_a_two_word_technical_term_together() {
        let plan = super::super::overview::PassageQuery::new("你上回说的API gateway啥意思");
        assert!(plan.score("API Gateway 指网关服务") > 0);
        for unrelated in ["api key, cloud gateway", "fastapi gateway", "api gateways"] {
            assert_eq!(plan.score(unrelated), 0);
        }
    }

    #[test]
    fn repeated_question_must_have_adjacent_evidence_in_the_same_session() {
        let db = SqliteStore::open(Path::new(":memory:")).unwrap();
        let q = "为什么下载一直卡住？";
        for (id, workspace, next) in [
            ("alone", "D:/One", None),
            ("follow", "D:/One", Some("缓存过期，重新拉取后已完成。")),
            ("question", "D:/One", Some("列表里还有什么？")),
            ("audit", "D:/One", Some("实机库复测命中了第三条原话")),
            ("other", "D:/Two", Some("另一个项目的内容")),
        ] {
            db.upsert_session(id, "codex", Some(workspace), None, None, "idle")
                .unwrap();
            let turns = [Some(q), next]
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, text)| TranscriptTurn {
                    turn_index: i + 1,
                    role: if i == 0 { "user" } else { "assistant" }.into(),
                    timestamp: None,
                    text: text.into(),
                })
                .collect::<Vec<_>>();
            db.index_transcript(id, "test.jsonl", "1", &turns).unwrap();
        }
        let hits = db.raw_session_matches(q, Some("D:/One"), None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, "follow");
        assert!(db
            .indexed_followup("follow", 1, "错误的锚点")
            .unwrap()
            .is_none());
        assert!(db
            .indexed_followup("follow", 1, q)
            .unwrap()
            .unwrap()
            .1
            .contains("缓存"));
    }

    #[test]
    fn literal_repeat_does_not_drop_original_answer_and_audit_tables_are_excluded() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let query = "上次星图拖拽动效改了什么";
        let origin_text = "已完成三维记忆星图的拨弦拖拽回弹、星光涟漪与游星彗尾动效。";
        let audit_text = "| 上次星图拖拽动效改了什么 | ❌ | ❌ |\n| 上次星图拖拽动效改了什么 | 找到测试报告 | 找到 Antigravity 第 57 轮原始说明 |";
        let adjacent_text = "关于星图拖拽动效，还要再核对一次";
        let repeat_text = "请确认一下上次星图拖拽动效改了什么";

        for (id, text) in [
            ("origin", origin_text),
            ("audit", audit_text),
            ("adjacent", adjacent_text),
            ("repeat", repeat_text),
        ] {
            store
                .upsert_session(id, "codex", Some("D:/One"), None, None, "idle")
                .unwrap();
            store
                .index_transcript(
                    id,
                    "test.jsonl",
                    "r1",
                    &[TranscriptTurn {
                        turn_index: 5,
                        role: "assistant".into(),
                        timestamp: None,
                        text: text.into(),
                    }],
                )
                .unwrap();
        }

        let hits = store
            .raw_session_matches(query, Some("D:/One"), None)
            .unwrap();
        let ids: Vec<_> = hits.iter().map(|h| h.session_id.as_str()).collect();
        assert!(!ids.contains(&"audit"), "{ids:?}");
        assert!(ids.contains(&"adjacent"), "{ids:?}");
        assert!(ids.contains(&"origin"), "{ids:?}");
    }
}
