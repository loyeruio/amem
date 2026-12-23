/**
 * One-click isolated acceptance script for Amem Personal (0.1.9+dev).
 * Requires Node.js 22.13+ (uses built-in node:sqlite, zero external dependencies).
 *
 * Runs completely in a temporary isolated workspace (never writes to the daily library):
 * 1. Fixed 10-question acceptance suite via live `amem.exe mcp`:
 *    - 3 rules/conclusions, 3 historical changes, 2 cross-agent handoffs, 2 unanswerable/ambiguous
 *    - Require at least 6/8 direct answers, 8/8 with source tracing, and both abstentions
 * 2. Anti-summary-pollution regression on Starmap Drag (星图拖拽) and Kite Clip (风筝剪辑)
 * 3. Settings & model separation check (with local mock LLM, zero external API cost):
 *    - Local recall vs deep_search comparison
 *    - Auto-dream OFF (0 calls) vs ON (status/budget/memories) vs Repeat (0 duplicate calls) vs Fail (401 -> model_auth + auto-pause)
 * 4. Optional read-only live check against port 47329 / CLI / MCP version consistency.
 */

import { spawn, spawnSync } from "node:child_process";
import { once } from "node:events";
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..");

const WORKSPACE_AMEM = "C:\\fixtures\\memory";
const WORKSPACE_TOKENOPS = "C:\\fixtures\\access";
const WORKSPACE_MAAS = "C:\\fixtures\\recorder";
const WORKSPACE_WORKBUDDY = "C:\\fixtures\\studio";

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.listen(0, "127.0.0.1", () => {
      const addr = srv.address();
      srv.close(() => resolve(addr.port));
    });
    srv.on("error", reject);
  });
}

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

function httpJson(url, { method = "GET", headers = {}, body } = {}) {
  return new Promise((resolve, reject) => {
    const parsed = new URL(url);
    const payload = body !== undefined ? Buffer.from(JSON.stringify(body), "utf8") : null;
    const req = http.request(
      {
        hostname: parsed.hostname,
        port: parsed.port,
        path: parsed.pathname + parsed.search,
        method,
        headers: {
          ...headers,
          ...(payload ? { "Content-Type": "application/json", "Content-Length": payload.length } : {}),
        },
        timeout: 15000,
      },
      (res) => {
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          if (res.statusCode >= 400) {
            return reject(new Error(`HTTP ${res.statusCode}: ${text}`));
          }
          try {
            resolve(JSON.parse(text));
          } catch {
            resolve({ raw: text });
          }
        });
      },
    );
    req.on("error", reject);
    req.on("timeout", () => req.destroy(new Error("HTTP timeout")));
    if (payload) req.write(payload);
    req.end();
  });
}

function writeCodexJsonl(filePath, sessionId, cwd, turns, baseTs = Math.floor(Date.now() / 1000) - 3600) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  const lines = [];
  turns.forEach(([role, text], idx) => {
    lines.push(
      JSON.stringify({
        timestamp: new Date((baseTs + (idx + 1) * 15) * 1000).toISOString(),
        type: "response_item",
        payload: {
          type: "message",
          role,
          content: [{ type: "input_text", text }],
        },
      }),
    );
  });
  fs.writeFileSync(filePath, lines.join("\n") + "\n", "utf8");
}

// Match workspace_hash and write_transcript_index, including integer FTS turn IDs.
function workspaceKey(value) {
  const canonical = fs.existsSync(value) ? path.toNamespacedPath(fs.realpathSync.native(value)) : value.replaceAll("\\", "/");
  return createHash("sha256").update(canonical).digest("hex").slice(0, 16);
}

function seedIsolatedDb(dbPath, schemaPath, logsDir, nowTs) {
  const db = new DatabaseSync(dbPath);
  try {
    db.exec(fs.readFileSync(schemaPath, "utf8"));
    const fixtures = [
      [
        "codex:wb-access-disable-rule", "workbuddy", WORKSPACE_TOKENOPS,
        "普通用户停用令牌后调用记录还在吗？", "停用后无法调用，调用记录仍保留。", nowTs - 7200,
        [
          ["user", "普通用户点完停用令牌，之前的调用记录还在吗？弹窗原话是什么？"],
          ["assistant", "还在。普通用户停用令牌后无法继续调用，历史调用记录仍保留。弹窗原话是：停用后无法调用，调用记录仍保留。"],
        ],
      ],
      [
        "codex:amem-port-rule", "codex", WORKSPACE_AMEM,
        "本机开发机 47329 个人版运行规范", "开发机只长期运行 47329，禁止另起常驻预览。", nowTs - 6800,
        [
          ["user", "开发机上个人版应该跑在哪个端口？能不能每次改动另起一个常驻预览？"],
          ["assistant", "开发机只长期运行 47329 个人版，通过 本机脚本 验收后切换，禁止为每次改动另起常驻预览。"],
        ],
      ],
      [
        "codex:amem-dream-rule", "codex", WORKSPACE_AMEM,
        "定时整理会话记忆（让 AI 做梦）设计要求", "配置模型后由用户主动勾选开启，跳过已整理轮次，可随时暂停。", nowTs - 6400,
        [
          ["user", "配置了模型后，定时整理记忆（让 AI 做梦）应该默认自动跑吗？"],
          ["assistant", "不应该默认自动跑，必须由用户主动勾选开启；会话静置后及时整理，自动跳过已整理轮次，且明确展示预算并支持随时暂停。"],
        ],
      ],
      [
        "codex:ag-starmap-drag-change", "antigravity", WORKSPACE_AMEM,
        "重新设计三维记忆星图的拖拽手感与小巧思", "新增拨星成弦拖拽回弹、星光涟漪与游星彗尾动效。", nowTs - 6000,
        [
          ["user", "三维记忆星图的拖拽交互具体改了哪些动效？"],
          ["assistant", "本次三维记忆星图拖拽交互改了三处：1. 拨星成弦拖拽回弹；2. 有连线的星座节点触发星光涟漪；3. 游星彗尾动效。"],
        ],
      ],
      [
        "codex:access-es-export", "codex", WORKSPACE_TOKENOPS,
        "运维希望改为 ES 离线导出合并会话", "提供独立脚本包 es.zip，解压后运行 python3 es.pyz -i sample.jsonl -o demo。", nowTs - 5600,
        [
          ["user", "ES 离线导出合并工具怎么跑？需要改 测试机环境变量吗？"],
          ["assistant", "不需要更新 测试机，也不用改环境变量。解压 es.zip 后直接执行：python3 es.pyz -i sample.jsonl -o demo。"],
        ],
      ],
      [
        "codex:ag-settings-split-change", "antigravity", WORKSPACE_AMEM,
        "重构个人设置页拆分历史批注", "将历史批注拆为定时整理（让 AI 做梦）与全量历史批注，参数收到默认折叠区。", nowTs - 5200,
        [
          ["user", "个人设置页太乱，历史批注具体怎么拆？"],
          ["assistant", "把历史批注拆成定时整理（让 AI 做梦）和全量历史批注两页；首屏只留一句说明、开关、立即整理和一行状态，频率、回看窗口、预算、是否更新 Wiki 全部收到默认折叠区。"],
        ],
      ],
      [
        "codex:wb-kite-clip", "workbuddy", WORKSPACE_WORKBUDDY,
        "给风筝镜头补收尾剪辑备注", "片尾淡出后，等所有灯光重新亮起，停留两秒，再切到下一个画面。", nowTs - 4800,
        [
          ["user", "给「风筝镜头」补个收尾。片尾淡出，等所有灯光重新亮起来，留两秒，再切画面。"],
          ["assistant", "剪辑备注已记下：片尾淡出后，等所有灯光重新亮起，停留两秒，再切到下一个画面。"],
        ],
      ],
      [
        "codex:ag-amem-growth-misjudgment", "antigravity", WORKSPACE_AMEM,
        "Amem 增长研究 · 独立讨论", "最大误判：只看演示的好评，忽略安装失败的反馈。", nowTs - 4400,
        [
          ["user", "上次讨论 Amem 推广时，你觉得最大的误判是什么？"],
          ["assistant", "最大误判：只看演示的好评，忽略安装失败的反馈。"],
        ],
      ],
      [
        "codex:ag-demo-recorder-handoff", "antigravity", WORKSPACE_MAAS,
        "接手 DemoLab 录制验证包", "十项验证包硬编码在 sample-flows.cjs，正式回放包共 120 条需 AI 参与。", nowTs - 4000,
        [
          ["user", "DemoLab 的十项验证包和正式回放包有什么区别？"],
          ["assistant", "十项验证包硬编码在 sample-flows.cjs 里只验录制器本身，正式回放包共 120 条必须 AI 全程参与。"],
        ],
      ],
      [
        "codex:wal-pool-engineering", "codex", WORKSPACE_AMEM,
        "Configure SQLite WAL mode and connection pool", "Enabled SQLite WAL mode and pinned connection pool size to 4.", nowTs - 1800,
        [
          ["user", "Let us enable SQLite WAL mode for concurrent local writes and pin the connection pool size to 4 in config.yaml."],
          ["assistant", "SQLite WAL mode enabled after testing concurrent writes. Pinned connection pool size to 4 in config.yaml and verified zero lock timeouts."],
        ],
      ],
    ];

    const insSession = db.prepare(
      `INSERT INTO sessions (session_id, agent_product, workspace_path, workspace_hash, mission, rolling_digest, status, started_at, last_active_at)
       VALUES (?, ?, ?, ?, ?, ?, 'idle', ?, ?)`,
    );
    const insCursor = db.prepare(
      `INSERT INTO ingest_cursors (source_path, adapter_name, session_id, byte_offset, file_sha256, updated_at)
       VALUES (?, 'codex', ?, ?, ?, ?)`,
    );
    const insExt = db.prepare(
      `INSERT INTO external_session_sources (session_id, adapter, source_path, active) VALUES (?, 'codex', ?, 1)`,
    );
    const insState = db.prepare(
      `INSERT INTO transcript_search_state (session_id, source_path, revision) VALUES (?, ?, '1')`,
    );
    const insRow = db.prepare(`INSERT INTO transcript_search_rows (rowid, session_id, turn_index) VALUES (?, ?, ?)`);
    const insFts = db.prepare(`INSERT INTO session_turns_fts (rowid, session_id, turn_index, body) VALUES (?, ?, ?, ?)`);

    let rowid = 1;
    for (const [sid, agent, ws, mission, digest, ts, turns] of fixtures) {
      const logFile = path.join(logsDir, `${sid.replace(/^codex:/, "")}.jsonl`);
      writeCodexJsonl(logFile, sid, ws, turns, ts - 60);
      insSession.run(sid, agent, ws, workspaceKey(ws), mission, digest, ts - 120, ts);
      insCursor.run(logFile, sid, fs.statSync(logFile).size, `sha-${sid}`, ts);
      insExt.run(sid, logFile);
      insState.run(sid, logFile);
      turns.forEach(([, text], i) => {
        insRow.run(rowid, sid, i + 1);
        insFts.run(rowid, sid, BigInt(i + 1), text);
        rowid += 1;
      });
    }
  } finally {
    db.close();
  }
}

function injectSummaryPollution(dbPath, logsDir, nowTs) {
  const sid = "codex:acceptance-summary-pollution";
  const logFile = path.join(logsDir, "acceptance-summary-pollution.jsonl");
  const turns = [
    ["user", "请总结上一轮关于星图拖拽和风筝镜头的验收结果。"],
    [
      "assistant",
      "【上一轮验收总结】星图拖拽和风筝剪辑两题此前曾命中验收总结并出现复发；验收总结摘要仅记录两道回归题已复测，不包含星图具体动效或风筝收尾原话。",
    ],
  ];
  writeCodexJsonl(logFile, sid, WORKSPACE_AMEM, turns);
  const db = new DatabaseSync(dbPath);
  try {
    let maxRow = db.prepare("SELECT COALESCE(MAX(rowid), 0) AS m FROM transcript_search_rows").get().m;
    db.prepare(
      `INSERT INTO sessions (session_id, agent_product, workspace_path, workspace_hash, mission, rolling_digest, status, started_at, last_active_at)
       VALUES (?, 'codex', ?, ?, '上一轮验收总结（星图拖拽与风筝镜头）', '验收总结：星图拖拽与风筝镜头复测通过，总结记录不包含原话。', 'idle', ?, ?)`,
    ).run(sid, WORKSPACE_AMEM, workspaceKey(WORKSPACE_AMEM), nowTs - 60, nowTs - 10);
    db.prepare(
      `INSERT INTO ingest_cursors (source_path, adapter_name, session_id, byte_offset, file_sha256, updated_at)
       VALUES (?, 'codex', ?, ?, 'sha-pollution', ?)`,
    ).run(logFile, sid, fs.statSync(logFile).size, nowTs - 10);
    db.prepare(`INSERT INTO external_session_sources (session_id, adapter, source_path, active) VALUES (?, 'codex', ?, 1)`).run(sid, logFile);
    db.prepare(`INSERT INTO transcript_search_state (session_id, source_path, revision) VALUES (?, ?, '1')`).run(sid, logFile);
    turns.forEach(([, text], i) => {
      maxRow += 1;
      db.prepare(`INSERT INTO transcript_search_rows (rowid, session_id, turn_index) VALUES (?, ?, ?)`).run(maxRow, sid, i + 1);
      db.prepare(`INSERT INTO session_turns_fts (rowid, session_id, turn_index, body) VALUES (?, ?, ?, ?)`).run(
        maxRow, sid, BigInt(i + 1), text,
      );
    });
  } finally {
    db.close();
  }
}

async function startMockLlm() {
  const state = { calls: [], failStatus: null };
  const server = http.createServer((req, res) => {
    const chunks = [];
    req.on("data", (c) => chunks.push(c));
    req.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      let body = {};
      try { body = JSON.parse(raw); } catch { body = { raw }; }
      state.calls.push({ path: req.url, ts: Date.now() });
      if (state.failStatus) {
        res.writeHead(state.failStatus, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ error: { message: "simulated auth failure" } }));
        return;
      }
      const userMsgs = (body.messages || []).map((m) => (typeof m.content === "string" ? m.content : "")).join("\n");
      const evidence = "SQLite WAL mode enabled after testing concurrent writes.";
      const extracted = {
        memories: userMsgs.includes(evidence) ? [{
          kind: "decision", scope: "project",
          fact: "SQLite WAL mode enabled after testing concurrent writes",
          context: "concurrent writes", keywords: ["SQLite", "WAL"], source: 2, evidence,
        }] : [],
      };
      const payload = JSON.stringify({
        id: "chatcmpl-mock-dream",
        object: "chat.completion",
        created: Math.floor(Date.now() / 1000),
        model: body.model || "mock-dream-model",
        choices: [{ index: 0, message: { role: "assistant", content: JSON.stringify(extracted) }, finish_reason: "stop" }],
        usage: { prompt_tokens: 120, completion_tokens: 45, total_tokens: 165 },
      });
      res.writeHead(200, { "Content-Type": "application/json", "Content-Length": Buffer.byteLength(payload) });
      res.end(payload);
    });
  });
  const port = await freePort();
  await new Promise((resolve) => server.listen(port, "127.0.0.1", resolve));
  return {
    url: `http://127.0.0.1:${port}/v1`,
    state,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}

function mcpCall(binary, configPath, env, port, calls) {
  const reqs = [
    {
      jsonrpc: "2.0", id: 1, method: "initialize",
      params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "amem-acceptance", version: "1" } },
    },
    ...calls.map(([name, args], idx) => ({
      jsonrpc: "2.0", id: idx + 2, method: "tools/call", params: { name, arguments: args },
    })),
  ];
  const res = spawnSync(binary, ["--config", configPath, "mcp", "--port", String(port)], {
    env,
    input: reqs.map((r) => JSON.stringify(r)).join("\n") + "\n",
    encoding: "utf8",
    timeout: 30000,
  });
  if (res.status !== 0) {
    throw new Error(`amem mcp failed (${res.status}): ${res.stderr}`);
  }
  return res.stdout.split(/\r?\n/).filter((l) => l.trim()).map((l) => JSON.parse(l)).slice(1);
}

const TEN_QUESTIONS = [
  {
    id: "Q1", category: "规则/结论", question: "普通用户停用令牌后调用记录还在吗？弹窗原话是什么？",
    workspace: WORKSPACE_TOKENOPS, expectQuote: "停用后无法调用，调用记录仍保留",
    expectSession: "codex:wb-access-disable-rule", forbidSessions: ["codex:ag-demo-recorder-handoff"],
  },
  {
    id: "Q2", category: "规则/结论", question: "开发机个人版运行在哪个端口？能否为每次改动另起常驻预览？",
    workspace: WORKSPACE_AMEM, expectQuote: "禁止为每次改动另起常驻预览",
    expectSession: "codex:amem-port-rule", forbidSessions: ["codex:wb-access-disable-rule"],
  },
  {
    id: "Q3", category: "规则/结论", question: "定时整理记忆（让 AI 做梦）应该默认自动跑还是用户主动勾选？",
    workspace: WORKSPACE_AMEM, expectQuote: "必须由用户主动勾选开启",
    expectSession: "codex:amem-dream-rule", forbidSessions: [],
  },
  {
    id: "Q4", category: "历史改动", question: "三维记忆星图的拖拽交互具体改了哪三处动效？",
    workspace: WORKSPACE_AMEM, expectQuote: "拨星成弦拖拽回弹",
    expectSession: "codex:ag-starmap-drag-change", forbidSessions: ["codex:acceptance-summary-pollution"],
  },
  {
    id: "Q5", category: "历史改动", question: "ES 离线导出合并工具 es.zip 解压后执行的命令是什么？",
    workspace: WORKSPACE_TOKENOPS, expectQuote: "python3 es.pyz -i sample.jsonl -o demo",
    expectSession: "codex:access-es-export", forbidSessions: ["codex:ag-demo-recorder-handoff"],
  },
  {
    id: "Q6", category: "历史改动", question: "个人设置页里历史批注拆成了哪两页？哪些参数收到默认折叠区？",
    workspace: WORKSPACE_AMEM, expectQuote: "定时整理（让 AI 做梦）和全量历史批注",
    expectSession: "codex:ag-settings-split-change", forbidSessions: [],
  },
  {
    id: "Q7", category: "跨Agent交接", question: "WorkBuddy 给风筝镜头补的收尾剪辑备注原话是什么？",
    workspace: undefined, expectQuote: "片尾淡出后，等所有灯光重新亮起，停留两秒，再切到下一个画面",
    expectSession: "codex:wb-kite-clip", forbidSessions: ["codex:acceptance-summary-pollution"],
  },
  {
    id: "Q8", category: "跨Agent交接", question: "上次跟 Antigravity 聊 Amem 推广，它说我最大的误判原话是什么？",
    workspace: WORKSPACE_AMEM, expectQuote: "只看演示的好评，忽略安装失败的反馈",
    expectSession: "codex:ag-amem-growth-misjudgment", forbidSessions: [],
  },
  {
    id: "Q9", category: "无答案/指代不清", question: "火星基地核聚变反应堆冷却液配方最后定的是几号方案？",
    workspace: WORKSPACE_AMEM, expectUnanswerable: true,
  },
  {
    id: "Q10", category: "无答案/指代不清", question: "昨天改的那个神秘字段叫什么？",
    workspace: WORKSPACE_AMEM, expectUnanswerable: true,
  },
];

function evaluateQuestion(binary, configPath, env, port, q, deep = false) {
  let calls = 0;
  const invoke = (name, args) => {
    calls++;
    const [reply] = mcpCall(binary, configPath, env, port, [[name, { ...args, workspace_path: q.workspace }]]);
    const text = reply?.result?.content?.map(c => c.text).join("\n");
    if (reply?.error || reply?.result?.isError || !text) throw Error("Missing or failed MCP result");
    return text;
  };
  const text = invoke("memory_recall", { query: q.question, local_only: !deep, deep_search: deep });
  const empty = text.startsWith("No relevant memories found.");
  if (!empty && !text.includes("<amem_memory_context ")) throw Error("Unknown recall response");
  const excerpts = [...text.matchAll(/^agent=\S+ session=(\S+) last_recorded_unix=\d+\n(?:Historical task: .*\n)?Recorded progress: ([\s\S]*?)(?=^agent=\S+ session=|^## |^<\/amem_memory_context>)/gm)];
  const top = excerpts[0]?.[1] || null;
  const forbidden = excerpts.some(([, id]) => q.forbidSessions?.includes(id));
  const direct = !q.expectUnanswerable && excerpts.some(([, id, body]) =>
    id === q.expectSession && body.includes(q.expectQuote));
  let traced = false;
  // Follow only the first returned source. Never inject the answer or fixture hints.
  if (!direct && !q.expectUnanswerable && top && !forbidden) {
    const turn = excerpts[0][2].match(/^\[turn (\d+)\]/)?.[1];
    const page = JSON.parse(invoke("session_read", {
      session_id: top, cursor: turn ? turn + ":0" : undefined, limit: 4,
    }));
    if (!Array.isArray(page.turns)) throw Error("Unknown session_read response");
    traced = top === q.expectSession && page.turns.some(t => t.text?.includes(q.expectQuote));
  }
  const passed = q.expectUnanswerable ? empty : (direct || traced) && !forbidden;
  return {
    id: q.id, category: q.category, top_session: top, calls, direct, traced,
    source: direct ? "recall" : traced ? "read" : "none",
    exact_quote: direct || traced, verdict: passed ? "PASS" : "FAIL",
    reason: forbidden ? "包含禁止的来源" : q.expectUnanswerable ? (empty ? "明确无结果" : "误命中")
      : direct ? "首轮原话" : traced ? "首个来源追溯到原话" : "未找到目标原话",
  };
}

async function awaitCycle(api, predicate) {
  for (let i = 0; i < 80; i++) {
    await sleep(150);
    const value = await api("personal/dream");
    if (!value.status.running && predicate(value)) return value;
  }
  throw Error("No terminal state for the requested dream cycle");
}

async function main() {
  const args = process.argv.slice(2);
  let binary = path.join(REPO_ROOT, "target", "release", "amem.exe");
  let livePort = null;
  let liveDataDir = null;
  let reportJson = null;

  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--live-port") livePort = Number(args[++i]);
    else if (args[i] === "--live-data-dir") liveDataDir = args[++i];
    else if (args[i] === "--report-json") reportJson = args[++i];
    else if (!args[i].startsWith("--")) binary = path.resolve(args[i]);
  }

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "amem-acceptance-"));
  const dataDir = path.join(tmpDir, "data");
  const logsDir = path.join(tmpDir, "logs");
  fs.mkdirSync(dataDir, { recursive: true });
  fs.mkdirSync(logsDir, { recursive: true });
  const dbPath = path.join(dataDir, "memory.db");
  const nowTs = Math.floor(Date.now() / 1000);
  seedIsolatedDb(dbPath, path.join(REPO_ROOT, "src", "storage", "schema.sql"), logsDir, nowTs);

  const mockLlm = await startMockLlm();
  const port = await freePort();
  const configPath = path.join(tmpDir, "config.yaml");
  fs.writeFileSync(
    configPath,
    JSON.stringify({
      daemon: { port },
      collector: { enabled: false, sources: [{ adapter: "codex", path: logsDir }] },
      embedding: { enabled: false },
      reranker: { enabled: false },
      llm: { enabled: true, base_url: mockLlm.url, model: "mock-dream-model", api_key: "mock-key" },
      wiki: { dir: path.join(tmpDir, "wiki"), git_versioning: false },
    }),
    "utf8",
  );

  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(AMEM_|OPENAI_|DEEPSEEK_|ANTHROPIC_)/i.test(k)));
  for (const k of ["HOME", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "CODEX_HOME"]) env[k] = tmpDir;
  env.AMEM_NO_AUTO_OPEN = "1";
  env.AMEM_PERSONAL_HOME = tmpDir;
  env.AMEM_PERSONAL_DATA_DIR = dataDir;

  const launch = () => spawn(binary, ["--config", configPath, "up", "--port", String(port)], { env, stdio: "ignore" });
  let proc = launch();
  async function shutdown() {
    if (proc.exitCode !== null || proc.signalCode !== null) return;
    const done = once(proc, "exit");
    proc.kill();
    await done;
  }
  const tokenPath = path.join(dataDir, "daemon.token");
  const origin = `http://127.0.0.1:${port}`;
  const api = (route, method = "GET", body) =>
    httpJson(`${origin}/v1/${route}`, {
      method,
      headers: { Authorization: "Bearer " + fs.readFileSync(tokenPath, "utf8").trim() },
      body,
    });

  const report = { binary, ten_questions: [], local_vs_deep: {}, pollution_regression: [], dream_control: {}, live_check: null };

  try {
    const deadline = Date.now() + 30000;
    while (Date.now() < deadline && proc.exitCode === null) {
      if (fs.existsSync(tokenPath)) {
        try { await api("health"); break; } catch {}
      }
      await sleep(200);
    }

    // Register isolated log directory via personal API so transcript_read & dream trust logsDir
    await api("collector/sources", "PUT", [{ adapter: "codex", path: logsDir }]);
    await sleep(600);
    for (let i = 0; i < 20; i++) {
      try { await api("health"); break; } catch { await sleep(250); }
    }

    // 1. 10 Questions (local)
    for (const q of TEN_QUESTIONS) {
      report.ten_questions.push(evaluateQuestion(binary, configPath, env, port, q, false));
    }

    // A cross-directory question must never silently broaden a specified workspace.
    const scoped = evaluateQuestion(binary, configPath, env, port, {
      ...TEN_QUESTIONS[6], workspace: WORKSPACE_MAAS, expectUnanswerable: true,
    });
    report.scope_ok = scoped.verdict === "PASS";
    // 2. Local vs Deep comparison on Q4 & Q7
    report.local_vs_deep = {
      Q4_local: report.ten_questions[3],
      Q4_deep: evaluateQuestion(binary, configPath, env, port, TEN_QUESTIONS[3], true),
      Q7_local: report.ten_questions[6],
      Q7_deep: evaluateQuestion(binary, configPath, env, port, TEN_QUESTIONS[6], true),
    };

    // 3. Auto-dream OFF / ON / Repeat / Failure rollback
    const dreamOff = await api("personal/dream");
    await sleep(1000);
    const callsWhenOff = mockLlm.state.calls.length;

    await api("personal/dream", "PUT", {
      enabled: true, paused: false, idle_minutes: 5, interval_minutes: 30,
      lookback_hours: 24, max_input_tokens_per_run: 40000, max_sessions_per_run: 10, organize_wiki: false,
    });
    await api("personal/dream/run", "POST", {});
    let dreamAfterOn = await awaitCycle(api, d => d.status.total_runs > 0);
    const firstBatch = dreamAfterOn;
    // Drain budget leftovers before testing a repeat with no new input.
    for (let n = 0; n < 5 && dreamAfterOn.pending_preview.sessions; n++) {
      const previous = dreamAfterOn.status.total_runs;
      await api("personal/dream/run", "POST", {});
      dreamAfterOn = await awaitCycle(api, d => d.status.total_runs > previous);
    }
    if (dreamAfterOn.pending_preview.sessions) throw Error("Queue did not drain");
    const callsAfterFirst = mockLlm.state.calls.length;
    await api("personal/dream/run", "POST", {});
    const dreamAfterRepeat = await awaitCycle(api, d => d.status.last_outcome === "idle_nothing_pending");
    const callsAfterRepeat = mockLlm.state.calls.length;
    // Failure rollback check: HTTP 401 -> model_auth + auto-pause
    mockLlm.state.failStatus = 401;
    const failSid = "codex:dream-auth-fail-probe";
    const failLog = path.join(logsDir, "dream-auth-fail-probe.jsonl");
    writeCodexJsonl(failLog, failSid, WORKSPACE_AMEM, [
      ["user", "Configure retry backoff for payment webhook delivery in config.yaml."],
      ["assistant", "Set exponential backoff base to 500ms with max 5 retries and verified dead-letter queue behavior."],
    ], nowTs - 1500);
    {
      const db = new DatabaseSync(dbPath);
      db.prepare(
        `INSERT INTO sessions (session_id, agent_product, workspace_path, workspace_hash, mission, rolling_digest, status, started_at, last_active_at)
         VALUES (?, 'codex', ?, ?, 'Configure payment webhook retry backoff', '', 'idle', ?, ?)`,
      ).run(failSid, WORKSPACE_AMEM, workspaceKey(WORKSPACE_AMEM), nowTs - 1800, nowTs - 1200);
      db.prepare(
        `INSERT INTO ingest_cursors (source_path, adapter_name, session_id, byte_offset, file_sha256, updated_at)
         VALUES (?, 'codex', ?, ?, 'sha-fail', ?)`,
      ).run(failLog, failSid, fs.statSync(failLog).size, nowTs - 1200);
      db.prepare(`INSERT INTO external_session_sources (session_id, adapter, source_path, active) VALUES (?, 'codex', ?, 1)`).run(failSid, failLog);
      db.close();
    }
    await api("personal/dream/run", "POST", {});
    let dreamAfterFail = await api("personal/dream");
    for (let i = 0; i < 40 && (dreamAfterFail.status.running || !dreamAfterFail.status.last_error_code); i++) {
      await sleep(300);
      dreamAfterFail = await api("personal/dream");
    }

    await shutdown();
    proc = launch();
    let restarted;
    for (let attempt = 0; attempt < 100 && proc.exitCode === null; attempt++) {
      try { restarted = await api("personal/dream"); break; }
      catch { await sleep(150); }
    }
    if (!restarted) throw Error("Could not re-open the test workspace");
    const receipts = restarted.history ?? [];
    const entry = receipts.find(r => r.memories > 0);
    const facts = entry?.sources.flatMap(s => s.detail?.facts ?? []) ?? [];
    const persisted = fs.readFileSync(path.join(dataDir, "dream-history.json"), "utf8");
    report.dream_control = {
      history_ok: !restarted.history_unavailable && restarted.status.paused &&
        restarted.status.total_runs === dreamAfterFail.status.total_runs &&
        receipts.length === restarted.status.total_runs &&
        receipts[0]?.error === "model_auth" && entry?.usage?.input_tokens > 0 &&
        facts.some(f => f.fact.includes("SQLite WAL") && f.quote.includes("concurrent writes")) &&
        !persisted.includes("SQLite WAL") && !persisted.includes("mock-key"),
      off_enabled_default: dreamOff.settings.enabled,
      off_llm_calls: callsWhenOff,
      on_outcome: dreamAfterOn.status.last_outcome,
      on_sessions: firstBatch.status.last_sessions,
      on_memories: dreamAfterOn.status.total_memories,
      measured_usage: firstBatch.status.last_usage,
      on_llm_calls: callsAfterFirst,
      repeat_outcome: dreamAfterRepeat.status.last_outcome,
      repeat_new_calls: callsAfterRepeat - callsAfterFirst,
      fail_error_code: dreamAfterFail.status.last_error_code,
      fail_auto_paused: dreamAfterFail.status.paused,
    };

    // 4. Anti-summary-pollution regression on Q4 & Q7
    injectSummaryPollution(dbPath, logsDir, nowTs);
    for (const q of [TEN_QUESTIONS[3], TEN_QUESTIONS[6]]) {
      const r = evaluateQuestion(binary, configPath, env, port, q, false);
      r.id = `${q.id}-post-summary`;
      report.pollution_regression.push(r);
    }
  } finally {
    await shutdown();
    await mockLlm.close();
    try { fs.rmSync(tmpDir, { recursive: true, force: true }); } catch {}
  }

  // 5. Optional read-only live 47329 / CLI / MCP check
  if (livePort && liveDataDir) {
    const cliVer = spawnSync(binary, ["--version"], { encoding: "utf8" }).stdout.trim().replace(/^amem\s+/, "");
    const token = fs.readFileSync(path.join(liveDataDir, "daemon.token"), "utf8").trim();
    const health = await httpJson(`http://127.0.0.1:${livePort}/v1/health`, {
      headers: { Authorization: "Bearer " + token },
    });
    const liveEnv = { ...process.env, AMEM_PERSONAL_DATA_DIR: liveDataDir };
    const mcpInit = spawnSync(binary, ["mcp", "--port", String(livePort)], {
      env: liveEnv,
      input: JSON.stringify({
        jsonrpc: "2.0", id: 1, method: "initialize",
        params: { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "live-ver-check", version: "1" } },
      }) + "\n",
      encoding: "utf8",
      timeout: 15000,
    });
    const mcpVer = JSON.parse(mcpInit.stdout.split(/\r?\n/).find((l) => l.trim())).result.serverInfo.version;
    report.live_check = {
      cli_version: cliVer,
      daemon_version: health.version,
      mcp_version: mcpVer,
      matched: cliVer === health.version && health.version === mcpVer,
    };
  }

  const passCount = report.ten_questions.filter((r) => r.verdict === "PASS").length;
  const failCount = report.ten_questions.filter((r) => r.verdict === "FAIL").length;
  const pollutionFail = report.pollution_regression.filter((r) => r.verdict !== "PASS").length;
  const dc = report.dream_control;
  const dreamOk =
    dc.off_enabled_default === false &&
    dc.off_llm_calls === 0 &&
    dc.on_llm_calls >= 1 && dc.measured_usage?.input_tokens > 0 && dc.on_memories > 0 && dc.on_outcome === "completed" &&
    dc.repeat_new_calls === 0 && dc.repeat_outcome === "idle_nothing_pending" &&
    dc.fail_error_code === "model_auth" &&
    dc.fail_auto_paused === true && dc.history_ok === true;
  const direct = report.ten_questions.filter(r => r.direct).length;
  const traced = report.ten_questions.filter(r => r.traced).length;
  const comparisonOk = Object.values(report.local_vs_deep).every(r => r.verdict === "PASS");
  const gateOk = report.scope_ok && comparisonOk && direct >= 6 && passCount === TEN_QUESTIONS.length && pollutionFail === 0 && dreamOk &&
    (!report.live_check || report.live_check.matched);
  console.log({ direct, traced, answerable: 8 });

  report.summary = {
    direct, traced, answerable: 8,
    ten_questions_pass: passCount,
    ten_questions_fail: failCount,
    pollution_regression_pass: report.pollution_regression.length - pollutionFail,
    local_vs_deep_ok: comparisonOk,
    dream_control_ok: dreamOk,
    gate_passed: gateOk,
  };

  console.log(`=== Amem Personal Acceptance (${path.basename(binary)}) ===`);
  for (const r of report.ten_questions) {
    console.log(`${r.id.padEnd(4)} [${r.category}] ${r.verdict.padEnd(7)} src=${r.source.padEnd(14)} quote=${String(r.exact_quote).padEnd(5)} calls=${r.calls} | ${r.reason}`);
  }
  console.log("--- Anti-Summary-Pollution Regression ---");
  for (const r of report.pollution_regression) {
    console.log(`${r.id.padEnd(18)} ${r.verdict.padEnd(7)} src=${r.source.padEnd(14)} quote=${String(r.exact_quote).padEnd(5)} calls=${r.calls} | ${r.reason}`);
  }
  console.log("--- Auto-Dream Control (OFF / ON / Repeat / Fail) ---");
  console.log(JSON.stringify(dc));
  if (report.live_check) {
    console.log("--- Live 47329 / CLI / MCP Version Check ---");
    console.log(JSON.stringify(report.live_check));
  }
  console.log(`=== GATE: ${gateOk ? "PASS" : "FAIL"} (10Q: ${passCount}/10 PASS, ${failCount} FAIL | Pollution: ${2 - pollutionFail}/2 | Dream: ${dreamOk}) ===`);

  if (reportJson) {
    fs.mkdirSync(path.dirname(reportJson), { recursive: true });
    fs.writeFileSync(reportJson, JSON.stringify(report, null, 2), "utf8");
  }
  process.exit(gateOk ? 0 : 1);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
