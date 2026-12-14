import { useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { History } from "../icons.js";
import Evidence from "./Evidence.jsx";
import { describeMemory } from "./memoryText.js";
import "./topicReview.css";

const passage = text => /^\[[A-Z][A-Z][0-9][A-Z]\]/i.test(text) ? describeMemory(text).fact : text;

const states = {
  superseded: "Superseded", expired: "Expired", future: "Not yet in effect",
  conflict: "Conflicting accounts", compacted: "Compacted", consolidated: "Historical source",
};

export default function TopicReview({ slug, review, onChange, onOpenSource }) {
  const { t, language } = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [draft, setDraft] = useState(null);
  const [prior, setPrior] = useState(null);
  const [confirm, setConfirm] = useState(false);
  const textarea = useRef(null);
  const path = "/v1/wiki/" + slug.split("/").map(encodeURIComponent).join("/");
  const { issues, partial, versions, confirmed } = review;

  async function run(action) {
    if (busy) return;
    setError("");
    setBusy(true);
    try {
      await action();
    } catch (cause) {
      setError(t(cause.message.startsWith("Daemon 409") ? "This item changed elsewhere. Reopen it and try again." : "Could not apply the change. Try again."));
    } finally { setBusy(false); }
  }

  function focusLine(line) {
    run(async () => {
      let text = draft?.original;
      if (!draft) {
        const item = await daemonRequest(path);
        if (item.revision !== review.revision) throw Error("Daemon 409");
        text = item.content.replace(/\r\n/g, "\n");
        setDraft({ original: text, text });
      }
      requestAnimationFrame(() => {
        const node = textarea.current;
        if (!node) return;
        const start = text.split("\n").slice(0, line - 1).join("\n").length + Number(line > 1);
        const end = text.indexOf("\n", start);
        node.focus();
        node.setSelectionRange(start, end < 0 ? text.length : end);
        node.scrollTop = (line - 3) * parseFloat(getComputedStyle(node).lineHeight);
      });
    });
  }

  function save() {
    if (!confirm || !draft?.text.trim() || draft.text === draft.original) return;
    run(async () => {
      await daemonRequest(path, { method: "PATCH", body: {
        content: draft.text, revision: review.revision, confirm_review: true, review_hash: review.fingerprint,
      }});
      setDraft(null);
      setConfirm(false);
      onChange({ kind: "wiki", id: slug, deleting: false });
    });
  }

  function showVersion(id) {
    setPrior(null);
    run(async () => {
      const data = await daemonRequest("/v1/wiki-document?" + new URLSearchParams({ slug, version: id }));
      if (!data.review?.prior) throw Error("Daemon 409");
      setPrior({ id, text: data.review.prior });
    });
  }

  if (!issues.length && !partial && !versions.length) return null;
  const modified = draft && draft.text !== draft.original;
  const groups = new Map();
  for (const { heading, line, source } of issues) {
    const key = source?.memory_id || "missing:" + line;
    if (!groups.has(key)) groups.set(key, { source, locations: new Map() });
    groups.get(key).locations.set(line, heading);
  }
  const historyOnly = !partial && issues.every(({ source }) => source?.state === "consolidated" && !source.changed);
  return <aside className="topic-review">
    {(issues.length > 0 || partial) && <details>
      <summary>{confirmed ? t("Reviewed against these records") : t(historyOnly ? "Historical citations" : "Check cited passages")} · {groups.size}{partial && "+"}</summary>
      {partial && <p>{t("Only some citations could be checked. Review the source Markdown.")}</p>}
      {historyOnly && <p>{t("These notes were filed by an earlier version. Check whether they still apply before reusing them.")}</p>}
      {[...groups].map(([id, { source, locations }]) => <div className="topic-check" key={id}>
        {!historyOnly && <div>{t(!source ? "Source unavailable" : states[source.state] || "Updated since inclusion")}</div>}
        {source && <p>{passage(source.text)} <Evidence memoryId={source.memory_id} onOpenSource={onOpenSource}/></p>}
        {source?.next && <p>{t("Later")} · {t(states[source.next.state] || "Current record")} · {passage(source.next.text)}
          {" "}<Evidence memoryId={source.next.memory_id} onOpenSource={onOpenSource}/></p>}
        {source?.reason && !source.reason.trim().startsWith("<") &&
          <p>{t(source.origin === "inference" || source.next?.origin === "inference" ? "Suggested connection" : "Recorded reason")} · {source.reason}</p>}
        {[...locations].map(([line, heading]) => {
          const label = (heading || t("Wiki Markdown")) + " · " + t("Line {0}", [line]);
          return partial || modified ? <small key={line}>{label}</small> :
            <button type="button" key={line} disabled={busy} title={t("Edit this passage")}
              aria-label={t("Edit this passage") + " · " + label}
              onClick={() => focusLine(line)}>{label}</button>;
        })}
      </div>)}
    </details>}
    {draft && <div className="topic-draft">
      <label>{t("Wiki Markdown")}
        <textarea ref={textarea} rows={10} wrap="off" spellCheck="false" disabled={busy} value={draft.text}
          onChange={event => {setDraft({ ...draft, text: event.target.value }); setConfirm(false);}}/>
      </label>
      <p>{t("Keep the source markers. Saving changes only this page. Earlier text and citations stay in local history.")}</p>
      <label className="topic-confirm"><input type="checkbox" checked={confirm} disabled={busy || !modified}
        onChange={event => setConfirm(event.target.checked)}/>{t("I checked the changes against the sources")}</label>
      <div><button className="secondary-button" disabled={busy} onClick={() => {setDraft(null); setConfirm(false); setError("");}}>{t("取消")}</button>
        <button className="primary-button" disabled={busy || !confirm || !modified || !draft.text.trim()} onClick={save}>{t("Save reviewed page")}</button></div>
    </div>}
    {versions.length > 0 && <details><summary><History size={14}/> {t("Earlier Markdown")} · {versions.length}</summary>
      {versions.map(v => <div key={v.id} className="topic-version">
        <button type="button" disabled={busy} aria-expanded={prior?.id === v.id}
          onClick={() => prior?.id === v.id ? setPrior(null) : showVersion(v.id)}>
          {t("Before edit {0}", [new Date(v.at * 1000).toLocaleString(language)])} · #{v.id}
        </button>
        {prior?.id === v.id && <pre>{prior.text}</pre>}
      </div>)}
    </details>}
    {error && <p role="alert">{error}</p>}
  </aside>;
}
