import { recallEdgeKey } from "./liveRecall.js";

const rankNode = (a, b) =>
  (b.user_mentions ?? 0) - (a.user_mentions ?? 0)
  || (b.degree ?? 0) - (a.degree ?? 0)
  || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

// Keep one complete source graph for search and inspection, but feed a bounded
// subgraph to the visualization. Real recall paths take precedence over detail budgets.
export function selectGraphDetail(graph, highlight, selectedId, limit, rankedNodes) {
  if (!limit || graph.nodes.length <= limit) {
    if (!limit || graph.links.length <= 3 * limit) return graph;
  }
  const protectedNodes = new Set(highlight.nodes.keys());
  for (const { source, target } of highlight.paths.values()) {
    protectedNodes.add(source);
    protectedNodes.add(target);
  }
  if (selectedId) protectedNodes.add(selectedId);
  const included = new Set();
  const nodes = [];
  const add = (node) => {
    if (included.has(node.id)) return;
    included.add(node.id);
    nodes.push(node);
  };
  for (const node of graph.nodes) if (protectedNodes.has(node.id)) add(node);
  // Sort once at the Observatory boundary; synthetic trace nodes are covered above.
  const ranked = rankedNodes ?? graph.nodes.toSorted(rankNode);
  for (const node of ranked) {
    if (nodes.length >= limit) break;
    add(node);
  }
  const eligible = graph.links.filter(({ source, target }) => included.has(source) && included.has(target));
  const maxLinks = 3 * limit;
  if (eligible.length <= maxLinks) return { nodes, links: eligible };
  const recallLinks = [];
  const rest = [];
  const strongest = new Map();
  const weight = (link) => link.weight ?? 0;
  for (const link of eligible) {
    const { source, target } = link;
    if (highlight.paths.has(recallEdgeKey(source, target)) || highlight.paths.has(recallEdgeKey(target, source))) {
      recallLinks.push(link);
    } else {
      rest.push(link);
      for (const id of [source, target]) {
        if (!strongest.has(id) || weight(link) > weight(strongest.get(id))) strongest.set(id, link);
      }
    }
  }
  const links = new Set(recallLinks);
  for (const link of strongest.values()) {
    if (links.size >= maxLinks) break;
    links.add(link);
  }
  if (links.size < maxLinks) {
    rest.sort((a, b) => weight(b) - weight(a));
    for (const link of rest) {
      if (links.size >= maxLinks) break;
      links.add(link);
    }
  }
  return { nodes, links: [...links] };
}

export function rankGraphNodes(nodes) {
  return nodes.toSorted(rankNode);
}

// The drawing budget is independent from what makes a useful starting point
// for a person. Never filter an explicit search by the discovery heuristics.
export function browseGraphNodes(ranked, query, all = false) {
  const term = query.trim().toLowerCase();
  const hits = [], topics = [], notes = [], pages = [];
  for (const node of ranked) {
    if (term || all) {
      if (!term || node.label.toLowerCase().includes(term) || node.id.toLowerCase().includes(term)) hits.push(node);
      if (hits.length === 50) break;
    } else if (node.node_type === "cue") {
      if (node.user_mentions > 0 && node.browse_keyword !== false && topics.length < 10) topics.push(node);
    } else if (node.node_type === "memory" && notes.length < 16 && (!node.status || node.status === "active")) {
      notes.push(node);
    } else if (node.node_type === "wiki" && pages.length < 8) {
      pages.push(node);
    }
    if (topics.length === 10 && notes.length === 16 && pages.length === 8) break;
  }
  return term || all ? hits : [...topics, ...notes, ...pages];
}

// Reuse the current graph only. Keep at most six neighbours per visible topic
// and avoid allocating a second full graph just to show a handful of captions.
export function topicMemories(topics, links, ranked) {
  const pairs = new Map(topics.filter(n => n.node_type === "cue").map(n => [n.id, new Set()]));
  const result = new Map();
  if (!pairs.size) return result;
  const notes = new Map();
  for (const {source, target} of links) {
    const topic = pairs.has(source) ? source : target;
    const candidates = pairs.get(topic);
    if (!candidates || candidates.size >= 6) continue;
    const other = topic === source ? target : source;
    candidates.add(other);
    notes.set(other, null);
  }
  for (const node of ranked) {
    if (notes.has(node.id) && node.node_type === "memory" && (!node.status || node.status === "active")) {
      notes.set(node.id, node.label);
    }
  }
  const used = new Set();
  for (const [topic, neighbors] of pairs) {
    const labels = [...neighbors].map(id => notes.get(id)).filter(Boolean);
    const label = labels.find(text => !used.has(text)) ?? labels[0];
    if (label) {
      result.set(topic, label);
      used.add(label);
    }
  }
  return result;
}
