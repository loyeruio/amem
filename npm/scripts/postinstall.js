"use strict";

const { createHash } = require("node:crypto");
const { createWriteStream } = require("node:fs");
const { chmod, mkdir, mkdtemp, rename, rmdir, unlink } = require("node:fs/promises");
const { join } = require("node:path");
const { Readable, Transform } = require("node:stream");
const { pipeline } = require("node:stream/promises");
const pkg = require("../package.json");

const artifacts = {
  "linux:x64": "amem-linux_x86_64",
  "win32:x64": "amem-windows_x86_64.exe",
  "darwin:x64": "amem-macos_x86_64",
  "darwin:arm64": "amem-macos_aarch64",
};

function releaseUrl() {
  const mirror = process.env.AMEM_MIRROR?.trim();
  if (mirror) return new URL(`${mirror.replace(/\/+$/, "")}/v${pkg.version}/`);

  const repo = new URL(pkg.repository.url.replace(/^git\+/, ""));
  if (repo.pathname === "/OWNER/REPO.git") {
    throw new Error("This package still has a placeholder GitHub repository. Set repository.url or AMEM_MIRROR.");
  }
  return new URL(`${repo.pathname.replace(/\.git$/, "")}/releases/download/v${pkg.version}/`, repo.origin);
}

async function download(url, timeout) {
  const signal = AbortSignal.timeout(timeout);
  for (let redirects = 0; redirects <= 5; redirects += 1) {
    const local = ["127.0.0.1", "localhost", "[::1]"].includes(url.hostname);
    if (url.username || url.password || !(url.protocol === "https:" || (local && url.protocol === "http:"))) {
      throw new Error("Release downloads require HTTPS or loopback HTTP without URL credentials.");
    }
    const response = await fetch(url, { redirect: "manual", signal });
    if ([301, 302, 303, 307, 308].includes(response.status)) {
      const location = response.headers.get("location");
      await response.body?.cancel();
      if (!location) throw new Error("Release download redirected without a destination.");
      url = new URL(location, url);
      continue;
    }
    if (response.ok && response.body) return response;
    await response.body?.cancel();
    throw new Error(`Release download returned HTTP ${response.status}.`);
  }
  throw new Error("Too many release download redirects.");
}

async function install() {
  const artifact = artifacts[`${process.platform}:${process.arch}`];
  if (!artifact) throw new Error(`Amem has no release binary for ${process.platform}/${process.arch}.`);

  const base = releaseUrl();
  const checksums = await download(new URL("SHA256SUMS.txt", base), 30_000);
  const matches = (await checksums.text()).split(/\r?\n/)
    .map((line) => /^([a-f\d]{64}) [ *](\S+)$/i.exec(line))
    .filter((entry) => entry?.[2] === artifact);
  if (matches.length !== 1) throw new Error(`Expected one SHA-256 entry for ${artifact}.`);

  const vendor = join(__dirname, "..", "vendor");
  await mkdir(vendor, { recursive: true });
  const temporary = await mkdtemp(join(vendor, ".download-"));
  const payload = join(temporary, "binary");
  const destination = join(vendor, process.platform === "win32" ? "amem.exe" : "amem");
  try {
    const response = await download(new URL(artifact, base), 180_000);
    const digest = createHash("sha256");
    const hashing = new Transform({
      transform(chunk, encoding, callback) {
        digest.update(chunk);
        callback(null, chunk);
      },
    });
    await pipeline(Readable.fromWeb(response.body), hashing, createWriteStream(payload));
    if (digest.digest("hex") !== matches[0][1].toLowerCase()) {
      throw new Error(`SHA-256 mismatch for ${artifact}.`);
    }
    if (process.platform !== "win32") await chmod(payload, 0o755);
    await rename(payload, destination);
  } finally {
    await unlink(payload).catch((error) => { if (error.code !== "ENOENT") throw error; });
    await rmdir(temporary);
  }
}

install().catch((error) => {
  console.error(`Amem installation failed: ${error.message}`);
  process.exitCode = 1;
});
