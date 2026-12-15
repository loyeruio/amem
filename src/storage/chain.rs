use crate::engine::memory_scope::{
    mark_session_scope, older_note_is_session_local, EXTRACTED_EVIDENCE_MARKER,
};
use crate::protocol::types::{ProgressRecord, ProgressTail, SessionSummary};
use crate::quality::redact;
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize)]
pub struct IndexedSession {
    #[serde(flatten)]
    pub session: SessionSummary,
    pub origin_machine_id: Option<String>,
    pub project_label: Option<String>,
    pub memory_count: i64,
    pub memory_count_is_lower_bound: bool,
    pub latest_memory: Option<String>,
}

#[derive(Serialize)]
pub struct AgentCoverage {
    pub agent: String,
    pub session_count: i64,
    pub last_active_at: i64,
}

#[derive(Serialize)]
pub struct ChainOverview {
    pub agents: Vec<AgentCoverage>,
    pub sessions: Vec<IndexedSession>,
    pub next_offset: Option<usize>,
}

#[derive(Serialize)]
pub struct ChainMemory {
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    pub id: String,
    pub line: String,
    pub status: String,
    pub created_at: i64,
    pub wiki_slug: Option<String>,
    pub wiki_title: Option<String>,
    pub replaced_by: Option<String>,
    pub replacement_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_turn_index: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_evidence: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_text: Option<String>,
}

#[derive(Serialize)]
pub struct SessionChain {
    pub session: IndexedSession,
    pub memories: Vec<ChainMemory>,
    pub next_offset: Option<usize>,
}

pub(crate) struct ProjectSessions {
    pub name: String,
    pub sessions: Vec<IndexedSession>,
}

pub(crate) fn project_sessions(
    db: &Connection,
    query: &str,
    agents: &[&str],
    version: Option<&str>,
    expected_workspace: Option<&str>,
) -> Result<Option<ProjectSessions>> {
    let mut projects = db.prepare(
        "SELECT DISTINCT lower(replace(rtrim(workspace_path, '/\\'), char(92), '/'))
         FROM sessions WHERE workspace_path IS NOT NULL",
    )?;
    let query = query.to_ascii_lowercase().replace('\\', "/");
    let mut matching = Vec::new();
    for path in projects.query_map([], |row| row.get::<_, String>(0))? {
        let path = path?;
        let Some(name) = path.rsplit('/').next() else {
            continue;
        };
        let explicit_path = query.contains(&path) && !path.is_empty();
        let project_alias = name.chars().count() >= 3
            && !agents.contains(&name)
            && !path.split('/').any(|part| part.starts_with('.'))
            && project_mentioned(&query, name);
        if explicit_path || project_alias {
            matching.push((path.clone(), name.to_owned(), explicit_path));
        }
    }
    matching.sort_unstable_by_key(|(_, name, exact)| (*exact, name.len()));
    let expected = expected_workspace.map(|path| {
        path.trim()
            .trim_end_matches(['/', '\\'])
            .replace('\\', "/")
            .to_ascii_lowercase()
    });
    let (workspace, name) = if let Some((workspace, name, exact)) = matching.pop() {
        if matching
            .last()
            .is_some_and(|(_, other, same)| *same == exact && other.len() == name.len())
            || expected
                .as_ref()
                .is_some_and(|expected| *expected != workspace)
        {
            return Ok(None);
        }
        (workspace, name)
    } else if let Some(workspace) = expected.filter(|path| {
        !path.is_empty() && crate::engine::preferences::implicit_workspace_activity(&query)
    }) {
        let Some(name) = workspace.rsplit('/').next().filter(|part| !part.is_empty()) else {
            return Ok(None);
        };
        let known = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sessions WHERE lower(replace(rtrim(workspace_path, '/\\'), char(92), '/'))=?1)",
            [&workspace], |row| row.get::<_, bool>(0),
        )?;
        if !known {
            return Ok(None);
        }
        (workspace.clone(), name.to_owned())
    } else {
        return Ok(None);
    };

    read_project_sessions(db, agents, version, &workspace, name, false)
}

pub(crate) fn linked_sessions(
    db: &Connection,
    query: &str,
    agents: &[&str],
    version: Option<&str>,
    group: &super::project_identity::Project,
    scope: &super::project_identity::ProjectScope,
) -> Result<Option<ProjectSessions>> {
    let q = query.to_ascii_lowercase();
    if !crate::engine::preferences::implicit_workspace_activity(&q)
        && !project_mentioned(&q, &group.name.to_ascii_lowercase())
        && !scope.paths.iter().any(|p| {
            p.rsplit(['/', '\\']).next().is_some_and(|leaf| {
                leaf.chars().count() >= 3 && project_mentioned(&q, &leaf.to_ascii_lowercase())
            })
        })
    {
        return Ok(None);
    }
    let hashes = serde_json::to_string(&scope.hashes)?;
    read_project_sessions(db, agents, version, &hashes, group.name.clone(), true)
}

fn read_project_sessions(
    db: &Connection,
    agents: &[&str],
    version: Option<&str>,
    workspace: &str,
    name: String,
    linked: bool,
) -> Result<Option<ProjectSessions>> {
    let predicate = if linked {
        "s.workspace_hash IN (SELECT value FROM json_each(?1))"
    } else {
        "lower(replace(rtrim(s.workspace_path, '/\\'), char(92), '/'))=?1"
    };
    let columns = session_columns(db)?;
    let mut available = db.prepare(&format!(
        "SELECT DISTINCT agent_product FROM sessions s WHERE {predicate} ORDER BY agent_product",
    ))?;
    let discovered = if agents.is_empty() {
        available
            .query_map([&workspace], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    } else {
        Vec::new()
    };
    let agents: Vec<_> = if agents.is_empty() {
        discovered.iter().map(String::as_str).collect()
    } else {
        agents.to_vec()
    };
    let mut statement = db.prepare(&format!(
        "SELECT {columns}, (SELECT substr(m.raw_content,-3000) FROM memories m
             WHERE m.source_session_id=s.session_id AND m.id LIKE 'history-%'
             AND m.status IN ('active','consolidated') AND m.raw_content IS NOT NULL
             ORDER BY m.created_at DESC,m.id LIMIT 1)
         FROM sessions s
         WHERE {predicate} AND s.agent_product=?2
           AND (length(trim(s.rolling_digest))>0 OR EXISTS (
                SELECT 1 FROM memories WHERE source_session_id=s.session_id AND status!='archived'))
           AND (?3 IS NULL OR instr(s.mission, ?3)>0 OR instr(s.rolling_digest, ?3)>0)
         ORDER BY CASE WHEN ?3 IS NOT NULL AND instr(s.mission, ?3)>0 THEN 0 ELSE 1 END,
                  s.last_active_at DESC, s.session_id LIMIT 2",
    ))?;
    let mut sessions = Vec::new();
    for agent in agents {
        let rows = statement.query_map(params![workspace, agent, version], |row| {
            let mut indexed = indexed_session(row)?;
            let history: Option<String> = row.get(11)?;
            if let Some(answer) = history.as_deref().and_then(last_history_answer) {
                indexed.latest_memory = Some(redact(answer).chars().take(450).collect());
            }
            Ok(indexed)
        })?;
        sessions.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
    }
    if !discovered.is_empty() {
        sessions.sort_by_key(|item| {
            (
                std::cmp::Reverse(item.session.last_active_at),
                item.session.session_id.clone(),
            )
        });
    }
    if linked {
        return Ok((!sessions.is_empty()).then_some(ProjectSessions { name, sessions }));
    }
    let name = sessions
        .first()
        .and_then(|item| item.session.workspace_path.as_deref())
        .and_then(|path| {
            path.trim_end_matches(['/', '\\'])
                .rsplit(['/', '\\'])
                .next()
        })
        .map(str::to_owned)
        .unwrap_or(name);
    Ok(Some(ProjectSessions { name, sessions }))
}

fn last_history_answer(history: &str) -> Option<&str> {
    let (_, answer) = history.rsplit_once("\n\n助手\n")?;
    let answer = answer
        .split_once("\n\n用户\n")
        .map_or(answer, |(answer, _)| answer)
        .trim();
    (!answer.is_empty()).then_some(answer)
}

fn project_mentioned(query: &str, name: &str) -> bool {
    let part_of_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    query.match_indices(name).any(|(start, matched)| {
        !query[..start].ends_with(part_of_name)
            && !query[start + matched.len()..].starts_with(part_of_name)
    })
}

#[cfg(test)]
mod project_tests {
    use super::project_sessions;
    use rusqlite::{params, Connection};

    #[test]
    fn agent_names_and_hidden_worktrees_do_not_replace_the_named_project() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        for (id, agent, path, version) in [
            ("c", "codex", "E:/projects/ledger", "1.2.0"),
            ("w", "workbuddy", "E:/projects/ledger", "1.2.0"),
            ("p", "pi", "E:/projects/ledger", "1.2.0"),
            ("other", "codex", "E:/projects/ledger", "1.3.0"),
            (
                "worktree",
                "workbuddy",
                "E:/projects/ledger/.workbuddy/build/workbuddy",
                "1.2.0",
            ),
        ] {
            db.execute(
                "INSERT INTO sessions(session_id,agent_product,workspace_path,mission,rolling_digest,started_at,last_active_at)
                 VALUES(?1,?2,?3,?4,'证据',1,2)",
                params![id, agent, path, version],
            ).unwrap();
        }
        let result = project_sessions(
            &db,
            "Ledger 1.2.0 Codex、WorkBuddy 和 Pi 交接进展",
            &["codex", "workbuddy", "pi"],
            Some("1.2.0"),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(result.name, "ledger");
        let ids: Vec<_> = result
            .sessions
            .iter()
            .map(|item| item.session.session_id.as_str())
            .collect();
        assert_eq!(ids, vec!["c", "w", "p"]);
        let implicit = project_sessions(
            &db,
            "这两天我们都推进了什么？",
            &[],
            None,
            Some("E:\\Projects\\Ledger"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(implicit.name, "ledger");
        assert!(project_sessions(
            &db,
            "Ledger 最近谁在做什么？",
            &[],
            None,
            Some("E:/Projects/Other")
        )
        .unwrap()
        .is_none());
        assert!(project_sessions(
            &db,
            "这是 Redis 抖动的进展吗？",
            &[],
            None,
            Some("E:/Projects/Ledger")
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn progress_tail_only_follows_same_project_updates_and_topic_evidence() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        db.execute_batch(include_str!("quality_schema.sql"))
            .unwrap();
        for (id, workspace, at) in [
            ("anchor", "same", 10),
            ("unrelated", "same", 12),
            ("wrong", "other", 16),
            ("next", "same", 18),
            ("replacement", "same", 20),
            ("single", "same", 21),
            ("ranked", "same", 22),
        ] {
            db.execute(
                "INSERT INTO memories(id,compact_code,compact_line,content_sha256,scope,workspace_hash,
                   source_agent,last_accessed_at,created_at,updated_at)
                 VALUES(?1,'[PC5K]',?1,?1,'project',?2,'codex',?3,?3,?3)",
                params![id, workspace, at],
            ).unwrap();
        }
        db.execute(
            "INSERT INTO cues(id,term,norm_term,degree,created_at)
            VALUES('exact','历史修复','历史修复',2,1)",
            [],
        )
        .unwrap();
        for id in ["anchor", "single", "wrong"] {
            db.execute(
                "INSERT INTO synapses(src_type,src_id,dst_type,dst_id,edge_type,updated_at)
                VALUES('memory',?1,'cue','exact','contains',1)",
                [id],
            )
            .unwrap();
        }
        for cue in ["memory-archive", "retention-policy"] {
            db.execute(
                "INSERT INTO cues(id,term,norm_term,degree,created_at) VALUES(?1,?1,?1,4,1)",
                [cue],
            )
            .unwrap();
            for id in ["anchor", "next", "wrong"] {
                db.execute(
                    "INSERT INTO synapses(src_type,src_id,dst_type,dst_id,edge_type,updated_at)
                    VALUES('memory',?1,'cue',?2,'contains',1)",
                    params![id, cue],
                )
                .unwrap();
            }
        }
        db.execute("INSERT INTO memory_replacements(old_memory_id,new_memory_id,relation,evidence,created_at)
            VALUES('anchor','replacement','update','fixture',20)", []).unwrap();
        db.execute(
            "UPDATE memories SET compact_line='后续补齐历史修复说明。' WHERE id='ranked'",
            [],
        )
        .unwrap();
        let result = super::progress_tail(&db, "anchor", "继续核对", &["ranked"], 30)
            .unwrap()
            .unwrap();
        assert_eq!(
            result
                .records
                .iter()
                .map(|r| (r.memory_id.as_str(), r.replaced_prior))
                .collect::<Vec<_>>(),
            [("next", false), ("replacement", true)]
        );
        let explicit = super::progress_tail(&db, "anchor", "历史修复到哪一步了？", &["ranked"], 30)
            .unwrap()
            .unwrap();
        assert_eq!(
            explicit
                .records
                .iter()
                .map(|record| record.memory_id.as_str())
                .collect::<Vec<_>>(),
            ["next", "replacement", "single", "ranked"]
        );
    }
}

pub(crate) struct RecallOrigin {
    pub session: Option<IndexedSession>,
    pub wiki_slug: Option<String>,
}

pub(crate) fn recall_origins<'a>(
    db: &Connection,
    memory_ids: impl Iterator<Item = &'a str>,
) -> Result<HashMap<String, RecallOrigin>> {
    let columns = session_columns(db)?;
    let mut statement = db.prepare(&format!(
        "SELECT {columns}, w.slug FROM memories m
         LEFT JOIN sessions s ON s.session_id=m.source_session_id
         LEFT JOIN wiki_pages w ON w.id=m.consolidated_wiki_id
         WHERE m.id=?1",
    ))?;
    let mut origins = HashMap::new();
    for id in memory_ids {
        let origin = statement
            .query_row([id], |row| {
                let session_id: Option<String> = row.get(0)?;
                Ok(RecallOrigin {
                    session: session_id.map(|_| indexed_session(row)).transpose()?,
                    wiki_slug: row.get(11)?,
                })
            })
            .optional()?;
        if let Some(origin) = origin {
            origins.insert(id.to_owned(), origin);
        }
    }
    Ok(origins)
}

pub(crate) fn progress_tail(
    db: &Connection,
    anchor: &str,
    query: &str,
    ranked_ids: &[&str],
    now: i64,
) -> Result<Option<ProgressTail>> {
    let Some((workspace, recorded)) = db
        .query_row(
            "SELECT workspace_hash,created_at FROM memories
         WHERE id=?1 AND scope='project' AND workspace_hash IS NOT NULL",
            [anchor],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?
    else {
        return Ok(None);
    };
    let mut statement = db.prepare(
        "WITH RECURSIVE replaced(id,depth) AS (
           SELECT ?1,0
           UNION ALL
           SELECT r.new_memory_id, p.depth+1 FROM replaced p
           JOIN memory_replacements r ON r.old_memory_id=p.id AND r.relation='update'
           JOIN memories m ON m.id=r.new_memory_id AND m.scope='project' AND m.workspace_hash=?2
           WHERE p.depth<4
         ), anchor_cues AS (
           SELECT c.id,c.norm_term,
                  c.degree<=12 AND length(c.norm_term)>=4
                    AND length(CAST(c.norm_term AS BLOB))>length(c.norm_term)
                    AND instr(?5,c.norm_term)>0 AS requested_topic
           FROM synapses s JOIN cues c ON c.id=s.dst_id
           WHERE s.src_type='memory' AND s.src_id=?1 AND s.dst_type='cue'
             AND s.edge_type='contains' AND c.degree BETWEEN 1 AND 80 AND length(c.norm_term)>=3
           ORDER BY requested_topic DESC,c.degree,c.id LIMIT 8
         ), related AS (
           SELECT s.src_id AS id FROM anchor_cues a
           JOIN synapses s ON s.dst_type='cue' AND s.dst_id=a.id AND s.src_type='memory' AND s.edge_type='contains'
           GROUP BY s.src_id HAVING count(*)>=2 OR max(a.requested_topic)=1
         ), candidates AS (
           SELECT id,1 AS replaces FROM replaced WHERE depth>0
           UNION ALL SELECT id,0 FROM related WHERE id<>?1
           UNION ALL
           SELECT m.id,0 FROM json_each(?6) hits JOIN memories m ON m.id=hits.value
           WHERE m.id<>?1 AND EXISTS (
             SELECT 1 FROM anchor_cues a WHERE a.requested_topic=1 AND instr(m.compact_line,a.norm_term)>0
           )
         )
         SELECT m.id,m.source_agent,m.source_session_id,strftime('%Y-%m-%dT%H:%M:%SZ', m.created_at, 'unixepoch'),
                m.compact_line,max(c.replaces),
                CASE WHEN m.ingest_mode='passive' AND m.id NOT GLOB 'history-*'
                          AND instr(m.raw_content, ?7)>0 THEN substr(m.raw_content,1,900) END
         FROM candidates c JOIN memories m ON m.id=c.id
         WHERE m.scope='project' AND m.workspace_hash=?2 AND m.created_at BETWEEN ?3 AND ?4
           AND (m.created_at>?3 OR c.replaces=1) AND m.status IN ('active','consolidated')
           AND (m.valid_from IS NULL OR m.valid_from<=?4) AND (m.valid_to IS NULL OR m.valid_to>?4)
         GROUP BY m.id ORDER BY max(c.replaces) DESC,m.created_at DESC,m.id LIMIT 16",
    )?;
    let ranked_ids = serde_json::to_string(ranked_ids)?;
    let mut records = Vec::new();
    let rows = statement.query_map(
        params![
            anchor,
            workspace,
            recorded,
            now,
            query,
            ranked_ids,
            EXTRACTED_EVIDENCE_MARKER
        ],
        |row| {
            let line: String = row.get(4)?;
            let session: Option<String> = row.get(2)?;
            let evidence: Option<String> = row.get(6)?;
            if older_note_is_session_local("project", &line, evidence.as_deref(), session.is_some())
            {
                return Ok(None);
            }
            Ok(Some(ProgressRecord {
                memory_id: row.get(0)?,
                source_agent: row.get(1)?,
                source_session_id: session,
                recorded_at: row.get(3)?,
                fact: redact(crate::collector::memory_gate::fact_text(&line))
                    .chars()
                    .take(240)
                    .collect(),
                replaced_prior: row.get(5)?,
            }))
        },
    )?;
    for row in rows {
        if let Some(record) = row? {
            records.push(record);
        }
        if records.len() == 4 {
            break;
        }
    }
    records.sort_by(|a, b| {
        a.recorded_at
            .cmp(&b.recorded_at)
            .then_with(|| a.memory_id.cmp(&b.memory_id))
    });
    Ok(Some(ProgressTail {
        anchor_memory_id: anchor.to_owned(),
        records,
    }))
}

const LIMIT: usize = 30;

pub(crate) struct RecentSession {
    pub indexed: IndexedSession,
    pub observed_by_collector: bool,
}

pub(crate) fn recent_sessions(
    db: &Connection,
    since: i64,
    now: i64,
    limit: usize,
) -> Result<Vec<RecentSession>> {
    let columns = session_columns(db)?;
    let mut statement = db.prepare(&format!(
        "WITH recent AS (
            SELECT session_id, agent_product, last_active_at,
                   NULLIF(replace(rtrim(trim(workspace_path), '/\\'), char(92), '/'), '') AS path
            FROM sessions WHERE last_active_at BETWEEN ?1 AND ?2
         ), identities AS (
            SELECT *, CASE WHEN substr(path, 2, 1)=':' THEN lower(path) ELSE path END AS project
            FROM recent
         ), project_rank AS (
            SELECT *, row_number() OVER (
                PARTITION BY agent_product, project, CASE WHEN project IS NULL THEN session_id END
                ORDER BY last_active_at DESC, session_id
            ) AS project_position FROM identities
         ), agent_rank AS (
            SELECT session_id, last_active_at, row_number() OVER (
                PARTITION BY agent_product ORDER BY last_active_at DESC, session_id
            ) AS agent_position FROM project_rank WHERE project_position=1
         ), chosen AS (
            SELECT session_id, last_active_at, agent_position FROM agent_rank
            ORDER BY agent_position, last_active_at DESC, session_id LIMIT ?3
         )
         SELECT {columns}, EXISTS(SELECT 1 FROM ingest_cursors c
             WHERE c.session_id=s.session_id AND c.adapter_name=s.agent_product AND c.parse_ok_count>0)
         FROM chosen JOIN sessions s ON s.session_id=chosen.session_id
         ORDER BY chosen.agent_position, chosen.last_active_at DESC, s.session_id"
    ))?;
    let rows = statement.query_map(params![since, now, limit], |row| {
        Ok(RecentSession {
            indexed: indexed_session(row)?,
            observed_by_collector: row.get(11)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
mod activity_tests {
    use super::recent_sessions;
    use rusqlite::{params, Connection};

    #[test]
    fn recent_activity_limits_per_project_before_selecting_across_agents() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(include_str!("schema.sql")).unwrap();
        db.execute(
            "ALTER TABLE ingest_cursors ADD COLUMN parse_ok_count INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .unwrap();
        for (id, agent, path, seen_at) in [
            ("c1", "codex", "E:/Workspace/One/", 145),
            ("c2", "codex", "e:\\workspace\\one", 144),
            ("c3", "codex", "E:/Another/One", 143),
            ("w1", "workbuddy", "E:/Workspace/One", 142),
            ("p1", "pi", "", 141),
            ("p2", "pi", "", 140),
            ("old", "dsh", "E:/Workspace/Two", 99),
            ("future", "dsh", "E:/Workspace/Two", 151),
        ] {
            db.execute(
                "INSERT INTO sessions(session_id,agent_product,workspace_path,started_at,last_active_at)
                 VALUES (?1,?2,?3,?4,?4)",
                params![id, agent, path, seen_at],
            ).unwrap();
        }
        db.execute(
            "INSERT INTO ingest_cursors(source_path,adapter_name,session_id,updated_at,parse_ok_count)
             VALUES ('rollout.jsonl','codex','c1',145,1)", [],
        ).unwrap();
        let items = recent_sessions(&db, 100, 150, 4).unwrap();
        let ids: Vec<_> = items
            .iter()
            .map(|row| row.indexed.session.session_id.as_str())
            .collect();
        assert_eq!(ids, ["c1", "w1", "p1", "c3"]);
        assert!(items[0].observed_by_collector);
        assert!(!items[1].observed_by_collector);
        let all = recent_sessions(&db, 100, 150, 12).unwrap();
        assert_eq!(all.len(), 5);
        assert!(all.iter().any(|row| row.indexed.session.session_id == "p2"));
        assert!(recent_sessions(&db, 156, 165, 12).unwrap().is_empty());
    }
}

pub(crate) fn overview(
    db: &Connection,
    agent: Option<&str>,
    term: &str,
    offset: usize,
) -> Result<ChainOverview> {
    search_overview(
        db,
        CatalogQuery {
            agent,
            term,
            offset,
            names_only: false,
            native_titles: &[],
            background: false,
        },
        None,
    )
}

#[path = "session_filter.rs"]
mod session_filter;
pub(crate) use session_filter::SessionFilter;

pub(crate) struct CatalogQuery<'a> {
    pub agent: Option<&'a str>,
    pub term: &'a str,
    pub offset: usize,
    pub names_only: bool,
    pub native_titles: &'a [String],
    pub background: bool,
}

pub(crate) fn search_overview(
    db: &Connection,
    query: CatalogQuery<'_>,
    filter: Option<&str>,
) -> Result<ChainOverview> {
    let CatalogQuery {
        agent,
        term,
        offset,
        names_only,
        native_titles,
        background,
    } = query;
    let coverage = session_filter::predicate(1, filter.is_some());
    let scoped = session_filter::predicate(11, filter.is_some());
    let visible = if background { "1" } else { PRIMARY_SESSION };
    let mut agents = db.prepare(&format!(
        "SELECT agent_product,COUNT(*),MAX(last_active_at) FROM sessions s WHERE {visible} AND {HAS_NATIVE_SESSION} AND {coverage}
         GROUP BY agent_product ORDER BY MAX(last_active_at) DESC",
    ))?;
    let agents = agents
        .query_map([filter], |r| {
            Ok(AgentCoverage {
                agent: r.get(0)?,
                session_count: r.get(1)?,
                last_active_at: r.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;

    let columns = session_columns(db)?;
    let query = format!("SELECT {columns} FROM sessions s
         WHERE {visible} AND {HAS_NATIVE_SESSION} AND {scoped} AND (?1 IS NULL OR s.agent_product=?1)
           AND (CASE WHEN ?2='' THEN 1 WHEN ?7 THEN
                 CASE WHEN ?9 IS NULL THEN s.rowid IN (
                    SELECT rowid FROM session_names_fts WHERE instr(lower(entry),lower(?10))>0
                 ) ELSE s.rowid IN (
                    SELECT rowid FROM session_names_fts WHERE session_names_fts MATCH ?9
                 ) END
                ELSE instr(lower(s.session_id || ' ' || s.agent_product || ' ' || COALESCE(s.workspace_path,'') ||
                ' ' || COALESCE(project_label,'') || ' ' || s.mission || ' ' || s.rolling_digest),lower(?2))>0
                OR EXISTS(SELECT 1 FROM memories WHERE source_session_id=s.session_id AND status!='archived'
                  AND instr(lower(compact_line),lower(?2))>0)
                OR s.session_id IN (SELECT session_id FROM session_turns_fts WHERE NOT ?6
                    AND session_turns_fts MATCH COALESCE(?5, 'amem_no_search_term'))
                OR s.session_id IN (SELECT session_id FROM session_turns_fts WHERE ?6 AND ?2 != ''
                    AND instr(lower(body),lower(?2))>0)
                END OR EXISTS(SELECT 1 FROM json_each(?8) title WHERE title.value=s.session_id
                    OR (s.agent_product='codex' AND instr(s.session_id, title.value)>0)))
         ORDER BY s.last_active_at DESC,s.session_id LIMIT ?3 OFFSET ?4");
    let mut statement = db.prepare(&query)?;
    let phrase = super::transcript_search::search_phrase(term);
    let short_query = phrase.is_none();
    let name_term = term.replace('\\', "/");
    let name_phrase = super::transcript_search::search_phrase(&name_term);
    let native_titles = serde_json::to_string(native_titles)?;
    let mut sessions = statement
        .query_map(
            params![
                agent,
                term,
                LIMIT + 1,
                offset,
                phrase,
                short_query,
                names_only,
                native_titles,
                name_phrase,
                name_term,
                filter
            ],
            indexed_session,
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next_offset = (sessions.len() > LIMIT).then_some(offset + LIMIT);
    sessions.truncate(LIMIT);
    Ok(ChainOverview {
        agents,
        sessions,
        next_offset,
    })
}

pub(super) const CURSOR_TRANSCRIPT_SOURCE: &str = "(i.session_id LIKE 'cursor:%'
    AND replace(i.source_path, char(92), '/') LIKE
        '%/agent-transcripts/' || substr(i.session_id, 8) || '/' || substr(i.session_id, 8) || '.jsonl')";

pub(super) const PRIMARY_SESSION: &str =
    "(s.agent_product!='codex' OR NOT amem_background(s.session_id))";

pub(super) const HAS_NATIVE_SESSION: &str = "(s.agent_product NOT IN ('openclaw','hermes','zcode','mimo-code','minimax-code','qclaw','qwen-work') OR EXISTS (
       SELECT 1 FROM external_session_sources e WHERE e.session_id=s.session_id AND e.active=1
    )) AND (s.agent_product!='opencode' OR EXISTS (
       SELECT 1 FROM opencode_sources o WHERE o.session_id=s.session_id AND o.active=1
    )) AND NOT (lower(s.agent_product) = 'claude-code'
   AND (instr(s.session_id, '/agent-') > 0 OR EXISTS (
       SELECT 1 FROM ingest_cursors i WHERE i.session_id = s.session_id
        AND (replace(i.source_path, char(92), '/') LIKE '%/subagents/%'
             OR lower(i.source_path) LIKE '%.meta.json')
        AND NOT EXISTS (SELECT 1 FROM ingest_cursors live WHERE live.session_id = s.session_id
          AND lower(live.source_path) LIKE '%.jsonl'
          AND replace(live.source_path, char(92), '/') NOT LIKE '%/subagents/%')
   ))) AND (lower(s.agent_product) NOT IN ('copilot', 'trae', 'cursor', 'cline')
    OR (lower(s.agent_product) IN ('copilot', 'trae') AND trim(s.mission) != '')
    OR (lower(s.agent_product) = 'cline' AND EXISTS (
        SELECT 1 FROM ingest_cursors i WHERE i.session_id = s.session_id AND i.adapter_name='cline' AND i.parse_ok_count > 0
    ))
    OR (lower(s.agent_product) = 'cursor' AND (
        trim(s.mission) != '' OR trim(s.rolling_digest, ' {}[],:') != ''
    ) AND EXISTS (
        SELECT 1 FROM ingest_cursors i WHERE i.session_id = s.session_id AND i.parse_ok_count > 0
          AND i.adapter_name = 'cursor' AND i.byte_offset >= 4503599627370496
    ))
    OR EXISTS (
        SELECT 1 FROM memories m WHERE m.source_session_id=s.session_id AND m.status!='archived'
    ))";

pub(crate) fn session_chain(
    db: &Connection,
    id: &str,
    offset: usize,
) -> Result<Option<SessionChain>> {
    let columns = session_columns(db)?;
    let session = db
        .query_row(
            &format!("SELECT {columns} FROM sessions s WHERE s.session_id=?1"),
            [id],
            indexed_session,
        )
        .optional()?;
    let Some(session) = session else {
        return Ok(None);
    };
    let mut statement = db.prepare(
        "SELECT m.id,m.compact_line,m.status,m.created_at,COALESCE(sw.slug,w.slug),COALESCE(sw.title,w.title),
                r.new_memory_id,replacement.source_session_id,
                CASE WHEN instr(m.raw_content, ?4)=1 THEN m.raw_content END, m.scope,
                CASE WHEN m.ingest_mode='passive' AND m.scope IN ('global','project') AND m.id NOT GLOB 'history-*'
                          AND instr(m.raw_content, ?5)>0 THEN substr(m.raw_content,1,900) END,
                COALESCE(m.valid_from,m.created_at),m.valid_to
         FROM memories m LEFT JOIN wiki_pages w ON w.id=m.consolidated_wiki_id AND w.rel_path NOT GLOB '.amem-trash/*'
         LEFT JOIN wiki_pages sw ON sw.slug=?6 AND sw.rel_path NOT GLOB '.amem-trash/*' AND EXISTS (
             SELECT 1 FROM synapses e WHERE e.src_type='memory' AND e.src_id=m.id
                 AND e.dst_type='wiki' AND e.dst_id=sw.id AND e.edge_type='distilled_to')
         LEFT JOIN memory_replacements r ON r.old_memory_id=m.id
         LEFT JOIN memories replacement ON replacement.id=r.new_memory_id
         WHERE m.source_session_id=?1 AND m.status!='archived'
         ORDER BY m.created_at DESC,m.id LIMIT ?2 OFFSET ?3",
    )?;
    let mut memories = statement
        .query_map(
            params![
                id,
                LIMIT + 1,
                offset,
                super::sqlite::TURN_ANNOTATION_PREFIX,
                EXTRACTED_EVIDENCE_MARKER,
                crate::wiki::parser::session_wiki_slug(id)
            ],
            |r| {
                let note = r
                    .get::<_, Option<String>>(8)?
                    .as_deref()
                    .and_then(super::sqlite::TurnAnnotation::from_raw);
                let mut line: String = r.get(1)?;
                let scope: String = r.get(9)?;
                let evidence: Option<String> = r.get(10)?;
                if older_note_is_session_local(&scope, &line, evidence.as_deref(), true) {
                    mark_session_scope(&mut line);
                }
                Ok(ChainMemory {
                    valid_from: r.get(11)?,
                    valid_to: r.get(12)?,
                    id: r.get(0)?,
                    line,
                    status: r.get(2)?,
                    created_at: r.get(3)?,
                    wiki_slug: r.get(4)?,
                    wiki_title: r.get(5)?,
                    replaced_by: r.get(6)?,
                    replacement_session: r.get(7)?,
                    source_turn_index: note.as_ref().map(|note| note.turn_index),
                    source_evidence: note.as_ref().map(|note| note.evidence.clone()),
                    note_text: note.map(|note| note.text),
                })
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let next_offset = (memories.len() > LIMIT).then_some(offset + LIMIT);
    memories.truncate(LIMIT);
    Ok(Some(SessionChain {
        session,
        memories,
        next_offset,
    }))
}

const SESSION_COUNT_LIMIT: i64 = 1000;

fn session_columns(db: &Connection) -> rusqlite::Result<String> {
    let synced: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='sync_origins')",
        [],
        |r| r.get(0),
    )?;
    let origin = if synced {
        "(SELECT machine_id FROM sync_origins WHERE entity_type='session' AND entity_id=s.session_id),
         (SELECT project_label FROM sync_origins WHERE entity_type='session' AND entity_id=s.session_id) AS project_label"
    } else {
        "NULL, NULL AS project_label"
    };
    // A single session can contain millions of rows. Keep exact counts for
    // small collections and expose a lower bound instead of a false total.
    let count = if super::sqlite::bounded::oversized(db)? {
        format!(
            "(SELECT NULLIF(COUNT(*),{SESSION_COUNT_LIMIT}) FROM
            (SELECT 1 FROM memories WHERE source_session_id=s.session_id AND status!='archived'
             LIMIT {SESSION_COUNT_LIMIT}))"
        )
    } else {
        "(SELECT COUNT(*) FROM memories WHERE source_session_id=s.session_id AND status!='archived')".into()
    };
    Ok(format!(
        "s.session_id,s.agent_product,s.workspace_path,s.mission,s.rolling_digest,s.status,s.last_active_at,
         {origin}, {count},
         (SELECT substr(compact_line,1,400) FROM memories WHERE source_session_id=s.session_id AND status!='archived'
          ORDER BY created_at DESC,id LIMIT 1)"
    ))
}

fn indexed_session(row: &rusqlite::Row<'_>) -> rusqlite::Result<IndexedSession> {
    let count = row.get::<_, Option<i64>>(9)?;
    Ok(IndexedSession {
        session: SessionSummary {
            session_id: row.get(0)?,
            agent_product: row.get(1)?,
            workspace_path: row.get(2)?,
            mission: crate::quality::mission_text(&row.get::<_, String>(3)?),
            rolling_digest: row.get(4)?,
            status: row.get(5)?,
            last_active_at: row.get(6)?,
        },
        origin_machine_id: row.get(7)?,
        project_label: row.get(8)?,
        memory_count: count.unwrap_or(SESSION_COUNT_LIMIT),
        memory_count_is_lower_bound: count.is_none(),
        latest_memory: row.get(10)?,
    })
}
