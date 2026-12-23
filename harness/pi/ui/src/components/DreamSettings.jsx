import { useCallback, useEffect, useMemo, useState } from "react";
import { ChevronDown } from "../icons.js";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ModelUsage } from "./ModelTaskReview.jsx";

const endpoint = "/v1/personal/dream";

const defaultSettings = {
  enabled: false,
  idle_minutes: 15,
  interval_minutes: 30,
  max_input_tokens_per_run: 40000,
  max_sessions_per_run: 3,
  lookback_hours: 24,
  organize_wiki: false,
};

const outcomeLabels = {
  completed: ["本次整理完成", "Completed"],
  budget_paused: ["达到单次预算上限，已保存进度", "Budget limit reached; progress saved"],
  stopped: ["已手动停止", "Stopped"],
  failed: ["整理出错", "Failed"],
  idle_nothing_pending: ["暂无待整理的空闲会话", "No idle sessions need processing"],
  skipped_no_model: ["未配置语言模型，已跳过", "Skipped: language model not configured"],
  skipped_busy: ["已有其他整理任务运行中，已跳过", "Skipped: another job is running"],
};

const errorLabels = {
  model_auth: ["模型鉴权失败，已自动暂停，请检查密钥", "Model auth failed; auto-paused. Check API key."],
  model_rate_limit: ["模型触发限流，稍后自动重试", "Rate limited; will retry with backoff"],
  model_timeout: ["模型响应超时，稍后自动重试", "Model timed out; will retry with backoff"],
  model_http: ["模型接口返回错误，请检查配置", "Model endpoint returned an error"],
};

function DreamHistory({ data, language, zh }) {
  const runs = data.history ?? [];
  const stamp = new Intl.DateTimeFormat(language, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
  const label = key => (errorLabels[key] ?? outcomeLabels[key])?.[zh ? 0 : 1] ?? key;
  return <section className="dream-history">
    <header><strong>{zh ? "整理记录" : "Recent runs"}</strong>
      <small>{zh ? "仅本机 · 最近 12 批" : "Last 12 runs · On this device"}</small>
    </header>
    {data.history_unavailable && <p role="alert">{zh ? "本机整理记录无法读写，请检查数据目录。" : "Cannot read or save local history. Check the data directory."}</p>}
    {runs.length === 0 && <p>{zh ? "首次处理会话后，这里会显示新记忆和原话依据。" : "New memories and supporting quotes will appear after the first run."}</p>}
    {runs.map((run, i) => <details className="dream-run" key={run.at + "-" + (data.status.total_runs - i)}>
      <summary>
        <ChevronDown aria-hidden="true" size={14} />
        <time>{stamp.format(new Date(run.at * 1000))}</time>
        <span>{run.outcome === "completed"
          ? (zh ? `${run.sessions} 段会话` : `${run.sessions} sessions`)
          : label(run.outcome)}</span>
        <b>{zh ? `+${run.memories} 条记忆` : `+${run.memories} memories`}</b>
      </summary>
      <div className="dream-run-body">
        {run.error && <div role="status">{label(run.error)}</div>}
        <div>{run.model}{run.wikis > 0 ? ` · Wiki +${run.wikis}` : ""}</div>
        {run.usage && <ModelUsage usage={run.usage} />}
        {[...run.sources].sort((a, b) => b.added - a.added).map(({ detail, added, completed }, j) => <article key={j}>
          <header><strong>{detail?.agent || (zh ? "来源不可用" : "Unavailable source")}</strong>
            <span>{!completed && (zh ? "未完成 · " : "Incomplete · ")}+{added}</span></header>
          {detail?.title && <div>{detail.title}</div>}
          {detail?.facts.map(({ fact, quote }, k) => <div className="dream-fact" key={k}>
            <strong>{fact}</strong>
            {quote && <blockquote>{quote}</blockquote>}
          </div>)}
          {detail && added > detail.facts.length && <small>{zh ? "仅展示仍有效的前 6 条记忆预览。" : "Up to six previews of still-active memories."}</small>}
        </article>)}
      </div>
    </details>)}
  </section>;
}

export default function DreamSettings({ active = true, onOpenModels, onSettings }) {
  const { language } = useT();
  const zh = language === "zh-CN";
  const number = useMemo(() => new Intl.NumberFormat(language), [language]);
  const [data, setData] = useState(null);
  const [form, setForm] = useState(defaultSettings);
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [runRequest, setRunRequest] = useState(0);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");

  const load = useCallback(async (signal) => {
    const result = await daemonRequest(endpoint, { signal });
    if (signal?.aborted) return;
    setData(result);
    if (!dirty && result?.settings) {
      setForm(result.settings);
    }
  }, [dirty]);

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    let timer;
    let followUp = runRequest ? 3 : 0;
    async function poll() {
      clearTimeout(timer);
      try {
        const result = await daemonRequest(endpoint, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setData(result);
        setForm(current => (dirty ? current : result.settings));
        if (result.status?.running || followUp-- > 0) {
          timer = setTimeout(poll, 2000);
        } else if (result.settings?.enabled && !result.status?.paused) {
          timer = setTimeout(poll, 30000);
        }
      } catch {
        if (!controller.signal.aborted) setError(zh ? "暂时无法读取定时整理状态。" : "Could not load auto-dream status.");
      }
    }
    poll();
    return () => {
      controller.abort();
      clearTimeout(timer);
    };
  }, [active, dirty, zh, runRequest, data?.settings?.enabled, data?.status?.paused]);

  async function save(payload, successText) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const result = await daemonRequest(endpoint, { method: "PUT", body: payload });
      setData(result);
      setForm(result.settings);
      onSettings?.(result.settings);
      setDirty(false);
      if (successText) setNotice(successText);
    } catch (cause) {
      setError(cause.message || (zh ? "保存失败，请检查参数范围。" : "Could not save settings."));
    } finally {
      setBusy(false);
    }
  }

  async function triggerRun() {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await daemonRequest(endpoint + "/run", { method: "POST", body: {} });
      setRunRequest(n => n + 1);
    } catch (cause) {
      setError(cause.message || (zh ? "暂时无法启动整理。" : "Could not start run."));
    } finally {
      setBusy(false);
    }
  }

  async function stopRun(pause) {
    setBusy(true);
    setError("");
    setNotice("");
    try {
      await daemonRequest(endpoint + "/stop", { method: "POST", body: { pause } });
      await load();
    } catch (cause) {
      setError(cause.message || (zh ? "停止失败。" : "Could not stop job."));
    } finally {
      setBusy(false);
    }
  }

  if (!active) return null;
  const status = data?.status;
  const preview = data?.pending_preview;
  const running = !!status?.running;
  const paused = !!status?.paused;
  const enabled = !!data?.settings?.enabled;
  const nextTime = status?.next_run_at
    ? new Date(status.next_run_at * 1000).toLocaleTimeString(language, { hour: "2-digit", minute: "2-digit" })
    : null;
  const lastTime = status?.last_run_at
    ? new Date(status.last_run_at * 1000).toLocaleTimeString(language, { hour: "2-digit", minute: "2-digit" })
    : null;

  const updateField = (key, value) => {
    setDirty(true);
    setForm(current => ({ ...current, [key]: value }));
  };

  const lastRunSummary = () => {
    if (!status?.last_outcome && !status?.last_error_code) return "";
    const parts = [];
    if (lastTime) parts.push(lastTime);
    if (status?.last_outcome) {
      parts.push((outcomeLabels[status.last_outcome]?.[zh ? 0 : 1]) || status.last_outcome);
    }
    if (status?.last_sessions > 0) {
      parts.push(zh
        ? `${status.last_sessions} 段会话 · 新增 ${status.last_memories} 条记忆${status.last_wikis ? ` · ${status.last_wikis} 页 Wiki` : ""}`
        : `${status.last_sessions} sessions · ${status.last_memories} memories${status.last_wikis ? ` · ${status.last_wikis} wikis` : ""}`);
    }
    if (status?.last_error_code) {
      parts.push((errorLabels[status.last_error_code]?.[zh ? 0 : 1]) || status.last_error_code);
    }
    return parts.join(" · ");
  };

  const summaryText = () => {
    if (data === null) return zh ? "正在读取状态…" : "Loading status…";
    if (!data.model_ready) return zh ? "未配置语言模型，请先在「模型配置」中启用。" : "Language model not configured. Enable one in Models first.";
    if (running) return status?.stopping ? (zh ? "正在收尾当前批次…" : "Stopping after current batch…") : (zh ? "正在后台整理空闲会话…" : "Consolidating idle sessions…");
    if (paused) return [zh ? "已暂停定时整理" : "Schedule paused",
      errorLabels[status?.last_error_code]?.[zh ? 0 : 1]].filter(Boolean).join(" · ");
    const queue = preview?.sessions > 0
      ? (zh ? `待整理 ${preview.sessions} 段（约 ${number.format(preview.estimated_input_tokens)} tokens）` : `${preview.sessions} idle pending (~${number.format(preview.estimated_input_tokens)} tokens)`)
      : (zh ? "暂无待整理空闲会话" : "No idle sessions pending");
    const next = enabled && nextTime ? (zh ? ` · 下次约 ${nextTime}` : ` · Next ~${nextTime}`) : "";
    const last = !running && (status?.last_error_code || status?.last_outcome)
      ? ` · ${lastRunSummary()}`
      : "";
    return `${data.model_name} · ${queue}${next}${last}`;
  };

  return <section className="settings-card dream-settings" aria-busy={busy}>
    <div className="settings-card-head">
      <div>
        <h4>{zh ? "定时整理（让 AI 做梦）" : "Auto-dream (scheduled consolidation)"}</h4>
        <p>{zh ? "会话静置后自动提炼新记忆，跳过已整理轮次，可随时暂停。"
          : "Automatically extract new memories after sessions go idle, skipping processed turns."}</p>
      </div>
      <button type="button" role="switch" className="model-switch" aria-checked={enabled}
        disabled={busy}
        aria-label={zh ? "开启让 AI 做梦" : "Enable auto-dream"}
        onClick={() => save({ enabled: !enabled, paused: false }, !enabled
          ? (zh ? "已开启定时整理。" : "Auto-dream enabled.")
          : (zh ? "已关闭定时整理。" : "Auto-dream disabled."))}>
        <span>{zh ? (enabled ? "已开启" : "未开启") : (enabled ? "Enabled" : "Disabled")}</span>
        <i aria-hidden="true" />
      </button>
    </div>

    <div className="settings-meta-row" role={error ? "alert" : "status"}>
      <span className={error ? "annotation-action-error" : notice ? "dream-notice" : undefined}>
        {error || notice || summaryText()}
      </span>
      <div className="dream-actions">
        {data && !data.model_ready && onOpenModels && <button type="button" className="secondary-button" onClick={onOpenModels}>
          {zh ? "前往模型配置" : "Open Models"}
        </button>}
        {data?.model_ready && !running && <>
          <button type="button" className="secondary-button" disabled={busy} onClick={triggerRun}>
            {zh ? "立即整理" : "Run now"}
          </button>
          {enabled && <button type="button" className="text-button" disabled={busy}
            onClick={() => save({ paused: !paused }, paused ? (zh ? "已恢复定时整理。" : "Resumed.") : (zh ? "已暂停定时整理。" : "Paused."))}>
            {paused ? (zh ? "恢复定时" : "Resume") : (zh ? "暂停" : "Pause")}
          </button>}
        </>}
        {running && <>
          <button type="button" className="secondary-button" disabled={busy || status?.stopping}
            onClick={() => stopRun(false)}>
            {status?.stopping ? (zh ? "正在停止…" : "Stopping…") : (zh ? "本批后停止" : "Stop after batch")}
          </button>
          <button type="button" className="text-button" disabled={busy || status?.stopping}
            onClick={() => stopRun(true)}>
            {zh ? "停止并暂停" : "Stop & pause"}
          </button>
        </>}
      </div>
    </div>

    <details className="settings-fold">
      <summary>
        <span>{zh ? "频率、回看窗口、预算与 Wiki 设置" : "Schedule, lookback, budget & Wiki"}</span>
        <small>{zh
          ? `静置 ${form.idle_minutes} 分 · 每 ${form.interval_minutes} 分 · 回看 ${form.lookback_hours}h · 预算 ${Math.round(form.max_input_tokens_per_run / 1000)}k`
          : `Idle ${form.idle_minutes}m · Every ${form.interval_minutes}m · ${form.lookback_hours}h · ${Math.round(form.max_input_tokens_per_run / 1000)}k`}</small>
      </summary>
      <div className="settings-fold-body">
        <div className="dream-grid">
          <label>{zh ? "静置阈值（分钟）" : "Idle threshold (min)"}
            <input type="number" min={5} max={1440} value={form.idle_minutes} disabled={busy}
              onChange={(e) => updateField("idle_minutes", Number(e.target.value))} />
          </label>
          <label>{zh ? "巡检间隔（分钟）" : "Check interval (min)"}
            <input type="number" min={5} max={1440} value={form.interval_minutes} disabled={busy}
              onChange={(e) => updateField("interval_minutes", Number(e.target.value))} />
          </label>
          <label>{zh ? "回看窗口（小时）" : "Lookback window (h)"}
            <input type="number" min={1} max={168} value={form.lookback_hours} disabled={busy}
              onChange={(e) => updateField("lookback_hours", Number(e.target.value))} />
          </label>
          <label>{zh ? "单次输入预算（tokens）" : "Per-run budget (tokens)"}
            <input type="number" min={1000} max={1000000} step={1000} value={form.max_input_tokens_per_run} disabled={busy}
              onChange={(e) => updateField("max_input_tokens_per_run", Number(e.target.value))} />
          </label>
          <label>{zh ? "单次最多会话数" : "Max sessions per run"}
            <input type="number" min={1} max={10} value={form.max_sessions_per_run} disabled={busy}
              onChange={(e) => updateField("max_sessions_per_run", Number(e.target.value))} />
          </label>
        </div>

        <label className="dream-checkbox">
          <input type="checkbox" checked={!!form.organize_wiki} disabled={busy}
            onChange={(e) => updateField("organize_wiki", e.target.checked)} />
          <span>{zh ? "提炼出新记忆后，顺便更新该会话 Wiki（共用本次预算）" : "Also update session Wiki when new memories are extracted (shared budget)"}</span>
        </label>

        <div className="dream-actions">
          <button type="button" className="secondary-button" disabled={!dirty || busy}
            onClick={() => save(form, zh ? "定时整理参数已保存。" : "Auto-dream settings saved.")}>
            {zh ? "保存参数" : "Save schedule"}
          </button>
          <small>{zh
            ? `云端模型按用量计费${data?.endpoint_host ? `（${data.endpoint_host}）` : ""}，仅发送未整理的新轮次。`
            : `Hosted models may bill usage${data?.endpoint_host ? ` (${data.endpoint_host})` : ""}; only unprocessed turns are sent.`}</small>
        </div>

        {status?.last_usage && <div className="dream-feedback">
          <ModelUsage usage={status.last_usage} />
        </div>}

        {preview?.items?.length > 0 && <ul className="dream-preview-list">
          {preview.items.map(item => <li key={item.session_id}>
            <code>{item.agent}</code> · {item.title || (zh ? "无标题" : "Untitled")} · {zh
              ? `${item.pending_turns} 轮未整理（已静置 ${item.idle_minutes} 分钟）`
              : `${item.pending_turns} new turns (idle ${item.idle_minutes}m)`}
          </li>)}
        </ul>}
      </div>
    </details>
    {data && <DreamHistory data={data} language={language} zh={zh} />}
  </section>;
}
