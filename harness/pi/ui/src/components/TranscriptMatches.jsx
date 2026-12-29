import { useState } from "react";
import { ChevronDown } from "../icons.js";
import { useT } from "../i18n/index.js";

function highlight(text, query) {
  const terms = query.split(/\s+/).filter(Boolean).map(term => term.replace(/[.*+?^$()|[\]\\]/g, "\\$&"));
  const pieces = text.split(new RegExp("(" + terms.join("|") + ")", "iu"));
  return pieces.map((piece, index) => index % 2 ? <mark key={index}>{piece}</mark> : piece);
}

export function MatchSummary({ projects }) {
  const { t } = useT();
  const groups = [...projects.values()].flat();
  if (!groups.length) return null;
  const previews = groups.flat().map(session => session.transcript_preview);
  const count = previews.reduce((sum, preview) => sum + (preview?.hits.length ?? 0), 0);
  const maximum = previews.find(preview => preview?.more)?.hits.length;
  return <div className="session-match-summary" role="status">
    {t("Loaded · {0} conversations · {1} messages", [groups.length, count])}
    {maximum && <small>{t("Showing up to {0} messages per segment", [maximum])}</small>}
  </div>;
}

export function TranscriptMatches({ segments, query, title, onVisit }) {
  const { t } = useT();
  const [selected, setSelected] = useState(0);
  const matches = segments.flatMap(segment => (segment.transcript_preview?.hits ?? []).map(hit => ({
    sessionId: segment.session_id, turnIndex: hit.turn_index, passage: hit.text,
  })));
  const position = selected % (matches.length || 1);
  const hit = matches[position];
  const unavailable = segments.some(segment => !segment.transcript_preview);
  const titleMatch = title.toLowerCase().includes(query.toLowerCase());
  if (!hit) return <small className="session-match-kind">
    {t(unavailable ? "Message previews unavailable" : titleMatch ? "Title match" : "Index match only")}
  </small>;
  return <div className="session-match">
    <div className="session-match-bar">
      <span>{t("Turn {0}", [hit.turnIndex])}</span>
      {matches.length > 1 && <>
        <button type="button" aria-label={t("Earlier match")} onClick={() => setSelected(position + 1)}>
          <ChevronDown size={13} />
        </button>
        <span aria-live="polite">{position + 1} / {matches.length}</span>
        <button type="button" aria-label={t("Next match")} onClick={() => setSelected(position + matches.length - 1)}>
          <ChevronDown size={13} />
        </button>
      </>}
    </div>
    <button className="session-match-text" type="button" onClick={() => onVisit(hit)}
      aria-label={t("Open match at turn {0}", [hit.turnIndex])} title={hit.passage}>
      {highlight(hit.passage, query)}
    </button>
  </div>;
}
