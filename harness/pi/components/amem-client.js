import { readFile } from "node:fs/promises";
import { homedir } from "node:os";
import { join } from "node:path";
import { serializeConversation } from "./memory-bridge.js";

export class AmemDaemonClient {
  constructor(options = {}) {
    this.baseUrl = (options.baseUrl ?? process.env.AMEM_DAEMON_URL ?? "http://127.0.0.1:47319").replace(/\/$/, "");
    this.token = options.token ?? process.env.AMEM_DAEMON_TOKEN;
    this.tokenPath = options.tokenPath ?? join(process.env.AMEM_DATA_DIR ?? join(homedir(), ".amem"), "daemon.token");
    this.fetch = options.fetchImpl ?? globalThis.fetch;
  }

  async request(path, body, signal, method = "POST") {
    const token = this.token ?? (await readFile(this.tokenPath, "utf8")).trim();
    const response = await this.fetch(`${this.baseUrl}${path}`, {
      method,
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
      signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(30_000)]) : AbortSignal.timeout(30_000),
    });
    if (!response.ok) throw new Error(`amem daemon ${response.status}: ${(await response.text()).slice(0, 300)}`);
    return response.json();
  }

  get(path, query, signal) {
    const search = new URLSearchParams(Object.entries(query ?? {}).filter(([, value]) => value !== undefined && value !== ""));
    const suffix = search.size ? `?${search}` : "";
    return this.request(`${path}${suffix}`, undefined, signal, "GET");
  }

  recall(query, ctx, signal) {
    return this.request("/v1/recall", {
      query,
      workspace_path: ctx.cwd,
      source_agent: "pi",
      session_id: ctx.sessionManager.getSessionId(),
      top_k: 6,
      wiki_top_k: 3,
      include_session_excerpt: true,
    }, signal);
  }

  async syncConversation(entries, ctx, { compact = false, signal } = {}) {
    const payload = serializeConversation(entries);
    const sessionId = ctx.sessionManager.getSessionId();
    const ingestion = payload ? await this.request("/v1/ingest/hook", {
      agent_product: "pi",
      session_id: sessionId,
      workspace_path: ctx.cwd,
      mission: ctx.sessionManager.getSessionName?.() ?? undefined,
      payload,
    }, signal) : { memories_created: 0 };
    const consolidation = await this.request("/v1/consolidate", { compact, distill: false }, signal);
    return { ingestion, consolidation };
  }

  consolidate(entries, ctx, signal) {
    return this.syncConversation(entries, ctx, { compact: true, signal });
  }

  readWikiSection(slug, section, signal) {
    const encodedSlug = slug.split("/").map(encodeURIComponent).join("/");
    return this.get(`/v1/wiki/${encodedSlug}`, { section }, signal);
  }

  reinforce({ targetId, signal: feedbackSignal, targetType = "memory" }, ctx, abortSignal) {
    return this.request("/v1/reinforce", {
      target_type: targetType,
      target_id: targetId,
      signal: feedbackSignal,
      source_agent: "pi",
      session_id: ctx.sessionManager.getSessionId(),
    }, abortSignal);
  }
}
