use crate::config::AppConfig;
use crate::protocol::http_client::DaemonClient;
use crate::protocol::types::{DuplexRecallResponse, RecallRequest};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::Instant;

#[derive(Deserialize)]
struct Suite {
    cases: Vec<Case>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Exact,
    Paraphrase,
    Temporal,
    Negative,
}

#[derive(Deserialize)]
struct Case {
    id: String,
    kind: Kind,
    query: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    workspace_path: Option<String>,
    #[serde(default)]
    expected: Vec<String>,
    #[serde(default)]
    forbidden: Vec<String>,
}

#[derive(Serialize)]
struct CaseResult {
    id: String,
    kind: Kind,
    passed: bool,
    hit_at_5: Option<bool>,
    negative_has_hits: Option<bool>,
    latency_ms: f64,
    estimated_context_tokens: usize,
    degraded_mode: bool,
}

#[derive(Serialize)]
struct Report {
    hit_at_5: Option<f64>,
    negative_false_positive_rate: Option<f64>,
    p95_latency_ms: f64,
    mean_estimated_context_tokens: f64,
    failed_cases: usize,
    cases: Vec<CaseResult>,
}

pub(crate) async fn run(cfg: &AppConfig, path: &Path, json: bool) -> Result<()> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("read evaluation fixture {}", path.display()))?;
    let suite: Suite = serde_yaml::from_str(&raw).context("parse evaluation fixture")?;
    ensure!(
        !suite.cases.is_empty(),
        "evaluation fixture contains no cases"
    );
    let mut ids = HashSet::new();
    for case in &suite.cases {
        ensure!(
            !case.id.trim().is_empty() && ids.insert(case.id.as_str()),
            "evaluation case IDs must be unique and nonempty"
        );
        ensure!(
            !case.query.trim().is_empty(),
            "evaluation case {} is missing its query",
            case.id
        );
        ensure!(
            matches!(case.kind, Kind::Negative) == case.expected.is_empty(),
            "case {} must declare expected targets only for positive questions",
            case.id
        );
        ensure!(
            !matches!(case.kind, Kind::Temporal) || !case.forbidden.is_empty(),
            "temporal case {} must declare expired or superseded targets",
            case.id
        );
    }
    let client = DaemonClient::from_config(cfg)?;
    let mut cases = Vec::with_capacity(suite.cases.len());
    for case in suite.cases {
        let started = Instant::now();
        let response = client
            .recall(&RecallRequest {
                exclude_memory_ids: Default::default(),
                query: case.query.clone(),
                keywords: case.keywords.clone(),
                workspace_path: case.workspace_path.clone(),
                source_agent: "amem-eval".into(),
                session_id: None,
                top_k: 5,
                wiki_top_k: 5,
                local_only: false,
                include_session_excerpt: false,
                deep_search: false,
            })
            .await
            .with_context(|| format!("recall for case {}", case.id))?;
        cases.push(assess(
            case,
            &response,
            started.elapsed().as_secs_f64() * 1000.0,
        ));
    }
    let mut durations: Vec<_> = cases.iter().map(|case| case.latency_ms).collect();
    durations.sort_unstable_by(f64::total_cmp);
    let count = cases.len();
    let report = Report {
        hit_at_5: rate(cases.iter().filter_map(|case| case.hit_at_5)),
        negative_false_positive_rate: rate(cases.iter().filter_map(|case| case.negative_has_hits)),
        p95_latency_ms: durations[(count * 95).div_ceil(100) - 1],
        mean_estimated_context_tokens: cases
            .iter()
            .map(|case| case.estimated_context_tokens)
            .sum::<usize>() as f64
            / count as f64,
        failed_cases: cases.iter().filter(|case| !case.passed).count(),
        cases,
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        let percentage =
            |value: Option<f64>| value.map_or_else(|| "—".into(), |n| format!("{:.1}%", n * 100.0));
        println!("Hit@5 {} · negative false positives {} · P95 {:.1} ms · estimated context {:.1} tokens",
            percentage(report.hit_at_5), percentage(report.negative_false_positive_rate),
            report.p95_latency_ms, report.mean_estimated_context_tokens);
        for case in &report.cases {
            println!(
                "{} {} {:.1} ms{}",
                if case.passed { "PASS" } else { "FAIL" },
                case.id,
                case.latency_ms,
                if case.degraded_mode {
                    " · degraded"
                } else {
                    ""
                }
            );
        }
    }
    ensure!(
        report.failed_cases == 0,
        "{} evaluation cases failed",
        report.failed_cases
    );
    Ok(())
}

fn assess(case: Case, response: &DuplexRecallResponse, latency_ms: f64) -> CaseResult {
    let contains = |targets: &[String], depth| {
        response
            .memory_hits
            .iter()
            .take(depth)
            .any(|hit| targets.contains(&hit.memory_id))
            || response
                .wiki_hits
                .iter()
                .take(depth)
                .any(|hit| targets.contains(&hit.wiki_id) || targets.contains(&hit.slug))
    };
    let negative = matches!(case.kind, Kind::Negative);
    let has_hits = !response.memory_hits.is_empty() || !response.wiki_hits.is_empty();
    let depth = if matches!(case.kind, Kind::Exact) {
        3
    } else {
        5
    };
    let passed = if negative {
        !has_hits
    } else {
        contains(&case.expected, depth) && !contains(&case.forbidden, 5)
    };
    let tokens = response
        .memory_hits
        .iter()
        .map(|hit| hit.compact_line.as_str())
        .chain(
            response
                .wiki_hits
                .iter()
                .flat_map(|hit| [hit.title.as_str(), hit.compact_summary.as_str()]),
        )
        .chain(
            response
                .peer_sessions
                .iter()
                .map(|session| session.rolling_digest.as_str()),
        )
        .map(estimate_tokens)
        .sum();
    CaseResult {
        id: case.id,
        kind: case.kind,
        passed,
        hit_at_5: (!negative).then(|| contains(&case.expected, 5)),
        negative_has_hits: negative.then_some(has_hits),
        latency_ms,
        estimated_context_tokens: tokens,
        degraded_mode: response.degraded_mode,
    }
}

fn estimate_tokens(text: &str) -> usize {
    let mut ascii = 0;
    let mut unicode = 0;
    for character in text.chars() {
        if character.is_ascii() {
            ascii += 1;
        } else {
            unicode += 1;
        }
    }
    usize::div_ceil(ascii, 4) + unicode
}

fn rate(outcomes: impl Iterator<Item = bool>) -> Option<f64> {
    let (count, hit) = outcomes.fold((0, 0), |(count, hit), yes| {
        (count + 1, hit + usize::from(yes))
    });
    if count == 0 {
        return None;
    }
    Some(hit as f64 / count as f64)
}
