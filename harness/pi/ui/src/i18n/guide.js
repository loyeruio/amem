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
      previewHint: "先在终端运行预览命令，查看将修改的配置文件。确认后，切到「安装命令」复制并运行。",
      installHint: "在终端运行后会写入所选 Agent 的 MCP 配置。保持 Amem 运行，重新打开 Agent。",
      shell: "Windows 请使用 PowerShell。",
      full: "查看完整命令（含本机路径）",
      unavailable: "暂时无法获取本机接入命令。请检查 Amem 是否正在运行，再重新打开此页。",
      verify: "在目标 Agent 中打开同一个项目，试试这样问",
      request: "请用 Amem 查这个项目上一次讨论，最后定了什么？把当时的原话和出处给我。如果没找到原文，告诉我能查到哪一步。先别改文件。",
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
        id: "observatory",
        menu: "查记忆",
        title: "只记得大概意思，怎么找？",
        lead: "比如你只记得「上线后怎么确认恢复正常」，当时写的批注却叫「发布验收」。",
        steps: [
          "在「记忆观测台」先搜项目名，或试试「上线」「验收」这类关键词。配置向量模型后，还能按意思查已保存的记忆。",
          "点结果看出处。星图里的点分别代表记忆、关键词和 Wiki。选底部的工具名，看看哪些记录来自它。",
          "想单独记一件事，点「记一条」。要保留当时那句话，就回到会话写批注。"
        ]
      },
      {
        id: "profile",
        menu: "AI 印象与规范",
        title: "想让 AI 记住你的做事习惯？",
        lead: "同一件事，你可能只在那一次有特殊要求。可以把当时的情况和希望长期遵守的约定分开。",
        steps: [
          "打开「AI 印象」。有语言模型时，先提炼六维观察，点开原话。某次要求只适用于那件事，就标「只限当时」。",
          "重新提炼印象时可以参考这些观察。各 Agent 先写自己的短评，再综合成画像。点「分享」可以逐张预览和保存。",
          "想长期沿用的约定，写进「协作规范」并启用。接入 MCP 的 Agent 可以读取，也可以复制成 AGENTS.md。"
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
      previewHint: "Run the preview in a terminal to see which files would change. Then select Install, copy that command and run it.",
      installHint: "Running this command writes the selected MCP settings. Keep Amem running and restart your agent.",
      shell: "Use PowerShell on Windows.",
      full: "Show full command with local paths",
      unavailable: "The local command is unavailable. Check that Amem is running and reopen this page.",
      verify: "Open the same project in your agent and ask",
      request: "Use Amem to look up the last discussion of this project. What did we finally decide? Cite the original message and source. If the transcript is missing, tell me what you could verify. Leave files unchanged.",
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
        id: "observatory",
        menu: "Find a memory",
        title: "What if I forget the exact words?",
        lead: "You remember checking whether a service recovered. The note might say “release checks”.",
        steps: [
          "Search Memory Observatory by project or a word like “release”. An optional embedding model can match saved memories by meaning.",
          "Open a result to check its source. The map shows memories, keywords and Wiki pages. Select a tool in the legend to highlight its records.",
          "Choose Add memory for a standalone note. Attach a note to the conversation to keep the original turn."
        ]
      },
      {
        id: "profile",
        menu: "Impressions",
        title: "How do I share my preferences?",
        lead: "A one-off request can look like a lasting preference. You decide which habits should carry over.",
        steps: [
          "Open AI Impressions. With a language model, generate Six perspectives and check the sources. Mark one-off requests as situational.",
          "Use those readings when refreshing impressions. Each agent writes its view before the combined portrait. Share lets you preview and save individual cards.",
          "Enable lasting preferences in Collaboration guidelines. Agents can read them via MCP, or you can copy them into AGENTS.md."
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
