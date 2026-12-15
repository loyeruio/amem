import { tr, useT } from "./i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { BookOpen, Folder, History, MessageSquare, Moon, Network, Settings2, Sparkles, Sun, Terminal } from "./icons.js";
import amemMark from "./assets/amem-mark.svg?url";
import amemLightMark from "./assets/amem-mark-light.svg?url";
import { daemonRequest } from "./api";
import DaemonSettings from "./components/DaemonSettings";
import PersonalIntro from "./components/PersonalIntro";

const MemoryObservatory = lazy(() => import("./components/MemoryObservatory"));
const PiWorkbench = lazy(() => import("./components/PiWorkbench"));
const HubChat = lazy(() => import("./components/HubChat"));
const AssistantChat = lazy(() => import("./components/AssistantChat"));
const PersonalSettings = lazy(() => import("./components/PersonalSettings"));
const ProjectReview = lazy(() => import("./components/ProjectReview"));
const ProfileStudio = lazy(() => import("./components/ProfileStudio"));
const UserGuide = lazy(() => import("./components/UserGuide"));
const introKey = "amem-personal-intro-v1";
const guideHref = "#guide";
const personalPaths = { workbench: "/chat", review: "/projects", profile: "/profile", observatory: "/observatory" };

function viewFromPath() {
  const path = window.location.pathname.replace(/\/$/, "");
  return Object.keys(personalPaths).find((key) => personalPaths[key] === path) ?? "workbench";
}

export function WorkspaceRecovery({ offline = false }) {
  return (
    <main className="workspace-recovery" role="alert">
      <h1>{offline ? tr("暂时连不上 Amem") : tr("工作区加载失败")}</h1>
      <p>{offline ? tr("请确认本机的 Amem 正在运行，再重新连接。")
        : tr("如果刚更新了 Amem，请重新加载页面以获取新版界面。")}</p>
      <button className="primary-button" onClick={() => window.location.reload()}>
        {offline ? tr("重新连接") : tr("重新加载页面")}
      </button>
    </main>
  );
}

export default function App() {
  const { language } = useT();
  const [firstVisit, setFirstVisit] = useState(() => !localStorage.getItem(introKey));
  const [theme, setTheme] = useState(() => localStorage.getItem("amem-theme") === "dark" ? "dark" : "light");
  const [settingsOpen, setSettingsOpen] = useState(false);
  const settingsTrigger = useRef(null);
  const settingsButton = useRef(null);
  const [settingsTab, setSettingsTab] = useState("sources");
  const [tokenRevision, setTokenRevision] = useState(0);
  const [view, setView] = useState(viewFromPath);
  const [guideOpen, setGuideOpen] = useState(() => window.location.hash === guideHref);
  const [visitedGraph, setVisitedGraph] = useState(view === "observatory");
  const [visitedReview, setVisitedReview] = useState(view === "review");
  const [visitedProfile, setVisitedProfile] = useState(view === "profile");
  const [visitedPi, setVisitedPi] = useState(false);
  const [visitedAssistant, setVisitedAssistant] = useState(false);
  const [graphFocus, setGraphFocus] = useState(null);
  const [sessionFocus, setSessionFocus] = useState(null);
  const [assistantSession, setAssistantSession] = useState(null);
  const [mode, setMode] = useState("loading");
  const [runningVersion, setRunningVersion] = useState(null);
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
    if (location.pathname === "/" && !location.hash) {
      window.history.replaceState(null, "", location.pathname + location.search + guideHref);
      setGuideOpen(true);
    }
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
        setRunningVersion(result?.version);
        setMode(["personal", "local"].includes(result?.mode) ? result.mode : "unavailable");
      })
      .catch((error) => {
        if (!active) return;
        // Older standalone daemons have no mode route. A timeout is never a mode.
        const standalone = (import.meta.env.DEV || import.meta.env.VITE_AMEM_DAEMON_URL)
          && /^Daemon (401|404):/.test(error.message);
        setMode(standalone ? "local" : "unavailable");
      })
      .finally(() => clearTimeout(timeout));
    return () => { active = false; clearTimeout(timeout); controller.abort(); };
  }, []);

  useEffect(() => {
    if (!personal) return;
    const syncGuide = () => {
      setGuideOpen(window.location.hash === guideHref);
      const next = viewFromPath();
      if (next === "observatory") setVisitedGraph(true);
      if (next === "review") setVisitedReview(true);
      if (next === "profile") setVisitedProfile(true);
      setView(next);
    };
    window.addEventListener("hashchange", syncGuide);
    window.addEventListener("popstate", syncGuide);
    return () => {
      window.removeEventListener("hashchange", syncGuide);
      window.removeEventListener("popstate", syncGuide);
    };
  }, [personal]);

  function navigate(next) {
    if (personal && personalPaths[next]) {
      const { pathname, search, hash } = window.location;
      if (pathname !== personalPaths[next] || hash) {
        window.history.pushState(null, "", personalPaths[next] + search);
      }
      setGuideOpen(false);
    }
    setView(next);
  }

  const openSettings = (tab) => {
    settingsTrigger.current = tab?.currentTarget ?? document.activeElement;
    setSettingsTab(typeof tab === "string" ? tab : "sources");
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
  if (mode === "unavailable") return <WorkspaceRecovery offline />;
  if (mode === "loading") return <div className="loading app-loading">{tr("正在连接 Amem…")}</div>;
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
          {!personal && <button aria-label={tr("执行工具")} title={tr("执行工具")} aria-current={activeView === "tools" ? "page" : undefined} onClick={openExecutionTools}><Terminal size={19} /><span>{tr("执行工具")}</span></button>}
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
          <button ref={settingsButton} className="header-utility" onClick={openSettings} aria-label={tr(personal ? "Personal settings" : "连接设置")} title={tr(personal ? "Personal settings" : "连接设置")}><Settings2 size={19} /><span>{tr(personal ? "Personal settings" : "连接设置")}</span></button>
        </div>
      </header>
      <div className="workspace-main" inert={showingIntro}>
      <Suspense fallback={<div className="loading app-loading">{tr("正在载入…")}</div>}>
        <div hidden={activeView !== "workbench"} className="view-container desk-mode-view">
          <HubChat active={activeView === "workbench"} personal={personal} tokenRevision={tokenRevision} onOpenGraph={openGraph}
            onOpenSettings={openSettings} onAskAboutSession={personal ? undefined : askAboutSession} sourceFocus={sessionFocus} />
        </div>
        {visitedAssistant && <div hidden={activeView !== "assistant"} className="view-container desk-mode-view">
          <AssistantChat active={activeView === "assistant"} scope={assistantSession} onClearScope={() => setAssistantSession(null)}
            onOpenGraph={openGraph} onOpenSource={revealAssistantSource} />
        </div>}
        {visitedPi && <div hidden={activeView !== "tools"} className="view-container desk-mode-view"><PiWorkbench tokenRevision={tokenRevision} onOpenSettings={openSettings} onOpenGraph={() => openGraph()} /></div>}
        {visitedGraph && <div hidden={activeView !== "observatory"} className="view-container"><MemoryObservatory tokenRevision={tokenRevision} active={activeView === "observatory"} onOpenSettings={openSettings} personal={personal} focus={graphFocus} onOpenSource={revealAssistantSource} /></div>}
        {personal && visitedReview && <div hidden={activeView !== "review"} className="view-container desk-mode-view"><ProjectReview active={activeView === "review"} onOpenSource={revealAssistantSource} /></div>}
        {personal && visitedProfile && <div hidden={activeView !== "profile"} className="view-container desk-mode-view"><ProfileStudio active={activeView === "profile"} onOpenSource={revealAssistantSource} onOpenSettings={openSettings} /></div>}
        {activeView === "guide" && <div className="view-container user-guide-view">
          <UserGuide onOpenSessions={() => navigate("workbench")} onOpenGraph={openGraph}
            onOpenReview={() => { setVisitedReview(true); navigate("review"); }}
            onOpenProfile={openProfile} onOpenSettings={openSettings} />
        </div>}
      </Suspense>
      </div>
      {!personal && <DaemonSettings open={settingsOpen} onClose={() => setSettingsOpen(false)} onSaved={() => setTokenRevision((revision) => revision + 1)} />}
      {personal && settingsOpen && <Suspense fallback={null}><PersonalSettings runningVersion={runningVersion} initialTab={settingsTab} onClose={() => setSettingsOpen(false)}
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
