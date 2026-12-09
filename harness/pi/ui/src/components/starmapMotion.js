export const frameMs = 1000 / 60;
export const maxPullPixels = 84;
export const springStrength = (distance) => 0.19 - Math.min(7, distance - 1) * 0.01;
export const pullWeight = (distance) => Math.max(0.036, 0.19 * 0.62 ** (distance - 1));
const nodeId = (endpoint) => typeof endpoint === "object" ? endpoint.id : endpoint;

export function chainDistances(start, edges, nodes) {
  const neighbors = new Map();
  for (const edge of edges.values()) {
    const source = nodeId(edge.source);
    const target = nodeId(edge.target);
    if (!nodes.has(source) || !nodes.has(target)) continue;
    if (!neighbors.has(source)) neighbors.set(source, []);
    if (!neighbors.has(target)) neighbors.set(target, []);
    neighbors.get(source).push(target);
    neighbors.get(target).push(source);
  }
  const distances = new Map([[start, 0]]);
  // Map iteration visits newly queued nodes in order, including downstream branches.
  for (const [id, distance] of distances) {
    for (const next of neighbors.get(id) ?? []) {
      if (!distances.has(next)) distances.set(next, distance + 1);
    }
  }
  distances.delete(start);
  return distances;
}
