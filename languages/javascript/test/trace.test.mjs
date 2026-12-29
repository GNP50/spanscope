import assert from "node:assert/strict";
import { test } from "node:test";
import * as s from "../dist/index.js";
import { parametersOf } from "../dist/testing.js";
import { script } from "./helper.mjs";

process.env.SPANSCOPE_ENABLED = "0";

test("a traced function looks like the function", () => {
  function add(a, b) {
    return this === undefined ? a + b : this.start + a + b;
  }
  add.extra = 1;
  const traced = s.trace(add);
  assert.equal(traced(1, 2), 3);
  assert.equal(traced.call({ start: 10 }, 1, 2), 13);
  assert.equal(traced.name, "add");
  assert.equal(traced.length, 2);
  assert.equal(traced.extra, 1);
});

test("a function that makes objects still does", async () => {
  const { stdout } = await script(`
    function Point(x) { this.x = x; }
    Point.prototype.double = function () { return this.x * 2; };
    const Traced = s.trace(Point);
    const point = new Traced(4);
    console.log(point instanceof Traced, point instanceof Point, point.double());`);
  assert.equal(stdout, "true true 8\n");
});

test("what is no function is refused", () => {
  assert.throws(() => s.trace({}, undefined), /needs a function/);
  assert.throws(() => s.trace(class {}), /traceClass/);
  assert.throws(
    () => s.trace({ memoProbe: true }, async () => {}),
    /need a function that returns without stopping/,
  );
});

test("calls nest, and errors count as cancelled", async () => {
  const { profile } = await script(`
    const leaf = s.trace(function leaf() { advance(5); throw new Error("no"); });
    const run = s.trace({ root: true }, function run() {
      advance(10);
      try { leaf(); } catch {}
      s.span("block", () => advance(7));
      { const block = s.span("open"); advance(3); block.end(); }
      advance(1);
    });
    run(); run();`);
  const found = profile();
  assert.deepEqual(found.all("total_ns"), {
    run: 52,
    "run > leaf": 10,
    "run > block": 14,
    "run > open": 6,
  });
  assert.equal(found.chains["run > leaf"].cancelled, 2);
  assert.equal(found.chains.run.self_ns, 22);
  assert.equal(found.capture.dropped_records, 0);
});

test("asynchronous functions have an exact time of their own", async () => {
  const { profile } = await script(`
    const load = s.trace(async function load(time) {
      advance(time);
      await null;
      advance(time);
      return time;
    });
    const run = s.trace({ root: true }, async function run() {
      advance(1);
      const [first] = await Promise.all([load(100), load(1000)]);
      await load(first);
      advance(1);
    });
    await run();`);
  const found = profile();
  assert.equal(found.chains.run.self_ns, 2);
  assert.equal(found.chains["run > load"].self_ns, 2400);
  assert.equal(found.chains["run > load"].count, 3);
  assert.equal(found.chains["run > load"].self_time_kind, "active");
  assert.equal(found.data.roots[0].execution.status, "complete");
});

test("a function that returns a promise is measured until it is settled", async () => {
  const { profile } = await script(`
    const later = (time) => new Promise((done) => setTimeout(() => { advance(time); done(1); }));
    const load = s.trace(function load() { advance(5); return later(50); });
    await s.trace({ root: true }, async function run() { await load(); await load(); })();`);
  const { "run > load": load } = profile().chains;
  assert.deepEqual([load.total_ns, load.count, load.self_time_kind], [110, 2, "active"]);
});

test("blocks stop and go on with their function", async () => {
  const { profile } = await script(`
    const other = s.trace(async function other() { await null; advance(1000); });
    const work = s.trace(async function work() {
      const outer = s.span("outer");
      advance(10);
      const inner = s.span("inner");
      await null;
      advance(20);
      inner.end();
      await null;
      advance(30);
      outer.end();
      advance(5);
    });
    await s.trace({ root: true }, async function run() {
      await Promise.all([work(), other()]);
    })();`);
  const found = profile();
  assert.equal(found.chains["run > work"].self_ns, 5);
  assert.equal(found.chains["run > work > outer"].self_ns, 40);
  assert.equal(found.chains["run > work > outer > inner"].self_ns, 20);
  assert.equal(found.chains["run > other"].self_ns, 1000);
  assert.equal(found.capture.dropped_records, 0);
});

test("generators are measured at each step", async () => {
  const { profile, stdout } = await script(`
    const numbers = s.trace(function* numbers() {
      try { for (let n = 0; n < 9; n++) { advance(10); yield n; } } finally { advance(1); }
    });
    const pages = s.trace(async function* pages() {
      for (let n = 0; n < 3; n++) { await null; advance(100); yield n; }
    });
    await s.trace({ root: true }, async function run() {
      for (const n of numbers()) { advance(1000); if (n === 2) break; }
      for await (const n of pages()) advance(10000);
      console.log(numbers().take(2).toArray(), numbers()[Symbol.toStringTag]);
    })();`);
  assert.equal(stdout, "[ 0, 1 ] Generator\n");
  const found = profile();
  assert.equal(found.chains["run > numbers"].self_ns, 31 + 21);
  assert.equal(found.chains["run > pages"].self_ns, 300);
  assert.equal(found.chains.run.self_ns, 33000);
  assert.equal(found.capture.dropped_records, 0);
});

test("a generator passes values and errors on", () => {
  const traced = s.trace(function* () {
    try {
      const got = yield 1;
      yield got * 2;
    } catch (error) {
      yield error.message;
    }
    return "end";
  });
  const steps = traced();
  assert.equal(steps.next().value, 1);
  assert.equal(steps.next(21).value, 42);
  assert.equal(steps.throw(new Error("stop")).value, "stop");
  assert.deepEqual(steps.next(), { value: "end", done: true });
});

test("nobody loses an error that nobody handles", async () => {
  const { stderr, code, profile } = await script(
    `const fail = s.trace(async function fail() { await null; throw new Error("lost"); });
     fail();`,
    { code: 1 },
  );
  assert.equal(code, 1);
  assert.match(stderr, /Error: lost/);
  assert.equal(profile().chains.fail.cancelled, 1);
});

test("a promise with properties comes back unchanged", async () => {
  const { stdout, profile } = await script(`
    class Query extends Promise { static get [Symbol.species]() { return Promise; } }
    const query = s.trace(function query() {
      return new Query((done) => setTimeout(() => { advance(9); done(3); }));
    });
    const extra = s.trace(function extra() {
      return Object.assign(Promise.resolve(4), { pid: 7 });
    });
    const found = query();
    console.log(found instanceof Query, await found, extra().pid, await extra());
    await new Promise((done) => setTimeout(done, 5));`);
  assert.equal(stdout, "true 3 7 4\n");
  assert.equal(profile().chains.query.total_ns, 9);
  assert.equal(profile().chains.extra.count, 2);
});

test("timers and events belong to the call that started them", async () => {
  const { profile } = await script(`
    const leaf = s.trace(function leaf() { advance(3); });
    const run = s.trace({ root: true }, async function run() {
      await new Promise((done) => setTimeout(() => { leaf(); done(); }));
    });
    await run();
    leaf();`);
  const found = profile();
  assert.equal(found.chains["run > leaf"].total_ns, 3);
  assert.equal(found.chains.leaf.total_ns, 3);
});

test("methods get the name of their class", async () => {
  const { profile } = await script(`
    class Base { load() { return this.size(); } size() { return 1; } static make() { return new this(); } }
    s.traceClass(Base);
    class Shop extends Base { size() { return 2; } }
    s.traceClass(Shop);
    Shop.make().load();`);
  assert.deepEqual(Object.keys(profile().chains).sort(), [
    "Base.load",
    "Base.load > Shop.size",
    "Base.make",
  ]);
});

test("the names of parameters", () => {
  const cases = [
    [(a, b) => [a, b], ["a", "b"]],
    [(one) => one, ["one"]],
    // biome-ignore lint: without parentheses on purpose.
    [new Function("return async one => one")(), ["one"]],
    [function f(a = ")", { b, c } = {}, [d] = [1, 2], ...rest) {}, ["a", "", "", "..."]],
    [function f(/* a, b */ x, y /* ) */) {}, ["x", "y"]],
    [{ ["a(b"](x, y) {} }["a(b"], ["x", "y"]],
    [async (a, b = (x) => x + 1, c = `,${1})`) => {}, ["a", "b", "c"]],
    [() => {}, []],
  ];
  for (const [fn, names] of cases) {
    assert.deepEqual(parametersOf(fn), names, String(fn));
  }
});
