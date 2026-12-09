<p align="center"><strong>English</strong> | <a href="https://github.com/loyeruio/amem/blob/main/README.zh-CN.md">简体中文</a></p>
<p align="center"><img src="./harness/pi/ui/src/assets/amem-mark.svg" width="72" height="72" alt="Amem"></p>

<h1 align="center">Amem</h1>
<p align="center">Switch from Claude Code to Codex, Cursor or Cline without explaining the same work again. Amem is a local-first memory layer that your AI tools share through MCP.</p>

<p align="center">
  <a href="./LICENSE"><img alt="Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <img alt="npm v0.1.0, publication pending" src="https://img.shields.io/badge/npm-v0.1.0%20pending-475569">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="Windows, Linux and macOS" src="https://img.shields.io/badge/platform-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

<!-- Replace this line with ![Amem's 3D memory map and the conversation it cites](./docs/assets/hero-screenshot.png) once the public demo is captured. -->
[Demo preview slot](./docs/assets/README.md) · The 3D map lights up the path a recall took. Open a result to see the conversation and the turns around it.

## Why Amem?

| When memory lives in each tool | With Amem |
| --- | --- |
| Each tool decides what it keeps and where it lives. | Original conversations stay with their tools. Amem stores its index and memories in local SQLite and writes Wiki pages as Markdown. |
| A new chat in another tool starts from scratch. | One local collector watches configured directories. MCP clients can search the same memory, read the Wiki, and look inside a specific conversation. |
| A summary drops the line you need to verify. | Open the source turn when available, inspect the surrounding exchange, and correct or remove a saved note. |

## Quick start

The npm package name below is a release placeholder. Use the final package name once v0.1.0 is published. The package downloads the binary for your platform and verifies its SHA-256 checksum. Node.js 20+ is required for the npm installer.

```sh
npm install -g @placeholder/amem
amem up
```

Open [http://127.0.0.1:47319/](http://127.0.0.1:47319/). The first start creates the local data directory and indexes logs it can read. The web workspace needs no API key for browsing or lexical recall. Enable models in Settings when you want model-assisted extraction, Wiki organization, or semantic search.

**Single binary.** Download a matching archive and `SHA256SUMS.txt` from the repository’s Releases page. Verify the archive, extract it, and run `./amem up` on Linux or macOS, or `.\amem.exe up` in PowerShell. A Node.js runtime is also needed for the built-in Pi research used by AI Impressions.

**Connect an Agent.** Keep `amem up` running, then register the stdio server with the client you use.

```sh
claude mcp add --scope user --transport stdio amem -- amem mcp
codex mcp add amem -- amem mcp
```

For Cursor, merge this entry into `~/.cursor/mcp.json` and reload the tool.

```json
{
  "mcpServers": {
    "amem": { "command": "amem", "args": ["mcp"] }
  }
}
```

The client must be able to find `amem` on its PATH. On Windows, use the absolute path to `amem.exe` in the client’s command field. With npm, run `npm root -g` and look under `@placeholder/amem/vendor/amem.exe` in that directory. Replace the CLI examples’ second `amem` with that path when registering the server. [Claude Code MCP](https://code.claude.com/docs/en/mcp) · [Codex MCP](https://developers.openai.com/codex/mcp/) · [Cursor MCP](https://cursor.com/docs/context/mcp)

Try asking a new chat “What did we decide about the last indexing change? Show me the source.” Tool use depends on the client and the model. Update with `npm install -g @placeholder/amem@latest` after publication. To mirror downloads, set `AMEM_MIRROR` to an HTTPS base URL that serves the release files under `v0.1.0/`.

## Core features

- **One index for several tools.** The default directory list covers 12 Harness families. Native readers cover formats used by Claude Code, Codex, Cursor, Grok Build, DeepSeek Harness, WorkBuddy, VS Code Copilot, and Pi Agent. CodeBuddy, Cline, and Roo Code have default paths and use the generic reader for available logs. TRAE CN contributes its local summaries where available. Formats and coverage depend on the installed version and local files.
- **SQLite for recall, Markdown for the Wiki.** Search conversation-derived memories locally and use the Wiki to keep longer, cited notes in editable Markdown. Historical conversations can be indexed without a model. You choose when to run historical annotation.
- **Original dialogue in context.** Read supported local transcripts, search a specific session through MCP, or jump from a note to its source turn. When only extracted evidence is present, the workspace shows the saved excerpt.
- **See recall happen.** The interactive WebGL star map links memories, cues, and Wiki pages. A recall highlights its relevant paths. Click a node to inspect the source.
- **Optional Hub/Edge sync.** `amem up` starts a loopback workspace. Pair a device only if you choose to sync with a Hub. Configured model providers can receive text needed for model operations. [Privacy and disclosure](./SECURITY.md) · [Hub/Edge details](./docs/HUB_EDGE.md)

## Architecture

```mermaid
flowchart LR
    H[Local Harness logs and hooks] --> C[Local collector]
    C --> M[Memory engine]
    M <--> S[SQLite and Markdown Wiki]
    M --> P[MCP clients]
    M --> U[Web workspace]
```

## Platform status

| Platform | v0.1.0 validation |
| --- | --- |
| Windows x86_64 | Local use and smoke tests |
| Linux x86_64 | Cross-compiled successfully. Native release smoke test pending |
| macOS Apple silicon and Intel | Separate native CI targets. First run pending |

## Roadmap and contributing

The next work is better coverage for versioned session formats and more fixtures that show where evidence comes from. Open an issue in this repository with your OS, Harness version, and a minimal synthetic or redacted example. Keep raw logs, database files, and keys out of issues.

To build locally, use Node.js 22 and a stable Rust toolchain.

```sh
npm --prefix harness/pi/ui ci
npm --prefix harness/pi/ui run build
cargo test --locked
cargo build --release --locked
```

Licensed under [Apache-2.0](./LICENSE). See [SECURITY.md](./SECURITY.md) for a private way to report security issues.
