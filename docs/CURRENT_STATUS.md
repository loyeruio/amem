# amem 项目现状

> 更新日期：2026-12-05  
> 当前实现提交：`604364eac549faf49dd5d433e9f41416223befc0`  
> 提交标题：`Add Pi workbench and duplex memory observatory`

## 1. 项目定位

amem 是一套单机、Local-First 的跨 Agent 共享记忆基础设施，目标不是替代各 Agent 的会话系统，而是为它们提供统一的长期记忆层：

- Agent 继续负责当前会话、工具执行和即时上下文。
- amem 负责跨会话记忆写入、压缩、向量化、召回和长期巩固。
- 不同宿主产生的记忆进入同一个本地数据库，并可在后续会话中跨宿主召回。
- 外部模型不可用时不阻断宿主，系统可降级到本地检索能力。

当前已经打通“Pi 会话产生记忆 → amem 持久化与向量化 → 新会话真实召回”的闭环。

## 2. 当前架构

```text
Codex / Claude Code / dsh 日志
              │
              ▼
       collector 增量采集 ─────────┐
                                  │
Pi Agent                          │
  ├─ before_agent_start ──────────┼──► /v1/recall
  └─ session_before_compact ──────┼──► /v1/ingest/hook
                                  │    /v1/consolidate
                                  ▼
                         amem daemon（Rust）
                                  │
                ┌─────────────────┴─────────────────┐
                ▼                                   ▼
       SQLite WAL + 神经元图谱               Markdown Wiki
       记忆、cue、向量、突触                 双链知识与睡眠蒸馏
                │
                ▼
 SiliconFlow Embedding / Reranker + OpenAI 兼容 LLM
```

### 快系统

- SQLite WAL 持久化记忆、会话、cue、向量及突触关系。
- 关键词检索与语义向量共同参与召回。
- 使用 ACT-R 时间衰减、扩散激活和赫布强化组织记忆。
- 以高密度压缩行返回结果，减少注入宿主的 Token 消耗。

### 慢系统

- 使用 `~/.amem/wiki/` 下的 Markdown 文档保存长期知识。
- 支持 Frontmatter、`[[双链]]`、章节读取和文件同步。
- 可通过后台 LLM 做进一步蒸馏；当前 Pi 集成只触发 `compact`，不自动触发 `distill`。

## 3. 已完成的模型兼容修复

### 3.1 Embedding 维度统一为 4096

当前使用的模型：

```text
Qwen/Qwen3-VL-Embedding-8B
```

该模型真实返回 4096 维向量。代码常量、示例配置和实际运行配置已从旧的 1024 维统一为 4096 维，避免存储、召回和图计算之间的维度不一致。

### 3.2 兼容 SiliconFlow 批量索引分段

SiliconFlow 在批量请求中可能每 8 条重新从索引 0 计数。当前实现：

- 标准 OpenAI 全局连续索引仍按原协议处理。
- 检测到重复索引时，切换到 SiliconFlow 分段索引恢复逻辑。
- 对无效向量、缺失结果和异常顺序进行拒绝，避免错误向量静默入库。

### 3.3 旧向量自动重算

待向量化队列不再只包含 `embed_status='pending'` 的 cue。以下情况也会重新进入队列：

- 向量为空。
- 向量维度与当前配置不一致。
- 向量模型名为空。
- 向量模型名与当前模型不一致。

因此切换 Embedding 模型或维度后，不需要手工清空旧向量。

### 3.4 Reranker 与降级

当前 Reranker：

```text
Qwen/Qwen3-VL-Reranker-8B
```

已覆盖结果顺序恢复、非法索引、缺失分数、非有限分数和超时等路径。Reranker 失败时保留粗召回结果，不让外部模型故障破坏整个召回过程。

## 4. Pi Agent harness 现状

实现位置：`harness/pi/`

### 4.1 启动前记忆注入

扩展订阅 Pi 官方 `before_agent_start` 事件：

1. 使用当前用户 prompt 调用 amem `/v1/recall`。
2. 传入当前工作目录、Pi 会话 ID 和 `source_agent=pi`。
3. 将记忆、Wiki 命中和其他活跃会话整理为隐藏的 `amem-memory` 自定义消息。
4. 没有记忆时不注入空消息。

### 4.2 压缩前同步长期记忆

扩展订阅 `session_before_compact` 事件：

1. 从 Pi 分支条目提取 user/assistant 文本，忽略图片和工具输出。
2. 调用 `/v1/ingest/hook` 写入 Pi 会话。
3. 调用 `/v1/consolidate`，参数为 `compact=true、distill=false`。
4. 保留 Pi 原生会话摘要机制，不用 amem 返回值替换 Pi 的活跃上下文。

职责边界是：**Pi 管当前会话，amem 管可跨会话复用的长期记忆。**

### 4.3 连接与故障策略

- 默认 daemon 地址：`http://127.0.0.1:47319`
- 默认 token：`~/.amem/daemon.token`
- 可通过 `AMEM_DAEMON_URL`、`AMEM_DAEMON_TOKEN`、`AMEM_DATA_DIR` 覆盖默认连接配置。
- 单次请求带 30 秒超时，并响应 Pi 的取消信号。
- daemon 不可用时只输出警告，Pi 继续运行和压缩。

### 4.4 浏览器双工工作台与观测台

实现位置：`harness/pi/ui/`。

- 三栏管家工作台支持真实 Pi RPC 会话、消息与事件终端、持久目标及页面级定时观察。Daemon 通过单个 `/v1/pi/rpc` 端点启动或写入会话，以 ULID 隔离 stdin，并用 RAII 守护子进程。
- 3D 双工记忆观测台支持海马体/Wiki 图、SSE 遥测、召回轨迹与分阶段回放、节点检查、记忆和 Wiki 调权，以及手动整理记忆。
- 连接设置保存在当前浏览器会话；连接错误在页面内显示，不再导致 React 根组件重挂载。NDJSON 与 SSE 均立即发送标准首帧，避免开发代理缓冲。
- 记忆召回与图快照使用 `valid_from` / `valid_to` 双时间有效窗；旧 SQLite 库会在创建有效窗索引前补齐缺失列。
- 调权后的图快照会同步刷新当前节点详情；Vite 开发代理可用 `AMEM_DAEMON_URL` 指向隔离 Daemon，默认仍为 `http://127.0.0.1:47319`。

## 5. 真实端到端验证结果

验证使用 Pi RPC 模式、真实 SiliconFlow 模型和本地 amem daemon，不是 mock。

| 验证项 | 结果 |
| --- | --- |
| Pi 真实模型响应 | 返回 `PI_AMEM_OK` |
| 启动前记忆注入 | 成功注入 1 条隐藏 amem 消息 |
| Pi 会话写入 | 首次验证写入 1 条记忆 |
| cue 向量化 | 4 个 cue 完成向量化 |
| 手动 compact | 真实触发扩展和模型调用 |
| 跨会话召回 | 命中先前 Pi 验证会话 |
| 来源标识 | `source_agent=pi` |
| 召回降级状态 | `degraded_mode=false` |
| 最后一次记录的召回耗时 | 251ms |
| 验证后的待向量化 cue | 0 |
| 浏览器 Pi RPC | 真实会话就绪，`get_state` 与 `/goal_list` 成功 |
| 持久目标与定时观察 | 创建、暂停、恢复及定时 `/goal_list` 通知成功 |
| 3D 图与 SSE 遥测 | 39 个海马体节点、218 条突触，遥测在线 |
| 真实召回与回放 | 1 种子、9 扩散边、1 记忆，四阶段回放无崩溃 |
| 记忆人工调权 | 正/负反馈方向与接口一致，正向反馈返回新基线 3.000、更新 8 条边 |
| 手动整理与图刷新 | `/v1/consolidate` 返回 200，随后重新加载图；本次各项增量均为 0 |
| 默认库 Wiki 同步 | `/v1/wiki/sync` 返回 200、`updated_pages=0`；默认真实库没有 Wiki 页面 |
| 隔离库 Wiki 读取 | `target/smoke` 隔离 Daemon 加载 2 个真实 Markdown Wiki 页面；浏览器成功读取 Rust Memory 全文与“架构”章节 |
| Wiki 人工调权与图刷新 | 正反馈后两条关联边权重均为 0.681792，负反馈后均降至 0.4772544；节点基线与反馈结果同步刷新，浏览器控制台无错误 |

首次验证中的 `compacted_memories=0` 表示当时没有满足合并条件的记忆，不表示 `/v1/consolidate` 未执行；会话写入和 cue 向量化已经真实完成。

另一次极短会话的 Pi 原生摘要提示“没有历史正文”。这是 Pi 的 `keepRecentTokens` 策略保留了全部近期消息所致；amem 扩展收到的是完整分支条目，长期记忆同步不受该摘要策略影响。

## 6. 自动化验证

### Rust

```bash
cargo test
```

结果：34 个测试通过，0 失败，退出码 0。

覆盖配置、Embedding、Reranker、采集器、压缩格式、召回融合、向量写入原子性、旧模型向量重算、双时间有效窗、旧库升级和巩固调度等路径。

### Pi 扩展

```bash
cd harness/pi
node --test extensions/amem.test.js
```

结果：7 个测试通过，0 失败，退出码 0。

覆盖：

1. 召回结果注入隐藏消息。
2. 压缩前同步会话并执行长期巩固。
3. 短会话在 agent end 与 shutdown 时去重落库。
4. amem 不可用时保留 Pi 原生压缩。
5. 会话序列化忽略图片和工具输出。
6. Wiki 章节读取与带签名的人工反馈。

### 浏览器 UI

```bash
cd harness/pi/ui
npm run build
```

结果：Vite 生产构建成功，164 个模块完成转换，退出码 0。Three.js 图依赖产生大 chunk 警告，不影响构建结果。

## 7. 配置与启动

### 7.1 amem

```bash
cp config.example.yaml config.yaml
# 在 config.yaml 中填写密钥，或使用对应环境变量。
cargo build --release
amem daemon start
amem status
```

`config.yaml` 已被 Git 忽略，真实密钥不应提交。

### 7.2 Pi

Pi 自定义模型位于 `harness/pi/agent/models.json`：

```text
provider: amem-deepseek
model: deepseek-ai/DeepSeek-V4.1-Flash
baseUrl: https://api.siliconflow.cn/v1
apiKey: SILICONFLOW_API_KEY
```

使用该配置目录启动时，需要设置：

```powershell
$env:PI_CODING_AGENT_DIR = (Join-Path (Get-Location) "harness/pi/agent")
$env:SILICONFLOW_API_KEY = "<你的 SiliconFlow 密钥>"
cd harness/pi
npm install
npm start -- --provider amem-deepseek --model deepseek-ai/DeepSeek-V4.1-Flash
```

也可以沿用自己的 Pi 配置目录，只需将自定义 provider 配置合并到该目录的 `models.json`，并显式加载 `extensions/amem.js`。

## 8. 当前边界与后续工作

### 已实现的愿景

- 本地统一记忆数据库已经可用。
- 被动日志采集与主动 harness 写入并存。
- Pi 可以在启动前获得其他会话的记忆。
- Pi 会话可沉淀为可再次召回的长期记忆。
- Embedding、Reranker 和非降级召回已通过真实请求验证。

### 尚未扩大验证的范围

- 当前端到端重点验证的是 Pi；其他宿主主要依靠已有 collector 和单元测试覆盖，尚未逐一执行同等粒度的真实模型验证。
- Pi 的 LLM 睡眠蒸馏未自动启用，目前只执行 `compact`。
- 尚未通过长上下文自动溢出场景验证 Pi 自动压缩；当前使用 RPC 手动触发 compact。
- 长期记忆的合并数量取决于去重和压缩条件，不能把每次 consolidate 都理解为一定产生合并。
- 默认真实库仍为 `wiki_pages=0`，本次手动同步和蒸馏未产生页面；真实 Wiki 浏览器读取与调权已在 `target/smoke` 隔离库完成验证，未向默认记忆库写入测试 Wiki。

## 9. 仓库状态

本次模型兼容修复和 Pi harness 已提交到本地 `master`：

```text
c8f5dff Improve model compatibility and add Pi harness
```

提交包含 18 个文件，新增 1391 行、删除 79 行。尚未推送远程。

以下 GitNexus 生成文件仍未跟踪，未包含在上述提交中：

```text
.claude/
AGENTS.md
CLAUDE.md
```

`node_modules`、Pi 会话、Pi `auth.json` 和真实 `config.yaml` 均已通过 `.gitignore` 排除。

2026-12-05 的 Step 1–3 实现、测试和本现状文档已提交到本地 `master`：

```text
604364e Add Pi workbench and duplex memory observatory
```

提交包含 35 个文件，新增 5232 行、删除 163 行，尚未推送远程。提交前 GitNexus `detect_changes` 对已跟踪 diff 报告 11 个文件、73 个变更符号和 43 条受影响流程，风险为 `critical`，主要来自共享 Daemon、召回与存储路径；对应直接链路已执行上述自动化测试和真实 Daemon/浏览器验证。`harness/pi/agent/goals.json` 是运行时目标状态，未纳入提交。

## 10. 相关文档与代码

- [产品愿景](VISION.md)
- [工程架构蓝图](ARCHITECTURE_BLUEPRINT.md)
- [项目 README](../README.md)
- [配置示例](../config.example.yaml)
- [Pi 扩展](../harness/pi/extensions/amem.js)
- [Pi 扩展测试](../harness/pi/extensions/amem.test.js)
- [Pi 模型配置](../harness/pi/agent/models.json)
