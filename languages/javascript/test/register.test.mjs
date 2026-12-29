import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { folder, load, node, path } from "./helper.mjs";

function project(files) {
  const cwd = folder();
  for (const [name, text] of Object.entries({ "package.json": "{}", ...files })) {
    mkdirSync(dirname(join(cwd, name)), { recursive: true });
    writeFileSync(join(cwd, name), text);
  }
  return cwd;
}

const cli = path("cli.js");
const names = (profile) => profile.data.spans.map((span) => span.name).sort();

test("functions of every form are traced and work as before", async () => {
  const cwd = project({
    "app.mjs": `
import { late, Old } from "./old.cjs";
export default function main(n) { return arrow(n) + late(n); }
const arrow = (n) => inner.short(n) + inner.long(n);
const inner = { short(n) { return n; }, long: function (n) { return n + this.short(1); }, get x() { return 1; } };
class Base { #p = 1; static make() { return new this(); } go() { return this.#p; } field = async () => this.go(); *it() { yield 1; } }
class Derived extends Base { constructor() { super(); this.own = () => super.go(); } go() { return super.go() + 1; } }
{ function block() { return 5; } console.log(block()); }
const made = Derived.make();
console.log(main(2), await made.field(), made.own(), [...made.it()], new Old(3).get(), new Old(3).constructor === Old);
console.log(arrow.name, arrow.length, made.field.name, [3, 1, 2].sort((a, b) => a - b).join());
`,
    "old.cjs": `"use strict"
exports.late = function (n) { return hoisted(n) }
function hoisted(n) { return n * 10 }
function Old(n) { this.n = n }
Old.prototype.get = function () { return this.n }
exports.Old = Old
`,
  });
  const plain = await node(["app.mjs"], { cwd });
  const { stdout, stderr, code, profile } = await node([cli, "run", "app.mjs"], { cwd });
  assert.equal(stderr, "");
  assert.equal(code, 0);
  assert.equal(stdout, plain.stdout);
  const found = profile();
  assert.deepEqual(names(found), [
    "Base.field", "Base.go", "Base.it", "Base.make", "Derived.go", "Old.get", "app.mjs", "arrow",
    "block", "hoisted", "late", "long", "main", "own", "short",
  ].sort());
  assert.deepEqual([found.span("arrow").line, found.span("hoisted").line], [4, 3]);
  assert.equal(found.data.roots.length, 1);
  assert.equal(found.capture.dropped_records, 0);
});

test("TypeScript runs without a build", async () => {
  const cwd = project({
    "package.json": '{ "type": "module" }',
    "app.ts": `interface A { a: number }
export function first(a: A): number { return a.a; }
console.log(first({ a: 3 }));
`,
  });
  const { stdout, stderr, profile } = await node([cli, "run", "-o", "own.json", "app.ts"], { cwd });
  assert.deepEqual([stdout, stderr], ["3\n", ""]);
  assert.throws(profile);
  assert.equal(load(join(cwd, "own.json")).span("first").line, 2);
});

test("which modules are traced", async () => {
  const cwd = project({
    "app.cjs": `const dep = require("dep"); const lib = require("./lib/lib.js");
function app() { return dep() + lib(); } console.log(app());`,
    "lib/lib.js": "module.exports = lib; function lib() { return 1; }",
    "node_modules/dep/index.js": "const deep = require('deep'); function dep() { return deep(); } module.exports = dep;",
    "node_modules/dep/node_modules/deep/index.js": "module.exports = function deep() { return 2; };",
  });
  const run = async (...options) => {
    const { profile, stdout } = await node([cli, "run", ...options, "app.cjs"], { cwd });
    assert.equal(stdout, "3\n");
    return names(profile());
  };
  assert.deepEqual(await run(), ["app", "app.cjs", "lib"]);
  assert.deepEqual(await run("--exclude", "lib"), ["app", "app.cjs"]);
  assert.deepEqual(await run("--include", "dep"), ["app.cjs", "dep"]);
  assert.deepEqual(await run("--include", "dep", "--include", "lib"), ["app.cjs", "dep", "lib"]);
});

test("the program keeps its arguments, exit code, and errors", async () => {
  const cwd = project({
    "app.mjs": `console.log(process.argv.slice(2).join());
function fail() { throw new Error("own"); }
process.exitCode = 5; if (process.argv[3]) fail();`,
  });
  const ends = await node([cli, "run", "app.mjs", "--include"], { cwd });
  assert.deepEqual([ends.stdout, ends.code], ["--include\n", 5]);
  const fails = await node([cli, "run", "app.mjs", "a", "b"], { cwd });
  assert.equal(fails.code, 1);
  assert.match(fails.stderr, /app\.mjs:2/);
  assert.equal(fails.profile().chains["app.mjs > fail"].cancelled, 1);
  const register = new URL("../dist/register.js", import.meta.url).href;
  const direct = await node(["--import", register, "app.mjs"], { cwd });
  assert.equal(direct.code, 5);
  assert.ok(fileURLToPath(register));
});

test("a file that cannot be read by the parser runs unchanged", async () => {
  const cwd = project({ "app.cjs": "function f() { return 1; } with ({ a: 2 }) console.log(a, f());" });
  const { stdout } = await node([cli, "run", "app.cjs"], { cwd });
  assert.equal(stdout, "2 1\n");
});
