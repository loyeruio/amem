import { build } from "esbuild";
import { fileURLToPath } from "node:url";

const path = (name) => fileURLToPath(new URL(name, import.meta.url));

await build({
  entryPoints: [path("../chat-turn.js")],
  outfile: path("./dist/pi-runtime.mjs"),
  platform: "node",
  target: "node22",
  format: "esm",
  bundle: true,
  minify: true,
  plugins: [{
    name: "amem-openai-runtime",
    setup(builder) {
      // chat-turn lives above this package. Resolve its dependencies against the UI lockfile,
      // even on a developer machine with an independent harness/pi/node_modules.
      builder.onResolve({ filter: /^@mariozechner\// }, (args) => {
        if (args.importer === path("../chat-turn.js")) {
          return builder.resolve(args.path, { kind: args.kind, resolveDir: path("./") });
        }
      });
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
