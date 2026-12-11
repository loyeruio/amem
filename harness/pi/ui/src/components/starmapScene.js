import {
  AdditiveBlending, BufferAttribute, BufferGeometry, CanvasTexture, Color, DynamicDrawUsage, Group,
  LineSegments, Points, PointsMaterial, ShaderMaterial, Vector3,
} from "three";
import { memoryLabel } from "./memoryText.js";
import { lensGlow, lensLine, lensProgress, mixLens } from "./graphLens.js";
import { harnessStyle, starPairKey, starTints, traceStarPaths } from "./starmapPaths.js";
import { buildIsolatedOrbit, computeConstellationCore, evaluateOrbit } from "./starmapMotion.js";

const LINK_OPACITY = 0.22;
const edgeColors = { contains: "#7a9fc8", synonym: "#71c7db", wikilink: "#a898dc", distilled_to: "#c7a6e6" };

const { memory: gold, cue: blue, wiki: lilac } = starTints;
const highlightWhite = new Color("#f9fbff");
const maxPaths = 450;
const maxParticles = 720;
const trailLagSeconds = [0.0, 0.24, 0.52, 0.84, 1.20, 1.60, 2.05];
const trailSegments = trailLagSeconds.length - 1;
const maxRipples = 120;

const endpointId = (endpoint) => typeof endpoint === "object" ? endpoint.id : endpoint;

export function starSize(node) {
  const base = node.node_type === "wiki" ? 2.7 : node.node_type === "memory" ? 1.9 : 1.08;
  const activity = Math.max(0, Number(node.base_activation) || 0);
  const connections = Math.max(0, Number(node.degree) || 0);
  return base + 0.47 * Math.log1p(Math.min(connections, 60)) + 0.68 * Math.tanh(activity);
}

export function mergeTopology(data, previous) {
  const nodes = new Map();
  const harnesses = new Map();
  for (const [index, candidate] of data.nodes.entries()) {
    const prior = previous?.nodes.get(candidate.id);
    const angle = index * 2.399963;
    const wiki = candidate.node_type === "wiki";
    const radius = 24 + Math.sqrt(index) * 12;
    const node = prior ?? {
      x: Math.cos(angle) * radius,
      y: (wiki ? 56 : -12) + Math.sin(angle * 0.73) * radius * 0.64,
      z: Math.sin(angle) * radius,
    };
    if (node.label !== candidate.label) {
      node.starLabel = candidate.node_type === "memory" ? memoryLabel(candidate.label) : candidate.label || candidate.id;
    }
    Object.assign(node, candidate, { starSize: starSize(candidate) });
    nodes.set(candidate.id, node);
    const harness = harnessStyle(candidate.source_agent);
    if (harness) harnesses.set(candidate.id, harness);
  }

  const links = new Map();
  const hidden = new Map();
  const orientations = new Map();
  const adjacent = new Map();
  let particleCount = 0;
  for (const candidate of data.links) {
    const source = endpointId(candidate.source);
    const target = endpointId(candidate.target);
    if (source === target || !nodes.has(source) || !nodes.has(target)) continue;
    const kind = candidate.edge_type ?? "live";
    const pair = starPairKey(source, target);
    const key = `${kind}:${pair}`;
    if (kind === "co_occur") {
      if (!hidden.has(pair)) hidden.set(pair, { source, target });
      continue;
    }
    if (!candidate.live_only && !edgeColors[kind]) continue;
    if (links.has(key)) {
      links.get(key).weight = Math.max(links.get(key).weight, candidate.weight ?? 0);
      continue;
    }
    const prior = previous?.links.get(key);
    const edge = prior ?? { source, target };
    edge.key = pair;
    edge.kind = kind;
    edge.weight = candidate.weight ?? 0;
    edge.liveOnly = Boolean(candidate.live_only);
    edge.particles = !edge.liveOnly && particleCount < 36 && links.size % 9 === 0 ? 1 : 0;
    particleCount += edge.particles;
    links.set(key, edge);
    if (!edge.liveOnly) {
      orientations.set(pair, endpointId(edge.source));
      if (!adjacent.has(source)) adjacent.set(source, new Map());
      if (!adjacent.has(target)) adjacent.set(target, new Map());
      adjacent.get(source).set(target, edge);
      adjacent.get(target).set(source, edge);
    }
  }
  const sameObjects = (next, old) => next.size === old.size && [...next].every(([key, value]) => old.get(key) === value);
  const changed = !previous || !sameObjects(nodes, previous.nodes) || !sameObjects(links, previous.links);
  return { nodes, links, orientations, adjacent, hidden, harnesses, changed };
}

function radialTexture() {
  const surface = document.createElement("canvas");
  surface.width = surface.height = 96;
  const brush = surface.getContext("2d");
  const glow = brush.createRadialGradient(48, 48, 0, 48, 48, 48);
  glow.addColorStop(0, "rgba(255,255,255,1)");
  glow.addColorStop(0.15, "rgba(255,255,255,.91)");
  glow.addColorStop(0.36, "rgba(255,255,255,.40)");
  glow.addColorStop(0.67, "rgba(255,255,255,.09)");
  glow.addColorStop(1, "rgba(255,255,255,0)");
  brush.fillStyle = glow;
  brush.fillRect(0, 0, 96, 96);
  return new CanvasTexture(surface);
}

const starVertex = `
  uniform float pixelRatio;
  uniform float maxPointSize;
  uniform float breathTime;
  uniform float orbitTime;
  uniform float legendProgress;
  attribute vec3 starColor;
  attribute float starSize;
  attribute float starShape;
  attribute vec2 starGlow;
  attribute vec2 starBreath;
  attribute vec3 orbitFocus;
  attribute vec3 orbitU;
  attribute vec3 orbitV;
  attribute vec4 orbitMeta;
  varying vec3 vColor;
  varying float vShape;
  varying float vGlow;
  void main() {
    vec3 worldPos = position;
    float flybyBoost = 1.0;
    if (orbitMeta.w > 0.5 && orbitTime >= 0.0) {
      float m = orbitMeta.x + orbitMeta.y * orbitTime;
      float e = orbitMeta.z;
      float ecc = m + e * sin(m) + 0.5 * e * e * sin(2.0 * m);
      worldPos = orbitFocus + orbitU * (cos(ecc) - e) + orbitV * sin(ecc);
      flybyBoost = 1.0 + 0.22 * max(0.0, cos(ecc));
    }
    vec4 view = modelViewMatrix * vec4(worldPos, 1.0);
    gl_Position = projectionMatrix * view;
    gl_PointSize = clamp(starSize * pixelRatio * 320.0 / max(1.0, -view.z), 6.0, maxPointSize);
    vColor = starColor;
    vShape = starShape;
    vGlow = mix(starGlow.x, starGlow.y, legendProgress) * flybyBoost;
    if (breathTime >= 0.0) {
      float cycle = fract(breathTime / starBreath.y + starBreath.x);
      float amount = starShape < 0.5 ? 0.46 : 0.42;
      vGlow *= 1.0 + amount * sin(cycle * 6.2831853);
    }
  }
`;

const starFragment = `
  varying vec3 vColor;
  varying float vShape;
  varying float vGlow;
  float ray(vec2 p, vec2 direction) {
    float across = dot(p, vec2(-direction.y, direction.x));
    float along = dot(p, direction);
    return exp(-abs(across) * 46.0 - abs(along) * 5.2);
  }
  void main() {
    vec2 p = gl_PointCoord - vec2(0.5);
    float r = length(p);
    float feather = 1.0 - smoothstep(0.29, 0.49, r);
    float core = exp(-r * r * 98.0);
    float light;
    if (vShape < 0.5) {
      light = 0.60 * exp(-r * r * 24.0);
    } else if (vShape < 1.5) {
      float cross = ray(p, vec2(1.0, 0.0)) + ray(p, vec2(0.0, 1.0));
      light = 0.66 * core + 0.29 * exp(-r * 8.0) + 0.32 * cross;
    } else {
      float spikes = ray(p, vec2(1.0, 0.0))
                   + ray(p, vec2(0.5, 0.8660254))
                   + ray(p, vec2(-0.5, 0.8660254));
      light = 0.76 * core + 0.36 * exp(-r * 6.0) + 0.30 * spikes;
    }
    vec3 color = mix(vColor, vec3(1.0), core * (vShape < 0.5 ? 0.65 : 1.0));
    gl_FragColor = vec4(color, min(light, 1.0) * feather * vGlow);
    #include <colorspace_fragment>
  }
`;

const lineVertex = `
  attribute vec3 color;
  attribute vec2 lineGlow;
  uniform float legendProgress;
  varying vec3 vColor;
  void main() {
    gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0);
    vColor = color * mix(lineGlow.x, lineGlow.y, legendProgress);
  }
`;
const lineFragment = `
  varying vec3 vColor;
  uniform float lineOpacity;
  void main() {
    gl_FragColor = vec4(vColor, lineOpacity);
    #include <colorspace_fragment>
  }
`;

const cometTailVertex = `
  uniform float orbitTime;
  attribute vec3 orbitFocus;
  attribute vec3 orbitU;
  attribute vec3 orbitV;
  attribute vec4 orbitMeta;
  attribute vec3 tailColor;
  attribute vec2 tailMeta;
  varying vec4 vColorAlpha;
  void main() {
    if (orbitMeta.w < 0.5) {
      gl_Position = vec4(2.0, 2.0, 2.0, 1.0);
      vColorAlpha = vec4(0.0);
      return;
    }
    float t = orbitTime - tailMeta.x;
    float m = orbitMeta.x + orbitMeta.y * t;
    float e = orbitMeta.z;
    float ecc = m + e * sin(m) + 0.5 * e * e * sin(2.0 * m);
    vec3 worldPos = orbitFocus + orbitU * (cos(ecc) - e) + orbitV * sin(ecc);
    float speedGlow = 0.45 + 0.55 * clamp(0.5 + 0.5 * cos(ecc), 0.0, 1.0);
    gl_Position = projectionMatrix * modelViewMatrix * vec4(worldPos, 1.0);
    vColorAlpha = vec4(tailColor * (0.65 + 0.45 * tailMeta.y), tailMeta.y * speedGlow * 0.42);
  }
`;

const cometTailFragment = `
  varying vec4 vColorAlpha;
  void main() {
    if (vColorAlpha.a <= 0.002) discard;
    gl_FragColor = vColorAlpha;
    #include <colorspace_fragment>
  }
`;

const dynamic = (count, size) => new BufferAttribute(new Float32Array(count * size), size).setUsage(DynamicDrawUsage);
const finitePoint = (node) => node && Number.isFinite(node.x) && Number.isFinite(node.y) && Number.isFinite(node.z);

export function createStarmap(observatory = false) {
  const group = new Group();
  const blend = { value: 1 };
  let fromLens = null;
  let currentLens = null;
  let lensStarted = -Infinity;
  const stars = new Points(new BufferGeometry(), new ShaderMaterial({
    vertexShader: starVertex,
    fragmentShader: starFragment,
    uniforms: {
      pixelRatio: { value: 1 },
      maxPointSize: { value: 72 },
      breathTime: { value: -1 },
      orbitTime: { value: 0 },
      legendProgress: blend,
    },
    transparent: true, depthWrite: false, blending: AdditiveBlending, toneMapped: false,
  }));
  const edges = new LineSegments(new BufferGeometry(), new ShaderMaterial({
    vertexShader: lineVertex, fragmentShader: lineFragment, transparent: true, depthWrite: false,
    blending: AdditiveBlending, toneMapped: false,
    uniforms: { legendProgress: blend, lineOpacity: { value: observatory ? 0.26 : LINK_OPACITY } },
  }));
  const particles = new Points(new BufferGeometry()
    .setAttribute("position", dynamic(maxParticles, 3))
    .setAttribute("color", dynamic(maxParticles, 3)), new PointsMaterial({
    map: radialTexture(), vertexColors: true, size: 5, sizeAttenuation: false, transparent: true,
    blending: AdditiveBlending, depthWrite: false, opacity: 0.8, toneMapped: false,
  }));
  const cometTrails = new LineSegments(new BufferGeometry(), new ShaderMaterial({
    vertexShader: cometTailVertex,
    fragmentShader: cometTailFragment,
    uniforms: { orbitTime: stars.material.uniforms.orbitTime },
    transparent: true,
    depthWrite: false,
    blending: AdditiveBlending,
    toneMapped: false,
  }));
  for (const object of [stars, edges, particles, cometTrails]) object.frustumCulled = false;
  for (const object of [stars, edges, particles, cometTrails]) object.geometry.setDrawRange(0, 0);
  group.add(cometTrails, edges, stars, particles);

  let nodes = [];
  let structuralEdges = [];
  let visibleEdges = [];
  let pulses = [];
  let ripples = [];
  let maxStarSize = 0;
  let orbitCore = { center: [0, 0, 0], coreRadius: 110 };
  const isolatedMap = new Map();
  const edgesByNode = new Map();
  let tensionNodeId = null;
  let tensionAmount = 0;
  const tempOrbitVec = [0, 0, 0];
  const tempOrbitPoint = new Vector3();
  const tint = new Color();
  const otherColor = new Color();
  const viewPoint = new Vector3();

  function rebuild(topology) {
    nodes = [...topology.nodes.values()];
    structuralEdges = [...topology.links.values()].filter((edge) => !edge.liveOnly);
    isolatedMap.clear();
    edgesByNode.clear();
    ripples = [];
    tensionNodeId = null;
    tensionAmount = 0;
    stars.geometry.dispose();
    edges.geometry.dispose();
    cometTrails.geometry.dispose();
    cometTrails.geometry = new BufferGeometry();
    cometTrails.geometry.setDrawRange(0, 0);
    stars.geometry = new BufferGeometry()
      .setAttribute("position", dynamic(nodes.length, 3))
      .setAttribute("starColor", dynamic(nodes.length, 3))
      .setAttribute("starSize", new BufferAttribute(new Float32Array(nodes.length), 1))
      .setAttribute("starShape", new BufferAttribute(new Float32Array(nodes.length), 1))
      .setAttribute("starBreath", new BufferAttribute(new Float32Array(nodes.length * 2), 2))
      .setAttribute("starGlow", dynamic(nodes.length, 2))
      .setAttribute("orbitFocus", new BufferAttribute(new Float32Array(nodes.length * 3), 3))
      .setAttribute("orbitU", new BufferAttribute(new Float32Array(nodes.length * 3), 3))
      .setAttribute("orbitV", new BufferAttribute(new Float32Array(nodes.length * 3), 3))
      .setAttribute("orbitMeta", dynamic(nodes.length, 4));
    edges.geometry = new BufferGeometry()
      .setAttribute("position", dynamic((structuralEdges.length + maxPaths) * 2, 3))
      .setAttribute("color", dynamic((structuralEdges.length + maxPaths) * 2, 3))
      .setAttribute("lineGlow", dynamic((structuralEdges.length + maxPaths) * 2, 2));
    edges.geometry.setDrawRange(0, 0);
    const { starSize, starShape, starBreath } = stars.geometry.attributes;
    maxStarSize = 0;
    nodes.forEach((node, index) => {
      const shape = node.node_type === "wiki" ? 2 : node.node_type === "memory" ? 1 : 0;
      const size = (shape === 2 ? 51 : shape === 1 ? 34 : 15) + node.starSize * 3.5;
      starShape.setX(index, shape);
      starSize.setX(index, size);
      let hash = 2166136261;
      for (const character of node.id) hash = Math.imul(hash ^ character.codePointAt(0), 16777619);
      const phase = (hash & 0xffff) / 65536;
      const period = 4.8 + (hash >>> 16) / 65536 * 4.2;
      starBreath.setXY(index, phase, period);
      maxStarSize = Math.max(maxStarSize, size);
    });
  }

  function writeOrbitVertex(index, orbit, active) {
    const { orbitFocus, orbitU, orbitV, orbitMeta } = stars.geometry.attributes;
    if (!orbitFocus || !orbitU || !orbitV || !orbitMeta) return;
    orbitFocus.setXYZ(index, orbit.focus[0], orbit.focus[1], orbit.focus[2]);
    orbitU.setXYZ(index, orbit.axisU[0], orbit.axisU[1], orbit.axisU[2]);
    orbitV.setXYZ(index, orbit.axisV[0], orbit.axisV[1], orbit.axisV[2]);
    orbitMeta.setXYZW(index, orbit.phase, orbit.speed, orbit.e, active ? 1 : 0);
  }

  function writeTrailOrbit(trailBase, orbit, active) {
    const { orbitFocus, orbitU, orbitV, orbitMeta } = cometTrails.geometry.attributes;
    if (!orbitFocus || !orbitU || !orbitV || !orbitMeta) return;
    const verts = trailSegments * 2;
    for (let i = 0; i < verts; i += 1) {
      const v = trailBase + i;
      orbitFocus.setXYZ(v, orbit.focus[0], orbit.focus[1], orbit.focus[2]);
      orbitU.setXYZ(v, orbit.axisU[0], orbit.axisU[1], orbit.axisU[2]);
      orbitV.setXYZ(v, orbit.axisV[0], orbit.axisV[1], orbit.axisV[2]);
      orbitMeta.setXYZW(v, orbit.phase, orbit.speed, orbit.e, active ? 1 : 0);
    }
  }

  function syncTrailColors() {
    const { starColor, starGlow } = stars.geometry.attributes;
    const { tailColor } = cometTrails.geometry.attributes;
    if (!starColor || !starGlow || !tailColor || !isolatedMap.size) return;
    const verts = trailSegments * 2;
    for (const entry of isolatedMap.values()) {
      const glow = Math.min(1.12, Math.max(0.22, starGlow.getY(entry.index)));
      const r = starColor.getX(entry.index) * glow;
      const g = starColor.getY(entry.index) * glow;
      const b = starColor.getZ(entry.index) * glow;
      for (let i = 0; i < verts; i += 1) {
        tailColor.setXYZ(entry.trailBase + i, r, g, b);
      }
    }
    tailColor.needsUpdate = true;
  }

  function initIsolatedOrbits(topology) {
    isolatedMap.clear();
    cometTrails.geometry.dispose();
    cometTrails.geometry = new BufferGeometry();
    cometTrails.geometry.setDrawRange(0, 0);
    if (!topology || !nodes.length) return;
    orbitCore = computeConstellationCore(topology.nodes, topology.adjacent);
    const t = stars.material.uniforms.orbitTime.value;
    const { orbitFocus, orbitU, orbitV, orbitMeta } = stars.geometry.attributes;
    if (!orbitMeta) return;
    const isolatedList = [];
    nodes.forEach((node, index) => {
      if (topology.adjacent?.has(node.id) || !finitePoint(node)) {
        orbitMeta.setW(index, 0);
        return;
      }
      const orbit = buildIsolatedOrbit(node, orbitCore, t);
      writeOrbitVertex(index, orbit, true);
      const trailBase = isolatedList.length * trailSegments * 2;
      const entry = { index, node, orbit, trailBase, paused: false, pausedAt: t };
      isolatedMap.set(node.id, entry);
      isolatedList.push(entry);
    });
    orbitFocus.needsUpdate = true;
    orbitU.needsUpdate = true;
    orbitV.needsUpdate = true;
    orbitMeta.needsUpdate = true;
    if (!isolatedList.length) return;

    const vertexCount = isolatedList.length * trailSegments * 2;
    cometTrails.geometry = new BufferGeometry()
      .setAttribute("position", new BufferAttribute(new Float32Array(vertexCount * 3), 3))
      .setAttribute("orbitFocus", new BufferAttribute(new Float32Array(vertexCount * 3), 3))
      .setAttribute("orbitU", new BufferAttribute(new Float32Array(vertexCount * 3), 3))
      .setAttribute("orbitV", new BufferAttribute(new Float32Array(vertexCount * 3), 3))
      .setAttribute("orbitMeta", dynamic(vertexCount, 4))
      .setAttribute("tailColor", dynamic(vertexCount, 3))
      .setAttribute("tailMeta", new BufferAttribute(new Float32Array(vertexCount * 2), 2));
    const tailMeta = cometTrails.geometry.attributes.tailMeta;
    for (const entry of isolatedList) {
      writeTrailOrbit(entry.trailBase, entry.orbit, true);
      for (let s = 0; s < trailSegments; s += 1) {
        const v0 = entry.trailBase + s * 2;
        const v1 = v0 + 1;
        tailMeta.setXY(v0, trailLagSeconds[s], (1 - s / trailSegments) ** 1.55);
        tailMeta.setXY(v1, trailLagSeconds[s + 1], (1 - (s + 1) / trailSegments) ** 1.55);
      }
    }
    cometTrails.geometry.setDrawRange(0, vertexCount);
    syncTrailColors();
  }

  function advanceOrbitTime(deltaSeconds) {
    if (isolatedMap.size && Number.isFinite(deltaSeconds) && deltaSeconds > 0) {
      stars.material.uniforms.orbitTime.value += deltaSeconds;
    }
  }

  function getNodeWorldPosition(node, targetVec) {
    if (!node) return targetVec.set(0, 0, 0);
    const entry = isolatedMap.get(node.id);
    if (entry && !entry.paused) {
      evaluateOrbit(entry.orbit, stars.material.uniforms.orbitTime.value, tempOrbitVec);
      return targetVec.set(tempOrbitVec[0], tempOrbitVec[1], tempOrbitVec[2]);
    }
    return targetVec.set(node.x, node.y, node.z);
  }

  function freezeNodeOrbit(node) {
    const entry = node && isolatedMap.get(node.id);
    if (!entry || entry.paused) return false;
    const t = stars.material.uniforms.orbitTime.value;
    evaluateOrbit(entry.orbit, t, tempOrbitVec);
    entry.node.x = tempOrbitVec[0];
    entry.node.y = tempOrbitVec[1];
    entry.node.z = tempOrbitVec[2];
    entry.paused = true;
    entry.pausedAt = t;
    const { position, orbitMeta } = stars.geometry.attributes;
    position?.setXYZ(entry.index, entry.node.x, entry.node.y, entry.node.z);
    orbitMeta?.setW(entry.index, 0);
    if (position) position.needsUpdate = true;
    if (orbitMeta) orbitMeta.needsUpdate = true;
    const trailMeta = cometTrails.geometry.attributes.orbitMeta;
    if (trailMeta) {
      const verts = trailSegments * 2;
      for (let i = 0; i < verts; i += 1) trailMeta.setW(entry.trailBase + i, 0);
      trailMeta.needsUpdate = true;
    }
    stars.geometry.boundingSphere = null;
    return true;
  }

  function relaunchNodeOrbit(node, velHint = null) {
    const entry = node && isolatedMap.get(node.id);
    if (!entry || !finitePoint(node)) return false;
    const t = stars.material.uniforms.orbitTime.value;
    entry.orbit = buildIsolatedOrbit(node, orbitCore, t, velHint);
    entry.paused = false;
    entry.pausedAt = t;
    writeOrbitVertex(entry.index, entry.orbit, true);
    const { position, orbitFocus, orbitU, orbitV, orbitMeta } = stars.geometry.attributes;
    position?.setXYZ(entry.index, node.x, node.y, node.z);
    if (position) position.needsUpdate = true;
    if (orbitFocus) orbitFocus.needsUpdate = true;
    if (orbitU) orbitU.needsUpdate = true;
    if (orbitV) orbitV.needsUpdate = true;
    if (orbitMeta) orbitMeta.needsUpdate = true;
    writeTrailOrbit(entry.trailBase, entry.orbit, true);
    const trailAttrs = cometTrails.geometry.attributes;
    if (trailAttrs.orbitFocus) trailAttrs.orbitFocus.needsUpdate = true;
    if (trailAttrs.orbitU) trailAttrs.orbitU.needsUpdate = true;
    if (trailAttrs.orbitV) trailAttrs.orbitV.needsUpdate = true;
    if (trailAttrs.orbitMeta) trailAttrs.orbitMeta.needsUpdate = true;
    stars.geometry.boundingSphere = null;
    return true;
  }

  function setPausedOrbits(pausedIds) {
    if (!isolatedMap.size) return;
    const t = stars.material.uniforms.orbitTime.value;
    const { position, orbitMeta } = stars.geometry.attributes;
    const trailMeta = cometTrails.geometry.attributes.orbitMeta;
    let posDirty = false;
    let metaDirty = false;
    const verts = trailSegments * 2;
    for (const [id, entry] of isolatedMap) {
      const want = pausedIds.has(id);
      if (want && !entry.paused) {
        evaluateOrbit(entry.orbit, t, tempOrbitVec);
        entry.node.x = tempOrbitVec[0];
        entry.node.y = tempOrbitVec[1];
        entry.node.z = tempOrbitVec[2];
        entry.paused = true;
        entry.pausedAt = t;
        position?.setXYZ(entry.index, entry.node.x, entry.node.y, entry.node.z);
        orbitMeta?.setW(entry.index, 0);
        if (trailMeta) {
          for (let i = 0; i < verts; i += 1) trailMeta.setW(entry.trailBase + i, 0);
        }
        posDirty = true;
        metaDirty = true;
      } else if (!want && entry.paused) {
        entry.orbit.phase -= entry.orbit.speed * (t - entry.pausedAt);
        entry.paused = false;
        orbitMeta?.setX(entry.index, entry.orbit.phase);
        orbitMeta?.setW(entry.index, 1);
        if (trailMeta) {
          for (let i = 0; i < verts; i += 1) {
            trailMeta.setX(entry.trailBase + i, entry.orbit.phase);
            trailMeta.setW(entry.trailBase + i, 1);
          }
        }
        metaDirty = true;
      }
    }
    if (posDirty && position) {
      position.needsUpdate = true;
      stars.geometry.boundingSphere = null;
    }
    if (metaDirty && orbitMeta) orbitMeta.needsUpdate = true;
    if (metaDirty && trailMeta) trailMeta.needsUpdate = true;
  }

  function isIsolated(nodeId) {
    return isolatedMap.has(nodeId);
  }

  function updateColors(topology, hoveredId, selectedId, highlight, colorByMachine, machineColors, nextLens, now) {
    if (currentLens !== nextLens) {
      fromLens = currentLens;
      currentLens = nextLens;
      lensStarted = now;
    }
    const recalled = highlight.nodeColors.size > 0;
    const center = hoveredId ?? (recalled ? null : selectedId);
    const activePaths = new Map();
    for (const path of highlight.paths.values()) {
      if (!topology.nodes.has(path.source) || !topology.nodes.has(path.target)) continue;
      const key = starPairKey(path.source, path.target);
      if (!activePaths.has(key) && activePaths.size < maxPaths) activePaths.set(key, path);
    }
    const focus = topology.nodes.has(center) ? traceStarPaths(topology, center, activePaths) : null;

    const { starColor, starGlow } = stars.geometry.attributes;
    nodes.forEach((node, index) => {
      const colors = focus ? undefined : highlight.nodeColors.get(node.id);
      const picked = node.id === hoveredId || node.id === selectedId;
      const hit = highlight.hits.has(node.id);
      const seed = highlight.seeds.has(node.id);
      const onPath = highlight.active.has(node.id);
      const base = (colors?.size > 1 ? lilac : colors?.values().next().value)
        ?? (colorByMachine ? machineColors.get(node.origin_machine_id) : null)
        ?? (node.node_type === "wiki" ? lilac : node.node_type === "cue" ? blue : gold);
      tint.set(base);
      if (picked || hit) tint.lerp(highlightWhite, 0.35);
      starColor.setXYZ(index, tint.r, tint.g, tint.b);
      const glow = focus ? (node.id === center ? 1 : focus.nodes.has(node.id) ? 0.94 : 0.12)
        : recalled ? (picked || hit ? 1 : seed ? 0.9 : onPath ? 0.7 : 0.13) : observatory ? 1.04 : 0.94;
      starGlow.setXY(index, lensGlow(fromLens, node.id, glow), lensGlow(currentLens, node.id, glow));
    });
    starColor.needsUpdate = true;
    starGlow.needsUpdate = true;
    syncTrailColors();

    pulses = [];
    for (const path of highlight.paths.values()) {
      const from = topology.nodes.get(path.source);
      const to = topology.nodes.get(path.target);
      if (!from || !to) continue;
      const key = starPairKey(path.source, path.target);
      if (focus && !focus.links.has(key)) continue;
      for (const color of path.pulseColors.values()) {
        if (pulses.length >= maxParticles) break;
        tint.set(color).multiplyScalar(topology.hidden.has(key) ? 0.32 : 0.85);
        pulses.push({ from, to, red: tint.r, green: tint.g, blue: tint.b,
          fromGlow: lensLine(fromLens, from.id, to.id, 1, 1), toGlow: lensLine(currentLens, from.id, to.id, 1, 1) });
      }
    }

    visibleEdges = [];
    const written = new Set();
    const addEdge = (edge, structural) => {
      const source = endpointId(edge.source);
      const target = endpointId(edge.target);
      const key = starPairKey(source, target);
      if (written.has(key)) return;
      const from = topology.nodes.get(source);
      const to = topology.nodes.get(target);
      if (!from || !to) return;
      const active = activePaths.get(key);
      const pathColors = focus?.links.get(key);
      const origin = topology.harnesses.get(source) ?? topology.harnesses.get(target);
      const fallback = origin?.color ?? edgeColors[edge.kind] ?? blue;
      if (pathColors) {
        const colors = pathColors.length ? pathColors : [fallback];
        colors.forEach((color, index) => {
          visibleEdges.push({ from, to, start: index / colors.length, end: (index + 1) / colors.length,
            color, brightness: topology.hidden.has(key) ? 0.50 : 1 });
        });
      } else {
        const recallColors = !focus && active ? [...active.colors.values()] : null;
        const brightness = recallColors?.length ? (structural ? 1 : topology.hidden.has(key) ? 0.18 : 0.68)
          : focus || recalled ? 0.025 : observatory ? 0.37 : 0.32;
        visibleEdges.push({ from, to, start: 0, end: 1, color: recallColors?.[0] ?? fallback,
          mixed: recallColors?.slice(1), brightness });
      }
      written.add(key);
    };
    for (const edge of structuralEdges) addEdge(edge, true);
    for (const path of activePaths.values()) addEdge(path, false);
    const vertexCount = visibleEdges.length * 2;
    if (edges.geometry.attributes.position.count < vertexCount) {
      edges.geometry.dispose();
      edges.geometry = new BufferGeometry()
        .setAttribute("position", dynamic(Math.ceil(vertexCount * 1.25), 3))
        .setAttribute("color", dynamic(Math.ceil(vertexCount * 1.25), 3))
        .setAttribute("lineGlow", dynamic(Math.ceil(vertexCount * 1.25), 2));
    }
    const { color, lineGlow } = edges.geometry.attributes;
    edgesByNode.clear();
    const recordEdgeNode = (id, index) => {
      let bucket = edgesByNode.get(id);
      if (!bucket) {
        bucket = [];
        edgesByNode.set(id, bucket);
      }
      bucket.push(index);
    };
    visibleEdges.forEach((edge, index) => {
      tint.set(edge.color);
      for (const next of edge.mixed ?? []) tint.lerp(otherColor.set(next), 0.5);
      const previous = lensLine(fromLens, edge.from.id, edge.to.id, edge.brightness, 0.76);
      const next = lensLine(currentLens, edge.from.id, edge.to.id, edge.brightness, 0.76);
      edge.basePrev = previous;
      edge.baseNext = next;
      recordEdgeNode(edge.from.id, index);
      recordEdgeNode(edge.to.id, index);
      const boost = tensionAmount > 0.001 && (edge.from.id === tensionNodeId || edge.to.id === tensionNodeId)
        ? tensionAmount * 0.78 : 0;
      color.setXYZ(index * 2, tint.r, tint.g, tint.b);
      color.setXYZ(index * 2 + 1, tint.r, tint.g, tint.b);
      lineGlow.setXY(index * 2, Math.min(1.75, previous + boost), Math.min(1.75, next + boost));
      lineGlow.setXY(index * 2 + 1, Math.min(1.75, previous + boost), Math.min(1.75, next + boost));
    });
    edges.geometry.setDrawRange(0, vertexCount);
    color.needsUpdate = true;
    lineGlow.needsUpdate = true;
    return focus?.legend ?? [];
  }

  function setDragTension(nodeId, amount = 0) {
    const nextId = nodeId && amount > 0.001 ? nodeId : null;
    const nextAmount = nextId ? Math.min(1.5, Math.max(0, amount)) : 0;
    if (nextId === tensionNodeId && Math.abs(nextAmount - tensionAmount) < 0.01) return;
    const lineGlow = edges.geometry.attributes.lineGlow;
    if (!lineGlow) {
      tensionNodeId = nextId;
      tensionAmount = nextAmount;
      return;
    }
    const affected = new Set();
    if (tensionNodeId) for (const idx of edgesByNode.get(tensionNodeId) ?? []) affected.add(idx);
    if (nextId) for (const idx of edgesByNode.get(nextId) ?? []) affected.add(idx);
    tensionNodeId = nextId;
    tensionAmount = nextAmount;
    if (!affected.size) return;
    for (const idx of affected) {
      const edge = visibleEdges[idx];
      if (!edge) continue;
      const boost = tensionNodeId && (edge.from.id === tensionNodeId || edge.to.id === tensionNodeId)
        ? tensionAmount * 0.78 : 0;
      lineGlow.setXY(idx * 2, Math.min(1.75, edge.basePrev + boost), Math.min(1.75, edge.baseNext + boost));
      lineGlow.setXY(idx * 2 + 1, Math.min(1.75, edge.basePrev + boost), Math.min(1.75, edge.baseNext + boost));
    }
    lineGlow.needsUpdate = true;
  }

  function triggerPluckRipple(node, topology, now, strength = 1) {
    if (!node || !topology?.adjacent) return;
    const firstHop = topology.adjacent.get(node.id);
    if (!firstHop?.size) return;
    const scale = 0.72 + 0.58 * Math.min(1.2, Math.max(0.15, strength));
    const visitedPairs = new Set();
    const pushBead = (from, to, edge, delay, duration, amp) => {
      if (!finitePoint(from) || !finitePoint(to)) return;
      const origin = topology.harnesses?.get(from.id) ?? topology.harnesses?.get(to.id);
      const base = origin?.color ?? edgeColors[edge?.kind] ?? blue;
      tint.set(base).lerp(highlightWhite, 0.42).multiplyScalar(amp);
      ripples.push({ from, to, red: tint.r, green: tint.g, blue: tint.b, startedAt: now + delay, duration });
    };
    let hop1Count = 0;
    let hop2Count = 0;
    for (const [neighborId, edge] of firstHop) {
      if (hop1Count >= 18) break;
      const neighbor = topology.nodes.get(neighborId);
      if (!neighbor) continue;
      const pair1 = starPairKey(node.id, neighborId);
      visitedPairs.add(pair1);
      pushBead(node, neighbor, edge, 0, 560, scale);
      hop1Count += 1;
      const secondHop = topology.adjacent.get(neighborId);
      if (!secondHop) continue;
      let perBranch = 0;
      for (const [farId, edge2] of secondHop) {
        if (farId === node.id || hop2Count >= 28 || perBranch >= 3) break;
        const pair2 = starPairKey(neighborId, farId);
        if (visitedPairs.has(pair2)) continue;
        visitedPairs.add(pair2);
        const farNode = topology.nodes.get(farId);
        if (!farNode) continue;
        pushBead(neighbor, farNode, edge2, 130 + perBranch * 35, 540, scale * 0.78);
        hop2Count += 1;
        perBranch += 1;
      }
    }
    if (ripples.length > maxRipples) ripples.splice(0, ripples.length - maxRipples);
  }

  function syncPositions() {
    const positions = stars.geometry.attributes.position;
    if (!positions) return;
    nodes.forEach((node, index) => {
      if (finitePoint(node)) positions.setXYZ(index, node.x, node.y, node.z);
    });
    positions.needsUpdate = true;
    stars.geometry.boundingSphere = null;
    const linePositions = edges.geometry.attributes.position;
    visibleEdges.forEach(({ from, to, start, end }, index) => {
      const i = index * 2;
      if (finitePoint(from) && finitePoint(to)) {
        const dx = to.x - from.x;
        const dy = to.y - from.y;
        const dz = to.z - from.z;
        linePositions.setXYZ(i, from.x + dx * start, from.y + dy * start, from.z + dz * start);
        linePositions.setXYZ(i + 1, from.x + dx * end, from.y + dy * end, from.z + dz * end);
      } else {
        linePositions.setXYZ(i, 0, 0, 0);
        linePositions.setXYZ(i + 1, 0, 0, 0);
      }
    });
    linePositions.needsUpdate = true;
  }

  function drawPulses(now, motion) {
    const { position, color } = particles.geometry.attributes;
    let count = 0;
    pulses.forEach(({ from, to, red, green, blue, fromGlow, toGlow }, index) => {
      if (count >= maxParticles || !finitePoint(from) || !finitePoint(to)) return;
      const phase = ((motion ? now / 1250 : 0) + index * 0.618034) % 1;
      const glow = mixLens(fromGlow, toGlow, blend.value);
      color.setXYZ(count, red * glow, green * glow, blue * glow);
      position.setXYZ(count++, from.x + (to.x - from.x) * phase, from.y + (to.y - from.y) * phase, from.z + (to.z - from.z) * phase);
    });
    if (motion && ripples.length) {
      const kept = [];
      for (const ripple of ripples) {
        const elapsed = now - ripple.startedAt;
        if (elapsed > ripple.duration) continue;
        kept.push(ripple);
        if (elapsed < 0 || count >= maxParticles || !finitePoint(ripple.from) || !finitePoint(ripple.to)) continue;
        const u = Math.min(1, elapsed / ripple.duration);
        const phase = 1 - (1 - u) ** 2.2;
        const env = Math.sin(u * Math.PI);
        color.setXYZ(count, ripple.red * env, ripple.green * env, ripple.blue * env);
        position.setXYZ(
          count++,
          ripple.from.x + (ripple.to.x - ripple.from.x) * phase,
          ripple.from.y + (ripple.to.y - ripple.from.y) * phase,
          ripple.from.z + (ripple.to.z - ripple.from.z) * phase,
        );
      }
      ripples = kept;
    } else if (!motion && ripples.length) {
      ripples = [];
    }
    particles.geometry.setDrawRange(0, count);
    if (count) {
      color.needsUpdate = true;
      position.needsUpdate = true;
    }
  }

  function configure(renderer) {
    const context = renderer.getContext();
    stars.material.uniforms.pixelRatio.value = renderer.getPixelRatio();
    stars.material.uniforms.maxPointSize.value = Math.min(72, context.getParameter(context.ALIASED_POINT_SIZE_RANGE)[1]);
  }

  function pick(raycaster, camera, height, pointerType = "mouse") {
    if (!nodes.length || !height) return null;
    const { pixelRatio, maxPointSize } = stars.material.uniforms;
    const worldPerPixel = 2 * Math.tan(camera.fov * Math.PI / 360) / (height * pixelRatio.value);
    if (!stars.geometry.boundingSphere) stars.geometry.computeBoundingSphere();
    const bounds = stars.geometry.boundingSphere;
    const farDepth = -viewPoint.copy(bounds.center).applyMatrix4(camera.matrixWorldInverse).z + bounds.radius;
    const minPickPixels = pointerType === "touch" ? 14 : 10;
    raycaster.params.Points.threshold = Math.max(
      worldPerPixel * farDepth * minPickPixels * pixelRatio.value,
      worldPerPixel * maxStarSize * pixelRatio.value * 320 * 0.42,
    );
    let best = null;
    let nearest = Infinity;
    for (const hit of raycaster.intersectObject(stars, false)) {
      const node = nodes[hit.index];
      if (!finitePoint(node)) continue;
      const iso = isolatedMap.get(node.id);
      if (iso && !iso.paused) continue;
      const depth = -viewPoint.set(node.x, node.y, node.z).applyMatrix4(camera.matrixWorldInverse).z;
      if (depth <= 0) continue;
      const size = stars.geometry.attributes.starSize.getX(hit.index) * 320 * pixelRatio.value / depth;
      const radius = Math.min(maxPointSize.value, Math.max(6, size)) * worldPerPixel * depth * 0.42;
      const score = hit.distanceToRay / Math.max(radius, worldPerPixel * depth * minPickPixels * pixelRatio.value);
      if (score <= 1 && score < nearest) {
        best = node;
        nearest = score;
      }
    }
    if (isolatedMap.size) {
      const t = stars.material.uniforms.orbitTime.value;
      for (const entry of isolatedMap.values()) {
        if (entry.paused) continue;
        evaluateOrbit(entry.orbit, t, tempOrbitVec);
        tempOrbitPoint.set(tempOrbitVec[0], tempOrbitVec[1], tempOrbitVec[2]);
        const depth = -viewPoint.copy(tempOrbitPoint).applyMatrix4(camera.matrixWorldInverse).z;
        if (depth <= 0) continue;
        const size = stars.geometry.attributes.starSize.getX(entry.index) * 320 * pixelRatio.value / depth;
        const radius = Math.min(maxPointSize.value, Math.max(6, size)) * worldPerPixel * depth * 0.42;
        const threshold = Math.max(radius, worldPerPixel * depth * minPickPixels * pixelRatio.value);
        const dist = raycaster.ray.distanceToPoint(tempOrbitPoint);
        const score = dist / threshold;
        if (score <= 1 && score < nearest) {
          best = entry.node;
          nearest = score;
        }
      }
    }
    return best;
  }

  function dispose() {
    for (const object of [stars, edges, particles, cometTrails]) {
      object.geometry.dispose();
      object.material.map?.dispose();
      object.material.dispose();
    }
  }

  const updateStarBreathing = (now, enabled) => {
    stars.material.uniforms.breathTime.value = enabled ? now / 1000 : -1;
  };

  const updateLegendMotion = (now, motion) => { blend.value = lensProgress(now, lensStarted, motion); };
  return {
    group, configure, rebuild, updateColors, syncPositions, updateStarBreathing, updateLegendMotion,
    drawPulses, pick, dispose,
    initIsolatedOrbits, advanceOrbitTime, getNodeWorldPosition, freezeNodeOrbit, relaunchNodeOrbit,
    setPausedOrbits, isIsolated, setDragTension, triggerPluckRipple,
  };
}
