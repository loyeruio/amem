# Amem release notes

[简体中文](./CHANGELOG.zh-CN.md)

## 0.2.0

When you switch agents, an early proposal can look like the final decision. Open a search result at the original message to check who said it and what changed later.

- **Transcript search.** Preview highlighted passages in the conversation list, step through matches and open a message in context. Counts cover loaded results, with up to four matching messages per conversation segment.
- **Source checks.** If a saved excerpt lacks a turn number, Amem looks for it in the original local conversation. It links to a specific turn only when the match is unique and explains ambiguous matches, missing excerpts and unavailable sources.
- **Long conversations.** Jumps from search or the graph bring the matched sentence into view. Merged conversations show both turn numbers when they differ. After reading earlier messages, return to the passage in one click.
- **Revised decisions.** Recall separates the subject of a question from requests such as “include the original quote.” An agent can compare corrections with earlier proposals or look up the initial plan on its own.
- **Cross-agent handoff.** Project-scoped MCP searches let agents compare snippets before reading source turns. They can match only your messages and still read the surrounding replies. Settings and the guide explain how to check the MCP connection and the conversation index.
- **Optional device sync.** With a self-hosted Hub, pair each device and confirm sync on each. Checkouts of the same Git remote can find synced decisions and identify the source device even when local paths differ. Pairing leaves older records in place. Editing an active memory created before pairing can sync its revised text. Raw conversations stay on the source device.

Local search and source checks work with your existing data without additional model credentials. After upgrading, reconnect Amem MCP in your agents to load the updated tools.

## 0.1.9

Amem can now organize idle conversations on a schedule and point back to the exchange behind a remembered decision.

- **Scheduled organization** is opt-in. Choose a lookback window, session limit and input budget. Review recent runs, pause work and check why a run stopped.
- **Optional decision model** helps evaluate evidence and conflicts. Local search still works without model credentials. Configure generation, vector search and decision support independently.
- **Conversation recall** handles spoken Chinese and mixed technical terms, filters out lookup reports and follows short progress updates to the relevant passage. Unverified indexed context is explicitly labelled.
- **Personal settings** separate scheduled work from bulk annotations and explain what each combination of models enables.

## 0.1.8

If a decision changed during a long conversation, you can now ask another Agent to find the latest answer, check the original exchange and read any corrections attached to it.

### Find the right conversation

- Ask for the last few messages or the most recent mentions of a term. `session_read` accepts `tail` and `order`. Existing calls still read oldest first.
- Narrow `session_search` by project, exact workspace, directory tree or last activity. Explicitly linked folders stay together. An ambiguous folder name prompts you for a path.
- Follow a project decision through related notes and return to the source. Turn annotations are checked against the original text. Session-level notes remain separate from the transcript.

### Keep the details that matter

- Explicit memories retain the full fact, context and caution. Use `memory_evidence` for the complete text behind a short preview. Older records may have missing endings. Amem flags known gaps instead of inventing the missing words.
- More credential formats are masked in search, summaries and MCP responses, including database commands and URLs containing passwords. This does not erase the original log files.
- Project review, the memory graph and Agent impressions have clearer evidence links. You can compare Agent perspectives, revisit observations and export a share card.

### Set up a new workspace

- The npm package adds Apple silicon and Intel Macs alongside Windows x64 and Linux x64.
- `amem install-mcp` supports nine clients. Use `--compact` to expose nine common tools. Reconnect your client after changing the configuration.
- Preview a small set of conversations with `amem sample`. Check the destination and budget before confirming. Use `amem config` to inspect model presets. Local search works without a model.

### Upgrading

Keep your existing data directory and port. After installing the new build, let active jobs finish, restart the workspace and reconnect MCP. Compare `amem --version` with `amem status`. See the [setup guide](./README.md) for custom configurations.
