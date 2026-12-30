import assert from "node:assert/strict";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { buildSync } from "esbuild";
import { dist, folder, load, node, path, script } from "./helper.mjs";

const RUN = "const run = s.trace({ root: true }, function run() { advance(5); return 1; });";

test("the profile is written at the end, however the program ends", async () => {
  const ends = [
    ["", 0],
    ["process.exit(3);", 3],
    ["setTimeout(() => process.exit(4));", 4],
    ["throw new Error('end');", 1],
  ];
  for (const [end, code] of ends) {
    const { profile } = await script(`${RUN} run(); ${end}`, { code });
    assert.equal(profile().chains.run.count, 1, end);
  }
});

test("a signal ends the program as before, with a profile", { skip: process.platform === "win32" }, async () => {
  for (const signal of ["SIGINT", "SIGTERM"]) {
    const during = (child) => child.kill(signal);
    const code = `${RUN} run(); setInterval(() => {}, 1000); console.log("ready");`;
    const found = await script(code, { code: null, during });
    assert.equal(found.signal, signal);
    assert.equal(found.profile().chains.run.count, 1);
    const handled = await script(
      `process.once("${signal}", () => { run(); process.exit(7); }); ${code}`,
      { code: 7, during },
    );
    assert.equal(handled.profile().chains.run.count, 2);
  }
});

test("switched off, nothing is loaded and nothing is written", async () => {
  const found = await script(
    `${RUN} console.log(run());
     s.init(); s.metric("a", 1); s.attribute("a", 1); s.outcome(1); s.size(1);
     { const block = s.span("block"); block.end(); }
     console.log(s.span("block", () => 2));
     try { s.flush(); } catch (error) { console.log(error instanceof s.Unavailable); }`,
    { env: { SPANSCOPE_ENABLED: "0" } },
  );
  assert.equal(found.stdout, "1\n2\ntrue\n");
  assert.ok(!existsSync(join(found.cwd, "spanscope.json")));
});

test("settings", async () => {
  const { stdout, cwd } = await script(
    `s.init({ output: "own.json", program: "shop", version: "1.2", gitSha: "abc", sampleRate: 1, autoFlush: false });
     try { s.init(); } catch (error) { console.log(error.message); }
     ${RUN} run(); console.log(s.flush());`,
  );
  assert.match(stdout, /already collects/);
  const { data } = load(join(cwd, "own.json"));
  assert.equal(data.meta.program, "shop");
  assert.equal(data.meta.version, "1.2");
  assert.equal(data.meta.runtime.language, "javascript");
  const wrong = await script(
    `for (const settings of [{ sampleRate: 7 }, { format: "xml" }]) {
       try { s.init(settings); } catch (error) { console.log(error.constructor.name, error.message); }
     }`,
  );
  assert.match(wrong.stdout, /TypeError .*sample_rate.*\nTypeError format is/);
});

test("an engine that does not load is one warning, and the program runs", async () => {
  const cwd = folder();
  const copy = join(cwd, "copy");
  mkdirSync(copy);
  for (const file of readdirSync(dist)) {
    if (file !== "lib") {
      writeFileSync(join(copy, file), `export * from ${JSON.stringify(new URL(file, dist).href)};`);
    }
  }
  const { stdout, stderr } = await node(
    [
      "--input-type=module",
      "-e",
      `process.report.getReport = () => ({ header: {} });
       Object.defineProperty(process, "arch", { value: "none" });
       const s = await import(${JSON.stringify(new URL("index.js", dist).href)});
       const run = s.trace(() => 1);
       console.log(run() + run());`,
    ],
    { cwd },
  );
  assert.equal(stdout, "2\n");
  assert.match(stderr, /^spanscope: could not load the spanscope library: .*runs without a profile\n$/);
});

test("work in a worker belongs to the call that started it", async () => {
  const { profile } = await script(`
    import { once } from "node:events";
    import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
    const parse = s.trace(async function parse(n) { advance(n); await null; advance(n); return n; });
    if (isMainThread) {
      await s.trace({ root: true }, async function run() {
        const context = s.propagate();
        const worker = new Worker(new URL(import.meta.url), { workerData: context, name: "parser" });
        const end = once(worker, "exit");
        await once(worker, "message");
        // Every worker has a fake clock of its own.
        advance(100);
        s.join(context);
        await end;
      })();
    } else {
      parentPort.postMessage(await s.attach(workerData, () => parse(50)));
    }`);
  const found = profile();
  assert.equal(found.chains["run > parse"].self_ns, 100);
  assert.equal(found.data.meta.threads, 2);
  assert.equal(found.data.roots[0].execution.status, "complete");
  assert.equal(found.capture.dropped_records, 0);
});

test("a worker can be the only one that records", async () => {
  const { profile } = await script(`
    import { isMainThread, Worker } from "node:worker_threads";
    ${RUN}
    if (isMainThread) new Worker(new URL(import.meta.url)); else run();`);
  assert.equal(profile().chains.run.count, 1);
});

test("child processes write profiles of their own", async () => {
  const { cwd } = await script(`
    import { fork } from "node:child_process";
    ${RUN} run();
    if (!process.argv[2]) fork(new URL(import.meta.url), ["child"]);`);
  const files = readdirSync(cwd).filter((name) => name.endsWith(".json"));
  assert.equal(files.length, 2);
  assert.ok(files.some((name) => /^spanscope\.\d+\.json$/.test(name)));
});

test("TypeScript: decorators, using, and the lines of the source", async () => {
  const cwd = folder();
  const source = join(cwd, "shop.ts");
  writeFileSync(
    source,
    `import * as s from "spanscope-javascript";

enum Kind { A }
class Shop {
  factor = 2;
  @s.traced({ root: true })
  async quote(id: number): Promise<number> {
    using _ = s.span("load");
    await null;
    return this.price(id) + this.total + this.arrow();
  }
  @s.traced
  private price(id: number): number { return id * this.factor + Kind.A; }
  @s.traced()
  get total(): number { return 1; }
  @s.traced()
  arrow = () => 1;
}
console.log(await new Shop().quote(4));
`,
  );
  buildSync({
    entryPoints: [source],
    outfile: join(cwd, "out/shop.mjs"),
    bundle: true,
    format: "esm",
    platform: "node",
    target: "node22",
    sourcemap: true,
    external: ["*index.js"],
    alias: { "spanscope-javascript": new URL("index.js", dist).href },
  });
  const { stdout, stderr, profile } = await node([join(cwd, "out/shop.mjs")], { cwd });
  assert.equal(stdout, "10\n", stderr);
  const found = profile();
  assert.deepEqual(Object.keys(found.chains).sort(), [
    "Shop.quote",
    "Shop.quote > load",
    "Shop.quote > load > Shop.arrow",
    "Shop.quote > load > Shop.price",
    "Shop.quote > load > Shop.total",
  ]);
  for (const [name, line] of [["Shop.quote", 6], ["load", 8], ["Shop.price", 13]]) {
    const span = found.span(name);
    assert.deepEqual([span.file, span.line], [source, line], name);
  }
});

test("npx spanscope", async () => {
  const cli = path("cli.js");
  const { cwd } = await script(`${RUN} run();`);
  const made = await node([cli, "report", "spanscope.json", "--output", "out"], { cwd });
  assert.equal(made.code, 0, made.stderr);
  assert.ok(existsSync(join(cwd, "out/index.html")));
  assert.equal((await node([cli, "report", "none.json"])).code, 1);
  assert.match((await node([cli, "--version"])).stdout, /^spanscope-javascript \d/);
  assert.equal((await node([cli, "nonsense"])).code, 2);
  assert.equal((await node([cli])).code, 0);
  assert.equal((await node([cli, "run"])).code, 2);
  assert.equal((await node([cli, "run", "--wrong", "x.js"])).code, 2);
});
