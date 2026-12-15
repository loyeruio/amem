use super::{SqliteStore, TurnAnnotation, TURN_ANNOTATION_PREFIX};
use crate::config::now_ts;
use crate::quality::redact;
use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};

// The transcript remains immutable. An explicit session-level conclusion is
// only a lead. A turn note additionally has to match the actual source text.
impl SqliteStore {
    pub(crate) fn page_notes(
        &self,
        id: &str,
        turns: &[(usize, &str, Option<&str>)],
    ) -> Result<Vec<Value>> {
        if turns.is_empty() {
            return Ok(vec![]);
        }
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let indices = serde_json::to_string(&turns.iter().map(|t| t.0).collect::<Vec<_>>())?;
        let mut stmt=db.prepare(
            "SELECT m.id,m.scope,m.compact_line,coalesce(m.valid_from,m.created_at),
              CASE WHEN instr(m.raw_content,?3)=1 THEN substr(m.raw_content,1,32768) END AS annotation
             FROM memories m JOIN sessions s ON m.source_session_id=s.session_id
             WHERE s.session_id=?1 AND m.ingest_mode='explicit' AND m.status='active'
               AND m.id NOT GLOB 'history-*'
               AND (m.workspace_hash=s.workspace_hash OR (m.workspace_hash IS NULL AND m.scope IN ('session','global')))
               AND coalesce(m.valid_from,m.created_at)<=?2 AND (m.valid_to IS NULL OR m.valid_to>?2)
               AND NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=m.id)
               AND NOT EXISTS (SELECT 1 FROM memory_replacements r WHERE r.new_memory_id=m.id AND r.relation='conflict')
               AND CASE WHEN instr(m.raw_content,?3)=1 THEN
                   CASE WHEN json_valid(substr(m.raw_content,length(?3)+1)) THEN
                     json_extract(substr(m.raw_content,length(?3)+1),'$.turn_index') IN (SELECT value FROM json_each(?4))
                   ELSE 0 END
                   ELSE 1 END
             ORDER BY annotation IS NOT NULL DESC, m.updated_at DESC,m.id DESC LIMIT 8"
        )?;
        let mut rows = stmt.query(params![id, now_ts(), TURN_ANNOTATION_PREFIX, indices])?;
        let mut result = vec![];
        while let Some(row) = rows.next()? {
            let mut entry = json!({
                "memory_id":row.get::<_,String>(0)?,
                "scope":row.get::<_,String>(1)?,
                "preview":redact(&row.get::<_,String>(2)?).chars().take(440).collect::<String>(),
                "valid_from":row.get::<_,i64>(3)?,
                "binding":"session",
            });
            if let Some(raw) = row.get::<_, Option<String>>(4)? {
                let Some(note) = TurnAnnotation::from_raw(&raw) else {
                    continue;
                };
                let Some((_, role, signature)) = turns.iter().find(|t| t.0 == note.turn_index)
                else {
                    continue;
                };
                if signature.is_none()
                    || note.signature.as_deref() != *signature
                    || note.role.as_deref().is_some_and(|r| r != *role)
                {
                    continue;
                }
                entry["binding"] = json!("matched_turn");
                entry["turn_index"] = json!(note.turn_index);
            }
            result.push(entry);
        }
        Ok(result)
    }
}
