import { tr, useT } from "../i18n/index.js";
import { ArrowUp, Square } from "../icons.js";

export default function PromptComposer({
  input, value, onChange, onSubmit, pending, unavailable, onStop, placeholder, label, children,
}) {
  useT();
  return <form className="prompt-box" onSubmit={onSubmit}>
    <textarea ref={input} aria-label={label} placeholder={placeholder} value={value}
      onChange={(event) => onChange(event.target.value)} onKeyDown={(event) => {
        if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing && event.keyCode !== 229) {
          onSubmit(event);
        }
      }} />
    <div className="composer-controls">
      <div className="composer-modes">{children}</div>
      {pending ? <button className="send-button" type="button" aria-label={tr("停止请求")} onClick={onStop}>
        <Square size={15} weight="fill" />
      </button> : <button className="send-button" type="submit" aria-label={tr("发送消息")} disabled={!value.trim() || unavailable}>
        <ArrowUp size={20} />
      </button>}
    </div>
  </form>;
}
