import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";

const cargoManifest = readFileSync(new URL("../../../Cargo.toml", import.meta.url), "utf8");
const releaseVersion = cargoManifest.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!releaseVersion) throw new Error("Could not find the Amem version in Cargo.toml");

const base = process.env.AMEM_DEV_BASE ??
  (process.env.AMEM_PREVIEW_ID === undefined ? undefined : releaseVersion);
let displayVersion = releaseVersion;
if (base !== undefined) {
  const parts = base.split(".").map(Number);
  if (parts.length !== 3 || parts.join(".") !== base ||
      parts.some(n => !Number.isInteger(n) || n < 0 || n > 0xffffffff) || parts[2] === 0xffffffff) {
    throw new Error("Invalid AMEM_DEV_BASE");
  }
  const [major, minor, patch] = parts;
  displayVersion = [major, minor, patch + 1].join(".") + "+dev";
}

export default defineConfig({
  plugins: [react()],
  define: { __AMEM_VERSION__: JSON.stringify(displayVersion) },
  server: {
    port: 5173,
    proxy: {
      "/v1": {
        target: process.env.AMEM_DAEMON_URL || "http://127.0.0.1:47319",
        changeOrigin: true,
      },
    },
  },
  build: {
    rollupOptions: {
      output: {
        manualChunks: {
          react: ["react", "react-dom"],
        },
      },
    },
  },
});
