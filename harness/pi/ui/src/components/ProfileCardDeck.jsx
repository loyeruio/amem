import { Children, useRef, useState } from "react";
import { useT } from "../i18n/index.js";

function DeckArrow({ previous }) {
  return <svg viewBox="0 0 20 20" width="17" height="17" fill="none" aria-hidden="true"
    style={previous ? { transform: "rotate(180deg)" } : undefined}>
    <path d="M4 10h11m-4.5-4.5L15 10l-4.5 4.5" stroke="currentColor" strokeWidth="1.5"
      strokeLinecap="round" strokeLinejoin="round" />
  </svg>;
}

export default function ProfileCardDeck({ label, compact = false, children }) {
  const { t } = useT();
  const cards = Children.toArray(children);
  const [current, setCurrent] = useState(null);
  const gesture = useRef(null);
  const ignoreClick = useRef(false);
  const index = Math.max(0, cards.findIndex((card) => card.key === current?.key));
  const card = cards[index];
  const outgoing = cards.find((card) => card.key === current?.outgoingKey);
  const hasPrevious = index > 0;
  const hasNext = index < cards.length - 1;

  function move(direction, offset = 0) {
    const next = cards[index + direction];
    if (next) setCurrent({ key: next.key, direction, outgoingKey: card.key, offset });
  }

  function start(event) {
    ignoreClick.current = false;
    if (cards.length < 2 || !event.isPrimary || event.button !== 0 ||
      event.target.closest("button, a, textarea, select, input, label, .persona-ai-details, .persona-evidence-quote")) return;
    gesture.current = { id: event.pointerId, x: event.clientX, y: event.clientY, distance: 0, active: false };
  }

  function drag(event) {
    const state = gesture.current;
    if (!state || state.id !== event.pointerId) return;
    const dx = event.clientX - state.x;
    if (!state.active) {
      const dy = event.clientY - state.y;
      if (Math.abs(dy) > Math.abs(dx) && Math.abs(dy) > 9) {
        gesture.current = null;
        return;
      }
      if (Math.abs(dx) < 9) return;
      state.active = true;
      window.getSelection()?.removeAllRanges();
      event.currentTarget.setPointerCapture(event.pointerId);
      event.currentTarget.dataset.dragging = "true";
    }
    state.distance = dx;
    const atEnd = dx > 0 ? !hasPrevious : !hasNext;
    const offset = Math.max(-132, Math.min(132, dx * (atEnd ? .18 : .7)));
    state.offset = offset;
    event.currentTarget.style.setProperty("--deck-offset", offset + "px");
    event.currentTarget.style.setProperty("--deck-tilt", offset / 40 + "deg");
  }

  function finish(event) {
    const state = gesture.current;
    if (!state || state.id !== event.pointerId) return;
    gesture.current = null;
    if (!state.active) return;
    ignoreClick.current = event.type === "pointerup";
    delete event.currentTarget.dataset.dragging;
    event.currentTarget.style.removeProperty("--deck-offset");
    event.currentTarget.style.removeProperty("--deck-tilt");
    if (event.type === "pointerup" && Math.abs(state.distance) > 52) {
      move(state.distance < 0 ? 1 : -1, state.offset);
    }
  }

  function keyDown(event) {
    if (!event.target.matches(".persona-deck-stage") && !event.target.closest(".persona-deck-navigation")) return;
    if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    event.preventDefault();
    move(event.key === "ArrowLeft" ? -1 : 1);
  }

  if (!card) return null;
  const position = t("Card {0} of {1}", [index + 1, cards.length]);
  return <div className="persona-deck" data-compact={compact || undefined}
    role="group" aria-label={label} onKeyDown={keyDown}>
    <div className="persona-deck-stage" data-prev={hasPrevious || undefined} data-next={hasNext || undefined}
      data-switching={Boolean(outgoing) || undefined}
      tabIndex={cards.length > 1 ? 0 : undefined} aria-label={cards.length > 1 ? position : undefined}
      onPointerDown={start} onPointerMove={drag} onPointerUp={finish}
      onPointerCancel={finish}
      onLostPointerCapture={(event) => {
        if (event.target === event.currentTarget) finish(event);
      }}
      onClickCapture={(event) => {
        if (!ignoreClick.current || event.detail === 0) return;
        ignoreClick.current = false;
        event.preventDefault();
        event.stopPropagation();
      }}>
      {(hasPrevious || hasNext) && <div className="persona-deck-backs" aria-hidden="true">
        {hasPrevious && <span className="persona-deck-back persona-deck-back-left" />}
        {hasNext && <span className="persona-deck-back persona-deck-back-right" />}
      </div>}
      <div className="persona-deck-slide" style={outgoing ? {
        "--deck-direction": current.direction,
        "--deck-exit-from": current.offset + "px",
        "--deck-exit-tilt": current.offset / 40 + "deg",
      } : undefined}>
        {(outgoing ? [outgoing, card] : [card]).map((item) => {
          const leaving = item === outgoing;
          return <div key={item.key} className="persona-deck-entry"
            data-motion={outgoing ? (leaving ? "exit" : "enter") : undefined}
            inert={leaving || undefined} aria-hidden={leaving || undefined}
            onAnimationEnd={(event) => {
              if (!outgoing || leaving || event.currentTarget !== event.target) return;
              setCurrent((state) => state === current ? { ...state, outgoingKey: null } : state);
            }}>
            {item}
          </div>;
        })}
      </div>
    </div>
    {cards.length > 1 && <div className="persona-deck-navigation">
      <button type="button" className="persona-icon-button" aria-label={t("Previous card")}
        title={t("Previous card")} disabled={!hasPrevious} onClick={() => move(-1)}>
        <DeckArrow previous />
      </button>
      <span className="persona-deck-count" aria-label={position} aria-live="polite">
        <strong>{String(index + 1).padStart(2, "0")}</strong><span aria-hidden="true">/</span>{String(cards.length).padStart(2, "0")}
      </span>
      <button type="button" className="persona-icon-button" aria-label={t("Next card")}
        title={t("Next card")} disabled={!hasNext} onClick={() => move(1)}>
        <DeckArrow />
      </button>
    </div>}
  </div>;
}
