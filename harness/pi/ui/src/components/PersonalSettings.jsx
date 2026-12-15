import { useEffect, useId, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import HelpTip, { keepDialogOpenForHelp } from "./HelpTip.jsx";
import OptionMenu from "./OptionMenu.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import { BookOpen, Folder, History, Layers2, Network, Settings2, X } from "../icons.js";
import AnnotationActions from "./AnnotationActions.jsx";
import PromptEditor from "./PromptEditor.jsx";
import ProjectBoundaries from "./ProjectBoundaries.jsx";
import AgentSourceReport from "./AgentSourceReport.jsx";

const groups = [
  ["llm", "Language model", "Extracts memories and organizes the Wiki."],
  ["embedding", "Embedding", "Finds related memories even when phrased differently."],
  ["reranker", "Reranker", "Moves the most relevant matches to the top."],
];
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const modelTestErrors = {
  dimensions: "The returned vector length does not match the configured dimensions.",
  key_required: "Enter the API key for this endpoint.",
  timeout: "The model did not respond in time.",
  unreachable: "Could not connect to the model API. Check the address and network.",
  invalid_response: "The response does not match this model type.",
  authentication: "The model provider rejected the credentials or permissions.",
  not_found: "The model or API path was not found. Check the base URL and model name.",
  rate_limited: "The provider rate-limited the test. Check the quota or try again later.",
  rejected: "The provider rejected the test. Check the model settings and quota.",
};
function storageSize(bytes, language) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  const index = bytes < 1024 ? 0 : Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  return new Intl.NumberFormat(language, { maximumFractionDigits: index ? 1 : 0 })
    .format(bytes / 1024 ** index) + " " + units[index];
}

const languageChoices = [
  { value: "zh-CN", label: "简体中文" },
  { value: "en", label: "English" },
];

const tabs = [
  ["sources", "Agent sources", Network],
  ["models", "Models", Settings2],
  ["prompts", "Prompts", BookOpen],
  ["projects", "Projects & sync", Folder],
  ["storage", "Local storage", Layers2],
  ["history", "Historical annotations", History],
];

const originLabels = { personal: "Personal settings", hub: "Hub account", default: "Built-in default", config: "Configuration file", environment: "Environment variable", none: "No key" };
const endpoint = value => value?.trim().replace(/\/+$/, "");
const changed = model => endpoint(model.original ?? model.base_url) !== endpoint(model.base_url);

const localLabels = {
  siliconflow: "硅基流动 · 中国站", "siliconflow-intl": "硅基流动 · 国际站", qwen: "千问 · 北京",
};

function ProviderPicker({ group, presets, current, edit }) {
  const { language } = useT();
  if (!presets?.length) return null;
  const zh = language === "zh-CN";
  // Language affects display order only. It never selects a host on the user's behalf.
  const preferred = zh ? ["deepseek", "qwen", "siliconflow"] : ["openai", "gemini", "mistral", "groq", "openrouter"];
  const rank = item => {
    const index = preferred.indexOf(item.id);
    return index < 0 ? preferred.length : index;
  };
  const options = [...presets].sort((a, b) => rank(a) - rank(b)).map(item => ({
    value: item.id,
    label: (zh && localLabels[item.id]) || item.label,
    meta: new URL(item.base_url).hostname,
  }));
  const selected = presets.find(item => item.base_url === endpoint(current.base_url) && item.model === current.model);
  const placeholder = current.base_url || current.model
    ? (zh ? "自定义配置" : "Custom settings")
    : (zh ? "选择服务商" : "Choose provider");
  const label = zh ? "服务商预设" : "Provider preset";
  return <div className="provider-picker">
    <OptionMenu label={label} value={selected?.id ?? ""} placeholder={placeholder}
      menuClassName="dialog-option-list provider-options" options={options}
      onChange={value => {
        const preset = presets.find(item => item.id === value);
        edit(group, "base_url", preset.base_url);
        edit(group, "model", preset.model);
        if (group === "embedding") {
          edit(group, "request_dimensions", false);
          edit(group, "dimensions", preset.dimensions);
        }
        edit(group, "enabled", true);
      }} />
    <span>{zh ? "选预设自动填写，也可在下方自定义。" : "Choose a preset or enter your own settings below."}</span>
  </div>;
}

export default function PersonalSettings({ runningVersion, onClose, onSaved, initialTab = "sources", onRestoreFocus }) {
  const { t, language, setLanguage } = useT();
  const id = useId();
  const scroll = useRef(null);
  const [tab, setTab] = useState(() => tabs.some(([value]) => value === initialTab) ? initialTab : tabs[0][0]);
  const [settings, setSettings] = useState(null);
  const [moveTo, setMoveTo] = useState("");
  const [storage, setStorage] = useState(null);
  const [sourceRevision, setSourceRevision] = useState(0);
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState("");
  const [error, setError] = useState("");
  const [ollama, setOllama] = useState(null);
  const [checkingOllama, setCheckingOllama] = useState(false);
  const [testingModel, setTestingModel] = useState(null);
  const [modelTests, setModelTests] = useState({});
  const currentProbe = useRef(null);

  useEffect(() => () => currentProbe.current?.abort(), []);

  function selectTab(value) {
    setTab(value);
    if (scroll.current) scroll.current.scrollTop = 0;
  }

  useEffect(() => {
    const controller = new AbortController();
    daemonRequest("/v1/personal/settings", { signal: controller.signal })
      .then(setSettings).catch((cause) => { if (!controller.signal.aborted) setError(t(cause.message)); });
    return () => controller.abort();
  }, []);

  const dataDir = settings?.data_dir;
  useEffect(() => {
    if (tab !== "storage" || !dataDir) return;
    const controller = new AbortController();
    setStorage(null);
    daemonRequest("/v1/personal/storage-usage", { signal: controller.signal })
      .then((usage) => {
        if (!controller.signal.aborted) setStorage(usage);
      })
      .catch(() => {
        if (!controller.signal.aborted) setStorage({ unavailable: true });
      });
    return () => controller.abort();
  }, [tab, dataDir]);

  const editModel = (group, key, value) => {
    setModelTests((current) => ({ ...current, [group]: null }));
    setSettings((current) => {
      const old = current[group];
      const next = { ...old, original: old.original ?? old.base_url, [key]: value };
      if (key === "base_url" && endpoint(old.base_url) !== endpoint(value)) next.api_key = undefined;
      return { ...current, [group]: next };
    });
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
      if (path.endsWith("/sources")) setSourceRevision(n => n + 1);
      setModelTests({});
      if (path.endsWith("/data") && current.data_dir === settings.data_dir) {
        throw new Error(t("The library is still in its original location."));
      }
      setNotice(t("Settings saved."));
      onSaved();
    } catch (cause) {
      setNotice("");
      setError(t(cause.message));
    } finally { setBusy(false); }
  }

  const modelBody = () => Object.fromEntries(groups.map(([group]) => {
    const { configured, original, source, api_key, dimensions, max_dimensions, ...model } = settings[group];
    return [group, { ...model, dimensions: dimensions == null ? undefined : Number(dimensions), api_key: api_key?.trim() || undefined }];
  }));

  async function testModel(name) {
    if (currentProbe.current) return;
    const controller = new AbortController();
    currentProbe.current = controller;
    setTestingModel(name);
    setModelTests((current) => ({ ...current, [name]: null }));
    try {
      const result = await daemonRequest("/v1/personal/models/test", {
        method: "POST", body: { kind: name, model: modelBody()[name], detect_dimensions: name === "embedding" && !settings.embedding.request_dimensions }, signal: controller.signal,
      });
      if (controller.signal.aborted) return;
      if (name === "embedding" && !settings.embedding.request_dimensions &&
          result.ok && Number.isSafeInteger(result.dimensions) &&
          result.dimensions > 0 && result.dimensions <= settings.embedding.max_dimensions) {
        editModel("embedding", "dimensions", result.dimensions);
        setModelTests((current) => ({ ...current, embedding: {
          ok: true, message: language === "zh-CN" ? "已识别并填入 " + result.dimensions + " 维，保存后生效。" :
            "Detected " + result.dimensions + " dimensions. Save to apply.",
        } }));
        return;
      }
      const message = result.ok
        ? (result.dimensions ? t("Model test passed · {0} dimensions", [result.dimensions]) : t("Model test passed."))
        : result.reason === "dimensions" && result.dimensions != null
          ? t("Expected {0} dimensions, but the model returned {1}.", [settings.embedding.dimensions, result.dimensions])
          : t(modelTestErrors[result.reason] ?? "The model test failed. Check the configuration.");
      setModelTests((current) => ({ ...current, [name]: { ok: result.ok, message } }));
    } catch (cause) {
      if (controller.signal.aborted) return;
      const message = cause.message.startsWith("Daemon 400:")
        ? t("Check the API base URL, model name, and vector dimensions.")
        : t("Could not complete the model test. Try again.");
      setModelTests((current) => ({ ...current, [name]: { ok: false, message } }));
    } finally {
      currentProbe.current = null;
      if (!controller.signal.aborted) setTestingModel(null);
    }
  }

  async function detectOllama() {
    setCheckingOllama(true);
    setError("");
    try { setOllama(await daemonRequest("/v1/personal/ollama-models")); }
    catch (cause) { setError(t(cause.message)); }
    finally { setCheckingOllama(false); }
  }

  function chooseOllama(model) {
    if (!model) return;
    setModelTests((current) => ({ ...current, llm: null }));
    setSettings((current) => ({ ...current, llm: {
      ...current.llm, original: current.llm.original ?? current.llm.base_url, enabled: true, base_url: ollama.base_url, model, api_key: undefined,
    } }));
  }

  async function chooseOllamaEmbedding(model) {
    if (!model) return;
    setModelTests((current) => ({ ...current, embedding: null }));
    setBusy(true);
    setError("");
    try {
      const result = await daemonRequest("/v1/personal/ollama-embedding", { method: "POST", body: { model } });
      setSettings((current) => ({ ...current, embedding: {
        ...current.embedding, original: current.embedding.original ?? current.embedding.base_url, enabled: true, base_url: result.base_url, model,
        api_key: undefined, dimensions: result.dimensions, request_dimensions: false,
      } }));
    } catch (cause) { setError(t(cause.message)); }
    finally { setBusy(false); }
  }

  return <Dialog.Root open onOpenChange={(open) => { if (!open && !busy) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="modal-backdrop" />
      <Dialog.Content className="settings-modal settings-dialog personal-settings" aria-describedby={undefined}
        onEscapeKeyDown={keepDialogOpenForHelp} onCloseAutoFocus={(event) => {
          if (onRestoreFocus) { event.preventDefault(); onRestoreFocus(); }
        }}>
        <header className="personal-settings-heading">
          <div className="personal-settings-title">
            <Dialog.Title>{t("Personal settings")}</Dialog.Title>
            <span className="settings-version" title={t("System version")}>v{settings?.version || runningVersion || __AMEM_VERSION__}</span>
          </div>
          <div className="personal-settings-controls">
            <OptionMenu label={t("Switch interface language")} value={language} options={languageChoices}
              onChange={setLanguage} menuClassName="dialog-option-list" />
            <Dialog.Close className="icon-button" disabled={busy} aria-label={t("Close")} title={t("Close")}><X size={19} /></Dialog.Close>
          </div>
        </header>
        <div className="personal-settings-layout">
        <div className="personal-tabs" role="tablist" aria-label={t("Personal settings")} onKeyDown={(event) => {
          const index = tabs.findIndex(([value]) => value === tab);
          const next = { Home: 0, End: tabs.length - 1,
            ArrowRight: (index + 1) % tabs.length, ArrowDown: (index + 1) % tabs.length,
            ArrowLeft: (index + tabs.length - 1) % tabs.length, ArrowUp: (index + tabs.length - 1) % tabs.length }[event.key];
          if (next === undefined) return;
          event.preventDefault();
          const value = tabs[next][0];
          selectTab(value);
          event.currentTarget.querySelectorAll("[role=tab]")[next].focus();
        }}>
          {tabs.map(([value, label, Icon]) => <button key={value} id={id + value} type="button" role="tab"
            aria-selected={tab === value} aria-controls={id + "-panel-" + value} tabIndex={tab === value ? 0 : -1}
            onClick={() => selectTab(value)}><Icon size={16} aria-hidden="true" /><span>{t(label)}</span></button>)}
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
              <fieldset disabled={busy || testingModel !== null}>
                <legend>{t("Models")}</legend>
                <p>{t("Browsing conversations, keyword search, and manual notes work without a model.")}</p>
                <p>{t("A local model runs on your machine. Hosted models receive the text needed for a task and may bill you for usage.")}</p>
                <details className="model-test-hint">
                  <summary>{language === "zh-CN" ? "测试和保存有什么区别？" : "Testing and saving"}</summary>
                  <p>{t("A test sends a short sample using the current fields. Use Save models to apply the configuration.")}</p>
                  <p>{t("Leave the API key blank to keep the saved key.")}</p>
                </details>
                <div className="model-local-preset">
                  <button type="button" className="secondary-button" disabled={checkingOllama} onClick={detectOllama}>
                    {t(checkingOllama ? "Checking Ollama…" : "Find local Ollama models")}
                  </button>
                  {ollama?.models?.length > 0 && [
                    ["llm", "Use Ollama as the language model", chooseOllama],
                    ["embedding", "Use Ollama for embeddings", chooseOllamaEmbedding],
                  ].map(([group, caption, onChange]) => <div className="model-preset-choice" key={group}>
                    <span>{t(caption)}</span>
                    <OptionMenu label={t(caption)} value={settings[group].base_url === ollama.base_url ? settings[group].model : ""}
                      options={ollama.models.map((name) => ({ value: name, label: name }))}
                      placeholder={t("Choose an installed model")} disabled={busy || testingModel !== null}
                      onChange={onChange} menuClassName="dialog-option-list" />
                  </div>)}
                  {ollama && !ollama.models.length && <p role="status">{t(ollama.available
                    ? "Ollama is running. No models are installed."
                    : "Ollama is unavailable on this machine.")}</p>}
                </div>
                {groups.map(([name, label, purpose]) => <div className="personal-model" key={name}>
                  <div className="personal-model-heading">
                    <div><strong id={"personal-model-" + name}>{t(label)}</strong><p>{t(purpose)}</p></div>
                    <div className="personal-model-actions">
                      <button type="button" className="secondary-button" onClick={() => testModel(name)}
                        aria-label={t("Test {0}", [t(label)])}
                        disabled={!settings[name].base_url.trim() || !settings[name].model.trim()}>
                        {name === "embedding" && testingModel !== name && !settings.embedding.request_dimensions
                          ? (language === "zh-CN" ? "测试并识别维度" : "Detect dimensions") : t(testingModel === name ? "Testing model…" : "Test model")}
                      </button>
                      <button type="button" role="switch" className="model-switch" aria-labelledby={"personal-model-" + name}
                        aria-checked={settings[name].enabled} onClick={() => editModel(name, "enabled", !settings[name].enabled)}>
                        <span>{t(settings[name].enabled ? "Enabled" : "Disabled")}</span><i aria-hidden="true" />
                      </button>
                    </div>
                  </div>
                  <ProviderPicker group={name} current={settings[name]} edit={editModel}
                    presets={name === "llm" ? settings.providers : settings[name + "_providers"]} />
                  <label>{t("API base URL")}<input type="url" value={settings[name].base_url} onChange={(e) => editModel(name, "base_url", e.target.value)} /></label>
                  <label>{t("Model name")}<input value={settings[name].model} onChange={(e) => editModel(name, "model", e.target.value)} /></label>
                  <label>{t("API key")}<input type="password" autoComplete="off" value={settings[name].api_key ?? ""}
                    placeholder={!changed(settings[name]) && settings[name].configured ? t("Key configured") : ""} onChange={(e) => editModel(name, "api_key", e.target.value)} /></label>
                  <p className="model-origin" data-changed={changed(settings[name])}>
                    {t("Active endpoint · {0} · {1}", [t(originLabels[settings[name].source?.endpoint] ?? "Configuration file"), (settings[name].original ?? settings[name].base_url) || t("Not set")])}
                    {" · "}{t("Key · {0}", [t(originLabels[settings[name].source?.credential] ?? "No key")])}
                    {changed(settings[name]) && <strong> {t("Address changed. The old key will not be used.")}</strong>}
                  </p>
                  {name === "embedding" && <div className="embedding-dimensions">
                    <label>{t("Expected vector dimensions")}
                      <input type="number" required min={1} max={settings.embedding.max_dimensions}
                        value={settings.embedding.dimensions} onChange={(e) => editModel(name, "dimensions", e.target.value)} />
                    </label>
                    <div className="embedding-dimension-mode">
                      <span>{t("Dimensions mode")}</span>
                      <SegmentedControl label={t("Dimensions mode")}
                        value={settings.embedding.request_dimensions ? "explicit" : "native"}
                        items={[{ value: "native", label: t("Model default") }, { value: "explicit", label: t("Request this size") }]}
                        onChange={(mode) => editModel(name, "request_dimensions", mode === "explicit")} />
                    </div>
                    <p>{settings.embedding.request_dimensions
                      ? t("Amem requests this size from the API and checks the returned vectors. The model must support custom dimensions.")
                      : language === "zh-CN" ? "不确定维度？点「测试并识别维度」，成功后会自动填入。" : "Use Test and detect dimensions to fill in the native size."}</p>
                  </div>}
                  {modelTests[name] && <p className="personal-model-test-result" data-ok={modelTests[name].ok} role="status">
                    {modelTests[name].message}
                  </p>}
                </div>)}
                <button className="primary-button" type="submit">{t("Save models")}</button>
              </fieldset>
            </form>
            )}
          </div>
          <div role="tabpanel" id={id + "-panel-history"} aria-labelledby={id + "history"} hidden={tab !== "history"}>
            <fieldset>
              <legend><span className="settings-help-heading">{t("Historical annotations")}
                <HelpTip label={t("About historical annotations")}>
                  {t("Generates memory notes from older conversations. Notes retain a link to the original conversation when available. The task uses your language model and may incur API charges.")}
                </HelpTip>
              </span></legend>
              <AnnotationActions active={tab === "history"} all />
            </fieldset>
          </div>
          <div role="tabpanel" id={id + "-panel-sources"} aria-labelledby={id + "sources"} hidden={tab !== "sources"}>
            {tab === "sources" && <AgentSourceReport revision={sourceRevision} setup={settings} showSetup={initialTab === "mcp"}
              installCommand={settings || error ? settings?.mcp_install_command || null : undefined} />}
            <details className="source-directory-editor"><summary>{t("Edit log paths")}</summary>
            {settings && (
            <form onSubmit={(event) => save(event, "/v1/collector/sources", "PUT", settings.sources)}>
              <fieldset disabled={busy}>
                <legend>{t("Harness directories")}</legend>
                {settings.sources.map((source, index) => <div className="personal-source" key={index}>
                  <input aria-label={t("Harness")} value={source.adapter} onChange={(e) => editSource(index, "adapter", e.target.value)} required />
                  <input aria-label={t("Log directory or database file")} value={source.path} onChange={(e) => editSource(index, "path", e.target.value)} required />
                  <button className="text-button" type="button" onClick={() => setSettings({ ...settings, sources: settings.sources.filter((_, i) => i !== index) })}>{t("Remove")}</button>
                </div>)}
                <div className="personal-settings-actions">
                  <button className="secondary-button" type="button" onClick={() => setSettings({ ...settings, sources: [...settings.sources, { adapter: "", path: "" }] })}>{t("Add directory")}</button>
                  <button className="primary-button" type="submit">{t("Save directories")}</button>
                </div>
              </fieldset>
            </form>
            )}
            </details>
          </div>
          <div role="tabpanel" id={id + "-panel-projects"} aria-labelledby={id + "projects"} hidden={tab !== "projects"}>
            {settings && tab === "projects" && <ProjectBoundaries settings={settings} busy={busy} save={save}/>}
          </div>
          <div role="tabpanel" id={id + "-panel-storage"} aria-labelledby={id + "storage"} hidden={tab !== "storage"}>
            {settings && (
            <form onSubmit={(event) => save(event, "/v1/personal/data", "POST", { path: moveTo })}>
              <fieldset disabled={busy}>
                <legend>{t("Local storage")}</legend>
                <dl className="personal-storage-summary">
                  <div><dt>{t("Library size")}</dt><dd role="status">
                    {storage?.unavailable ? t("Unavailable") : !storage ? t("Calculating…") : storageSize(storage.bytes, language)}
                  </dd></div>
                  <div><dt>{t("Library directory")}</dt><dd className="personal-current-path">{settings.data_dir}</dd></div>
                </dl>
                <p>{t(storage?.partial
                  ? "Some library files could not be read. The size shown is a lower bound."
                  : "Total file size in the library directory. Original Harness logs stored elsewhere are excluded.")}</p>
                <label>{t("New empty directory")}<input value={moveTo} onChange={(e) => setMoveTo(e.target.value)} required /></label>
                <button className="secondary-button" type="submit">{t("Move library")}</button>
              </fieldset>
            </form>
            )}
          </div>
        </div>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
