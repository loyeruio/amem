use super::{SqliteStore, TurnAnnotation};
use anyhow::Result;
use rusqlite::OptionalExtension;
use std::collections::{HashMap, HashSet};

pub(crate) struct WikiListing {
    pub slug: String,
    pub title: String,
    pub rel_path: String,
    pub workspace_hash: Option<String>,
}

pub(crate) struct WikiConversation {
    pub session_id: String,
    pub workspace_path: Option<String>,
    pub workspace_hash: Option<String>,
    pub agent: String,
    pub title: String,
}

impl SqliteStore {
    pub(crate) fn wiki_listings(&self) -> Result<Vec<WikiListing>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(
            "SELECT slug,title,rel_path,workspace_hash FROM wiki_pages
             WHERE rel_path NOT GLOB '.amem-trash/*' ORDER BY slug",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(WikiListing {
                slug: row.get(0)?,
                title: row.get(1)?,
                rel_path: row.get(2)?,
                workspace_hash: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn wiki_conversations(&self) -> Result<Vec<WikiConversation>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(
            "SELECT session_id,workspace_path,workspace_hash,agent_product,substr(mission,1,120)
             FROM sessions ORDER BY last_active_at DESC,session_id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(WikiConversation {
                session_id: row.get(0)?,
                workspace_path: row.get(1)?,
                workspace_hash: row.get(2)?,
                agent: row.get(3)?,
                title: row.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn wiki_links_from_session(&self, session_id: &str) -> Result<HashSet<String>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(
            "SELECT w.slug FROM memories m JOIN wiki_pages w ON w.id=m.consolidated_wiki_id
             WHERE m.source_session_id=?1 AND m.status!='archived'
             UNION
             SELECT w.slug FROM memories m
             JOIN synapses s ON s.src_id=m.id AND s.src_type='memory' AND s.dst_type='wiki' AND s.edge_type='distilled_to'
             JOIN wiki_pages w ON w.id=s.dst_id
             WHERE m.source_session_id=?1 AND m.status!='archived'",
        )?;
        let rows = statement.query_map([session_id], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn wiki_memory_sources<'a>(
        &self,
        ids: impl Iterator<Item = &'a str>,
    ) -> Result<HashMap<String, (String, Option<usize>)>> {
        let conn = self.conn.lock().expect("sqlite lock poisoned");
        let mut statement = conn.prepare(
            "SELECT s.session_id,m.raw_content FROM memories m
             JOIN sessions s ON s.session_id=m.source_session_id
             WHERE m.id=?1 AND m.status!='archived'",
        )?;
        let mut sources = HashMap::new();
        for id in ids {
            if let Some(source) = statement
                .query_row([id], |row| {
                    let raw: Option<String> = row.get(1)?;
                    let turn = raw
                        .as_deref()
                        .and_then(TurnAnnotation::from_raw)
                        .map(|note| note.turn_index);
                    Ok((row.get(0)?, turn))
                })
                .optional()?
            {
                sources.insert(id.to_owned(), source);
            }
        }
        Ok(sources)
    }
}
