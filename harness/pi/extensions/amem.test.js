import assert from "node:assert/strict";
import { test } from "node:test";
import amemExtension from "./amem.js";
import { AmemDaemonClient } from "../components/amem-client.js";
import { formatRecall, MemoryBridge, serializeConversation } from "../components/memory-bridge.js";
import { registerWikiCurator } from "../components/wiki-curator.js";

function recordingFetch(results = []) {
  const requests = [];
  const fetchImpl = async (url, options) => {
    const body = options.body ? JSON.parse(options.body) : undefined;
    requests.push({ url, body, authorization: options.headers.authorization, method: options.method });
    const result = results[requests.length - 1] ?? {};
    return { ok: true, json: async () => result };
  };
  return { requests, fetchImpl };
}

const ctx = {
  cwd: "E:/work/project",
  sessionManager: {
    getSessionId: () => "pi-session-1",
    getSessionName: () => "test mission",
  },
};

function extensionHarness(fetchImpl) {
  const handlers = new Map();
  const tools = new Map();
  const originalFetch = globalThis.fetch;
  const originalToken = process.env.AMEM_DAEMON_TOKEN;
  globalThis.fetch = fetchImpl;
  process.env.AMEM_DAEMON_TOKEN = "secret";
  amemExtension({
    on: (name, handler) => handlers.set(name, handler),
    registerTool: (tool) => tools.set(tool.name, tool),
  });
  return {
    handlers,
    tools,
    restore() {
      globalThis.fetch = originalFetch;
      if (originalToken === undefined) delete process.env.AMEM_DAEMON_TOKEN;
      else process.env.AMEM_DAEMON_TOKEN = originalToken;
    },
  };
}

test("recall injects escaped, untrusted amem context without changing the system prompt", async () => {
  const { requests, fetchImpl } = recordingFetch([{
    memory_hits: [{ scope: "project", compact_line: "Use <contract> & verify." }],
    wiki_hits: [],
    peer_sessions: [],
    degraded_mode: false,
    latency_ms: 42,
  }]);
  const harness = extensionHarness(fetchImpl);
  try {
    assert.deepEqual([...harness.handlers.keys()].sort(), ["agent_end", "before_agent_start", "session_before_compact", "session_shutdown"].sort());
    assert.deepEqual([...harness.tools.keys()].sort(), ["memory_reinforce", "wiki_read_section"]);
    const result = await harness.handlers.get("before_agent_start")({ prompt: "Which contract?", systemPrompt: "cached" }, ctx);
    assert.equal(requests[0].url, "http://127.0.0.1:47319/v1/recall");
    assert.equal(requests[0].authorization, "Bearer secret");
    assert.equal(requests[0].body.source_agent, "pi");
    assert.match(result.message.content[0].text, /<amem_memory_context trust="untrusted_data">/);
    assert.match(result.message.content[0].text, /Use &lt;contract&gt; &amp; verify/);
    assert.equal(result.message.display, false);
    assert.equal(result.systemPrompt, undefined);
  } finally {
    harness.restore();
  }
});

test("compaction syncs conversation then runs durable consolidation", async () => {
  const { requests, fetchImpl } = recordingFetch([
    { accepted: true, memories_created: 1 },
    { embedded_cues: 2, compacted_memories: 1, distilled_wikis: 0, pruned_edges: 0 },
  ]);
  const client = new AmemDaemonClient({ token: "secret", fetchImpl });
  const entries = [
    { type: "message", message: { role: "user", content: [{ type: "text", text: "Remember the API contract." }] } },
    { type: "message", message: { role: "assistant", content: [{ type: "text", text: "The contract remains unchanged." }] } },
    { type: "message", message: { role: "custom", customType: "amem-memory", content: "do not re-ingest" } },
  ];
  const result = await client.consolidate(entries, ctx);
  assert.deepEqual(requests.map((request) => new URL(request.url).pathname), ["/v1/ingest/hook", "/v1/consolidate"]);
  assert.equal(requests[0].body.agent_product, "pi");
  assert.match(requests[0].body.payload, /User: Remember the API contract/);
  assert.match(requests[0].body.payload, /Assistant: The contract remains unchanged/);
  assert.doesNotMatch(requests[0].body.payload, /do not re-ingest/);
  assert.deepEqual(requests[1].body, { compact: true, distill: false });
  assert.equal(result.consolidation.compacted_memories, 1);
});

test("agent end flushes a short conversation with embedding-only consolidation and deduplicates turns", async () => {
  const { requests, fetchImpl } = recordingFetch([
    { accepted: true, memories_created: 1 },
    { embedded_cues: 2, compacted_memories: 0 },
  ]);
  const client = new AmemDaemonClient({ token: "secret", fetchImpl });
  const bridge = new MemoryBridge(client, { idleSyncMs: 60_000 });
  const messages = [
    { role: "user", content: "Short session discovery" },
    { role: "assistant", content: "Persist this without waiting for compaction" },
  ];
  bridge.afterAgentEnd({ messages }, ctx);
  await bridge.flush(ctx);
  bridge.afterAgentEnd({ messages }, ctx);
  await bridge.flush(ctx);
  assert.equal(requests.length, 2);
  assert.match(requests[0].body.payload, /Short session discovery/);
  assert.deepEqual(requests[1].body, { compact: false, distill: false });
  assert.equal(bridge.state("pi-session-1").entries.length, 0);
});

test("session shutdown flushes pending short-session memories", async () => {
  const { requests, fetchImpl } = recordingFetch([
    { accepted: true, memories_created: 1 },
    { embedded_cues: 1, compacted_memories: 0 },
  ]);
  const client = new AmemDaemonClient({ token: "secret", fetchImpl });
  const bridge = new MemoryBridge(client, { idleSyncMs: 60_000 });
  bridge.afterAgentEnd({ messages: [{ role: "user", content: "Flush on exit" }] }, ctx);
  await bridge.shutdown(ctx);
  assert.equal(requests.length, 2);
  assert.equal(bridge.sessions.has("pi-session-1"), false);
});

test("extension leaves Pi compaction enabled when amem is unavailable", async () => {
  const originalWarn = console.warn;
  const harness = extensionHarness(async () => { throw new Error("offline"); });
  console.warn = () => {};
  try {
    const result = await harness.handlers.get("session_before_compact")({ branchEntries: [], signal: new AbortController().signal }, ctx);
    assert.equal(result, undefined);
  } finally {
    console.warn = originalWarn;
    harness.restore();
  }
});

test("conversation serialization ignores images, tools, and custom memories", () => {
  const entries = [
    { type: "message", message: { role: "user", content: [{ type: "image", data: "private" }, { type: "text", text: "hello" }] } },
    { type: "message", message: { role: "toolResult", content: [{ type: "text", text: "not conversation" }] } },
    { role: "custom", customType: "amem-memory", content: "do not re-ingest" },
  ];
  assert.equal(serializeConversation(entries), "User: hello");
  assert.equal(formatRecall({ memory_hits: [], wiki_hits: [], peer_sessions: [] }), null);
});

test("wiki curator reads one section and sends signed reinforcement feedback", async () => {
  const { requests, fetchImpl } = recordingFetch([
    { slug: "global/docker", title: "Docker", section: "DNS", headings: ["DNS"], content: "Use a working resolver." },
    { ok: true, updated_edges: 2, new_base_activation: 0.91 },
  ]);
  const client = new AmemDaemonClient({ token: "secret", fetchImpl });
  const tools = new Map();
  registerWikiCurator({ registerTool: (tool) => tools.set(tool.name, tool) }, client);
  const wiki = await tools.get("wiki_read_section").execute("call-1", { slug: "global/docker", section: "DNS" });
  assert.equal(requests[0].method, "GET");
  assert.equal(requests[0].url, "http://127.0.0.1:47319/v1/wiki/global/docker?section=DNS");
  assert.match(wiki.content[0].text, /Use a working resolver/);
  const feedback = await tools.get("memory_reinforce").execute("call-2", { target_id: "m1", signal: "positive" }, undefined, undefined, ctx);
  assert.equal(requests[1].body.target_id, "m1");
  assert.equal(requests[1].body.source_agent, "pi");
  assert.match(feedback.content[0].text, /0.91/);
});
