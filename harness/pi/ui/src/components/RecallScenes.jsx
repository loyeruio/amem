import { useEffect, useMemo, useState } from "react";
import { ArrowUpRight, BookOpen, ChevronDown } from "../icons.js";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { displayUserQuery, memoryLabel, previewText } from "./memoryText.js";
import ContentActions from "./ContentActions.jsx";
import { WikiNodePreview } from "./WikiBrowser.jsx";
import { harnessStyle } from "./starmapPaths.js";

const roles = { user: "You", assistant: "Assistant", agent_handoff: "Agent handoff" };

function groupScenes(result) {
  const sessions = new Map();
  const notes = [];
  for (const hit of result.memory_hits) {
    const id = hit.source_session_id;
    if (!id) {
      notes.push(hit);
      continue;
    }
    if (!sessions.has(id)) sessions.set(id, { id, hits: [] });
    sessions.get(id).hits.push(hit);
  }
  for (const session of [...(result.session_excerpts ?? []), ...(result.continuity_sessions ?? [])]) {
    const id = session.session_id;
    if (!sessions.has(id)) sessions.set(id, { id, hits: [] });
    sessions.get(id).session ??= session;
  }
  const scenes = [...sessions.values()];
  const selected = result.decision?.status === "excerpt" && sessions.get(result.decision.session_id);
  if (selected) {
    selected.selectedExcerpt = true;
    scenes.splice(scenes.indexOf(selected), 1);
    scenes.unshift(selected);
  }
  return { scenes, notes, wiki: result.wiki_hits };
}

function DecisionHint({ hits }) {
  const { t } = useT();
  const reason = hits.flatMap((hit) => hit.triggered_by ?? []).find((tag) => tag.startsWith("decision:"));
  const label = {
    "decision:supported": "Selected evidence",
    "decision:context": "Check the surrounding conversation",
    "decision:conflict": "Possible conflict · check the sources",
  }[reason];
  return label && <small className="decision-hint">{t(label)}</small>;
}

function RecallScene({ scene, query, open, onToggle, onOpenSource, showNotes = true }) {
  const { t, language } = useT();
  const [indexed, setIndexed] = useState(null);
  const [context, setContext] = useState(null);
  const memoryId = scene.selectedExcerpt ? undefined : scene.hits[0]?.memory_id;
  const id = encodeURIComponent(scene.id);
  useEffect(() => {
    if (!open || scene.selectedExcerpt || indexed !== null) return;
    const controller = new AbortController();
    daemonRequest("/v1/memory/chain/" + id, { signal: controller.signal })
      .then(({ session }) => { if (!controller.signal.aborted) setIndexed(session); })
      .catch(() => { if (!controller.signal.aborted) setIndexed(false); });
    return () => controller.abort();
  }, [open, indexed, id, scene.selectedExcerpt]);
  useEffect(() => {
    if (!open || scene.selectedExcerpt || context !== null) return;
    const controller = new AbortController();
    const params = new URLSearchParams({ q: query });
    if (memoryId) params.set("memory_id", memoryId);
    daemonRequest("/v1/sessions/" + id + "/transcript?" + params, { signal: controller.signal })
      .then((result) => { if (!controller.signal.aborted) setContext(result); })
      .catch(() => { if (!controller.signal.aborted) setContext(false); });
    return () => controller.abort();
  }, [open, context, id, memoryId, query, scene.selectedExcerpt]);

  const session = scene.selectedExcerpt ? scene.session : indexed || scene.session;
  const evidence = [...new Set(scene.hits.map((hit) => previewText(memoryLabel(hit.compact_line))))];
  const product = session?.agent_product ?? scene.hits[0]?.source_agent;
  const mission = session?.mission?.trim() && previewText(memoryLabel(displayUserQuery(product, session.mission)));
  const progress = session?.rolling_digest?.trim() && previewText(memoryLabel(session.rolling_digest));
  const agent = harnessStyle(product);
  const path = session?.workspace_path ?? scene.hits[0]?.workspace_path;
  const project = session?.project_label || path?.split(/[\\/]/).filter(Boolean).at(-1);
  const title = (scene.selectedExcerpt && t("Selected conversation excerpt")) ||
    previewText(displayUserQuery(product, session?.native_title)) || evidence[0] || mission ||
    t("{0} conversation", [agent?.label ?? "Amem"]);
  const anchor = scene.selectedExcerpt ? Number(session?.rolling_digest?.match(/^\[turn (\d+)\]/)?.[1]) : context?.anchor_turn;
  const hasAnchor = Number.isInteger(anchor);
  const turns = hasAnchor && !scene.selectedExcerpt ? context.turns : [];
  const sourceTurn = turns.find((turn) => turn.turn_index === anchor);
  const sourceDate = sourceTurn?.timestamp;
  const passage = scene.selectedExcerpt
    ? session?.rolling_digest?.split(/\n(?=\[turn \d+\])/)[0].replace(/^\[turn \d+\]\s*(?:(assistant|user):\s*)?/, "")
    : sourceTurn?.text;
  const date = sourceDate || session?.last_active_at;
  return <article className="recall-scene" data-open={open}>
    <button type="button" className="recall-scene-heading" onClick={onToggle} aria-expanded={open}>
      <span className="recall-scene-meta">{agent?.label}{project && <> · {project}</>}<DecisionHint hits={scene.hits} /></span>
      <strong>{title}</strong>
      <ChevronDown size={15} aria-hidden="true" />
    </button>
    {open && <div className="recall-scene-body">
      {date > 0 && <p className="recall-scene-date">{t(sourceDate ? "Message from {0}" : "Last active {0}", [
        new Intl.DateTimeFormat(language, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }).format(date * 1000),
      ])}</p>}
      {scene.selectedExcerpt ? <section className="recall-excerpt" data-decision="excerpt">
        {session.rolling_digest.split(/\n(?=\[turn \d+\])/).map((line, index) => {
          const match = /^\[turn (\d+)\]\s*(?:(assistant|user):\s*)?/.exec(line);
          const text = displayUserQuery(product, line.slice(match?.[0].length ?? 0), match?.[2]);
          return <div key={index} className="recall-excerpt-turn" data-anchor={index === 0}>
            {match && <span>{t("Turn {0}", [match[1]])}{match[2] && <> · {t(roles[match[2]])}</>}</span>}
            <p>{previewText(text)}</p>
          </div>;
        })}
      </section> : turns.length > 0 ? <section className="recall-excerpt">
        <h3>{t("From the original conversation")}</h3>
        {turns.map((turn) => <div className="recall-excerpt-turn" key={turn.turn_index} data-anchor={turn.turn_index === context.anchor_turn}>
          <span>{t(roles[turn.role])}{turn.turn_index === context.anchor_turn && <> · {t(context.matched_by === "evidence" ? "Source message" : "Keyword match")}</>}</span>
          <p>{previewText(displayUserQuery(product, turn.text, turn.role))}</p>
        </div>)}
      </section> : context === null ? <p className="recall-scene-status" role="status">{t("Reading original conversation…")}</p> :
        <section className="recall-excerpt">
          <h3>{t("From the conversation index")}</h3>
          {mission && mission !== title && <p><b>{t("Original task")}</b> {mission}</p>}
          {progress && <p><b>{t("Recorded progress")}</b> {progress}</p>}
          {!mission && !progress && <p>{t(showNotes && evidence.length ? "The matching memory is available below." : "No conversation excerpt is available.")}</p>}
        </section>}
      {showNotes && evidence.length > 0 && <section className="recall-scene-notes">
        <h3>{t("What Amem remembered")}</h3>
        <ul>{evidence.slice(0, 3).map((line) => <li key={line}>{line}</li>)}</ul>
      </section>}
      <button type="button" className="recall-scene-link" onClick={() => onOpenSource({
        sessionId: scene.id, memoryId, turnIndex: hasAnchor ? anchor : undefined, passage,
      })}>{t(hasAnchor ? "Open at this message" : "View conversation")}<ArrowUpRight size={14} /></button>
    </div>}
  </article>;
}

export function StarContext({ node, graph, onClose, onOpenSource, onContentChange }) {
  const { t } = useT();
  const [details, setDetails] = useState(null);
  const [expanded, setExpanded] = useState(undefined);
  useEffect(() => {
    if (node.id.startsWith("local:")) return;
    if ((node.node_type === "memory" && !node.live_only) || (node.node_type === "wiki" && node.slug)) return;
    const controller = new AbortController();
    const params = new URLSearchParams({ scope: "all", limit: "32", focus: node.id });
    daemonRequest("/v1/graph/snapshot?" + params, { signal: controller.signal }).then((result) => {
      if (!controller.signal.aborted) setDetails(result);
    }).catch(() => { if (!controller.signal.aborted) setDetails(false); });
    return () => controller.abort();
  }, [node.id, node.node_type, node.live_only, node.slug]);

  if (node.id.startsWith("local:")) {
    const connected = new Set(graph.links.filter((link) => link.source === node.id).map((link) => link.target));
    const sessions = node.source_session_id ? [node] : graph.nodes.filter((item) => item.source_session_id && connected.has(item.id));
    const label = { local_session: "Conversation", local_project: "Project", local_harness: "Harness", local_topic: "关键词" }[node.scope];
    return <section className="recall-scenes star-context">
      {onClose && <button type="button" className="recall-scene-link" onClick={onClose}>← {t("Back to search results")}</button>}
      <header className="star-context-title"><small>{t(label)}</small><h2>{node.label}</h2></header>
      {sessions.slice(0, 8).map((item) => <button className="recall-scene-link" type="button" key={item.id}
        onClick={() => onOpenSource({ sessionId: item.source_session_id })}>
        {item.id === node.id ? t("Open conversation") : item.label} <ArrowUpRight size={13} />
      </button>)}
    </section>;
  }
  const memory = node.node_type === "memory";
  const cue = node.node_type === "cue";
  const actual = details?.nodes?.find((entry) => entry.id === node.id) ?? node;
  if (actual.node_type === "wiki" && actual.slug) {
    return <WikiNodePreview node={actual} onClose={onClose} onOpenSource={onOpenSource}
      onContentChange={onContentChange} revision={actual.label} />;
  }
  const title = memory ? memoryLabel(actual.label) : actual.label;
  const neighbors = new Set();
  for (const link of [...graph.links, ...(details?.links ?? [])]) {
    if (link.edge_type !== (cue ? "contains" : "distilled_to")) continue;
    if (link.source === node.id) neighbors.add(link.target);
    if (link.target === node.id) neighbors.add(link.source);
  }
  const related = memory ? [actual] : [...new Map([...graph.nodes, ...(details?.nodes ?? [])]
    .filter((entry) => neighbors.has(entry.id) && entry.node_type === "memory").map((entry) => [entry.id, entry])).values()];
  const { scenes, notes } = groupScenes({ wiki_hits: [], memory_hits: related.map((entry) => ({
    memory_id: entry.id.slice("memory:".length), source_session_id: entry.source_session_id,
    source_agent: entry.source_agent, compact_line: entry.label,
  })) });
  const active = expanded === undefined ? (memory ? scenes[0]?.id : null) : expanded;

  return <section className="recall-scenes star-context">
    {onClose && <button type="button" className="recall-scene-link" onClick={onClose}>← {t("Back to search results")}</button>}
    <header className="star-context-title">
      <div className="content-actions-heading"><small>{t(memory ? "Saved memory" : cue ? "关键词" : "Wiki page")}</small>
        {!cue && !actual.live_only && (memory || actual.slug) && <ContentActions kind={memory ? "memory" : "wiki"}
          id={memory ? actual.id.slice("memory:".length) : actual.slug} title={title} onChange={onContentChange} />}
      </div>
      <h2>{title}</h2>
      {cue && related.length > 0 && <small className="star-context-links">
        {t("Memories linked to this keyword · {0}", [related.length])}
      </small>}
    </header>
    {scenes.length > 0 && <h2>{t(memory ? "Where it came from" : "Conversations behind this star")}</h2>}
    {scenes.slice(0, 6).map((scene) => <RecallScene key={scene.id} scene={scene} query={cue ? title : ""} open={active === scene.id}
      showNotes={!memory} onToggle={() => setExpanded(active === scene.id ? null : scene.id)} onOpenSource={onOpenSource} />)}
    {!memory && notes.slice(0, 4).map((note) => <p className="star-context-note" key={note.memory_id}>{previewText(memoryLabel(note.compact_line))}</p>)}
    {!scenes.length && (memory || !notes.length) && <p className="recall-scene-status" role="status">
      {t((!memory || node.live_only) && details === null ? "Looking for the original context…" : "No source conversation is linked here.")}</p>}
  </section>;
}

function DecisionSummary({ review }) {
  const { t } = useT();
  const label = {
    excerpt: "Direct conversation match",
    memory: "Matching memory found",
    context: "Check the surrounding conversation",
    conflict: "Possible conflict · check the sources",
    insufficient: "No clear answer · original order kept",
    unavailable: "Decision model unavailable · original order kept",
  }[review?.status];
  if (!label) return null;
  return <div className="decision-summary" role="status">
    <span>{t(label)}</span>
    <small>{t("Decision model · {0} candidates · {1} ms", [review.candidates, review.elapsed_ms])}</small>
  </div>;
}

export default function RecallScenes({ request, running, failed, onOpenSource, onContentChange }) {
  const { t } = useT();
  const [expanded, setExpanded] = useState(undefined);
  const result = request?.result;
  const groups = useMemo(() => result && groupScenes(result), [result]);
  if (running || failed) return <div className="recall-scenes-empty" role="status">
    {t(running ? "Looking for the original context…" : "Search is temporarily unavailable. Try again.")}
  </div>;
  if (!groups) return <div className="recall-scenes-idle">
    <p>{t("Search to see matching conversations and excerpts.")}</p>
  </div>;
  const { scenes, notes, wiki } = groups;
  const active = expanded === undefined ? scenes[0]?.id : expanded;
  if (!scenes.length && !notes.length && !wiki.length) return <div className="recall-scenes-empty" role="status">
    <DecisionSummary review={result.decision} />
    <p>{t("No saved context for “{0}”.", [request.query])}</p>
    <small>{t("Try a synonym or add a project name.")}</small>
  </div>;
  return <div className="recall-scenes">
    <DecisionSummary review={result.decision} />
    {scenes.length > 0 && <h2>{t("Conversations matching “{0}”", [request.query])}</h2>}
    {scenes.map((scene) => <RecallScene key={scene.id} scene={scene} query={request.query} open={active === scene.id}
      onToggle={() => setExpanded(active === scene.id ? null : scene.id)} onOpenSource={onOpenSource} />)}
    {notes.length > 0 && <section className="recall-scene-secondary">
      <h2>{t("Other saved memories")}</h2>
      {notes.map((note) => <div className="content-actions-heading" key={note.memory_id}>
        <p>{previewText(memoryLabel(note.compact_line))}<DecisionHint hits={[note]} /></p><ContentActions kind="memory" id={note.memory_id} title={memoryLabel(note.compact_line)} onChange={onContentChange} />
      </div>)}
    </section>}
    {wiki.length > 0 && <section className="recall-scene-secondary">
      <h2>{t("Related Wiki pages")}</h2>
      {wiki.map((page) => <article key={page.wiki_id}>
        <button type="button" className="recall-scene-link" onClick={() => onOpenSource({ wikiSlug: page.slug })}>
          <BookOpen size={14} />{page.title}<ArrowUpRight size={13} /></button>
        {page.compact_summary && <p>{previewText(memoryLabel(page.compact_summary))}</p>}
      </article>)}
    </section>}
  </div>;
}
