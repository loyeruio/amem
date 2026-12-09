pub(crate) const EXTRACTED_EVIDENCE_MARKER: &str = "\n\n来源摘录\n";

pub(crate) fn workspace_is_known(workspace: Option<&str>) -> bool {
    workspace.is_some_and(|path| !path.trim().is_empty())
}

pub(crate) fn specific_to_scene(text: &str) -> bool {
    const LIMITS: &[&str] = &[
        "本次仅",
        "本次只",
        "本轮仅",
        "本轮只",
        "这次先",
        "这轮先",
        "这次只",
        "这轮只",
        "本次先",
        "本轮先",
        "本次暂",
        "本轮暂",
        "仅本次",
        "仅限本轮",
        "仅限本次",
        "只这一次",
        "仅此次",
        "仅用于本次",
        "仅在本次",
        "本次验证用",
        "临时绕过",
        "临时方案",
        "模拟接口验证",
        "模拟接口已",
        "只用模拟",
        "本次演示",
        "这次演示",
        "仅限演示",
        "未接真实接口",
        "中断现场",
        "only for this run",
        "only for this task",
        "for this run only",
        "for this task only",
        "temporary workaround",
        "mock-only",
        "this test run only",
        "for this demo only",
    ];
    let folded = text.to_ascii_lowercase();
    LIMITS.iter().any(|marker| folded.contains(marker))
}

pub(crate) fn older_note_is_session_local(
    scope: &str,
    line: &str,
    raw_evidence: Option<&str>,
    has_session: bool,
) -> bool {
    has_session
        && raw_evidence.is_some_and(|raw| {
            scope == "global"
                || (scope == "project" && (specific_to_scene(line) || specific_to_scene(raw)))
        })
}

pub(crate) fn mark_session_scope(code_or_line: &mut String) {
    if code_or_line.starts_with("[P") || code_or_line.starts_with("[G") {
        code_or_line.replace_range(1..2, "S");
    }
}
