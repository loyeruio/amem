import { tr, useT } from "../i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUpRight, Clock3, Code2, History, Network, PanelRight, Plus, Search, Target, Terminal, X } from "../icons.js";
import { daemonRequest } from "../api";
import { PiBrowserRpc } from "../pi-rpc";
import { ChatMessage } from "./ChatContent";
import PromptComposer from "./PromptComposer.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import WorkspacePanel, { SidebarToggle, useWorkspaceSidebar, WorkspaceScrim } from "./WorkspacePanel.jsx";

const TerminalPane = lazy(() => import("./TerminalPane"));
const tools = [
  { icon: Target, value: "goals", get label() { return tr("目标"); } },
  { icon: Clock3, value: "watcher", get label() { return tr("观察"); } },
  { icon: Terminal, value: "terminal", get label() { return tr("终端"); } },
];
const suggestions = [
  { icon: History, get label() { return tr("回顾最近工作"); }, get prompt() { return tr("请结合项目记忆，总结最近完成的工作和待处理事项。"); } },
  { icon: Code2, get label() { return tr("理解当前项目"); }, get prompt() { return tr("请梳理当前项目的关键模块和调用关系，指出我可以从哪里开始阅读。"); } },
  { icon: Target, get label() { return tr("拆解下一步"); }, get prompt() { return tr("请根据当前项目上下文，给出下一步最值得推进的事项和验收条件。"); } },
];

function messageText(message) {
  if (typeof message?.content === "string") return message.content;
  return (Array.isArray(message?.content) ? message.content : [])
    .filter((part) => part.type === "text")
    .map((part) => part.text)
    .join("\n");
}

export default function PiWorkbench({ tokenRevision, onOpenSettings, onOpenGraph }) {
  useT();
  const rpcRef = useRef(null);
  const terminalRef = useRef(null);
  const messageHandler = useRef(null);
  const eventLog = useRef([]);
  const messageList = useRef(null);
  const input = useRef(null);
  const toolsToggle = useRef(null);
  const follow = useRef(true);
  const [status, setStatus] = useState("connecting");
  const [error, setError] = useState("");
  const [prompt, setPrompt] = useState("");
  const [busy, setBusy] = useState(false);
  const [switching, setSwitching] = useState(false);
  const [retry, setRetry] = useState(0);
  const [messages, setMessages] = useState([]);
  const [draft, setDraft] = useState("");
  const [piState, setPiState] = useState(null);
  const [sessions, setSessions] = useState([]);
  const [historyError, setHistoryError] = useState("");
  const [search, setSearch] = useState("");
  const sidebar = useWorkspaceSidebar();
  const [panel, setPanel] = useState("goals");
  const [toolsOpen, setToolsOpen] = useState(false);
  const [terminalVisited, setTerminalVisited] = useState(false);
  const [aboveLatest, setAboveLatest] = useState(false);
  const [goals, setGoals] = useState([]);
  const [goalInput, setGoalInput] = useState("");
  const [watchEnabled, setWatchEnabled] = useState(false);
  const [watchCommand, setWatchCommand] = useState(tr("检查当前项目状态并继续未完成事项"));
  const [watchMinutes, setWatchMinutes] = useState(30);
  const [notification, setNotification] = useState("");
  const ready = status === "ready";
  const canUseRpc = ready && !busy && !switching;
  const sidebarVisible = sidebar.open && !(sidebar.narrow && toolsOpen);
  const modalOpen = sidebar.narrow && (sidebarVisible || toolsOpen);
  const visibleSessions = sessions.filter((session) => (session.name || session.firstMessage || "").toLowerCase().includes(search.trim().toLowerCase()));
  const attachTerminal = useCallback((terminal) => {
    if (terminal) eventLog.current.forEach((line) => terminal.writeln(line));
    terminalRef.current = terminal;
  }, []);

  const refreshSessions = async (signal) => {
    try {
      const history = await daemonRequest("/v1/pi/sessions", { signal });
      setSessions(history);
      setHistoryError("");
    } catch (cause) {
      if (!signal?.aborted) setHistoryError(tr("无法读取执行会话"));
    }
  };

  const showPanel = (name) => {
    setPanel(name);
    setToolsOpen(true);
    sidebar.closeOverlay();
    if (name === "terminal") setTerminalVisited(true);
  };

  const scrollLatest = () => {
    follow.current = true;
    setAboveLatest(false);
    const list = messageList.current;
    if (list) list.scrollTop = list.scrollHeight;
  };

  messageHandler.current = (message) => {
    if (message.type === "response") {
      if (message.command === "get_state" && message.success) setPiState(message.data);
      if (message.command === "get_messages" && message.success) {
        const entries = message.data?.messages ?? message.data ?? [];
        setMessages(entries.filter((item) => ["assistant", "user"].includes(item.role)).map((item) => ({
          role: item.role, text: messageText(item),
        })).filter((item) => item.text));
      }
      if (!message.success) setError(message.error || tr("命令执行失败"));
      return;
    }
    if (message.type === "client_error") setError(message.error);
    if (message.type === "process_exit") {
      setStatus("offline");
      setBusy(false);
      setDraft("");
    }
    if (message.type === "agent_start") {
      setBusy(true);
      setDraft("");
    }
    if (message.type === "agent_end") {
      setBusy(false);
      setDraft("");
      rpcRef.current?.request({ type: "get_state" }).catch(() => {});
      refreshSessions();
    }
    if (message.type === "message_update" && message.assistantMessageEvent?.type === "text_delta") {
      const latest = messageText(message.message);
      setDraft((current) => latest || current + message.assistantMessageEvent.delta);
    }
    if (message.type === "message_end" && message.message?.role === "assistant") {
      const text = messageText(message.message);
      if (text) setMessages((current) => [...current, { role: "assistant", text }]);
      if (message.message.errorMessage && message.message.stopReason === "error") setError(message.message.errorMessage);
      setDraft("");
    }
    const custom = message.message || message;
    if (custom.customType === "goal_update") setGoals(custom.details?.goals || []);
    if (message.type === "extension_ui_request" && message.method === "notify") {
      setNotification(message.message || message.text || tr("执行通知"));
    }
    if (message.type !== "message_update") {
      const line = `${message.type} ${JSON.stringify(message).slice(0, 900)}`;
      eventLog.current = [...eventLog.current.slice(-99), line];
      terminalRef.current?.writeln(line);
    }
  };

  useEffect(() => {
    const controller = new AbortController();
    const rpc = new PiBrowserRpc((message) => {
      if (!controller.signal.aborted) messageHandler.current?.(message);
    });
    rpcRef.current = rpc;
    setStatus("connecting");
    setError("");
    rpc.start().then(async () => {
      if (controller.signal.aborted) return;
      await rpc.request({ type: "get_state" });
      await rpc.request({ type: "get_messages" });
      if (controller.signal.aborted) return;
      setStatus("ready");
      await rpc.request({ type: "prompt", message: "/goal_list" });
    }).catch((cause) => {
      if (!controller.signal.aborted) {
        setStatus("offline");
        setBusy(false);
        setError(cause.message);
      }
    });
    refreshSessions(controller.signal);
    return () => {
      controller.abort();
      rpc.close();
      rpcRef.current = null;
    };
  }, [tokenRevision, retry]);

  useEffect(() => {
    if (!watchEnabled || !canUseRpc || !watchCommand.trim()) return;
    const timer = setInterval(() => {
      const text = watchCommand.trim();
      follow.current = true;
      setMessages((current) => [...current, { role: "user", text }]);
      rpcRef.current?.request({ type: "prompt", message: text }).catch((cause) => setError(cause.message));
    }, Math.max(1, watchMinutes || 1) * 60_000);
    return () => clearInterval(timer);
  }, [watchEnabled, watchCommand, watchMinutes, canUseRpc]);

  useEffect(() => {
    if (follow.current) scrollLatest();
  }, [messages, draft, busy, panel]);

  useEffect(() => {
    if (!notification) return;
    const timer = setTimeout(() => setNotification(""), 5500);
    return () => clearTimeout(timer);
  }, [notification]);

  const runCommand = async (command) => {
    setError("");
    try {
      return await rpcRef.current.request(command);
    } catch (cause) {
      setError(cause.message);
      return null;
    }
  };

  const loadSession = async (session) => {
    if (!canUseRpc) return;
    setSwitching(true);
    const changed = await runCommand(session ? { type: "switch_session", sessionPath: session.path } : { type: "new_session" });
    if (changed && !changed.cancelled) {
      follow.current = true;
      setMessages([]);
      setDraft("");
      setPrompt("");
      sidebar.closeOverlay();
      await runCommand({ type: "get_messages" });
      await runCommand({ type: "get_state" });
      refreshSessions();
      input.current?.focus();
    }
    setSwitching(false);
  };

  const submit = async (event) => {
    event.preventDefault();
    const text = prompt.trim();
    if (!text || !canUseRpc) return;
    setError("");
    setPrompt("");
    scrollLatest();
    if (text === "help" || text === "clear") {
      showPanel("terminal");
      if (text === "clear") {
        eventLog.current = [];
        terminalRef.current?.clear();
      } else {
        const line = tr("可用命令 /new /compact /abort /goal_create /goal_list");
        eventLog.current.push(line);
        terminalRef.current?.writeln(line);
      }
      return;
    }
    const command = text.startsWith("/");
    const identity = crypto.randomUUID();
    if (!command) {
      setMessages((current) => [...current, { role: "user", text, identity }]);
      setBusy(true);
    }
    try {
      await rpcRef.current.request({ type: "prompt", message: text });
      if (command) {
        await runCommand({ type: "get_messages" });
        await runCommand({ type: "get_state" });
      }
    } catch (cause) {
      setBusy(false);
      setMessages((current) => current.map((message) => message.identity === identity ? { ...message, failed: true } : message));
      setPrompt((value) => value || text);
      setError(cause.message);
    }
  };

  const title = piState?.sessionName || sessions.find((session) => session.id === piState?.sessionId)?.firstMessage || tr("新对话");

  return (
    <section className="pi-workbench memory-desk pi-execution" data-sidebar={sidebarVisible} data-tools={toolsOpen}>
      <WorkspacePanel id="execution-sessions" side="left" open={sidebarVisible} modal={sidebar.narrow}
        label={tr("执行会话侧栏")} className="pi-sidebar" triggerRef={sidebar.triggerRef} onClose={sidebar.close}
        title={<div className="sidebar-brand"><strong>AMEM</strong><small>{tr("本机执行")}</small></div>}>
        <button className="new-chat" disabled={!canUseRpc} onClick={() => loadSession(null)}><Plus size={18} />{tr("新对话")}</button>
        <label className="session-search"><Search size={16} /><input aria-label={tr("搜索会话")} placeholder={tr("搜索会话")} value={search} onChange={(event) => setSearch(event.target.value)} /></label>
        <div className="sidebar-title"><h2>{tr("最近对话")}</h2><button className="icon-button" title={tr("刷新历史")} aria-label={tr("刷新历史")} onClick={() => refreshSessions()}><History size={15} /></button></div>
        <div className="session-list">
          {visibleSessions.map((session) => (
            <button key={session.id} aria-current={session.id === piState?.sessionId ? "true" : undefined} className="session-item" title={session.name || session.firstMessage} disabled={!canUseRpc} onClick={() => loadSession(session)}>
              <span>{session.name || session.firstMessage || tr("未命名对话")}</span>
            </button>
          ))}
          {!visibleSessions.length && <p>{historyError || (search ? tr("没有匹配的会话") : tr("还没有历史对话"))}</p>}
        </div>
        <div className="sidebar-footer"><button onClick={onOpenSettings} className="workspace-status"><span className={`status-dot ${status}`} /><span><strong>{tr("本机工作区")}</strong><small>{ready ? tr("执行环境已连接") : status === "connecting" ? tr("正在连接执行环境") : tr("执行环境未连接")}</small></span><ArrowUpRight size={15} /></button></div>
      </WorkspacePanel>
      <WorkspaceScrim visible={modalOpen} onClick={() => {
        if (sidebarVisible) sidebar.close();
        else setToolsOpen(false);
        const trigger = sidebarVisible ? sidebar.triggerRef : toolsToggle;
        requestAnimationFrame(() => trigger.current?.focus({ preventScroll: true }));
      }} />
      <div inert={modalOpen} className={`pi-conversation desk-conversation ${!messages.length && !busy ? "desk-empty" : ""}`}>
        <header className="conversation-header">
          <div className="conversation-title"><SidebarToggle id="execution-sessions" open={sidebarVisible}
            triggerRef={sidebar.triggerRef} onClick={sidebar.toggle} /><strong>{tr("执行工具")}</strong>{title !== tr("新对话") && <small title={title}>{title}</small>}</div>
          <button type="button" ref={toolsToggle} className="tool-toggle" aria-label={tr("工作区工具")} aria-controls="execution-tools"
            aria-expanded={toolsOpen} onClick={() => toolsOpen ? setToolsOpen(false) : showPanel(panel)}>
            <PanelRight size={16} weight={toolsOpen ? "duotone" : "regular"} /><span>{tr("工作区工具")}</span></button>
        </header>
        <div className="message-list" ref={messageList} onScroll={(event) => {
          const list = event.currentTarget;
          follow.current = list.scrollHeight - list.scrollTop - list.clientHeight < 100;
          setAboveLatest(!follow.current);
        }}>
          {!messages.length && !busy ? (
            <div className="welcome desk-welcome">
              <h1>{tr("查看本机执行记录")}</h1>
              <p>{tr("左侧可打开已保存的任务。目标、定期检查和终端在工作区工具里。")}</p>
            </div>
          ) : <div className="message-track">{messages.map((message, index) => <ChatMessage key={message.identity ?? index} {...message} />)}{busy && <ChatMessage role="assistant" text={draft} streaming />}</div>}
        </div>
        <div className="composer-region">
          {aboveLatest && <button className="jump-latest" onClick={scrollLatest}><ArrowDown size={15} />{tr("回到最新")}</button>}
          {error && <div className="composer-alert" role="alert"><span>{error}</span>{status === "offline" && <button onClick={() => setRetry((value) => value + 1)}>{tr("重连")}</button>}<button className="icon-button" aria-label={tr("关闭提示")} onClick={() => setError("")}><X size={16} /></button></div>}
          <PromptComposer input={input} label={tr("描述任务")} placeholder={tr("在本机工作区推进什么？")} value={prompt}
            onChange={setPrompt} onSubmit={submit} pending={busy} unavailable={!canUseRpc}
            onStop={() => runCommand({ type: "abort" })}>
            <button type="button" className="composer-context" onClick={onOpenGraph}><Network size={15} />{tr("记忆观测台")}</button>
            {piState?.model?.id && piState.model.id !== "unknown" && <span className="composer-model">{piState.model.id}</span>}
          </PromptComposer>
          {!messages.length && !busy ? <div className="suggestions desk-suggestions">{suggestions.map(({ icon: Icon, label, prompt: suggested }) => (
            <button key={label} onClick={() => { setPrompt(suggested); input.current?.focus(); }}><Icon size={15} /><span>{label}</span></button>
          ))}</div> : <p className="composer-hint">{tr("Enter 发送")}<span>·</span>{tr("Shift + Enter 换行")}</p>}
        </div>
      </div>
      <WorkspacePanel id="execution-tools" side="right" open={toolsOpen} modal={sidebar.narrow}
        label={tr("工作区工具")} className="workbench-tools" triggerRef={toolsToggle} title={<h2>{tr("工作区工具")}</h2>}
        onClose={() => setToolsOpen(false)}>
        <SegmentedControl className="tool-tabs" label={tr("工具选择")} value={panel} items={tools} onChange={showPanel} />
        {panel === "goals" && <div className="tool-content panel-content-enter"><label>{tr("持久目标")}<textarea value={goalInput} onChange={(event) => setGoalInput(event.target.value)} placeholder={tr("描述要推进的目标")} /></label><button className="primary-button" disabled={!canUseRpc || !goalInput.trim()} onClick={async () => { const result = await runCommand({ type: "prompt", message: `/goal_create ${goalInput.trim()}` }); if (result !== null) setGoalInput(""); }}>{tr("创建目标")}</button>
          {goals.map((goal) => <article className="goal-card" key={goal.id}><strong>{goal.title}</strong><p>{goal.status} · {goal.nextStep || tr("待规划")}</p><div><button disabled={!canUseRpc} onClick={() => runCommand({ type: "prompt", message: `/${goal.status === "paused" ? "goal_resume" : "goal_pause"} ${goal.id}` })}>{goal.status === "paused" ? tr("恢复") : tr("暂停")}</button><button disabled={!canUseRpc} onClick={() => runCommand({ type: "prompt", message: `/goal_tick ${goal.id}` })}>{tr("推进一步")}</button></div></article>)}
        </div>}
        {panel === "watcher" && <div className="tool-content panel-content-enter"><label className="check-label"><input type="checkbox" checked={watchEnabled} onChange={(event) => setWatchEnabled(event.target.checked)} />{tr("启用定时观察")}</label><label>{tr("观察任务")}<textarea value={watchCommand} onChange={(event) => setWatchCommand(event.target.value)} /></label><label>{tr("间隔（分钟）")}<input type="number" min="1" value={watchMinutes} onChange={(event) => setWatchMinutes(Number(event.target.value))} /></label><p>{tr("关闭工作台后停止。")}</p></div>}
        {terminalVisited && <div hidden={panel !== "terminal"} className="terminal-area"><Suspense fallback={<div className="loading">{tr("正在载入事件终端…")}</div>}><TerminalPane ref={attachTerminal} /></Suspense></div>}
        <div className="tool-footer"><button disabled={!canUseRpc} onClick={() => runCommand({ type: "compact" })}>{tr("压缩当前对话")}</button></div>
      </WorkspacePanel>
      {notification && <div className="toast-stack" role="status">{notification}</div>}
    </section>
  );
}
