<p align="center"><strong>English</strong> | <a href="https://github.com/loyeruio/amem/blob/main/README.zh-CN.md">简体中文</a></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./harness/pi/ui/src/assets/amem-mark.svg">
    <img src="./harness/pi/ui/src/assets/amem-mark-light.svg" width="64" height="64" alt="Amem logo">
  </picture>
</p>
<h1 align="center">Amem</h1>
<p align="center"><strong>Amem (Agent Memory) — The Unified Memory Hub for AI Agents.</strong></p>
<p align="center">Pick up in Codex, Cursor, or Cline where you left off in Claude Code. Amem gives them one local memory layer over MCP.</p>

<p align="center">
  <a href="./LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-475569"></a>
  <a href="https://www.npmjs.com/package/@loyeruio/amem"><img alt="Latest version on npm" src="https://img.shields.io/npm/v/@loyeruio/amem?label=npm&amp;color=475569"></a>
  <img alt="Rust" src="https://img.shields.io/badge/Rust-stable-475569">
  <img alt="MCP: stdio" src="https://img.shields.io/badge/MCP-stdio-475569">
  <img alt="Platforms: Windows, Linux, macOS" src="https://img.shields.io/badge/platforms-Windows%20%7C%20Linux%20%7C%20macOS-475569">
</p>

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 3D memory map in Full graph mode with an original conversation on the right"></p>
<p align="center"><em>The full 3D memory graph in dark mode, with a search result and its original conversation. Screenshot uses demo data.</em></p>

## What you get

- **One Rust binary.** The local workspace uses SQLite in WAL mode and a Markdown Wiki, without Docker, Postgres, Neo4j, Qdrant, or Python. The tested Windows x64 build takes about 40 MiB on disk.
- **One memory across your tools.** Search supported local conversations and saved memories from the workspace or MCP. [Check your Agent’s coverage](#which-agents-have-readable-conversations)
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

**1. Install Amem** · Node.js 20+

```sh
npm i -g @loyeruio/amem
```

npm includes the Windows x64 and Linux x64 binaries. Installs and updates download only from npm. On macOS, check GitHub Releases or build from source below.

Starting with 0.1.6, a desktop global install opens Amem in your default browser when npm allows the install script. Run `amem open` to open the workspace again, or `amem up` to run it in the terminal, including with earlier versions. Set `AMEM_NO_AUTO_OPEN=1` to skip opening the browser during installation.

**2. Add Amem to your client**

With a build that provides the installer, run `amem install-mcp all` to register detected clients, or run one of the commands below. Add `--dry-run` to preview.

| Client | Setup |
| --- | --- |
| Claude Code | `amem install-mcp claude-code` |
| Codex | `amem install-mcp codex` |
| Cursor | `amem install-mcp cursor` |
| Gemini CLI | `amem install-mcp gemini-cli` |

**3. Open the workspace** at [127.0.0.1:47319](http://127.0.0.1:47319/). Start with a conversation or a saved memory.

**Prefer to have your agent set it up?** Paste this into your coding agent.

```text
Help me install and start Amem on this machine using the README at https://github.com/loyeruio/amem.
If a release package is unavailable, follow the source build steps. Add Amem to this client's MCP configuration.
Open the local workspace, try a session search, and show me how to find the original message and start Amem next time.
```

## Use cases after connecting MCP

### Ask your Agent to write a line about working with you

> Think of something we worked on together, including this conversation. Tell me one thing you noticed, in your own voice. Show me the line, then use `memory_submit_impression` once I approve it.

The signed line appears on the Agent’s card in **AI Impressions**. If the Agent attached a session, you can also open that conversation.

### Correct an observation

In **AI Impressions**, open an entry under **Six perspectives** to check the words behind it. For example, if a choice came from a one-off client request, choose **Add my take → Just that situation** and optionally explain why. You can also mark a misreading, a lasting preference or a change of mind. Your take appears first. You can still check the original reading, edit your note or undo it. Reload if another window saved a newer version.

Generating observations requires a language model. Editing an existing observation works offline. Each perspective keeps up to six distinct moments in conversation order. The current sample and the most recent other moments stay. Older entries and their feedback can age out. Repeating a turn does not increase the count. Missing evidence stays visible as a gap.

When reviewing usage, you can turn off **Start with six perspectives**. If enabled, Amem checks the current readings against their original turns. Matching short interpretations and conversation excerpts go to the selected model. One-off, misread or superseded interpretations, history and your private feedback stay local. The original conversations may still be sampled independently. You can generate impressions without prior readings.

Each card uses readings and evidence from its own agent. The portrait compares this round’s comments with verified perspectives, including sources that have no card yet. Single-card refreshes use the public title and headline to avoid repetition. Updating perspectives does not rewrite your portrait or signed comments. Turn off **MBTI** before sharing to hide it in the preview, download and clipboard image.

### Hand off a task to another agent

You started a database migration in Claude Code and want Codex to finish it. Ask the new agent to find the earlier session, check what was verified, and identify the next unfinished step.

> Use Amem to find the Claude Code session for this project's migration. Show me what was decided, which checks passed, and what's still open. Cite the source turns before we continue.

**Continuing in Antigravity with Gemini?** Run Amem on the machine with the Claude Code logs and register `amem mcp` as a local server in Antigravity. Open the same project in Antigravity. When Gemini needs the reasoning behind a past decision or the result of an earlier test, it can use Amem to look up the relevant turns in the original Claude Code session. Reading an available transcript requires no model configuration in Amem. [Antigravity MCP setup](https://antigravity.google/docs/mcp/)

> Continue work on this project. When you need an earlier decision or test result that the current files and chat don't explain, use Amem to check the relevant Claude Code turns before asking me to repeat the context. Cite what you found and carry on.

To keep this lookup behavior across new chats, add the lookup instruction to the project's `GEMINI.md`. [Antigravity workspace rules](https://antigravity.google/docs/rules-workflows/)

### Recover the reasoning behind a decision

Open the project in your new agent and ask a specific question. You don’t need a session ID.

> Why do we show the parent folder next to projects with the same name? Find the original explanation and tell me which checks actually ran. Flag anything still unverified.

In **Project memory**, open **Project notes** to check a current decision, **Project Wiki** to read the background and follow the linked records, or **Work review** to inspect what an Agent actually checked. Adding a project note to a topic preserves its original validity period. Check historical sources from earlier versions before reusing them.

Open **Decision history** in **Project notes** for recorded changes and disagreements. The page shows selected recent changes and changes related to this page. Ask an Agent to use `project_context` for a decision and `memory_evidence` for its sources. Check conflicting accounts before reusing them.

Use **Project Wiki → Import Markdown** to preview a UTF-8 document up to 512 KiB and confirm the destination. Amem stores a local copy as background. It does not track the original file or infer decisions from the document.

Open **Check cited passages** to locate a changed source by section and line. Keep the citation markers, review the edit, then confirm. Personal mode keeps the last eight pre-edit Markdown versions from manual edits after this upgrade. The check covers explicit markers only, up to 48 sources and 96 locations per page. Reviewing a page leaves the underlying records unchanged.

In Personal, `project_context` searches the current workspace and folders you explicitly linked. It lists current notes, cautions, related Wiki topics and conversation excerpts separately. Use `memory_read_wiki` with a topic slug and `memory_evidence` with a source ID to check the record. Use `project_review` on a cited turn to inspect that task. A claim in a reply alone cannot confirm a test result.

Keep the same absolute `workspace_path` for follow-ups. Use `memory_evidence` to check revisions and `session_read` to read the cited turn. These local queries work without a model configured in Amem. The search is bounded. If a source changed or you found no supporting evidence, say what’s missing.

Include the page, action and constraints in the question. For example, “How did we handle simultaneous requests on the mobile returns page? Show me the original discussion.” Keep the full ticket number if you know it. Check the cited conversation before relying on a match. When paging through a large Codex log, Amem briefly reuses decoded dialogue and checks local file access on each read.

The sidebar lists projects by their latest activity. Allow the initial scan to finish. For Codex, DeepSeek Harness and Grok Build, Amem uses the last dated dialogue turn when available. WorkBuddy build folders appear under their parent project. Hover over a conversation to see its original path. Display grouping does not link projects or change agent access.

### Keep a fix or working agreement for next time

Save the steps that actually fixed a recurring issue, along with when they apply and how to verify the result. Keep repo-specific fixes in project memory. When you confirm a lesson applies across repos, save it as a global memory. Your general guidelines hold the collaboration preferences you want agents to follow across projects.

> Save the fix we just verified as a memory for this project. Include the symptom, the steps that worked, and the check that confirmed the fix. Suggest a lesson I could reuse in other projects, and ask me before saving it globally.

### Turn a finished task into a Wiki page

Once a conversation has saved notes, Amem can use your configured language model to organize that session into a Markdown Wiki page with links back to the source. This works well for setup instructions, migration notes, and recurring troubleshooting.

> Organize the saved notes from this migration into a Wiki page. Include the steps we verified, the rollback conditions, and the source links.

## Using Amem

### Start in the workspace

1. Open [the local workspace](http://127.0.0.1:47319/) and choose **Sessions**. Pick a project and a conversation to read the original turns. If a tool's conversations are missing, check **Settings → Agent sources**.
2. Add a note to a turn you want to keep. In **Memory Observatory**, search saved memories by keyword and open the source from a result. The star map fills in as you save memories and add Wiki pages.
3. To pick up work inside your coding tool, connect MCP as above and ask your agent to find a past decision and show the source. It can use `session_search` to find a conversation, `session_read` to search its original turns, and `memory_remember` to save a decision you confirm.

### Which Agents have readable conversations?

Open **Personal settings → Agent sources** to see what Amem found on this computer. The count is the number of indexed sessions. **Original messages verified** means Amem opened a sampled log and found dialogue. **Original text indexed** means text was indexed earlier; use **Check a session** to read the current file. If only the index remains, check **Edit log paths** for a moved directory or database. All these checks run locally without a model.

| Local history coverage | Agents and limits |
| --- | --- |
| Original dialogue in supported files or databases | Claude Code, Codex, Cursor, Grok Build, DeepSeek Harness, Gemini CLI, Antigravity, Kiro, OpenCode, GitHub Copilot, Cline, WorkBuddy, CodeBuddy, Qoder, Qwen Code, Qwen Work, Kimi Code CLI, Kimi Work, iFlow CLI, CoStrict CLI, QClaw, OpenClaw, Hermes Agent, ZCode CLI, MiMo Code and MiniMax Code. Codex and DeepSeek Harness can read supported Zstandard archives in place. |
| Partial history or format-dependent coverage | TRAE supplies local summaries. Claude Code’s fallback history contains user input only. Pi Agent and Roo Code have collector locations; original turns depend on the recorded format. Pi also supports the Amem lifecycle hook. |
| No dedicated local reader | Doubao Office, DingTalk Wukong, Baidu Comate, Lingma and TRAE CLI have no dedicated local reader. Cloud-only chats on the ChatGPT and DeepSeek websites are also outside local collection. Installing an MCP server does not import that client's chat history. |

**If your Agent can call MCP**, it can use its own model to recall existing memories and save an approved project decision with `memory_remember`, even without its own indexed session. Even a closed client with no local logs can sign a first-person impression with `memory_submit_impression` after your approval. Its name and words appear under **AI Impressions** and on its share card. Linking its own indexed session is optional. A turn annotation (`session_save_annotation`) needs a verifiable source turn; a new session Wiki (`session_save_wiki`) needs an existing indexed session and an approved draft. Amem’s built-in cross-Agent portrait generation uses its configured language model. [Local formats and paths](./docs/ADAPTERS.md#文件适配器)

### With or without models

| Setup | What you can do |
| --- | --- |
| **No model configured in Amem** | Import and browse local sessions, search saved memories by keyword, add notes, read existing Wiki pages, and use MCP to read and save context. These operations run locally without a model call from Amem. |
| **Language model configured** | Extract notes from a conversation, organize saved notes into a Wiki, or generate AI impressions and collaboration rules. Try organizing one session first. |
| **Embedding model configured** | Search saved memories by meaning. An optional reranker can refine the results of deep recall. |

Open **Settings → Models**, enable the model type you want, and enter the API base URL and model name. Enter an API key if your endpoint requires one. You can use a local OpenAI-compatible endpoint that is already running. With a hosted model, Amem sends the input needed for the operation to the provider, and the provider's usage charges apply. [Privacy details](./SECURITY.md)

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

**Update.** Run `npm i -g @loyeruio/amem@latest`.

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

CI builds for Windows x64, Linux x64, and macOS (Apple silicon and Intel). Check the assets on GitHub Releases for binaries available in each version.

## Contributing

- Amem is in active development. The next iteration focuses on making the first run useful without a model and making model usage and costs easier to see.
- Found a log Amem missed? Share the OS, Harness version, and a small synthetic example in an [issue](https://github.com/loyeruio/amem/issues).
- Licensed under [Apache-2.0](./LICENSE). For private vulnerability reports, see [SECURITY.md](./SECURITY.md).

Some parts of Amem are still taking shape. Thanks for bearing with the rough edges and telling us where you get stuck.
