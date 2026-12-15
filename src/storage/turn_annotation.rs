use super::{MemoryInput, SqliteStore};
use crate::config::{now_ts, sha256_hex, workspace_hash};
use crate::engine::compressor::{
    build_compact_code, extract_fallback_keywords, format_compact_line,
};
use anyhow::Result;
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use ulid::Ulid;

pub(crate) const TURN_ANNOTATION_PREFIX: &str = "amem:turn-note:v1:";

#[derive(Deserialize, Serialize)]
pub(crate) struct TurnAnnotation {
    pub turn_index: usize,
    pub text: String,
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
}

impl TurnAnnotation {
    pub fn from_raw(raw: &str) -> Option<Self> {
        serde_json::from_str(raw.strip_prefix(TURN_ANNOTATION_PREFIX)?).ok()
    }
}

#[derive(Serialize)]
pub(crate) struct AnnotationReceipt {
    pub memory_id: String,
    pub scope: &'static str,
}

impl SqliteStore {
    pub(crate) fn save_turn_annotation(
        &self,
        session: &str,
        note: &TurnAnnotation,
        source_signature: &str,
    ) -> Result<Option<AnnotationReceipt>> {
        let mut conn = self.conn.lock().expect("sqlite lock poisoned");
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let owner = tx
            .query_row(
                "SELECT agent_product,workspace_path FROM sessions WHERE session_id=?1",
                [session],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((agent, workspace)) = owner else {
            return Ok(None);
        };
        let workspace = workspace
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty());
        let identity = workspace_hash(workspace);
        let scope = if identity.is_some() {
            "project"
        } else {
            "session"
        };
        let importance = 0.75;
        let code = build_compact_code(scope, "general", importance, "knowledge");
        let compact_text = note.text.replace(" | ", " ｜ ");
        let line = format_compact_line(&code, &compact_text, None, None, None);
        let raw_content = format!("{TURN_ANNOTATION_PREFIX}{}", serde_json::to_string(note)?);
        // Keep the old content identity when a pre-upgrade note is saved again.
        let legacy = TurnAnnotation {
            turn_index: note.turn_index,
            text: note.text.clone(),
            evidence: note.evidence.clone(),
            signature: None,
            role: None,
        };
        let identity_raw = format!(
            "{TURN_ANNOTATION_PREFIX}{}",
            serde_json::to_string(&legacy)?
        );
        let signature = sha256_hex(&serde_json::to_string(&(
            session,
            source_signature,
            &identity_raw,
        ))?);
        let existing = tx.query_row(
            "SELECT id,status FROM memories WHERE content_sha256=?1 AND scope=?2 AND workspace_hash IS ?3",
            params![signature, scope, identity],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        ).optional()?;
        let now = now_ts();
        if let Some((memory_id, status)) = existing {
            if status == "archived" {
                tx.execute("UPDATE memories SET status='active', valid_from=?1, valid_to=NULL, updated_at=?1 WHERE id=?2",
                    params![now, memory_id])?;
                tx.execute(
                    "INSERT INTO memories_fts (target_type,target_id,compact_text)
                            VALUES ('memory',?1,?2)",
                    params![memory_id, line],
                )?;
            }
            tx.commit()?;
            return Ok(Some(AnnotationReceipt { memory_id, scope }));
        }
        let memory_id = Ulid::new().to_string();
        tx.execute(
            "INSERT INTO memories (id,compact_code,compact_line,raw_content,content_sha256,scope,
                workspace_hash,workspace_path,source_agent,source_session_id,ingest_mode,importance,
                last_accessed_at,created_at,updated_at,valid_from)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,'explicit',?11,?12,?12,?12,?12)",
            params![
                memory_id,
                code,
                line,
                raw_content,
                signature,
                scope,
                identity,
                workspace,
                agent,
                session,
                importance,
                now
            ],
        )?;
        let keywords = extract_fallback_keywords(&note.text, 5);
        Self::index_inserted_memory(
            &tx,
            &memory_id,
            &MemoryInput {
                compact_code: &code,
                compact_line: &line,
                raw_content: &raw_content,
                scope,
                workspace_path: workspace,
                source_agent: &agent,
                source_session_id: Some(session),
                ingest_mode: "explicit",
                importance,
                keywords: &keywords,
            },
            now,
        )?;
        tx.commit()?;
        Ok(Some(AnnotationReceipt { memory_id, scope }))
    }
}
