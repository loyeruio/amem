#!/usr/bin/env node
"use strict";

const { spawn, spawnSync } = require("node:child_process");
const { homedir } = require("node:os");
const { join } = require("node:path");

// npm's os/cpu allowlists cannot express a platform/architecture pair.
const native = {
  "win32-x64": "amem.exe", "linux-x64": "amem",
  "darwin-arm64": "amem-macos-arm64", "darwin-x64": "amem-macos-x64",
}[process.platform + "-" + process.arch];
if (!native) {
  console.error("Amem requires macOS (Apple Silicon or Intel), Windows x64 or Linux x64.");
  process.exit(1);
}
const executable = join(__dirname, "..", "vendor", native);
const env = { ...process.env, AMEM_NPM_LAUNCHER: "1" };
const args = process.argv.slice(2);

function shouldOpenAfterInstall() {
  if (env.npm_lifecycle_event !== "postinstall" || env.npm_command !== "install" || env.npm_config_global !== "true") {
    return false;
  }
  if (env.AMEM_NO_AUTO_OPEN === "1" || env.CI || env.SSH_CONNECTION || env.SSH_TTY) return false;
  if (process.platform === "win32") {
    return env.SESSIONNAME?.toLowerCase() !== "services" && env.USERNAME?.toLowerCase() !== "system";
  }
  return process.getuid?.() !== 0 && (process.platform === "darwin" || Boolean(env.DISPLAY || env.WAYLAND_DISPLAY));
}

if (args[0] === "--postinstall") {
  if (shouldOpenAfterInstall()) {
    const launcher = spawn(executable, ["open"], {
      cwd: homedir(), env, detached: true, windowsHide: true, stdio: "ignore",
    });
    launcher.on("error", () => console.error("Run amem open to launch your local workspace."));
    launcher.unref();
  }
} else {
  const result = spawnSync(executable, args, { env, stdio: "inherit", windowsHide: true });
  if (result.error) {
    console.error(result.error.code === "ENOENT"
      ? "The Amem binary is missing. Reinstall @loyeruio/amem from npm."
      : result.error.message);
  }
  process.exitCode = result.status ?? 1;
}
