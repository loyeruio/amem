import { tr, useT } from "../i18n/index.js";
import { useEffect, useRef, useState } from "react";
import ForceGraph3D from "3d-force-graph";
import { forceCollide, forceX, forceY, forceZ } from "d3-force-3d";
import { ACESFilmicToneMapping, BufferGeometry, Color, Float32BufferAttribute, MOUSE, Plane, Points, PointsMaterial, Raycaster, Vector2, Vector3 } from "three";
import { createStarmap, mergeTopology } from "./starmapScene.js";
import { chainDistances, frameMs, maxPullPixels, pullWeight, resistStarPull, springStrength, starReleasePoint } from "./starmapMotion.js";

const idleOrbitDelay = 1500;
const idleOrbitSpeed = 0.50;

const workerEdgeKinds = ["contains", "synonym", "wikilink", "distilled_to"];

function createLayoutInput(topology) {
  const indexById = new Map();
  const positions = new Float32Array(topology.nodes.size * 3);
  const nodeSizes = new Float32Array(topology.nodes.size);
  const layers = new Uint8Array(topology.nodes.size);
  for (const [id, node] of topology.nodes) {
    const index = indexById.size;
    indexById.set(id, index);
    positions.set([node.x, node.y, node.z], index * 3);
    nodeSizes[index] = node.starSize;
    layers[index] = node.layer === "neocortex" ? 1 : 0;
  }
  const endpoints = new Uint32Array(topology.links.size * 2);
  const kinds = new Uint8Array(topology.links.size);
  let index = 0;
  for (const link of topology.links.values()) {
    endpoints[index * 2] = indexById.get(typeof link.source === "object" ? link.source.id : link.source);
    endpoints[index * 2 + 1] = indexById.get(typeof link.target === "object" ? link.target.id : link.target);
    const kind = workerEdgeKinds.indexOf(link.kind);
    kinds[index++] = link.liveOnly ? 5 : kind < 0 ? 4 : kind;
  }
  return { positions, nodeSizes, layers, endpoints, kinds };
}

function starField(observatory) {
  let seed = 1183;
  const random = () => {
    seed = (Math.imul(1664525, seed) + 1013904223) >>> 0;
    return seed / 4294967296;
  };
  const stars = [];
  const colors = [];
  for (let index = 0; index < 1400; index += 1) {
    const height = random() * 2 - 1;
    const angle = random() * 2 * Math.PI;
    const radius = 1400 + random() * 600;
    const horizontal = Math.sqrt(1 - height * height) * radius;
    stars.push(Math.cos(angle) * horizontal, height * radius, Math.sin(angle) * horizontal);
    const glow = 0.16 + random() * 0.5;
    colors.push(glow * 0.5, glow * 0.73, glow);
  }
  const geometry = new BufferGeometry().setAttribute("position", new Float32BufferAttribute(stars, 3))
    .setAttribute("color", new Float32BufferAttribute(colors, 3));
  return new Points(geometry, new PointsMaterial({
    size: observatory ? 1.25 : 1.15, sizeAttenuation: false, vertexColors: true, transparent: true,
    opacity: observatory ? 0.76 : 0.63, depthWrite: false,
  }));
}

function projectedLabels(element) {
  const items = new Map();
  const point = new Vector3();
  let order = [];
  return {
    update(topology, hovered, selected, hits) {
      const wanted = new Set([hovered, selected, ...[...hits].slice(0, 8)].filter((id) => topology.nodes.has(id)));
      order = [...wanted];
      for (const [id, label] of items) {
        if (!wanted.has(id)) { label.remove(); items.delete(id); }
      }
      for (const id of wanted) {
        let label = items.get(id);
        if (!label) {
          label = document.createElement("span");
          label.className = "star-label";
          items.set(id, label);
        }
        const node = topology.nodes.get(id);
        label.textContent = node.starLabel || node.label || id;
        label.dataset.priority = id === hovered || id === selected ? "focused" : "hit";
        element.append(label);
      }
    },
    draw(graph, topology, starmap) {
      const width = graph.width();
      const height = graph.height();
      const boxes = [];
      for (const id of order) {
        const label = items.get(id);
        const node = topology.nodes.get(id);
        if (!node || !Number.isFinite(node.x)) { label.style.visibility = "hidden"; continue; }
        if (starmap) starmap.getNodeWorldPosition(node, point);
        else point.set(node.x, node.y, node.z);
        if (!Number.isFinite(point.x)) { label.style.visibility = "hidden"; continue; }
        point.project(graph.camera());
        const x = (point.x + 1) * width / 2;
        const y = (1 - point.y) * height / 2 - 11;
        // Match the CSS cap and leave room for full-width characters and padding.
        const half = Math.min(112, width * .32, label.textContent.length * 6 + 9);
        const center = Math.max(half + 2, Math.min(width - half - 2, x));
        const box = { left: center - half, right: center + half, top: y - 25, bottom: y };
        const overlaps = boxes.some((other) => box.left < other.right && box.right > other.left && box.top < other.bottom && box.bottom > other.top);
        const visible = point.z >= -1 && point.z <= 1 && x > 8 && x < width - 8 && y > 28 && y < height
          && (label.dataset.priority === "focused" || !overlaps);
        label.style.visibility = visible ? "visible" : "hidden";
        if (!visible) continue;
        label.style.transform = `translate(${Math.round(center)}px,${Math.round(y)}px) translate(-50%, -100%)`;
        boxes.push(box);
      }
    },
  };
}

function fitVisibleStars(graph, nodes, duration, resetView, { minDistance = 240, padding = 1.45 } = {}) {
  const visible = [...nodes].filter((node) => [node.x, node.y, node.z].every(Number.isFinite));
  if (!visible.length) return;
  const camera = graph.camera();
  const forward = resetView ? new Vector3(-255, -170, -430).normalize() : camera.getWorldDirection(new Vector3());
  const right = new Vector3().crossVectors(forward, camera.up).normalize();
  const up = new Vector3().crossVectors(right, forward).normalize();
  const positions = visible.map((node) => {
    const point = new Vector3(node.x, node.y, node.z);
    return { x: point.dot(right), y: point.dot(up), depth: point.dot(forward), margin: node.starSize * 1.5 };
  });
  const mid = (key) => {
    const coordinates = positions.map((point) => point[key]);
    return (Math.min(...coordinates) + Math.max(...coordinates)) / 2;
  };
  const centerX = mid("x");
  const centerY = mid("y");
  const centerDepth = mid("depth");
  const halfHeight = Math.tan(camera.fov * Math.PI / 360) / padding;
  const halfWidth = halfHeight * graph.width() / graph.height();
  const distance = Math.max(minDistance, ...positions.map(({ x, y, depth, margin }) => Math.max(
    (Math.abs(x - centerX) + margin) / halfWidth,
    (Math.abs(y - centerY) + margin) / halfHeight,
  ) - depth + centerDepth));
  const center = right.multiplyScalar(centerX).addScaledVector(up, centerY).addScaledVector(forward, centerDepth);
  graph.cameraPosition(center.clone().addScaledVector(forward, -distance), center, duration);
}

export default function MemoryGraph({ data, highlight, lens = null, selectedNode, onNodeSelect, resetKey, colorByMachine, machineColors, onUse2D, layoutRef, active = true, intro = false }) {
  useT();
  const container = useRef(null);
  const labelLayer = useRef(null);
  const runtime = useRef(null);
  const lastReset = useRef(resetKey);
  const props = useRef(null);
  const [error, setError] = useState(false);
  const [layoutProgress, setLayoutProgress] = useState(null);
  const canvasLabel = tr("三维记忆星图：左键拖动节点，拖动空白旋转，滚轮缩放。");
  props.current = { active, highlight, lens, selectedNode, onNodeSelect, colorByMachine, machineColors };

  useEffect(() => {
    const mount = container.current;
    const labels = labelLayer.current;
    const motionPreference = window.matchMedia("(prefers-reduced-motion: reduce)");
    const motion = !motionPreference.matches;
    let graph;
    let backdrop;
    let hovered = null;
    let lastFocused = null;
    let topology;
    let pendingLayout;
    let largeGraph = false;
    let dirtyColors = true;
    let positionsDirty = true;
    let userMoved = false;
    let framed = false;
    let initialFit = false;
    let framedRecall = "";
    let orbitGesture = false;
    let orbitAfter = 0;
    let orbitsReady = false;
    let lastDrawNow = 0;
    let lastPausedKey = "";
    const starmap = createStarmap(!intro);
    const tips = projectedLabels(labels);

    const pauseOrbit = () => {
      orbitAfter = performance.now() + idleOrbitDelay;
      graph.controls().autoRotate = false;
    };

    const frameGraph = (resetView = false) => {
      if (topology?.nodes.size && graph.width() > 0 && graph.height() > 0) {
        pauseOrbit();
        fitVisibleStars(graph, topology.nodes.values(), motion ? 500 : 0, resetView);
        framed = true;
      }
    };

    const frameRecall = () => {
      if (!graph.width() || !graph.height()) return;
      const nodes = [...props.current.highlight.nodeColors.keys()].map((id) => topology?.nodes.get(id)).filter(Boolean);
      if (nodes.length) {
        pauseOrbit();
        fitVisibleStars(graph, nodes, motion ? 650 : 0, false, { minDistance: 240, padding: 1.45 });
      }
    };

    const focusCamera = (node) => {
      if (!node || !Number.isFinite(node.x)) return;
      pauseOrbit();
      const target = starmap.getNodeWorldPosition(node, new Vector3());
      if (!Number.isFinite(target.x)) return;
      const direction = graph.camera().position.clone().sub(graph.controls().target);
      if (!direction.lengthSq()) direction.set(1, 0.7, 1);
      direction.setLength(Math.max(142, node.starSize * 41, direction.length() * 0.42)).add(target);
      graph.cameraPosition(direction, target, motion ? 480 : 0);
      lastFocused = node.id;
      userMoved = true;
    };

    try {
      graph = new ForceGraph3D(mount, { controlType: "orbit", rendererConfig: { antialias: true, alpha: !intro, powerPreference: "high-performance" } })
        .width(mount.clientWidth).height(mount.clientHeight)
        .backgroundColor(intro ? "#090c13" : "rgba(0, 0, 0, 0)")
        .showNavInfo(false)
        .enableNodeDrag(false)
        .enablePointerInteraction(false)
        .nodeVisibility(false)
        .linkVisibility(false)
        .warmupTicks(0)
        .cooldownTicks(70)
        .cooldownTime(2800)
        .d3AlphaDecay(0.032)
        .d3VelocityDecay(0.28)
        .onEngineTick(() => {
          positionsDirty = true;
          if (!initialFit && !userMoved && topology?.nodes.size && graph.width() && graph.height()) {
            initialFit = true;
            frameGraph(true);
          }
        })
        .onEngineStop(() => {
          positionsDirty = true;
          nodeHomes = new WeakMap();
          if (topology && !largeGraph) {
            starmap.initIsolatedOrbits(topology);
            orbitsReady = true;
            lastPausedKey = "";
          }
          if (!userMoved) {
            if (framedRecall) frameRecall();
            else frameGraph(!framed);
          }
        });
      graph.cameraPosition({ x: 255, y: 170, z: 430 }, { x: 0, y: 0, z: 0 });
      graph.d3Force("charge").strength(-180).distanceMax(380);
      graph.d3Force("link")
        .distance((edge) => ({ contains: 58, synonym: 50, wikilink: 74, distilled_to: 78 })[edge.kind] ?? 62)
        .strength((edge) => edge.liveOnly ? 0.1 : edge.kind === "contains" ? 0.4 : 0.28);
      graph.d3Force("center", null);
      graph.d3Force("toward-x", forceX(0).strength(0.055));
      graph.d3Force("toward-y", forceY((node) => node.layer === "neocortex" ? 44 : -8).strength(0.055));
      graph.d3Force("toward-z", forceZ(0).strength(0.055));
      graph.d3Force("separation", forceCollide((node) => node.starSize + 1.8).strength(0.45));

      const controls = graph.controls();
      controls.enableDamping = true;
      controls.autoRotate = false;
      controls.autoRotateSpeed = idleOrbitSpeed;
      if (intro) controls.enableZoom = controls.enablePan = false;
      controls.dampingFactor = 0.14;
      controls.rotateSpeed = 0.78;
      controls.zoomSpeed = 0.9;
      controls.panSpeed = 0.85;
      controls.mouseButtons.LEFT = MOUSE.ROTATE;
      controls.mouseButtons.MIDDLE = MOUSE.ROTATE;
      controls.addEventListener("start", () => {
        orbitGesture = true;
        graph.renderer().domElement.style.cursor = "grabbing";
        userMoved = true;
        pauseOrbit();
      });
      controls.addEventListener("end", () => {
        orbitGesture = false;
        graph.renderer().domElement.style.cursor = hovered ? "pointer" : "grab";
        pauseOrbit();
      });

      const renderer = graph.renderer();
      renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 1.35));
      renderer.toneMapping = ACESFilmicToneMapping;
      graph.scene().background = intro ? new Color("#090c13") : null;
      if (!intro) {
        // Keep the canvas clear transparent so the nebula remains visible under the star field.
        const renderPass = graph.postProcessingComposer().passes[0];
        renderPass.clearColor = new Color(0);
        renderPass.clearAlpha = 0;
      }
      starmap.configure(renderer);
      backdrop = starField(!intro);
      graph.scene().add(backdrop, starmap.group);

      const canvas = renderer.domElement;
      canvas.tabIndex = 0;
      canvas.setAttribute("aria-label", tr("三维记忆星图：左键拖动节点，拖动空白旋转，滚轮缩放。"));
      controls.listenToKeyEvents(canvas);
    } catch {
      graph?._destructor();
      starmap.dispose();
      mount.replaceChildren();
      setError(true);
      return;
    }

    const canvas = graph.renderer().domElement;
    const raycaster = new Raycaster();
    const pointer = new Vector2();
    let downPos = null;
    let drag = null;
    let spring = null;
    let nodeHomes = new WeakMap();
    const coordinates = ["x", "y", "z"];
    const pins = ["fx", "fy", "fz"];
    const readPoint = (node) => coordinates.map((key) => node[key]);
    const paintPoint = (node, values) => {
      coordinates.forEach((key, index) => { node[key] = node[pins[index]] = values[index]; });
      node.vx = node.vy = node.vz = 0;
    };
    const springEntry = (node, distance) => {
      const current = readPoint(node);
      const rest = nodeHomes.get(node) ?? current;
      if (!nodeHomes.has(node)) nodeHomes.set(node, rest);
      return {
        node,
        rest: [...rest],
        originalPins: [node.fx, node.fy, node.fz],
        point: current,
        target: [...rest],
        velocity: [0, 0, 0],
        weight: pullWeight(distance),
        stiffness: springStrength(distance),
      };
    };
    const stopSpring = (settle = true) => {
      starmap.setDragTension(null, 0);
      if (!spring) return;
      for (const { node, rest, originalPins } of spring.entries) {
        if (settle) paintPoint(node, rest);
        [node.fx, node.fy, node.fz] = originalPins;
      }
      spring = null;
      positionsDirty = true;
    };
    const animateSpring = (now) => {
      if (!spring?.moving) return;
      const dt = spring.last ? Math.min(1.5, (now - spring.last) / frameMs) : 1;
      let moving = false;
      for (const { node, point, target, velocity, stiffness, damping = 0.80 } of spring.entries) {
        const dragFactor = damping ** dt;
        let active = false;
        for (let axis = 0; axis < 3; axis++) {
          velocity[axis] = (velocity[axis] + (target[axis] - point[axis]) * stiffness * dt) * dragFactor;
          point[axis] += velocity[axis] * dt;
          if (Math.abs(target[axis] - point[axis]) > spring.tolerance || Math.abs(velocity[axis]) > spring.tolerance) active = true;
        }
        if (!active) {
          point.splice(0, 3, ...target);
          velocity.fill(0);
        }
        paintPoint(node, point);
        moving ||= active;
      }
      positionsDirty = true;
      spring.moving = moving;
      spring.last = moving ? now : 0;
      if (!moving && !spring.dragging) stopSpring();
    };
    const animateDrag = (now) => {
      if (!drag?.moved) return;
      const dt = drag.lastFrameNow ? Math.min(1.5, Math.max(0.2, (now - drag.lastFrameNow) / frameMs)) : 1;
      drag.lastFrameNow = now;
      const { node, origin, pointerTarget, range, isolated } = drag;
      const cur = readPoint(node);
      const alpha = motionPreference.matches ? 1 : 1 - Math.exp(-dt * 0.62);
      const next = [0, 1, 2].map((axis) => cur[axis] + (pointerTarget[axis] - cur[axis]) * alpha);
      for (let axis = 0; axis < 3; axis++) {
        const instV = (next[axis] - cur[axis]) / dt;
        drag.velocity[axis] = drag.velocity[axis] * 0.55 + instV * 0.45;
      }
      paintPoint(node, next);
      const delta = next.map((value, axis) => value - origin[axis]);
      const pullDist = Math.hypot(...delta);
      if (!isolated) {
        starmap.setDragTension(node.id, pullDist / Math.max(1e-4, range));
      }
      if (spring) {
        const scale = Math.min(1, spring.limit / Math.max(0.001, pullDist));
        for (const entry of spring.entries) {
          for (let axis = 0; axis < 3; axis++) entry.target[axis] = entry.rest[axis] + delta[axis] * scale * entry.weight;
        }
        spring.moving = true;
      }
      positionsDirty = true;
    };
    let lastHoverCheck = 0;
    const dragPlane = new Plane();
    const planePoint = new Vector3();
    const dragOffset = new Vector3();
    const dragNormal = new Vector3();

    const setPointerRay = (event) => {
      const bounds = canvas.getBoundingClientRect();
      if (!bounds.width || !bounds.height) return null;
      pointer.set(
        ((event.clientX - bounds.left) / bounds.width) * 2 - 1,
        1 - ((event.clientY - bounds.top) / bounds.height) * 2,
      );
      raycaster.setFromCamera(pointer, graph.camera());
      return true;
    };

    const pickAt = (event) => setPointerRay(event) ? starmap.pick(raycaster, graph.camera(), graph.height(), event.pointerType) : null;

    const finishDrag = (cancelled = false) => {
      if (!drag) return;
      const current = drag;
      drag = null;
      graph.controls().enabled = current.controlsEnabled;
      const { node, originalPins, isolated } = current;
      starmap.setDragTension(null, 0);
      if (current.moved) {
        const point = readPoint(node);
        if (cancelled) {
          stopSpring();
          paintPoint(node, current.origin);
          [node.fx, node.fy, node.fz] = originalPins;
          if (isolated) starmap.relaunchNodeOrbit(node);
        } else if (isolated) {
          stopSpring();
          [node.fx, node.fy, node.fz] = originalPins;
          starmap.relaunchNodeOrbit(node, current.velocity);
        } else {
          const pullDist = Math.hypot(
            point[0] - current.home[0],
            point[1] - current.home[1],
            point[2] - current.home[2],
          );
          if (pullDist > 8 * current.unitsPerPixel && !motionPreference.matches) {
            starmap.triggerPluckRipple(
              node,
              topology,
              performance.now(),
              Math.min(1.2, pullDist / Math.max(1e-4, current.range)),
            );
          }
          const rest = starReleasePoint(point, current.home, current.range, current.velocity);
          if (motionPreference.matches) {
            stopSpring();
            paintPoint(node, rest);
            [node.fx, node.fy, node.fz] = originalPins;
          } else {
            const settle = spring ?? { entries: [], last: 0, tolerance: 0.22 * current.unitsPerPixel };
            for (const entry of settle.entries) {
              for (let axis = 0; axis < 3; axis++) {
                entry.target[axis] = entry.rest[axis];
              }
            }
            const anchor = springEntry(node, 1);
            settle.entries.push({
              ...anchor,
              rest,
              target: [...rest],
              velocity: current.velocity.map((v) => v * 0.45),
              originalPins,
              damping: 0.78,
              stiffness: 0.17,
            });
            spring = { ...settle, last: 0, dragging: false, moving: true };
          }
        }
        positionsDirty = true;
      } else {
        [node.fx, node.fy, node.fz] = originalPins;
      }
      lastPausedKey = "";
      canvas.style.cursor = hovered ? "pointer" : "grab";
      if (canvas.hasPointerCapture(current.pointerId)) canvas.releasePointerCapture(current.pointerId);
    };

    const onPointerDown = (event) => {
      pauseOrbit();
      if (event.button !== 0 || !event.isPrimary || drag) return;
      downPos = { x: event.clientX, y: event.clientY, pointerId: event.pointerId };
      if (!["mouse", "pen", "touch"].includes(event.pointerType) || event.ctrlKey || event.shiftKey || event.altKey || event.metaKey) return;
      const node = pickAt(event);
      if (!node || ![node.x, node.y, node.z].every(Number.isFinite)) return;
      stopSpring(false);
      const wasOrbiting = starmap.freezeNodeOrbit(node);
      const origin = new Vector3(node.x, node.y, node.z);
      graph.camera().getWorldDirection(dragNormal);
      dragPlane.setFromNormalAndCoplanarPoint(dragNormal, origin);
      if (!raycaster.ray.intersectPlane(dragPlane, planePoint)) return;
      dragOffset.copy(origin).sub(planePoint);
      const camera = graph.camera();
      const depth = -origin.clone().applyMatrix4(camera.matrixWorldInverse).z;
      const unitsPerPixel = Math.max(0.001, 2 * depth * Math.tan(camera.fov * Math.PI / 360) / Math.max(1, graph.height()));
      const isolated = starmap.isIsolated(node.id);
      const range = (isolated
        ? Math.min(240, Math.max(150, graph.height() * 0.34))
        : Math.min(135, Math.max(88, graph.height() * 0.16))) * unitsPerPixel;
      const point = readPoint(node);
      const home = isolated ? point : (nodeHomes.get(node) ?? point);
      if (!isolated && !nodeHomes.has(node)) nodeHomes.set(node, home);
      drag = {
        node, pointerId: event.pointerId, moved: false, wasOrbiting, isolated,
        controlsEnabled: graph.controls().enabled,
        originalPins: [node.fx, node.fy, node.fz],
        origin: home,
        home,
        pointerTarget: [...point],
        velocity: [0, 0, 0],
        lastFrameNow: 0,
        range, unitsPerPixel,
      };
      graph.controls().enabled = false;
      canvas.style.cursor = "grabbing";
      canvas.setPointerCapture(event.pointerId);
      event.stopImmediatePropagation();
    };
    const onPointerMove = (event) => {
      pauseOrbit();
      if (drag?.pointerId === event.pointerId) {
        if (Math.hypot(event.clientX - downPos.x, event.clientY - downPos.y) <= 4 && !drag.moved) return;
        if (!setPointerRay(event) || !raycaster.ray.intersectPlane(dragPlane, planePoint)) return;
        planePoint.add(dragOffset);
        const { node } = drag;
        if (!drag.moved) {
          paintPoint(node, readPoint(node));
          if (!motionPreference.matches && !drag.isolated) {
            const entries = [];
            for (const [id, distance] of chainDistances(node.id, topology.links, topology.nodes)) {
              if (entries.length >= 64 || distance > 3) break;
              const neighbor = topology.nodes.get(id);
              if (!readPoint(neighbor).every(Number.isFinite)) continue;
              const entry = springEntry(neighbor, distance);
              paintPoint(neighbor, entry.point);
              entries.push(entry);
            }
            spring = { entries, limit: maxPullPixels * drag.unitsPerPixel, tolerance: 0.22 * drag.unitsPerPixel,
              last: 0, dragging: true, moving: true };
          }
        }
        drag.moved = true;
        userMoved = true;
        drag.pointerTarget = resistStarPull(planePoint.toArray(), drag.home, drag.range);
        if (hovered !== node.id) { hovered = node.id; dirtyColors = true; }
        canvas.style.cursor = "grabbing";
        positionsDirty = true;
        return;
      }
      if (event.buttons) return;
      const now = performance.now();
      if (now - lastHoverCheck < 35) return;
      lastHoverCheck = now;
      const hit = pickAt(event);
      const nextId = hit?.id ?? null;
      if (nextId !== hovered) {
        hovered = nextId;
        canvas.style.cursor = hovered ? "pointer" : "grab";
        dirtyColors = true;
      }
    };
    const onPointerUp = (event) => {
      if (downPos?.pointerId !== event.pointerId) return;
      const dist = Math.hypot(event.clientX - downPos.x, event.clientY - downPos.y);
      const original = drag?.node;
      const moved = drag?.moved;
      finishDrag();
      downPos = null;
      if (moved || dist > 5) return;
      const hit = original ?? pickAt(event);
      if (hit) {
        focusCamera(hit);
        props.current.onNodeSelect?.(hit);
        dirtyColors = true;
      } else if (!intro) {
        props.current.onNodeSelect?.(null);
      }
    };
    const onDblClick = (event) => {
      if (!topology) return;
      if (pickAt(event)) return;
      hovered = null;
      dirtyColors = true;
      props.current.onNodeSelect(null);
      frameGraph(true);
    };
    const onPointerLeave = () => {
      pauseOrbit();
      if (hovered) {
        hovered = null;
        canvas.style.cursor = "grab";
        dirtyColors = true;
      }
    };

    const onPointerCancel = (event) => {
      if (downPos?.pointerId !== event.pointerId) return;
      downPos = null;
      finishDrag(true);
    };
    canvas.addEventListener("pointerdown", onPointerDown, true);
    canvas.addEventListener("pointercancel", onPointerCancel);
    canvas.addEventListener("lostpointercapture", onPointerCancel);
    canvas.addEventListener("pointermove", onPointerMove);
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("dblclick", onDblClick);
    canvas.addEventListener("pointerleave", onPointerLeave);
    canvas.addEventListener("keydown", pauseOrbit, true);

    let resizeFrame;
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      if (!width || !height) return;
      graph.width(width).height(height);
      if (framed && !userMoved) {
        cancelAnimationFrame(resizeFrame);
        resizeFrame = requestAnimationFrame(() => frameGraph());
      }
    });
    observer.observe(mount);

    let frame;
    const controls = graph.controls();
    const syncPausedOrbits = () => {
      if (!orbitsReady) return;
      const { highlight, selectedNode } = props.current;
      const paused = new Set();
      if (hovered) paused.add(hovered);
      if (selectedNode?.id) paused.add(selectedNode.id);
      if (drag?.node?.id) paused.add(drag.node.id);
      for (const id of highlight.hits) paused.add(id);
      for (const id of highlight.seeds) paused.add(id);
      const key = [...paused].sort().join("|");
      if (key !== lastPausedKey) {
        lastPausedKey = key;
        starmap.setPausedOrbits(paused);
      }
    };
    const draw = (now) => {
      const dtSec = lastDrawNow ? Math.min(0.05, Math.max(0, (now - lastDrawNow) / 1000)) : 0;
      lastDrawNow = now;
      const allowMotion = props.current.active && !document.hidden && !motionPreference.matches;
      starmap.updateStarBreathing(now, allowMotion);
      if (allowMotion && orbitsReady) starmap.advanceOrbitTime(dtSec);
      if (topology) {
        animateDrag(now);
        animateSpring(now);
        if (dirtyColors) {
          const { highlight, lens, selectedNode, colorByMachine, machineColors } = props.current;
          const selected = selectedNode?.id;
          starmap.updateColors(topology, hovered, selected, highlight, colorByMachine, machineColors, lens, now);
          tips.update(topology, hovered, selected, highlight.hits);
          const traces = new Set([...highlight.paths.values()].flatMap((path) => [...path.colors.keys()]));
          const recall = [...traces].sort().join("|");
          if (recall && recall !== framedRecall) {
            userMoved = false;
            frameRecall();
          }
          framedRecall = recall;
          dirtyColors = false;
          positionsDirty = true;
        }
        syncPausedOrbits();
        if (positionsDirty) {
          starmap.syncPositions();
          positionsDirty = false;
        }
        starmap.updateLegendMotion(now, allowMotion);
        starmap.drawPulses(now, motion);
        tips.draw(graph, topology, starmap);
      }
      controls.autoRotate = Boolean(framed && allowMotion
        && !orbitGesture && !drag && !spring?.moving && !hovered && !props.current.selectedNode && now >= orbitAfter);
      frame = requestAnimationFrame(draw);
    };
    frame = requestAnimationFrame(draw);

    const cancelLayout = () => {
      pendingLayout?.terminate();
      pendingLayout = null;
    };

    const displayTopology = (next, large) => {
      if (drag && next.changed) {
        finishDrag(true);
        downPos = null;
      }
      if (next.changed) stopSpring();
      topology = next;
      if (layoutRef) layoutRef.current = topology.nodes;
      if (hovered && !topology.nodes.has(hovered)) hovered = null;
      if (next.changed) {
        orbitsReady = false;
        lastPausedKey = "";
        nodeHomes = new WeakMap();
        starmap.rebuild(topology);
        if (large) {
          // WebGL owns the stars and lines. Leave the main-thread force engine idle.
          if (!largeGraph) graph.graphData({ nodes: [], links: [] });
          starmap.syncPositions();
          starmap.initIsolatedOrbits(topology);
          orbitsReady = true;
          frameGraph(!framed);
        } else {
          graph.cooldownTicks(topology.nodes.size > 600 ? 48 : 70);
          graph.graphData({ nodes: [...topology.nodes.values()], links: [...topology.links.values()] });
        }
        positionsDirty = true;
      }
      largeGraph = large;
      dirtyColors = true;
    };

    runtime.current = {
      graph,
      frameGraph,
      update(nextData) {
        const previous = topology?.nodes ?? layoutRef?.current;
        const next = mergeTopology(nextData, topology);
        const large = next.nodes.size > 1800 || next.links.size > 6500;
        cancelLayout();
        let unplaced = 0;
        if (large) {
          for (const node of next.nodes.values()) {
            const old = previous?.get(node.id);
            if (old) {
              if (old !== node) { node.x = old.x; node.y = old.y; node.z = old.z; }
            } else unplaced += 1;
          }
        }
        if (large && unplaced > Math.max(100, next.nodes.size * .04)) {
          setLayoutProgress({ count: next.nodes.size, progress: 0 });
          let worker;
          const finishLayout = (positions) => {
            cancelLayout();
            if (positions) {
              let index = 0;
              for (const node of next.nodes.values()) {
                node.x = positions[index++];
                node.y = positions[index++];
                node.z = positions[index++];
              }
            }
            displayTopology(next, true);
            runtime.current?.updateFocus(props.current.selectedNode?.id);
            setLayoutProgress(null);
          };
          try {
            worker = new Worker(new URL("./graphLayoutWorker.js", import.meta.url), { type: "module" });
            pendingLayout = worker;
            worker.onmessage = ({ data: result }) => {
              if (pendingLayout !== worker) return;
              if (result.positions) finishLayout(result.positions);
              else setLayoutProgress({ count: next.nodes.size, progress: result.progress });
            };
            worker.onerror = () => { if (pendingLayout === worker) finishLayout(); };
            const input = createLayoutInput(next);
            worker.postMessage(input, Object.values(input).map((array) => array.buffer));
          } catch {
            finishLayout();
          }
          return;
        }
        displayTopology(next, large);
        setLayoutProgress(null);
      },
      updateFocus(id) {
        dirtyColors = true;
        if (!id) lastFocused = null;
        else if (lastFocused !== id) focusCamera(topology?.nodes.get(id));
      },
      redraw() { dirtyColors = true; },
    };

    return () => {
      observer.disconnect();
      cancelLayout();
      cancelAnimationFrame(resizeFrame);
      cancelAnimationFrame(frame);
      finishDrag(true);
      stopSpring();
      canvas.removeEventListener("pointerdown", onPointerDown, true);
      canvas.removeEventListener("pointercancel", onPointerCancel);
      canvas.removeEventListener("lostpointercapture", onPointerCancel);
      canvas.removeEventListener("pointermove", onPointerMove);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("dblclick", onDblClick);
      canvas.removeEventListener("pointerleave", onPointerLeave);
      canvas.removeEventListener("keydown", pauseOrbit, true);
      graph.controls().stopListenToKeyEvents();
      graph.scene().remove(backdrop, starmap.group);
      backdrop.geometry.dispose();
      backdrop.material.dispose();
      starmap.dispose();
      graph._destructor();
      mount.replaceChildren();
      labels.replaceChildren();
      runtime.current = null;
    };
  }, []);

  useEffect(() => {
    const g = runtime.current?.graph;
    if (!g) return;
    if (active) g.resumeAnimation?.();
    else g.pauseAnimation?.();
  }, [active]);
  useEffect(() => { runtime.current?.update(data); }, [data]);
  useEffect(() => { runtime.current?.updateFocus(selectedNode?.id); }, [selectedNode?.id]);
  useEffect(() => { runtime.current?.redraw(); }, [highlight, lens, colorByMachine, machineColors]);
  useEffect(() => { runtime.current?.graph.renderer().domElement.setAttribute("aria-label", canvasLabel); }, [canvasLabel]);
  useEffect(() => {
    if (lastReset.current === resetKey) return;
    lastReset.current = resetKey;
    runtime.current?.frameGraph(true);
  }, [resetKey]);

  return <div className={intro ? "memory-graph" : "memory-graph graph-mode-enter"} aria-label={tr("三维记忆图")}>
    <div className="starmap-canvas" ref={container} />
    <div className="starmap-labels" ref={labelLayer} aria-hidden="true" />
    {layoutProgress && <div className="obs-graph-progress" role="status">
      <span className="obs-loading-spinner" aria-hidden="true" />
      <span>{tr("正在布局 {0} 个节点…", [layoutProgress.count.toLocaleString()])}</span>
      <progress aria-label={tr("正在读取全量图谱…")} max="1" value={layoutProgress.progress} />
    </div>}
    {error && <div className="graph-loading graph-fallback" role="status">{tr("三维渲染不可用")}<button className="secondary-button" onClick={onUse2D}>{tr("切换二维")}</button></div>}
  </div>;
}
