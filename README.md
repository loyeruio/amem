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

## Quick start

**1 · Install** with Node.js 20 or newer.

```sh
npm i -g @loyeruio/amem
```

Run `amem open` if your browser does not open. If PowerShell blocks scripts, use `npm.cmd` and `amem.cmd open`.

[What's new in 0.2.0](https://github.com/loyeruio/amem/blob/v0.2.0/CHANGELOG.md#020) · Windows x64, Linux x64 and macOS on Apple silicon and Intel. Check `amem --version` after installing.

**2 · Find a conversation.** Search for a familiar project under Sessions. Check Personal settings → Agent sources if it is missing. The example constellation and example card in AI Impressions need no model and leave your library untouched.

**3 · Let another Agent find it.** In User guide → Connect MCP, choose a client and save the configuration. If the client was not detected, run the copied command or merge the JSON into its MCP settings. Keep Amem running and reconnect MCP or reopen the client. In a new conversation, try this.

> Use Amem to find the last decision about the sign-in page. Quote the original line with a source. Tell me if it is missing.

### Ask an Agent to set it up

```text
Install and start Amem Personal following its README. Check the OS, existing config, amem --version and amem status. Keep the current library and other services. Connect only this client.
On Windows use npm.cmd and amem.cmd. Prefer install-mcp for this client. For custom JSON use install-mcp all --print-json to get absolute paths and arguments. Merge existing settings.
Check whether this connection actually has the new Amem tools. If missing or stale, stop and ask me to reconnect MCP or reopen the client. Give me a verification prompt for a new conversation.
After reconnecting, list sessions via session_peek and verify one actual line with session_read. Report an empty library honestly. Do not ask for keys in chat or send history to a provider without approval.
```

### Get a card of your own

Try this in the chat you already have open.

> Think of something we worked on together. In your own words, tell me one thing you noticed about working with me. If you have a good reason to suggest an MBTI collaboration style, include it. Show me the draft first. Once I approve it, save the card with `memory_submit_impression` and put the optional type in `mbti_code`.

Open **AI Impressions** to see the signed card. A single Agent can write one without local history or a model configured in Amem. For a combined portrait, choose a provider in **Personal settings → Models** and test the connection. Hosted services receive the selected material and may charge for it. You can also use Ollama locally.

<details>
<summary>Other clients, a three-session trial and upgrades</summary>

Reading logs and registering MCP have different coverage. Run `amem install-mcp workbuddy` or choose another target.

| Clients | Targets |
| --- | --- |
| Codex, Claude Code, Cursor, Gemini CLI | `codex`, `claude-code`, `cursor`, `gemini-cli` |
| Antigravity, WorkBuddy, TRAE | `antigravity`, `workbuddy`, `trae` |
| Cline and Roo Code in VS Code | `cline`, `roo-code` |

Use `--dry-run` for an optional preview or `--compact` for nine everyday tools. `amem install-mcp all` skips conflicting entries in detected clients and reports malformed files. Check the destination for multiple TRAE editions or alternative editors. Merge JSON manually when needed. The Windows binary is under `@loyeruio\amem\vendor\amem.exe` in the directory printed by `npm.cmd root -g`. The web command preserves your custom port and data directory.

- `amem config` lists model status and presets. `amem config --provider ollama --model NAME` tests a local model and saves it if successful. Cloud presets include `openai`, `gemini`, `mistral`, `groq`, `openrouter`, `deepseek`, `siliconflow-intl` (global), `siliconflow` (China) and `qwen` (Beijing). Check the hostname against your account before testing. Pipe a key from a local secret store via `--key-stdin` or enter it in Settings. Saved keys are stored in your local settings file.
- `amem sample` previews up to three recent conversations, preferring shorter ones within a 40,000-token input budget. When only part of a long conversation fits, the preview shows how many messages will run. The rest stays pending. Review the selection, provider and budget. After approval run `amem sample --confirm <selection>` and use `amem sample --status` to check progress. Use the same `--port` throughout for custom instances. Some sessions may yield no memories.
- Review proposed annotations, Wiki drafts and impressions together. Save only approved items. Confirm the scope and cost of hosted processing separately. Client permissions still apply.
- Set `AMEM_NO_AUTO_OPEN=1` to skip automatic launch. Use `amem up` for foreground operation. After upgrading, compare `amem --version` with `amem status`. When idle, restart the matching service and reconnect MCP.

</details>

<p align="center"><img src="./docs/assets/hero-screenshot.png" width="100%" alt="Amem 3D memory map in Full graph mode with an original conversation on the right"></p>
<p align="center"><em>The full 3D memory graph in dark mode, with a search result and its original conversation. Screenshot uses demo data.</em></p>

## What you get

- **One Rust binary.** The local workspace uses SQLite in WAL mode and a Markdown Wiki, without Docker, Postgres, Neo4j, Qdrant, or Python. The tested Windows x64 build takes about 40 MiB on disk.
- **One memory across your tools.** Search supported local conversations and saved memories from the workspace or MCP. [Check your Agent’s coverage](#which-agents-have-readable-conversations)
- **The conversation behind the memory.** Read the original transcript when available, jump from a linked note to its exact turn, and edit or delete a note when it needs correcting.
- **A 3D map of what came back.** The WebGL star map lights up the recall path and shows how the matching memories, keywords, and Wiki pages connect.
- **Local by default.** Sessions and memories stay on this machine by default. Pair with a Hub to sync across your devices when you need it. [Device sync with Hub](./docs/HUB_EDGE.md)

## Why Amem?

| | Per-tool history or a container stack | Amem |
| --- | --- | --- |
| Switch tools | Context follows the tool that recorded it. | MCP clients search the same local memory. |
| Check a result | A summary often leaves you hunting for the original message. | A linked note takes you back to the turn. |
| Run it locally | A container stack needs its own services and storage. | Start Amem with one binary and one local data directory. |

## What can I do once MCP is connected?

### Pick up a task in another Agent

Say you started a database migration in Claude Code and want Codex to finish it. Connect Codex to Amem on the same computer, reconnect MCP, then try this in the project.

> Find our last Claude Code conversation about the migration. Which checks passed? What still needs doing? Show me the original messages before you continue.

As long as Amem can read the logs, it can find those messages without a separate model. You can use the same prompt in [Antigravity](https://antigravity.google/docs/mcp/).

### Find a conversation when you forget the project

> I remember asking to keep the usage history when someone disables a token. Can you find the original conversation across my projects and check whether we changed our minds later?

Include the project name if you remember it. When two answers disagree, ask for the dates and the conditions each answer applied to.

### Check the evidence yourself

Open **Project memory** and choose the view that matches your question.

| What do you want to know? | Where to look |
| --- | --- |
| What did I ask for, and what did the Agent actually check? | In **Work review**, select a conversation and follow the turn number to the original message. |
| Does that decision still apply? | Open **Project notes** to check the evidence and later changes. |
| How do we do this next time? | Find the steps in **Project Wiki** and expand the sources to verify them. |

For a longer trail, ask the Agent to trace a decision through later changes and tests, citing each step. [How project queries work (Chinese)](docs/HUB_EDGE.md#查询范围与关联路径)

### Correct a one-off request mistaken for a preference

Maybe one client needed a different delivery format. Open **AI Impressions → Six perspectives**, check the original message, then choose **Add my take → Just that situation**.

You can correct an existing observation offline. Your note stays on this computer. Amem skips the corrected interpretation when it writes the next impression, though it may still select the original conversation. You can hide the MBTI type before sharing.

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

An Agent that supports MCP can look up memories, save an approved decision or [sign a card](#get-a-card-of-your-own) even if Amem cannot read that client’s chat history. Annotating a turn requires a verifiable message. Creating a session Wiki requires an indexed conversation and an approved draft. [Local formats and paths](./docs/ADAPTERS.md#文件适配器)

### With or without models

| Setup | What you can do |
| --- | --- |
| **No model configured in Amem** | Import and browse local sessions, search saved memories by keyword, add notes, read existing Wiki pages, and use MCP to read and save context. These operations run locally without a model call from Amem. |
| **Language model configured** | Extract notes from a conversation, organize saved notes into a Wiki, or generate AI impressions and collaboration rules. Try organizing one session first. |
| **Embedding model** | Match related wording in indexed memories, such as “old requests” and “call history”. |
| **Reranker** | Sort existing deep search candidates by relevance. |
| **Decision model** | Select evidence during deep search and flag possible conflicts or missing context. It does not write summaries or change history. |
| **All models** | Organize sessions, retrieve related memories, rank candidates and check evidence as needed. A match is not guaranteed. |

Enable any combination. See **User guide → Compare models** for a worked example. Decision checks are off by default. Enter your regional [Model Studio System One](https://help.aliyun.com/zh/model-studio/decision-model-api) workspace URL ending in /compatible-mode/v1 and a separate API key, then test and save. Observatory deep searches or MCP `deep_search: true` may send the query and short memory or chat snippets. Local-only searches skip this service. Existing search still works if it is disabled or unavailable.

In **Personal settings → Models**, choose a provider preset and check the endpoint and model name, or enter your own. Enter an API key if your endpoint requires one. You can use a local OpenAI-compatible endpoint that is already running. With a hosted model, Amem sends the input needed for the operation to the provider, and the provider's usage charges apply. [Privacy details](./SECURITY.md)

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

[Reproduce the LoCoMo retrieval benchmark and the eight-task handoff test](./docs/BENCHMARKS.md).

- Amem is in active development. The next iteration focuses on making the first run useful without a model and making model usage and costs easier to see.
- Found a log Amem missed? Share the OS, Harness version, and a small synthetic example in an [issue](https://github.com/loyeruio/amem/issues).
- Licensed under [Apache-2.0](./LICENSE). For private vulnerability reports, see [SECURITY.md](./SECURITY.md).

Some parts of Amem are still taking shape. Thanks for bearing with the rough edges and telling us where you get stuck.
