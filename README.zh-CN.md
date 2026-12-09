<p align="center"><a href="https://github.com/loyeruio/amem/blob/main/README.md">English</a> | <strong>简体中文</strong></p>
<p align="center"><img src="./harness/pi/ui/src/assets/amem-mark.svg" width="72" height="72" alt="Amem"></p>

<h1 align="center">Amem</h1>
<p align="center">从 Claude Code 换到 Codex、Cursor 或 Cline，开个新会话也能接着聊。Amem 把记忆留在本机，通过 MCP 让不同 AI 工具查同一份上下文。</p>

<p align="center">
  <a href="./LICENSE"><img alt="Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <img alt="npm v0.1.0 待发布" src="https://img.shields.io/badge/npm-v0.1.0%20pending-475569">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="支持 Windows、Linux 和 macOS" src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

<!-- 录好公开演示后替换为 ![Amem 的三维记忆星图与会话出处](./docs/assets/hero-screenshot.png) -->
[演示图预留位](./docs/assets/README.md) · 看一眼星图，就知道这次召回经过哪条通路。点开结果，可以回到那段会话看前后原文。

## 为什么用 Amem？

| 只用各家工具自己的记忆 | 用 Amem |
| --- | --- |
| 会话、摘要各存各的，换一家就很难用上。 | 原始会话留在对应工具里。Amem 把索引和记忆存在本地 SQLite，把 Wiki 写成 Markdown。 |
| 刚定过的方案，换个会话还得再讲一遍。 | 配一次采集目录，接入 MCP 的工具就能查同一份记忆、读同一套 Wiki，也能在某个会话里找原话。 |
| 摘要下了结论，找不到当时为什么这么定。 | 有原文时可以跳到对应轮次，顺着上下文核对。记错了可以直接改或删除。 |

## 快速上手

下面的 npm 包名是发版占位，v0.1.0 发布后请换成正式名称。安装会下载本机对应的预编译程序，并校验 SHA-256。npm 安装器需要 Node.js 20 或更新版本。

```sh
npm install -g @placeholder/amem
amem up
```

打开 [http://127.0.0.1:47319/](http://127.0.0.1:47319/)。首次启动会建立本机数据目录，索引能读到的会话。浏览和关键词召回可以直接用。需要自动提炼、整理 Wiki 或语义搜索时，再到设置里配置模型。

**直接用二进制。** 从仓库的 Releases 下载对应平台归档和 `SHA256SUMS.txt`。核对校验值后解压，Linux 和 macOS 运行 `./amem up`，Windows PowerShell 运行 `.\amem.exe up`。AI 印象里的内置 Pi 查证还需要本机有 Node.js。

**接入 Agent。** 先保持 `amem up` 运行，再注册使用 stdio 的 MCP 服务。

```sh
claude mcp add --scope user --transport stdio amem -- amem mcp
codex mcp add amem -- amem mcp
```

Cursor 把下面的条目合并到 `~/.cursor/mcp.json`，然后重新加载。

```json
{
  "mcpServers": {
    "amem": { "command": "amem", "args": ["mcp"] }
  }
}
```

客户端需要能从 PATH 找到 `amem`。Windows 下可以在客户端填写 `amem.exe` 的绝对路径。通过 npm 安装时，用 `npm root -g` 找到全局模块目录，然后在下面的 `@placeholder/amem/vendor/amem.exe` 找程序。Claude Code 和 Codex 的命令中，把 `--` 后面的 `amem` 换成这个路径即可。 [Claude Code 接入说明](https://code.claude.com/docs/en/mcp) · [Codex 接入说明](https://developers.openai.com/codex/mcp/) · [Cursor 接入说明](https://cursor.com/docs/context/mcp)

开个新会话，可以试着问「上次索引改动最后是怎么定的？把出处也找出来。」Agent 是否主动查询取决于客户端和模型。发布后用 `npm install -g @placeholder/amem@latest` 更新。需要镜像时，设置 `AMEM_MIRROR` 为 HTTPS 下载前缀，下面按 `v0.1.0/` 放发版文件。

## 核心功能

- **聚合多个 Harness 的会话。** 默认查找覆盖 12 类 Harness。Claude Code、Codex、Cursor、Grok Build、DeepSeek Harness、WorkBuddy、VS Code Copilot 和 Pi Agent 有各自的格式适配。CodeBuddy、Cline 和 Roo Code 使用默认目录和通用日志读取。TRAE CN 当前可读取本机摘要。实际覆盖范围取决于版本和本机可读文件。
- **记忆存 SQLite，Wiki 写 Markdown。** 短记忆用于检索，带出处的长内容放进可编辑的 Wiki。旧会话先建立索引，历史批注由你发起。
- **原文和出处都能看。** 可以在 MCP 里指定一个会话查关键词，也可以从网页批注跳到相关轮次。只存有证据摘录时，界面会显示已保存的摘录。
- **用星图看记忆怎么被召回。** WebGL 星图把记忆、关键词和 Wiki 连在一起。召回时会高亮相关通路，点节点就能看来源。
- **按需接 Hub/Edge。** `amem up` 默认只启动本机工作台。想同步时再配对 Hub。启用外部模型功能后，模型服务可能收到本次任务所需的文本。 [隐私和漏洞反馈](./SECURITY.md) · [Hub/Edge 说明](./docs/HUB_EDGE.md)

## 数据怎么走

```mermaid
flowchart LR
    H[本机 Harness 日志与 Hook] --> C[本地采集器]
    C --> M[记忆引擎]
    M <--> S[SQLite 和 Markdown Wiki]
    M --> P[MCP 客户端]
    M --> U[网页工作台]
```

## 平台状态

| 平台 | v0.1.0 验证状态 |
| --- | --- |
| Windows x86_64 | 已在本机使用并通过冒烟测试 |
| Linux x86_64 | 已通过交叉编译，待原生发版冒烟验证 |
| macOS Apple 芯片与 Intel | 分别配置原生 CI，待首次运行 |

## 接下来和怎么贡献

近期会继续补不同版本的会话格式，以及能复现溯源问题的小样例。欢迎在本仓库提 Issue，说明操作系统、Harness 版本和复现步骤，附一份合成或脱敏样例即可。原始日志、数据库和密钥请留在本机。

本地构建使用 Node.js 22 和稳定版 Rust。

```sh
npm --prefix harness/pi/ui ci
npm --prefix harness/pi/ui run build
cargo test --locked
cargo build --release --locked
```

项目使用 [Apache-2.0](./LICENSE)。漏洞请按 [SECURITY.md](./SECURITY.md) 私下反馈。
