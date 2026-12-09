function textResult(text, details) {
  return { content: [{ type: "text", text }], details };
}

export function registerWikiCurator(pi, client) {
  pi.registerTool({
    name: "wiki_read_section",
    label: "Read amem Wiki section",
    description: "按章节读取 amem Wiki，避免把完整页面加载进主对话。",
    promptSnippet: "Read one amem Wiki page or section",
    promptGuidelines: ["Use wiki_read_section when recalled Wiki headings match the current task; prefer a specific section over a full page."],
    parameters: {
      type: "object",
      properties: {
        slug: { type: "string", description: "Wiki slug，例如 global/local-env-docker" },
        section: { type: "string", description: "可选的 Markdown 章节标题" },
      },
      required: ["slug"],
      additionalProperties: false,
    },
    async execute(_toolCallId, params, signal) {
      const result = await client.readWikiSection(params.slug, params.section, signal);
      const heading = result.section ? ` / ${result.section}` : "";
      return textResult(`# ${result.title}${heading}\n\n${result.content}`, result);
    },
  });

  pi.registerTool({
    name: "memory_reinforce",
    label: "Adjust amem memory weight",
    description: "根据记忆是否真正有帮助，对 amem 记忆执行正向强化或负向降权。",
    promptSnippet: "Reinforce or downweight an amem memory",
    promptGuidelines: ["Use memory_reinforce only after concrete evidence shows that a memory was useful or stale."],
    parameters: {
      type: "object",
      properties: {
        target_id: { type: "string", description: "召回结果中的 memory ID" },
        signal: { type: "string", enum: ["positive", "negative"], description: "positive 强化，negative 降权" },
      },
      required: ["target_id", "signal"],
      additionalProperties: false,
    },
    async execute(_toolCallId, params, signal, _onUpdate, ctx) {
      const result = await client.reinforce({
        targetId: params.target_id,
        signal: params.signal,
        targetType: "memory",
      }, ctx, signal);
      return textResult(`记忆调权完成：base_activation=${result.new_base_activation}，updated_edges=${result.updated_edges}`, result);
    },
  });
}
