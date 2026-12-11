export const guides = {
  "zh-CN": {
    description: "查旧对话、给结论留出处、让另一个 Agent 接手。可以从已经保存在本机的记录开始。",
    sessions: "浏览会话",
    graph: "打开记忆观测台",
    models: "配置模型",
    contents: "目录",
    sections: [
      {
        id: "scenarios", title: "四个常用场景",
        entries: [
          ["找回以前的决定", "在会话页搜项目名或标题。留过批注的话，也可以在记忆观测台搜关键词，点出处就能回到当时那一轮，核对为什么这么定。"],
          ["让另一个 Agent 接手", "从 Claude Code 换到 Codex 或 Antigravity 时，在新 Agent 里接入 Amem MCP。让它先查上次的决定、已验证的结果和下一步，再继续。Amem 可以直接提供可读的原文。"],
          ["把解决办法留给下一次", "修好一个反复出现的问题后，在关键回复下写批注。可以让接入 MCP 的 Agent 起草 Wiki，经你确认后保存。也可以用 Amem 的语言模型整理。下次按问题就能找到做法和出处。"],
          ["记得意思，想不起原词", "例如用「上线后怎么确认恢复正常」搜索。配置向量模型后，措辞不同的「发布验收」记忆也有机会被召回。"],
        ],
      },
      {
        id: "sessions", title: "查找会话和原文",
        steps: [
          "在会话页按标题或项目搜索。在左栏底部的 Harness 表盘切换来源。",
          "打开会话后可逐轮阅读。找不到会话时，在「个人设置 → Agent 来源」核对日志位置。原始日志缺失或工具只保留摘要时，可查看现有索引或摘要。",
        ],
        action: ["sources", "检查采集目录"],
      },
      {
        id: "coverage", title: "我的 Agent 能读到哪些记录？",
        entries: [
          ["可读本地对话", "Codex、Claude Code、DeepSeek Harness、Cursor、Grok Build、Gemini CLI、Antigravity、Kiro、OpenCode、GitHub Copilot、Cline、WorkBuddy、CodeBuddy 和 Qoder 都可读取支持格式的本地对话。"],
          ["更多本地来源", "也支持 Qwen Code、千问办公、Kimi Code、Kimi Work、iFlow、CoStrict、QClaw、OpenClaw、Hermes、ZCode、MiMo Code 和 MiniMax Code。"],
          ["只能读到一部分", "TRAE 只提供本地摘要；Claude Code 只剩历史输入文件时，只能读到你的发言。Pi Agent 和 Roo Code 已配置采集路径，可读范围取决于写出的记录格式。"],
          ["我的工具不在名单里", "豆包办公、通义灵码等暂未接入本地日志。能调用 MCP 的 Agent 即使没有本地会话，也可经你确认写署名短评、保存普通记忆。有可核验的原文才能写逐轮批注，写会话 Wiki 需要已有会话。"],
        ],
        action: ["sources", "查看我这台电脑的结果"],
      },
      {
        id: "notes", title: "写批注，整理 Wiki",
        steps: [
          "悬停在一轮消息上，点击复制旁的加号，也可双击消息来写批注。右侧「记忆批注」可跳回原文，卡片菜单里可以编辑或删除。",
          "让接入 MCP 的 Agent 先写好批注或 Wiki 草稿，经你确认后保存。也可在会话菜单选择「整理本会话」或「整理本会话 Wiki」，由 Amem 的模型处理，开始前可以核对范围和用量。",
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
          "点击「分享」，滚轮翻看各 Agent 的印象卡，也可以切换到协作规范。当前卡片可下载为 PNG 或复制为图片。",
        ],
        action: ["profile", "打开 AI 印象"],
      },
      {
        id: "model-options", title: "配模型，能多做什么？",
        entries: [
          ["不配置模型", "浏览会话、按关键词查记忆、手写批注、读已有 Wiki。接入 MCP 后，Agent 可以读原文，用自己的模型整理。你确认后，它能把批注和新会话 Wiki 写入 Amem。"],
          ["语言模型 · 帮你整理", "Amem 可一键从长会话提炼批注、整理 Wiki，也能生成 AI 印象和协作规范建议。整理会处理所选历史内容。用云端模型时，相关文本会发给服务商并可能计费。"],
          ["向量模型 · 换个说法也能找", "按含义找已保存的记忆。记不清当时用的词，也有机会找到讲的是同一件事的条目。"],
          ["重排模型 · 把相关结果放前面", "可选。深度召回候选较多时，进一步调整顺序，减少翻找。"],
        ],
        action: ["models", "配置模型"],
      },
      {
        id: "models", title: "配置模型和本机存储",
        steps: [
          "在「模型配置」里填写 API 地址和模型名称，按供应商要求填写密钥。可先用「测试模型」检查配置。向量维度应与模型实际输出一致，只有接口接收 dimensions 时才勾选「向 API 指定输出维度」。",
          "已运行 Ollama 时可使用「查找本机 Ollama 模型」。使用托管模型会发送任务所需文本，整理前可检查用量并设置预算。",
          "「提示词」的改动从下次整理生效。「本机存储」可把资料库迁到新的空目录。历史批注会逐批调用语言模型，建议先试一段会话。",
        ],
      },
      {
        id: "mcp", title: "让另一个 Agent 接手",
        steps: [
          "运行下面的命令接入已检测到的 Codex、Claude Code、Cursor 或 Gemini CLI。重新打开 Agent，保持本机 Amem 运行，并在新 Agent 中打开同一个项目。",
          "可让 Agent 找指定会话、核对某个决定的原文，再继续工作。也可以让它读取已启用的协作规范。",
          "让 Agent 整理一段会话时，先看它准备写的批注和 Wiki 草稿。你确认后，它可以把批注挂到原轮次，并新建会话 Wiki。这个流程使用 Agent 自己的模型。",
          "如果改用 Amem 的一键整理，先让 Agent 展示将处理的会话、材料和用量预估，然后再确认。托管模型会收到任务所需文本，处理长会话可能产生费用。生成结果请对照出处检查。",
        ],
        command: "amem install-mcp all",
        example: "用 Amem 找到这个项目上次的 Claude Code 会话。核对当时的决定和已通过的测试，给出原文出处，再继续没完成的步骤。",
      },
    ],
  },
  en: {
    description: "Start with the records already on your computer. Find a past conversation, save a decision with its source, or hand work to another agent.",
    sessions: "Browse conversations",
    graph: "Open Memory Observatory",
    models: "Configure models",
    contents: "On this page",
    sections: [
      {
        id: "scenarios", title: "Four everyday scenarios",
        entries: [
          ["Check an earlier decision", "Search Conversations by project or title. If you left a note, look it up by keyword in Memory Observatory and open the linked turn to see why the decision was made."],
          ["Hand work to another agent", "When moving from Claude Code to Codex or Antigravity, connect Amem MCP in the new agent. Ask it to check the last decision, what passed, and what remains before it continues. Amem can return the available source messages."],
          ["Keep a fix for next time", "After fixing a recurring issue, add a note to the key reply. An agent connected through MCP can draft and save a Wiki with your approval. You can also use Amem’s language model. Later, search for the fix and its sources."],
          ["Search when the exact words escape you", "Try searching for “how did we check everything worked after release?” With an embedding model, a saved memory titled “release verification” can still come up."],
        ],
      },
      {
        id: "sessions", title: "Find conversations and messages",
        steps: [
          "Search by conversation title or project in Conversations. Use the dial at the bottom of the sidebar to switch Harnesses.",
          "Open a conversation to read its messages. If a conversation is missing, check its log path in Personal settings → Agent sources. If the source log is missing or the tool stores only summaries, Amem can show the available index or summary.",
        ],
        action: ["sources", "Check local Agent sources"],
      },
      {
        id: "coverage", title: "Which Agent conversations can I read?",
        entries: [
          ["Local dialogue", "Codex, Claude Code, DeepSeek Harness, Cursor, Grok Build, Gemini CLI, Antigravity, Kiro, OpenCode, GitHub Copilot, Cline, WorkBuddy, CodeBuddy and Qoder support local dialogue in recognized formats."],
          ["More local sources", "Qwen Code, Qwen Work, Kimi Code, Kimi Work, iFlow, CoStrict, QClaw, OpenClaw, Hermes, ZCode, MiMo Code and MiniMax Code also have local readers."],
          ["Partial records", "TRAE provides local summaries. If only Claude Code’s input history survives, you can read your own messages. Pi Agent and Roo Code have collector paths; readable turns depend on the log format."],
          ["My client isn’t listed", "Doubao Office and Lingma are among the clients without a local reader. An MCP client can sign an impression or save a memory with your approval, even without a local session. A turn note needs verifiable dialogue, and a session Wiki needs an indexed session."],
        ],
        action: ["sources", "Check this computer"],
      },
      {
        id: "notes", title: "Take notes and organize Wiki pages",
        steps: [
          "Hover over a message and click the plus next to Copy, or double-click the message to write a note. Open the source from Memory notes, or use the note menu to edit or delete it.",
          "A connected agent can draft notes or a Wiki and save them with your approval. You can also choose Annotate this conversation or Organize this conversation’s Wiki to use Amem’s model. Review the scope and estimate before starting.",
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
          "Select Share and scroll through individual Agent impressions, or switch to collaboration guidelines. Download or copy the current card as a PNG.",
        ],
        action: ["profile", "Open AI Impressions"],
      },
      {
        id: "model-options", title: "What do models add?",
        entries: [
          ["Without a model", "Read conversations, search memories by keyword, write notes, and browse Wiki pages. A connected agent can also read the source, draft notes and a Wiki with its own model, and save them with your approval."],
          ["Language model · Summarize what matters", "Amem can extract notes from long chats, organize their Wiki, and generate impressions and suggested guidelines. These jobs process the selected history. Hosted providers receive the relevant text and may charge for it."],
          ["Embedding model · Search by meaning", "Find saved memories that mean the same thing, even when you remember different words."],
          ["Reranker · Bring relevant results forward", "Optional. When deep recall returns many candidates, reranking can put the more relevant results closer to the top."],
        ],
        action: ["models", "Configure models"],
      },
      {
        id: "models", title: "Configure models and local storage",
        steps: [
          "In Models, enter the API base URL, model name, and any required key. Use Test model to check the draft before saving. Set the embedding dimensions to match the actual model output. Send the dimensions parameter only if the provider accepts it.",
          "Use Find local Ollama models if Ollama is running. Hosted providers receive the text needed for the task. Review the estimate and set a budget before model jobs.",
          "Prompt changes apply to later runs. Use Local storage to move the library to a new empty folder. Historical annotation makes model calls in batches, so try one conversation first.",
        ],
      },
      {
        id: "mcp", title: "Let another agent take over",
        steps: [
          "Run the command below to register Amem with detected installs of Codex, Claude Code, Cursor, or Gemini CLI. Reopen your agent, keep Amem running, and open the same project.",
          "Ask the agent to find a specific conversation and verify a decision against its source before continuing. It can also read your active collaboration guidelines.",
          "When asking the agent to summarize a chat, review its proposed notes and Wiki before approving. It can pin a note to the original turn and create a Wiki with content drafted using its own model.",
          "For one-click organization in Amem, have the agent show the conversation, source material, and usage estimate before you approve. Hosted models receive the text needed for the task, and processing a long conversation may incur charges. Check generated results against their sources.",
        ],
        command: "amem install-mcp all",
        example: "Use Amem to find the last Claude Code conversation for this project. Verify the decisions and completed checks, link the source messages, and continue the next unfinished step.",
      },
    ],
  },
};
