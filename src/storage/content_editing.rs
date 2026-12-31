use super::memory_body::MemoryBody;
use super::{SqliteStore, TurnAnnotation, TURN_ANNOTATION_PREFIX};
use crate::config::now_ts;
use crate::engine::compressor::{extract_fallback_keywords, format_compact_line};
use crate::protocol::types::{MemoryDeletion, MemoryEdit};
use crate::quality::redact;
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

#[derive(Serialize)]
pub(crate) struct EditableMemory {
    pub(crate) line: String,
    pub(crate) note_text: Option<String>,
    pub(crate) revision: String,
    #[serde(flatten)]
    body: Option<MemoryBody>,
}

impl SqliteStore {
    pub(crate) fn editable_memory(&self, id: &str) -> Result<Option<EditableMemory>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        Ok(conn.query_row(
            "SELECT compact_line,raw_content,ingest_mode FROM memories WHERE id=?1 AND status!='archived'", [id], |row| {
                let line: String = row.get(0)?;
                let raw: Option<String> = row.get(1)?;
                let note_text = raw.as_deref().and_then(TurnAnnotation::from_raw).map(|note| note.text);
                let revision = memory_revision(&line, note_text.as_deref().or(MemoryBody::encoded(raw.as_deref())));
                let body = if note_text.is_none() && row.get::<_,String>(2)?=="explicit" {
                    MemoryBody::read(&line,raw.as_deref())
                } else { None };
                Ok(EditableMemory { line: redact(&line).into_owned(), note_text:note_text.map(|s|redact(&s).into_owned()), revision, body })
            },
        ).optional()?)
    }

    pub(crate) fn edit_memory_content(&self, id: &str, edit: MemoryEdit) -> Result<bool> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        let current = tx.query_row(
            "SELECT compact_code,compact_line,raw_content,scope,workspace_hash,ingest_mode FROM memories WHERE id=?1 AND status!='archived'", [id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, Option<String>>(2)?,
                row.get::<_,String>(3)?, row.get::<_,Option<String>>(4)?,row.get::<_,String>(5)?)),
        ).optional()?;
        let Some((code, old_line, raw, scope, workspace, mode)) = current else {
            return Ok(false);
        };
        let mut note = raw.as_deref().and_then(TurnAnnotation::from_raw);
        if memory_revision(
            &old_line,
            note.as_ref()
                .map(|note| note.text.as_str())
                .or(MemoryBody::encoded(raw.as_deref())),
        ) != edit.expected_revision
        {
            return Ok(false);
        }
        let old_text = note.as_ref().map(|n| n.text.clone());
        let text = redact(edit.text.trim()).into_owned();
        let clean = |text: &str| redact(text).replace(" | ", " ｜ ");
        let field = |prefix| {
            old_line
                .split(" | ")
                .skip(1)
                .find_map(|part| part.strip_prefix(prefix))
        };
        let body = MemoryBody::read(&old_line, raw.as_deref())
            .filter(|_| mode == "explicit" && note.is_none());
        let context = edit
            .context
            .as_deref()
            .or_else(|| body.as_ref()?.context.as_deref())
            .or_else(|| field("C:"))
            .map(clean);
        let gotcha = edit
            .gotcha
            .as_deref()
            .or_else(|| body.as_ref()?.gotcha.as_deref())
            .or_else(|| field("G:"))
            .map(clean);
        let wiki = field("W:");
        let line = format_compact_line(
            &code,
            &clean(&text),
            context.as_deref(),
            gotcha.as_deref(),
            wiki,
        );
        let new_raw = if let Some(note) = note.as_mut() {
            note.text.clone_from(&text);
            Some(format!(
                "{TURN_ANNOTATION_PREFIX}{}",
                serde_json::to_string(note)?
            ))
        } else if mode == "explicit" {
            let mut incomplete_fields = body.map(|b| b.incomplete_fields).unwrap_or_default();
            incomplete_fields.retain(|key| match key.as_str() {
                "context" => context.as_ref().is_some_and(|v| v.ends_with('…')),
                "gotcha" => gotcha.as_ref().is_some_and(|v| v.ends_with('…')),
                _ => text.ends_with('…'),
            });
            Some(
                MemoryBody {
                    full_content: text.clone(),
                    context,
                    gotcha,
                    incomplete_fields,
                }
                .encode()?,
            )
        } else {
            raw
        };
        let now = now_ts();
        tx.execute("UPDATE memories SET compact_line=?2,raw_content=?3,updated_at=?4,content_sha256=?5 WHERE id=?1",
            params![id, line, new_raw, now,crate::config::sha256_hex(&format!("{id}:{line}"))])?;
        tx.execute(
            "DELETE FROM memories_fts WHERE target_type='memory' AND target_id=?1",
            [id],
        )?;
        tx.execute(
            "INSERT INTO memories_fts VALUES ('memory',?1,?2)",
            params![
                id,
                crate::engine::lexical::index_body(&line, workspace.as_deref())
            ],
        )?;
        if line != old_line {
            crate::storage::replication::enqueue_edited_memory(&tx, id, &line)?;
            tx.execute("DELETE FROM memory_embeddings WHERE memory_id=?1", [id])?;
            tx.execute(
                "UPDATE cues SET degree=MAX(0,degree-1) WHERE id IN (SELECT src_id FROM synapses
                WHERE src_type='cue' AND dst_type='memory' AND dst_id=?1 AND edge_type='contains')",
                [id],
            )?;
            tx.execute("DELETE FROM synapses WHERE edge_type='contains' AND ((src_type='cue' AND dst_type='memory' AND dst_id=?1)
                OR (dst_type='cue' AND src_type='memory' AND src_id=?1))", [id])?;
            Self::index_memory_cues(&tx, id, &extract_fallback_keywords(&text, 5), now)?;
        }
        let revision = memory_revision(
            &line,
            note.as_ref()
                .map(|n| n.text.as_str())
                .or(MemoryBody::encoded(new_raw.as_deref())),
        );
        self.record_change(
            "memory",
            id,
            Some((&scope, workspace.as_deref())),
            (
                &edit.expected_revision,
                old_text.as_deref().unwrap_or(&old_line),
            ),
            (&revision, if note.is_some() { &text } else { &line }),
            crate::storage::sqlite::evidence::ChangeNotes {
                reason: edit.reason.as_deref(),
                verification: edit.verification.as_deref(),
            },
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub(crate) fn archive_memory(&self, id: &str) -> Result<Option<MemoryDeletion>> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        let previous = tx
            .query_row(
                "SELECT status,valid_to FROM memories WHERE id=?1 AND status!='archived'",
                [id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<i64>>(1)?)),
            )
            .optional()?;
        let Some((previous_status, previous_valid_to)) = previous else {
            return Ok(None);
        };
        let archived_at = now_ts();
        tx.execute("UPDATE memories SET status='archived',valid_to=COALESCE(valid_to,?2),updated_at=?2 WHERE id=?1", params![id, archived_at])?;
        tx.execute(
            "DELETE FROM memories_fts WHERE target_type='memory' AND target_id=?1",
            [id],
        )?;
        tx.commit()?;
        Ok(Some(MemoryDeletion {
            previous_status,
            previous_valid_to,
            archived_at,
        }))
    }

    pub(crate) fn undo_memory_delete(&self, id: &str, undo: MemoryDeletion) -> Result<bool> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        let changed = tx.execute(
            "UPDATE memories SET status=?2,valid_to=?3,updated_at=?4
            WHERE id=?1 AND status='archived' AND updated_at=?5",
            params![
                id,
                undo.previous_status,
                undo.previous_valid_to,
                now_ts(),
                undo.archived_at
            ],
        )?;
        if changed > 0 {
            let (line, workspace): (String, Option<String>) = tx.query_row(
                "SELECT compact_line,workspace_hash FROM memories WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            tx.execute(
                "INSERT INTO memories_fts VALUES ('memory',?1,?2)",
                params![
                    id,
                    crate::engine::lexical::index_body(&line, workspace.as_deref())
                ],
            )?;
        }
        tx.commit()?;
        Ok(changed > 0)
    }

    pub(crate) fn move_wiki_index(&self, id: &str, path: &str, restore: bool) -> Result<()> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE wiki_pages SET rel_path=?2,updated_at=?3 WHERE id=?1",
            params![id, path, now_ts()],
        )?;
        tx.execute(
            "DELETE FROM memories_fts WHERE target_type='wiki' AND target_id=?1",
            [id],
        )?;
        if restore {
            let (text, owner): (String, Option<String>) = tx.query_row(
                "SELECT title || ' ' || compact_summary,workspace_hash FROM wiki_pages WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            tx.execute(
                "INSERT INTO memories_fts (target_type,target_id,compact_text) VALUES ('wiki',?1,?2)",
                params![id, crate::engine::lexical::index_body(&text, owner.as_deref())],
            )?;
        } else {
            tx.execute("UPDATE memories SET status='active',valid_to=NULL,updated_at=?2
                WHERE consolidated_wiki_id=?1 AND scope='global' AND status='consolidated' AND NOT EXISTS
                    (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=memories.id)", params![id, now_ts()])?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn memory_revision(line: &str, note: Option<&str>) -> String {
    super::evidence::memory_hash(line, note)
}
