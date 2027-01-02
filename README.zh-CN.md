<p align="center"><a href="https://github.com/loyeruio/amem/blob/main/README.md">English</a> | <strong>简体中文</strong></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./harness/pi/ui/src/assets/amem-mark.svg">
    <img src="./harness/pi/ui/src/assets/amem-mark-light.svg" width="64" height="64" alt="Amem 标志">
  </picture>
</p>
<h1 align="center">Amem</h1>
<p align="center"><strong>Amem（Agent Memory）— Agent 的统一记忆中枢。</strong></p>
<p align="center">在 Claude Code 聊过的事，换到 Codex、Cursor 或 Cline 还能接着做。Amem 通过 MCP 让这些工具共用一份本地记忆。</p>

<p align="center">
  <a href="./LICENSE"><img alt="许可证：Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <a href="https://www.npmjs.com/package/@loyeruio/amem"><img alt="npm 最新版本" src="https://img.shields.io/npm/v/@loyeruio/amem?label=npm&amp;color=475569"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="MCP：stdio" src="https://img.shields.io/badge/MCP-stdio-475569">
  <img alt="平台：Windows、Linux、macOS" src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

## 快速上手

**1 · 安装并打开**　需要 Node.js 20 或更新版本。

```sh
npm i -g @loyeruio/amem
```

没有自动打开浏览器就运行 `amem open`。Windows 的 PowerShell 如果拦截脚本，请用 `npm.cmd` 和 `amem.cmd open`。

[0.2.0 更新说明](https://github.com/loyeruio/amem/blob/v0.2.0/CHANGELOG.zh-CN.md#020) · 支持 Windows x64、Linux x64 和 macOS（Apple 芯片、Intel）。安装后用 `amem --version` 核对版本。

**2 · 找到一句熟悉的话**　在「会话」中搜项目名，打开一段对话。没有记录就到「个人设置 → Agent 来源」检查日志。想先看看效果，打开「记忆观测台」拖动演示星图，或去「AI 印象」看示例卡。预览无需模型，也不会改动你的资料。

**3 · 让另一个 Agent 找到它**　在「使用说明 → 接入 MCP」选客户端，点「写入配置」。没有识别到安装位置时，复制命令去终端运行，或把 JSON 合并到客户端的 MCP 设置。保持 Amem 运行，重连 MCP 或重开客户端，在新对话里问它：

> 请用 Amem 查一下我们上次说的登录页，找到最后定下来的那句话，给我原文和出处。找不到就直说。

### 也可以让 Agent 帮你装

```text
请按 Amem 仓库 README 安装并启动个人版。先看系统、现有配置、amem --version 和 amem status，保留原库和其他服务。只接入我当前的客户端。
Windows 优先用 npm.cmd、amem.cmd。优先运行 install-mcp 对应的客户端命令。需要手动接入时用 install-mcp all --print-json 获取本机绝对路径和参数，合并配置，别猜 PATH。
检查当前连接里是否真的有新版 Amem 工具。工具未加载或仍是旧版，请先停在这里，告诉我重连 MCP 或重开客户端，并给我一句新对话里用的验证提示。
重连后用 session_peek 列会话，再用 session_read 核对一句原话。没有会话就检查来源，不要声称已经搜到。不要索取聊天里的密钥，不要自行上传历史或开启全库整理。
```

### 想先得到一张自己的卡？

> 请根据我们实际聊过的事，写一句你对我的印象。有把握就附一个 MBTI 协作类型。让我一次看完，确认后再调用 `memory_submit_impression` 保存，类型用 `mbti_code`。

保存后，打开「AI 印象」就能看到这位 Agent 署名的卡片。单张卡不要求本机已有历史，也不用另配模型。协作类型只代表它的观察。想看多位 AI 的综合画像，再到「个人设置 → 模型配置」选服务商、填密钥并测试。云服务会接收你选中的材料，可能收费。也可选择本机 Ollama。

<details>
<summary>接入其他客户端、试跑 3 段会话和更新</summary>

日志读取和自动配置是两项独立能力。`amem install-mcp` 支持以下目标。

| 客户端 | 命令参数 |
| --- | --- |
| Codex、Claude Code、Cursor、Gemini CLI | `codex`、`claude-code`、`cursor`、`gemini-cli` |
| Antigravity、WorkBuddy、TRAE | `antigravity`、`workbuddy`、`trae` |
| VS Code 中的 Cline、Roo Code | `cline`、`roo-code` |

例如 `amem install-mcp workbuddy`。可选 `--dry-run` 查看计划，`--compact` 只加载 9 个常用工具。`amem install-mcp all` 只处理已检测到的客户端，跳过不同来源的同名配置，损坏的文件仍报错。TRAE 多个版本共存或使用其他编辑器时先核对路径，必要时用 JSON。Windows 的 npm 原生程序位于 `npm.cmd root -g` 输出目录下的 `@loyeruio\amem\vendor\amem.exe`。在自定义实例中按网页生成的完整命令保留端口和数据目录。

- `amem config` 列出本机服务的模型状态和预设。`amem config --provider ollama --model 已安装的模型名` 发送短样例，测试成功后只保存语言模型。云端可选 `deepseek`、`qwen`（北京）、`siliconflow`（中国站）、`siliconflow-intl`（国际站）、`openai`、`gemini`、`mistral`、`groq`、`openrouter`。测试前核对账号对应的域名。使用 `--key-stdin` 从本机密钥管理器管道读取，或让用户直接在设置页填写。密钥保存在本机设置文件中。
- `amem sample` 只做预览，从近期会话中优先选较短的，最多 3 段。输入预算为 40,000 tokens。若只选中长对话的一部分，预览会标明本次处理多少条消息，其余留待下次。向用户展示所选内容、目标服务和预算，确认后运行 `amem sample --confirm <selection>`，用 `amem sample --status` 查看进度。使用自定义端口时各步加上同一个 `--port`。提炼可能没有可保存的结果。
- 多份批注、Wiki 和署名短评可以一起给用户审阅，逐项保存确认过的内容。另行说明模型处理的范围与开销。客户端仍可能要求工具授权。
- 安装时可设置 `AMEM_NO_AUTO_OPEN=1`。在终端前台运行用 `amem up`。更新后比对 `amem --version` 和 `amem status`，旧进程不会自己切换。等任务完成，停掉对应实例再重开工作台，重连 MCP。

</details>

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 的全量 3D 记忆星图，右侧显示命中的会话原文"></p>
<p align="center"><em>暗色模式下的全量 3D 记忆星图，右侧可查看搜索结果和对应的会话原文。截图使用演示数据。</em></p>

## 能做什么

- **一个二进制就能跑。** 原生 Rust，数据落到本机 SQLite（WAL）和 Markdown Wiki，省去 Docker、Postgres、Neo4j、Qdrant 和 Python 环境。实测 Windows x64 构建产物约 40 MiB。
- **跨工具查会话和记忆。** 可以在工作台或通过 MCP 查找已接入的本地会话和保存的记忆。[查看你的 Agent 支持范围](#哪些-agent-能读到会话原文)
- **一条批注，可以回到那轮对话。** 有原文的会话可以逐轮读，带出处的批注能跳回对应消息，发现有出入就直接改或删。
- **在星图里看见召回。** WebGL 3D 星图会点亮本次查询经过的路径，记忆、关键词和 Wiki 的关联一眼可见。
- **默认存在本机。** 会话和记忆默认留在自己电脑上。有多设备需求，再配对 Hub 同步。 [连接 Hub 与设备同步](./docs/HUB_EDGE.md)

## 为什么用 Amem？

| | 各工具自带的历史，或容器部署 | Amem |
| --- | --- | --- |
| 换个 Agent 接着做 | 上下文跟着原来的工具走。 | 接入 MCP 就能查同一份本地记忆。 |
| 核对一句结论 | 看完摘要还得自己翻原文。 | 有出处的批注能直接打开那轮。 |
| 在本机跑起来 | 容器方案还要管服务和存储。 | 一个程序、一个本地数据目录。 |

## 接入 MCP 之后，可以怎么用？

### 换了 Agent，怎么接着做？

假设你在 Claude Code 里做了一半数据库迁移，现在想交给 Codex。在同一台电脑上给 Codex 接入 Amem，重连 MCP 后打开项目，直接问它。

> 帮我找一下上次跟 Claude Code 做迁移时的对话。哪些检查已经通过了？还有哪一步没做？先把依据给我看，再接着做。

只要本机还能读到原文，查旧对话就不需要给 Amem 另配模型。用 Antigravity 也可以这样问。[查看接入说明](https://antigravity.google/docs/mcp/)

### 记得聊过，想不起来在哪儿？

> 我提过停用令牌以后要保留调用记录。帮我跨项目找找当时的原话，看看后来有没有改过主意。

记得项目名就带上，不记得也可以先跨项目找。遇到说法不一致，让 Agent 把当时的提问和后来的答复放在一起，核对时间和适用条件。

### 想自己核对结果？

打开「项目记忆」，根据你想知道的事选一个入口。

| 想知道什么 | 去哪里看 |
| --- | --- |
| 当时要求做什么，实际检查了什么？ | 在「工作审阅」选中那段会话，点击轮次回到原文。 |
| 当时的决定现在还算数吗？ | 在「项目记录」查看依据和后续变更。 |
| 这套流程下次怎么用？ | 在「专题 Wiki」看整理好的步骤，展开来源核对。 |

想继续追问，可以让 Agent 沿着某个决定找相关的修改和验收记录，逐条给出处。[查询范围与关联路径](docs/HUB_EDGE.md#查询范围与关联路径)

### AI 把一次例外当成了习惯？

比如你只为某个客户改了一次交付格式。到「AI 印象 → 六维观察」打开那次经历，核对原话，点「补充或纠正」，再选「只限当时」。

纠正已有观察不需要模型。你写的补充留在本机。下次生成印象会跳过这条解读，原对话仍可能作为会话材料入选。分享前可以关掉 MBTI。

### 把这次解决的问题，变成下次能用的经验

同一类故障排查过一次，就把有效步骤、适用条件和验证方法记下来。仓库特有的做法留在项目记忆里。确认一条技术经验适用于其他项目后，可以把它存成全局记忆。希望不同 Agent 都遵守的协作偏好，则写进通用规范。

> 把刚才验证过的修复记到当前项目。写清楚碰到什么现象、哪几步有效，以及怎么确认问题真的修好了。再提炼一条可能适用于其他项目的经验，等我确认后存成全局记忆。

### 把做完的工作整理成 Wiki

会话已经有批注时，可以用 Amem 配置的语言模型，把这段会话的批注整理成 Markdown Wiki，保留来源。搭建流程、迁移步骤和反复用到的排查方法，都可以整理到这里。

> 把这次迁移会话里已保存的批注整理成一页 Wiki。保留验证过的步骤、回滚条件和出处。

## 怎么用 Amem

### 先从工作台开始

1. 打开[本地工作台](http://127.0.0.1:47319/)，在「会话」里选一个项目和一段对话，逐轮查看原文。如果少了某个工具的会话，到「个人设置 → Agent 来源」检查采集位置。
2. 遇到值得留住的结论，可以给那一轮加批注。到「记忆观测台」用关键词查已保存的记忆，打开结果可以回看出处。星图会随记忆和 Wiki 的积累逐渐丰富。
3. 想在正在用的编程工具里接着做，按上面的命令接入 MCP，问 Agent「上次这个决策是怎么定的？把原话也找出来」。Agent 可以用 `session_search` 找会话、用 `session_read` 查原文，再用 `memory_remember` 保存你确认过的结论。

### 哪些 Agent 能读到会话原文？

打开「个人设置 → Agent 来源」，就能看到本机发现的 Agent 和已索引的会话数。「已读到原文」表示实际打开了一段会话并读到对话；「原文已建索引，待抽查」表示以前读到过，可以点「抽查一段」核对当前文件。如果只剩索引，可在「编辑采集路径」里检查日志目录或数据库是否搬过家。检查在本机完成，无需配置模型。

| 本地历史支持范围 | Agent 与具体限制 |
| --- | --- |
| 可读取支持格式的逐轮对话 | Claude Code、Codex、Cursor、Grok Build、DeepSeek Harness、Gemini CLI、Antigravity、Kiro、OpenCode、GitHub Copilot、Cline、WorkBuddy、CodeBuddy、Qoder、Qwen Code、千问办公、Kimi Code CLI、Kimi Work、iFlow CLI、CoStrict CLI、QClaw、OpenClaw、Hermes Agent、ZCode CLI、MiMo Code 和 MiniMax Code。Codex 和 DeepSeek Harness 支持直接读取相应的 Zstandard 归档。 |
| 仅有部分历史，或取决于日志格式 | TRAE 接入本地摘要。Claude Code 只剩历史输入文件时，仅能读到你的发言。Pi Agent 和 Roo Code 有采集路径，能否逐轮阅读取决于记录格式；Pi 还可通过 Amem 生命周期 Hook 同步。 |
| 尚无专用本地读取器 | 豆包办公、钉钉悟空、百度 Comate、通义灵码和 TRAE CLI 暂无专用本地读取器。ChatGPT 网页版和 DeepSeek 网页版的云端历史也不在本机采集范围内。安装 MCP 不会自动导入该客户端的聊天历史。 |

即使 Amem 读不到某个客户端的历史，只要它能接入 MCP，就能查已有记忆、保存你确认过的决定，也能写[署名卡片](#想先得到一张自己的卡)。给某一轮加批注需要能核实原文，创建会话 Wiki 需要已索引的会话和你确认过的草稿。[本地格式与路径](./docs/ADAPTERS.md#文件适配器)

### 配不配置模型，有什么区别？

| 配置 | 能做什么 |
| --- | --- |
| **Amem 里不配模型** | 导入和浏览本机会话、按关键词查已保存的记忆、手写批注、读已有 Wiki，以及通过 MCP 读写上下文。这些操作在本机完成，Amem 无需调用模型。 |
| **配置语言模型** | 可以提炼会话批注、把已有批注整理成 Wiki，或生成 AI 印象和协作规范。可以先选一段会话整理，看看结果是不是你想要的。 |
| **配置向量模型** | 已建立向量索引的记忆可以按意思查找。例如「还能查到以前的请求吗」可能匹配「保留调用记录」。 |
| **配置重排模型** | 深度检索时，按相关性调整已有候选的顺序。 |
| **配置决策模型** | 在深度检索中挑选证据，提示核对上下文或冲突。它不能生成摘要，也不会改写历史。 |
| **全部配置** | 可以先提炼记忆，再按语义找候选、排序和核对依据。各模型按需使用，不保证每次都能找到答案。 |

各项可以独立启用。「使用说明 → 模型怎么选」里有同一个问题在不同配置下的对照。决策模型默认关闭，使用[百炼 System One](https://help.aliyun.com/zh/model-studio/decision-model-api)。填写自己所在地域的工作空间地址（到 /compatible-mode/v1）和单独的密钥，测试后保存。观测台的深度检索或 MCP 的 `deep_search: true` 可能发送问题及少量候选记忆或会话原文片段。仅本机检索不调用它，关闭或失败时保留原有检索。

在「个人设置 → 模型配置」里选一个服务商预设，核对站点和模型名称，也可以手动填写。服务需要鉴权时再填密钥。已在本机运行的 OpenAI 兼容服务也能接用。启用云端模型后，Amem 会在执行相关功能时发送所需内容，费用按服务商的计费规则计算。 [隐私说明](./SECURITY.md)

<details>
<summary>手动安装、Windows PATH 与排错</summary>

**下载二进制。** 从 [GitHub Releases](https://github.com/loyeruio/amem/releases) 下载对应平台的压缩包和 `SHA256SUMS.txt`。解压前核对压缩包对应的 SHA-256。

| 平台 | 查看压缩包 SHA-256 |
| --- | --- |
| Windows | `Get-FileHash -Algorithm SHA256 .\amem-windows_x86_64.zip` |
| Linux | `sha256sum amem-linux_x86_64.tar.gz` |
| macOS | `shasum -a 256 amem-macos_aarch64.tar.gz`（Intel 上用 `amem-macos_x86_64.tar.gz`） |

解压后在 Windows 上运行 `.\amem.exe up`，在 Linux 或 macOS 上运行 `./amem up`。也可以把可执行文件所在目录加进 `PATH`。

**从源码构建。** 在仓库根目录用稳定版 Rust 和 Node.js 22 构建。

```sh
npm --prefix harness/pi/ui ci
npm --prefix harness/pi/ui run build
cargo build --release --locked
```

运行 `./target/release/amem up`，Windows 上用 `.\target\release\amem.exe up`。

**Windows PATH。** 添加 `PATH` 后重新打开终端和客户端。Windows PowerShell 5.1 里分两行执行安装和启动命令，如果脚本执行策略拦住 npm 的启动脚本，就用 `npm.cmd` 和 `amem.cmd`。如果 MCP 客户端仍找不到程序，把命令改成 `amem.exe` 的绝对路径。通过 npm 安装后，文件在 `npm.cmd root -g` 输出目录下的 `@loyeruio/amem/vendor`。

**更新。** 运行 `npm i -g @loyeruio/amem@latest`。

</details>

## 数据怎么走

```mermaid
flowchart LR
    H[本地会话日志] --> C[采集器]
    C --> M[记忆引擎]
    M <--> S[SQLite 和 Markdown Wiki]
    M --> P[MCP]
    M --> U[网页工作台]
```

CI 构建覆盖 Windows x64、Linux x64 和 macOS（Apple Silicon、Intel）。各版本的二进制文件以 GitHub Releases 中列出的文件为准。

## 一起改进

[查看 LoCoMo 证据检索和 8 道跨会话任务的实测结果与复跑步骤](./docs/BENCHMARKS.md)。

- Amem 正在快速迭代。下一阶段先让不配模型也能顺畅上手，并把模型用量和费用提示做清楚。
- 碰到读不出来的会话，欢迎带上系统、工具版本和一小段模拟日志来提 [Issue](https://github.com/loyeruio/amem/issues)。
- 项目采用 [Apache-2.0](./LICENSE)，漏洞反馈方式见 [SECURITY.md](./SECURITY.md)。

系统还有不少地方在完善，体验不周之处请大家多包涵。也欢迎把你实际遇到的问题告诉我们。
