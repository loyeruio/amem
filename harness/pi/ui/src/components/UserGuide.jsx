import { useEffect, useRef, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { ArrowUpRight, BookOpen, Check, Copy, History, Layers2, Network, Settings2, Sparkles } from "../icons.js";
import { guides } from "../i18n/guide.js";
import ProfileCardDeck from "./ProfileCardDeck.jsx";
import "./profileStudio.css";
import "./userGuide.css";

const TOPIC_ICONS = {
  "model-options": Settings2,
  scenarios: BookOpen,
  sessions: History,
  coverage: Network,
  notes: Layers2,
  observatory: Network,
  profile: Sparkles,
  models: Settings2,
  mcp: ArrowUpRight,
};
const TOPIC_ACTIONS = { "model-options": "sessions", sessions: "sessions", observatory: "graph", models: "models" };

export default function UserGuide({ onOpenSessions, onOpenGraph, onOpenProfile, onOpenSettings }) {
  const { language, t } = useT();
  const guide = guides[language] ?? guides.en;
  const heading = useRef(null);
  const [copyStatus, setCopyStatus] = useState("");
  const [installCommand, setInstallCommand] = useState("");

  async function copyCommand(command) {
    try {
      await navigator.clipboard.writeText(command);
      setCopyStatus("Command copied");
    } catch {
      setCopyStatus("Select the command to copy it");
    }
  }
  useEffect(() => { heading.current?.focus(); }, []);
  useEffect(() => {
    const controller = new AbortController();
    daemonRequest("/v1/personal/settings", { signal: controller.signal })
      .then((settings) => setInstallCommand(settings.mcp_install_command || "")).catch(() => {});
    return () => controller.abort();
  }, []);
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
      {guide.sections.map(({ id, title, entries, steps, example, command, action }) => {
        const Icon = TOPIC_ICONS[id];
        const shortcut = TOPIC_ACTIONS[id];
        const links = [...(shortcut ? [[shortcut, guide[shortcut]]] : []), ...(action ? [action] : [])];
        return <section className="persona-card guide-topic" key={id} data-deck-label={title} aria-label={title}>
          <div className="guide-topic-icon"><Icon size={22} aria-hidden="true" /></div>
          <h2>{title}</h2>
          {entries && <dl className="guide-entries">
            {entries.map(([label, detail]) => <div key={label}>
              <dt>{label}</dt>
              <dd>{detail}</dd>
            </div>)}
          </dl>}
          {steps && <ol>{steps.map((step) => <li key={step}>{step}</li>)}</ol>}
          {command && <>
            <div className="guide-command">
              <pre><code>{installCommand || command}</code></pre>
              <button type="button" className="icon-button" aria-label={t("Copy command")}
                title={t(copyStatus || "Copy command")} onClick={() => copyCommand(installCommand || command)}>
                {copyStatus === "Command copied" ? <Check size={16} aria-hidden="true" /> : <Copy size={16} aria-hidden="true" />}
              </button>
            </div>
            {copyStatus && <p className="guide-copy-status" role="status">{t(copyStatus)}</p>}
          </>}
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
