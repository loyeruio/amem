import { tr, useT } from "../i18n/index.js";
import { useState } from "react";
import { AudioLines } from "../icons.js";
import { daemonRequest } from "../api";

function friendlyAuthError(message = "") {
  const lower = message.toLowerCase();
  if (lower.includes("username unavailable") || lower.includes("conflict")) return tr("该用户名已被占用，请换一个用户名。");
  if (lower.includes("registration key")) return tr("需要管理员提供的注册密钥才能创建账号。");
  if (lower.includes("invalid") || lower.includes("unauthorized") || lower.includes("401")) {
    return tr("用户名或密码不正确，请检查后重试。");
  }
  return message || tr("请求失败，请检查网络连接。");
}

export default function Login({ onLogin }) {
  useT();
  const [register, setRegister] = useState(false);
  const [showPassword, setShowPassword] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  const submit = async (event) => {
    event.preventDefault();
    if (busy) return;
    const form = new FormData(event.currentTarget);
    const username = String(form.get("username") || "").trim();
    const password = String(form.get("password") || "");
    const confirmPassword = String(form.get("confirm_password") || "");
    const registration_key = String(form.get("registration_key") || "").trim() || undefined;

    if (username.length < 3) {
      setError(tr("用户名至少需要 3 个字符（支持字母、数字及 _.@-）。"));
      return;
    }
    if (register && password.length < 12) {
      setError(tr("为了保护你的记忆数据安全，注册密码至少需要 12 位。"));
      return;
    }
    if (register && password !== confirmPassword) {
      setError(tr("两次输入的密码不一致，请重新确认。"));
      return;
    }

    setBusy(true);
    setError("");
    try {
      const account = await daemonRequest(`/v1/auth/${register ? "register" : "login"}`, {
        method: "POST",
        body: { username, password, registration_key },
      });
      onLogin(account);
    } catch (cause) {
      setError(friendlyAuthError(cause.message));
    } finally {
      setBusy(false);
    }
  };

  return (
    <main className="hub-login">
      <form className="settings-modal" onSubmit={submit}>
        <span className="brand-mark"><AudioLines size={19} /></span>
        <h2>{register ? tr("创建 Amem 账号") : tr("登录 Amem")}</h2>
        <p>{register ? tr("注册后即可在名下多台 Windows / macOS 设备间安全同步记忆。") : tr("登录以访问你的双工记忆库、3D 观测台与已绑定主机。")}</p>
        <label>{tr("用户名")}          <input name="username" placeholder={tr("至少 3 位，支持字母/数字/._@-")} autoComplete="username" required minLength={3} maxLength={128} />
        </label>
        <label>
          <span>{tr("密码")} {register && <small style={{ color: "var(--muted)", fontWeight: 400 }}>{tr("（至少 12 位）")}</small>}</span>
          <div style={{ display: "flex", gap: "6px", alignItems: "center" }}>
            <input
              name="password"
              style={{ flex: 1 }}
              type={showPassword ? "text" : "password"}
              placeholder={register ? tr("请设置至少 12 位密码") : tr("请输入密码")}
              autoComplete={register ? "new-password" : "current-password"}
              required
              minLength={register ? 12 : 1}
              maxLength={256}
            />
            <button type="button" className="secondary-button" onClick={() => setShowPassword((v) => !v)}>
              {showPassword ? tr("隐藏") : tr("显示")}
            </button>
          </div>
        </label>
        {register && (
          <label>{tr("确认密码")}            <input
              name="confirm_password"
              type={showPassword ? "text" : "password"}
              placeholder={tr("请再次输入密码")}
              autoComplete="new-password"
              required
              minLength={12}
              maxLength={256}
            />
          </label>
        )}
        {register && (
          <label>{tr("注册密钥（可选，若服务端开启限制时填写）")}            <input name="registration_key" type="password" placeholder={tr("未开启注册限制可留空")} autoComplete="off" />
          </label>
        )}
        {error && <p className="form-error" role="alert">{error}</p>}
        <div className="modal-actions">
          <button
            type="button"
            className="text-button"
            onClick={() => { setError(""); setRegister(!register); }}
          >
            {register ? tr("已有账号？去登录") : tr("没有账号？注册一个")}
          </button>
          <button className="primary-button" disabled={busy}>
            {busy ? tr("请稍候…") : register ? tr("注册并登录") : tr("登录")}
          </button>
        </div>
      </form>
    </main>
  );
}
