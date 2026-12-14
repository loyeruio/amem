import { currentLanguage, tr, useT } from "../i18n/index.js";
import { lazy, Suspense, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Activity, Box, Crosshair, Layers2, Network, Search, Settings2, Sparkles, X } from "../icons.js";
import { daemonRequest, streamDaemonEvents } from "../api.js";
import NodeInspector from "./NodeInspector.jsx";
import { ContentNotice } from "./ContentActions.jsx";
import RecallScenes, { StarContext } from "./RecallScenes.jsx";
import { harnessStyle } from "./starmapPaths.js";
import ObservatoryDock from "./ObservatoryDock.jsx";
import "./profileStudio.css";
import "./memoryObservatory.css";
import OptionMenu from "./OptionMenu.jsx";
import SegmentedControl from "./SegmentedControl.jsx";
import { activeHighlight, completeGraph, expireRecalls, trackRecall } from "./liveRecall.js";
import { memoryLabel } from "./memoryText.js";
import { rankGraphNodes, selectGraphDetail } from "./graphDetail.js";
import ModelTaskReview, { ModelUsage } from "./ModelTaskReview.jsx";

const localWikiEndpoint = "/v1/personal/wiki-organization";

const MemoryGraph = lazy(() => import("./MemoryGraph.jsx"));
const NetworkMap = lazy(() => import("./NetworkMap.jsx"));
const internalOrigins = new Set(["mcp", "observatory", "observatory-ui", "pi-observatory"]);
const machinePalette = ["#65d9af", "#c4a8ff", "#85c9ff", "#e9aebf", "#f4d784", "#7de1e7"];
const labels = { get cue() { return tr("关键词"); }, get memory() { return tr("记忆"); }, wiki: "Wiki" };
const scopeOptions = [{ value: "all", get label() { return tr("所有层"); } }, { value: "hippocampus", get label() { return tr("海马体"); } }, { value: "neocortex", get label() { return tr("Wiki 皮层"); } }];
const limitOptions = [{ value: "800", get label() { return tr("流畅 800"); } }, { value: "400", get label() { return tr("精简 400"); } }, { value: "1200", get label() { return tr("详细 1200"); } }, { value: "0", get label() { return tr("全量（较慢）"); } }];
const timeLabel = (timestamp) => new Date(timestamp * 1000).toLocaleTimeString(currentLanguage(), { hour12: false });

const stages = { get started() { return tr("正在检索"); }, get seeds() { return tr("召回种子"); }, get wave() { return tr("通路扩散"); }, get ranking() { return tr("正在精排"); }, get finished() { return tr("已返回"); } };
const dimensions = [
  { value: "3d", label: "3D", icon: Box },
  { value: "2d", label: "2D", icon: Network },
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
  const [latestLiveTrace, setLatestLiveTrace] = useState(null);
  const [clearedTraceId, setClearedTraceId] = useState(null);
  const [selectedNode, setSelectedNode] = useState(null);
  const [contentChange, setContentChange] = useState(null);
  const [liveRuns, setLiveRuns] = useState(() => new Map());
  const [query, setQuery] = useState("");
  const [sceneSearch, setSceneSearch] = useState(null);
  const [search, setSearch] = useState("");
  const [running, setRunning] = useState(false);
  const [consolidating, setConsolidating] = useState(false);
  const organizationTip = useId();
  const [consolidationJob, setConsolidationJob] = useState(null);
  const [localWiki, setLocalWiki] = useState(null);
  const [reviewWiki, setReviewWiki] = useState(false);
  const [reviewWikiError, setReviewWikiError] = useState("");
  const reviewWikiTrigger = useRef(null);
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
  const localWikiJob = localWiki?.job;
  const wikiProgress = localWikiJob?.wiki_progress ?? consolidationJob?.wiki_progress;
  const organizing = consolidating || jobActive || Boolean(localWikiJob?.running);
  const organizedPercent = wikiProgress?.total > 0
    ? Math.min(100, Math.round(100 * wikiProgress.processed / wikiProgress.total)) : null;
  const organizationStatus = localWikiJob?.running ? tr("整理中…")
    : localWikiJob?.outcome === "budget_paused" ? tr("Input token budget reached.")
    : localWikiJob?.outcome === "failed" ? tr("整理记忆失败")
    : localWikiJob?.outcome === "completed" ? tr("Wiki 本轮写入 {0} 页。", [localWikiJob.completed])
    : jobLabel || (organizing ? tr("整理中…") : null);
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
  const [drawerOpen, setDrawerOpen] = useState(false);
  const drawerOpenRef = useRef(false);
  drawerOpenRef.current = drawerOpen;
  const searchInput = useRef(null);
  const [legend, setLegend] = useState(null);
  const [legendPreview, setLegendPreview] = useState(null);
  const [dimension, setDimension] = useState("3d");
  const [zoomHost, setZoomHost] = useState(null);
  const starLayout = useRef(null);
  const [resetKey, setResetKey] = useState(0);
  const eventCounter = useRef(0);
  const bounded = Boolean(preview.bounded);
  const nodeQuery = panel === "nodes" ? search.trim() : "";
  const wantsFull = nodeLimit === "0" || nodeLimit === "1200" || Boolean(machineFilter) || scope !== "all" || Boolean(nodeQuery);
  // Small libraries still filter a single cached graph. Large ones ask the store
  // for matching nodes, including those outside the initial preview.
  const pageParams = new URLSearchParams({ scope: bounded ? scope : "all", limit: bounded ? (nodeLimit === "0" ? "1200" : nodeLimit) : "0" });
  if (bounded && machineFilter) pageParams.set("machine", machineFilter);
  if (bounded && nodeQuery) pageParams.set("q", nodeQuery);
  if (bounded && !nodeQuery && focus?.nodeId) pageParams.set("focus", focus.nodeId);
  const pageKey = pageParams.toString();
  const fullCacheKey = [hub, tokenRevision, fullEpoch, pageKey].join(":");
  const full = fullSnapshot?.key === fullCacheKey ? fullSnapshot.graph : null;
  const snapshot = wantsFull && full ? full : preview;

  const selectedTrace = traceSelection?.trace ?? traces.find((trace) => trace.trace_id === traceSelection?.id);
  const latestTrace = traces[0];
  const submittedTrace = sceneSearch && traces.find((trace) =>
    trace.source_agent === "observatory" && trace.query === sceneSearch.query);
  const followTrace = sceneSearch
    ? (submittedTrace?.trace_id === sceneSearch.previousId ? null : submittedTrace)
    : latestLiveTrace;
  const retainedTrace = selectedTrace ?? (followTrace?.trace_id === clearedTraceId ? null : followTrace);
  const highlight = useMemo(() => activeHighlight(liveRuns, retainedTrace), [liveRuns, retainedTrace]);
  const pendingCount = [...liveRuns.values()].filter((run) => run.stage !== "finished").length;
  const displayPaths = [...highlight.paths.values()];
  const sharedPaths = displayPaths.filter((path) => path.pulseColors.size > 1).length;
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
    if (!active || !wantsFull || (full && !fullDirty.current)) {
      setLoadingFull(false);
      return;
    }
    fullDirty.current = false;
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(new DOMException("Full graph timeout", "TimeoutError")), 30_000);
    setLoadingFull(true);
    const timer = setTimeout(() => daemonRequest("/v1/graph/snapshot?" + pageKey, { signal: controller.signal })
      .then((graph) => { if (!controller.signal.aborted) setFullSnapshot({ key: fullCacheKey, graph }); })
      .catch((cause) => { if (cause?.name !== "AbortError") setError(cause?.message ?? tr("图谱加载失败")); })
      .finally(() => { if (!controller.signal.aborted || controller.signal.reason?.name === "TimeoutError") setLoadingFull(false); }), pageKey.includes("&q=") ? 220 : 0);
    return () => { clearTimeout(timer); clearTimeout(timeout); controller.abort(); };
  }, [active, wantsFull, full, fullCacheKey, pageKey]);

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
      setPanel("context");
      setDrawerOpen(true);
    }
    if (focus.traceId) {
      setTraceSelection({ id: focus.traceId });
      setPanel("traces");
      setDrawerOpen(true);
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
              setLatestLiveTrace(trace);
              setTraces((current) => [trace, ...current.filter((item) => item.trace_id !== trace.trace_id)].slice(0, 50));
              if (trace.source_agent !== "observatory" && !drawerOpenRef.current
                  && (trace.memory_hits.length || trace.wiki_hits.length)) {
                setTraceSelection(null);
                setSceneSearch(null);
                setPanel("traces");
                setDrawerOpen(true);
              }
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
    if (scope === "all" && !machineFilter) return snapshot;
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
  const needsRanking = panel === "nodes" || (nodeLimit !== "0" && displayedGraph.nodes.length > Number(nodeLimit));
  const rankedNodes = useMemo(() => needsRanking ? rankGraphNodes(fullGraphWithFocus.nodes) : null,
    [fullGraphWithFocus.nodes, needsRanking]);
  const renderGraph = useMemo(() => selectGraphDetail(displayedGraph, highlight, selectedNode, Number(nodeLimit), rankedNodes),
    [displayedGraph, highlight, selectedNode, nodeLimit, rankedNodes]);
  const visibleNodes = useMemo(() => {
    if (panel !== "nodes" || !rankedNodes) return [];
    const term = search.trim().toLowerCase();
    const results = [];
    for (const node of rankedNodes) {
      if (!term && node.browse_keyword === false) continue;
      if (!term || `${node.label} ${node.id}`.toLowerCase().includes(term)) results.push(node);
      if (results.length === 50) break;
    }
    return results;
  }, [panel, rankedNodes, search]);
  const harnesses = useMemo(() => {
    const styles = new Map();
    const seen = new Set();
    for (const node of renderGraph.nodes) {
      if (!node.source_agent || seen.has(node.source_agent)) continue;
      seen.add(node.source_agent);
      const origin = harnessStyle(node.source_agent);
      if (origin && !internalOrigins.has(origin.id)) styles.set(origin.id, origin);
    }
    return [...styles.values()].sort((a, b) => a.label.localeCompare(b.label));
  }, [renderGraph.nodes]);
  const activeLegend = legendPreview ?? legend;
  const lens = useMemo(() => {
    if (!activeLegend) return null;
    const { kind, value } = activeLegend;
    const ids = new Set();
    for (const node of renderGraph.nodes) {
      const origin = kind === "type" ? node.node_type : kind === "machine" ? node.origin_machine_id : harnessStyle(node.source_agent)?.id;
      if (origin === value) ids.add(node.id);
    }
    return { ids };
  }, [activeLegend, renderGraph.nodes]);
  const inspectedNode = displayedGraph.nodes.find((node) => node.id === selectedNode);
  const showingContext = panel === "context";
  const showingDetails = panel !== "scenes" && !showingContext;
  const closeDrawer = useCallback((restoreFocus = false) => {
    setDrawerOpen(false);
    setSelectedNode(null);
    if (restoreFocus) searchInput.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    if (!active) setLegendPreview(null);
    if (legend?.kind === "machine" && !colorByMachine) setLegend(null);
    if (legend?.kind === "harness" && !loading && !loadingFull && !harnesses.some(({ id }) => id === legend.value)) setLegend(null);
  }, [active, colorByMachine, harnesses, legend, loading, loadingFull]);

  useEffect(() => {
    if (!active || (!drawerOpen && !legend)) return;
    const escape = (event) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || event.repeat) return;
      // A menu or modal owns Escape until it closes, even if rendered through a portal.
      if (event.target.closest?.('[role="dialog"], [role="alertdialog"], [role="menu"]') ||
        document.querySelector('[aria-modal="true"], [role="menu"][data-state="open"]')) return;
      if (event.target.matches?.('input[type="search"]') && event.target.value) return;
      if (drawerOpen) closeDrawer(true);
      else {
        setLegend(null);
        setLegendPreview(null);
      }
    };
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [active, drawerOpen, legend, closeDrawer]);
  const chooseNode = (node) => {
    if (!node) {
      if (drawerOpen) closeDrawer();
      return;
    }
    setSelectedNode(node.id);
    setPanel("context");
    setDrawerOpen(true);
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
    setDrawerOpen(true);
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
    setSelectedNode(null);
    setDrawerOpen(true);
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
    if (organizing || localWiki?.busy) return;
    setConsolidating(true);
    setError("");
    setReviewWikiError("");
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
        setLocalWiki({ busy: true, job: { running: true } });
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
      const message = cause.message || tr("整理记忆失败");
      if (personal) setReviewWikiError(message);
      else setError(message);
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

  const recallHits = retainedTrace ? retainedTrace.memory_hits.length + retainedTrace.wiki_hits.length : 0;
  const status = pendingCount ? tr("{0} 个召回进行中", [pendingCount]) : retainedTrace
    ? tr("已召回 · {0} 项", [recallHits])
    : streamStatus === "live" ? tr("等待 Agent 触发召回") : tr("等待实时连接");
  const statusDetail = retainedTrace ? tr("召回 · {0}", [retainedTrace.query]) : status;
  const drawerTitle = showingContext ? tr("节点详情") : panel === "scenes" ? tr("Search results") : tr(telemetryTabs.find((item) => item.value === panel)?.label);
  const showActivity = () => {
    setSelectedNode(null);
    const trace = retainedTrace ?? latestTrace;
    if (trace) selectTrace(trace);
    else { setPanel("traces"); setDrawerOpen(true); }
  };
  const resetView = () => setResetKey((value) => value + 1);

  return (
    <section className="observatory observatory-immersive" aria-label={tr("记忆观测台")}>
      <div className="graph-stage obs-sky" data-dimension={dimension} data-legend={activeLegend?.key}>
        {!bounded && nodeLimit === "0" && loadingFull && <div className="obs-graph-progress" role="status">
          <span className="obs-loading-spinner" aria-hidden="true" />
          <span>{tr("正在读取全量图谱…")}</span>
        </div>}
        {active && <Suspense fallback={<div className="graph-loading">{tr(dimension === "2d" ? "Loading 2D view…" : "正在载入三维视图…")}</div>}>
          {dimension === "2d"
            ? <NetworkMap data={renderGraph} highlight={highlight} lens={lens} selected={inspectedNode} onSelect={chooseNode} resetKey={resetKey} layoutRef={starLayout} zoomHost={zoomHost} colorByMachine={colorByMachine} machineColors={machineColors} />
            : <MemoryGraph active={active} data={renderGraph} highlight={highlight} lens={lens} selectedNode={inspectedNode} onNodeSelect={chooseNode} resetKey={resetKey} layoutRef={starLayout} colorByMachine={colorByMachine} machineColors={machineColors} onUse2D={() => setDimension("2d")} />}
        </Suspense>}
        {loading && !displayedGraph.nodes.length ? <div className="graph-loading">{tr("正在读取记忆图谱…")}</div> : !displayedGraph.nodes.length && <div className="empty-graph">
          <Network size={28} /><strong>{error ? tr("暂时无法读取图谱") : tr("这里还没有节点")}</strong><span>{error ? tr("检查连接后重试。") : tr("写入记忆或切换筛选范围后查看。")}</span>
        </div>}
      </div>

      {active && reviewWiki && <ModelTaskReview endpoint={localWikiEndpoint} options={{}} showSessions={false}
        dialogTrigger={reviewWikiTrigger} title={tr("整理记忆")} startLabel={tr("Start task")}
        help={{
          label: tr("About organizing memories"),
          text: tr("The language model groups related memories and writes or updates Wiki pages. Use this when you want to turn existing notes into material you can read and reuse. The estimate below helps you set a token budget."),
        }}
        startError={reviewWikiError} busy={consolidating} onStart={consolidate} onCancel={() => setReviewWiki(false)} />}
      <div className="obs-overlay">
        <header className="obs-header">
          <div className="obs-controls obs-glass" data-hub={hub}>
            <form className="obs-search" onSubmit={runRecall}>
              <div className="obs-search-field"><Search size={16} aria-hidden="true" />
                <input type="search" id="recall-query" ref={searchInput} aria-label={tr("搜索记忆、项目或 Wiki…")}
                  placeholder={tr("搜索记忆、项目或 Wiki…")} value={query} onChange={(event) => setQuery(event.target.value)} />
              </div>
              <button type="submit" className="obs-submit" disabled={running || !query.trim()}>{tr(running ? "搜索中…" : "Search")}</button>
            </form>
            <div className="obs-view-controls" role="group" aria-label={tr("图谱范围")}>
              <OptionMenu menuClassName="obs-menu" icon={Layers2} label={tr("图谱范围")} value={scope} options={scopeOptions} onChange={(value) => {
                setScope(value); if (showingContext) closeDrawer(); else setSelectedNode(null); resetView();
              }} />
              <SegmentedControl label={tr("图谱维度")} value={dimension} items={dimensions} onChange={setDimension} />
              <OptionMenu menuClassName="obs-menu" label={tr("节点规模")} value={bounded && nodeLimit === "0" ? "1200" : nodeLimit} options={bounded ? limitOptions.slice(0, 3) : limitOptions} onChange={(value) => {
                setNodeLimit(value); if (showingContext) closeDrawer(); else setSelectedNode(null); resetView();
              }} />
              {hub && <>
                <OptionMenu menuClassName="obs-menu" label={tr("来源机器")} value={machineFilter} options={[{ value: "", label: tr("所有机器") }, ...machines.map((machine) => ({ value: machine.machine_id, label: machine.name }))]} onChange={(value) => {
                  setMachineFilter(value); if (showingContext) closeDrawer(); else setSelectedNode(null); resetView();
                }} />
                <label className="check-label"><input type="checkbox" checked={colorByMachine} onChange={(event) => setColorByMachine(event.target.checked)} />{tr("按机器着色")}</label>
              </>}
              {dimension === "2d" && <div className="obs-zoom-host" ref={setZoomHost} />}
              <button type="button" className="icon-button obs-reset" title={tr("重置视图")} aria-label={tr("重置视图")} onClick={resetView}><Crosshair size={16} /></button>
            </div>
          </div>

          <div className="obs-actions">
            <button type="button" className="obs-glass" onClick={() => setComposerOpen((open) => !open)} aria-expanded={composerOpen}>{tr("+ 记一条")}</button>
            <div className="obs-organization">
              <button type="button" className="obs-glass"
                ref={reviewWikiTrigger} aria-describedby={organizationTip}
                aria-disabled={organizing || localWiki?.busy || reviewWiki || undefined}
                onClick={() => {
                  if (organizing || localWiki?.busy || reviewWiki) return;
                  if (personal) {
                    setReviewWikiError("");
                    setReviewWiki(true);
                  } else consolidate();
                }}>
                {organizing ? <svg className="obs-organize-ring" data-indeterminate={organizedPercent == null || undefined}
                  viewBox="0 0 20 20" width="17" height="17" aria-hidden="true">
                  <circle cx="10" cy="10" r="7.2" />
                  <circle cx="10" cy="10" r="7.2" pathLength="100" strokeDasharray={`${organizedPercent ?? 27} 100`} />
                </svg> : <Sparkles size={15} aria-hidden="true" />}
                <span role="status">{tr(organizing ? "整理中…" : "整理记忆")}</span>
              </button>
              <div className="obs-organization-tooltip obs-glass" id={organizationTip} role="tooltip">
                <strong>{organizationStatus ?? tr("Organizes related memories and writes or updates Wiki pages.")}</strong>
                {wikiProgress?.total > 0 ? <div>{tr(
                  "Wiki 主题 {0} / {1} · 写入 {2} 页 · 跳过 {3} · 失败 {4}",
                  [wikiProgress.processed, wikiProgress.total, wikiProgress.written, wikiProgress.skipped, wikiProgress.failed],
                )}</div> : organizing ? <div>{tr("正在准备 Wiki 主题…")}</div>
                  : typeof legacyWikiCount === "number" ? <div>{tr("Wiki 本轮写入 {0} 页。", [legacyWikiCount])}</div>
                  : null}
                {wikiReasons.length > 0 && <div>{wikiReasons.map(([code, count]) =>
                  `${wikiOutcomeLabels[code] ?? tr("其他原因")} ${count}`).join(" · ")}</div>}
                <ModelUsage usage={localWikiJob?.usage} />
              </div>
            </div>
          </div>
        </header>
        <div className="obs-content">
          <div className="obs-notices">
          {error && <div className="error-banner" role="alert"><span>{error}</span><button onClick={() => loadInitial()}>{tr("重试")}</button>{onOpenSettings && <button onClick={onOpenSettings}>{tr("连接设置")}</button>}</div>}
          {focusNotice && <p className="focus-notice" role="status">{focusNotice}</p>}
          {composerOpen && (
            <form onSubmit={quickRemember} className="quick-memory-form">
              <input autoFocus aria-label={tr("Memory note")} value={newContent} onChange={(e) => setNewContent(e.target.value)}
                placeholder={tr("What should Amem remember?")} required />
              <button className="primary-button" type="submit" disabled={savingNote || !newContent.trim()}>{savingNote ? tr("保存中…") : tr("Save note")}</button>
              <button className="text-button" type="button" onClick={() => setComposerOpen(false)}>{tr("取消")}</button>
            </form>
          )}
          </div>
          <aside className="obs-drawer obs-glass" aria-label={drawerTitle} id="observatory-drawer" data-open={drawerOpen} inert={!drawerOpen}>
            <header className="obs-drawer-header">
              <h2>{drawerTitle}</h2>
              <div>
                {showingContext && sceneSearch && <button type="button" className="text-button" onClick={() => {
                  setSelectedNode(null); setPanel("scenes");
                }}>{tr("Search results")}</button>}
                <button type="button" className="icon-button" title={tr("Graph details")} aria-label={tr("Graph details")} onClick={() => setPanel(showingDetails && selectedNode ? "context" : "nodes")}><Settings2 size={15} /></button>
                <button type="button" className="icon-button" title={tr("Close details")} aria-label={tr("Close details")} onClick={() => closeDrawer(true)}><X size={17} /></button>
              </div>
            </header>
            {showingContext && inspectedNode?.source_agent && <p className="obs-node-source">
              {tr("来源 Agent：")}{harnessStyle(inspectedNode.source_agent)?.label}
            </p>}
            {contentChange && <ContentNotice key={contentChange.id + ":" + contentChange.deleting} change={contentChange} onRestore={onContentChange} onDismiss={() => setContentChange(null)} />}
            {showingDetails && <SegmentedControl className="panel-tabs" label={tr("观测面板")} value={panel} items={telemetryTabs} onChange={setPanel} />}
            {drawerOpen && <div className="telemetry-content panel-content-enter" key={panel}>
              {panel === "scenes" && <RecallScenes request={sceneSearch} running={running} failed={sceneSearch?.failed} onOpenSource={onOpenSource} onContentChange={onContentChange} />}
              {showingContext && (inspectedNode ? <StarContext key={inspectedNode.id} node={inspectedNode} graph={displayedGraph}
                onOpenSource={onOpenSource} onContentChange={onContentChange} /> : <p className="panel-empty" role="status">{tr("Looking for the original context…")}</p>)}
              {panel === "nodes" && inspectedNode && !inspectedNode.live_only && <NodeInspector key={inspectedNode.id} node={inspectedNode}
                onClose={() => setSelectedNode(null)} onMutated={refreshAfterMutation} onContentChange={onContentChange}
                onOpenSource={onOpenSource} machineName={machineNames.get(inspectedNode.origin_machine_id)} />}
              {panel === "nodes" && <>
                {bounded && <small role="status">{tr("当前只显示部分节点，输入关键词可查找图中未显示的节点。")}</small>}
                <label className="session-search"><Search size={16} /><input aria-label={tr("查找图谱节点")} placeholder={tr("查找节点")} value={search} onChange={(event) => setSearch(event.target.value)} /></label>
                  <div className="node-list">{visibleNodes.map((node) => <button aria-current={inspectedNode?.id === node.id ? "true" : undefined} key={node.id} onClick={() => chooseNode(node)}><i className={`legend-dot ${node.node_type}`} /><span>{node.node_type === "memory" ? memoryLabel(node.label) : node.label}</span><small>{labels[node.node_type]}</small></button>)}</div>
                  {wantsFull && !full && loadingFull && <div className="panel-empty">{tr("正在查找节点…")}</div>}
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
            </div>}
          </aside>
        </div>
        <ObservatoryDock status={status} statusDetail={statusDetail} live={streamStatus === "live"} active={pendingCount > 0 || Boolean(retainedTrace)}
          onOpenActivity={showActivity} legend={legend} onPin={setLegend} onPreview={setLegendPreview} harnesses={harnesses}
          activeLegend={activeLegend} visibleCount={lens?.ids.size}
          machines={colorByMachine ? machines.map((machine) => ({ key: "machine:" + machine.machine_id, kind: "machine",
            value: machine.machine_id, label: machine.name, color: machineColors.get(machine.machine_id) })) : []}
          hint={tr(dimension === "3d" ? "拖动节点牵引 · 空白环绕 · 滚轮缩放 · 双击复位" : "拖动节点移动 · 空白平移 · 滚轮缩放 · 双击复位")}
          onClear={selectedTrace ? () => setTraceSelection(null) : retainedTrace ? clearHighlight : null}
          clearLabel={tr(selectedTrace ? "返回实时" : "清除高亮")} />
      </div>
    </section>
  );
}
