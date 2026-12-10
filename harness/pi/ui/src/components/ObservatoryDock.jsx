import { useT } from "../i18n/index.js";
import { starTints } from "./starmapPaths.js";

const groups = [
  { key: "type:memory", kind: "type", value: "memory", label: "记忆", color: starTints.memory },
  { key: "type:cue", kind: "type", value: "cue", label: "关键词", color: starTints.cue },
  { key: "type:wiki", kind: "type", value: "wiki", label: "Wiki", color: starTints.wiki },
];

export default function ObservatoryDock({
  status, statusDetail, live, active, onOpenActivity, legend, onPin, onPreview, harnesses, machines, hint, onClear, clearLabel,
}) {
  const { t } = useT();
  const items = [...groups, ...harnesses.map((source) => ({
    key: "harness:" + source.id, kind: "harness", value: source.id, label: source.label, color: source.color,
  })), ...machines];
  return <div className="observatory-dock obs-glass" role="group" aria-label={t("图例与召回状态")}>
    <div className="obs-dock-status">
      <button type="button" className="obs-status-button" title={statusDetail ?? status} onClick={onOpenActivity}>
        <i className="obs-status-pulse" data-live={live} data-active={active} aria-hidden="true" />
        <span role="status">{status}</span>
      </button>
      {onClear && <button type="button" className="obs-status-clear" title={clearLabel} aria-label={clearLabel} onClick={onClear}>×</button>}
    </div>
    <span className="obs-dock-divider" aria-hidden="true" />
    <div className="obs-legend-scroll" role="group" aria-label={t("Filter star map by legend")}>
      {items.map((item) => <button key={item.key} type="button" className="obs-legend-chip"
        style={{ "--legend-color": item.color }} data-kind={item.kind}
        title={item.kind === "type" ? t(item.label) : item.label} aria-pressed={legend?.key === item.key}
        onFocus={(event) => { if (event.target.matches(":focus-visible")) onPreview(item); }}
        onBlur={() => onPreview(null)}
        onPointerEnter={(event) => { if (event.pointerType === "mouse") onPreview(item); }}
        onPointerLeave={() => onPreview(null)}
        onClick={() => { onPreview(null); onPin(legend?.key === item.key ? null : item); }}>
        {item.kind === "type" ? <i className={"star-key " + item.value} style={{ "--star-tint": item.color }} aria-hidden="true"><b /></i>
          : <i className="obs-legend-line" aria-hidden="true" />}
        <span>{item.kind === "type" ? t(item.label) : item.label}</span>
      </button>)}
    </div>
    <span className="obs-help">
      <button type="button" aria-label={t("Graph controls")} aria-describedby="observatory-controls-hint">?</button>
      <span id="observatory-controls-hint" role="tooltip">{hint}</span>
    </span>
  </div>;
}
