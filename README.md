<p align="center"><strong>English</strong> | <a href="https://github.com/loyeruio/amem/blob/main/README.zh-CN.md">简体中文</a></p>

<p align="center"><img src="./harness/pi/ui/src/assets/amem-mark.svg" width="64" height="64" alt="Amem logo"></p>
<h1 align="center">Amem</h1>
<p align="center">Pick up in Codex, Cursor, or Cline where you left off in Claude Code. Amem gives them one local memory layer over MCP.</p>

<p align="center">
  <a href="./LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="MCP: stdio" src="https://img.shields.io/badge/MCP-stdio-475569">
  <img alt="Platforms: Windows, Linux, macOS" src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 3D memory map in Full graph mode with an original conversation on the right"></p>
<p align="center"><em>The full 3D memory graph, with a search result and its original conversation. Screenshot uses demo data.</em></p>

## What you get

- **One Rust binary.** The local workspace uses SQLite in WAL mode and a Markdown Wiki, without Docker, Postgres, Neo4j, Qdrant, or Python. The tested Windows x64 build takes about 40 MiB on disk.
- **One memory across your tools.** Amem finds supported session files for Claude Code, Codex, Cursor, Cline, Grok Build, DeepSeek Harness, WorkBuddy, CodeBuddy, Pi Agent, GitHub Copilot, Roo Code, and TRAE CN (summaries), then makes them searchable through MCP.
- **The conversation behind the memory.** Read the original transcript when available, jump from a linked note to its exact turn, and edit or delete a note when it needs correcting.
- **A 3D map of what came back.** The WebGL star map lights up the recall path and shows how the matching memories, keywords, and Wiki pages connect.
- **Local by default.** Sessions and memories stay on this machine by default. Pair with a Hub to sync across your devices when you need it. [Hub and Edge setup](./docs/HUB_EDGE.md)

## Why Amem?

| | Per-tool history or a container stack | Amem |
| --- | --- | --- |
| Switch tools | Context follows the tool that recorded it. | MCP clients search the same local memory. |
| Check a result | A summary often leaves you hunting for the original message. | A linked note takes you back to the turn. |
| Run it locally | A container stack needs its own services and storage. | Start Amem with one binary and one local data directory. |

## Quick start

**1. Install and start** · Node.js 20+

```sh
npm i -g https://github.com/loyeruio/amem/releases/download/v0.1.0/loyeruio-amem-0.1.0.tgz && amem up
```

Use the GitHub installer on Windows x64 or Linux x64. The npm registry package is pending. On macOS, build from source using the steps below.

**2. Add Amem to your client**

| Client | Setup |
| --- | --- |
| Claude Code | `claude mcp add --scope user --transport stdio amem -- amem mcp` |
| Codex | `codex mcp add amem -- amem mcp` |
| Cursor | Add `"amem": {"command": "amem", "args": ["mcp"]}` under `mcpServers` in `~/.cursor/mcp.json`. |

**3. Open the workspace** at [127.0.0.1:47319](http://127.0.0.1:47319/). Browse sessions or try a keyword in the star map.

**Prefer to have your agent set it up?** Paste this into your coding agent.

```text
Help me install and start Amem on this machine using the README at https://github.com/loyeruio/amem.
If a release package is unavailable, follow the source build steps. Add Amem to this client's MCP configuration.
Open the local workspace, try a session search, and show me how to find the original message and start Amem next time.
```

<details>
<summary>Manual install, Windows PATH &amp; Troubleshooting</summary>

**From a release.** Download the archive for your platform and `SHA256SUMS.txt` from [GitHub Releases](https://github.com/loyeruio/amem/releases). Compare the matching checksum before you extract it.

| Platform | Show the archive's SHA-256 |
| --- | --- |
| Windows | `Get-FileHash -Algorithm SHA256 .\amem-windows_x86_64.zip` |
| Linux | `sha256sum amem-linux_x86_64.tar.gz` |
| macOS | `shasum -a 256 amem-macos_aarch64.tar.gz` (use `amem-macos_x86_64.tar.gz` on Intel) |

Run `.\amem.exe up` on Windows or `./amem up` on Linux and macOS, or add the binary's directory to `PATH`.

**From source.** Build from the repository root with stable Rust and Node.js 22.

```sh
npm --prefix harness/pi/ui ci
npm --prefix harness/pi/ui run build
cargo build --release --locked
```

Start it with `./target/release/amem up` or `.\target\release\amem.exe up` on Windows.

**Windows PATH.** Reopen your terminal and client after adding the directory to `PATH`. In Windows PowerShell 5.1, run the install and start commands on separate lines, and use `npm.cmd` or `amem.cmd` if PowerShell blocks the npm script shim. If an MCP client cannot launch the shim, point it to the full path of `amem.exe`. After npm installation, the executable is under `@loyeruio/amem/vendor` inside the directory printed by `npm.cmd root -g`.

**Update.** Install the npm archive from the newer [GitHub Release](https://github.com/loyeruio/amem/releases). When the package is on npm, use `npm i -g @loyeruio/amem@latest`.

**Models.** Session browsing and keyword search work locally. Configure a model in Settings for AI extraction, Wiki drafting, or semantic recall. A remote model can receive relevant session content when that feature runs. [Privacy details](./SECURITY.md)

</details>

## Architecture

```mermaid
flowchart LR
    H[Local session logs] --> C[Collector]
    C --> M[Memory engine]
    M <--> S[SQLite + Markdown Wiki]
    M --> P[MCP]
    M --> U[Web workspace]
```

Prebuilt binaries are available for Windows x64 and Linux x64. CI targets for macOS on Apple silicon and Intel are configured, with binaries pending.

## Contributing

- Next up is broader coverage of session formats and better transcript fixtures.
- Found a log Amem missed? Share the OS, Harness version, and a small synthetic example in an [issue](https://github.com/loyeruio/amem/issues).
- Licensed under [Apache-2.0](./LICENSE). For private vulnerability reports, see [SECURITY.md](./SECURITY.md).
