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


// A node follows the pointer inside the free range, then approaches a soft outer limit.
export function resistStarPull(point, home, range) {
  const delta = point.map((value, axis) => value - home[axis]);
  const distance = Math.hypot(...delta);
  const free = range * .57;
  if (distance <= free) return point;
  const cushion = range - free;
  const stretch = free + cushion * (1 - Math.exp(-(distance - free) / cushion));
  return home.map((value, axis) => value + delta[axis] * stretch / distance);
}

export function starReleasePoint(point, home, range) {
  const delta = point.map((value, axis) => value - home[axis]);
  const distance = Math.hypot(...delta);
  const restRange = range * .37;
  if (distance <= restRange) return point;
  return home.map((value, axis) => value + delta[axis] * restRange / distance);
}
