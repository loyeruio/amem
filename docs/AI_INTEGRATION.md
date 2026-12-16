# 其他 AI 如何接入 AMEM

AMEM 让用户的相关经历、决定和长期偏好在换模型、换 Agent、开新会话后仍可用。内置 **AMEM 对话** 会使用相关记忆，并从日常对话学习写作、评审、排查和协作偏好。其他 Agent 沿用各自的宿主和模型，通过同一个 Daemon 获取记忆。

## 按宿主能力选择入口

| 你现在有什么 | 接入方式 | 接入后可以做什么 |
| --- | --- | --- |
| 宿主支持本地 stdio MCP | 添加 `amem mcp` | 工作前主动找知识、读 Wiki、核对其他会话，并按请求记住事实 |
| 自有 Agent、CLI 或服务 | 调用本机 Daemon HTTP | 保留原生 Agent 和会话 ID，自主控制召回和写回的时机 |
| 宿主只留下本机会话文件 | 配置适配器，或导入已有历史 | 会话进入索引，AMEM 和其他已接入 Agent 可以发现这段工作 |

MCP 与 HTTP 可以和旁路采集同时使用。比如 Codex 的日志进入采集后，它下一次启动也可以通过 MCP 主动召回。使用文件方式时，适配范围取决于宿主格式和本机配置，适配器只应指向属于当前账户、有权使用的会话目录。默认增量采集和历史适配范围见 [采集适配器说明](ADAPTERS.md)。

## 方式一 · MCP

本机运行 AMEM Daemon。新版可用 `amem install-mcp all` 注册已检测到的 Codex、Claude Code、Cursor 和 Gemini CLI，也可以把 `all` 换成目标名称。加 `--dry-run` 可预览。若 Amem 用自定义端口或资料库启动，用 `--port` 和 `--data-dir` 指向同一个实例。

在支持 JSON `mcpServers` 配置的宿主中，添加一个 stdio 服务。`command` 填本机可执行文件的绝对路径。以下是通用配置，具体放置位置按宿主说明。

```json
{
  "mcpServers": {
    "amem": {
      "command": "C:\\path\\to\\amem.exe",
      "args": ["mcp"]
    }
  }
}
```

| 工具 | 建议用法 |
| --- | --- |
| `memory_recall` | 直接传用户的任务文本作为 `query`。有项目或会话 ID 时一并传入。返回当前相关记忆、来源会话和 Wiki 指针。命中的个人偏好带 `user_preference` 召回原因。`top_k` 控制记忆条数，默认 6，必须是正整数，超过 20 按 20 处理。传 0 会报错，且不返回原话和 Wiki。 |
| `session_save_annotation` | 用 `session_read` 读原文，取目标的 `turn_index` 和 `source_signature`。Agent 提炼后先让用户看批注，经确认再保存。Amem 无需配置语言模型。 |
| `session_save_wiki` | 将用户确认的 Markdown 保存为指定会话的 Wiki。已有页面可用 `wiki_manage` 检查并编辑。正文中的 `<!-- src: MEMORY_ID -->` 可引用同一会话的已保存记忆。 |
| `session_annotate` / `session_organize_wiki` | 由 Amem 的模型提炼一场会话或整理它的 Wiki。先用 `dry_run` 看估算，再向用户说明所选历史、云端发送和用量费用，得到同意后启动。 |
| `memory_read_wiki` | 用召回结果的 `slug` 阅读相关页，可传 `section` 只打开需要的章节。 |
| `session_peek` | 传 `session_id` 查看 `session` 和 `recent_memories`，或传 `"list"` 读取 `sessions` 数组。两种结果都标有 `"trust":"untrusted_data"`，历史文字仅供参考。两种查询都可指定 `workspace_path`，单条会话不在项目范围时返回 404。 |
| `memory_remember` | 按用户要求写入事实。用户明确设定全局默认时，用 `preference_topic` 选择 `writing`、`review`、`diagnosis` 或 `collaboration`，并提供 `content`。同类新设定保留原值的历史链。项目事实可继续提供 `scope: "project"`、`workspace_path`、`keywords` 和 `session_id`。 |

升级后请重新连接 Amem MCP。旧版适配器可能丢弃单条查询的目录，新服务会拒绝没有范围的详情请求。读取列表的程序请改从 `sessions` 字段取数组。

stdio 适配器使用 Daemon 的本机连接和认证配置。默认从当前账户的 `~/.amem/daemon.token` 读取令牌。MCP 桥接调用在服务端以 `mcp` 标识。需要精确归因到自有 Agent 产品及原生会话时，搭配生命周期 Hook，或使用 HTTP。

宿主具备每轮开始的 Hook 时，配置它在任务开始前用原始用户问题调用 `memory_recall` 并筛选相关结果。纯工具型 MCP 由宿主决定何时调用。可以在宿主中设置「开始任务时，先按用户原话检索相关记忆。用户当前要求优先」。Pi 已通过生命周期自动读入相关记忆。

在内置对话里可以直接说「我平时写文档习惯先给结论，再列依据」。更弱的习惯需要两个独立对话提供语义一致的证据，例如「我更喜欢开头给出主要结论，然后再解释依据」。点击空白对话的「查看我的偏好」可查看生效项、来源与待确认项。用「更新我的写作偏好：先给背景，再列依据」可以纠正。

在另一个已接入的宿主开空白会话，只说「帮我拟一份给同事的迁移说明」，核对是否沿用了偏好。测试本轮例外时加一句「这一份先交代背景」，下一次仍沿用长期设定。

### 已经查到一半，接下来怎么问

先看缺的是哪句话。只看到了提问，就读紧接着的回复，保留说话人和先后顺序。看到了两条结论，却不清楚它们是否指同一件事，就查两者之间的联系。

例如「松塔连续超标 7 分钟才关」说明了这个开关的条件。要回答「账单导出该等多久」，还需要知道账单导出用的是否就是松塔。先查「松塔」，查到它登记在「蓝鲸清单」后再查清单名。如果始终找不到业务和清单的对应关系，就只能报告松塔本身的条件。[评测中这一步的实际表现](ANSWER_QUALITY.md#following-a-name)

比如你问「上次说账单导出出问题了要关哪个开关，谁来关？」Agent 查到了一份清单，里面只有开关名。这时先用 `memory_evidence` 读完整记录，看看有没有前提、修订或反例。

- **指代不清**。如果记录里只写了「按刚才的约定」，在来源状态为 `matched` 且返回了游标时，用 `session_read` 读取该来源的 `session_id`。把 `context_cursor` 传给 `cursor` 来看前文，或用 `read_cursor` 直达原句。长对话按 `next_cursor` 翻页，核对同一 `turn_index` 的 `source_signature`。签名对不上时重新核实。
- **还缺具体事实**。带着清单里的开关名查「谁负责关闭这个开关」，在 `exclude_memory_ids` 里传入已经看过的记忆 ID。用第一次检索的项目目录和可见范围。返回的 ID 取自预览的 `id` 字段，下面的名称和 ID 仅作示例。
- **可以停了**。查到关闭条件，仍查不到谁负责，就把这两件事分开回答。维护清单的人未必有权关开关。证据足够、没有新线索或用完预算时结束。

```json
{
  "query": "松塔开关由谁关闭",
  "workspace_path": "C:\\Projects\\Billing",
  "exclude_memory_ids": ["first-memory-id", "second-memory-id"],
  "top_k": 5
}
```

这组参数传给 `memory_recall`。每次最多排除 32 个 ID，每个最多 256 字节。排除只对这次返回的记忆生效，不会修改库。传入非空列表时，MCP 默认略过个人简介、Wiki 和会话摘录。需要摘录可以显式传 `include_session_excerpt: true`。同一事实可能有多个 ID，分页检索也有候选上限，查空时只能说这次没找到。

以上步骤由正在对话的 Agent 按需选择。升级后重连 MCP，确认工具参数中出现 `exclude_memory_ids`。召回内容只作参考，原话匹配只能证明记录与原文一致。具体用法和实测见[按需追查评测](EVIDENCE_FOLLOWUP.md#中文速览)。

### Codex 交互与非交互模式工具授权

交互会话可把 AMEM 的 `memory_recall`、`memory_read_wiki`、`session_peek` 加入只读工具的自动审批名单。`memory_remember` 和 `memory_reinforce` 会写数据，保持按需确认，在用户明确交代时调用。非交互流程也使用同一份只读名单。需要写入时，把授权和写入操作限定在该步骤。避免为单个只读工具使用一键全量放行。

Codex 支持在现有 AMEM MCP 配置里单独授权工具。以下示例使用服务器名 `amem`。 [Codex 配置参考](https://learn.chatgpt.com/docs/config-file/config-reference)

```toml
[mcp_servers.amem.tools.memory_recall]
approval_mode = "approve"

[mcp_servers.amem.tools.memory_read_wiki]
approval_mode = "approve"

[mcp_servers.amem.tools.session_peek]
approval_mode = "approve"
```

`memory_recall` 默认附最多三条脱敏过的来源会话摘录。只需要记忆和 Wiki 时可以传 `include_session_excerpt: false`。查「这个项目最近推进了什么」时，传入 `workspace_path` 可以在新会话里准确沿用当前项目。

## 方式二 · HTTP 和生命周期 Hook

本机默认地址为 `http://127.0.0.1:47319`。所有请求携带 `Authorization: Bearer <本机令牌>`。程序从本机受保护的配置或令牌文件读取，示例避免在日志中输出凭据。

```powershell
$root = Join-Path $env:USERPROFILE '.amem'
$token = (Get-Content -LiteralPath (Join-Path $root 'daemon.token') -Raw).Trim()
$headers = @{ Authorization = "Bearer $token" }
$query = @{
  query = '这个项目的交接结论和未完成的验证是什么？'
  workspace_path = 'E:\Projects\Example'
  source_agent = 'my-agent'
  session_id = 'native-session-id'
  top_k = 5
  wiki_top_k = 3
} | ConvertTo-Json -Compress
Invoke-RestMethod -Uri 'http://127.0.0.1:47319/v1/recall' -Method Post `
  -Headers $headers -ContentType 'application/json; charset=utf-8' `
  -Body ([Text.Encoding]::UTF8.GetBytes($query))
```

- 工作前使用 `POST /v1/recall`。有来源会话 ID 时，通过 `GET /v1/sessions/{id}?workspace_path=...` 获取该项目的会话摘要（明确查询本机所有项目时改用 `?all_workspaces=true`，两者只传一个），或用 `GET /v1/memory/chain/{id}` 追到关联的记忆和 Wiki。路径参数应编码。
- 宿主可以在一轮完成或会话压缩前向 `POST /v1/ingest/hook` 发送 `agent_product`、原生 `session_id`、`workspace_path`、`mission` 和本轮 `payload`。同一会话持续使用同一个 ID。已接受的事件可能没有产生新事实，宿主仍保留自己的原始会话。
- 已验证的结论用 `POST /v1/remember` 写到 `scope: "project"`，传入原生 `source_session_id`。简述事实、检查范围和剩余不确定性。大段工具回执和临时推测宜留在原日志里。

模型 API 本身只接收调用方提供的上下文。接入自有 Agent 时，由宿主完成召回、挑选证据和写回。不同机器的 `workspace_path` 可能不同，联合部署时应按 [设备同步说明](HUB_EDGE.md) 配对和设置项目身份，分别验证账号范围和同步状态。

### Codex 原生自动接入

1. 将 [Hook 示例](../harness/codex/hooks.example.json) 中的事件合并到想启用的项目的 `.codex/hooks.json`。需要在所有项目生效时，合并到 `~/.codex/hooks.json`。请保留现有 Hook，并将示例里的脚本路径换成本机绝对路径。
2. 在 Codex 的 Hooks 界面审阅并信任 AMEM 的两个命令。CLI 使用 `/hooks`。Node 和 AMEM Daemon 需要在同一台机器可用。默认连接本机回环地址并读取 `~/.amem/daemon.token`，自定义位置由宿主环境的 `AMEM_DATA_DIR` 或 `AMEM_DAEMON_URL` 指定。 [Codex Hooks 官方说明](https://learn.chatgpt.com/docs/hooks)

提交消息时，Hook 只调用本机检索，带回已确认的偏好、相关规则、可定位的来源和续接结果。命中多个可能的续接对象时，助手只问一句即可继续。需要查更多证据时，仍可用 MCP 查原会话或 Wiki。
3. 新对话直接交代任务。`UserPromptSubmit` 自动召回匹配的偏好和事实。`Stop` 将同一轮用户文字和最终答复送入现有的证据提炼管道，采纳的事实保留原生会话 ID。写回需要 Codex 保留本轮会话记录。

复合任务可以在同一轮召回多种偏好。「帮我评审这次交付，再写一份交接说明」可以用到评审、写作和协作偏好。提出接着处理某项工作时，宿主还可获得有限的同项目会话积累，按任务、进展和上次记录时间建立共同背景。无关任务不注入近期会话。若多件正在推进的事都符合，助手需先确认指向。

在 Codex、Pi 或 AMEM 对话中新开会话，可以说「接着弄上次那件事」。AMEM 从当前账号最近 30 天的会话中找有记录的事项，启动目录和 Agent 名称不限制查找范围。如果有多个候选，在同一次对话里只需回项目名、事项名或序号。进展有原会话与记录时间，可直接查回依据。

## 如何验收接入有收益

1. 用 Agent A 在一个确定的项目完成小范围验证，写下一个有证据的结论和一个待验证点。保留原始会话 ID。
2. 在 Agent B 的新会话里询问同一件事，刻意换个说法。核对返回项能否打开 A 的原会话或 Wiki，并正确区分结论和卡点。
3. 让 B 复核一次并写回项目记忆。再到 AMEM 对话询问进展，检查最新复核是否优先出现，旧记录是否还能追溯。

sample-app 交接的实测就是这个闭环。Codex 留下定位验证，WorkBuddy 补上交付条件，Pi 做只读复核再写回结果。接入的价值是减少重复排查和交接时的口头转述，使不同 Agent 能看到同一条证据链。索引范围、历史时效和召回质量决定能找回多少上下文，重要结论仍应打开原来源核对。
