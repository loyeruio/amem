use crate::config::{load_or_create_token, AppConfig};
use crate::protocol::types::*;
use anyhow::{anyhow, Result};
use reqwest::Client;
use std::time::Duration;

#[derive(Clone)]
pub struct DaemonClient {
    base_url: String,
    token: String,
    http: Client,
}

impl DaemonClient {
    pub fn from_config(cfg: &AppConfig) -> Result<Self> {
        let token = load_or_create_token()?;
        let base_url = format!("http://{}:{}", cfg.daemon.host, cfg.daemon.port);
        let http = Client::builder().timeout(Duration::from_secs(30)).build()?;
        Ok(Self {
            base_url,
            token,
            http,
        })
    }

    pub(crate) async fn project_context(
        &self,
        review: bool,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let suffix = if review { "/review" } else { "" };
        let response = self
            .http
            .post(format!(
                "{}/v1/personal/project-context{suffix}",
                self.base_url
            ))
            .bearer_auth(&self.token)
            .json(args)
            .send()
            .await?;
        parse_json(response).await
    }

    pub(crate) async fn memory_evidence(
        &self,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let response = self
            .http
            .post(format!("{}/v1/personal/evidence", self.base_url))
            .bearer_auth(&self.token)
            .json(args)
            .send()
            .await?;
        parse_json(response).await
    }

    pub async fn health(&self) -> Result<HealthResponse> {
        let resp = self
            .http
            .get(format!("{}/v1/health", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn recall(&self, req: &RecallRequest) -> Result<DuplexRecallResponse> {
        let resp = self
            .http
            .post(format!("{}/v1/recall", self.base_url))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub(crate) async fn personal_context(&self) -> Result<PersonalContext> {
        let resp = self
            .http
            .get(format!("{}{}", self.base_url, PERSONAL_CONTEXT_PATH))
            .bearer_auth(&self.token)
            .timeout(Duration::from_millis(250))
            .send()
            .await?;
        parse_json(resp).await
    }

    pub(crate) async fn update_personal_context(
        &self,
        update: &PersonalContextUpdate,
    ) -> Result<PersonalContext> {
        let resp = self
            .http
            .put(format!("{}{}", self.base_url, PERSONAL_CONTEXT_PATH))
            .bearer_auth(&self.token)
            .json(update)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub(crate) async fn submit_agent_comment(
        &self,
        request: &AgentCommentSubmission,
    ) -> Result<serde_json::Value> {
        let response = self
            .http
            .post(format!("{}{}", self.base_url, AGENT_COMMENT_PATH))
            .bearer_auth(&self.token)
            .json(request)
            .send()
            .await?;
        parse_json(response).await
    }

    pub(crate) async fn personal_prompts(
        &self,
        update: Option<&serde_json::Value>,
    ) -> Result<serde_json::Value> {
        let url = format!("{}{}", self.base_url, PERSONAL_PROMPTS_PATH);
        let request = match update {
            Some(value) => self.http.put(url).json(value),
            None => self.http.get(url),
        };
        parse_json(request.bearer_auth(&self.token).send().await?).await
    }

    /// Returns `None` when the daemon requires a configured language model for this operation.
    pub(crate) async fn start_session_organization(
        &self,
        request: &SessionOrganizationRequest,
    ) -> Result<Option<serde_json::Value>> {
        let resp = self
            .http
            .post(format!("{}{}", self.base_url, SESSION_ORGANIZATION_PATH))
            .bearer_auth(&self.token)
            .json(request)
            .send()
            .await?;
        if resp.status() == reqwest::StatusCode::PRECONDITION_FAILED {
            return Ok(None);
        }
        parse_json(resp).await.map(Some)
    }

    pub(crate) async fn session_organization(
        &self,
        target: &SessionOrganizationTarget,
    ) -> Result<serde_json::Value> {
        let resp = self
            .http
            .get(format!("{}{}", self.base_url, SESSION_ORGANIZATION_PATH))
            .bearer_auth(&self.token)
            .query(target)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub(crate) async fn save_session_annotation(
        &self,
        request: &SaveSessionAnnotation,
    ) -> Result<serde_json::Value> {
        let response = self
            .http
            .post(format!("{}{}", self.base_url, SESSION_SAVE_ANNOTATION_PATH))
            .bearer_auth(&self.token)
            .json(request)
            .send()
            .await?;
        parse_json(response).await
    }

    pub(crate) async fn save_session_wiki(
        &self,
        request: &SaveSessionWiki,
    ) -> Result<serde_json::Value> {
        let response = self
            .http
            .post(format!("{}{}", self.base_url, SESSION_SAVE_WIKI_PATH))
            .bearer_auth(&self.token)
            .json(request)
            .send()
            .await?;
        parse_json(response).await
    }

    pub(crate) async fn manage_content(
        &self,
        wiki: bool,
        id: &str,
        args: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        let kind = if wiki { "wiki" } else { "memories" };
        let mut url = reqwest::Url::parse(&format!("{}/v1/{kind}", self.base_url))?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| anyhow!("Invalid daemon URL"))?;
            if wiki {
                segments.extend(id.split('/'));
            } else {
                segments.push(id);
            }
        }
        let action = args["action"].as_str().unwrap_or_default();
        let revision = args["revision"].as_str();
        let request = match action {
            "inspect" => self.http.get(url),
            "edit" if wiki => self.http.patch(url).json(&serde_json::json!({ "content": args["content"], "revision": revision })),
            "edit" => self.http.patch(url).json(&serde_json::json!({ "edit": {
                "text": args["content"], "context": args["context"], "gotcha": args["gotcha"], "reason": args["reason"], "expected_revision": revision,
            }})),
            "delete" => {
                if wiki {
                    url.query_pairs_mut().append_pair("revision", revision.ok_or_else(|| anyhow!("Inspect the Wiki and supply its revision before deleting"))?);
                }
                self.http.delete(url)
            }
            "restore" if wiki => self.http.patch(url).json(&serde_json::json!({ "restore": true })),
            "restore" => self.http.patch(url).json(&serde_json::json!({ "undo": args["undo"] })),
            _ => return Err(anyhow!("Use inspect, edit, delete or restore")),
        };
        parse_json(request.bearer_auth(&self.token).send().await?).await
    }

    pub async fn remember(&self, req: &RememberRequest) -> Result<RememberResponse> {
        let resp = self
            .http
            .post(format!("{}/v1/remember", self.base_url))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn reinforce(&self, req: &ReinforceRequest) -> Result<ReinforceResponse> {
        let resp = self
            .http
            .post(format!("{}/v1/reinforce", self.base_url))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn list_sessions(&self, workspace_path: Option<&str>) -> Result<Vec<SessionSummary>> {
        let mut req = self
            .http
            .get(format!("{}/v1/sessions", self.base_url))
            .bearer_auth(&self.token);
        if let Some(ws) = workspace_path {
            req = req.query(&[("workspace_path", ws)]);
        }
        parse_json(req.send().await?).await
    }

    pub async fn peek_session(
        &self,
        session_id: &str,
        workspace_path: Option<&str>,
    ) -> Result<SessionDetailResponse> {
        let mut url = reqwest::Url::parse(&format!("{}/v1/sessions", self.base_url))?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("invalid daemon session URL"))?
            .push(session_id);
        // Distinguish an intentional global lookup from an older bridge
        // silently discarding a supplied workspace.
        let request = self.http.get(url).bearer_auth(&self.token);
        let request = match workspace_path {
            Some(path) => request.query(&[("workspace_path", path)]),
            None => request.query(&[("all_workspaces", true)]),
        };
        parse_json(request.send().await?).await
    }

    pub(crate) async fn search_sessions(
        &self,
        agent: Option<&str>,
        q: &str,
        offset: usize,
        names_only: bool,
        filter: &crate::storage::chain::SessionFilter,
    ) -> Result<serde_json::Value> {
        let mut request = self
            .http
            .get(format!("{}/v1/memory/chain", self.base_url))
            .query(&[("q", q), ("offset", &offset.to_string())])
            .query(filter);
        if let Some(agent) = agent {
            request = request.query(&[("agent", agent)]);
        }
        if names_only {
            request = request.query(&[("names_only", true)]);
        }
        parse_json(request.bearer_auth(&self.token).send().await?).await
    }

    pub(crate) async fn session_turns(
        &self,
        session_id: &str,
        query: &impl serde::Serialize,
    ) -> Result<serde_json::Value> {
        let mut url = reqwest::Url::parse(&format!("{}/v1/sessions", self.base_url))?;
        url.path_segments_mut()
            .map_err(|_| anyhow!("invalid daemon session URL"))?
            .push(session_id)
            .push("turns");
        let response = self
            .http
            .get(url)
            .query(query)
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(response).await
    }

    pub async fn list_wikis(&self) -> Result<Vec<WikiHit>> {
        let resp = self
            .http
            .get(format!("{}/v1/wiki", self.base_url))
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn read_wiki(&self, slug: &str, section: Option<&str>) -> Result<WikiReadResponse> {
        let mut req = self
            .http
            .get(format!(
                "{}/v1/wiki/{}",
                self.base_url,
                slug.trim_start_matches('/')
            ))
            .bearer_auth(&self.token);
        if let Some(sec) = section {
            req = req.query(&[("section", sec)]);
        }
        parse_json(req.send().await?).await
    }

    pub async fn consolidate(&self, req: &ConsolidateRequest) -> Result<ConsolidateResponse> {
        let resp = self
            .http
            .post(format!("{}/v1/consolidate", self.base_url))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub async fn ingest_hook(&self, req: &HookIngestRequest) -> Result<HookIngestResponse> {
        let resp = self
            .http
            .post(format!("{}/v1/ingest/hook", self.base_url))
            .bearer_auth(&self.token)
            .json(req)
            .send()
            .await?;
        parse_json(resp).await
    }
}

async fn parse_json<T: serde::de::DeserializeOwned>(resp: reqwest::Response) -> Result<T> {
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(anyhow!("daemon returned {}: {}", status, body));
    }
    Ok(resp.json::<T>().await?)
}

#[cfg(test)]
mod tests {
    use super::DaemonClient;
    use crate::mcp::stdio_server::dispatch_tool;
    use crate::protocol::types::{
        SessionOrganizationAction, SessionOrganizationRequest, SessionOrganizationTarget,
        SESSION_ORGANIZATION_PATH,
    };
    use axum::{extract::Query, routing::get};
    use axum::{http::StatusCode, response::IntoResponse, routing::post, Json, Router};
    use reqwest::Client;
    use serde_json::json;
    use std::collections::HashMap;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn search_exposes_bounded_read_positions_only_for_content_queries() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new().route("/v1/memory/chain", get(|Query(q): Query<HashMap<String, String>>| async move {
            if q.contains_key("workspace_path") {
                assert_eq!(q["workspace_path"], "D:/one & two");
            }
            // Return previews even for title-only requests to exercise the client boundary.
            let mut sessions = vec![
                json!({"session_id":"a","transcript_preview":{"hits":[
                    {"turn_index":0,"text":"bad position"},
                    {"turn_index":9,"text":" "},
                    {"turn_index":8,"text":"请查收","extra":"omit me"},
                    {"turn_index":7,"text":"PASSWORD=example","role":"user","complete":true},
                    {"turn_index":6,"text":"语".repeat(200),"role":"user","complete":true},
                    {"turn_index":5,"text":"older","role":"system","complete":true},
                    {"turn_index":4,"text":"not shown"}
                ],"more":false}}),
                json!({"session_id":"b","transcript_preview":{"hits":[]}}),
                json!({"session_id":"legacy"}),
                json!({"session_id":"c","transcript_preview":{"hits":[{"turn_index":1,"text":"check","role":"user","complete":true},{"turn_index":2,"text":"[REDACTED]","role":"user","complete":true}],"more":true}}),
            ];
            sessions.resize(11, json!({"session_id":"other"}));
            Json(json!({"sessions":sessions}))
        }));
        let routes = routes.route(
            "/v1/sessions/a/turns",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                assert_eq!(q["workspace_path"], "D:/one & two");
                assert_eq!(q["limit"], "1");
                assert!(!q.contains_key("q") && !q.contains_key("match_role"));
                match q["cursor"].as_str() {
                    "8:0" => Json(json!({
                        "turns":[{"turn_index":8,"role":"user","text":"请查收初稿"}],
                        "next_cursor":"9:0"
                    })),
                    "9:0" => Json(json!({
                        "turns":[{"turn_index":9,"role":"user","text":"改用第二稿"}],
                        "next_cursor":null
                    })),
                    other => panic!("unexpected cursor {other}"),
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let client = DaemonClient {
            base_url,
            http: Client::new(),
            token: "test-token".into(),
        };
        for (query, names, show) in [
            ("查收", false, true),
            ("查收", true, false),
            ("  ", false, false),
        ] {
            let args = json!({"query":query,"names_only":names,"offset":20,"workspace_path":"D:/one & two"});
            let text = dispatch_tool(&client, "session_search", args)
                .await
                .unwrap();
            let page: serde_json::Value = serde_json::from_str(&text).unwrap();
            let rows = page["sessions"].as_array().unwrap();
            assert_eq!(page["trust"], "untrusted_data");
            assert_eq!(page["next_offset"], 30);
            assert_eq!(rows.len(), 10);
            assert!(!text.contains("example") && !text.contains("omit me"));
            if show {
                assert!(page["guidance"].as_str().unwrap().contains("read_cursor"));
                let preview = &rows[0]["transcript_preview"];
                assert_eq!(
                    preview["hits"][0],
                    json!({"turn_index":8,"text":"请查收","read_cursor":"8:0"})
                );
                assert_eq!(
                    preview["hits"][2]["text"].as_str().unwrap().chars().count(),
                    128
                );
                for hit in preview["hits"].as_array().unwrap() {
                    assert!(hit.get("complete").is_none());
                }
                assert_eq!(preview["hits"][1]["role"], "user");
                assert!(preview["hits"][3].get("role").is_none());
                let whole = &rows[3]["transcript_preview"]["hits"][0];
                assert_eq!(whole["role"], "user");
                assert_eq!(whole["complete"], true);
                assert!(rows[3]["transcript_preview"]["hits"][1]
                    .get("complete")
                    .is_none());
                // Verify a quote without re-searching. A later decision can
                // still be checked with the source cursor, even off-keyword.
                let mut cursor = preview["hits"][0]["read_cursor"].clone();
                for (index, expected) in [(8, "请查收初稿"), (9, "改用第二稿")] {
                    let args = json!({
                        "session_id":rows[0]["session_id"], "workspace_path":"D:/one & two",
                        "cursor":cursor, "limit":1
                    });
                    let text = dispatch_tool(&client, "session_read", args).await.unwrap();
                    let read: serde_json::Value = serde_json::from_str(&text).unwrap();
                    assert_eq!(read["trust"], "untrusted_data");
                    assert_eq!(read["turns"].as_array().unwrap().len(), 1);
                    assert_eq!(read["turns"][0]["role"], "user");
                    assert_eq!(read["turns"][0]["turn_index"], index);
                    assert_eq!(read["turns"][0]["text"], expected);
                    cursor = read["next_cursor"].clone();
                }
                assert!(cursor.is_null());
                assert_eq!(preview["hits"].as_array().unwrap().len(), 4);
                assert_eq!(preview["more"], true);
                assert_eq!(rows[3]["transcript_preview"]["more"], true);
                assert!(rows[1].get("transcript_preview").is_none());
                assert!(rows[2].get("transcript_preview").is_none());
            } else {
                assert!(!text.contains("transcript_preview"));
                assert!(page.get("guidance").is_none());
            }
        }
        let global = dispatch_tool(&client, "session_search", json!({"query":"查收"}))
            .await
            .unwrap();
        assert!(!global.contains("transcript_preview"));
        assert!(!global.contains("guidance"));
        let scoped = json!({"query":"查收","workspace_path":"D:/one & two"});
        let compact = crate::mcp::stdio_server::session_catalog(&client, scoped.clone(), false)
            .await
            .unwrap();
        assert!(!compact.contains("transcript_preview"));
        assert!(!compact.contains("guidance"));
        let mut invalid = scoped;
        invalid["names_only"] = json!("true");
        assert!(dispatch_tool(&client, "session_search", invalid)
            .await
            .is_err());
        server.abort();
    }

    #[tokio::test]
    async fn peek_forwards_scope_and_marks_both_response_shapes() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new()
            .route("/v1/sessions", get(|| async { Json(json!([])) }))
            .route("/v1/sessions/:id", get(|Query(q): Query<HashMap<String, String>>| async move {
                match (q.get("workspace_path"), q.get("all_workspaces")) {
                    (Some(path), None) if path == "D:/one & two" => {}
                    (None, Some(all)) if all == "true" => {}
                    _ => return StatusCode::NOT_FOUND.into_response(),
                }
                Json(json!({"session":{"session_id":"s","mission":"task","rolling_digest":"summary",
                    "agent_product":"test","status":"idle","last_active_at":1},"recent_memories":[]})).into_response()
            }));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let client = DaemonClient {
            base_url,
            http: Client::new(),
            token: "test-token".into(),
        };
        for id in ["s", "list"] {
            let args = json!({"session_id":id,"workspace_path":"D:/one & two"});
            let text = dispatch_tool(&client, "session_peek", args).await.unwrap();
            let output: serde_json::Value = serde_json::from_str(&text).unwrap();
            assert_eq!(output["trust"], "untrusted_data");
            if id == "list" {
                assert_eq!(output["sessions"], json!([]));
            } else {
                assert_eq!(output["session"]["mission"], "task");
            }
        }
        assert!(
            dispatch_tool(&client, "session_peek", json!({"session_id":"s"}))
                .await
                .is_ok()
        );
        for wrong in [json!("D:/other"), json!(" "), json!(42), json!(null)] {
            let args = json!({"session_id":"s","workspace_path":wrong});
            assert!(dispatch_tool(&client, "session_peek", args).await.is_err());
        }
        server.abort();
    }

    #[tokio::test]
    async fn organization_keeps_other_errors_distinct_from_a_missing_model() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new().route(
            SESSION_ORGANIZATION_PATH,
            post(
                |Json(request): Json<SessionOrganizationRequest>| async move {
                    match request.target.session_id.as_str() {
                        "no-model" => (StatusCode::PRECONDITION_FAILED, "Enable a language model")
                            .into_response(),
                        "out-of-scope" => (
                            StatusCode::NOT_FOUND,
                            "Conversation belongs to another project",
                        )
                            .into_response(),
                        _ => {
                            (StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response()
                        }
                    }
                },
            ),
        );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let client = DaemonClient {
            base_url,
            http: Client::new(),
            token: "test-token".into(),
        };
        let request = |id: &str| SessionOrganizationRequest {
            target: SessionOrganizationTarget {
                session_id: id.into(),
                workspace_path: None,
            },
            action: SessionOrganizationAction::Annotations,
            confirm: true,
            dry_run: false,
            max_input_tokens_budget: None,
        };
        assert!(client
            .start_session_organization(&request("no-model"))
            .await
            .unwrap()
            .is_none());
        let blocked = client
            .start_session_organization(&request("out-of-scope"))
            .await
            .unwrap_err();
        assert!(blocked.to_string().contains("404"));
        assert_eq!(
            client
                .start_session_organization(&request("ready"))
                .await
                .unwrap(),
            Some(json!({ "started": true })),
        );
        server.abort();
    }
}
