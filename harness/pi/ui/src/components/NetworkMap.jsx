import { useEffect, useMemo, useRef, useState } from "react";
import { useT } from "../i18n/index.js";
import { mergeTopology } from "./starmapScene.js";
import { starPairKey, starTints, traceStarPaths } from "./starmapPaths.js";
import { chainDistances, frameMs, maxPullPixels, pullWeight, springStrength } from "./starmapMotion.js";

const initialView = { x: 0, y: 0, zoom: 1 };
const glow = { seed: "#ffd38a", active: "#ffab77", hit: "#fff6e6" };

function createSpring(distance = 1) {
  return { x: 0, y: 0, vx: 0, vy: 0, targetX: 0, targetY: 0,
    stiffness: springStrength(distance) };
}

function layoutNodes(topology, source, width, height) {
  const stars = [...topology.nodes.values()].map((node) => {
    const { x, y, z } = source?.get(node.id) ?? node;
    return { ...node, u: x * 0.86 - z * 0.51, v: -y * 0.95 + x * 0.16 + z * 0.27 };
  });
  if (!stars.length) return new Map();
  let left = Infinity, top = Infinity, right = -Infinity, bottom = -Infinity;
  for (const { u, v } of stars) {
    left = Math.min(left, u);
    right = Math.max(right, u);
    top = Math.min(top, v);
    bottom = Math.max(bottom, v);
  }
  const padding = Math.min(64, Math.min(width, height) * 0.11);
  const scale = Math.min((width - padding * 2) / Math.max(1, right - left), (height - padding * 2) / Math.max(1, bottom - top));
  return new Map(stars.map((node) => [node.id, {
    ...node, x: width / 2 + (node.u - (left + right) / 2) * scale,
    y: height / 2 + (node.v - (top + bottom) / 2) * scale,
  }]));
}

function starSprite(kind, tint) {
  const sprite = document.createElement("canvas");
  sprite.width = sprite.height = 64;
  const brush = sprite.getContext("2d");
  const halo = brush.createRadialGradient(32, 32, 0, 32, 32, 32);
  halo.addColorStop(0, kind === "cue" ? tint : "#fffaf4");
  halo.addColorStop(kind === "cue" ? 0.14 : 0.09, tint);
  halo.addColorStop(0.5, "color-mix(in srgb, " + tint + " 25%, transparent)");
  halo.addColorStop(1, "transparent");
  brush.fillStyle = halo;
  brush.fillRect(0, 0, 64, 64);
  if (kind === "cue") return sprite;
  const band = brush.createLinearGradient(5, 0, 59, 0);
  band.addColorStop(0, "transparent");
  band.addColorStop(0.22, "color-mix(in srgb, " + tint + " 38%, transparent)");
  band.addColorStop(0.5, "#fffaf6");
  band.addColorStop(0.78, "color-mix(in srgb, " + tint + " 38%, transparent)");
  band.addColorStop(1, "transparent");
  const rays = kind === "wiki" ? 3 : 2;
  brush.translate(32, 32);
  brush.globalCompositeOperation = "lighter";
  for (let index = 0; index < rays; index++) {
    brush.save();
    brush.rotate(index * Math.PI / rays);
    brush.translate(-32, -32);
    brush.fillStyle = band;
    brush.beginPath();
    brush.ellipse(32, 32, kind === "wiki" ? 28 : 25, 1.4, 0, 0, Math.PI * 2);
    brush.fill();
    brush.restore();
  }
  return sprite;
}

function zoomAt(view, x, y, factor) {
  const zoom = Math.max(0.6, Math.min(5, view.zoom * factor));
  const scale = zoom / view.zoom;
  return { zoom, x: x + (view.x - x) * scale, y: y + (view.y - y) * scale };
}

export default function NetworkMap({ data, highlight, selected, onSelect, resetKey, layoutRef, colorByMachine, machineColors }) {
  const { t } = useT();
  const surface = useRef(null);
  const canvas = useRef(null);
  const pointer = useRef(null);
  const nodeMoves = useRef(new Map());
  const moveFrame = useRef(0);
  const lastFrame = useRef(0);
  const springs = useRef(new Map());
  const sprites = useRef(new Map());
  const [size, setSize] = useState({ width: 0, height: 0 });
  const [view, setView] = useState(initialView);
  const [hover, setHover] = useState(null);
  const [dragging, setDragging] = useState(false);
  const [placement, setPlacement] = useState(0);
  const { width, height } = size;
  const topology = useMemo(() => mergeTopology(data), [data]);
  const projection = useMemo(() => layoutNodes(topology, layoutRef?.current, width, height), [topology, layoutRef, width, height]);
  const positions = useMemo(() => {
    if (!nodeMoves.current.size && !springs.current.size) return projection;
    const moved = new Map(projection);
    for (const [id, offset] of nodeMoves.current) {
      const node = projection.get(id);
      if (node) moved.set(id, { ...node, x: node.x + offset.x, y: node.y + offset.y });
    }
    for (const [id, spring] of springs.current) {
      const node = moved.get(id);
      if (node) moved.set(id, { ...node, x: node.x + spring.x, y: node.y + spring.y });
    }
    return moved;
  }, [projection, placement]);
  const focus = hover ?? selected?.id;
  const paths = useMemo(() => new Map([...highlight.paths.values()].map((path) => [starPairKey(path.source, path.target), path])), [highlight]);
  const edges = useMemo(() => {
    const result = new Map([...topology.links.values()].map((edge) => [edge.key, edge]));
    for (const [key, path] of paths) {
      if (!result.has(key)) result.set(key, { source: path.source, target: path.target, key });
    }
    return result;
  }, [topology, paths]);
  const route = useMemo(() => topology.nodes.has(focus) ? traceStarPaths(topology, focus, highlight.paths) : null, [topology, focus, highlight.paths]);
  const origins = useMemo(() => {
    const known = new Map();
    for (const edge of topology.links.values()) {
      const origin = topology.harnesses.get(edge.source) ?? topology.harnesses.get(edge.target);
      if (origin) known.set(origin.id, origin);
    }
    return [...known.values()].sort((a, b) => a.label.localeCompare(b.label));
  }, [topology]);

  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      setSize({ width, height });
    });
    observer.observe(surface.current);
    const element = canvas.current;
    const wheel = (event) => {
      if (!event.cancelable) return;
      event.preventDefault();
      if (pointer.current) return;
      const bounds = element.getBoundingClientRect();
      setHover(null);
      setView((current) => zoomAt(current, event.clientX - bounds.left, event.clientY - bounds.top, Math.exp(-event.deltaY * 0.0014)));
    };
    element.addEventListener("wheel", wheel, { passive: false });
    return () => { observer.disconnect(); element.removeEventListener("wheel", wheel); };
  }, []);

  function resetLayout() {
    nodeMoves.current.clear();
    springs.current.clear();
    cancelAnimationFrame(moveFrame.current);
    moveFrame.current = 0;
    lastFrame.current = 0;
    pointer.current = null;
    setView(initialView);
    setHover(null);
    setDragging(false);
    setPlacement((version) => version + 1);
  }

  useEffect(() => {
    resetLayout();
  }, [resetKey]);

  useEffect(() => () => cancelAnimationFrame(moveFrame.current), []);

  function moveNode(id, offset) {
    if (offset) nodeMoves.current.set(id, offset);
    else nodeMoves.current.delete(id);
    if (!moveFrame.current) moveFrame.current = requestAnimationFrame(animateLayout);
  }

  function animateLayout(now) {
    const dt = lastFrame.current ? Math.min(1.5, (now - lastFrame.current) / frameMs) : 1;
    const damping = 0.79 ** dt;
    const tolerance = 0.1 / view.zoom;
    let moving = false;
    for (const [id, spring] of springs.current) {
      spring.vx = (spring.vx + (spring.targetX - spring.x) * spring.stiffness * dt) * damping;
      spring.vy = (spring.vy + (spring.targetY - spring.y) * spring.stiffness * dt) * damping;
      spring.x += spring.vx * dt;
      spring.y += spring.vy * dt;
      if (Math.hypot(spring.targetX - spring.x, spring.targetY - spring.y, spring.vx, spring.vy) > tolerance) {
        moving = true;
      } else if (spring.targetX || spring.targetY) {
        spring.x = spring.targetX;
        spring.y = spring.targetY;
        spring.vx = spring.vy = 0;
      } else {
        springs.current.delete(id);
      }
    }
    setPlacement((version) => version + 1);
    lastFrame.current = moving ? now : 0;
    moveFrame.current = moving ? requestAnimationFrame(animateLayout) : 0;
  }

  useEffect(() => {
    if (!width || !height) return;
    const ctx = canvas.current.getContext("2d");
    if (!ctx) return;
    const ratio = Math.min(1.5, window.devicePixelRatio || 1);
    const pixelWidth = Math.round(width * ratio);
    const pixelHeight = Math.round(height * ratio);
    if (ctx.canvas.width !== pixelWidth) ctx.canvas.width = pixelWidth;
    if (ctx.canvas.height !== pixelHeight) ctx.canvas.height = pixelHeight;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0);
    ctx.clearRect(0, 0, width, height);
    ctx.globalAlpha = 1;
    ctx.fillStyle = "#8097b157";
    for (let index = 1; index <= 65; index++) {
      const x = (Math.sin(index * 12.9898) * 43758.5453) % 1;
      const y = (Math.sin(index * 42.7184) * 22578.2314) % 1;
      ctx.fillRect(Math.abs(x) * width, Math.abs(y) * height, index % 8 === 0 ? 1.3 : 0.65, index % 8 === 0 ? 1.3 : 0.65);
    }
    ctx.translate(view.x, view.y);
    ctx.scale(view.zoom, view.zoom);
    const tracing = highlight.seeds.size + highlight.hits.size + highlight.active.size > 0;
    for (const edge of edges.values()) {
      const source = positions.get(edge.source), target = positions.get(edge.target);
      if (!source || !target) continue;
      const recall = paths.get(edge.key);
      const branch = route?.links.get(edge.key);
      const origin = topology.harnesses.get(source.id) ?? topology.harnesses.get(target.id);
      ctx.strokeStyle = recall ? recall.colors?.values().next().value ?? glow.active : branch?.[0] ?? origin?.color ?? "#8393ad";
      ctx.globalAlpha = recall ? 0.76 : branch ? 0.54 : tracing || focus ? 0.055 : 0.16;
      ctx.lineWidth = (recall || branch ? 1.25 : 0.75) / view.zoom;
      ctx.setLineDash(recall?.direct ? [4 / view.zoom, 4 / view.zoom] : []);
      ctx.beginPath();
      ctx.moveTo(source.x, source.y);
      ctx.lineTo(target.x, target.y);
      ctx.stroke();
    }
    ctx.globalCompositeOperation = "lighter";
    for (const node of positions.values()) {
      const hit = highlight.hits.has(node.id), seed = highlight.seeds.has(node.id);
      const onPath = highlight.active.has(node.id);
      const active = node.id === focus || hit || seed || onPath;
      const kind = node.node_type in starTints ? node.node_type : "cue";
      const base = (colorByMachine && machineColors.get(node.origin_machine_id)) || starTints[kind];
      const tint = hit ? glow.hit : seed ? glow.seed : onPath ? glow.active : base;
      const key = kind + tint;
      if (!sprites.current.has(key)) sprites.current.set(key, starSprite(kind, tint));
      const radius = Math.min(12, 2 + node.starSize * 1.3) * (active ? 1.42 : 1) / Math.sqrt(view.zoom);
      ctx.globalAlpha = active ? 1 : tracing || (focus && !route?.nodes.has(node.id)) ? 0.16 : 0.78;
      ctx.drawImage(sprites.current.get(key), node.x - radius, node.y - radius, radius * 2, radius * 2);
    }
    ctx.globalCompositeOperation = "source-over";
  }, [width, height, positions, topology, view, highlight, focus, edges, paths, route, colorByMachine, machineColors]);

  const nearest = (event) => {
    const bounds = surface.current.getBoundingClientRect();
    const x = (event.clientX - bounds.left - view.x) / view.zoom;
    const y = (event.clientY - bounds.top - view.y) / view.zoom;
    let result = null;
    let distance = (event.pointerType === "touch" ? 16 : 10) / view.zoom;
    for (const node of positions.values()) {
      const delta = Math.hypot(x - node.x, y - node.y);
      if (delta < distance) { result = node; distance = delta; }
    }
    return result;
  };
  const label = positions.get(hover ?? selected?.id);

  function finishPointer(event, cancelled = false) {
    const drag = pointer.current;
    if (drag?.pointerId !== event.pointerId) return;
    pointer.current = null;
    setDragging(false);
    if (cancelled) setHover(null);
    if (drag.node && drag.dragging) {
      for (const id of drag.followers?.keys() ?? []) {
        const spring = springs.current.get(id);
        if (!spring) continue;
        if (!cancelled) {
          spring.vx += spring.targetX * 0.1;
          spring.vy += spring.targetY * 0.1;
        }
        spring.targetX = spring.targetY = 0;
      }
      const placed = nodeMoves.current.get(drag.node);
      if (drag.followers && !cancelled) {
        const recoil = createSpring();
        recoil.vx = -drag.pullX * 0.04;
        recoil.vy = -drag.pullY * 0.04;
        springs.current.set(drag.node, recoil);
      }
      moveNode(drag.node, cancelled ? drag.startOffset : placed);
    } else if (!cancelled && !drag.dragging) {
      onSelect(positions.get(drag.node) ?? null);
    }
  }

  return <div className="network-surface graph-mode-enter" ref={surface}>
    <canvas ref={canvas} aria-label={t("二维记忆图，亦可通过节点列表选择")} role="img"
      data-hover-node={hover ?? undefined} data-dragging={dragging ? "true" : undefined} onPointerDown={(event) => {
      if (event.button !== 0 || pointer.current) return;
      const node = nearest(event)?.id;
      pointer.current = { x: event.clientX, y: event.clientY, offset: view, dragging: false,
        pointerId: event.pointerId, node, startOffset: nodeMoves.current.get(node) };
      event.currentTarget.setPointerCapture(event.pointerId);
    }} onPointerMove={(event) => {
      const drag = pointer.current;
      if (!drag) { setHover(nearest(event)?.id ?? null); return; }
      if (drag.pointerId !== event.pointerId) return;
      const dx = event.clientX - drag.x;
      const dy = event.clientY - drag.y;
      if (!drag.dragging && Math.hypot(dx, dy) <= 4) return;
      if (!drag.dragging) {
        drag.dragging = true;
        setDragging(true);
        setHover(drag.node ?? null);
        if (drag.node) {
          const current = springs.current.get(drag.node);
          drag.anchorX = (drag.startOffset?.x ?? 0) + (current?.x ?? 0);
          drag.anchorY = (drag.startOffset?.y ?? 0) + (current?.y ?? 0);
          springs.current.delete(drag.node);
          if (!window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
            drag.followers = chainDistances(drag.node, edges, topology.nodes);
          }
        }
      }
      const { offset, node, followers } = drag;
      if (!node) {
        setView({ ...offset, x: offset.x + dx, y: offset.y + dy });
        return;
      }
      if (followers) {
        const scale = Math.min(1, maxPullPixels / Math.max(1, Math.hypot(dx, dy))) / offset.zoom;
        drag.pullX = dx * scale;
        drag.pullY = dy * scale;
        for (const [id, distance] of followers) {
          const spring = springs.current.get(id) ?? createSpring(distance);
          const weight = pullWeight(distance);
          spring.targetX = drag.pullX * weight;
          spring.targetY = drag.pullY * weight;
          springs.current.set(id, spring);
        }
      }
      moveNode(node, { x: drag.anchorX + dx / offset.zoom, y: drag.anchorY + dy / offset.zoom });
    }} onPointerUp={(event) => finishPointer(event)} onPointerCancel={(event) => finishPointer(event, true)}
      onLostPointerCapture={(event) => finishPointer(event, true)} onPointerLeave={() => { if (!pointer.current) setHover(null); }}
      onDoubleClick={(event) => { if (!nearest(event)) resetLayout(); }} />
    {label && <div className="graph-tooltip" style={{
      left: Math.max(8, Math.min(width - 180, label.x * view.zoom + view.x + 12)),
      top: Math.max(8, Math.min(height - 42, label.y * view.zoom + view.y - 34)),
    }}>{label.starLabel}</div>}
    <div className="flat-map-controls">
    {origins.length > 0 && <div className="layer-legend harness-legend flat-harness-legend" role="group" aria-label={t("Harness line colors")}>
      <strong>{t("Harness line colors")}</strong>
      {origins.map(({ id, label, color }) => <span key={id}><i style={{ backgroundColor: color }} />{label}</span>)}
    </div>}
    <div className="zoom-controls" aria-label={t("缩放图谱")}>
      {[["−", t("缩小"), 0.8], ["+", t("放大"), 1.25]].map(([symbol, text, scale]) => <button key={symbol} aria-label={text} type="button" onClick={() => {
        setHover(null);
        setView((current) => zoomAt(current, width / 2, height / 2, scale));
      }}>{symbol}</button>)}
    </div>
    </div>
  </div>;
}
