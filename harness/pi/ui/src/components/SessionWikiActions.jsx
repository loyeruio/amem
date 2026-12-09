import { useEffect, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

const endpoint = "/v1/personal/session-organization";
const outcomes = {
  completed: "Wiki updated from {0} notes.",
  up_to_date: "There are no new notes to add to this Wiki.",
  no_notes: "There are no notes to organize. Annotate this conversation or write a note first.",
  evidence_rejected: "The model did not provide valid citations. Try organizing again.",
  evidence_changed: "New evidence arrived during organization. Try again to include it.",
  failed: "Wiki organization failed. Check the language model settings and try again.",
  budget_paused: "Input token budget reached.",
};

export default function SessionWikiActions({ sessionId, onOpenWiki, onOpenModels }) {
  const { t } = useT();
  const [status, setStatus] = useState(null);
  const [revision, setRevision] = useState(0);
  const [sending, setSending] = useState(false);
  const [review, setReview] = useState(false);
  const [error, setError] = useState("");
  const path = `${endpoint}?${new URLSearchParams({ session_id: sessionId })}`;

  useEffect(() => {
    const controller = new AbortController();
    let timer;
    async function refresh() {
      try {
        const current = await daemonRequest(path, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setStatus(current);
        if (current.busy) timer = setTimeout(refresh, 1400);
      } catch {
        if (!controller.signal.aborted) {
          setError("Could not read Wiki organization status.");
          timer = setTimeout(refresh, 3000);
        }
      }
    }
    refresh();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [path, revision]);

  async function start(budget) {
    setSending(true);
    setError("");
    try {
      await daemonRequest(endpoint, { method: "POST", body: { session_id: sessionId, action: "wiki", confirm: true, max_input_tokens_budget: budget } });
      setReview(false);
      setStatus((current) => ({ ...current, busy: true, job: { action: "wiki", running: true } }));
      setRevision((value) => value + 1);
    } catch (cause) {
      setError(cause.message);
    } finally {
      setSending(false);
    }
  }

  const job = status?.job?.action === "wiki" ? status.job : null;
  if (status?.deleted_wiki_slug) return <div className="annotation-actions">
    <p>{t("This conversation’s Wiki is deleted. Restore it to open or organize it again.")}</p>
    {error && <p className="annotation-action-error" role="alert">{t(error)}</p>}
    <button className="secondary-button" type="button" disabled={sending} onClick={async () => {
      setSending(true);
      setError("");
      const slug = status.deleted_wiki_slug;
      try {
        await daemonRequest("/v1/wiki/" + slug.split("/").map(encodeURIComponent).join("/"), { method: "PATCH", body: { restore: true } });
        onOpenWiki(slug);
      } catch { setError("Could not undo this deletion. Try again."); }
      finally { setSending(false); }
    }}>{t("Restore Wiki")}</button>
  </div>;
  return <div className="annotation-actions">
    <p>{t("Organize notes from this conversation into a Wiki page with sources. Amem uses the language model in Settings.")}</p>
    {status?.busy && <p role="status">{t(job?.running ? "Organizing this conversation’s Wiki…" : "Another organization job is running.")}</p>}
    {!status?.busy && job?.outcome && <p role="status">{t(outcomes[job.outcome] ?? outcomes.failed, [job.memories])}</p>}
    {job && <ModelUsage usage={job.usage} />}
    {error && <p className="annotation-action-error" role="alert">{t(error)}</p>}
    {status?.model_ready === false && <p>{t("Set up a language model to organize this Wiki.")}</p>}
    {review && !status?.busy && <ModelTaskReview endpoint={endpoint} options={{ session_id: sessionId, action: "wiki" }}
      busy={sending} onStart={start} onCancel={() => setReview(false)} startLabel={t("Organize Wiki")} />}
    <div className="annotation-action-buttons">
      {status?.model_ready === false ? <button className="secondary-button" type="button" onClick={onOpenModels}>{t("Open model settings")}</button>
        : !review && <button className="primary-button" type="button" disabled={!status || status.busy || sending} onClick={() => setReview(true)}>{t("Organize Wiki")}</button>}
      {status?.wiki_slug && <button className="secondary-button" type="button" onClick={() => onOpenWiki(status.wiki_slug)}>{t("Open Wiki")}</button>}
    </div>
  </div>;
}
