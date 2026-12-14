use super::super::{evidence::project_record, SqliteStore, StoredWikiRow};
use crate::config::{now_ts, sha256_hex};
use crate::wiki::{
    parser::{project_wiki_workspace, ParsedWikiPage},
    topic_citations,
};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_SOURCES: usize = 48;
const MAX_LOCATIONS: usize = 96;

pub(crate) fn owner(row: &StoredWikiRow) -> Option<String> {
    let key = project_wiki_workspace(&row.slug)?;
    (row.scope == "project"
        && !key.contains(':')
        && row.workspace_hash.as_ref() == Some(&key)
        && row.rel_path == format!("{}.md", row.slug))
    .then_some(key)
}

// Citations in examples are not facts. Count lines in the original Markdown
// (including front matter) so that a repeated heading is unambiguous.
fn anchors(raw: &str) -> (Vec<(String, String, usize)>, bool) {
    let mut items = Vec::new();
    let mut title = String::new();
    let mut fence: Option<(char, usize)> = None;
    for (i, line) in raw.lines().enumerate() {
        let text = line.trim_start();
        let tick = if text.starts_with("~~~") { '~' } else { '`' };
        let width = text.chars().take_while(|c| *c == tick).count();
        if let Some((mark, n)) = fence {
            if tick == mark && width >= n && text[width..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if width >= 3 {
            fence = Some((tick, width));
            continue;
        }
        let hashes = text.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) && text[hashes..].starts_with(' ') {
            title = text[hashes..].trim().chars().take(100).collect();
        }
        for id in topic_citations(text) {
            if items.len() >= MAX_LOCATIONS || id.len() > 128 {
                return (items, true);
            }
            items.push((id.into(), title.clone(), i + 1));
        }
    }
    (items, false)
}

struct Scan {
    items: Vec<Value>,
    partial: bool,
    fingerprint: String,
}

// Every lookup is a point query against an actual citation. Edges without an
// anchor remain available in the topic view but cannot locate a paragraph.
fn scan(db: &Connection, owner: &str, row: &StoredWikiRow, raw: &str) -> Result<Scan> {
    let roots = [owner.to_owned()];
    let (anchors, mut partial) = anchors(raw);
    let mut looked_up = HashMap::<String, Option<Value>>::new();
    let mut items = vec![];
    for (id, title, line) in anchors {
        if !looked_up.contains_key(&id) {
            if looked_up.len() >= MAX_SOURCES {
                partial = true;
                break;
            }
            let mut value = project_record(db, &roots, &id)?;
            if let Some(v) = value.as_mut() {
                let (updated, included): (i64, Option<i64>) = db.query_row(
                    "SELECT m.updated_at,
                    (SELECT updated_at FROM synapses WHERE src_type='memory' AND src_id=m.id
                    AND dst_type='wiki' AND dst_id=?2 AND edge_type='distilled_to')
                    FROM memories m WHERE m.id=?1",
                    params![id, row.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                v["changed"] = json!(included.is_none_or(|at| updated > at));
                v["updated_at"] = json!(updated);
                let link: Option<(String, String, String)> = db
                    .query_row(
                        "SELECT new_memory_id,relation,substr(evidence,1,400)
                    FROM memory_replacements WHERE old_memory_id=?1",
                        [&id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                if let Some((next, rel, reason)) = link {
                    if let Some(to) = project_record(db, &roots, &next)? {
                        v["next"] = to;
                        v["relation"] = json!(rel);
                        v["reason"] = json!(super::excerpt(&reason, 400));
                    }
                }
            }
            looked_up.insert(id.clone(), value);
        }
        items.push(json!({"heading":title,"line":line,"source":looked_up[&id]}));
    }
    let fingerprint = sha256_hex(&serde_json::to_string(&(
        &row.id,
        owner,
        sha256_hex(raw),
        &items,
        partial,
    ))?);
    Ok(Scan {
        items,
        partial,
        fingerprint,
    })
}

impl SqliteStore {
    pub(crate) fn topic_review(
        &self,
        row: &StoredWikiRow,
        raw: &str,
        version: Option<i64>,
    ) -> Result<Option<Value>> {
        let Some(key) = owner(row).filter(|_| self.evidence_dir.is_some()) else {
            return Ok(None);
        };
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut query=db.prepare_cached("SELECT edit_id,created_at,after_revision,review_hash
             FROM local_wiki_edits WHERE wiki_id=?1 AND workspace_hash=?2 ORDER BY edit_id DESC LIMIT 8")?;
        let revisions = query
            .query_map(params![row.id, key], |r| {
                Ok(json!({"id":r.get::<_,i64>(0)?,"at":r.get::<_,i64>(1)?,
            "revision":r.get::<_,String>(2)?,"review":r.get::<_,Option<String>>(3)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let prior = if let Some(v) = version.filter(|v| revisions.iter().any(|r| r["id"] == *v)) {
            Some(db.query_row("SELECT before_markdown FROM local_wiki_edits WHERE edit_id=?1 AND workspace_hash=?2 AND wiki_id=?3",
              params![v,key,row.id],|r|r.get::<_,String>(0))?)
        } else {
            None
        };
        if raw.len() > 512 * 1024 {
            return Ok(Some(
                json!({"partial":true,"issues":[],"versions":revisions,"prior":prior}),
            ));
        }
        let scan = scan(&db, &key, row, raw)?;
        let confirmed = revisions
            .first()
            .is_some_and(|v| v["review"] == scan.fingerprint);
        let visible: HashSet<_> = scan
            .items
            .iter()
            .filter_map(|i| i["source"]["memory_id"].as_str())
            .collect();
        let issues: Vec<_> = scan
            .items
            .iter()
            .filter(|i| i["source"]["state"] != "current" || i["source"]["changed"] == true)
            .collect();
        Ok(Some(
            json!({"fingerprint":scan.fingerprint,"confirmed":confirmed,"partial":scan.partial,
            "issues":issues,"visible_ids":visible,"versions":revisions,"prior":prior,"revision":sha256_hex(raw)}),
        ))
    }

    // Called under the Wiki write lock. The editor puts the old file back if
    // the source check or index commit fails.
    pub(crate) fn commit_topic_edit(
        &self,
        row: &StoredWikiRow,
        previous: &str,
        markdown: &str,
        page: &ParsedWikiPage,
        review: Option<&str>,
    ) -> Result<bool> {
        let Some(key) = owner(row) else {
            return Ok(false);
        };
        let mut db = self.conn.lock().expect("sqlite lock poisoned");
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let old = sha256_hex(previous);
        if !tx.query_row("SELECT EXISTS(SELECT 1 FROM wiki_pages WHERE id=?1 AND workspace_hash=?2 AND content_sha256=?3 AND rel_path=?4)",
            params![row.id,key,old,row.rel_path],|r|r.get::<_,bool>(0))? {return Ok(false)}
        let mut confirmed = None;
        if let Some(expected) = review {
            let before = scan(&tx, &key, row, previous)?;
            if before.partial || expected != before.fingerprint || old == page.content_sha256 {
                return Ok(false);
            }
            // A review may retain historical evidence. Any new citation must be visible.
            let old_ids: HashSet<_> = anchors(previous).0.into_iter().map(|t| t.0).collect();
            let after = scan(&tx, &key, row, markdown)?;
            let (positions, limited) = anchors(markdown);
            let new_ids: HashSet<_> = positions.iter().map(|t| t.0.clone()).collect();
            if limited || after.partial || positions.is_empty() || !old_ids.is_subset(&new_ids) {
                return Ok(false);
            }
            for ((id, _, _), item) in positions.iter().zip(&after.items) {
                if old_ids.contains(id) {
                    continue;
                }
                if item["source"]["state"] != "current" {
                    return Ok(false);
                }
                tx.execute("INSERT OR IGNORE INTO synapses(src_type,src_id,dst_type,dst_id,edge_type,weight,co_activation_cnt,updated_at)
                    VALUES('memory',?1,'wiki',?2,'distilled_to',0.85,1,?3)",params![id,row.id,now_ts()])?;
            }
            let final_scan = scan(&tx, &key, row, markdown)?;
            if final_scan.items.iter().all(|i| !i["source"].is_null()) {
                confirmed = Some(final_scan.fingerprint);
            }
        }
        let (_, changed, _) = Self::upsert_wiki_index(
            &tx,
            &page.slug,
            &page.rel_path,
            &page.title,
            &page.compact_summary,
            &page.scope,
            Some(&key),
            &page.headings,
            &page.content_sha256,
            &page.tags,
            &page.wikilinks,
        )?;
        if changed {
            tx.execute("INSERT INTO local_wiki_edits(wiki_id,workspace_hash,before_markdown,after_revision,review_hash,created_at)
            VALUES(?1,?2,?3,?4,?5,?6)",params![row.id,key,previous,page.content_sha256,confirmed,now_ts()])?;
            tx.execute("DELETE FROM local_wiki_edits WHERE wiki_id=?1 AND workspace_hash=?2 AND edit_id <
                (SELECT edit_id FROM local_wiki_edits WHERE wiki_id=?1 AND workspace_hash=?2 ORDER BY edit_id DESC LIMIT 1 OFFSET 7)",params![row.id,key])?;
            self.record_change(
                "wiki",
                &row.id,
                None,
                (&old, &row.compact_summary),
                (&page.content_sha256, &page.compact_summary),
                None,
                None,
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}
