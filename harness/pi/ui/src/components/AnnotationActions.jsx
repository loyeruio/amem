import { useEffect, useState } from "react";
import { daemonRequest } from "../api.js";
import { Sparkles } from "../icons.js";
import { useT } from "../i18n/index.js";

const endpoint = "/v1/personal/annotations";
const changed = "amem-annotations-changed";
const failureMessages = {
  model_timeout: "The language model took too long to reply.",
  model_auth: "The language model refused the credentials. Check its API key in Settings.",
  model_rate_limit: "The language model is rate limited. Try again later.",
  model_http: "The language model returned an error. Check its address and model name in Settings.",
};

export default function AnnotationActions({ active = true, sessionId, available = true, all = false, review = false, onDismiss, onOpenModels }) {
  const { t } = useT();
  const [status, setStatus] = useState(null);
  const [confirming, setConfirming] = useState(review);
  const [sending, setSending] = useState(false);
  const [error, setError] = useState("");
  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    let timer;
    async function refresh() {
      clearTimeout(timer);
      try {
        const result = await daemonRequest(endpoint, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setStatus(result);
        if (result.running) timer = setTimeout(refresh, 1700);
      } catch {
        if (!controller.signal.aborted) timer = setTimeout(refresh, 3000);
      }
    }
    refresh();
    window.addEventListener(changed, refresh);
    return () => {
      controller.abort();
      clearTimeout(timer);
      window.removeEventListener(changed, refresh);
    };
  }, [active]);

  async function update(stop) {
    setSending(true);
    setError("");
    try {
      await daemonRequest(endpoint + (stop ? "/stop" : ""), {
        method: "POST",
        body: stop ? {} : all ? { confirm_all: true } : { session_id: sessionId },
      });
      setConfirming(false);
      window.dispatchEvent(new Event(changed));
    } catch {
      setError(t("Could not update the annotation job. Check annotation status and try again."));
    } finally {
      setSending(false);
    }
  }

  if (!active || (!all && !sessionId)) return null;
  const belongsHere = status?.action !== "wiki" && status?.total > 0 && (all || status.session_id === sessionId);
  const failure = status?.outcome === "failed" && failureMessages[status.error_code];
  return <div className="annotation-actions" data-scope={all ? "all" : "session"}>
    {all && <p>{t("Existing conversations are indexed locally. Historical annotations run when you start a job.")}</p>}
    {belongsHere && (status.running || status.outcome) && <div className="annotation-job-state" role="status">
      {all && status.session_id && <span>{t("One conversation")}</span>}
      <strong>{t(status.running ? (status.stopping ? "Stopping after the current batch…" : "Annotating…") : ({
        completed: "Annotation finished", stopped: "Annotation paused", failed: "Annotation stopped after an error",
      })[status.outcome])}</strong>
      {failure && <span>{t(failure)}</span>}
      <span>{t("{0}/{1} conversations · {2} new notes", [status.completed + status.skipped, status.total, status.memories])}</span>
      {status.skipped > 0 && <span>{t("{0} conversations skipped", [status.skipped])}</span>}
    </div>}
    {error && <p className="annotation-action-error" role="alert">{error}</p>}
    {status?.running ? (belongsHere ? <button className="secondary-button" type="button" disabled={sending || status.stopping}
      onClick={() => update(true)}>{t("Stop after this batch")}</button>
      : <p>{t("Another organization job is running.")}</p>) : confirming && status?.model_ready && available ?
      <div className="annotation-cost" role="group" aria-label={t("Confirm annotation charges")}>
        <strong>{t(all ? "Full-library annotation may cost substantially more." : "This conversation may use paid model credits.")}</strong>
        <p>{t(all ? "Review up to {0} indexed conversations. Amem sends eligible text in batches to your configured model, and your provider may charge for each batch."
          : "Amem sends eligible messages from this conversation to your configured model. Long conversations use multiple batches.", [status?.indexed_sessions ?? 0])}</p>
        <div className="annotation-action-buttons">
          <button className="primary-button" type="button" disabled={sending} onClick={() => update(false)}>{t(all ? "Confirm full-library annotation" : "Start annotation")}</button>
          <button className="text-button" type="button" disabled={sending} onClick={() => onDismiss ? onDismiss() : setConfirming(false)}>{t("取消")}</button>
        </div>
      </div> : <>
      {(!review || (status?.model_ready && available)) && <button className="secondary-button" type="button" disabled={sending || !status?.model_ready || !available || (all && !status?.indexed_sessions)}
        onClick={() => setConfirming(true)}><Sparkles size={15} />{t(all ? "Annotate all historical conversations" : "Annotate this conversation")}</button>}
      {review && !status && available && <p role="status">{t("Checking the annotation model…")}</p>}
      {status?.model_ready === false && <p>{t("Enable a local or HTTPS language model in settings.")}</p>}
      {status?.model_ready === false && onOpenModels && <button className="secondary-button" type="button" onClick={onOpenModels}>{t("Open model settings")}</button>}
      {!available && <p>{t("Original conversation is unavailable on this device.")}</p>}
    </>}
  </div>;
}
