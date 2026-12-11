export const frameMs = 1000 / 60;
export const maxPullPixels = 128;
export const springStrength = (distance) => Math.max(0.09, 0.16 - Math.min(6, distance - 1) * 0.014);
export const pullWeight = (distance) => Math.max(0.04, 0.38 * 0.54 ** (distance - 1));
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

// Smooth C-infinity harp-string tension: follows smoothly near home, then saturates asymptotically within range.
export function resistStarPull(point, home, range) {
  const delta = point.map((value, axis) => value - home[axis]);
  const distance = Math.hypot(...delta);
  if (distance <= 1e-6 || range <= 1e-6) return [...home];
  const stretch = range * Math.tanh(distance / range);
  return home.map((value, axis) => value + (delta[axis] * stretch) / distance);
}

// Connected constellation stars gracefully sing back to their home coordinate upon release.
export function starReleasePoint(_point, home) {
  return [...home];
}

export function hashId(id, salt = 0) {
  let hash = (2166136261 ^ Math.imul(salt | 0, 16777619)) >>> 0;
  const text = String(id ?? "");
  for (let i = 0; i < text.length; i += 1) {
    hash = Math.imul(hash ^ text.charCodeAt(i), 16777619) >>> 0;
  }
  return hash / 4294967296;
}

export function computeConstellationCore(nodes, adjacent) {
  const items = [];
  for (const node of nodes.values()) {
    if (![node.x, node.y, node.z].every(Number.isFinite)) continue;
    if (!adjacent || adjacent.has(node.id)) items.push(node);
  }
  if (!items.length) {
    for (const node of nodes.values()) {
      if ([node.x, node.y, node.z].every(Number.isFinite)) items.push(node);
    }
  }
  if (!items.length) return { center: [0, 0, 0], coreRadius: 110 };
  let sx = 0, sy = 0, sz = 0;
  for (const n of items) { sx += n.x; sy += n.y; sz += n.z; }
  const center = [sx / items.length, sy / items.length, sz / items.length];
  let rSum = 0;
  for (const n of items) {
    rSum += Math.hypot(n.x - center[0], n.y - center[1], n.z - center[2]);
  }
  const coreRadius = Math.max(85, rSum / items.length);
  return { center, coreRadius };
}

function normalize3(x, y, z) {
  const len = Math.hypot(x, y, z);
  return len > 1e-6 ? [x / len, y / len, z / len] : null;
}

function cross3(a, b) {
  return [
    a[1] * b[2] - a[2] * b[1],
    a[2] * b[0] - a[0] * b[2],
    a[0] * b[1] - a[1] * b[0],
  ];
}

export function solveMeanAnomaly(E0, e) {
  let M = E0;
  for (let i = 0; i < 6; i += 1) {
    const f = M + e * Math.sin(M) + 0.5 * e * e * Math.sin(2 * M) - E0;
    const df = 1 + e * Math.cos(M) + e * e * Math.cos(2 * M);
    M -= f / Math.max(0.05, df);
  }
  return M;
}

export function buildIsolatedOrbit(node, core, currentOrbitTime = 0, velHint = null) {
  const focus = core?.center ?? [0, 0, 0];
  const coreRadius = Math.max(85, core?.coreRadius ?? 110);
  const h1 = hashId(node.id, 1);
  const h2 = hashId(node.id, 2);
  const h3 = hashId(node.id, 3);
  const h4 = hashId(node.id, 4);
  const h5 = hashId(node.id, 5);

  let rx = (Number.isFinite(node.x) ? node.x : focus[0]) - focus[0];
  let ry = (Number.isFinite(node.y) ? node.y : focus[1]) - focus[1];
  let rz = (Number.isFinite(node.z) ? node.z : focus[2]) - focus[2];
  let r0 = Math.hypot(rx, ry, rz);
  if (r0 < 4) {
    const ang = h1 * Math.PI * 2;
    const rad = coreRadius * (0.9 + h2 * 0.5);
    rx = Math.cos(ang) * rad;
    ry = (h3 - 0.5) * rad * 0.6;
    rz = Math.sin(ang) * rad;
    r0 = Math.hypot(rx, ry, rz);
  }
  const rHat = [rx / r0, ry / r0, rz / r0];

  const e = 0.34 + h1 * 0.20;
  const aMin = r0 / (1 + e) + 1e-3;
  const aMax = r0 / (1 - e) - 1e-3;
  const targetPeri = coreRadius * (0.48 + h2 * 0.45);
  const desiredA = Math.max(targetPeri / (1 - e), r0 * (0.85 + h3 * 0.45), coreRadius * (0.95 + h4 * 0.45));
  const a = Math.min(aMax, Math.max(aMin, desiredA));
  const b = a * Math.sqrt(1 - e * e);

  const cosE = Math.max(-1, Math.min(1, (a - r0) / (a * e)));
  let wHat = null;
  if (velHint && Math.hypot(velHint[0], velHint[1], velHint[2]) > 1e-4) {
    const dot = velHint[0] * rHat[0] + velHint[1] * rHat[1] + velHint[2] * rHat[2];
    wHat = normalize3(velHint[0] - rHat[0] * dot, velHint[1] - rHat[1] * dot, velHint[2] - rHat[2] * dot);
  }
  let sinSign = h5 > 0.5 ? 1 : -1;
  if (velHint && Math.hypot(velHint[0], velHint[1], velHint[2]) > 1e-4) {
    const dot = velHint[0] * rHat[0] + velHint[1] * rHat[1] + velHint[2] * rHat[2];
    if (Math.abs(dot) > 1e-4) sinSign = dot >= 0 ? 1 : -1;
  }
  const sinE = sinSign * Math.sqrt(Math.max(0, 1 - cosE * cosE));
  const E0 = Math.atan2(sinE, cosE);

  if (!wHat) {
    const tilt = (h3 - 0.5) * 1.15;
    const refAxis = Math.abs(rHat[1]) < 0.85
      ? [Math.sin(tilt) * 0.55, Math.cos(tilt), Math.cos(h4 * Math.PI * 2) * 0.35]
      : [1, Math.sin(tilt) * 0.4, 0.3];
    const dirSign = h4 < 0.22 ? -1 : 1;
    const crossed = cross3(refAxis, rHat);
    wHat = normalize3(crossed[0] * dirSign, crossed[1] * dirSign, crossed[2] * dirSign) ?? [0, 0, 1];
  }

  const cosTheta = (a * (cosE - e)) / r0;
  const sinTheta = (b * sinE) / r0;
  const uHat = [
    rHat[0] * cosTheta - wHat[0] * sinTheta,
    rHat[1] * cosTheta - wHat[1] * sinTheta,
    rHat[2] * cosTheta - wHat[2] * sinTheta,
  ];
  const vHat = [
    rHat[0] * sinTheta + wHat[0] * cosTheta,
    rHat[1] * sinTheta + wHat[1] * cosTheta,
    rHat[2] * sinTheta + wHat[2] * cosTheta,
  ];

  const period = 30 + h5 * 36;
  const speed = (2 * Math.PI) / period;
  const M0 = solveMeanAnomaly(E0, e);

  return {
    focus: [...focus],
    axisU: [uHat[0] * a, uHat[1] * a, uHat[2] * a],
    axisV: [vHat[0] * b, vHat[1] * b, vHat[2] * b],
    phase: M0 - speed * currentOrbitTime,
    speed,
    e,
  };
}

export function evaluateOrbit(orbit, time = 0, out = [0, 0, 0]) {
  const { focus, axisU, axisV, phase, speed, e } = orbit;
  const M = phase + speed * time;
  const E = M + e * Math.sin(M) + 0.5 * e * e * Math.sin(2 * M);
  const c = Math.cos(E) - e;
  const s = Math.sin(E);
  out[0] = focus[0] + axisU[0] * c + axisV[0] * s;
  out[1] = focus[1] + axisU[1] * c + axisV[1] * s;
  out[2] = focus[2] + axisU[2] * c + axisV[2] * s;
  return out;
}
