const palette = ["#69e0ff", "#ffb578", "#c2a5ff", "#77e4a2", "#fa90c8", "#fae879"];
const AFTERGLOW_MS = 4200;
const LIVE_SEED_LIMIT = 6;
const LIVE_BRANCH_LIMIT = 8;

export const recallEdgeKey = (source, target) => `${source}→${target}`;

// The daemon sends only the links it actually verified. Replay them on the
// existing expiry clock so a fast local query remains visible without polling.
export function trackProjectActivation(runs, data, now, reduced, label) {
  if (!data?.trace_id || !data.waves?.length) return runs;
  const waves = data.waves.map(links => links.flatMap(({ from, via, to, strength, kind }) => via ? [
    { source: "memory:" + from, target: "cue:" + via, propagated: strength / 1000 },
    { source: "cue:" + via, target: "memory:" + to, propagated: strength / 1000 },
  ] : kind ? [
    { source: "memory:" + from, target: "memory:" + to, propagated: strength / 1000 },
  ] : []));
  const step = reduced ? waves.length : 1;
  const next = new Map(runs);
  const prior = [...runs.values()].filter(run => run.projectSteps);
  // Limit simultaneous afterglows, leaving ordinary live recalls alone.
  for (const run of prior.slice(0, Math.max(0, prior.length - 3))) next.delete(run.trace_id);
  next.set(data.trace_id, {
    trace_id: data.trace_id, source_agent: "MCP", query: label, color: palette[runs.size % palette.length],
    stage: "wave", projectSteps: waves, step,
    seeds: [...new Set(data.waves[0].map(edge => "memory:" + edge.from))].map(node_id => ({ node_id })),
    expiresAt: now + (step === waves.length ? AFTERGLOW_MS : 440),
  });
  return next;
}

export function trackRecall(runs, event, now) {
  const progress = event.data;
  const id = progress.trace_id;
  const previous = runs.get(id);
  if (!id || (!previous && progress.stage !== "started")) return runs;
  const next = new Map(runs);
  if (progress.stage === "cancelled") {
    next.delete(id);
  } else if (progress.stage === "started") {
    if (previous) return runs;
    const used = new Set([...runs.values()].map((run) => run.color));
    const color = palette.find((candidate) => !used.has(candidate)) || palette[runs.size % palette.length];
    next.set(id, { ...progress, color, seeds: [], waves: [], nodes: [] });
  } else if (event.kind === "recall_trace") {
    next.set(id, { ...previous, ...progress, stage: "finished", expiresAt: now + AFTERGLOW_MS });
  } else if (progress.stage === "wave") {
    next.set(id, { ...previous, stage: "wave", waves: [...previous.waves, progress.wave], nodes: [...previous.nodes, ...progress.nodes] });
  } else {
    next.set(id, { ...previous, ...progress });
  }
  return next;
}

export function expireRecalls(runs, now) {
  const expired = [...runs.values()].filter((run) => run.expiresAt <= now);
  if (!expired.length) return runs;
  const next = new Map(runs);
  for (const run of expired) {
    if (run.step < run.projectSteps?.length) {
      const step = run.step + 1;
      next.set(run.trace_id, { ...run, step, expiresAt: now + (step === run.projectSteps.length ? AFTERGLOW_MS : 440) });
    } else next.delete(run.trace_id);
  }
  return next;
}

function includesLiteral(text, term) {
  if (/[\p{Script=Han}]/u.test(term)) return text.includes(term);
  const split = term.includes("/") || /[_.-]/u.test(term) ? /[^a-z0-9_./-]+/u : /[^a-z0-9]+/u;
  return text.split(split).some((part) => part.replace(/^[_.\/-]+|[_.\/-]+$/gu, "") === term);
}

function recallFocus(run, hitsById) {
  if (run.projectSteps) return { seeds: run.seeds, edges: run.projectSteps.slice(0, run.step).flat() };
  const keywordSeeds = run.seeds.filter(({ node_id }) => node_id.startsWith("cue:"));
  if (run.stage !== "finished" && run.stage !== "retained") {
    const seeds = [...keywordSeeds, ...run.seeds.filter(({ node_id }) => !node_id.startsWith("cue:"))].slice(0, LIVE_SEED_LIMIT);
    let frontier = new Set(seeds.map(({ node_id }) => node_id));
    const edges = [];
    for (const wave of run.waves) {
      const visible = wave.edges.filter(({ source }) => frontier.has(source))
        .toSorted((a, b) => b.propagated - a.propagated).slice(0, LIVE_BRANCH_LIMIT);
      edges.push(...visible);
      frontier = new Set(visible.map(({ target }) => target));
    }
    return { seeds, edges };
  }

  // Only follow observed edges in their original wave order. A directly matched result may have no recorded path.
  let frontier = new Map([...keywordSeeds.map(({ node_id }) => node_id), ...hitsById.keys()]
    .map((root) => [root, { root, strength: Infinity, edges: [] }]));
  const best = new Map();
  const stronger = (a, b) => !b || a.strength > b.strength || (a.strength === b.strength && a.edges.length < b.edges.length);
  for (const wave of run.waves) {
    const next = new Map();
    for (const edge of wave.edges) {
      const previous = frontier.get(edge.source);
      if (!previous || previous.root === edge.target || previous.edges.some(({ target }) => target === edge.target)) continue;
      const route = { root: previous.root, strength: Math.min(previous.strength, edge.propagated), edges: [...previous.edges, edge] };
      if (stronger(route, next.get(edge.target))) next.set(edge.target, route);
      if (hitsById.has(edge.target) && stronger(route, best.get(edge.target))) best.set(edge.target, route);
    }
    frontier = next;
  }
  const routes = [...best.values()];
  const roots = new Set(routes.map(({ root }) => root));
  const edges = new Map(routes.flatMap((route) => route.edges.map((edge) => [recallEdgeKey(edge.source, edge.target), edge])));
  const normalize = (text) => text.normalize("NFKC").toLowerCase();
  const query = normalize(run.query ?? "");
  const literalSeeds = keywordSeeds.map((seed) => ({ id: seed.node_id, term: normalize(seed.label ?? "").trim() }))
    .filter(({ term }) => term.length > 1 && includesLiteral(query, term)).sort((a, b) => b.term.length - a.term.length);
  for (const [target, hit] of hitsById) {
    if (best.has(target) || !hit.triggered_by?.includes("lexical")) continue;
    const fact = hit.compact_line?.replace(/^\[[^\]]+\]\s*F:\s*/u, "").split(/\s+\|\s+[CGW]:/u, 1)[0];
    const text = normalize(fact ?? `${hit.title ?? ""} ${hit.compact_summary ?? ""}`);
    const seed = literalSeeds.find(({ term }) => includesLiteral(text, term));
    if (!seed) continue;
    roots.add(seed.id);
    edges.set(recallEdgeKey(seed.id, target), { source: seed.id, target, direct: true });
  }
  const seeds = keywordSeeds.filter(({ node_id }, index) => roots.has(node_id) || index < LIVE_SEED_LIMIT);
  return { seeds, edges: [...edges.values()] };
}

export function activeHighlight(runs, retainedTrace) {
  const seeds = new Set();
  const active = new Set();
  const hits = new Set();
  const edges = new Set();
  const paths = new Map();
  const nodeColors = new Map();
  const nodes = new Map();

  const markNode = (id, color) => {
    if (!nodeColors.has(id)) nodeColors.set(id, new Set());
    nodeColors.get(id).add(color);
  };

  const visibleRuns = [...runs.values()];
  if (retainedTrace && !runs.has(retainedTrace.trace_id)) {
    visibleRuns.push({ ...retainedTrace, color: "#f9ac76", stage: "retained" });
  }
  for (const run of visibleRuns) {
    const memoryHits = run.memory_hits ?? [];
    const wikiHits = run.wiki_hits ?? [];
    const hitsById = new Map([
      ...memoryHits.map((hit) => [`memory:${hit.memory_id}`, hit]),
      ...wikiHits.map((hit) => [`wiki:${hit.wiki_id}`, hit]),
    ]);
    const observed = new Map((run.nodes ?? []).map((node) => [node.id, node]));
    const mark = (id, details) => {
      markNode(id, run.color);
      nodes.set(id, { id, ...observed.get(id), ...nodes.get(id), ...details });
    };
    const focus = recallFocus(run, hitsById);
    for (const seed of focus.seeds) {
      seeds.add(seed.node_id);
      mark(seed.node_id, { label: seed.label });
    }
    for (const { source, target, direct = false } of focus.edges) {
      const key = recallEdgeKey(source, target);
      edges.add(key);
      active.add(source);
      active.add(target);
      mark(source);
      mark(target);
      if (!paths.has(key)) paths.set(key, { source, target, direct, colors: new Map(), pulseColors: new Map() });
      const path = paths.get(key);
      path.direct &&= direct;
      path.colors.set(run.trace_id, run.color);
      if (!direct && run.stage !== "retained") path.pulseColors.set(run.trace_id, run.color);
    }
    const finish = (id, label, slug, source_agent) => {
      hits.add(id);
      mark(id, { label, slug, source_agent });
    };
    for (const hit of memoryHits) finish(`memory:${hit.memory_id}`, hit.compact_line, undefined, hit.source_agent);
    for (const hit of wikiHits) finish(`wiki:${hit.wiki_id}`, hit.title, hit.slug);
  }
  return { seeds, active, hits, edges, paths, nodes, nodeColors };
}

export function completeGraph(base, light, scope, machineFilter) {
  if (machineFilter || !light.paths.size && !light.nodes.size) return base;
  const ids = new Set(base.nodes.map((node) => node.id));
  const addedNodes = [];
  for (const node of light.nodes.values()) {
    if (ids.has(node.id)) continue;
    const node_type = node.id.split(":", 1)[0];
    const layer = node_type === "wiki" ? "neocortex" : "hippocampus";
    if (scope !== "all" && scope !== layer) continue;
    ids.add(node.id);
    addedNodes.push({ ...node, label: node.label || node.id, node_type, layer, degree: node.degree ?? 0, live_only: true });
  }
  const existing = new Set(base.links.map(({ source, target }) => recallEdgeKey(source, target)));
  const addedLinks = [];
  for (const { source, target } of light.paths.values()) {
    if (ids.has(source) && ids.has(target) && !existing.has(recallEdgeKey(source, target))
      && !existing.has(recallEdgeKey(target, source))) {
      addedLinks.push({ source, target, live_only: true });
      existing.add(recallEdgeKey(source, target));
    }
  }
  if (!addedNodes.length && !addedLinks.length) return base;
  return { nodes: [...base.nodes, ...addedNodes], links: [...base.links, ...addedLinks] };
}
