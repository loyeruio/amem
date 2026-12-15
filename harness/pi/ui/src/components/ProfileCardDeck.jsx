import { Children, useEffect, useLayoutEffect, useRef, useState } from "react";
import { useT } from "../i18n/index.js";

function DeckArrow({ previous }) {
  return <svg viewBox="0 0 20 20" width="17" height="17" fill="none" aria-hidden="true"
    style={previous ? { transform: "rotate(180deg)" } : undefined}>
    <path d="M4 10h11m-4.5-4.5L15 10l-4.5 4.5" stroke="currentColor" strokeWidth="1.5"
      strokeLinecap="round" strokeLinejoin="round" />
  </svg>;
}

export default function ProfileCardDeck({ label, compact = false, wheel = false, dots = wheel, equalHeight = false, selectedId, onSelect, children }) {
  const { t } = useT();
  const cards = Children.toArray(children);
  const requested = selectedId == null ? null : cards.find((item) => item.props["data-deck-id"] === selectedId);
  const [current, setCurrent] = useState(() => ({ key: (requested || cards[0])?.key }));
  const pending = useRef(null);
  const stage = useRef(null);
  const wheelGesture = useRef({ last: 0, direction: 0, delta: 0, flipped: false });
  const gesture = useRef(null);
  const ignoreClick = useRef(false);
  const index = Math.max(0, cards.findIndex((card) => card.key === current.key));
  const card = cards[index];
  const outgoing = cards.find((item) => item.key === current.outgoingKey);
  const hasPrevious = index > 0;
  const hasNext = index < cards.length - 1;

  function move(direction, offset = 0) {
    const next = cards[index + direction];
    if (!next) return;
    if (outgoing) {
      // Finish the current motion before accepting the latest destination.
      pending.current = next.key;
      return;
    }
    if (next === card) return;
    setCurrent({ key: next.key, direction: Math.sign(direction), outgoingKey: card.key, offset });
    if (next !== requested) onSelect?.(next.props["data-deck-id"]);
  }

  useLayoutEffect(() => {
    if (requested && requested !== card) {
      pending.current = null;
      if (!outgoing) move(cards.indexOf(requested) - index);
      return;
    }
    if (outgoing || pending.current == null) return;
    const nextIndex = cards.findIndex((item) => item.key === pending.current);
    pending.current = null;
    if (nextIndex >= 0) move(nextIndex - index);
  });

  useEffect(() => {
    // Hiding a tab mid-flip cancels its CSS animation without an animationend event.
    if (!current.outgoingKey) return;
    const timer = setTimeout(() => {
      setCurrent((state) => state === current ? { key: state.key } : state);
    }, 350);
    return () => clearTimeout(timer);
  }, [current]);

  useEffect(() => {
    const element = stage.current;
    if (!wheel || !element || cards.length < 2) return;
    function turn(event) {
      if (event.ctrlKey || event.metaKey || gesture.current?.active ||
        event.target.closest("select, textarea, input, [data-deck-native-scroll]")) return;
      const delta = Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : event.deltaY;
      const direction = Math.sign(delta);
      if (!direction || !event.cancelable) return;
      const now = performance.now();
      const state = wheelGesture.current;
      if (now - state.last > 155 || direction !== state.direction) {
        Object.assign(state, { direction, delta: 0, flipped: false });
      }
      state.last = now;
      // Momentum from the last flip still belongs to the deck, even at its ends.
      if (state.flipped) {
        event.preventDefault();
        return;
      }
      if (direction > 0 ? !hasNext : !hasPrevious) return;
      if (delta === event.deltaY) {
        const bounds = element.getBoundingClientRect();
        const scrollArea = element.closest(".profile-studio-scroll, .user-guide-view");
        const viewport = scrollArea?.getBoundingClientRect();
        if (viewport) {
          const tabs = scrollArea.querySelector(".profile-pane-bar");
          const top = Math.max(viewport.top, tabs?.getBoundingClientRect().bottom ?? viewport.top);
          const height = viewport.bottom - top;
          const visible = Math.min(bounds.bottom, viewport.bottom) - Math.max(bounds.top, top);
          if (height <= 0 || visible < Math.min(bounds.height, height) * .8) return;
          // A tall card must be readable to its end in either scroll direction.
          if (bounds.height > height &&
            (direction > 0 ? bounds.bottom > viewport.bottom + 1 : bounds.top < top - 1)) return;
        }
      }
      event.preventDefault();
      state.delta += Math.abs(delta) * (event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 100 : 1);
      if (state.delta < 26) return;
      state.flipped = true;
      move(direction);
    }
    element.addEventListener("wheel", turn, { passive: false });
    return () => element.removeEventListener("wheel", turn);
  });

  function start(event) {
    ignoreClick.current = false;
    if (cards.length < 2 || !event.isPrimary || event.button !== 0 ||
      event.target.closest("button:not(.persona-ai-face), a, textarea, select, input, label, [data-deck-native-scroll], .persona-ai-details, .persona-evidence-quote")) return;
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
  const visibleCards = outgoing ? [outgoing, card] : [card];
  const entries = equalHeight ? cards : visibleCards;
  const position = t("Card {0} of {1}", [index + 1, cards.length]);
  return <div className="persona-deck" data-compact={compact || undefined}
    role="group" aria-label={label} onKeyDown={keyDown}>
    <div ref={stage} className="persona-deck-stage" data-prev={hasPrevious || undefined} data-next={hasNext || undefined}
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
      <div className="persona-deck-slide" data-equal-height={equalHeight || undefined} style={outgoing ? {
        "--deck-direction": current.direction,
        "--deck-exit-from": current.offset + "px",
        "--deck-exit-tilt": current.offset / 40 + "deg",
      } : undefined}>
        {entries.map((item) => {
          const leaving = item === outgoing;
          const front = item === card;
          return <div key={item.key} className="persona-deck-entry"
            data-motion={leaving ? "exit" : front && outgoing ? "enter" : undefined}
            inert={!front || undefined} aria-hidden={!front || undefined}
            onAnimationEnd={(event) => {
              if (!outgoing || !front || event.currentTarget !== event.target) return;
              setCurrent((state) => state === current ? { key: state.key } : state);
            }}>
            {item}
          </div>;
        })}
      </div>
    </div>
    {cards.length > 1 && (dots ? <div className="persona-deck-navigation persona-deck-pagination">
      {cards.map((item, cardIndex) => <button type="button" key={item.key}
        className="persona-deck-dot" aria-current={cardIndex === index ? "true" : undefined}
        aria-label={t("Card {0} of {1}", [cardIndex + 1, cards.length])}
        title={item.props["data-deck-label"]} onClick={() => move(cardIndex - index)} />)}
      <span className="persona-deck-count" role="status" aria-label={position}>{index + 1} / {cards.length}</span>
    </div> : <div className="persona-deck-navigation">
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
    </div>)}
  </div>;
}
