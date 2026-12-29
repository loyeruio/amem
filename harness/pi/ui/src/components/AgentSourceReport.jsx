import { useEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { guides } from "../i18n/guide.js";
import { Check, ChevronDown, Copy, Terminal } from "../icons.js";
import HarnessIcon from "./HarnessIcon.jsx";
import { harnessBrand } from "./harnessBrands.js";
import OptionMenu from "./OptionMenu.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import "./mcpSetup.css";

const labels = {
  readable: "Original messages verified", partial: "User messages only", summary: "Summary only",
  indexed: "Original text indexed", unchecked: "Log found", no_dialogue: "No dialogue in sample",
  index_only: "Index only", path_only: "Path found, no indexed sessions", not_found: "No local path found",
  inaccessible: "Path inaccessible", failed: "Could not check this session", mcp_only: "MCP impression only",
};

const clients = [
  { value: "codex", label: "Codex" },
  { value: "claude-code", label: "Claude Code" },
  { value: "cursor", label: "Cursor" },
  { value: "gemini-cli", label: "Gemini CLI" },
  { value: "antigravity", label: "Antigravity" },
  { value: "workbuddy", label: "WorkBuddy" },
  { value: "cline", label: "Cline · VS Code" },
  { value: "roo-code", label: "Roo Code · VS Code" },
  { value: "trae", label: "TRAE" },
  { value: "other", label: "MCP · JSON" },
];

// Keep the launcher's quoting, config, port and data directory intact. Don't guess
// a default library if the daemon didn't supply its instance-specific command.
function targetCommand(template, agent, preview) {
  const marker = " install-mcp all --port ";
  const parts = template?.split(marker);
  if (parts?.length !== 2 || !/^\d+ --data-dir /.test(parts[1])) return null;
  return parts[0] + " install-mcp " + agent + " --port " + parts[1] + (preview ? " --dry-run" : "");
}

function CopyAction({ label, text, messages }) {
  const [result, setResult] = useState(null);
  const current = result?.text === text ? result : null;
  useEffect(() => {
    if (!result) return;
    const timer = setTimeout(() => setResult(null), 2400);
    return () => clearTimeout(timer);
  }, [result]);
  async function copy() {
    try {
      await navigator.clipboard.writeText(text);
      setResult({ text, success: true });
    } catch {
      setResult({ text, success: false });
    }
  }
  return <>
    <button type="button" className="icon-button" aria-label={label} title={label} onClick={copy}>
      {current?.success ? <Check size={16} /> : <Copy size={16} />}
    </button>
    {current && <span role="status" className="mcp-copy-status">{current.success ? messages.copied : messages.manual}</span>}
  </>;
}

export function McpSetup({ installCommand, setup, inDialog = false }) {
  const { t, language } = useT();
  const zh = language === "zh-CN";
  const messages = (guides[language] ?? guides.en).mcp;
  const [target, setTarget] = useState("codex");
  const [mode, setMode] = useState("install");
  const [compact, setCompact] = useState(false);
  const [status, setStatus] = useState("");
  const [busy, setBusy] = useState(false);
  const destination = setup?.mcp_clients?.[target];
  const preview = mode === "preview";
  const command = targetCommand(installCommand, target, preview);
  const manual = target === "other" || mode === "json";
  const direct = destination && mode === "install" && !manual;
  const config = setup?.mcp_config;
  const entry = config?.mcpServers?.["amem-personal"];
  const snippet = entry && JSON.stringify({ mcpServers: { "amem-personal": {
    ...entry, args: compact ? [...entry.args, "--compact"] : entry.args,
  } } }, null, 2);
  const text = manual ? snippet : command && command + (compact ? " --compact" : "");
  const connect = async () => {
    setBusy(true);
    try {
      const result = await daemonRequest("/v1/personal/mcp-install", {
        method: "POST", body: { client: target, compact, destination },
      });
      setStatus(result.changed ? (zh ? "已写入，请重连。" : "Saved. Reconnect to load the tools.")
        : (zh ? "配置已一致，请重连。" : "Already configured. Reconnect to load the tools."));
    } catch {
      setStatus(zh ? "未能合并。检查配置文件和同名服务，可用预览命令查看原因。" :
        "Could not merge. Check the file or duplicate server using Preview.");
    } finally { setBusy(false); }
  };
  return <div className="mcp-setup">
    <div className="mcp-options">
      <OptionMenu label={messages.agent} value={target} menuClassName={inDialog ? "dialog-option-list" : ""}
        options={[...clients, { value: "all", label: messages.all }]} disabled={busy}
        onChange={(agent) => { setTarget(agent); setStatus(""); setMode(agent === "other" ? "json" : "install"); }} />
      {target !== "other" && <SegmentedControl label={messages.mode} value={mode} onChange={value => { setMode(value); setStatus(""); }}
        items={[{ value: "install", label: zh ? "接入" : "Install" },
          ...(destination ? [{ value: "command", label: zh ? "命令" : "CLI" }] : []),
          { value: "preview", label: zh ? "预览" : "Preview" },
          ...(["codex", "all"].includes(target) ? [] : [{ value: "json", label: "JSON" }])]} />}
    </div>
    <label className="mcp-compact"><input type="checkbox" checked={compact} disabled={busy}
      onChange={(e) => { setCompact(e.target.checked); setStatus(""); }} />
      {zh ? "精简模式 · 只提供 9 个常用工具，含查原文、批注和印象卡" : "Compact · 9 tools for lookup, notes and impressions"}</label>
    {direct && <div className="mcp-line mcp-direct">
      <div className="mcp-command">
        <strong>{zh ? "合并到本机配置" : "Merge into local config"}</strong>
        <code>{destination}</code>
      </div>
      <button type="button" className="primary-button" disabled={busy} onClick={connect}>
        {zh ? "写入配置" : "Save to client"}</button>
    </div>}
    {status && <p role="status">{status}</p>}
    {!direct && (text ? <>
      <div className="mcp-line guide-command" data-deck-native-scroll>
        <div className="mcp-command">
          {manual ? <pre data-deck-native-scroll><code>{text}</code></pre> : <>
            <code>amem install-mcp {target}{compact && " --compact"}{preview && " --dry-run"}</code>
            <details key={target + mode}><summary>{messages.full}</summary>
              <pre data-deck-native-scroll><code>{text}</code></pre>
            </details>
          </>}
        </div>
        <CopyAction label={manual ? (zh ? "复制 JSON" : "Copy JSON") : t("Copy command")} text={text} messages={messages} />
      </div>
      <p>{manual ? (zh ? "在客户端 MCP 设置中合并 mcpServers，保留其他服务。" : "Merge mcpServers into the client’s MCP settings. Keep other servers.")
        : preview ? messages.previewHint : messages.installHint} {!manual && command?.startsWith("& ") && messages.shell}</p>
    </> : <p role="status">{installCommand === undefined ? t("Loading personal settings…") : messages.unavailable}</p>)}
    <strong className="mcp-reconnect">{zh ? "重连 MCP 或重开客户端，在新对话里验证" : "Reconnect MCP or restart the client, then verify in a new chat"}</strong>
    <div className="mcp-line mcp-example" data-deck-native-scroll><span>{messages.request}</span>
      <CopyAction label={messages.copyRequest} text={messages.request} messages={messages} />
    </div>
    <details className="mcp-diagnosis">
      <summary>{zh ? "新对话还是找不到原话？" : "Still missing the original message?"}</summary>
      <p><strong>{zh ? "没有 Amem 工具" : "No Amem tools"}</strong>
        {zh ? "确认重连的是刚配置的客户端。写入配置后，已有对话可能仍在使用旧连接。" :
          "Reconnect the client you configured. Existing chats may still be using the previous connection."}</p>
      <p><strong>{zh ? "有工具，但没有历史" : "Tools available, history missing"}</strong>
        {zh ? "在「个人设置 → Agent 来源」检查旧工具的日志路径和索引状态。只有摘要时无法核对原话。" :
          "Check the old Agent’s log path and index under Personal settings → Agent sources. Summaries alone cannot verify a quote."}</p>
    </details>
  </div>;
}

export default function AgentSourceReport({ revision, installCommand, setup, showSetup }) {
  const { t, language } = useT();
  const mcp = (guides[language] ?? guides.en).mcp;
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
    <details className="source-mcp" open={showSetup || undefined}>
      <summary><Terminal size={18} aria-hidden="true" /><strong>{mcp.title}</strong><span>{mcp.hint}</span>
        <ChevronDown size={15} aria-hidden="true" /></summary>
      <p>{mcp.distinction}</p>
      <McpSetup installCommand={installCommand} setup={setup} inDialog />
    </details>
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
