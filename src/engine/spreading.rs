use crate::collector::memory_gate::{fact_text, safely_equivalent};
#[cfg(test)]
use crate::config::workspace_hash;
use crate::config::{now_ts, SpreadingConfig};
use crate::embedding::openai_compat::EmbeddingClient;
use crate::embedding::reranker::RerankerClient;
use crate::engine::compressor::extract_fallback_keywords;
use crate::engine::graph::refresh;
use crate::engine::graph::{NeuronGraph, NodeRef};
use crate::engine::lexical::{
    english_text, has_han, is_file_identifier, keyword_terms, matches_keyword, technical_anchors,
};
use crate::engine::preferences::{continuity_request, profile_topics, PreferenceTopic};
use crate::engine::semantic;
use crate::protocol::types::*;
use crate::storage::project_identity::ProjectScope;
use crate::storage::sqlite::{SqliteStore, StoredMemoryRow, StoredWikiRow};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

mod decision;
pub(crate) use decision::DecisionPass;

const MAX_TRACE_SEEDS: usize = 40;
const MAX_TRACE_EDGES_PER_HOP: usize = 120;
const DEEP_SEARCH_BUDGET: Duration = Duration::from_millis(1800);
const DEEP_EMBEDDING_BUDGET: Duration = Duration::from_millis(1275);
const REPEATED_SESSION_PENALTY: f32 = 0.48;
const REPEATED_PROJECT_PENALTY: f32 = 0.22;
const REPEATED_AGENT_PENALTY: f32 = 0.14;

struct KeywordCandidate<'a> {
    index: u32,
    score: f32,
    memory: &'a StoredMemoryRow,
    bigrams: HashSet<u64>,
}

fn ranked_keyword_memories(
    scored: Vec<(u32, f32)>,
    memories: &[StoredMemoryRow],
    limit: usize,
) -> Vec<(u32, f32)> {
    let mut candidates: Vec<_> = scored
        .into_iter()
        .map(|(index, score)| {
            let memory = &memories[index as usize];
            let fact = fact_text(&memory.compact_line);
            let automated = fact.starts_with("<teammate-message")
                && fact.contains("[Framework Auto-Notification]")
                || crate::quality::is_noise(fact);
            let chars: Vec<_> = fact
                .chars()
                .filter(|ch| ch.is_alphanumeric())
                .take(320)
                .map(|ch| ch.to_ascii_lowercase())
                .collect();
            let bigrams = chars
                .windows(2)
                .map(|pair| (u64::from(u32::from(pair[0])) << 32) | u64::from(u32::from(pair[1])))
                .collect();
            KeywordCandidate {
                index,
                score: if automated { score * 0.45 } else { score },
                memory,
                bigrams,
            }
        })
        .collect();
    let mut sessions: HashMap<&str, usize> = HashMap::new();
    let mut projects: HashMap<&str, usize> = HashMap::new();
    let mut agents: HashMap<&str, usize> = HashMap::new();
    let mut selected: Vec<KeywordCandidate<'_>> = Vec::new();
    while selected.len() < limit && !candidates.is_empty() {
        let display_score = |hit: &KeywordCandidate<'_>| {
            let source = hit.memory;
            let session = source
                .source_session_id
                .as_deref()
                .and_then(|key| sessions.get(key))
                .copied()
                .unwrap_or(0);
            let project = source
                .workspace_hash
                .as_deref()
                .and_then(|key| projects.get(key))
                .copied()
                .unwrap_or(0);
            let agent = agents
                .get(source.source_agent.as_str())
                .copied()
                .unwrap_or(0);
            hit.score
                / (1.0
                    + REPEATED_SESSION_PENALTY * session as f32
                    + REPEATED_PROJECT_PENALTY * project as f32
                    + REPEATED_AGENT_PENALTY * agent as f32)
        };
        let (position, _) = candidates
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                display_score(a)
                    .total_cmp(&display_score(b))
                    .then_with(|| b.index.cmp(&a.index))
            })
            .expect("nonempty keyword candidates");
        let hit = candidates.swap_remove(position);
        if let Some(session) = hit.memory.source_session_id.as_deref() {
            let duplicate = selected.iter().any(|chosen| {
                chosen.memory.source_session_id.as_deref() == Some(session)
                    && !hit.bigrams.is_empty()
                    && hit.bigrams.intersection(&chosen.bigrams).count() * 5
                        >= (hit.bigrams.len() + chosen.bigrams.len()) * 2
                    && safely_equivalent(
                        fact_text(&hit.memory.compact_line),
                        &chosen.memory.compact_line,
                    )
            });
            if duplicate {
                continue;
            }
            *sessions.entry(session).or_default() += 1;
        }
        if let Some(project) = hit.memory.workspace_hash.as_deref() {
            *projects.entry(project).or_default() += 1;
        }
        *agents.entry(hit.memory.source_agent.as_str()).or_default() += 1;
        selected.push(hit);
    }
    selected
        .into_iter()
        .map(|hit| (hit.index, hit.score))
        .collect()
}

#[derive(Serialize)]
pub struct RecallNode {
    pub id: String,
    pub label: String,
    pub degree: usize,
}

pub enum RecallStage<'a> {
    Seeds(&'a [TraceSeed]),
    Wave(&'a TraceWave, &'a [RecallNode]),
    Ranking,
}

fn trace_node_id(graph: &NeuronGraph, node: NodeRef) -> String {
    match node {
        NodeRef::Cue(index) => format!("cue:{}", graph.cue_ids[index as usize]),
        NodeRef::Memory(index) => format!("memory:{}", graph.mem_meta[index as usize].id),
        NodeRef::Wiki(index) => format!("wiki:{}", graph.wiki_meta[index as usize].id),
    }
}

fn trace_node_type(node: NodeRef) -> String {
    match node {
        NodeRef::Cue(_) => "cue",
        NodeRef::Memory(_) => "memory",
        NodeRef::Wiki(_) => "wiki",
    }
    .to_string()
}

fn trace_node_label(graph: &NeuronGraph, node: NodeRef) -> String {
    match node {
        NodeRef::Cue(index) => graph.cue_terms[index as usize].clone(),
        NodeRef::Memory(index) => graph.mem_meta[index as usize].compact_line.clone(),
        NodeRef::Wiki(index) => graph.wiki_meta[index as usize].title.clone(),
    }
}

fn rerank_trace(
    coarse_memories: &[MemoryHit],
    coarse_wikis: &[WikiHit],
    memories: &[MemoryHit],
    wikis: &[WikiHit],
) -> Vec<TraceRerank> {
    coarse_memories
        .iter()
        .enumerate()
        .map(|(index, hit)| {
            let after_rank = memories
                .iter()
                .position(|candidate| candidate.memory_id == hit.memory_id)
                .unwrap_or(index)
                + 1;
            let after_score = memories
                .iter()
                .find(|candidate| candidate.memory_id == hit.memory_id)
                .map(|candidate| candidate.score)
                .unwrap_or(hit.score);
            TraceRerank {
                node_id: format!("memory:{}", hit.memory_id),
                node_type: "memory".to_string(),
                before_rank: index + 1,
                after_rank,
                before_score: hit.score,
                after_score,
            }
        })
        .chain(coarse_wikis.iter().enumerate().map(|(index, hit)| {
            let after_rank = wikis
                .iter()
                .position(|candidate| candidate.wiki_id == hit.wiki_id)
                .unwrap_or(index)
                + 1;
            let after_score = wikis
                .iter()
                .find(|candidate| candidate.wiki_id == hit.wiki_id)
                .map(|candidate| candidate.score)
                .unwrap_or(hit.score);
            TraceRerank {
                node_id: format!("wiki:{}", hit.wiki_id),
                node_type: "wiki".to_string(),
                before_rank: index + 1,
                after_rank,
                before_score: hit.score,
                after_score,
            }
        }))
        .collect()
}

fn normalize_coarse_scores(scores: &[f32]) -> Vec<f32> {
    if scores.is_empty() || scores.iter().any(|score| !score.is_finite()) {
        return vec![0.0; scores.len()];
    }
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let min = scores.iter().copied().fold(f32::INFINITY, f32::min);
    let range = max - min;
    if max <= 0.0 || range <= f32::EPSILON {
        return vec![0.0; scores.len()];
    }
    scores
        .iter()
        .map(|score| ((*score - min) / range).clamp(0.0, 1.0))
        .collect()
}

fn compute_scope_bias(
    scope: &str,
    item_ws: Option<&str>,
    item_session: Option<&str>,
    req_ws: Option<&str>,
    req_session: Option<&str>,
) -> f32 {
    if let (Some(is), Some(rs)) = (item_session, req_session) {
        if is == rs {
            return 1.35;
        }
    }
    match scope {
        "project" => {
            if item_ws.is_some() && item_ws == req_ws {
                1.20
            } else {
                0.45
            }
        }
        "global" | "concept" => 1.00,
        "session" => 0.85,
        _ => 0.70,
    }
}

fn merge_rerank_scores(
    memory_hits: &mut [MemoryHit],
    wiki_hits: &mut [WikiHit],
    scores: &[f32],
    reranker: &RerankerClient,
) {
    let memory_count = memory_hits.len();
    let memory_coarse =
        normalize_coarse_scores(&memory_hits.iter().map(|hit| hit.score).collect::<Vec<_>>());
    let wiki_coarse =
        normalize_coarse_scores(&wiki_hits.iter().map(|hit| hit.score).collect::<Vec<_>>());
    for (index, hit) in memory_hits.iter_mut().enumerate() {
        hit.score = reranker.rerank_weight() * scores[index]
            + reranker.coarse_weight() * memory_coarse[index];
    }
    for (index, hit) in wiki_hits.iter_mut().enumerate() {
        hit.score = reranker.rerank_weight() * scores[memory_count + index]
            + reranker.coarse_weight() * wiki_coarse[index];
    }
    memory_hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    wiki_hits.sort_by(|a, b| b.score.total_cmp(&a.score));
}

async fn rerank_or_fallback(
    reranker: &RerankerClient,
    query: &str,
    memory_hits: &mut [MemoryHit],
    wiki_hits: &mut [WikiHit],
    mut degraded_mode: bool,
) -> bool {
    let documents: Vec<String> = memory_hits
        .iter()
        .map(|hit| hit.compact_line.clone())
        .chain(
            wiki_hits
                .iter()
                .map(|hit| format!("{}\n{}", hit.title, hit.compact_summary)),
        )
        .collect();
    if documents.is_empty() {
        return degraded_mode;
    }
    if !reranker.is_configured() {
        return true;
    }

    let rerank_result = tokio::time::timeout(
        Duration::from_millis(reranker.timeout_ms()),
        reranker.rerank(query, &documents),
    )
    .await;
    match rerank_result {
        Ok(Ok(scores)) => {
            // Semantic-only matches need support from the ranker. Its absolute
            // scores are model-specific, so keep both a floor and a relative margin.
            let threshold = scores
                .iter()
                .copied()
                .fold(0.01_f32, |top, score| top.max(score * 0.32));
            let confirmed: HashSet<_> = memory_hits
                .iter()
                .enumerate()
                .filter(|(index, hit)| {
                    semantic::awaiting_verification(&hit.triggered_by)
                        && scores[*index] >= threshold
                })
                .map(|(_, hit)| hit.memory_id.clone())
                .collect();
            let confirmed_wikis: HashSet<_> = wiki_hits
                .iter()
                .enumerate()
                .filter(|(index, hit)| {
                    semantic::awaiting_verification(&hit.triggered_by)
                        && scores[memory_hits.len() + index] >= threshold
                })
                .map(|(_, hit)| hit.wiki_id.clone())
                .collect();
            merge_rerank_scores(memory_hits, wiki_hits, &scores, reranker);
            for hit in memory_hits
                .iter_mut()
                .filter(|hit| confirmed.contains(&hit.memory_id))
            {
                hit.triggered_by
                    .retain(|reason| reason != semantic::CANDIDATE);
                hit.triggered_by.push("semantic_reranked".into());
            }
            for hit in wiki_hits
                .iter_mut()
                .filter(|hit| confirmed_wikis.contains(&hit.wiki_id))
            {
                hit.triggered_by
                    .retain(|reason| reason != semantic::CANDIDATE);
                hit.triggered_by.push("semantic_reranked".into());
            }
        }
        Ok(Err(error)) => {
            degraded_mode = true;
            tracing::warn!(
                model = reranker.model_name(),
                error = %error,
                "reranker failed; returning coarse recall snapshot"
            );
        }
        Err(_) => {
            degraded_mode = true;
            tracing::warn!(
                model = reranker.model_name(),
                timeout_ms = reranker.timeout_ms(),
                "reranker timed out; returning coarse recall snapshot"
            );
        }
    }
    degraded_mode
}

// Only use an explicit, single-name speaker label. Never infer a speaker
// from the agent name, and never let attribution create a candidate.
fn dialogue_weight(query: &str, fact: &str) -> f32 {
    let Some((speaker, statement)) = fact.split_once(": ") else {
        return 1.0;
    };
    if !(2..=32).contains(&speaker.len())
        || !speaker.as_bytes()[0].is_ascii_uppercase()
        || !speaker.as_bytes()[1..].iter().all(u8::is_ascii_lowercase)
    {
        return 1.0;
    }
    let named = query
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.eq_ignore_ascii_case(speaker));
    let weight = if named { 1.3 } else { 1.0 };
    if statement.trim_end().ends_with('?') {
        weight * 0.8
    } else {
        weight
    }
}

fn handoff_subject(query: &str) -> Option<&str> {
    let lower = query.to_ascii_lowercase();
    if !["接着", "接手", "继续", "handoff", "continue"]
        .iter()
        .any(|word| lower.contains(word))
    {
        return None;
    }
    [('「', '」'), ('“', '”'), ('"', '"')]
        .into_iter()
        .find_map(|(open, close)| {
            let (_, after_open) = query.split_once(open)?;
            let (subject, _) = after_open.split_once(close)?;
            let subject = subject.trim();
            (6..=80)
                .contains(&subject.chars().take(81).count())
                .then_some(subject)
        })
}

fn wiki_matches_context(wiki: &StoredWikiRow, scope: &ProjectScope) -> bool {
    scope.wiki(&wiki.slug, &wiki.scope, wiki.workspace_hash.as_deref())
}

fn memory_matches_context(
    memory: &StoredMemoryRow,
    scope: &ProjectScope,
    session: Option<&str>,
) -> bool {
    let same_workspace = scope.contains(memory.workspace_hash.as_deref());
    let workspace = scope.hashes.first();
    match memory.scope.as_str() {
        "global" => {
            !(memory.compact_code.starts_with("[GP") && memory.compact_code.ends_with("R]"))
        }
        "project" => workspace.is_none() || same_workspace,
        "session" | "ephemeral" => {
            session.is_some()
                && memory.source_session_id.as_deref() == session
                && (workspace.is_none() || same_workspace)
        }
        _ => false,
    }
}

pub(crate) struct RecallResources<'a> {
    pub store: &'a SqliteStore,
    pub graph: &'a Arc<RwLock<NeuronGraph>>,
    pub embedder: &'a EmbeddingClient,
    pub reranker: &'a RerankerClient,
    pub decision: &'a mut DecisionPass,
    pub cfg: &'a SpreadingConfig,
}

pub(crate) async fn duplex_recall(
    resources: RecallResources<'_>,
    req: &RecallRequest,
    trace_id: String,
    mut report: impl FnMut(RecallStage<'_>) + Send,
) -> Result<DuplexRecallOutcome> {
    let RecallResources {
        store,
        graph,
        embedder,
        reranker,
        decision,
        cfg,
    } = resources;
    let start = Instant::now();
    let excluded = &req.exclude_memory_ids;
    let profile = profile_topics(&req.query);
    if profile.is_some() || (req.keywords.is_empty() && crate::quality::is_noise(&req.query)) {
        let mut memory_hits = Vec::new();
        if let Some(topics) = profile {
            for topic in topics {
                if memory_hits.len() >= req.top_k {
                    break;
                }
                if let Some(hit) = store.personal_preference(topic)? {
                    if excluded.contains(&hit.memory_id) {
                        continue;
                    }
                    memory_hits.push(hit);
                }
            }
        }
        let seeds: Vec<_> = memory_hits
            .iter()
            .map(|hit| TraceSeed {
                node_id: format!("memory:{}", hit.memory_id),
                node_type: "memory".into(),
                label: fact_text(&hit.compact_line).into(),
                energy: 1.0,
                reasons: hit.triggered_by.clone(),
            })
            .collect();
        report(RecallStage::Seeds(&seeds));
        let latency_ms = start.elapsed().as_millis() as u64;
        let trace = RecallTrace {
            trace_id,
            created_at: now_ts(),
            query: req.query.clone(),
            source_agent: req.source_agent.clone(),
            session_id: req.session_id.clone(),
            workspace_path: req.workspace_path.clone(),
            latency_ms,
            degraded_mode: false,
            seeds,
            waves: Vec::new(),
            rerank: Vec::new(),
            memory_hits: memory_hits.clone(),
            wiki_hits: Vec::new(),
            continuity_sessions: Vec::new(),
            continuation: None,
        };
        return Ok(DuplexRecallOutcome {
            trace,
            response: DuplexRecallResponse {
                decision: None,
                memory_hits,
                wiki_hits: Vec::new(),
                peer_sessions: Vec::new(),
                continuity_sessions: Vec::new(),
                session_excerpts: Vec::new(),
                project_activity: None,
                continuation: None,
                progress_tail: None,
                latency_ms,
                degraded_mode: false,
            },
        });
    }
    let mut preferences = Vec::new();
    if req.top_k > 0 {
        let preference_limit = req.top_k.saturating_sub(1).max(1);
        for topic in PreferenceTopic::for_request(&req.query) {
            if let Some(hit) = store.personal_preference(topic)? {
                if excluded.contains(&hit.memory_id) {
                    continue;
                }
                preferences.push(hit);
                if preferences.len() == preference_limit {
                    break;
                }
            }
        }
    }
    let chinese_query = has_han(&req.query);
    let keyword_search = req
        .keywords
        .is_empty()
        .then(|| keyword_terms(&req.query))
        .flatten();
    let is_keyword = keyword_search.is_some();
    let anchors = technical_anchors(&req.query);
    let broad_keyword = keyword_search
        .as_deref()
        .is_some_and(|terms| matches!(terms, [term] if has_han(term) && term.chars().count() <= 3));
    let recording_lookup = keyword_search
        .as_ref()
        .is_some_and(|terms| terms.iter().any(|term| term == "录屏"));
    let model_deadline = tokio::time::Instant::from_std(start + DEEP_SEARCH_BUDGET);
    let scope = store.projects.scope(req.workspace_path.as_deref());
    let mut handoff_memories = Vec::new();
    if let Some(subject) = handoff_subject(&req.query) {
        for hash in &scope.hashes {
            handoff_memories.extend(
                store
                    .recent_project_handoff(hash, &req.source_agent, subject)
                    .unwrap_or_default(),
            );
        }
    }
    handoff_memories.retain(|id| !excluded.contains(id));
    refresh::ensure_async(graph, store, embedder.index()).await?;
    let paged = store.paged()?;
    let has_remote_projects = paged
        || req.workspace_path.is_some()
            && graph
                .read()
                .expect("graph lock poisoned")
                .mem_meta
                .iter()
                .any(|memory| {
                    memory
                        .workspace_hash
                        .as_ref()
                        .is_some_and(|hash| hash.starts_with("repo:"))
                });
    let has_remote_projects = has_remote_projects
        || (req.workspace_path.is_some()
            && graph
                .read()
                .expect("graph read lock poisoned")
                .wiki_meta
                .iter()
                .any(|wiki| {
                    wiki.workspace_hash
                        .as_ref()
                        .is_some_and(|hash| hash.starts_with("repo:"))
                }));
    let scope = if has_remote_projects && !scope.paths.is_empty() {
        tokio::task::spawn_blocking(move || scope.with_remotes()).await?
    } else {
        scope
    };
    let req_ws_hash = scope.hashes.first().map(String::as_str);

    let working_set = if paged {
        let db = store.clone();
        let request = req.clone();
        let model = embedder.index().clone();
        let project = scope.clone();
        let handoff = handoff_memories.clone();
        Some(
            tokio::task::spawn_blocking(move || {
                db.recall_page(&request, &model, &project, &handoff)
                    .map(|s| Arc::new(RwLock::new(NeuronGraph::from_snapshot(s))))
            })
            .await??,
        )
    } else {
        None
    };
    let graph = working_set.as_ref().unwrap_or(graph);
    let mut keywords = req.keywords.clone();
    if keywords.is_empty() {
        keywords = extract_fallback_keywords(&req.query, 6);
    }

    let mut lexical_matches = Vec::new();
    let mut local_confident = !handoff_memories.is_empty();
    let english_question = req.keywords.is_empty() && !is_keyword && english_text(&req.query);
    if chinese_query || english_question || is_keyword || paged || req.local_only {
        let g = graph.read().expect("graph read lock poisoned");
        let now = now_ts();
        let same_project = |workspace: Option<&str>| scope.contains(workspace);
        let matches = |terms: Option<&[String]>, fields: &[&str]| {
            terms.is_none_or(|terms| terms.iter().all(|term| matches_keyword(fields, term)))
                && anchors.iter().all(|term| matches_keyword(fields, term))
        };
        let candidates =
            g.lexical.search(
                &req.query,
                keyword_search.as_deref(),
                |node, terms| match node {
                    NodeRef::Memory(idx) => {
                        let memory = &g.mem_meta[idx as usize];
                        let valid = !excluded.contains(&memory.id)
                            && memory_matches_context(memory, &scope, req.session_id.as_deref())
                            && matches!(memory.status.as_str(), "active" | "consolidated")
                            && memory.valid_from <= now
                            && memory.valid_to.is_none_or(|end| end > now);
                        let fact = fact_text(&memory.compact_line);
                        let fields = if terms
                            .is_some_and(|terms| terms.iter().all(|term| term.is_ascii()))
                        {
                            [&memory.compact_line[..]]
                        } else {
                            [fact]
                        };
                        (valid && matches(terms, &fields)).then(|| {
                            same_project(memory.workspace_hash.as_deref())
                                || (req.session_id.is_some()
                                    && req.session_id == memory.source_session_id)
                        })
                    }
                    NodeRef::Wiki(idx) => {
                        let wiki = &g.wiki_meta[idx as usize];
                        (wiki_matches_context(wiki, &scope)
                            && matches(terms, &[&wiki.title, &wiki.compact_summary]))
                        .then(|| same_project(wiki.workspace_hash.as_deref()))
                    }
                    NodeRef::Cue(_) => None,
                },
            );
        local_confident |= candidates.first().is_some_and(|hit| hit.confident);
        // Stable IDs let scoring resolve against the newest snapshot after an external await.
        lexical_matches = candidates
            .into_iter()
            .filter_map(|hit| match hit.node {
                NodeRef::Memory(idx) => {
                    let memory = &g.mem_meta[idx as usize];
                    let fact = fact_text(&memory.compact_line);
                    let factor = if english_question {
                        dialogue_weight(&req.query, fact)
                    } else if recording_lookup
                        && (["召回", "检索", "搜索", "命中记忆", "关键词映射", "查证"]
                            .iter()
                            .any(|word| fact.contains(word)))
                    {
                        0.30
                    } else if broad_keyword
                        && ["必须", "严禁", "不得", "一字不改", "不可改"]
                            .iter()
                            .any(|marker| fact.contains(marker))
                        && [".json", ".yaml", ".md", ".csv", ".toml"]
                            .iter()
                            .any(|ext| fact.contains(ext))
                    {
                        1.30
                    } else {
                        1.0
                    };
                    Some(("memory", memory.id.clone(), hit.score * factor))
                }
                NodeRef::Wiki(idx) => {
                    let wiki = &g.wiki_meta[idx as usize];
                    let factor = if recording_lookup
                        && ["召回", "检索", "搜索"]
                            .iter()
                            .any(|word| wiki.title.contains(word))
                    {
                        0.48
                    } else {
                        1.0
                    };
                    Some(("wiki", wiki.id.clone(), hit.score * factor))
                }
                NodeRef::Cue(_) => None,
            })
            .collect();
    }
    let raw_identifier = match keyword_search.as_deref() {
        Some([term]) if !paged && lexical_matches.is_empty() && is_file_identifier(term) => {
            Some(term)
        }
        _ => None,
    };
    if let Some(identifier) = raw_identifier {
        for hash in scope
            .hashes
            .iter()
            .map(|s| Some(s.as_str()))
            .chain(scope.hashes.is_empty().then_some(None))
        {
            lexical_matches.extend(
                store
                    .exact_raw_identifier(identifier, hash, None, req.session_id.as_deref())?
                    .into_iter()
                    .filter(|id| !excluded.contains(id))
                    .map(|id| ("memory", id, 0.80)),
            );
        }
    }

    // Confidence in one result does not imply coverage of a multi-result
    // request. Keep lookup, expansion and the final response budget separate.
    if !is_keyword && anchors.is_empty() && raw_identifier.is_none() && handoff_memories.is_empty()
    {
        decision.allow(req, model_deadline);
    }
    let needs_semantics = !req.local_only
        && !local_confident
        && anchors.is_empty()
        && raw_identifier.is_none()
        && (!is_keyword || lexical_matches.is_empty());
    let explore = req.deep_search
        && !req.local_only
        && req.top_k > 1
        && !is_keyword
        && req.keywords.is_empty()
        && anchors.is_empty()
        && handoff_memories.is_empty()
        && !scope.hashes.is_empty()
        && reranker.is_configured();
    let has_facts = explore && embedder.is_configured() && {
        let g = graph.read().expect("graph read lock poisoned");
        let now = now_ts();
        g.facts.model == embedder.index().key
            && g.facts.items.iter().any(|(id, _)| {
                !excluded.contains(id)
                    && g.mem_id_to_idx.get(id).is_some_and(|idx| {
                        let m = &g.mem_meta[*idx as usize];
                        scope.contains(m.workspace_hash.as_deref())
                            && m.valid_from <= now
                            && m.valid_to.is_none_or(|end| end > now)
                    })
            })
    };
    let contested = explore
        && lexical_matches
            .iter()
            .filter(|(kind, _, _)| *kind == "memory")
            .count()
            > req.top_k;
    let deep = req.deep_search && (needs_semantics || has_facts || contested);
    let embed = req.deep_search && embedder.is_configured() && (needs_semantics || has_facts);
    let query_vec = if embed {
        let deadline = tokio::time::Instant::from_std(start + DEEP_EMBEDDING_BUDGET);
        tokio::time::timeout_at(deadline, embedder.embed_one(&req.query))
            .await
            .ok()
            .and_then(Result::ok)
    } else {
        None
    };
    let mut degraded_mode = embed && (query_vec.is_none() || (paged && !has_facts));

    // 2. Use FTS only for scripts outside the word index or explicit cue requests.
    // Taking a global prefix here would undo the scoped ranking above.
    let fts_hits = if !paged
        && !english_question
        && !is_keyword
        && !chinese_query
        && query_vec.is_none()
        && lexical_matches.is_empty()
    {
        store.fts5_search(&req.query, 10).unwrap_or_default()
    } else {
        Vec::new()
    };

    // 3. Pure in-memory seeding + multi-hop spreading activation (microseconds-milliseconds)
    let coarse_hits = {
        let g = graph.read().expect("graph read lock poisoned");
        let visible = |node| match node {
            NodeRef::Memory(idx) => {
                let memory = &g.mem_meta[idx as usize];
                !excluded.contains(&memory.id)
                    && memory_matches_context(memory, &scope, req.session_id.as_deref())
            }
            NodeRef::Wiki(idx) => wiki_matches_context(&g.wiki_meta[idx as usize], &scope),
            _ => true,
        };
        let mut energy: HashMap<NodeRef, f32> = HashMap::new();
        let mut trace: HashMap<NodeRef, Vec<String>> = HashMap::new();
        let mut eligible = HashMap::new();

        for (kind, id, score) in &lexical_matches {
            if let Some(node) = g.resolve_ref(kind, id).filter(|node| visible(*node)) {
                eligible.insert(node, *score);
                energy.insert(node, *score);
                let source = if raw_identifier.is_some() {
                    "raw_identifier"
                } else {
                    "lexical"
                };
                trace.insert(node, vec![source.to_string()]);
            }
        }

        for id in &handoff_memories {
            if let Some(node) = g.resolve_ref("memory", id).filter(|node| visible(*node)) {
                eligible.insert(node, 2.0);
                energy.insert(node, 1.0);
                trace
                    .entry(node)
                    .or_default()
                    .push("project_handoff".to_string());
            }
        }

        // A curated cue can legitimately name a fact without occurring in its wording.
        // Keep literal matches first, and never relax a multi-term intersection.
        if paged && lexical_matches.is_empty() {
            if let Some([term]) = keyword_search.as_deref() {
                if let Some(&id) = g.norm_term_to_idx.get(term) {
                    for edge in g.neighbors(NodeRef::Cue(id)).iter().take(48) {
                        if !matches!(edge.target, NodeRef::Cue(_)) && visible(edge.target) {
                            eligible.entry(edge.target).or_insert(0.80);
                            energy.entry(edge.target).or_insert(0.80);
                            trace
                                .entry(edge.target)
                                .or_default()
                                .push("exact_cue".into());
                        }
                    }
                }
            }
        }
        for cue_idx in g.match_exact_cues(&keywords) {
            let nref = NodeRef::Cue(cue_idx);
            energy.insert(nref, 1.0);
            trace
                .entry(nref)
                .or_default()
                .push(g.cue_terms[cue_idx as usize].clone());
        }

        if let Some(ref qv) = query_vec {
            let now = now_ts();
            let valid = |node| {
                if !visible(node) || eligible.contains_key(&node) {
                    return false;
                }
                if let NodeRef::Memory(index) = node {
                    let memory = &g.mem_meta[index as usize];
                    return matches!(memory.status.as_str(), "active" | "consolidated")
                        && memory.valid_from <= now
                        && memory.valid_to.is_none_or(|end| end > now);
                }
                true
            };
            let candidates = if needs_semantics {
                semantic::candidates(&g, qv, valid)
            } else {
                Vec::new()
            };
            let facts = if has_facts {
                semantic::fact_candidates(&g, &embedder.index().key, qv, valid)
            } else {
                Vec::new()
            };
            // Never demote a lexical hit or an already corroborated cue.
            for candidate in candidates.into_iter().chain(facts) {
                if eligible.contains_key(&candidate.node) {
                    continue;
                }
                eligible.insert(candidate.node, candidate.score);
                energy.insert(candidate.node, candidate.score);
                trace.insert(candidate.node, candidate.reasons);
            }
        }

        for (t_type, t_id) in &fts_hits {
            if let Some(nref) = g.resolve_ref(t_type, t_id).filter(|node| visible(*node)) {
                let entry = energy.entry(nref).or_insert(0.0);
                *entry = entry.max(0.75);
                trace.entry(nref).or_default().push("fts5".to_string());
            }
        }

        let mut seeds: Vec<TraceSeed> = energy
            .iter()
            .map(|(node, energy)| TraceSeed {
                node_id: trace_node_id(&g, *node),
                node_type: trace_node_type(*node),
                label: trace_node_label(&g, *node),
                energy: *energy,
                reasons: trace.get(node).cloned().unwrap_or_default(),
            })
            .collect();
        seeds.sort_by(|a, b| b.energy.total_cmp(&a.energy));
        seeds.truncate(MAX_TRACE_SEEDS - preferences.len());
        seeds.splice(
            0..0,
            preferences.iter().map(|hit| TraceSeed {
                node_id: format!("memory:{}", hit.memory_id),
                node_type: "memory".into(),
                label: fact_text(&hit.compact_line).into(),
                energy: 1.0,
                reasons: hit.triggered_by.clone(),
            }),
        );
        report(RecallStage::Seeds(&seeds));

        // Multi-hop spreading activation with fan-out penalty
        let mut waves = Vec::new();
        let mut frontier = energy.clone();
        for hop in 0..cfg.max_hops {
            let mut wave = TraceWave {
                hop: hop + 1,
                edges: Vec::new(),
            };
            let mut observed_nodes = HashSet::new();
            let mut next_frontier: HashMap<NodeRef, f32> = HashMap::new();
            for (node, act) in frontier {
                if act < 0.05 {
                    continue;
                }
                let deg = g.degree(node) as f32;
                let dense_cue_penalty = if matches!(node, NodeRef::Cue(_)) {
                    ((deg - 40.0) / 40.0).clamp(0.0, 1.0) * 0.25
                } else {
                    0.0
                };
                let penalty = deg.powf(cfg.fan_out_alpha + dense_cue_penalty);
                let src_labels = trace.get(&node).cloned().unwrap_or_default();

                for edge in g.neighbors(node) {
                    if !visible(edge.target) {
                        continue;
                    }
                    let propagated = cfg.gamma * edge.weight * act / penalty;
                    if propagated >= 0.03 {
                        if wave.edges.len() < MAX_TRACE_EDGES_PER_HOP {
                            observed_nodes.extend([node, edge.target]);
                            wave.edges.push(TraceEdge {
                                source: trace_node_id(&g, node),
                                target: trace_node_id(&g, edge.target),
                                weight: edge.weight,
                                propagated,
                            });
                        }
                        *next_frontier.entry(edge.target).or_insert(0.0) += propagated;
                        *energy.entry(edge.target).or_insert(0.0) += propagated;
                        let target_trace = trace.entry(edge.target).or_default();
                        for lbl in &src_labels {
                            if target_trace.len() < 5
                                && !target_trace.contains(lbl)
                                && !matches!(
                                    lbl.as_str(),
                                    semantic::CANDIDATE | semantic::CORROBORATED
                                )
                            {
                                target_trace.push(lbl.clone());
                            }
                        }
                    }
                }
            }
            frontier = next_frontier;
            if !wave.edges.is_empty() {
                let nodes: Vec<_> = observed_nodes
                    .into_iter()
                    .map(|node| RecallNode {
                        id: trace_node_id(&g, node),
                        label: trace_node_label(&g, node).chars().take(200).collect(),
                        degree: g.degree(node),
                    })
                    .collect();
                report(RecallStage::Wave(&wave, &nodes));
            }
            waves.push(wave);
        }

        let mut mem_scored: Vec<(u32, f32)> = Vec::new();
        let mut wiki_scored: Vec<(u32, f32)> = Vec::new();
        let mut semantic_memories = Vec::new();
        let mut semantic_wikis = Vec::new();

        let now = now_ts();
        for (node, spread_score) in energy {
            let lexical_score = eligible.get(&node).copied();
            if (is_keyword || english_question || chinese_query && req.keywords.is_empty())
                && lexical_score.is_none()
            {
                continue;
            }
            match node {
                NodeRef::Memory(idx) => {
                    let meta = &g.mem_meta[idx as usize];
                    if !visible(node)
                        || meta.status == "archived"
                        || meta.status == "compacted"
                        || meta.valid_from > now
                        || meta.valid_to.is_some_and(|valid_to| valid_to <= now)
                    {
                        continue;
                    }
                    let status_factor = if meta.status == "consolidated" {
                        0.60
                    } else {
                        1.0
                    };
                    let bias = if meta.scope == "project"
                        && scope.contains(meta.workspace_hash.as_deref())
                    {
                        1.25
                    } else {
                        compute_scope_bias(
                            &meta.scope,
                            meta.workspace_hash.as_deref(),
                            meta.source_session_id.as_deref(),
                            req_ws_hash,
                            req.session_id.as_deref(),
                        )
                    };
                    let graph_score =
                        spread_score * bias * status_factor + cfg.actr_beta * meta.base_activation;
                    let score = lexical_score.map_or(graph_score, |score| {
                        score + 0.035 * graph_score.clamp(0.0, 1.0)
                    });
                    if lexical_score.is_some() || score >= cfg.firing_threshold {
                        let target = if trace
                            .get(&node)
                            .is_some_and(|reasons| semantic::awaiting_verification(reasons))
                        {
                            &mut semantic_memories
                        } else {
                            &mut mem_scored
                        };
                        target.push((idx, score));
                    }
                }
                NodeRef::Wiki(idx) => {
                    if !visible(node) {
                        continue;
                    }
                    let meta = &g.wiki_meta[idx as usize];
                    let bias = if meta.scope == "project"
                        && scope.contains(meta.workspace_hash.as_deref())
                    {
                        1.25
                    } else {
                        compute_scope_bias(
                            &meta.scope,
                            meta.workspace_hash.as_deref(),
                            None,
                            req_ws_hash,
                            None,
                        )
                    };
                    let graph_score = spread_score * bias + cfg.actr_beta * meta.base_activation;
                    let score = lexical_score.map_or(graph_score, |score| {
                        score + 0.035 * graph_score.clamp(0.0, 1.0)
                    });
                    if lexical_score.is_some() || score >= cfg.firing_threshold {
                        let target = if trace
                            .get(&node)
                            .is_some_and(|reasons| semantic::awaiting_verification(reasons))
                        {
                            &mut semantic_wikis
                        } else {
                            &mut wiki_scored
                        };
                        target.push((idx, score));
                    }
                }
                NodeRef::Cue(_) => {}
            }
        }

        if is_keyword {
            mem_scored = ranked_keyword_memories(mem_scored, &g.mem_meta, req.top_k);
        } else {
            mem_scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        }
        wiki_scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        // Snapshot only eligible local candidates, before truncation. Neither the
        // normal result set nor the reranker's inputs change when judgment fails.
        let alternatives = if decision.available() {
            mem_scored
                .iter()
                .take(crate::embedding::decision::MAX_CANDIDATES)
                .copied()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        mem_scored.truncate(req.top_k.saturating_mul(reranker.candidate_multiplier()));
        wiki_scored.truncate(
            req.wiki_top_k
                .saturating_mul(reranker.candidate_multiplier()),
        );
        // Keep room for both retrieval methods without changing the local fallback.
        if deep {
            // Retain the original local order for deadline or model failures.
            // The ranker already caps direct inputs at ten.
            if !explore {
                mem_scored.truncate(req.top_k);
            }
            wiki_scored.truncate(req.wiki_top_k);
            semantic_memories
                .sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            semantic_wikis.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            if req.top_k > 0 {
                mem_scored.extend(semantic_memories.into_iter().take(8));
            }
            if req.wiki_top_k > 0 {
                wiki_scored.extend(semantic_wikis.into_iter().take(3));
            }
        }

        let make_hit = |(idx, score): (u32, f32)| {
            let m = &g.mem_meta[idx as usize];
            MemoryHit {
                memory_id: m.id.clone(),
                score,
                compact_code: m.compact_code.clone(),
                compact_line: m.compact_line.clone(),
                scope: m.scope.clone(),
                source_agent: m.source_agent.clone(),
                source_session_id: m.source_session_id.clone(),
                workspace_path: m.workspace_path.clone(),
                triggered_by: trace
                    .get(&NodeRef::Memory(idx))
                    .cloned()
                    .unwrap_or_default(),
            }
        };
        let memory_hits: Vec<MemoryHit> = mem_scored.into_iter().map(make_hit).collect();
        let alternatives: Vec<MemoryHit> = alternatives.into_iter().map(make_hit).collect();

        let wiki_hits: Vec<WikiHit> = wiki_scored
            .into_iter()
            .map(|(idx, score)| {
                let w = &g.wiki_meta[idx as usize];
                WikiHit {
                    wiki_id: w.id.clone(),
                    slug: w.slug.clone(),
                    score,
                    title: w.title.clone(),
                    compact_summary: w.compact_summary.clone(),
                    headings: w.headings.clone(),
                    triggered_by: trace.get(&NodeRef::Wiki(idx)).cloned().unwrap_or_default(),
                }
            })
            .collect();

        (memory_hits, wiki_hits, seeds, waves, alternatives)
    };

    let (mut memory_hits, mut wiki_hits, seeds, waves, alternatives) = coarse_hits;
    let coarse_memory_hits = memory_hits.clone();
    let coarse_wiki_hits = wiki_hits.clone();
    let has_candidates = !memory_hits.is_empty() || !wiki_hits.is_empty();
    let has_budget = model_deadline.saturating_duration_since(tokio::time::Instant::now())
        >= Duration::from_millis(80);
    if deep && has_budget && reranker.is_configured() && has_candidates {
        let mut local_memories = 0;
        memory_hits.retain(|hit| {
            if semantic::awaiting_verification(&hit.triggered_by) {
                return true;
            }
            local_memories += 1;
            local_memories <= 10
        });
        let mut local_wikis = 0;
        wiki_hits.retain(|hit| {
            if semantic::awaiting_verification(&hit.triggered_by) {
                return true;
            }
            local_wikis += 1;
            local_wikis <= 4
        });
        report(RecallStage::Ranking);
        let rerank = rerank_or_fallback(
            reranker,
            &req.query,
            &mut memory_hits,
            &mut wiki_hits,
            degraded_mode,
        );
        match tokio::time::timeout_at(model_deadline, rerank).await {
            Ok(degraded) => degraded_mode = degraded,
            Err(_) => degraded_mode = true,
        }
        if degraded_mode {
            memory_hits.clone_from(&coarse_memory_hits);
            wiki_hits.clone_from(&coarse_wiki_hits);
        } else {
            memory_hits.extend(
                coarse_memory_hits
                    .iter()
                    .filter(|hit| !semantic::awaiting_verification(&hit.triggered_by))
                    .skip(10)
                    .cloned(),
            );
            wiki_hits.extend(
                coarse_wiki_hits
                    .iter()
                    .filter(|hit| !semantic::awaiting_verification(&hit.triggered_by))
                    .skip(4)
                    .cloned(),
            );
        }
    }
    memory_hits.retain(|hit| !semantic::awaiting_verification(&hit.triggered_by));
    wiki_hits.retain(|hit| !semantic::awaiting_verification(&hit.triggered_by));

    let rerank = rerank_trace(
        &coarse_memory_hits,
        &coarse_wiki_hits,
        &memory_hits,
        &wiki_hits,
    );
    if decision.available() && preferences.len() < req.top_k {
        decision.stage(alternatives);
    }
    memory_hits.splice(0..0, preferences);
    memory_hits.truncate(req.top_k);
    if let Some(path) = req
        .workspace_path
        .as_deref()
        .filter(|_| crate::storage::overview::asks_purpose(&req.query))
    {
        memory_hits.retain(|hit| {
            hit.triggered_by.iter().any(|s| s == "user_preference")
                || crate::storage::overview::purpose_fact(&req.query, path, &hit.compact_line)
        });
    }
    store.exclude_changed_targets(&mut memory_hits)?;
    wiki_hits.truncate(req.wiki_top_k);

    let peer_sessions = store
        .list_sessions(req.workspace_path.as_deref(), req.session_id.as_deref(), 3)
        .unwrap_or_default();
    let continuity_sessions = req
        .workspace_path
        .as_deref()
        .filter(|path| !path.trim().is_empty() && continuity_request(&req.query))
        .map(|path| project_continuity(store, path, req, &memory_hits))
        .unwrap_or_default();

    let latency_ms = start.elapsed().as_millis() as u64;
    let trace = RecallTrace {
        trace_id,
        created_at: now_ts(),
        query: req.query.clone(),
        source_agent: req.source_agent.clone(),
        session_id: req.session_id.clone(),
        workspace_path: req.workspace_path.clone(),
        latency_ms,
        degraded_mode,
        seeds,
        waves,
        rerank,
        memory_hits: memory_hits.clone(),
        wiki_hits: wiki_hits.clone(),
        continuity_sessions: continuity_sessions.clone(),
        continuation: None,
    };
    Ok(DuplexRecallOutcome {
        response: DuplexRecallResponse {
            decision: None,
            memory_hits,
            wiki_hits,
            peer_sessions,
            continuity_sessions,
            session_excerpts: Vec::new(),
            progress_tail: None,
            project_activity: None,
            continuation: None,
            latency_ms,
            degraded_mode,
        },
        trace,
    })
}

fn project_continuity(
    store: &SqliteStore,
    workspace: &str,
    req: &RecallRequest,
    memory_hits: &[MemoryHit],
) -> Vec<crate::protocol::types::SessionSummary> {
    let cutoff = now_ts() - 7 * 86_400;
    let mut candidates = store
        .list_sessions(Some(workspace), req.session_id.as_deref(), 16)
        .unwrap_or_default();
    candidates.retain(|session| {
        session.last_active_at >= cutoff
            && !(session.mission.trim().is_empty() || session.rolling_digest.trim().is_empty())
            && req
                .session_id
                .as_ref()
                .is_none_or(|id| !session.session_id.ends_with(id))
    });
    candidates.sort_by_key(|session| {
        std::cmp::Reverse((
            memory_hits
                .iter()
                .any(|hit| hit.source_session_id.as_deref() == Some(session.session_id.as_str())),
            session.last_active_at,
        ))
    });
    let mut seen = HashSet::new();
    candidates.retain(|session| seen.insert(session.agent_product.clone()));
    candidates.truncate(3);
    candidates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ApiKey, RerankerConfig};
    use crate::embedding::test_support::{MockResponse, MockServer};
    use serde_json::json;

    #[test]
    fn explicit_speaker_preference_is_a_ranking_hint_only() {
        let query = "Which books has Pat read?";
        let weight = |line| super::dialogue_weight(query, line);
        assert!(weight("Pat: I read two books.") > weight("Ada: Has Pat read two books?"));
        assert_eq!(weight("Patrick: Two books."), 1.0);
        assert_eq!(weight("HTTP: request failed"), 1.0);
        assert_eq!(weight("https://example.org"), 1.0);
        assert_eq!(weight("plain text"), 1.0);
    }

    #[test]
    fn keyword_results_merge_only_equivalent_facts_and_favor_new_sources() {
        let fixture = [
            (
                "codex",
                "a",
                "project-a",
                "回归录屏已经核对完成，文件位于验收目录。",
            ),
            (
                "codex",
                "a",
                "project-a",
                "回归录屏已经核对完成，文件位于验收目录！",
            ),
            (
                "codex",
                "a",
                "project-a",
                "回归录屏已经核对完成，文件位于验收目录，共 5 段。",
            ),
            ("codex", "b", "project-a", "复查了录屏安排。"),
            ("pi", "c", "project-b", "打包 Pi 的交付录屏。"),
            (
                "workbuddy",
                "d",
                "project-c",
                "<teammate-message>[Framework Auto-Notification] 录屏完成",
            ),
        ];
        let memories: Vec<_> = fixture
            .into_iter()
            .enumerate()
            .map(|(idx, (agent, session, project, fact))| StoredMemoryRow {
                id: idx.to_string(),
                compact_code: "PC5S".into(),
                compact_line: fact.into(),
                scope: "project".into(),
                workspace_hash: Some(project.into()),
                workspace_path: None,
                source_agent: agent.into(),
                source_session_id: Some(session.into()),
                base_activation: 0.0,
                status: "active".into(),
                valid_from: 0,
                valid_to: None,
            })
            .collect();
        let scored = vec![
            (0, 1.04),
            (1, 1.0),
            (2, 0.98),
            (3, 0.92),
            (4, 0.90),
            (5, 1.10),
        ];
        let hits = ranked_keyword_memories(scored, &memories, 6);
        let ids: Vec<_> = hits.into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, [0, 4, 3, 5, 2]);
    }

    #[tokio::test]
    async fn project_wiki_stays_out_of_other_contexts_and_live_recall_traces() {
        let temp = std::env::temp_dir().join(format!("amem-wiki-recall-{}", ulid::Ulid::new()));
        let store = SqliteStore::open(&temp.join("recall-fixture.db")).unwrap();
        let alpha = temp.join("alpha");
        let beta = temp.join("beta");
        std::fs::create_dir_all(&alpha).unwrap();
        std::fs::create_dir_all(&beta).unwrap();
        let alpha = alpha.to_string_lossy().into_owned();
        let beta = beta.to_string_lossy().into_owned();
        let alpha_hash = workspace_hash(Some(&alpha)).unwrap();
        let beta_hash = workspace_hash(Some(&beta)).unwrap();
        let cue = vec!["boundaryprobe".to_string()];
        let a = store
            .upsert_wiki_page(
                &crate::wiki::parser::ParsedWikiPage {
                    slug: "projects/alpha/concepts/test".to_owned(),
                    rel_path: "projects/alpha/concepts/test.md".to_owned(),
                    title: "boundaryprobe alpha marker".to_owned(),
                    compact_summary: "alpha only".to_owned(),
                    scope: "project".to_owned(),
                    headings: Vec::new(),
                    content_sha256: "fixture-a".to_owned(),
                    tags: cue.to_vec(),
                    wikilinks: Vec::new(),
                },
                Some(&alpha_hash),
            )
            .unwrap()
            .0;
        let b = store
            .upsert_wiki_page(
                &crate::wiki::parser::ParsedWikiPage {
                    slug: "projects/beta/concepts/test".to_owned(),
                    rel_path: "projects/beta/concepts/test.md".to_owned(),
                    title: "boundaryprobe beta marker".to_owned(),
                    compact_summary: "beta only".to_owned(),
                    scope: "project".to_owned(),
                    headings: Vec::new(),
                    content_sha256: "fixture-b".to_owned(),
                    tags: cue.to_vec(),
                    wikilinks: Vec::new(),
                },
                Some(&beta_hash),
            )
            .unwrap()
            .0;
        let global = store
            .upsert_wiki_page(
                &crate::wiki::parser::ParsedWikiPage {
                    slug: "global/test".to_owned(),
                    rel_path: "global/test.md".to_owned(),
                    title: "boundaryprobe global marker".to_owned(),
                    compact_summary: "shared".to_owned(),
                    scope: "global".to_owned(),
                    headings: Vec::new(),
                    content_sha256: "fixture-g".to_owned(),
                    tags: cue.to_vec(),
                    wikilinks: Vec::new(),
                },
                None,
            )
            .unwrap()
            .0;
        let embedding = EmbeddingClient::new(crate::config::EmbeddingConfig::default());
        let reranking = RerankerClient::new(crate::config::RerankerConfig::default());
        let graph = Arc::new(RwLock::new(NeuronGraph::from_snapshot(
            store.load_graph_snapshot(embedding.index()).unwrap(),
        )));
        let config = SpreadingConfig {
            firing_threshold: 0.02,
            ..SpreadingConfig::default()
        };
        for (workspace, wanted) in [
            (None, None),
            (Some(alpha), Some(&a)),
            (Some(beta), Some(&b)),
        ] {
            let req = RecallRequest {
                exclude_memory_ids: Default::default(),
                query: "boundaryprobe".into(),
                keywords: cue.clone(),
                workspace_path: workspace,
                source_agent: "fixture".into(),
                session_id: None,
                top_k: 4,
                wiki_top_k: 4,
                local_only: false,
                deep_search: false,
                include_session_excerpt: false,
            };
            let mut trace_nodes = Vec::new();
            let out = duplex_recall(
                RecallResources {
                    store: &store,
                    graph: &graph,
                    embedder: &embedding,
                    reranker: &reranking,
                    decision: &mut DecisionPass::new(Arc::new(
                        crate::embedding::decision::DecisionClient::new(Default::default()),
                    )),
                    cfg: &config,
                },
                &req,
                "fixture".into(),
                |event| match event {
                    RecallStage::Seeds(seeds) => {
                        trace_nodes.extend(seeds.iter().map(|s| s.node_id.clone()))
                    }
                    RecallStage::Wave(_, observed) => {
                        trace_nodes.extend(observed.iter().map(|n| n.id.clone()))
                    }
                    _ => {}
                },
            )
            .await
            .unwrap();
            let hits = out
                .response
                .wiki_hits
                .iter()
                .map(|hit| &hit.wiki_id)
                .collect::<Vec<_>>();
            assert!(hits.contains(&&global), "global page missing: {hits:?}");
            for id in [&a, &b] {
                assert_eq!(hits.contains(&id), wanted == Some(id), "{hits:?}");
                if wanted != Some(id) {
                    assert!(!trace_nodes.contains(&format!("wiki:{id}")));
                }
            }
        }
    }

    fn memory(id: &str, score: f32) -> MemoryHit {
        MemoryHit {
            memory_id: id.to_string(),
            score,
            compact_code: "test".to_string(),
            compact_line: format!("memory document {id}"),
            scope: "global".to_string(),
            source_agent: "test".to_string(),
            source_session_id: None,
            workspace_path: None,
            triggered_by: Vec::new(),
        }
    }

    fn wiki(id: &str, score: f32) -> WikiHit {
        WikiHit {
            wiki_id: id.to_string(),
            slug: id.to_string(),
            score,
            title: format!("wiki title {id}"),
            compact_summary: format!("wiki summary {id}"),
            headings: Vec::new(),
            triggered_by: Vec::new(),
        }
    }

    fn reranker(base_url: String) -> RerankerClient {
        let cfg = RerankerConfig {
            enabled: true,
            base_url,
            api_key: Some(ApiKey::from("rerank-secret")),
            ..Default::default()
        };
        RerankerClient::new(cfg)
    }

    #[test]
    fn normalizes_within_each_candidate_set() {
        assert_eq!(
            normalize_coarse_scores(&[10.0, 5.0, 0.0]),
            vec![1.0, 0.5, 0.0]
        );
    }

    #[test]
    fn equal_or_invalid_coarse_scores_fall_back_to_zero() {
        assert_eq!(normalize_coarse_scores(&[2.0, 2.0]), vec![0.0, 0.0]);
        assert_eq!(normalize_coarse_scores(&[1.0, f32::NAN]), vec![0.0, 0.0]);
    }

    #[tokio::test]
    async fn successful_rerank_fuses_memory_and_wiki_scores_independently() {
        let server = MockServer::start(vec![MockResponse::json(
            200,
            json!({"results": [
                {"index": 0, "relevance_score": 0.1},
                {"index": 1, "relevance_score": 0.9},
                {"index": 2, "relevance_score": 0.5},
                {"index": 3, "relevance_score": 0.2},
                {"index": 4, "relevance_score": 0.8}
            ]})
            .to_string(),
        )])
        .await;
        let reranker = reranker(server.base_url.clone());
        let mut memories = vec![memory("m1", 10.0), memory("m2", 5.0), memory("m3", 0.0)];
        let mut wikis = vec![wiki("w1", 8.0), wiki("w2", 2.0)];

        let degraded =
            rerank_or_fallback(&reranker, "query", &mut memories, &mut wikis, false).await;
        assert!(!degraded);
        assert_eq!(
            memories
                .iter()
                .map(|hit| hit.memory_id.as_str())
                .collect::<Vec<_>>(),
            ["m2", "m1", "m3"]
        );
        assert_eq!(
            wikis
                .iter()
                .map(|hit| hit.wiki_id.as_str())
                .collect::<Vec<_>>(),
            ["w2", "w1"]
        );
        assert!((memories[0].score - 0.78).abs() < 1e-5);
        assert!((memories[1].score - 0.37).abs() < 1e-5);
        assert!((memories[2].score - 0.35).abs() < 1e-5);
        assert!((wikis[0].score - 0.56).abs() < 1e-5);
        assert!((wikis[1].score - 0.44).abs() < 1e-5);
        server.finish().await;
    }

    #[tokio::test]
    async fn rerank_failure_preserves_the_whole_coarse_snapshot() {
        let server = MockServer::start(vec![MockResponse::json(500, "{}")]).await;
        let reranker = reranker(server.base_url.clone());
        let mut memories = vec![memory("m1", 10.0), memory("m2", 5.0)];
        let mut wikis = vec![wiki("w1", 8.0)];

        let degraded =
            rerank_or_fallback(&reranker, "query", &mut memories, &mut wikis, false).await;
        assert!(degraded);
        assert_eq!(memories[0].memory_id, "m1");
        assert_eq!(memories[0].score, 10.0);
        assert_eq!(memories[1].memory_id, "m2");
        assert_eq!(memories[1].score, 5.0);
        assert_eq!(wikis[0].score, 8.0);
        server.finish().await;
    }

    #[tokio::test]
    async fn empty_candidates_do_not_call_reranker() {
        let server = MockServer::start(Vec::new()).await;
        let reranker = reranker(server.base_url.clone());
        let mut memories = Vec::new();
        let mut wikis = Vec::new();
        let degraded =
            rerank_or_fallback(&reranker, "query", &mut memories, &mut wikis, false).await;
        assert!(!degraded);
        assert!(server.requests().is_empty());
        server.finish().await;
    }
}
