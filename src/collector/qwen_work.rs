use super::{has_column, visible_text, Session};
use crate::collector::adapters::{transcript_text, transcript_timestamp, TranscriptTurn};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

fn active(column: &'static str) -> String {
    format!("({column} IS NULL OR CAST({column} AS TEXT) IN ('', '0'))")
}

fn live_chats(db: &Connection) -> anyhow::Result<String> {
    let mut filters = Vec::new();
    if has_column(db, "chats", "deleted_at")? {
        filters.push(active("c.deleted_at"));
    }
    if has_column(db, "sub_chats", "deleted_at")? {
        filters.push(active("s.deleted_at"));
    }
    Ok(if filters.is_empty() {
        "1".into()
    } else {
        filters.join(" AND ")
    })
}

fn epoch(value: Option<String>) -> Option<i64> {
    let value = value?;
    if let Ok(epoch) = value.parse::<i64>() {
        return (epoch > 0).then_some(if epoch >= 100_000_000_000 {
            epoch / 1000
        } else {
            epoch
        });
    }
    chrono::DateTime::parse_from_rfc3339(&value)
        .ok()
        .map(|date| date.timestamp())
}

pub(super) fn sessions(db: &Connection) -> anyhow::Result<Vec<Session>> {
    let filter = live_chats(db)?;
    let workspace = if has_column(db, "projects", "path")? && has_column(db, "chats", "project_id")?
    {
        "COALESCE(NULLIF(c.worktree_path,''), (SELECT p.path FROM projects p WHERE p.id=c.project_id))"
    } else {
        "c.worktree_path"
    };
    let legacy = if has_column(db, "sub_chats", "messages")? {
        "COALESCE(s.messages,'')"
    } else {
        "''"
    };
    let revision = if has_column(db, "messages", "sequence")? {
        let last_changed = if has_column(db, "messages", "updated_at")? {
            "COALESCE(MAX(m.updated_at),'')"
        } else {
            "''"
        };
        format!("(SELECT printf('%d:%d:%d:%s', COUNT(*), COALESCE(MAX(m.sequence),0), COALESCE(SUM(LENGTH(m.parts)),0), {last_changed})
                  FROM messages m WHERE m.sub_chat_id=s.id AND m.role IN ('user','assistant'))")
    } else {
        "''".into()
    };
    let title = if has_column(db, "sub_chats", "name")? {
        "COALESCE(NULLIF(c.name,''),s.name)"
    } else {
        "c.name"
    };
    let sql = format!(
        "SELECT CAST(s.id AS TEXT), {workspace}, {title},
               CAST(c.created_at AS TEXT), CAST(COALESCE(s.updated_at,c.updated_at) AS TEXT),
               {revision}, {legacy}, CAST(c.updated_at AS TEXT)
        FROM sub_chats s JOIN chats c ON c.id=s.chat_id WHERE {filter}"
    );
    let mut stmt = db.prepare(&sql)?;
    let records = stmt.query_map([], |row| {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let workspace: Option<String> = row.get(1)?;
        let title: Option<String> = row.get(2)?;
        let created = epoch(row.get(3)?);
        let updated: Option<String> = row.get(4)?;
        let latest = epoch(updated.clone()).or(created);
        let mut hash = DefaultHasher::new();
        for key in [&workspace, &title, &updated] {
            key.hash(&mut hash);
        }
        row.get::<_, String>(5)?.hash(&mut hash);
        row.get::<_, String>(6)?.hash(&mut hash);
        row.get::<_, Option<String>>(7)?.hash(&mut hash);
        Ok(Session {
            id: row.get(0)?,
            workspace,
            title,
            times: latest.map(|last| (created.unwrap_or(last), last)),
            revision: format!("qwen-work-v1:{}", hash.finish()),
        })
    })?;
    Ok(records.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn add(
    turns: &mut Vec<TranscriptTurn>,
    role: &str,
    parts: &Value,
    fallback: Option<&str>,
    timestamp: Option<i64>,
) {
    if !matches!(role, "user" | "assistant") {
        return;
    }
    let typed = parts.as_array().map(|parts| {
        parts
            .iter()
            .filter_map(|part| {
                if matches!(
                    part["type"].as_str(),
                    Some("text" | "input_text" | "output_text")
                ) {
                    part["text"].as_str()
                } else {
                    None
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    let text = typed
        .as_deref()
        .and_then(transcript_text)
        .or_else(|| visible_text(parts))
        .or_else(|| {
            // A searchable-text projection is documented for user prompts.
            if role == "user" {
                fallback.and_then(transcript_text)
            } else {
                None
            }
        });
    if let Some(text) = text {
        turns.push(TranscriptTurn {
            turn_index: turns.len() + 1,
            role: role.into(),
            text,
            timestamp,
        });
    }
}

pub(super) fn turns(db: &Connection, id: &str) -> anyhow::Result<Vec<TranscriptTurn>> {
    let filter = live_chats(db)?;
    let legacy = if has_column(db, "sub_chats", "messages")? {
        "s.messages"
    } else {
        "NULL"
    };
    let legacy = db.query_row(
        &format!("SELECT {legacy} FROM sub_chats s JOIN chats c ON c.id=s.chat_id WHERE {filter} AND s.id=?1"),
        [id], |row| row.get::<_, Option<String>>(0),
    ).optional()?;
    let Some(legacy) = legacy else {
        return Ok(Vec::new());
    };
    let mut turns = Vec::new();
    if has_column(db, "messages", "sequence")? {
        let fallback = if has_column(db, "messages", "searchable_text")? {
            "searchable_text"
        } else {
            "NULL"
        };
        let timestamp = if has_column(db, "messages", "created_at")? {
            "CAST(created_at AS TEXT)"
        } else {
            "NULL"
        };
        let mut stmt = db.prepare(&format!(
            "SELECT role,parts,{fallback},{timestamp}
            FROM messages WHERE sub_chat_id=?1 AND role IN ('user','assistant') ORDER BY sequence"
        ))?;
        let mut rows = stmt.query([id])?;
        let mut has_rows = false;
        while let Some(row) = rows.next()? {
            has_rows = true;
            let role: String = row.get(0)?;
            let parts: Option<String> = row.get(1)?;
            let fallback: Option<String> = row.get(2)?;
            let parts = parts
                .and_then(|json| serde_json::from_str::<Value>(&json).ok())
                .unwrap_or_default();
            add(
                &mut turns,
                &role,
                &parts,
                fallback.as_deref(),
                epoch(row.get(3)?),
            );
        }
        if has_rows {
            return Ok(turns);
        }
    }
    if let Some(records) = legacy.and_then(|json| serde_json::from_str::<Vec<Value>>(&json).ok()) {
        for record in records {
            if let Some(role) = record["role"].as_str() {
                let parts = record.get("parts").unwrap_or(&record["content"]);
                add(&mut turns, role, parts, None, transcript_timestamp(&record));
            }
        }
    }
    Ok(turns)
}
