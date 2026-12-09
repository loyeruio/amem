import { tr, useT } from "../i18n/index.js";
import { useEffect, useId, useState } from "react";
import { ChevronDown, Lightbulb } from "../icons.js";
import { daemonRequest } from "../api.js";
import { describeMemory } from "./memoryText.js";

export default function MemoryCard({ id, value, compact = false, sourceText, noteText }) {
  useT();
  const [expanded, setExpanded] = useState(false);
  const [source, setSource] = useState(null);
  const contentId = useId();
  const memory = describeMemory(value);
  const hasSource = /^(?:history-[a-f\d]{64}|[0-7][0-9A-HJKMNP-TV-Z]{25})$/iu.test(id ?? "");
  const current = source?.id === id ? source : null;
  useEffect(() => {
    if (!expanded || !hasSource || current || sourceText) return;
    const controller = new AbortController();
    daemonRequest(`/v1/memory/history/${encodeURIComponent(id)}`, { signal: controller.signal })
      .then(({ line, text }) => setSource({ id, text: text === line ? undefined : text }))
      .catch(() => {
        if (!controller.signal.aborted) setSource({ id, error: true });
      });
    return () => controller.abort();
  }, [expanded, hasSource, current, id, sourceText]);
  return (
    <div className={`memory-card ${compact ? "memory-card-compact" : ""}`}>
      <button type="button" className="memory-card-summary" aria-expanded={expanded} aria-controls={contentId}
        onClick={() => setExpanded((open) => !open)}>
        <span className="memory-card-text">
          {!!memory.tags.length && <span className="memory-tags">{memory.tags.map((tag) => <span key={tag}>{tag}</span>)}</span>}
          <strong>{memory.title}</strong>
          {memory.gotcha && <span className="memory-gotcha"><Lightbulb size={12} /><span>{memory.gotcha}</span></span>}
        </span>
        <ChevronDown size={14} className="memory-card-chevron" aria-hidden="true" />
      </button>
      <div className="memory-card-reveal" id={contentId} aria-hidden={!expanded} inert={!expanded}>
        <div className="memory-card-reveal-inner">
          {noteText && <pre className="manual-memory-text">{noteText}</pre>}
          {memory.context && <p>{memory.context}</p>}
          <span className="memory-original-label">{sourceText || current?.text ? tr("会话证据") : tr("索引摘录")}</span>
          {hasSource && !current && !sourceText && expanded && <p role="status">{tr("正在读取会话证据…")}</p>}
          {current?.error && <p role="status">{tr("会话证据暂时无法读取。")}<button type="button" className="text-button" onClick={() => setSource(null)}>{tr("重试")}</button></p>}
          <pre>{sourceText ?? current?.text ?? memory.original}</pre>
        </div>
      </div>
    </div>
  );
}
