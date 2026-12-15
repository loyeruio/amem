//! Small, explicit evidence paths for MCP. Work is bounded by the frontier,
//! not the size of the project. A shared cue is a lead, never proof of cause.
use super::SqliteStore;
use crate::quality::{contains_keyword, is_topic_keyword, omit_context, redact};
use crate::storage::project_identity::ProjectScope;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};

#[path = "project_bridges.rs"]
mod bridges;
#[path = "project_handoff.rs"]
mod handoff;
#[path = "project_review_hints.rs"]
pub(crate) mod review_hints;
#[path = "project_semantics.rs"]
mod semantics;

const MAX_CUES: usize = 12;
const MAX_FANOUT: usize = 12;
const MAX_POSTINGS: usize = 48;
const MAX_CHECKS: usize = 32;
const TOTAL_CHECKS: usize = 96;
const FLOOR: usize = 100;

/// One project and one question across all branches of a recall.
/// Keep the mutable check budget shared, outside this copyable input.
#[derive(Clone, Copy)]
pub(crate) struct Traversal<'a> {
    pub scope: &'a ProjectScope,
    pub query: &'a str,
    pub hops: usize,
    pub limit: usize,
    pub open_question: fn(&str) -> bool,
}

pub(crate) struct Expansion {
    pub related: Vec<Value>,
    pub middle: Vec<Value>,
    pub review: Vec<Value>,
    pub limited: bool,
    pub stopped: &'static str,
    pub checks: usize,
    pub depth: usize,
    // Only verified edge IDs go to local live telemetry, never the query or text.
    pub waves: Vec<Vec<Value>>,
}

#[derive(Default)]
struct Trail {
    strength: usize,
    edges: Vec<Value>,
    used: HashSet<String>,
}

struct Candidate {
    parent: usize,
    cue: String,
    cue_id: String,
    strength: usize,
}

impl SqliteStore {
    // Release the connection before calling evidence(), which locks it again.
    // Cap both adjacency lists BEFORE filtering. Even a stale cue degree cannot
    // trigger a full hub scan. Only retain labels also present in the source.
    fn cue_neighbors(
        &self,
        scope: &ProjectScope,
        id: &str,
        text: &str,
        path: &Trail,
        capped: &mut bool,
    ) -> Result<Vec<(String, String, Vec<String>)>> {
        let db = self.conn.lock().expect("sqlite lock poisoned");
        let mut cues = db.prepare_cached(
            "SELECT s.dst_id, c.term FROM synapses s INDEXED BY idx_synapses_src
             JOIN cues c ON c.id=s.dst_id
             WHERE s.src_type='memory' AND s.src_id=?1 AND s.dst_type='cue'
               AND s.edge_type='contains' LIMIT ?2",
        )?;
        let mut neighbors = db.prepare_cached(
            "SELECT p.dst_id, m.workspace_hash FROM (
               SELECT dst_id FROM synapses INDEXED BY idx_synapses_src
               WHERE src_type='cue' AND src_id=?1 AND dst_type='memory'
                 AND edge_type='contains' LIMIT ?2
             ) p LEFT JOIN memories m ON m.id=p.dst_id AND m.status='active'
                 AND m.scope='project' AND (m.valid_to IS NULL OR m.valid_to>?3)
                 AND COALESCE(m.valid_from,m.created_at)<=?3",
        )?;
        let mut out = Vec::new();
        let folded = text.to_lowercase();
        let mut rows = cues.query(rusqlite::params![id, MAX_CUES + 1])?;
        for i in 0..=MAX_CUES {
            let Some(row) = rows.next()? else { break };
            if i == MAX_CUES {
                *capped = true;
                break;
            }
            let cue: String = row.get(1)?;
            let key = cue.to_lowercase();
            if matches!(
                key.as_str(),
                "已复现问题"
                    | "项目约束"
                    | "进展摘要"
                    | "询问 amem"
                    | "project constraints"
                    | "progress summary"
                    | "reproduced issues"
                    | "ask amem"
            ) || !is_topic_keyword(&cue)
                || path.used.contains(&key)
                || !contains_keyword(&folded, &key)
            {
                continue;
            }
            // Limit global postings before the join. Other projects cannot
            // dilute an otherwise precise local connection.
            let mut rows = neighbors.query(rusqlite::params![
                row.get::<_, String>(0)?,
                MAX_POSTINGS + 1,
                crate::config::now_ts()
            ])?;
            let mut ids = Vec::new();
            let mut n = 0;
            while let Some(neighbor) = rows.next()? {
                n += 1;
                if scope.contains(neighbor.get::<_, Option<String>>(1)?.as_deref()) {
                    ids.push(neighbor.get::<_, String>(0)?);
                }
            }
            if n > MAX_POSTINGS || ids.len() > MAX_FANOUT {
                *capped = true;
            } else if ids.len() > 1 {
                out.push((row.get(0)?, cue, ids));
            }
        }
        Ok(out)
    }

    pub(crate) fn project_hops(
        &self,
        traversal: Traversal<'_>,
        seeds: &[Value],
    ) -> Result<Expansion> {
        self.expand_project(traversal, seeds, 0)
    }

    // A direct hit normally blocks traversal into that node. A directly
    // retrieved neighbour can therefore hide an entire arm.
    // Only retry an incomplete result. A longer verified pair of arms
    // can beat a short one even when the other seeds were incidental.
    // Never mix waves, reset the budget or discard a caution.
    pub(crate) fn anchored_hops(
        &self,
        traversal: Traversal<'_>,
        seeds: &[Value],
        accept: impl Fn(&mut Expansion) -> bool,
    ) -> Result<Expansion> {
        let Traversal { hops, limit, .. } = traversal;
        let mut main = self.project_hops(traversal, seeds)?;
        if hops < 3 || seeds.len() < 2 || !main.review.is_empty() {
            return Ok(main);
        }
        let longest = |result: &Expansion| {
            result
                .middle
                .iter()
                .filter_map(|m| m["memory_ids"].as_array())
                .map(|ids| ids.len().saturating_sub(1))
                .max()
                .unwrap_or(0)
        };
        for seed in seeds.iter().take(limit.min(3)) {
            if longest(&main) >= hops || main.checks + MAX_CHECKS > TOTAL_CHECKS {
                break;
            }
            let mut trial =
                self.expand_project(traversal, std::slice::from_ref(seed), main.checks)?;
            main.checks = trial.checks;
            main.limited |= trial.limited;
            if trial.checks >= TOTAL_CHECKS {
                main.stopped = "budget";
            }
            let warning = !trial.review.is_empty();
            // A long path off a secondary hit must not erase a verified
            // direct connection between two of the original hits.
            let preserves_peers = || {
                main.related
                    .iter()
                    .filter(|r| r["also_current"] == true)
                    .all(|r| {
                        let a = &r["path"][0]["from"];
                        let b = &r["memory_id"];
                        trial.middle.iter().any(|m| {
                            m["memory_ids"]
                                .as_array()
                                .is_some_and(|ids| ids.contains(a) && ids.contains(b))
                        })
                    })
            };
            if warning
                || (longest(&trial) > longest(&main).max(2)
                    && preserves_peers()
                    && accept(&mut trial))
            {
                for row in &mut trial.related {
                    if seeds.iter().any(|s| s["memory_id"] == row["memory_id"]) {
                        row["also_current"] = json!(true);
                    }
                }
                trial.limited = true;
                main = trial;
                if warning {
                    break;
                }
            }
        }
        Ok(main)
    }

    fn expand_project(
        &self,
        traversal: Traversal<'_>,
        seeds: &[Value],
        mut checks: usize,
    ) -> Result<Expansion> {
        let Traversal {
            scope,
            query,
            hops,
            limit,
            open_question,
        } = traversal;
        let mut seen = HashSet::new();
        let mut frontier = Vec::new();
        for seed in seeds.iter().take(limit) {
            if let (Some(id), Some(text)) = (seed["memory_id"].as_str(), seed["text"].as_str()) {
                seen.insert(id.to_owned());
                frontier.push((
                    id.to_owned(),
                    text.to_owned(),
                    Trail {
                        strength: 1000,
                        ..Trail::default()
                    },
                ));
            }
        }
        let mut related = Vec::new();
        let mut review = Vec::new();
        let mut capped = false;
        let mut peers = Vec::new();
        let mut joined = Vec::new();
        if hops >= 2 && seeds.len() > 1 {
            let hits = &seeds[..seeds.len().min(limit).min(5)];
            joined =
                self.join_evidence(scope, hits, query, open_question, &mut checks, &mut capped)?;
            if joined.is_empty() {
                checks += hits.len();
                peers = self.connect_seeds(scope, hits, query, open_question)?;
            } else {
                // Reserve both corroborated steps together. Never expand a
                // supplemental endpoint a second time through a weaker cue.
                seen.extend(
                    joined
                        .iter()
                        .filter_map(|p| p["memory_id"].as_str().map(str::to_owned)),
                );
            }
        }
        let mut waves = Vec::new();
        let mut stopped = if frontier.is_empty() {
            "no_seed"
        } else {
            "depth_limit"
        };
        for depth in 1..=hops.min(super::MAX_PROJECT_HOPS) {
            if frontier.is_empty()
                && depth > joined.len()
                && !peers.iter().any(|p| p["depth"] == depth)
            {
                break;
            }
            let mut pool = BTreeMap::<String, Vec<Candidate>>::new();
            for (parent, (id, text, trail)) in frontier.iter().enumerate() {
                if trail
                    .edges
                    .last()
                    .is_some_and(|e| e["kind"] == "same_first_lock")
                {
                    continue;
                }
                for (cue_id, cue, ids) in self.cue_neighbors(scope, id, text, trail, &mut capped)? {
                    // Transmit 80% per step for a specific two-ended cue. A
                    // broader fanout attenuates it more. Units are not odds.
                    // Generic engineering terms alone become weak very quickly.
                    // One can still connect two nearby, well-supported steps.
                    let gain = match cue.to_lowercase().as_str() {
                        "前端" | "后端" | "验证" | "测试" | "按钮" | "页面" | "接口" | "数据库"
                        | "frontend" | "backend" | "verification" | "testing" | "button"
                        | "page" | "api" | "database" => 3,
                        _ => 8,
                    };
                    let strength = trail.strength * gain / (8 + ids.len());
                    for target in ids {
                        if seen.contains(&target) {
                            continue;
                        }
                        let entry = pool.entry(target).or_default();
                        entry.push(Candidate {
                            parent,
                            cue: cue.clone(),
                            cue_id: cue_id.clone(),
                            strength,
                        });
                    }
                }
            }
            let mut candidates: Vec<_> = pool.into_iter().collect();
            for (_, links) in &mut candidates {
                links.sort_by(|a, b| {
                    b.strength
                        .cmp(&a.strength)
                        .then(a.parent.cmp(&b.parent))
                        .then(a.cue.cmp(&b.cue))
                });
            }
            candidates.sort_by_key(|(_, links)| {
                (
                    std::cmp::Reverse(links[0].strength),
                    std::cmp::Reverse(links.len()),
                )
            });
            let mut next = Vec::new();
            let mut wave = Vec::new();
            let budget = MAX_CHECKS.min(TOTAL_CHECKS - checks);
            capped |= candidates.len() > budget;
            let mut weak = false;
            // Check the whole bounded wave before accepting a permission.
            // A competing withdrawal can rank below the output limit.
            let mut pending = Vec::new();
            let mut successors = BTreeMap::<(usize, String), HashSet<String>>::new();
            let mut blocked = HashSet::new();
            for (id, links) in candidates.into_iter().take(budget) {
                if links[0].strength < FLOOR {
                    weak = true;
                    break;
                }
                checks += 1;
                let Some(item) = self.evidence(&id, Some((scope, None)))? else {
                    continue;
                };
                let e = item.data;
                if e["scope"] != "project"
                    || e["state"] != "current"
                    || e["previous"]
                        .as_array()
                        .is_some_and(|v| v.iter().any(|p| p["relation"] == "conflict"))
                {
                    continue;
                }
                let text = redact(omit_context(e["text"].as_str().unwrap_or_default()));
                let folded = text.to_lowercase();
                let links: Vec<_> = links
                    .into_iter()
                    .filter(|link| {
                        link.strength >= FLOOR
                            && semantics::compatible(&frontier[link.parent].1, &text)
                            && contains_keyword(&folded, &link.cue.to_lowercase())
                    })
                    .collect();
                let Some(link) = links.first() else { continue };
                if let Some(reason) = review_hints::review_reason(&text) {
                    if reason == "possible_withdrawal" {
                        blocked.extend(links.iter().map(|edge| edge.cue_id.clone()));
                    }
                    if review.iter().any(|item: &Value| item["memory_id"] == id) {
                        continue;
                    }
                    if review.len() < limit || reason == "possible_withdrawal" {
                        let mut warning = json!({"memory_id":id, "from":frontier[link.parent].0,
                            "keyword":link.cue, "depth":depth, "reason":reason,
                            "text":text.chars().take(260).collect::<String>(),
                            "basis":e["basis"], "requires_review":true});
                        if let Some(query) = review_hints::follow_up(&text) {
                            warning["follow_up_query"] = json!(query);
                        }
                        review.push(warning);
                    } else {
                        capped = true;
                    }
                    continue;
                }
                if !open_question(&text) {
                    let step = handoff::check(&frontier[link.parent].1, &link.cue, &text);
                    if step.reason.is_none() {
                        if let Some(target) = step.successor {
                            successors
                                .entry((link.parent, link.cue_id.clone()))
                                .or_default()
                                .insert(target);
                        }
                    }
                    pending.push((
                        id,
                        links,
                        text.into_owned(),
                        e["basis"].clone(),
                        step.reason,
                    ));
                }
            }
            for (id, links, text, basis, warning) in pending {
                let link = &links[0];
                let reason = if links.iter().any(|edge| blocked.contains(&edge.cue_id))
                    && review_hints::permission_claim(&text)
                {
                    Some("competing_evidence")
                } else if successors
                    .get(&(link.parent, link.cue_id.clone()))
                    .is_some_and(|ids| ids.len() > 1)
                {
                    Some("ambiguous_successor")
                } else {
                    warning
                };
                if let Some(reason) = reason {
                    if review.iter().any(|r| r["memory_id"] == id) {
                        continue;
                    }
                    if review.len() < limit {
                        review.push(json!({"memory_id":id, "from":frontier[link.parent].0,
                            "keyword":link.cue, "depth":depth, "reason":reason,
                            "text":text.chars().take(260).collect::<String>(),
                            "basis":basis, "requires_review":true}));
                    } else {
                        capped = true;
                    }
                    continue;
                }
                if next.len() + usize::from(depth <= joined.len()) >= limit.min(5) {
                    capped = true;
                    break;
                }
                let key = link.cue.to_lowercase();
                let (parent, _, prior) = &frontier[link.parent];
                let mut path = prior.edges.clone();
                path.push(json!({"from":parent,"keyword":link.cue,"to":id}));
                wave.push(
                    json!({"from":parent,"via":link.cue_id,"to":id,"strength":link.strength}),
                );
                related.push(
                    json!({"depth":depth,"path":path,"memory_id":id,"activation":link.strength,
                    "text":text.chars().take(260).collect::<String>(),
                    "basis":basis, "requires_review":true}),
                );
                let mut used = prior.used.clone();
                used.insert(key);
                seen.insert(id.clone());
                next.push((
                    id,
                    text,
                    Trail {
                        strength: link.strength,
                        edges: path,
                        used,
                    },
                ));
            }
            let direct_edges = wave.len();
            if let Some(step) = joined.get(depth - 1) {
                let edge = &step["path"][depth - 1];
                let mut event =
                    json!({"from":edge["from"],"to":edge["to"],"strength":step["activation"]});
                if let Some(via) = edge.get("via") {
                    event["via"] = via.clone();
                } else {
                    event["kind"] = edge["kind"].clone();
                }
                wave.push(event);
                related.push(step.clone());
            }
            // Prefer a corroborated path between known hits to similarity.
            // Count it in the same wave limit. It is never a new frontier.
            for peer in peers.iter().filter(|p| p["depth"] == depth) {
                if wave.len() >= limit.min(5) {
                    capped = true;
                    break;
                }
                let edge = &peer["path"][depth - 1];
                if depth > 1
                    && !related
                        .iter()
                        .any(|r| r["also_current"] == true && r["memory_id"] == edge["from"])
                {
                    continue;
                }
                wave.push(json!({"from":edge["from"],"to":edge["to"],
                    "kind":edge["kind"],"strength":peer["activation"]}));
                related.push(peer.clone());
            }
            // Never expand a disputed transfer by similarity.
            if hops >= 2 {
                let ceiling = (checks + 24).min(TOTAL_CHECKS);
                // Give branches without any cue their original opportunity
                // first. A parent with cues may only use spare capacity.
                let mut order: Vec<_> = frontier
                    .iter()
                    .map(|entry| {
                        let has_cue = wave[..direct_edges]
                            .iter()
                            .any(|edge| edge["from"] == entry.0);
                        (has_cue, entry)
                    })
                    .collect();
                order.sort_by_key(|(has_cue, _)| *has_cue);
                // If one branch occupies every slot on a later hop, allow
                // a stronger exact passage from another branch to displace
                // only the weakest cue. Never trade away the only result,
                // a corroborated peer, or a first-hop match.
                let width = limit.min(5);
                let crowded = depth > 1
                    && width > 1
                    && direct_edges == width
                    && wave.iter().all(|edge| edge["from"] == wave[0]["from"]);
                let mut branches = Vec::new();
                for (rank, (has_cue, (parent, source, prior))) in order.into_iter().enumerate() {
                    let full = wave.len() >= width;
                    if checks >= ceiling || (full && !crowded) {
                        capped = true;
                        break;
                    }
                    let strength = prior.strength * 7 / 10;
                    if full && (has_cue || strength <= next[width - 1].2.strength) {
                        capped = true;
                        continue;
                    }
                    let typed = prior
                        .edges
                        .iter()
                        .filter(|edge| edge["kind"].is_string())
                        .count();
                    // Off-centre hits may have several independent sources
                    // on one side. Reserve at least one hop for the other.
                    let can_extend = typed >= 2
                        && seeds.len() == 1
                        && depth < hops.min(super::MAX_PROJECT_HOPS)
                        && review.is_empty()
                        && prior
                            .edges
                            .iter()
                            .all(|e| e["kind"].is_null() || e["kind"] == "same_excerpt")
                        && related
                            .iter()
                            .filter(|row| row["depth"] == 1)
                            .take(2)
                            .count()
                            == 2;
                    if strength < FLOOR
                        || prior.edges.iter().any(|e| e["kind"] == "same_first_lock")
                        || (typed >= 3 && !can_extend)
                        || review.iter().any(|entry| entry["from"] == *parent)
                        || (has_cue && semantics::target(source).is_some())
                    {
                        continue;
                    }
                    let (extra, examined) = self.bridges(
                        traversal,
                        parent,
                        source,
                        &seen,
                        (ceiling - checks).min(12),
                        &mut capped,
                    )?;
                    checks += examined;
                    for (position, bridge) in extra.into_iter().enumerate() {
                        // Prefer a first witness from each branch before filling
                        // the wave with alternatives from one parent.
                        if (has_cue || full)
                            && bridge.kind != "same_excerpt"
                            && (full
                                || bridge.kind != "shared_phrase"
                                || !bridges::same_route(source, &bridge.text))
                        {
                            continue;
                        }
                        // Two independently sourced passages can be separated
                        // by a cue. Never repeat the same passage in a row, or
                        // use two ungrounded similarities as mutual support.
                        let repeated = if bridge.kind == "same_excerpt" {
                            prior
                                .edges
                                .last()
                                .is_some_and(|e| e["kind"] == "same_excerpt")
                        } else {
                            prior
                                .edges
                                .iter()
                                .any(|e| e["kind"].is_string() && e["kind"] != "same_excerpt")
                        };
                        if repeated {
                            continue;
                        }
                        if typed >= 2 {
                            let named = bridge.kind == "shared_phrase"
                                && bridges::named_anchor(source, &bridge.text);
                            if !(typed == 2 && named) {
                                if !can_extend || (!named && bridge.kind != "same_excerpt") {
                                    continue;
                                }
                                // Never add a speculative tail. Check the whole
                                // longer arm together with an existing opposite
                                // neighbour before exposing the extra edge.
                                let mut trial = prior.edges.clone();
                                trial
                                    .push(json!({"from":parent,"to":bridge.id,"kind":bridge.kind}));
                                if !self.confirmed_extension(
                                    traversal,
                                    seeds,
                                    &related,
                                    trial,
                                    &mut checks,
                                    &mut capped,
                                )? {
                                    continue;
                                }
                            }
                        }
                        branches.push((position, rank, parent, prior, strength, bridge));
                    }
                }
                branches.sort_by_key(|entry| (entry.0, entry.1));
                for (_, _, parent, prior, strength, bridge) in branches {
                    let full = wave.len() >= width;
                    if full
                        && (!crowded
                            || bridge.kind != "same_excerpt"
                            || strength <= next[width - 1].2.strength
                            || wave.iter().any(|edge| edge["from"] == *parent))
                    {
                        capped = true;
                        continue;
                    }
                    if !seen.insert(bridge.id.clone()) {
                        continue;
                    }
                    if full {
                        capped = true;
                        let displaced = next.pop().expect("full cue wave");
                        seen.remove(&displaced.0);
                        wave.pop();
                        related.pop();
                    }
                    let mut path = prior.edges.clone();
                    let mut edge = json!({"from":parent, "keyword":bridge.label, "to":bridge.id,
                            "kind":bridge.kind, "requires_review":true});
                    if let Some(witness) = bridge.via {
                        edge["evidence_id"] = json!(witness);
                    }
                    // Semantic links join memories directly; no artificial cue.
                    wave.push(json!({"from":parent, "to":bridge.id, "kind":bridge.kind,
                            "strength":strength}));
                    path.push(edge);
                    related.push(json!({"depth":depth,"path":path,"memory_id":bridge.id,
                            "activation":strength,"text":bridge.text.chars().take(260).collect::<String>(),
                            "basis":bridge.basis, "requires_review":true}));
                    next.push((
                        bridge.id,
                        bridge.text,
                        Trail {
                            strength,
                            edges: path,
                            used: prior.used.clone(),
                        },
                    ));
                    if full {
                        break;
                    }
                }
            }
            // Record exactly one wave per reached depth.
            if !wave.is_empty() {
                waves.push(wave);
            }
            if checks >= TOTAL_CHECKS {
                capped = true;
                stopped = "budget";
                break;
            }
            if weak {
                capped = true;
            }
            if next.is_empty()
                && depth >= joined.len()
                && !peers.iter().any(|p| p["depth"] == depth + 1)
            {
                stopped = if weak {
                    "weak_signal"
                } else if capped {
                    "bounded_frontier"
                } else {
                    "exhausted"
                };
                break;
            }
            frontier = next;
        }
        // Preserve a withdrawal warning even if earlier historical leads
        // filled the response. This ordering is independent of insertion order.
        let middle = if hops >= 2 && review.is_empty() && related.len() >= 2 {
            self.middle_paths(
                Traversal {
                    hops: hops.min(super::MAX_PROJECT_HOPS),
                    ..traversal
                },
                seeds,
                &related,
                &mut checks,
                &mut capped,
            )?
        } else {
            Vec::new()
        };
        if checks >= TOTAL_CHECKS {
            capped = true;
            stopped = "budget";
        }
        review.sort_by_key(|row| row["reason"] != "possible_withdrawal");
        capped |= review.len() > limit;
        review.truncate(limit);
        Ok(Expansion {
            middle,
            related,
            review,
            limited: capped,
            stopped,
            checks,
            depth: waves.len(),
            waves,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::SqliteStore;
    use serde_json::json;
    use std::path::Path;

    #[test]
    fn two_steps_with_evidence_and_no_invisible_bridges() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let root = "project-a";
        let scope = store.projects.scope(Some(root));
        let add = |project: &str, line: &str, words: &[&str]| {
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5D",
                    compact_line: line,
                    raw_content: line,
                    scope: "project",
                    workspace_path: Some(project),
                    source_agent: "codex",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &words.iter().map(|w| w.to_string()).collect::<Vec<_>>(),
                })
                .unwrap()
                .memory_id
        };
        let start = "入库流程走蓝桥队列";
        let a = add(root, start, &["蓝桥队列"]);
        let b = add(root, "蓝桥队列由山雀网关接收", &["蓝桥队列", "山雀网关"]);
        let c = add(root, "山雀网关限流为每分钟六十次", &["山雀网关"]);
        for n in 0..18 {
            add("project-b", &format!("蓝桥队列别的项目 {n}"), &["蓝桥队列"]);
        }
        add(root, "文本不含索引词", &["蓝桥队列"]);
        add(root, "蓝桥队列是否删除", &["蓝桥队列"]);
        let seeds = [json!({"memory_id":a,"text":start})];
        let search = |hops| {
            store
                .project_hops(
                    crate::storage::sqlite::project_context::project_hops::Traversal {
                        scope: &scope,
                        query: "",
                        hops,
                        limit: 5,
                        open_question: |text| text.contains("是否"),
                    },
                    &seeds,
                )
                .unwrap()
                .related
        };
        assert!(search(0).is_empty());
        assert_eq!(search(1).len(), 1);
        let hits = search(2);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[1]["memory_id"], c);
        assert_eq!(
            hits[1]["path"],
            json!([{"from":a,"keyword":"蓝桥队列","to":b},
                                          {"from":b,"keyword":"山雀网关","to":c}])
        );
        store
            .conn
            .lock()
            .unwrap()
            .execute("UPDATE memories SET valid_to=1 WHERE id=?1", [&b])
            .unwrap();
        assert!(search(2).is_empty());
    }

    #[test]
    fn propagates_three_or_more_steps_with_a_bound_and_no_cycles() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let root = "app";
        let scope = store.projects.scope(Some(root));
        let mut seeds = vec![];
        for n in 0..10 {
            let words = [format!("Route{n}K"), format!("Route{}K", n + 1)];
            let line = words.join(" leads to ");
            let id = store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5D",
                    compact_line: &line,
                    raw_content: &line,
                    scope: "project",
                    workspace_path: Some(root),
                    source_agent: "codex",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &words,
                })
                .unwrap()
                .memory_id;
            if n == 0 {
                seeds.push(json!({"memory_id":id,"text":line}));
            }
        }
        let three = store
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "",
                    hops: 3,
                    limit: 3,
                    open_question: |_| false,
                },
                &seeds,
            )
            .unwrap();
        assert_eq!(three.depth, 3);
        assert_eq!(three.related[2]["path"].as_array().unwrap().len(), 3);
        assert_eq!(three.related[2]["activation"], 512);
        let full = store
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "",
                    hops: 99,
                    limit: 5,
                    open_question: |_| false,
                },
                &seeds,
            )
            .unwrap();
        assert_eq!(
            (full.depth, full.checks, full.stopped),
            (8, 8, "depth_limit")
        );
        assert_eq!(full.waves.len(), 8);
        assert!(full
            .related
            .windows(2)
            .all(|p| p[1]["activation"].as_u64() < p[0]["activation"].as_u64()));
    }

    #[test]
    fn cycles_and_noisy_hubs_do_not_manufacture_longer_paths() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let scope = store.projects.scope(Some("app"));
        let add = |text: &str, keywords: &[&str]| {
            store
                .insert_memory_with_cues(&crate::storage::sqlite::MemoryInput {
                    compact_code: "PC5D",
                    compact_line: text,
                    raw_content: text,
                    scope: "project",
                    workspace_path: Some("app"),
                    source_agent: "codex",
                    source_session_id: None,
                    ingest_mode: "explicit",
                    importance: 0.7,
                    keywords: &keywords.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                })
                .unwrap()
                .memory_id
        };
        let text = "NorthGate RiverLane CommonHub";
        let seed = add(text, &["NorthGate", "RiverLane", "CommonHub"]);
        add("NorthGate SideDoor", &["NorthGate", "SideDoor"]);
        add("RiverLane SideDoor", &["RiverLane", "SideDoor"]);
        for n in 0..16 {
            add(&format!("CommonHub extra record {n}"), &["CommonHub"]);
        }
        let r = store
            .project_hops(
                crate::storage::sqlite::project_context::project_hops::Traversal {
                    scope: &scope,
                    query: "",
                    hops: 8,
                    limit: 5,
                    open_question: |_| false,
                },
                &[json!({"memory_id":seed,"text":text})],
            )
            .unwrap();
        assert_eq!(r.related.len(), 2);
        assert_eq!(r.depth, 1);
        assert!(r.limited);
        assert_eq!(r.stopped, "bounded_frontier");
    }
}
