<p align="center"><a href="https://github.com/loyeruio/amem/blob/main/README.md">English</a> | <strong>简体中文</strong></p>

<p align="center"><img src="./harness/pi/ui/src/assets/amem-mark.svg" width="64" height="64" alt="Amem 标志"></p>
<h1 align="center">Amem</h1>
<p align="center">在 Claude Code 聊过的事，换到 Codex、Cursor 或 Cline 还能接着做。Amem 通过 MCP 让这些工具共用一份本地记忆。</p>

<p align="center">
  <a href="./LICENSE"><img alt="许可证：Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="MCP：stdio" src="https://img.shields.io/badge/MCP-stdio-475569">
  <img alt="平台：Windows、Linux、macOS" src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 的全量 3D 记忆星图，右侧显示命中的会话原文"></p>
<p align="center"><em>全量 3D 记忆星图，右侧是搜索结果和对应的会话原文。截图使用演示数据。</em></p>

## 能做什么

- **一个二进制就能跑。** 原生 Rust，数据落到本机 SQLite（WAL）和 Markdown Wiki，省去 Docker、Postgres、Neo4j、Qdrant 和 Python 环境。实测 Windows x64 构建产物约 40 MiB。
- **换工具，记忆接着用。** 自动发现 Claude Code、Codex、Cursor、Cline、Grok Build、DeepSeek Harness、WorkBuddy、CodeBuddy、Pi Agent、GitHub Copilot、Roo Code 的可读会话，以及 TRAE CN 的摘要，接入 MCP 就能查同一份记录。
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

**1. 安装并启动** · Node.js 20+

```sh
npm i -g https://github.com/loyeruio/amem/releases/download/v0.1.0/loyeruio-amem-0.1.0.tgz && amem up
```

Windows x64 和 Linux x64 可以直接安装 GitHub 上的安装包。npm 注册表暂未发布。macOS 用户可按下方步骤从源码构建。

**2. 接上你常用的工具**

| 工具 | 接入方式 |
| --- | --- |
| Claude Code | `claude mcp add --scope user --transport stdio amem -- amem mcp` |
| Codex | `codex mcp add amem -- amem mcp` |
| Cursor | 在 `~/.cursor/mcp.json` 的 `mcpServers` 下加上 `"amem": {"command": "amem", "args": ["mcp"]}`。 |

**3. 打开** [127.0.0.1:47319](http://127.0.0.1:47319/)，翻一段会话，或在星图里搜一个关键词。

**也可以让 Agent 帮你装。** 把这段发给你正在用的 Agent。

```text
请按 https://github.com/loyeruio/amem 的 README，在这台电脑上帮我安装并启动 Amem。
有发布包就用发布包，否则按 README 从源码构建。把 Amem 的 MCP 接入当前客户端。
打开本地工作台，试搜一段会话，带我找到原文，再告诉我下次怎么启动。
```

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

**更新。** 下载 [GitHub Releases](https://github.com/loyeruio/amem/releases) 中新版本的 npm 安装包。发布到 npm 注册表后，可运行 `npm i -g @loyeruio/amem@latest`。

**模型。** 浏览会话和关键词搜索可以直接用。需要自动提炼、整理 Wiki 或语义召回时，再到设置里配置模型。启用远程模型后，执行相应功能时会把相关会话内容发给模型。 [隐私说明](./SECURITY.md)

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

Windows x64 和 Linux x64 已提供预编译包。macOS（Apple Silicon、Intel）已配置 CI 构建，二进制待发布。

## 一起改进

- 接下来会补齐更多会话格式，尤其是不同版本留下的旧记录。
- 碰到读不出来的会话，欢迎带上系统、工具版本和一小段模拟日志来提 [Issue](https://github.com/loyeruio/amem/issues)。
- 项目采用 [Apache-2.0](./LICENSE)，漏洞反馈方式见 [SECURITY.md](./SECURITY.md)。
