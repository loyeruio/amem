import { History, Lightbulb, MessageSquare, Network, Search, Sparkles, Square, Target } from "../icons.js";
import ObservationTimeline from "./ObservationTimeline.jsx";
import { ModelUsage } from "./ModelTaskReview.jsx";
import "./personalObservations.css";

const angles = {
  judgment: [Search, "思考与判断", "Judgment"],
  tradeoff: [Target, "价值取舍", "Priorities"],
  collaboration: [Network, "信任与协作", "Collaboration"],
  empathy: [MessageSquare, "共情与人际", "Empathy"],
  taste: [Lightbulb, "审美与创造", "Creative taste"],
  reflection: [History, "自我反思与修正", "Reflection"],
};

const failures = {
  OBSERVATIONS_NO_SOURCES: ["没有找到可核对的本机对话。", "No readable conversations found on this device."],
  OBSERVATIONS_INSUFFICIENT: ["这次的对话不足以支持新的观察。", "These conversations do not support a new observation."],
  OBSERVATIONS_TIMEOUT: ["模型响应超时，请稍后再试。", "The model timed out. Try again later."],
  OBSERVATIONS_REPLY: ["这次未能核对模型返回的观察和原话。", "Could not verify the observations against your words."],
  OBSERVATIONS_WRITE: ["无法保存，请检查本机存储空间。", "Could not save. Check local storage."],
};

function groupsFor(report) {
  const groups = new Map();
  const current = new Set(report?.items || []);
  for (const entry of [...(report?.items || []), ...(report?.history || [])]) {
    if (!Object.hasOwn(angles, entry.dimension)) continue;
    if (!groups.has(entry.dimension)) groups.set(entry.dimension, []);
    groups.get(entry.dimension).push(entry);
  }
  for (const entries of groups.values()) {
    // A fresh reading can be about an older conversation.
    entries.sort((a, b) => Number(current.has(b)) - Number(current.has(a))
      || (b.timestamp || 0) - (a.timestamp || 0) || b.observed_at - a.observed_at);
  }
  return Array.from(groups, ([key, entries]) => [key, entries, !current.has(entries[0])]);
}

export default function PersonalObservations({ report, progress, language, onReview, disabled, ring, onStop, onOpenSource, onSave, onReload }) {
  const zh = language === "zh-CN";
  const say = (cn, en) => zh ? cn : en;
  const date = seconds => new Date(seconds * 1000).toLocaleDateString(language, {
    year: "numeric", month: "short", day: "numeric",
  });
  const items = groupsFor(report);
  const busy = progress?.running;
  const failure = progress?.outcome === "budget_paused"
    ? say("输入预算不足，本次未更新。", "Budget too small. No changes saved.")
    : progress?.outcome === "failed"
      ? say(...(failures[progress.error] || ["暂时无法完成提炼，请稍后再试。", "Could not finish. Try again later."]))
      : "";
  const label = say("六维观察", "Six perspectives");
  return <section className="personal-observations" aria-label={label}>
    <header>
      <h2>{label}</h2>
      {busy ? <div className="observation-status">
        {ring}
        <span role="status">{progress.stopping ? say("正在停止", "Stopping")
          : progress.stage === "observations-review" ? say("正在对照你的原话", "Checking your words")
          : progress.stage === "observations-writing" ? say("正在整理观察", "Writing observations")
          : say("核对原话", "Checking sources") + " " + progress.completed + "/" + (progress.total - 1)}</span>
        <button type="button" onClick={onStop} disabled={progress.stopping} aria-label={say("停止", "Stop")}><Square size={14} /></button>
      </div> : <button className="observation-action" type="button" disabled={disabled} aria-haspopup="dialog" onClick={onReview}>
        <Sparkles size={16} aria-hidden="true" />{report ? say("更新观察", "Refresh observations") : say("提炼观察", "Generate observations")}
      </button>}
    </header>
    {failure && <p role="alert">{failure}{report && say(" 仍显示上次结果。", " Showing your previous results.")}</p>}
    {!report && !busy && <p>{say("从你做过的选择里，看你怎么判断、取舍、协作、体谅别人、表达审美和修正想法。", "See how you judge, choose, collaborate, consider others, create and reconsider.")}</p>}
    {report && <>
      <div className="observation-meta">
        <span>{date(report.generated_at)} · {say(`抽查 ${report.attempted} 段，采用 ${report.sampled} 段会话中的 ${report.turns} 条发言`, `${report.turns} messages from ${report.sampled} of ${report.attempted} conversations checked`)}</span>
        {progress?.outcome === "completed" && progress.usage && <details><summary>{say("本次用量", "Usage")}</summary><ModelUsage usage={progress.usage} /></details>}
      </div>
      <div className="observation-list">
        {items.map(([dimension, entries, historical]) => <ObservationTimeline key={dimension} entries={entries} historical={historical}
          angle={angles[dimension]} revision={report.revision} zh={zh} date={date} onOpenSource={onOpenSource}
          onSave={onSave} onReload={onReload} />)}
      </div>
      <p>{say("点开一条就能看原话。你可以告诉 AI 哪些只适用于当时、哪些理解偏了，或后来改了主意。下次提炼会跳过这些解读，你的补充只留在本机。", "Open an observation to check your words. Mark one-off choices, misreadings or changed views to leave them out of future impressions. Your notes stay on this device.")}</p>
      {report.items.length < 6 && <p>{say("这次缺少可核对的依据", "Not enough evidence this time for")} · {Object.keys(angles)
        .filter(key => !report.items.some(item => item.dimension === key))
        .map(key => angles[key][zh ? 1 : 2]).join(zh ? "、" : ", ")}</p>}
    </>}
  </section>;
}
