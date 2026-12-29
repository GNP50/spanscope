// Builds `dist`: one file for each entry, with what they share in chunks. Bundled, because
// the generated code imports files without an extension, which Node does not find.
import { mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { build } from "esbuild";

const isTest = process.argv.includes("--testing");
const entries = ["index", "ffi", "http", "register", "cli", ...(isTest ? ["testing"] : [])];

/** The generated code looks for the library beside itself. There is one for each platform. */
const oneForEachPlatform = {
  name: "library",
  setup(plugin) {
    plugin.onLoad({ filter: /spanscope_ffi-ffi\.ts$/ }, ({ path }) => {
      const source = readFileSync(path, "utf8");
      const contents = source.replace(
        "callerUrl: import.meta.url",
        'callerUrl: new URL(`./lib/${platformName()}/`, import.meta.url).href + "ffi.js"',
      );
      if (contents === source) {
        throw new Error("the generated code finds its library in another way now");
      }
      return { contents: `import { platformName } from "../platform.js";\n${contents}`, loader: "ts" };
    });
  },
};

mkdirSync("dist", { recursive: true });
for (const file of readdirSync("dist")) {
  if (file !== "lib") {
    rmSync(`dist/${file}`, { recursive: true });
  }
}
await build({
  entryPoints: entries.map((name) => `src/${name}.ts`),
  outdir: "dist",
  bundle: true,
  splitting: true,
  format: "esm",
  platform: "node",
  target: "node22.15",
  packages: "external",
  chunkNames: "chunk-[hash]",
  legalComments: "inline",
  logLevel: "warning",
  plugins: [oneForEachPlatform],
});
