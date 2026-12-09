import { useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";

const fields = [
  ["profile", "Personal profile", "For example, the work you do and how you like to collaborate."],
  ["guidelines", "General guidelines", "For example, state the conclusion first and flag anything unverified."],
];

export default function PersonalContextEditor({ initial, limit, onSaved }) {
  const { t } = useT();
  const [saved, setSaved] = useState(initial);
  const [draft, setDraft] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [feedback, setFeedback] = useState(null);
  const changed = fields.some(([key]) => draft[key] !== saved[key]);

  async function save(event) {
    event.preventDefault();
    setFeedback(null);
    setSaving(true);
    try {
      const current = await daemonRequest("/v1/personal/context", { method: "PUT", body: draft });
      setSaved(current);
      setDraft(current);
      onSaved?.(current);
      setFeedback({ message: "Profile and guidelines saved." });
    } catch {
      setFeedback({ error: true, message: "Could not save. Your edits are still here." });
    } finally {
      setSaving(false);
    }
  }

  return <form className="profile-raw-context" id="profile-context-editor" onSubmit={save}>
    <div className="profile-section-head">
      <div>
        <h3>{t("Profile and guidelines shared with agents")}</h3>
        <p>{t("Connected assistants can read these defaults across projects as soon as you save.")}</p>
      </div>
    </div>
    {fields.map(([key, label, example]) => <label key={key}>
      <span>{t(label)}</span>
      <textarea value={draft[key]} placeholder={t(example)} rows={4} maxLength={limit} disabled={saving} onChange={(event) => {
        setDraft({ ...draft, [key]: event.target.value });
        setFeedback(null);
      }} />
    </label>)}
    <div className="profile-inline-actions">
      <button type="submit" className="primary-button" disabled={saving || !changed}>{t("Save profile and guidelines")}</button>
    </div>
    {feedback && <p role={feedback.error ? "alert" : "status"} className={feedback.error ? "error-banner" : undefined}>{t(feedback.message)}</p>}
  </form>;
}
