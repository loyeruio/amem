use super::{ApiError, ApiResult, Hub};
use crate::daemon::server::execute_consolidation;
use crate::protocol::types::{ConsolidateRequest, ConsolidateResponse};
use axum::{extract::State, http::{HeaderMap, StatusCode}, Json};
use crate::wiki::distiller::WikiProgress;
use serde::Serialize;
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tracing::warn;

const COMPLETED_TTL: Duration = Duration::from_secs(60 * 30);
const MAX_RECENT_ACCOUNTS: usize = 64;

#[derive(Clone, Default)]
pub(super) struct Jobs(Arc<Mutex<HashMap<String, Record>>>);

struct Record {
    job: Job,
    updated: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase { Waiting, Running, Succeeded, Failed }

#[derive(Clone, Debug, Serialize)]
pub(super) struct Job {
    id: String,
    phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<ConsolidateResponse>,
    wiki_progress: Option<WikiProgress>,
}

impl Phase {
    fn active(self) -> bool { matches!(self, Self::Waiting | Self::Running) }
}

impl Jobs {
    fn latest(&self, user: &str) -> Option<Job> {
        let map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.get(user)
            .filter(|v| v.job.phase.active() || v.updated.elapsed() < COMPLETED_TTL)
            .map(|v| v.job.clone())
    }

    fn admit(&self, user: &str, slots: Arc<tokio::sync::Semaphore>)
        -> ApiResult<(Job, Option<tokio::sync::OwnedSemaphorePermit>)>
    {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, v| v.job.phase.active() || v.updated.elapsed() < COMPLETED_TTL);
        if let Some(record) = map.get(user).filter(|v| v.job.phase.active()) {
            return Ok((record.job.clone(), None));
        }
        let slot = slots.try_acquire_owned().map_err(|_| {
            ApiError(StatusCode::TOO_MANY_REQUESTS, "Another consolidation is running")
        })?;
        if map.len() >= MAX_RECENT_ACCOUNTS && !map.contains_key(user) {
            let oldest = map.iter().filter(|(_, v)| !v.job.phase.active())
                .min_by_key(|(_, v)| v.updated).map(|(k, _)| k.clone());
            if let Some(oldest) = oldest { map.remove(&oldest); }
        }
        let job = Job { id: ulid::Ulid::new().to_string(), phase: Phase::Waiting, result: None, wiki_progress: None };
        map.insert(user.to_string(), Record { job: job.clone(), updated: Instant::now() });
        Ok((job, Some(slot)))
    }

    fn progress(&self, user: &str, id: &str, progress: &WikiProgress) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = map.get_mut(user).filter(|v| v.job.id == id && v.job.phase == Phase::Running) {
            record.job.wiki_progress = Some(progress.clone());
            record.updated = Instant::now();
        }
    }

    fn set(&self, user: &str, id: &str, phase: Phase, result: Option<ConsolidateResponse>) {
        let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(record) = map.get_mut(user).filter(|v| v.job.id == id) {
            record.job.phase = phase;
            record.job.result = result;
            record.updated = Instant::now();
        }
    }
}

pub(super) async fn latest(State(hub): State<Hub>, headers: HeaderMap) -> ApiResult<Json<Option<Job>>> {
    let account = hub.account(&headers)?;
    Ok(Json(hub.consolidation_jobs.latest(&account.user_id)))
}

pub(super) async fn start(
    State(hub): State<Hub>, headers: HeaderMap, Json(req): Json<ConsolidateRequest>,
) -> ApiResult<(StatusCode, Json<Job>)> {
    let user = hub.account(&headers)?.user_id;
    let (job, slot) = hub.consolidation_jobs.admit(&user, hub.consolidation_slots.clone())?;
    let Some(slot) = slot else { return Ok((StatusCode::ACCEPTED, Json(job))); };
    let id = job.id.clone();
    tokio::spawn(async move {
        let runner_hub = hub.clone();
        let runner_user = user.clone();
        let runner_id = id.clone();
        let work = tokio::spawn(async move {
            let tenant = runner_hub.tenant(&runner_user).await?;
            tenant.ensure_graph().await?;
            let _update = tenant.embedding.lock().await;
            runner_hub.consolidation_jobs.set(&runner_user, &runner_id, Phase::Running, None);
            let report = |progress: &WikiProgress| runner_hub.consolidation_jobs.progress(&runner_user, &runner_id, progress);
            execute_consolidation(&tenant.state, req, Some(&report)).await
        }).await;
        match work {
            Ok(Ok(result)) => hub.consolidation_jobs.set(&user, &id, Phase::Succeeded, Some(result)),
            Ok(Err(cause)) => {
                warn!(job_id = %id, error = %cause, "Background consolidation failed");
                hub.consolidation_jobs.set(&user, &id, Phase::Failed, None);
            }
            Err(_) => {
                warn!(job_id = %id, "Background consolidation worker interrupted");
                hub.consolidation_jobs.set(&user, &id, Phase::Failed, None);
            }
        }
        drop(slot);
    });
    Ok((StatusCode::ACCEPTED, Json(job)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dedupes_per_account_and_bounds_global_work() {
        let jobs = Jobs::default();
        let slots = Arc::new(tokio::sync::Semaphore::new(1));
        let (a, permit) = jobs.admit("a", slots.clone()).ok().unwrap();
        assert_eq!(a.phase, Phase::Waiting);
        let (same, duplicate) = jobs.admit("a", slots.clone()).ok().unwrap();
        assert_eq!(same.id, a.id);
        assert!(duplicate.is_none());
        assert!(jobs.latest("b").is_none());
        assert_eq!(jobs.admit("b", slots.clone()).err().unwrap().0, StatusCode::TOO_MANY_REQUESTS);
        jobs.set("a", &a.id, Phase::Succeeded, None);
        drop(permit);
        let (later, _) = jobs.admit("a", slots).ok().unwrap();
        assert_ne!(a.id, later.id);
    }
}
