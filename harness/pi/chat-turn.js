import { connectModel } from "./connect.js";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { Agent } from "@mariozechner/pi-agent-core";
import { streamSimpleOpenAICompletions } from "@mariozechner/pi-ai/openai-completions";

const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const bridge = process.argv.includes("--mcp") ? createInterface({ input: process.stdin, crlfDelay: Infinity }) : null;
const incoming = bridge?.[Symbol.asyncIterator]();

function streamFromJson(completion) {
  const choices = completion.choices.map(({ index, message, finish_reason }) => ({
    index,
    finish_reason,
    delta: {
      ...message,
      ...(Array.isArray(message?.tool_calls) ? {
        tool_calls: message.tool_calls.map((tool, index) => ({ ...tool, index })),
      } : {}),
    },
  }));
  const chunk = { ...completion, object: "chat.completion.chunk", choices };
  const event = "data: " + JSON.stringify(chunk) + "\n\ndata: [DONE]\n\n";
  return new Response(event, { headers: { "Content-Type": "text/event-stream" } });
}

let gatewayFailure;
if (bridge) {
  const fetchRequest = globalThis.fetch.bind(globalThis);
  globalThis.fetch = async (...args) => {
    gatewayFailure = undefined;
    let response;
    try {
      response = await connectModel(fetchRequest, ...args);
    } catch (error) {
      gatewayFailure = "PI_MODEL_CONNECTION";
      throw error;
    }
    if (!response.ok) {
      gatewayFailure = response.status === 401 || response.status === 403 ? "PI_MODEL_AUTH"
        : response.status >= 500 ? "PI_MODEL_HTTP_" + response.status
        : "PI_MODEL_REJECTED";
      return response;
    }
    const media = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase();
    if (media === "application/json") {
      try {
        const completion = await response.json();
        if (Array.isArray(completion.choices) && completion.choices.length
            && completion.choices.every((choice) => choice?.message)) {
          return streamFromJson(completion);
        }
      } catch {
        // Propagate a small diagnostic instead of the provider's response body.
      }
      gatewayFailure = "PI_MODEL_GATEWAY_RESPONSE";
      throw new Error(gatewayFailure);
    }
    if (media === "text/html") {
      gatewayFailure = "PI_MODEL_GATEWAY_RESPONSE";
      await response.body?.cancel();
      throw new Error(gatewayFailure);
    }
    return response;
  };
}

try {
  const input = incoming ? (await incoming.next()).value : readFileSync(0, "utf8");
  const { system, prompt, max_tokens: maxTokens, stream_output: streamOutput, tools = [], tool_budget: toolBudget = 0,
    input_budget: inputBudget } = JSON.parse(input);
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
  let spent = 0;
  let reserved = 0;
  let budgetStopped = false;
  let modelDeadline;
  const agent = new Agent({
    initialState: { systemPrompt: system, model, tools: mcpTools, thinkingLevel: "off" },
    toolExecution: "sequential",
    getApiKey: () => key,
    streamFn: (model, context, options) => {
      if (bridge && ++turns > toolBudget + 2) throw new Error("Pi research step limit reached");
      modelDeadline = bridge ? AbortSignal.timeout(100_000) : undefined;
      const signal = modelDeadline && options.signal
        ? AbortSignal.any([modelDeadline, options.signal])
        : modelDeadline ?? options.signal;
      return streamSimpleOpenAICompletions(model, context, {
        ...options, maxTokens, signal,
        ...(bridge ? { maxRetries: 0 } : {}),
        onPayload(payload) {
          if (bridge) {
            const estimate = Buffer.byteLength(JSON.stringify({ messages: payload.messages, tools: payload.tools }), "utf8") + 64;
            if (inputBudget != null && spent + estimate > inputBudget) {
              budgetStopped = true;
              throw new Error("INPUT_TOKEN_BUDGET_REACHED");
            }
            reserved = estimate;
            spent += estimate;
            send({ model_turn: true, estimated_input_tokens: estimate });
          }
          return deepSeekV4Gateway ? { ...payload, chat_template_kwargs: { enable_thinking: false, thinking: false } } : payload;
        },
      });
    },
  });
  if (bridge) agent.subscribe((event) => {
    if (event.type !== "message_end" || event.message.role !== "assistant" || reserved === 0) return;
    const usage = event.message.usage;
    if (usage?.totalTokens > 0) {
      const input = usage.input + usage.cacheRead + usage.cacheWrite;
      spent += input - reserved;
      send({ usage: {
        prompt_tokens: input,
        completion_tokens: usage.output,
        // The Pi transport does not distinguish an absent cache field from zero.
        ...(usage.cacheRead > 0 ? { prompt_cache_hit_tokens: usage.cacheRead } : {}),
      } });
    }
    reserved = 0;
  });
  if (streamOutput) agent.subscribe((event) => {
    if (event.type === "message_update" && event.assistantMessageEvent.type === "text_delta") {
      send({ delta: event.assistantMessageEvent.delta });
    }
  });
  await agent.prompt(prompt);
  const reply = agent.state.messages.findLast((message) => message.role === "assistant");
  if (!reply || reply.stopReason === "error" || reply.stopReason === "aborted") {
    if (bridge) send({ failure: budgetStopped ? "INPUT_TOKEN_BUDGET_REACHED"
      : modelDeadline?.aborted ? "LLM_TIMEOUT: Pi model turn exceeded its deadline"
      : gatewayFailure ?? (/\b(?:401|403)\b/.test(reply?.errorMessage || "") ? "PI_MODEL_AUTH" : "PI_MODEL_REQUEST") });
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
