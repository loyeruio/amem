import { useEffect, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";

export function ModelUsage({ usage }) {
  const { t, language } = useT();
  if (!usage?.requests && !usage?.local_cache_hits && usage?.input_budget == null) return null;
  const format = new Intl.NumberFormat(language).format;
  const tokens = (value) => value == null ? "—" : format(value);
  const cachePercent = usage.cache_reported_input_tokens > 0
    ? Math.round(100 * usage.cached_input_tokens / usage.cache_reported_input_tokens)
    : null;
  return <div className="model-usage">
    <span>{t("{0} language model requests", [format(usage.requests)])}</span>
    {usage.local_cache_hits > 0 && <span>{t("{0} responses reused from the local cache", [format(usage.local_cache_hits)])}</span>}
    {usage.requests > 0 && (usage.input_tokens == null && usage.output_tokens == null
      ? <span>{t("The provider did not report token usage.")}</span>
      : <span>{t("Reported tokens · {0} input · {1} output", [tokens(usage.input_tokens), tokens(usage.output_tokens)])}</span>)}
    {usage.input_budget != null && <span>{t("Input budget used · {0} / {1}", [tokens(usage.accounted_input_tokens), tokens(usage.input_budget)])}</span>}
    {cachePercent != null && <span>{t("Prompt cache · {0} of {1} reported input tokens ({2}%)",
      [tokens(usage.cached_input_tokens), tokens(usage.cache_reported_input_tokens), cachePercent])}</span>}
  </div>;
}

export default function ModelTaskReview({ endpoint, options, busy, onStart, onCancel, startLabel, title, showSessions = true }) {
  const { t, language } = useT();
  const [preview, setPreview] = useState(null);
  const [budget, setBudget] = useState("");
  const [error, setError] = useState("");
  const key = JSON.stringify(options);
  useEffect(() => {
    const controller = new AbortController();
    setPreview(null);
    setError("");
    daemonRequest(endpoint, { method: "POST", body: { ...JSON.parse(key), dry_run: true }, signal: controller.signal })
      .then((data) => {
        if (controller.signal.aborted) return;
        setPreview(data);
        setBudget(String(data.max_input_tokens_budget));
      })
      .catch((cause) => { if (!controller.signal.aborted) setError(cause.message); });
    return () => controller.abort();
  }, [endpoint, key]);
  const format = new Intl.NumberFormat(language).format;
  const range = (min, max) => min === max ? format(min) : `${format(min)}–${format(max)}`;
  const value = Number(budget);
  const valid = Number.isSafeInteger(value) && value > 0;
  return <div className="annotation-cost" role="group" aria-label={t("Review model usage")}>
    <strong>{title || t("Review model usage")}</strong>
    {!error && !preview && <span role="status">{t("Estimating from local records…")}</span>}
    {error && <span role="alert">{t(error)}</span>}
    {preview && <>
      {preview.model && <span>{preview.model}</span>}
      <span>{showSessions
        ? t("{0} conversations · {1} estimated requests", [format(preview.sessions), range(preview.requests_min, preview.requests_max)])
        : t("Estimated model requests · {0}", [range(preview.requests_min, preview.requests_max)])}</span>
      {preview.skipped > 0 && <span>{t("{0} conversations already processed or unavailable", [format(preview.skipped)])}</span>}
      {preview.chunks != null && <span>{t("{0} transcript segments", [format(preview.chunks)])}</span>}
      <span>{t("Estimated input tokens · {0}", [range(preview.estimated_input_tokens_min, preview.estimated_input_tokens_max)])}</span>
      {preview.repeated_prefix_tokens > 0 && <span>{t("Repeated prompt prefix · {0} estimated input tokens", [format(preview.repeated_prefix_tokens)])}</span>}
      {preview.price ? <span>
        {t("Estimated API cost · {0}", [new Intl.NumberFormat(language, {
          style: "currency", currency: preview.price.currency, maximumFractionDigits: 5,
        }).formatRange(preview.price.minimum, preview.price.maximum)])}
        {preview.price.source && <> · <a href={preview.price.source} target="_blank" rel="noreferrer">{t("Provider pricing")}</a></>}
      </span> : preview.requests_max > 0 && <span>{t("Pricing is unavailable for this endpoint. Your provider may charge for usage.")}</span>}
      <label className="model-budget-input">{t("Maximum input tokens for this task")}
        <input type="number" min="1" step="1" value={budget} onChange={(event) => setBudget(event.target.value)} disabled={busy} />
      </label>
      {valid && value < preview.estimated_input_tokens_max && <span>{t("The task can pause when it reaches this budget.")}</span>}
    </>}
    <div className="annotation-action-buttons">
      <button type="button" className="primary-button" disabled={busy || !preview || !valid} onClick={() => onStart(value)}>
        {startLabel || t("Start task")}
      </button>
      <button type="button" className="text-button" disabled={busy} onClick={onCancel}>{t("取消")}</button>
    </div>
  </div>;
}
