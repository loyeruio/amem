export const guides = {
  "zh-CN": {
    description: "从查找一段旧对话开始。你可以留下一条带出处的记忆，也可以让接手的 Agent 自己查当时的决定。",
    sessions: "浏览会话",
    graph: "打开记忆观测台",
    models: "配置模型",
    contents: "目录",
    sections: [
      {
        id: "sessions", title: "查找会话和原文",
        steps: [
          "在会话页按标题或项目搜索。在左栏底部的 Harness 表盘切换来源。",
          "打开会话后可逐轮阅读。找不到会话时，在「个人设置 → Harness 目录」核对日志位置。原始日志缺失或工具只保留摘要时，可查看现有索引或摘要。",
        ],
        action: ["sources", "检查采集目录"],
      },
      {
        id: "notes", title: "写批注，整理 Wiki",
        steps: [
          "悬停在一轮消息上，点击复制旁的加号，也可双击消息来写批注。右侧「记忆批注」可跳回原文，卡片菜单里可以编辑或删除。",
          "在会话右上角菜单选择「整理本会话」，让语言模型提炼批注。已有批注时，选择「整理本会话 Wiki」，确认用量预估后开始。",
          "在「已收入 Wiki」切换当前会话关联的页面。打开 Wiki 后可以编辑、删除，也可以从出处跳回会话。",
        ],
      },
      {
        id: "observatory", title: "查记忆和看星图",
        steps: [
          "在记忆观测台搜关键词、项目名或 Wiki。展开结果可看相关会话和原文片段。点击星点也能查看详情。",
          "顶部可切换 2D、3D、节点规模和范围，点击底部图例可以突出一类节点或某个 Harness。Agent 通过 MCP 召回时，观测台也会显示活动。",
          "用右上角「＋记一条」手写记忆。涉及某个项目的结论需要绑定会话时，回到对应消息写批注。",
        ],
      },
      {
        id: "profile", title: "管理 AI 印象和协作规范",
        steps: [
          "在「AI 对你的印象」查看综合画像、各工具的印象和来源。配置语言模型后，可以重新提炼。",
          "协作规范可手动添加、采纳、编辑、停用或删除。启用的规范可通过 MCP 读取，也可以复制为 AGENTS.md。",
          "「导出印象卡片」支持个人印象和规范两种内容，预览后可下载 PNG 或复制图片。",
        ],
        action: ["profile", "打开 AI 印象"],
      },
      {
        id: "models", title: "配置模型和本机存储",
        steps: [
          "浏览会话、关键词搜索、读已有 Wiki 和手写批注可以直接用。语言模型用于提炼批注、Wiki 和 AI 印象，向量模型用于语义召回，重排模型可按需启用。",
          "在「模型配置」里填写 API 地址和模型名称，按供应商要求填写密钥。可先用「测试模型」检查配置。向量维度应与模型实际输出一致，只有接口接收 dimensions 时才勾选「向 API 指定输出维度」。",
          "已运行 Ollama 时可使用「查找本机 Ollama 模型」。使用托管模型会发送任务所需文本，整理前可检查用量并设置预算。",
          "「提示词」的改动从下次整理生效。「本机存储」可把资料库迁到新的空目录。历史批注会逐批调用语言模型，建议先试一段会话。",
        ],
      },
      {
        id: "mcp", title: "让另一个 Agent 接手",
        steps: [
          "在 Agent 的 MCP 配置中加入 stdio 服务，命令填 amem，参数填 mcp。保持本机 Amem 运行，并在新 Agent 中打开同一个项目。",
          "可让 Agent 找指定会话、核对某个决定的原文，再继续工作。也可以让它读取已启用的协作规范。",
        ],
        command: "codex mcp add amem -- amem mcp",
        example: "用 Amem 找到这个项目上次的 Claude Code 会话。核对当时的决定和已通过的测试，给出原文出处，再继续没完成的步骤。",
      },
    ],
  },
  en: {
    description: "Find a past conversation, save a note linked to its source, or let the next agent look up a decision as it takes over.",
    sessions: "Browse conversations",
    graph: "Open Memory Observatory",
    models: "Configure models",
    contents: "On this page",
    sections: [
      {
        id: "sessions", title: "Find conversations and messages",
        steps: [
          "Search by conversation title or project in Conversations. Use the dial at the bottom of the sidebar to switch Harnesses.",
          "Open a conversation to read its messages. If a conversation is missing, check its log path in Personal settings → Harness directories. If the source log is missing or the tool stores only summaries, Amem can show the available index or summary.",
        ],
        action: ["sources", "Check Harness directories"],
      },
      {
        id: "notes", title: "Take notes and organize Wiki pages",
        steps: [
          "Hover over a message and click the plus next to Copy, or double-click the message to write a note. Open the source from Memory notes, or use the note menu to edit or delete it.",
          "Select Annotate this conversation from the conversation menu to extract notes with a language model. When notes are available, choose Organize this conversation’s Wiki and review the estimate before starting.",
          "Use In Wiki to switch between pages linked to this conversation. Open a page to edit or delete it, or follow a source to the conversation.",
        ],
      },
      {
        id: "observatory", title: "Search memories and explore the star map",
        steps: [
          "Search by keyword, project name, or Wiki in Memory Observatory. Expand results to see related conversations and excerpts. Select a star for more details.",
          "Switch between 2D and 3D or change the graph scope and node count from the toolbar. Select a legend item to highlight a node type or Harness. The observatory also shows recall activity from agents using MCP.",
          "Use Add memory to save a note from the observatory. To link a project decision to a conversation, write the note on the relevant message.",
        ],
      },
      {
        id: "profile", title: "Manage AI impressions and guidelines",
        steps: [
          "Open AI Impressions to see a combined profile and individual impressions with sources. Configure a language model to regenerate them.",
          "Add, adopt, edit, disable, or remove collaboration guidelines. Agents can read active guidelines through MCP, and you can copy them as AGENTS.md.",
          "Use Export PNG card to preview a profile or guidelines card, then download the PNG or copy the image.",
        ],
        action: ["profile", "Open AI Impressions"],
      },
      {
        id: "models", title: "Configure models and local storage",
        steps: [
          "Browse conversations, run keyword searches, read existing Wiki pages, and write notes without a model. A language model extracts notes and generates Wiki pages and impressions. An embedding model enables semantic recall. Reranking is optional.",
          "In Models, enter the API base URL, model name, and any required key. Use Test model to check the draft before saving. Set the embedding dimensions to match the actual model output. Send the dimensions parameter only if the provider accepts it.",
          "Use Find local Ollama models if Ollama is running. Hosted providers receive the text needed for the task. Review the estimate and set a budget before model jobs.",
          "Prompt changes apply to later runs. Use Local storage to move the library to a new empty folder. Historical annotation makes model calls in batches, so try one conversation first.",
        ],
      },
      {
        id: "mcp", title: "Let another agent take over",
        steps: [
          "Add a stdio MCP server to your agent with amem as the command and mcp as the argument. Keep Amem running locally and open the same project in the new agent.",
          "Ask the agent to find a specific conversation and verify a decision against its source before continuing. It can also read your active collaboration guidelines.",
        ],
        command: "codex mcp add amem -- amem mcp",
        example: "Use Amem to find the last Claude Code conversation for this project. Verify the decisions and completed checks, link the source messages, and continue the next unfinished step.",
      },
    ],
  },
};
