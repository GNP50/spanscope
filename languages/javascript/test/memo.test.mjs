import assert from "node:assert/strict";
import { test } from "node:test";

process.env.SPANSCOPE_ENABLED = "0";
const { memo, memoClear, memoStats, VerifyError } = await import("../dist/index.js");

test("equal arguments give the stored result", () => {
  let calls = 0;
  const area = memo(function area(shape, scale) {
    calls++;
    return { size: shape.width * scale };
  });
  const first = area({ width: 2 }, 3);
  assert.equal(area({ width: 2 }, 3), first);
  assert.notEqual(area({ width: 2 }, 4), first);
  assert.equal(calls, 2);
  assert.equal(area.name, "area");
  const { hits, misses, inserts, entries } = memoStats("area");
  assert.deepEqual([hits, misses, inserts, entries], [1, 2, 2, 2]);
  assert.equal(memoClear("area"), 2);
  assert.equal(memoStats("area").entries, 0);
  assert.equal(memoStats("none"), undefined);
});

test("only the arguments that a function has are compared", () => {
  let calls = 0;
  const square = memo((value) => {
    calls++;
    return value * value;
  });
  assert.deepEqual([2, 2, 3].map(square), [4, 4, 9]);
  assert.equal(calls, 2);
  const sum = memo((...values) => values.reduce((a, b) => a + b));
  assert.deepEqual([sum(1, 2), sum(1, 2, 3)], [3, 6]);
  const old = memo(function () {
    return arguments.length;
  });
  assert.deepEqual([old(1), old(1, 2)], [1, 2]);
});

test("a full cache keeps what it has, or starts again", () => {
  const skip = memo({ name: "skip", maxEntries: 2 }, (value) => value);
  const clear = memo({ name: "clear", maxEntries: 2, onFull: "clear" }, (value) => value);
  for (const value of [1, 2, 3]) {
    skip(value);
    clear(value);
  }
  assert.equal(memoStats("skip").entries, 2);
  assert.deepEqual([memoStats("clear").entries, memoStats("clear").evictions], [1, 2]);
  const bytes = memo({ name: "bytes", maxBytes: 200 }, (value) => value.repeat(50));
  for (const value of "abcdef") {
    bytes(value);
  }
  assert.ok(memoStats("bytes").bytes <= 200);
  assert.ok(memoStats("bytes").entries >= 1);
});

test("nothing, errors, and values without content", () => {
  let calls = 0;
  const find = memo({ name: "find" }, (id) => {
    calls++;
    if (id < 0) {
      throw new Error("negative");
    }
    return undefined;
  });
  find(1);
  find(1);
  assert.throws(() => find(-1), /negative/);
  assert.throws(() => find(-1), /negative/);
  assert.equal(calls, 4);
  const nothing = memo({ name: "nothing", cacheNullish: true }, () => null);
  nothing();
  nothing();
  assert.equal(memoStats("nothing").hits, 1);
  assert.throws(() => find(() => {}), /say with key/);
});

test("promises are shared, and those that fail are forgotten", async () => {
  let calls = 0;
  const load = memo({ name: "load" }, async (id) => {
    calls++;
    await null;
    if (id < 0) {
      throw new Error(`no ${id}`);
    }
    return id || undefined;
  });
  const [first, second] = await Promise.all([load(1), load(1)]);
  assert.deepEqual([first, second, calls], [1, 1, 1]);
  await assert.rejects(load(-1), /no -1/);
  await assert.rejects(load(-1), /no -1/);
  assert.equal(calls, 3);
  await load(0);
  assert.equal(memoStats("load").entries, 1);
});

test("switched off, and checked again", async () => {
  let counter = 0;
  const count = memo({ name: "count", toggle: "TEST_CACHE", verify: "TEST_VERIFY" }, () => ++counter);
  assert.deepEqual([count(), count()], [1, 1]);
  process.env.TEST_CACHE = "0";
  assert.deepEqual([count(), count()], [2, 3]);
  assert.equal(memoStats("count").bypasses, 2);
  delete process.env.TEST_CACHE;
  process.env.TEST_VERIFY = "1";
  assert.throws(() => count(), VerifyError);
  assert.equal(memoStats("count").verifyFailures, 1);
  const later = memo({ name: "later", verify: true }, async () => ++counter);
  await later();
  await assert.rejects(later(), VerifyError);
  const same = memo({ name: "same", verify: true }, () => ({ a: 1 }));
  assert.equal(same(), same());
});

test("methods need a key, generators are refused", () => {
  const context = { kind: "method", name: "price" };
  assert.throws(() => memo(function price() {}, context), /say with key/);
  assert.throws(() => memo({})(function price() {}, context), /say with key/);
  const price = memo({ key: (id) => id })(function price(id) {
    return id * this.factor;
  }, context);
  assert.equal(price.call({ factor: 3 }, 2), 6);
  assert.throws(() => memo(function* () {}), /generator/);
  assert.throws(() => memo({ onFull: "x" }, () => {}), /onFull/);
});
