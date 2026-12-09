import { build } from "esbuild";
import { fileURLToPath } from "node:url";

const path = (name) => fileURLToPath(new URL(name, import.meta.url));

await build({
  entryPoints: [path("../chat-turn.js")],
  outfile: path("./dist/pi-runtime.mjs"),
  nodePaths: [path("./node_modules")],
  platform: "node",
  target: "node22",
  format: "esm",
  bundle: true,
  minify: true,
  plugins: [{
    name: "amem-openai-runtime",
    setup(builder) {
      // chat-turn supplies the OpenAI-compatible transport explicitly.
      builder.onResolve({ filter: /register-builtins\.js$/ }, args => {
        if (args.importer.includes("@mariozechner")) {
          return { path: "provider-registry", namespace: "amem-runtime" };
        }
      });
      builder.onLoad({ filter: /.*/, namespace: "amem-runtime" }, () => ({ contents: "export {};" }));
    },
  }],
  banner: {
    js: 'import { createRequire as __amemCreateRequire } from "node:module"; const require = __amemCreateRequire(import.meta.url);',
  },
});
