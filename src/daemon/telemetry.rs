use crate::config::{now_ts, workspace_hash};
use crate::engine::graph::{NeuronGraph, NodeRef};
use crate::engine::spreading::RecallStage;
use crate::protocol::types::{
    ContinuationChoice, ContinuationContext, GraphNode, GraphSnapshotResponse, RecallRequest,
    RecallTrace,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use ulid::Ulid;

const TRACE_CAPACITY: usize = 50;
const EVENT_CAPACITY: usize = 256;
const MAX_TRACKED_RECALLS: usize = 64;

#[derive(Debug, Clone, Serialize)]
pub struct TelemetryEvent {
    pub kind: String,
    pub created_at: i64,
    pub data: Value,
}

impl TelemetryEvent {
    pub fn new(kind: &str, data: Value) -> Self {
        Self {
            kind: kind.to_string(),
            created_at: now_ts(),
            data,
        }
    }
}

#[derive(Clone)]
pub struct TelemetryHub {
    traces: Arc<Mutex<VecDeque<RecallTrace>>>,
    active_recalls: Arc<Mutex<BTreeMap<String, Vec<TelemetryEvent>>>>,
    events: broadcast::Sender<TelemetryEvent>,
}

impl Default for TelemetryHub {
    fn default() -> Self {
        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        Self {
            traces: Arc::new(Mutex::new(VecDeque::with_capacity(TRACE_CAPACITY))),
            active_recalls: Arc::new(Mutex::new(BTreeMap::new())),
            events,
        }
    }
}

impl TelemetryHub {
    pub(crate) fn is_continuation_turn(&self, agent: &str, session_id: &str, query: &str) -> bool {
        self.traces
            .lock()
            .expect("trace buffer lock poisoned")
            .iter()
            .rev()
            .find(|trace| {
                trace.source_agent == agent && trace.session_id.as_deref() == Some(session_id)
            })
            .is_some_and(|trace| trace.continuation.is_some() && trace.query.trim() == query.trim())
    }

    pub(crate) fn continuation_choices(
        &self,
        agent: &str,
        session_id: &str,
    ) -> Vec<ContinuationChoice> {
        let cutoff = now_ts() - 30 * 60;
        self.traces
            .lock()
            .expect("trace buffer lock poisoned")
            .iter()
            .rev()
            .find(|trace| {
                trace.created_at >= cutoff
                    && trace.source_agent == agent
                    && trace.session_id.as_deref() == Some(session_id)
            })
            .and_then(|trace| match &trace.continuation {
                Some(ContinuationContext::Clarify { choices, .. }) => Some(choices.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    pub fn record_trace(&self, trace: RecallTrace) {
        let event = TelemetryEvent::new(
            "recall_trace",
            serde_json::to_value(&trace).expect("recall trace serialization failed"),
        );
        let mut traces = self.traces.lock().expect("trace buffer lock poisoned");
        if traces.len() == TRACE_CAPACITY {
            traces.pop_front();
        }
        traces.push_back(trace);
        drop(traces);
        let _ = self.events.send(event);
    }

    pub fn latest_traces(&self) -> Vec<RecallTrace> {
        self.traces
            .lock()
            .expect("trace buffer lock poisoned")
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    pub fn publish(&self, kind: &str, data: Value) {
        let _ = self.events.send(TelemetryEvent::new(kind, data));
    }

    pub fn subscribe(&self) -> (Vec<TelemetryEvent>, broadcast::Receiver<TelemetryEvent>) {
        let active = self
            .active_recalls
            .lock()
            .expect("active recalls lock poisoned");
        let receiver = self.events.subscribe();
        (active.values().flatten().cloned().collect(), receiver)
    }

    pub fn begin_recall(&self, req: &RecallRequest) -> RecallObserver<'_> {
        let trace_id = Ulid::new().to_string();
        let start = TelemetryEvent::new(
            "recall_progress",
            json!({
                "trace_id": trace_id,
                "stage": "started",
                "source_agent": req.source_agent.chars().take(100).collect::<String>(),
                "session_id": req.session_id,
                "query": req.query.chars().take(200).collect::<String>(),
            }),
        );
        let mut active = self
            .active_recalls
            .lock()
            .expect("active recalls lock poisoned");
        if active.len() < MAX_TRACKED_RECALLS {
            active.insert(trace_id.clone(), vec![start.clone()]);
        }
        let _ = self.events.send(start);
        RecallObserver {
            hub: self,
            trace_id,
            finished: false,
        }
    }
}

pub struct RecallObserver<'a> {
    hub: &'a TelemetryHub,
    pub trace_id: String,
    finished: bool,
}

impl RecallObserver<'_> {
    pub fn report(&self, stage: RecallStage<'_>) {
        let trace_id = &self.trace_id;
        let data = match stage {
            RecallStage::Seeds(seeds) => {
                json!({ "trace_id": trace_id, "stage": "seeds", "seeds": seeds })
            }
            RecallStage::Wave(wave, nodes) => {
                json!({ "trace_id": trace_id, "stage": "wave", "wave": wave, "nodes": nodes })
            }
            RecallStage::Ranking => json!({ "trace_id": trace_id, "stage": "ranking" }),
        };
        let event = TelemetryEvent::new("recall_progress", data);
        let mut active = self
            .hub
            .active_recalls
            .lock()
            .expect("active recalls lock poisoned");
        if let Some(stages) = active.get_mut(trace_id) {
            stages.push(event.clone());
        }
        let _ = self.hub.events.send(event);
    }

    pub fn finish(mut self, trace: RecallTrace) {
        let mut active = self
            .hub
            .active_recalls
            .lock()
            .expect("active recalls lock poisoned");
        active.remove(&self.trace_id);
        self.hub.record_trace(trace);
        self.finished = true;
    }
}

impl Drop for RecallObserver<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let mut active = self
                .hub
                .active_recalls
                .lock()
                .expect("active recalls lock poisoned");
            active.remove(&self.trace_id);
            self.hub.publish(
                "recall_progress",
                json!({ "trace_id": self.trace_id, "stage": "cancelled" }),
            );
        }
    }
}

pub fn graph_snapshot(
    graph: &NeuronGraph,
    scope: &str,
    workspace_path: Option<&str>,
    limit: usize,
    focus: Option<&str>,
    user_keywords: Option<&HashMap<String, u32>>,
) -> GraphSnapshotResponse {
    let include_hippocampus = scope == "all" || scope == "hippocampus";
    let include_neocortex = scope == "all" || scope == "neocortex" || scope == "wiki";
    let requested_workspace = workspace_hash(workspace_path);
    let nearby = focus
        .and_then(|id| {
            let (kind, id) = id.split_once(':')?;
            let node = graph.resolve_ref(kind, id)?;
            Some(
                graph
                    .neighbors(node)
                    .iter()
                    .take(20)
                    .map(|edge| graph_node_id(graph, edge.target))
                    .collect::<HashSet<_>>(),
            )
        })
        .unwrap_or_default();
    let mut nodes = Vec::new();

    if include_hippocampus {
        for (index, term) in graph.cue_terms.iter().enumerate() {
            let node = NodeRef::Cue(index as u32);
            nodes.push(GraphNode {
                id: graph_node_id(graph, node),
                node_type: "cue".to_string(),
                label: term.clone(),
                layer: "hippocampus".to_string(),
                scope: None,
                status: None,
                base_activation: 0.0,
                degree: graph.degree(node),
                browse_keyword: (!crate::quality::is_discovery_keyword(term)).then_some(false),
                user_mentions: user_keywords
                    .and_then(|keywords| keywords.get(&graph.cue_ids[index]))
                    .copied(),
                source_agent: None,
                source_session_id: None,
                slug: None,
                valid_from: None,
                valid_to: None,
            });
        }
        for (index, memory) in graph.mem_meta.iter().enumerate() {
            if requested_workspace.is_some()
                && memory.workspace_hash.is_some()
                && memory.workspace_hash != requested_workspace
            {
                continue;
            }
            let node = NodeRef::Memory(index as u32);
            nodes.push(GraphNode {
                id: graph_node_id(graph, node),
                node_type: "memory".to_string(),
                label: memory.compact_line.clone(),
                layer: "hippocampus".to_string(),
                scope: Some(memory.scope.clone()),
                status: Some(memory.status.clone()),
                base_activation: memory.base_activation,
                degree: graph.degree(node),
                browse_keyword: None,
                user_mentions: None,
                source_agent: Some(memory.source_agent.clone()),
                source_session_id: memory.source_session_id.clone(),
                slug: None,
                valid_from: Some(memory.valid_from),
                valid_to: memory.valid_to,
            });
        }
    }
    if include_neocortex {
        for (index, wiki) in graph.wiki_meta.iter().enumerate() {
            if requested_workspace.is_some()
                && wiki.workspace_hash.is_some()
                && wiki.workspace_hash != requested_workspace
            {
                continue;
            }
            let node = NodeRef::Wiki(index as u32);
            nodes.push(GraphNode {
                id: graph_node_id(graph, node),
                node_type: "wiki".to_string(),
                label: wiki.title.clone(),
                layer: "neocortex".to_string(),
                scope: Some(wiki.scope.clone()),
                status: None,
                base_activation: wiki.base_activation,
                degree: graph.degree(node),
                browse_keyword: None,
                user_mentions: None,
                source_agent: None,
                source_session_id: None,
                slug: Some(wiki.slug.clone()),
                valid_from: None,
                valid_to: None,
            });
        }
    }

    let priority = |node: &GraphNode| {
        2 * u8::from(focus == Some(node.id.as_str())) + u8::from(nearby.contains(&node.id))
    };
    let order = |left: &GraphNode, right: &GraphNode| {
        priority(right).cmp(&priority(left)).then_with(|| {
            right
                .base_activation
                .total_cmp(&left.base_activation)
                .then_with(|| right.degree.cmp(&left.degree))
                .then_with(|| right.valid_from.cmp(&left.valid_from))
                .then_with(|| left.id.cmp(&right.id))
        })
    };
    let limit = if limit == 0 {
        nodes.len().max(1)
    } else {
        limit.clamp(1, 20_000)
    };
    let mut visible = HashSet::with_capacity(limit);
    let mut selected = Vec::with_capacity(limit);
    if limit >= 24 && include_hippocampus {
        // Reserve room for cues and Wiki pages even when memories dominate activation.
        for (kind, budget) in [
            ("cue", limit / 5),
            ("wiki", limit / 6),
            ("memory", 3 * limit / 5),
        ] {
            let mut candidates: Vec<_> =
                nodes.iter().filter(|node| node.node_type == kind).collect();
            if candidates.len() > budget {
                candidates.select_nth_unstable_by(budget, |left, right| {
                    priority(right)
                        .cmp(&priority(left))
                        .then_with(|| right.user_mentions.cmp(&left.user_mentions))
                        .then_with(|| order(left, right))
                });
                candidates.truncate(budget);
            }
            for node in candidates {
                visible.insert(node.id.clone());
                selected.push(node.clone());
            }
        }
    }
    nodes.retain(|node| !visible.contains(&node.id));
    let remaining = limit - selected.len();
    if nodes.len() > remaining {
        nodes.select_nth_unstable_by(remaining, order);
        nodes.truncate(remaining);
    }
    selected.extend(nodes);
    selected.sort_unstable_by(order);
    GraphSnapshotResponse {
        nodes: selected,
        links: Vec::new(),
    }
}

pub fn wiki_graph(mut snapshot: GraphSnapshotResponse) -> GraphSnapshotResponse {
    snapshot
        .links
        .retain(|link| link.edge_type == "wikilink" || link.edge_type == "distilled_to");
    let visible: HashSet<String> = snapshot
        .links
        .iter()
        .flat_map(|link| [link.source.clone(), link.target.clone()])
        .collect();
    snapshot
        .nodes
        .retain(|node| node.node_type == "wiki" || visible.contains(&node.id));
    snapshot
}

fn graph_node_id(graph: &NeuronGraph, node: NodeRef) -> String {
    match node {
        NodeRef::Cue(index) => format!("cue:{}", graph.cue_ids[index as usize]),
        NodeRef::Memory(index) => format!("memory:{}", graph.mem_meta[index as usize].id),
        NodeRef::Wiki(index) => format!("wiki:{}", graph.wiki_meta[index as usize].id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::sqlite::{GraphSnapshot, StoredCueRow, StoredWikiRow};

    #[test]
    fn snapshot_marks_mechanical_keywords_without_removing_the_nodes() {
        let cues = [
            "会话记忆",
            "模型提炼",
            "project_id",
            "read_chapter",
            "契约测试",
            "HTTP/2",
            "SQLITE_BUSY",
        ]
        .into_iter()
        .map(|term| StoredCueRow {
            id: term.into(),
            term: term.into(),
            norm_term: term.to_lowercase(),
            embedding: None,
            degree: 0,
        })
        .collect();
        let graph = NeuronGraph::from_snapshot(GraphSnapshot {
            facts: Default::default(),
            cues,
            memories: Vec::new(),
            wikis: Vec::new(),
            synapses: Vec::new(),
        });
        let snapshot = graph_snapshot(&graph, "all", None, 0, None, None);
        assert_eq!(snapshot.nodes.len(), 7);
        for node in snapshot.nodes {
            let hidden = matches!(
                node.label.as_str(),
                "会话记忆" | "模型提炼" | "project_id" | "read_chapter"
            );
            assert_eq!(node.browse_keyword, hidden.then_some(false));
        }
    }

    #[test]
    fn trace_buffer_is_bounded_and_newest_first() {
        let hub = TelemetryHub::default();
        for index in 0..55 {
            let trace: RecallTrace = serde_json::from_value(serde_json::json!({
                "trace_id": format!("trace-{index}"),
                "created_at": index,
                "query": "query",
                "source_agent": "test",
                "session_id": null,
                "workspace_path": null,
                "latency_ms": 1,
                "degraded_mode": false,
                "seeds": [],
                "waves": [],
                "rerank": [],
                "memory_hits": [],
                "wiki_hits": []
            }))
            .expect("valid trace");
            hub.record_trace(trace);
        }
        let traces = hub.latest_traces();
        assert_eq!(traces.len(), 50);
        assert_eq!(traces[0].trace_id, "trace-54");
        assert_eq!(traces[49].trace_id, "trace-5");
    }

    #[test]
    fn wiki_graph_excludes_hippocampus_nodes() {
        let graph = NeuronGraph::from_snapshot(GraphSnapshot {
            facts: Default::default(),
            cues: Vec::new(),
            memories: Vec::new(),
            wikis: vec![StoredWikiRow {
                id: "w1".to_string(),
                slug: "global/test".to_string(),
                rel_path: "global/test.md".to_string(),
                title: "Test".to_string(),
                compact_summary: "summary".to_string(),
                scope: "global".to_string(),
                workspace_hash: None,
                headings: Vec::new(),
                content_sha256: "hash".to_string(),
                base_activation: 0.5,
            }],
            synapses: Vec::new(),
        });
        let snapshot = wiki_graph(graph_snapshot(&graph, "all", None, 500, None, None));
        assert_eq!(snapshot.nodes.len(), 1);
        assert_eq!(snapshot.nodes[0].id, "wiki:w1");
    }
}
