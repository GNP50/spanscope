import { spawn } from "node:child_process";
import { mkdtempSync, realpathSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const dist = new URL("../dist/", import.meta.url);
export const path = (name) => fileURLToPath(new URL(name, dist));

/** Without links in its path, which macOS has: tools replace them by what they point to. */
export const folder = () => mkdtempSync(join(realpathSync(tmpdir()), "spanscope-"));

/** Runs Node and returns what it wrote, how it ended, and the profile if there is one. */
export async function node(args, { env = {}, cwd = folder(), during } = {}) {
  const output = join(cwd, "spanscope.json");
  const clean = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !/^(SPANSCOPE_|NODE_)/.test(name)),
  );
  const child = spawn(process.execPath, args, { cwd, env: { ...clean, ...env } });
  let stdout = "";
  let stderr = "";
  child.stdout.on("data", (data) => {
    stdout += data;
    during?.(child, stdout);
  });
  child.stderr.on("data", (data) => {
    stderr += data;
  });
  const [code, signal] = await new Promise((done) => {
    child.on("close", (...how) => done(how));
  });
  return { code, signal, stdout, stderr, cwd, profile: () => load(output) };
}

export const load = (file) => new Profile(JSON.parse(readFileSync(file, "utf8")));

/** Runs a module with `s` as the package and `advance` for the fake clock. */
export async function script(code, options = {}) {
  const cwd = options.cwd ?? folder();
  const file = join(cwd, "program.mjs");
  const head =
    `import * as s from ${JSON.stringify(new URL("index.js", dist).href)};` +
    `import { advance } from ${JSON.stringify(new URL("testing.js", dist).href)};`;
  writeFileSync(file, `${head}${code}`);
  const env = options.isReal ? options.env : { SPANSCOPE_FAKE_CLOCK: "1", ...options.env };
  const result = await node([...(options.flags ?? []), file], { ...options, cwd, env });
  if (result.code !== (options.code ?? 0) && options.code !== null) {
    throw new Error(`exit code ${result.code} ${result.signal}\n${result.stderr}`);
  }
  return result;
}

export class Profile {
  constructor(data) {
    this.data = data;
    const names = new Map(data.spans.map((span) => [span.id, span.name]));
    this.chains = Object.fromEntries(
      data.chains.map((chain) => [chain.path.map((id) => names.get(id)).join(" > "), chain]),
    );
    this.capture = data.meta.capture;
  }

  /** `{ path: value }` for one property of the chains. */
  all(property) {
    return Object.fromEntries(
      Object.entries(this.chains).map(([path, chain]) => [path, chain[property]]),
    );
  }

  span(name) {
    return this.data.spans.find((span) => span.name === name);
  }
}
