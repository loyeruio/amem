use super::{InsertMemoryOutcome, MemoryInput, SqliteStore};
use crate::config::{now_ts, sha256_hex};
use crate::engine::preferences::{equivalent_preference, PreferenceTopic};
use crate::protocol::types::MemoryHit;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

const OBSERVATION_WINDOW: i64 = 30 * 24 * 60 * 60;
const OBSERVATION_LIMIT: usize = 48;

pub(crate) struct ObservedPreference {
    pub value: String,
    pub conversations: u32,
}

const LOOKUP: &str = "SELECT m.id, m.compact_code, m.compact_line, m.source_agent, m.source_session_id
    FROM cues c JOIN synapses e ON e.src_id=c.id AND e.src_type='cue' AND e.dst_type='memory' AND e.edge_type='contains'
    JOIN memories m ON m.id=e.dst_id
    WHERE c.norm_term=?1 AND m.scope='global' AND m.ingest_mode='explicit' AND m.compact_code LIKE '[GP_R]'
      AND substr(m.compact_line, -length(?2))=?2
      AND m.status IN ('active','consolidated') AND m.valid_from<=?3 AND (m.valid_to IS NULL OR m.valid_to>?3)
    ORDER BY m.created_at DESC,m.id DESC LIMIT 1";

fn current_preference(
    conn: &Connection,
    topic: PreferenceTopic,
    now: i64,
) -> Result<Option<MemoryHit>> {
    let context = format!(" | C:{}", topic.cue());
    Ok(conn
        .query_row(LOOKUP, params![topic.cue(), context, now], |row| {
            Ok(MemoryHit {
                memory_id: row.get(0)?,
                compact_code: row.get(1)?,
                compact_line: row.get(2)?,
                source_agent: row.get(3)?,
                source_session_id: row.get(4)?,
                scope: "global".into(),
                workspace_path: None,
                score: 1.0,
                triggered_by: vec!["user_preference".into()],
            })
        })
        .optional()?)
}

impl SqliteStore {
    pub(crate) fn personal_preference(&self, topic: PreferenceTopic) -> Result<Option<MemoryHit>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        current_preference(&conn, topic, now_ts())
    }

    pub(crate) fn write_personal_preference(
        &self,
        topic: PreferenceTopic,
        input: &MemoryInput<'_>,
        only_if_unset: bool,
    ) -> Result<Option<InsertMemoryOutcome>> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ts();
        let prior = current_preference(&tx, topic, now)?;
        if only_if_unset
            && prior
                .as_ref()
                .is_some_and(|hit| hit.compact_line != input.compact_line)
        {
            return Ok(None);
        }
        if !only_if_unset {
            tx.execute(
                "DELETE FROM memories WHERE scope='ephemeral' AND status='archived' AND compact_code=?1",
                [observation_code(topic)],
            )?;
        }
        if let Some(hit) = prior
            .as_ref()
            .filter(|hit| hit.compact_line == input.compact_line)
        {
            tx.commit()?;
            return Ok(Some(InsertMemoryOutcome {
                memory_id: hit.memory_id.clone(),
                deduplicated: true,
                cue_ids: Vec::new(),
                pending_cues: Vec::new(),
            }));
        }
        let outcome =
            Self::insert_memory(&tx, input, prior.as_ref().map(|hit| hit.memory_id.as_str()))?;
        if let Some(prior) = prior.filter(|hit| hit.memory_id != outcome.memory_id) {
            tx.execute(
                "UPDATE memories SET valid_to=?1,updated_at=?1 WHERE id=?2",
                params![now, prior.memory_id],
            )?;
            tx.execute(
                "INSERT INTO memory_replacements (old_memory_id,new_memory_id,relation,evidence,created_at)
                 VALUES (?1,?2,'update',?3,?4)",
                params![prior.memory_id, outcome.memory_id, input.raw_content, now],
            )?;
        }
        tx.commit()?;
        Ok(Some(outcome))
    }

    pub(crate) fn observe_personal_preference(
        &self,
        topic: PreferenceTopic,
        value: &str,
        conversation: &str,
        equivalent_values: &[String],
    ) -> Result<ObservedPreference> {
        let code = observation_code(topic);
        let id = sha256_hex(&format!("{code}:{conversation}"));
        let now = now_ts();
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut matching = Vec::new();
        {
            let mut stmt = tx.prepare_cached(
                "SELECT compact_line FROM memories WHERE scope='ephemeral' AND status='archived'
                 AND compact_code=?1 AND valid_to>?2
                 GROUP BY compact_line ORDER BY min(created_at),compact_line",
            )?;
            let rows = stmt.query_map(params![code, now], |row| row.get::<_, String>(0))?;
            for row in rows {
                let prior = row?;
                if equivalent_preference(&prior, value) || equivalent_values.contains(&prior) {
                    matching.push(prior);
                }
            }
        }
        let representative = matching.first().map(String::as_str).unwrap_or(value);
        for previous in matching.iter().skip(1) {
            tx.execute(
                "UPDATE memories SET compact_line=?1, raw_content=coalesce(raw_content,compact_line)
                 WHERE scope='ephemeral' AND status='archived' AND compact_code=?2 AND compact_line=?3",
                params![representative, code, previous],
            )?;
        }
        tx.execute(
            "INSERT INTO memories (id,compact_code,compact_line,raw_content,content_sha256,scope,source_agent,
                 status,last_accessed_at,created_at,updated_at,valid_to)
             VALUES (?1,?2,?3,?4,?1,'ephemeral','amem','archived',?5,?5,?5,?6)
             ON CONFLICT(id) DO UPDATE SET compact_line=excluded.compact_line,
                 raw_content=excluded.raw_content,
                 updated_at=excluded.updated_at, valid_to=excluded.valid_to",
            params![id, code, representative, value, now, now + OBSERVATION_WINDOW],
        )?;
        tx.execute(
            "DELETE FROM memories WHERE scope='ephemeral' AND status='archived' AND compact_code=?1
             AND (valid_to<=?2 OR id IN (
                 SELECT id FROM memories WHERE scope='ephemeral' AND status='archived' AND compact_code=?1
                 ORDER BY updated_at DESC,id DESC LIMIT -1 OFFSET ?3
             ))",
            params![code, now, OBSERVATION_LIMIT],
        )?;
        let count = tx.query_row(
            "SELECT count(*) FROM memories WHERE scope='ephemeral' AND status='archived'
             AND compact_code=?1 AND compact_line=?2 AND valid_to>?3",
            params![code, representative, now],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(ObservedPreference {
            value: representative.to_owned(),
            conversations: count,
        })
    }

    pub(crate) fn personal_preference_observations(
        &self,
        topic: PreferenceTopic,
    ) -> Result<Vec<ObservedPreference>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT compact_line,count(*) FROM memories
             WHERE scope='ephemeral' AND status='archived' AND compact_code=?1 AND valid_to>?2
             GROUP BY compact_line ORDER BY max(updated_at) DESC,compact_line LIMIT 8",
        )?;
        let observations = stmt.query_map(params![observation_code(topic), now_ts()], |row| {
            Ok(ObservedPreference {
                value: row.get(0)?,
                conversations: row.get(1)?,
            })
        })?;
        Ok(observations.collect::<rusqlite::Result<_>>()?)
    }
}

fn observation_code(topic: PreferenceTopic) -> String {
    format!("amem:preference-observation:{}", topic.key())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::compressor::format_compact_line;
    use std::path::Path;

    #[test]
    fn replacing_a_preference_preserves_history_and_supports_returning_to_an_old_value() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let topic = PreferenceTopic::Writing;
        let save = |fact| {
            let line = format_compact_line("[GP7R]", fact, Some(topic.cue()), None, None);
            store
                .write_personal_preference(
                    topic,
                    &MemoryInput {
                        compact_code: "[GP7R]",
                        compact_line: &line,
                        raw_content: fact,
                        scope: "global",
                        workspace_path: None,
                        source_agent: "amem",
                        source_session_id: None,
                        ingest_mode: "explicit",
                        importance: 0.75,
                        keywords: &[topic.cue().into()],
                    },
                    false,
                )
                .unwrap()
                .unwrap()
        };
        let a = save("先说明背景，再给结论");
        let b = save("先给结论，再说明依据");
        let duplicate = save("先给结论，再说明依据");
        let last = save("先说明背景，再给结论");
        assert!(duplicate.deduplicated);
        assert_eq!(duplicate.memory_id, b.memory_id);
        assert_ne!(a.memory_id, last.memory_id);
        assert_eq!(
            store.personal_preference(topic).unwrap().unwrap().memory_id,
            last.memory_id
        );
        assert!(store
            .personal_preference(PreferenceTopic::Review)
            .unwrap()
            .is_none());
        let conn = store.conn.lock().unwrap();
        let edges: u32 = conn
            .query_row("SELECT count(*) FROM memory_replacements", [], |r| r.get(0))
            .unwrap();
        assert_eq!(edges, 2);
    }
}
