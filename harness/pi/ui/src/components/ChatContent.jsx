import { tr, useT } from "../i18n/index.js";
import { memo, useState } from "react";
import { AudioLines, Check, Copy } from "../icons.js";
import Markdown, { defaultUrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import { PaperclipIcon } from "@phosphor-icons/react/dist/csr/Paperclip";
import remarkTranscriptAttachments from "./remarkTranscriptAttachments.js";

const plugins = [remarkGfm];
const transcriptPlugins = [remarkTranscriptAttachments, remarkGfm];

export function CopyButton({ text, label }) {
  useT();
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  return (
    <button className="icon-button copy-button" title={label} aria-label={copied ? tr("已复制") : label} onClick={async () => {
      try {
        await navigator.clipboard.writeText(text);
        setCopied(true);
        setFailed(false);
      } catch {
        setFailed(true);
      }
    }}>{copied ? <Check size={15} /> : <Copy size={15} />}{failed && <small role="status">{tr("复制失败")}</small>}</button>
  );
}

// Local paths are copyable text. Never give them to the browser as navigation targets.
function localFile(value) {
  if (!value || !/^(?:file:|(?:\.?\/)?[a-z](?::|%3a)(?:[\\/]|%5c|%2f)|(?:%5c|\\){2})/i.test(value)) return null;
  let path = value;
  try { path = decodeURIComponent(value); } catch { /* Preserve a literal percent sign. */ }
  return path.replace(/^file:\/\/(?=[^/])/i, "//").replace(/^file:\/*/i, "/")
    .replace(/^\.?\/+(?=[a-z]:[\\/])/i, "");
}

function markdownUrl(value, key) {
  return key === "href" && localFile(value) ? value : defaultUrlTransform(value);
}

const markdownComponents = {
  pre({ children }) {
    const language = children?.props?.className?.replace(/^language-/, "");
    const code = String(children?.props?.children ?? "").replace(/\n$/, "");
    return (
      <div className="code-block">
        <div className="code-toolbar"><span>{language || tr("代码")}</span><CopyButton text={code} label={tr("复制代码")} /></div>
        <pre>{children}</pre>
      </div>
    );
  },
  a({ href, children }) {
    const path = localFile(href);
    if (path) return <span className="local-file" title={path}>{children}<CopyButton text={path} label={tr("复制本地路径")} /></span>;
    return href ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a> : <>{children}</>;
  },
  img({ alt }) { return <span>{alt}</span>; },
  table({ children }) { return <div className="table-scroll"><table>{children}</table></div>; },
};

const transcriptComponents = {
  ...markdownComponents,
  "amem-attachment"({ title, children }) {
    return <span className="transcript-attachment" title={title}><PaperclipIcon size={14} aria-hidden="true" /><span>{children}</span></span>;
  },
};

export function ConversationText({ text, verbatim = false, wikiSources, onWikiSource, attachments = false }) {
  const { t } = useT();
  if (verbatim) return <div className="excerpt-text">{text}</div>;
  const components = wikiSources ? {
    ...markdownComponents,
    a({ href, children }) {
      if (!href?.startsWith("#wiki-source-")) return markdownComponents.a({ href, children });
      const number = Number(href.slice("#wiki-source-".length));
      const source = wikiSources.get(number);
      if (!source) return <sup className="wiki-source-unavailable">{children}</sup>;
      return <button type="button" className="inline-citation wiki-inline-source"
        aria-label={t("Open source {0}", [number])} title={source.title || t("View conversation")}
        onClick={() => onWikiSource(number)}>{children}</button>;
    },
  } : attachments ? transcriptComponents : markdownComponents;
  return <div className="message-body"><Markdown urlTransform={markdownUrl} remarkPlugins={attachments ? transcriptPlugins : plugins} skipHtml={!!wikiSources} components={components}>{text}</Markdown></div>;
}

export const ChatMessage = memo(function ChatMessage({ role, text, assistant = "AMEM", streaming = false, pendingLabel = tr("正在处理…"), failed = false, sources, onCite }) {
  useT();
  if (role === "user") {
    return <article className="chat-message user" aria-label={tr("你的消息")}><div className="user-bubble">{text}</div>{failed && <small className="send-failed">{tr("发送失败，内容已保留在输入框。")}</small>}</article>;
  }
  const known = new Set(sources?.map((source) => source.reference));
  const markdown = known.size ? text.replace(/\[([SMW]\d+)\](?!\()/g, (match, id) => known.has(id) ? `[${id}](#amem-source-${id})` : match) : text;
  const components = known.size ? {
    ...markdownComponents,
    a({ href, children }) {
      const id = href?.replace(/^#amem-source-/, "");
      return id && known.has(id) ? <button type="button" className="inline-citation" aria-label={tr("查看来源 {0}", [id])} onClick={() => onCite(id)}>{children}</button> : markdownComponents.a({ href, children });
    },
  } : markdownComponents;
  return (
    <article className="chat-message assistant">
      <div className="assistant-heading"><span className="assistant-mark"><AudioLines size={16} /></span><strong>{assistant}</strong></div>
      <div className="message-body">
        {text ? <Markdown urlTransform={markdownUrl} remarkPlugins={plugins} components={components}>{markdown}</Markdown> : <span className="thinking" role="status">{pendingLabel}</span>}
        {streaming && text && <span className="stream-cursor" aria-hidden="true" />}
      </div>
      {!streaming && text && <div className="message-actions"><CopyButton text={text} label={tr("复制回复")} /></div>}
    </article>
  );
});
