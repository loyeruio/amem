use super::server::AppState;
use crate::collector::memory_gate::fact_text;
use crate::config::now_ts;
use crate::protocol::types::{
    ContinuationChoice, ContinuationContext, DuplexRecallOutcome, DuplexRecallResponse, MemoryHit,
    RecallRequest, RecallTrace, SessionSummary,
};
use crate::quality::{is_noise, redact};
use crate::storage::project_identity::ProjectScope;
use anyhow::Result;
use std::collections::HashSet;
use std::time::Instant;

const HISTORY_WINDOW: i64 = 30 * 86_400;
const COMPETING_WINDOW: i64 = 86_400;
const MAX_CHOICES: usize = 3;

pub(super) fn seeks_later_evidence(text: &str) -> bool {
    let query = text.to_ascii_lowercase();
    [
        "最新进展",
        "后续进展",
        "有没有后续",
        "有没有解决",
        "后来解决",
        "后来怎样",
        "现在到哪一步",
        "现在进展到哪",
        "目前到哪一步",
        "做到哪一步",
        "做到哪里了",
        "what happened next",
        "latest update",
    ]
    .iter()
    .any(|part| query.contains(part))
}

pub(super) fn bare_reference(text: &str) -> bool {
    let text = folded(text);
    let first_clause = text
        .split(['，', ',', '。', '?', '？'])
        .next()
        .unwrap_or_default()
        .trim();
    let suffix = text[first_clause.len()..]
        .trim_matches(|ch: char| ch.is_whitespace() || "，,。?？".contains(ch))
        .replace("哪儿", "哪");
    if matches!(
        suffix.as_str(),
        "" | "先告诉我做到哪了"
            | "先说做到哪了"
            | "先说说做到哪了"
            | "做到哪了"
            | "咱们做到哪了"
            | "记得做到哪了吗"
    ) {
        let clause = first_clause.trim_start_matches(
            ["帮我", "咱们", "我们"]
                .into_iter()
                .find(|prefix| first_clause.starts_with(*prefix))
                .unwrap_or(""),
        );
        for subject in [
            "上回那件事",
            "上次那件事",
            "之前那件事",
            "上回的事",
            "上次的事",
        ] {
            if ["接着来", "接着弄", "接着做", "继续", "继续做", "接着处理"]
                .iter()
                .any(|verb| {
                    clause.strip_prefix(subject) == Some(*verb)
                        || clause.strip_prefix(*verb) == Some(subject)
                })
            {
                return true;
            }
        }
    }
    matches!(
        text.as_str(),
        "接着弄上次那件事"
            | "接着做上次那件事"
            | "接着上次那件事"
            | "继续上次那件事"
            | "继续弄上次那件事"
            | "接着上次的事"
            | "接着做上次的事"
            | "继续上次的事"
            | "继续上次"
            | "上次那件事接着弄"
            | "我们接着弄上次那件事"
            | "咱们接着弄上次那件事"
            | "帮我接着弄上次那件事"
            | "pick up where we left off"
            | "continue where we left off"
    )
}

pub(super) fn selected_choice<'a>(
    text: &str,
    choices: &'a [ContinuationChoice],
) -> Option<&'a ContinuationChoice> {
    if choices.is_empty() {
        return None;
    }
    let text = folded(text);
    let selection = text
        .strip_prefix('就')
        .unwrap_or(&text)
        .trim()
        .trim_start_matches('选')
        .trim();
    let index = match selection {
        "1" | "一" | "第一个" | "第一项" | "第一条" => Some(0),
        "2" | "二" | "第二个" | "第二项" | "第二条" => Some(1),
        "3" | "三" | "第三个" | "第三项" | "第三条" => Some(2),
        _ => None,
    };
    if let Some(index) = index {
        return choices.get(index);
    }
    let selection = [
        "的那件事",
        "那件事",
        "的那个",
        "那个",
        "那条",
        "那项",
        "这一项",
    ]
    .iter()
    .find_map(|suffix| selection.strip_suffix(suffix))
    .unwrap_or(selection)
    .trim();
    if selection.chars().count() < 2 || selection.chars().count() > 60 {
        return None;
    }
    let mut matches = choices.iter().filter(|choice| {
        choice
            .project
            .as_deref()
            .is_some_and(|project| folded(project) == selection)
            || (selection.chars().count() >= 4 && folded(&choice.label).contains(selection))
    });
    let found = matches.next()?;
    matches.next().is_none().then_some(found)
}

pub(super) fn recall(
    state: &AppState,
    req: &RecallRequest,
    trace_id: String,
) -> Result<Option<DuplexRecallOutcome>> {
    let started = Instant::now();
    let now = now_ts();
    let bare = bare_reference(&req.query);
    let workspace = req
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty());
    let scope = state.store.projects.scope(workspace);
    let pending = req
        .session_id
        .as_deref()
        .map(|session| {
            state
                .telemetry
                .continuation_choices(&req.source_agent, session)
        })
        .unwrap_or_default();
    let (context, memory_hits) = if let Some(selected) = selected_choice(&req.query, &pending) {
        let session = state
            .store
            .get_session_detail(&selected.session_id)?
            .map(|detail| detail.session);
        match session.filter(|session| {
            eligible(session, now, req.session_id.as_deref())
                && matches_workspace(&scope, session.workspace_path.as_deref())
        }) {
            Some(session) => resume(state, session, now, req.top_k, &scope)?,
            None => (missing(&req.query), Vec::new()),
        }
    } else if bare {
        let candidates = shortlist(
            state
                .store
                .list_sessions(workspace, req.session_id.as_deref(), 80)?,
            now,
            req.session_id.as_deref(),
        );
        match candidates.as_slice() {
            [] => (missing(&req.query), Vec::new()),
            [session] => resume(state, session.clone(), now, req.top_k, &scope)?,
            many => {
                let choices: Vec<_> = many.iter().map(choice).collect();
                let question = question(&req.query, &choices);
                (
                    ContinuationContext::Clarify { question, choices },
                    Vec::new(),
                )
            }
        }
    } else {
        return Ok(None);
    };
    let latency_ms = started.elapsed().as_millis() as u64;
    let trace = RecallTrace {
        trace_id,
        created_at: now,
        query: req.query.clone(),
        source_agent: req.source_agent.clone(),
        session_id: req.session_id.clone(),
        workspace_path: req.workspace_path.clone(),
        latency_ms,
        degraded_mode: false,
        seeds: Vec::new(),
        waves: Vec::new(),
        rerank: Vec::new(),
        memory_hits: memory_hits.clone(),
        wiki_hits: Vec::new(),
        continuity_sessions: Vec::new(),
        continuation: Some(context.clone()),
    };
    Ok(Some(DuplexRecallOutcome {
        response: DuplexRecallResponse {
            decision: None,
            session_excerpts: Vec::new(),
            progress_tail: None,
            memory_hits,
            wiki_hits: Vec::new(),
            peer_sessions: Vec::new(),
            continuity_sessions: Vec::new(),
            project_activity: None,
            continuation: Some(context),
            latency_ms,
            degraded_mode: false,
        },
        trace,
    }))
}

fn matches_workspace(scope: &ProjectScope, path: Option<&str>) -> bool {
    scope.allows_path(path)
}

fn resume(
    state: &AppState,
    mut session: SessionSummary,
    now: i64,
    top_k: usize,
    scope: &ProjectScope,
) -> Result<(ContinuationContext, Vec<MemoryHit>)> {
    let mut evidence = Vec::new();
    let limit = top_k.min(3);
    if limit > 0 {
        for mut hit in state
            .store
            .continuation_evidence(&session.session_id, now)?
        {
            if hit.scope == "project" && !matches_workspace(scope, hit.workspace_path.as_deref()) {
                continue;
            }
            let value = fact_text(&hit.compact_line);
            if is_noise(value) || value.trim_start().starts_with('<') {
                continue;
            }
            hit.compact_line = excerpt(&hit.compact_line, 450);
            evidence.push(hit);
            if evidence.len() == limit {
                break;
            }
        }
    }
    state.store.exclude_changed_targets(&mut evidence)?;
    session.mission = excerpt(task_mission(&session.mission), 440);
    session.rolling_digest = excerpt(recorded_progress(&session.rolling_digest), 620);
    Ok((ContinuationContext::Resume { session }, evidence))
}

fn shortlist(
    sessions: Vec<SessionSummary>,
    now: i64,
    current: Option<&str>,
) -> Vec<SessionSummary> {
    let mut seen = HashSet::new();
    let mut choices = Vec::new();
    for session in sessions
        .into_iter()
        .filter(|session| eligible(session, now, current))
    {
        if choices.first().is_some_and(|first: &SessionSummary| {
            first.last_active_at - session.last_active_at > COMPETING_WINDOW
        }) {
            break;
        }
        let workspace = session
            .workspace_path
            .as_deref()
            .unwrap_or("")
            .replace('\\', "/");
        if seen.insert((
            folded(workspace.trim_end_matches('/')),
            folded(&session.mission),
        )) {
            choices.push(session);
            if choices.len() == MAX_CHOICES {
                break;
            }
        }
    }
    choices
}

fn eligible(session: &SessionSummary, now: i64, current: Option<&str>) -> bool {
    let mission = session.mission.trim();
    let progress = recorded_progress(&session.rolling_digest).trim();
    let lower = mission.to_ascii_lowercase();
    (now - HISTORY_WINDOW..=now).contains(&session.last_active_at)
        && current.is_none_or(|id| !session.session_id.ends_with(id))
        && mission.chars().take(5).count() == 5
        && !(mission.is_ascii() && !mission.contains(char::is_whitespace))
        && progress.chars().take(8).count() == 8
        && ![
            "只回复",
            "连通性验收",
            "连通性测试",
            "reply with exactly",
            "amem-codex-integration",
        ]
        .iter()
        .any(|noise| lower.contains(noise))
        && !["<", "# files mentioned by the user"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        && !bare_reference(mission)
        && !is_noise(mission)
        && (!task_mission(mission).is_empty() || !progress.starts_with('<'))
        && !is_noise(progress)
}

pub(super) fn recorded_progress(text: &str) -> &str {
    if text.trim_start().starts_with("User: ") {
        return text
            .rsplit_once("\n\nAssistant: ")
            .map_or("", |(_, progress)| progress);
    }
    text
}

fn folded(text: &str) -> String {
    text.trim()
        .trim_end_matches(['。', '？', '?', '！', '!', '，', ','])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn choice(session: &SessionSummary) -> ContinuationChoice {
    let mission = session.mission.trim();
    let project = session
        .workspace_path
        .as_deref()
        .and_then(|path| {
            path.trim_end_matches(['\\', '/'])
                .rsplit(['\\', '/'])
                .next()
        })
        .filter(|name| !name.is_empty())
        .or_else(|| mentioned_project(mission))
        .map(|name| excerpt(name, 32));
    let path_line = mission
        .lines()
        .next()
        .unwrap_or_default()
        .trim_matches(['"', '`']);
    let standalone_path = path_line.as_bytes().get(1) == Some(&b':')
        && path_line.contains(['/', '\\'])
        && [".md", ".txt", ".json", ".yaml", ".pdf"]
            .iter()
            .any(|ext| path_line.ends_with(ext));
    let topic = if standalone_path {
        path_line.rsplit(['\\', '/']).next().unwrap_or(path_line)
    } else if mission.starts_with('"') {
        let filename = mission
            .trim_start_matches('"')
            .split('"')
            .next()
            .and_then(|file| file.rsplit(['\\', '/']).next())
            .unwrap_or(mission);
        let stem = filename.strip_suffix(".md").unwrap_or(filename);
        let stem = stem
            .rsplit_once('-')
            .filter(|(_, tail)| tail.len() == 8 && tail.bytes().all(|byte| byte.is_ascii_digit()))
            .map_or(stem, |(name, _)| name);
        project
            .as_deref()
            .and_then(|project| stem.strip_prefix(project))
            .map_or(stem, |name| name.trim_start_matches('-'))
    } else if mission.starts_with("TRAE 自带会话摘要") {
        session
            .rolling_digest
            .split_once("目标")
            .and_then(|(_, text)| text.split_once("操作"))
            .map_or(mission, |(goal, _)| {
                goal.trim().trim_start_matches("用户需要一份")
            })
    } else {
        let action = task_mission(mission);
        if action.is_empty() {
            recorded_progress(&session.rolling_digest)
        } else {
            action
        }
    };
    let label = topic
        .split('`')
        .enumerate()
        .map(|(index, part)| {
            if index % 2 == 1 && (part.contains('\\') || part.starts_with('/')) {
                part.rsplit(['/', '\\']).next().unwrap_or(part)
            } else {
                part
            }
        })
        .collect::<String>()
        .replace("**", "");
    ContinuationChoice {
        session_id: session.session_id.clone(),
        agent: session.agent_product.clone(),
        project,
        label: excerpt(&label, 44).replace(['？', '?', '「', '」'], " "),
        last_recorded_at: session.last_active_at,
    }
}

pub(super) fn task_mission(text: &str) -> &str {
    let text = text.trim();
    let normalized = text.to_ascii_lowercase();
    if ![
        "你在 windows",
        "你在 linux",
        "you are working on windows",
        "environment:",
        "当前工作目录",
        "系统时间",
        "system time:",
        "working directory:",
    ]
    .iter()
    .any(|prefix| normalized.starts_with(prefix))
    {
        return text;
    }
    for marker in ["任务：", "任务:", "你的任务是", "\nTask:", "\nRequest:"] {
        if let Some((_, task)) = text.split_once(marker) {
            return task
                .split_once(" ## ")
                .map_or(task, |(task, _)| task)
                .trim();
        }
    }
    text.lines()
        .skip(1)
        .map(str::trim)
        .find(|line| {
            ["请", "帮我", "需要", "本次", "please "]
                .iter()
                .any(|prefix| line.starts_with(prefix))
        })
        .unwrap_or_default()
}

fn mentioned_project(mission: &str) -> Option<&str> {
    [
        mission
            .split_once("for the ")
            .and_then(|(_, rest)| rest.split_once(" project")),
        mission
            .split_once("当前")
            .and_then(|(_, rest)| rest.split_once("项目")),
    ]
    .into_iter()
    .flatten()
    .map(|(name, _)| name.trim())
    .find(|name| {
        (2..=32).contains(&name.len())
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    })
}

fn excerpt(value: &str, len: usize) -> String {
    redact(value)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(len)
        .collect()
}

fn question(query: &str, choices: &[ContinuationChoice]) -> String {
    let labels: Vec<_> = choices
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let suffix = if choices
                .iter()
                .filter(|other| other.label == item.label && other.project == item.project)
                .count()
                > 1
            {
                format!("（{} 会话）", item.agent)
            } else {
                String::new()
            };
            match &item.project {
                Some(project) => format!("{}. {project} 的「{}」{suffix}", index + 1, item.label),
                None => format!("{}. 「{}」{suffix}", index + 1, item.label),
            }
        })
        .collect();
    if query.is_ascii() {
        format!("Which should we continue: {}?", labels.join(" or "))
    } else {
        format!("你想接着做 {}？", labels.join("，还是 "))
    }
}

fn missing(query: &str) -> ContinuationContext {
    let question = if query.is_ascii() {
        "Can you give me one keyword for the task you want to continue?"
    } else {
        "你能给我一个和上次那件事有关的关键词吗？"
    };
    ContinuationContext::Missing {
        question: question.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversational_references_allow_a_status_question_but_not_a_new_subject() {
        assert!(bare_reference("上回那件事接着来，先告诉我做到哪了"));
        assert!(bare_reference("上回那件事接着来，先说做到哪儿了"));
        assert!(bare_reference("帮我接着处理之前那件事"));
        assert!(!bare_reference("上回那件事接着来修 Redis"));
        assert!(!bare_reference("上回那件事接着来，先查 TokenOps"));
        let prior = choice(&session(
            "test",
            Some("E:/Ledger"),
            "E:\\Ledger\\docs\\repair-plan.md\n方案更新了，继续评审。",
            1,
        ));
        assert_eq!(prior.label, "repair-plan.md");
    }

    fn session(id: &str, project: Option<&str>, task: &str, time: i64) -> SessionSummary {
        SessionSummary {
            session_id: id.into(),
            agent_product: "codex".into(),
            workspace_path: project.map(str::to_owned),
            mission: task.into(),
            rolling_digest: "已核对已有记录，下一步确认剩余事项。".into(),
            status: "closed".into(),
            last_active_at: time,
        }
    }

    #[test]
    fn cross_project_shortlist_uses_recorded_tasks_not_cwd() {
        let now = 1_800_000_000;
        let tokenops = session(
            "tokenops",
            Some("E:/TokenOps"),
            "调用记录的留存复核",
            now - 6 * 86_400,
        );
        let amem = session(
            "amem",
            Some("E:/Amem-Rust"),
            "核对共享记忆的部署状态",
            now - 6 * 86_400 - 300,
        );
        let sample = session("sample", None, "接着弄上次那件事", now - 500);
        let choices = shortlist(vec![sample, tokenops.clone(), amem.clone()], now, None);
        assert_eq!(choices.len(), 2);
        let options: Vec<_> = choices.iter().map(choice).collect();
        assert_eq!(
            selected_choice("就 TokenOps 那条", &options)
                .unwrap()
                .session_id,
            tokenops.session_id
        );
        assert_eq!(
            selected_choice("第二个", &options).unwrap().session_id,
            amem.session_id
        );
        assert!(selected_choice("继续聊另一个主题", &options).is_none());
        assert_eq!(
            question("接着弄上次那件事", &options).matches('？').count(),
            1
        );
    }

    #[test]
    fn template_sessions_offer_distinct_tasks_and_select_by_filename() {
        let path = Some("E:/TokenOps");
        let options = [
            choice(&session("first", path, "你在 Windows 上工作，仓库根 TokenOps。任务：**新增** `E:\\TokenOps\\docs\\H5-失败面.md`。", 100)),
            choice(&session("second", path, "你在 Windows 上工作，仓库根 TokenOps。任务：**新增** `E:\\TokenOps\\docs\\H7-契约与渲染面.md`。", 100)),
        ];
        assert_eq!(options[0].label, "新增 H5-失败面.md。");
        assert_eq!(options[1].label, "新增 H7-契约与渲染面.md。");
        assert_eq!(
            selected_choice("H7-契约与渲染面.md", &options)
                .unwrap()
                .session_id,
            "second"
        );
        assert_eq!(
            question("接着弄上次那件事", &options).matches('？').count(),
            1
        );
    }
}
