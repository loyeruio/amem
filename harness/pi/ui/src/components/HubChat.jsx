import { displayPath, sidebarGroups } from "./sessionGroups.js";
import Evidence from "./Evidence.jsx";
import { MatchSummary, TranscriptMatches } from "./TranscriptMatches.jsx";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { ArrowDown, ArrowUpRight, BookOpen, ChevronDown, Copy, Crosshair, Folder, History, ListFilter, MoreHorizontal, Network, PanelRight, Plus, Search, Settings2, Sparkles, X } from "../icons.js";
import { daemonRequest, streamDaemonEvents } from "../api.js";
import { useT } from "../i18n/index.js";
import { ConversationText, CopyButton } from "./ChatContent.jsx";
import MemoryCard from "./MemoryCard.jsx";
import ContentActions, { ContentNotice } from "./ContentActions.jsx";
import AnnotationActions from "./AnnotationActions.jsx";
import SessionWikiActions from "./SessionWikiActions.jsx";
import TurnNote from "./TurnNote.jsx";
import { WikiDocument, WikiPages, useWikiLibrary } from "./WikiBrowser.jsx";
import { cleanText, displayUserQuery, memoryLabel, previewText } from "./memoryText.js";
import { followPassage, passageRange } from "./sourcePassage.js";
import HarnessIcon from "./HarnessIcon.jsx";
import { harnessBrand } from "./harnessBrands.js";
import HarnessRotaryTuner from "./HarnessRotaryTuner.jsx";
import "./workbench.css";
import "./transcriptLayout.css";
import SegmentedControl from "./SegmentedControl.jsx";
import { GitBranchIcon } from "@phosphor-icons/react/dist/csr/GitBranch";
import WorkspacePanel, { SidebarToggle, useResizableWidth, useWorkspaceSidebar, WorkspaceScrim } from "./WorkspacePanel.jsx";

const emptyIndex = { agents: [], sessions: [], next_offset: null };
const emptyMemories = [];
const harnessNames = { "claude-code": "Claude Code", codex: "Codex", cursor: "Cursor", workbuddy: "WorkBuddy",
  pi: "Pi Agent", dsh: "DeepSeek Harness", "deepseek-harness": "DeepSeek Harness", doubao: "Doubao",
  "grok-build": "Grok Build", qoder: "Qoder", "gemini-cli": "Gemini CLI", antigravity: "Google Antigravity", kiro: "Kiro",
  trae: "TRAE", copilot: "Copilot", cline: "Cline", codebuddy: "CodeBuddy", opencode: "OpenCode",
  openclaw: "OpenClaw", hermes: "Hermes Agent", zcode: "ZCode", "mimo-code": "MiMo Code", "minimax-code": "MiniMax Code" };
const harnessLabel = (value) => harnessNames[value?.toLowerCase()] ?? harnessBrand(value).label;
const sessionPath = (id) => "/v1/memory/chain/" + encodeURIComponent(id);
const projectName = (session) => session.project_label || session.workspace_path?.split(/[\\/]/).filter(Boolean).at(-1);
const evidenceTarget = (id) => "memory-source-" + id;
const turnTarget = (turn) => "session-turn-" + turn;
function outsideValidity(memory) {
  const now = Date.now() / 1000;
  if (memory.valid_from > now) return "Not in effect yet";
  if (memory.valid_to != null && memory.valid_to <= now) return "Expired";
  return null;
}
const originalTurn = (turn) => turn.source_turn_index ?? turn.turn_index;
const originalSession = (turn, sessionId) => turn.source_session_id ?? sessionId;

function scrollTranscript(scroll, top, smoothJump = false) {
  const distance = Math.abs(scroll.scrollTop - Math.min(top, scroll.scrollHeight - scroll.clientHeight));
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  scroll.scrollTo({ top, behavior: reduceMotion || (!smoothJump && distance > scroll.clientHeight) ? "instant" : "smooth" });
}

function receivedExcerpt({ line, text }) {
  if (!text || text === line) return "";
  const boundary = "\n\n来源摘录\n";
  const index = text.indexOf(boundary);
  return index < 0 ? text : text.slice(index + boundary.length);
}

function TraeSummaries({ summaries, formatTurnTime }) {
  const { t } = useT();
  return <>
    <div className="transcript-mode"><BookOpen size={14} />{t("Local TRAE summary")}</div>
    <p className="transcript-muted">{t("TRAE saved these summaries. Open the original conversation in TRAE.")}</p>
    {[...summaries].reverse().map((summary) => <article className="transcript-entry trae-summary-entry" key={summary.id}>
      <header className="transcript-role"><time>{summary.date ?? formatTurnTime(summary.timestamp)}</time></header>
      {summary.intent && <h3>{summary.intent}</h3>}
      {summary.outcome && summary.outcome !== summary.intent && <ConversationText text={summary.outcome} />}
      {summary.actions.length > 0 && <ul>{summary.actions.map((action, index) => <li key={index}>{action}</li>)}</ul>}
      {summary.learned.length > 0 && <details className="transcript-tool">
        <summary>{t("Notes from this summary")}</summary>
        <ul>{summary.learned.map((note, index) => <li key={index}>{note}</li>)}</ul>
      </details>}
    </article>)}
  </>;
}

function MemoryTimeline({ transcript, annotations, references, highlighted, onReveal }) {
  const { t } = useT();
  const anchors = useMemo(() => {
    const order = new Map(transcript.map((turn, index) => [turnTarget(turn.turn_index), index]));
    return [...Map.groupBy(annotations.filter((memory) => order.has(references.get(memory.id))), (memory) => references.get(memory.id))]
      .sort(([a], [b]) => order.get(a) - order.get(b))
      .map(([target, memories]) => ({
        target,
        position: transcript.length === 1 ? 50 : order.get(target) * 100 / (transcript.length - 1),
        title: memories.map((memory) => memoryLabel(memory.line)).join(" · "),
      }));
  }, [transcript, annotations, references]);
  return <div className="memory-timeline" role="group" aria-label={t("Memory timeline")}>
    {anchors.map(({ target, position, title }) => <button key={target} type="button" className="memory-timeline-anchor"
      style={{ "--position": position + "%" }} aria-label={title}
      data-align={position < 22 ? "start" : position > 78 ? "end" : undefined}
      aria-current={highlighted === target ? "location" : undefined}
      onClick={() => onReveal(target, true)}>
      <span aria-hidden="true" className="memory-timeline-label">{title}</span>
    </button>)}
  </div>;
}

function SessionTranscript({ session, transcript, traeSummaries, from, onEarlier, pendingTranscript, unavailable, memories, quotes, references, highlighted, pulse, waiting, indexError, formatTurnTime, onAddNote, onCheckSources }) {
  const { t } = useT();
  if (!session) return <div className="transcript-empty" role="status">
    <h1>{t(waiting ? "Loading conversations…" : indexError ? "Conversations are temporarily unavailable" : "No conversations to display")}</h1>
    {!waiting && !indexError && <p>{t("Indexed conversations appear here as your harnesses are collected.")}</p>}
    {!waiting && !indexError && onCheckSources && <button className="secondary-button" onClick={onCheckSources}>{t("Check local Agent sources")}</button>}
  </div>;

  const turns = transcript ?? [];
  const mission = !turns.length && cleanText(displayUserQuery(session.agent_product, session.mission));
  const remaining = memories.filter((entry) => references.get(entry.id) === evidenceTarget(entry.id));
  const referenced = new Set(references.values());
  const roles = { user: "User", assistant: "Assistant", agent_handoff: "Agent handoff", tool: "Tool output", system: "System" };
  return <div className="transcript-track">
    {pendingTranscript && <p className="transcript-muted" role="status">{t("Reading original conversation…")}</p>}
    {turns.length ? <>
      {from > 0 && <button type="button" className="secondary-button transcript-earlier" onClick={onEarlier}>{t("Show earlier turns")} · {from}</button>}
      {turns.slice(from).map((turn) => {
      const id = turnTarget(turn.turn_index);
      const text = displayUserQuery(session.agent_product, turn.text, turn.role);
      const entry = <ConversationText text={text} attachments={turn.role === "user" || turn.role === "assistant"} />;
      const date = new Date((turn.timestamp ?? NaN) * 1000);
      const hasTime = Number.isFinite(date.getTime());
      const hasActions = onAddNote && ["user", "assistant", "agent_handoff"].includes(turn.role);
      return <article className="transcript-entry" key={id} id={id} tabIndex={-1}
        data-role={turn.role} data-referenced={referenced.has(id)} data-highlighted={highlighted === id}
        onDoubleClick={hasActions ? (event) => {
          if (event.target.closest("a, button, input, textarea, select, summary, [role='button'], [contenteditable='true']")) return;
          onAddNote(turn, event.currentTarget, new DOMRect(event.clientX, event.clientY, 0, 0));
        } : undefined}>
        {highlighted === id && <span key={pulse} className="transcript-anchor-pulse" aria-hidden="true" />}
        <div className="transcript-message">
          <header className="transcript-role">
            {turn.role === "assistant" && <span className="transcript-avatar" aria-hidden="true"><Sparkles size={15} /></span>}
            <span>{t(turn.role === "user" ? "You" : roles[turn.role] ?? "Conversation")}</span>
            <small>{t("Turn #{0}", [turn.turn_index])}</small>
          </header>
          <div className="transcript-body">
            {turn.role === "tool" ? <details className="transcript-tool"><summary>{t("View tool output")}</summary>{entry}</details> : entry}
          </div>
          {(hasTime || hasActions) && <footer className="turn-actions">
            {hasTime && <time dateTime={date.toISOString()}>{formatTurnTime(turn.timestamp)}</time>}
            {hasActions && <span className="turn-controls">
              <CopyButton text={text} label={t("Copy message")} />
              <span className="action-tooltip turn-note-tooltip">
                <button type="button" className="icon-button" aria-label={t("Add memory note")} aria-describedby={id + "-note-tip"}
                  aria-haspopup="dialog" onClick={(event) => onAddNote(turn, event.currentTarget)}><Plus size={15} /></button>
                <span className="action-tooltip-text" id={id + "-note-tip"} role="tooltip">{t("Add memory note")}</span>
              </span>
            </span>}
          </footer>}
        </div>
      </article>;
    })}</> : traeSummaries?.length ? <TraeSummaries summaries={traeSummaries} formatTurnTime={formatTurnTime} /> : !pendingTranscript && <>
      <div className="transcript-mode"><BookOpen size={14} />{t(session.agent_product === "trae" ? "Local TRAE summary" : "Indexed conversation")}</div>
      {unavailable && <p className="transcript-muted">{t(session.agent_product === "trae"
        ? "TRAE stores summaries here. Open TRAE to look for the original conversation."
        : "This view shows the indexed task and any saved notes. Check the source if you expected the original messages.")}</p>}
      {unavailable && onCheckSources && <button className="text-button" onClick={onCheckSources}>{t("Check local Agent sources")}</button>}
      {mission && <article className="transcript-entry">
        <header className="transcript-role"><span>{t(session.agent_product === "trae" ? "Task summary" : "Original task")}</span></header>
        <ConversationText text={mission} />
      </article>}
      {cleanText(session.rolling_digest) && <article className="transcript-entry">
        <header className="transcript-role"><span>{t("Recorded progress")}</span></header>
        <ConversationText text={cleanText(session.rolling_digest)} />
      </article>}
      {!session.mission && !session.rolling_digest && !remaining.length && <p className="transcript-muted">{t("No conversation content has been indexed yet.")}</p>}
    </>}
    {!pendingTranscript && !!remaining.length && <details className="transcript-evidence" open={!turns.length}>
      <summary>{t("Indexed evidence")}</summary>
      {remaining.map((memory) => {
        const id = evidenceTarget(memory.id);
        const quote = cleanText(quotes[memory.id] ?? memory.source_evidence);
        return <article className="transcript-entry transcript-quote" id={id} key={id} tabIndex={-1}
          data-referenced="true" data-highlighted={highlighted === id}>
          {highlighted === id && <span key={pulse} className="transcript-anchor-pulse" aria-hidden="true" />}
          <header className="transcript-role"><span>{t(quote ? "Source excerpt" : "Indexed memory")}</span></header>
          <blockquote><ConversationText text={quote} verbatim /></blockquote>
        </article>;
      })}
    </details>}
    {waiting && <p className="transcript-muted" role="status">{t("Loading conversations…")}</p>}
  </div>;
}

const readingWidth = 520 + 2; // Keep 520 px inside the two transcript borders.
const defaultListWidth = 256;
const defaultNotesWidth = 348;

// The transcript manages earlier-page insertion itself (overflow-anchor: none).
// Remember a turn between width changes so text reflow doesn't move the reader.
function trackReadingPosition(scroll) {
  const turns = scroll.querySelectorAll(".transcript-entry");
  const inset = 64;
  let width = scroll.clientWidth;
  let applied = null;
  let anchor = null;
  let atEnd = false;
  function remember() {
    if (width !== scroll.clientWidth || scroll.scrollTop === applied) return;
    applied = null;
    atEnd = scroll.scrollHeight - scroll.clientHeight - scroll.scrollTop <= 2;
    anchor = null;
    if (atEnd || scroll.scrollTop <= 0) return;
    const y = scroll.getBoundingClientRect().top + inset;
    let low = 0, high = turns.length;
    while (low < high) {
      const mid = (low + high) >>> 1;
      if (turns[mid].getBoundingClientRect().bottom < y) low = mid + 1;
      else high = mid;
    }
    const turn = turns[low];
    if (!turn) return;
    const rect = turn.getBoundingClientRect();
    anchor = { turn, fraction: (y - rect.top) / Math.max(1, rect.height) };
  }
  remember();
  const observer = new ResizeObserver(() => {
    if (!scroll.clientWidth || scroll.clientWidth === width) return;
    width = scroll.clientWidth;
    if (atEnd) scroll.scrollTop = scroll.scrollHeight;
    else if (anchor?.turn.isConnected) {
      const rect = anchor.turn.getBoundingClientRect();
      scroll.scrollTop += rect.top + rect.height * anchor.fraction - scroll.getBoundingClientRect().top - inset;
    }
    applied = scroll.scrollTop;
  });
  observer.observe(scroll);
  scroll.addEventListener("scroll", remember, { passive: true });
  return () => {
    observer.disconnect();
    scroll.removeEventListener("scroll", remember);
  };
}

function fitSidePanels(availableWidth, left, right, leftOpen, rightOpen) {
  const leftMinimum = leftOpen ? left.minWidth : 0;
  const rightMinimum = rightOpen ? right.minWidth : 0;
  const leftWanted = leftOpen ? left.width : 0;
  const rightWanted = rightOpen ? right.width : 0;
  const budget = Math.max(leftMinimum + rightMinimum, availableWidth - readingWidth);
  const spare = leftWanted + rightWanted - leftMinimum - rightMinimum;
  const ratio = spare ? Math.min(1, (budget - leftMinimum - rightMinimum) / spare) : 1;
  const leftWidth = Math.floor(leftMinimum + (leftWanted - leftMinimum) * ratio);
  const rightWidth = Math.floor(rightMinimum + (rightWanted - rightMinimum) * ratio);
  const leftMax = Math.min(left.maxWidth, Math.max(left.minWidth, budget - rightWidth));
  const rightMax = Math.min(right.maxWidth, Math.max(right.minWidth, budget - leftWidth));
  return {
    left: { ...left, width: leftOpen ? leftWidth : left.width, maxWidth: leftMax,
      setWidth: (width) => left.setWidth(Math.min(width, leftMax)) },
    right: { ...right, width: rightOpen ? rightWidth : right.width, maxWidth: rightMax,
      setWidth: (width) => right.setWidth(Math.min(width, rightMax)) },
  };
}

export default function HubChat({ active, personal, tokenRevision, onOpenGraph, onOpenSettings, onAskAboutSession, sourceFocus }) {
  const { t, language, setLanguage } = useT();
  const sidebar = useWorkspaceSidebar();
  const savedLeft = useResizableWidth("amem-left-pane-w", defaultListWidth, 190, 400);
  const savedRight = useResizableWidth("amem-right-pane-w", defaultNotesWidth, 235, 520);
  const [notesDocked, setNotesDocked] = useState(true);
  const [notesDrawerOpen, setNotesDrawerOpen] = useState(false);
  const workbench = useRef(null);
  const [workbenchWidth, setWorkbenchWidth] = useState(() => window.innerWidth - 74);
  useLayoutEffect(() => {
    const root = workbench.current;
    if (!active || !root) return;
    setWorkbenchWidth(root.clientWidth - 11);
    const observer = new ResizeObserver(([entry]) => setWorkbenchWidth(Math.floor(entry.contentRect.width)));
    observer.observe(root);
    return () => observer.disconnect();
  }, [active]);
  // A drawer has its own open state. Moving across a breakpoint must not override a manual collapse.
  const notesModal = sidebar.narrow || workbenchWidth < defaultListWidth + readingWidth + defaultNotesWidth;
  const rightOpen = notesModal ? notesDrawerOpen : notesDocked;
  const setRightOpen = notesModal ? setNotesDrawerOpen : setNotesDocked;
  const { left, right } = fitSidePanels(workbenchWidth, savedLeft, savedRight,
    sidebar.open && !sidebar.narrow, rightOpen && !notesModal);
  const [filter, setFilter] = useState("active");
  const [harness, setHarness] = useState("");
  const [query, setQuery] = useState("");
  const [searchTranscript, setSearchTranscript] = useState(false);
  const [background, setBackground] = useState(false);
  const [indexedOnly, setIndexedOnly] = useState(false);
  const [overview, setOverview] = useState(emptyIndex);
  const [appliedHarness, setAppliedHarness] = useState(null);
  const [loading, setLoading] = useState(true);
  const [indexError, setIndexError] = useState(false);
  const [revision, setRevision] = useState(0);
  const [selectedId, setSelectedId] = useState(null);
  const [externalSessionId, setExternalSessionId] = useState(null);
  const [chain, setChain] = useState(null);
  const [raw, setRaw] = useState(null);
  const [visibleTurns, setVisibleTurns] = useState(44);
  const [pendingJump, setPendingJump] = useState(null);
  const [quotes, setQuotes] = useState({});
  const quoteLookups = useRef(new Set());
  const [chainFailed, setChainFailed] = useState(false);
  const [pageFailure, setPageFailure] = useState(null);
  const [highlighted, setHighlighted] = useState(null);
  const [pulse, setPulse] = useState(0);
  const [awayFromLatest, setAwayFromLatest] = useState(false);
  const [wikiReader, setWikiReader] = useState(null);
  const [contentChange, setContentChange] = useState(null);
  const [annotationOpen, setAnnotationOpen] = useState(null);
  const [noteTarget, setNoteTarget] = useState(null);
  const noteDrafts = useRef(new Map());
  const actionTrigger = useRef(null);
  const annotationToSettings = useRef(false);
  const transcriptView = useRef(null);
  const sessionList = useRef(null);
  const harnessDirection = useRef(1);
  const annotationList = useRef(null);
  const annotationTail = useRef(null);
  const detailToggle = useRef(null);
  const positionedTranscript = useRef(null);
  const earlierAnchor = useRef(null);
  const [requestedSource, setRequestedSource] = useState(null);
  const [locationState, setLocationState] = useState(null);
  const [handoffNotice, setHandoffNotice] = useState(null);
  const timeFormat = useMemo(() => new Intl.DateTimeFormat(language, {
    month: "short", day: "numeric", hour: "2-digit", minute: "2-digit",
  }), [language]);

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    let refresh;
    let reconnect;
    const connect = () => streamDaemonEvents({ signal: controller.signal, onEvent: ({ kind }) => {
      if (!["session_updated", "memory_updated", "memory_deleted", "wiki_updated", "wiki_deleted"].includes(kind) || refresh) return;
      refresh = setTimeout(() => {
        refresh = undefined;
        setRevision((value) => value + 1);
      }, 500);
    } }).catch(() => {}).finally(() => {
      if (!controller.signal.aborted) reconnect = setTimeout(connect, 3000);
    });
    connect();
    return () => { controller.abort(); clearTimeout(refresh); clearTimeout(reconnect); };
  }, [active, tokenRevision]);

  const indexParams = new URLSearchParams({ q: query.trim() });
  if (personal && !searchTranscript && query.trim()) indexParams.set("names_only", "true");
  if (personal && background) indexParams.set("background", "true");
  if (harness) indexParams.set("agent", harness);
  const indexKey = indexParams.toString();

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    setLoading(true);
    const timer = setTimeout(async () => {
      try {
        const result = await daemonRequest("/v1/memory/chain?" + indexKey, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setOverview({ ...result, indexKey });
        const direction = harnessDirection.current;
        setAppliedHarness((previous) => (previous?.value ?? "") === harness ? previous : { value: harness, direction });
        setIndexError(false);
      } catch {
        if (!controller.signal.aborted) setIndexError(true);
      } finally {
        if (!controller.signal.aborted) setLoading(false);
      }
    }, personal && !searchTranscript ? 45 : 125);
    return () => { clearTimeout(timer); controller.abort(); };
  }, [active, indexKey, harness, personal, revision, searchTranscript, tokenRevision]);

  useLayoutEffect(() => {
    const viewport = sessionList.current;
    if (!appliedHarness || !viewport) return;
    viewport.scrollTop = 0;
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const animation = viewport.firstElementChild.animate([
      { opacity: .48, transform: "translateX(" + (appliedHarness.direction * 10) + "px)" },
      { opacity: 1, transform: "translateX(0)" },
    ], { duration: 230, easing: "cubic-bezier(.2, .72, .25, 1)" });
    return () => animation.cancel();
  }, [appliedHarness]);

  const listed = useMemo(() => (overview.sessions ?? []).filter((session) => !indexedOnly || session.memory_count > 0),
    [indexedOnly, overview.sessions]);
  const selected = listed.find((entry) => entry.session_id === selectedId)
    ?? listed.find((entry) => cleanText(entry.mission) || cleanText(entry.rolling_digest) || entry.memory_count > 0)
    ?? listed[0];
  const sessionId = externalSessionId ?? selected?.session_id;
  const projectWiki = wikiReader?.scope === "project";
  const wikiQuery = projectWiki ? { slug: wikiReader.anchor }
    : wikiReader ? { session_id: wikiReader.anchor } : filter === "wiki" && sessionId ? { session_id: sessionId } : null;
  const wikiLibrary = useWikiLibrary(active ? wikiQuery : null, revision, tokenRevision);
  const currentChain = chain?.session?.session_id === sessionId ? chain : null;
  const morePages = currentChain?.next_offset != null;
  const pageFailed = currentChain != null && pageFailure === currentChain;
  const selectedSession = currentChain?.session ?? (selected?.session_id === sessionId ? selected : null);
  const memories = currentChain?.memories ?? emptyMemories;
  const annotations = useMemo(() => memories.filter((memory) => filter === "all" ||
    (!memory.replaced_by && !["compacted", "archived"].includes(memory.status)
      && !outsideValidity(memory))),
  [memories, filter]);
  const transcript = raw && raw.id === sessionId ? raw.turns : null;
  const loadedSegments = raw && raw.id === sessionId ? raw.segmentIds : null;
  const transcriptAvailable = currentChain?.transcript_available === true;
  const from = Math.max(0, (transcript?.length ?? 0) - visibleTurns);
  const pendingTranscript = transcriptAvailable && raw?.id !== sessionId;

  useEffect(() => {
    if (!selectedId && sessionId) setSelectedId(sessionId);
  }, [selectedId, sessionId]);

  useLayoutEffect(() => {
    if (!notesModal || !active) setNotesDrawerOpen(false);
    if (!sidebar.narrow || !active) sidebar.closeOverlay();
  }, [active, notesModal, sidebar.narrow]);

  useEffect(() => {
    if (!handoffNotice) return;
    const timeout = setTimeout(() => setHandoffNotice(null), 2600);
    return () => clearTimeout(timeout);
  }, [handoffNotice]);

  useEffect(() => {
    if (!active || !sessionId) return;
    const controller = new AbortController();
    setChainFailed(false);
    daemonRequest(sessionPath(sessionId), { signal: controller.signal }).then((result) => {
      if (!controller.signal.aborted) setChain({ ...result, revision });
    }).catch(() => { if (!controller.signal.aborted) setChainFailed(true); });
    return () => controller.abort();
  }, [sessionId, active, tokenRevision, revision]);

  useLayoutEffect(() => {
    if (annotationList.current) annotationList.current.scrollTop = 0;
  }, [sessionId, filter]);

  useEffect(() => {
    const root = annotationList.current;
    const tail = annotationTail.current;
    if (!active || !rightOpen || wikiReader || filter === "wiki" || !root || !tail || !morePages || pageFailed || currentChain.revision !== revision) return;
    const controller = new AbortController();
    const observer = new IntersectionObserver(async ([entry]) => {
      if (!entry.isIntersecting || controller.signal.aborted) return;
      observer.disconnect();
      try {
        const result = await daemonRequest(`${sessionPath(sessionId)}?offset=${currentChain.next_offset}`, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setChain((previous) => {
          if (previous !== currentChain) return previous;
          const merged = new Map(previous.memories.map((memory) => [memory.id, memory]));
          for (const memory of result.memories) merged.set(memory.id, memory);
          return { ...result, revision, memories: [...merged.values()] };
        });
      } catch {
        if (!controller.signal.aborted) setPageFailure(currentChain);
      }
    }, { root, rootMargin: "0px 0px 100px 0px" });
    observer.observe(tail);
    return () => { observer.disconnect(); controller.abort(); };
  }, [active, rightOpen, wikiReader, filter, sessionId, currentChain, morePages, pageFailed, revision]);

  useEffect(() => {
    if (!active || !sessionId || !transcriptAvailable) return;
    const controller = new AbortController();
    // Optional local transcript provider. Older installations still render their indexed record.
    const history = personal && selectedSession?.agent_product === "codex" ? "?include_history=true" : "";
    daemonRequest("/v1/sessions/" + encodeURIComponent(sessionId) + "/transcript" + history, { signal: controller.signal })
      .then((result) => {
        const turns = Array.isArray(result) ? result : result?.turns;
        if (!controller.signal.aborted && Array.isArray(turns)) {
          setRaw({
            id: sessionId,
            turns: turns.filter((turn) => Number.isInteger(turn.turn_index) && typeof turn.text === "string"),
            segmentIds: result?.segment_ids,
            historyIncomplete: result?.history_incomplete === true,
          });
        }
      }).catch(() => { if (!controller.signal.aborted) setRaw({ id: sessionId, turns: [] }); });
    return () => controller.abort();
  }, [active, sessionId, tokenRevision, transcriptAvailable, personal, selectedSession?.agent_product]);

  useEffect(() => {
    if (!active || !sessionId || !memories.length || wikiReader || (transcriptAvailable && filter === "wiki")) return;
    const controller = new AbortController();
    const pending = memories.filter((memory) => !memory.source_evidence && !quoteLookups.current.has(memory.id) &&
      /^(?:history-[a-f\d]{64}|[0-7][0-9A-HJKMNP-TV-Z]{25})$/iu.test(memory.id));
    async function collect() {
      for (let i = 0; i < pending.length && !controller.signal.aborted; i += 4) {
        const results = {};
        const fetched = [];
        await Promise.all(pending.slice(i, i + 4).map(async ({ id }) => {
          try {
            const quote = receivedExcerpt(await daemonRequest("/v1/memory/history/" + encodeURIComponent(id), { signal: controller.signal }));
            fetched.push(id);
            if (quote) results[id] = quote;
          } catch {}
        }));
        if (controller.signal.aborted) return;
        for (const id of fetched) quoteLookups.current.add(id);
        if (Object.keys(results).length) setQuotes((previous) => ({ ...previous, ...results }));
      }
    }
    collect();
    return () => controller.abort();
  }, [active, sessionId, memories, tokenRevision, wikiReader, transcriptAvailable, filter]);

  const references = useMemo(() => {
    const turns = (transcript ?? []).filter((turn) => originalSession(turn, sessionId) === sessionId);
    const bySourceTurn = new Map(turns.map((turn) => [originalTurn(turn), turn]));
    return new Map(memories.map((memory) => {
      const quote = cleanText(quotes[memory.id] ?? memory.source_evidence);
      const anchored = bySourceTurn.get(memory.source_turn_index);
      const matches = !anchored && quote ? turns.filter((entry) => entry.text.includes(quote)) : [];
      const turn = anchored?.turn_index ?? (matches.length === 1 ? matches[0].turn_index : undefined);
      return [memory.id, turn === undefined ? (quote ? evidenceTarget(memory.id) : null) : turnTarget(turn)];
    }));
  }, [memories, quotes, transcript, sessionId]);

  useLayoutEffect(() => {
    positionedTranscript.current = null;
    earlierAnchor.current = null;
    setHighlighted(null);
    setVisibleTurns(44);
    setLocationState(null);
    setPendingJump(null);
    setAwayFromLatest(false);
  }, [sessionId]);

  useLayoutEffect(() => {
    const scroll = transcriptView.current;
    if (!active || wikiReader || !transcript?.length || !scroll) return;
    if (earlierAnchor.current) {
      const { height, top } = earlierAnchor.current;
      scroll.scrollTop = top + scroll.scrollHeight - height;
      earlierAnchor.current = null;
    } else if (positionedTranscript.current !== sessionId) {
      if (!requestedSource && !pendingJump) scroll.scrollTop = scroll.scrollHeight;
      positionedTranscript.current = sessionId;
    }
  }, [active, transcript, sessionId, from, wikiReader]);

  useLayoutEffect(() => {
    if (active && !wikiReader && transcript?.length && transcriptView.current) {
      return trackReadingPosition(transcriptView.current);
    }
  }, [active, transcript, sessionId, from, wikiReader]);

  function revealSource(target, smooth = false, source = null) {
    if (!target) return;
    const index = transcript?.findIndex(turn => turnTarget(turn.turn_index) === target) ?? -1;
    if (index >= 0 && index < from) setVisibleTurns(transcript.length - index + 12);
    earlierAnchor.current = null;
    setPendingJump({ target, smooth, source, sessionId });
    setHighlighted(target);
    setLocationState("locating");
    setPulse(count => count + 1);
    if (notesModal) setNotesDrawerOpen(false);
  }

  useLayoutEffect(() => {
    const scroll = transcriptView.current;
    if (!active || wikiReader || !scroll || pendingJump?.sessionId !== sessionId || !pendingJump) return;
    const { target, source, smooth } = pendingJump;
    const element = document.getElementById(target);
    if (!scroll.contains(element)) {
      setLocationState("missing");
      return;
    }
    const excerpt = element.closest(".transcript-evidence");
    if (excerpt) excerpt.open = true;
    const range = source?.passage && passageRange(element, previewText(source.passage));
    if (source?.passage && !range) {
      setLocationState("missing");
      setHighlighted(null);
      return;
    }
    if (source) {
      return followPassage(scroll, element, range, visible => setLocationState(visible ? "visible" : "away"));
    }
    const top = element.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop;
    scrollTranscript(scroll, top - Math.min(scroll.clientHeight * 0.16, 72), smooth);
    setLocationState("visible");
    const frame = requestAnimationFrame(() => element.focus({ preventScroll: true }));
    return () => cancelAnimationFrame(frame);
  }, [active, pendingJump, sessionId, wikiReader, transcript]);

  function backToLatest() {
    const scroll = transcriptView.current;
    const excerpt = scroll.querySelector(".transcript-evidence");
    if (excerpt && transcript?.length) excerpt.open = false;
    setRequestedSource(null);
    setPendingJump(null);
    setLocationState(null);
    setHighlighted(null);
    scrollTranscript(scroll, scroll.scrollHeight);
  }

  const titleFor = (session) => cleanText(displayUserQuery(session.agent_product, session.native_title)) ||
    memoryLabel(cleanText(displayUserQuery(session.agent_product, session.mission)) || cleanText(session.rolling_digest) ||
      cleanText(session.latest_memory) || projectName(session) || t("{0} conversation", [harnessLabel(session.agent_product) || "AMEM"]));
  const fmt = (timestamp) => timestamp ? timeFormat.format(timestamp * 1000) : "";
  const machineName = (session) => session.origin_machine_id
    ? session.origin_machine_id.slice(0, 12)
    : t("Local");
  const projects = useMemo(() => sidebarGroups(listed, personal), [listed, personal]);
  const showMatches = personal && searchTranscript && query.trim() && overview.indexKey === indexKey;
  const folderFor = (session) => personal ? displayPath(session) : session.workspace_path;
  const labels = new Map();
  const duplicates = new Set();
  const names = new Set();
  for (const [key, [[latest]]] of projects) {
    const label = latest.project_label || folderFor(latest)?.split(/[\\/]/).filter(Boolean).at(-1) || t("Unassigned");
    if (names.has(label)) duplicates.add(label);
    names.add(label);
    labels.set(key, label);
  }
  function projectCaption(key, latest) {
    const name = labels.get(key);
    if (!duplicates.has(name)) return name;
    const parents = folderFor(latest)?.split(/[\\/]/).filter(Boolean).slice(0, -1);
    const detail = parents?.slice(-2).join("/") || latest.origin_machine_id || key.slice(-6);
    return [name, detail].join(" · ");
  }
  const harnesses = (overview.agents ?? []).filter(({ agent }) => !personal || agent.trim().toLowerCase() !== "mcp");
  const harnessOptions = [{ value: "", label: t("All Harnesses") }, ...harnesses.map(({ agent, session_count }) => ({
    value: agent, label: harnessLabel(agent), meta: session_count,
  }))];
  if (harness && !harnessOptions.some((option) => option.value === harness)) harnessOptions.push({ value: harness, label: harnessLabel(harness) });

  const selectSession = (id, outsideList = false) => {
    setRequestedSource(null);
    setSelectedId(id);
    setExternalSessionId(outsideList ? id : null);
    setWikiReader(null);
    setFilter("active");
    sidebar.closeOverlay();
    setNotesDrawerOpen(false);
  };
  const openWiki = (slug, scope = "session") => {
    setRequestedSource(null);
    setWikiReader({ scope, anchor: scope === "project" ? slug : sessionId, slug });
    if (scope === "session") setFilter("wiki");
    sidebar.closeOverlay();
    setNotesDrawerOpen(false);
  };
  const openWikiSource = (source) => {
    selectSession(source.session_id, true);
    setFilter("wiki");
    if (source.turn_index != null) setRequestedSource({ sessionId: source.session_id, turnIndex: source.turn_index, passage: source.quote });
  };
  const onContentChange = (change) => {
    setContentChange(change);
    setRevision((value) => value + 1);
    if (change.kind === "wiki" && change.deleting && wikiReader?.slug === change.id) {
      const next = wikiLibrary?.data?.pages.find((page) => page.slug !== change.id)?.slug;
      setWikiReader(next ? { ...wikiReader, slug: next, anchor: projectWiki ? next : wikiReader.anchor } : null);
    }
  };
  useEffect(() => {
    if (!sourceFocus) return;
    if (sourceFocus.wikiSlug) {
      openWiki(sourceFocus.wikiSlug, "project");
      return;
    }
    if (!sourceFocus.sessionId) return;
    if (!(sourceFocus.sessionId === sessionId || loadedSegments?.includes(sourceFocus.sessionId)) || wikiReader) {
      selectSession(sourceFocus.sessionId, true);
    }
    setRequestedSource(sourceFocus);
  }, [sourceFocus]);

  useEffect(() => {
    const source = requestedSource;
    if (!active || wikiReader || !source || (source.sessionId !== sessionId && !loadedSegments?.includes(source.sessionId))
        || (!currentChain && !chainFailed) || pendingTranscript) return;
    const numbered = Number.isInteger(source.turnIndex);
    const turn = numbered && transcript?.find(entry =>
      originalSession(entry, sessionId) === source.sessionId && originalTurn(entry) === source.turnIndex);
    const target = numbered ? (turn && turnTarget(turn.turn_index)) : references.get(source.memoryId);
    if (!numbered && source.memoryId && !target && morePages) return;
    setRequestedSource(null);
    if (target) revealSource(target, false, source);
    else if (numbered) {
      setHighlighted(null);
      setPendingJump(null);
      setLocationState("missing");
    }
  }, [active, references, transcript, sessionId, requestedSource, pendingTranscript, wikiReader,
    loadedSegments, currentChain, chainFailed, morePages]);

  const pageTurn = highlighted?.startsWith("session-turn-") ? Number(highlighted.slice("session-turn-".length)) : null;
  const sourceTurn = pendingJump?.source?.turnIndex;
  const mapped = Number.isInteger(sourceTurn) && pageTurn !== null && pageTurn !== sourceTurn;
  const status = { compacted: "Compacted", consolidated: "In Wiki", archived: "Archived" };
  const listOverlay = sidebar.narrow && sidebar.open;
  const overlay = listOverlay || (notesModal && rightOpen);

  async function copyHandoff() {
    // Copy a locator, never conversation text, project paths, or inferred summaries.
    const id = JSON.stringify(sessionId);
    const prompt = language === "en"
      ? `Use Amem MCP to read session_id ${id} with session_read. Check relevant notes and Wiki pages against the original messages. Tell me what we decided, what we tested and what remains, citing the turns. Flag missing evidence. Wait for my confirmation before making changes.`
      : `请用 Amem MCP 的 session_read 读取会话（session_id 为 ${id}），对照原话核实相关批注和 Wiki。上次定了什么，哪些已经验证，还有什么没做？请标出对应轮次，查不到的地方直接告诉我。等我确认后再动手。`;
    try {
      await navigator.clipboard.writeText(prompt);
      setHandoffNotice({ text: language === "en" ? "Handoff prompt copied. Paste it into your next Agent." : "接手指令已复制，粘贴给下一个 Agent 即可" });
    } catch {
      setHandoffNotice({ text: t("Could not copy") });
    }
  }

  async function loadMoreSessions() {
    const params = new URLSearchParams(indexKey);
    params.set("offset", overview.next_offset);
    try {
      const result = await daemonRequest("/v1/memory/chain?" + params);
      setOverview(previous => previous !== overview ? previous : {
        ...result, indexKey,
        sessions: [...new Map([...previous.sessions, ...result.sessions].map(entry => [entry.session_id, entry])).values()],
      });
    } catch { setIndexError(true); }
  }

  const conversationTitle = wikiReader ? wikiLibrary?.data?.project || t("In Wiki")
    : selectedSession ? titleFor(selectedSession) : t("Conversations");
  const projectTrail = (session) => {
    const project = projectName(session);
    if (!personal || !session.workspace_path || session.project_label) return project;
    const parent = displayPath(session).split("/").at(-1);
    return parent && parent !== project ? [parent, project].join(" / ") : project;
  };
  const conversationMeta = selectedSession
    ? [harnessLabel(selectedSession.agent_product), projectTrail(selectedSession), fmt(selectedSession.last_active_at)].filter(Boolean)
    : [];
  return <section ref={workbench} className="pi-workbench memory-desk transcript-desk" data-sidebar={sidebar.open} data-personal={personal}
    data-tools={rightOpen && !notesModal} data-notes-drawer={notesModal && !sidebar.narrow}
    data-resizing={left.resizing === true || right.resizing === true ? "true" : undefined}
    data-snap={left.resizing === "snap" || right.resizing === "snap" ? "true" : undefined}
    style={{ "--sidebar-width": left.width + "px", "--tools-width": right.width + "px" }}>
    <WorkspacePanel id="memory-sessions" side="left" open={sidebar.open} modal={sidebar.narrow} resize={left}
      singleToggle={personal} onOpenChange={personal ? sidebar.setOpen : undefined} inert={notesModal && rightOpen}
      label={t("Conversation sidebar")} className="pi-sidebar" triggerRef={sidebar.triggerRef} onClose={sidebar.close}
      title={<div className="sidebar-brand"><strong>Amem</strong><small>{t("Local workspace")}</small></div>}>
      <div className="session-search">
        <Search size={16} aria-hidden="true" />
        <input aria-label={t("Search conversations")} placeholder={t(personal && !searchTranscript ? "Title or project" : "Search conversations")}
          value={query} onChange={(event) => {
            const value = event.target.value;
            setExternalSessionId(null);
            setQuery(value);
            if (!value.trim()) setSearchTranscript(false);
          }} />
        {personal && query.trim() && <button type="button" className="session-search-mode"
          aria-pressed={searchTranscript} onClick={() => setSearchTranscript((current) => !current)}>
          {t("Search transcripts")}
        </button>}
      </div>
      <div className="sidebar-title transcript-sidebar-title"><h2>{t("Projects")}</h2>
        <div className="transcript-sidebar-tools">
          {personal && <button type="button" className="icon-button indexed-filter" aria-label={t("Include background sessions")} title={t("Include background sessions")}
            aria-pressed={background} onClick={() => setBackground(value => !value)}><GitBranchIcon size={16} /></button>}
          <button type="button" className="icon-button indexed-filter" aria-label={t("With memories only")} title={t("With memories only")}
            aria-pressed={indexedOnly} onClick={() => setIndexedOnly((value) => !value)}><ListFilter size={16} /></button>
          <button type="button" className="icon-button" title={t("Refresh conversations")} aria-label={t("Refresh conversations")} onClick={() => setRevision((value) => value + 1)}><History size={15} /></button>
        </div>
      </div>
      <div className="session-list desk-sessions" ref={sessionList}>
        <div className="desk-session-entries">
          {showMatches && <MatchSummary projects={projects} />}
          {[...projects].map(([project, entries]) => <details className="project-group" key={project} open>
            <summary><Folder size={15} /><span title={folderFor(entries[0][0]) || projectCaption(project, entries[0][0])}>{projectCaption(project, entries[0][0])}</span><ChevronDown size={13} /></summary>
            <div>{entries.map((segments) => {
              const latest = segments[0];
              const session = segments.find((entry) => entry.session_id === sessionId) ?? latest;
              const nested = personal && session.workspace_path && displayPath(session) !== session.workspace_path.replaceAll("\\", "/").replace(/\/+$/, "");
              const grouped = segments.length > 1 &&
                !segments.every((entry) => loadedSegments?.includes(entry.session_id));
              return <div key={latest.native_thread_id ?? latest.session_id} className={grouped ? "session-group-row" : undefined}>
                <button className="session-item" title={[titleFor(session), session.workspace_path].filter(Boolean).join("\n")}
                  aria-current={!wikiReader && sessionId === session.session_id ? "true" : undefined} onClick={() => selectSession(session.session_id)}>
                  <span className="session-item-title">{titleFor(session)}</span>
                  <small className="session-item-meta"><span className="session-harness"><HarnessIcon agent={session.agent_product} size={16} />{harnessLabel(session.agent_product)}</span>
                    <span className="session-machine">{session.background ? t("Background") : nested
                      ? <Folder size={13} role="img" aria-label={language === "en" ? "Subfolder" : "子目录"} />
                      : machineName(session)}</span><time>{fmt(latest.last_active_at)}</time></small>
                </button>
                {grouped && <Menu.Root modal={false}>
                  <Menu.Trigger asChild>
                    <button className="icon-button session-segments" type="button" title={t("Conversation segments")}
                      aria-label={t("Conversation segments")}><History size={14} /></button>
                  </Menu.Trigger>
                  <Menu.Portal>
                    <Menu.Content className="option-list" align="start" sideOffset={6} aria-label={t("Conversation segments")}>
                      <Menu.RadioGroup value={session.session_id} onValueChange={(id) => selectSession(id)}>
                        {segments.map((segment, index) => <Menu.RadioItem className="option-item" value={segment.session_id} key={segment.session_id}>
                          <span>{index === 0 ? t("Latest segment") : t("Earlier segment")}</span>
                          <small>{fmt(segment.last_active_at)}</small>
                        </Menu.RadioItem>)}
                      </Menu.RadioGroup>
                    </Menu.Content>
                  </Menu.Portal>
                </Menu.Root>}
                {showMatches && <TranscriptMatches key={indexKey} segments={segments}
                  title={titleFor(session)} query={query.trim()} onVisit={source => {
                    selectSession(source.sessionId);
                    setRequestedSource(source);
                  }} />}
              </div>;
            })}</div>
          </details>)}
          {!listed.length && <p className="panel-empty">{t(loading ? "Loading conversations…" : indexError ? "Conversations are temporarily unavailable" : "No matching conversations")}</p>}
          {overview.next_offset != null && overview.indexKey === indexKey && <button type="button" className="text-button" onClick={loadMoreSessions}>{t("Load earlier conversations")}</button>}
        </div>
      </div>
      <HarnessRotaryTuner options={harnessOptions} value={harness} available={active && sidebar.open}
        onChange={(next, direction) => {
          harnessDirection.current = direction;
          setExternalSessionId(null);
          setHarness(next);
        }} />
      {(!personal || (indexError && onOpenSettings)) && <div className="sidebar-footer transcript-footer">
        {indexError && onOpenSettings && <button type="button" className="text-button" onClick={onOpenSettings}><Settings2 size={15} />{t("Connection settings")}</button>}
        {!personal && <button type="button" className="locale-toggle" aria-label={t("Switch interface language")} onClick={() => setLanguage(language === "en" ? "zh-CN" : "en")}>
          <span data-current={language === "en"}>EN</span><span aria-hidden="true">/</span><span data-current={language === "zh-CN"}>中文</span>
        </button>}
      </div>}
    </WorkspacePanel>
    <WorkspaceScrim visible={overlay} onClick={() => {
      if (listOverlay) sidebar.close(); else setNotesDrawerOpen(false);
      requestAnimationFrame(() => (listOverlay ? sidebar.triggerRef : detailToggle).current?.focus());
    }} />
    <div className="pi-conversation transcript-main" inert={overlay}>
      <header className="conversation-header transcript-top">
        <div className="conversation-title"><SidebarToggle id="memory-sessions" open={sidebar.open} triggerRef={sidebar.triggerRef}
          onClick={() => { if (sidebar.narrow) setRightOpen(false); sidebar.toggle(); }} />
          <div className="transcript-title">
            <strong title={conversationTitle}>{conversationTitle}</strong>
            {wikiReader ? <small className="transcript-meta">{wikiLibrary?.data?.project && t("In Wiki")}</small>
              : selectedSession && <small className="transcript-meta" title={conversationMeta.join(" · ")}>{conversationMeta.map((part, index) => <span key={index}>{part}</span>)}</small>}
          </div>
        </div>
        <div className="conversation-header-actions">
          {wikiReader && <button type="button" className="text-button" onClick={() => setWikiReader(null)}>{t("Back to conversation")}</button>}
          {!wikiReader && personal && selectedSession && <Menu.Root modal={false}>
            <Menu.Trigger asChild>
              <button ref={actionTrigger} type="button" className="icon-button conversation-actions-trigger"
                aria-label={t("Conversation actions")} title={t("Conversation actions")}><MoreHorizontal size={22} weight="bold" /></button>
            </Menu.Trigger>
            <Menu.Portal>
              <Menu.Content className="option-list conversation-actions-menu" align="end" sideOffset={6}
                onCloseAutoFocus={(event) => { if (annotationOpen) event.preventDefault(); }}>
                <Menu.Item className="option-item" onSelect={copyHandoff}>
                  <Copy size={15} />{language === "en" ? "Copy handoff prompt" : "复制接手指令"}
                </Menu.Item>
                <Menu.Item className="option-item" onSelect={() => { annotationToSettings.current = false; setAnnotationOpen("annotations"); }}>
                  <Sparkles size={15} />{t("Annotate this conversation")}
                </Menu.Item>
                <Menu.Item className="option-item" onSelect={() => { annotationToSettings.current = false; setAnnotationOpen("wiki"); }}>
                  <BookOpen size={15} />{t("Organize this conversation’s Wiki")}
                </Menu.Item>
              </Menu.Content>
            </Menu.Portal>
          </Menu.Root>}
          <button type="button" className="tool-toggle" ref={detailToggle} aria-label={t(wikiReader ? "In Wiki" : "Conversation details")} aria-controls="desk-detail" aria-expanded={rightOpen}
            onClick={() => { sidebar.closeOverlay(); setRightOpen(!rightOpen); }}><PanelRight size={18} /></button>
        </div>
      </header>
      {!wikiReader && !!transcript?.length && <MemoryTimeline transcript={transcript}
        annotations={annotations} references={references} highlighted={highlighted} onReveal={revealSource} />}
      {wikiReader && <WikiDocument personal={personal} key={wikiReader.slug} slug={wikiReader.slug} revision={revision} tokenRevision={tokenRevision}
        onOpenSource={openWikiSource} onContentChange={onContentChange} harnessLabel={harnessLabel} />}
      {!wikiReader && currentChain?.transcript_partial && <div className="transcript-location">
        <span role="status">{t("Only the saved user messages are available for this conversation.")}</span>
      </div>}
      {!wikiReader && raw?.historyIncomplete && raw.id === sessionId && <div className="transcript-location">
        {t("Part of the earlier Codex history is unavailable.")}
      </div>}
      {!wikiReader && (highlighted || locationState === "missing") && <div className="transcript-location">
        <span role="status"><Crosshair size={16} />
          {locationState === "missing" ? t("Could not verify the passage in this conversation.")
            : locationState === "locating" ? t("Locating passage…")
            : mapped ? t("Original turn {0} · merged turn {1}", [sourceTurn, pageTurn])
            : pageTurn !== null ? t(locationState === "away" ? "Turn {0}" : "Viewing turn #{0}", [pageTurn])
            : t("Viewing saved excerpt")}
        </span>
        {locationState === "away" && <button type="button" className="text-button"
          onClick={() => revealSource(highlighted, false, pendingJump.source)}>{t("Return to passage")}</button>}
        <button className="text-button" type="button" onClick={backToLatest}>{t("Back to latest")}<ArrowDown size={14} /></button>
      </div>}
      <div className="transcript-scroll" hidden={!!wikiReader} ref={transcriptView} onScroll={(event) => {
        const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
        setAwayFromLatest(scrollHeight - scrollTop - clientHeight > 150);
      }}>
        <SessionTranscript key={sessionId} session={selectedSession} transcript={transcript} traeSummaries={currentChain?.trae_summaries} from={from} onEarlier={() => {
          const scroll = transcriptView.current;
          earlierAnchor.current = { height: scroll.scrollHeight, top: scroll.scrollTop };
          setVisibleTurns((count) => count + 44);
        }}
          pendingTranscript={pendingTranscript} unavailable={personal && !pendingTranscript && !transcript?.length} memories={memories} quotes={quotes}
          references={references} highlighted={highlighted} pulse={pulse} waiting={selected ? !currentChain && !chainFailed : loading} indexError={indexError}
          formatTurnTime={fmt} onCheckSources={personal && onOpenSettings ? () => onOpenSettings("sources") : undefined}
          onAddNote={personal && selectedSession ? (turn, trigger, anchor = trigger.getBoundingClientRect()) => {
            const owner = originalSession(turn, sessionId);
            const localTurn = originalTurn(turn);
            setNoteTarget((current) => current?.sessionId === owner && current.turn.turn_index === localTurn
              ? current
              : { turn: { ...turn, turn_index: localTurn }, displayTurn: turn.turn_index, trigger, anchor, sessionId: owner,
                title: titleFor(selectedSession), project: projectName(selectedSession) });
          } : undefined} />
      </div>
      {!wikiReader && awayFromLatest && !highlighted && !!transcript?.length && <button type="button" className="transcript-latest secondary-button" onClick={backToLatest}><ArrowDown size={14} />{t("Back to latest")}</button>}
    </div>
    {handoffNotice && <div className="toast-stack" role="status">{handoffNotice.text}</div>}
    <WorkspacePanel id="desk-detail" side="right" open={rightOpen} modal={notesModal} resize={right}
      singleToggle={personal} onOpenChange={personal ? setRightOpen : undefined}
      label={t(wikiReader ? "In Wiki" : "Conversation details")} className="transcript-panel" triggerRef={detailToggle} onClose={() => setRightOpen(false)}
      title={<h2 className="memory-notes-title"><BookOpen size={15} />{t(wikiReader ? "In Wiki" : "Memory notes")}</h2>}>
      {contentChange && <ContentNotice key={`${contentChange.id}:${contentChange.deleting}`} change={contentChange} onRestore={onContentChange} onDismiss={() => setContentChange(null)} />}
      <div className="annotations-pane">
        {!wikiReader && (
          <div className="annotation-controls">
            <SegmentedControl label={t("Filter memories")} value={filter} items={[
              { value: "active", label: t("Active") }, { value: "wiki", label: t("In Wiki") }, { value: "all", label: t("All") },
            ]} onChange={setFilter} />
          </div>
        )}
        {wikiReader || filter === "wiki" ? <WikiPages library={wikiLibrary} selected={wikiReader?.slug} onSelect={(slug) => {
          if (wikiReader) {
            setWikiReader({ ...wikiReader, slug });
            if (notesModal) setNotesDrawerOpen(false);
          } else openWiki(slug);
        }} /> : <>
          <div className="annotation-list" ref={annotationList}>
            {annotations.map((memory) => {
              const target = references.get(memory.id);
              const turn = target?.startsWith("session-turn-") ? target.slice("session-turn-".length) : null;
              return <article className="annotation-item" key={memory.id} data-highlighted={!!target && highlighted === target}>
                <header><time>{fmt(memory.created_at)}</time>
                  {memory.replaced_by ? <small>{t("Superseded")}</small> : (status[memory.status] || outsideValidity(memory)) && <small>{t(status[memory.status] || outsideValidity(memory))}</small>}
                  {target && <button className="origin-link" type="button" aria-current={highlighted === target ? "location" : undefined}
                    title={t(turn !== null ? "Jump to the original message" : "Open the saved evidence excerpt")}
                    onClick={() => revealSource(target)}>{turn !== null ? t("Go to turn #{0}", [turn]) : t("View excerpt")}<ArrowUpRight size={13} /></button>}
                  <ContentActions personal={personal} kind="memory" id={memory.id} title={memoryLabel(memory.line)} onChange={onContentChange} />
                </header>
                <MemoryCard id={memory.id} value={memory.line} compact noteText={memory.note_text}
                  sourceText={cleanText(quotes[memory.id] ?? memory.source_evidence)} />
                <footer>
                  {personal && <Evidence memoryId={memory.id} onOpenSource={source => {
                    if (source.session_id === sessionId && source.turn_index != null)
                      setRequestedSource({ sessionId, turnIndex: source.turn_index, passage: source.quote });
                    else openWikiSource(source);
                  }}/>}
                  {memory.wiki_slug && <button type="button" className="text-button" onClick={() => openWiki(memory.wiki_slug)}><BookOpen size={14} />{t("Open Wiki")}</button>}
                  {memory.replacement_session && <button type="button" className="text-button" onClick={() => {
                    selectSession(memory.replacement_session, true);
                    setRequestedSource({ sessionId: memory.replacement_session, memoryId: memory.replaced_by });
                  }}>{t("View replacement")}</button>}
                  <button type="button" className="icon-button" aria-label={t("Show in graph")} title={t("Show in graph")} onClick={() => onOpenGraph({ nodeId: "memory:" + memory.id })}><Network size={15} /></button>
                </footer>
              </article>;
            })}
            {!annotations.length && !pageFailed && <p className="panel-empty" role="status">{t(chainFailed ? "Memory notes are temporarily unavailable" : morePages || (sessionId && !currentChain) ? "Loading memory notes…" : "No memory notes in this view")}</p>}
            {morePages && <div ref={annotationTail} className="annotation-page-tail" aria-hidden="true" />}
            {pageFailed && <div className="annotation-page-error"><button type="button" className="text-button" onClick={() => setPageFailure(null)}>{t("Retry loading notes")}</button></div>}
          </div>
          {selectedSession && onAskAboutSession && <button type="button" className="ask-about-session text-button" onClick={() => onAskAboutSession({ id: sessionId, title: titleFor(selectedSession) })}><ArrowUpRight size={15} />{t("Ask about this conversation")}</button>}
        </>}
      </div>
    </WorkspacePanel>
    {active && noteTarget && <TurnNote key={noteTarget.sessionId + ":" + noteTarget.turn.turn_index}
      target={noteTarget} drafts={noteDrafts} onClose={() => setNoteTarget((current) => current === noteTarget ? null : current)} onSaved={() => {
        setRevision((value) => value + 1);
        if (sessionId === noteTarget.sessionId || loadedSegments?.includes(noteTarget.sessionId)) {
          setFilter("active");
          setWikiReader(null);
          setRightOpen(true);
        }
      }} />}
    {personal && annotationOpen && selectedSession && <Dialog.Root open onOpenChange={(open) => { if (!open) setAnnotationOpen(null); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="modal-backdrop" />
        <Dialog.Content className="settings-modal settings-dialog session-annotation-dialog" onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (!annotationToSettings.current) actionTrigger.current?.focus();
        }}>
          <header>
            <div><Dialog.Title>{t(annotationOpen === "wiki" ? "Organize this conversation’s Wiki" : "Annotate this conversation")}</Dialog.Title>
              <Dialog.Description>{titleFor(selectedSession)}</Dialog.Description></div>
            <Dialog.Close className="icon-button" aria-label={t("Close")}><X size={17} /></Dialog.Close>
          </header>
          {annotationOpen === "wiki" ? <SessionWikiActions key={sessionId} sessionId={sessionId}
            onOpenWiki={(slug) => { setAnnotationOpen(null); openWiki(slug); }} onOpenModels={() => {
              annotationToSettings.current = true;
              setAnnotationOpen(null);
              onOpenSettings?.("models");
            }} /> : <AnnotationActions key={sessionId} sessionId={sessionId} available={transcriptAvailable && !currentChain?.transcript_partial} review
            onDismiss={() => setAnnotationOpen(null)} onOpenModels={() => {
              annotationToSettings.current = true;
              setAnnotationOpen(null);
              onOpenSettings?.("models");
            }} />}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>}
  </section>;
}
