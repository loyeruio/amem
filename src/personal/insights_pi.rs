use super::workspace::{self, Workspace};
use crate::config::{data_dir, expand_tilde, AppConfig};
use crate::embedding::openai_compat::{record_model_usage, remaining_input_budget, reserve_model_request, LlmClient};
use crate::mcp::stdio_server::{dispatch_tool, tool_definitions};
use crate::protocol::http_client::DaemonClient;
use crate::quality::redact;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pi-runtime.mjs"));
const RESEARCH_TIMEOUT: Duration = Duration::from_secs(360);
pub(super) const TOOL_BUDGET: usize = 9;
pub(super) const SYNTHESIS_TOOL_BUDGET: usize = 18;
pub(super) const RESPONSE_BUDGET: usize = 28_000;
const TOOLS: &[&str] = &[
    "memory_profile", "memory_recall", "memory_read_wiki", "session_search", "session_peek", "session_read",
];

pub(super) struct Research {
    client: DaemonClient,
    script: PathBuf,
    ca_file: Option<PathBuf>,
    tools: Vec<Value>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ReadQuote {
    pub session_id: String,
    pub turn_index: usize,
    pub text: String,
    pub is_user: bool,
}

pub(super) struct ResearchResult {
    pub text: String,
    pub quotes: Vec<ReadQuote>,
    pub tools_used: usize,
}

pub(super) enum Activity<'a> {
    ModelTurn,
    Usage,
    Checkpoint { sections: usize },
    Reading { tool: &'a str, query: Option<&'a str> },
    Read { tool: &'a str, ok: bool },
}

#[derive(Deserialize)]
struct ToolCall {
    id: String,
    name: String,
    #[serde(default)]
    args: Value,
}

#[derive(Deserialize)]
struct PiMessage {
    #[serde(default)]
    model_turn: bool,
    estimated_input_tokens: Option<u64>,
    usage: Option<Value>,
    tool: Option<ToolCall>,
    text: Option<String>,
    failure: Option<String>,
}

impl Research {
    pub(super) fn prepare(cfg: &AppConfig) -> Result<Self> {
        if RUNTIME.is_empty() {
            bail!("PI_RUNTIME_UNAVAILABLE");
        }
        let script = data_dir().join("pi-runtime.mjs");
        if !std::fs::read(&script).is_ok_and(|installed| installed == RUNTIME) {
            let staged = script.with_extension(format!("{}.tmp", ulid::Ulid::new()));
            let result = std::fs::write(&staged, RUNTIME).and_then(|()| std::fs::rename(&staged, &script));
            if result.is_err() {
                let _ = std::fs::remove_file(&staged);
            }
            result?;
        }
        let definitions = tool_definitions();
        let tools = definitions.as_array().into_iter().flatten().filter(|entry| {
            entry["name"].as_str().is_some_and(|name| TOOLS.contains(&name))
        }).cloned().collect();
        Ok(Self {
            client: DaemonClient::from_config(cfg)?,
            script,
            ca_file: cfg.collector.remote_extraction_ca_file.as_deref().map(expand_tilde),
            tools,
        })
    }

    pub(super) async fn evidence_turns(&self, session_id: &str) -> Vec<ReadQuote> {
        let request = dispatch_tool(&self.client, "session_read", json!({
            "session_id": session_id, "limit": 12, "context": 1,
        }));
        match tokio::time::timeout(Duration::from_secs(9), request).await {
            Ok(Ok(text)) => read_quotes(&redact(&text)),
            _ => Vec::new(),
        }
    }

    pub(super) async fn run(
        &self, model: &LlmClient, system: &str, prompt: &str, keep_running: &AtomicBool, tool_limit: usize,
        workspace: Option<(&mut Workspace, &str, &super::editorial::SharePrivacy)>, on_progress: impl FnMut(Activity<'_>),
    ) -> Result<ResearchResult> {
        let mut check = tokio::time::interval(Duration::from_millis(200));
        let stop = async {
            while keep_running.load(Ordering::Relaxed) {
                check.tick().await;
            }
        };
        tokio::select! {
            result = tokio::time::timeout(RESEARCH_TIMEOUT, self.exchange(model, system, prompt, tool_limit, workspace, on_progress)) => {
                result.map_err(|_| anyhow!("LLM_TIMEOUT: Pi research exceeded its time budget"))?
            }
            _ = stop => Err(anyhow!("PI_STOPPED")),
        }
    }

    async fn exchange(
        &self, model: &LlmClient, system: &str, prompt: &str, tool_limit: usize,
        mut workspace: Option<(&mut Workspace, &str, &super::editorial::SharePrivacy)>, mut on_progress: impl FnMut(Activity<'_>),
    ) -> Result<ResearchResult> {
        let mut command = Command::new("node");
        if !model.configure_pi(&mut command) {
            bail!("PI_RUNTIME_UNAVAILABLE");
        }
        command.env("NODE_USE_SYSTEM_CA", "1");
        if let Some(ca) = &self.ca_file {
            command.env("NODE_EXTRA_CA_CERTS", ca);
        }
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        // The Windows migration stores a verbatim path. The Node CLI's entry-point
        // lookup rejects that form, while its ESM loader accepts a file URL.
        let mut child = command
            .args([
                "--input-type=module",
                "--eval",
                r#"import { pathToFileURL } from "node:url"; await import(pathToFileURL(process.argv[1]));"#,
            ])
            .arg(&self.script).arg("--mcp").stdin(Stdio::piped())
            .stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true)
            .spawn().map_err(|_| anyhow!("PI_RUNTIME_UNAVAILABLE"))?;
        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("PI_RUNTIME_UNAVAILABLE"))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("PI_RUNTIME_UNAVAILABLE"))?;
        let mut lines = BufReader::new(stdout).lines();
        let mut offered_tools = self.tools.clone();
        if workspace.is_some() {
            offered_tools.extend(Workspace::tool_definitions());
        }
        send(&mut stdin, &json!({
            "system": system, "prompt": redact(prompt), "max_tokens": 3000,
            "tools": offered_tools, "tool_budget": tool_limit, "input_budget": remaining_input_budget(),
        })).await?;

        let mut result = ResearchResult { text: String::new(), quotes: Vec::new(), tools_used: 0 };
        let reading_limit = if workspace.is_some() { tool_limit.saturating_sub(4) } else { tool_limit };
        let mut attempted = 0;
        let mut remaining = RESPONSE_BUDGET;
        let mut failure = None;
        let mut estimate = 0;
        while let Some(line) = lines.next_line().await? {
            let event: PiMessage = serde_json::from_str(&line)?;
            if event.model_turn {
                estimate = event.estimated_input_tokens.unwrap_or(0);
                reserve_model_request(estimate)?;
                on_progress(Activity::ModelTurn);
            }
            if let Some(usage) = event.usage {
                record_model_usage(estimate, &usage);
                on_progress(Activity::Usage);
            }
            if let Some(call) = event.tool {
                let saving = workspace.is_some() && call.name == workspace::SAVE;
                if !saving {
                    attempted += 1;
                    if attempted > reading_limit {
                        send(&mut stdin, &json!({"id": call.id, "error": "Research limit reached. Use the available evidence and finish the current assignment."})).await?;
                        continue;
                    }
                }
                if matches!(call.name.as_str(), workspace::READ | workspace::SAVE) {
                    let Some((workspace, target, privacy)) = workspace.as_mut() else {
                        send(&mut stdin, &json!({"id":call.id,"error":"No draft workspace is available."})).await?;
                        continue;
                    };
                    let response = match workspace.call(&call.name, &call.args, privacy) {
                        Ok(text) => {
                            if call.name == workspace::SAVE {
                                on_progress(Activity::Checkpoint { sections: workspace.completed_sections() });
                            }
                            json!({"id":call.id,"text":text})
                        }
                        Err(error) => {
                            tracing::debug!(section = *target, tool = %call.name, %error, "Profile draft tool rejected an action");
                            json!({"id":call.id,"error":error.to_string()})
                        }
                    };
                    send(&mut stdin, &response).await?;
                    if workspace.has_section(target) { return Ok(result); }
                    continue;
                }
                if remaining < 256 {
                    send(&mut stdin, &json!({"id": call.id, "error": "Source reading limit reached. Save the evidence and draft you have so far."})).await?;
                    continue;
                }
                if !TOOLS.contains(&call.name.as_str()) {
                    send(&mut stdin, &json!({"id": call.id, "error": "This tool is unavailable for research."})).await?;
                    continue;
                }
                let mut args = call.args;
                if call.name == "memory_recall" {
                    args["deep_search"] = json!(false);
                    args["local_only"] = json!(true);
                }
                on_progress(Activity::Reading { tool: &call.name, query: args["query"].as_str() });
                let tool = tokio::time::timeout(Duration::from_secs(15), dispatch_tool(&self.client, &call.name, args)).await;
                on_progress(Activity::Read { tool: &call.name, ok: matches!(tool, Ok(Ok(_))) });
                match tool {
                    Ok(Ok(text)) => {
                        let safe = redact(&text);
                        if call.name == "session_read" {
                            let quotes = read_quotes(&safe);
                            if let Some((workspace, _, _)) = workspace.as_mut() {
                                workspace.save_evidence(quotes.clone())?;
                            }
                            result.quotes.extend(quotes);
                        }
                        let compact = if workspace.is_some() && call.name == "session_read" {
                            compact_session_page(&safe)
                        } else {
                            None
                        };
                        let text = compact.as_deref().unwrap_or(&safe)
                            .chars().take(remaining.min(if workspace.is_some() { 3800 } else { 12_000 }))
                            .collect::<String>();
                        remaining -= text.chars().count();
                        result.tools_used += 1;
                        send(&mut stdin, &json!({"id": call.id, "text": text})).await?;
                    }
                    _ => send(&mut stdin, &json!({
                        "id": call.id, "error": "Amem could not read this source. Try another session or query.",
                    })).await?,
                }
            }
            if let Some(text) = event.text {
                result.text = text;
                break;
            }
            if event.failure.is_some() {
                failure = event.failure;
            }
        }
        drop(stdin);
        if !child.wait().await?.success() || result.text.trim().is_empty() {
            bail!("{}", failure.as_deref().unwrap_or("PI_MODEL_REQUEST"));
        }
        Ok(result)
    }
}

fn compact_session_page(text: &str) -> Option<String> {
    let mut page: Value = serde_json::from_str(text).ok()?;
    if let Some(turns) = page.get_mut("turns").and_then(Value::as_array_mut) {
        turns.truncate(6);
        for turn in turns {
            if let Some(content) = turn["text"].as_str() {
                let excerpt = content.chars().take(360).collect::<String>();
                let clipped = excerpt.len() < content.len();
                turn["text"] = Value::String(excerpt);
                if clipped { turn["truncated_after"] = Value::Bool(true); }
            }
        }
    }
    Some(page.to_string())
}

async fn send(stdin: &mut tokio::process::ChildStdin, value: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    stdin.write_all(&line).await?;
    Ok(())
}

fn read_quotes(text: &str) -> Vec<ReadQuote> {
    let Ok(page) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let Some(session_id) = page["session_id"].as_str() else { return Vec::new() };
    page["turns"].as_array().into_iter().flatten().filter_map(|turn| {
        Some(ReadQuote {
            session_id: session_id.to_owned(),
            turn_index: turn["turn_index"].as_u64()? as usize,
            text: turn["text"].as_str()?.to_owned(),
            is_user: turn["role"].as_str() == Some("user"),
        })
    }).collect()
}
