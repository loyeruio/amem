use super::{edge, failed, load_settings, save_settings, Api, Change, Runtime, Settings};
use crate::config::{self, AppConfig};
use crate::storage::project_identity::{validate_projects, Project, ProjectIndex};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Consent {
    binding: String,
    enabled: bool,
}

#[derive(Clone, Default)]
pub(super) struct Boundaries {
    pub projects: Vec<Project>,
    pub index: Arc<ProjectIndex>,
    pub origins: Value,
    link: Option<(String, Arc<RwLock<bool>>)>,
}

pub(super) fn endpoint(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

pub(super) fn valid_target(url: &str) -> bool {
    url.is_empty()
        || reqwest::Url::parse(url).is_ok_and(|u| {
            matches!(u.scheme(), "https" | "http")
                && u.host().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
}

impl Boundaries {
    pub(super) async fn load(
        settings: &Settings,
        link: Option<&edge::EdgeLink>,
        path: &Path,
        cfg: &mut AppConfig,
    ) -> Self {
        let mut hub = Vec::new();
        let mut result = Self {
            projects: settings.projects.clone(),
            index: Arc::new(ProjectIndex::new(settings.projects.clone())),
            origins: json!({}),
            link: None,
        };
        if let Some(link) = link {
            let id = link.binding_id();
            let enabled = settings
                .consent
                .as_ref()
                .map_or(link.sequence_base.is_none(), |grant| {
                    grant.binding == id && grant.enabled
                });
            *link.sending.write().await = enabled;
            result.link = Some((id, link.sending.clone()));
            if enabled {
                match edge::fetch_model_defaults(link, path, cfg).await {
                    Ok(groups) => hub = groups,
                    Err(_) => {
                        tracing::warn!("Hub defaults unavailable, using local model configuration")
                    }
                }
            }
        }
        let yaml = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_yaml::from_slice::<serde_yaml::Value>(&bytes).ok())
            .unwrap_or_default();
        settings.apply(cfg);
        macro_rules! record {
            ($name:ident) => {{
                let group = stringify!($name);
                let personal = settings.models.$name.as_ref();
                let inherited = if hub.contains(&group) { "hub" } else if yaml.get(group).is_some() { "config" } else { "default" };
                let origin = if personal.is_some() { "personal" } else { inherited };
                let model = &cfg.$name;
                let key = if config::resolve_credentials(model.api_key.as_ref(), "").is_configured() {
                    if personal.is_some_and(|v| v.api_key.is_some()) { "personal" } else { inherited }
                } else if config::resolve_credentials(None, &model.api_key_env).is_configured() {
                    "environment"
                } else { "none" };
                result.origins[group] = json!({"endpoint":origin,"credential":key});
            }};
        }
        record!(llm);
        record!(embedding);
        record!(reranker);
        record!(decision);
        result
    }

    pub(super) fn annotate(index: &ProjectIndex, session: &mut Value) {
        if let Some(path) = session["workspace_path"].as_str().filter(|s| !s.is_empty()) {
            let Some(hash) = config::workspace_hash(Some(path)) else {
                return;
            };
            if let Some(project) = index.group(&hash) {
                session["project_id"] = json!(format!("local:{}", project.id));
                session["project_label"] = json!(project.name);
            } else {
                session["project_id"] = json!(format!("workspace:{hash}"));
            }
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Groups {
    projects: Vec<Project>,
}

pub(super) async fn save_projects(
    State(runtime): State<Runtime>,
    Json(input): Json<Groups>,
) -> Api<StatusCode> {
    let _lock = runtime.begin_edit().await?;
    let mut settings = load_settings().map_err(|_| failed())?;
    let old = settings.projects;
    settings.projects = tokio::task::spawn_blocking(move || validate_projects(input.projects, &old))
        .await.map_err(|_| failed())?
        .map_err(|_| (StatusCode::BAD_REQUEST, "Invalid project name or directory. Use distinct names and existing absolute paths, each in one project."))?;
    save_settings(&settings).map_err(|_| failed())?;
    runtime.schedule(Change::Reload)?;
    Ok(StatusCode::ACCEPTED)
}

const CHANGED: (StatusCode, &str) = (
    StatusCode::CONFLICT,
    "Pairing changed. Restart Amem and review the destination.",
);

pub(super) async fn preview(State(runtime): State<Runtime>) -> Api<impl IntoResponse> {
    let mut data = json!({"paired":false});
    if let Some((id, gate)) = &runtime.boundaries.link {
        let link = edge::load().map_err(|_| CHANGED)?;
        if link.binding_id() != *id {
            return Err(CHANGED);
        }
        data = tokio::task::spawn_blocking(move || link.preview())
            .await
            .map_err(|_| failed())?
            .map_err(|_| failed())?;
        data["paired"] = json!(true);
        data["enabled"] = json!(*gate.read().await);
    } else if config::data_dir().join("machine.key").exists() {
        return Err(CHANGED);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(data)))
}

pub(super) async fn set_sync(
    State(runtime): State<Runtime>,
    Json(input): Json<Consent>,
) -> Api<StatusCode> {
    let _edit = runtime.begin_edit().await?;
    let (id, gate) = runtime.boundaries.link.as_ref().ok_or(CHANGED)?;
    let mut permit = gate.write().await;
    if input.binding != *id || edge::load().map_err(|_| CHANGED)?.binding_id() != *id {
        return Err(CHANGED);
    }
    let mut settings = load_settings().map_err(|_| failed())?;
    let enable = input.enabled;
    settings.consent = Some(input);
    save_settings(&settings).map_err(|_| failed())?;
    // Reload to pick up Hub defaults on opt-in. Only the new worker may send.
    *permit = false;
    if enable {
        runtime.schedule(Change::Reload)?;
    }
    Ok(StatusCode::ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::{valid_target, Settings};
    use crate::config::{ApiKey, AppConfig};
    use crate::personal::Model;

    #[test]
    fn endpoint_changes_do_not_inherit_config_or_environment_keys() {
        for clear in [true, false] {
            let mut cfg = AppConfig::default();
            cfg.llm.base_url = "https://example.org/v1".to_string();
            cfg.llm.api_key = Some(ApiKey::from("previous"));
            let mut settings = Settings::default();
            settings.models.llm = Some(Model {
                enabled: true,
                model: "local".into(),
                base_url: if clear {
                    cfg.llm.base_url.clone()
                } else {
                    "https://example.org/v2".into()
                },
                api_key: clear.then(String::new),
                timeout_ms: None,
                dimensions: None,
                request_dimensions: None,
            });
            cfg.decision.base_url.clone_from(&cfg.llm.base_url);
            cfg.decision.api_key = Some(ApiKey::from("previous-decision"));
            settings.models.decision.clone_from(&settings.models.llm);
            settings.apply(&mut cfg);
            assert!(cfg.decision.api_key.is_none() && cfg.decision.api_key_env.is_empty());
            assert!(cfg.llm.api_key.is_none() && cfg.llm.api_key_env.is_empty());
        }
        assert!(!valid_target("https://user:password@service.test"));
        assert!(!valid_target("https://service.test?api_key=hidden"));
        assert!(valid_target("http://127.0.0.1:10000/v1"));
    }
}
