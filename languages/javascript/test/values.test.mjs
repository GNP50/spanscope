import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { tracked } from "../dist/index.js";
import { encode } from "../dist/testing.js";

const hex = (value, every) => {
  const bytes = encode(value, every);
  return bytes && Buffer.from(bytes).toString("hex");
};

/** A value of `conformance/values.json` in JavaScript, or `undefined` if there is none. */
function make([kind, ...rest]) {
  const [first, second] = rest;
  switch (kind) {
    case "null":
      return null;
    case "bool":
    case "text":
      return first;
    case "integer": {
      const number = Number(first);
      return Number.isSafeInteger(number) ? number : BigInt(first);
    }
    case "float":
      return Buffer.from(first, "hex").readDoubleBE();
    case "bytes":
      return new Uint8Array(Buffer.from(first, "hex")).buffer;
    case "list":
      return first.map(make);
    case "set":
      return new Set(first.map(make));
    case "map":
      return new Map(first.map(([key, value]) => [make(key), make(value)]));
    default:
      return SKIP;
  }
}
const SKIP = Symbol("skip");
const holds = (value, test) =>
  test(value) || (Array.isArray(value) && value.some((part) => holds(part, test)));

test("the examples of all languages", () => {
  const vectors = JSON.parse(
    readFileSync(new URL("../../../conformance/values.json", import.meta.url), "utf8"),
  );
  const seen = new Set();
  let count = 0;
  for (const { value, bytes } of vectors) {
    // JavaScript has no tuples, and for it 1.0 is an integer.
    const isForeign = holds(
      value,
      (part) =>
        ["tuple", "object", "buffer", "address", "unobservable"].includes(part?.[0]) ||
        (part?.[0] === "float" && encode(make(part))[0] !== 4),
    );
    if (isForeign) {
      continue;
    }
    assert.equal(hex(make(value)), bytes, JSON.stringify(value));
    seen.add(value[0]);
    count++;
  }
  assert.ok(count > 35, `${count} examples`);
  assert.deepEqual([...seen].sort(), ["bool", "bytes", "float", "integer", "list", "map", "null", "set", "text"]);
});

test("different values have different bytes", () => {
  const values = [
    null, undefined, 0, -0, 1, 1n, "1", true, [], [undefined], [null], {}, new Map(), new Set(),
    { a: 1 }, new Map([["a", 1]]), [1], new Set([1]), new Date(1), new Date(2), /a/, /a/g, "\ud800",
    "\ud801", Number.NaN, new Uint8Array([1]), new Int8Array([1]), new Uint8Array([1]).buffer,
    new URL("http://a/"), Symbol.for("a"), new Number(1), new String("1"), 2 ** 60, BigInt(2 ** 60),
  ];
  const seen = new Map();
  for (const value of values) {
    const bytes = hex(value);
    assert.notEqual(bytes, undefined);
    assert.equal(seen.get(bytes), undefined, String(bytes));
    seen.set(bytes, value);
  }
});

test("equal content has equal bytes", () => {
  assert.equal(hex({ a: 1, b: [2] }), hex({ b: [2], a: 1 }));
  assert.equal(hex(Object.assign(Object.create(null), { a: 1 })), hex({ a: 1 }));
  assert.equal(hex(new Set([1, 2, "x"])), hex(new Set(["x", 2, 1])));
  assert.equal(hex(new Map([[1, 2], [3, 4]])), hex(new Map([[3, 4], [1, 2]])));
});

test("what cannot be read is unobservable, and nothing of the program runs", () => {
  let ran = 0;
  class Plain {}
  const itself = [];
  itself.push(itself);
  const cases = [
    () => {}, Symbol("own"), new Plain(), Promise.resolve(), new WeakMap(), new WeakSet(), itself,
    (function* () { ran++; })(), new Map().entries(),
    { get lazy() { ran++; return 1; } },
    new Proxy({}, { ownKeys() { ran++; return []; }, getPrototypeOf() { ran++; return null; } }),
  ];
  for (const value of cases) {
    assert.equal(hex(value), undefined);
    assert.equal(hex([1, { value }]), undefined);
  }
  assert.equal(ran, 0);
});

test("classes that were declared can be read", () => {
  class Cart {
    #secret = 1;
    constructor(id, total) {
      this.id = id;
      this.total = total;
      this.cache = Math.random();
    }
    get secret() {
      return this.#secret;
    }
  }
  assert.equal(hex(new Cart(1, 2)), undefined);
  assert.notEqual(hex(new Cart(1, 2), true), undefined);
  assert.equal(tracked({ id: "id", skip: ["cache"] })(Cart), Cart);
  assert.equal(hex(new Cart(1, 2)), hex(new Cart(1, 2)));
  assert.notEqual(hex(new Cart(1, 2)), hex(new Cart(2, 2)));
  class Special extends Cart {}
  assert.notEqual(hex(new Special(1, 2)), undefined);
  assert.equal(tracked(Cart), Cart);
});

test("large and deep values", () => {
  assert.equal(encode("é".repeat(1_000_000)).length, 2_000_005);
  let deep = 1;
  for (let depth = 0; depth < 59; depth++) {
    deep = [deep];
  }
  assert.notEqual(hex(deep), undefined);
  assert.equal(hex([[deep]]), undefined);
  assert.notEqual(hex(1), undefined);
});
