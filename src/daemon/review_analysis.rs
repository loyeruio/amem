//! Local evidence from visible messages and native completion records.
//! Never consume model reasoning, command bodies as prose, or raw patch contents.
use crate::collector::adapters::TranscriptTurn;
use crate::quality::{omit_context, redact};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::LazyLock;

const MAX_EVENTS: usize = 4096;
const MAX_TASKS: usize = 100;
const MAX_EXCERPTS: usize = 5;
const MAX_FILES: usize = 40;
const MAX_CHECKS: usize = 24;

#[derive(Serialize, Clone)]
pub(super) struct Citation {
    turn: usize,
    text: String,
}

#[derive(Serialize, Clone)]
struct FileEdit {
    file: String,
    action: &'static str,
    record: usize,
}
#[derive(Serialize, Clone)]
struct Check {
    command: &'static str,
    status: &'static str,
    passed: Option<u64>,
    failed: Option<u64>,
    record: usize,
}

#[derive(Clone)]
enum Event {
    Change(FileEdit),
    Check(Check),
}

#[derive(Default, Clone)]
pub(super) struct Observations {
    events: VecDeque<(usize, Event)>,
    pub truncated: bool,
    ordinal: usize,
}

fn brief(text: &str, limit: usize) -> String {
    let safe = redact(omit_context(text));
    let mut result = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((cut, _)) = result.char_indices().nth(limit) {
        result.truncate(cut);
        result.push('…');
    }
    result
}

fn file_label(path: &str) -> Option<String> {
    let normalized = path.replace('\\', "/");
    let parts: Vec<_> = normalized.split('/').filter(|p| !p.is_empty()).collect();
    let name = parts.last()?.to_lowercase();
    if name.starts_with(".env")
        || name.ends_with(".key")
        || name.ends_with(".pem")
        || name.contains("credential")
        || name.contains("secret")
        || name == "daemon.token"
    {
        return None;
    }
    let start = parts
        .iter()
        .position(|p| matches!(*p, "src" | "harness" | "docs" | "tests" | "openspec"))
        .unwrap_or_else(|| parts.len().saturating_sub(1));
    Some(brief(&parts[start..].join("/"), 120))
}

// A log reader can print yesterday's green test summary. Require an actual
// matching runner in this command, its exit code, and a compatible result.
static RUNNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?im)(?:^|[;&{}\n]|\|\|)\s*(?:&\s*)?(cargo\s+(?:test|check|build)|npm(?:\.cmd)?\s+(?:--prefix\s+\S+\s+)?(?:test|run\s+(?:build|test))|(?:python(?:3)?\s+-m\s+)?pytest|go\s+test|(?:npx\s+)?vitest|\$bin)(?:\s|$|;)"
).unwrap()
});
static RUST_SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^\s*test result: (ok|FAILED)\. (\d+) passed; (\d+) failed;").unwrap()
});
static PY_SUMMARY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^=+\s+(\d+) passed(?:, \d+ (?:skipped|warnings?))* in [0-9.]+s\s*=+\s*$")
        .unwrap()
});

fn command_check(item: &Value, record: usize) -> Option<Check> {
    let raw = &item["command"];
    let command = if let Some(args) = raw.as_array() {
        let exe = args
            .first()?
            .as_str()?
            .rsplit(['\\', '/'])
            .next()?
            .to_ascii_lowercase();
        if matches!(
            exe.as_str(),
            "sh" | "zsh" | "bash" | "pwsh" | "pwsh.exe" | "powershell.exe" | "cmd.exe"
        ) {
            args.last()?.as_str()?.to_owned()
        } else {
            args.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        }
    } else {
        raw.as_str()?.to_owned()
    };
    // Never consider a script embedded in a heredoc or printed string as a command.
    if command.contains("<<") || command.contains("@'") || command.contains("@\"") {
        return None;
    }
    let runner = RUNNER
        .captures_iter(&command)
        .last()?
        .get(1)?
        .as_str()
        .to_lowercase();
    let output = item["aggregated_output"].as_str().unwrap_or_default();
    // A shell may succeed on the last statement even when an earlier check
    // failed. A read of a different log cannot verify that invocation.
    let lower = command.to_lowercase();
    if ["get-content ", "cat ", "tail ", "echo ", "write-output "]
        .iter()
        .any(|read| lower.contains(read))
        && !(runner == "$bin"
            && lower.contains("get-content ")
            && lower.split("get-content ").skip(1).all(|arg| {
                let file = arg.split_whitespace().next().unwrap_or_default();
                !file.is_empty()
                    && (lower.contains(&format!("> {file}")) || lower.contains(&format!(">{file}")))
            }))
    {
        return None;
    }
    let (label, ok, passed, failed) = if runner == "$bin" || runner == "cargo test" {
        if command.contains("--no-run") && runner != "$bin" {
            return None;
        }
        if runner == "$bin"
            && !(command.contains("cargo test")
                && command.contains("$bin=")
                && command.contains(".exe"))
        {
            return None;
        }
        let (mut p, mut f) = (0u64, 0u64);
        for captures in RUST_SUMMARY.captures_iter(output) {
            p = p.saturating_add(captures[2].parse().ok()?);
            f = f.saturating_add(captures[3].parse().ok()?);
        }
        (
            "Rust",
            p > 0 && f == 0,
            (p > 0 || f > 0).then_some(p),
            (p > 0 || f > 0).then_some(f),
        )
    } else if runner.ends_with("pytest") {
        let count = PY_SUMMARY
            .captures(output)
            .and_then(|c| c[1].parse::<u64>().ok());
        ("pytest", count.is_some_and(|n| n > 0), count, None)
    } else if runner == "cargo check" || runner == "cargo build" {
        (
            if runner.ends_with("check") {
                "cargo check"
            } else {
                "cargo build"
            },
            output
                .lines()
                .any(|line| line.trim_start().starts_with("Finished ") && line.contains("profile")),
            None,
            None,
        )
    } else if runner.ends_with("build") {
        (
            "npm build",
            output.contains("✓ built in") || output.contains("Compiled successfully"),
            None,
            None,
        )
    } else if runner == "go test" {
        (
            "go test",
            output
                .lines()
                .any(|line| line.starts_with("ok  \t") || line.starts_with("ok\t")),
            None,
            None,
        )
    } else {
        (
            "JS",
            output.contains("Tests") && output.contains("passed") && !output.contains("failed"),
            None,
            None,
        )
    };
    let code = item["exit_code"].as_i64();
    let status = match (item["status"].as_str(), code) {
        (Some("failed"), _) | (_, Some(1..)) | (_, Some(..=-1)) => "failed",
        (Some("completed"), Some(0)) if ok => "passed",
        _ if failed.is_some_and(|n| n > 0) => "failed",
        _ => "unknown",
    };
    Some(Check {
        command: label,
        status,
        passed,
        failed,
        record,
    })
}

impl Observations {
    fn add(&mut self, turn: usize, event: Event) {
        if self.events.len() == MAX_EVENTS {
            self.events.pop_front();
            self.truncated = true;
        }
        self.events.push_back((turn, event))
    }

    pub fn observe(&mut self, turn: usize, item: &Value) {
        self.ordinal += 1;
        let number = self.ordinal;
        match item["type"].as_str() {
            Some("FileChange") if item["status"] == "completed" => {
                if let Some(changes) = item["changes"].as_object() {
                    for (path, change) in changes {
                        let action = match change["type"].as_str() {
                            Some("add") => "add",
                            Some("delete") => "delete",
                            Some("update") => "update",
                            _ => continue,
                        };
                        if let Some(file) = file_label(path) {
                            self.add(
                                turn,
                                Event::Change(FileEdit {
                                    file,
                                    action,
                                    record: number,
                                }),
                            )
                        }
                    }
                }
            }
            Some("CommandExecution") => {
                if let Some(check) = command_check(item, number) {
                    self.add(turn, Event::Check(check))
                }
            }
            _ => {}
        }
    }
}

#[derive(Serialize, Default)]
pub(super) struct Task {
    turn: usize,
    at: Option<i64>,
    request: String,
    choices: Vec<Citation>,
    claims: Vec<Citation>,
    gaps: Vec<Citation>,
    result: Option<Citation>,
    files: Vec<FileEdit>,
    checks: Vec<Check>,
    status: &'static str,
    partial: bool,
}

pub(super) static CHOICE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(改为|改成|只在|保留|沿用|默认|只允许|不再|改用|回退|单独|优先|限定|避免|采用|选择了|上限|才会|只有.{1,36}才|决定采用|决定将|限制为|instead of|kept |chose |switched to|limited to|default(?:s|ed)? to|only when|to avoid|we use |I used )"
).unwrap()
});
static CLAIM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(测试.{0,15}通过|验证通过|通过了|通过验收|已通过|编译成功|构建成功|tests? passed|build succeeded|verified that|checks? passed)"
).unwrap()
});
static GAP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(待确认|还没|没有验证|未验证|暂未(?:验证|测试|确认|复测|完成|核实)|未覆盖|未通过|未测试|未实测|没法确认|无法确认|仍需|有待|需要你确认|尚未|未解决|待处理|blocked by|still need|not (?:yet )?(?:tested|verified|covered)|couldn.t verify|remains unresolved|TODO\b)"
).unwrap()
});
pub(super) fn open_question(text: &str) -> bool {
    GAP.is_match(text)
}

fn cite(list: &mut Vec<Citation>, turn: usize, text: &str) {
    if list.iter().any(|c| c.text == text) {
        return;
    }
    if list.len() == MAX_EXCERPTS {
        list.remove(0);
    }
    list.push(Citation {
        turn,
        text: text.to_owned(),
    })
}

// A long final answer often repeats a plan and buries the trade-offs
// mentioned earlier. Keep distinct excerpts in conversation order. Prefer
// explicit conditions and reasons, then spread the remaining slots over turns.
fn record_choice(rows: &mut Vec<Citation>, turn: usize, text: &str) {
    if rows.iter().any(|row| row.text == text)
        || text.contains("接下来")
        || text.contains("下一阶段")
        || text.starts_with("报告中")
        || text.starts_with("这个数字")
    {
        return;
    }
    static REASON: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(为了|以便|原因|因此|避免|否则|只有.{1,36}才|只在|因为|so that|because|to avoid|only when|instead of)"
    ).unwrap()
    });
    static CHANGED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(改用|改为|改成|不再|默认|沿用旧|单独计|已将|已把|switched to|chose |default(?:s|ed)? to)"
    ).unwrap()
    });
    rows.push(Citation {
        turn,
        text: text.to_owned(),
    });
    if rows.len() > MAX_EXCERPTS {
        let weakest = rows
            .iter()
            .enumerate()
            .min_by_key(|(_, row)| {
                let repeat = rows.iter().filter(|r| r.turn == row.turn).count();
                let rank = 4 * i32::from(REASON.is_match(&row.text))
                    + 3 * i32::from(CHANGED.is_match(&row.text))
                    - 2 * (repeat as i32 - 1);
                (rank, row.turn)
            })
            .unwrap()
            .0;
        rows.remove(weakest);
    }
}

fn dialogue(task: &mut Task, turn: &TranscriptTurn) {
    let message = omit_context(&turn.text);
    let mut code = false;
    let mut excerpt = None;
    for line in message.lines().take(160) {
        let line = line.trim();
        if line.starts_with("\u{60}\u{60}\u{60}") {
            code = !code;
            continue;
        }
        if code
            || line.starts_with(['#', '|', '>', '{', '<'])
            || line.contains("://")
            || line.contains("](")
        {
            continue;
        }
        for part in line.split_inclusive(['。', '！', '？', '；']) {
            let text = brief(
                part.trim_start_matches(['-', ' ', '*'])
                    .replace("**", "")
                    .as_str(),
                200,
            );
            if text.chars().count() < 6 || text.contains("[REDACTED]") {
                continue;
            }
            if excerpt.is_none() {
                excerpt = Some(Citation {
                    turn: turn.turn_index,
                    text: text.clone(),
                });
            }
            if GAP.is_match(&text) {
                cite(&mut task.gaps, turn.turn_index, &text)
            } else if CLAIM.is_match(&text) {
                cite(&mut task.claims, turn.turn_index, &text)
            } else if CHOICE.is_match(&text) && !task.request.contains(&text) {
                record_choice(&mut task.choices, turn.turn_index, &text);
            }
        }
    }
    if excerpt.is_some() {
        task.result = excerpt
    }
}

fn finish(task: &mut Task) {
    let last_edit = task.files.last().map_or(0, |f| f.record);
    let after = task.checks.iter().filter(|c| c.record > last_edit);
    let mut latest = std::collections::BTreeMap::new();
    for check in after {
        latest.insert(check.command, check.status);
    }
    task.status = if latest.values().any(|s| *s == "failed") {
        "failed"
    } else if task.partial || latest.values().any(|s| *s == "unknown") {
        "partial"
    } else if latest.is_empty() {
        if task.checks.is_empty() {
            "unverified"
        } else {
            "changed"
        }
    } else {
        "observed"
    };
}

pub(super) struct ReviewPage {
    pub tasks: Vec<Task>,
    pub limited: bool,
    pub total: usize,
    pub through: usize,
    pub older: Option<usize>,
}

pub(super) fn analyze(
    turns: Vec<TranscriptTurn>,
    mut evidence: Observations,
    partial: bool,
    before: Option<usize>,
) -> Option<ReviewPage> {
    // Keep original turn numbers. A client continuation belongs to the same task.
    let turns: Vec<_> = turns
        .into_iter()
        .filter(|turn| {
            turn.role != "user" || !crate::quality::answer_text(&turn.text).trim().is_empty()
        })
        .collect();
    // Anchor on the original user turn so appends don't shift older pages.
    // Never accept a cursor in the middle of a task.
    let end = match before {
        Some(n) => turns
            .iter()
            .position(|t| t.turn_index == n && t.role == "user")?,
        None => turns.len(),
    };
    let total = turns.iter().filter(|t| t.role == "user").count();
    let through = turns[..end].iter().filter(|t| t.role == "user").count();
    let start = turns[..end]
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, turn)| turn.role == "user")
        .nth(MAX_TASKS - 1)
        .map_or(0, |(i, _)| i);
    let older = (through > MAX_TASKS).then(|| turns[start].turn_index);
    let mut tasks = Vec::new();
    let limited = partial || evidence.truncated;
    let mut current = None;
    for turn in turns.into_iter().take(end).skip(start) {
        if turn.role == "user" {
            if let Some(mut task) = current.take() {
                finish(&mut task);
                tasks.push(task)
            }
            current = Some(Task {
                request: brief(&crate::quality::answer_text(&turn.text), 580),
                turn: turn.turn_index,
                at: turn.timestamp,
                partial: partial || evidence.truncated,
                ..Task::default()
            });
        } else if turn.role == "assistant" {
            if let Some(task) = current.as_mut() {
                dialogue(task, &turn)
            }
        }
        while evidence
            .events
            .front()
            .is_some_and(|(index, _)| *index <= turn.turn_index)
        {
            let (index, event) = evidence.events.pop_front().unwrap();
            let Some(task) = current.as_mut().filter(|t| index >= t.turn) else {
                continue;
            };
            match event {
                Event::Change(file) => {
                    if task.files.len() == MAX_FILES {
                        task.files.remove(0);
                        task.partial = true;
                    }
                    task.files.push(file);
                }
                Event::Check(check) => {
                    if task.checks.len() == MAX_CHECKS {
                        task.checks.remove(0);
                        task.partial = true;
                    }
                    task.checks.push(check);
                }
            }
        }
    }
    if let Some(mut task) = current {
        finish(&mut task);
        tasks.push(task)
    }
    tasks.reverse();
    Some(ReviewPage {
        tasks,
        limited,
        total,
        through,
        older,
    })
}
