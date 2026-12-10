import { useState } from "react";
import { daemonRequest } from "../api.js";
import { Settings2 } from "../icons.js";
import { useT } from "../i18n/index.js";
import ProfileEditorDialog, { ProfileEditorField } from "./ProfileEditorDialog.jsx";

const fields = [
  ["profile", "Personal profile", "For example, the work you do and how you like to collaborate."],
  ["guidelines", "General guidelines", "For example, state the conclusion first and flag anything unverified."],
];

export default function PersonalContextEditor({ initial, limit, triggerRef, onClose, onSaved }) {
  const { t } = useT();
  const [draft, setDraft] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const changed = fields.some(([key]) => draft[key] !== initial[key]);

  async function save(event) {
    event.preventDefault();
    if (saving || !changed) return;
    setError("");
    setSaving(true);
    try {
      const current = await daemonRequest("/v1/personal/context", { method: "PUT", body: draft });
      onSaved?.(current);
      onClose();
    } catch {
      setError(t("Could not save. Your edits are still here."));
    } finally {
      setSaving(false);
    }
  }

  return <ProfileEditorDialog title={t("Edit profile and guidelines")}
    description={t("Connected assistants can read these defaults across projects as soon as you save.")}
    icon={Settings2} triggerRef={triggerRef} onClose={onClose}
    onSubmit={save} saving={saving} changed={changed} error={error}>
    {fields.map(([key, label, example]) => <ProfileEditorField key={key}
      value={draft[key] || ""} label={t(label)} placeholder={t(example)} rows={4} limit={limit}
      disabled={saving} onChange={(value) => { setDraft({ ...draft, [key]: value }); setError(""); }} />)}
  </ProfileEditorDialog>;
}
