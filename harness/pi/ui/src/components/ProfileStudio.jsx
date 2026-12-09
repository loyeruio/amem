import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, Check, ChevronDown, Copy, Plus, Sparkles, Square, X } from "../icons.js";
import { cleanText, memoryLabel } from "./memoryText.js";
import PersonalContextEditor from "./PersonalContextEditor.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

const AGENT_NAMES = {
  codex: "Codex",
  workbuddy: "WorkBuddy",
  dsh: "DeepSeek Harness",
  "deepseek-harness": "DeepSeek Harness",
  "claude-code": "Claude Code",
  claude: "Claude Code",
  cursor: "Grok Build",
  "grok-build": "Grok Build",
  qoder: "Qoder",
  "gemini-cli": "Gemini CLI",
  antigravity: "Google Antigravity",
  kiro: "Kiro",
  copilot: "Copilot",
  codebuddy: "CodeBuddy",
  cline: "Cline",
  pi: "Pi Agent",
  trae: "Trae",
  openclaw: "OpenClaw",
  hermes: "Hermes Agent",
  zcode: "ZCode",
  "mimo-code": "MiMo Code",
  "minimax-code": "MiniMax Code",
};

const CATEGORIES = [
  ["all", "All"],
  ["communication", "Communication"],
  ["engineering", "Engineering"],
  ["safety", "Safety & Guardrails"],
  ["delivery", "Docs & Delivery"],
];

const AGENT_COLORS = [
  "#2f6f58",
  "#486996",
  "#966135",
  "#7b558c",
  "#2b7a78",
  "#9c4e55",
];

const RESEARCH_TOOLS = {
  memory_profile: ["Reading confirmed preferences", "Read confirmed preferences"],
  memory_recall: ["Searching memories", "Searched memories"],
  memory_read_wiki: ["Reading Wiki", "Read Wiki"],
  session_search: ["Finding conversations", "Found conversation candidates"],
  session_peek: ["Reading conversation context", "Read conversation context"],
  session_read: ["Checking the original conversation", "Checked the original conversation"],
};

function agentLabel(agent) {
  const key = (agent || "").toLowerCase();
  return AGENT_NAMES[key] || agent;
}

function agentColor(index) {
  return AGENT_COLORS[index % AGENT_COLORS.length];
}

function readableSourceTitle(value) {
  const [text] = cleanText(value).split(/ · (?=<)/u, 1);
  if (!/[\p{L}\p{N}]/u.test(text) || /^(?:[<{]|\[\s*[{"]|\x60{3})/u.test(text)) return "";
  return memoryLabel(text);
}

function ProfileSourceLink({ title, onClick }) {
  return <button type="button" className="agent-evidence-link" title={title} onClick={onClick}>
    <span>{title}</span>
    <ArrowUpRight size={13} aria-hidden="true" />
  </button>;
}

function AgentImpressionRow({ agent, impression, color, onOpenSource, t }) {
  const projects = agent.top_projects || [];
  const tags = impression ? impression.traits || [] : projects;
  const summary = impression?.summary;
  const topics = impression?.topics || [];
  const sources = impression
    ? (impression.evidence_sessions || []).map((source) => ({
        sessionId: source.session_id,
        turnIndex: source.turn_index,
        label: readableSourceTitle(source.label) || t("View conversation"),
        quote: cleanText(source.quote),
      }))
    : (agent.sample_sessions || []).slice(0, 2).map((source) => {
        const date = formatDateTime(source.last_active_at);
        const title = readableSourceTitle(source.mission) || readableSourceTitle(source.rolling_digest)
          || (date ? t("Conversation on {0}", [date]) : t("View conversation"));
        return { sessionId: source.session_id, label: [source.project, title].filter(Boolean).join(" · ") };
      });
  const label = agentLabel(agent.agent);
  const preview = impression?.headline || projects.slice(0, 3).join(" · ") || sources[0]?.label;
  const heading = <>
    <span className="agent-row-identity">
      <span className="agent-dot" style={{ backgroundColor: color }} aria-hidden="true" />
      <strong>{label}</strong>
      <small>{t("{0} sessions · {1} memories", [agent.session_count, agent.memory_count])}</small>
    </span>
    {preview && <span className="agent-row-preview" title={preview}>{preview}</span>}
  </>;

  if (!(summary || tags.length || topics.length || sources.length)) {
    return <div className="agent-impression-row"><div className="agent-row-heading">{heading}</div></div>;
  }
  return <details className="agent-impression-row">
    <summary className="agent-row-heading">
      {heading}
      <ChevronDown className="agent-row-caret" size={15} aria-hidden="true" />
    </summary>
    <div className="agent-row-body">
      {summary && <p className="agent-summary">{summary}</p>}
      {tags.length > 0 && <div className="profile-tag-row">
        {tags.map((tag) => <span className="profile-tag subtle" key={tag}>{tag}</span>)}
      </div>}
      {topics.length > 0 && <section className="agent-topics" aria-label={t("Recurring topics")}>
        <h3>{t("Recurring topics")}</h3>
        <ul className="agent-topic-list">
          {topics.map((topic) => <li key={topic.title} className="agent-topic">
            <strong>{topic.title}</strong>
            <div className="agent-topic-sources">
              {topic.sources.map((source, index) => (
                <button type="button" key={source.session_id} className="agent-topic-source"
                  title={[readableSourceTitle(source.label), cleanText(source.quote)].filter(Boolean).join(" · ")}
                  onClick={() => onOpenSource?.({ sessionId: source.session_id, turnIndex: source.turn_index })}>
                  {t("Source {0}", [index + 1])}<ArrowUpRight size={11} aria-hidden="true" />
                </button>
              ))}
            </div>
          </li>)}
        </ul>
      </section>}
      {sources.length > 0 && <ul className="agent-evidence-list">
        {sources.map(({ sessionId, turnIndex, label: title, quote }) => <li key={sessionId}>
          <ProfileSourceLink title={title} onClick={() => onOpenSource?.({ sessionId, turnIndex })} />
          {quote && <p>“{quote}”</p>}
        </li>)}
      </ul>}
    </div>
  </details>;
}

function ResearchProgress({ progress, t }) {
  const actions = progress.activity || [];
  const current = actions.findLast(item => item.stage === progress.stage);
  const describe = (item) => {
    if (item.kind === "model") return t("Pi is reviewing the available evidence");
    const labels = RESEARCH_TOOLS[item.tool] || ["Reading Amem", "Read Amem"];
    if (item.kind === "unavailable") return t("Source unavailable");
    const label = t(labels[item.kind === "reading" ? 0 : 1]);
    return item.query ? `${label} · ${item.query}` : label;
  };
  const stage = progress.stage?.startsWith("agent:")
    ? t("Analyzing {0}…", [agentLabel(progress.stage.slice(6))])
    : progress.stage === "synthesis"
      ? t("Synthesizing cross-AI impressions and guidelines…")
      : t("Preparing local session corpus…");
  const recent = actions.filter(item => item.id !== current?.id && item.kind === "read").slice(-3).reverse();
  const percent = Math.min(100, Math.round((progress.completed / Math.max(1, progress.total)) * 100));
  return <div className="profile-progress">
    <div className="profile-progress-head"><span>{stage}</span><span>{progress.completed} / {progress.total}</span></div>
    <div className="profile-current-step" role="status">
      <span className="profile-activity-dot" aria-hidden="true" />
      <span key={current?.id ?? progress.stage} className="profile-activity-text">
        {progress.stopping ? t("Stopping research…") : current ? describe(current) : t("Starting Pi research…")}
      </span>
    </div>
    {recent.length > 0 && <ol className="profile-recent-actions" aria-label={t("Recent research steps")}>
      {recent.map(item => <li key={item.id}>
        {item.stage.startsWith("agent:") && <strong>{agentLabel(item.stage.slice(6))}</strong>}
        <span>{describe(item)}</span>
      </li>)}
    </ol>}
    <div className="profile-progress-bar" role="progressbar" aria-label={stage} aria-valuenow={percent}>
      <div style={{ width: `${percent}%` }} />
    </div>
  </div>;
}

function categoryLabel(category, t) {
  const match = CATEGORIES.find(([key]) => key === category);
  return t(match ? match[1] : "Engineering");
}

function formatDateTime(ts) {
  if (!ts) return "";
  try {
    return new Date(ts * 1000).toLocaleString(undefined, {
      month: "numeric",
      day: "numeric",
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

function normalizeText(value) {
  return (value || "").replace(/[\s,，。.:：;；!！]/g, "").toLowerCase();
}

function GuidelineEvidence({ item, onOpenSource }) {
  const { t } = useT();
  const quote = cleanText(item.evidence_quote);
  const distinctQuote = quote && normalizeText(quote) !== normalizeText(item.rule);
  if (!distinctQuote && !item.evidence_session_id) return null;
  return <div className="guideline-evidence">
    {distinctQuote && <span>“{quote}”</span>}
    {item.evidence_session_id && (
      <button type="button" className="text-button"
        onClick={() => onOpenSource?.({ sessionId: item.evidence_session_id })}>
        {t("Open conversation")}
      </button>
    )}
  </div>;
}

function wrapCanvasText(ctx, text, maxWidth) {
  const lines = [];
  for (const paragraph of String(text || "").split("\n")) {
    let current = "";
    for (const char of paragraph) {
      const candidate = current + char;
      if (ctx.measureText(candidate).width > maxWidth && current) {
        lines.push(current);
        current = char;
      } else {
        current = candidate;
      }
    }
    if (current) lines.push(current);
  }
  return lines;
}

function buildMarkdownExport({ summary, tags, impressions, guidelines, corpus, t }) {
  const lines = [
    `# ${t("How every AI sees you")}`,
    "",
    `> ${t("{0} AIs · {1} conversations · {2} memories · {3} projects", [
      corpus.agents?.length || 0,
      corpus.total_sessions || 0,
      corpus.total_memories || 0,
      corpus.total_projects || 0,
    ])}`,
    "",
  ];
  if (summary) {
    lines.push(`## ${t("Cross-AI profile")}`, "", summary, "");
  }
  if (tags.length) {
    lines.push(`${t("Identity traits")}: ${tags.join(" / ")}`, "");
  }
  if (impressions.length) {
    lines.push(`## ${t("Impressions across AIs")}`, "");
    for (const item of impressions) {
      lines.push(`### ${agentLabel(item.agent)} — ${item.headline}`);
      if (item.summary) lines.push(item.summary);
      if (item.traits?.length) lines.push(`- ${item.traits.join(" · ")}`);
      lines.push("");
    }
  }
  const active = guidelines.filter((g) => g.enabled);
  if (active.length) {
    lines.push(`## ${t("General collaboration guidelines")}`, "");
    const musts = active.filter((g) => g.severity === "must");
    const prefers = active.filter((g) => g.severity !== "must");
    if (musts.length) {
      lines.push(`### ${t("Hard guardrails (MUST)")}`);
      for (const g of musts) {
        lines.push(`- **${g.title}**: ${g.rule}`);
      }
      lines.push("");
    }
    if (prefers.length) {
      lines.push(`### ${t("Collaboration preferences (PREFER)")}`);
      for (const g of prefers) {
        lines.push(`- **${g.title}**: ${g.rule}`);
      }
      lines.push("");
    }
  }
  return lines.join("\n").trim() + "\n";
}

function exportShareCardPng({ summary, tags, corpus, impressionMap, guidelines, t }) {
  const dark = document.documentElement.dataset.theme === "dark";
  const palette = dark
    ? {
        bg: "#0e131b",
        card: "#161d29",
        border: "#283244",
        ink: "#edf1f3",
        muted: "#9aa5b5",
        accent: "#72b89a",
        pillBg: "#212b3a",
        mustBg: "#422d14",
        mustInk: "#f2c37d",
      }
    : {
        bg: "#f4f5f1",
        card: "#ffffff",
        border: "#dfe3db",
        ink: "#1e2320",
        muted: "#626963",
        accent: "#2f6f58",
        pillBg: "#eef1ec",
        mustBg: "#fbf2e4",
        mustInk: "#8a5610",
      };

  const width = 920;
  const pad = 44;
  const inner = width - pad * 2;
  const probe = document.createElement("canvas").getContext("2d");
  const fontBody = "15px Inter, 'PingFang SC', 'Microsoft YaHei', sans-serif";
  const fontSmall = "13px Inter, 'PingFang SC', 'Microsoft YaHei', sans-serif";

  probe.font = fontBody;
  const summaryLines = summary ? wrapCanvasText(probe, summary, inner - 48) : [];
  const topAgents = (corpus.agents || []).slice(0, 4);
  const topRules = (guidelines || []).filter((g) => g.enabled).slice(0, 5);

  const summaryHeight = summaryLines.length ? 86 + summaryLines.length * 23 + (tags.length ? 34 : 0) : 0;
  const agentRowHeight = topAgents.length ? 52 + Math.ceil(topAgents.length / 2) * 116 : 0;
  const rulesHeight = topRules.length ? 64 + topRules.length * 46 : 0;
  const height = Math.max(460, 178 + summaryHeight + agentRowHeight + rulesHeight + 62);

  const dpr = 2;
  const canvas = document.createElement("canvas");
  canvas.width = width * dpr;
  canvas.height = height * dpr;
  const ctx = canvas.getContext("2d");
  ctx.scale(dpr, dpr);

  ctx.fillStyle = palette.bg;
  ctx.fillRect(0, 0, width, height);

  let y = pad;
  ctx.fillStyle = palette.accent;
  ctx.font = "600 13px Inter, 'PingFang SC', sans-serif";
  ctx.fillText("AMEM · CROSS-AI MEMORY", pad, y + 12);
  y += 28;

  ctx.fillStyle = palette.ink;
  ctx.font = "700 28px Inter, 'PingFang SC', 'Microsoft YaHei', sans-serif";
  ctx.fillText(t("How every AI sees you"), pad, y + 26);
  y += 42;

  ctx.fillStyle = palette.muted;
  ctx.font = fontSmall;
  ctx.fillText(
    t("{0} AIs · {1} conversations · {2} memories · {3} projects", [
      corpus.agents?.length || 0,
      corpus.total_sessions || 0,
      corpus.total_memories || 0,
      corpus.total_projects || 0,
    ]),
    pad,
    y + 14
  );
  y += 38;

  const drawBox = (x, top, w, h) => {
    ctx.fillStyle = palette.card;
    ctx.strokeStyle = palette.border;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.roundRect(x, top, w, h, 14);
    ctx.fill();
    ctx.stroke();
  };

  if (summaryLines.length) {
    const h = 68 + summaryLines.length * 23 + (tags.length ? 34 : 0);
    drawBox(pad, y, inner, h);
    ctx.fillStyle = palette.accent;
    ctx.font = "600 13px Inter, 'PingFang SC', sans-serif";
    ctx.fillText(t("Cross-AI profile"), pad + 22, y + 28);
    ctx.fillStyle = palette.ink;
    ctx.font = fontBody;
    summaryLines.forEach((line, idx) => {
      ctx.fillText(line, pad + 22, y + 56 + idx * 23);
    });
    if (tags.length) {
      let tx = pad + 22;
      const ty = y + 60 + summaryLines.length * 23;
      ctx.font = "500 12px Inter, 'PingFang SC', sans-serif";
      for (const tag of tags.slice(0, 6)) {
        const tw = ctx.measureText(tag).width + 20;
        if (tx + tw > pad + inner - 20) break;
        ctx.fillStyle = palette.pillBg;
        ctx.beginPath();
        ctx.roundRect(tx, ty, tw, 24, 12);
        ctx.fill();
        ctx.fillStyle = palette.ink;
        ctx.fillText(tag, tx + 10, ty + 16);
        tx += tw + 8;
      }
    }
    y += h + 18;
  }

  if (topAgents.length) {
    ctx.fillStyle = palette.ink;
    ctx.font = "650 15px Inter, 'PingFang SC', sans-serif";
    ctx.fillText(t("Impressions across AIs"), pad, y + 18);
    y += 32;
    const colW = (inner - 14) / 2;
    topAgents.forEach((agent, idx) => {
      const col = idx % 2;
      const row = Math.floor(idx / 2);
      const ax = pad + col * (colW + 14);
      const ay = y + row * 114;
      drawBox(ax, ay, colW, 100);
      const imp = impressionMap.get(agent.agent);
      ctx.fillStyle = agentColor(idx);
      ctx.beginPath();
      ctx.arc(ax + 24, ay + 26, 5, 0, Math.PI * 2);
      ctx.fill();
      ctx.fillStyle = palette.ink;
      ctx.font = "650 15px Inter, 'PingFang SC', sans-serif";
      ctx.fillText(agentLabel(agent.agent), ax + 36, ay + 31);
      ctx.fillStyle = palette.muted;
      ctx.font = "12px Inter, 'PingFang SC', sans-serif";
      const stats = t("{0} sessions · {1} memories", [agent.session_count, agent.memory_count]);
      ctx.fillText(stats, ax + colW - ctx.measureText(stats).width - 18, ay + 31);

      const headline = imp?.headline || agent.top_projects.join(" · ") || t("Active collaborator");
      ctx.fillStyle = palette.ink;
      ctx.font = "550 13px Inter, 'PingFang SC', sans-serif";
      const hLines = wrapCanvasText(ctx, headline, colW - 36).slice(0, 2);
      hLines.forEach((l, li) => ctx.fillText(l, ax + 18, ay + 58 + li * 20));
    });
    y += Math.ceil(topAgents.length / 2) * 114 + 14;
  }

  if (topRules.length) {
    const h = 48 + topRules.length * 46;
    drawBox(pad, y, inner, h);
    ctx.fillStyle = palette.ink;
    ctx.font = "650 15px Inter, 'PingFang SC', sans-serif";
    ctx.fillText(t("General collaboration guidelines"), pad + 20, y + 30);
    topRules.forEach((rule, idx) => {
      const ry = y + 54 + idx * 46;
      const isMust = rule.severity === "must";
      ctx.fillStyle = isMust ? palette.mustBg : palette.pillBg;
      ctx.beginPath();
      ctx.roundRect(pad + 20, ry, 42, 22, 6);
      ctx.fill();
      ctx.fillStyle = isMust ? palette.mustInk : palette.accent;
      ctx.font = "650 11px Inter, 'PingFang SC', sans-serif";
      ctx.fillText(isMust ? t("MUST") : t("PREFER"), pad + 27, ry + 15);
      ctx.fillStyle = palette.ink;
      ctx.font = "600 13px Inter, 'PingFang SC', sans-serif";
      const text = `${rule.title}: ${rule.rule}`;
      const line = wrapCanvasText(ctx, text, inner - 96)[0] || text;
      ctx.fillText(line, pad + 72, ry + 15);
    });
    y += h + 18;
  }

  ctx.fillStyle = palette.muted;
  ctx.font = "12px Inter, 'PingFang SC', sans-serif";
  ctx.fillText("Amem · Local-first cross-agent memory", pad, height - 22);

  canvas.toBlob((blob) => {
    if (!blob) return;
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = "amem-ai-profile.png";
    link.click();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
  }, "image/png");
}

export default function ProfileStudio({ active, onOpenSource, onOpenSettings }) {
  const { t, language } = useT();
  const scroll = useRef(null);
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [copiedMd, setCopiedMd] = useState(false);
  const [pane, setPane] = useState("impressions");
  const [category, setCategory] = useState("all");
  const [editingSummary, setEditingSummary] = useState(false);
  const [summaryDraft, setSummaryDraft] = useState("");
  const [addingRule, setAddingRule] = useState(false);
  const [newRule, setNewRule] = useState({ category: "communication", severity: "prefer", title: "", rule: "" });
  const [editingRuleId, setEditingRuleId] = useState(null);
  const [editRuleDraft, setEditRuleDraft] = useState({ category: "communication", severity: "prefer", title: "", rule: "" });
  const [showRawContext, setShowRawContext] = useState(false);

  const loadInsights = useCallback(async (signal) => {
    try {
      const result = await daemonRequest("/v1/personal/insights", { signal });
      setData(result);
      setError("");
    } catch (cause) {
      if (!signal?.aborted) setError(cause.message || t("Could not load AI impressions."));
    } finally {
      if (!signal?.aborted) setLoading(false);
    }
  }, [t]);

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    loadInsights(controller.signal);
    return () => controller.abort();
  }, [active, loadInsights]);

  const [reviewGeneration, setReviewGeneration] = useState(false);
  const [startingGeneration, setStartingGeneration] = useState(false);
  const running = Boolean(data?.progress?.running);
  const generationOutcome = data?.progress?.outcome;
  const generationCode = data?.progress?.error;
  const generationTimedOut = data?.progress?.error?.startsWith("LLM_TIMEOUT:");
  const generationFailure = generationTimedOut ? "The model took too long. Try generating again."
    : generationCode === "PI_RUNTIME_UNAVAILABLE" ? "Pi needs a working Node.js runtime."
    : generationCode === "PI_MODEL_AUTH" ? "The model rejected the configured API key."
    : generationCode === "PI_NO_SOURCES" ? "Pi couldn't verify any source conversations."
    : "Couldn't generate impressions.";
  const generationMessage = generationOutcome === "partial"
    ? t(generationTimedOut
      ? "The overall summary timed out. Individual impressions are ready."
      : "Individual impressions are ready. The overall summary couldn't be generated.")
    : generationOutcome === "budget_paused"
      ? t("Input token budget reached. Completed impressions were saved.")
    : generationOutcome === "failed"
      ? t(generationFailure)
      : "";

  useEffect(() => {
    if (!active || !running) return;
    const controller = new AbortController();
    let timer;
    const poll = async () => {
      try {
        const progress = await daemonRequest("/v1/personal/insights/progress", { signal: controller.signal });
        if (controller.signal.aborted) return;
        if (!progress.running) {
          await loadInsights(controller.signal);
          return;
        }
        setData(prev => prev ? { ...prev, progress } : prev);
      } catch {
        if (controller.signal.aborted) return;
      }
      timer = setTimeout(poll, 900);
    };
    timer = setTimeout(poll, 900);
    return () => { controller.abort(); clearTimeout(timer); };
  }, [active, running, loadInsights]);

  const corpus = data?.corpus || {
    total_sessions: 0,
    total_memories: 0,
    total_projects: 0,
    agents: [],
    confirmed_preferences: [],
    top_projects: [],
  };
  const insights = data?.insights || {
    generated_at: null,
    synthesis_summary: "",
    identity_tags: [],
    agent_impressions: [],
    guidelines: [],
    suggestions: [],
    dismissed_texts: [],
  };

  const impressionMap = useMemo(() => {
    const map = new Map();
    for (const item of insights.agent_impressions || []) {
      map.set(item.agent, item);
    }
    if (map.has("cursor") && !map.has("grok-build")) {
      map.set("grok-build", map.get("cursor"));
    }
    return map;
  }, [insights.agent_impressions]);

  const localFallbackSummary = useMemo(() => {
    if (data?.personal_context?.profile) return data.personal_context.profile;
    if (!corpus.agents.length) return "";
    const names = new Intl.ListFormat(language).format(corpus.agents.slice(0, 3).map((agent) => agentLabel(agent.agent)));
    return t("Most of your indexed conversations are with {0}.", [names]);
  }, [corpus.agents, data?.personal_context?.profile, language, t]);

  const displayedSummary = insights.synthesis_summary || localFallbackSummary;
  const displayedTags = insights.identity_tags?.length
    ? insights.identity_tags
    : corpus.top_projects.slice(0, 4).map((p) => p.name);

  const importablePreferences = useMemo(() => {
    const existing = new Set(
      [...(insights.guidelines || []), ...(insights.suggestions || [])].flatMap((g) => [
        normalizeText(g.rule),
        normalizeText(g.title),
      ])
    );
    return (corpus.confirmed_preferences || []).filter((pref) => !existing.has(normalizeText(pref.value)));
  }, [corpus.confirmed_preferences, insights.guidelines, insights.suggestions]);

  const persistInsights = async (patch, message) => {
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const updated = await daemonRequest("/v1/personal/insights", {
        method: "PUT",
        body: { ...patch, sync_context: true },
      });
      setData((prev) =>
        prev
          ? {
              ...prev,
              insights: updated.insights,
              personal_context: updated.personal_context,
            }
          : prev
      );
      if (message) setNotice(message);
    } catch (cause) {
      setError(cause.message || t("Could not save changes."));
    } finally {
      setSaving(false);
    }
  };

  const startGenerate = async (budget) => {
    setStartingGeneration(true);
    setError("");
    setNotice("");
    try {
      await daemonRequest("/v1/personal/insights/generate", {
        method: "POST",
        body: { confirm: true, language, max_input_tokens_budget: budget },
      });
      setReviewGeneration(false);
      await loadInsights();
    } catch (cause) {
      setError(cause.message || t("Could not start generation."));
    } finally {
      setStartingGeneration(false);
    }
  };

  const stopGenerate = async () => {
    try {
      await daemonRequest("/v1/personal/insights/stop", { method: "POST" });
      await loadInsights();
    } catch {}
  };

  const adoptSuggestion = (item) => {
    const adopted = { ...item, enabled: true, origin: "adopted" };
    const nextGuidelines = [adopted, ...(insights.guidelines || [])];
    const nextSuggestions = (insights.suggestions || []).filter((s) => s.id !== item.id);
    persistInsights({ guidelines: nextGuidelines, suggestions: nextSuggestions }, t("Guideline adopted and synced to MCP."));
  };

  const adoptAllSuggestions = () => {
    const adopted = (insights.suggestions || []).map((s) => ({ ...s, enabled: true, origin: "adopted" }));
    if (!adopted.length) return;
    persistInsights(
      { guidelines: [...adopted, ...(insights.guidelines || [])], suggestions: [] },
      t("All suggested guidelines adopted and synced.")
    );
  };

  const dismissSuggestion = (item) => {
    const nextSuggestions = (insights.suggestions || []).filter((s) => s.id !== item.id);
    const nextDismissed = [...(insights.dismissed_texts || []), item.rule];
    persistInsights({ suggestions: nextSuggestions, dismissed_texts: nextDismissed });
  };

  const importPreferences = () => {
    if (!importablePreferences.length) return;
    const imported = importablePreferences.map((pref) => ({
      id: `pref-${pref.memory_id}`,
      category: pref.topic === "writing" ? "delivery" : pref.topic === "collaboration" ? "communication" : "engineering",
      severity: "prefer",
      title: pref.label,
      rule: pref.value,
      enabled: true,
      source_agents: ["amem"],
      evidence_count: 1,
      evidence_quote: pref.value,
      evidence_session_id: null,
      origin: "preference",
    }));
    persistInsights(
      { guidelines: [...imported, ...(insights.guidelines || [])] },
      t("Imported saved preferences into general guidelines.")
    );
  };

  const toggleRule = (id) => {
    const next = (insights.guidelines || []).map((g) => (g.id === id ? { ...g, enabled: !g.enabled } : g));
    persistInsights({ guidelines: next });
  };

  const deleteRule = (id) => {
    const next = (insights.guidelines || []).filter((g) => g.id !== id);
    persistInsights({ guidelines: next }, t("Guideline removed."));
  };

  const saveNewRule = async (event) => {
    event.preventDefault();
    if (!newRule.rule.trim()) return;
    const item = {
      id: "",
      category: newRule.category,
      severity: newRule.severity,
      title: newRule.title.trim() || newRule.rule.trim().slice(0, 24),
      rule: newRule.rule.trim(),
      enabled: true,
      source_agents: [],
      evidence_count: 0,
      evidence_quote: null,
      evidence_session_id: null,
      origin: "manual",
    };
    await persistInsights({ guidelines: [item, ...(insights.guidelines || [])] }, t("Guideline saved and synced."));
    setNewRule({ category: "communication", severity: "prefer", title: "", rule: "" });
    setAddingRule(false);
  };

  const saveEditedRule = async (event) => {
    event.preventDefault();
    if (!editRuleDraft.rule.trim()) return;
    const next = (insights.guidelines || []).map((g) =>
      g.id === editingRuleId
        ? {
            ...g,
            category: editRuleDraft.category,
            severity: editRuleDraft.severity,
            title: editRuleDraft.title.trim() || editRuleDraft.rule.trim().slice(0, 24),
            rule: editRuleDraft.rule.trim(),
          }
        : g
    );
    await persistInsights({ guidelines: next }, t("Guideline updated and synced."));
    setEditingRuleId(null);
  };

  const copyMarkdown = async () => {
    const md = buildMarkdownExport({
      summary: displayedSummary,
      tags: displayedTags,
      impressions: insights.agent_impressions || [],
      guidelines: insights.guidelines || [],
      corpus,
      t,
    });
    try {
      await navigator.clipboard.writeText(md);
      setCopiedMd(true);
      setTimeout(() => setCopiedMd(false), 1800);
    } catch {
      setError(t("Could not copy"));
    }
  };

  const filteredGuidelines = useMemo(() => {
    const all = insights.guidelines || [];
    if (category === "all") return all;
    return all.filter((g) => g.category === category);
  }, [insights.guidelines, category]);

  const activeCount = (insights.guidelines || []).filter((g) => g.enabled).length;

  return (
    <div className="profile-studio-scroll" ref={scroll}>
      <div className="profile-studio">
        <header className="profile-hero">
          <div className="profile-hero-copy">
            <h1>{t("How every AI sees you")}</h1>
            <p className="profile-hero-stats">
              {t("{0} AIs · {1} conversations · {2} memories · {3} projects · {4} active guidelines", [
                corpus.agents.length,
                corpus.total_sessions,
                corpus.total_memories,
                corpus.total_projects,
                activeCount,
              ])}
              {insights.generated_at ? ` · ${t("Updated {0}", [formatDateTime(insights.generated_at)])}` : ""}
            </p>
          </div>
          <div className="profile-hero-actions">
            {running ? (
              <button type="button" className="secondary-button" onClick={stopGenerate}>
                <Square size={14} />
                <span>{t("Stop")}</span>
              </button>
            ) : (
              <button
                type="button"
                className="primary-button"
                disabled={reviewGeneration || !data?.model_ready || (!corpus.agents.length && !corpus.confirmed_preferences.length)}
                onClick={() => setReviewGeneration(true)}
              >
                <Sparkles size={15} />
                <span>{insights.generated_at ? t("Refresh impressions") : t("Generate AI impressions")}</span>
              </button>
            )}
            <button type="button" className="secondary-button" onClick={copyMarkdown}>
              {copiedMd ? <Check size={15} /> : <Copy size={15} />}
              <span>{copiedMd ? t("Copied") : t("Copy AGENTS.md")}</span>
            </button>
            <button
              type="button"
              className="secondary-button"
              disabled={!corpus.agents.length && !displayedSummary}
              onClick={() =>
                exportShareCardPng({
                  summary: displayedSummary,
                  tags: displayedTags,
                  corpus,
                  impressionMap,
                  guidelines: insights.guidelines || [],
                  t,
                })
              }
            >
              <span>{t("Export PNG card")}</span>
            </button>
          </div>
        </header>

        {reviewGeneration && !running && <ModelTaskReview endpoint="/v1/personal/insights/generate"
          options={{ language }} busy={startingGeneration} onStart={startGenerate}
          onCancel={() => setReviewGeneration(false)} startLabel={t("Generate AI impressions")} />}

        {!loading && data && !data.model_ready && (
          <div className="profile-banner">
            <span>{t("Configure a language model to synthesize per-AI impressions and draft guidelines from your sessions.")}</span>
            <button type="button" className="text-button" onClick={() => onOpenSettings?.("models")}>
              {t("Configure model")}
            </button>
            <button type="button" className="text-button" onClick={async () => {
              try {
                await navigator.clipboard.writeText(t("Use Amem MCP to read my existing profile and search past conversations. Review any suggested changes with me before updating the profile or guidelines."));
                setNotice(t("Copied"));
              } catch { setError(t("Could not copy")); }
            }}>{t("Copy prompt for my agent")}</button>
          </div>
        )}

        {running && data?.progress && <ResearchProgress progress={data.progress} t={t} />}
        <ModelUsage usage={data?.progress?.usage} />

        {error && <p role="alert" className="error-banner">{error}</p>}
        {notice && <p role="status" className="profile-notice">{notice}</p>}
        {generationMessage && <p role={generationOutcome === "failed" ? "alert" : "status"}
          className={generationOutcome === "failed" ? "error-banner" : "profile-notice"}>{generationMessage}</p>}

        {loading ? (
          <div className="profile-loading">{t("Loading AI impressions…")}</div>
        ) : (
          <div className="profile-layout">
            <div className="profile-pane-bar">
              <SegmentedControl label={t("AI Impressions")} value={pane} onChange={(next) => {
                setPane(next);
                scroll.current?.scrollTo({ top: 0, behavior: "instant" });
              }} items={[
                { value: "impressions", label: t("Personal impressions") },
                { value: "guidelines", label: t("Collaboration guidelines") },
              ]} />
            </div>
            <div className="profile-impressions profile-section" hidden={pane !== "impressions"}>
            <section className="profile-synthesis-card" aria-label={t("Cross-AI profile")}>
              <div className="profile-section-head">
                <div>
                  <h2>{t("Cross-AI profile")}</h2>
                  <p>{t("A grounded portrait built from your actual sessions and confirmed preferences.")}</p>
                </div>
                <div className="profile-section-controls">
                  {!editingSummary && (
                    <button type="button" className="text-button" onClick={() => {
                      setSummaryDraft(insights.synthesis_summary || displayedSummary);
                      setEditingSummary(true);
                    }}>
                      {t("Edit summary")}
                    </button>
                  )}
                  {data?.personal_context && (
                    <button type="button" className="secondary-button" aria-expanded={showRawContext}
                      aria-controls={showRawContext ? "profile-context-editor" : undefined}
                      onClick={() => setShowRawContext((open) => !open)}>
                      {t(showRawContext ? "Close profile editor" : "Edit profile and guidelines")}
                    </button>
                  )}
                </div>
              </div>
              {editingSummary ? (
                <form
                  className="profile-inline-form"
                  onSubmit={async (e) => {
                    e.preventDefault();
                    await persistInsights({ synthesis_summary: summaryDraft }, t("Profile updated and synced."));
                    setEditingSummary(false);
                  }}
                >
                  <textarea
                    rows={3}
                    maxLength={1000}
                    value={summaryDraft}
                    onChange={(e) => setSummaryDraft(e.target.value)}
                  />
                  <div className="profile-inline-actions">
                    <button type="button" className="text-button" onClick={() => setEditingSummary(false)}>
                      {t("Cancel")}
                    </button>
                    <button type="submit" className="primary-button" disabled={saving}>
                      {t("Save")}
                    </button>
                  </div>
                </form>
              ) : (
                <p className="profile-synthesis-text">
                  {displayedSummary || t("No conversations indexed yet. Connect a Harness directory or add notes to see your profile.")}
                </p>
              )}
              {displayedTags.length > 0 && (
                <div className="profile-tag-row">
                  {displayedTags.map((tag) => (
                    <span className="profile-tag" key={tag}>
                      {tag}
                    </span>
                  ))}
                </div>
              )}
            </section>

            {showRawContext && data?.personal_context && (
              <PersonalContextEditor initial={data.personal_context} limit={data.personal_context_limit}
                onSaved={(personal_context) => setData((current) => ({ ...current, personal_context }))} />
            )}

            <section className="profile-section">
              <div className="profile-section-head">
                <h2>{t("Impressions across AIs")}</h2>
              </div>
              {corpus.agents.length === 0 ? (
                <div className="profile-empty-card">
                  <p>{t("No AI sessions indexed yet. Configure your Harness directories in Personal settings.")}</p>
                  <button type="button" className="secondary-button" onClick={() => onOpenSettings?.("sources")}>
                    {t("Harness directories")}
                  </button>
                </div>
              ) : (
                <div className="agent-impression-list">
                  {corpus.agents.map((agent, index) => (
                    <AgentImpressionRow key={agent.agent} agent={agent} impression={impressionMap.get(agent.agent)}
                      color={agentColor(index)} onOpenSource={onOpenSource} t={t} />
                  ))}
                </div>
              )}
            </section>
            </div>

            <section className="profile-section profile-guidelines" hidden={pane !== "guidelines"}>
              <div className="profile-section-head">
                <div>
                  <h2>{t("General collaboration guidelines")}</h2>
                  <p>{t("Durable rules synced automatically to every connected AI via memory_profile.")}</p>
                </div>
                <div className="profile-section-controls">
                  <button type="button" className="secondary-button" onClick={() => setAddingRule((v) => !v)}>
                    <Plus size={15} />
                    <span>{t("Add guideline")}</span>
                  </button>
                </div>
              </div>

              {importablePreferences.length > 0 && (
                <div className="profile-banner">
                  <span>
                    {t("Found {0} saved preferences in your memory library ready to import.", [
                      importablePreferences.length,
                    ])}
                  </span>
                  <button type="button" className="text-button" disabled={saving} onClick={importPreferences}>
                    {t("Import into guidelines")}
                  </button>
                </div>
              )}

              {/* Pending Suggestions Inbox */}
              {(insights.suggestions || []).length > 0 && (
                <div className="suggestions-tray">
                  <div className="suggestions-tray-head">
                    <div>
                      <strong>{t("Suggested guidelines awaiting confirmation ({0})", [insights.suggestions.length])}</strong>
                      <p>{t("Extracted from repeated habits across your sessions. Nothing takes effect until you adopt it.")}</p>
                    </div>
                    <button type="button" className="primary-button" disabled={saving} onClick={adoptAllSuggestions}>
                      {t("Adopt all & sync")}
                    </button>
                  </div>
                  <div className="guideline-list">
                    {insights.suggestions.map((item) => (
                      <article className="guideline-card suggestion" key={item.id}>
                        <div className="guideline-main">
                          <div className="guideline-badges">
                            <span className={`severity-pill ${item.severity}`}>
                              {item.severity === "must" ? t("MUST") : t("PREFER")}
                            </span>
                            <span className="category-pill">{categoryLabel(item.category, t)}</span>
                            {item.source_agents?.map((a) => (
                              <span className="source-pill" key={a}>
                                {agentLabel(a)}
                              </span>
                            ))}
                          </div>
                          <h3>{item.title}</h3>
                          <p>{item.rule}</p>
                          <GuidelineEvidence item={item} onOpenSource={onOpenSource} />
                        </div>
                        <div className="guideline-actions">
                          <button type="button" className="primary-button" disabled={saving} onClick={() => adoptSuggestion(item)}>
                            <Check size={14} />
                            <span>{t("Adopt")}</span>
                          </button>
                          <button type="button" className="text-button" disabled={saving} onClick={() => dismissSuggestion(item)}>
                            <X size={14} />
                            <span>{t("Dismiss")}</span>
                          </button>
                        </div>
                      </article>
                    ))}
                  </div>
                </div>
              )}

              {/* Category Filter Tabs */}
              <div className="profile-filter-bar" role="tablist" aria-label={t("Guideline categories")}>
                {CATEGORIES.map(([key, label]) => (
                  <button
                    key={key}
                    type="button"
                    role="tab"
                    aria-selected={category === key}
                    className={category === key ? "filter-chip active" : "filter-chip"}
                    onClick={() => setCategory(key)}
                  >
                    {t(label)}
                  </button>
                ))}
              </div>

              {addingRule && (
                <form className="guideline-editor-card" onSubmit={saveNewRule}>
                  <div className="guideline-editor-row">
                    <select
                      value={newRule.category}
                      onChange={(e) => setNewRule({ ...newRule, category: e.target.value })}
                    >
                      {CATEGORIES.filter(([k]) => k !== "all").map(([k, l]) => (
                        <option value={k} key={k}>
                          {t(l)}
                        </option>
                      ))}
                    </select>
                    <select
                      value={newRule.severity}
                      onChange={(e) => setNewRule({ ...newRule, severity: e.target.value })}
                    >
                      <option value="must">{t("Hard guardrail (MUST)")}</option>
                      <option value="prefer">{t("Collaboration preference (PREFER)")}</option>
                    </select>
                    <input
                      placeholder={t("Short title (e.g. Never compile on prod)")}
                      maxLength={80}
                      value={newRule.title}
                      onChange={(e) => setNewRule({ ...newRule, title: e.target.value })}
                    />
                  </div>
                  <textarea
                    rows={2}
                    maxLength={360}
                    required
                    placeholder={t("Write a clear rule that any AI assistant can follow directly…")}
                    value={newRule.rule}
                    onChange={(e) => setNewRule({ ...newRule, rule: e.target.value })}
                  />
                  <div className="profile-inline-actions">
                    <button type="button" className="text-button" onClick={() => setAddingRule(false)}>
                      {t("Cancel")}
                    </button>
                    <button type="submit" className="primary-button" disabled={saving}>
                      {t("Save guideline")}
                    </button>
                  </div>
                </form>
              )}

              {filteredGuidelines.length === 0 ? (
                <div className="profile-empty-card">
                  <p>
                    {(insights.guidelines || []).length === 0
                      ? t("No collaboration guidelines saved yet. Generate suggestions from your history or add one manually.")
                      : t("No guidelines in this category.")}
                  </p>
                </div>
              ) : (
                <div className="guideline-list">
                  {filteredGuidelines.map((item) =>
                    editingRuleId === item.id ? (
                      <form className="guideline-editor-card" key={item.id} onSubmit={saveEditedRule}>
                        <div className="guideline-editor-row">
                          <select
                            value={editRuleDraft.category}
                            onChange={(e) => setEditRuleDraft({ ...editRuleDraft, category: e.target.value })}
                          >
                            {CATEGORIES.filter(([k]) => k !== "all").map(([k, l]) => (
                              <option value={k} key={k}>
                                {t(l)}
                              </option>
                            ))}
                          </select>
                          <select
                            value={editRuleDraft.severity}
                            onChange={(e) => setEditRuleDraft({ ...editRuleDraft, severity: e.target.value })}
                          >
                            <option value="must">{t("Hard guardrail (MUST)")}</option>
                            <option value="prefer">{t("Collaboration preference (PREFER)")}</option>
                          </select>
                          <input
                            maxLength={80}
                            value={editRuleDraft.title}
                            onChange={(e) => setEditRuleDraft({ ...editRuleDraft, title: e.target.value })}
                          />
                        </div>
                        <textarea
                          rows={2}
                          maxLength={360}
                          required
                          value={editRuleDraft.rule}
                          onChange={(e) => setEditRuleDraft({ ...editRuleDraft, rule: e.target.value })}
                        />
                        <div className="profile-inline-actions">
                          <button type="button" className="text-button" onClick={() => setEditingRuleId(null)}>
                            {t("Cancel")}
                          </button>
                          <button type="submit" className="primary-button" disabled={saving}>
                            {t("Save")}
                          </button>
                        </div>
                      </form>
                    ) : (
                      <article className={item.enabled ? "guideline-card" : "guideline-card disabled"} key={item.id}>
                        <div className="guideline-main">
                          <div className="guideline-badges">
                            <span className={`severity-pill ${item.severity}`}>
                              {item.severity === "must" ? t("MUST") : t("PREFER")}
                            </span>
                            <span className="category-pill">{categoryLabel(item.category, t)}</span>
                            {item.source_agents?.map((a) => (
                              <span className="source-pill" key={a}>
                                {agentLabel(a)}
                              </span>
                            ))}
                          </div>
                          <h3>{item.title}</h3>
                          <p>{item.rule}</p>
                          <GuidelineEvidence item={item} onOpenSource={onOpenSource} />
                        </div>
                        <div className="guideline-actions">
                          <button
                            type="button"
                            role="switch"
                            className="model-switch"
                            aria-checked={item.enabled}
                            onClick={() => toggleRule(item.id)}
                          >
                            <span>{t(item.enabled ? "Enabled" : "Disabled")}</span>
                            <i aria-hidden="true" />
                          </button>
                          <button
                            type="button"
                            className="text-button"
                            onClick={() => {
                              setEditingRuleId(item.id);
                              setEditRuleDraft({
                                category: item.category,
                                severity: item.severity,
                                title: item.title,
                                rule: item.rule,
                              });
                            }}
                          >
                            {t("Edit")}
                          </button>
                          <button type="button" className="text-button content-danger" onClick={() => deleteRule(item.id)}>
                            {t("Delete")}
                          </button>
                        </div>
                      </article>
                    )
                  )}
                </div>
              )}

            </section>
          </div>
        )}
      </div>
    </div>
  );
}
