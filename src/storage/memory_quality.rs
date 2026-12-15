use super::{InsertMemoryOutcome, SqliteStore};
use crate::config::{now_ts, workspace_hash};
use crate::embedding::openai_compat::{bytes_to_f32_vec, f32_slice_to_bytes, validate_embedding};
use crate::engine::memory_scope::{older_note_is_session_local, EXTRACTED_EVIDENCE_MARKER};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};

pub(crate) struct MemoryInput<'a> {
    pub compact_code: &'a str,
    pub compact_line: &'a str,
    pub raw_content: &'a str,
    pub scope: &'a str,
    pub workspace_path: Option<&'a str>,
    pub source_agent: &'a str,
    pub source_session_id: Option<&'a str>,
    pub ingest_mode: &'a str,
    pub importance: f32,
    pub keywords: &'a [String],
}

pub(crate) struct SemanticCandidate {
    pub id: String,
    pub line: String,
    pub similarity: f32,
}

pub(crate) enum SemanticAction<'a> {
    Insert,
    Reuse(&'a str),
    Replace {
        prior: &'a str,
        relation: &'static str,
        evidence: &'a str,
    },
}

pub(super) fn migrate(conn: &Connection) -> Result<()> {
    let columns = conn
        .prepare("PRAGMA table_info(ingest_cursors)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (column, sql) in [
        ("parse_ok_count", "ALTER TABLE ingest_cursors ADD COLUMN parse_ok_count INTEGER NOT NULL DEFAULT 0"),
        ("parse_err_count", "ALTER TABLE ingest_cursors ADD COLUMN parse_err_count INTEGER NOT NULL DEFAULT 0"),
        ("consecutive_parse_errors", "ALTER TABLE ingest_cursors ADD COLUMN consecutive_parse_errors INTEGER NOT NULL DEFAULT 0"),
    ] {
        if !columns.iter().any(|existing| existing == column) {
            conn.execute(sql, [])?;
        }
    }
    let old_embeddings = conn
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE type='table' AND name='memory_embeddings'",
            [],
            |row| row.get::<_, String>(0),
        )
        .optional()?
        .is_some_and(|sql| sql.contains("length(embedding) = 16384"));
    if old_embeddings {
        conn.execute_batch("ALTER TABLE memory_embeddings RENAME TO memory_embeddings_legacy;")?;
    }
    conn.execute_batch(include_str!("quality_schema.sql"))?;
    if old_embeddings {
        conn.execute_batch(
            "INSERT INTO memory_embeddings(memory_id,model_key,embedding)
             SELECT memory_id,model_key,embedding FROM memory_embeddings_legacy;
             DROP TABLE memory_embeddings_legacy;",
        )?;
    }
    Ok(())
}

impl SqliteStore {
    pub(crate) fn nearest_project_memories(
        &self,
        workspace: &str,
        model: &str,
        vector: &[f32],
    ) -> Result<Vec<SemanticCandidate>> {
        validate_embedding(vector, vector.len())?;
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(
            "SELECT m.id, m.compact_line, e.embedding, m.source_session_id IS NOT NULL,
                    CASE WHEN m.ingest_mode='passive' AND m.id NOT GLOB 'history-*'
                              AND instr(m.raw_content,?4)>0 THEN substr(m.raw_content,1,900) END
             FROM memories m JOIN memory_embeddings e ON e.memory_id=m.id
             WHERE m.scope='project' AND m.workspace_hash=?1 AND e.model_key=?2
               AND m.status='active' AND m.valid_from<=?3
               AND (m.valid_to IS NULL OR m.valid_to>?3)",
        )?;
        let mut rows = statement.query(params![
            workspace,
            model,
            now_ts(),
            EXTRACTED_EVIDENCE_MARKER
        ])?;
        let mut nearest: Vec<SemanticCandidate> = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(2)?;
            let other = bytes_to_f32_vec(&bytes);
            if other.len() != vector.len() {
                continue;
            }
            let similarity: f32 = vector.iter().zip(&other).map(|(a, b)| a * b).sum();
            if !similarity.is_finite() || similarity < 0.78 {
                continue;
            }
            let line: String = row.get(1)?;
            let evidence: Option<String> = row.get(4)?;
            if older_note_is_session_local("project", &line, evidence.as_deref(), row.get(3)?) {
                continue;
            }
            nearest.push(SemanticCandidate {
                id: row.get(0)?,
                line,
                similarity,
            });
            nearest.sort_unstable_by(|a, b| {
                b.similarity
                    .total_cmp(&a.similarity)
                    .then_with(|| a.id.cmp(&b.id))
            });
            nearest.truncate(3);
        }
        Ok(nearest)
    }

    pub(crate) fn write_passive_memory(
        &self,
        input: &MemoryInput<'_>,
        embedding: Option<(&str, &[f32])>,
        action: SemanticAction<'_>,
    ) -> Result<InsertMemoryOutcome> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now = now_ts();
        let workspace = workspace_hash(input.workspace_path);
        let prior = match (input.scope, &action) {
            ("project", SemanticAction::Reuse(id) | SemanticAction::Replace { prior: id, .. }) => {
                transaction
                    .query_row(
                        "SELECT id, compact_line, source_session_id IS NOT NULL,
                            CASE WHEN ingest_mode='passive' AND id NOT GLOB 'history-*'
                                      AND instr(raw_content,?4)>0 THEN substr(raw_content,1,900) END
                     FROM memories WHERE id=?1 AND workspace_hash=?2
                       AND scope='project' AND status='active' AND valid_from<=?3
                       AND (valid_to IS NULL OR valid_to>?3)",
                        params![id, workspace, now, EXTRACTED_EVIDENCE_MARKER],
                        |row| {
                            let line: String = row.get(1)?;
                            let evidence: Option<String> = row.get(3)?;
                            if older_note_is_session_local(
                                "project",
                                &line,
                                evidence.as_deref(),
                                row.get(2)?,
                            ) {
                                Ok(None)
                            } else {
                                row.get::<_, String>(0).map(Some)
                            }
                        },
                    )
                    .optional()?
                    .flatten()
            }
            _ => None,
        };
        if let (SemanticAction::Reuse(_), Some(id)) = (&action, &prior) {
            transaction.execute(
                "UPDATE memories SET access_count=access_count+1,last_accessed_at=?1,updated_at=?1 WHERE id=?2",
                params![now, id],
            )?;
            let memory_id = id.clone();
            transaction.commit()?;
            return Ok(InsertMemoryOutcome {
                memory_id,
                deduplicated: true,
                cue_ids: Vec::new(),
                pending_cues: Vec::new(),
            });
        }
        let result = Self::insert_memory(&transaction, input, prior.as_deref())?;
        if !result.deduplicated {
            if let Some((model, vector)) = embedding {
                write_embedding(&transaction, &result.memory_id, model, vector)?;
            }
            if let (
                SemanticAction::Replace {
                    relation, evidence, ..
                },
                Some(id),
            ) = (action, prior)
            {
                transaction.execute(
                    "UPDATE memories SET valid_to=?1,updated_at=?1 WHERE id=?2",
                    params![now, id],
                )?;
                transaction.execute(
                    "INSERT INTO memory_replacements
                        (old_memory_id,new_memory_id,relation,evidence,created_at)
                     VALUES (?1,?2,?3,?4,?5)",
                    params![id, result.memory_id, relation, evidence, now],
                )?;
            }
        }
        transaction.commit()?;
        Ok(result)
    }

    pub(crate) fn pending_memory_embeddings(
        &self,
        model: &str,
        limit: usize,
        workspace: Option<&str>,
    ) -> Result<Vec<(String, String)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut stmt = conn.prepare(
            "SELECT m.id,m.compact_line FROM memories m
             LEFT JOIN memory_embeddings e ON e.memory_id=m.id AND e.model_key=?1
             WHERE m.status='active' AND m.scope='project' AND m.workspace_hash IS NOT NULL
               AND m.valid_from<=?2 AND (m.valid_to IS NULL OR m.valid_to>?2)
               AND (?3 IS NULL OR m.workspace_hash=?3) AND e.memory_id IS NULL
             ORDER BY m.last_accessed_at DESC,m.created_at DESC,m.id LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![model, now_ts(), workspace, limit as i64], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn save_memory_embeddings(
        &self,
        model: &str,
        memories: &[(String, String)],
        vectors: &[Vec<f32>],
    ) -> Result<()> {
        anyhow::ensure!(
            memories.len() == vectors.len(),
            "incomplete memory embedding batch"
        );
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let transaction = conn.transaction()?;
        for ((id, _), vector) in memories.iter().zip(vectors) {
            write_embedding(&transaction, id, model, vector)?;
        }
        transaction.commit()?;
        Ok(())
    }
}

fn write_embedding(conn: &Connection, id: &str, model: &str, vector: &[f32]) -> Result<()> {
    validate_embedding(vector, vector.len())?;
    conn.execute(
        "INSERT INTO memory_embeddings (memory_id,model_key,embedding) VALUES (?1,?2,?3)
         ON CONFLICT(memory_id) DO UPDATE SET model_key=excluded.model_key,embedding=excluded.embedding",
        params![id, model, f32_slice_to_bytes(vector)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{now_ts, EXTRACTED_EVIDENCE_MARKER};
    use super::{MemoryInput, SemanticAction, SqliteStore};
    use crate::config::{workspace_hash, EMBEDDING_DIMENSIONS};
    use crate::protocol::types::ParseActivity;
    use rusqlite::Connection;
    use std::path::Path;
    use ulid::Ulid;

    fn fact<'a>(text: &'a str, workspace: &'a str) -> MemoryInput<'a> {
        MemoryInput {
            compact_code: "PC5D",
            compact_line: text,
            raw_content: text,
            scope: "project",
            workspace_path: Some(workspace),
            source_agent: "codex",
            source_session_id: None,
            ingest_mode: "passive",
            importance: 0.6,
            keywords: &[],
        }
    }

    #[test]
    fn scene_notes_keep_their_session_and_cannot_replace_project_evidence() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let old = store
            .write_passive_memory(
                &fact("[PC5D] F:接口契约规定必须校验状态。", "same-project"),
                None,
                SemanticAction::Insert,
            )
            .unwrap();
        let line = "[SC5D] F:本次仅用模拟接口验证。";
        let mut scene = fact(line, "same-project");
        scene.scope = "session";
        scene.source_session_id = Some("first");
        let first = store
            .write_passive_memory(
                &scene,
                None,
                SemanticAction::Replace {
                    prior: &old.memory_id,
                    relation: "update",
                    evidence: "本次仅用模拟接口验证",
                },
            )
            .unwrap();
        let repeat = store
            .write_passive_memory(&scene, None, SemanticAction::Insert)
            .unwrap();
        assert_eq!(first.memory_id, repeat.memory_id);
        scene.source_session_id = Some("second");
        let second = store
            .write_passive_memory(&scene, None, SemanticAction::Reuse(&old.memory_id))
            .unwrap();
        assert_ne!(first.memory_id, second.memory_id);
        assert_ne!(second.memory_id, old.memory_id);
        let graph = store
            .load_graph_snapshot(&crate::config::EmbeddingConfig::default().index())
            .unwrap();
        assert_eq!(
            graph
                .memories
                .iter()
                .find(|row| row.id == old.memory_id)
                .unwrap()
                .valid_to,
            None
        );
    }

    #[test]
    fn old_inferred_scene_notes_are_session_local_when_read() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let line = "[PC5D] F:本次仅用模拟接口验证跳转。";
        let raw = format!(
            "本次仅用模拟接口验证跳转。{EXTRACTED_EVIDENCE_MARKER}本次仅用模拟接口验证跳转。"
        );
        let mut input = fact(line, "same-project");
        input.source_session_id = Some("original-session");
        input.raw_content = &raw;
        let keywords = ["跳转".to_owned()];
        input.keywords = &keywords;
        let item = store
            .write_passive_memory(&input, None, SemanticAction::Insert)
            .unwrap();
        let graph = store
            .load_graph_snapshot(&crate::config::EmbeddingConfig::default().index())
            .unwrap();
        assert_eq!(graph.memories[0].scope, "session");
        assert!(graph.memories[0].compact_line.starts_with("[S"));
        assert!(store
            .session_chain("original-session", 0)
            .unwrap()
            .unwrap()
            .memories[0]
            .line
            .starts_with("[S"));
        assert!(store
            .continuation_evidence("original-session", now_ts())
            .unwrap()
            .is_empty());
        assert_eq!(
            store.find_distill_clusters(1).unwrap()[0].1[0].scope,
            "session"
        );
        assert_eq!(
            store.history_text(&item.memory_id).unwrap().unwrap().line,
            line
        );
    }

    #[test]
    fn duplicate_and_replacement_are_project_local_and_atomic() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let mut vector = vec![0.0; EMBEDDING_DIMENSIONS];
        vector[0] = 1.0;
        let first = store
            .write_passive_memory(
                &fact("[PC5D] F:开发服务监听 47319 端口。", "project-a"),
                Some(("model-a", &vector)),
                SemanticAction::Insert,
            )
            .unwrap();
        let workspace = workspace_hash(Some("project-a")).unwrap();
        let other = workspace_hash(Some("project-b")).unwrap();
        let nearest = store
            .nearest_project_memories(&workspace, "model-a", &vector)
            .unwrap();
        assert_eq!(nearest[0].id, first.memory_id);
        assert!(store
            .nearest_project_memories(&workspace, "model-b", &vector)
            .unwrap()
            .is_empty());
        assert!(store
            .nearest_project_memories(&other, "model-a", &vector)
            .unwrap()
            .is_empty());
        let duplicate = store
            .write_passive_memory(
                &fact("[PC5D] F:默认端口为 47319。", "project-a"),
                None,
                SemanticAction::Reuse(&first.memory_id),
            )
            .unwrap();
        assert!(duplicate.deduplicated);
        assert_eq!(first.memory_id, duplicate.memory_id);
        let switched = fact("[PC5D] F:本机已验证改用 47320。", "project-a");
        assert!(store
            .write_passive_memory(
                &switched,
                Some(("model-a", &vector)),
                SemanticAction::Replace {
                    prior: &first.memory_id,
                    relation: "invalid",
                    evidence: "已验证改用"
                },
            )
            .is_err());
        assert_eq!(
            store
                .nearest_project_memories(&workspace, "model-a", &vector)
                .unwrap()[0]
                .id,
            first.memory_id
        );
        let replacement = store
            .write_passive_memory(
                &switched,
                Some(("model-a", &vector)),
                SemanticAction::Replace {
                    prior: &first.memory_id,
                    relation: "update",
                    evidence: "已验证改用",
                },
            )
            .unwrap();
        let nearest = store
            .nearest_project_memories(&workspace, "model-a", &vector)
            .unwrap();
        assert_eq!(nearest.len(), 1);
        assert_eq!(nearest[0].id, replacement.memory_id);
        let conn = store.conn.lock().unwrap();
        let target: String = conn
            .query_row(
                "SELECT new_memory_id FROM memory_replacements WHERE old_memory_id=?1",
                [&first.memory_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(target, replacement.memory_id);
        let accesses: i64 = conn
            .query_row(
                "SELECT access_count FROM memories WHERE id=?1",
                [&first.memory_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(accesses, 2);
    }

    #[test]
    fn older_memory_embeddings_survive_migration_to_variable_dimensions() {
        let path = std::env::temp_dir().join(format!("amem-quality-{}.db", Ulid::new()));
        let workspace = "project-a";
        let mut old_vector = vec![0.0; EMBEDDING_DIMENSIONS];
        old_vector[0] = 1.0;
        let old_id = {
            let store = SqliteStore::open(&path).unwrap();
            let id = store
                .write_passive_memory(
                    &fact("[PC5D] F:Remember the old port.", workspace),
                    None,
                    SemanticAction::Insert,
                )
                .unwrap()
                .memory_id;
            let conn = store.conn.lock().unwrap();
            conn.execute_batch(
                "DROP TABLE memory_embeddings;
                 CREATE TABLE memory_embeddings (
                     memory_id TEXT PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
                     model_key TEXT NOT NULL,
                     embedding BLOB NOT NULL CHECK (length(embedding) = 16384)
                 );",
            )
            .unwrap();
            super::write_embedding(&conn, &id, "old-model", &old_vector).unwrap();
            id
        };
        {
            let store = SqliteStore::open(&path).unwrap();
            let mut new_vector = vec![0.0; 1024];
            new_vector[1] = 1.0;
            let new = store
                .write_passive_memory(
                    &fact("[PC5D] F:Record the new port.", workspace),
                    Some(("new-model", &new_vector)),
                    SemanticAction::Insert,
                )
                .unwrap();
            let key = workspace_hash(Some(workspace)).unwrap();
            assert_eq!(
                store
                    .nearest_project_memories(&key, "old-model", &old_vector)
                    .unwrap()[0]
                    .id,
                old_id
            );
            assert_eq!(
                store
                    .nearest_project_memories(&key, "new-model", &new_vector)
                    .unwrap()[0]
                    .id,
                new.memory_id
            );
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn old_cursor_survives_migration_and_recovers_after_twenty_failures() {
        let path = std::env::temp_dir().join(format!("amem-quality-{}.db", Ulid::new()));
        let source = "agent/sessions/run.jsonl";
        {
            let legacy = Connection::open(&path).unwrap();
            legacy.execute_batch(include_str!("schema.sql")).unwrap();
            legacy
                .execute(
                    "INSERT INTO ingest_cursors(source_path,adapter_name,byte_offset,updated_at)
                 VALUES (?1,'codex',100,0)",
                    [source],
                )
                .unwrap();
        }
        let failures = ParseActivity {
            invalid: 10,
            leading_failures: 10,
            trailing_failures: 10,
            longest_failure_run: 10,
            ..Default::default()
        };
        {
            let store = SqliteStore::open(&path).unwrap();
            assert_eq!(store.get_cursor(source).unwrap(), 100);
            assert!(store
                .update_cursor(
                    crate::storage::sqlite::CursorUpdate {
                        source_path: source,
                        adapter_name: "codex",
                        session_id: None,
                        previous_offset: 100,
                        byte_offset: 200,
                        reset: false
                    },
                    &failures
                )
                .unwrap()
                .is_none());
        }
        {
            let store = SqliteStore::open(&path).unwrap();
            let (drift, active) = store
                .update_cursor(
                    crate::storage::sqlite::CursorUpdate {
                        source_path: source,
                        adapter_name: "codex",
                        session_id: None,
                        previous_offset: 200,
                        byte_offset: 300,
                        reset: false,
                    },
                    &failures,
                )
                .unwrap()
                .unwrap();
            assert!(active);
            assert_eq!(drift.parse_err_count, 20);
            assert_eq!(drift.source, "run.jsonl");
            assert_eq!(store.health_stats().unwrap().collector_drifts.len(), 1);
            let recovery = ParseActivity {
                valid: 1,
                ..Default::default()
            };
            let (recovered, active) = store
                .update_cursor(
                    crate::storage::sqlite::CursorUpdate {
                        source_path: source,
                        adapter_name: "codex",
                        session_id: None,
                        previous_offset: 300,
                        byte_offset: 420,
                        reset: false,
                    },
                    &recovery,
                )
                .unwrap()
                .unwrap();
            assert!(!active);
            assert_eq!(
                (recovered.parse_ok_count, recovered.parse_err_count),
                (1, 20)
            );
            assert!(store.health_stats().unwrap().collector_drifts.is_empty());
        }
        std::fs::remove_file(path).unwrap();
    }
}
