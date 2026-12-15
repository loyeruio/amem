import { useT } from "../i18n/index.js";
import { memoryLabel } from "./memoryText.js";
import "./projectReplay.css";

const kinds = {
  same_excerpt: "Same source passage", shared_phrase: "Shared phrase",
  explicit_rename: "Recorded rename", stored_vector: "Similar meaning",
  similar_action: "Similar action", same_first_lock: "Same first lock",
};
const stops = {
  weak_signal: "The remaining links were too weak.",
  depth_limit: "Reached the requested depth.",
  bounded_frontier: "Only part of the graph was checked.",
  budget: "Reached the check limit.",
  exhausted: "No further supported links.",
};

export default function ProjectReplay({ trace, graph, activeStep, onPlay, onNode }) {
  const { t } = useT();
  const lookup = id => graph.nodes.find(node => node.id === id && !node.live_only);
  const label = id => {
    const node = lookup("memory:" + id);
    return node ? memoryLabel(node.label || node.compact_line || "") : t("Outside this view");
  };
  return <section className="project-replay" aria-label={t("Last project lookup")}>
    <header><strong>{t("Last project lookup")}</strong>
      <button type="button" onClick={() => onPlay()}>{t("Replay path")}</button>
    </header>
    <p>{t("{0} steps · {1} checks", [trace.waves.length, trace.checks ?? "–"])} · {t(stops[trace.stop_reason] || "Path complete")}</p>
    <ol>{trace.waves.map((wave, i) => <li key={i} data-active={activeStep === i + 1}>
      <button type="button" className="project-replay-step" aria-label={t("Show through step {0}", [i+1])}
        onClick={() => onPlay(i + 1)}>{String(i + 1).padStart(2, "0")}</button>
      <div>{wave.map(edge => {
        const from = label(edge.from);
        const to = label(edge.to);
        const target = lookup("memory:" + edge.to);
        const cue = edge.via && lookup("cue:" + edge.via);
        return <div key={edge.from + "/" + edge.to} className="project-replay-edge">
          <small>{edge.via ? cue?.label || t("Shared keyword") : t(kinds[edge.kind] || "Related source")}</small>
          <button type="button" title={from + " → " + to} disabled={!target}
            onClick={() => onNode(target)}><span>{from}</span><span aria-hidden="true">→</span><span>{to}</span></button>
        </div>;
      })}</div>
    </li>)}</ol>
    <p>{trace.review_count ? t("{0} branches need checking.", [trace.review_count]) + " " : ""}{t("Connections are clues. Open a result to check its source.")}</p>
  </section>;
}
