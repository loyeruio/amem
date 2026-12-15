import { useEffect, useMemo, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";

const path = "/v1/personal/annotations/sample";

// This topology exists only in the empty canvas. No IDs enter search, traces or the store.
export function exampleMap(zh) {
  const topics = zh ? ["登录页", "发布验收", "产品文档", "导出报表", "搜索体验", "消息提醒", "个人中心", "工作台", "知识库", "团队协作"] :
    ["Sign-in", "Release checks", "User guide", "Reports", "Search", "Notifications", "Profile", "Workspace", "Knowledge base", "Teamwork"];
  const cues = zh ? ["移动端", "需求", "原型", "测试", "反馈", "复盘", "设计", "性能"] :
    ["Mobile", "Brief", "Prototype", "Tests", "Feedback", "Review", "Design", "Performance"];
  const details = zh ? ["窄屏适配", "场景清单", "动效", "异常处理", "使用习惯", "跟进计划", "深色模式", "加载耗时"] :
    ["Small screens", "Use cases", "Motion", "Error handling", "Habits", "Next steps", "Dark mode", "Load time"];
  const nodes = [], links = [];
  const node = (kind, label) => {
    const id = "example-" + nodes.length;
    nodes.push({ id, label, node_type: kind, layer: kind === "wiki" ? "neocortex" : "hippocampus", weight: 1 });
    return id;
  };
  const connect = (source, target, kind = "contains") => links.push({ source, target, kind, weight: 1 });
  const common = cues.map(label => node("cue", label));
  for (const topic of topics) {
    const wiki = node("wiki", topic);
    cues.forEach((label, i) => {
      const memory = node("memory", topic + " · " + label);
      connect(memory, wiki, "distilled_to");
      connect(memory, common[i]);
      connect(memory, node("cue", topic + " · " + details[i]));
    });
  }
  return { nodes, links };
}

export default function FirstMap({ onSettings, refresh, selected, show, onToggle, onClose, onWrite, revision }) {
  const { language } = useT();
  const zh = language === "zh-CN";
  const [info, setInfo] = useState(null);
  const [estimate, setEstimate] = useState(null);
  const [pending, setPending] = useState(false);
  const [problem, setProblem] = useState("");
  const [attempt, retry] = useState(0);
  const [watching, watch] = useState(false);
  const [finished, finish] = useState(null);
  const number = useMemo(() => new Intl.NumberFormat(language), [language]);
  useEffect(() => {
    const controller = new AbortController();
    let timer;
    const check = async () => {
      try {
        const result = await daemonRequest(path, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setInfo(result);
        if (result.progress.running) {
          timer = setTimeout(check, 2000);
        } else if (watching) {
          watch(false);
          finish(result.progress);
          if (result.progress.memories > 0) { onClose?.(); refresh(); }
        }
      } catch {
        if (!controller.signal.aborted) setProblem(zh ? "暂时读不到会话，请刷新后再试。" : "Could not check the local library. Retry.");
      }
    };
    check();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [attempt, watching, revision, refresh, zh, onClose]);

  const submit = async () => {
    setProblem(""); setPending(true); finish(null);
    try {
      const result = await daemonRequest(path, { method: "POST",
        body: estimate ? { confirm: true, selection: estimate.selection } : {} });
      if (result.started) {
        setEstimate(null); watch(true);
      } else setEstimate(result);
    } catch (error) {
      setEstimate(null);
      setProblem(error.message.startsWith("Daemon 409") ?
        (zh ? "数据有变化或另有任务在运行，请重新预览。" : "A job is running or the selection changed. Preview again.") :
        (zh ? "暂时无法整理，请检查会话来源和模型配置。" : "Check your session sources and model setup."));
    } finally { setPending(false); }
  };
  const running = watching || info?.progress.running;
  const ready = info?.model_ready;
  const partial = estimate?.selected.find(row => row.partial);
  const budget = estimate?.max_input_tokens_budget;
  const input = estimate?.estimated_input_tokens_max;
  const overBudget = input > budget;
  const canStart = !!estimate?.requests_max && !!estimate.selection && !overBudget;
  return <div className="first-map" data-review={!!estimate}>
    <div className="first-map-top">
      <strong>{onClose ? (zh ? "试提炼最近的会话" : "Try a small sample") : zh ? (show ? "演示星图" : "你的星图还没有记忆") : (show ? "Example map" : "No saved memories yet")}</strong>
      {onClose ? <button onClick={onClose}>{zh ? "关闭" : "Close"}</button> :
        <button onClick={onToggle}>{show ? (zh ? "隐藏示例" : "Hide example") : (zh ? "查看演示" : "Show example")}</button>}
    </div>
    {show && <p>{selected ? (zh ? "示例节点 · " : "Example node · ") + selected.label :
      zh ? "拖动旋转，点一颗星看看。这些是示例数据，不会写入你的记忆。" :
      "Drag to explore and select a star. This example stays out of your library."}</p>}
    {estimate ? <>
      {estimate.selected.length > 0 && <ol>{estimate.selected.map(row =>
        <li key={row.id}>{row.agent} · {row.title || (zh ? "无标题" : "Untitled")}</li>)}</ol>}
      {partial && <p className="sample-scope">{zh
        ? "这段对话较长，本次只处理" + (partial.processed_turns ? "接下来的 " : "开头的 ") + partial.sample_turns + " 条消息。剩下的可以稍后继续。"
        : "Long conversation. Only the next " + partial.sample_turns + " messages will be processed. You can resume later."}</p>}
      {canStart ? <>
        <div className="sample-usage">
          <span>{zh ? "预计输入" : "Estimated input"}</span>
          <strong>{number.format(input)} <span>/ {number.format(budget)} tokens</span></strong>
          <progress value={input} max={budget} aria-label={zh ? "预计输入占预算比例" : "Estimated share of input budget"} />
          <span>{zh ? "预计请求 " + estimate.requests_max + " 次" : "Estimated requests · " + estimate.requests_max}</span>
          {estimate.price?.maximum > 0 && <span>{zh ? "预估最高费用 " : "Estimated maximum cost "}{estimate.price.currency} {estimate.price.maximum}</span>}
        </div>
        <p>{estimate.model} · {estimate.destination}</p>
        <p>{zh ? "确认后会把所选片段发给该模型。云端服务可能收费，达到输入预算时会暂停。" :
          "After confirmation, selected excerpts go to this model. Hosted use may incur charges. Processing pauses at the input limit."}</p>
      </> : <p role="status">{overBudget
        ? (zh ? "预计用量超过预算，请更新本机服务后再预览。" : "This exceeds the budget. Update the local service and preview again.")
        : (zh ? "最近的会话里没有适合本次试提炼的新内容。" : "No new content in recent sessions fits this sample.")}</p>}
      <div><button disabled={pending} onClick={() => setEstimate(null)}>{zh ? "返回" : "Back"}</button>
        {canStart && <button className="start" disabled={pending} onClick={submit}>{zh ? "确认提炼" : "Confirm and start"}</button>}</div>
    </> : <>
      {info && <p>{info.sessions ? onClose ? (zh ? "优先选取近期较短的会话，最多 3 段。先预览，确认后再提炼。" : "Preview up to three recent conversations. Shorter ones come first. Nothing runs until you confirm.") : (zh ? "会话已索引。保存一条批注，或提炼最近的会话，就会出现自己的节点。" :
        "Sessions are indexed. Save a note or process recent conversations to add your own nodes.") :
        (zh ? "还没找到可读会话。先记一条试试，或检查来源目录。" : "Check your sources or add a memory to get started.")}</p>}
      {running ? <p role="status">{zh ? "正在提炼 " : "Processing "}{info?.progress.completed || 0} / {info?.progress.total || info?.sessions}</p> :
        <div>{info?.sessions > 0 && ready && <button className="start" disabled={pending} onClick={submit}>
          {pending ? (zh ? "正在估算…" : "Estimating…") : zh ? "预览试提炼" : "Preview sample"}</button>}
          {info && !info.sessions && <button className="start" onClick={onWrite}>{zh ? "写第一条记忆" : "Add a memory"}</button>}
          {info?.sessions > 0 && !ready && <button className="start" onClick={() => onSettings("models")}>{zh ? "配置提炼模型" : "Set up a model"}</button>}
          {info?.sessions > 0 && <button onClick={onWrite}>{zh ? "手动记一条" : "Add a note"}</button>}
          <button onClick={() => onSettings("sources")}>{zh ? "检查来源" : "Check sources"}</button>
        </div>}
      {finished && <p role="status">{finished.outcome === "completed" ? (zh ? "已保存记忆 " : "Saved memories ") + finished.memories :
        finished.outcome === "budget_paused" ? (zh ? "已达到输入预算，未完成的部分可以稍后继续。" : "Input budget reached. You can resume later.") :
        (zh ? "任务未完成，请在个人设置中检查进度。" : "Job incomplete. Check progress in settings.")}</p>}
    </>}
    {problem && <p role="alert">{problem} <button onClick={() => { setProblem(""); retry(n => n + 1); }}>{zh ? "重试" : "Retry"}</button></p>}
  </div>;
}
