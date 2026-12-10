use crate::config::CollectorSource;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) const QWEN: &str = "qwen-code";
pub(crate) const IFLOW: &str = "iflow";
pub(crate) const COSTRICT: &str = "costrict";
pub(crate) const CODEBUDDY: &str = "codebuddy";
pub(crate) const KIMI: &str = "kimi-code";
pub(crate) const KIMI_WORK: &str = "kimi-work";
const QODER: &str = "qoder";

pub(crate) fn new_source(adapter: &str) -> bool {
    matches!(adapter, QWEN | IFLOW | COSTRICT | KIMI | KIMI_WORK)
}

pub(crate) fn default_sources() -> Vec<CollectorSource> {
    let absolute = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let mut roots = vec![
        (IFLOW, PathBuf::from("~/.iflow/projects")),
        (COSTRICT, PathBuf::from("~/.costrict/projects")),
        (KIMI, PathBuf::from("~/.kimi/sessions")),
        (KIMI, PathBuf::from("~/.kimi-code/sessions")),
    ];
    let local_qwen = PathBuf::from("~/.qwen");
    let qwen_home = absolute("QWEN_HOME");
    let qwen_runtime = absolute("QWEN_RUNTIME_DIR");
    for home in [Some(local_qwen), qwen_home, qwen_runtime]
        .into_iter()
        .flatten()
    {
        for directory in ["projects", "tmp"] {
            roots.push((QWEN, home.join(directory)));
        }
    }
    for variable in ["KIMI_SHARE_DIR", "KIMI_CODE_HOME"] {
        if let Some(home) = absolute(variable) {
            roots.push((KIMI, home.join("sessions")));
        }
    }
    if let Some(dirs) = directories::BaseDirs::new() {
        let runtime = "daimon-share/daimon/runtime/kimi-code/home/sessions";
        for base in [dirs.config_dir(), dirs.data_local_dir()] {
            for app in ["kimi-desktop", "Kimi Desktop", "Kimi"] {
                roots.push((KIMI_WORK, base.join(app).join(runtime)));
            }
        }
    }
    roots
        .into_iter()
        .map(|(adapter, path)| CollectorSource {
            adapter: adapter.into(),
            path: path.to_string_lossy().into_owned(),
        })
        .collect()
}

pub(super) fn candidate(adapter: &str, root: &Path, path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    if !name.ends_with(".jsonl") {
        return false;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let parts: Vec<_> = relative.iter().collect();
    match adapter {
        QWEN => {
            path == root
                || matches!(parts.as_slice(), [_, chats, _] | [_, _, chats, _] if chats == &"chats")
        }
        IFLOW => name.starts_with("session-") && (path == root || parts.len() == 2),
        COSTRICT | CODEBUDDY => path == root || parts.len() == 2,
        KIMI_WORK => {
            let conversation = match parts.as_slice() {
                [_, conversation, _] | [_, conversation, _, _, _] => conversation.to_str(),
                _ if path == root => super::kimi::session_key(path),
                _ => None,
            };
            conversation.is_some_and(|id| id.starts_with("conv-"))
                && super::kimi::session_key(path).is_some()
        }
        KIMI => {
            name == "wire.jsonl"
                && (path == root
                    || matches!(parts.as_slice(),
            [_, _, _] | [_, _, _, _, _] if super::kimi::session_key(path).is_some()))
        }
        _ => false,
    }
}

pub(super) fn gemini_dialogue(record: &Value) -> Option<(&str, String)> {
    let message = &record["message"];
    let role = match (record["type"].as_str()?, message["role"].as_str()?) {
        ("user", "user") => "user",
        ("assistant", "model" | "assistant") => "assistant",
        _ => return None,
    };
    if role == "user"
        && (matches!(record["provenance"].as_str(), Some("system"))
            || matches!(
                record["subtype"].as_str(),
                Some("notification" | "agent_message" | "agent_mention")
            ))
    {
        return None;
    }
    let text = message["parts"]
        .as_array()?
        .iter()
        .filter_map(|part| {
            if part["thought"] == true
                || part.get("functionCall").is_some()
                || part.get("functionResponse").is_some()
            {
                return None;
            }
            part["text"].as_str()
        })
        .collect::<Vec<_>>()
        .join("\n");
    (!text.trim().is_empty()).then_some((role, text))
}

pub(super) fn uses_parts(adapter: &str, record: &Value) -> bool {
    matches!(adapter, QWEN | QODER | IFLOW) && record["message"]["parts"].is_array()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::adapters::{parse_log_delta, read_transcript, DATED_CURSOR_VERSION};
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;

    #[test]
    fn discovers_only_supported_project_and_kimi_main_logs() {
        let root = Path::new("sessions");
        for (adapter, file) in [
            (QWEN, "project/chats/one.jsonl"),
            (QWEN, "projects/project/chats/one.jsonl"),
            (IFLOW, "project/session-one.jsonl"),
            (COSTRICT, "project/one.jsonl"),
            (CODEBUDDY, "project/one.jsonl"),
            (KIMI, "project/session/wire.jsonl"),
            (KIMI, "project/session_one/agents/main/wire.jsonl"),
            (KIMI_WORK, "workspace/conv-1/agents/main/wire.jsonl"),
        ] {
            assert!(
                candidate(adapter, root, &root.join(file)),
                "{adapter}: {file}"
            );
        }
        for (adapter, file) in [
            (QWEN, "project/debug/one.jsonl"),
            (IFLOW, "project/history.jsonl"),
            (COSTRICT, "project/one/subagents/agent.jsonl"),
            (CODEBUDDY, "project/one/subagents/agent.jsonl"),
            (KIMI, "project/session_one/agents/agent-1/wire.jsonl"),
            (KIMI_WORK, "workspace/ctitle-1/agents/main/wire.jsonl"),
        ] {
            assert!(
                !candidate(adapter, root, &root.join(file)),
                "{adapter}: {file}"
            );
        }
    }

    #[test]
    fn project_logs_keep_their_identity_and_visible_turns() {
        let root = std::env::temp_dir().join(format!("amem-project-logs-{}", ulid::Ulid::new()));
        fs::create_dir(&root).unwrap();
        let path = root.join("source.jsonl");
        for adapter in [QODER, QWEN, IFLOW, COSTRICT, CODEBUDDY] {
            let mut file = File::create(&path).unwrap();
            let modern = matches!(adapter, QODER | QWEN);
            let user = if modern {
                r#"{"role":"user","parts":[{"text":"Check the result"}]}"#
            } else {
                r#"{"role":"user","content":"Check the result"}"#
            };
            let model = if modern {
                r#"{"role":"model","parts":[{"thought":true,"text":"private reasoning"},{"functionCall":{"name":"tool"}},{"text":"The result is ready"}]}"#
            } else {
                r#"{"role":"assistant","content":[{"type":"thinking","text":"private reasoning"},{"type":"text","text":"The result is ready"}]}"#
            };
            writeln!(
                file,
                r#"{{"type":"user","cwd":"/work/project","sessionId":"id","message":{user}}}"#
            )
            .unwrap();
            writeln!(
                file,
                r#"{{"type":"assistant","sessionId":"id","message":{model}}}"#
            )
            .unwrap();
            writeln!(file, r#"{{"type":"user","sessionId":"id","message":{{"role":"user","content":[{{"type":"tool_result","text":"private result"}}]}}}}"#).unwrap();
            drop(file);
            let previous = match adapter {
                QODER => DATED_CURSOR_VERSION + fs::metadata(&path).unwrap().len(),
                CODEBUDDY => fs::metadata(&path).unwrap().len(),
                _ => 0,
            };
            let indexed = parse_log_delta(adapter, &path, previous).unwrap();
            assert_eq!(indexed.reset, matches!(adapter, QODER | CODEBUDDY));
            let id = if adapter == CODEBUDDY { "source" } else { "id" };
            assert_eq!(indexed.session_id, format!("{adapter}:{id}"));
            assert_eq!(indexed.workspace_path.as_deref(), Some("/work/project"));
            assert_eq!(
                indexed.chunks,
                ["Check the result", "The result is ready"],
                "{adapter}"
            );
            let mut file = OpenOptions::new().append(true).open(&path).unwrap();
            writeln!(
                file,
                r#"{{"type":"user","sessionId":"id","message":{user}}}"#
            )
            .unwrap();
            drop(file);
            let appended = parse_log_delta(adapter, &path, indexed.new_offset).unwrap();
            assert_eq!(appended.chunks, ["Check the result"]);
            assert_eq!(
                read_transcript(adapter, &path, &indexed.session_id)
                    .unwrap()
                    .len(),
                3
            );
            assert!(read_transcript(adapter, &path, "codex:id").is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn kimi_restores_split_text_from_both_wire_versions() {
        let root = std::env::temp_dir().join(format!("amem-kimi-{}", ulid::Ulid::new()));
        let modern = root.join("workspace/session_abc/agents/main/wire.jsonl");
        let legacy = root.join("project/legacy/wire.jsonl");
        fs::create_dir_all(modern.parent().unwrap()).unwrap();
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&modern, concat!(
            r#"{"type":"turn.prompt","time":1720000000000,"input":[{"type":"text","text":"Read this"}]}"#, "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"One "}}}"#, "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"think","text":"hidden"}}}"#, "\n",
            r#"{"type":"context.append_loop_event","event":{"type":"content.part","part":{"type":"text","text":"reply"}}}"#, "\n",
        )).unwrap();
        fs::write(&legacy, concat!(
            r#"{"timestamp":1720000000.5,"message":{"type":"TurnBegin","payload":{"user_input":[{"type":"text","text":"Read this"}]}}}"#, "\n",
            r#"{"message":{"type":"ContentPart","payload":{"type":"text","text":"One "}}}"#, "\n",
            r#"{"message":{"type":"ContentPart","payload":{"type":"text","text":"reply"}}}"#, "\n",
            r#"{"message":{"type":"TurnEnd","payload":{}}}"#, "\n",
        )).unwrap();
        for (path, id) in [(&modern, "kimi-code:abc"), (&legacy, "kimi-code:legacy")] {
            let delta = parse_log_delta(KIMI, path, 0).unwrap();
            assert_eq!(delta.session_id, id);
            assert_eq!(delta.mission.as_deref(), Some("Read this"));
            let turns = read_transcript(KIMI, path, id).unwrap();
            assert_eq!(turns[0].timestamp, Some(1720000000));
            assert_eq!(turns[1].text, "One reply");
            assert!(parse_log_delta(KIMI, path, delta.new_offset)
                .unwrap()
                .turns
                .is_empty());
        }
        fs::remove_dir_all(root).unwrap();
    }
}
