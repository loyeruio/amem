//! Read-only bridge from the current private report to a confirmed writing job.
//! Never serialize an Observation, its feedback, or the report history into a prompt.
use super::super::{editorial::SharePrivacy, pi, Api, AppState};
use super::{destination, load, safe, Observation, DIMENSIONS};
use crate::config::sha256_hex;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(in super::super) struct Plan(Vec<Observation>);

impl Plan {
    pub(in super::super) fn prepare(
        state: &AppState,
        revision: Option<&str>,
        model: Option<&str>,
        target: Option<&str>,
    ) -> Api<Self> {
        let Some(revision) = revision else {
            return Ok(Self::default());
        };
        let report = load(state)
            .filter(|r| {
                !revision.is_empty()
                    && r.revision == revision
                    && model == Some(destination(state).as_str())
            })
            .ok_or((
                StatusCode::CONFLICT,
                "Observations or model changed. Refresh and review again.",
            ))?;
        let mut plan = Self::select(report.items, target);
        plan.0.retain(|row| {
            state
                .store
                .get_session_detail(&row.session_id)
                .ok()
                .flatten()
                .is_some_and(|source| {
                    let owner = source.session.agent_product;
                    row.agent.eq_ignore_ascii_case(&owner)
                        || (row.agent == "grok-build" && owner.eq_ignore_ascii_case("cursor"))
                })
        });
        Ok(plan)
    }

    fn select(items: Vec<Observation>, target: Option<&str>) -> Self {
        let mut seen = HashSet::new();
        Self(
            items
                .into_iter()
                .filter(|row| {
                    row.available
                        && row.turn_index > 0
                        && !row.session_id.is_empty()
                        && target.is_none_or(|agent| agent == row.agent)
                        && DIMENSIONS.contains(&row.dimension.as_str())
                        && row.feedback.as_ref().is_none_or(|f| f.allows_guidance())
                        && (6..=100).contains(&row.quote.chars().count())
                        && (8..=360).contains(&row.impression.chars().count())
                        && safe(&row.impression)
                        && safe(&row.quote)
                        && seen.insert(row.dimension.clone())
                })
                .take(DIMENSIONS.len())
                .collect(),
        )
    }

    pub(in super::super) fn estimated_input(&self) -> u64 {
        self.0
            .iter()
            .map(|row| (row.impression.len() + row.session_id.len() + 320) as u64)
            .sum()
    }

    pub(in super::super) async fn verify(
        self,
        research: &pi::Research,
        privacy: &SharePrivacy,
        running: &AtomicBool,
    ) -> Perspectives {
        let mut verified = Perspectives::default();
        for row in self.0 {
            if !running.load(Ordering::Relaxed) {
                break;
            }
            if !privacy.safe(&row.impression) {
                continue;
            }
            let page = research
                .card_evidence(&row.session_id, Some(row.turn_index))
                .await;
            verified.check(row, page);
        }
        verified
    }
}

struct Perspective {
    agent: String,
    dimension: String,
    interpretation: String,
    turn: pi::ReadQuote,
}

#[derive(Default)]
pub(in super::super) struct Perspectives(Vec<Perspective>);

impl Perspectives {
    fn check(&mut self, row: Observation, page: Vec<pi::ReadQuote>) {
        if let Some(turn) = page.into_iter().find(|turn| {
            turn.session_id == row.session_id
                && turn.turn_index == row.turn_index
                && turn.is_card_evidence()
                && turn.text.contains(&row.quote)
                && safe(&turn.text)
        }) {
            self.0.push(Perspective {
                agent: row.agent,
                dimension: row.dimension,
                interpretation: row.impression,
                turn,
            });
        }
    }

    pub(in super::super) fn turns(&self) -> impl Iterator<Item = (&str, &pi::ReadQuote)> {
        self.0.iter().map(|p| (p.agent.as_str(), &p.turn))
    }

    pub(in super::super) fn readings(&self, agent: &str) -> Vec<Value> {
        self.0
            .iter()
            .filter(|p| p.agent == agent)
            .map(|p| {
                json!({
                    "dimension": p.dimension, "interpretation": p.interpretation,
                    "session_id": p.turn.session_id, "turn_index": p.turn.turn_index,
                })
            })
            .collect()
    }

    pub(in super::super) fn interpretation(&self, turn: &pi::ReadQuote) -> Option<Value> {
        self.0
            .iter()
            .find(|p| p.turn.session_id == turn.session_id && p.turn.turn_index == turn.turn_index)
            .map(|p| json!({"dimension":p.dimension, "interpretation":p.interpretation}))
    }

    pub(in super::super) fn fingerprint(&self, instructions: &str) -> String {
        let readings: Vec<_> = self
            .0
            .iter()
            .map(|p| (&p.agent, &p.dimension, &p.interpretation, &p.turn))
            .collect();
        sha256_hex(&json!(["perspectives-v1", instructions, readings]).to_string())
    }
}
