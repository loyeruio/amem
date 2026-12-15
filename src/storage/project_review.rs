#[path = "project_wiki_review.rs"]
pub(crate) mod wiki_review;
use super::{SqliteStore, TurnAnnotation, TURN_ANNOTATION_PREFIX};
use crate::config::{now_ts, workspace_hash};
use crate::engine::memory_scope::{older_note_is_session_local, EXTRACTED_EVIDENCE_MARKER};
use crate::quality::{omit_context, redact};
use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

const PAGE: usize = 24;
const PER_SESSION: usize = 16;
const RECENT_PER_ROOT: usize = 64;

#[derive(Serialize)]
pub(crate) struct Project {
    pub id: String,
    pub name: String,
    #[serde(serialize_with = "crate::protocol::types::display_roots")]
    paths: Vec<String>,
    pub count: i64,
    at: i64,
    #[serde(skip)]
    keys: Vec<String>,
}
#[derive(Serialize)]
pub(crate) struct Work {
    pub id: String,
    pub(crate) agent: String,
    pub(crate) title: String,
    background: bool,
    at: i64,
    pub progress: String,
}
#[derive(Serialize)]
pub(crate) struct Note {
    pub id: String,
    pub session_id: Option<String>,
    pub kind: String,
    pub origin: String,
    pub wiki_slug: Option<String>,
    pub text: String,
    pub at: i64,
}
#[derive(Serialize)]
pub(crate) struct Overview {
    pub sessions: Vec<Work>,
    pub notes: Vec<Note>,
    pub wikis: Vec<ProjectWiki>,
    pub wikis_partial: bool,
    pub changes: Vec<serde_json::Value>,
    pub changes_partial: bool,
    pub more: bool,
    pub partial: bool,
}

impl Project {
    pub(crate) fn owned_root(&self, path: &str) -> Option<String> {
        let key = workspace_hash(Some(path))?;
        (self.paths.iter().any(|p| p == path) && self.keys.contains(&key)).then_some(key)
    }
}

fn excerpt(text: &str, n: usize) -> String {
    redact(omit_context(text))
        .chars()
        .take(n)
        .collect::<String>()
}

fn review_title(db: &rusqlite::Connection, id: &str, mission: &str) -> rusqlite::Result<String> {
    if mission.starts_with("# Browser comments:")
        || mission.starts_with("# Files mentioned by the user:")
    {
        return Ok(String::new());
    }
    let answer = crate::quality::mission_text(mission);
    if !answer.is_empty() || !mission.starts_with("<send_user_message_question_reply>") {
        return Ok(excerpt(&answer, 130));
    }
    // Old missions were truncated before whitespace folding. Use only an
    // exact matching prefix from the same session, with indexed row lookups.
    let mut stmt = db.prepare_cached(
        "SELECT substr(body,1,131072) FROM session_turns_fts
         WHERE rowid IN (SELECT rowid FROM transcript_search_rows WHERE session_id=?1
                         ORDER BY turn_index DESC LIMIT 64)
         AND substr(body,1,34) = substr(?2,1,34)",
    )?;
    let mut recovered = None;
    for row in stmt.query_map(params![id, mission], |r| r.get::<_, String>(0))? {
        let body = row?;
        let prefix = body.chars().take(260).collect::<String>();
        if prefix.split_whitespace().eq(mission.split_whitespace()) {
            let title = excerpt(&crate::quality::answer_text(&body), 130);
            if recovered.as_ref().is_some_and(|old| old != &title) {
                return Ok(String::new());
            }
            recovered = Some(title);
        }
    }
    Ok(recovered.unwrap_or_default())
}

// Never group by text. The optional expanded catalog keeps each log addressable.
fn catalog_filter(background: bool) -> (&'static str, &'static str) {
    if background {
        ("s.session_id", "1")
    } else {
        ("CASE WHEN s.agent_product='codex' THEN 'thread:' || amem_thread(s.session_id) ELSE 'log:' || s.session_id END", crate::storage::chain::PRIMARY_SESSION)
    }
}

impl SqliteStore {
    fn project_label(&self, key: &str, path: &str) -> (String, String) {
        if let Some(group) = self.projects.group(key) {
            (format!("local:{}", group.id), group.name.clone())
        } else {
            let name = path
                .trim_end_matches(['\\', '/'])
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or_default();
            (
                format!("workspace:{key}"),
                if name.is_empty() {
                    path.into()
                } else {
                    name.into()
                },
            )
        }
    }

    // Catalog only. Never join every memory or parse a transcript on navigation.
    pub(crate) fn review_projects(&self) -> Result<Vec<Project>> {
        self.review_catalog(true)
    }

    pub(crate) fn review_catalog(&self, background: bool) -> Result<Vec<Project>> {
        let (identity, visible) = catalog_filter(background);
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut q = db.prepare(&format!(
            "SELECT workspace_hash,MAX(workspace_path),COUNT(DISTINCT {identity}),MAX(last_active_at)
            FROM sessions s WHERE workspace_hash IS NOT NULL AND workspace_path IS NOT NULL
            AND length(trim(workspace_path))>0 AND workspace_hash NOT LIKE 'repo:%'
            AND {visible} AND {native}
            GROUP BY workspace_hash ORDER BY MAX(last_active_at) DESC",
            native = crate::storage::chain::HAS_NATIVE_SESSION,
        ))?;
        let mut projects = BTreeMap::new();
        let mut rows = q.query([])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let path: String = row.get(1)?;
            let (id, name) = self.project_label(&key, &path);
            let group = projects.entry(id.clone()).or_insert_with(|| Project {
                id,
                name,
                paths: vec![],
                keys: vec![],
                count: 0,
                at: 0,
            });
            group.paths.push(path);
            group.keys.push(key);
            group.count += row.get::<_, i64>(2)?;
            group.at = group.at.max(row.get(3)?);
        }
        drop(rows);
        drop(q);
        drop(db);
        let mut all = projects.into_values().collect::<Vec<_>>();
        // Approved sibling roots can hold standalone project notes without
        // having an indexed session of their own. Recheck current membership.
        for item in &mut all {
            if let Some(group) = self.projects.group(&item.keys[0]) {
                for path in &group.paths {
                    if let Some(key) = workspace_hash(Some(path)) {
                        if !item.keys.contains(&key)
                            && self.projects.group(&key).is_some_and(|g| g.id == group.id)
                        {
                            item.paths.push(path.clone());
                            item.keys.push(key);
                        }
                    }
                }
            }
        }
        all.sort_by_key(|p| std::cmp::Reverse(p.at));
        Ok(all)
    }

    pub(crate) fn review_member(&self, project: &str, id: &str) -> Result<bool> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let row=db.query_row("SELECT workspace_hash,workspace_path FROM sessions
              WHERE session_id=?1 AND workspace_hash NOT LIKE 'repo:%' AND length(trim(workspace_path))>0",
            [id], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()?;
        Ok(row.is_some_and(|(key, path)| {
            self.project_label(&key, &path).0 == project
                && workspace_hash(Some(&path)).as_deref() == Some(&key)
        }))
    }

    pub(crate) fn review_page(
        &self,
        project: &Project,
        offset: usize,
        background: bool,
    ) -> Result<Overview> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let keys = serde_json::to_string(&project.keys)?;
        let (identity, visible) = catalog_filter(background);
        let mut stmt=db.prepare(&format!("WITH ranked AS (
            SELECT s.session_id, s.last_active_at, ROW_NUMBER() OVER (
                PARTITION BY s.workspace_hash,{identity} ORDER BY s.last_active_at DESC,s.session_id
            ) AS position FROM sessions s
            WHERE workspace_hash IN (SELECT value FROM json_each(?1)) AND length(trim(workspace_path))>0
              AND {visible} AND {native}
        ), page AS (SELECT session_id FROM ranked WHERE position=1
            ORDER BY last_active_at DESC,session_id LIMIT ?2 OFFSET ?3)
            SELECT s.session_id,s.agent_product,substr(COALESCE(s.mission,''),1,800),
            s.last_active_at,substr(COALESCE(s.rolling_digest,''),1,1200)
            FROM page JOIN sessions s USING(session_id) ORDER BY s.last_active_at DESC,s.session_id",
            native = crate::storage::chain::HAS_NATIVE_SESSION))?;
        let mut sessions = stmt
            .query_map(params![keys, PAGE + 1, offset], |r| {
                Ok(Work {
                    id: r.get(0)?,
                    agent: r.get(1)?,
                    background: self.roles.hidden(&r.get::<_, String>(0)?),
                    title: review_title(&db, &r.get::<_, String>(0)?, &r.get::<_, String>(2)?)?,
                    at: r.get(3)?,
                    progress: excerpt(&r.get::<_, String>(4)?, 260),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let more = sessions.len() > PAGE;
        sessions.truncate(PAGE);
        // Bound work before filtering so a session full of expired or private
        // notes cannot cause a scan of millions of rows.
        let mut notes = Vec::new();
        let mut targets = Vec::new();
        let mut seen = HashSet::new();
        let mut partial = false;
        let columns="SELECT m.id,m.compact_line,m.updated_at,
            CASE WHEN instr(m.raw_content,?2)=1 THEN substr(m.raw_content,1,32768)
                 WHEN m.ingest_mode='passive' AND instr(m.raw_content,?3)>0 THEN substr(m.raw_content,1,900) END,
            m.scope='project' AND m.status='active' AND COALESCE(m.valid_from,m.created_at)<=?4
            AND (m.valid_to IS NULL OR m.valid_to>?4)
            AND m.workspace_hash IN (SELECT value FROM json_each(?5))
            AND NOT EXISTS(SELECT 1 FROM memory_replacements WHERE old_memory_id=m.id)
            AND NOT EXISTS(SELECT 1 FROM memory_replacements WHERE new_memory_id=m.id AND relation='conflict'),
            m.source_session_id,m.compact_code,
            (SELECT w.slug FROM wiki_pages w WHERE w.id=m.consolidated_wiki_id
             AND w.scope='project' AND w.workspace_hash=m.workspace_hash
             AND w.rel_path NOT GLOB '.amem-trash/*'), m.workspace_hash, m.ingest_mode FROM memories m";
        let mut recent=db.prepare(&format!("{columns} INDEXED BY idx_memories_status_scope_ws
            WHERE m.status='active' AND m.scope='project' AND m.workspace_hash=?1 ORDER BY m.rowid DESC LIMIT ?6"))?;
        let mut by_session = db.prepare(&format!(
            "{columns} INDEXED BY idx_memories_session
            WHERE m.source_session_id=?1 ORDER BY m.created_at DESC LIMIT ?6"
        ))?;
        let now = now_ts();
        // Also include standalone project notes, even if they have no session.
        let mut collect =
            |query: &mut rusqlite::Statement<'_>, key: &str, cap: usize| -> Result<()> {
                let mut rows = query.query(params![
                    key,
                    TURN_ANNOTATION_PREFIX,
                    EXTRACTED_EVIDENCE_MARKER,
                    now,
                    keys,
                    cap + 1
                ])?;
                let mut count = 0;
                while let Some(row) = rows.next()? {
                    count += 1;
                    if count > cap {
                        partial = true;
                        break;
                    }
                    // Include disputed and replaced notes when locating history,
                    // even though they cannot be used as current project rules.
                    let target: String = row.get(0)?;
                    if targets.len() < 97 && !targets.contains(&target) {
                        targets.push(target);
                    }
                    if row.get::<_, Option<bool>>(4)? != Some(true) {
                        continue;
                    }
                    let line: String = row.get(1)?;
                    let raw: Option<String> = row.get(3)?;
                    let session_id: Option<String> = row.get(5)?;
                    if older_note_is_session_local(
                        "project",
                        &line,
                        raw.as_deref(),
                        session_id.is_some(),
                    ) {
                        continue;
                    }
                    let note = raw.as_deref().and_then(TurnAnnotation::from_raw);
                    let text = excerpt(note.as_ref().map_or(&line, |n| &n.text), 560);
                    let code: String = row.get(6)?;
                    let kind = match code.trim_end_matches(']').chars().last() {
                        Some('R') => "rule",
                        Some('D') => "decision",
                        _ => "note",
                    };
                    let id: String = row.get(0)?;
                    if !text.trim().is_empty() && seen.insert(id.clone()) {
                        let owner: String = row.get(8)?;
                        notes.push(Note {
                            id,
                            text,
                            kind: kind.into(),
                            origin: if row.get::<_, String>(9)? == "passive" {
                                "inference"
                            } else if note.is_some() {
                                "annotation"
                            } else {
                                "recorded"
                            }
                            .into(),
                            wiki_slug: row.get::<_, Option<String>>(7)?.filter(|slug| {
                                crate::wiki::parser::project_wiki_workspace(slug).as_deref()
                                    == Some(owner.as_str())
                            }),
                            at: row.get(2)?,
                            session_id,
                        });
                    }
                }
                Ok(())
            };
        if offset == 0 {
            for key in &project.keys {
                collect(&mut recent, key, RECENT_PER_ROOT)?;
            }
        }
        for s in &sessions {
            collect(&mut by_session, &s.id, PER_SESSION)?;
        }
        notes.sort_by_key(|n| std::cmp::Reverse(n.at));
        let (wikis, wikis_partial) =
            project_wikis(&db, &project.keys, &HashSet::new(), TOPICS_PER_ROOT, |_| {
                Some(1)
            })?;
        let (changes, changes_partial) =
            super::evidence::project_changes(&db, &project.keys, &targets)?;
        Ok(Overview {
            changes,
            changes_partial,
            wikis,
            wikis_partial,
            sessions,
            notes,
            more,
            partial,
        })
    }
}

// The page is a reading aid. Expose evidence links separately, never turn
// its prose into a new decision. Both the desk and MCP use the same fence.
#[derive(Serialize)]
pub(crate) struct ProjectWiki {
    slug: String,
    title: String,
    summary: String,
    at: i64,
    sources: Vec<WikiSource>,
    sources_partial: bool,
}

#[derive(Serialize)]
struct WikiSource {
    memory_id: String,
    text: String,
    state: String,
    changed: bool,
}

const TOPICS_PER_ROOT: usize = 48;
const TOPIC_SOURCES: usize = 12;

impl SqliteStore {
    pub(crate) fn matching_project_wikis(
        &self,
        keys: &[String],
        hits: &HashSet<String>,
        limit: usize,
        score: impl Fn(&str) -> Option<usize>,
    ) -> Result<(Vec<serde_json::Value>, bool)> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let (pages, partial) = project_wikis(&db, keys, hits, limit, score)?;
        let leads = pages
            .into_iter()
            .map(|page| {
                let sources = page
                    .sources
                    .into_iter()
                    .map(|s| {
                        serde_json::json!({
                            "memory_id":s.memory_id,"state":s.state,"changed":s.changed
                        })
                    })
                    .collect::<Vec<_>>();
                serde_json::json!({"title":page.title,"slug":page.slug,"summary":page.summary,
                "sources":sources,"sources_partial":page.sources_partial})
            })
            .collect();
        Ok((leads, partial))
    }
}

fn project_wikis(
    db: &rusqlite::Connection,
    keys: &[String],
    hits: &HashSet<String>,
    limit: usize,
    score: impl Fn(&str) -> Option<usize>,
) -> Result<(Vec<ProjectWiki>, bool)> {
    let mut ids = hits.clone();
    let mut partial = false;
    // Bound the walk before checking visibility. The scope index has rowid
    // as its final key. FTS hits can also bring back older matching pages.
    let mut recent = db.prepare_cached(
        "SELECT id FROM wiki_pages INDEXED BY idx_wiki_scope_ws
         WHERE scope='project' AND workspace_hash=?1 ORDER BY rowid DESC LIMIT ?2",
    )?;
    for key in keys {
        let mut rows = recent.query(params![key, TOPICS_PER_ROOT + 1])?;
        let mut n = 0;
        while let Some(row) = rows.next()? {
            if n == TOPICS_PER_ROOT {
                partial = true;
                break;
            }
            ids.insert(row.get(0)?);
            n += 1;
        }
    }
    let mut q = db.prepare_cached(
        "SELECT id,workspace_hash,slug,substr(title,1,256),substr(compact_summary,1,1024),updated_at
         FROM wiki_pages WHERE id IN (SELECT value FROM json_each(?1))
         AND scope='project' AND rel_path NOT GLOB '.amem-trash/*'
         AND workspace_hash IN (SELECT value FROM json_each(?2))",
    )?;
    let mut rows = q.query(params![
        serde_json::to_string(&ids)?,
        serde_json::to_string(keys)?
    ])?;
    let mut selected = vec![];
    while let Some(r) = rows.next()? {
        let owner: String = r.get(1)?;
        let slug: String = r.get(2)?;
        if owner.starts_with("repo:")
            || owner.starts_with("session:")
            || crate::wiki::parser::project_wiki_workspace(&slug).as_deref() != Some(&owner)
        {
            continue;
        }
        let title = excerpt(&r.get::<_, String>(3)?, 160);
        let summary = excerpt(&r.get::<_, String>(4)?, 360);
        let Some(rank) = score(&format!("{title} {summary}")) else {
            continue;
        };
        let page = ProjectWiki {
            slug,
            title,
            summary,
            at: r.get(5)?,
            sources: vec![],
            sources_partial: false,
        };
        selected.push((rank, r.get::<_, String>(0)?, owner, page));
    }
    selected.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.3.at.cmp(&a.3.at))
            .then_with(|| a.1.cmp(&b.1))
    });
    partial |= selected.len() > limit;

    // Never fan out into a full table scan for a very popular topic. Check
    // the source independently even when its link looks valid.
    let mut links = db.prepare_cached(
        "WITH edges AS MATERIALIZED (
            SELECT src_id,src_type,edge_type,updated_at FROM synapses INDEXED BY idx_synapses_dst
            WHERE dst_type='wiki' AND dst_id=?1 ORDER BY rowid DESC LIMIT ?2)
         SELECT e.src_type,e.edge_type,m.id,substr(m.compact_line,1,900),m.source_session_id IS NOT NULL,
            CASE WHEN instr(m.raw_content,?3)=1 THEN substr(m.raw_content,1,32768)
                 WHEN m.ingest_mode='passive' AND instr(m.raw_content,?4)>0 THEN substr(m.raw_content,1,900) END,
            CASE WHEN EXISTS (SELECT 1 FROM memory_replacements WHERE new_memory_id=m.id AND relation='conflict')
                   OR EXISTS (SELECT 1 FROM memory_replacements WHERE old_memory_id=m.id AND relation='conflict') THEN 'conflict'
                 WHEN EXISTS (SELECT 1 FROM memory_replacements r WHERE r.old_memory_id=m.id) THEN 'replaced'
                 WHEN m.status!='active' THEN m.status
                 WHEN COALESCE(m.valid_from,m.created_at)>?5 THEN 'future'
                 WHEN m.valid_to<=?5 THEN 'expired' ELSE 'current' END,
            m.updated_at>e.updated_at
         FROM edges e LEFT JOIN memories m ON m.id=e.src_id AND m.scope='project'
            AND m.workspace_hash=?6 AND m.status!='archived'",
    )?;
    let mut result = vec![];
    for (_, id, owner, mut page) in selected.into_iter().take(limit) {
        let mut rows = links.query(params![
            id,
            TOPIC_SOURCES * 4 + 1,
            TURN_ANNOTATION_PREFIX,
            EXTRACTED_EVIDENCE_MARKER,
            now_ts(),
            owner
        ])?;
        let mut n = 0;
        while let Some(r) = rows.next()? {
            if n == TOPIC_SOURCES * 4 || page.sources.len() == TOPIC_SOURCES {
                page.sources_partial = true;
                break;
            }
            n += 1;
            if r.get::<_, String>(0)? != "memory" || r.get::<_, String>(1)? != "distilled_to" {
                continue;
            }
            let Some(memory_id) = r.get::<_, Option<String>>(2)? else {
                page.sources_partial = true;
                continue;
            };
            let line: String = r.get(3)?;
            let raw: Option<String> = r.get(5)?;
            let note = raw.as_deref().and_then(TurnAnnotation::from_raw);
            if older_note_is_session_local("project", &line, raw.as_deref(), r.get(4)?) {
                page.sources_partial = true;
                continue;
            }
            page.sources.push(WikiSource {
                memory_id,
                text: excerpt(note.as_ref().map_or(&line, |v| &v.text), 220),
                state: r.get(6)?,
                changed: r.get(7)?,
            });
        }
        partial |= page.sources_partial;
        result.push(page);
    }
    Ok((result, partial))
}

#[cfg(test)]
mod reply_tests {
    use super::review_title;
    use rusqlite::params;

    #[test]
    fn truncated_mission_uses_only_its_own_reply() {
        let store = super::SqliteStore::open(std::path::Path::new(":memory:")).unwrap();
        store
            .upsert_session("mine", "codex", None, None, None, "active")
            .unwrap();
        let db = store.conn.lock().unwrap();
        let payload = serde_json::json!([{"question":"q".repeat(300),"answer":"只删重复项"}]);
        let raw = format!(
            "<send_user_message_question_reply>\n{payload}\n</send_user_message_question_reply>"
        );
        let prefix = raw.chars().take(260).collect::<String>().replace('\n', " ");
        let rowid = db
            .prepare("INSERT INTO transcript_search_rows(session_id,turn_index) VALUES ('mine',1)")
            .unwrap()
            .insert([])
            .unwrap();
        db.execute("INSERT INTO session_turns_fts(rowid,session_id,turn_index,body) VALUES (?1,'mine',1,?2)",params![rowid,raw]).unwrap();
        assert_eq!(review_title(&db, "mine", &prefix).unwrap(), "只删重复项");
        assert_eq!(review_title(&db, "other", &prefix).unwrap(), "");
        assert_eq!(review_title(&db, "mine", "正常会话").unwrap(), "正常会话");
    }
}
