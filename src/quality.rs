use regex::Regex;
use std::borrow::Cow;
use std::sync::OnceLock;

/// Project user text only. Never replace the source used for signatures.
/// A continuation after compaction is a client instruction, not a new task.
pub(crate) fn answer_text(mut text: &str) -> Cow<'_, str> {
    const CONTINUE: &str = "Please continue with the conversation based on the summarized context above. Maintain the same level of detail and helpfulness as before the summarization.";
    for _ in 0..8 {
        let body = omit_context(text);
        if let Some(rest) = body.strip_prefix("<conversation_history_summary>") {
            text = rest
                .split_once("</conversation_history_summary>")
                .map_or("", |(_, tail)| tail.trim());
        } else if let Some(rest) = body.strip_prefix("<user_query>") {
            let Some(inner) = rest.strip_suffix("</user_query>") else {
                break;
            };
            if inner.contains("</user_query>") && !inner.trim().starts_with("<user_query>") {
                break;
            }
            text = inner.trim();
        } else if let Some(rest) = body.strip_prefix(CONTINUE) {
            text = rest.trim();
        } else if body == text.trim() {
            break;
        } else {
            text = body;
        }
    }
    const OPEN: &str = "<send_user_message_question_reply>";
    const CLOSE: &str = "</send_user_message_question_reply>";
    let Some(rest) = text.trim().strip_prefix(OPEN) else {
        return Cow::Borrowed(text);
    };
    // Indexed missions may end mid-JSON. Never turn a question or ID into a title.
    let Some(body) = rest.strip_suffix(CLOSE).filter(|s| s.len() <= 128 * 1024) else {
        return Cow::Borrowed("");
    };
    let Ok(items) = serde_json::from_str::<Vec<serde_json::Value>>(body) else {
        return Cow::Borrowed("");
    };
    let answers = items
        .iter()
        .filter_map(|v| v.get("answer")?.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Cow::Owned(redact(&answers).into_owned())
}

// An old index can end mid-envelope. Only strip an unmatched opening
// marker in a title, never in an original transcript or code example.
pub(crate) fn mission_text(text: &str) -> String {
    let answer = answer_text(text);
    if let Some(inner) = answer.trim_start().strip_prefix("<user_query>") {
        if !inner.contains("</user_query>") {
            return inner.trim().to_owned();
        }
    }
    answer.into_owned()
}

pub(crate) fn is_discovery_keyword(keyword: &str) -> bool {
    const GENERIC: &[&str] = &[
        "script",
        "output",
        "error",
        "code",
        "issue",
        "agent",
        "console",
        "tool",
        "id",
        "type",
        "name",
        "status",
        "result",
        "content",
        "timestamp",
        "continue",
        "please",
        "user",
        "task",
        "check",
        "okay",
        "代码",
        "脚本",
        "工具",
        "输出",
        "错误",
        "问题",
        "修复",
        "系统",
        "项目",
        "继续",
        "这个",
        "那个",
        "我们",
        "一下",
        "帮我",
        "看看",
        "用户",
        "下一步",
        "会话记忆",
        "模型提炼",
        "待提炼",
        "session memory",
        "model extraction",
        "pending extraction",
    ];
    let keyword = keyword.trim().trim_matches(['`', '"', '\'']);
    let field_name = keyword.contains('_')
        && keyword
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
    (2..=48).contains(&keyword.chars().take(49).count())
        && keyword.chars().any(char::is_alphabetic)
        && !field_name
        && !keyword.contains(['{', '}', '\\'])
        && !keyword.starts_with('/')
        && !keyword.contains("://")
        && !keyword.contains("[REDACTED]")
        && !GENERIC
            .iter()
            .any(|word| word.eq_ignore_ascii_case(keyword))
}

/// Technical keys remain searchable. Prefer an actual topic for discovery
/// and for graph bridges, even when one log was pasted into a user message.
pub(crate) fn is_topic_keyword(term: &str) -> bool {
    static MECHANICAL: OnceLock<Regex> = OnceLock::new();
    let pattern = MECHANICAL.get_or_init(|| {
        Regex::new(concat!(
            r"(?ix)^(?:https?(?:/\d(?:\.\d)?)?\s*\d{3}|[0-9a-f]{8,}|",
            r"bearer|reasoning|bootstrap|session[-_.]?id|trace[-_.]?id|",
            r"(?:get|post|put|delete|patch)|(?:jsonl?|xlsx?|xml|yaml|html|txt)|",
            r"invocation|tool_call|stdout|stderr|exitcode|request[-_.]?id)$"
        ))
        .expect("keyword noise pattern")
    });
    let term = term.trim();
    is_discovery_keyword(term)
        && !pattern.is_match(term)
        && !term.contains(['=', ':', '<', '>', '(', ')'])
        && !term.starts_with('/')
        && !term.contains("://")
        && !term.chars().any(char::is_control)
        && redact(term) == term
}

/// Map a byte position in `text.to_lowercase()` to the original visible character.
/// A single source character can lowercase to several characters (e.g. İ).
pub(crate) fn source_char_offset(text: &str, lowercase_byte: usize) -> usize {
    let mut end = 0;
    text.chars()
        .take_while(|c| {
            end += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            end <= lowercase_byte
        })
        .count()
}

/// Both inputs are case-folded. Latin words must stand on their own in the source.
pub(crate) fn contains_keyword(text: &str, keyword: &str) -> bool {
    let is_identifier = |ch: char| ch.is_ascii_alphanumeric() || ch == '_';
    text.match_indices(keyword).any(|(start, value)| {
        let left = !value.starts_with(is_identifier) || !text[..start].ends_with(is_identifier);
        let right = !value.ends_with(is_identifier)
            || !text[start + value.len()..].starts_with(is_identifier);
        left && right
    })
}

pub(crate) fn redact(text: &str) -> Cow<'_, str> {
    // A Chinese sentence can touch an ASCII key directly. Unicode word
    // boundaries do not separate them. Only the boundary uses ASCII rules.
    static SECRETS: OnceLock<Regex> = OnceLock::new();
    let pattern = SECRETS
        .get_or_init(|| {
            Regex::new(concat!(
                r#"(?im)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)"#,
                r#"|(?:管理员|用户(?:名)?|账(?:号|户)|帐号|登录名|(?-u:\b)(?:admin|user(?:name)?|login|account))[\t ]*[:：=][\t ]*[a-z0-9_.@-]+[\t ]*/[\t ]*[^\\\s,，。:：;；、"'<>}\]]+"#,
                r#"|(?P<field>"(?:(?:[a-z0-9]+[_-])*(?:api[_-]?key|access[_-]?token|client[_-]?secret|(?:pg)?password|authorization)|密码|口令|密钥)"\s*:\s*)"(?:[^"\\]|\\.)*""#,
                r#"|(?:密码|口令|密钥)[ \t]*(?:[:：=]|(?:是|为)[ \t]*[:：=]?)[ \t]*(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,，。;；"'\\}\]]+)"#,
                r#"|(?-u:\b)(?:sk[-_]|gh[pousr]_|github_pat_|xox[baprs]-)[A-Za-z0-9_-]{16,}(?-u:\b)"#,
                r#"|(?-u:\b)Bearer[ \t]+[A-Za-z0-9._~/+=-]{12,}"#,
                r#"|(?-u:\b)(?:AKIA[0-9A-Z]{16}|LTAI[A-Za-z0-9]{12,24})(?-u:\b)"#,
                r#"|(?-u:\b)eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}(?-u:\b)"#,
                r#"|(?:(?-u:\b)identified[ \t]+by[ \t]+|--(?:password|passwd|passphrase)[ \t]+|(?-u:\b)password[ \t]+is[ \t]+)(?:"(?:""|[^"\r\n])*"|'(?:''|[^'\r\n])*'|[^\s,;，。；}\]]+)"#,
                r#"|(?-u:\b)(?:https?|postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|redis|amqp)://[^:\s/@]*:[^\s/@]+@"#,
                r#"|(?-u:\b)(?:[a-z0-9]+[_-])*(?:api[_-]?key|access[_-]?token|client[_-]?secret|(?:pg)?password|authorization)['"]?[ \t]*[:=][ \t]*(?:Bearer[ \t]+[^\s,;}\]]+|"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;，。；"'}\]]+)"#,
            ))
            .expect("valid credential patterns")
        });
    // Keep JSON property names and string delimiters intact in PI tool messages.
    if !pattern.is_match(text) {
        return Cow::Borrowed(text);
    }
    pattern.replace_all(text, |caps: &regex::Captures<'_>| {
        match caps.name("field") {
            Some(key) => format!(r#"{}"[REDACTED]""#, key.as_str()),
            None => "[REDACTED]".to_owned(),
        }
    })
}

pub(crate) fn omit_context(mut text: &str) -> &str {
    static REMINDER: OnceLock<Regex> = OnceLock::new();
    text = text.trim();
    for (start, end) in [
        ("<environment_context>", "</environment_context>"),
        ("<manually_attached_skills>", "</manually_attached_skills>"),
        ("<system-reminder>", "</system-reminder>"),
    ] {
        let opening = if let Some(remainder) = text.strip_prefix(start) {
            Some(remainder)
        } else if start == "<system-reminder>" && text.starts_with("<system-reminder") {
            REMINDER
                .get_or_init(|| {
                    Regex::new(r#"^<system-reminder\s+(?:[^<>"']|"[^"]*"|'[^']*')*>"#)
                        .expect("valid system-reminder tag pattern")
                })
                .find(text)
                .map(|opening| &text[opening.end()..])
        } else {
            None
        };
        if let Some(wrapped) = opening {
            let Some((_, remainder)) = wrapped.split_once(end) else {
                return "";
            };
            text = remainder.trim();
        }
    }
    text
}

pub(crate) fn is_noise(text: &str) -> bool {
    let text = omit_context(text);
    let text = if text.starts_with("```") && text.ends_with("```") {
        text.split_once('\n')
            .map_or(text, |(_, value)| value.trim_end_matches("```").trim())
    } else {
        text
    };
    if text.is_empty() {
        return true;
    }
    if is_runtime_notice(text) {
        return true;
    }
    let prefix = text
        .chars()
        .take(160)
        .collect::<String>()
        .to_ascii_lowercase();
    if [
        "chunk id:",
        "process exited with code ",
        "original token count:",
        "wall time:",
        "script running with cell id",
        "# agents.md instructions",
        "# claude.md instructions",
    ]
    .iter()
    .any(|marker| prefix.starts_with(marker))
        || (prefix.starts_with("script completed") || prefix.starts_with("script failed"))
            && (prefix.contains("wall time") || prefix.contains("output:"))
        || prefix.starts_with("user: reply with exactly:")
        || prefix.starts_with("reply with exactly:")
        || prefix.starts_with("user: this is a pi harness validation")
        || prefix.starts_with("this is a pi harness validation")
        || is_status_heading_only(text)
        || is_transient_narration(&prefix, text)
        || prefix.starts_with('{')
            && ["\"chunk_id\"", "\"exit_code\"", "\"original_token_count\""]
                .iter()
                .filter(|name| text.contains(**name))
                .count()
                >= 2
    {
        return true;
    }
    if text.chars().take(3001).count() > 3000
        && ([
            "diff --git ",
            "@@ ",
            "traceback (most recent call last):",
            "stack backtrace:",
            "error[e",
        ]
        .iter()
        .any(|marker| prefix.starts_with(marker))
            || prefix.starts_with("error:")
                && text
                    .lines()
                    .filter(|line| line.trim_start().starts_with("at "))
                    .take(5)
                    .count()
                    >= 5)
    {
        return true;
    }
    if text.chars().take(15).count() < 15 {
        let greeting = prefix
            .trim_end_matches(|ch: char| !ch.is_alphanumeric())
            .trim();
        return matches!(
            greeting,
            "嗨" | "你好"
                | "您好"
                | "好的"
                | "谢谢"
                | "收到"
                | "明白了"
                | "可以"
                | "没问题"
                | "hello"
                | "hi"
                | "ok"
                | "okay"
                | "thanks"
                | "thank you"
                | "ok thanks"
        );
    }
    false
}

pub(crate) fn session_digest(text: &str) -> Option<String> {
    static METADATA: OnceLock<Regex> = OnceLock::new();
    let text = METADATA
        .get_or_init(|| {
            Regex::new(concat!(
                r"(?is)<environment_context>.*?(?:</environment_context>|\z)",
                r"|<system-reminder>.*?(?:</system-reminder>|\z)",
                r"|<manually_attached_skills>.*?(?:</manually_attached_skills>|\z)",
                r"|<teammate-message\b[^>]*>.*?(?:</teammate-message>|\z)",
            ))
            .expect("valid session metadata patterns")
        })
        .replace_all(text, "");
    let text = text.trim();
    let cleaned;
    let text = if text.lines().any(is_runtime_notice) {
        cleaned = text
            .split_inclusive('\n')
            .filter(|line| !is_runtime_notice(line))
            .collect::<String>();
        cleaned.trim()
    } else {
        text
    };
    let lower = text
        .chars()
        .take(160)
        .collect::<String>()
        .to_ascii_lowercase();
    if is_noise(text)
        || [
            "本轮已中止",
            "当前缺少登录授权",
            "interrupted by user",
            "tool does not exist",
            "error: tool ",
            "[request interrupted by user]",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        || (lower.starts_with("tool ")
            && lower
                .lines()
                .next()
                .is_some_and(|line| line.contains(" does not exist")))
    {
        return None;
    }
    Some(redact(text).into_owned())
}

fn is_runtime_notice(text: &str) -> bool {
    static NOTICE: OnceLock<Regex> = OnceLock::new();
    let text = text.trim().trim_end_matches(['.', '。']);
    text.len() <= 120
        && NOTICE
            .get_or_init(|| {
                Regex::new(concat!(
            r"(?i)\A(?:max turns(?: \([0-9]+\))? exceeded",
            r"|authentication required\. please use /login command to sign in to your account)\z",
        )).expect("valid runtime notice patterns")
            })
            .is_match(text)
}

pub(crate) fn history_turns(text: &str) -> impl Iterator<Item = &str> {
    static TURN_BOUNDARY: OnceLock<Regex> = OnceLock::new();
    TURN_BOUNDARY
        .get_or_init(|| {
            Regex::new(r"(?:\A|\n\n)(?:用户|助手)\r?\n").expect("valid turn boundaries")
        })
        .split(text)
        .map(omit_context)
        .filter(|turn| !turn.is_empty())
}

/// Only an explicit progress acknowledgement can bridge two indexed turns.
/// Ingestion still uses its original noise policy.
pub(crate) fn is_lookup_progress(text: &str) -> bool {
    let text = text.trim();
    let prefix = text
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    !text.ends_with(['?', '？'])
        && (is_transient_narration(&prefix, text)
            || (text.chars().take(161).count() <= 160
                && ["我先查", "我先看", "我先核对", "I'll check"]
                    .iter()
                    .any(|s| text.starts_with(s))))
}

fn is_transient_narration(prefix: &str, text: &str) -> bool {
    if text.chars().take(181).count() > 180 {
        return false;
    }
    [
        "now let me ",
        "let me check",
        "let me verify",
        "let me inspect",
        "let me read",
        "let me look",
        "let me clean up",
        "hmm, ",
        "临时脚本已清理",
        "让我把",
        "让我检查",
        "让我先看",
    ]
    .iter()
    .any(|p| prefix.starts_with(p))
}

fn is_status_heading_only(text: &str) -> bool {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() || lines.len() > 3 {
        return false;
    }
    lines.iter().all(|line| {
        line.starts_with("**")
            && line.ends_with("**")
            && line.len() > 4
            && line.chars().count() <= 80
            && !line[2..line.len() - 2].contains("**")
    })
}

#[cfg(test)]
mod tests {
    use super::{history_turns, is_noise, omit_context, redact, session_digest};

    #[test]
    fn omits_leading_system_reminders_with_attributes() {
        assert_eq!(
            omit_context(" <system-reminder data-role=\"agent\" title='x > y'>metadata</system-reminder>\nWorkBuddy session "),
            "WorkBuddy session"
        );
        assert_eq!(
            omit_context("<system-reminder data-role=\"agent\">metadata"),
            ""
        );
        let embedded = "Compare <system-reminder data-role=\"agent\">this</system-reminder>";
        assert_eq!(omit_context(embedded), embedded);
        assert_eq!(
            omit_context("<system-reminder-example>content"),
            "<system-reminder-example>content"
        );
    }

    #[test]
    fn suppresses_runtime_notices_without_losing_contextual_failures() {
        let runtime_notices = [
            "Max turns (20) exceeded",
            "MAX TURNS EXCEEDED.",
            "Authentication required. Please use /login command to sign in to your account",
        ];
        for notice in runtime_notices {
            assert!(is_noise(notice));
            assert!(session_digest(notice).is_none());
        }
        let diagnosis = "提炼接口返回 HTTP 401，已确认原因是 API 凭据失效。";
        let progress = "完成了数据抽查，下一步更换凭据后复测。";
        let mixed = format!(
            "{}\r\n{diagnosis}\r\n{}\r\n{progress}",
            runtime_notices[0], runtime_notices[2]
        );
        assert!(!is_noise(&mixed));
        assert_eq!(
            session_digest(&mixed).as_deref(),
            Some(format!("{diagnosis}\r\n{progress}").as_str())
        );
        assert!(session_digest(&runtime_notices.join("\n")).is_none());
        assert_eq!(session_digest("HTTP 401").as_deref(), Some("HTTP 401"));
        let discussion = "Max turns (20) exceeded when the pagination cursor repeated; fixed cursor advancement.";
        assert_eq!(session_digest(discussion).as_deref(), Some(discussion));
    }

    #[test]
    fn filters_wrappers_but_preserves_technical_discussion() {
        assert!(is_noise(
            r#"{"chunk_id":"fixture","exit_code":1,"output":"fixture"}"#
        ));
        assert!(is_noise(
            "Script completed\nWall time: 3 seconds\nOutput: opaque"
        ));
        assert!(is_noise("你好！"));
        assert!(is_noise(
            "**Inspecting renderer behavior**\n**Configuring 3D graph controls**"
        ));
        assert!(is_noise("User: Reply with exactly: PI_AMEM_OK"));
        assert!(!is_noise(
            "**架构决定**：服务只存轻索引数据库，Wiki 文件留在用户本机目录。"
        ));

        assert!(!is_noise("修复了对 exit_code 字段的解析错误。"));
        assert!(!is_noise(
            "<environment_context>metadata</environment_context>\n真实结果"
        ));
        assert!(!is_noise("HTTP 401"));
        let turns: Vec<_> =
            history_turns("用户\n正常问题\n\n助手\nScript completed Wall time: 5s").collect();
        assert_eq!(turns.len(), 2);
        assert!(!is_noise(turns[0]));
        assert!(is_noise(turns[1]));
    }

    #[test]
    fn redacts_credentials_without_leaking_the_assigned_bearer() {
        let raw = "Authorization: Bearer fixture_token_123456789\n\"DEPLOY_API_KEY\": \"fixture1234567890\"\nPASSWORD=example\nsk-abcdABCD1234567890\n-----BEGIN RSA PRIVATE KEY-----\nfixture-private\n-----END RSA PRIVATE KEY-----\nHTTPS remains";
        let cleaned = redact(raw);
        assert_eq!(cleaned.matches("[REDACTED]").count(), 5);
        for confidential in [
            "fixture_token",
            "fixture123456",
            "example",
            "abcdABCD",
            "fixture-private",
        ] {
            assert!(!cleaned.contains(confidential));
        }
        assert!(cleaned.contains("HTTPS remains"));
    }

    #[test]
    fn credentials_in_tool_data_keep_the_structure_and_normal_paths() {
        let payload = serde_json::json!({
            "password": "with \" space",
            "nested": [{"api_key":"fixture123", "口令":"临时凭证"}],
            "message":"用户：demo/hidden，目录 src/views，密码：example",
            "text": "password=sample",
            "index": 4
        });
        let cleaned = redact(&payload.to_string()).into_owned();
        let parsed: serde_json::Value = serde_json::from_str(&cleaned).unwrap();
        assert_eq!(parsed["index"], 4);
        assert_eq!(parsed["text"], "[REDACTED]");
        assert_eq!(parsed["message"], "[REDACTED]，目录 src/views，[REDACTED]");
        assert_eq!(parsed["nested"][0]["api_key"], "[REDACTED]");
        assert_eq!(parsed["nested"][0]["口令"], "[REDACTED]");
        assert_eq!(parsed["password"], "[REDACTED]");
        assert_eq!(
            redact("查看 src/views 的登录页，密码输入框"),
            "查看 src/views 的登录页，密码输入框"
        );
    }

    #[test]
    fn redacts_cloud_keys_jwt_and_db_urls() {
        let token = [
            "eyJhbGciOiJIUzI1NiJ9",
            "eyJzdWIiOiIxMjM0NTY3ODkwIn0",
            "dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        ]
        .join(".");
        let sample = format!("aws AKIAIOSFODNN7EXAMPLE aliyun LTAI5tAbCdEfGhIjKlMn db postgres://admin:s3cr3t@10.0.0.5:5432/prod jwt {token}");
        let cleaned = redact(&sample);
        assert!(!cleaned.contains("AKIAIOSFODNN7EXAMPLE"));
        assert!(!cleaned.contains("LTAI5tAbCdEfGhIjKlMn"));
        assert!(!cleaned.contains("s3cr3t"));
        assert!(!cleaned.contains("eyJhbGciOiJIUzI1NiJ9"));
    }
}

#[cfg(test)]
mod confirmation_tests {
    use super::{answer_text, is_topic_keyword};

    #[test]
    fn distinguish_topics_from_transport_keys() {
        for term in [
            "Bearer",
            "HTTP 200",
            "reasoning",
            "sessionId",
            "trace_id",
            "bootstrap",
        ] {
            assert!(!is_topic_keyword(term), "{term}");
        }
        for term in ["HTTP/2", "记忆迁移", "工作审阅", "Codex", "多跳召回"] {
            assert!(is_topic_keyword(term), "{term}");
        }
    }

    #[test]
    fn projects_answers_without_prompts_ids_or_partial_json() {
        let reply = r#"<send_user_message_question_reply>
[{"questionItemId":"call_id","question":"wrong","answer":"删掉重复的"},{"answer":"保留原文"}]
</send_user_message_question_reply>"#;
        assert_eq!(answer_text(reply), "删掉重复的\n保留原文");
        assert_eq!(answer_text(&reply[..50]), "");
        assert_eq!(
            answer_text("示例 <send_user_message_question_reply>"),
            "示例 <send_user_message_question_reply>"
        );
        let secret = reply.replace("保留原文", "password=hidden");
        assert!(!answer_text(&secret).contains("hidden"));
    }
}

#[cfg(test)]
mod request_projection {
    use super::answer_text;
    #[test]
    fn retains_authored_text_and_literal_examples() {
        let auto = "Please continue with the conversation based on the summarized context above. Maintain the same level of detail and helpfulness as before the summarization.";
        assert_eq!(answer_text(auto), "");
        assert_eq!(answer_text(&format!("<conversation_history_summary>old</conversation_history_summary>{auto}<system-reminder>ignore</system-reminder><user_query>Card 7B也完成了？</user_query>")), "Card 7B也完成了？");
        let example = "<user_query>demo</user_query> is a tag";
        assert_eq!(answer_text(example), example);
        assert_eq!(answer_text("<user_query><send_user_message_question_reply>[{\"answer\":\"收到\"}]</send_user_message_question_reply></user_query>"), "收到");
    }
}
