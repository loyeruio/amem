import { currentLanguage, tr, useT } from "../i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Activity, Box, Crosshair, Layers2, Network, Search, Settings2, Sparkles } from "../icons.js";
import { daemonRequest, streamDaemonEvents } from "../api.js";
import NodeInspector from "./NodeInspector.jsx";
import { ContentNotice } from "./ContentActions.jsx";
import RecallScenes, { StarContext } from "./RecallScenes.jsx";
import { starTints } from "./starmapPaths.js";
import OptionMenu from "./OptionMenu.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import { activeHighlight, completeGraph, expireRecalls, trackRecall } from "./liveRecall.js";
import { memoryLabel } from "./memoryText.js";
import { rankGraphNodes, selectGraphDetail } from "./graphDetail.js";
import { ResizeHandle, useResizableWidth } from "./WorkspacePanel.jsx";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

const localWikiEndpoint = "/v1/personal/wiki-organization";

const MemoryGraph = lazy(() => import("./MemoryGraph.jsx"));
const NetworkMap = lazy(() => import("./NetworkMap.jsx"));
const machinePalette = ["#65d9af", "#c4a8ff", "#85c9ff", "#e9aebf", "#f4d784", "#7de1e7"];
const labels = { get cue() { return tr("关键词"); }, get memory() { return tr("记忆"); }, wiki: "Wiki" };
const scopeOptions = [{ value: "all", get label() { return tr("所有层"); } }, { value: "hippocampus", get label() { return tr("海马体"); } }, { value: "neocortex", get label() { return tr("Wiki 皮层"); } }];
const limitOptions = [{ value: "800", get label() { return tr("流畅 800"); } }, { value: "400", get label() { return tr("精简 400"); } }, { value: "1200", get label() { return tr("详细 1200"); } }, { value: "0", get label() { return tr("全量（较慢）"); } }];
const timeLabel = (timestamp) => new Date(timestamp * 1000).toLocaleTimeString(currentLanguage(), { hour12: false });

const stages = { get started() { return tr("正在检索"); }, get seeds() { return tr("召回种子"); }, get wave() { return tr("通路扩散"); }, get ranking() { return tr("正在精排"); }, get finished() { return tr("已返回"); } };
const dimensions = [
  { value: "3d", get label() { return tr("三维"); }, icon: Box },
  { value: "2d", get label() { return tr("二维"); }, icon: Network },
];
const telemetryTabs = [
  { value: "traces", get label() { return tr("召回"); } },
  { value: "nodes", get label() { return tr("节点"); } },
  { value: "events", get label() { return tr("事件"); } },
];

const wikiOutcomeLabels = {
  get model_unconfigured() { return tr("未配置整理模型"); },
  get invalid_slug() { return tr("主题名不可用"); },
  get scoped_evidence() { return tr("同工作区的来源不足"); },
  get unsupported_scope() { return tr("仅当前会话可见，未写入 Wiki"); },
  get invalid_workspace() { return tr("工作区标识不可用"); },
  get slug_collision() { return tr("主题名与已处理页面重复"); },
  get insufficient_evidence() { return tr("剩余可用来源不足"); },
  get provider_error() { return tr("模型调用失败"); },
  get empty_output() { return tr("模型返回空内容"); },
  get evidence_rejected() { return tr("输出未通过来源校验"); },
  get evidence_changed() { return tr("来源已有变化"); },
  get page_changed() { return tr("页面已被别的操作修改"); },
  get write_error() { return tr("写入失败"); },
};

export default function MemoryObservatory({ tokenRevision, onOpenSettings, active, hub, personal, focus, onOpenSource }) {
  useT();
  const [preview, setPreview] = useState({ nodes: [], links: [] });
  const [fullSnapshot, setFullSnapshot] = useState(null);
  const [fullEpoch, setFullEpoch] = useState(0);
  const fullDirty = useRef(false);
  const [loadingFull, setLoadingFull] = useState(false);
  const [focusedDetails, setFocusedDetails] = useState(null);
  const previewInFlight = useRef(null);
  const previewSequence = useRef(0);
  const [scope, setScope] = useState("all");
  const [nodeLimit, setNodeLimit] = useState("800");
  const [machines, setMachines] = useState([]);
  const [machineFilter, setMachineFilter] = useState("");
  const [colorByMachine, setColorByMachine] = useState(false);
  const [traces, setTraces] = useState([]);
  const [events, setEvents] = useState([]);
  const [traceSelection, setTraceSelection] = useState(null);
  const [clearedTraceId, setClearedTraceId] = useState(null);
  const [selectedNode, setSelectedNode] = useState(null);
  const [contentChange, setContentChange] = useState(null);
  const [liveRuns, setLiveRuns] = useState(() => new Map());
  const [query, setQuery] = useState("");
  const [sceneSearch, setSceneSearch] = useState(null);
  const [search, setSearch] = useState("");
  const [running, setRunning] = useState(false);
  const [consolidating, setConsolidating] = useState(false);
  const [consolidationJob, setConsolidationJob] = useState(null);
  const [localWiki, setLocalWiki] = useState(null);
  const [reviewWiki, setReviewWiki] = useState(false);
  const [localWikiRevision, setLocalWikiRevision] = useState(0);
  const [jobRevision, setJobRevision] = useState(0);
  const consolidationSubmitRevision = useRef(0);
  const lastRefreshedJob = useRef(null);
  const jobActive = consolidationJob?.phase === "waiting" || consolidationJob?.phase === "running";
  const jobLabel = {
    waiting: tr("整理已排队"),
    running: tr("后台正在整理"),
    succeeded: tr("最近一次整理已完成"),
    failed: tr("后台整理未完成"),
  }[consolidationJob?.phase];
  const wikiProgress = consolidationJob?.wiki_progress;
  const legacyWikiCount = consolidationJob?.result?.distilled_wikis;
  const wikiReasons = Object.entries(wikiProgress?.reasons ?? {}).filter(([, count]) => count > 0);
  const [composerOpen, setComposerOpen] = useState(false);
  const [newContent, setNewContent] = useState("");
  const [savingNote, setSavingNote] = useState(false);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");
  const [focusNotice, setFocusNotice] = useState("");
  const [streamStatus, setStreamStatus] = useState("connecting");
  const [panel, setPanel] = useState(personal ? "scenes" : "traces");
  const [dimension, setDimension] = useState("3d");
  const starLayout = useRef(null);
  const [resetKey, setResetKey] = useState(0);
  const telemetryPane = useResizableWidth("amem-telemetry-pane-w", 330, 270, 580);
  const eventCounter = useRef(0);
  const wantsFull = nodeLimit === "0" || Boolean(machineFilter) || scope !== "all" || (panel === "nodes" && Boolean(search.trim()));
  const fullCacheKey = hub + ":" + tokenRevision + ":" + fullEpoch;
  const full = fullSnapshot?.key === fullCacheKey ? fullSnapshot.graph : null;
  const snapshot = wantsFull && full ? full : preview;

  const selectedTrace = traceSelection?.trace ?? traces.find((trace) => trace.trace_id === traceSelection?.id);
  const latestTrace = traces[0];
  const submittedTrace = sceneSearch && traces.find((trace) =>
    trace.source_agent === "observatory" && trace.query === sceneSearch.query);
  const followTrace = sceneSearch
    ? (submittedTrace?.trace_id === sceneSearch.previousId ? null : submittedTrace)
    : latestTrace;
  const retainedTrace = selectedTrace ?? (followTrace?.trace_id === clearedTraceId ? null : followTrace);
  const highlight = useMemo(() => activeHighlight(liveRuns, retainedTrace), [liveRuns, retainedTrace]);
  const pendingCount = [...liveRuns.values()].filter((run) => run.stage !== "finished").length;
  const displayPaths = [...highlight.paths.values()];
  const sharedPaths = displayPaths.filter((path) => path.pulseColors.size > 1).length;
  const hasDirectMatches = displayPaths.some((path) => path.direct);
  const hasPropagation = displayPaths.some((path) => !path.direct);
  const machineColors = useMemo(() => new Map(machines.map((machine, index) => [machine.machine_id, machinePalette[index % machinePalette.length]])), [machines]);
  const machineNames = useMemo(() => new Map(machines.map((machine) => [machine.machine_id, machine.name])), [machines]);

  const loadGraphs = useCallback((signal) => {
    const params = new URLSearchParams({ scope: "all", limit: "800" });
    if (focus?.nodeId) params.set("focus", focus.nodeId);
    const key = params.toString();
    const previous = previewInFlight.current;
    if (previous?.key === key && !previous.signal?.aborted) return previous.request;
    const sequence = ++previewSequence.current;
    const request = daemonRequest("/v1/graph/snapshot?" + key, { signal })
      .then((next) => { if (sequence === previewSequence.current && !signal?.aborted) setPreview(next); return next; })
      .finally(() => { if (previewInFlight.current?.request === request) previewInFlight.current = null; });
    previewInFlight.current = { key, signal, request };
    return request;
  }, [focus?.nodeId]);

  const invalidateFullGraph = useCallback(() => {
    fullDirty.current = false;
    setFullSnapshot(null);
    setFullEpoch((epoch) => epoch + 1);
  }, []);
  const refreshAfterMutation = useCallback(() => {
    invalidateFullGraph();
    return loadGraphs();
  }, [invalidateFullGraph, loadGraphs]);

  useEffect(() => {
    if ((!active || !wantsFull) && fullDirty.current) invalidateFullGraph();
  }, [active, wantsFull, invalidateFullGraph]);

  useEffect(() => {
    if (!active || !wantsFull || (full && !fullDirty.current)) return;
    fullDirty.current = false;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(new DOMException("Full graph timeout", "TimeoutError")), 30_000);
    setLoadingFull(true);
    daemonRequest("/v1/graph/snapshot?scope=all&limit=0", { signal: controller.signal })
      .then((graph) => { if (!controller.signal.aborted) setFullSnapshot({ key: fullCacheKey, graph }); })
      .catch((cause) => { if (cause?.name !== "AbortError") setError(cause?.message ?? tr("全量图谱加载失败")); })
      .finally(() => { if (!controller.signal.aborted || controller.signal.reason?.name === "TimeoutError") setLoadingFull(false); });
    return () => { clearTimeout(timeout); controller.abort(); };
  }, [active, wantsFull, full, fullCacheKey]);

  useEffect(() => {
    if (!selectedNode || snapshot.nodes.some((node) => node.id === selectedNode) || !active) return;
    const controller = new AbortController();
    const params = new URLSearchParams({ scope: "all", limit: "32", focus: selectedNode });
    daemonRequest("/v1/graph/snapshot?" + params, { signal: controller.signal }).then((graph) => {
      if (!controller.signal.aborted) setFocusedDetails({ id: selectedNode, graph });
    }).catch(() => {});
    return () => controller.abort();
  }, [active, selectedNode, snapshot]);

  const loadInitial = useCallback(async (signal) => {
    setLoading(true);
    setError("");
    try {
      const [, history, currentMachines] = await Promise.all([
        loadGraphs(signal),
        daemonRequest("/v1/recall/traces", { signal }),
        hub ? daemonRequest("/v1/machines", { signal }) : [],
      ]);
      setTraces((current) => {
        const merged = new Map(current.map((trace) => [trace.trace_id, trace]));
        for (const trace of history) merged.set(trace.trace_id, trace);
        return [...merged.values()].toSorted((a, b) => b.trace_id.localeCompare(a.trace_id)).slice(0, 50);
      });
      setMachines(currentMachines);
    } catch (cause) {
      if (!signal?.aborted) setError(cause.message);
    } finally {
      if (!signal?.aborted) setLoading(false);
    }
  }, [loadGraphs, hub]);

  useEffect(() => {
    if (!active) return;
    const controller = new AbortController();
    loadInitial(controller.signal);
    return () => controller.abort();
  }, [active, loadInitial, tokenRevision]);

  useEffect(() => {
    if (!focus || !active) return;
    setFocusNotice("");
    setScope("all");
    setMachineFilter("");
    if (focus.nodeId) {
      setSelectedNode(focus.nodeId);
      setPanel(personal ? "context" : "nodes");
    }
    if (focus.traceId) {
      setTraceSelection({ id: focus.traceId });
      setPanel("traces");
    }
  }, [focus, active, personal]);

  useEffect(() => {
    if (!selectedTrace || traceSelection?.trace) return;
    setTraceSelection((current) => current?.id === selectedTrace.trace_id ? { ...current, trace: selectedTrace } : current);
  }, [selectedTrace, traceSelection?.trace]);

  useEffect(() => {
    if (!active || loading || error) return;
    if (traceSelection?.id === focus?.traceId && focus?.traceId && !selectedTrace) {
      setFocusNotice(tr("该召回轨迹已超出近期历史窗口。"));
    } else if (focus?.nodeId && !snapshot.nodes.some((node) => node.id === focus.nodeId)) {
      setFocusNotice(tr("该节点未包含在当前图谱快照中。仍可在会话脉络中查看记忆。"));
    } else { setFocusNotice(""); }
  }, [focus, active, loading, error, selectedTrace, traceSelection?.id, snapshot.nodes]);

  useEffect(() => {
    if (!active) return;
    let disposed = false;
    let controller;
    let retry;
    let refresh;
    let invalidateQueued = false;
    const connect = async () => {
      controller = new AbortController();
      setStreamStatus("connecting");
      try {
        await streamDaemonEvents({
          signal: controller.signal,
          onOpen: () => setStreamStatus("live"),
          onEvent: (event) => {
            if (event.kind === "recall_desync") {
              controller.abort();
              return;
            }
            if (event.kind === "connected") {
              setLiveRuns(new Map());
              return;
            }
            const id = ++eventCounter.current;
            const now = performance.now();
            setEvents((current) => [{ ...event, local_id: id }, ...current].slice(0, 40));
            if (event.kind === "recall_progress" || event.kind === "recall_trace") {
              setLiveRuns((current) => trackRecall(current, event, now));
            }
            if (event.kind === "recall_trace") {
              const trace = event.data;
              setTraces((current) => [trace, ...current.filter((item) => item.trace_id !== trace.trace_id)].slice(0, 50));
            } else if (["memory_ingested", "memory_updated", "memory_deleted", "wiki_distilled", "wiki_updated", "wiki_deleted", "session_updated", "consolidation", "reinforce", "wiki", "sync"].includes(event.kind)) {
              clearTimeout(refresh);
              if (["memory_deleted", "wiki_deleted", "wiki_updated"].includes(event.kind)) invalidateQueued = true;
              else fullDirty.current = true;
              refresh = setTimeout(() => {
                if (invalidateQueued) {
                  invalidateQueued = false;
                  invalidateFullGraph();
                }
                loadGraphs(controller.signal).catch(() => {});
              }, 300);
            }
          },
        });
      } catch {
        if (!disposed) setStreamStatus("offline");
      }
      if (!disposed) {
        setStreamStatus("offline");
        setLiveRuns(new Map());
        retry = setTimeout(connect, 2500);
      }
    };
    connect();
    return () => { disposed = true; clearTimeout(retry); clearTimeout(refresh); controller?.abort(); };
  }, [active, loadGraphs, tokenRevision, invalidateFullGraph]);

  useEffect(() => {
    const nextExpiry = Math.min(...Array.from(liveRuns.values(), (run) => run.expiresAt ?? Infinity));
    if (!Number.isFinite(nextExpiry)) return;
    const timer = setTimeout(() => {
      const now = performance.now();
      setLiveRuns((current) => expireRecalls(current, now));
    }, Math.max(0, nextExpiry - performance.now()) + 5);
    return () => clearTimeout(timer);
  }, [liveRuns]);

  const graphData = useMemo(() => {
    const layerNodes = snapshot.nodes.filter((node) => scope === "all" || node.layer === scope);
    const sourceNodes = new Set(layerNodes.filter((node) => node.origin_machine_id === machineFilter).map((node) => node.id));
    const nearby = new Set(sourceNodes);
    if (machineFilter) {
      for (const { source, target } of snapshot.links) {
        if (sourceNodes.has(source)) nearby.add(target);
        if (sourceNodes.has(target)) nearby.add(source);
      }
    }
    const nodes = machineFilter ? layerNodes.filter((node) => nearby.has(node.id) && (!node.origin_machine_id || sourceNodes.has(node.id))) : layerNodes;
    const ids = new Set(nodes.map((node) => node.id));
    return { nodes, links: snapshot.links.filter(({ source, target }) => ids.has(source) && ids.has(target)) };
  }, [snapshot, scope, machineFilter]);
  const fullGraphWithFocus = useMemo(() => {
    if (machineFilter || focusedDetails?.id !== selectedNode || !focusedDetails) return graphData;
    const ids = new Set(graphData.nodes.map((node) => node.id));
    const extra = focusedDetails.graph.nodes.filter((node) => !ids.has(node.id) && (scope === "all" || node.layer === scope));
    if (!extra.length) return graphData;
    const nodes = [...graphData.nodes, ...extra];
    const newIds = new Set(extra.map((node) => node.id));
    for (const n of extra) ids.add(n.id);
    const links = [...graphData.links, ...focusedDetails.graph.links.filter(({ source, target }) => ids.has(source) && ids.has(target) && (newIds.has(source) || newIds.has(target)))];
    return { nodes, links };
  }, [graphData, focusedDetails, selectedNode, scope, machineFilter]);
  const displayedGraph = useMemo(() => completeGraph(fullGraphWithFocus, highlight, scope, machineFilter), [fullGraphWithFocus, highlight, scope, machineFilter]);
  const rankedNodes = useMemo(() => rankGraphNodes(fullGraphWithFocus.nodes), [fullGraphWithFocus.nodes]);
  const renderGraph = useMemo(() => selectGraphDetail(displayedGraph, highlight, selectedNode, Number(nodeLimit), rankedNodes),
    [displayedGraph, highlight, selectedNode, nodeLimit, rankedNodes]);
  const visibleNodes = useMemo(() => {
    const term = search.trim().toLowerCase();
    const results = [];
    for (const node of rankedNodes) {
      if (!term || `${node.label} ${node.id}`.toLowerCase().includes(term)) results.push(node);
      if (results.length === 50) break;
    }
    return results;
  }, [rankedNodes, search]);
  const inspectedNode = displayedGraph.nodes.find((node) => node.id === selectedNode);
  const showingContext = panel === "context";
  const showingDetails = panel !== "scenes" && !showingContext;
  const chooseNode = (node) => {
    setSelectedNode(node?.id ?? null);
    if (personal && node) setPanel("context");
    else if (personal && showingContext) setPanel("scenes");
  };
  const onContentChange = (change) => {
    setContentChange(change);
    setSceneSearch(null);
    if (change.deleting && (inspectedNode?.id === `memory:${change.id}` || inspectedNode?.slug === change.id)) chooseNode(null);
    refreshAfterMutation();
  };

  const selectTrace = (trace) => {
    setTraceSelection({ id: trace.trace_id, trace });
    setPanel("traces");
  };

  const clearHighlight = () => {
    setClearedTraceId(followTrace?.trace_id ?? null);
    setTraceSelection(null);
    setLiveRuns((current) => new Map([...current].filter(([, run]) => run.stage !== "finished")));
  };

  const runRecall = async (event) => {
    event.preventDefault();
    const term = query.trim();
    if (!term || running) return;
    setRunning(true);
    setError("");
    setTraceSelection(null);
    setPanel(personal ? "scenes" : "traces");
    if (personal) setSelectedNode(null);
    const previousId = traces.find((trace) => trace.source_agent === "observatory" && trace.query === term)?.trace_id ?? null;
    if (personal) setSceneSearch({ query: term, previousId });
    try {
      const result = await daemonRequest("/v1/recall", { method: "POST", body: {
        query: term, source_agent: "observatory", top_k: 8, include_session_excerpt: personal, deep_search: personal,
      } });
      if (personal) setSceneSearch({ query: term, previousId, result });
    } catch (cause) {
      if (personal) setSceneSearch({ query: term, previousId, failed: true });
      else setError(cause.message);
    } finally {
      setRunning(false);
    }
  };

  useEffect(() => {
    if (!hub || !active) return;
    let retry;
    let waiting = false;
    const startedAt = consolidationSubmitRevision.current;
    const controller = new AbortController();
    const poll = async () => {
      if (controller.signal.aborted || startedAt !== consolidationSubmitRevision.current) return;
      if (document.hidden) { retry = setTimeout(poll, 3000); return; }
      try {
        const job = await daemonRequest("/v1/consolidation/jobs", {
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(8000)]),
        });
        if (controller.signal.aborted || startedAt !== consolidationSubmitRevision.current) return;
        if (waiting && !job) {
          setError(tr("服务器上的整理任务记录已不可用。请刷新确认，不要重复提交。"));
        }
        setConsolidationJob(job);
        const nextWaiting = job?.phase === "waiting" || job?.phase === "running";
        if (job?.phase === "succeeded" && job.id !== lastRefreshedJob.current) {
          lastRefreshedJob.current = job.id;
          refreshAfterMutation().catch(() => {});
        }
        waiting = nextWaiting;
        if (nextWaiting) retry = setTimeout(poll, 3000);
      } catch (cause) {
        if (controller.signal.aborted) return;
        if (waiting) retry = setTimeout(poll, 5000);
      }
    };
    poll();
    return () => { controller.abort(); clearTimeout(retry); };
  }, [hub, active, tokenRevision, jobRevision, refreshAfterMutation]);

  useEffect(() => {
    if (!active || !personal) return;
    const controller = new AbortController();
    let timer;
    let wasRunning = localWikiRevision > 0;
    async function poll() {
      try {
        const status = await daemonRequest(localWikiEndpoint, { signal: controller.signal });
        if (controller.signal.aborted) return;
        setLocalWiki(status);
        if (status.job?.running) {
          wasRunning = true;
          timer = setTimeout(poll, 1400);
        } else if (wasRunning && status.job?.outcome) {
          await refreshAfterMutation();
        }
      } catch (cause) {
        if (!controller.signal.aborted) setError(cause.message);
      }
    }
    poll();
    return () => { controller.abort(); clearTimeout(timer); };
  }, [active, personal, localWikiRevision, refreshAfterMutation]);

  const consolidate = async (budget) => {
    if (consolidating || jobActive) return;
    setConsolidating(true);
    setError("");
    try {
      if (hub) {
        consolidationSubmitRevision.current += 1;
        try {
          const job = await daemonRequest("/v1/consolidation/jobs", {
            method: "POST", body: { compact: true, distill: true },
            signal: AbortSignal.timeout(8000),
          });
          setConsolidationJob(job);
        } catch (cause) {
          setError(cause?.name === "TimeoutError"
            ? tr("提交结果未知，正在重新查询任务状态，请勿重复提交。")
            : (cause?.message ?? tr("后台整理任务提交失败")));
        } finally {
          setJobRevision((revision) => revision + 1);
        }
        return;
      }
      if (personal) {
        await daemonRequest(localWikiEndpoint, { method: "POST",
          body: { confirm_all: true, max_input_tokens_budget: budget } });
        setReviewWiki(false);
        setLocalWikiRevision((revision) => revision + 1);
        return;
      }
      try {
        await daemonRequest("/v1/consolidate", {
          method: "POST",
          body: { compact: true, distill: true },
          signal: AbortSignal.timeout(180_000),
        });
      } catch (cause) {
        setError(cause?.name === "TimeoutError"
          ? tr("等待整理结果超时，服务端可能仍在处理。请先刷新查看结果，不要重复提交。")
          : (cause?.message ?? tr("整理记忆失败")));
        return;
      }
      try {
        await refreshAfterMutation();
      } catch {
        setError(tr("整理已完成，但页面数据刷新失败。请刷新页面查看结果。"));
      }
    } catch (cause) {
      setError(cause.message || tr("整理记忆失败"));
    } finally {
      setConsolidating(false);
    }
  };

  const quickRemember = async (event) => {
    event.preventDefault();
    if (!newContent.trim()) return;
    setSavingNote(true);
    setError("");
    try {
      await daemonRequest("/v1/remember", {
        method: "POST",
        body: {
          content: newContent.trim(),
          scope: "global",
          source_agent: "observatory-ui",
          importance: 0.8,
        },
      });
      setNewContent("");
      setComposerOpen(false);
      await refreshAfterMutation();
    } catch (cause) {
      setError(cause.message);
    } finally {
      setSavingNote(false);
    }
  };

  return (
    <section className="observatory">
      <header className="observatory-heading"><div><h1>{tr("记忆观测台")}</h1><p>{hub ? tr("全库整理在后台逐主题生成 Wiki，会消耗模型额度。") : tr("在三维星图中观察 Agent 的实时召回通路。")}</p></div>
        <div className="observatory-actions">
          {!personal && <span className="stream-indicator"><i className={`status-dot ${streamStatus === "live" ? "ready" : streamStatus}`} />{streamStatus === "live" ? tr("实时连接") : streamStatus === "connecting" ? tr("连接中") : tr("等待重连")}</span>}
          <button className="secondary-button" onClick={() => setComposerOpen((open) => !open)}>{tr("+ 记一条")}</button>
          <span className="action-tooltip">
            <button className="secondary-button" type="button" onClick={() => personal ? setReviewWiki(true) : consolidate()}
              disabled={consolidating || jobActive || localWiki?.busy || reviewWiki}
              aria-describedby="observatory-wiki-tip"><Sparkles size={15} />{consolidating || jobActive || localWiki?.job?.running ? tr("整理中…") : hub ? tr("全库整理") : tr("整理记忆")}</button>
            <span className="action-tooltip-text" id="observatory-wiki-tip" role="tooltip">
              {tr(hub ? "后台处理全库符合条件的 Wiki 主题，会使用模型额度" : "Organizes related memories and writes or updates Wiki pages.")}
            </span>
          </span>
        </div>
      </header>
      {personal && graphData.nodes.some((node) => node.id.startsWith("local:")) &&
        <p className="focus-notice">{tr("Showing locally indexed projects and conversations. Select a star to open its source.")}</p>}
      {reviewWiki && <ModelTaskReview endpoint={localWikiEndpoint} options={{}} showSessions={false}
        busy={consolidating} onStart={consolidate} onCancel={() => setReviewWiki(false)} startLabel={tr("整理记忆")} />}
      {localWiki?.job && <div className="focus-notice" role="status">
        <strong>{localWiki.job.running ? tr("整理中…")
          : localWiki.job.outcome === "budget_paused" ? tr("Input token budget reached.")
          : localWiki.job.outcome === "failed" ? tr("整理记忆失败") : tr("Wiki 本轮写入 {0} 页。", [localWiki.job.completed])}</strong>
        <ModelUsage usage={localWiki.job.usage} />
      </div>}
      {error && <div className="error-banner" role="alert"><span>{error}</span><button onClick={() => loadInitial()}>{tr("重试")}</button>{onOpenSettings && <button onClick={onOpenSettings}>{tr("连接设置")}</button>}</div>}
      {jobLabel && (
        <div className="focus-notice" role="status">
          <strong>{jobLabel}</strong>
          {wikiProgress ? (
            <>
              <div>{wikiProgress.total > 0
                ? tr("Wiki 主题 {0} / {1} · 写入 {2} 页 · 跳过 {3} · 失败 {4}", [wikiProgress.processed, wikiProgress.total, wikiProgress.written, wikiProgress.skipped, wikiProgress.failed])
                : jobActive ? tr("正在准备 Wiki 主题…") : tr("本轮没有符合条件的 Wiki 主题。")}</div>
              {wikiProgress.total > 0 && jobActive && (
                <progress aria-label={tr("Wiki 整理进度")} max={wikiProgress.total} value={wikiProgress.processed} style={{ width: "min(100%, 20rem)" }} />
              )}
              {wikiReasons.length > 0 && (
                <div>{wikiReasons.map(([code, count]) => `${wikiOutcomeLabels[code] ?? tr("其他原因")} ${count}`).join(" · ")}</div>
              )}
            </>
          ) : typeof legacyWikiCount === "number" ? <div>{tr("Wiki 本轮写入 {0} 页。", [legacyWikiCount])}</div>
            : jobActive ? <div>{tr("正在处理记忆并准备 Wiki 主题，可以关闭页面。")}</div> : null}
        </div>
      )}
      {focusNotice && <p className="focus-notice" role="status">{focusNotice}</p>}
      {composerOpen && (
        <form onSubmit={quickRemember} className="quick-memory-form">
          <input autoFocus aria-label={tr("Memory note")} value={newContent} onChange={(e) => setNewContent(e.target.value)}
            placeholder={tr("What should Amem remember?")} required />
          <button className="primary-button" type="submit" disabled={savingNote || !newContent.trim()}>{savingNote ? tr("保存中…") : tr("Save note")}</button>
          <button className="text-button" type="button" onClick={() => setComposerOpen(false)}>{tr("取消")}</button>
        </form>
      )}
      <div className="observatory-grid" data-resizing={telemetryPane.resizing ? "true" : undefined} style={{ "--telemetry-width": `${telemetryPane.width}px` }}>
        <div className="graph-card">
          <div className="graph-toolbar">
            <div className="graph-toolbar-group">
              <OptionMenu icon={Layers2} label={tr("图谱范围")} value={scope} options={scopeOptions} onChange={(value) => {
                setScope(value); setSelectedNode(null); setResetKey((current) => current + 1);
              }} />
              <OptionMenu label={tr("节点规模")} value={nodeLimit} options={limitOptions} onChange={(value) => {
                setNodeLimit(value); setSelectedNode(null); setResetKey((current) => current + 1);
              }} />
              {hub && <>
                <OptionMenu label={tr("来源机器")} value={machineFilter} options={[{ value: "", label: tr("所有机器") }, ...machines.map((machine) => ({ value: machine.machine_id, label: machine.name }))]} onChange={(value) => {
                  setMachineFilter(value); setSelectedNode(null); setResetKey((current) => current + 1);
                }} />
                <label className="check-label"><input type="checkbox" checked={colorByMachine} onChange={(event) => setColorByMachine(event.target.checked)} />{tr("按机器着色")}</label>
              </>}
            </div>
            <div className="graph-toolbar-group"><SegmentedControl label={tr("图谱维度")} value={dimension}
              items={dimensions} onChange={setDimension} /><button className="icon-button" title={tr("重置视图")} aria-label={tr("重置视图")} onClick={() => setResetKey((value) => value + 1)}><Crosshair size={18} /></button></div>
          </div>
          <div className="graph-stage" data-dimension={dimension}>
            <div className="layer-legend">
              {colorByMachine && machines.length ? machines.map((machine) => <span key={machine.machine_id}><i style={{ background: machineColors.get(machine.machine_id) }} />{machine.name}</span>) : <>{["memory", "cue", "wiki"].map((kind) => <span key={kind}><i className={'star-key ' + kind} aria-hidden="true"
                style={{ "--star-tint": starTints[kind] }}><b /></i>{kind === "wiki" ? "Wiki" : tr(kind === "memory" ? "记忆" : "关键词")}</span>)}</>}
              {retainedTrace && <><span><i className="legend-dot seed" />{tr("种子")}</span>{hasPropagation && <span><i className="legend-dot active" />{tr("传播主线")}</span>}{hasDirectMatches && <span><i className="legend-dot direct-match" />{tr("关键词直达")}</span>}<span><i className="legend-dot hit" />{tr("命中")}</span></>}
            </div>
            {active && <Suspense fallback={<div className="graph-loading">{tr(dimension === "2d" ? "Loading 2D view…" : "正在载入三维视图…")}</div>}>
              {dimension === "2d"
                ? <NetworkMap data={renderGraph} highlight={highlight} selected={inspectedNode} onSelect={chooseNode} resetKey={resetKey} layoutRef={starLayout} colorByMachine={colorByMachine} machineColors={machineColors} />
                : <MemoryGraph active={active} data={renderGraph} highlight={highlight} selectedNode={inspectedNode} onNodeSelect={chooseNode} resetKey={resetKey} layoutRef={starLayout} colorByMachine={colorByMachine} machineColors={machineColors} onUse2D={() => setDimension("2d")} />}
            </Suspense>}
            {loading && !displayedGraph.nodes.length ? <div className="graph-loading">{tr("正在读取记忆图谱…")}</div> : !displayedGraph.nodes.length && <div className="empty-graph"><Network size={31} strokeWidth={1.25} /><strong>{error ? tr("暂时无法读取图谱") : tr("这里还没有节点")}</strong><span>{error ? tr("检查连接后重试。") : tr("写入记忆或切换筛选范围后查看。")}</span></div>}
            <span className="graph-count" title={wantsFull && !full ? tr("全量图谱尚未载入") : !wantsFull ? tr("当前为预览，未统计全部节点") : undefined}>{!wantsFull || !full ? tr("预览 · ") : ""}{tr("{0}{1} 个节点", [renderGraph.nodes.length, renderGraph.nodes.length < displayedGraph.nodes.length ? " / " + displayedGraph.nodes.length : ""])}</span>
          </div>
          <div className="recall-status-bar">
            <span className="recall-count" role="status" data-active-requests={pendingCount} data-shared-paths={sharedPaths} data-retained-trace={retainedTrace?.trace_id}>
              <Activity size={16} />
              {pendingCount ? tr("{0} 个召回进行中", [pendingCount]) : retainedTrace
                ? `${selectedTrace ? tr("历史通路") : tr("已保留通路")} · ${retainedTrace.query}`
                : streamStatus === "live" ? tr("等待 Agent 触发召回") : tr("等待实时连接")}
              {pendingCount > 0 && retainedTrace && <small>{tr("保留 · {0}", [retainedTrace.query])}</small>}
              {!!sharedPaths && <small>{tr("{0} 条通路被多个请求共同点亮", [sharedPaths])}</small>}
            </span>
            {selectedTrace ? <button className="text-button" onClick={() => setTraceSelection(null)}>{tr("返回实时")}</button> : retainedTrace
              ? <button className="text-button" onClick={clearHighlight}>{tr("清除高亮")}</button>
              : <span className="orbit-hint">{tr(dimension === "3d"
                ? "拖动节点牵引 · 空白环绕 · 滚轮缩放 · 双击复位"
                : "拖动节点移动 · 空白平移 · 滚轮缩放 · 双击复位")}</span>}
          </div>
        </div>
        <aside className="telemetry-panel">
          <ResizeHandle side="right" width={telemetryPane.width} minWidth={telemetryPane.minWidth} maxWidth={telemetryPane.maxWidth} onChange={telemetryPane.setWidth} onReset={telemetryPane.reset} onResizingChange={telemetryPane.setResizing} label={tr("拖动调整观测面板宽度")} />
          <form className="recall-form" onSubmit={runRecall}>
            <header><label htmlFor="recall-query">{tr(personal ? "Find memories" : "试一次召回")}</label>
              {personal && <button type="button" className="text-button graph-detail-toggle" onClick={() => setPanel(showingDetails ? "scenes" : "nodes")}>
                <Settings2 size={14} />{tr(showingDetails ? "Search results" : "Graph details")}</button>}
            </header>
            <div><div className="recall-query-field">
              {personal && <Search size={15} aria-hidden="true" />}
              <input type="search" id="recall-query" value={query} placeholder={tr(personal ? "Keyword or project name" : "想查找什么记忆？")}
                onChange={(event) => setQuery(event.target.value)} />
            </div>
              <button className="primary-button" disabled={running || !query.trim()}>{tr(personal ? "Search" : running ? "召回中…" : "召回")}</button></div>
          </form>
          {contentChange && <ContentNotice key={`${contentChange.id}:${contentChange.deleting}`} change={contentChange} onRestore={onContentChange} onDismiss={() => setContentChange(null)} />}
          {showingDetails && <SegmentedControl className="panel-tabs" label={tr("观测面板")} value={panel} items={telemetryTabs} onChange={setPanel} />}
          {showingDetails && (inspectedNode?.live_only ? <div className="node-inspector"><div className="sidebar-title"><b>{inspectedNode.node_type === "memory" ? memoryLabel(inspectedNode.label) : inspectedNode.label}</b><button className="icon-button" aria-label={tr("关闭节点详情")} onClick={() => setSelectedNode(null)}>×</button></div></div> :
            inspectedNode && <NodeInspector key={inspectedNode.id} node={inspectedNode} onClose={() => setSelectedNode(null)} onMutated={refreshAfterMutation} onContentChange={onContentChange} onOpenSource={onOpenSource} machineName={machineNames.get(inspectedNode.origin_machine_id)} />)}
          <div className="telemetry-content panel-content-enter" key={panel}>
            {panel === "scenes" && <RecallScenes request={sceneSearch} running={running} failed={sceneSearch?.failed} onOpenSource={onOpenSource} onContentChange={onContentChange} />}
            {showingContext && inspectedNode && <StarContext key={inspectedNode.id} node={inspectedNode} graph={displayedGraph}
              onClose={() => chooseNode(null)} onOpenSource={onOpenSource} onContentChange={onContentChange} />}
            {panel === "nodes" && <><label className="session-search"><Search size={16} /><input aria-label={tr("查找图谱节点")} placeholder={tr("查找节点")} value={search} onChange={(event) => setSearch(event.target.value)} /></label>
              <div className="node-list">{visibleNodes.map((node) => <button aria-current={inspectedNode?.id === node.id ? "true" : undefined} key={node.id} onClick={() => chooseNode(node)}><i className={`legend-dot ${node.node_type}`} /><span>{node.node_type === "memory" ? memoryLabel(node.label) : node.label}</span><small>{labels[node.node_type]}</small></button>)}</div>
              {wantsFull && !full && loadingFull && <div className="panel-empty">{tr("正在加载全量图谱以查找节点…")}</div>}
              {!visibleNodes.length && (!wantsFull || full || !loadingFull) && <div className="panel-empty">{tr("没有匹配的节点。")}</div>}</>}
            {panel === "traces" && <div className="trace-view">
              {!!liveRuns.size && <div className="live-runs" aria-label={tr("实时召回")}>
                {[...liveRuns.values()].reverse().slice(0, 8).map((run) => <div className="live-run" key={run.trace_id}>
                  <i className="legend-dot" style={{ background: run.color }} />
                  <div><strong>{run.source_agent}</strong><small title={run.query}>{run.query}</small></div>
                  <span>{run.stage === "finished" ? tr("已返回 · {0} 个命中", [run.memory_hits.length + run.wiki_hits.length]) : stages[run.stage]}</span>
                </div>)}
              </div>}
              {retainedTrace && <div className="trace-detail"><div className="sidebar-title"><h2>{retainedTrace.query}</h2></div>
                <p>{tr("{0} 个种子 · {1} 跳 · {2} ms", [retainedTrace.seeds.length, retainedTrace.waves.length, retainedTrace.latency_ms])}</p>
                {[...retainedTrace.memory_hits, ...retainedTrace.wiki_hits].map((hit) => {
                  const id = hit.memory_id ? `memory:${hit.memory_id}` : `wiki:${hit.wiki_id}`;
                  const node = displayedGraph.nodes.find((item) => item.id === id);
                  const change = retainedTrace.rerank.find((entry) => entry.node_id === id || entry.node_id === (hit.memory_id ?? hit.wiki_id));
                  const title = hit.memory_id ? memoryLabel(hit.compact_line) : hit.title ?? hit.compact_summary;
                  return <div className="trace-hit" key={id}>{node ? <button onClick={() => chooseNode(node)}>{title}</button> : <span>{title}<small>{tr("当前图谱范围外")}</small></span>}{change && <small>{tr("排名 {0} → {1}", [change.before_rank, change.after_rank])}</small>}</div>;
                })}
              </div>}
              {!!traces.length && <h2 className="recall-history-label">{tr("历史召回")}</h2>}
              {traces.map((trace) => <button className="trace-item" aria-current={trace.trace_id === retainedTrace?.trace_id ? "true" : undefined} key={trace.trace_id} onClick={() => selectTrace(trace)}><strong>{trace.query}</strong><small>{trace.source_agent} · {timeLabel(trace.created_at)} · {tr("{0} 个命中", [trace.memory_hits.length + trace.wiki_hits.length])}</small></button>)}
              {!traces.length && !liveRuns.size && <div className="panel-empty"><Activity size={19} />{tr("Agent 触发召回时会自动出现在这里。")}</div>}
            </div>}
            {panel === "events" && <div className="event-stream">{events.map((event) => <div className="event-row" key={event.local_id}><strong>{event.kind}</strong><time>{timeLabel(event.created_at)}</time><code>{JSON.stringify(event.data).slice(0, 180)}</code></div>)}{!events.length && <p className="panel-empty">{tr("等待实时事件。")}</p>}</div>}
          </div>
        </aside>
      </div>
    </section>
  );
}
