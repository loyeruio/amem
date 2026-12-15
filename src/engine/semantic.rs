use super::graph::{NeuronGraph, NodeRef};
use std::collections::HashMap;

pub(super) const CANDIDATE: &str = "semantic_candidate";
pub(super) const CORROBORATED: &str = "semantic_corroborated";

#[derive(Default)]
struct Evidence {
    cues: Vec<u32>,
    best: f32,
    second: f32,
}

pub(super) struct Candidate {
    pub node: NodeRef,
    pub score: f32,
    pub reasons: Vec<String>,
}

pub(super) fn candidates(
    graph: &NeuronGraph,
    query: &[f32],
    eligible: impl Fn(NodeRef) -> bool,
) -> Vec<Candidate> {
    let mut matches = HashMap::<NodeRef, Evidence>::new();
    let within_scope = |cue| {
        let cue_ref = NodeRef::Cue(cue);
        graph.degree(cue_ref) <= 48
            && graph
                .neighbors(cue_ref)
                .iter()
                .any(|edge| !matches!(edge.target, NodeRef::Cue(_)) && eligible(edge.target))
    };
    for (cue, similarity) in graph.top_k_cues_where(query, 18, 0.54, within_scope) {
        let cue_ref = NodeRef::Cue(cue);
        for edge in graph.neighbors(cue_ref) {
            if matches!(edge.target, NodeRef::Cue(_)) || !eligible(edge.target) {
                continue;
            }
            let entry = matches.entry(edge.target).or_default();
            entry.cues.push(cue);
            if similarity >= entry.best {
                entry.second = entry.best;
                entry.best = similarity;
            } else {
                entry.second = entry.second.max(similarity);
            }
        }
    }

    let mut ranked: Vec<_> = matches
        .into_iter()
        .filter(|(_, evidence)| evidence.best >= 0.57 || evidence.second >= 0.54)
        .collect();
    ranked.sort_unstable_by(|(left_node, left), (right_node, right)| {
        let score = |value: &Evidence| value.best + 0.2 * value.second;
        let identity = |node| match node {
            NodeRef::Memory(index) => (0, index),
            NodeRef::Wiki(index) => (1, index),
            NodeRef::Cue(index) => (2, index),
        };
        score(right)
            .total_cmp(&score(left))
            .then_with(|| identity(*left_node).cmp(&identity(*right_node)))
    });
    ranked.truncate(16);
    ranked
        .into_iter()
        .map(|(node, evidence)| {
            let tag = if evidence.best >= 0.76 && evidence.second >= 0.66 {
                CORROBORATED
            } else {
                CANDIDATE
            };
            let mut reasons = vec![tag.to_owned()];
            reasons.extend(
                evidence
                    .cues
                    .into_iter()
                    .take(3)
                    .map(|cue| graph.cue_terms[cue as usize].clone()),
            );
            Candidate {
                node,
                score: 0.36 * evidence.best + 0.11 * evidence.second,
                reasons,
            }
        })
        .collect()
}

pub(super) fn awaiting_verification(reasons: &[String]) -> bool {
    reasons.iter().any(|reason| reason == CANDIDATE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::graph::{AdjEdge, QuantizedVec};

    #[test]
    fn cues_outside_scope_do_not_consume_the_shortlist() {
        let unrelated = AdjEdge {
            target: NodeRef::Memory(0),
            weight: 1.0,
        };
        let related = AdjEdge {
            target: NodeRef::Memory(1),
            weight: 1.0,
        };
        let mut graph = NeuronGraph::default();
        for i in 0..24 {
            graph.cue_terms.push(format!("cue {i}"));
            graph
                .cue_vectors
                .push(Some(QuantizedVec::quantize(if i < 22 {
                    &[1.0, 0.0]
                } else {
                    &[0.8, 0.6]
                })));
            graph.cue_adj.push(vec![if i < 22 {
                unrelated.clone()
            } else {
                related.clone()
            }]);
        }
        let hits = candidates(&graph, &[1.0, 0.0], |node| node == NodeRef::Memory(1));
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].node, NodeRef::Memory(1));
        assert!(!awaiting_verification(&hits[0].reasons));
    }
}
