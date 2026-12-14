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

    pub(crate) async fn project_context(&self, review: bool, args: &serde_json::Value) -> Result<serde_json::Value> {
        let suffix = if review { "/review" } else { "" };
        let response = self.http.post(format!("{}/v1/personal/project-context{suffix}", self.base_url))
            .bearer_auth(&self.token).json(args).send().await?;
        parse_json(response).await
    }

    pub(crate) async fn memory_evidence(&self,args:&serde_json::Value)->Result<serde_json::Value>{
        let response=self.http.post(format!("{}/v1/personal/evidence",self.base_url))
            .bearer_auth(&self.token).json(args).send().await?;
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

    pub(crate) async fn update_personal_context(&self, update: &PersonalContextUpdate) -> Result<PersonalContext> {
        let resp = self.http.put(format!("{}{}", self.base_url, PERSONAL_CONTEXT_PATH))
            .bearer_auth(&self.token).json(update).send().await?;
        parse_json(resp).await
    }

    pub(crate) async fn submit_agent_comment(&self, request: &AgentCommentSubmission) -> Result<serde_json::Value> {
        let response = self.http.post(format!("{}{}", self.base_url, AGENT_COMMENT_PATH))
            .bearer_auth(&self.token).json(request).send().await?;
        parse_json(response).await
    }

    pub(crate) async fn personal_prompts(&self, update: Option<&serde_json::Value>) -> Result<serde_json::Value> {
        let url = format!("{}{}", self.base_url, PERSONAL_PROMPTS_PATH);
        let request = match update {
            Some(value) => self.http.put(url).json(value),
            None => self.http.get(url),
        };
        parse_json(request.bearer_auth(&self.token).send().await?).await
    }

    /// Returns `None` when the daemon requires a configured language model for this operation.
    pub(crate) async fn start_session_organization(&self, request: &SessionOrganizationRequest) -> Result<Option<serde_json::Value>> {
        let resp = self.http.post(format!("{}{}", self.base_url, SESSION_ORGANIZATION_PATH))
            .bearer_auth(&self.token).json(request).send().await?;
        if resp.status() == reqwest::StatusCode::PRECONDITION_FAILED {
            return Ok(None);
        }
        parse_json(resp).await.map(Some)
    }

    pub(crate) async fn session_organization(&self, target: &SessionOrganizationTarget) -> Result<serde_json::Value> {
        let resp = self.http.get(format!("{}{}", self.base_url, SESSION_ORGANIZATION_PATH))
            .bearer_auth(&self.token).query(target).send().await?;
        parse_json(resp).await
    }

    pub(crate) async fn save_session_annotation(&self, request: &SaveSessionAnnotation) -> Result<serde_json::Value> {
        let response = self.http.post(format!("{}{}", self.base_url, SESSION_SAVE_ANNOTATION_PATH))
            .bearer_auth(&self.token).json(request).send().await?;
        parse_json(response).await
    }

    pub(crate) async fn save_session_wiki(&self, request: &SaveSessionWiki) -> Result<serde_json::Value> {
        let response = self.http.post(format!("{}{}", self.base_url, SESSION_SAVE_WIKI_PATH))
            .bearer_auth(&self.token).json(request).send().await?;
        parse_json(response).await
    }

    pub(crate) async fn manage_content(&self, wiki: bool, id: &str, args: &serde_json::Value) -> Result<serde_json::Value> {
        let kind = if wiki { "wiki" } else { "memories" };
        let mut url = reqwest::Url::parse(&format!("{}/v1/{kind}", self.base_url))?;
        {
            let mut segments = url.path_segments_mut().map_err(|_| anyhow!("Invalid daemon URL"))?;
            if wiki { segments.extend(id.split('/')); } else { segments.push(id); }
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

    pub async fn peek_session(&self, session_id: &str) -> Result<SessionDetailResponse> {
        let mut url = reqwest::Url::parse(&format!("{}/v1/sessions", self.base_url))?;
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("invalid daemon session URL"))?
            .push(session_id);
        let resp = self
            .http
            .get(url)
            .bearer_auth(&self.token)
            .send()
            .await?;
        parse_json(resp).await
    }

    pub(crate) async fn search_sessions(
        &self, agent: Option<&str>, q: &str, offset: usize, names_only: bool,
    ) -> Result<serde_json::Value> {
        let mut request = self.http.get(format!("{}/v1/memory/chain", self.base_url))
            .query(&[("q", q), ("offset", &offset.to_string())]);
        if let Some(agent) = agent {
            request = request.query(&[("agent", agent)]);
        }
        if names_only {
            request = request.query(&[("names_only", true)]);
        }
        parse_json(request.bearer_auth(&self.token).send().await?).await
    }

    pub(crate) async fn session_turns(
        &self, session_id: &str, query: &impl serde::Serialize,
    ) -> Result<serde_json::Value> {
        let mut url = reqwest::Url::parse(&format!("{}/v1/sessions", self.base_url))?;
        url.path_segments_mut().map_err(|_| anyhow!("invalid daemon session URL"))?
            .push(session_id).push("turns");
        let response = self.http.get(url).query(query).bearer_auth(&self.token).send().await?;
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
            .get(format!("{}/v1/wiki/{}", self.base_url, slug.trim_start_matches('/')))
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
    use crate::protocol::types::{SessionOrganizationAction, SessionOrganizationRequest, SessionOrganizationTarget, SESSION_ORGANIZATION_PATH};
    use axum::{http::StatusCode, response::IntoResponse, routing::post, Json, Router};
    use reqwest::Client;
    use serde_json::json;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn organization_keeps_other_errors_distinct_from_a_missing_model() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let routes = Router::new().route(SESSION_ORGANIZATION_PATH, post(
            |Json(request): Json<SessionOrganizationRequest>| async move {
                match request.target.session_id.as_str() {
                    "no-model" => (StatusCode::PRECONDITION_FAILED, "Enable a language model").into_response(),
                    "out-of-scope" => (StatusCode::NOT_FOUND, "Conversation belongs to another project").into_response(),
                    _ => (StatusCode::ACCEPTED, Json(json!({ "started": true }))).into_response(),
                }
            },
        ));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let client = DaemonClient { base_url, http: Client::new(), token: "test-token".into() };
        let request = |id: &str| SessionOrganizationRequest {
            target: SessionOrganizationTarget { session_id: id.into(), workspace_path: None },
            action: SessionOrganizationAction::Annotations,
            confirm: true,
            dry_run: false,
            max_input_tokens_budget: None,
        };
        assert!(client.start_session_organization(&request("no-model")).await.unwrap().is_none());
        let blocked = client.start_session_organization(&request("out-of-scope")).await.unwrap_err();
        assert!(blocked.to_string().contains("404"));
        assert_eq!(
            client.start_session_organization(&request("ready")).await.unwrap(),
            Some(json!({ "started": true })),
        );
        server.abort();
    }
}
