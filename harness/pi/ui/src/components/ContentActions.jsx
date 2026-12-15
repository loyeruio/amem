import { useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import * as Menu from "@radix-ui/react-dropdown-menu";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { MoreHorizontal, X } from "../icons.js";
import { describeMemory } from "./memoryText.js";

const itemPath = ({ kind, id }) => kind === "wiki"
  ? "/v1/wiki/" + id.split("/").map(encodeURIComponent).join("/")
  : "/v1/memories/" + encodeURIComponent(id);

export default function ContentActions({ personal, kind, id, title, onChange }) {
  const { t } = useT();
  const [action, setAction] = useState(null);
  const [draft, setDraft] = useState(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const wiki = kind === "wiki";
  const path = itemPath({ kind, id });
  const group = t(wiki ? "Wiki actions" : "Memory actions");
  const edit = t(wiki ? "Edit Wiki" : "Edit memory");
  const remove = t(wiki ? "Delete Wiki" : "Delete memory");

  async function open(next) {
    setAction(next);
    setError("");
    setDraft(null);
    if (next === "delete" && !wiki) return;
    setBusy(true);
    try {
      const item = await daemonRequest(path);
      const parsed = wiki ? null : describeMemory(item.line);
      setDraft(wiki ? item : { note: item.note_text != null, full: item.full_content != null, text: item.note_text ?? item.full_content ?? parsed.fact,
        context: item.context ?? parsed.context ?? "", gotcha: item.gotcha ?? parsed.gotcha ?? "", revision: item.revision });
    } catch {
      setError(t("Could not load this item. Close and reopen its actions to retry."));
    } finally { setBusy(false); }
  }

  async function submit(event) {
    event.preventDefault();
    setError("");
    setBusy(true);
    const deleting = action === "delete";
    try {
      let result;
      if (deleting) {
        const target = wiki ? `${path}?${new URLSearchParams({ revision: draft.revision })}` : path;
        result = await daemonRequest(target, { method: "DELETE" });
      } else {
        const body = wiki ? { content: draft.content, revision: draft.revision }
          : { edit: { text: draft.text, context: draft.context, gotcha: draft.gotcha, reason: draft.reason, verification: draft.verification, expected_revision: draft.revision } };
        result = await daemonRequest(path, { method: "PATCH", body });
      }
      setAction(null);
      onChange({ kind, id, deleting, undo: result.undo });
    } catch (cause) {
      setError(t(cause.message.startsWith("Daemon 409") ? "This item changed elsewhere. Reopen it and try again." : "Could not apply the change. Try again."));
    } finally { setBusy(false); }
  }

  const change = (key) => (event) => setDraft({ ...draft, [key]: event.target.value });
  const canSubmit = action === "delete" ? !wiki || !!draft?.revision : Boolean((wiki ? draft?.content : draft?.text)?.trim());
  return <>
    <Menu.Root modal={false}>
      <Menu.Trigger asChild><button type="button" className="icon-button content-actions-trigger" aria-label={group} title={group}><MoreHorizontal size={17} weight="bold" /></button></Menu.Trigger>
      <Menu.Portal><Menu.Content align="end" sideOffset={5} className="option-list content-actions-menu" onCloseAutoFocus={(event) => { if (action) event.preventDefault(); }}>
        <Menu.Item className="option-item" onSelect={() => open("edit")}>{edit}</Menu.Item>
        <Menu.Separator className="content-actions-separator" />
        <Menu.Item className="option-item content-danger" onSelect={() => open("delete")}>{remove}</Menu.Item>
      </Menu.Content></Menu.Portal>
    </Menu.Root>
    {action && <Dialog.Root open onOpenChange={(value) => { if (!value && !busy) setAction(null); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="modal-backdrop" />
        <Dialog.Content className={`settings-modal settings-dialog content-editor${wiki && action === "edit" ? " content-wiki-editor" : ""}`}>
          <header><div><Dialog.Title>{action === "delete" ? remove : edit}</Dialog.Title>
            <Dialog.Description>{title}</Dialog.Description></div>
            <Dialog.Close type="button" className="icon-button" disabled={busy} aria-label={t("Close")}><X size={17} /></Dialog.Close>
          </header>
          <form onSubmit={submit}>
            {action === "delete" ? <p>{t(wiki ? "The page will leave the Wiki and recall. Its source notes are kept." : "This memory will leave recall and the graph. The original conversation is kept.")}</p>
              : draft ? wiki ? <label>{t("Wiki Markdown")}<textarea rows={14} spellCheck={false} value={draft.content} onChange={change("content")} /></label>
              : <><label>{t("Memory text")}<textarea rows={draft.note ? 6 : 4} maxLength={draft.note || draft.full ? 4000 : 180} value={draft.text} onChange={change("text")} /></label>
                {!draft.note && <div className="content-memory-fields">
                  <label>{t("When it applies")}<input maxLength={draft.full ? 400 : 90} value={draft.context} onChange={change("context")} /></label>
                  <label>{t("What to watch for")}<input maxLength={draft.full ? 400 : 120} value={draft.gotcha} onChange={change("gotcha")} /></label>
                </div>}
                {personal && <><label>{t("Reason for change")}<input maxLength={400} placeholder={t("What changed? Optional")} value={draft.reason ?? ""} onChange={change("reason")} /></label>
                  <label>{t("Verification evidence")}<input maxLength={400} placeholder={t("Leave empty if unverified")} value={draft.verification ?? ""} onChange={change("verification")} /></label></>}
              </> : busy && <p role="status">{t("Loading…")}</p>}
            {error && <p className="content-danger" role="alert">{error}</p>}
            <div className="content-edit-buttons">
              <Dialog.Close type="button" className="secondary-button" disabled={busy}>{t("取消")}</Dialog.Close>
              <button type="submit" className={action === "delete" ? "secondary-button content-danger" : "primary-button"} disabled={busy || !canSubmit}>{action === "delete" ? remove : t("保存修改")}</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>}
  </>;
}

export function ContentNotice({ change, onRestore, onDismiss }) {
  const { t } = useT();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const undoable = change.deleting && (change.undo || change.kind === "wiki");
  async function restore() {
    setBusy(true);
    try {
      await daemonRequest(itemPath(change), { method: "PATCH", body: change.kind === "wiki" ? { restore: true } : { undo: change.undo } });
      onRestore({ ...change, deleting: false, restored: true });
    } catch { setError(t("Could not undo this deletion. Try again.")); }
    finally { setBusy(false); }
  }
  return <div className="content-notice">
    <span role={error ? "alert" : "status"}>{error || t(change.deleting ? "Deleted" : change.restored ? "Restored" : "Changes saved")}</span>
    {undoable && <button type="button" className="text-button" disabled={busy} onClick={restore}>{t("Undo deletion")}</button>}
    <button type="button" className="icon-button" aria-label={t("Close")} onClick={onDismiss}><X size={14} /></button>
  </div>;
}
