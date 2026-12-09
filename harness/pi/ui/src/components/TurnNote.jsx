import { useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest } from "../api.js";
import { NotePencil, X } from "../icons.js";
import { useT } from "../i18n/index.js";

function clampPosition(x, y, panel) {
  const padding = 10;
  return {
    x: Math.max(padding, Math.min(x, window.innerWidth - panel.offsetWidth - padding)),
    y: Math.max(padding, Math.min(y, window.innerHeight - panel.offsetHeight - padding)),
  };
}

export default function TurnNote({ target, drafts, onClose, onSaved }) {
  const { t } = useT();
  const key = target.sessionId + ":" + target.turn.turn_index;
  const [value, setValue] = useState(() => drafts.current.get(key) ?? "");
  const [open, setOpen] = useState(true);
  const [position, setPosition] = useState(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const surface = useRef(null);
  const textarea = useRef(null);
  const drag = useRef(null);

  useLayoutEffect(() => {
    const panel = surface.current;
    const below = target.anchor.bottom + 10;
    const above = target.anchor.top - panel.offsetHeight - 10;
    const y = below + panel.offsetHeight > window.innerHeight - 10 && above >= 10 ? above : below;
    setPosition(clampPosition(target.anchor.right - panel.offsetWidth, y, panel));
    const resize = () => setPosition((current) => current && clampPosition(current.x, current.y, panel));
    window.addEventListener("resize", resize);
    return () => window.removeEventListener("resize", resize);
  }, [target.anchor]);

  async function save(event) {
    event.preventDefault();
    if (!value.trim() || saving) return;
    setSaving(true);
    setError("");
    try {
      const fingerprint = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(target.turn.text));
      const signature = Array.from(new Uint8Array(fingerprint), (byte) => byte.toString(16).padStart(2, "0")).join("");
      const receipt = await daemonRequest("/v1/sessions/" + encodeURIComponent(target.sessionId) + "/annotations", {
        method: "POST", body: { turn_index: target.turn.turn_index, source_signature: signature, text: value },
      });
      drafts.current.delete(key);
      onSaved(receipt);
      setOpen(false);
    } catch (cause) {
      setError(t(cause.message.startsWith("Daemon 409:")
        ? "This message changed. Reopen it before saving."
        : "Could not save the memory note. Try again."));
    } finally {
      setSaving(false);
    }
  }

  return createPortal(<Dialog.Root open={open} modal={false} onOpenChange={(next) => { if (!saving) setOpen(next); }}>
    <Dialog.Content className="turn-note" ref={surface}
      style={position ? { left: position.x, top: position.y } : { visibility: "hidden" }}
      onInteractOutside={(event) => event.preventDefault()}
      onOpenAutoFocus={(event) => {
        event.preventDefault();
        textarea.current?.focus({ preventScroll: true });
      }}
      onCloseAutoFocus={(event) => {
        event.preventDefault();
        if (open) return;
        if (document.activeElement === document.body && target.trigger.isConnected) {
          target.trigger.focus({ preventScroll: true });
        }
        onClose();
      }}>
      <header className="turn-note-heading" onPointerDown={(event) => {
        if (event.button !== 0 || event.target.closest("button") || !position) return;
        drag.current = { id: event.pointerId, x: event.clientX - position.x, y: event.clientY - position.y };
        event.currentTarget.setPointerCapture(event.pointerId);
      }} onPointerMove={(event) => {
        const start = drag.current;
        if (start?.id === event.pointerId) {
          setPosition(clampPosition(event.clientX - start.x, event.clientY - start.y, surface.current));
        }
      }} onLostPointerCapture={() => { drag.current = null; }}>
        <span className="turn-note-mark" aria-hidden="true"><NotePencil size={18} /></span>
        <div className="turn-note-title">
          <Dialog.Title>{t("Add memory note")}</Dialog.Title>
          <Dialog.Description title={target.title}>{t("Turn #{0}", [target.displayTurn ?? target.turn.turn_index])} · {target.title}</Dialog.Description>
        </div>
        <Dialog.Close className="icon-button" disabled={saving} aria-label={t("Close")} title={t("Close")}><X size={16} /></Dialog.Close>
      </header>
      <form onSubmit={save}>
        <textarea ref={textarea} aria-label={t("Memory note")} placeholder={t("What would you like to remember?")}
          value={value} maxLength={1200} rows={4} onChange={(event) => {
            drafts.current.set(key, event.target.value);
            setValue(event.target.value);
          }} />
        {error && <p className="turn-note-error" role="alert">{error}</p>}
        <footer><small>{target.project ? t("Project: {0}", [target.project]) : t("This conversation only")}</small>
          <button className="primary-button" type="submit" disabled={!value.trim() || saving}>{t(saving ? "Saving…" : "Save note")}</button>
        </footer>
      </form>
    </Dialog.Content>
  </Dialog.Root>, document.body);
}
