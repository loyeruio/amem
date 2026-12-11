# Agent 采集适配器

宿主提供生命周期事件时，优先接入 Daemon 的 Hook。只有本机日志可用时，通过文件适配器增量读取。一次性的历史回填通过 `amem history import` 进入同一个本机库。

## 生命周期 Hook

Pi 在 `agent_end` 后汇总用户和助手消息，在 `session_before_compact` 前同步现有分支，在 `session_shutdown` 时尝试补齐待同步内容。实现见 [Pi MemoryBridge](../harness/pi/components/memory-bridge.js) 和 [Daemon 客户端](../harness/pi/components/amem-client.js)。

使用本机 Daemon 的 `POST /v1/ingest/hook`。Pi 客户端通过 `AMEM_DAEMON_TOKEN` 或数据目录中的 `daemon.token` 认证。

| 字段 | 内容 |
| --- | --- |
| `agent_product` | 稳定的宿主名称，例如 `pi` |
| `session_id` | 宿主原生的会话 ID，同一会话的后续事件应继续使用 |
| `workspace_path` | 宿主提供的项目路径，可省略 |
| `mission` | 现有会话标题，可省略 |
| `payload` | 本轮新增的会话正文，或宿主压缩前提供的正文 |

响应中的 `accepted` 表示 Daemon 已接受会话事件。`memories_created: 0` 可能来自空证据、重复、提炼不可用或模型未配置。模型关停时仍可登记会话。集成方应保留原始会话，用本机来源核对需要回填的区段。

## 文件适配器

在 `collector.sources` 中配置 `adapter` 和 `path`。Daemon 会监听来源目录，并定期检查尚未创建的来源是否出现。常见默认来源包括 Codex 的 `~/.codex/sessions`、Claude Code 的 `~/.claude/projects` 和 DeepSeek Harness 的 `~/.dsh/history`。

[增量解析入口](../src/collector/adapters.rs) 接收宿主名称、文件路径和上一轮游标，返回会话 ID、宿主名称、工作区、正文片段和下一轮游标。普通文件按原始字节记游标，支持的 Zstandard 会话归档按解压后的字节记游标，Codex 和 DeepSeek Harness 支持 `.zst`、`.zstd` 后缀。解析阶段适合识别记录类型、提取可见会话文本和工作区，并让已有质量门禁处理工具回执、系统上下文和寒暄。

DeepSeek Harness 的常驻配置可监听 `~/.dsh/sessions`。原生日志用 `session.id` 区分同名压缩文件，`turn/start` 和 `turn/end` 更新轮次状态。WorkBuddy 可监听 `~/.workbuddy/projects`，以日志中的 `sessionId` 关联历史导入，保留观察到的可见消息。两者均从工作区和会话字段建立来源关联。

DeepSeek Harness 的异常结束和 WorkBuddy 的登录提示进入会话进展，便于在项目问答中定位卡点。采集器只保留简短状态说明，原始诊断不进入待提炼正文。

为新格式准备脱敏的最小样例，涵盖会话元数据、用户和助手消息、工具回执、空记录和一次追加写入。验证从上次游标追加读取时，旧消息不会重复进入提炼。宿主升级后，打开「个人设置 → Agent 来源」，核对实际发现的路径、已索引会话数和原文抽查结果。`amem status` 可查看采集器的运行情况。

## 中国 Agent 的本地会话

在「个人设置 → Agent 来源」可查看本机结果。「已读到原文」表示抽读过真实对话，「找到路径，尚无会话索引」表示 Amem 已发现路径，尚未登记会话。如果只剩历史索引，可在「编辑采集路径」里指定日志目录或数据库文件，再刷新结果。

| Agent | 适配器 | 默认目录与读取范围 |
| --- | --- | --- |
| Qoder | `qoder` | `~/.qoder/projects`、`~/.qoder-cn/projects`、`~/.qoderwork/projects`，以及平台应用配置目录下的 `Qoder/SharedClientCache/cli/projects`。支持项目 JSONL 和 IDE 的 `transcript/*.jsonl`。 [Qoder 原文说明](https://docs.qoder.com/extensions/hooks) |
| Qwen Code | `qwen-code` | `~/.qwen/projects` 及旧版 `~/.qwen/tmp` 中的 `chats/*.jsonl`。识别绝对路径形式的 `QWEN_HOME` 和 `QWEN_RUNTIME_DIR`。 [上游记录格式](https://github.com/QwenLM/qwen-code/blob/main/packages/core/src/services/chatRecordingService.ts) |
| Kimi Code CLI | `kimi-code` | `~/.kimi/sessions` 和 `~/.kimi-code/sessions`。读取旧版会话 `wire.jsonl` 和新版主 Agent 的 `agents/main/wire.jsonl`。 [Kimi 会话说明](https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/guides/sessions.md) |
| iFlow CLI | `iflow` | `~/.iflow/projects/<project>/session-*.jsonl`。停服之前留在本机的对话可继续查看。 [iFlow CLI 仓库](https://github.com/iflow-ai/iflow-cli) |
| CoStrict CLI | `costrict` | `~/.costrict/projects/<project>/<session>.jsonl`。支持 CLI 主会话。 [本地目录说明](https://docs.costrict.ai/en/csc/getting-started/costrict-directory) |
| CodeBuddy | `codebuddy` | `~/.codebuddy/projects/<project>/<session>.jsonl`。支持这类 CLI 和桌面版可见会话，更新时保留已索引的会话 ID。 |
| QClaw | `qclaw` | `~/.qclaw/agents`，以及应用数据目录中的 `QClaw/openclaw/agents`、`QClaw/.qclaw/agents`。可设置绝对路径 `QCLAW_DIR`。只读识别兼容的 OpenClaw 会话。 [腾讯产品说明](https://www.tencent.com/tencent-launches-qclaw-globally-lowering-barriers-to-ai-agent-deployment/) |
| 千问办公 | `qwen-work` | `QwenWorkCN/data/agents.db`。支持 Windows 的 Roaming / Local 应用数据、macOS 的 Application Support，以及手动指定的数据库。读取任务标题、工作区和本地保存的可见消息，兼容历史内嵌消息。 [官方本地历史说明](https://docs.qwenwork.cn/getting-started/desktop-workflow) · [格式参考](https://github.com/stevensilu/ai-project-finder) |
| Kimi Work | `kimi-work` | Kimi 桌面端的 `daimon-share/daimon/runtime/kimi-code/home/sessions`。识别 `conv-*` 下的主对话，排除标题生成等内部任务。 [官方产品说明](https://www.kimi.com/en-cn/help/kimi-work/overview) |
| TRAE | `trae-summary` | `~/.trae/memory/projects` 和 `~/.trae-cn/memory/projects` 中的本地摘要。 |

便携版或不同版本可能使用其他数据目录。豆包办公的本机 IndexedDB 缓存、钉钉悟空、QwenPaw（原 CoPaw）、百度 Comate、通义灵码、CodeFlicker、旧 MarsCode 插件和 TRAE CLI 还未接入。即使本机读不到日志，能使用 MCP 的客户端也可经用户确认直接提交署名短评或保存普通记忆，均无需会话 ID。逐轮批注需要可核验的原文，新建会话 Wiki 则需要已有的已索引会话和经用户确认的草稿。

图标随应用离线打包。Qoder、Qwen Code、iFlow、CoStrict、MiMo、QClaw 和千问办公使用各自公开站点或文档的产品图标。Kimi、MiniMax 和 Kiro 使用 [Lobe Icons 矢量标记](https://github.com/lobehub/lobe-icons/tree/a94750e3f5f8fc33757b839d85030e742284e43a/packages/static-svg/icons)。

Codex 使用 [Lobe Icons 的 Codex 彩色标记](https://github.com/lobehub/lobe-icons/blob/9a9e08440e63dceb699a86fd0334f2fc4f0e998b/packages/static-svg/icons/codex-color.svg)，Hermes Agent 使用 [Nous Research 的桌面应用图标](https://github.com/NousResearch/hermes-agent/blob/7e0c21cc20e6498b69ad5e9b7efd98c895cd4b20/apps/desktop/assets/appx/Square44x44Logo.scale-200.png)。相关许可见 [NOTICE](../NOTICE)。

## Additional local agents

Amem Personal adds read-only transcript sources for OpenClaw (SQLite and legacy JSONL), Hermes Agent (SQLite), ZCode CLI and MiMo Code (SQLite), and MiniMax Code (native JSONL). Use `session_search` to find a conversation and `session_read` for its original turns. These imports and searches run without an Amem model. Use the session's organize action to generate annotations.

For MCP, register the command `amem` with the single argument `mcp` as a local stdio server. OpenClaw and ZCode expose the setup in their MCP settings. Hermes reads `mcp_servers`, MiMo Code reads `mcp` in `mimocode.jsonc`, and MiniMax Code reads `mcpServers` in the project's `.mcp.json`. The table below lists the source paths and links to each client's setup. Use the absolute binary path when the client has a different `PATH`. Use **Personal settings → Agent sources** for source paths outside the defaults.

这些来源由个人版默认发现并只读索引。可以直接在工作台浏览原文，或通过 MCP 的 `session_search` 查找会话，再用 `session_read` 读取相关轮次。导入历史原文无需模型，生成批注时可以按会话手动整理。

| Agent | 本地会话 | 在该 Agent 中接入 Amem |
| --- | --- | --- |
| OpenClaw | `~/.openclaw/agents/<agent>/agent/openclaw-agent.sqlite` 和旧版 `sessions/*.jsonl`。识别 `OPENCLAW_STATE_DIR`。 | 控制台 Settings → MCP → Add server → Stdio。命令 `amem`，参数 `mcp`。 [官方文档](https://docs.openclaw.ai/tools/mcp) |
| Hermes Agent | `~/.hermes/state.db`，Windows 也识别 `%LOCALAPPDATA%/hermes/state.db`。识别 `HERMES_HOME` 和默认目录下的 `profiles/*/state.db`。 | 在当前 Profile 的 `config.yaml` 加入 `mcp_servers.amem`，填写 `command: amem` 与 `args: [mcp]`。 [官方文档](https://hermesagent.com/docs/user-guide/features/mcp) |
| ZCode CLI | `~/.zcode/cli/db/db.sqlite`，可通过 `ZCODE_SESSION_DB_PATH` 指定其他兼容库。 | 在 ZCode 的 MCP 设置选择本地命令。命令 `amem`，参数 `mcp`。 [官方文档](https://zcode.z.ai/cn/docs/mcp-services) |
| 小米 MiMo Code | Linux 默认 `~/.local/share/mimocode/mimocode.db`，Windows 使用 `%LOCALAPPDATA%/mimocode`，macOS 使用 `~/Library/Application Support/mimocode`。识别 `MIMOCODE_HOME/data` 和渠道库。 | 在 `mimocode.jsonc` 的 `mcp` 下添加 `"amem": {"type":"local","command":["amem","mcp"],"enabled":true}`。 [上游配置示例](https://github.com/XiaomiMiMo/MiMo-Code/issues/2400) |
| MiniMax Code | `~/.minimax/v2/sessions/YYYY/MM/DD/<session>/messages.jsonl`。识别 `MINIMAX_DATA_DIR`、`MAVIS_DATA_DIR` 和 `MINIMAX_PROFILE`。工作台显示对话正文，部分会话文件没有项目路径。 | 在当前项目的 `.mcp.json` 中设置 `{"mcpServers":{"amem":{"command":"amem","args":["mcp"]}}}`。 [上游配置说明](https://github.com/MiniMax-AI/minimax-code/blob/main/packages/local-runtime-v2/docs/project-mcp.md) |

如果 Agent 找不到命令，把 `amem` 改为实际二进制的绝对路径。Amem 需要在能读取源会话的系统上运行。Agent 宿主和 Amem 分属 Windows、WSL、容器或远程主机时，分别检查进程可执行路径和数据位置。自定义路径可在「个人设置 → Agent 来源」填写，适配器分别为 `openclaw`、`hermes`、`zcode`、`mimo-code`、`minimax-code`。云端专有会话格式需要独立适配。
