import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ExportIcon } from "@phosphor-icons/react/dist/csr/Export";
import { TrashIcon } from "@phosphor-icons/react/dist/csr/Trash";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, Check, ChevronDown, Copy, NotePencil, Plus, Settings2, Sparkles, Square } from "../icons.js";
import { cleanText, memoryLabel } from "./memoryText.js";
import PersonalContextEditor from "./PersonalContextEditor.jsx";
import { ProfileSummaryEditor } from "./ProfileEditorDialog.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

import HarnessIcon from "./HarnessIcon.jsx";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import { harnessBrand } from "./harnessBrands.js";
import "./profileStudio.css";

const ProfileShareCard = lazy(() => import("./ProfileShareCard.jsx"));

const CATEGORIES = [
  ["all", "All"],
  ["communication", "Communication"],
  ["engineering", "Engineering"],
  ["safety", "Safety & Guardrails"],
  ["delivery", "Docs & Delivery"],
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
  return harnessBrand(agent).label;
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

function AgentImpressionRow({ agent, impression, quote, evidenceOpen, onEvidenceChange, onOpenSource, t, language }) {
  const summary = cleanText(impression.summary);
  const tags = (impression.traits || []).slice(0, 4);
  const topics = impression.topics || [];
  const sources = (impression.evidence_sessions || []).map((source) => ({
    sessionId: source.session_id,
    turnIndex: source.turn_index,
    label: readableSourceTitle(source.label) || t("View conversation"),
    quote: cleanText(source.quote),
  }));
  const format = new Intl.NumberFormat(language);
  const brand = harnessBrand(agent.agent);
  return (
    <details className="persona-card persona-ai-card" open={evidenceOpen}
      style={{ "--deck-brand": brand.ink, "--deck-brand-dark": brand.darkInk }}>
      <summary onClick={(event) => {
        event.preventDefault();
        onEvidenceChange(!evidenceOpen);
      }}>
        <span className="persona-ai-identity">
          <HarnessIcon agent={agent.agent} size={36} />
          <strong>{agentLabel(agent.agent)}</strong>
          <span className="persona-ai-disclose">
            <span className="persona-ai-expand">{t("Show evidence")}</span>
            <span className="persona-ai-collapse">{t("Hide evidence")}</span>
            <ChevronDown className="persona-disclosure" size={17} weight="bold" aria-hidden="true" />
          </span>
        </span>
        <span className="persona-ai-numbers">
          <span>{t("{0} sessions", [format.format(agent.session_count || 0)])}</span>
          <span>{t("{0} memories", [format.format(agent.memory_count || 0)])}</span>
        </span>
        <span className="persona-ai-quote">
          <span aria-hidden="true" className="persona-quotation">“</span><span>{quote}</span>
        </span>
      </summary>
      <div className="persona-ai-details">
        {summary && normalizeText(summary) !== normalizeText(quote) && <p className="agent-summary">{summary}</p>}
        {tags.length > 0 && <div className="profile-tag-row">
          {tags.map((tag) => <span className="profile-tag" key={tag}>{tag}</span>)}
        </div>}
        {topics.length > 0 && <section className="agent-topics" aria-label={t("Recurring topics")}>
          <h3>{t("Recurring topics")}</h3>
          <ul className="agent-topic-list">
            {topics.map((topic) => <li key={topic.title} className="agent-topic">
              <strong>{topic.title}</strong>
              <div className="agent-topic-sources">
                {(topic.sources || []).map((source, index) => (
                  <button type="button" key={source.session_id + ":" + (source.turn_index ?? index)} className="agent-topic-source"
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
          {sources.map(({ sessionId, turnIndex, label, quote: excerpt }) => <li key={sessionId + ":" + (turnIndex ?? "")}>
            <ProfileSourceLink title={label} onClick={() => onOpenSource?.({ sessionId, turnIndex })} />
            {excerpt && <p>“{excerpt}”</p>}
          </li>)}
        </ul>}
      </div>
    </details>
  );
}

const INSUFFICIENT_IMPRESSION = /样本(?:过少|不足|太少|几乎无|有限)|证据不足|暂无有效|缺乏有效|not enough (?:data|evidence|samples)|insufficient (?:data|evidence|samples)|too few (?:samples|sessions)|no (?:meaningful|usable|substantive) (?:data|evidence|content)/iu;

function profileReviews(agents, impressions) {
  const byAgent = new Map(impressions.map((item) => [item.agent, item]));
  const reviews = [];
  const remaining = [];
  for (const agent of agents) {
    const impression = byAgent.get(agent.agent);
    const headline = cleanText(impression?.headline);
    const summary = cleanText(impression?.summary);
    const evidenced = impression?.evidence_sessions?.length || agent.memory_count > 0;
    const valid = [headline, summary].find((text) =>
      text && /[\p{L}\p{N}]{2}/u.test(text) && !INSUFFICIENT_IMPRESSION.test(text),
    );
    if (valid && evidenced) {
      reviews.push({ agent, impression, quote: valid });
    } else {
      remaining.push(agent);
    }
  }
  return { reviews, remaining };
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

function normalizeText(value) {
  return (value || "").replace(/[\s,，。.:：;；!！]/g, "").toLowerCase();
}

function GuidelineEvidence({ item, onOpenSource }) {
  const { t } = useT();
  const quote = cleanText(item.evidence_quote);
  const distinctQuote = quote && normalizeText(quote) !== normalizeText(item.rule);
  if (!distinctQuote && !item.evidence_session_id) return null;
  return (
    <div className="persona-rule-evidence">
      {item.evidence_session_id && (
        <button type="button" className="persona-evidence-action"
          onClick={() => onOpenSource?.({ sessionId: item.evidence_session_id })}>
          {t("Trace source")}<ArrowUpRight size={13} aria-hidden="true" />
        </button>
      )}
      {distinctQuote && <details className="persona-evidence-quote">
        <summary>{t("Source excerpt")}</summary>
        <p>“{quote}”</p>
      </details>}
    </div>
  );
}

function GuidelineCard({ item, index, onOpenSource, children, t }) {
  const sourceAgents = item.source_agents || [];
  return (
    <article className="persona-card persona-rule-card" data-severity={item.severity}
      data-state={index == null ? "suggestion" : item.enabled ? "enabled" : "disabled"}>
      <div className="persona-rule-meta">
        {index != null && <span className="persona-rule-number">{String(index + 1).padStart(2, "0")}</span>}
        <span className="persona-severity">{t(item.severity === "must" ? "Guardrail" : "Preference")}</span>
        <span className="persona-rule-category">{categoryLabel(item.category, t)}</span>
      </div>
      <div className="persona-rule-copy">
        <h3>{item.title || item.rule}</h3>
        {item.title && normalizeText(item.title) !== normalizeText(item.rule) && <p>{item.rule}</p>}
      </div>
      <div className="persona-rule-footer">
        <div className="persona-rule-sources">
          {sourceAgents.slice(0, 3).map((agent) => <span className="persona-source-pill" key={agent}>
            <HarnessIcon agent={agent} size={19} />
            <span>{agentLabel(agent)}</span>
          </span>)}
          {sourceAgents.length > 3 && <span className="persona-source-more" title={sourceAgents.slice(3).map(agentLabel).join(", ")}>
            +{sourceAgents.length - 3}
          </span>}
        </div>
        <GuidelineEvidence item={item} onOpenSource={onOpenSource} />
      </div>
      <div className="persona-rule-actions">{children}</div>
    </article>
  );
}

function GuidelineEditor({ draft, onChange, onSubmit, onCancel, saving, label, t }) {
  return (
    <form className="guideline-editor-card persona-card" onSubmit={onSubmit}>
      <div className="guideline-editor-row">
        <select aria-label={t("Guideline categories")} value={draft.category}
          onChange={(event) => onChange({ ...draft, category: event.target.value })}>
          {CATEGORIES.slice(1).map(([key, title]) => <option value={key} key={key}>{t(title)}</option>)}
        </select>
        <select aria-label={t("Guideline type")} value={draft.severity}
          onChange={(event) => onChange({ ...draft, severity: event.target.value })}>
          <option value="must">{t("Hard guardrail (MUST)")}</option>
          <option value="prefer">{t("Collaboration preference (PREFER)")}</option>
        </select>
        <input aria-label={t("Guideline title")} maxLength={80} value={draft.title}
          placeholder={t("Short title (e.g. Never compile on prod)")}
          onChange={(event) => onChange({ ...draft, title: event.target.value })} />
      </div>
      <textarea rows={3} maxLength={360} required value={draft.rule} aria-label={t("Guideline text")}
        placeholder={t("Write a clear rule that any AI assistant can follow directly…")}
        onChange={(event) => onChange({ ...draft, rule: event.target.value })} />
      <div className="profile-inline-actions">
        <button type="button" className="text-button" onClick={onCancel}>{t("Cancel")}</button>
        <button type="submit" className="primary-button" disabled={saving}>{t(label)}</button>
      </div>
    </form>
  );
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

export default function ProfileStudio({ active, onOpenSource, onOpenSettings }) {
  const { t, language } = useT();
  const scroll = useRef(null);
  const shareTrigger = useRef(null);
  const [shareOpen, setShareOpen] = useState(false);
  const [data, setData] = useState(null);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [copiedMd, setCopiedMd] = useState(false);
  const [pane, setPane] = useState("impressions");
  const [evidenceOpen, setEvidenceOpen] = useState(false);
  const [category, setCategory] = useState("all");
  const [editor, setEditor] = useState(null);
  const summaryTrigger = useRef(null);
  const contextTrigger = useRef(null);
  const [addingRule, setAddingRule] = useState(false);
  const [newRule, setNewRule] = useState({ category: "communication", severity: "prefer", title: "", rule: "" });
  const [editingRuleId, setEditingRuleId] = useState(null);
  const [editRuleDraft, setEditRuleDraft] = useState({ category: "communication", severity: "prefer", title: "", rule: "" });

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
  const [generationStartError, setGenerationStartError] = useState("");
  const estimateTrigger = useRef(null);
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

  const { reviews, remaining } = useMemo(
    () => profileReviews(corpus.agents, insights.agent_impressions || []),
    [corpus.agents, insights.agent_impressions],
  );
  const displayedSummary = cleanText(insights.synthesis_summary || data?.personal_context?.profile);
  const [identity, ...displayedTags] = Array.from(new Set(
    (insights.identity_tags || []).map(cleanText).filter(Boolean)
  )).slice(0, 7);

  const importablePreferences = useMemo(() => {
    const existing = new Set(
      [...(insights.guidelines || []), ...(insights.suggestions || [])].flatMap((g) => [
        normalizeText(g.rule),
        normalizeText(g.title),
      ])
    );
    return (corpus.confirmed_preferences || []).filter((pref) => !existing.has(normalizeText(pref.value)));
  }, [corpus.confirmed_preferences, insights.guidelines, insights.suggestions]);

  const persistInsights = async (patch, message, reportError = setError) => {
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
      return true;
    } catch (cause) {
      reportError(cause.message || t("Could not save changes."));
      return false;
    } finally {
      setSaving(false);
    }
  };

  const startGenerate = async (budget) => {
    setStartingGeneration(true);
    setGenerationStartError("");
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
      setGenerationStartError(cause.message || t("Could not start generation."));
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
    return all.filter((g) => category === "all" || g.category === category)
      .sort((a, b) => Number(b.enabled) - Number(a.enabled));
  }, [insights.guidelines, category]);

  const activeCount = (insights.guidelines || []).filter((g) => g.enabled).length;
  const number = new Intl.NumberFormat(language);
  const metrics = [
    { value: number.format(corpus.agents.length), label: t("Connected AIs") },
    { value: number.format(corpus.total_sessions), label: t("Conversations") },
    { value: number.format(corpus.total_memories), label: t("Memories") },
  ];
  const title = identity || t("Cross-AI profile");
  const updated = insights.generated_at
    ? new Intl.DateTimeFormat(language, { year: "numeric", month: "short", day: "numeric" })
      .format(new Date(insights.generated_at * 1000))
    : "";

  const exportData = shareOpen ? {
    title, summary: displayedSummary, generated: updated, metrics, traits: displayedTags,
    reviews: reviews.map(({ agent, quote }) => ({ agent: agent.agent, quote })),
    agents: corpus.agents.map(({ agent }) => agent),
    ruleCount: activeCount,
    rules: (insights.guidelines || []).filter((rule) => rule.enabled)
      .sort((a, b) => Number(b.severity === "must") - Number(a.severity === "must")),
  } : null;

  return (
    <div className="profile-studio-scroll" ref={scroll}>
      <div className="profile-studio">
        <header className="profile-hero">
          <h1>{t("How every AI sees you")}</h1>
          <div className="profile-hero-actions">
            {pane === "guidelines" && <button type="button" className="secondary-button" onClick={copyMarkdown}>
              {copiedMd ? <Check size={15} /> : <Copy size={15} />}
              {copiedMd ? t("Copied") : t("Copy AGENTS.md")}
            </button>}
            <button ref={shareTrigger} type="button" className="secondary-button persona-share-launch"
              disabled={loading || (!corpus.agents.length && !displayedSummary && !activeCount)}
              onClick={() => setShareOpen(true)}>
              <ExportIcon size={16} />{t("Export PNG card")}
            </button>
          </div>
        </header>

        {running && data?.progress && <ResearchProgress progress={data.progress} t={t} />}
        <ModelUsage usage={data?.progress?.usage} />

        {error && <p role="alert" className="error-banner">{error}</p>}
        {notice && <p role="status" className="profile-notice">{notice}</p>}
        {generationMessage && <p role={generationOutcome === "failed" ? "alert" : "status"}
          className={generationOutcome === "failed" ? "error-banner" : "profile-notice"}>{generationMessage}</p>}

        {loading ? <div className="profile-loading">{t("Loading AI impressions…")}</div> : (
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
            {pane === "impressions" && <div className="profile-impressions profile-section">
              <section className="persona-card persona-main-card" aria-label={t("Cross-AI profile")}>
                <header className="persona-card-header">
                  <div className="persona-card-meta">
                    <span className="persona-eyebrow">{t("Cross-AI persona")}</span>
                    <span className="persona-meta-count">{t("{0} connected AIs", [metrics[0].value])}</span>
                    {updated && <time dateTime={new Date(insights.generated_at * 1000).toISOString()}>
                      {t("Updated {0}", [updated])}
                    </time>}
                  </div>
                  <div className="persona-card-controls">
                    {running ? <button type="button" className="persona-icon-button"
                      aria-label={t("Stop")} title={t("Stop")} onClick={stopGenerate}><Square size={16} /></button> :
                      <button ref={estimateTrigger} type="button" className="persona-icon-button persona-generate"
                        disabled={startingGeneration || !data?.model_ready || (!corpus.agents.length && !corpus.confirmed_preferences.length)}
                        aria-haspopup="dialog"
                        aria-label={t(insights.generated_at ? "Refresh impressions" : "Generate AI impressions")}
                        title={t(insights.generated_at ? "Refresh impressions" : "Generate AI impressions")}
                        onClick={() => { setGenerationStartError(""); setReviewGeneration(true); }}>
                        <Sparkles size={16} />
                        {!insights.generated_at && <span>{t("Generate AI impressions")}</span>}
                      </button>}
                    <button ref={summaryTrigger} type="button" className="persona-icon-button"
                      aria-label={t("Edit summary")} title={t("Edit summary")} aria-haspopup="dialog"
                      onClick={() => setEditor("summary")}><NotePencil size={16} /></button>
                    {data?.personal_context && <button ref={contextTrigger} type="button" className="persona-icon-button"
                      aria-label={t("Edit profile and guidelines")} title={t("Edit profile and guidelines")}
                      aria-haspopup="dialog" onClick={() => setEditor("context")}><Settings2 size={16} /></button>}
                  </div>
                </header>

                <div className="persona-main-body">
                  <div className="persona-main-text">
                    <h2>{title}</h2>
                    <p className="persona-main-summary" title={displayedSummary || undefined}>
                      {displayedSummary || t("Generate an impression to build your profile from your conversations.")}
                    </p>
                    {displayedTags.length > 0 && <div className="profile-tag-row">
                      {displayedTags.map((tag) => <span className="profile-tag" key={tag}>{tag}</span>)}
                    </div>}
                  </div>
                  <dl className="persona-metrics">
                    {metrics.map(({ value, label }) => <div key={label}>
                      <dt>{label}</dt><dd>{value}</dd>
                    </div>)}
                  </dl>
                </div>

                {corpus.agents.length > 0 && <footer className="persona-signers" aria-label={t("Connected AIs")}>
                  <span>{t("Across your AI tools")}</span>
                  <div>{corpus.agents.map((agent) => <HarnessIcon key={agent.agent} agent={agent.agent} named size={26} />)}</div>
                </footer>}
              </section>

              {data && !data.model_ready && <aside className="persona-model-note">
                <span>{t("A language model is needed to generate new impressions.")}</span>
                <button type="button" className="text-button" onClick={() => onOpenSettings?.("models")}>{t("Configure model")}</button>
                <button type="button" className="text-button" onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(t("Use Amem MCP to read my existing profile and search past conversations. Review any suggested changes with me before updating the profile or guidelines."));
                    setNotice(t("Copied"));
                  } catch { setError(t("Could not copy")); }
                }}>{t("Copy prompt for my agent")}</button>
              </aside>}

              <section className="profile-section persona-review-section">
                <header className="persona-section-title">
                  <h2>{t("Impressions across AIs")}</h2>
                  {reviews.length > 0 && <span>{t("{0} impressions", [number.format(reviews.length)])}</span>}
                </header>
                {reviews.length > 0 ? (
                  <ProfileCardDeck label={t("Impressions across AIs")}>
                    {reviews.map(({ agent, impression, quote }) => (
                      <AgentImpressionRow key={agent.agent} agent={agent} impression={impression} quote={quote}
                        evidenceOpen={evidenceOpen} onEvidenceChange={setEvidenceOpen} onOpenSource={onOpenSource}
                        t={t} language={language} />
                    ))}
                  </ProfileCardDeck>
                ) : (
                  <div className="persona-card profile-empty-card">
                    <p>{corpus.agents.length ? t("No AI impressions yet") : t("No AI sessions indexed yet. Configure your Harness directories in Personal settings.")}</p>
                    {!corpus.agents.length && <button type="button" className="secondary-button"
                      onClick={() => onOpenSettings?.("sources")}>{t("Harness directories")}</button>}
                  </div>
                )}

                {remaining.length > 0 && <details className="persona-remaining">
                  <summary><span>{t("Other connected AIs with limited evidence ({0})", [number.format(remaining.length)])}</span>
                    <ChevronDown className="persona-disclosure" size={15} aria-hidden="true" />
                  </summary>
                  <ul>
                    {remaining.map((agent) => <li key={agent.agent}>
                      <HarnessIcon agent={agent.agent} size={24} />
                      <span>{agentLabel(agent.agent)}</span>
                      <small>{t("{0} sessions", [number.format(agent.session_count || 0)])}</small>
                    </li>)}
                  </ul>
                </details>}
              </section>
            </div>}

            {pane === "guidelines" && <section className="profile-section profile-guidelines">
              <header className="persona-section-title persona-charter-heading">
                <h2>{t("My AI collaboration charter")}</h2>
                <button type="button" className="secondary-button" onClick={() => setAddingRule((open) => !open)}>
                  <Plus size={15} />{t("Add guideline")}
                </button>
              </header>

              {importablePreferences.length > 0 && <aside className="persona-model-note">
                <span>{t("Found {0} saved preferences in your memory library ready to import.", [importablePreferences.length])}</span>
                <button type="button" className="text-button" disabled={saving} onClick={importPreferences}>{t("Import into guidelines")}</button>
              </aside>}

              {(insights.suggestions || []).length > 0 && <section className="persona-suggestions">
                <header className="persona-section-title">
                  <h3>{t("To review ({0})", [insights.suggestions.length])}</h3>
                  <button type="button" className="text-button" disabled={saving} onClick={adoptAllSuggestions}>{t("Adopt all & sync")}</button>
                </header>
                <ProfileCardDeck label={t("To review ({0})", [insights.suggestions.length])} compact>
                  {insights.suggestions.map((item) => <GuidelineCard item={item} key={item.id} t={t} onOpenSource={onOpenSource}>
                    <button type="button" className="secondary-button" disabled={saving} onClick={() => adoptSuggestion(item)}>
                      <Check size={14} />{t("Adopt")}
                    </button>
                    <button type="button" className="text-button" disabled={saving} onClick={() => dismissSuggestion(item)}>
                      {t("Dismiss")}
                    </button>
                  </GuidelineCard>)}
                </ProfileCardDeck>
              </section>}

              <div className="persona-section-title persona-rules-heading">
                <h3>{t("Saved guidelines")}</h3>
                <span>{t("{0} active guidelines", [activeCount])}</span>
              </div>
              <div className="profile-filter-bar" role="group" aria-label={t("Guideline categories")}>
                {CATEGORIES.map(([key, label]) => (
                  <button key={key} type="button" aria-pressed={category === key}
                    className={category === key ? "filter-chip active" : "filter-chip"}
                    onClick={() => setCategory(key)}>{t(label)}</button>
                ))}
              </div>

              {addingRule && <GuidelineEditor draft={newRule} onChange={setNewRule} onSubmit={saveNewRule}
                onCancel={() => setAddingRule(false)} saving={saving} label="Save guideline" t={t} />}

              {filteredGuidelines.length === 0 ? <div className="persona-card profile-empty-card">
                <p>{(insights.guidelines || []).length
                  ? t("No guidelines in this category.")
                  : t("No collaboration guidelines saved yet. Generate suggestions from your history or add one manually.")}</p>
              </div> : <ProfileCardDeck key={category} label={t("Saved guidelines")}>
                {filteredGuidelines.map((item, index) => editingRuleId === item.id ? (
                  <GuidelineEditor key={item.id} draft={editRuleDraft} onChange={setEditRuleDraft}
                    onSubmit={saveEditedRule} onCancel={() => setEditingRuleId(null)} saving={saving} label="Save" t={t} />
                ) : (
                  <GuidelineCard key={item.id} item={item} index={index} t={t} onOpenSource={onOpenSource}>
                    <button type="button" role="switch" className="model-switch" aria-checked={item.enabled}
                      disabled={saving} onClick={() => toggleRule(item.id)}>
                      <span>{t(item.enabled ? "Enabled" : "Disabled")}</span><i aria-hidden="true" />
                    </button>
                    <span className="persona-rule-tools">
                      <button type="button" className="persona-icon-button" title={t("Edit")} aria-label={t("Edit")}
                        disabled={saving} onClick={() => {
                          setEditingRuleId(item.id);
                          setEditRuleDraft({ category: item.category, severity: item.severity, title: item.title, rule: item.rule });
                        }}><NotePencil size={16} /></button>
                      <button type="button" className="persona-icon-button content-danger" title={t("Delete")} aria-label={t("Delete")}
                        disabled={saving} onClick={() => deleteRule(item.id)}><TrashIcon size={16} /></button>
                    </span>
                  </GuidelineCard>
                ))}
              </ProfileCardDeck>}
            </section>}
          </div>
        )}
      </div>
      {active && reviewGeneration && !running && <ModelTaskReview endpoint="/v1/personal/insights/generate"
        options={{ language }} busy={startingGeneration} onStart={startGenerate} startError={generationStartError}
        dialogTrigger={estimateTrigger} onCancel={() => setReviewGeneration(false)} startLabel={t("Generate AI impressions")} />}
      {active && editor === "summary" && <ProfileSummaryEditor initial={displayedSummary} saving={saving}
        triggerRef={summaryTrigger} onClose={() => setEditor(null)}
        onSave={(summary, reportError) => persistInsights({ synthesis_summary: summary },
          t("Profile updated and synced."), reportError)} />}
      {active && editor === "context" && data?.personal_context && <PersonalContextEditor
        initial={data.personal_context} limit={data.personal_context_limit} triggerRef={contextTrigger}
        onClose={() => setEditor(null)} onSaved={(personal_context) => {
          setData((current) => ({ ...current, personal_context }));
          setNotice(t("Profile and guidelines saved."));
        }} />}
      {active && shareOpen && <Suspense fallback={null}>
        <ProfileShareCard data={exportData} initialMode={pane} triggerRef={shareTrigger} onClose={() => setShareOpen(false)} />
      </Suspense>}
    </div>
  );
}
