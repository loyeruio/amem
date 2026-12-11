import { useEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import HarnessIcon from "./HarnessIcon.jsx";
import { harnessBrand } from "./harnessBrands.js";

const labels = {
  readable: "Original messages verified", partial: "User messages only", summary: "Summary only",
  indexed: "Original text indexed", unchecked: "Log found", no_dialogue: "No dialogue in sample",
  index_only: "Index only", path_only: "Path found, no indexed sessions", not_found: "No local path found",
  inaccessible: "Path inaccessible", failed: "Could not check this session", mcp_only: "MCP impression only",
};

export default function AgentSourceReport({ revision }) {
  const { t, language } = useT();
  const [report, setReport] = useState(null);
  const [attempt, setAttempt] = useState(0);
  const [failed, setFailed] = useState(false);
  const [checking, setChecking] = useState("");
  const [checks, setChecks] = useState({});
  const probe = useRef(null);
  useEffect(() => {
    const request = new AbortController();
    setReport(null);
    setFailed(false);
    setChecks({});
    setChecking("");
    daemonRequest("/v1/personal/source-report", { signal: request.signal })
      .then(value => { if (!request.signal.aborted) setReport(value); })
      .catch(() => { if (!request.signal.aborted) setFailed(true); });
    return () => { request.abort(); probe.current?.abort(); probe.current = null; };
  }, [attempt, revision]);

  async function check(agent, sample) {
    if (probe.current) return;
    const request = new AbortController();
    probe.current = request;
    setChecking(agent);
    try {
      const id = encodeURIComponent(sample);
      const summary = agent === "trae";
      const result = await daemonRequest(summary ? "/v1/memory/chain/" + id : "/v1/sessions/" + id + "/turns?limit=1", { signal: request.signal });
      const status = summary ? (result.trae_summaries?.length ? "summary" : "no_dialogue")
        : result.turns.length ? (result.partial ? "partial" : "readable") : "no_dialogue";
      if (!request.signal.aborted) setChecks(old => ({ ...old, [agent]: status }));
    } catch {
      if (!request.signal.aborted) setChecks(old => ({ ...old, [agent]: "failed" }));
    } finally {
      if (probe.current === request) { probe.current = null; setChecking(""); }
    }
  }
  const list = Object.entries(report?.agents || {}).sort(([a, l], [b, r]) =>
    Number(r.sessions > 0) - Number(l.sessions > 0) || harnessBrand(a).label.localeCompare(harnessBrand(b).label, language));
  const seen = list.filter(([, row]) => row.status !== "not_found");
  const missing = list.filter(([, row]) => row.status === "not_found");
  const render = ([agent, row]) => {
    const status = checks[agent] || row.status;
    return <li key={agent}>
      <HarnessIcon agent={agent} size={25} />
      <span className="source-report-name"><strong>{harnessBrand(agent).label}</strong>
        {row.sessions > 0 && <small>{t("{0} indexed sessions", [row.sessions.toLocaleString(language)])}</small>}</span>
      <span className="source-report-result" role="status">{t(checking === agent ? "Checking…" : labels[status])}</span>
      {row.sample && !["readable", "partial", "summary"].includes(status) &&
        <button type="button" className="text-button" disabled={!!checking} onClick={() => check(agent, row.sample)}>
          {t("Check a session")}</button>}
    </li>;
  };
  return <section className="source-report" aria-label={t("Local Agent sources")}>
    <div className="source-report-heading"><h3>{t("Local Agent sources")}</h3>
      <button type="button" className="secondary-button" disabled={!report && !failed}
        onClick={() => setAttempt(n => n + 1)}>{t("Refresh results")}</button></div>
    <p>{t("Counts are indexed conversations. The check opens a small sample on this computer. A large log can be checked on demand.")}</p>
    {!report && <p role="status">{t(failed ? "Could not load the source report. Refresh to retry." : "Checking local sources…")}</p>}
    {report && <>
      {!report.enabled && <p role="status">{t("Automatic collection is off. Previously indexed sessions are shown.")}</p>}
      {seen.length ? <ul className="source-report-list">{seen.map(render)}</ul> : <p>{t("No sources found yet. Open a conversation in your Agent and check its log location below.")}</p>}
      {missing.length > 0 && <details><summary>{t("No local path found ({0})", [missing.length])}</summary>
        <ul className="source-report-list">{missing.map(render)}</ul></details>}
      <p>{t("Index only? The conversation is listed, but no original file was located in the sampled sources. Check the saved paths below.")}</p>
    </>}
  </section>;
}
