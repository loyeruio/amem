import { useEffect, useId, useState } from "react";
import { daemonRequest } from "../api.js";
import { useT } from "../i18n/index.js";
import { Folder, Network, Plus, X } from "../icons.js";
import "./projectBoundaries.css";

function DeviceSync({ settings, busy, save }) {
  const { t } = useT();
  const [status, setStatus] = useState(null);
  const [revision, refresh] = useState(0);
  const [error, setError] = useState("");
  const [confirm, setConfirm] = useState(false);
  useEffect(() => {
    const controller = new AbortController();
    setError("");
    setConfirm(false);
    setStatus(null);
    daemonRequest("/v1/personal/sync", { signal: controller.signal })
      .then(setStatus).catch(e => { if (!controller.signal.aborted) setError(e.message); });
    return () => controller.abort();
  }, [settings, revision]);
  return <section className="device-sync">
    <h3><Network size={17}/>{t("My devices")}
      {status && <small data-enabled={status.enabled}>{t(!status.paired ? "Local only" : status.enabled ? "Sync enabled" : "Sync paused")}</small>}
    </h3>
    {error && <p role="alert">{t(error)}</p>}
    {!status && !error && <p role="status">{t("Checking device…")}</p>}
    {status?.paired ? <>
      <dl>{[[t("Destination"), status.hub], [t("Account"), status.account], [t("Device ID"), status.machine],
        [t("Pending events"), status.pending + (status.more ? "+" : "")]].map(([label, value]) =>
        <div key={label}><dt>{label}</dt><dd>{value}</dd></div>)}</dl>
      <p>{t("Sync covers this library, including session titles and summaries, folder names, memory text, keywords and updates. These can contain private details.")}</p>
      <p>{t("Original log files, project groups and personal impressions stay here. This does not publish to a team.")}</p>
      <p>{t("Pausing queues new events locally. It does not stop collection or separately configured model calls.")}</p>
      {!status.enabled && <p>{t("Enabling sync sends queued and future events and can load account model defaults.")}</p>}
      <div className="personal-settings-actions">
        {status.enabled || confirm ? <button type="button" className={status.enabled ? "secondary-button" : "primary-button"} disabled={busy}
          onClick={e => save(e, "/v1/personal/sync", "PUT", { binding: status.binding, enabled: !status.enabled })}>
          {t(status.enabled ? "Pause sync" : "Confirm and send to this account")}</button>
          : <button className="secondary-button" type="button" disabled={busy} onClick={() => setConfirm(true)}>{t("Enable sync")}</button>}
        <button className="ghost-button" type="button" disabled={busy} onClick={() => refresh(n => n + 1)}>{t(confirm ? "Cancel" : "Refresh")}</button>
      </div>
    </> : status && <details>
      <summary>{t("Pair this device")}</summary>
      <p>{t("Pairing sends your code, operating system and CPU architecture to the Hub. You can review the account before sending memories.")}</p>
      <form onSubmit={e => save(e, "/v1/personal/pair", "POST", Object.fromEntries(new FormData(e.currentTarget)))}>
        <fieldset disabled={busy}>
          <label>{t("Hub address")}<input type="url" name="hub" required placeholder="https://hub.example.com" /></label>
          <label>{t("Pairing code")}<input name="code" type="password" autoComplete="off" minLength={36} maxLength={36} required /></label>
          <button type="submit" className="secondary-button">{t("Pair and review")}</button>
        </fieldset>
      </form>
    </details>}
  </section>;
}

export default function ProjectBoundaries({ settings, busy, save }) {
  const { t } = useT();
  const list = useId();
  const [projects, setProjects] = useState(settings.projects);
  const [recent, setRecent] = useState([]);
  useEffect(() => setProjects(settings.projects), [settings.projects]);
  useEffect(() => {
    const controller = new AbortController();
    daemonRequest("/v1/memory/chain?names_only=true", { signal: controller.signal })
      .then(data => setRecent([...new Set(data.sessions.map(s => s.workspace_path).filter(Boolean))]))
      .catch(() => {}); // Manual path entry also works with an empty or unavailable index.
    return () => controller.abort();
  }, []);
  const change = (i, patch) => setProjects(old => old.map((p, n) => i === n ? { ...p, ...patch } : p));
  const dirty = JSON.stringify(projects) !== JSON.stringify(settings.projects);
  return <div className="project-boundaries">
    <form onSubmit={e => save(e, "/v1/personal/projects", "PUT", { projects })}>
      <fieldset disabled={busy}>
        <h3><Folder size={17}/>{t("Project folders")}</h3>
        <p>{t("Link folders, repositories or worktrees so Agents can find project memories across them. Same-name folders stay separate by default.")}</p>
        <p>{t("Use exact working directories. Removing a link keeps the original records. These groups only affect local lookups.")}</p>
        <datalist id={list}>{recent.map(path => <option key={path} value={path}/>)}</datalist>
        {projects.map((project, index) => <div className="folder-set" key={project.id || index}>
          <div><label>{t("Project name")}<input required maxLength={64} value={project.name} onChange={e => change(index, {name:e.target.value})}/></label>
            <button type="button" className="ghost-button" onClick={() => setProjects(projects.filter((_, n) => index !== n))}>{t("Unlink group")}</button>
          </div>
          {project.paths.map((path, n) => <div key={n}>
            <label>{t("Folder {0}", [n+1])}<input required list={list} value={path} placeholder={t("Select a recent folder or enter an absolute path")}
              onChange={e => change(index, {paths:project.paths.map((p, k) => n === k ? e.target.value : p)})}/></label>
            {project.paths.length > 1 && <button type="button" className="icon-button" aria-label={t("Unlink folder {0}", [n+1])}
              onClick={() => change(index, {paths:project.paths.filter((_, k) => n !== k)})}><X size={15}/></button>}
          </div>)}
          <button type="button" className="ghost-button" disabled={project.paths.length >= 16}
            onClick={() => change(index, {paths:[...project.paths, ""]})}><Plus size={13}/>{t("Add folder")}</button>
        </div>)}
        <div className="personal-settings-actions">
          <button className="secondary-button" type="button" disabled={projects.length >= 128}
            onClick={() => setProjects([...projects, { name:"", paths:["", ""] }])}><Plus size={14}/>{t("Link folders")}</button>
          {dirty && <><button className="primary-button" type="submit">{t("Save projects")}</button>
            <button className="ghost-button" type="button" onClick={() => setProjects(settings.projects)}>{t("Cancel")}</button></>}
        </div>
      </fieldset>
    </form>
    <DeviceSync settings={settings} busy={busy} save={save}/>
  </div>;
}
