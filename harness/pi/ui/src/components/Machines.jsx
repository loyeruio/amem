import { currentLanguage, tr, useT } from "../i18n/index.js";
import { useCallback, useEffect, useState } from "react";
import { Copy, Laptop, Plus, X } from "../icons.js";
import { daemonRequest } from "../api";

const statusLabels = { get online() { return tr("在线"); }, get offline() { return tr("离线"); }, get pending() { return tr("等待首次心跳"); }, get revoked() { return tr("已吊销"); } };
const osLabels = { windows: "Windows", macos: "macOS", linux: "Linux", get unknown() { return tr("未知系统"); } };

async function copyTextSafely(text) {
  if (navigator.clipboard && window.isSecureContext) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const ta = document.createElement("textarea");
  ta.value = text;
  ta.style.position = "fixed";
  ta.style.opacity = "0";
  document.body.appendChild(ta);
  ta.focus();
  ta.select();
  const ok = document.execCommand("copy");
  document.body.removeChild(ta);
  if (!ok) throw new Error(tr("复制失败，请手动选中命令复制"));
}

export default function Machines({ account }) {
  useT();
  const [devices, setDevices] = useState([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState("");
  const [pairOpen, setPairOpen] = useState(false);
  const [name, setName] = useState("");
  const [pairOs, setPairOs] = useState("windows");
  const [pair, setPair] = useState(null);
  const [copied, setCopied] = useState(false);
  const [confirm, setConfirm] = useState(null);
  const [busy, setBusy] = useState(false);
  const [seconds, setSeconds] = useState(0);
  const [pwdOpen, setPwdOpen] = useState(false);
  const [pwdMsg, setPwdMsg] = useState('');
  const [users, setUsers] = useState([]);

  const refresh = useCallback(async (signal) => {
    try {
      const list = await daemonRequest("/v1/machines", { signal });
      setDevices(list);
      if (account?.role === 'admin') {
        daemonRequest('/v1/admin/users', { signal }).then(setUsers).catch(() => {});
      }
      setLoaded(true);
    } catch (cause) {
      if (!signal?.aborted) setError(cause.message);
    }
  }, [account?.role]);

  useEffect(() => {
    const controller = new AbortController();
    refresh(controller.signal);
    const timer = setInterval(() => refresh(controller.signal), 5000);
    return () => { controller.abort(); clearInterval(timer); };
  }, [refresh]);

  useEffect(() => {
    if (!pair) return;
    const tick = () => setSeconds(Math.max(0, pair.expires_at - Math.ceil(Date.now() / 1000)));
    tick();
    const interval = setInterval(tick, 1000);
    return () => clearInterval(interval);
  }, [pair]);

  const change = async (path, options) => {
    setBusy(true);
    setError("");
    try {
      const result = await daemonRequest(path, options);
      await refresh();
      return result;
    } catch (cause) {
      setError(cause.message);
      return null;
    } finally {
      setBusy(false);
    }
  };

  const issueCode = async (targetName) => {
    const clean = targetName.trim();
    if (!clean) return;
    const previous = devices.map((device) => device.machine_id);
    const result = await change("/v1/machines/enroll-code", { method: "POST", body: { name: clean } });
    if (result) {
      setCopied(false);
      setPair({ ...result, previous, name: clean });
    }
  };

  const requestCode = async (event) => {
    event.preventDefault();
    await issueCode(name);
  };

  const closePair = () => { setPairOpen(false); setPair(null); setName(""); setCopied(false); };
  const paired = pair && devices.find((device) => !pair.previous.includes(device.machine_id) && device.name === pair.name);

  const isRemoteHttp = location.protocol === "http:" && !["localhost", "127.0.0.1", "[::1]"].includes(location.hostname);
  const httpFlag = isRemoteHttp ? " --allow-insecure-http" : "";
  const command = pair && (pairOs === "windows"
    ? `amem machine enroll --hub ${location.origin} --code ${pair.code}${httpFlag}\namem edge start`
    : `amem machine enroll --hub "${location.origin}" --code "${pair.code}"${httpFlag} && amem edge start`);

  const handleCopy = async () => {
    if (!command) return;
    try {
      await copyTextSafely(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
    } catch (cause) {
      setError(cause.message);
    }
  };

  const onlineCount = devices.filter((d) => d.status === "online").length;

  return (
    <main className="machines-page">
      <header className="machines-heading">
        <div>
          <h1>{tr("机器管理")}</h1>
          <p>{tr("查看已绑定主机的在线和采集状态（共 {0} 台，在线 {1} 台）。", [devices.length, onlineCount])}</p>
        </div>
        <div style={{ display: "flex", gap: "8px", alignItems: "center" }}><button className="secondary-button" onClick={() => { setPwdMsg(""); setPwdOpen(true); }}>{tr("账号安全")}{account?.role === "admin" ? tr(" · 管理员") : ""}</button><button className="primary-button" onClick={() => setPairOpen(true)}><Plus size={17} />{tr("绑定新主机")}</button></div>
      </header>
      {error && <div className="error-banner" role="alert"><span>{error}</span><button onClick={() => setError("")}>{tr("关闭")}</button></div>}
      <div className="machine-grid">
        {devices.map((device) => <article className="machine-card" key={device.machine_id}>
          <header>
            <h2><Laptop size={17} /> {device.name}</h2>
            <span className="stream-indicator">
              <i className={`status-dot ${device.status === "online" ? "ready" : "offline"}`} />
              {statusLabels[device.status] || device.status}
            </span>
          </header>
          <p>{osLabels[device.os_type] || device.os_type} · {device.arch || tr("未知架构")}{device.hostname ? ` · ${device.hostname}` : ""}</p>
          <p>{tr("最近心跳：")}{device.last_seen_at ? new Date(device.last_seen_at * 1000).toLocaleString(currentLanguage()) : tr("尚未连接")}</p>
          <p>{tr("已检测 Agent：")}{device.detected_agents?.length ? device.detected_agents.join("、") : tr("等待采集上报")}</p>
          {device.status !== "revoked" && <>
            <form
              onSubmit={(event) => {
                event.preventDefault();
                const form = new FormData(event.currentTarget);
                change(`/v1/machines/${device.machine_id}`, { method: "PATCH", body: { name: String(form.get("name") || "").trim() } });
              }}
              className="machine-name-form"
            >
              <label>{tr("设备名称")}<input name="name" defaultValue={device.name} maxLength={64} required /></label>
              <button className="secondary-button" disabled={busy}>{tr("保存")}</button>
            </form>
            <footer>
              <label className="check-label">
                <input
                  type="checkbox"
                  disabled={busy}
                  checked={device.collector_enabled}
                  onChange={(event) => change(`/v1/machines/${device.machine_id}`, { method: "PATCH", body: { collector_enabled: event.target.checked } })}
                />{tr("允许静默采集")}              </label>
              <button className="text-button danger" onClick={() => setConfirm(device)}>{tr("吊销设备")}</button>
            </footer>
          </>}
        </article>)}
      </div>
      {!devices.length && <p className="panel-empty">{loaded ? tr("还没有已绑定的主机，点击右上角「绑定新主机」快速配对。") : tr("正在读取主机列表…")}</p>}

      {pairOpen && <div className="modal-backdrop"><section className="settings-modal" role="dialog" aria-modal="true" aria-label={tr("绑定新主机")}>
        <div className="sidebar-title">
          <h2>{tr("绑定新主机")}</h2>
          <button className="icon-button" aria-label={tr("关闭配对")} onClick={closePair}><X size={17} /></button>
        </div>
        {!pair ? (
          <form onSubmit={requestCode}>
            <label>{tr("为主机起个名字")}              <input autoFocus required maxLength={64} placeholder={tr("例如：公司 Windows / 家里 MacBook")} value={name} onChange={(event) => setName(event.target.value)} />
            </label>
            <p style={{ fontSize: "12px", color: "var(--muted)" }}>{tr("系统会生成 5 分钟有效的一次性配对码，绑定后该主机仅能同步到当前账号下。")}</p>
            <button className="primary-button" disabled={busy || !name.trim()}>{busy ? tr("生成中…") : tr("生成配对命令")}</button>
          </form>
        ) : (
          <div className="pair-command">
            {paired ? (
              <>
                <p role="status"><strong>{paired.name}</strong> {tr("已绑定成功！该主机现在会自动静默同步记忆。")}</p>
                <div className="modal-actions"><button className="primary-button" onClick={closePair}>{tr("完成")}</button></div>
              </>
            ) : seconds ? (
              <>
                <div className="chain-filter-pills" role="tablist" aria-label={tr("目标操作系统")} style={{ marginBottom: "8px" }}>
                  <button type="button" role="tab" aria-selected={pairOs === "windows"} className={pairOs === "windows" ? "active" : ""} onClick={() => setPairOs("windows")}>Windows (PowerShell)</button>
                  <button type="button" role="tab" aria-selected={pairOs === "unix"} className={pairOs === "unix" ? "active" : ""} onClick={() => setPairOs("unix")}>macOS / Linux</button>
                </div>
                <p>{tr("在目标主机终端运行以下命令（剩余 {0}:{1}）：", [Math.floor(seconds / 60), String(seconds % 60).padStart(2, "0")])}</p>
                <pre>{command}</pre>
                <div className="modal-actions">
                  <button type="button" className="secondary-button" onClick={handleCopy}>
                    <Copy size={15} />{copied ? tr("已复制 ✓") : tr("一键复制命令")}
                  </button>
                </div>
                <p style={{ fontSize: "12px", color: "var(--muted)" }}>{tr("在 config.yaml 中设置 storage.local_vault_dir 可指定 Wiki 和文件的本机存放位置。")}</p>
              </>
            ) : (
              <>
                <p>{tr("本次配对码已过期。")}</p>
                <div className="modal-actions">
                  <button type="button" className="secondary-button" onClick={closePair}>{tr("关闭")}</button>
                  <button type="button" className="primary-button" disabled={busy} onClick={() => issueCode(pair.name)}>{tr("重新生成配对码")}</button>
                </div>
              </>
            )}
          </div>
        )}
      </section></div>}

      {confirm && <div className="modal-backdrop"><section className="settings-modal" role="alertdialog" aria-modal="true" aria-label={tr("吊销设备")}>
        <h2>{tr("吊销 {0}？", [confirm.name])}</h2>
        <p>{tr("吊销后，该主机的同步凭证立即失效，无法再向你的账号推送或拉取记忆；本机离线 Daemon 仍可独立使用。")}</p>
        <div className="modal-actions">
          <button className="secondary-button" onClick={() => setConfirm(null)}>{tr("取消")}</button>
          <button className="primary-button" disabled={busy} onClick={async () => {
            const result = await change(`/v1/machines/${confirm.machine_id}/revoke`, { method: "POST" });
            if (result) setConfirm(null);
          }}>{tr("确认吊销")}</button>
        </div>
      </section></div>}

      {account?.role === "admin" && users.length > 0 && (
        <section style={{ marginTop: "28px" }}>
          <h2 style={{ fontSize: "15px", marginBottom: "12px" }}>{tr("用户权限管理（管理员）")}</h2>
          <div className="machine-grid">
            {users.map((u) => (
              <article className="machine-card" key={u.user_id}>
                <header>
                  <h2>{u.username} {u.role === "admin" ? tr("（管理员）") : ""}</h2>
                  <span className="stream-indicator">
                    <i className={`status-dot ${u.status === "active" ? "ready" : "offline"}`} />
                    {u.status === "active" ? tr("正常") : tr("已禁用")}
                  </span>
                </header>
                <p>{tr("已绑定设备：{0} 台", [u.machine_count])}</p>
                <p>{tr("注册时间：")}{new Date(u.created_at * 1000).toLocaleString(currentLanguage())}</p>
                {u.user_id !== account.user_id && (
                  <footer>
                    <button
                      className={`text-button ${u.status === "active" ? "danger" : ""}`}
                      disabled={busy}
                      onClick={() => change(`/v1/admin/users/${u.user_id}`, { method: "PATCH", body: { active: u.status !== "active" } })}
                    >
                      {u.status === "active" ? tr("禁用该账号并踢下线") : tr("恢复该账号")}
                    </button>
                  </footer>
                )}
              </article>
            ))}
          </div>
        </section>
      )}

      {pwdOpen && <div className="modal-backdrop"><section className="settings-modal" role="dialog" aria-modal="true" aria-label={tr("账号安全")}>
        <div className="sidebar-title">
          <h2>{tr("账号安全（{0}）", [account?.username])}</h2>
          <button className="icon-button" aria-label={tr("关闭")} onClick={() => setPwdOpen(false)}><X size={17} /></button>
        </div>
        <form onSubmit={async (event) => {
          event.preventDefault();
          const form = new FormData(event.currentTarget);
          const cur = String(form.get("current_password") || "");
          const next = String(form.get("new_password") || "");
          const again = String(form.get("confirm_password") || "");
          if (next.length < 12) { setPwdMsg(tr("新密码至少需要 12 位。")); return; }
          if (next !== again) { setPwdMsg(tr("两次输入的新密码不一致。")); return; }
          setBusy(true); setPwdMsg("");
          try {
            await daemonRequest("/v1/auth/password", { method: "POST", body: { current_password: cur, new_password: next } });
            setPwdMsg(tr("密码已修改，其他浏览器登录态已自动注销。"));
            event.currentTarget.reset();
          } catch (cause) {
            setPwdMsg(cause.message || tr("修改失败，请检查原密码。"));
          } finally {
            setBusy(false);
          }
        }}>
          <label>{tr("原密码")}<input name="current_password" type="password" required autoComplete="current-password" /></label>
          <label>{tr("新密码（至少 12 位）")}<input name="new_password" type="password" required minLength={12} maxLength={256} autoComplete="new-password" /></label>
          <label>{tr("确认新密码")}<input name="confirm_password" type="password" required minLength={12} maxLength={256} autoComplete="new-password" /></label>
          {pwdMsg && <p role="status" style={{ fontSize: "13px" }}>{pwdMsg}</p>}
          <div className="modal-actions">
            <button type="button" className="secondary-button" onClick={() => setPwdOpen(false)}>{tr("关闭")}</button>
            <button className="primary-button" disabled={busy}>{busy ? tr("保存中…") : tr("确认修改密码")}</button>
          </div>
        </form>
      </section></div>}
    </main>
  );
}
