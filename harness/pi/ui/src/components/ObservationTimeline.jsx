import { ImpressionSheet } from "./ImpressionSheet.jsx";
import { useState } from "react";
import { ArrowUpRight, Check, ChevronDown, History, NotePencil } from "../icons.js";
import { harnessBrand } from "./harnessBrands.js";

const views = {
  context_only: ["只限当时", "Just that situation"],
  consistent: ["我一直这样", "Always true for me"],
  changed: ["后来改了主意", "I changed my mind"],
  misread: ["理解偏了", "Misread"],
};

const identity = item => JSON.stringify([item.session_id, item.turn_index]);
const label = (item, zh) => views[item.feedback?.view]?.[zh ? 0 : 1];

function Evidence({ item, earlier = false, date, zh, revision, onSave, onReload, onOpenSource }) {
  const [draft, setDraft] = useState(null);
  const [editing, setEditing] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const say = (cn, en) => zh ? cn : en;
  const feedback = item.feedback;
  const source = harnessBrand(item.agent).label;
  const edit = () => {
    setNotice(""); setError("");
    setEditing(true);
    setDraft({ revision, view: feedback?.view || "", note: feedback?.note || "" });
  };
  const submit = async clear => {
    setError(""); setNotice(""); setSaving(true);
    try {
      await onSave({
        revision: draft?.revision ?? revision, dimension: item.dimension, session_id: item.session_id,
        turn_index: item.turn_index, clear,
        ...(clear ? {} : { view: draft.view, note: draft.note.trim() }),
      });
      setEditing(false);
      setNotice(clear ? say("已撤销", "Undone") : say("已保存在本机", "Saved locally"));
    } catch (cause) {
      setError(cause.message?.startsWith("Daemon 409") ? "conflict" : "failed");
    } finally {
      setSaving(false);
    }
  };
  return <article className="observation-entry">
    <div className="observation-time">
      <strong>{item.timestamp ? date(item.timestamp) : say("对话时间未知", "Conversation date unknown")}</strong>
      <span>{source}</span>
      {item.observed_at && <span>{say("提炼于 ", "Reviewed ")}{date(item.observed_at)}</span>}
      {feedback && !earlier && <span>{say("补充于 ", "Your note from ")}{date(feedback.updated_at)}</span>}
    </div>
    <blockquote>“{item.quote}”</blockquote>
    <p>{item.context}</p>
    {feedback && <div className="observation-my-view">
      <strong>{say("我的看法", "My take")} · {label(item, zh)}</strong>
      <span>{date(feedback.updated_at)}</span>
      {feedback.note && <p>{feedback.note}</p>}
    </div>}
    {earlier && <p className="observation-reading">{feedback ? say("原解读", "Original reading") : say("AI 解读", "AI’s reading")} · {item.impression}</p>}
    <div className="observation-actions">
      {item.available ? <button type="button" onClick={() => onOpenSource?.({
        sessionId: item.session_id, turnIndex: item.turn_index,
      })}>{say("查看原话", "Open conversation")} <ArrowUpRight size={14} /></button>
        : <span>{say("原文暂时无法核对", "Original unavailable")}</span>}
      {!editing && <button type="button" onClick={edit} disabled={saving}><NotePencil size={15} />
        {feedback ? say("修改看法", "Edit my take") : say("补充或纠正", "Add my take")}</button>}
      {!editing && feedback && <button type="button" onClick={() => submit(true)} disabled={saving}>
        <History size={14} />{say("撤销", "Undo")}</button>}
      {notice && <span role="status">{notice}</span>}
    </div>
    <div className="portrait-reveal" inert={!editing || undefined}>
    <div>{draft && <form className="observation-edit" onSubmit={event => { event.preventDefault(); submit(false); }}>
      <fieldset disabled={saving || !editing}>
        <legend>{say("你怎么看这次经历？", "How do you see this moment?")}</legend>
        <div className="observation-choices">{Object.entries(views).map(([view, names]) =>
          <button key={view} type="button" aria-pressed={draft.view === view} onClick={() => setDraft({ ...draft, view })}>
            {draft.view === view && <Check size={13} />}{names[zh ? 0 : 1]}
          </button>)}</div>
        <textarea rows={2} maxLength={240} value={draft.note} aria-label={say("我的补充", "My note")}
          placeholder={say("也可以说说，当时你是怎么想的（选填）", "What were you thinking at the time? (optional)")}
          onChange={event => setDraft({ ...draft, note: event.target.value })} />
        <div className="observation-actions"><span>{say("仅自己可见，不会发给模型", "Only on this device. Never sent to a model.")}</span>
          <button type="button" onClick={() => { setEditing(false); setError(""); }}>{say("取消", "Cancel")}</button>
          <button className="observation-commit" disabled={!draft.view || error === "conflict"} type="submit">
            {saving ? say("保存中…", "Saving…") : say("保存", "Save")}</button>
        </div>
      </fieldset>
    </form>}</div>
    </div>
    {error && <div role="alert" className="observation-actions">{error === "conflict" ? <>
      {say("这条观察有了新版本，未覆盖已有内容。", "This observation changed. Your edit was not applied.")}
      <button type="button" onClick={() => { setEditing(false); setError(""); onReload(); }}>{say("查看新版", "Reload")}</button>
    </> : say("保存失败，请重试。", "Could not save. Please try again.")}</div>}
  </article>;
}

export default function ObservationTimeline({ entries, angle, historical, ...props }) {
  const { zh } = props;
  const [Icon, cn, en] = angle;
  const [item, ...past] = entries;
  return <ImpressionSheet title={<><Icon size={21} />{zh ? cn : en}</>} lead={item.impression}
    onOpenSource={props.onOpenSource} trigger={<button type="button" className="observation-moment">
    <span className="observation-face">
      <span className="observation-angle"><Icon size={16} aria-hidden="true" />{zh ? cn : en}</span>
      <span className="observation-impression">
        {historical && <b>{zh ? "过往观察" : "Previous observation"} · </b>}
        {item.feedback
          ? <><b>{zh ? "我的看法" : "My take"} · {label(item, zh)}</b>{item.feedback.note && " " + item.feedback.note}</>
          : item.impression}
        {entries.length > 1 && <small><History size={13} />{zh ? entries.length + " 次经历" : entries.length + " moments"}</small>}
      </span>
      <ChevronDown size={15} aria-hidden="true" />
    </span>
    </button>}>
    {openSource => <div className="observation-evidence">
      <Evidence key={identity(item)} item={item} {...props} onOpenSource={openSource} />
      {!!past.length && <details className="observation-past">
        <summary><History size={14} />{zh ? "对照其他经历" : "Compare moments"}<ChevronDown size={14} /></summary>
        {past.map(entry => <Evidence earlier key={identity(entry)} item={entry} {...props} onOpenSource={openSource} />)}
      </details>}
    </div>}
  </ImpressionSheet>;
}
