import { useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { QuestionIcon } from "@phosphor-icons/react/dist/csr/Question";

export function keepDialogOpenForHelp(event) {
  if (document.activeElement?.closest('.help-tip[data-open="true"]')) event.preventDefault();
}

export default function HelpTip({ label, children }) {
  const id = useId();
  const trigger = useRef(null);
  const tip = useRef(null);
  const [open, setOpen] = useState(false);
  useLayoutEffect(() => {
    if (!open) return;
    function position() {
      const anchor = trigger.current?.getBoundingClientRect();
      const bubble = tip.current;
      if (!anchor || !bubble) return;
      const x = Math.max(12, Math.min(anchor.left, window.innerWidth - bubble.offsetWidth - 12));
      const y = anchor.bottom + bubble.offsetHeight + 16 < window.innerHeight
        ? anchor.bottom + 6 : Math.max(12, anchor.top - bubble.offsetHeight - 6);
      bubble.style.left = x + "px";
      bubble.style.top = y + "px";
    }
    position();
    window.addEventListener("resize", position);
    window.addEventListener("scroll", position, true);
    return () => {
      window.removeEventListener("resize", position);
      window.removeEventListener("scroll", position, true);
    };
  }, [open]);

  return <span className="help-tip" data-open={open}
    onPointerEnter={(event) => { if (event.pointerType === "mouse") setOpen(true); }}
    onPointerLeave={(event) => {
      if (event.pointerType === "mouse" && !trigger.current?.matches(":focus-visible")) setOpen(false);
    }}>
    <button ref={trigger} className="help-tip-trigger" type="button" aria-label={label} aria-describedby={open ? id : undefined}
      onFocus={(event) => { if (event.currentTarget.matches(":focus-visible")) setOpen(true); }}
      onBlur={() => setOpen(false)}
      onClick={() => setOpen(true)}
      onKeyDown={(event) => {
        if (event.key !== "Escape" || !open) return;
        event.preventDefault();
        event.stopPropagation();
        setOpen(false);
      }}><QuestionIcon size={16} aria-hidden="true" /></button>
    {open && createPortal(<span ref={tip} className="help-tip-text" role="tooltip" id={id}>{children}</span>, document.body)}
  </span>;
}
