import { tr as translate, useT } from "../i18n/index.js";
import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest } from "../api";

const EMPTY_MODEL = { enabled: false, base_url: "", model: "", api_key: "", has_api_key: false, api_key_preview: "", timeout_ms: 0 };

export default function ModelSettingsModal({ open, onClose }) {
  useT();
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [source, setSource] = useState("server_default");
  const [testing, setTesting] = useState({});
  const [testResult, setTestResult] = useState({});
  const [form, setForm] = useState({
    llm: { ...EMPTY_MODEL, timeout_ms: 60000 },
    embedding: { ...EMPTY_MODEL, timeout_ms: 5000 },
    reranker: { ...EMPTY_MODEL, timeout_ms: 500 },
  });

  useEffect(() => {
    if (!open) return;
    setLoading(true);
    setError("");
    setNotice("");
    setTestResult({});
    daemonRequest("/v1/user/models")
      .then((data) => {
        setSource(data.source || "server_default");
        setForm({
          llm: { ...EMPTY_MODEL, ...data.llm, api_key: "" },
          embedding: { ...EMPTY_MODEL, ...data.embedding, api_key: "" },
          reranker: { ...EMPTY_MODEL, ...data.reranker, api_key: "" },
        });
      })
      .catch((cause) => setError(cause.message))
      .finally(() => setLoading(false));
  }, [open]);

  const updateField = (section, key, value) => {
    setForm((prev) => ({
      ...prev,
      [section]: { ...prev[section], [key]: value },
    }));
  };

  const runTest = async (section) => {
    setTesting((prev) => ({ ...prev, [section]: true }));
    setTestResult((prev) => ({ ...prev, [section]: null }));
    try {
      const cfg = form[section];
      const res = await daemonRequest("/v1/user/models/test", {
        method: "POST",
        body: {
          kind: section,
          base_url: cfg.base_url.trim(),
          model: cfg.model.trim(),
          api_key: cfg.api_key.trim() || undefined,
          timeout_ms: Number(cfg.timeout_ms) || undefined,
        },
      });
      setTestResult((prev) => ({ ...prev, [section]: res }));
    } catch (cause) {
      setTestResult((prev) => ({ ...prev, [section]: { ok: false, error: cause.message } }));
    } finally {
      setTesting((prev) => ({ ...prev, [section]: false }));
    }
  };

  const save = async (event) => {
    event.preventDefault();
    setSaving(true);
    setError("");
    setNotice("");
    try {
      const payload = {};
      for (const k of ["llm", "embedding", "reranker"]) {
        const s = form[k];
        payload[k] = {
          enabled: Boolean(s.enabled),
          base_url: s.base_url.trim(),
          model: s.model.trim(),
          ...(s.api_key.trim() ? { api_key: s.api_key.trim() } : {}),
          timeout_ms: Number(s.timeout_ms) || undefined,
        };
      }
      await daemonRequest("/v1/user/models", { method: "PUT", body: payload });
      setSource("user");
      setNotice(translate("已保存并热生效（无需重启服务），仅对你当前账号生效。"));
      setForm((prev) => ({
        llm: { ...prev.llm, api_key: "", has_api_key: prev.llm.has_api_key || Boolean(prev.llm.api_key.trim()) },
        embedding: { ...prev.embedding, api_key: "", has_api_key: prev.embedding.has_api_key || Boolean(prev.embedding.api_key.trim()) },
        reranker: { ...prev.reranker, api_key: "", has_api_key: prev.reranker.has_api_key || Boolean(prev.reranker.api_key.trim()) },
      }));
    } catch (cause) {
      setError(cause.message);
    } finally {
      setSaving(false);
    }
  };

  const sections = [
    { key: "llm", title: translate("对话与记忆提炼模型 (LLM)"), urlHint: "https://api.deepseek.com/v1", modelHint: "deepseek-chat" },
    { key: "embedding", title: translate("语义向量模型 (Embedding)"), urlHint: "https://api.siliconflow.cn/v1", modelHint: "Qwen/Qwen3-VL-Embedding-8B" },
    { key: "reranker", title: translate("精排模型 (Reranker，可选)"), urlHint: "https://api.siliconflow.cn/v1", modelHint: "Qwen/Qwen3-VL-Reranker-8B" },
  ];

  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (!next) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="modal-backdrop" />
        <Dialog.Content className="settings-modal settings-dialog" style={{ maxWidth: "560px", maxHeight: "86vh", overflowY: "auto" }}>
          <Dialog.Title>{translate("个人模型配置")}</Dialog.Title>
          <Dialog.Description>{translate("当前配置来源：")}{source === "user" ? translate("你的专属配置") : translate("服务器默认配置")}{translate("。保存后仅作用于你名下所有已绑定主机与网页对话，密钥留空则沿用已存密钥。")}          </Dialog.Description>
          {error && <div className="error-banner" role="alert"><span>{error}</span></div>}
          {notice && <p className="focus-notice" role="status">{notice}</p>}
          {loading ? <p className="panel-empty">{translate("正在读取配置…")}</p> : (
            <form onSubmit={save} style={{ display: "grid", gap: "14px", marginTop: "8px" }}>
              {sections.map(({ key, title, urlHint, modelHint }) => {
                const s = form[key];
                const tr = testResult[key];
                return (
                  <fieldset key={key} style={{ border: "1px solid var(--border-subtle)", borderRadius: "10px", padding: "12px", display: "grid", gap: "8px" }}>
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong style={{ fontSize: "13px" }}>{title}</strong>
                      <div style={{ display: "flex", gap: "10px", alignItems: "center" }}>
                        <label className="check-label" style={{ fontSize: "12px" }}>
                          <input type="checkbox" checked={s.enabled} onChange={(e) => updateField(key, "enabled", e.target.checked)} />{translate("启用")}                        </label>
                        <button type="button" className="secondary-button" disabled={testing[key]} onClick={() => runTest(key)} style={{ fontSize: "12px", padding: "4px 8px" }}>
                          {testing[key] ? translate("测试中…") : translate("测试连通")}
                        </button>
                      </div>
                    </div>
                    <label>{translate("接口地址")}<input value={s.base_url} onChange={(e) => updateField(key, "base_url", e.target.value)} placeholder={urlHint} /></label>
                    <label>{translate("模型名称")}<input value={s.model} onChange={(e) => updateField(key, "model", e.target.value)} placeholder={modelHint} /></label>
                    <label>
                      {translate("API 密钥")} {s.has_api_key ? translate("（已保存：{0}，留空保持不变）", [s.api_key_preview || "****"]) : ""}
                      <input type="password" value={s.api_key} onChange={(e) => updateField(key, "api_key", e.target.value)} placeholder={s.has_api_key ? translate("留空则继续使用已保存的密钥") : translate("输入你的 sk-... 密钥")} autoComplete="off" />
                    </label>
                    {tr && (
                      <small style={{ color: tr.ok ? "var(--success, #22a06b)" : "var(--danger, #e5484d)" }}>
                        {tr.ok ? translate("连通正常（{0} ms）", [tr.latency_ms]) : translate("测试失败：{0}", [tr.error])}
                      </small>
                    )}
                  </fieldset>
                );
              })}
              <div className="modal-actions">
                <Dialog.Close asChild><button type="button" className="secondary-button">{translate("关闭")}</button></Dialog.Close>
                <button className="primary-button" type="submit" disabled={saving}>{saving ? translate("保存中…") : translate("保存并立即生效")}</button>
              </div>
            </form>
          )}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
