import { currentLanguage, tr, useT } from "../i18n/index.js";
import { useEffect, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { daemonRequest, getDaemonToken, setDaemonToken } from "../api";

const sourceNames = { codex: "Codex", dsh: "DeepSeek Harness", workbuddy: "WorkBuddy" };
const activityTime = (seconds) => new Date(seconds * 1000).toLocaleString(currentLanguage(), { month: "numeric", day: "numeric", hour: "2-digit", minute: "2-digit", hour12: false });

export default function DaemonSettings({ open, onClose, onSaved }) {
  useT();
  const [token, setToken] = useState("");
  const [capture, setCapture] = useState(null);

  useEffect(() => {
    if (!open) return;
    setToken(getDaemonToken());
    setCapture(null);
    const controller = new AbortController();
    daemonRequest("/v1/health", { signal: controller.signal })
      .then((status) => {
        if (!controller.signal.aborted) setCapture(status);
      })
      .catch(() => {});
    return () => controller.abort();
  }, [open]);

  const save = (event) => {
    event.preventDefault();
    setDaemonToken(token.trim());
    onSaved();
    onClose();
  };

  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (!next) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="modal-backdrop" />
        <Dialog.Content className="settings-modal settings-dialog">
          <Dialog.Title>{tr("连接设置")}</Dialog.Title>
          <Dialog.Description>{tr("Token 仅保存在当前浏览器会话中。")}</Dialog.Description>
          <form onSubmit={save}>
            <label>Bearer Token<input type="password" value={token} onChange={(event) => setToken(event.target.value)} placeholder={tr("输入 daemon.token 内容")} autoComplete="off" /></label>
            <div className="modal-actions"><Dialog.Close>{tr("取消")}</Dialog.Close><button className="primary-button" type="submit">{tr("保存并重连")}</button></div>
          </form>
          {Boolean(capture?.collector_sources?.length) && <section className="collector-status" aria-label={tr("文件采集状态")}>
            <h3>{tr("文件采集")}</h3>
            {capture.collector_pending_windows != null && <p>{tr("待提炼窗口")} {capture.collector_pending_windows}</p>}
            <ul>{capture.collector_sources.map((source) => <li key={source.adapter}>
              <strong>{sourceNames[source.adapter] ?? source.adapter}</strong>
              <span>{source.available_roots === 0 ? tr("采集目录不可用")
                : source.parse_ok_count === 0 ? tr("等待首次有效解析")
                : tr("{0} 个文件 · 最近解析 {1}", [source.observed_files, activityTime(source.last_parse_at)])}</span>
            </li>)}</ul>
          </section>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
