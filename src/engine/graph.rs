pub(crate) mod refresh;

use crate::engine::lexical::LexicalIndex;
use crate::storage::sqlite::{GraphSnapshot, StoredMemoryRow, StoredWikiRow};
use std::collections::{HashMap, HashSet};

pub(crate) const SYNONYM_LIMIT: usize = 5;
pub(crate) const MIN_SYNONYM_SIMILARITY: f32 = 0.84;

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub enum NodeRef {
    Cue(u32),
    Memory(u32),
    Wiki(u32),
}

#[derive(Debug, Clone)]
pub struct AdjEdge {
    pub target: NodeRef,
    pub weight: f32,
}

#[derive(Debug, Clone)]
pub struct QuantizedVec {
    pub scale: f32,
    pub values: Vec<i8>,
}

impl QuantizedVec {
    pub fn quantize(vec: &[f32]) -> Self {
        let max_abs = vec
            .iter()
            .copied()
            .filter(|v| v.is_finite())
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        if max_abs <= 1e-12 {
            return Self {
                scale: 0.0,
                values: vec![0; vec.len()],
            };
        }
        let scale = max_abs / 127.0;
        let inv = 127.0 / max_abs;
        let values = vec
            .iter()
            .map(|&v| {
                if v.is_finite() {
                    (v * inv).round().clamp(-127.0, 127.0) as i8
                } else {
                    0
                }
            })
            .collect();
        Self { scale, values }
    }

    #[inline]
    pub fn dot(&self, query: &[f32]) -> f32 {
        if self.scale == 0.0 || self.values.len() != query.len() {
            return 0.0;
        }
        let (mut a0, mut a1, mut a2, mut a3) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        let (q_chunks, q_rem) = self.values.as_chunks::<4>();
        let (v_chunks, v_rem) = query.as_chunks::<4>();
        for (qc, vc) in q_chunks.iter().zip(v_chunks) {
            a0 += (qc[0] as f32) * vc[0];
            a1 += (qc[1] as f32) * vc[1];
            a2 += (qc[2] as f32) * vc[2];
            a3 += (qc[3] as f32) * vc[3];
        }
        let mut tail = 0.0_f32;
        for (&q, &v) in q_rem.iter().zip(v_rem.iter()) {
            tail += (q as f32) * v;
        }
        ((a0 + a1) + (a2 + a3) + tail) * self.scale
    }
}

#[derive(Debug, Default)]
pub struct NeuronGraph {
    revision: refresh::Revision,
    pub(crate) facts: crate::storage::sqlite::FactVectors,
    pub cue_id_to_idx: HashMap<String, u32>,
    pub norm_term_to_idx: HashMap<String, u32>,
    pub mem_id_to_idx: HashMap<String, u32>,
    pub wiki_id_to_idx: HashMap<String, u32>,

    pub cue_terms: Vec<String>,
    pub cue_ids: Vec<String>,
    pub cue_vectors: Vec<Option<QuantizedVec>>,
    pub cue_adj: Vec<Vec<AdjEdge>>,

    pub mem_meta: Vec<StoredMemoryRow>,
    pub mem_adj: Vec<Vec<AdjEdge>>,

    pub wiki_meta: Vec<StoredWikiRow>,
    pub wiki_adj: Vec<Vec<AdjEdge>>,
    pub(crate) lexical: LexicalIndex,
}

impl NeuronGraph {
    pub fn from_snapshot(snap: GraphSnapshot) -> Self {
        let mut graph = Self::default();
        graph.extend_snapshot(snap);
        graph
    }

    pub(crate) fn extend_snapshot(&mut self, snap: GraphSnapshot) {
        self.facts = snap.facts;
        for c in snap.cues {
            // Replicated memories can refer to a cue whose vector is already loaded.
            if self.cue_id_to_idx.contains_key(&c.id) {
                continue;
            }
            let idx = self.cue_terms.len() as u32;
            self.cue_id_to_idx.insert(c.id.clone(), idx);
            self.norm_term_to_idx.insert(c.norm_term, idx);
            self.cue_ids.push(c.id);
            self.cue_terms.push(c.term);
            self.cue_vectors.push(c.embedding);
            self.cue_adj.push(Vec::new());
        }
        for m in snap.memories {
            let idx = self.mem_meta.len() as u32;
            self.mem_id_to_idx.insert(m.id.clone(), idx);
            self.lexical
                .insert(NodeRef::Memory(idx), &[&m.compact_line]);
            self.mem_meta.push(m);
            self.mem_adj.push(Vec::new());
        }
        for w in snap.wikis {
            let idx = self.wiki_meta.len() as u32;
            self.wiki_id_to_idx.insert(w.id.clone(), idx);
            self.lexical
                .insert(NodeRef::Wiki(idx), &[&w.title, &w.compact_summary]);
            self.wiki_meta.push(w);
            self.wiki_adj.push(Vec::new());
        }
        self.extend_links(snap.synapses);
    }

    pub(crate) fn refresh_cue_vectors(
        &mut self,
        vectors: Vec<(String, Vec<f32>)>,
        mut links: Vec<crate::storage::sqlite::StoredSynapseRow>,
    ) {
        for (id, vector) in vectors {
            if let Some(&index) = self.cue_id_to_idx.get(&id) {
                self.cue_vectors[index as usize] = Some(QuantizedVec::quantize(&vector));
            }
        }
        for links in &mut self.cue_adj {
            links.retain(|link| !matches!(link.target, NodeRef::Cue(_)));
        }
        let has_vector = |id: &str| {
            self.cue_id_to_idx
                .get(id)
                .is_some_and(|&index| self.cue_vectors[index as usize].is_some())
        };
        links.retain(|edge| {
            edge.edge_type != "synonym" || has_vector(&edge.src_id) && has_vector(&edge.dst_id)
        });
        self.extend_links(links);
    }

    fn extend_links(&mut self, links: Vec<crate::storage::sqlite::StoredSynapseRow>) {
        let mut synonym_sources = HashSet::new();
        for s in links {
            if s.edge_type == "co_occur"
                || s.edge_type == "synonym"
                    && (!s.weight.is_finite() || s.weight < MIN_SYNONYM_SIMILARITY)
            {
                continue;
            }
            if let (Some(src), Some(dst)) = (
                self.resolve_ref(&s.src_type, &s.src_id),
                self.resolve_ref(&s.dst_type, &s.dst_id),
            ) {
                if let (NodeRef::Cue(index), NodeRef::Cue(_)) = (src, dst) {
                    synonym_sources.insert(index);
                }
                self.push_edge(src, dst, s.weight);
            }
        }
        for index in synonym_sources {
            let neighbors = &mut self.cue_adj[index as usize];
            let mut ranked: Vec<_> = neighbors
                .iter()
                .filter_map(|edge| match edge.target {
                    NodeRef::Cue(target) => Some((target, edge.weight)),
                    _ => None,
                })
                .collect();
            if ranked.len() > SYNONYM_LIMIT {
                ranked.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
                let retained: HashSet<_> = ranked
                    .into_iter()
                    .take(SYNONYM_LIMIT)
                    .map(|(target, _)| target)
                    .collect();
                neighbors.retain(|edge| match edge.target {
                    NodeRef::Cue(target) => retained.contains(&target),
                    _ => true,
                });
            }
        }
    }

    pub fn resolve_ref(&self, kind: &str, id: &str) -> Option<NodeRef> {
        match kind {
            "cue" => self.cue_id_to_idx.get(id).copied().map(NodeRef::Cue),
            "memory" => self.mem_id_to_idx.get(id).copied().map(NodeRef::Memory),
            "wiki" => self.wiki_id_to_idx.get(id).copied().map(NodeRef::Wiki),
            _ => None,
        }
    }

    pub fn push_edge(&mut self, src: NodeRef, dst: NodeRef, weight: f32) {
        let adj = match src {
            NodeRef::Cue(i) => &mut self.cue_adj[i as usize],
            NodeRef::Memory(i) => &mut self.mem_adj[i as usize],
            NodeRef::Wiki(i) => &mut self.wiki_adj[i as usize],
        };
        if let Some(existing) = adj.iter_mut().find(|e| e.target == dst) {
            existing.weight = existing.weight.max(weight);
        } else {
            adj.push(AdjEdge {
                target: dst,
                weight,
            });
        }
    }

    pub fn neighbors(&self, node: NodeRef) -> &[AdjEdge] {
        match node {
            NodeRef::Cue(i) => &self.cue_adj[i as usize],
            NodeRef::Memory(i) => &self.mem_adj[i as usize],
            NodeRef::Wiki(i) => &self.wiki_adj[i as usize],
        }
    }

    pub fn degree(&self, node: NodeRef) -> usize {
        self.neighbors(node).len().max(1)
    }

    pub fn match_exact_cues(&self, keywords: &[String]) -> Vec<u32> {
        let mut out = Vec::new();
        for kw in keywords {
            let norm = kw.trim().to_lowercase();
            if let Some(&idx) = self.norm_term_to_idx.get(&norm) {
                if !out.contains(&idx) {
                    out.push(idx);
                }
            }
        }
        out
    }

    /// Cosine similarity via dot product (vectors are stored L2-normalized).
    pub fn top_k_similar_cues(
        &self,
        query_vec: &[f32],
        top_k: usize,
        threshold: f32,
    ) -> Vec<(u32, f32)> {
        self.top_k_cues_where(query_vec, top_k, threshold, |_| true)
    }

    pub(crate) fn top_k_cues_where(
        &self,
        query_vec: &[f32],
        top_k: usize,
        threshold: f32,
        eligible: impl Fn(u32) -> bool,
    ) -> Vec<(u32, f32)> {
        let mut scored: Vec<(u32, f32)> = Vec::new();
        for (i, opt_v) in self.cue_vectors.iter().enumerate() {
            if let Some(v) = opt_v {
                if v.values.len() == query_vec.len() && eligible(i as u32) {
                    let dot = v.dot(query_vec);
                    if dot >= threshold {
                        scored.push((i as u32, dot));
                    }
                }
            }
        }
        scored.sort_unstable_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        scored.truncate(top_k);
        scored
    }
}

#[cfg(test)]
mod quality_tests {
    use super::{NeuronGraph, NodeRef, SYNONYM_LIMIT};
    use crate::storage::sqlite::{GraphSnapshot, StoredCueRow, StoredSynapseRow};

    #[test]
    fn keeps_only_strong_synonyms_and_excludes_cooccurrence_from_recall() {
        let cues = (0..10)
            .map(|value| StoredCueRow {
                id: value.to_string(),
                term: value.to_string(),
                norm_term: value.to_string(),
                embedding: None,
                degree: 0,
            })
            .collect();
        let synapses = (1..10)
            .map(|target| StoredSynapseRow {
                src_type: "cue".into(),
                src_id: "0".into(),
                dst_type: "cue".into(),
                dst_id: target.to_string(),
                edge_type: if target == 9 {
                    "co_occur".into()
                } else {
                    "synonym".into()
                },
                weight: 0.78 + target as f32 * 0.025,
            })
            .collect();
        let graph = NeuronGraph::from_snapshot(GraphSnapshot {
            facts: Default::default(),
            cues,
            memories: Vec::new(),
            wikis: Vec::new(),
            synapses,
        });
        let neighbors = graph.neighbors(NodeRef::Cue(0));
        assert_eq!(neighbors.len(), SYNONYM_LIMIT);
        assert!(neighbors
            .iter()
            .all(|edge| matches!(edge.target, NodeRef::Cue(4..=8))));
    }

    #[test]
    fn dot_includes_every_partial_chunk_and_rejects_mismatched_lengths() {
        for n in 0..12 {
            let v = super::QuantizedVec {
                scale: 0.5,
                values: vec![-2; n],
            };
            let q: Vec<f32> = (1..=n).map(|x| x as f32).collect();
            assert_eq!(v.dot(&q), -q.iter().sum::<f32>());
            assert_eq!(v.dot(&vec![1.0; n + 1]), 0.0);
        }
    }

    #[test]
    fn quantized_int8_vectors_preserve_cosine_similarity_and_save_memory() {
        use super::QuantizedVec;
        use crate::config::EMBEDDING_DIMENSIONS;
        let mut a = vec![0.0_f32; EMBEDDING_DIMENSIONS];
        let mut b = vec![0.0_f32; EMBEDDING_DIMENSIONS];
        for i in 0..EMBEDDING_DIMENSIONS {
            a[i] = ((i % 19) as f32 - 9.0) * 0.01;
            b[i] = ((i % 19) as f32 - 8.5) * 0.01;
        }
        let norm = |v: &mut [f32]| {
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            for x in v.iter_mut() {
                *x /= n;
            }
        };
        norm(&mut a);
        norm(&mut b);
        let exact: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
        let q = QuantizedVec::quantize(&a);
        assert_eq!(q.values.len(), EMBEDDING_DIMENSIONS);
        assert!((q.dot(&b) - exact).abs() < 0.005);
    }
}
