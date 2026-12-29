import { useT } from "../i18n/index.js";
import { X } from "../icons.js";
import { starTints } from "./starmapPaths.js";

const groups = [
  { key: "type:memory", kind: "type", value: "memory", label: "记忆", color: starTints.memory },
  { key: "type:cue", kind: "type", value: "cue", label: "关键词", color: starTints.cue },
  { key: "type:wiki", kind: "type", value: "wiki", label: "Wiki", color: starTints.wiki },
];

export default function ObservatoryDock({
  status, statusDetail, live, active, onOpenActivity, legend, activeLegend, visibleCount, onPin, onPreview, harnesses, hint, onClear, clearLabel,
}) {
  const { t, language } = useT();
  const en = language === "en";
  const pinned = legend && legend.key === activeLegend?.key;
  const sources = harnesses.map((source) => ({
    key: "harness:" + source.id, kind: "harness", value: source.id, label: source.label, color: source.color,
  }));
  const label = (item) => item.kind === "type" ? t(item.label) : item.label;
  const chip = (item) => (
    <button key={item.key} type="button" className="obs-legend-chip"
      style={{ "--legend-color": item.color }} data-kind={item.kind}
      aria-pressed={legend?.key === item.key}
      onFocus={(event) => { if (event.target.matches(":focus-visible")) onPreview(item); }}
      onBlur={() => onPreview(null)}
      onPointerEnter={(event) => { if (event.pointerType === "mouse") onPreview(item); }}
      onPointerLeave={() => onPreview(null)}
      onClick={() => { onPreview(null); onPin(legend?.key === item.key ? null : item); }}>
      {item.kind === "type" ? <i className={"star-key " + item.value} style={{ "--star-tint": item.color }} aria-hidden="true"><b /></i>
        : <i className="obs-legend-line" aria-hidden="true" />}
      <span>{label(item)}</span>
    </button>
  );
  return <div className="observatory-dock obs-glass" role="group" aria-label={t("图例与召回状态")}>
    {activeLegend && <div className="obs-legend-readout obs-glass" style={{ "--legend-color": activeLegend.color }}>
      <span role="status">
        <strong>{label(activeLegend)}</strong>
        <span>{visibleCount.toLocaleString(language)} {en ? (visibleCount === 1 ? "node" : "nodes") : "个节点"}</span>
        <span>{pinned ? (en ? "Pinned" : "已固定") : (en ? "Click to pin" : "点击固定")}</span>
      </span>
      {pinned && <button type="button" className="icon-button" aria-label={en ? "Unpin legend" : "解除固定"}
        onClick={() => { onPreview(null); onPin(null); }}><X size={14} /></button>}
    </div>}
    <div className="obs-dock-status">
      <button type="button" className="obs-status-button" title={statusDetail ?? status} onClick={onOpenActivity}>
        <i className="obs-status-pulse" data-live={live} data-active={active} aria-hidden="true" />
        <span role="status">{status}</span>
      </button>
      {onClear && <button type="button" className="obs-status-clear" title={clearLabel} aria-label={clearLabel} onClick={onClear}>×</button>}
    </div>
    <span className="obs-dock-divider" aria-hidden="true" />
    <div className="obs-legend-scroll" role="group" aria-label={t("Filter star map by legend")}>
      <div className="obs-legend-types">{groups.map(chip)}</div>
      {sources.length > 0 && <div className="obs-legend-sources">{sources.map(chip)}</div>}
    </div>
    <span className="obs-help">
      <button type="button" aria-label={t("Graph controls")} aria-describedby="observatory-controls-hint">?</button>
      <span id="observatory-controls-hint" role="tooltip">{hint}<br />
        {en ? "Hover to preview a source. Click to pin, then click again or press Esc to clear." : "悬停图例预览，点击固定。再点一次或按 Esc 解除。"}<br />
        {en ? "Select a keyword to see which memories mention it. Links between keywords show that they occurred together."
          : "点关键词可查看提及它的记忆。两个关键词之间的共现线表示它们曾一起出现。"}
      </span>
    </span>
  </div>;
}
