import { recallEdgeKey } from "./liveRecall.js";

export const starTints = { memory: "#e7c998", cue: "#a2cce9", wiki: "#c8bce8" };

const harnesses = {
  codex: ["Codex", "#86c9ff"],
  workbuddy: ["WorkBuddy", "#edb881"],
  "claude-code": ["Claude Code", "#e395a2"],
  cursor: ["Cursor", "#7ed5bc"],
  pi: ["Pi Agent", "#c1a6f1"],
  dsh: ["DeepSeek Harness", "#acca84"],
  antigravity: ["Google Antigravity", "#8f9de9"],
  doubao: ["Doubao", "#89cee0"],
  "grok-build": ["Grok Build", "#d9a2d7"],
  qoder: ["Qoder", "#90cbbd"],
  qclaw: ["QClaw", "#ffc0a3"],
  "qwen-code": ["Qwen Code", "#b7c3ff"],
  "qwen-work": ["千问办公", "#cebdff"],
  "kimi-code": ["Kimi Code", "#bacbff"],
  "kimi-work": ["Kimi Work", "#a9d3ed"],
  iflow: ["iFlow CLI", "#ccbaff"],
  costrict: ["CoStrict CLI", "#a6d3ff"],
  "gemini-cli": ["Gemini CLI", "#a3baff"],
  kiro: ["Kiro", "#c192ef"],
  trae: ["TRAE", "#87d3ae"],
  copilot: ["Copilot", "#8cb3df"],
  cline: ["Cline", "#bba89e"],
  codebuddy: ["CodeBuddy", "#9cd1a6"],
  opencode: ["OpenCode", "#d69973"],
};
const aliases = {
  claude: "claude-code",
  deepseek: "dsh",
  "deepseek-harness": "dsh",
  grok: "grok-build",
  "work-buddy": "workbuddy",
};

export const starPairKey = (a, b) => a < b ? recallEdgeKey(a, b) : recallEdgeKey(b, a);

export function harnessStyle(agent) {
  if (!agent) return null;
  const name = agent.trim();
  if (!name) return null;
  const normalized = name.toLowerCase().replace(/[_\s]+/g, "-");
  const id = Object.hasOwn(aliases, normalized) ? aliases[normalized] : normalized;
  if (Object.hasOwn(harnesses, id)) {
    const [label, color] = harnesses[id];
    return { id, label, color };
  }
  let hash = 0;
  for (const character of id) hash = Math.imul(hash, 31) + character.codePointAt(0) | 0;
  return { id, label: name, color: `hsl(${(hash >>> 0) % 360}, 54%, 73%)` };
}

export function traceStarPaths(topology, center, observedPaths) {
  const links = new Map();
  const legend = new Map();
  const observed = new Map();
  for (const [key, { source, target }] of observedPaths) {
    if (!observed.has(source)) observed.set(source, new Map());
    if (!observed.has(target)) observed.set(target, new Map());
    observed.get(source).set(target, { key, kind: "recall" });
    observed.get(target).set(source, { key, kind: "recall" });
  }

  const own = topology.harnesses.get(center);
  const root = { id: center, own, inherited: own, sources: new Map(own ? [[own.id, own]] : []) };
  const visits = new Map([[center, root]]);
  const queue = [root];
  for (const parent of queue) {
    const node = topology.nodes.get(parent.id);
    const walk = (neighbors) => {
      for (const [id, edge] of neighbors ?? []) {
        if (visits.has(id)) continue;
        // Crossing a memory or Wiki may follow its provenance, but should not activate all of its unrelated keyword branches.
        if (parent !== root && node.node_type !== "cue" && edge.kind === "contains") continue;
        const own = topology.harnesses.get(id);
        const entry = { id, parent, edge, own, inherited: own ?? parent.inherited, sources: new Map(own ? [[own.id, own]] : []) };
        queue.push(entry);
        visits.set(id, entry);
      }
    };
    walk(topology.adjacent.get(parent.id));
    walk(observed.get(parent.id));
  }

  for (let index = queue.length - 1; index > 0; index--) {
    const { parent, edge, own, inherited, sources } = queue[index];
    for (const [id, source] of sources) parent.sources.set(id, source);
    // Preserve a memory's own color on the segments that directly touch it.
    const styles = own || parent.own
      ? [...new Map([parent.own, own].filter(Boolean).map((source) => [source.id, source])).values()]
      : sources.size ? [...sources.values()] : inherited ? [inherited] : [];
    styles.sort((a, b) => a.id.localeCompare(b.id));
    links.set(edge.key, styles.map(({ color }) => color));
    for (const source of styles) legend.set(source.id, source);
  }
  return { nodes: visits, links, legend: [...legend.values()].sort((a, b) => a.id.localeCompare(b.id)) };
}
