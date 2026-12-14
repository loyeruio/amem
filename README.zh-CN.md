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

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 的全量 3D 记忆星图，右侧显示命中的会话原文"></p>
<p align="center"><em>暗色模式下的全量 3D 记忆星图，右侧可查看搜索结果和对应的会话原文。截图使用演示数据。</em></p>

## 能做什么

- **一个二进制就能跑。** 原生 Rust，数据落到本机 SQLite（WAL）和 Markdown Wiki，省去 Docker、Postgres、Neo4j、Qdrant 和 Python 环境。实测 Windows x64 构建产物约 40 MiB。
- **跨工具查会话和记忆。** 可以在工作台或通过 MCP 查找已接入的本地会话和保存的记忆。[查看你的 Agent 支持范围](#哪些-agent-能读到会话原文)
- **一条批注，可以回到那轮对话。** 有原文的会话可以逐轮读，带出处的批注能跳回对应消息，发现有出入就直接改或删。
- **在星图里看见召回。** WebGL 3D 星图会点亮本次查询经过的路径，记忆、关键词和 Wiki 的关联一眼可见。
- **默认存在本机。** 会话和记忆默认留在自己电脑上。有多设备需求，再配对 Hub 同步。 [Hub 与 Edge 配置](./docs/HUB_EDGE.md)

## 为什么用 Amem？

| | 各工具自带的历史，或容器部署 | Amem |
| --- | --- | --- |
| 换个 Agent 接着做 | 上下文跟着原来的工具走。 | 接入 MCP 就能查同一份本地记忆。 |
| 核对一句结论 | 看完摘要还得自己翻原文。 | 有出处的批注能直接打开那轮。 |
| 在本机跑起来 | 容器方案还要管服务和存储。 | 一个程序、一个本地数据目录。 |

## 快速上手

**1. 安装 Amem** · Node.js 20+

```sh
npm i -g @loyeruio/amem
```

npm 包内置 Windows x64 和 Linux x64 二进制，安装和更新只访问 npm。macOS 用户可查看 GitHub Releases，或按下方步骤从源码构建。

从 0.1.6 起，桌面全局安装时，只要 npm 允许运行安装脚本，Amem 就会在默认浏览器中打开。之后可运行 `amem open` 再次打开。想在终端前台运行，或使用早期版本时，运行 `amem up`。设置 `AMEM_NO_AUTO_OPEN=1` 可跳过安装时自动打开。

**2. 接上你常用的工具**

使用带安装命令的构建时，可以运行 `amem install-mcp all` 接入已检测到的工具，也可以单独接入。加上 `--dry-run` 可先预览。

| 工具 | 接入方式 |
| --- | --- |
| Claude Code | `amem install-mcp claude-code` |
| Codex | `amem install-mcp codex` |
| Cursor | `amem install-mcp cursor` |
| Gemini CLI | `amem install-mcp gemini-cli` |

**3. 打开** [127.0.0.1:47319](http://127.0.0.1:47319/)，从一段会话或一条已经保存的记忆开始。

**也可以让 Agent 帮你装。** 把这段发给你正在用的 Agent。

```text
请按 https://github.com/loyeruio/amem 的 README，在这台电脑上帮我安装并启动 Amem。
有发布包就用发布包，否则按 README 从源码构建。把 Amem 的 MCP 接入当前客户端。
打开本地工作台，试搜一段会话，带我找到原文，再告诉我下次怎么启动。
```

## 接入 MCP 之后，可以怎么用？

### 让 Agent 给你写一条短评

> 就我们一起做过的事，用你自己的口吻说说你对我的印象。可以直接根据这次对话来写。先让我看一眼，我同意后再用 `memory_submit_impression` 保存。

这条短评会出现在「AI 印象」里该 Agent 的卡片上。如果它附了会话，你也可以从卡片打开出处。

### 纠正一次观察

打开「AI 印象 → 六维观察」，展开一条经历可以查看原话。如果当时是为了满足客户的一次性要求，可以点「补充或纠正 → 只限当时」，写下原因。也可以选择「理解偏了」「我一直这样」或「后来改了主意」。保存后会先显示你的解释，原解读仍可核对，随时可以修改或撤销。另一窗口已经保存时，请先查看新版。

生成新观察需要配置语言模型，纠正已有观察无需模型。每个角度最多保留六次不同经历，按对话发生时间回看。达到上限时，保留本次样本和其他时间较近的经历，较早的经历及其补充会移出记录。重复提炼同一轮不会增加次数。材料不足的角度会明确列出。

写印象时，先看各位 AI 记住了什么。确认用量时可关闭「先参考六维观察」。启用后，Amem 会回到原对话核验，只有当前能对上原话的简短解读才会随会话材料发给选定模型。标为「只限当时」「理解偏了」「后来改了主意」的解读、历史观察和你写的补充都不发送。原会话仍可能独立入选。没有观察也可以直接写卡。

每张卡只参考这位 Agent 的观察和原话。综合画像再对照本轮短评和核实过的六维材料，包括还没有卡片的来源。单独重写时，已有公开标题和主句用于避免重复。更新观察不会自动改写画像或署名短评。分享前可关掉 MBTI，预览、下载和复制都会隐藏它。

### 换个 Agent，把做到一半的活接上

数据库迁移在 Claude Code 里做了一半，后来想让 Codex 接着做。先让新 Agent 找到之前的会话，核对哪些已经验证，哪一步还没做。

> 用 Amem 找到这个项目上次在 Claude Code 里做迁移的会话。告诉我当时定了什么、哪些检查过了、还剩哪一步。带上出处，然后接着做。

**从 Claude Code 换到反重力，让 Gemini 接着做。** 在保留 Claude Code 日志的机器上运行 Amem，并把 `amem mcp` 接入反重力。打开同一个项目继续工作。Gemini 遇到不清楚的旧决策或验证结果，可以通过 Amem 查 Claude Code 原会话里相关的几轮。只要 Amem 能读到原文，查询无需在 Amem 里配置模型。 [反重力 MCP 配置说明](https://antigravity.google/docs/mcp/)

> 继续做这个项目。遇到当前代码和会话里找不到的旧决策或测试结果，先用 Amem 查 Claude Code 会话里相关的几轮，带上出处，然后继续做。

把上面这条查历史的要求加到项目的 `GEMINI.md`，以后新开会话也会加载这条规则。 [反重力工作区规则](https://antigravity.google/docs/rules-workflows/)

### 翻回原文，弄清当时为什么这么定

换了一个 Agent，记得当时讨论的问题，却想不起是哪段对话，可以直接问。

> 同名目录旁边为什么多显示了一层父目录？当时怎么验证的？帮我找原话，没测过的地方也告诉我。

在「项目记忆」里，想知道某条做法现在还用不用，看「项目记录」。想知道为什么这么做，打开「专题 Wiki」，展开来源核对当时的决定。想确认 Agent 到底测过什么，选中对应会话看「工作审阅」。新整理的专题会保留项目记录原来的有效期。旧版收录的历史材料需要单独核对。

「项目记录」里的「决定是怎么变的」列出有明确关联的前后记录和已记载的原因。两条说法有分歧时，先核对原始依据。项目页展示近期变动和当前页相关的部分变动。让 Agent 用 `project_context` 查某条决定，再用 `memory_evidence` 追溯来源。

已有需求文档？选「专题 Wiki → 导入 Markdown」，核对目录与预览后确认。导入的是本机副本（UTF-8，最大 512 KiB），不会跟着原文件更新。Agent 可以查到这份背景资料，项目决定仍需独立的记录支撑。

打开专题时，若引用的记录发生变化，可展开「这些段落的依据需要核对」，按行定位并修改。保留原引用，确认后保存。个人版从本次升级起保留最近 8 次手工修改前的 Markdown。只能定位有明确来源标记的段落，每页检查最多 48 条来源、96 个位置。核对文章不会把历史记忆变回当前规则。

个人版的 `project_context` 会先查当前工作区和你明确关联的目录。它会分别返回当前记录、要留意的旧决定、相关专题和对话线索。直接问 Agent 即可，不需要自己提供会话编号。

Agent 再用 `project_review` 查看这一次工作的要求、选择和检查结果。要查原话用 `session_read`，要核对记录的修订用 `memory_evidence`。搜不到、原文已改或只有口头结论时，应说明还缺什么。[查看查询范围和用法](docs/HUB_EDGE.md#用-mcp-查项目决定与检查记录)

提问时带上要查的页面、操作和适用条件，例如「上次退货登记在手机端遇到并发请求，最后怎么处理的？把原话找出来」。知道工单号时，保留完整编号。相似措辞可以帮忙找到线索，结论还要对照来源。连续翻看大型 Codex 日志时，Amem 会短暂复用已读的对话，每次仍检查本地文件。

会话列表按项目分组，最近有对话的项目排在前面。首次扫描结束后，再看历史会话的顺序。能读到时间的 Codex、DeepSeek Harness、Grok Build 会话按最后一条有效对话排列。WorkBuddy 的构建子目录收进所属目录，悬停会话可查看原路径。列表归组不会自动关联项目或改变 Agent 查询范围。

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

**只要 Agent 能调用 MCP**，它就可以用自己的模型查已有记忆，经你确认后用 `memory_remember` 保存项目决定，即使 Amem 还没有索引它自己的会话。封闭 Agent 即使没有本地日志，也能在你确认后用 `memory_submit_impression` 写署名短评。到「AI 印象 → 各 AI 的印象」即可查看，也可以分享它的卡片。有自己的已索引会话时可附上出处。逐轮批注（`session_save_annotation`）需要能核验的原文；新建会话 Wiki（`session_save_wiki`）需要已有的已索引会话和你确认过的草稿。Amem 内置的跨 AI 综合画像生成使用在 Amem 中配置的语言模型。[本地格式与路径](./docs/ADAPTERS.md#文件适配器)

### 配不配置模型，有什么区别？

| 配置 | 能做什么 |
| --- | --- |
| **Amem 里不配模型** | 导入和浏览本机会话、按关键词查已保存的记忆、手写批注、读已有 Wiki，以及通过 MCP 读写上下文。这些操作在本机完成，Amem 无需调用模型。 |
| **配置语言模型** | 可以提炼会话批注、把已有批注整理成 Wiki，或生成 AI 印象和协作规范。可以先选一段会话整理，看看结果是不是你想要的。 |
| **配置向量模型** | 可以按语义召回已保存的记忆。需要给深度召回结果再排序时，可选配重排模型。 |

在「个人设置 → 模型配置」启用对应的模型，填写 API 地址和模型名称。服务需要鉴权时再填密钥。已在本机运行的 OpenAI 兼容服务也能接用。启用云端模型后，Amem 会在执行相关功能时发送所需内容，费用按服务商的计费规则计算。 [隐私说明](./SECURITY.md)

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

- Amem 正在快速迭代。下一阶段先让不配模型也能顺畅上手，并把模型用量和费用提示做清楚。
- 碰到读不出来的会话，欢迎带上系统、工具版本和一小段模拟日志来提 [Issue](https://github.com/loyeruio/amem/issues)。
- 项目采用 [Apache-2.0](./LICENSE)，漏洞反馈方式见 [SECURITY.md](./SECURITY.md)。

系统还有不少地方在完善，体验不周之处请大家多包涵。也欢迎把你实际遇到的问题告诉我们。
