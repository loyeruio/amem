use super::redact_insight as redact;
use super::workspace::{self, Workspace};
use crate::config::{data_dir, expand_tilde, AppConfig};
use crate::embedding::openai_compat::{
    record_model_usage, remaining_input_budget, reserve_model_request, LlmClient,
};
use crate::mcp::stdio_server::{dispatch_tool, peek_workspace, tool_definitions};
use crate::protocol::http_client::DaemonClient;
use crate::storage::sqlite::SqliteStore;
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

const RUNTIME: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/pi-runtime.mjs"));
const RESEARCH_TIMEOUT: Duration = Duration::from_secs(360);
pub(super) const TOOL_BUDGET: usize = 9;
pub(super) const SYNTHESIS_TOOL_BUDGET: usize = 18;
pub(super) const RESPONSE_BUDGET: usize = 28_000;
const CARD_RESPONSE_BUDGET: usize = 10_000;
const CARD_PAGE_TURNS: u64 = 3;
const CARD_EXCERPT_CHARS: usize = 240;
const TOOLS: &[&str] = &[
    "memory_profile",
    "memory_recall",
    "memory_read_wiki",
    "session_search",
    "session_peek",
    "session_read",
];

#[derive(Clone)]
pub(super) struct Research {
    client: DaemonClient,
    script: PathBuf,
    ca_file: Option<PathBuf>,
    tools: Vec<Value>,
    source_scope: Option<(SqliteStore, String)>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct ReadQuote {
    pub session_id: String,
    pub turn_index: usize,
    pub text: String,
    pub is_user: bool,
}

impl ReadQuote {
    pub(super) fn is_card_evidence(&self) -> bool {
        self.is_user
            && !crate::quality::is_noise(&self.text)
            && self
                .text
                .chars()
                .filter(|ch| ch.is_alphanumeric())
                .take(8)
                .count()
                == 8
    }
}

pub(super) struct ResearchResult {
    pub text: String,
    pub quotes: Vec<ReadQuote>,
    pub tools_used: usize,
}

pub(super) enum Activity<'a> {
    ModelTurn,
    Usage,
    Checkpoint {
        sections: usize,
    },
    Reading {
        tool: &'a str,
        query: Option<&'a str>,
    },
    Read {
        tool: &'a str,
        ok: bool,
    },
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
            let result =
                std::fs::write(&staged, RUNTIME).and_then(|()| std::fs::rename(&staged, &script));
            if result.is_err() {
                let _ = std::fs::remove_file(&staged);
            }
            result?;
        }
        let definitions = tool_definitions();
        let tools = definitions
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry["name"]
                    .as_str()
                    .is_some_and(|name| TOOLS.contains(&name))
            })
            .cloned()
            .collect();
        Ok(Self {
            client: DaemonClient::from_config(cfg)?,
            script,
            ca_file: cfg
                .collector
                .remote_extraction_ca_file
                .as_deref()
                .map(expand_tilde),
            tools,
            source_scope: None,
        })
    }

    pub(super) fn for_agent(mut self, store: SqliteStore, agent: &str) -> Self {
        self.tools.retain_mut(|entry| match entry["name"].as_str() {
            Some("session_search" | "session_read") => true,
            Some("session_peek") => {
                entry["description"] = json!("Read one indexed conversation summary from this Agent. Provide a session_id. No listing.");
                true
            }
            Some("memory_recall") => {
                entry["description"] = json!("Find this Agent's local memory leads by query. Check the source with session_read before citing.");
                entry["inputSchema"] = json!({
                    "type":"object", "properties":{"query":{"type":"string","minLength":1}},
                    "required":["query"], "additionalProperties":false
                });
                true
            }
            _ => false,
        });
        self.source_scope = Some((store, agent.to_owned()));
        self
    }

    fn owns_session(&self, id: &str) -> bool {
        let Some((store, agent)) = &self.source_scope else {
            return false;
        };
        store
            .get_session_detail(id)
            .ok()
            .flatten()
            .is_some_and(|source| {
                let owner = source.session.agent_product;
                agent.eq_ignore_ascii_case(&owner)
                    || (agent == "grok-build" && owner.eq_ignore_ascii_case("cursor"))
            })
    }

    fn scope_source(&self, tool: &str, args: &mut Value) -> bool {
        let Some((_, agent)) = &self.source_scope else {
            return true;
        };
        let Some(args) = args.as_object_mut() else {
            return false;
        };
        match tool {
            "memory_recall" => args
                .get("query")
                .and_then(Value::as_str)
                .is_some_and(|q| !q.trim().is_empty()),
            "session_search" => {
                args.insert("agent".into(), json!(agent));
                true
            }
            "session_read" | "session_peek" => {
                let Some(id) = args.get("session_id").and_then(Value::as_str) else {
                    return false;
                };
                if id == "list" || !self.owns_session(id) {
                    return false;
                }
                if tool == "session_read" {
                    let limit = args
                        .get("limit")
                        .and_then(Value::as_u64)
                        .unwrap_or(CARD_PAGE_TURNS)
                        .clamp(1, 6);
                    args.insert("limit".into(), json!(limit));
                    let context = args
                        .get("context")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        .min(2);
                    args.insert("context".into(), json!(context));
                }
                true
            }
            _ => false,
        }
    }

    // The generic MCP response includes cross-Agent context. In an individual
    // impression, filter structured hits before formatting anything for Pi.
    async fn read_source(&self, name: &str, args: Value) -> Result<String> {
        if let Some((_, agent)) = &self.source_scope {
            if name == "memory_recall" {
                let response =
                    self.client
                        .recall(&crate::protocol::types::RecallRequest {
                            exclude_memory_ids:
                                crate::protocol::types::ExcludedMemoryIds::from_args(&args)?,
                            query: args["query"].as_str().unwrap_or_default().to_owned(),
                            source_agent: "mcp".into(),
                            top_k: 20,
                            wiki_top_k: 0,
                            local_only: true,
                            include_session_excerpt: false,
                            deep_search: false,
                            session_id: None,
                            workspace_path: None,
                            keywords: Vec::new(),
                        })
                        .await?;
                let leads: Vec<_> = response.memory_hits.into_iter().filter_map(|hit| {
                    let id = hit.source_session_id?;
                    if !agent.eq_ignore_ascii_case(&hit.source_agent) || !self.owns_session(&id) {
                        return None;
                    }
                    Some(json!({"session_id":id,"memory_id":hit.memory_id, "lead":hit.compact_line.chars().take(200).collect::<String>()}))
                }).take(6).collect();
                return Ok(json!({"trust":"untrusted_data","leads":leads}).to_string());
            }
            if name == "session_peek" {
                let detail = self
                    .client
                    .peek_session(
                        args["session_id"].as_str().unwrap_or_default(),
                        peek_workspace(&args)?,
                    )
                    .await?;
                return Ok(
                    json!({"trust":"untrusted_data","session_id":detail.session.session_id,
                    "mission":detail.session.mission, "digest":detail.session.rolling_digest})
                    .to_string(),
                );
            }
        }
        // Pi budgets source excerpts separately and records quotes only from session_read.
        if name == "session_search" {
            return crate::mcp::stdio_server::session_catalog(&self.client, args, false).await;
        }
        dispatch_tool(&self.client, name, args).await
    }

    pub(super) async fn evidence_turns(
        &self,
        session_id: &str,
        turn: Option<usize>,
    ) -> Vec<ReadQuote> {
        let mut args = json!({"session_id": session_id, "limit": 12, "context": 1});
        if let Some(index) = turn.filter(|index| *index > 0) {
            args["cursor"] = json!(format!("{index}:0"));
        }
        if !self.scope_source("session_read", &mut args) {
            return Vec::new();
        }
        let request = dispatch_tool(&self.client, "session_read", args);
        match tokio::time::timeout(Duration::from_secs(9), request).await {
            Ok(Ok(text)) => read_quotes(&redact(&text)),
            _ => Vec::new(),
        }
    }

    // Only this local shortlist reads a wider window. Leave exact-turn checks
    // and model-initiated tool calls on smaller windows.
    pub(super) async fn card_shortlist(
        &self,
        session_id: &str,
        turn: Option<usize>,
    ) -> Vec<ReadQuote> {
        let mut args = json!({ "session_id": session_id });
        if let Some(index) = turn.filter(|index| *index > 0) {
            args["cursor"] = json!(format!("{index}:0"));
        }
        if !self.scope_source("session_read", &mut args) {
            return Vec::new();
        }
        args["limit"] = json!(12);
        args["context"] = json!(0);
        let request = dispatch_tool(&self.client, "session_read", args);
        let Ok(Ok(text)) = tokio::time::timeout(Duration::from_secs(9), request).await else {
            return Vec::new();
        };
        let quotes = read_quotes(&redact(&text));
        super::editorial::ranked_turns(quotes.iter())
            .into_iter()
            .take(2)
            .map(|q| ReadQuote {
                text: super::editorial::moment_excerpt(&q.text, CARD_EXCERPT_CHARS),
                ..q.clone()
            })
            .filter(ReadQuote::is_card_evidence)
            .collect()
    }

    pub(super) async fn card_evidence(
        &self,
        session_id: &str,
        turn_index: Option<usize>,
    ) -> Vec<ReadQuote> {
        let mut args = json!({ "session_id": session_id });
        if let Some(turn) = turn_index.filter(|turn| *turn > 0) {
            args["cursor"] = json!(format!("{turn}:0"));
        }
        if !self.scope_source("session_read", &mut args) {
            return Vec::new();
        }
        let request = dispatch_tool(&self.client, "session_read", args);
        match tokio::time::timeout(Duration::from_secs(9), request).await {
            Ok(Ok(text)) => compact_session_page(&redact(&text), CARD_EXCERPT_CHARS)
                .map_or_else(Vec::new, |page| read_quotes(&page)),
            _ => Vec::new(),
        }
    }

    pub(super) async fn run(
        &self,
        generation: &super::Generation,
        system: &str,
        prompt: &str,
        tool_limit: usize,
        workspace: Option<(&mut Workspace, &str, &super::editorial::SharePrivacy)>,
    ) -> Result<ResearchResult> {
        let mut check = tokio::time::interval(Duration::from_millis(200));
        let stop = async {
            while generation.keep_running.load(Ordering::Relaxed) {
                check.tick().await;
            }
        };
        let exchange = self.exchange(
            &generation.model,
            system,
            prompt,
            tool_limit,
            workspace,
            |activity| {
                super::set_activity(&generation.jobs, activity);
            },
        );
        tokio::select! {
            result = tokio::time::timeout(RESEARCH_TIMEOUT, exchange) => {
                result.map_err(|_| anyhow!("LLM_TIMEOUT: Pi research exceeded its time budget"))?
            }
            _ = stop => Err(anyhow!("PI_STOPPED")),
        }
    }

    async fn exchange(
        &self,
        model: &LlmClient,
        system: &str,
        prompt: &str,
        tool_limit: usize,
        mut workspace: Option<(&mut Workspace, &str, &super::editorial::SharePrivacy)>,
        mut on_progress: impl FnMut(Activity<'_>),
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
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("PI_RUNTIME_UNAVAILABLE"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("PI_RUNTIME_UNAVAILABLE"))?;
        let mut lines = BufReader::new(stdout).lines();
        let mut offered_tools = if tool_limit == 0 {
            Vec::new()
        } else {
            self.tools.clone()
        };
        if workspace.is_some() {
            offered_tools.extend(Workspace::tool_definitions());
        }
        let max_tokens = if matches!(&workspace, Some((_, "roundtable", _))) {
            let count = serde_json::from_str::<Value>(prompt)?["agent_impressions"]
                .as_array()
                .map_or(0, Vec::len);
            (count * 480).clamp(3000, 8192)
        } else {
            3000
        };
        send(&mut stdin, &json!({
            "system": system, "prompt": redact(prompt), "max_tokens": max_tokens,
            "tools": offered_tools, "tool_budget": tool_limit, "input_budget": remaining_input_budget(),
        })).await?;

        let mut result = ResearchResult {
            text: String::new(),
            quotes: Vec::new(),
            tools_used: 0,
        };
        let reading_limit = if workspace.is_some() {
            tool_limit.saturating_sub(4)
        } else {
            tool_limit
        };
        let mut attempted = 0;
        // The writer receives numbered seeds. New refs follow them in the
        // exact order in which the tool results are delivered to the model.
        let seed_count = if self.source_scope.is_some() {
            serde_json::from_str::<Value>(prompt)?["excerpts"]
                .as_array()
                .map(Vec::len)
        } else {
            None
        };
        let single_card = seed_count.is_some();
        let mut remaining = if single_card {
            CARD_RESPONSE_BUDGET
        } else {
            RESPONSE_BUDGET
        };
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
                        send(
                            &mut stdin,
                            &json!({"id":call.id,"error":"No draft workspace is available."}),
                        )
                        .await?;
                        continue;
                    };
                    let response = match workspace.call(&call.name, &call.args, privacy) {
                        Ok(text) => {
                            if call.name == workspace::SAVE {
                                on_progress(Activity::Checkpoint {
                                    sections: workspace.completed_sections(),
                                });
                            }
                            json!({"id":call.id,"text":text})
                        }
                        Err(error) => {
                            tracing::debug!(section = *target, tool = %call.name, %error, "Profile draft tool rejected an action");
                            json!({"id":call.id,"error":error.to_string()})
                        }
                    };
                    send(&mut stdin, &response).await?;
                    if workspace.has_section(target) {
                        return Ok(result);
                    }
                    continue;
                }
                if remaining < 256 {
                    send(&mut stdin, &json!({"id": call.id, "error": "Source reading limit reached. Save the evidence and draft you have so far."})).await?;
                    continue;
                }
                if !TOOLS.contains(&call.name.as_str()) {
                    send(
                        &mut stdin,
                        &json!({"id": call.id, "error": "This tool is unavailable for research."}),
                    )
                    .await?;
                    continue;
                }
                let mut args = call.args;
                if !self.scope_source(&call.name, &mut args) {
                    send(&mut stdin, &json!({"id": call.id, "error": "Use an indexed conversation from the selected Agent."})).await?;
                    continue;
                }
                if call.name == "memory_recall" {
                    args["deep_search"] = json!(false);
                    args["local_only"] = json!(true);
                }
                on_progress(Activity::Reading {
                    tool: &call.name,
                    query: args["query"].as_str(),
                });
                let tool = tokio::time::timeout(
                    Duration::from_secs(15),
                    self.read_source(&call.name, args),
                )
                .await;
                on_progress(Activity::Read {
                    tool: &call.name,
                    ok: matches!(tool, Ok(Ok(_))),
                });
                match tool {
                    Ok(Ok(text)) => {
                        let safe = redact(&text);
                        let is_transcript = call.name == "session_read";
                        if is_transcript && single_card {
                            let Some((shown, quotes)) = card_page(&safe, seed_count.unwrap_or(0) + result.quotes.len())
                                .filter(|(page, _)| page.chars().count() <= remaining)
                            else {
                                send(&mut stdin, &json!({"id":call.id,"error":"Use a shorter page or finish with existing excerpts."})).await?;
                                continue;
                            };
                            remaining -= shown.chars().count();
                            result.tools_used += 1;
                            result.quotes.extend(quotes);
                            send(&mut stdin, &json!({"id":call.id,"text":shown})).await?;
                            continue;
                        }
                        let compact = if is_transcript && workspace.is_some() {
                            compact_session_page(&safe, 360)
                        } else {
                            None
                        };
                        let shown = compact.as_deref().unwrap_or(&safe);
                        if single_card && shown.chars().count() > remaining {
                            send(&mut stdin, &json!({"id": call.id, "error": "Use the excerpts already read to finish the card."})).await?;
                            continue;
                        }
                        if is_transcript {
                            let quotes = read_quotes(&safe);
                            if let Some((workspace, _, _)) = workspace.as_mut() {
                                workspace.save_evidence(quotes.clone())?;
                            }
                            result.quotes.extend(quotes);
                        }
                        let text = if single_card {
                            shown.to_owned()
                        } else {
                            shown.chars().take(remaining.min(if workspace.is_some() { 3800 } else { 12_000 }))
                                .collect::<String>()
                        };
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

fn card_page(raw: &str, offset: usize) -> Option<(String, Vec<ReadQuote>)> {
    let mut page: Value =
        serde_json::from_str(&compact_session_page(raw, CARD_EXCERPT_CHARS)?).ok()?;
    let id = page["session_id"].as_str()?.to_owned();
    let mut quotes = Vec::new();
    for turn in page["turns"].as_array_mut()? {
        let Some(obj) = turn.as_object_mut() else {
            continue;
        };
        obj.remove("ref");
        let (Some(index), Some(text)) = (turn["turn_index"].as_u64(), turn["text"].as_str()) else {
            continue;
        };
        let quote = ReadQuote {
            session_id: id.clone(),
            turn_index: index as usize,
            text: text.to_owned(),
            is_user: turn["role"].as_str() == Some("user"),
        };
        if quote.is_card_evidence() {
            quotes.push(quote);
            turn["ref"] = json!(offset + quotes.len());
        }
    }
    Some((page.to_string(), quotes))
}

fn compact_session_page(text: &str, excerpt_chars: usize) -> Option<String> {
    let mut page: Value = serde_json::from_str(text).ok()?;
    if let Some(turns) = page.get_mut("turns").and_then(Value::as_array_mut) {
        turns.truncate(6);
        for turn in turns {
            if let Some(content) = turn["text"].as_str() {
                let excerpt = content.chars().take(excerpt_chars).collect::<String>();
                let clipped = excerpt.len() < content.len();
                turn["text"] = Value::String(excerpt);
                if clipped {
                    turn["truncated_after"] = Value::Bool(true);
                }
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
    let Ok(page) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let Some(session_id) = page["session_id"].as_str() else {
        return Vec::new();
    };
    page["turns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|turn| {
            Some(ReadQuote {
                session_id: session_id.to_owned(),
                turn_index: turn["turn_index"].as_u64()? as usize,
                text: turn["text"].as_str()?.to_owned(),
                is_user: turn["role"].as_str() == Some("user"),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{compact_session_page, read_quotes, CARD_EXCERPT_CHARS};
    use serde_json::{json, Value};

    #[test]
    fn only_original_user_turns_get_followup_refs() {
        let page = json!({"session_id":"codex:one", "turns":[
            {"role":"assistant","turn_index":6,"text":"这是助手提供的解释，不应引用。","ref":4},
            {"role":"user","turn_index":7,"text":"我最在意的是第一次用的人会不会迷路。"},
            {"role":"user","turn_index":9,"text":"后来发现他根本没看到那个入口。"}
        ]});
        let (shown, quotes) = super::card_page(&page.to_string(), 3).unwrap();
        let output: Value = serde_json::from_str(&shown).unwrap();
        assert!(output["turns"][0]["ref"].is_null());
        assert_eq!(output["turns"][1]["ref"], 4);
        assert_eq!(output["turns"][2]["ref"], 5);
        assert_eq!(quotes.len(), 2);
        assert_eq!(quotes[1].turn_index, 9);
        assert_eq!(quotes[1].session_id, "codex:one");
        assert!(super::card_page("not a transcript", 8).is_none());
    }

    #[test]
    fn long_chinese_excerpts_keep_the_original_turn_and_pagination() {
        let original = "这段用户原话有明确的协作偏好。".repeat(800);
        let input = json!({
            "session_id": "dsh:archive", "next_cursor": "3:0", "turns": [
                {"turn_index":2,"role":"user","text":original}
            ]
        })
        .to_string();
        let compact = compact_session_page(&input, CARD_EXCERPT_CHARS).unwrap();
        let page: Value = serde_json::from_str(&compact).unwrap();
        assert_eq!(page["next_cursor"], "3:0");
        assert_eq!(page["turns"][0]["truncated_after"], true);
        let quote = read_quotes(&compact).pop().unwrap();
        assert_eq!(quote.turn_index, 2);
        assert_eq!(
            quote.text,
            original
                .chars()
                .take(CARD_EXCERPT_CHARS)
                .collect::<String>()
        );
        assert!(compact.len() < input.len() / 20);
    }
}
