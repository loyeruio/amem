import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { Agent } from "@mariozechner/pi-agent-core";
import { streamSimpleOpenAICompletions } from "@mariozechner/pi-ai/openai-completions";

const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const bridge = process.argv.includes("--mcp") ? createInterface({ input: process.stdin, crlfDelay: Infinity }) : null;
const incoming = bridge?.[Symbol.asyncIterator]();

try {
  const input = incoming ? (await incoming.next()).value : readFileSync(0, "utf8");
  const { system, prompt, max_tokens: maxTokens, stream_output: streamOutput, tools = [], tool_budget: toolBudget = 0 } = JSON.parse(input);
  const id = process.env.AMEM_PI_RUNTIME_MODEL;
  const baseUrl = process.env.AMEM_PI_RUNTIME_BASE_URL;
  const key = process.env.AMEM_PI_RUNTIME_KEY;
  if (!id || !baseUrl || !key || !system || !prompt) throw new Error("missing runtime input");
  const deepSeek = /deepseek/i.test(id);
  const deepSeekV4Gateway = /deepseek.*v4/i.test(id) && new URL(baseUrl).hostname !== "api.deepseek.com";
  const model = {
    id, name: id, baseUrl, provider: "amem-runtime", api: "openai-completions",
    reasoning: deepSeek, input: ["text"], contextWindow: 32768, maxTokens,
    cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
    ...(deepSeek ? { compat: { thinkingFormat: "deepseek", supportsDeveloperRole: false } } : {}),
  };
  const mcpTools = tools.map(({ name, description, inputSchema }) => ({
    name, label: name, description, parameters: inputSchema,
    async execute(callId, args) {
      send({ tool: { id: callId, name, args } });
      const { value, done } = await incoming.next();
      if (done) throw new Error("Amem tool bridge disconnected");
      const response = JSON.parse(value);
      if (response.id !== callId) throw new Error("Amem tool response did not match the request");
      if (response.error) throw new Error(response.error);
      return { content: [{ type: "text", text: response.text }], details: null };
    },
  }));
  let turns = 0;
  const agent = new Agent({
    initialState: { systemPrompt: system, model, tools: mcpTools, thinkingLevel: "off" },
    toolExecution: "sequential",
    getApiKey: () => key,
    streamFn: (model, context, options) => {
      if (bridge && ++turns > toolBudget + 2) throw new Error("Pi research step limit reached");
      if (bridge) send({ model_turn: true });
      return streamSimpleOpenAICompletions(model, context, {
        ...options, maxTokens,
        ...(deepSeekV4Gateway ? {
          // This compatibility route reads the chat template options for its visible answer mode.
          onPayload: (payload) => ({ ...payload, chat_template_kwargs: { enable_thinking: false, thinking: false } }),
        } : {}),
      });
    },
  });
  if (streamOutput) agent.subscribe((event) => {
    if (event.type === "message_update" && event.assistantMessageEvent.type === "text_delta") {
      send({ delta: event.assistantMessageEvent.delta });
    }
  });
  await agent.prompt(prompt);
  const reply = agent.state.messages.findLast((message) => message.role === "assistant");
  if (!reply || reply.stopReason === "error" || reply.stopReason === "aborted") {
    if (bridge) send({ failure: /\b(?:401|403)\b/.test(reply?.errorMessage || "") ? "PI_MODEL_AUTH" : "PI_MODEL_REQUEST" });
    throw new Error("no assistant result");
  }
  const text = reply.content.filter((part) => part.type === "text").map((part) => part.text).join("").trim();
  if (!text) throw new Error("empty reply");
  send({ text });
} catch {
  process.exitCode = 1;
} finally {
  bridge?.close();
  if (bridge) process.stdin.pause();
}
