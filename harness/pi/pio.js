import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL(".", import.meta.url));
const cli = fileURLToPath(new URL("./node_modules/@mariozechner/pi-coding-agent/dist/cli.js", import.meta.url));
const args = process.argv.slice(2);
const runtimeModel = process.env.AMEM_PI_RUNTIME_MODEL;
const defaultModel = runtimeModel && !args.some((word) => word === "--model" || word === "--provider")
  ? ["--provider", "amem-runtime", "--model", runtimeModel] : [];
const defaultThinking = defaultModel.length && /deepseek.*v4/i.test(runtimeModel)
  && !args.some((word) => word === "--thinking" || word.startsWith("--thinking="))
  ? ["--thinking", "off"] : [];
const child = spawn(process.execPath, [
  cli,
  "--mode", "rpc",
  ...(process.env.AMEM_PI_PERSIST_SESSION === "1" ? [] : ["--no-session"]),
  "--extension", `${root}extensions/amem.js`,
  "--extension", `${root}extensions/pi-workbench.js`,
  ...(runtimeModel ? ["--extension", `${root}extensions/runtime-model.js`] : []),
  ...defaultModel,
  ...defaultThinking,
  ...args,
], {
  cwd: root,
  env: { ...process.env, PI_CODING_AGENT_DIR: process.env.PI_CODING_AGENT_DIR ?? `${root}agent` },
  stdio: "inherit",
  windowsHide: true,
});

for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => child.kill(signal));
}
child.on("error", (error) => {
  console.error(JSON.stringify({ type: "pio_error", error: error.message }));
  process.exitCode = 1;
});
child.on("exit", (code, signal) => {
  process.exitCode = code ?? (signal ? 1 : 0);
});
