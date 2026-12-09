use super::SqliteStore;
use crate::collector::memory_gate::fact_text;
use crate::config::now_ts;
use crate::engine::preferences::PreferenceTopic;
use crate::quality::is_noise;
use anyhow::Result;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Default)]
pub(crate) struct ProfileCorpus {
    pub total_sessions: usize,
    pub total_memories: usize,
    pub total_projects: usize,
    pub agents: Vec<AgentCorpus>,
    pub confirmed_preferences: Vec<ConfirmedPreferenceItem>,
    pub top_projects: Vec<ProjectStat>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct AgentCorpus {
    pub agent: String,
    pub session_count: usize,
    pub memory_count: usize,
    pub last_active_at: i64,
    pub top_projects: Vec<String>,
    pub sample_sessions: Vec<ProfileSessionSample>,
    pub sample_memories: Vec<ProfileMemorySample>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProfileSessionSample {
    pub session_id: String,
    pub project: Option<String>,
    pub mission: String,
    pub rolling_digest: String,
    pub last_active_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProfileMemorySample {
    pub memory_id: String,
    pub session_id: Option<String>,
    pub fact: String,
    pub kind: String,
    pub scope: String,
    pub importance: f32,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ConfirmedPreferenceItem {
    pub topic: String,
    pub label: String,
    pub value: String,
    pub memory_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProjectStat {
    pub name: String,
    pub session_count: usize,
}

fn project_name(workspace_path: Option<&str>) -> Option<String> {
    let raw = workspace_path?.trim().trim_end_matches(['/', '\\']);
    if raw.is_empty() {
        return None;
    }
    let name = raw.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn compact_kind(compact_code: &str) -> String {
    if compact_code.starts_with("[GP") {
        return "preference".into();
    }
    let body = compact_code.trim_matches(|c| c == '[' || c == ']');
    match body.chars().last() {
        Some('R') => "rule".into(),
        Some('D') => "decision".into(),
        Some('F') => "fix".into(),
        _ => "knowledge".into(),
    }
}

fn excerpt_chars(text: &str, max_chars: usize) -> String {
    let clean: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = clean.chars().take(max_chars).collect();
    if clean.chars().nth(max_chars).is_some() {
        out.push('…');
    }
    out
}

fn profile_harness(agent: &str) -> Option<String> {
    match agent.trim().to_ascii_lowercase().as_str() {
        "" | "mcp" | "amem" | "consolidator" | "observatory" | "unknown" => None,
        "cursor" => Some("grok-build".into()),
        name => Some(name.into()),
    }
}

impl SqliteStore {
    pub(crate) fn collect_profile_corpus(&self) -> Result<ProfileCorpus> {
        let now = now_ts();
        let conn = self.conn.lock().expect("sqlite lock poisoned");

        let mut agent_sessions: HashMap<String, usize> = HashMap::new();
        let mut agent_last_active: HashMap<String, i64> = HashMap::new();
        let mut agent_projects: HashMap<String, HashMap<String, usize>> = HashMap::new();
        let mut global_projects: HashMap<String, usize> = HashMap::new();
        let mut agent_samples: HashMap<String, Vec<ProfileSessionSample>> = HashMap::new();
        let mut session_harnesses = HashMap::<String, String>::new();
        let mut total_sessions = 0usize;

        {
            let mut stmt = conn.prepare(&format!(
                "SELECT s.session_id, s.agent_product, s.workspace_path, s.mission, s.rolling_digest, s.last_active_at
                 FROM sessions s
                 WHERE {}
                 ORDER BY last_active_at DESC, session_id DESC",
                crate::storage::chain::HAS_NATIVE_SESSION,
            ))?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                ))
            })?;
            for row in rows {
                let (session_id, raw_agent, workspace_path, mission, rolling_digest, last_active_at) = row?;
                let Some(agent) = profile_harness(&raw_agent) else {
                    continue;
                };
                session_harnesses.insert(session_id.clone(), agent.clone());
                total_sessions += 1;
                *agent_sessions.entry(agent.clone()).or_default() += 1;
                let entry = agent_last_active.entry(agent.clone()).or_insert(0);
                if last_active_at > *entry {
                    *entry = last_active_at;
                }
                let proj = project_name(workspace_path.as_deref());
                if let Some(ref p) = proj {
                    *agent_projects.entry(agent.clone()).or_default().entry(p.clone()).or_default() += 1;
                    *global_projects.entry(p.clone()).or_default() += 1;
                }
                let samples = agent_samples.entry(agent).or_default();
                if samples.len() < 8 {
                    let mission_trimmed = mission.trim();
                    let digest_trimmed = rolling_digest.trim();
                    if (!mission_trimmed.is_empty() && !is_noise(mission_trimmed))
                        || (!digest_trimmed.is_empty() && !is_noise(digest_trimmed))
                    {
                        samples.push(ProfileSessionSample {
                            session_id,
                            project: proj,
                            mission: excerpt_chars(mission_trimmed, 180),
                            rolling_digest: excerpt_chars(digest_trimmed, 240),
                            last_active_at,
                        });
                    }
                }
            }
        }

        let mut agent_mem_counts: HashMap<String, usize> = HashMap::new();
        let mut agent_memories: HashMap<String, Vec<ProfileMemorySample>> = HashMap::new();
        let mut total_memories = 0usize;

        {
            let mut stmt = conn.prepare(
                "SELECT id, compact_code, compact_line, scope, source_agent, source_session_id, importance
                 FROM memories
                 WHERE status IN ('active', 'consolidated')
                   AND id NOT GLOB 'history-*'
                   AND (valid_from IS NULL OR valid_from <= ?1)
                   AND (valid_to IS NULL OR valid_to > ?1)
                 ORDER BY
                   CASE WHEN compact_code LIKE '[GP%R]' OR compact_code LIKE '%R]' THEN 0 ELSE 1 END,
                   importance DESC,
                   access_count DESC,
                   created_at DESC",
            )?;
            let rows = stmt.query_map([now], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, f32>(6)?,
                ))
            })?;
            for row in rows {
                let (memory_id, compact_code, compact_line, scope, raw_agent, session_id, importance) = row?;
                total_memories += 1;
                let Some(agent) = session_id.as_ref().and_then(|id| session_harnesses.get(id)).cloned()
                    .or_else(|| profile_harness(&raw_agent)) else {
                    continue;
                };
                *agent_mem_counts.entry(agent.clone()).or_default() += 1;
                let list = agent_memories.entry(agent).or_default();
                if list.len() < 12 {
                    let fact = fact_text(&compact_line).trim();
                    if !fact.is_empty() && !is_noise(fact) {
                        list.push(ProfileMemorySample {
                            memory_id,
                            session_id,
                            fact: excerpt_chars(fact, 200),
                            kind: compact_kind(&compact_code),
                            scope,
                            importance,
                        });
                    }
                }
            }
        }

        let mut all_agents: HashSet<String> = agent_sessions.keys().cloned().collect();
        all_agents.extend(agent_mem_counts.keys().cloned());

        let mut agents: Vec<AgentCorpus> = all_agents
            .into_iter()
            .map(|agent| {
                let mut proj_map: Vec<(String, usize)> = agent_projects
                    .remove(&agent)
                    .unwrap_or_default()
                    .into_iter()
                    .collect();
                proj_map.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let top_projects = proj_map.into_iter().take(4).map(|(name, _)| name).collect();
                AgentCorpus {
                    session_count: agent_sessions.get(&agent).copied().unwrap_or(0),
                    memory_count: agent_mem_counts.get(&agent).copied().unwrap_or(0),
                    last_active_at: agent_last_active.get(&agent).copied().unwrap_or(0),
                    top_projects,
                    sample_sessions: agent_samples.remove(&agent).unwrap_or_default(),
                    sample_memories: agent_memories.remove(&agent).unwrap_or_default(),
                    agent,
                }
            })
            .collect();
        agents.sort_by(|a, b| {
            b.session_count
                .cmp(&a.session_count)
                .then_with(|| b.memory_count.cmp(&a.memory_count))
                .then_with(|| a.agent.cmp(&b.agent))
        });

        let mut project_stats: Vec<ProjectStat> = global_projects
            .into_iter()
            .map(|(name, session_count)| ProjectStat { name, session_count })
            .collect();
        project_stats.sort_by(|a, b| b.session_count.cmp(&a.session_count).then_with(|| a.name.cmp(&b.name)));
        let total_projects = project_stats.len();
        project_stats.truncate(8);

        drop(conn);

        let mut confirmed_preferences = Vec::new();
        for topic in PreferenceTopic::ALL {
            if let Some(hit) = self.personal_preference(topic)? {
                let value = fact_text(&hit.compact_line).trim().to_owned();
                if !value.is_empty() {
                    confirmed_preferences.push(ConfirmedPreferenceItem {
                        topic: topic.key().into(),
                        label: topic.label().into(),
                        value,
                        memory_id: hit.memory_id,
                    });
                }
            }
        }

        let _ = BTreeMap::<String, usize>::new();
        Ok(ProfileCorpus {
            total_sessions,
            total_memories,
            total_projects,
            agents,
            confirmed_preferences,
            top_projects: project_stats,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::compressor::format_compact_line;
    use crate::storage::sqlite::MemoryInput;
    use std::path::Path;

    #[test]
    fn impressions_group_renamed_harnesses_and_exclude_transport_records() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        for (id, harness) in [("cursor:legacy", "cursor"), ("cursor:current", "grok-build"), ("mcp:local", "mcp")] {
            store.upsert_session(
                id, harness, None, Some("一起排查录屏回放"), None, "closed",
            ).unwrap();
        }
        store.upsert_session("cursor:provider", "cursor", None, None, Some("}"), "idle").unwrap();
        for (i, (id, harness)) in [
            ("cursor:legacy", "cursor"),
            ("cursor:legacy", "cursor"),
            ("cursor:current", "grok-build"),
            ("mcp:local", "mcp"),
        ].into_iter().enumerate() {
            let variant = format!("录屏回放排查方式 {i}");
            let line = format_compact_line("[PC7K]", &variant, None, None, None);
            store.insert_memory_with_cues(
                "[PC7K]", &line, &variant, "global", None, harness, Some(id),
                "passive", 0.75, &[],
            ).unwrap();
        }
        let corpus = store.collect_profile_corpus().unwrap();
        assert_eq!(corpus.total_sessions, 2);
        assert_eq!(corpus.agents.len(), 1);
        assert_eq!(corpus.agents[0].agent, "grok-build");
        assert_eq!(corpus.agents[0].memory_count, 3);
    }

    #[test]
    fn collects_multi_agent_sessions_memories_projects_and_preferences() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store
            .upsert_session(
                "codex:s1",
                "codex",
                Some("E:\\Projects\\sample-app"),
                Some("排查 200 并发 P99 延迟根因"),
                Some("已定位网关超时并验证修复"),
                "closed",
            )
            .unwrap();
        store
            .upsert_session(
                "workbuddy:s2",
                "workbuddy",
                Some("C:\\fixture\\sample-library"),
                Some("整理个人版开源介绍文档"),
                Some("已补充中文 README 与构建步骤"),
                "idle",
            )
            .unwrap();
        store
            .upsert_session(
                "codex:noise",
                "codex",
                Some("E:\\Projects\\sample-app"),
                Some("你好！"),
                Some("你好！"),
                "closed",
            )
            .unwrap();

        let line = format_compact_line("[P7R]", "先查证据和日志再改配置", Some("排障规范"), None, None);
        store
            .insert_memory_with_cues(
                "[P7R]",
                &line,
                "先查证据和日志再改配置",
                "project",
                Some("E:\\Projects\\sample-app"),
                "codex",
                Some("codex:s1"),
                "passive",
                0.85,
                &["排障规范".into(), "日志".into()],
            )
            .unwrap();

        let pref_line = format_compact_line("[GP7R]", "不确定时先问一句再动手", Some("个人偏好/协作"), None, None);
        store
            .write_personal_preference(
                PreferenceTopic::Collaboration,
                &MemoryInput {
                    compact_code: "[GP7R]",
                    compact_line: &pref_line,
                    raw_content: "不确定时先问一句再动手",
                    scope: "global",
                    workspace_path: None,
                    source_agent: "amem",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.75,
                    keywords: &["个人偏好/协作".into()],
                },
                false,
            )
            .unwrap();

        let corpus = store.collect_profile_corpus().unwrap();
        assert_eq!(corpus.total_sessions, 3);
        assert_eq!(corpus.total_memories, 2);
        assert_eq!(corpus.total_projects, 2);
        assert_eq!(corpus.agents.len(), 2);
        assert_eq!(corpus.agents[0].agent, "codex");
        assert_eq!(corpus.agents[0].session_count, 2);
        // Noise session ("你好！") is excluded from sample_sessions
        assert_eq!(corpus.agents[0].sample_sessions.len(), 1);
        assert_eq!(corpus.agents[0].sample_sessions[0].session_id, "codex:s1");
        assert_eq!(corpus.agents[0].sample_memories.len(), 1);
        assert_eq!(corpus.confirmed_preferences.len(), 1);
        assert_eq!(corpus.confirmed_preferences[0].topic, "collaboration");
    }
}
