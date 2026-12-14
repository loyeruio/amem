use super::{excerpt, fetch, json, memory_hash, Connection, Result, Value};
use crate::config::now_ts;
use rusqlite::OptionalExtension;
use std::collections::HashSet;

pub(crate) fn incoming_conflict(db: &Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM memory_replacements
        WHERE new_memory_id=?1 AND relation='conflict')",
        [id],
        |r| r.get(0),
    )?)
}

// Keep both endpoints under the same visibility check as memory_evidence.
// Never follow a project pointer into a private session or remote history.
pub(crate) fn project_record(db: &Connection, roots: &[String], id: &str) -> Result<Option<Value>> {
    let Some(row) = fetch(db, id)?.filter(|r| {
        r.scope == "project"
            && r.hash
                .as_ref()
                .is_some_and(|h| !r.remote && roots.contains(h))
    }) else {
        return Ok(None);
    };
    let mut item = row.summary(now_ts());
    let relation: Option<String> = db
        .query_row(
            "SELECT relation FROM memory_replacements
        WHERE old_memory_id=?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    if relation.as_deref() == Some("conflict") || incoming_conflict(db, id)? {
        item["state"] = json!("conflict");
    } else if relation.is_some() {
        item["state"] = json!("superseded");
    }
    let text = row
        .note
        .as_ref()
        .map_or(row.line.as_str(), |n| n.text.as_str());
    item["text"] = json!(excerpt(crate::quality::omit_context(text), 320));
    item["revision"] = json!(memory_hash(
        &row.line,
        row.note.as_ref().map(|n| n.text.as_str())
    ));
    item["origin"] = json!(if row.extracted || row.mode == "passive" {
        "inference"
    } else if row.note.is_some() {
        "annotation"
    } else {
        "recorded"
    });
    Ok(Some(item))
}

pub(crate) fn project_changes(
    db: &Connection,
    roots: &[String],
    targets: &[String],
) -> Result<(Vec<Value>, bool)> {
    // Include changes to visible notes even if there are many newer unrelated changes.
    // A small recent tail also finds pairs where neither endpoint remains active.
    let mut latest = db.prepare_cached(
        "SELECT old_memory_id FROM memory_replacements ORDER BY rowid DESC LIMIT 65",
    )?;
    let mut ids = latest
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<HashSet<_>>>()?;
    let mut partial = ids.len() > 64 || targets.len() > 96;
    let mut reverse = db.prepare_cached(
        "SELECT old_memory_id FROM memory_replacements
        WHERE new_memory_id=?1 ORDER BY created_at DESC LIMIT 5",
    )?;
    for target in targets.iter().take(96) {
        ids.insert(target.clone());
        let mut rows = reverse.query([target])?;
        let mut count = 0;
        while let Some(r) = rows.next()? {
            count += 1;
            if count > 4 {
                partial = true;
                break;
            }
            ids.insert(r.get(0)?);
        }
    }
    let mut rows = db.prepare_cached(
        "SELECT r.old_memory_id,r.new_memory_id,r.relation,substr(r.evidence,1,400),r.created_at
        FROM json_each(?1) ids CROSS JOIN memory_replacements r ON r.old_memory_id=ids.value
        CROSS JOIN memories a ON a.id=r.old_memory_id CROSS JOIN memories b ON b.id=r.new_memory_id
        WHERE a.scope='project' AND b.scope='project'
        AND a.workspace_hash IN (SELECT value FROM json_each(?2))
        AND b.workspace_hash IN (SELECT value FROM json_each(?2))
        ORDER BY r.created_at DESC,r.old_memory_id LIMIT 33",
    )?;
    let mut cursor = rows.query([serde_json::to_string(&ids)?, serde_json::to_string(roots)?])?;
    let mut changes = Vec::new();
    while let Some(r) = cursor.next()? {
        if changes.len() == 24 {
            partial = true;
            break;
        }
        let Some(from) = project_record(db, roots, &r.get::<_, String>(0)?)? else {
            continue;
        };
        let Some(to) = project_record(db, roots, &r.get::<_, String>(1)?)? else {
            continue;
        };
        changes.push(json!({"from":from,"to":to,"relation":r.get::<_,String>(2)?,
            "reason":excerpt(crate::quality::omit_context(&r.get::<_,String>(3)?),400),"at":r.get::<_,i64>(4)?}));
    }
    Ok((changes, partial))
}
