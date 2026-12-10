import {
  AdditiveBlending, BufferAttribute, BufferGeometry, CanvasTexture, Color, DynamicDrawUsage, Group,
  LineSegments, Points, PointsMaterial, ShaderMaterial, Vector3,
} from "three";
import { memoryLabel } from "./memoryText.js";
import { lensGlow, lensLine, lensProgress, mixLens } from "./graphLens.js";
import { harnessStyle, starPairKey, starTints, traceStarPaths } from "./starmapPaths.js";

const LINK_OPACITY = 0.22;
const edgeColors = { contains: "#7a9fc8", synonym: "#71c7db", wikilink: "#a898dc", distilled_to: "#c7a6e6" };

const { memory: gold, cue: blue, wiki: lilac } = starTints;
const highlightWhite = new Color("#f9fbff");
const maxPaths = 450;
const maxParticles = 720;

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
  uniform float legendProgress;
  attribute vec3 starColor;
  attribute float starSize;
  attribute float starShape;
  attribute vec2 starGlow;
  attribute vec2 starBreath;
  varying vec3 vColor;
  varying float vShape;
  varying float vGlow;
  void main() {
    vec4 view = modelViewMatrix * vec4(position, 1.0);
    gl_Position = projectionMatrix * view;
    gl_PointSize = clamp(starSize * pixelRatio * 320.0 / max(1.0, -view.z), 6.0, maxPointSize);
    vColor = starColor;
    vShape = starShape;
    vGlow = mix(starGlow.x, starGlow.y, legendProgress);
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
    uniforms: { pixelRatio: { value: 1 }, maxPointSize: { value: 72 }, breathTime: { value: -1 }, legendProgress: blend },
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
  for (const object of [stars, edges, particles]) object.frustumCulled = false;
  for (const object of [stars, edges, particles]) object.geometry.setDrawRange(0, 0);
  group.add(edges, stars, particles);

  let nodes = [];
  let structuralEdges = [];
  let visibleEdges = [];
  let pulses = [];
  let maxStarSize = 0;
  const tint = new Color();
  const otherColor = new Color();
  const viewPoint = new Vector3();

  function rebuild(topology) {
    nodes = [...topology.nodes.values()];
    structuralEdges = [...topology.links.values()].filter((edge) => !edge.liveOnly);
    stars.geometry.dispose();
    edges.geometry.dispose();
    stars.geometry = new BufferGeometry()
      .setAttribute("position", dynamic(nodes.length, 3))
      .setAttribute("starColor", dynamic(nodes.length, 3))
      .setAttribute("starSize", new BufferAttribute(new Float32Array(nodes.length), 1))
      .setAttribute("starShape", new BufferAttribute(new Float32Array(nodes.length), 1))
      .setAttribute("starBreath", new BufferAttribute(new Float32Array(nodes.length * 2), 2))
      .setAttribute("starGlow", dynamic(nodes.length, 2));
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
    visibleEdges.forEach((edge, index) => {
      tint.set(edge.color);
      for (const next of edge.mixed ?? []) tint.lerp(otherColor.set(next), 0.5);
      const previous = lensLine(fromLens, edge.from.id, edge.to.id, edge.brightness, 0.76);
      const next = lensLine(currentLens, edge.from.id, edge.to.id, edge.brightness, 0.76);
      color.setXYZ(index * 2, tint.r, tint.g, tint.b);
      color.setXYZ(index * 2 + 1, tint.r, tint.g, tint.b);
      lineGlow.setXY(index * 2, previous, next);
      lineGlow.setXY(index * 2 + 1, previous, next);
    });
    edges.geometry.setDrawRange(0, vertexCount);
    color.needsUpdate = true;
    lineGlow.needsUpdate = true;
    return focus?.legend ?? [];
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
      if (!finitePoint(from) || !finitePoint(to)) return;
      const phase = ((motion ? now / 1250 : 0) + index * 0.618034) % 1;
      const glow = mixLens(fromGlow, toGlow, blend.value);
      color.setXYZ(count, red * glow, green * glow, blue * glow);
      position.setXYZ(count++, from.x + (to.x - from.x) * phase, from.y + (to.y - from.y) * phase, from.z + (to.z - from.z) * phase);
    });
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

  function pick(raycaster, camera, height) {
    if (!nodes.length || !height) return null;
    const { pixelRatio, maxPointSize } = stars.material.uniforms;
    const worldPerPixel = 2 * Math.tan(camera.fov * Math.PI / 360) / (height * pixelRatio.value);
    if (!stars.geometry.boundingSphere) stars.geometry.computeBoundingSphere();
    const bounds = stars.geometry.boundingSphere;
    const farDepth = -viewPoint.copy(bounds.center).applyMatrix4(camera.matrixWorldInverse).z + bounds.radius;
    const minPickPixels = 7;
    raycaster.params.Points.threshold = Math.max(
      worldPerPixel * farDepth * minPickPixels * pixelRatio.value,
      worldPerPixel * maxStarSize * pixelRatio.value * 320 * 0.38,
    );
    let best = null;
    let nearest = Infinity;
    for (const hit of raycaster.intersectObject(stars, false)) {
      const node = nodes[hit.index];
      if (!finitePoint(node)) continue;
      const depth = -viewPoint.set(node.x, node.y, node.z).applyMatrix4(camera.matrixWorldInverse).z;
      if (depth <= 0) continue;
      const size = stars.geometry.attributes.starSize.getX(hit.index) * 320 * pixelRatio.value / depth;
      const radius = Math.min(maxPointSize.value, Math.max(6, size)) * worldPerPixel * depth * 0.38;
      const score = hit.distanceToRay / Math.max(radius, worldPerPixel * depth * minPickPixels * pixelRatio.value);
      if (score <= 1 && score < nearest) {
        best = node;
        nearest = score;
      }
    }
    return best;
  }

  function dispose() {
    for (const object of [stars, edges, particles]) {
      object.geometry.dispose();
      object.material.map?.dispose();
      object.material.dispose();
    }
  }

  const updateStarBreathing = (now, enabled) => {
    stars.material.uniforms.breathTime.value = enabled ? now / 1000 : -1;
  };

  const updateLegendMotion = (now, motion) => { blend.value = lensProgress(now, lensStarted, motion); };
  return { group, configure, rebuild, updateColors, syncPositions, updateStarBreathing, updateLegendMotion, drawPulses, pick, dispose };
}
