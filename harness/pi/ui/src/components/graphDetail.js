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
