import { useEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, BookOpen, Folder, History, Layers2, Network, Settings2, Sparkles, Terminal } from "../icons.js";
import ModelChoices from "./ModelChoices.jsx";
import { guides } from "../i18n/guide.js";
import { McpSetup } from "./AgentSourceReport.jsx";
import OptionMenu from "./OptionMenu.jsx";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import "./profileStudio.css";
import "./userGuide.css";

const TOPIC_ICONS = {
  "model-options": Settings2,
  review: Folder,
  sessions: History,
  coverage: Network,
  notes: Layers2,
  observatory: Network,
  profile: Sparkles,
  models: Settings2,
  mcp: Terminal,
};
const TOPIC_ACTIONS = {
  sessions: "sessions", notes: "sessions", review: "review", profile: "profile",
  observatory: "graph", coverage: "sources", models: "models", "model-options": "models",
};

export default function UserGuide({ onOpenSessions, onOpenReview, onOpenGraph, onOpenProfile, onOpenSettings }) {
  const { language, t } = useT();
  const guide = guides[language] ?? guides.en;
  const heading = useRef(null);
  const [topic, setTopic] = useState(guide.sections[0].id);
  const [setup, setSetup] = useState();
  const zh = language === "zh-CN";

  useEffect(() => { heading.current?.focus(); }, []);
  useEffect(() => {
    const scroller = heading.current?.closest(".user-guide-view");
    if (scroller && scroller.scrollTop > 0) scroller.scrollTop = 0;
  }, [topic]);
  useEffect(() => {
    if (topic !== "mcp") return;
    const controller = new AbortController();
    setSetup(undefined);
    daemonRequest("/v1/personal/settings", { signal: controller.signal })
      .then((settings) => { if (!controller.signal.aborted) setSetup(settings); })
      .catch(() => { if (!controller.signal.aborted) setSetup(null); });
    return () => controller.abort();
  }, [topic]);
  const actions = {
    sessions: onOpenSessions,
    graph: () => onOpenGraph({ sample: true }),
    profile: onOpenProfile,
    review: onOpenReview,
    models: () => onOpenSettings("models"),
    sources: () => onOpenSettings("sources"),
  };

  return <main className="user-guide" aria-labelledby="guide-title">
    <header className="guide-hero">
      <div className="guide-heading">
        <BookOpen size={22} aria-hidden="true" />
        <h1 id="guide-title" ref={heading} tabIndex={-1}>{t("User guide")}</h1>
        <div className="guide-tools">
          <OptionMenu label={guide.contents} value={topic} onChange={setTopic} icon={Layers2}
            options={guide.sections.map(({ id, menu }, i) => ({ value: id, label: menu, meta: i + 1 }))} />
          <button type="button" className="secondary-button guide-compare"
            data-active={topic === "model-options"}
            onClick={() => setTopic(topic === "model-options" ? guide.sections[0].id : "model-options")}>
            {topic === "model-options" ? <BookOpen size={15} aria-hidden="true" /> : <Settings2 size={15} aria-hidden="true" />}
            {topic === "model-options" ? guide.overview : zh ? "模型怎么选" : "Compare models"}
          </button>
          <button type="button" className="secondary-button guide-mcp"
            onClick={() => setTopic(topic === "mcp" ? guide.sections[0].id : "mcp")}>
            {topic === "mcp" ? <BookOpen size={15} aria-hidden="true" /> : <Terminal size={15} aria-hidden="true" />}
            {topic === "mcp" ? guide.overview : guide.mcp.title}
          </button>
        </div>
      </div>
      <p>{guide.description}</p>
    </header>
    <nav className="first-path" aria-label={zh ? "三步体验" : "Three steps"}>
      {guide.sections.slice(0, 3).map(({ id }, index) => {
        const Icon = TOPIC_ICONS[id];
        const titles = zh ? ["找到对话", "点亮星图", "拿到印象卡"] : ["Find a chat", "Light up the map", "Get a card"];
        return <button key={id} type="button" onClick={() => setTopic(id)}
          aria-current={topic === id ? "step" : undefined}>
          <span><Icon size={16} aria-hidden="true" /></span>
          <b>0{index + 1}</b>{titles[index]}
        </button>;
      })}
    </nav>
    <ProfileCardDeck label={t("User guide")} wheel selectedId={topic} onSelect={setTopic}>
      {guide.sections.map(({ id, title, lead, entries, steps }, index) => {
        const Icon = TOPIC_ICONS[id];
        const shortcut = TOPIC_ACTIONS[id];
        const prev = guide.sections[index - 1];
        const next = guide.sections[index + 1];
        const group = id === "coverage" ? guide.help : index < 3 ? guide.start : index < 6 ? guide.more : guide.advanced;
        return <section className="persona-card guide-topic" key={id} data-deck-id={id} data-deck-label={title} aria-label={title}>
          <div className="guide-chapter">
            <span className="guide-topic-icon"><Icon size={20} aria-hidden="true" /></span>
            {group}
          </div>
          <h2>{title}</h2>
          <p className="guide-lead">{lead}</p>
          {id === "model-options" && <ModelChoices />}
          {entries && <dl className="guide-entries">
            {entries.map(([label, detail]) => <div key={label}>
              <dt>{label}</dt>
              <dd>{detail}</dd>
            </div>)}
          </dl>}
          {id === "mcp" && <McpSetup setup={setup} installCommand={setup === undefined ? undefined : setup?.mcp_install_command || null} />}
          {steps && <ol>{steps.map((step) => <li key={step}>{step}</li>)}</ol>}
          <div className="guide-section-actions">
            {shortcut && <button type="button" className={index < 3 ? "primary-button" : "secondary-button"} onClick={actions[shortcut]}>
              {id === "observatory" ? (zh ? "预览或试提炼" : "Preview or try") : guide[shortcut]}<ArrowUpRight size={14} aria-hidden="true" />
            </button>}
            {id === "profile" && <button type="button" className="text-button" onClick={() => setTopic("mcp")}>{guide.mcp.title}</button>}
            {id === "sessions" && <button type="button" className="text-button" onClick={actions.sources}>
              {guide.missing}
            </button>}
          </div>
          <footer className="guide-pager">
            {prev && <button type="button" className="text-button" onClick={() => setTopic(prev.id)}>
              <span aria-hidden="true">←</span> {guide.back}
            </button>}
            <button type="button" className="text-button guide-forward" onClick={() => setTopic(next?.id ?? guide.sections[0].id)}>
              {next ? <>{guide.next} · {next.title}</> : guide.overview} <span aria-hidden="true">→</span>
            </button>
          </footer>
        </section>;
      })}
    </ProfileCardDeck>
  </main>;
}
