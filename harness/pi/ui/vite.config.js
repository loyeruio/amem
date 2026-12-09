import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";

const cargoManifest = readFileSync(new URL("../../../Cargo.toml", import.meta.url), "utf8");
const releaseVersion = cargoManifest.match(/^version\s*=\s*"([^"]+)"/m)?.[1];
if (!releaseVersion) throw new Error("Could not find the Amem version in Cargo.toml");

export default defineConfig({
  plugins: [react()],
  define: { __AMEM_VERSION__: JSON.stringify(releaseVersion) },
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
          graph: ["3d-force-graph", "three"],
          react: ["react", "react-dom"],
        },
      },
    },
  },
});
