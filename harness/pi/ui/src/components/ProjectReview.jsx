import { useEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, BookOpen, ChevronDown, Folder, History, NotePencil, Search } from "../icons.js";
import { GitBranchIcon } from "@phosphor-icons/react/dist/csr/GitBranch";
import { ArrowsClockwiseIcon } from "@phosphor-icons/react/dist/csr/ArrowsClockwise";
import { ResizeHandle, useResizableWidth } from "./WorkspacePanel.jsx";
import HarnessIcon from "./HarnessIcon";
import { harnessBrand } from "./harnessBrands.js";
import Evidence from "./Evidence";
import HelpTip from "./HelpTip.jsx";
import { describeMemory, previewText } from "./memoryText.js";
import "./projectReview.css";

const endpoint = "/v1/personal/project-review";
const verdict = {
  observed: "Latest recorded checks passed", failed: "Check failed", changed: "Changes after last check",
  partial: "Incomplete evidence", unverified: "No check recorded",
  passed: "Passed", unknown: "Unknown result",
};
const kinds = { decision: "Decision", rule: "Rule", open: "Open question", note: "Note" };
const actions = { add: "Added", delete: "Deleted", update: "Edited" };

function useRead(path, active, revision) {
  const [state, setState] = useState(null);
  useEffect(() => {
    if (!active || !path) return;
    const controller = new AbortController();
    daemonRequest(path, { signal: controller.signal }).then(data => {
      if (!controller.signal.aborted) setState({ path, revision, data });
    }).catch(() => {
      if (!controller.signal.aborted) setState({ path, revision, failed: true });
    });
    return () => controller.abort();
  }, [path, active, revision]);
  return state?.path === path && state?.revision === revision ? state : {};
}

function Stamp({ at }) {
  const { language } = useT();
  return at ? <time>{new Date(at * 1000).toLocaleString(language, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })}</time> : null;
}

function Picker({ title, label, children, footer }) {
  const { t } = useT();
  const [search, setSearch] = useState("");
  const ref = useRef(null);
  const options = children(search.trim().toLowerCase(), close);
  function close() { ref.current.open = false; setSearch(""); }
  return <details className="pr-picker" ref={ref} onKeyDown={e => {
    if (e.key === "Escape") { close(); ref.current.firstElementChild.focus(); }
  }} onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) close(); }}>
    <summary aria-label={label} title={label}>{title}<ChevronDown size={16}/></summary>
    <div className="pr-options">
      <label><Search size={16}/><input type="search" aria-label={label} placeholder={t(footer ? "Search this page" : "Search")}
        value={search} onChange={e => setSearch(e.target.value)} /></label>
      <div>{options.length ? options : <p className="pr-tip">{t("No matches")}</p>}</div>
      {footer?.(close)}
    </div>
  </details>;
}

function ObservedWork({ task, onTurn, source }) {
  const { t } = useT();
  const jump = turn => <button className="pr-ref" onClick={() => onTurn(turn)}
    title={t("Original source")}>{t("Turn")} {turn}<ArrowUpRight size={14}/></button>;
  const quotes = (rows, name) => rows.length > 0 && <section>
    <h3>{t(name)}</h3>
    {rows.map(c => <p key={c.text}>{c.text} {jump(c.turn)}</p>)}
  </section>;
  return <article className="pr-task">
    <header><div className="pr-row"><strong>{t("Your request")}</strong><Stamp at={task.at}/>{jump(task.turn)}</div>
      <h2 className={task.request.length > 120 ? "pr-long-request" : undefined}>
        {task.request.replace(/(?:^|\s)#\s+\*\*([^*]+)\*\*$/u, " $1").trim()}
      </h2>
    </header>
    {quotes(task.choices, "Choices in the reply")}
    {!task.choices.length && task.result && quotes([task.result], "Agent reply")}
    {!task.result && <p className="pr-tip">{t("No readable reply yet.")}</p>}
    <section>
      <div className="pr-row"><h3>{t("Execution evidence")}</h3><span className="pr-badge" data-state={task.status}>{t(verdict[task.status])}</span></div>
      {task.files.length > 0 && <details className="pr-files">
        <summary>{t("Recorded file changes")} · {task.files.length} <ChevronDown size={14}/></summary>
        {task.files.map((file, i) => <div key={i}><small>{t(actions[file.action])}</small><code>{file.file}</code></div>)}
      </details>}
      {task.checks.map((c, i) => <div key={c.record} className="pr-check">
        <small>{i+1}</small>
        <strong>{c.command}</strong>
        <span>{c.passed != null && c.passed + " " + t("passed")}{c.failed != null && " · " + c.failed + " " + t("failed")}</span>
        <span data-state={c.status}>{t(c.status === "passed" && task.checks.slice(0,i).some(v => v.command === c.command && v.status === "failed")
          ? "Later run passed" : verdict[c.status])}</span>
      </div>)}
      <p className="pr-tip">{t(source === "dialogue" ? "Only dialogue was available. Execution could not be checked." :
        "Only recognized log events are shown. Check the actual changes before signing off.")}</p>
    </section>
    {quotes(task.gaps, "Caveats in the reply")}
    {!!task.claims.length && <details className="pr-claims"><summary>{t("Agent claims")} · {task.claims.length} <ChevronDown size={14}/></summary>
      {task.claims.map(c => <p key={c.text}>{c.text} {jump(c.turn)}</p>)}
    </details>}
    {task.result && !!task.choices.length && ![...task.claims, ...task.choices, ...task.gaps].some(c => c.text === task.result.text)
      && quotes([task.result], "Last reply excerpt")}
  </article>;
}

const wikiStates = {
  current: "Current record", consolidated: "Historical source", expired: "Expired", future: "Not yet in effect",
  conflict: "Conflicting accounts", superseded: "Superseded", replaced: "Superseded", compacted: "Compacted",
};
const noteText = text => /^\[[A-Z0-9]+\]/.test(text) ? describeMemory(text).fact || text : text;

function ImportTopic({ project, refresh }) {
  const { t } = useT();
  const [path, setPath] = useState(project.paths.length === 1 ? project.paths[0] : "");
  const [text, setText] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);

  async function readFile(event) {
    const file = event.target.files?.[0];
    setText(""); setError("");
    if (!file) return;
    setBusy(true);
    try {
      if (!/\.(md|markdown)$/i.test(file.name) || file.size > 524288) throw Error();
      const value = new TextDecoder("utf-8", {fatal:true}).decode(await file.arrayBuffer());
      if (!value.trim() || value.includes("\0") || /<!--\s*src:|## 会话来源/.test(value)) throw Error();
      setText(value);
    } catch {
      setError(t("Choose a UTF-8 Markdown file up to 512 KiB without Amem source markers."));
    } finally { setBusy(false); }
  }
  async function save() {
    if (!path || !text || busy) return;
    setBusy(true); setError("");
    try {
      await daemonRequest(endpoint + "/import", { method: "POST", body: {
        project: project.id, workspace_path: path, content: text, confirmed: true,
      }});
      refresh();
    } catch (e) {
      setError(t(e.message.startsWith("Daemon 409") ? "Already imported. Check the Wiki and trash." : "Could not apply the change. Try again."));
    } finally { setBusy(false); }
  }

  return <details className="pr-import">
    <summary><BookOpen size={15}/> {t("Import Markdown")}</summary>
    <p>{t("Add a local copy to this project. Agents can find it as background. It will not create a decision or change the original file.")}</p>
    {project.paths.length === 1 ? <small>{path}</small> :
      <select aria-label={t("Choose a workspace")} value={path} onChange={e => setPath(e.target.value)} disabled={busy}>
        <option value="">{t("Choose a workspace")}</option>
        {project.paths.map(v => <option key={v} value={v}>{v}</option>)}
      </select>}
    <input type="file" accept=".md,.markdown" aria-label={t("Import Markdown")} disabled={busy} onChange={readFile}/>
    {text && <><pre>{text}</pre>
      <button className="primary-button" disabled={busy || !path} onClick={save}>{t("Confirm import to {0}", [project.name])}</button></>}
    {error && <p role="alert">{error}</p>}
  </details>;
}

function Topics({ page, onOpenSource }) {
  const { t } = useT();
  const topics = page.wikis || [];
  if (!topics.length) return <p className="pr-tip">{t("No project topics yet. Organize related project notes into a Wiki. Conversation pages stay with their sessions.")}</p>;
  return <>
    <p className="pr-tip">{t("Read a topic for the background. Check the linked records before using a decision today.")} {page.wikis_partial && t("Only a selection is shown.")}</p>
    {topics.map(topic => {
      const sources = topic.sources || [];
      const review = sources.some(s => !["current", "consolidated"].includes(s.state) || s.changed);
      const historical = sources.some(s => s.state === "consolidated");
      return <section key={topic.slug} className="pr-topic">
        <div className="pr-row">
          <h3><button className="pr-topic-link" onClick={() => onOpenSource({ wikiSlug: topic.slug })}>
            {topic.title || topic.slug}<ArrowUpRight size={15}/>
          </button></h3>
          <Stamp at={topic.at}/>
        </div>
        {topic.slug.includes("/concepts/import-") && <small>{t("Imported reference")}</small>}
        {topic.summary && topic.summary !== topic.title && <p>{previewText(topic.summary)}</p>}
        {sources.length ? <details>
          <summary>
            <ChevronDown size={14}/>{t("Linked records")} · {sources.length}
            {review ? <small>{t("Check cited passages")}</small> :
              historical && <small>{t("Historical citations")}</small>}
          </summary>
          {sources.map(source => <div key={source.memory_id} className="pr-topic-source">
            <div className="pr-row">
              <strong>{t(wikiStates[source.state] || "Historical source")}</strong>
              {source.changed && <small>{t("Updated since inclusion")}</small>}
              <Evidence memoryId={source.memory_id}
                onOpenSource={r => onOpenSource({sessionId:r.session_id, turnIndex:r.turn_index, passage:r.quote})}/>
            </div>
            <p>{noteText(source.text)}</p>
          </div>)}
        </details> : <small>{t("No linked records available here.")}</small>}
        {topic.sources_partial && <small>{t("Some sources are unavailable or omitted.")}</small>}
      </section>;
    })}
  </>;
}

const origins = { inference: "Model inference", annotation: "Conversation note", recorded: "Recorded" };

function DecisionChanges({ page, onOpenSource }) {
  const { t } = useT();
  if (!page.changes?.length) return null;
  const conflicts = page.changes.filter(c => c.relation === "conflict").length;
  return <details className="pr-changes">
    <summary>{t("Decision history")} · {page.changes.length}
      {!!conflicts && <small>{t("{0} to reconcile", [conflicts])}</small>} <ChevronDown size={14}/>
    </summary>
    {page.changes_partial && <p className="pr-tip">{t("Only a selection is shown.")}</p>}
    {page.changes.map(c => {
      const disputed = c.relation === "conflict";
      const inferred = c.from.origin === "inference" || c.to.origin === "inference";
      const reason = c.reason?.trim();
      const usable = reason && !/^<(?:conversation_history_summary|system-reminder|environment_context|app-context)\b/i.test(reason);
      return <section className="pr-note" key={c.from.memory_id}>
        <div className="pr-row"><strong>{t(disputed ? "Conflicting accounts" : inferred ? "Possible change · check the original" : "Decision changed")}</strong><Stamp at={c.at}/></div>
        {[c.from, c.to].map((n,i) => <div className="pr-step" key={n.memory_id}>
          <div className="pr-row"><b>{t(i ? "Later" : "Earlier")}</b>
            {inferred ? t(origins[n.origin]) : !disputed && t(wikiStates[n.state] || "Historical source")}
            <Evidence memoryId={n.memory_id} onOpenSource={r => onOpenSource({ sessionId:r.session_id, turnIndex:r.turn_index, passage:r.quote })}/>
          </div>
          <p>{noteText(n.text)}</p>
        </div>)}
        <p className="pr-tip">{usable ? t(inferred ? "Suggested connection" : "Recorded reason") + " · " + reason : t("No reason recorded.")}</p>
      </section>;
    })}
  </details>;
}

function Notes({ page, onOpenSource, offset, onChoose }) {
  const { t } = useT();
  const [kind, setKind] = useState("");
  const notes = page.notes.filter(n => !kind || n.kind === kind);
  const progress = page.sessions.filter(s => s.progress && s.progress !== s.title);
  return <>
    <DecisionChanges page={page} onOpenSource={onOpenSource}/>
    {!!progress.length && <details className="pr-progress" open={!page.notes.length}>
      <summary>{t("Session updates")} · {progress.length} <ChevronDown size={14}/></summary>
      {progress.map(s => <button key={s.id} onClick={() => onChoose(s.id)}>
        <div className="pr-row"><HarnessIcon agent={s.agent} size={18}/><b>{previewText(s.title) || harnessBrand(s.agent).label}</b><Stamp at={s.at}/></div>
        <p>{previewText(s.progress)}</p>
      </button>)}
    </details>}
    <div className="pr-note-toolbar">
      <div className="pr-filters">{["", ...Object.keys(kinds)].map(k =>
        <button key={k} aria-pressed={k === kind} onClick={() => setKind(k)}>{t(kinds[k] || "All")}</button>)}</div>
      <div className="pr-note-scope">
        {page.partial && <small>{t("Only a selection is shown.")}</small>}
        <HelpTip label={t("Which notes are shown?")}>
          {t(offset ? "Only current notes linked to this page’s conversations are shown." :
            "The first page combines recent project notes with current notes linked to the conversations listed here.")}
        </HelpTip>
      </div>
    </div>
    {notes.map(note => <section key={note.id} className="pr-note">
      <div className="pr-row"><strong>{t(kinds[note.kind])}</strong>{origins[note.origin] && <small>{t(origins[note.origin])}</small>}<Stamp at={note.at}/>
        <Evidence memoryId={note.id} onOpenSource={r => onOpenSource({ sessionId: r.session_id, turnIndex: r.turn_index, passage: r.quote })}/></div>
      <p>{noteText(note.text)}</p>
      {note.wiki_slug && <button className="pr-note-wiki" onClick={() => onOpenSource({ wikiSlug: note.wiki_slug })}>
        <BookOpen size={15}/>{page.wikis?.find(w => w.slug === note.wiki_slug)?.title || t("Open Wiki")}<ArrowUpRight size={13}/>
      </button>}
    </section>)}
    {!notes.length && <p className="pr-tip">{t("No current project notes here. You can still review conversations.")}</p>}
  </>;
}

export default function ProjectReview({ active, onOpenSource }) {
  const { t } = useT();
  const layout = useRef(null);
  const pane = useResizableWidth("amem-project-list-w", 284, 232, 520);
  const [space, setSpace] = useState(0);
  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setSpace(Math.floor(entry.contentRect.width)));
    observer.observe(layout.current);
    return () => observer.disconnect();
  }, []);
  const maxWidth = Math.max(pane.minWidth, Math.min(pane.maxWidth, space - 488));
  const width = Math.min(pane.width, maxWidth);
  const [rev, setRev] = useState(0);
  const [id, setId] = useState("");
  const [offset, setOffset] = useState(0);
  const [session, setSession] = useState("");
  const [turn, setTurn] = useState(null);
  const [cursors, setCursors] = useState([]);
  const [notes, setNotes] = useState(null);
  const feed = useRef(null);
  const [background, setBackground] = useState(false);
  const catalog = useRead(endpoint + "?background=" + background, active, rev);
  const projects = catalog.data?.projects || [];
  const project = projects.find(p => p.id === id) || projects[0];
  const list = useRead(project && endpoint + "?" + new URLSearchParams({ project: project.id, offset, background }), active, rev);
  const page = list.data?.page;
  const sessions = page?.sessions || [];
  const work = sessions.find(s => s.id === session) || sessions[0];
  const params = work && new URLSearchParams({ project: project.id, session_id: work.id });
  if (params && cursors.length) params.set("before", cursors[cursors.length - 1]);
  const review = useRead(work && endpoint + "/tasks?" + params, active && !notes, rev);
  const older = review.data?.older;
  const paging = (older || cursors.length) ? close => {
    function move(to) { close(); setTurn(null); setCursors(to); }
    return <footer className="pr-pages">
      <button disabled={!older} onClick={() => move([...cursors, older])}>{t("Earlier requests")}</button>
      <button disabled={!cursors.length} onClick={() => move(cursors.slice(0,-1))}>{t("Later requests")}</button>
    </footer>;
  } : undefined;
  const tasks = review.data?.tasks || [];
  const current = tasks.find(item => item.turn === turn) || tasks[0];
  useEffect(() => { if (feed.current) feed.current.scrollTop = 0; }, [project?.id, offset, work?.id, current?.turn, notes]);
  function chooseWork(next) { setCursors([]); setSession(next); setTurn(null); setNotes(null); }
  function pageAt(next) { setCursors([]); setOffset(next); setSession(""); setTurn(null); }
  const failed = catalog.failed || list.failed || (!notes && review.failed);
  const refresh = () => { pageAt(0); setRev(n => n + 1); };
  const notice = <p className="pr-tip" role={failed ? "alert" : "status"}>{failed ? t("Review unavailable. Refresh to check the current project scope.") : t("Loading…")}</p>;
  return <div className="project-review" ref={layout} style={{ "--project-list-width": width + "px" }}>
    <aside>
      <div className="pr-row"><h1>{t("Project memory")}</h1>
        <button className="icon-button indexed-filter" aria-label={t("Include background and earlier segments")} title={t("Include background and earlier segments")}
          aria-pressed={background} onClick={() => { setBackground(value => !value); pageAt(0); }}><GitBranchIcon size={17}/></button>
        <button className="icon-button" aria-label={t("Refresh")} title={t("Refresh")} onClick={refresh}><ArrowsClockwiseIcon size={17}/></button></div>
      {project && <Picker label={t("Choose project")} title={<><Folder size={18}/><b>{project.name}</b></>}>
        {(q, close) => projects.filter(p => [p.name, ...p.paths].join(" ").toLowerCase().includes(q)).map(p => <button key={p.id}
          aria-current={project.id === p.id} onClick={() => {close(); setId(p.id); pageAt(0);}}>
          <b>{p.name}</b><small>{p.paths.join(" · ")}</small></button>)}
      </Picker>}
      {project && <div className="pr-path" title={project.paths.join("\n")}>{project.paths.join(" · ")}</div>}
      <div key={project?.id + ":" + offset} className="pr-list">{sessions.map(s => <button key={s.id} aria-current={s.id === work?.id && !notes} onClick={() => chooseWork(s.id)}>
        <b title={s.title}>{s.title || (work?.id === s.id && !cursors.length && tasks[0]?.request) || t("Untitled session")}</b>
        <div className="pr-row"><HarnessIcon agent={s.agent} size={17}/>{harnessBrand(s.agent).label}{s.background && " · " + t("Background")}<Stamp at={s.at}/></div>
      </button>)}</div>
      {project && <div className="pr-pages"><button disabled={!offset} onClick={() => pageAt(Math.max(0, offset - 24))}>{t("Previous")}</button>
        <span>{offset + Number(!!sessions.length)}–{offset + sessions.length} / {project.count}</span>
        <button disabled={!page?.more} onClick={() => pageAt(list.data.next_offset)}>{t("Next")}</button></div>}
    </aside>
    <ResizeHandle side="left" width={width} minWidth={pane.minWidth} maxWidth={maxWidth}
      onChange={value => pane.setWidth(Math.min(value, maxWidth))} onReset={pane.reset}
      onResizingChange={pane.setResizing} />
    <main>
      <div className="pr-tabs">
        <button aria-pressed={!notes} onClick={() => setNotes(null)}><History size={17}/>{t("Work review")}</button>
        <button aria-pressed={notes === "notes"} onClick={() => setNotes("notes")}><NotePencil size={17}/>{t("Project notes")}</button>
        <button aria-pressed={notes === "wiki"} onClick={() => setNotes("wiki")}><BookOpen size={17}/>{t("Project Wiki")}</button>
        {!notes && current && <Picker label={t("Choose request")} footer={paging} title={<b>{t("Requests")} {review.data.through - tasks.indexOf(current)}/{review.data.total}</b>}>
          {(q, close) => tasks.filter(item => item.request.toLowerCase().includes(q)).map(item => <button key={item.turn}
            data-task={item.turn} aria-current={item === current} onClick={() => {close(); setTurn(item.turn);}}>
            <small>{t("Turn")} {item.turn} · <Stamp at={item.at}/></small><b>{item.request}</b></button>)}
        </Picker>}
      </div>
      <div className="pr-feed" ref={feed}>
        {catalog.data && !project ? <p className="pr-tip">{t("No project sessions yet. Check Agent sources in settings.")}</p> :
          !page ? notice : notes === "wiki" ? <>
            <ImportTopic key={project.id} project={project} refresh={() => setRev(r => r + 1)}/>
            <Topics key={project.id + "-topics"} page={page} onOpenSource={onOpenSource}/>
          </> :
          notes ? <Notes key={project.id} page={page} offset={offset} onChoose={chooseWork} onOpenSource={onOpenSource}/> :
          !work ? <p className="pr-tip">{t("No sessions on this page.")}</p> : !review.data ? notice :
          !current ? <>
            <p className="pr-tip">{t(review.data.source === "offline" ? "Source unavailable. Check the original log and Agent sources." :
              review.data.source === "unreadable" ? "Could not read this log within the review limits." : "No readable user request found.")}</p>
            {work.progress && <p>{t("Last indexed update")} · {work.progress}</p>}
          </> : <>
            {(review.data.limited || current.partial) && <p className="pr-tip">{t("Only a selection is shown.")}</p>}
            <ObservedWork key={work.id + ":" + current.turn} task={current} source={review.data.source}
              onTurn={turnIndex => onOpenSource({ sessionId: work.id, turnIndex })}/>
          </>}
      </div>
    </main>
  </div>;
}
