import { tr, useT } from "./i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { BookOpen, Folder, History, Laptop, LogOut, MessageSquare, Moon, Network, Settings2, Sparkles, Sun, Terminal } from "./icons.js";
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
const ProjectReview = lazy(() => import("./components/ProjectReview"));
const ProfileStudio = lazy(() => import("./components/ProfileStudio"));
const UserGuide = lazy(() => import("./components/UserGuide"));
const introKey = "amem-personal-intro-v1";
const guideHref = "#guide";

export default function App() {
  const { language } = useT();
  const [firstVisit, setFirstVisit] = useState(() => !localStorage.getItem(introKey));
  const [theme, setTheme] = useState(() => localStorage.getItem("amem-theme") === "dark" ? "dark" : "light");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const settingsTrigger = useRef(null);
  const settingsButton = useRef(null);
  const [settingsTab, setSettingsTab] = useState("prompts");
  const [modelSettingsOpen, setModelSettingsOpen] = useState(false);
  const [tokenRevision, setTokenRevision] = useState(0);
  const [view, setView] = useState("workbench");
  const [guideOpen, setGuideOpen] = useState(() => window.location.hash === guideHref);
  const [visitedGraph, setVisitedGraph] = useState(false);
  const [visitedReview, setVisitedReview] = useState(false);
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
  const activeView = personal && guideOpen ? "guide" : view;
  const observatoryTheme = activeView === "observatory";
  const visibleTheme = observatoryTheme ? "dark" : theme;
  const mark = visibleTheme === "light" ? amemLightMark : amemMark;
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
    document.documentElement.dataset.theme = visibleTheme;
    const icon = document.querySelector('link[rel="icon"]');
    if (icon) icon.href = mark;
  }, [visibleTheme, mark]);

  useEffect(() => {
    localStorage.setItem("amem-theme", theme);
  }, [theme]);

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

  useEffect(() => {
    const syncGuide = () => setGuideOpen(window.location.hash === guideHref);
    window.addEventListener("hashchange", syncGuide);
    return () => window.removeEventListener("hashchange", syncGuide);
  }, []);

  function navigate(next) {
    if (guideOpen) {
      const { pathname, search } = window.location;
      window.history.replaceState(window.history.state, "", pathname + search);
      setGuideOpen(false);
    }
    setView(next);
  }

  const openSettings = (tab) => {
    settingsTrigger.current = tab?.currentTarget ?? document.activeElement;
    setSettingsTab(typeof tab === "string" ? tab : "prompts");
    setSettingsOpen(true);
  };
  const openGraph = (focus) => { setGraphFocus(focus ?? null); setVisitedGraph(true); navigate("observatory"); };
  const openProfile = () => { setVisitedProfile(true); navigate("profile"); };
  const openExecutionTools = () => { setVisitedPi(true); navigate("tools"); };
  const openAssistant = () => { setVisitedAssistant(true); navigate("assistant"); };
  const askAboutSession = (session) => { setAssistantSession(session); openAssistant(); };
  const revealAssistantSource = (source) => {
    setSessionFocus({ ...source });
    navigate("workbench");
  };
  const signOut = async () => {
    try {
      await daemonRequest("/v1/auth/logout", { method: "POST" });
      navigate("workbench");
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
        <button className="brand" onClick={() => navigate("workbench")} aria-label={tr("Amem 首页")} title={tr("Amem 首页")}>
          <span className="brand-surface"><img className="brand-mark brand-logo" src={mark} alt="" width="36" height="36" /></span>
        </button>
        <nav aria-label={tr("主导航")}>
          <button aria-label={tr("Conversations")} title={tr("Conversations")} aria-current={activeView === "workbench" ? "page" : undefined} onClick={() => navigate("workbench")}><History size={19} /><span>{tr("Conversations")}</span></button>
          {personal && <button aria-label={tr("Project memory")} title={tr("Project memory")} aria-current={activeView === "review" ? "page" : undefined} onClick={() => { setVisitedReview(true); navigate("review"); }}><Folder size={19}/><span>{tr("Project memory")}</span></button>}
          {personal && <button aria-label={tr("AI Impressions")} title={tr("AI Impressions")} aria-current={activeView === "profile" ? "page" : undefined} onClick={openProfile}><Sparkles size={19} /><span>{tr("AI Impressions")}</span></button>}
          {!personal && <button aria-label={tr("Conversation")} title={tr("Conversation")} aria-current={activeView === "assistant" ? "page" : undefined} onClick={openAssistant}><MessageSquare size={19} weight={activeView === "assistant" ? "duotone" : "regular"} /><span>{tr("Conversation")}</span></button>}
          <button aria-label={tr("记忆观测台")} title={tr("记忆观测台")} aria-current={activeView === "observatory" ? "page" : undefined} onClick={() => openGraph()}><Network size={20} /><span>{tr("记忆观测台")}</span></button>
          {hub && <button aria-label={tr("机器管理")} title={tr("机器管理")} aria-current={activeView === "machines" ? "page" : undefined} onClick={() => navigate("machines")}><Laptop size={20} /><span>{tr("机器管理")}</span></button>}
          {!hub && !personal && <button aria-label={tr("执行工具")} title={tr("执行工具")} aria-current={activeView === "tools" ? "page" : undefined} onClick={openExecutionTools}><Terminal size={19} /><span>{tr("执行工具")}</span></button>}
        </nav>
        <div className="workspace-utilities">
          {personal && <a className="header-utility guide-link" href={guideHref}
            aria-label={tr("User guide")} title={tr("User guide")}
            aria-current={activeView === "guide" ? "page" : undefined}>
            <BookOpen size={19} /><span>{tr("User guide")}</span>
          </a>}
          {!observatoryTheme && <button className="header-utility theme-toggle" aria-label={theme === "dark" ? tr("切换浅色主题") : tr("切换深色主题")}
            title={theme === "dark" ? tr("切换浅色主题") : tr("切换深色主题")} onClick={toggleTheme}>
            {theme === "dark" ? <Sun size={18} /> : <Moon size={18} />}
          </button>}
          {hub && <button className="header-utility" onClick={() => setModelSettingsOpen(true)} aria-label={tr("模型配置")} title={tr("个人模型配置")}><Settings2 size={18} /><span>{tr("模型配置")}</span></button>}
          {hub ? <button className="header-utility" onClick={signOut} title={tr("退出 {0}", [account.username])} aria-label={tr("退出登录")}><LogOut size={18} /><span>{tr("退出登录")}</span></button> :
            <button ref={settingsButton} className="header-utility" onClick={openSettings} aria-label={tr(personal ? "Personal settings" : "连接设置")} title={tr(personal ? "Personal settings" : "连接设置")}><Settings2 size={19} /><span>{tr(personal ? "Personal settings" : "连接设置")}</span></button>}
        </div>
      </header>
      <div className="workspace-main" inert={showingIntro}>
      <Suspense fallback={<div className="loading app-loading">{tr("正在载入…")}</div>}>
        <div hidden={activeView !== "workbench"} className="view-container desk-mode-view">
          <HubChat active={activeView === "workbench"} hub={hub} personal={personal} tokenRevision={tokenRevision} onOpenGraph={openGraph}
            onOpenSettings={hub ? undefined : openSettings} onAskAboutSession={personal ? undefined : askAboutSession} sourceFocus={sessionFocus} />
        </div>
        {visitedAssistant && <div hidden={activeView !== "assistant"} className="view-container desk-mode-view">
          <AssistantChat active={activeView === "assistant"} hub={hub} scope={assistantSession} onClearScope={() => setAssistantSession(null)}
            onOpenGraph={openGraph} onOpenSource={revealAssistantSource} />
        </div>}
        {visitedPi && !hub && <div hidden={activeView !== "tools"} className="view-container desk-mode-view"><PiWorkbench tokenRevision={tokenRevision} onOpenSettings={openSettings} onOpenGraph={() => openGraph()} /></div>}
        {visitedGraph && <div hidden={activeView !== "observatory"} className="view-container"><MemoryObservatory tokenRevision={tokenRevision} active={activeView === "observatory"} onOpenSettings={hub ? undefined : openSettings} hub={hub} personal={personal} focus={graphFocus} onOpenSource={revealAssistantSource} /></div>}
        {personal && visitedReview && <div hidden={activeView !== "review"} className="view-container desk-mode-view"><ProjectReview active={activeView === "review"} onOpenSource={revealAssistantSource} /></div>}
        {personal && visitedProfile && <div hidden={activeView !== "profile"} className="view-container desk-mode-view"><ProfileStudio active={activeView === "profile"} onOpenSource={revealAssistantSource} onOpenSettings={openSettings} /></div>}
        {activeView === "machines" && <div className="view-container"><Machines account={account} /></div>}
        {activeView === "guide" && <div className="view-container user-guide-view">
          <UserGuide onOpenSessions={() => navigate("workbench")} onOpenGraph={openGraph}
            onOpenReview={() => { setVisitedReview(true); navigate("review"); }}
            onOpenProfile={openProfile} onOpenSettings={openSettings} />
        </div>}
      </Suspense>
      </div>
      {logoutError && <div className="toast-stack" role="alert">{logoutError}</div>}
      {hub && <ModelSettingsModal open={modelSettingsOpen} onClose={() => setModelSettingsOpen(false)} />}
      {!hub && !personal && <DaemonSettings open={settingsOpen} onClose={() => setSettingsOpen(false)} onSaved={() => setTokenRevision((revision) => revision + 1)} />}
      {personal && settingsOpen && <Suspense fallback={null}><PersonalSettings initialTab={settingsTab} onClose={() => setSettingsOpen(false)}
        onRestoreFocus={() => {
          const trigger = settingsTrigger.current;
          if (trigger?.isConnected && trigger !== document.body) trigger.focus({ preventScroll: true });
          if (document.activeElement !== trigger || trigger === document.body) settingsButton.current?.focus({ preventScroll: true });
        }}
        onSaved={() => setTokenRevision((revision) => revision + 1)} /></Suspense>}
      {showingIntro && <PersonalIntro onClose={dismissIntro} />}
    </div>
  );
}
