import { previewText } from "./memoryText.js";
import TopicReview from "./TopicReview.jsx";
import Evidence, { Revisions } from "./Evidence.jsx";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { ArrowUpRight, BookOpen, X } from "../icons.js";
import { useT } from "../i18n/index.js";
import { ConversationText } from "./ChatContent.jsx";
import ContentActions from "./ContentActions.jsx";

function useWikiRequest(path, revision, tokenRevision, delay = 0) {
  const [response, setResponse] = useState(null);
  useEffect(() => {
    if (!path) return;
    const controller = new AbortController();
    const request = () => daemonRequest(path, { signal: controller.signal }).then(
      (data) => { if (!controller.signal.aborted) setResponse({ path, data }); },
      () => { if (!controller.signal.aborted) setResponse({ path, failed: true }); },
    );
    const timer = delay ? setTimeout(request, delay) : undefined;
    if (!delay) request();
    return () => { clearTimeout(timer); controller.abort(); };
  }, [path, revision, tokenRevision, delay]);
  return path && response?.path === path ? response : null;
}

export function useWikiLibrary(query, revision, tokenRevision) {
  return useWikiRequest(query && "/v1/wiki-library?" + new URLSearchParams(query), revision, tokenRevision, 100);
}

export function useWikiDocument(slug, revision, tokenRevision) {
  return useWikiRequest(slug && "/v1/wiki-document?" + new URLSearchParams({ slug }), revision, tokenRevision);
}

export function WikiNodePreview({ node, onClose, onOpenSource, onContentChange, revision }) {
  const { t } = useT();
  const page = useWikiDocument(node.slug, revision)?.data;
  return <section className="wiki-node-preview">
    <header className="content-actions-heading">
      <small>{t("Wiki page")}</small>
      <div className="content-edit-buttons">
        <ContentActions kind="wiki" id={node.slug} title={node.label} onChange={onContentChange} />
        {onClose && <button type="button" className="icon-button" aria-label={t("关闭节点详情")} onClick={onClose}><X size={15} /></button>}
      </div>
    </header>
    <h2>{page?.title || node.label}</h2>
    {page?.preview && <p>{previewText(page.preview)}</p>}
    <button type="button" className="recall-scene-link" onClick={() => onOpenSource({ wikiSlug: node.slug })}>
      {t("Open Wiki")}<ArrowUpRight size={14} />
    </button>
  </section>;
}

export function WikiPages({ library, selected, onSelect }) {
  const { t } = useT();
  const list = useRef(null);
  useLayoutEffect(() => {
    const current = list.current?.querySelector('[aria-current="page"]');
    if (!current) return;
    const parent = list.current.getBoundingClientRect();
    const row = current.getBoundingClientRect();
    if (row.top < parent.top) list.current.scrollTop += row.top - parent.top - 8;
    if (row.bottom > parent.bottom) list.current.scrollTop += row.bottom - parent.bottom + 8;
  }, [library, selected]);
  if (!library?.data?.pages.length) {
    return <p className="panel-empty" role="status">{t(!library ? "Loading Wiki…" : library.failed
      ? "Wiki is temporarily unavailable" : "No Wiki pages linked to this conversation.")}</p>;
  }
  return <div className="wiki-pages" ref={list}>
    {library.data.pages.map((page) => <button key={page.slug} type="button" className="wiki-page-button"
      aria-current={selected === page.slug ? "page" : undefined} onClick={() => onSelect(page.slug)}>
      <BookOpen size={15} aria-hidden="true" /><span>{page.title}</span>
    </button>)}
  </div>;
}

export function WikiDocument({ personal, slug, revision, tokenRevision, onOpenSource, onContentChange, harnessLabel }) {
  const { t } = useT();
  const response = useWikiDocument(slug, revision, tokenRevision);
  const page = response?.data;
  if (!page) return <p className="panel-empty" role="status">{t(response?.failed ? "Wiki is temporarily unavailable" : "Loading Wiki…")}</p>;
  const sources = new Map(page.sources.map((source) => [source.number, source]));
  const open = (number) => {
    const source = sources.get(number);
    if (source) onOpenSource(source);
  };
  const content = page.content.replace(/^\s*#(?!#)[ \t]+([^\r\n]+)(?:\r?\n|$)/, (heading, text) =>
    previewText(text.replace(/[ \t]+#+\s*$/, "")) === previewText(page.title) ? "" : heading);
  return <div className="wiki-document-scroll" key={slug}>
    <article className="wiki-document">
      <header className="content-actions-heading">
        <h1>{page.title}</h1>
        <ContentActions kind="wiki" id={slug} title={page.title} onChange={onContentChange} />
      </header>
      {personal && page.review && <TopicReview key={page.review.fingerprint || slug} slug={slug}
        review={page.review} onChange={onContentChange} onOpenSource={onOpenSource}/>}
      <ConversationText text={content} wikiSources={sources} onWikiSource={open} />
      {page.sources.length > 0 && <section className="wiki-sources">
        <h2>{t("Wiki sources")}</h2>
        {page.sources.map((source) => <div key={source.number}><button type="button" className="wiki-source-row" onClick={() => open(source.number)}>
          <span className="wiki-source-number">{source.number}</span>
          <span><strong>{source.title || t("View conversation")}</strong><small>{harnessLabel(source.agent)}
            {source.turn_index != null && " · " + t("Go to turn #{0}", [source.turn_index])}</small></span>
          <ArrowUpRight size={15} aria-hidden="true" />
        </button>
          {personal && source.memory_id && <div className="wiki-evidence-link">
            <Evidence memoryId={source.memory_id} onOpenSource={onOpenSource}/></div>}
        </div>)}
      </section>}
      {personal && <Revisions history={page.history} wiki/>}
    </article>
  </div>;
}
