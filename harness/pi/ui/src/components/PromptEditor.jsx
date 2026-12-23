import { useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import SegmentedControl from "./SegmentedControl.jsx";

const sections = {
  extraction: ["Conversation extraction", "Tell Amem what to look for in a conversation."],
  memory: ["Writing memories", "Decide which findings are worth keeping and what each memory should contain."],
  wiki: ["Organizing the Wiki", "Describe how to group related memories, structure pages, and write the Wiki."],
  impression_card: ["Impression card copy", "Adjust the tone and focus of Amem’s impression cards. Applies when you regenerate one card or the full set."],
};

export default function PromptEditor({ initial, defaults, limit }) {
  const { t } = useT();
  const [active, setActive] = useState("extraction");
  const [saved, setSaved] = useState(initial);
  const [draft, setDraft] = useState(initial);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState(false);
  const [label, description] = sections[active];
  const changed = Object.fromEntries(Object.keys(sections).filter((key) => draft[key] !== saved[key]).map((key) => [key, draft[key]]));

  function edit(value) {
    setDraft((current) => ({ ...current, [active]: value }));
    setNotice("");
    setError(false);
  }

  async function save(event) {
    event.preventDefault();
    if (!Object.keys(changed).length) return;
    setSaving(true);
    setNotice("");
    setError(false);
    try {
      const result = await daemonRequest("/v1/personal/prompts", { method: "PUT", body: changed });
      setSaved(result);
      setDraft(result);
      setNotice(t("Prompts saved."));
    } catch {
      setError(true);
      setNotice(t("Could not save the prompts. Your edits are still here."));
    } finally {
      setSaving(false);
    }
  }

  return <form onSubmit={save} className="personal-prompt-form">
    <fieldset disabled={saving}>
      <div className="settings-page-head">
        <div>
          <h3>{t("Writing prompts")}</h3>
          <p>{t("Saved prompts apply to future runs. Existing notes and sources stay available.")}</p>
        </div>
      </div>
      <div className="settings-card">
        <SegmentedControl label={t("Prompt type")} value={active} items={Object.entries(sections).map(([value, [name]]) => ({ value, label: t(name) }))}
          onChange={setActive} />
        <label className="personal-prompt-label">
          <span>{t(description)}</span>
          <textarea aria-label={t(label)} value={draft[active]} maxLength={limit} rows={6}
            onChange={(event) => edit(event.target.value)} />
        </label>
        <div className="personal-settings-actions">
          <button className="primary-button" type="submit" disabled={saving || !Object.keys(changed).length}>{t("Save prompts")}</button>
          <button className="text-button" type="button" disabled={draft[active] === defaults[active]}
            onClick={() => edit(defaults[active])}>{t("Restore default for this prompt")}</button>
        </div>
        {notice && <p role={error ? "alert" : "status"} className={error ? "error-banner" : undefined}>{notice}</p>}
      </div>
    </fieldset>
  </form>;
}
