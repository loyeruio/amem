export const guides = {
  "zh-CN": {
    description: "换了 AI，还得把前情再讲一遍吗？先试着查一段旧对话，不用在 Amem 里配模型。",
    sessions: "浏览会话",
    graph: "打开记忆观测台",
    models: "配置模型",
    contents: "目录",
    overview: "回到第一步",
    next: "下一步",
    back: "上一页",
    missing: "没找到对话？",
    review: "打开项目记忆",
    profile: "打开 AI 印象",
    sources: "检查 Agent 来源",
    start: "第一次使用",
    more: "日常使用",
    advanced: "可选设置",
    help: "排查问题",
    mcp: {
      title: "接入 MCP",
      hint: "让另一个 Agent 查找旧对话",
      distinction: "本机抽查只检查日志。要确认 MCP 接入成功，请让目标 Agent 实际查一次。",
      agent: "接入哪个 Agent",
      all: "全部已检测到的 Agent",
      mode: "命令用途",
      preview: "预览命令",
      install: "安装命令",
      previewHint: "预览不会写入。需要时在终端运行，检查配置文件和冲突。",
      installHint: "在终端运行后会写入所选 Agent 的 MCP 配置。保持 Amem 运行，重新打开 Agent。",
      shell: "Windows 请使用 PowerShell。",
      full: "查看完整命令（含本机路径）",
      unavailable: "暂时无法获取本机接入命令。请检查 Amem 是否正在运行，再重新打开此页。",
      verify: "在目标 Agent 中打开同一个项目，试试这样问",
      request: "先确认你有 Amem 的 session_peek 工具。没有就告诉我需要重连，别猜。有就列出最近一段会话，用 session_read 核对一句原话并注明出处。空库请直说。",
      copyRequest: "复制提问",
      copied: "已复制",
      manual: "复制失败，请展开完整命令或选中文字手动复制。",
    },
    sections: [
      {
        id: "sessions",
        menu: "找旧对话",
        title: "先找到一段你熟悉的对话",
        lead: "比如，你和 WorkBuddy 商量过怎么改登录页，今天想让 Codex 接着做。先找出当时拍板的那句话，等会儿看看 Codex 查到的跟你记得的一不一样。",
        steps: [
          "打开「会话」，搜项目名或标题。来源选 WorkBuddy，或者你当时用的工具。",
          "点开那段对话，找一句你记得的原话。能读到这一轮，就可以试下一步了。"
        ]
      },
      {
        id: "observatory",
        menu: "点亮星图",
        title: "先点亮一颗自己的星",
        lead: "找到刚才那句有用的话，给它写条批注。比如「发布前要测一次断网重连」。保存后，星图里就有了第一条记忆。",
        steps: [
          "还没写过批注？空白星图里可以先转动示例、点开节点。示例和自己的记录分开。",
          "想自动整理，先配好语言模型，再预览最近最多 3 段会话。确认发送范围和用量后再开始。"
        ]
      },
      {
        id: "profile",
        menu: "第一张印象卡",
        title: "一起做过事的 AI，怎么评价你？",
        lead: "可以先看一张示例卡。要换成自己的，让聊过的 Agent 挑一件它记得的事，写一句署名短评。",
        steps: [
          "打开「AI 印象」复制提示词，发给接入 MCP 的 Agent。确认后保存，可附 MBTI 协作类型。Amem 无需另配模型。",
          "想看多个 AI 的共同印象，再配置语言模型。你可以从六维观察回看原话，也可以把长期约定写进协作规范。"
        ]
      },
      {
        id: "mcp",
        menu: "接入新工具",
        title: "让新 Agent 自己查",
        lead: "选你接下来要用的 Agent。MCP 让它能向本机的 Amem 查记录，不用你来回复制聊天内容。"
      },
      {
        id: "review",
        menu: "核对决定",
        title: "它找到的是最后的决定吗？",
        lead: "有时第一版方案写得最详细，最后却是你随口说了一句「还是按原来的来」。",
        steps: [
          "让 Agent 把出处和后面改过主意的地方一起列出来。只看到摘要时，请它说清楚还缺什么。",
          "打开「项目记忆」，选中项目，在「工作审阅」里按任务核对原话、改动和检查结果。",
          "如果它没找到，先让它按项目名和当时用过的词再查一次，再检查来源。"
        ]
      },
      {
        id: "notes",
        menu: "留批注与 Wiki",
        title: "下次别再把这段翻一遍了",
        lead: "找到那条关键回复后，可以把结论留在原话旁边。",
        steps: [
          "在一轮消息旁点加号，或双击消息。写下最后怎么定的、为什么。右侧「记忆批注」能跳回原文。",
          "内容跨了好几轮？让接入 MCP 的 Agent 用它自己的模型起草批注和会话 Wiki。看过草稿、确认后再保存。",
          "在「已收入 Wiki」里打开页面，可以改内容，也能沿着出处回到那段会话。"
        ]
      },
      {
        id: "model-options",
        menu: "选不选模型",
        title: "我需要再配一个模型吗？",
        lead: "查会话、写批注、让 Agent 找出处，都可以先不配。",
        entries: [
          [
            "直接用现有 Agent",
            "通过 MCP 查旧对话、起草批注和 Wiki。用的是 Agent 自己的模型。"
          ],
          [
            "想让 Amem 一键整理",
            "语言模型能提炼会话、整理 Wiki 和生成印象。使用云端模型会发送所选文本，可能计费。"
          ],
          [
            "记不住原词",
            "向量模型能按含义找记忆。向量维度按模型实际输出填写。"
          ],
          [
            "结果太多",
            "重排模型可把更相关的候选结果往前放。"
          ]
        ]
      },
      {
        id: "models",
        menu: "试一次整理",
        title: "先拿一段会话试试整理",
        lead: "如果只是想试试效果，先挑一段内容熟悉、方便核对的短对话。",
        steps: [
          "在「模型配置」填写地址、模型名和所需密钥，测试后保存。本机运行了 Ollama，也可以直接查找模型。",
          "打开一段会话，在菜单选「整理本会话」或「整理本会话 Wiki」。确认发送范围和预算，再对照原文检查结果。",
          "「历史批注」会批量处理旧会话，可能产生较高费用。让 Agent 调用一键整理前，也请它先列出范围和预计用量，确认后再开始。可先在「提示词」调整下次整理的要求。需要迁移资料库时，到「本机存储」选择空目录。"
        ]
      },
      {
        id: "coverage",
        menu: "找不到原文",
        title: "找不到对话，先检查这里",
        lead: "打开「Agent 来源」，看本机实际找到了什么。只有索引时，检查日志是否换了目录。工具没把原文存到本机时，Amem 也无法补出原话。",
        entries: [
          ["可读本地对话", "Codex、Claude Code、DeepSeek Harness、Cursor、Grok Build、Gemini CLI、Antigravity、Kiro、OpenCode、GitHub Copilot、Cline、WorkBuddy、CodeBuddy 和 Qoder 都可读取支持格式的本地对话。"],
          ["更多本地来源", "也支持 Qwen Code、千问办公、Kimi Code、Kimi Work、iFlow、CoStrict、QClaw、OpenClaw、Hermes、ZCode、MiMo Code 和 MiniMax Code。"],
          ["只能读到一部分", "TRAE 只提供本地摘要；Claude Code 只剩历史输入文件时，只能读到你的发言。Pi Agent 和 Roo Code 已配置采集路径，可读范围取决于写出的记录格式。"],
          ["我的工具不在名单里", "豆包办公、通义灵码等暂未接入本地日志。能调用 MCP 的 Agent 即使没有本地会话，也可经你确认写署名短评、保存普通记忆。有可核验的原文才能写逐轮批注，写会话 Wiki 需要已有会话。"],
        ],
      },
    ],
  },
  en: {
    description: "Switching agents? Try one handoff with a conversation you already have. No Amem model required.",
    sessions: "Browse conversations",
    graph: "Open Memory Observatory",
    models: "Configure models",
    contents: "On this page",
    overview: "First step",
    next: "Next",
    back: "Back",
    missing: "Missing a chat?",
    review: "Open Project memory",
    profile: "Open AI Impressions",
    sources: "Check Agent sources",
    start: "First steps",
    more: "Everyday use",
    advanced: "Optional setup",
    help: "Troubleshooting",
    mcp: {
      title: "Connect via MCP",
      hint: "Let another agent look up old conversations",
      distinction: "Local checks only sample logs. Ask the target agent to look up a conversation to verify its MCP connection.",
      agent: "Target agent",
      all: "All detected agents",
      mode: "Command type",
      preview: "Preview",
      install: "Install",
      previewHint: "Optional. Run this command in a terminal to inspect changes without writing.",
      installHint: "Running this command writes the selected MCP settings. Keep Amem running and restart your agent.",
      shell: "Use PowerShell on Windows.",
      full: "Show full command with local paths",
      unavailable: "The local command is unavailable. Check that Amem is running and reopen this page.",
      verify: "Open the same project in your agent and ask",
      request: "Check for Amem session_peek. If unavailable, ask me to reconnect. Otherwise list a recent session and cite one original line via session_read. Report an empty library honestly.",
      copyRequest: "Copy question",
      copied: "Copied",
      manual: "Couldn’t copy. Expand the command or select the text to copy it manually.",
    },
    sections: [
      {
        id: "sessions",
        menu: "Find a chat",
        title: "Find a conversation you remember",
        lead: "Say you settled on a plan in WorkBuddy and want to continue in Codex. Pick a decision you remember so you can check what Codex finds.",
        steps: [
          "Open Conversations and search by project or title. Choose the tool you used in the source filter.",
          "Open the conversation and look for a sentence you remember. If you can read that turn, try the next step."
        ]
      },
      {
        id: "observatory",
        menu: "Light up the map",
        title: "Make the first star yours",
        lead: "Add a note to a useful message, such as “Test reconnecting before release”. Saving it gives you a memory on the map.",
        steps: [
          "Explore the example on an empty map. Rotate it and pick a star. Examples stay separate from your records.",
          "For automatic notes, set up a language model. Preview up to three recent conversations and review the scope and usage before starting."
        ]
      },
      {
        id: "profile",
        menu: "First card",
        title: "How does your Agent see you?",
        lead: "Preview a card, then ask an Agent to describe a moment from your work together.",
        steps: [
          "Copy the prompt from AI impressions to a connected Agent. Review the signed note and optional MBTI style. No Amem model is required.",
          "For a combined portrait, configure a language model. Check the original quotes behind observations and keep ongoing agreements in your guidelines."
        ]
      },
      {
        id: "mcp",
        menu: "Connect",
        title: "Let the new agent look it up",
        lead: "Pick the agent you want to work with next. MCP lets it ask Amem for local records without you having to paste the conversation."
      },
      {
        id: "review",
        menu: "Check a decision",
        title: "Did it find the final decision?",
        lead: "An early proposal might fill a whole page. A later “let’s keep the old version” can change the outcome.",
        steps: [
          "Ask for the source and any later change of plan. If only a summary is available, ask what is missing.",
          "In Project memory, choose the project. Open Work review to check the request, changes and recorded checks.",
          "If the agent draws a blank, try the project name and a phrase you used. Then check the source."
        ]
      },
      {
        id: "notes",
        menu: "Notes and Wiki",
        title: "Save the answer for next time",
        lead: "Keep a short note next to the reply that settled the question.",
        steps: [
          "Click the plus beside a message or double-click it. Note the decision and why it stuck. Use the notes panel to jump back.",
          "For longer threads, ask your connected agent to draft notes and a conversation Wiki with its own model. Review the draft before saving.",
          "Open the linked Wiki to edit the page or follow its citations back to the conversation."
        ]
      },
      {
        id: "model-options",
        menu: "Model choices",
        title: "Do I need another model?",
        lead: "Reading, writing notes and asking an agent to find a source all work without an Amem model.",
        entries: [
          [
            "Use your agent",
            "Connect via MCP to find conversations and draft notes or Wiki pages with the agent’s own model."
          ],
          [
            "Organize in Amem",
            "A language model can generate notes, Wiki pages and impressions. Hosted models receive selected text and may charge you."
          ],
          [
            "Search by meaning",
            "An embedding model matches related wording. Use its actual output dimensions."
          ],
          [
            "Sort many matches",
            "An optional reranker can bring more relevant results to the top."
          ]
        ]
      },
      {
        id: "models",
        menu: "Try a run",
        title: "Try organizing one conversation",
        lead: "Start with something short and familiar so you can check the result.",
        steps: [
          "In Model settings, enter the endpoint, model name and any required key. Test and save. You can also discover local Ollama models.",
          "Open a conversation menu and choose to organize that conversation or its Wiki. Review the scope and budget, then compare the result with the source.",
          "Bulk history processing can be costly. Ask your agent to show scope and cost before you approve a run. Adjust prompts for future runs first. Local storage lets you move the library to an empty folder."
        ]
      },
      {
        id: "coverage",
        menu: "Missing logs",
        title: "Missing a conversation?",
        lead: "Check Agent sources on this device. If only an index is available, look for moved logs. Amem cannot reconstruct messages a client never saved locally.",
        entries: [
          ["Local dialogue", "Codex, Claude Code, DeepSeek Harness, Cursor, Grok Build, Gemini CLI, Antigravity, Kiro, OpenCode, GitHub Copilot, Cline, WorkBuddy, CodeBuddy and Qoder support local dialogue in recognized formats."],
          ["More local sources", "Qwen Code, Qwen Work, Kimi Code, Kimi Work, iFlow, CoStrict, QClaw, OpenClaw, Hermes, ZCode, MiMo Code and MiniMax Code also have local readers."],
          ["Partial records", "TRAE provides local summaries. If only Claude Code’s input history survives, you can read your own messages. Pi Agent and Roo Code have collector paths; readable turns depend on the log format."],
          ["My client isn’t listed", "Doubao Office and Lingma are among the clients without a local reader. An MCP client can sign an impression or save a memory with your approval, even without a local session. A turn note needs verifiable dialogue, and a session Wiki needs an indexed session."],
        ],
      },
    ],
  },
};
