import { tr } from "./i18n/index.js";
const baseUrl = (import.meta.env.VITE_AMEM_DAEMON_URL ?? "").replace(/\/$/, "");

export function getDaemonToken() {
  return sessionStorage.getItem("amem.daemonToken") ?? import.meta.env.VITE_AMEM_DAEMON_TOKEN ?? "";
}

export function setDaemonToken(token) {
  if (token) sessionStorage.setItem("amem.daemonToken", token);
  else sessionStorage.removeItem("amem.daemonToken");
}

export async function daemonRequest(path, { method = "GET", body, signal } = {}) {
  const token = getDaemonToken();
  const response = await fetch(`${baseUrl}${path}`, {
    method,
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(body === undefined ? {} : { "content-type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: signal ?? AbortSignal.timeout(30_000),
  });
  if (!response.ok) {
    const detail = (await response.text()).slice(0, 300);
    throw new Error(`Daemon ${response.status}: ${detail || response.statusText}`);
  }
  if (response.status === 204 || response.status === 205) return null;
  if (response.status === 202) {
    const payload = await response.text();
    return payload.trim() ? JSON.parse(payload) : null;
  }
  return response.json();
}

export async function streamDeskReply(body, { signal, onText }) {
  const token = getDaemonToken();
  const response = await fetch(`${baseUrl}/v1/chat`, {
    method: "POST", signal,
    headers: { "content-type": "application/json", ...(token ? { authorization: `Bearer ${token}` } : {}) },
    body: JSON.stringify({ ...body, stream: true }),
  });
  if (!response.ok) throw new Error(tr("对话请求失败（{0}）。", [response.status]));
  if (response.headers.get("content-type")?.includes("application/json")) return response.json();
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  let pending = "";
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      pending += value;
      let end;
      while ((end = pending.indexOf("\n")) !== -1) {
        const line = pending.slice(0, end);
        pending = pending.slice(end + 1);
        if (!line.trim()) continue;
        const frame = JSON.parse(line);
        if (frame.error) throw new Error(frame.error);
        if (frame.answer) return frame.answer;
        if (frame.delta) onText(frame.delta);
      }
    }
    throw new Error(tr("回答连接已中断，请重试。"));
  } finally {
    await reader.cancel().catch(() => {});
  }
}

export async function openPiProcess(signal) {
  const token = getDaemonToken();
  const response = await fetch(`${baseUrl}/v1/pi/rpc`, {
    method: "POST",
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      "content-type": "application/json",
    },
    body: JSON.stringify({ args: [], persist: true }),
    signal,
  });
  if (!response.ok || !response.body) throw new Error(tr("Pi RPC 启动失败：Daemon {0}", [response.status]));
  const sessionId = response.headers.get("x-amem-pi-session");
  if (!sessionId) throw new Error(tr("Daemon 未返回 Pi RPC 会话 ID"));
  return { response, sessionId };
}

export function sendPiCommand(sessionId, command) {
  return daemonRequest("/v1/pi/rpc", {
    method: "POST",
    body: { session_id: sessionId, command },
  });
}

// A view switch transfers the subscription. Never retain a hidden view's handlers
// or carry an authenticated stream across a token change.
let activeFeed;

export async function streamDaemonEvents({ signal, onOpen, onEvent }) {
  if (signal.aborted) return;
  const token = getDaemonToken();
  if (activeFeed && activeFeed.token !== token) activeFeed.controller.abort();
  if (!activeFeed || activeFeed.controller.signal.aborted) {
    const feed = { token, controller: new AbortController(), listeners: new Set() };
    activeFeed = feed;
    const finish = (error) => {
      if (activeFeed === feed) activeFeed = undefined;
      clearTimeout(feed.idle);
      for (const listener of feed.listeners) listener.end(error);
    };
    readEvents(token, feed.controller.signal, () => {
      feed.open = true;
      for (const listener of feed.listeners) listener.onOpen?.();
    }, (event) => {
      for (const listener of feed.listeners) listener.onEvent(event);
      if (event.kind === "recall_desync") feed.controller.abort();
    }).then(() => finish(), finish);
  }
  const feed = activeFeed;
  clearTimeout(feed.idle);
  return new Promise((resolve, reject) => {
    const leave = () => {
      feed.listeners.delete(listener);
      if (!feed.listeners.size) feed.idle = setTimeout(() => feed.controller.abort(), 1200);
      resolve();
    };
    const listener = { onOpen, onEvent, end(error) {
      signal.removeEventListener("abort", leave);
      if (error) reject(error);
      else resolve();
    } };
    feed.listeners.add(listener);
    signal.addEventListener("abort", leave, { once: true });
    if (feed.open) onOpen?.();
  });
}

async function readEvents(token, signal, onOpen, onEvent) {
  const response = await fetch(`${baseUrl}/v1/events/stream`, {
    headers: token ? { authorization: `Bearer ${token}` } : {},
    signal,
  });
  if (!response.ok || !response.body) {
    throw new Error(tr("事件流连接失败：Daemon {0}", [response.status]));
  }
  onOpen?.();

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  while (true) {
    const { done, value } = await reader.read();
    if (done) return;
    buffer += decoder.decode(value, { stream: true });
    const frames = buffer.split(/\r?\n\r?\n/);
    buffer = frames.pop() ?? "";
    for (const frame of frames) {
      const data = frame
        .split(/\r?\n/)
        .filter((line) => line.startsWith("data:"))
        .map((line) => line.slice(5).trimStart())
        .join("\n");
      if (!data || data.startsWith(":")) continue;
      try {
        onEvent(JSON.parse(data));
      } catch {
        // Keep the stream alive across keep-alive comments and malformed frames.
      }
    }
  }
}
