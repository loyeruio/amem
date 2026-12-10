import { useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { NotePencil, X } from "../icons.js";
import { useT } from "../i18n/index.js";
import HelpTip, { keepDialogOpenForHelp } from "./HelpTip.jsx";

export function ProfileEditorField({ label, value, limit, rows, placeholder, disabled, onChange }) {
  return <label className="persona-editor-field">
    <span className="persona-editor-label"><span>{label}</span>
      <span className="persona-editor-count" aria-hidden="true">{value.length} / {limit}</span>
    </span>
    <textarea value={value} maxLength={limit} rows={rows} placeholder={placeholder}
      disabled={disabled} onChange={(event) => onChange(event.target.value)} />
  </label>;
}

export default function ProfileEditorDialog({
  title, description, help, icon: Icon = NotePencil, children, triggerRef, onClose, onSubmit, saving, changed, error,
  submitLabel, busyLabel,
}) {
  const { t } = useT();
  const dialogRef = useRef(null);

  return <Dialog.Root open onOpenChange={(open) => { if (!open && !saving) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="persona-share-backdrop persona-editor-backdrop" />
      <Dialog.Content ref={dialogRef} className="persona-share-dialog persona-editor-dialog" onEscapeKeyDown={keepDialogOpenForHelp}
        onOpenAutoFocus={(event) => {
          const input = dialogRef.current?.querySelector("textarea");
          if (input) {
            event.preventDefault();
            input.focus({ preventScroll: true });
          }
        }}
        onCloseAutoFocus={(event) => { event.preventDefault(); triggerRef.current?.focus(); }}>
        <header className="persona-share-top persona-editor-top">
          <span className="persona-editor-icon" aria-hidden="true"><Icon size={20} /></span>
          <div>
            <div className="persona-editor-title">
              <Dialog.Title>{title}</Dialog.Title>
              {help && <HelpTip label={help.label}>{help.text}</HelpTip>}
            </div>
            <Dialog.Description>{description}</Dialog.Description>
          </div>
          <Dialog.Close asChild>
            <button type="button" className="persona-icon-button" aria-label={t("Close")} disabled={saving}><X size={19} /></button>
          </Dialog.Close>
        </header>
        <form className="persona-editor-form" onSubmit={onSubmit}>
          <div className="persona-editor-body">
            {children}
            {error && <p className="persona-editor-error" role="alert">{error}</p>}
          </div>
          <footer className="persona-editor-actions">
            <Dialog.Close asChild>
              <button type="button" className="secondary-button" disabled={saving}>{t("Cancel")}</button>
            </Dialog.Close>
            <button type="submit" className="primary-button" disabled={saving || !changed}>
              {saving ? (busyLabel || t("Saving…")) : (submitLabel || t("Save"))}
            </button>
          </footer>
        </form>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}

export function ProfileSummaryEditor({ initial, saving, onSave, ...dialog }) {
  const { t } = useT();
  const [draft, setDraft] = useState(initial);
  const [error, setError] = useState("");
  const changed = draft !== initial;

  async function submit(event) {
    event.preventDefault();
    if (saving || !changed) return;
    setError("");
    if (await onSave(draft, setError)) dialog.onClose();
  }

  return <ProfileEditorDialog {...dialog} title={t("Edit summary")}
    description={t("This summary appears on your profile and in the exported impression card.")}
    onSubmit={submit} saving={saving} changed={changed} error={error}>
    <ProfileEditorField label={t("Profile summary")} value={draft} limit={1000} rows={6}
      disabled={saving} onChange={(value) => { setDraft(value); setError(""); }} />
  </ProfileEditorDialog>;
}
