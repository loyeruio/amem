import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ShareNetworkIcon } from "@phosphor-icons/react/dist/csr/ShareNetwork";
import { TrashIcon } from "@phosphor-icons/react/dist/csr/Trash";
import { daemonRequest, streamDaemonEvents } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, Check, ChevronDown, Copy, NotePencil, Plus, Settings2, Sparkles, Square } from "../icons.js";
import { cleanText, memoryLabel } from "./memoryText.js";
import PersonalContextEditor from "./PersonalContextEditor.jsx";
import { ProfileSummaryEditor } from "./ProfileEditorDialog.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import OptionMenu from "./OptionMenu.jsx";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

import HarnessIcon from "./HarnessIcon.jsx";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import { harnessBrand } from "./harnessBrands.js";
import "./profileStudio.css";
import { exportReviews, publicRules } from "./profileShareData.js";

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
  const stripped = cleanText(value)
    .replace(/<system-reminder\b[^>]*>[\s\S]*?(?:<\/system-reminder>|$)/giu, " ")
    .replace(/<\/?user_query\b[^>]*>/giu, " ")
    .replace(/(?:#+\s*)?Browser comments\s*:?/giu, " ")
    .replace(/##+\s*User Comment\s*:?/giu, " ")
    .replace(/\s+/gu, " ")
    .trim();
  const trimmed = stripped.replace(/[·\-—\s]+$/u, "").trim();
  const [text] = trimmed.split(/ · (?=<)/u, 1);
  if (!/[\p{L}\p{N}]/u.test(text) || /^(?:[<{]|\[\s*[{"]|\x60{3})/u.test(text)) return "";
  return memoryLabel(text.replace(/[·\-—\s]+$/u, "").trim());
}

function ProfileSourceLink({ title, onClick }) {
  return <button type="button" className="agent-evidence-link" title={title} onClick={onClick}>
    <span>{title}</span>
    <ArrowUpRight size={13} aria-hidden="true" />
  </button>;
}

function SignatureQuoteWheel({ quotes, activeIndex, direction, onStep, onSelect, t }) {
  const boxRef = useRef(null);
  const wheelState = useRef({ last: 0, direction: 0, delta: 0, flipped: false });
  const count = quotes.length;
  const active = quotes[activeIndex];

  useEffect(() => {
    const element = boxRef.current;
    if (!element || count < 2) return;
    function handleWheel(event) {
      if (event.ctrlKey || event.metaKey || !event.cancelable) return;
      const raw = Math.abs(event.deltaY) >= Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
      const dir = Math.sign(raw);
      if (!dir) return;
      event.preventDefault();
      event.stopPropagation();
      const now = performance.now();
      const state = wheelState.current;
      if (now - state.last > 150 || dir !== state.direction) {
        Object.assign(state, { direction: dir, delta: 0, flipped: false });
      }
      state.last = now;
      if (state.flipped) return;
      state.delta += Math.abs(raw) * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 100 : 1);
      if (state.delta < 20) return;
      state.flipped = true;
      onStep(dir);
    }
    element.addEventListener("wheel", handleWheel, { passive: false });
    return () => element.removeEventListener("wheel", handleWheel);
  }, [count, onStep]);

  if (!active) return null;
  return (
    <figure ref={boxRef} className="persona-signature" data-interactive={count > 1 || undefined}
      tabIndex={count > 1 ? 0 : undefined}
      aria-label={count > 1 ? t("Quote {0} of {1}", [activeIndex + 1, count]) : undefined}
      onKeyDown={(event) => {
        if (count < 2) return;
        if (event.key === "ArrowUp" || event.key === "ArrowLeft") {
          event.preventDefault();
          onStep(-1);
        } else if (event.key === "ArrowDown" || event.key === "ArrowRight") {
          event.preventDefault();
          onStep(1);
        }
      }}>
      <blockquote key={`${activeIndex}:${active.quote}`} data-direction={count > 1 ? direction : undefined}>
        “{active.quote}”
      </blockquote>
      <figcaption>
        <span>{t("In your own words")}</span>
        {count > 1 && <span className="persona-signature-controls">
          {quotes.map((item, idx) => <button type="button" key={item.quote}
            className="persona-signature-dot"
            aria-current={idx === activeIndex ? "true" : undefined}
            aria-label={t("Quote {0} of {1}", [idx + 1, count])}
            title={item.quote}
            onClick={() => onSelect(idx)} />)}
        </span>}
      </figcaption>
    </figure>
  );
}

function ArchetypeMark({ archetype }) {
  return <span className="persona-archetype-mark">
    <span className="persona-archetype-code">{archetype.code}</span>
    <strong>{archetype.title}</strong>
  </span>;
}

function ArchetypeComparison({ reviews, t }) {
  const opinions = reviews.filter(({ impression }) => impression.mbti_archetype);
  const codes = new Set(opinions.map(({ impression }) => impression.mbti_archetype.code));
  if (codes.size < 2) return null;

  const label = t("Collaboration archetypes by AI");
  return <div className="persona-archetype-comparison">
    <span>{label}</span>
    <ul aria-label={label}>
      {opinions.map(({ agent, impression }) => <li key={agent.agent}>
        <HarnessIcon agent={agent.agent} size={19} />
        <span>{agentLabel(agent.agent)}</span>
        <span className="persona-archetype-code">{impression.mbti_archetype.code}</span>
      </li>)}
    </ul>
  </div>;
}

function useImpressionCopyMotion(text) {
  const copy = useRef(null);
  const previousText = useRef(text);
  useLayoutEffect(() => {
    const changed = previousText.current !== text;
    previousText.current = text;
    if (!changed || !copy.current || !window.matchMedia("(prefers-reduced-motion: no-preference)").matches) return;
    const animation = copy.current.animate([
      { opacity: 0.24, translate: "0 6px" },
      { opacity: 1, translate: "0 0" },
    ], { duration: 460, easing: "cubic-bezier(.22, .74, .28, 1)", id: "impression-copy-refresh" });
    return () => animation.cancel();
  }, [text]);
  return copy;
}

function AgentImpressionRow({ agent, impression, quote, submission, evidenceOpen, onEvidenceChange, onOpenSource, generation, t, language }) {
  const archetype = impression.mbti_archetype;
  const summary = cleanText(impression.summary);
  const headline = cleanText(impression.headline);
  const amemDraft = submission ? cleanText(impression.card_comment) : "";
  const publicCopy = useImpressionCopyMotion(quote || headline || summary);
  const draftCopy = useImpressionCopyMotion(amemDraft);
  const normalizedSummary = normalizeText(summary);
  const tags = (impression.traits || []).slice(0, 4);
  const topics = impression.topics || [];
  const sources = (impression.evidence_sessions || []).map((source) => ({
    sessionId: source.session_id,
    turnIndex: source.turn_index,
    label: readableSourceTitle(source.label) || cleanText(source.label) || t("View conversation"),
    quote: source.quote?.trim(),
  }));
  const format = new Intl.NumberFormat(language);
  const brand = harnessBrand(agent.agent);
  return (
    <div className="persona-ai-shell" data-can-regenerate={!!generation || undefined}>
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
          {submission ? <span className="persona-role-badge">{t("Submitted via MCP")}</span>
            : impression.role_badge && <span className="persona-role-badge">{impression.role_badge}</span>}
          {!submission && quote && <span>{t("Amem draft")}</span>}
          {agent.session_count != null && <span>{t("{0} sessions", [format.format(agent.session_count)])}</span>}
          {agent.memory_count != null && <span>{t("{0} memories", [format.format(agent.memory_count)])}</span>}
        </span>
        {quote ? <span ref={publicCopy} className="persona-ai-quote" aria-live="polite">
          <span aria-hidden="true" className="persona-quotation">“</span><span>{quote}</span>
        </span> : headline ? <span ref={publicCopy} className="persona-ai-quote" aria-live="polite">{headline}</span>
          : <span ref={publicCopy} className="persona-ai-private-label" aria-live="polite">{summary || t("Read this AI’s observations")}</span>}
      </summary>
      <div className="persona-ai-details">
        {submission && !submission.session_id && <p>{t("This Agent sent its impression directly without attaching a conversation.")}</p>}
        {submission?.session_id && <ProfileSourceLink title={t("Open the conversation behind this impression")}
          onClick={() => onOpenSource?.({ sessionId: submission.session_id, turnIndex: submission.turn_index })} />}
        {amemDraft && <div className="persona-generated-observation">
          <h3>{t("Amem draft")}</h3>
          <p ref={draftCopy} aria-live="polite">{amemDraft}</p>
        </div>}
        {archetype && <div>
          <ArchetypeMark archetype={archetype} />
          <p className="persona-archetype-reason">{archetype.reason}</p>
        </div>}
        {normalizedSummary && (quote || headline) && ![quote, archetype?.reason].some((text) => normalizeText(text) === normalizedSummary) &&
          <p className="agent-summary">{summary}</p>}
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
                    title={[source.label?.trim(), source.quote?.trim()].filter(Boolean).join(" · ")}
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
    {generation}
    </div>
  );
}

const INSUFFICIENT_IMPRESSION = /样本(?:过少|不足|太少|几乎无|有限)|证据不足|暂无有效|缺乏有效|not enough (?:data|evidence|samples)|insufficient (?:data|evidence|samples)|too few (?:samples|sessions)|no (?:meaningful|usable|substantive) (?:data|evidence|content)/iu;

function profileReviews(agents, impressions, submissions) {
  const byAgent = new Map(impressions.map((item) => [item.agent, item]));
  const allAgents = new Map(agents.map((agent) => [agent.agent, agent]));
  for (const agent of Object.keys(submissions)) {
    if (!allAgents.has(agent)) allAgents.set(agent, { agent });
  }
  const reviews = [];
  const remaining = [];
  for (const agent of allAgents.values()) {
    const impression = byAgent.get(agent.agent) || {};
    const submission = submissions[agent.agent];
    const headline = cleanText(impression?.headline);
    const summary = cleanText(impression?.summary);
    const evidenced = impression?.evidence_sessions?.length || agent.memory_count > 0;
    const valid = [headline, summary].find((text) =>
      text && /[\p{L}\p{N}]{2}/u.test(text) && !INSUFFICIENT_IMPRESSION.test(text),
    );
    if (submission || (valid && evidenced)) {
      reviews.push({ agent, impression, submission, quote: cleanText(submission?.comment || impression.card_comment) });
    } else {
      remaining.push(agent);
    }
  }
  reviews.sort((a, b) => Number(Boolean(b.submission)) - Number(Boolean(a.submission))
    || Number(Boolean(b.quote)) - Number(Boolean(a.quote)));
  return { reviews, remaining };
}

function researchActivityText(item, t) {
  if (item.kind === "model") return t("Pi is reviewing the available evidence");
  if (item.kind === "checkpoint") return t("Research draft saved");
  if (item.kind === "unavailable") return t("Source unavailable");
  const labels = RESEARCH_TOOLS[item.tool] || ["Reading Amem", "Read Amem"];
  const label = t(labels[item.kind === "reading" ? 0 : 1]);
  return item.query ? `${label} · ${item.query}` : label;
}

function ResearchRing({ percent = 0, running, done, spin }) {
  return <span className="profile-research-ring" data-running={running || undefined}
    data-spinning={spin || undefined} aria-hidden="true">
    <svg viewBox="0 0 24 24">
      <circle className="profile-research-track" cx="12" cy="12" r="9" />
      {(percent > 0 || spin) && <circle className="profile-research-arc" cx="12" cy="12" r="9" pathLength="100"
        strokeDasharray={spin ? "30 100" : percent + " 100"} />}
    </svg>
    {done && <Check size={11} />}
    {running && percent === 0 && !spin && <span />}
  </span>;
}

function ResearchProgress({ progress, message, onStop, t }) {
  const disclosure = useRef(null);
  useEffect(() => {
    const dismiss = (event) => {
      const element = disclosure.current;
      if (element?.open && !element.contains(event.target)) element.open = false;
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, []);
  const actions = progress.activity || [];
  const current = actions.findLast(item => item.stage === progress.stage);
  const stage = progress.stage?.startsWith("agent:")
    ? t("Analyzing {0}…", [agentLabel(progress.stage.slice(6))])
    : progress.stage === "synthesis"
      ? t("Synthesizing cross-AI impressions and guidelines…")
      : t("Preparing local session corpus…");
  const recent = actions.filter(item => ["read", "checkpoint"].includes(item.kind)).slice(-4).reverse();
  const done = progress.outcome === "completed";
  const sections = progress.stage === "synthesis" ? (progress.sections_saved || 0) / 3 : 0;
  const percent = done ? 100 : Math.min(95, Math.round(((progress.completed + sections) / Math.max(1, progress.total)) * 100));
  const status = progress.running
    ? progress.stopping ? t("Stopping research…") : stage
    : done ? t("Impressions updated")
    : progress.draft_available ? t("Draft saved")
    : progress.outcome === "stopped" ? t("Research stopped") : t("Research incomplete");
  return <details ref={disclosure} className="profile-research-disclosure"
    onKeyDown={(event) => {
      if (event.key !== "Escape" || !disclosure.current.open) return;
      disclosure.current.open = false;
      disclosure.current.querySelector("summary")?.focus();
    }}>
    <summary title={t("Research details")}>
      <ResearchRing percent={percent} running={progress.running} done={done} />
      <span className="profile-research-label" role="status">{status}</span>
    </summary>
    <div className="profile-research-popover" aria-label={t("Research details")}>
      <div className="profile-progress-head">
        <strong>{t("Research details")}</strong>
        {progress.total > 0 && <span>{progress.completed} / {progress.total}</span>}
      </div>
      {progress.running && current && <p className="profile-research-current">{researchActivityText(current, t)}</p>}
      {message && <p className="profile-research-current">{message}</p>}
      {recent.length > 0 && <ol className="profile-recent-actions" aria-label={t("Recent research steps")}>
        {recent.map(item => <li key={item.id}>
          {item.stage.startsWith("agent:") && <strong>{agentLabel(item.stage.slice(6))}</strong>}
          <span>{researchActivityText(item, t)}</span>
        </li>)}
      </ol>}
      <ModelUsage usage={progress.usage} />
      {progress.running && <button type="button" className="secondary-button profile-research-stop"
        disabled={progress.stopping} onClick={onStop}>{t("Stop")}</button>}
    </div>
  </details>;
}

function AgentGenerationControl({ agent, signed, progress, blocked, onReview, onStop, t }) {
  const [dismissed, setDismissed] = useState(false);
  const label = agentLabel(agent);
  const running = progress?.running;
  const outcome = progress?.outcome;
  const status = running
    ? (progress.stopping ? t("Stopping research…") : t("Regenerating {0}’s impression…", [label]))
    : outcome === "completed" ? t("{0}’s impression updated", [label])
    : outcome === "budget_paused" ? t("The next request was estimated to exceed the remaining budget. The previous card is still available.")
    : outcome === "stopped" ? t("Research stopped")
    : outcome === "failed" ? t("Could not regenerate this impression.") : "";
  const cause = progress?.error;
  const error = cause === "PI_NO_SOURCES" ? "Pi couldn't verify any source conversations."
    : cause === "PROFILE_CARD_INVALID" ? "The model didn’t return a usable impression."
    : cause === "PI_RUNTIME_UNAVAILABLE" ? "Pi needs a working Node.js runtime."
    : cause === "PI_MODEL_AUTH" ? "The model rejected the configured API key."
    : cause?.startsWith("LLM_TIMEOUT:") ? "The model took too long. Try generating again."
    : "";
  const action = t(signed ? "Regenerate Amem’s draft for {0}" : "Regenerate {0}’s impression", [label]);
  const current = progress?.activity?.at(-1);
  return <div className="persona-ai-generation" data-dismissed={dismissed || undefined}
    onPointerEnter={() => setDismissed(false)}
    onBlur={event => { if (!event.currentTarget.contains(event.relatedTarget)) setDismissed(false); }}
    onKeyDown={event => {
      if (event.key !== "Escape" || !status || dismissed) return;
      event.stopPropagation();
      event.currentTarget.querySelector("button")?.focus();
      setDismissed(true);
    }}>
    <button type="button" className="persona-icon-button persona-ai-regenerate"
      aria-label={running ? status : action} aria-haspopup={running ? undefined : "dialog"}
      aria-disabled={!running && !!blocked || undefined}
      title={!running ? blocked || (status ? undefined : action) : undefined}
      onClick={event => {
        setDismissed(false);
        if (running) event.currentTarget.focus();
        else if (!blocked) onReview(event, agent);
      }}>
      {running ? <ResearchRing running spin /> : <Sparkles size={17} aria-hidden="true" />}
    </button>
    {status && <div className="profile-research-popover persona-ai-generation-popover" role="group" aria-label={t("Research details")}>
      <strong role="status">{status}</strong>
      {running && (progress.stage === "card-writing" || current) &&
        <p className="profile-research-current">{progress.stage === "card-writing"
          ? t("Writing from verified excerpts") : researchActivityText(current, t)}</p>}
      {error && <p className="profile-research-current">{t(error)}</p>}
      <ModelUsage usage={progress.usage} />
      {running && <button type="button" className="secondary-button profile-research-stop" disabled={progress.stopping}
        onClick={onStop}><Square size={13} aria-hidden="true" />{t("Stop")}</button>}
    </div>}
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
        <OptionMenu label={t("Guideline categories")} value={draft.category} disabled={saving}
          options={CATEGORIES.slice(1).map(([value, title]) => ({ value, label: t(title) }))}
          onChange={(category) => onChange({ ...draft, category })} />
        <OptionMenu label={t("Guideline type")} value={draft.severity} disabled={saving}
          options={[
            { value: "must", label: t("Hard guardrail (MUST)") },
            { value: "prefer", label: t("Collaboration preference (PREFER)") },
          ]} onChange={(severity) => onChange({ ...draft, severity })} />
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
    let reconnect;
    let refresh;
    const connect = () => streamDaemonEvents({
      signal: controller.signal,
      onEvent: ({ kind, data: event }) => {
        if (kind !== "personal_insights_updated" || !(event?.agent_comment || event?.agent_impression) || refresh) return;
        refresh = setTimeout(() => {
          refresh = undefined;
          loadInsights(controller.signal);
        }, 250);
      },
    }).catch(() => {}).finally(() => {
      if (!controller.signal.aborted) reconnect = setTimeout(connect, 3000);
    });
    loadInsights(controller.signal);
    connect();
    return () => {
      controller.abort();
      clearTimeout(refresh);
      clearTimeout(reconnect);
    };
  }, [active, loadInsights]);

  const [reviewGeneration, setReviewGeneration] = useState(null);
  const [reuseEvidence, setReuseEvidence] = useState(true);
  const [startingGeneration, setStartingGeneration] = useState(false);
  const [generationStartError, setGenerationStartError] = useState("");
  const estimateTrigger = useRef(null);
  const running = Boolean(data?.progress?.running);
  const cardProgress = data?.progress?.agent ? data.progress : null;
  const portraitProgress = cardProgress ? null : data?.progress;
  const generationOutcome = portraitProgress?.outcome;
  const hasResearchStatus = portraitProgress?.running || generationOutcome || portraitProgress?.draft_available;
  const generateLabel = data?.progress?.draft_available ? "Continue research"
    : data?.insights?.generated_at ? "Refresh impressions" : "Generate AI impressions";
  const generationCode = portraitProgress?.error;
  const generationTimedOut = generationCode?.startsWith("LLM_TIMEOUT:");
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
    () => profileReviews(corpus.agents, insights.agent_impressions || [], insights.agent_comments || {}),
    [corpus.agents, insights.agent_impressions, insights.agent_comments],
  );
  const displayedSummary = cleanText(insights.synthesis_summary || data?.personal_context?.profile);
  const archetype = insights.mbti_archetype;
  const publicTitle = cleanText(insights.persona_title);
  const oneLiner = cleanText(insights.one_liner);
  const shareSummary = cleanText(insights.share_summary);
  const signatureQuote = insights.signature_quote?.trim();
  const signatureSource = insights.signature_source;
  const signatureQuotes = useMemo(() => {
    const rawList = Array.isArray(insights.signature_quotes) && insights.signature_quotes.length
      ? insights.signature_quotes
      : signatureQuote
        ? [{ quote: signatureQuote, session_id: signatureSource?.session_id, turn_index: signatureSource?.turn_index, label: signatureSource?.label }]
        : [];
    return rawList
      .map((item) => ({
        quote: item.quote?.trim() || "",
        sessionId: item.session_id || "",
        turnIndex: item.turn_index,
        label: readableSourceTitle(item.label) || cleanText(item.label),
      }))
      .filter((item) => Boolean(item.quote));
  }, [insights.signature_quotes, signatureQuote, signatureSource]);
  const [quoteState, setQuoteState] = useState({ index: 0, direction: 1 });
  const activeQuoteIndex = signatureQuotes.length
    ? ((quoteState.index % signatureQuotes.length) + signatureQuotes.length) % signatureQuotes.length
    : 0;
  const activeSignature = signatureQuotes[activeQuoteIndex] || null;
  const stepSignatureQuote = useCallback((delta) => {
    setQuoteState((prev) => {
      const len = Math.max(1, signatureQuotes.length);
      return { index: (prev.index + delta + len) % len, direction: Math.sign(delta) || 1 };
    });
  }, [signatureQuotes.length]);
  const selectSignatureQuote = useCallback((nextIdx) => {
    setQuoteState((prev) => ({
      index: nextIdx,
      direction: nextIdx === prev.index ? prev.direction : (nextIdx > prev.index ? 1 : -1),
    }));
  }, []);
  const hasEditorial = Boolean(publicTitle || oneLiner || shareSummary || signatureQuotes.length);
  const tags = Array.from(new Set((insights.identity_tags || []).map(cleanText).filter(Boolean)));
  const displayedTags = hasEditorial ? tags.slice(0, 5) : [];
  const legacyTitle = hasEditorial ? "" : tags[0];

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

  const hasVerifiedEvidence = Boolean((insights.agent_impressions || []).some((item) => item.evidence_sessions?.length));
  const useExistingEvidence = hasVerifiedEvidence && reuseEvidence;
  const generationOptions = reviewGeneration?.agent
    ? { language, agent: reviewGeneration.agent }
    : { language, reuse_evidence: useExistingEvidence };
  const openGenerationReview = (event, agent) => {
    estimateTrigger.current = event.currentTarget;
    setGenerationStartError("");
    setReviewGeneration({ agent });
  };

  const startGenerate = async (budget) => {
    setStartingGeneration(true);
    setGenerationStartError("");
    setError("");
    setNotice("");
    try {
      await daemonRequest("/v1/personal/insights/generate", {
        method: "POST",
        body: { ...generationOptions, confirm: true, max_input_tokens_budget: budget },
      });
      setReviewGeneration(null);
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
  const contributingAgents = [...new Set([...corpus.agents.map(({ agent }) => agent), ...Object.keys(insights.agent_comments || {})])];
  const metrics = [
    { value: number.format(contributingAgents.length), label: t("AI teammates") },
    { value: number.format(corpus.total_sessions), label: t("Conversations together") },
    { value: number.format(corpus.total_memories), label: t("Shared memories") },
  ];
  const title = publicTitle || t("Cross-AI profile");
  const updated = insights.generated_at
    ? new Intl.DateTimeFormat(language, { year: "numeric", month: "short", day: "numeric" })
      .format(new Date(insights.generated_at * 1000))
    : "";

  const researchStatus = hasResearchStatus ? portraitProgress : updated ? { outcome: "completed" } : null;
  const blockedGeneration = running || startingGeneration ? t("An impression task is already running.")
    : !data?.model_ready ? t("Configure a language model to regenerate impressions.") : "";

  const exportData = shareOpen ? {
    generated: updated,
    reviews: exportReviews(reviews, corpus),
    agents: contributingAgents,
    ruleCount: activeCount,
    rules: publicRules(insights.guidelines || [], corpus),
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
              disabled={loading || (!contributingAgents.length && !displayedSummary && !activeCount)}
              onClick={() => setShareOpen(true)}>
              <ShareNetworkIcon size={17} aria-hidden="true" />{t("Share")}
            </button>
          </div>
        </header>

        {error && <p role="alert" className="error-banner">{error}</p>}
        {notice && <p role="status" className="profile-notice">{notice}</p>}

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
                    {updated && <time dateTime={new Date(insights.generated_at * 1000).toISOString()}>
                      {t("Updated {0}", [updated])}
                    </time>}
                  </div>
                  <div className="persona-card-controls">
                    {researchStatus && <ResearchProgress progress={researchStatus}
                      message={generationMessage || (!hasResearchStatus && updated ? t("Updated {0}", [updated]) : "")}
                      onStop={stopGenerate} t={t} />}
                    {portraitProgress?.running ? <button type="button" className="persona-icon-button"
                      aria-label={t("Stop")} title={t("Stop")} onClick={stopGenerate}><Square size={16} /></button> :
                      <button type="button" className="persona-icon-button persona-generate"
                        disabled={!!blockedGeneration || (!corpus.agents.length && !corpus.confirmed_preferences.length)}
                        aria-haspopup="dialog"
                        aria-label={t(generateLabel)}
                        title={t(generateLabel)}
                        onClick={event => openGenerationReview(event)}>
                        <Sparkles size={16} />
                        {(!insights.generated_at || data?.progress?.draft_available) && <span>{t(generateLabel)}</span>}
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
                    {oneLiner && <blockquote className="persona-one-liner"><span aria-hidden="true">“</span>{oneLiner}</blockquote>}
                    {shareSummary && <p className="persona-main-summary">{shareSummary}</p>}
                    {!displayedSummary && !hasEditorial &&
                      <p className="persona-main-summary">{t("Generate an impression to build your profile from your conversations.")}</p>}
                    {displayedTags.length > 0 && <div className="profile-tag-row">
                      {displayedTags.map((tag) => <span className="profile-tag" key={tag}>{tag}</span>)}
                    </div>}
                    {signatureQuotes.length > 0 && <SignatureQuoteWheel quotes={signatureQuotes}
                      activeIndex={activeQuoteIndex} direction={quoteState.direction}
                      onStep={stepSignatureQuote} onSelect={selectSignatureQuote} t={t} />}
                  </div>
                </div>

                <footer className="persona-card-facts">
                  <dl className="persona-metrics">
                    {metrics.map(({ value, label }) => <div key={label}>
                      <dt>{label}</dt><dd>{value}</dd>
                    </div>)}
                  </dl>
                  {contributingAgents.length > 0 && <div className="persona-signers" role="group" aria-label={t("Connected AIs")}>
                    <span>{t("Across your AI tools")}</span>
                    <div>{contributingAgents.map(agent => <HarnessIcon key={agent} agent={agent} named size={26} />)}</div>
                  </div>}
                </footer>

                {(displayedSummary || legacyTitle || activeSignature?.sessionId || archetype) && <details className="persona-summary-details">
                  <summary>{t("Read the full portrait")}<ChevronDown size={14} aria-hidden="true" /></summary>
                  {legacyTitle && <strong>{legacyTitle}</strong>}
                  {displayedSummary && <p>{displayedSummary}</p>}
                  {!hasEditorial && tags.length > 1 && <p>{tags.slice(1, 7).join(" · ")}</p>}
                  {archetype && <div className="persona-archetype-profile">
                    <p className="persona-archetype-label">{t("AI collaboration personality (MBTI archetype)")}</p>
                    <ArchetypeMark archetype={archetype} />
                    <p className="persona-archetype-reason">{archetype.reason}</p>
                  </div>}
                  {activeSignature?.sessionId && <ProfileSourceLink
                    title={activeSignature.label || t("Open the original quote")}
                    onClick={() => onOpenSource?.({ sessionId: activeSignature.sessionId, turnIndex: activeSignature.turnIndex })} />}
                </details>}
              </section>

              {data && !data.model_ready && <aside className="persona-model-note">
                <span>{t("Connect a model for a cross-AI portrait, or ask your own Agent to sign an impression via MCP.")}</span>
                <button type="button" className="text-button" onClick={() => onOpenSettings?.("models")}>{t("Configure model")}</button>
                <button type="button" className="text-button" onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(t("Based on our work together, write me a first-person impression. Show it to me, then save it with memory_submit_impression after I approve. You can omit the session ID."));
                    setNotice(t("Copied"));
                  } catch { setError(t("Could not copy")); }
                }}>{t("Copy prompt for my agent")}</button>
              </aside>}

              <section className="profile-section persona-review-section">
                <header className="persona-section-title">
                  <h2>{t("Impressions across AIs")}</h2>
                  {reviews.length > 0 && <span>{t("{0} impressions", [number.format(reviews.length)])}</span>}
                </header>
                <ArchetypeComparison reviews={reviews} t={t} />
                {reviews.length > 0 ? (
                  <ProfileCardDeck label={t("Impressions across AIs")} wheel equalHeight>
                    {reviews.map(({ agent, impression, quote, submission }) => (
                      <AgentImpressionRow key={agent.agent} agent={agent} impression={impression} quote={quote}
                        submission={submission}
                        evidenceOpen={evidenceOpen} onEvidenceChange={setEvidenceOpen} onOpenSource={onOpenSource}
                        generation={agent.session_count > 0 && <AgentGenerationControl agent={agent.agent} signed={!!submission}
                          progress={cardProgress?.agent === agent.agent ? cardProgress : null}
                          blocked={blockedGeneration} onReview={openGenerationReview} onStop={stopGenerate} t={t} />}
                        t={t} language={language} />
                    ))}
                  </ProfileCardDeck>
                ) : (
                  <div className="persona-card profile-empty-card">
                    <p>{corpus.agents.length ? t("No AI impressions yet") : t("No AI sessions indexed yet. Configure your Harness directories in Personal settings.")}</p>
                    {!corpus.agents.length && <button type="button" className="secondary-button"
                      onClick={() => onOpenSettings?.("sources")}>{t("Agent sources")}</button>}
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
        options={generationOptions} busy={startingGeneration} onStart={startGenerate} startError={generationStartError}
        dialogTrigger={estimateTrigger} onCancel={() => setReviewGeneration(null)}
        title={reviewGeneration.agent ? t("Regenerate {0}’s impression", [agentLabel(reviewGeneration.agent)]) : undefined}
        showSessions={!reviewGeneration.agent}
        startLabel={t(reviewGeneration.agent ? "Regenerate card" : generateLabel)}>
        {reviewGeneration.agent && insights.agent_comments?.[reviewGeneration.agent] &&
          <p className="persona-estimate-notes">{t("Amem’s new draft appears under evidence. The Agent’s signed comment stays on the card.")}</p>}
        {!reviewGeneration.agent && hasVerifiedEvidence && <label className="persona-reuse-toggle" style={{ display: "flex", alignItems: "center", gap: "8px", fontSize: "13px", margin: "8px 0" }}>
          <input type="checkbox" checked={reuseEvidence} onChange={(event) => setReuseEvidence(event.target.checked)} disabled={startingGeneration} />
          <span>{t("Reuse verified conversations to refresh comments and per-Agent MBTI")}</span>
        </label>}
      </ModelTaskReview>}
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
