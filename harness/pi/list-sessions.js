import { fileURLToPath } from "node:url";

process.env.PI_CODING_AGENT_DIR ??= fileURLToPath(new URL("./agent", import.meta.url));
const { SessionManager } = await import("@mariozechner/pi-coding-agent");
const sessions = await SessionManager.list(process.cwd());
console.log(JSON.stringify(sessions.slice(0, 200).map(({ id, path, name, firstMessage, modified }) => ({
  id, path, name, firstMessage: firstMessage.slice(0, 200), modified,
}))));