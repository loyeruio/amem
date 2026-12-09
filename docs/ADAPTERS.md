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

在 `collector.sources` 中配置 `adapter` 和 `path`。Daemon 会递归监听启动时已经存在的目录。当前默认来源是 Codex 的 `~/.codex/sessions`、Claude Code 的 `~/.claude/projects` 和 DeepSeek Harness 的 `~/.dsh/history`。

[增量解析入口](../src/collector/adapters.rs) 接收宿主名称、文件路径和上一轮游标，返回会话 ID、宿主名称、工作区、正文片段和下一轮游标。普通文件按原始字节记游标，`.zstd` 按解压后的字节记游标。解析阶段适合识别记录类型、提取可见会话文本和工作区，并让已有质量门禁处理工具回执、系统上下文和寒暄。

DeepSeek Harness 的常驻配置可监听 `~/.dsh/sessions`。原生日志用 `session.id` 区分同名压缩文件，`turn/start` 和 `turn/end` 更新轮次状态。WorkBuddy 可监听 `~/.workbuddy/projects`，以日志中的 `sessionId` 关联历史导入，保留观察到的可见消息。两者均从工作区和会话字段建立来源关联。

DeepSeek Harness 的异常结束和 WorkBuddy 的登录提示进入会话进展，便于在项目问答中定位卡点。采集器只保留简短状态说明，原始诊断不进入待提炼正文。

为新格式准备脱敏的最小样例，涵盖会话元数据、用户和助手消息、工具回执、空记录和一次追加写入。验证从上次游标追加读取时，旧消息不会重复进入提炼。宿主升级后，通过工作台「连接设置」和 `amem status` 核对解析活动和告警，再对照实际会话来源。
