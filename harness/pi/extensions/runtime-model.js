export default function runtimeModel(pi) {
  const id = process.env.AMEM_PI_RUNTIME_MODEL;
  const baseUrl = process.env.AMEM_PI_RUNTIME_BASE_URL;
  const apiKey = process.env.AMEM_PI_RUNTIME_KEY;
  if (!id || !baseUrl || !apiKey) return;
  const deepSeek = /deepseek/i.test(id);
  pi.registerProvider("amem-runtime", {
    baseUrl, apiKey, api: "openai-completions",
    models: [{
      id, name: id, reasoning: deepSeek, input: ["text"], contextWindow: 32768, maxTokens: 6500,
      cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 },
      ...(deepSeek ? { compat: { thinkingFormat: "deepseek", supportsDeveloperRole: false } } : {}),
    }],
  });
}
