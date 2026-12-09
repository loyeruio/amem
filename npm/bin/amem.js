#!/usr/bin/env node
"use strict";

const { spawnSync } = require("node:child_process");
const { join } = require("node:path");

const executable = join(__dirname, "..", "vendor", process.platform === "win32" ? "amem.exe" : "amem");
const result = spawnSync(executable, process.argv.slice(2), { stdio: "inherit", windowsHide: true });

if (result.error) {
  console.error(result.error.code === "ENOENT"
    ? "The Amem binary is missing. Reinstall the npm package with lifecycle scripts enabled."
    : result.error.message);
}
process.exitCode = result.status ?? 1;
