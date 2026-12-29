import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { History, X, ArrowUpRight } from "../icons.js";
import { describeMemory } from "./memoryText.js";
import "./evidence.css";

const status = {
  current: "In effect", expired: "Expired", future: "Not in effect yet",
  superseded: "Superseded", conflict: "Conflicting evidence", compacted: "Compacted", consolidated: "In Wiki",
  recorded: "Saved note", annotation: "Turn annotation", inference: "Inferred from conversation",
  reviewed: "Verification recorded", edited: "Edited note", user: "Your words",
  assistant: "Assistant response", agent_handoff: "Agent handoff",
};
const sources = {
  matched: "Original turn matches",
  changed: "The original turn changed. Check the conversation before relying on this note.",
  missing: "The indexed log file could not be found.",
  offline: "The source is offline or unavailable on this device.",
  session_only: "The source conversation is known, but the exact turn was not recorded.",
  unrecorded: "No original conversation was recorded.",
  legacy: "Older note. The excerpt matches, but the full turn has no saved signature.",
};
const format = (ts, language) => new Date(1000 * ts).toLocaleString(language === "en" ? "en" : "zh-CN",
  { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
const plain = (line) => /^\[[A-Z0-9]+\]/.test(line) ? describeMemory(line).fact || line : line;

export function Revisions({ history, wiki = false }) {
  const { t, language } = useT();
  if (!history?.entries?.length) return null;
  return <section className="evidence-revisions">
    <h3>{t(wiki ? "Wiki summary history" : "Edit history")}</h3>
    {history.entries.map((item, index) => <details key={item.at + "-" + index} open={index === 0 && !wiki}>
      <summary>{format(item.at, language)} · {item.reason || t("No reason recorded")}</summary>
      <div className="evidence-diff">
        <small>{t("Before")}</small><p>{item.before}</p>
        <small>{t("After")}</small><p>{item.after}</p>
        {item.verification && <><small>{t("Verification evidence")}</small><p>{item.verification}</p></>}
        {wiki && <code>{item.previous_revision.slice(0,10)} → {item.revision.slice(0,10)}</code>}
      </div>
    </details>)}
    {history.truncated && <small>{t("Only the latest 32 edits are kept.")}</small>}
  </section>;
}

function Related({ items, title, follow }) {
  const { t, language } = useT();
  if (!items?.length) return null;
  return <section><h3>{t(title)}</h3>
    {items.map(item => <button className="evidence-related" key={item.memory_id} type="button"
      onClick={() => follow(item.memory_id)}>
      <small>{t(status[item.state] || item.state)}{item.at && " · " + format(item.at,language)}
        {item.relation === "conflict" && item.state !== "conflict" && " · " + t("Conflicting evidence")} <ArrowUpRight size={13}/></small>
      <span>{plain(item.text)}</span>
      {item.reason && <small>{t("Reason for change")} · {item.reason}</small>}
    </button>)}
  </section>;
}

const resolutions = {
  updated: "A later decision is in effect. Check the change below.",
  inferred: "The link was inferred. Check the source before using it.",
  partial: "Only part of the history is visible. Check the next record.",
  historical: "No current replacement was verified.",
  conflict: "The versions disagree. Check both sources before deciding.",
};

const recovery = {
  local_session: "This synced note has no verified turn. Open the linked local conversation to check.",
  unique: "Located by a unique saved excerpt. The original turn was not recorded.",
  ambiguous: "The excerpt matches several messages. Choose the source in the conversation.",
  not_found: "The saved excerpt no longer matches this conversation.",
  no_excerpt: "No excerpt or turn was saved. Open the conversation to check.",
};

function Record({ record: r, follow, visit }) {
  const { t, language } = useT();
  const recovered = r.source_status === "session_only" && r.recovery === "unique";
  const turn = recovered ? r.recovered_turn : r.turn_index;
  const canJump = (recovered || r.source_status === "matched") && Number.isInteger(turn);
  const statusText = r.source_status === "session_only" && recovery[r.recovery];
  return <div className="evidence-body">
    <div className="evidence-facts"><strong data-current={r.state === "current"}>{t(status[r.state] || r.state)}</strong>
      <span>{t(status[r.basis] || r.basis)}</span>
      <time>{format(r.valid_from,language)} → {r.valid_to ? format(r.valid_to,language) : t("No end date")}</time>
    </div>
    <p className="evidence-note">{plain(r.text)}</p>
    {resolutions[r.resolution] && <p className="evidence-muted">{t(resolutions[r.resolution])}</p>}
    <Related items={r.next} title="Later decisions" follow={follow}/>
    <section>
      <h3>{t("Original source")}</h3>
      <div className="evidence-facts">{r.agent}
        {r.role && <span>{t(status[r.role] || r.role)}</span>}
        {turn != null && <span>{t("Turn {0}", [turn])}</span>}
        {recovered && <strong>{t("Found by excerpt")}</strong>}
      </div>
      {r.quote && <blockquote>{r.quote}{r.quote_truncated && "…"}</blockquote>}
      <p className="evidence-muted" role="status">{t(statusText || sources[r.source_status] || sources.unrecorded)}</p>
      {visit && r.session_id && (canJump || r.source_status === "session_only") &&
        <button type="button" className="text-button" onClick={() => visit({ ...r, turn_index: canJump ? turn : null })}>
          {t(canJump ? "Jump to the original message" : "View conversation")} <ArrowUpRight size={14}/></button>}
    </section>
    {r.last_triggers?.length > 0 && <section><h3>{t("Last recall matched")}</h3><p>{r.last_triggers.join(" · ")}</p></section>}
    <Related items={r.previous} title="Earlier decisions" follow={follow}/>
    {r.partial && <small>{t("Only recent links were checked. Earlier decisions may be missing.")}</small>}
    <Revisions history={r.history}/>
    {r.wikis?.length > 0 && <section><h3>{t("Referenced by Wiki")}</h3>{r.wikis.map(page =>
      <p key={page.wiki_id}>{page.title}</p>)}</section>}
    <small className="evidence-id">{t("Memory ID")} · {r.memory_id}</small>
  </div>;
}

export default function Evidence({ memoryId, onOpenSource }) {
  const { t } = useT();
  const [id, setId] = useState(null);
  const [state, setState] = useState(null);
  const [attempt, refresh] = useState(0);
  useEffect(() => {
    if (!id) return;
    const c = new AbortController();
    daemonRequest("/v1/personal/evidence/" + encodeURIComponent(id), { signal:c.signal })
      .then(data => { if (!c.signal.aborted) setState({ id, data }); })
      .catch(() => { if (!c.signal.aborted) setState({ id, failed:true }); });
    return () => c.abort();
  }, [id, attempt]);
  function select(next) { setState(null); setId(next); }
  return <Dialog.Root open={!!id} onOpenChange={open => select(open ? memoryId : null)}>
    <Dialog.Trigger asChild><button type="button" className="text-button evidence-link">
      <History size={14}/>{t("Evidence")}</button></Dialog.Trigger>
    <Dialog.Portal>
      <Dialog.Overlay className="modal-backdrop"/>
      <Dialog.Content className="settings-modal settings-dialog evidence-modal">
        <header><div>
          <Dialog.Title>{t("Source and revisions")}</Dialog.Title>
          <Dialog.Description>{t("A matching quote confirms wording only.")}</Dialog.Description>
        </div><Dialog.Close className="icon-button" aria-label={t("Close")}><X size={17}/></Dialog.Close></header>
        {id !== memoryId && <button type="button" className="text-button" onClick={() => select(memoryId)}>{t("Back to original note")}</button>}
        {state?.id !== id ? <p role="status">{t("Checking original…")}</p> :
          state.failed ? <p role="alert">{t("Evidence unavailable")} <button type="button" className="text-button"
            onClick={() => {setState(null);refresh(n=>n+1);}}>{t("Retry")}</button></p> :
            <Record key={id} record={state.data} follow={select}
              visit={onOpenSource && (r => { select(null); onOpenSource(r); })}/>}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
