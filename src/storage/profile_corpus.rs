use super::SqliteStore;
use crate::collector::memory_gate::fact_text;
use crate::config::now_ts;
use crate::engine::preferences::PreferenceTopic;
use crate::quality::is_noise;
use anyhow::Result;
use chrono::{DateTime, Datelike, Local, Timelike};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Default)]
pub(crate) struct CompanionshipSummary {
    pub active_days: usize,
    pub span_days: usize,
    pub late_night_sessions: usize,
    pub evening_sessions: usize,
    pub daytime_sessions: usize,
    pub peak_window: String,
    pub multi_project_days: usize,
    pub recurring_projects: usize,
    pub memory_kinds: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub(crate) struct ProfileCorpus {
    pub total_sessions: usize,
    pub total_memories: usize,
    pub total_projects: usize,
    pub agents: Vec<AgentCorpus>,
    pub confirmed_preferences: Vec<ConfirmedPreferenceItem>,
    pub top_projects: Vec<ProjectStat>,
    #[serde(default)]
    pub companionship: CompanionshipSummary,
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

pub(crate) fn clean_display_snippet(text: &str) -> String {
    let answer = crate::quality::answer_text(text);
    let text = answer.as_ref();
    static WRAPPERS: OnceLock<Regex> = OnceLock::new();
    static MARKERS: OnceLock<Regex> = OnceLock::new();
    let without_blocks = WRAPPERS
        .get_or_init(|| {
            Regex::new(concat!(
                r"(?is)<system-reminder\b[^>]*>.*?(?:</system-reminder>|\z)",
                r"|<teammate-message\b[^>]*>.*?(?:</teammate-message>|\z)",
                r"|<environment_context\b[^>]*>.*?(?:</environment_context>|\z)",
                r"|<manually_attached_skills\b[^>]*>.*?(?:</manually_attached_skills>|\z)",
            ))
            .expect("valid wrapper regex")
        })
        .replace_all(text, " ");
    let cleaned = MARKERS
        .get_or_init(|| {
            Regex::new(concat!(
                r"(?is)</?user_query\b[^>]*>",
                r"|<system-reminder\b[^\r\n]*",
                r"|</?teammate-message\b[^\r\n]*",
                r"|(?:#+\s*)?Browser comments\s*:?",
                r"|##+\s*User Comment\s*:?",
            ))
            .expect("valid marker regex")
        })
        .replace_all(&without_blocks, " ");
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches([' ', '·', '-', '—'])
        .trim()
        .to_owned()
}

fn session_signal_score(mission: &str, digest: &str, project: Option<&str>) -> i32 {
    let combined = format!("{mission} {digest}");
    let lower = combined.to_ascii_lowercase();
    let trimmed = mission.trim();
    if trimmed.is_empty()
        || matches!(
            trimmed.trim_end_matches(['。', '.', '！', '!']),
            "请继续执行任务" | "请继续完成未完成的任务" | "继续执行任务" | "继续" | "continue"
        )
    {
        return -20;
    }
    let mut score = if project.is_some() { 2 } else { 0 };
    if trimmed.chars().count() >= 18 {
        score += 2;
    }
    for marker in [
        "希望",
        "想要",
        "简单",
        "易懂",
        "易用",
        "直白",
        "通俗",
        "估计",
        "事实",
        "临时",
        "止血",
        "糊弄",
        "体验",
        "视野",
        "开心",
        "美观",
        "设计",
        "不要",
        "禁止",
        "必须",
        "偏好",
        "为什么",
        "其实",
        "觉得",
        "应该",
        "全局",
        "交付",
        "真实",
        "讨厌",
        "喜欢",
    ] {
        if combined.contains(marker) {
            score += 4;
        }
    }
    for marker in [
        "why", "should", "prefer", "simple", "clean", "honest", "actual",
    ] {
        if lower.contains(marker) {
            score += 3;
        }
    }
    score
}

fn select_diverse_samples(
    mut candidates: Vec<(i32, ProfileSessionSample)>,
    limit: usize,
) -> Vec<ProfileSessionSample> {
    candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.last_active_at.cmp(&a.1.last_active_at))
            .then_with(|| a.1.session_id.cmp(&b.1.session_id))
    });
    let mut chosen = Vec::new();
    let mut seen_projects = HashSet::new();
    let mut leftover = Vec::new();
    for (score, sample) in candidates {
        if chosen.len() >= limit {
            break;
        }
        let key = sample.project.as_deref().unwrap_or("").to_ascii_lowercase();
        if !key.is_empty() && seen_projects.insert(key) {
            chosen.push(sample);
        } else {
            leftover.push((score, sample));
        }
    }
    for (_, sample) in leftover {
        if chosen.len() >= limit {
            break;
        }
        chosen.push(sample);
    }
    chosen
}

fn normalized_secs(ts: i64) -> Option<i64> {
    let secs = if ts > 10_000_000_000 { ts / 1000 } else { ts };
    (secs > 1_500_000_000).then_some(secs)
}

fn local_day_and_hour(ts: i64) -> Option<(i64, u32)> {
    let secs = normalized_secs(ts)?;
    let dt = DateTime::from_timestamp(secs, 0)?.with_timezone(&Local);
    let day_key = i64::from(dt.year()) * 1000 + i64::from(dt.ordinal());
    Some((day_key, dt.hour()))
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
        let mut agent_samples: HashMap<String, Vec<(i32, ProfileSessionSample)>> = HashMap::new();
        let mut session_harnesses = HashMap::<String, String>::new();
        let mut total_sessions = 0usize;
        let mut active_day_set = HashSet::<i64>::new();
        let mut day_projects = HashMap::<i64, HashSet<String>>::new();
        let mut min_ts: Option<i64> = None;
        let mut max_ts: Option<i64> = None;
        let mut late_night_sessions = 0usize;
        let mut evening_sessions = 0usize;
        let mut daytime_sessions = 0usize;

        {
            let mut stmt = conn.prepare(&format!(
                "SELECT s.session_id, s.agent_product, s.workspace_path, s.mission, s.rolling_digest, s.started_at, s.last_active_at
                 FROM sessions s
                 WHERE {} AND {}
                 ORDER BY last_active_at DESC, session_id DESC",
                crate::storage::chain::PRIMARY_SESSION, crate::storage::chain::HAS_NATIVE_SESSION,
            ))?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })?;
            for row in rows {
                let (
                    session_id,
                    raw_agent,
                    workspace_path,
                    mission,
                    rolling_digest,
                    started_at,
                    last_active_at,
                ) = row?;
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
                if let Some(secs) =
                    normalized_secs(started_at).or_else(|| normalized_secs(last_active_at))
                {
                    min_ts = Some(min_ts.map_or(secs, |cur| cur.min(secs)));
                }
                if let Some(secs) =
                    normalized_secs(last_active_at).or_else(|| normalized_secs(started_at))
                {
                    max_ts = Some(max_ts.map_or(secs, |cur| cur.max(secs)));
                }
                if let Some((day_key, hour)) =
                    local_day_and_hour(last_active_at).or_else(|| local_day_and_hour(started_at))
                {
                    active_day_set.insert(day_key);
                    if let Some(ref p) = proj {
                        day_projects.entry(day_key).or_default().insert(p.clone());
                    }
                    match hour {
                        23 | 0..=4 => late_night_sessions += 1,
                        19..=22 => evening_sessions += 1,
                        _ => daytime_sessions += 1,
                    }
                }
                if let Some(ref p) = proj {
                    *agent_projects
                        .entry(agent.clone())
                        .or_default()
                        .entry(p.clone())
                        .or_default() += 1;
                    *global_projects.entry(p.clone()).or_default() += 1;
                }
                let samples = agent_samples.entry(agent).or_default();
                if samples.len() < 48 {
                    let clean_mission =
                        clean_display_snippet(&crate::quality::mission_text(&mission));
                    let clean_digest = clean_display_snippet(&rolling_digest);
                    let mission_ok = !clean_mission.is_empty() && !is_noise(&clean_mission);
                    let digest_ok = !clean_digest.is_empty() && !is_noise(&clean_digest);
                    if mission_ok || digest_ok {
                        let mission_text = if mission_ok {
                            clean_mission
                        } else {
                            String::new()
                        };
                        let digest_text = if digest_ok {
                            clean_digest
                        } else {
                            String::new()
                        };
                        let score =
                            session_signal_score(&mission_text, &digest_text, proj.as_deref());
                        samples.push((
                            score,
                            ProfileSessionSample {
                                session_id,
                                project: proj,
                                mission: excerpt_chars(&mission_text, 180),
                                rolling_digest: excerpt_chars(&digest_text, 240),
                                last_active_at,
                            },
                        ));
                    }
                }
            }
        }

        let mut agent_mem_counts: HashMap<String, usize> = HashMap::new();
        let mut agent_memories: HashMap<String, Vec<ProfileMemorySample>> = HashMap::new();
        let mut memory_kinds: BTreeMap<String, usize> = BTreeMap::new();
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
                let (
                    memory_id,
                    compact_code,
                    compact_line,
                    scope,
                    raw_agent,
                    session_id,
                    importance,
                ) = row?;
                total_memories += 1;
                let kind = compact_kind(&compact_code);
                *memory_kinds.entry(kind.clone()).or_default() += 1;
                let Some(agent) = session_id
                    .as_ref()
                    .and_then(|id| session_harnesses.get(id))
                    .cloned()
                    .or_else(|| profile_harness(&raw_agent))
                else {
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
                            kind,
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
                    sample_sessions: select_diverse_samples(
                        agent_samples.remove(&agent).unwrap_or_default(),
                        8,
                    ),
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

        let recurring_projects = global_projects
            .values()
            .filter(|&&count| count >= 5)
            .count();
        let mut project_stats: Vec<ProjectStat> = global_projects
            .into_iter()
            .map(|(name, session_count)| ProjectStat {
                name,
                session_count,
            })
            .collect();
        project_stats.sort_by(|a, b| {
            b.session_count
                .cmp(&a.session_count)
                .then_with(|| a.name.cmp(&b.name))
        });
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

        let active_days = active_day_set.len();
        let span_days = match (min_ts, max_ts) {
            (Some(lo), Some(hi)) if active_days > 0 => ((hi - lo).max(0) / 86_400) as usize + 1,
            _ => 0,
        };
        let multi_project_days = day_projects.values().filter(|set| set.len() >= 2).count();
        let peak_window = if late_night_sessions >= evening_sessions
            && late_night_sessions >= daytime_sessions
            && late_night_sessions > 0
        {
            "late_night"
        } else if evening_sessions >= daytime_sessions && evening_sessions > 0 {
            "evening"
        } else {
            "daytime"
        }
        .to_owned();

        Ok(ProfileCorpus {
            total_sessions,
            total_memories,
            total_projects,
            agents,
            confirmed_preferences,
            top_projects: project_stats,
            companionship: CompanionshipSummary {
                active_days,
                span_days,
                late_night_sessions,
                evening_sessions,
                daytime_sessions,
                peak_window,
                multi_project_days,
                recurring_projects,
                memory_kinds,
            },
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
        for (id, harness) in [
            ("cursor:legacy", "cursor"),
            ("cursor:current", "grok-build"),
            ("mcp:local", "mcp"),
        ] {
            store
                .upsert_session(id, harness, None, Some("一起排查录屏回放"), None, "closed")
                .unwrap();
        }
        store
            .upsert_session("cursor:provider", "cursor", None, None, Some("}"), "idle")
            .unwrap();
        for (i, (id, harness)) in [
            ("cursor:legacy", "cursor"),
            ("cursor:legacy", "cursor"),
            ("cursor:current", "grok-build"),
            ("mcp:local", "mcp"),
        ]
        .into_iter()
        .enumerate()
        {
            let variant = format!("录屏回放排查方式 {i}");
            let line = format_compact_line("[PC7K]", &variant, None, None, None);
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "[PC7K]",
                    compact_line: &line,
                    raw_content: &variant,
                    scope: "global",
                    workspace_path: None,
                    source_agent: harness,
                    source_session_id: Some(id),
                    ingest_mode: "passive",
                    importance: 0.75,
                    keywords: &[],
                })
                .unwrap();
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

        let line = format_compact_line(
            "[P7R]",
            "先查证据和日志再改配置",
            Some("排障规范"),
            None,
            None,
        );
        store
            .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                compact_code: "[P7R]",
                compact_line: &line,
                raw_content: "先查证据和日志再改配置",
                scope: "project",
                workspace_path: Some("E:\\Projects\\sample-app"),
                source_agent: "codex",
                source_session_id: Some("codex:s1"),
                ingest_mode: "passive",
                importance: 0.85,
                keywords: &["排障规范".into(), "日志".into()],
            })
            .unwrap();

        let pref_line = format_compact_line(
            "[GP7R]",
            "不确定时先问一句再动手",
            Some("个人偏好/协作"),
            None,
            None,
        );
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
        assert_eq!(
            corpus.companionship.memory_kinds.get("rule").copied(),
            Some(1)
        );
    }

    #[test]
    fn clean_display_snippet_strips_prompt_wrappers_and_picks_diverse_human_samples() {
        assert_eq!(
            clean_display_snippet("<user_query>请继续完成未完成的任务。</user_query>"),
            "请继续完成未完成的任务。"
        );
        assert_eq!(
            clean_display_snippet("<system-reminder data-role=\"addition\">secret</system-reminder>   # Browser comments: ## User Comment 拿不准就直说 "),
            "拿不准就直说"
        );
        assert_eq!(
            clean_display_snippet("Amem-Rust · <user_query></user_query>"),
            "Amem-Rust"
        );

        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store
            .upsert_session(
                "codex:mech",
                "codex",
                Some("E:\\Projects\\ProjA"),
                Some("<user_query>请继续执行任务</user_query>"),
                None,
                "closed",
            )
            .unwrap();
        store
            .upsert_session(
                "codex:taste",
                "codex",
                Some("E:\\Projects\\ProjB"),
                Some(
                    "# Browser comments: ## User Comment 希望系统简单易懂，不接受糊弄人的临时止血",
                ),
                None,
                "closed",
            )
            .unwrap();
        let corpus = store.collect_profile_corpus().unwrap();
        assert_eq!(
            corpus.agents[0].sample_sessions[0].session_id,
            "codex:taste"
        );
        assert!(!corpus.agents[0].sample_sessions[0]
            .mission
            .contains("Browser comments"));
    }
}
