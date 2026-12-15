# AMEM 跨 Agent 记忆中枢工程蓝图

> **2026-12-05 更新**。模型负责当下的理解与推理。AMEM 以用户为归属，为已接入的模型和 Agent 提供可延续的记忆。第 0 节定义产品验收和近期缺口，第 8 节记录底座的质量门槛与实测证据。

> **定位**：以单台电脑为锚点的 Local-First 共享记忆基础设施。借鉴神经科学[互补学习系统理论（CLS）](https://www.google.com/search?q=https%3A%2F%2Fpubmed.ncbi.nlm.nih.gov%2F7624455%2F)构建**海马体（神经元激活网络）+ 新皮层（本地 LLM Wiki 库）双工架构**，吸收 [AOCI-CODE](https://github.com/aoci-spec/aoci-code) 的**符号化高密度压缩与 SHA-256 增量漂移治理**思想，并通过**旁路无感采集 + 多会话身份互访**解决真实开发场景下“AI 不会每次干完活都主动调 MCP 存记忆”的落地痛点。

## 0. 产品愿景与验收顺序

一个用户会使用多个 Agent，也会不断开启新会话。AMEM 提供一份随用户延续的记忆。已有对话及其依据自动归集，任务、明确决策、长期偏好和协作习惯从同一份记忆里被按需找回。换宿主或模型之后，用户直接描述当前任务，新会话可以接上相关背景。

海马体保存具体经历和来源证据，皮层整理稳定知识、用户偏好和常用工作方式。当前任务成为召回线索，挑选足够少、足够相关的上下文。纠正和更新保留有效期及来源，后续 Agent 可以使用当前版本。工作区及会话限定适用范围，用户账号划分归属边界。

内置 AMEM 助手提供完整的记忆体验。它在自然对话和执行前主动查找记忆，按需应用偏好、解释依据，并允许用户补充或纠正。Pi 提供内置助手的模型与任务运行能力。外部 Agent 通过 MCP 或 HTTP 使用同一份记忆，支持生命周期的宿主可在每轮开始时自动召回。星图、来源和历史视图供用户核对记忆的应用过程。

| 能力 | 当前证据 | 下一步要验收 |
| --- | --- | --- |
| 记忆归集 | 14 类来源已有历史回填。Codex、DeepSeek Harness、WorkBuddy 增量日志和 Pi Hook 已有真实会话证据 | 扩展其他宿主的持续采集，补齐漏收与格式漂移回归。TRAE 逐轮正文继续补齐 |
| 首轮便可延续 | 在真实 Codex 和 Pi 新会话中，普通任务自动触发召回并采用共享写作偏好。Codex 写入的核验事实被 Pi 使用，Pi 新写入的事实随后可召回 | 扩展到其他宿主，记录实际日用中的上下文节省和遗漏 |
| 偏好与用户画像 | 内置助手能学习写作、评审、排查和协作习惯。跨对话的等义弱信号合并为证据，当前有效值经用户纠正才会被替换。工作台可查生效项、来源和待确认项 | 扩展常见协作行为，验证撤回、长期衰减和多设备同步 |
| 共同工作上下文 | 同一任务可召回多种适用偏好和既有事实。短指代可在同一账号的跨项目会话中接续。遇到并行事项时，先用一句话确认，再取选定任务的进展和来源 | 长时间、多设备和更多并行事项的真实日用 |
| 去旧与留证 | 工程事实与个人偏好都有有效期和替代关系。真实 MCP 更新后，Pi 新会话应用了新版偏好，旧值仍可回查 | 验证多宿主长期连续修订，多机偏好生命周期同步单独验收 |
| 内置助手 | 已上线同窗问答、带来源的追问及 Pi 执行 | 用日常任务验证它会应用相关记忆、解释依据、保存纠正，并在缺少背景时只追问必要信息 |

优先验收跨宿主体验。让 Agent A 留下一条明确偏好或有证据的决定，再换已接入的 Agent B 开空白会话，只说当前任务。看它应用了哪些记忆、是否遗漏要点、是否误用了旧记忆或其他项目的约束。内置助手也需通过同样的应用测试，并能在会话里确认和更新偏好。记忆质量门槛、真实日用和跨平台验证完成后再推进公网部署。

## 1. 架构总览与核心突破

### 1.1 双工分工：海马体（快）vs. 新皮层（慢）

| 维度 | 快系统：海马体（`amem` 神经元激活图谱） | 慢系统：新皮层（本地 LLM Wiki 库） | 
| ----- | ----- | ----- | 
| **存储形态** | SQLite WAL + 内存稀疏邻接表 + 向量矩阵 | `~/.amem/wiki/` 纯 Markdown + YAML Frontmatter + `[[双链]]` | 
| **核心职责** | 被动采集后的高频压缩碎片存储、多跳激活联想、会话专项进展追踪 | 深度结构化知识沉淀（项目架构、排障手册、个人规范、ADR 决策） | 
| **压缩与治理** | 借鉴 [AOCI-CODE](https://github.com/aoci-spec/aoci-code) 的单行符号化压缩条目 + 周期性聚类折叠 | 后台“睡眠巩固”时由 LLM 增量蒸馏合入，绑定 SHA-256 指纹防重复重写 | 
| **人类可读性** | 机器优先（极简高密度单行格式，省 Token） | 人机共读（Obsidian / VS Code 直接编辑、Git 版本管理） | 
| **协同方式** | 召回时输出**高密度压缩碎片 + Wiki 指针 + 活跃会话进展** | 标题、标签、章节与 `[[双链]]` 反向挂载为神经元图谱高权重节点 | 

### 1.2 解决真实落地痛点的三大机制

1. **无感被动采集（告别“祈祷 AI 主动调 MCP 存记忆”）**：

   * 日常记忆留存 **不依赖 Agent 主动调用 MCP/CLI**。

   * `amem daemon` 内置 **Sidecar 采集器（Collector）**，通过文件系统监听（`notify`）增量 tail 本机各 Agent 产品（`codex`、`dsh`、Claude Code、Cursor 等）的本地会话日志，配合轻量 Shell/Agent 生命周期 Hook，在后台异步过滤、提炼并压缩入库。

   * 主动 `amem remember` / MCP 写入退居二线，仅用于用户显式下达强记忆指令（如“把这条规矩立刻记住”）。

2. **多会话独立身份 + 总体共享 + 跨会话互访**：

   * 每个 Agent 产品的每个会话拥有独立 `session_id`、`agent_product`、专项任务 `mission` 和滚动压缩摘要 `rolling_digest`。

   * **总体共享**：所有会话默认共享全机海马体与新皮层总体记忆。

   * **专项隔离与互访**：会话各自维护专项工作轨迹，但任意会话都能通过 `amem session ls / peek <session_id>` 实时查看其他会话的进展与刚沉淀的经验，实现跨工具无缝接力。

3. **AOCI-CODE 启发的高密度压缩与自动整理**：

   * 借鉴 [AOCI-CODE](https://github.com/aoci-spec/aoci-code) 用“4 字符坐标标签 + 单字母语义槽（F/R/A/S）+ SHA-256 漂移检测”将庞大代码库压成极简索引的思路，`amem` 对记忆采用**单行符号化压缩格式**与**三级自动压缩流水线（去噪折叠 → 聚类归并 → Wiki 蒸馏）**，将召回 Token 占用压缩 60%–80%。

### 1.3 核心 Rust Crate 选型

| 模块 | 推荐 Crate / 技术 | 选型理由 | 
| ----- | ----- | ----- | 
| 异步运行时 | `tokio` | 支撑 HTTP 服务、旁路日志采集、异步 API 请求与后台压缩整理 | 
| 本地 HTTP 网关 | [axum](https://www.google.com/search?q=https%3A%2F%2Fdocs.rs%2Faxum%2Flatest%2Faxum%2F) | 轻量高性能、基于 `tower` 生态，跨平台监听 `127.0.0.1` | 
| 命令行解析 | [clap](https://www.google.com/search?q=https%3A%2F%2Fdocs.rs%2Fclap%2Flatest%2Fclap%2F)（`derive`） | 单二进制统一管理 `daemon` / `recall` / `session` / `wiki` / `mcp` 子命令 | 
| 持久化存储 | [rusqlite](https://www.google.com/search?q=https%3A%2F%2Fdocs.rs%2Frusqlite%2F)（`bundled` + `fts5`） | 内嵌 SQLite 编译，启用 [WAL 模式](https://www.google.com/search?q=https%3A%2F%2Fwww.sqlite.org%2Fwal.html) 实现高并发无锁读 | 
| 外部模型接口 | `reqwest`（`rustls-tls`） | 分别接入 OpenAI 兼容 Embeddings、Reranker `/v1/rerank` 与 Chat Completions；三个模型独立配置、独立降级 |
| 旁路监听与解析 | `notify` + `pulldown-cmark` + `sha2` | 监听各 Agent 会话日志与 `~/.amem/wiki/` 变更，计算 SHA-256 指纹 | 
| 配置与路径 | `serde`、YAML 反序列化能力、`directories` | 统一加载本地 YAML，自动适配 macOS / Linux / Windows 标准用户数据目录；具体依赖选型归后续设计 |

### 1.4 三模型职责边界

三模型分别服务于“语义粗排增强、前台相关性精排、后台知识提炼”，不得把后台对话模型放入前台 recall 热路径：

| 阶段 | 目标模型与接口 | 核心契约 | 故障边界 |
| ----- | ----- | ----- | ----- |
| 前台第一阶段：粗排 | Rust 激活扩散 + `Qwen/Qwen3-VL-Embedding-8B`，`/v1/embeddings` | 固定 4096 维、单批最多 128 条、L2 归一化。Memory 和 Wiki 各自保留最多最终 TopN 的 3 倍候选 | 未启用、缺密钥、调用失败或维度非法时沿用关键词和 FTS5。旧模型和维度不兼容的向量单独处理 |
| 前台第二阶段：精排 | `Qwen/Qwen3-VL-Reranker-8B`，`/v1/rerank` | 默认 `0.7 × rerank_score + 0.3 × normalized_coarse_score`，分别输出 Memory/Wiki TopN | 总预算不超过 500 ms；任何异常均放弃整次精排，返回第一阶段顺序和粗排分数并标记 `degraded_mode=true`，不在前台重试 |
| 后台冷路径：提炼 | 可配置的 OpenAI 兼容 `/v1/chat/completions` | 严格校验后台采集的 `memories` 结构、类别和证据。历史 Wiki 生成另走带来源编号的 Markdown 契约 | 没有合格证据时跳过被动写入。历史 Wiki 按页面指纹续跑，前台召回继续独立工作 |

目标调用链为：**本地日志增量读取 → 规则预过滤与可恢复微批 → DeepSeek Chat 后台提炼 → 本地校验/去重/入库 → Cue Embedding 与激活扩散粗排 → Reranker 精排 → 本地 TopN 响应**。外部模型只增强链路，本地 SQLite、Wiki、检索与降级路径始终是可用性和数据所有权底座。

本机 SQLite 和 Markdown 承担主数据。前台只读记忆问答可使用配置的大模型生成答案，底层 Agent 的召回接口保持独立。完整事件源、跨 Agent 任务接力和多模态属于后续演进。

## 2. 项目目录结构与本机数据布局

### 2.1 Rust 源码目录结构

```
amem/
├── Cargo.toml
├── config.example.yaml          # 目标示例：端口、三模型 API、采集适配器与压缩阈值配置
├── skills/
│   └── SKILL.md                 # 极简记忆纪律（侧重“按需查/互访”，不再强迫每次写）
└── src/
    ├── main.rs                  # clap 入口：daemon / recall / remember / session / wiki / mcp
    ├── config.rs                # 配置加载、本机认证 Token 与跨平台目录初始化
    ├── protocol/
    │   ├── mod.rs
    │   ├── types.rs             # DuplexRecallResponse / SessionView / CompactEntry DTO
    │   └── http_client.rs       # CLI 与 MCP 复用的本地 Daemon HTTP 客户端
    ├── collector/               # 【核心】被动无感采集层（不依赖 AI 主动调用）
    │   ├── mod.rs               # 统一采集事件流与断点续读游标（byte offset / mtime）
    │   ├── watcher.rs           # 基于 notify 的本地会话日志增量 tail
    │   ├── adapters/            # 各 Agent 产品日志解析适配器（可插拔）
    │   │   ├── codex.rs         # 解析 Codex 本地会话 JSONL
    │   │   ├── dsh.rs           # 解析 dsh 终端会话 / Hook 事件流
    │   │   └── generic_jsonl.rs # 通用 JSONL / Claude Code / 自定义脚本适配器
    │   └── extractor.rs         # 目标：可恢复微批 + DeepSeek Chat 真实提炼、严格校验与去重入库
    ├── storage/
    │   ├── mod.rs
    │   ├── schema.sql           # SQLite WAL + FTS5（含 sessions / ingest_cursors / wiki_pages）
    │   ├── sqlite.rs            # 连接池、事务封装与写队列落盘
    │   └── migrations.rs        # 轻量 schema 版本迁移
    ├── embedding/
    │   ├── mod.rs
    │   ├── openai_compat.rs     # 目标：复用 HTTP 基础接入 /v1/embeddings、/v1/rerank 与 Chat Completions
    │   └── cache.rs             # 本地词项向量缓存，避免重复计费
    ├── engine/
    │   ├── mod.rs
    │   ├── graph.rs             # 内存态稀疏邻接表（Cue / Memory / Wiki / Session 索引）
    │   ├── spreading.rs         # 目标：保留激活扩散粗排，增加 Reranker 精排与无阻塞降级
    │   ├── compressor.rs        # AOCI-CODE 风格单行符号化压缩 + 周期性聚类归并
    │   ├── actr.rs              # ACT-R 基础活跃度计算、赫布强化与突触修剪
    │   └── consolidator.rs      # 后台定时“睡眠整理”调度器（压缩 + 衰减 + Wiki 蒸馏）
    ├── wiki/
    │   ├── mod.rs
    │   ├── parser.rs            # 解析 YAML Frontmatter、章节大纲、[[双链]]与 SHA-256
    │   ├── watcher.rs           # 监听 ~/.amem/wiki/ 人工/LLM 编辑并同步回神经元图谱
    │   └── distiller.rs         # 海马体高频聚类 -> 增量蒸馏写入 Markdown Wiki
    ├── daemon/
    │   ├── mod.rs
    │   ├── server.rs            # axum 本地 HTTP 路由与 Bearer Token 校验
    │   └── lifecycle.rs         # PID 管理、优雅退出、采集器与整理器生命周期托管
    ├── cli/
    │   ├── mod.rs
    │   └── commands.rs          # amem recall / session / wiki / remember / consolidate
    └── mcp/
        ├── mod.rs
        └── stdio_server.rs      # 极薄 JSON-RPC 2.0 stdio MCP 壳（按需挂载）

```

### 2.2 本机数据目录布局（`~/.amem/`）

```
~/.amem/
├── config.yaml                  # 目标主配置：三模型仅引用密钥环境变量，含日志监听与压缩策略
├── daemon.token                 # 本地 HTTP 鉴权随机密钥（权限 0600）
├── memory.db                    # SQLite WAL 海马体图谱、会话注册表与采集游标库
└── wiki/                        # 新皮层 LLM Wiki 知识库（可直接 git init 管理版本）
    ├── index.md                 # 全局主题目录索引（带每页 SHA-256 与一句话摘要）
    ├── log.md                   # 睡眠蒸馏与知识演进变更日志（Append-only）
    ├── global/                  # 本机环境排障、个人编码风格、通用工作流
    ├── projects/                # 按项目隔离的架构文档、接口契约与 ADR 决策
    └── concepts/                # 跨项目技术概念与实体百科

```

## 3. SQLite WAL 数据库 Schema 设计

初始化连接时强制启用 [WAL 模式](https://www.google.com/search?q=https%3A%2F%2Fwww.sqlite.org%2Fwal.html)：

```
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;

```

### 3.1 核心表结构（`schema.sql`）

```
-- 1. 多 Agent 会话身份表（Session Registry）：每个 Agent 的每个会话独立身份与专项轨迹
CREATE TABLE IF NOT EXISTS sessions (
    session_id        TEXT PRIMARY KEY,          -- 如 "codex:01JQX..." / "dsh:tty3-..."
    agent_product     TEXT NOT NULL,             -- 产品标识（codex / dsh / claude-code / cursor）
    workspace_hash    TEXT,                      -- 所属项目哈希
    workspace_path    TEXT,                      -- 项目路径
    mission           TEXT NOT NULL DEFAULT '',  -- 当前会话正在攻克的专项任务描述
    rolling_digest    TEXT NOT NULL DEFAULT '',  -- 滚动压缩后的会话实时进展（供其他会话互访）
    status            TEXT NOT NULL DEFAULT 'active'
                      CHECK (status IN ('active', 'idle', 'closed')),
    started_at        INTEGER NOT NULL,
    last_active_at    INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_sessions_status_active
    ON sessions(status, last_active_at DESC);

-- 2. 被动采集断点游标表（Ingest Cursors）：确保守护进程重启后不重复解析日志
CREATE TABLE IF NOT EXISTS ingest_cursors (
    source_path       TEXT PRIMARY KEY,          -- 被监听的本地日志绝对路径
    adapter_name      TEXT NOT NULL,             -- codex / dsh / generic_jsonl
    session_id        TEXT REFERENCES sessions(session_id) ON DELETE SET NULL,
    byte_offset       INTEGER NOT NULL DEFAULT 0,
    file_sha256       TEXT,
    updated_at        INTEGER NOT NULL
);

-- 3. 海马体记忆节点（Memory Node）：支持 AOCI-CODE 风格紧凑编码与分级自动压缩
CREATE TABLE IF NOT EXISTS memories (
    id                    TEXT PRIMARY KEY,      -- ULID
    compact_code          TEXT NOT NULL,         -- 4 字符坐标标签，如 "[GP8K]" (Scope/Domain/Imp/Kind)
    compact_line          TEXT NOT NULL,         -- 高密度单行压缩表示（F:/C:/G: 槽位，召回默认输出）
    raw_content           TEXT,                  -- 原始展开详情（压缩归档后可置空以节省空间）
    content_sha256        TEXT NOT NULL,         -- 去重与漂移检测指纹
    scope                 TEXT NOT NULL CHECK (scope IN ('global', 'project', 'session', 'ephemeral')),
    workspace_hash        TEXT,
    workspace_path        TEXT,
    source_agent          TEXT NOT NULL,         -- 来源产品（codex / dsh 等）
    source_session_id     TEXT REFERENCES sessions(session_id) ON DELETE SET NULL,
    ingest_mode           TEXT NOT NULL DEFAULT 'passive'
                          CHECK (ingest_mode IN ('passive', 'explicit')),
    importance            REAL NOT NULL DEFAULT 0.5,
    base_activation       REAL NOT NULL DEFAULT 0.0,
    access_count          INTEGER NOT NULL DEFAULT 1,
    last_accessed_at      INTEGER NOT NULL,
    created_at            INTEGER NOT NULL,
    updated_at            INTEGER NOT NULL,
    status                TEXT NOT NULL DEFAULT 'active'
                          CHECK (status IN ('active', 'compacted', 'consolidated', 'archived')),
    parent_memory_id      TEXT REFERENCES memories(id) ON DELETE SET NULL, -- 被合并进的新记忆
    consolidated_wiki_id  TEXT REFERENCES wiki_pages(id) ON DELETE SET NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_memories_dedup
    ON memories(content_sha256, scope, COALESCE(workspace_hash, ''));
CREATE INDEX IF NOT EXISTS idx_memories_status_scope_ws
    ON memories(status, scope, workspace_hash);
CREATE INDEX IF NOT EXISTS idx_memories_session
    ON memories(source_session_id, created_at DESC);

-- 4. 新皮层 Wiki 页面索引节点（Wiki Node）
CREATE TABLE IF NOT EXISTS wiki_pages (
    id                TEXT PRIMARY KEY,
    slug              TEXT NOT NULL UNIQUE,      -- 如 "global/local-env-docker"
    rel_path          TEXT NOT NULL UNIQUE,
    title             TEXT NOT NULL,
    compact_summary   TEXT NOT NULL,             -- 高密度单行摘要（召回时零废话展示）
    scope             TEXT NOT NULL CHECK (scope IN ('global', 'project', 'concept')),
    workspace_hash    TEXT,
    headings_json     TEXT NOT NULL DEFAULT '[]',
    content_sha256    TEXT NOT NULL,             -- 漂移检测指纹，文件未变则跳过重建索引
    base_activation   REAL NOT NULL DEFAULT 0.4,
    updated_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_wiki_scope_ws ON wiki_pages(scope, workspace_hash);

-- 5. 概念/关键词神经元节点（Cue Node）
CREATE TABLE IF NOT EXISTS cues (
    id                TEXT PRIMARY KEY,
    term              TEXT NOT NULL,
    norm_term         TEXT NOT NULL UNIQUE,
    kind              TEXT NOT NULL DEFAULT 'keyword'
                      CHECK (kind IN ('keyword', 'entity', 'tag')),
    embedding         BLOB,                      -- L2 归一化 f32 小端数组
    embedding_dim     INTEGER,
    embedding_model   TEXT,
    degree            INTEGER NOT NULL DEFAULT 0,
    embed_status      TEXT NOT NULL DEFAULT 'pending'
                      CHECK (embed_status IN ('pending', 'ready', 'failed')),
    created_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_cues_embed_status ON cues(embed_status);

-- 6. 突触连接边（Synapse Edge）：贯穿 Cue、Memory、Wiki 的统一带权图
CREATE TABLE IF NOT EXISTS synapses (
    src_type          TEXT NOT NULL CHECK (src_type IN ('cue', 'memory', 'wiki')),
    src_id            TEXT NOT NULL,
    dst_type          TEXT NOT NULL CHECK (dst_type IN ('cue', 'memory', 'wiki')),
    dst_id            TEXT NOT NULL,
    edge_type         TEXT NOT NULL CHECK (edge_type IN (
                          'contains',     -- Cue <-> Memory 或 Cue <-> Wiki
                          'synonym',      -- Cue <-> Cue 语义近似边（Embedding 自动织网）
                          'co_occur',     -- Cue <-> Cue 共现边
                          'temporal',     -- Memory <-> Memory 同会话时序关联边
                          'compacted_to', -- 旧碎片 -> 归并后高密度记忆的压缩溯源边
                          'distilled_to', -- Memory -> Wiki 睡眠蒸馏溯源边
                          'wikilink'      -- Wiki <-> Wiki [[双链]] 关联边
                      )),
    weight            REAL NOT NULL DEFAULT 0.5,
    co_activation_cnt INTEGER NOT NULL DEFAULT 1,
    updated_at        INTEGER NOT NULL,
    PRIMARY KEY (src_type, src_id, dst_type, dst_id, edge_type)
);

CREATE INDEX IF NOT EXISTS idx_synapses_src ON synapses(src_type, src_id);
CREATE INDEX IF NOT EXISTS idx_synapses_dst ON synapses(dst_type, dst_id);
CREATE INDEX IF NOT EXISTS idx_synapses_weight ON synapses(weight);

-- 7. 激活与强化日志（用于 ACT-R 幂律时间衰减）
CREATE TABLE IF NOT EXISTS activation_logs (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    target_type       TEXT NOT NULL CHECK (target_type IN ('memory', 'wiki')),
    target_id         TEXT NOT NULL,
    source_agent      TEXT NOT NULL,
    source_session_id TEXT,
    event_type        TEXT NOT NULL CHECK (event_type IN ('create', 'recall', 'reinforce', 'penalize')),
    delta_weight      REAL NOT NULL DEFAULT 0.0,
    triggered_cues    TEXT,
    created_at        INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_act_logs_target_time
    ON activation_logs(target_type, target_id, created_at DESC);

-- 8. FTS5 倒排索引（断网降级与关键词快速召回）
CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(
    target_type UNINDEXED,
    target_id UNINDEXED,
    compact_text,
    tokenize = 'unicode61'
);

```

## 4. 核心机制：压缩、无感采集与双工扩散

### 4.1 借鉴 AOCI-CODE 的高密度压缩格式（`engine/compressor.rs`）

[AOCI-CODE](https://github.com/aoci-spec/aoci-code) 通过 **4 字符坐标标签 + 单字母语义槽（F/R/A/S）+ SHA-256 绑定**，将几十万行代码压成几百行高密度索引。`amem` 将这套理念泛化到 Agent 通用记忆中，每条记忆在存储与召回时默认压缩为**一行极简编码**：

```
[GP8K] F:Colima 0.8 拉取 ghcr.io 超时需设 DNS 解析器 | C:~/.colima/default/colima.yaml | G:仅改 daemon.json 无效，必须 colima restart | W:global/local-env-docker

```

* **4 字符坐标 `[S D I T]`**：

  * `S`（Scope）：`G` 全局 / `P` 项目 / `S` 会话专项 / `E` 临时

  * `D`（Domain）：`E` 环境运维 / `C` 代码架构 / `P` 个人偏好 / `B` 业务规则 / `T` 工具链

  * `I`（Importance）：`0`–`9` 重要度分档

  * `T`（Type）：`K` 排障坑 / `R` 约束规矩 / `D` 决策 / `S` 会话进展

* **单字母语义槽（FCGW）**：

  * `F`（Fact/Fix）：核心事实或结论

  * `C`（Context/Condition）：生效条件、路径或前置依赖

  * `G`（Gotcha）：**最值钱的“隐性坑/绝不能踩的雷”**（对应 AOCI-CODE 的 `S` 槽）

  * `W`（Wiki Pointer）：若已蒸馏或关联到新皮层 Wiki，直接挂上 slug 指针

### 4.2 三级自动压缩与自动整理流水线

为了避免本机运行数月后记忆库膨胀、噪音堆积，`amem` 后台自动执行三级无感压缩：

1. **L0 → L1（采集期预过滤与真实提炼）**：

   * 本地规则引擎只负责剔除纯寒暄、超长编译日志、重复堆栈和完整文件转储，不直接生成最终记忆，也不冒充模型提炼结果。

   * 有效微批由 DeepSeek Chat 在后台真实提炼；通过严格 JSON 校验后，才把连续“报错 → 尝试 A 失败 → 尝试 B 成功”的试错过程压缩为 `[...K]` 单行记忆并保留关键结论。模型不可用时批次保持待处理，不由本地规则伪造成功。

2. **L1 → L2（周期性聚类归并 / Auto-Compact）**：

   * 后台定时扫描 `status = 'active'` 的碎片：若同 `workspace` 下多条记忆共享 ≥ 2 个核心词项或向量余弦相似度 ≥ `0.86`，调用轻量 LLM 合并为 1 条更凝练的新条目（保留最新有效事实、消解矛盾）。

   * 被合并的旧碎片标记 `status = 'compacted'`、建立 `compacted_to` 边，并在超过 14 天后清空 `raw_content` 释放磁盘空间。

3. **L2 → L3（睡眠蒸馏进新皮层 Wiki + SHA-256 漂移检测）**：

   * 围绕同一主题累计 ≥ 3 条高活跃度碎片时，触发 `wiki/distiller.rs` 增量融合写入 `~/.amem/wiki/*.md`，同步更新 `index.md` 与 `log.md`。

   * 每次扫描 Wiki 目录先比对 `content_sha256`——**指纹未漂移绝不重算索引和 Embedding**。

以上编号描述压缩阶段。第 8 节的 L2 质量门禁作用于新记忆写入前，按同工作区的相似度和证据决定是否更新有效期、创建替代关系。

### 4.3 被动无感采集与 DeepSeek Chat 后台提炼（目标态）

采集与提炼采用以下契约，持久可恢复微批仍是稳定性验收项。

1. **增量读取与身份保留**：监听本地 YAML 声明的 Agent 会话日志，按既有适配器读取增量内容，保留来源 Agent、Session、Workspace 与 passive ingest 身份，不改变 peer sessions 的既有语义。
2. **规则只做预过滤**：剔除明显无价值内容并形成有效微批；本地规则结果不得冒充模型提炼结果，也不得在 DeepSeek 未配置时伪造提炼成功。
3. **微批先可恢复，再调度**：原始微批与来源信息只有在持久化且 Daemon 重启后可恢复时，才允许推进对应读取游标；文件事件回调不得同步等待 Chat 响应。
4. **真实后台调用**：后台以 system/user 消息调用所配置 OpenAI 兼容 `/v1/chat/completions`，默认模型为 `deepseek-chat`、`max_tokens=8000`、`temperature=0.2`，只发送当前必要微批与必要来源上下文。
5. **严格数据契约**。后台采集默认返回 `{"memories":[]}`。可提炼项限已证实的修复、明确的决策和用户偏好，必须有事实、2–5 个有辨识度的关键词和原文证据。
6. **受控入库**。本地复核后用紧凑记忆和 Cue 持久化，沿用 `content_sha256` 精确去重。语义去重和冲突替代按第 8 节验收。
7. **完成后提交，失败可恢复**：只有响应校验与应入库结果处理完成后才将微批标记完成。超时、断网、限流、非成功状态、空 choices 或非法 JSON 采用有界退避；达到上限仍保留原始微批与失败状态，全程不阻塞前台 recall。

### 4.4 双工联合激活扩散、Reranker 精排与跨会话感知（目标态）

综合 [Collins & Loftus 激活扩散](https://www.google.com/search?q=https%3A%2F%2Fen.wikipedia.org%2Fwiki%2FSpreading_activation)、[HippoRAG](https://www.google.com/search?q=https%3A%2F%2Fgithub.com%2Fosu-nlp-group%2Fhipporag) 同义边模式补全与 [ACT-R 激活方程](https://www.google.com/search?q=http%3A%2F%2Fact-r.psy.cmu.edu%2Fwordpress%2Fwp-content%2Fuploads%2F2012%2F12%2F459459.pdf)：

目标检索流程如下，均为行为描述而非实现代码：

1. **第一阶段采用本地粗排**。以精确关键词和 4096 维 Embedding 近似 Cue 点亮种子，沿用多跳激活扩散、ACT-R、范围偏置与状态过滤。Embedding 未启用、缺密钥、超时、断网或响应非法时，回退关键词和 FTS5 种子并标记降级。
2. **候选扩展**：Memory 最多保留 `top_k × 3`，Wiki 最多保留 `wiki_top_k × 3`，不得先截断成最终 TopN 再精排；不足 3 倍时提交全部真实候选，不复制、不补空文档。
3. **第二阶段：真实精排**：将查询、候选稳定索引和候选文本一次提交给 `Qwen/Qwen3-VL-Reranker-8B` 的 `/v1/rerank`。索引必须无损映射回原 Memory/Wiki 类型与 ID，响应必须完整且分数为 0 至 1 的有限数值。
4. **加权输出**：各类型粗排分数先归一化，再计算 `final_score = 0.7 × rerank_score + 0.3 × normalized_coarse_score`（权重可由 YAML 合法调整），分别按最终分数截取 Memory/Wiki TopN，同分保持粗排相对顺序。
5. **无阻塞降级**：Reranker 总超时不得超过 500 ms。未启用、缺凭证、超时、断网、非成功状态、响应不完整、索引或分数非法时，放弃整次精排，返回第一阶段原始 TopN 与原始粗排分数，设置 `degraded_mode=true`，不在前台重试或采用部分精排结果。
6. **本地契约兼容**：`/v1/recall` 请求不增加 Reranker 专用字段；`memory_hits/wiki_hits/peer_sessions/latency_ms/degraded_mode` 保持可用，精排失败不映射为本地 5xx，也不改变 peer sessions 语义。前台链路不调用 DeepSeek Chat。

## 5. 接口规范（HTTP / CLI / 极薄 MCP）

### 5.1 本地 HTTP API（`127.0.0.1:47319`）

所有请求携带 `Authorization: Bearer <local_token>`（CLI 与 MCP 自动从 `~/.amem/daemon.token` 读取）。

| 方法与路径 | 用途 | 关键参数 / 返回 | 
| ----- | ----- | ----- | 
| `POST /v1/recall` | 目标：粗排 + Reranker 精排，失败回退粗排；返回压缩碎片、Wiki 指针与同项目活跃会话 | 请求保持 `query`, `keywords[]`, `workspace_path`, `session_id`, `top_k`；响应保留既有五类字段与 `degraded_mode` |
| `GET /v1/sessions` | 列出本机活跃/近期所有 Agent 会话身份与专项任务 | 可选 `?workspace_path=...&status=active` | 
| `GET /v1/sessions/{id}` | 查看指定会话的进展和产出记忆，传 `workspace_path` 或 `all_workspaces=true` 之一 | 返回 `mission`, `rolling_digest`, `recent_memories[]` |
| `POST /v1/ingest/hook` | 接收 Shell / Agent 生命周期 Hook 异步推送的原始事件 | `agent_product`, `session_id`, `workspace_path`, `payload` | 
| `POST /v1/remember` | 显式强写入（仅用于用户明确要求记住的规则/事实） | `content`, `keywords[]`, `scope`, `session_id` | 
| `POST /v1/reinforce` | 赫布正/负反馈强化 | `target_type`, `target_id`, `signal` | 
| `GET /v1/wiki/{*slug}` | 按需读取 Wiki 全文或指定章节 | 可选 `?section=<heading>` | 
| `POST /v1/consolidate` | 手动触发自动压缩、ACT-R 重算与 LLM Wiki 蒸馏 | `compact`, `distill` | 

### 5.2 CLI 命令规范（供 `dsh`、`codex` 与终端脚本调用）

```
# 1. 启动常驻守护进程（同时拉起 HTTP 网关、被动日志采集器、Wiki 监听器与后台压缩器）
amem daemon start

# 2. 双工检索（默认输出 AOCI 风格极简压缩行 + 命中 Wiki 指针 + 同项目其他活跃会话）
amem recall "支付回调幂等校验" --keywords "支付,幂等" --session dsh:tty1

# 3. 跨会话互访：查看本机正在跑的其他 Agent 会话在干什么
amem session ls
amem session peek codex:01JQX9A2B3C4   # 直接读取该 codex 会话的专项进展与刚踩的坑

# 4. 按需读取命中的新皮层 Wiki 章节
amem wiki read projects/pay-service --section "回调幂等设计"

# 5. 显式强记忆（日常靠后台自动采集，仅特殊强指令时手动调）
amem remember "本仓库禁止在热路径使用 unwrap()" --keywords "rust,unwrap,规范" --scope project

# 6. 手动触发一次全量压缩整理与睡眠蒸馏
amem consolidate --compact --distill

# 7. 极薄 MCP Server（仅暴露 4 个只读/互访/强记工具，不强迫 AI 每次写）
amem mcp

```

### 5.3 极薄 MCP Server 工具定义（`amem mcp`）

| MCP Tool 名称 | 定位 | 必填参数 | 可选参数 | 
| ----- | ----- | ----- | ----- | 
| `memory_recall` | 双工检索总体记忆与 Wiki 指针 | `query` | `keywords[]`, `workspace_path`, `session_id`, `top_k` | 
| `memory_read_wiki` | 按章节深读新皮层 Wiki | `slug` | `section` | 
| `session_peek` | 跨 Agent 查看会话进展与记忆，列表位于 `sessions` 字段，两种回包均带 `trust` | `session_id`（传 `"list"` 列出活跃会话） | `workspace_path` |
| `memory_remember` | 仅响应用户显式“记住这个”指令 | `content`, `keywords[]` | `scope`, `workspace_path`, `session_id` | 

## 6. 配置文件与精简 `SKILL.md`

### 6.1 目标配置文件（`~/.amem/config.yaml`）

以下仅展示本次三模型目标配置结构与关键默认值，属于配置契约示意，非实现代码；完整可加载示例和 LLM 独立后台超时等全部字段以 `local-model-configuration` 规格及后续设计为准。

```yaml
daemon:
  host: "127.0.0.1"
  port: 47319
  compact_interval_secs: 1800
  distill_interval_secs: 7200

collector:
  enabled: true
  idle_flush_secs: 90
  sources:
    - adapter: "codex"
      path: "~/.codex/sessions"
    - adapter: "claude-code"
      path: "~/.claude/projects"
    - adapter: "dsh"
      path: "~/.dsh/history"

embedding:
  enabled: true
  model: "Qwen/Qwen3-VL-Embedding-8B"
  base_url: "http://localhost:8000/v1"
  api_key_env: "AMEM_EMBEDDING_API_KEY"
  dimensions: 4096
  batch_size: 128
  timeout_ms: 2000
  synonym_threshold: 0.86

reranker:
  enabled: true
  model: "Qwen/Qwen3-VL-Reranker-8B"
  base_url: "http://localhost:8000/v1"
  api_key_env: "AMEM_RERANKER_API_KEY"
  timeout_ms: 500
  candidate_multiplier: 3
  rerank_weight: 0.7
  coarse_weight: 0.3

llm:
  enabled: true
  model: "deepseek-chat"
  base_url: "https://api.deepseek.com/v1"
  api_key_env: "DEEPSEEK_API_KEY"
  max_tokens: 8000
  temperature: 0.2
  # 独立后台 timeout_ms 为必需契约，完整取值与校验见对应规格。

wiki:
  dir: "~/.amem/wiki"
  watch_fs: true
  distill_min_cluster: 3
  git_versioning: true

spreading:
  max_hops: 2
  gamma: 0.60
  fan_out_alpha: 0.50
  actr_beta: 0.15
  firing_threshold: 0.35
```

配置加载与安全边界：

- `amem/config.yaml` 是当前本地三模型配置来源，真实配置由 Git 忽略；旧 `config.toml` 不与 YAML 隐式合并。YAML 缺失时使用内置安全默认值，本地关键词/FTS5 能力保持可用。
- 三个模型的 `enabled/model/base_url/api_key/api_key_env` 相互独立，可连接不同服务并分别启停。Harbor 环境可以提供或覆盖服务地址与凭证注入，但 amem 运行时不依赖 Harbor CLI。
- 启动校验要求 Embedding 为 4096 维、批次至多 128、候选倍率为 3、Reranker 超时至多 500 ms、权重非负且和为 1，以及 LLM `max_tokens` 至多 8000。
- 本地 YAML 的非空明文 `api_key` 优先；未填写时才从 `api_key_env` 指定的环境变量读取。密钥不进入配置回显、错误或调用日志，缺失密钥只使对应模型进入未配置/降级状态，不波及其他本地能力。

### 6.2 实战导向 `SKILL.md`（不强迫 AI 每次写，只教它用好检索与互访）

```
---
name: shared-local-memory
description: 访问本机双工共享记忆（amem）与跨 Agent 会话进展；日常记忆由后台守护进程自动采集压缩，无需手动维护。
---

# 本机共享记忆使用指南

本机后台守护进程会自动从你的会话日志中提炼与压缩记忆，**你不需要在每次任务结束后手动保存日常进度**。只需在以下三个时机调用 `amem`：

1. **接手复杂任务或遇到报错前，先做双工检索**：
   `amem recall "<任务简述>" --keywords "<2到5个核心词>"`
   - 若命中 `wiki_hits`，按返回的 `headings` 精准读取对应章节：`amem wiki read <slug> --section "<章节名>"`。
2. **需要衔接其他 Agent / 会话的工作时，直接跨会话查看**：
   - 运行 `amem session ls` 查看本机其他活跃会话（如 `codex`、`dsh`）的专项任务；
   - 运行 `amem session peek <session_id>` 获取对方滚动压缩后的最新进展与踩坑记录。
3. **仅当用户明确要求“记住这条规矩/偏好”时，才手动显式写入**：
   `amem remember "<精炼结论>" --keywords "<3到5个核心词>" --scope <global|project>`

```

## 7. 单机能力建设里程碑

本表记录单机底座的目标。当前验证范围、开源门槛和多机路线以第 8 节为准。

| 阶段 | 目标范围 | 验收标准 |
| ----- | ----- | ----- | 
| **M1：海马体与会话底座** | SQLite WAL（含 `sessions` + `memories` 紧凑行格式）+ `axum` Daemon + `amem recall / session` CLI + 精确关键词扩散 | 多会话独立注册与互访跑通，单行压缩召回延迟 < 10ms | 
| **M2：无感被动采集与自动压缩** | `collector` 日志增量 tail（Codex / dsh 适配器）+ 后台微批提炼 + AOCI 风格单行压缩 + 周期性聚类折叠 | 零主动 MCP 调用下，`dsh` 排障完成后 2 分钟内自动沉淀压缩记忆并可被 `codex` 召回 | 
| **M3：近似织网与新皮层 Wiki** | 外部 Embedding 近似边 + ACT-R 衰减 + `wiki/parser.rs` & `watcher.rs`（SHA-256 漂移检测）+ 双工联合召回 | 无字面重合的近似词成功唤醒热碎片与 Wiki 指针，支持按章节渐进读取 | 
| **M4：睡眠蒸馏与全机生态** | `wiki/distiller.rs`（海马体聚类自动合入 Markdown Wiki）+ `amem mcp` 极薄壳 + 跨平台开机自启 | 长期运行记忆体积受控，全机多 Agent 共享总体记忆且跨会话接力顺畅 | 

## 8. 单机质量攻坚与开源路线

### 8.1 内置助手与记忆观测验收

AMEM 对话是内置助手的统一入口。用户可直接交代当前任务，也能问助手记得哪些偏好、某个结论的依据是什么，或从证据综述继续处理本机任务。追问和执行可携带来源留在同一对话。外部宿主使用同一套记忆服务。 [其他 AI 如何接入 AMEM](AI_INTEGRATION.md)

会话卡展示来源、工作区和最近记录时间。记忆问答要能说明覆盖范围、证据所在和不足。3D 观测台以真实召回事件点亮通路，用独立轨迹区分并发请求。历史回放供复查。成熟 Agent 的后续验收包括跨会话与跨 Agent 的持续工作态势、可追溯任务交接，以及受控的执行、恢复和复盘。

### 8.2 四道质量门槛

1. **采集与写入**。L0 在本机识别工具回执、系统提示回显、少于 15 字且无技术实体的纯寒暄，以及超过 3,000 字的原始 diff 或堆栈，保留有意义的技术讨论。出站 Embedding、Reranker 和 LLM 文本先脱敏，包括 API Key、Bearer、私钥及环境变量式凭据。L1 默认 NOOP，由本地复核事实、2–5 个关键词及原文确证。L2 用 4096 维向量在同工作区检索最多三条已建索引的近邻。相似度达到 0.90 且技术事实相符时复用旧记忆。相似度达到 0.78 的可疑候选进入新旧判定。经证据确认的替代用 `valid_to` 关闭旧版本，在同一事务中保存新条目和替代关系。历史记忆向量逐批补齐。
2. **图谱、Wiki 和量化质量**。每个 Cue 的近似边至多保留 5 条且相似度至少 0.84，共现边退出主扩散，Cue 出度超过 40 时提高扇出惩罚。Wiki 写入前后记录本机 Git 修订，新增结论带 `<!-- src: … -->`，有时间戳证明废弃后把旧命令、端口、路径或报错码移入「已废弃方案」。用 `amem eval` 回归精确、同义、时序和负样本，累计 30–50 道真实问题。精确题查 Top-3，同义题查低字面重合的有效结果，时序题查当前有效方案，负样本应为空。记录 Hit@5、误召率、P95 和平均上下文 Token 估算。
3. **采集健康**。优先选择稳定生命周期 Hook，文件日志作为可贡献的增量适配器。接入协议见 [Agent 采集适配器](ADAPTERS.md)。`ingest_cursors` 持久记录 JSONL 来源的解析成功、失败和连续失败数。连续 20 条无法解析时，`amem status` 和工作台显示格式漂移告警。恢复后告警消除，累计次数保留。
4. **长程自用与发布验收**。用工作中真实出现的跨 Agent 接力、回顾和负样本衡量可用性。在单机稳定性通过后，对外发布可复现的示例、安装方式与演示。公网 Hub 和跨平台多机扩展沿用独立路线。

### 8.3 30 天自用与开源计划

| 周次 | 验收内容 |
| --- | --- |
| 第 1 周 | 切换加固版常驻 Daemon，实际持续运行 Codex、Pi 和 DeepSeek Harness。核验噪音隔离、模型出站脱敏、NOOP、3D 拖拽和实时点亮，以及对话卡片、来源与侧栏动效 |
| 第 2 周 | 自然积累 150–300 条高质量记忆，观察实际 `distill=true` 后的 Git 增量、来源和技术字面量，每天用观测台查看真实召回并记录增强或削弱反馈 |
| 第 3 周 | 完成 30–50 道真实问题和 2–3 轮调参，在 5,000 条模拟记忆下记录内存、磁盘变化和本地召回 P95，目标 250 ms 以内。另测外部模型端到端延迟 |
| 第 4 周 | 提供 Windows、macOS、Linux 安装方式或预编译产物，给出无需模型 Key 的 `amem demo`，目标是 30 秒内打开可交互的 3D 示例。录制约 45 秒，展示解决问题、真实触发、沉淀到 Wiki、另一 Agent 后续唤醒和追溯来源 |

发布定位为 Local-first Rust 双工记忆底座，提供跨 Agent 被动采集、激活扩散、本机 Git 管理的 Wiki 和实时 3D 观测台。

### 8.4 2026-12-05 愿景核验

| 能力 | 已经验证 | 下一项验收 |
| --- | --- | --- |
| 单机记忆全链 | 14 类 Agent 来源、1,231 个已导入会话、7,395 条有效历史记忆关联到 264 页 Wiki。8,438 个正文锚点可回到页面来源表 | TRAE 逐轮正文、更多宿主覆盖和持续采集质量 |
| AMEM 对话理解工作 | sample-app 交接可引用各 Agent 的真实会话。跨项目概览按最近 24 小时的证据呈现各 Agent 的任务、进展和最近观测时间，并能回查原会话。本机实测覆盖 8 个 Agent 和 5 个项目 | 更长时间窗的工作历史、更多宿主的实时生命周期 |
| 3D 观测 | 立体旋转、缩放和节点拖拽已接入。隔离测试验证 Codex 与 Pi 两次真实召回在响应返回前同时发布，同一传播边可共享且两方均返回符合条件的记忆 | 日用长期观察、更多宿主并发与大图资源验收 |
| 质量防退化 | 常驻 Daemon 已启用 L0、L1、L2、解析漂移告警、图谱护栏和 Git 溯源。264 页历史 Wiki 完成提炼。生产配置通过了真实 Codex 接力和无关问题两条冒烟 | 老记忆向量覆盖、睡眠蒸馏长期观测和四类真实回归 |
| Hub 和 Agent 运行时 | Hub 登录、配对、租户隔离和会话与记忆创建同步已通过两台 Windows 客户端的隔离测试。AMEM 对话可携带选中的记忆来源，在本机执行模式内使用 Pi | Wiki 修订冲突、向量与反馈同步、跨平台真机及公网部署。自主任务编排和恢复另验 |

实现与验收记录见 [个人偏好跨宿主验证](../../openspec/changes/shared-personal-memory/verification.md)、[质量加固](../../openspec/changes/harden-local-memory-quality/verification.md)、[Codex 到 Pi 接力](../../openspec/changes/live-agent-session-handoff/verification.md)、[本机历史](../../openspec/changes/build-local-agent-history/verification.md)、[实时召回](../../openspec/changes/live-recall-observatory/verification/report.md) 和 [Hub 实验验证](../../openspec/changes/refresh-workbench-and-add-hub/verification/report.md)。
