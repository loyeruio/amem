import { useEffect, useRef } from "react";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, BookOpen, History, Layers2, Network, Settings2, Sparkles } from "../icons.js";
import { guides } from "../i18n/guide.js";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import "./profileStudio.css";
import "./userGuide.css";

const TOPIC_ICONS = [History, Layers2, Network, Sparkles, Settings2, ArrowUpRight];
const TOPIC_ACTIONS = { sessions: "sessions", observatory: "graph", models: "models" };

export default function UserGuide({ onOpenSessions, onOpenGraph, onOpenProfile, onOpenSettings }) {
  const { language, t } = useT();
  const guide = guides[language] ?? guides.en;
  const heading = useRef(null);
  useEffect(() => { heading.current?.focus(); }, []);
  const actions = {
    sessions: onOpenSessions,
    graph: () => onOpenGraph(),
    profile: onOpenProfile,
    models: () => onOpenSettings("models"),
    sources: () => onOpenSettings("sources"),
  };

  return <main className="user-guide" aria-labelledby="guide-title">
    <header className="guide-hero">
      <div className="guide-heading">
        <BookOpen size={22} aria-hidden="true" />
        <h1 id="guide-title" ref={heading} tabIndex={-1}>{t("User guide")}</h1>
      </div>
      <p>{guide.description}</p>
    </header>
    <ProfileCardDeck label={t("User guide")} wheel>
      {guide.sections.map(({ id, title, steps, example, command, action }, index) => {
        const Icon = TOPIC_ICONS[index] ?? BookOpen;
        const shortcut = TOPIC_ACTIONS[id];
        const links = [...(shortcut ? [[shortcut, guide[shortcut]]] : []), ...(action ? [action] : [])];
        return <section className="persona-card guide-topic" key={id} data-deck-label={title} aria-label={title}>
          <div className="guide-topic-icon"><Icon size={22} aria-hidden="true" /></div>
          <h2>{title}</h2>
          <ol>{steps.map((step) => <li key={step}>{step}</li>)}</ol>
          {command && <pre><code>{command}</code></pre>}
          {example && <blockquote>{example}</blockquote>}
          {links.length > 0 && <div className="guide-section-actions">
            {links.map(([name, label]) => <button className="secondary-button" key={name} onClick={actions[name]}>
              {label}<ArrowUpRight size={14} aria-hidden="true" />
            </button>)}
          </div>}
        </section>;
      })}
    </ProfileCardDeck>
  </main>;
}
