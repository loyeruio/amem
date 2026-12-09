import { useEffect, useId, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { X } from "../icons.js";
import AnnotationActions from "./AnnotationActions.jsx";
import PromptEditor from "./PromptEditor.jsx";

const groups = [
  ["llm", "Language model", "Extracts memories and organizes the Wiki."],
  ["embedding", "Embedding", "Finds related memories even when phrased differently."],
  ["reranker", "Reranker", "Moves the most relevant matches to the top."],
];
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const tabs = [
  ["prompts", "Prompts"],
  ["models", "Models"],
  ["sources", "Harness directories"],
  ["storage", "Local storage"],
  ["history", "Historical annotations"],
];

export default function PersonalSettings({ onClose, onSaved, initialTab = "prompts" }) {
  const { t } = useT();
  const id = useId();
  const scroll = useRef(null);
  const [tab, setTab] = useState(() => tabs.some(([value]) => value === initialTab) ? initialTab : tabs[0][0]);
  const [settings, setSettings] = useState(null);
  const [moveTo, setMoveTo] = useState("");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [ollama, setOllama] = useState(null);
  const [checkingOllama, setCheckingOllama] = useState(false);

  function selectTab(value) {
    setTab(value);
    if (scroll.current) scroll.current.scrollTop = 0;
  }

  useEffect(() => {
    const controller = new AbortController();
    daemonRequest("/v1/personal/settings", { signal: controller.signal })
      .then(setSettings).catch((cause) => { if (!controller.signal.aborted) setError(cause.message); });
    return () => controller.abort();
  }, []);

  const editModel = (group, key, value) => {
    setSettings((current) => ({ ...current, [group]: { ...current[group], [key]: value } }));
  };
  const editSource = (index, key, value) => {
    setSettings((current) => ({ ...current,
      sources: current.sources.map((source, i) => i === index ? { ...source, [key]: value } : source),
    }));
  };
  async function save(event, path, method, body) {
    event.preventDefault();
    setBusy(true);
    setNotice("");
    setError("");
    try {
      await daemonRequest(path, { method, body });
      setNotice(t("Applying changes…"));
      await wait(600);
      let current;
      for (let attempt = 0; attempt < 12; attempt++) {
        try { current = await daemonRequest("/v1/personal/settings"); break; }
        catch { await wait(350); }
      }
      if (!current) throw new Error(t("Amem is still reconnecting."));
      setSettings(current);
      if (path.endsWith("/data") && current.data_dir === settings.data_dir) {
        throw new Error(t("The library is still in its original location."));
      }
      setNotice(t("Settings saved."));
      onSaved();
    } catch (cause) {
      setNotice("");
      setError(cause.message);
    } finally { setBusy(false); }
  }

  const modelBody = () => Object.fromEntries(groups.map(([group]) => {
    const { configured, api_key, dimensions, max_dimensions, ...model } = settings[group];
    return [group, { ...model, dimensions: dimensions == null ? undefined : Number(dimensions), api_key: api_key?.trim() || undefined }];
  }));

  async function detectOllama() {
    setCheckingOllama(true);
    setError("");
    try { setOllama(await daemonRequest("/v1/personal/ollama-models")); }
    catch (cause) { setError(cause.message); }
    finally { setCheckingOllama(false); }
  }

  function chooseOllama(model) {
    if (!model) return;
    setSettings((current) => ({ ...current, llm: {
      ...current.llm, enabled: true, base_url: ollama.base_url, model, api_key: undefined,
    } }));
  }

  async function chooseOllamaEmbedding(model) {
    if (!model) return;
    setBusy(true);
    setError("");
    try {
      const result = await daemonRequest("/v1/personal/ollama-embedding", { method: "POST", body: { model } });
      setSettings((current) => ({ ...current, embedding: {
        ...current.embedding, enabled: true, base_url: result.base_url, model,
        api_key: undefined, dimensions: result.dimensions, request_dimensions: false,
      } }));
    } catch (cause) { setError(t(cause.message)); }
    finally { setBusy(false); }
  }

  return <Dialog.Root open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="modal-backdrop" />
      <Dialog.Content className="settings-modal settings-dialog personal-settings" aria-describedby={undefined}>
        <header className="personal-settings-heading">
          <div className="personal-settings-title">
            <Dialog.Title>{t("Personal settings")}</Dialog.Title>
            <span className="settings-version" title={t("System version")}>v{__AMEM_VERSION__}</span>
          </div>
          <Dialog.Close className="icon-button" disabled={busy} aria-label={t("Close")} title={t("Close")}><X size={19} /></Dialog.Close>
        </header>
        <div className="personal-tabs" role="tablist" aria-label={t("Personal settings")} onKeyDown={(event) => {
          const index = tabs.findIndex(([value]) => value === tab);
          const next = { Home: 0, End: tabs.length - 1,
            ArrowRight: (index + 1) % tabs.length, ArrowLeft: (index + tabs.length - 1) % tabs.length }[event.key];
          if (next === undefined) return;
          event.preventDefault();
          const value = tabs[next][0];
          selectTab(value);
          event.currentTarget.querySelectorAll("[role=tab]")[next].focus();
        }}>
          {tabs.map(([value, label]) => <button key={value} id={id + value} type="button" role="tab"
            aria-selected={tab === value} aria-controls={id + "-panel-" + value} tabIndex={tab === value ? 0 : -1}
            onClick={() => selectTab(value)}>{t(label)}</button>)}
        </div>
        <div className="personal-settings-body" ref={scroll}>
          {error && <p role="alert" className="error-banner">{error}</p>}
          {notice && <p role="status">{notice}</p>}
          {!settings && !error && <p className="personal-settings-loading" role="status">{t("Loading personal settings…")}</p>}
          <div role="tabpanel" id={id + "-panel-prompts"} aria-labelledby={id + "prompts"} hidden={tab !== "prompts"}>
            {settings?.prompts && <PromptEditor initial={settings.prompts} defaults={settings.prompt_defaults} limit={settings.prompt_limit} />}
          </div>
          <div role="tabpanel" id={id + "-panel-models"} aria-labelledby={id + "models"} hidden={tab !== "models"}>
            {settings && (
            <form onSubmit={(event) => save(event, "/v1/personal/models", "PUT", modelBody())}>
              <fieldset disabled={busy}>
                <legend>{t("Models")}</legend>
                <p>{t("Browsing conversations, keyword search, and manual notes work without a model.")}</p>
                <p>{t("A local model runs on your machine. Hosted models receive the text needed for a task and may bill you for usage.")}</p>
                <p>{t("Leave the API key blank to keep the saved key.")}</p>
                <div className="model-local-preset">
                  <button type="button" className="secondary-button" disabled={checkingOllama} onClick={detectOllama}>
                    {t(checkingOllama ? "Checking Ollama…" : "Find local Ollama models")}
                  </button>
                  {ollama?.models?.length > 0 && <label>{t("Use Ollama as the language model")}
                    <select defaultValue="" onChange={(event) => chooseOllama(event.target.value)}>
                      <option value="">{t("Choose an installed model")}</option>
                      {ollama.models.map((name) => <option key={name} value={name}>{name}</option>)}
                    </select>
                  </label>}
                  {ollama?.models?.length > 0 && <label>{t("Use Ollama for embeddings")}
                    <select defaultValue="" onChange={(event) => chooseOllamaEmbedding(event.target.value)}>
                      <option value="">{t("Choose an installed model")}</option>
                      {ollama.models.map((name) => <option key={name} value={name}>{name}</option>)}
                    </select>
                  </label>}
                  {ollama && !ollama.models.length && <p role="status">{t(ollama.available
                    ? "Ollama is running. No models are installed."
                    : "Ollama is unavailable on this machine.")}</p>}
                </div>
                {groups.map(([name, label, purpose]) => <div className="personal-model" key={name}>
                  <div className="personal-model-heading">
                    <div><strong id={"personal-model-" + name}>{t(label)}</strong><p>{t(purpose)}</p></div>
                    <button type="button" role="switch" className="model-switch" aria-labelledby={"personal-model-" + name}
                      aria-checked={settings[name].enabled} onClick={() => editModel(name, "enabled", !settings[name].enabled)}>
                      <span>{t(settings[name].enabled ? "Enabled" : "Disabled")}</span><i aria-hidden="true" />
                    </button>
                  </div>
                  <label>{t("API base URL")}<input type="url" value={settings[name].base_url} onChange={(e) => editModel(name, "base_url", e.target.value)} /></label>
                  <label>{t("Model name")}<input value={settings[name].model} onChange={(e) => editModel(name, "model", e.target.value)} /></label>
                  <label>{t("API key")}<input type="password" autoComplete="off" value={settings[name].api_key ?? ""}
                    placeholder={settings[name].configured ? t("Key configured") : ""} onChange={(e) => editModel(name, "api_key", e.target.value)} /></label>
                  {name === "embedding" && <>
                    <label>{t("Vector dimensions")}<input type="number" required min={1} max={settings.embedding.max_dimensions}
                      value={settings.embedding.dimensions} onChange={(e) => editModel(name, "dimensions", e.target.value)} /></label>
                    <label className="check-label" title={t("Enable when the model API accepts a dimensions parameter.")}>
                      <input type="checkbox" checked={settings.embedding.request_dimensions}
                        onChange={(e) => editModel(name, "request_dimensions", e.target.checked)} />{t("Send dimensions to the API")}
                    </label>
                  </>}
                </div>)}
                <button className="primary-button" type="submit">{t("Save models")}</button>
              </fieldset>
            </form>
            )}
          </div>
          <div role="tabpanel" id={id + "-panel-history"} aria-labelledby={id + "history"} hidden={tab !== "history"}>
            <fieldset>
              <AnnotationActions active={tab === "history"} all />
            </fieldset>
          </div>
          <div role="tabpanel" id={id + "-panel-sources"} aria-labelledby={id + "sources"} hidden={tab !== "sources"}>
            {settings && (
            <form onSubmit={(event) => save(event, "/v1/collector/sources", "PUT", settings.sources)}>
              <fieldset disabled={busy}>
                <legend>{t("Harness directories")}</legend>
                {settings.sources.map((source, index) => <div className="personal-source" key={index}>
                  <input aria-label={t("Harness")} value={source.adapter} onChange={(e) => editSource(index, "adapter", e.target.value)} required />
                  <input aria-label={t("Directory")} value={source.path} onChange={(e) => editSource(index, "path", e.target.value)} required />
                  <button className="text-button" type="button" onClick={() => setSettings({ ...settings, sources: settings.sources.filter((_, i) => i !== index) })}>{t("Remove")}</button>
                </div>)}
                <div className="personal-settings-actions">
                  <button className="secondary-button" type="button" onClick={() => setSettings({ ...settings, sources: [...settings.sources, { adapter: "", path: "" }] })}>{t("Add directory")}</button>
                  <button className="primary-button" type="submit">{t("Save directories")}</button>
                </div>
              </fieldset>
            </form>
            )}
          </div>
          <div role="tabpanel" id={id + "-panel-storage"} aria-labelledby={id + "storage"} hidden={tab !== "storage"}>
            {settings && (
            <form onSubmit={(event) => save(event, "/v1/personal/data", "POST", { path: moveTo })}>
              <fieldset disabled={busy}>
                <legend>{t("Local storage")}</legend>
                <p className="personal-current-path">{settings.data_dir}</p>
                <label>{t("New empty directory")}<input value={moveTo} onChange={(e) => setMoveTo(e.target.value)} required /></label>
                <button className="secondary-button" type="submit">{t("Move library")}</button>
              </fieldset>
            </form>
            )}
          </div>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
