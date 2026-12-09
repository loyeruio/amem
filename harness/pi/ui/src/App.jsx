import { tr, useT } from "./i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useState } from "react";
import { flushSync } from "react-dom";
import { History, Laptop, LogOut, MessageSquare, Moon, Network, Settings2, Sparkles, Sun, Terminal } from "./icons.js";
import amemMark from "./assets/amem-mark.svg?url";
import amemLightMark from "./assets/amem-mark-light.svg?url";
import { daemonRequest } from "./api";
import DaemonSettings from "./components/DaemonSettings";
import ModelSettingsModal from "./components/ModelSettingsModal";
import PersonalIntro from "./components/PersonalIntro";

const MemoryObservatory = lazy(() => import("./components/MemoryObservatory"));
const PiWorkbench = lazy(() => import("./components/PiWorkbench"));
const Machines = lazy(() => import("./components/Machines"));
const HubChat = lazy(() => import("./components/HubChat"));
const AssistantChat = lazy(() => import("./components/AssistantChat"));
const Login = lazy(() => import("./components/Login"));
const PersonalSettings = lazy(() => import("./components/PersonalSettings"));
const ProfileStudio = lazy(() => import("./components/ProfileStudio"));
const introKey = "amem-personal-intro-v1";

export default function App() {
  const { language, setLanguage } = useT();
  const [firstVisit, setFirstVisit] = useState(() => !localStorage.getItem(introKey));
  const [theme, setTheme] = useState(() => localStorage.getItem("amem-theme") === "dark" ? "dark" : "light");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsTab, setSettingsTab] = useState("prompts");
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false);
  const [tokenRevision, setTokenRevision] = useState(0);
  const [view, setView] = useState("workbench");
  const [visitedGraph, setVisitedGraph] = useState(false);
  const [visitedProfile, setVisitedProfile] = useState(false);
  const [visitedPi, setVisitedPi] = useState(false);
  const [visitedAssistant, setVisitedAssistant] = useState(false);
  const [graphFocus, setGraphFocus] = useState(null);
  const [sessionFocus, setSessionFocus] = useState(null);
  const [assistantSession, setAssistantSession] = useState(null);
  const [mode, setMode] = useState("loading");
  const [account, setAccount] = useState(null);
  const [logoutError, setLogoutError] = useState("");
  const hub = mode === "hub";
  const personal = mode === "personal";
  const mark = personal && theme === "light" ? amemLightMark : amemMark;
  const showingIntro = personal && firstVisit;
  useEffect(() => {
    if (!personal) return;
    void daemonRequest("/v1/personal/prompts", { method: "PUT", body: { language } }).catch(() => {});
  }, [language, personal]);

  const dismissIntro = useCallback(() => {
    localStorage.setItem(introKey, "seen");
    setFirstVisit(false);
  }, []);

  useLayoutEffect(() => {
    document.documentElement.dataset.theme = theme;
    localStorage.setItem("amem-theme", theme);
    const icon = document.querySelector('link[rel="icon"]');
    if (icon) icon.href = mark;
  }, [theme, mark]);

  function toggleTheme(event) {
    const root = document.documentElement;
    if (root.hasAttribute("data-theme-reveal")) return;
    const next = theme === "dark" ? "light" : "dark";
    if (!personal || !document.startViewTransition || window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      setTheme(next);
      return;
    }
    const button = event.currentTarget.getBoundingClientRect();
    const x = button.left + button.width / 2;
    const y = button.top + button.height / 2;
    const radius = Math.hypot(Math.max(x, window.innerWidth - x), Math.max(y, window.innerHeight - y));
    root.style.setProperty("--theme-origin", x + "px " + y + "px");
    root.style.setProperty("--theme-radius", Math.ceil(radius) + "px");
    root.setAttribute("data-theme-reveal", "");
    const transition = document.startViewTransition(() => flushSync(() => setTheme(next)));
    transition.ready.catch(() => {});
    transition.finished.catch(() => {}).finally(() => {
      root.removeAttribute("data-theme-reveal");
      root.style.removeProperty("--theme-origin");
      root.style.removeProperty("--theme-radius");
    });
  }

  useEffect(() => {
    const controller = new AbortController();
    let active = true;
    const timeout = setTimeout(() => controller.abort(), 2500);
    daemonRequest("/v1/mode", { signal: controller.signal })
      .then((result) => {
        if (!active) return;
        if (result.mode !== "hub") {
          setMode(result.mode === "personal" ? "personal" : "local");
          return;
        }
        setAccount(result.account);
        setMode("hub");
      })
      .catch(() => { if (active) setMode("local"); })
      .finally(() => clearTimeout(timeout));
    return () => { active = false; clearTimeout(timeout); controller.abort(); };
  }, []);

  const openSettings = (tab) => {
    setSettingsTab(typeof tab === "string" ? tab : "prompts");
    setSettingsOpen(true);
  };
  const openGraph = (focus) => { setGraphFocus(focus ?? null); setVisitedGraph(true); setView("observatory"); };
  const openProfile = () => { setVisitedProfile(true); setView("profile"); };
  const openExecutionTools = () => { setVisitedPi(true); setView("tools"); };
  const openAssistant = () => { setVisitedAssistant(true); setView("assistant"); };
  const askAboutSession = (session) => { setAssistantSession(session); openAssistant(); };
  const revealAssistantSource = (source) => {
    setSessionFocus({ ...source });
    setView("workbench");
  };
  const signOut = async () => {
    try {
      await daemonRequest("/v1/auth/logout", { method: "POST" });
      setView("workbench");
      setVisitedGraph(false);
      setVisitedAssistant(false);
      setAssistantSession(null);
      setSessionFocus(null);
      setAccount(null);
      setLogoutError("");
    } catch (cause) { setLogoutError(cause.message); }
  };
  if (mode === "loading") return <div className="loading app-loading">{tr("正在连接 Amem…")}</div>;
  if (hub && !account) {
    return <Suspense fallback={<div className="loading app-loading">{tr("正在载入…")}</div>}><Login onLogin={setAccount} /></Suspense>;
  }

  return (
    <div className="workspace-shell" data-personal={personal}>
      <header className="app-header workspace-rail" inert={showingIntro}>
        <button className="brand" onClick={() => setView("workbench")} aria-label={tr("Amem 首页")} title={tr("Amem 首页")}>
          <span className="brand-surface"><img className="brand-mark brand-logo" src={mark} alt="" width="36" height="36" /></span>
        </button>
        <nav aria-label={tr("主导航")}>
          <button aria-label={tr("Conversations")} title={tr("Conversations")} aria-current={view === "workbench" ? "page" : undefined} onClick={() => setView("workbench")}><History size={19} /><span>{tr("Conversations")}</span></button>
          {personal && <button aria-label={tr("AI Impressions")} title={tr("AI Impressions")} aria-current={view === "profile" ? "page" : undefined} onClick={openProfile}><Sparkles size={19} /><span>{tr("AI Impressions")}</span></button>}
          {!personal && <button aria-label={tr("Conversation")} title={tr("Conversation")} aria-current={view === "assistant" ? "page" : undefined} onClick={openAssistant}><MessageSquare size={19} weight={view === "assistant" ? "duotone" : "regular"} /><span>{tr("Conversation")}</span></button>}
          <button aria-label={tr("记忆观测台")} title={tr("记忆观测台")} aria-current={view === "observatory" ? "page" : undefined} onClick={() => openGraph()}><Network size={20} /><span>{tr("记忆观测台")}</span></button>
          {hub && <button aria-label={tr("机器管理")} title={tr("机器管理")} aria-current={view === "machines" ? "page" : undefined} onClick={() => setView("machines")}><Laptop size={20} /><span>{tr("机器管理")}</span></button>}
          {!hub && !personal && <button aria-label={tr("执行工具")} title={tr("执行工具")} aria-current={view === "tools" ? "page" : undefined} onClick={openExecutionTools}><Terminal size={19} /><span>{tr("执行工具")}</span></button>}
        </nav>
        <div className="workspace-utilities">
          {personal && <button type="button" className="header-utility locale-rail" aria-label={tr("Switch interface language")} title={tr("Switch interface language")} onClick={() => setLanguage(language === "en" ? "zh-CN" : "en")}>{language === "en" ? "中文" : "EN"}</button>}
          <button className="header-utility theme-toggle" aria-label={theme === "dark" ? tr("切换浅色主题") : tr("切换深色主题")}
            title={theme === "dark" ? tr("切换浅色主题") : tr("切换深色主题")} onClick={toggleTheme}>
            {theme === "dark" ? <Sun size={18} /> : <Moon size={18} />}
          </button>
          {hub && <button className="header-utility" onClick={() => setModelSettingsOpen(true)} aria-label={tr("模型配置")} title={tr("个人模型配置")}><Settings2 size={18} /><span>{tr("模型配置")}</span></button>}
          {hub ? <button className="header-utility" onClick={signOut} title={tr("退出 {0}", [account.username])} aria-label={tr("退出登录")}><LogOut size={18} /><span>{tr("退出登录")}</span></button> :
            <button className="header-utility" onClick={openSettings} aria-label={tr(personal ? "Personal settings" : "连接设置")} title={tr(personal ? "Personal settings" : "连接设置")}><Settings2 size={19} /><span>{tr(personal ? "Personal settings" : "连接设置")}</span></button>}
        </div>
      </header>
      <div className="workspace-main" inert={showingIntro}>
      <Suspense fallback={<div className="loading app-loading">{tr("正在载入…")}</div>}>
        <div hidden={view !== "workbench"} className="view-container desk-mode-view">
          <HubChat active={view === "workbench"} hub={hub} personal={personal} tokenRevision={tokenRevision} onOpenGraph={openGraph}
            onOpenSettings={hub ? undefined : openSettings} onAskAboutSession={personal ? undefined : askAboutSession} sourceFocus={sessionFocus} />
        </div>
        {visitedAssistant && <div hidden={view !== "assistant"} className="view-container desk-mode-view">
          <AssistantChat active={view === "assistant"} hub={hub} scope={assistantSession} onClearScope={() => setAssistantSession(null)}
            onOpenGraph={openGraph} onOpenSource={revealAssistantSource} />
        </div>}
        {visitedPi && !hub && <div hidden={view !== "tools"} className="view-container desk-mode-view"><PiWorkbench tokenRevision={tokenRevision} onOpenSettings={openSettings} onOpenGraph={() => openGraph()} /></div>}
        {visitedGraph && <div hidden={view !== "observatory"} className="view-container"><MemoryObservatory tokenRevision={tokenRevision} active={view === "observatory"} onOpenSettings={hub ? undefined : openSettings} hub={hub} personal={personal} focus={graphFocus} onOpenSource={revealAssistantSource} /></div>}
        {personal && visitedProfile && <div hidden={view !== "profile"} className="view-container desk-mode-view"><ProfileStudio active={view === "profile"} onOpenSource={revealAssistantSource} onOpenSettings={openSettings} /></div>}
        {view === "machines" && <div className="view-container"><Machines account={account} /></div>}
      </Suspense>
      </div>
      {logoutError && <div className="toast-stack" role="alert">{logoutError}</div>}
      {hub && <ModelSettingsModal open={modelSettingsOpen} onClose={() => setModelSettingsOpen(false)} />}
      {!hub && !personal && <DaemonSettings open={settingsOpen} onClose={() => setSettingsOpen(false)} onSaved={() => setTokenRevision((revision) => revision + 1)} />}
      {personal && settingsOpen && <Suspense fallback={null}><PersonalSettings initialTab={settingsTab} onClose={() => setSettingsOpen(false)}
        onSaved={() => setTokenRevision((revision) => revision + 1)} /></Suspense>}
      {showingIntro && <PersonalIntro onClose={dismissIntro} />}
    </div>
  );
}
