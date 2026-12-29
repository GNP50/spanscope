/**
 * The canonical encoding of values: the same data has the same bytes in every language.
 *
 * The format is described in `site/src/content/docs/project/events.md`, and
 * `conformance/values.json` holds examples. Only what can be read without running code of
 * the program is read. Everything else, and anything that reading would consume, is written
 * as unobservable.
 */

import { types } from "node:util";
import * as wire from "./wire.js";

/** The engine refuses values nested deeper than 64. */
const MAX_DEPTH = 60;
/** Larger arguments are unobservable: comparing them would cost more than it tells. */
const MAX_BYTES = 256 * 2 ** 20;

/** Why a value has no encoding. Thrown, because it ends the reading at any depth. */
const UNOBSERVABLE = Symbol("unobservable");

let bytes = Buffer.allocUnsafeSlow(4096);
let end = 0;
let depth = 0;
let everyObject = false;

function room(size: number): void {
  if (end + size <= bytes.length) {
    return;
  }
  if (end + size > MAX_BYTES) {
    throw UNOBSERVABLE;
  }
  const larger = Buffer.allocUnsafeSlow(Math.max(bytes.length * 2, end + size));
  bytes.copy(larger, 0, 0, end);
  bytes = larger;
}

function tag(value: number): void {
  room(9);
  bytes[end++] = value;
}

function count(value: number): void {
  room(4);
  end = bytes.writeUInt32LE(value, end);
}

function text(value: string): void {
  // A character has at most three bytes for each unit of UTF-16.
  room(4 + value.length * 3);
  const size = bytes.write(value, end + 4, "utf8");
  bytes.writeUInt32LE(size, end);
  end += 4 + size;
}

function raw(value: Uint8Array): void {
  count(value.length);
  room(value.length);
  bytes.set(value, end);
  end += value.length;
}

function bigInteger(value: bigint): void {
  tag(wire.TAG_INTEGER);
  const magnitude = value < 0n ? -value : value;
  const size = Math.floor(magnitude.toString(2).length / 8) + 1;
  count(size);
  room(size);
  let rest = BigInt.asUintN(size * 8, value);
  for (let at = 0; at < size; at++) {
    bytes[end++] = Number(rest & 255n);
    rest >>= 8n;
  }
}

function number(value: number): void {
  if (!Number.isSafeInteger(value) || Object.is(value, -0)) {
    tag(wire.TAG_FLOAT);
    end = bytes.writeDoubleLE(value, end);
    return;
  }
  tag(wire.TAG_INTEGER);
  // `bits / 8 + 1`, where 0 has no bits.
  const magnitude = Math.abs(value);
  let size = 1;
  for (let limit = 128; limit <= magnitude; limit *= 256) {
    size++;
  }
  count(size);
  room(8);
  let rest = value;
  for (let at = 0; at < size; at++) {
    bytes[end++] = rest & 255;
    rest = Math.floor(rest / 256);
  }
}

function string(value: string): void {
  if (value.isWellFormed()) {
    tag(wire.TAG_TEXT);
    text(value);
    return;
  }
  // Half a surrogate pair. UTF-8 cannot hold it.
  object("String", 1);
  text("units");
  tag(wire.TAG_BYTES);
  raw(Buffer.from(value, "utf16le"));
}

/** Begins an object without identity. Its fields follow. */
function object(name: string, fields: number): void {
  tag(wire.TAG_OBJECT);
  text(name);
  tag(wire.TAG_NULL);
  count(fields);
}

/** An object of a built-in class whose text says everything about it. */
function byText(name: string, value: string): void {
  object(name, 1);
  text("value");
  string(value);
}

function list(items: readonly unknown[]): void {
  tag(wire.TAG_LIST);
  count(items.length);
  for (let at = 0; at < items.length; at++) {
    encodeInto(items[at]);
  }
}

/** Writes the parts in the order of their bytes, so that equal content is equal. */
function sorted(size: number, write: (at: number) => void): void {
  const start = end;
  const parts: [number, number][] = [];
  for (let at = 0; at < size; at++) {
    const from = end;
    write(at);
    parts.push([from, end]);
  }
  const copy = Buffer.from(bytes.subarray(start, end));
  parts.sort((a, b) =>
    copy.compare(copy, b[0] - start, b[1] - start, a[0] - start, a[1] - start),
  );
  end = start;
  for (const [from, to] of parts) {
    end += copy.copy(bytes, end, from - start, to - start);
  }
}

function set(value: ReadonlySet<unknown>): void {
  const items = [...Set.prototype.values.call(value)];
  tag(wire.TAG_SET);
  count(items.length);
  sorted(items.length, (at) => encodeInto(items[at]));
}

function map(value: ReadonlyMap<unknown, unknown>): void {
  const entries = [...Map.prototype.entries.call(value)];
  tag(wire.TAG_MAP);
  count(entries.length);
  // Keys differ, so the values never decide the order.
  sorted(entries.length, (at) => {
    const [key, item] = entries[at] as [unknown, unknown];
    encodeInto(key);
    encodeInto(item);
  });
}

function fields(value: object, names: readonly string[]): void {
  count(names.length);
  for (const name of names) {
    text(name);
    const property = Object.getOwnPropertyDescriptor(value, name);
    if (property && !("value" in property)) {
      // A getter is code of the program.
      throw UNOBSERVABLE;
    }
    encodeInto(property?.value);
  }
}

function view(value: ArrayBufferView): void {
  tag(wire.TAG_BUFFER);
  text((value as { [Symbol.toStringTag]?: string })[Symbol.toStringTag] ?? "DataView");
  raw(new Uint8Array(value.buffer, value.byteOffset, value.byteLength));
}

let lastAddress = 0;
const addresses = new WeakMap<object, number>();

/** JavaScript hides where an object is, so each gets a number when it is first seen. */
export function addressOf(value: object): number {
  let address = addresses.get(value);
  if (address === undefined) {
    address = lastAddress + 1;
    // Views of one buffer overlap, so a buffer takes as many as it has bytes.
    lastAddress += value instanceof ArrayBuffer ? Math.max(1, value.byteLength) : 1;
    addresses.set(value, address);
  }
  return address;
}

function writeAddress(address: number): void {
  tag(wire.TAG_ADDRESS);
  end = bytes.writeUInt32LE(address % 2 ** 32, end);
  end = bytes.writeUInt32LE(Math.floor(address / 2 ** 32), end);
}

export interface TrackedOptions {
  /** The property that tells which object it is, for example a primary key. */
  id?: string;
  /** Properties that do not count as part of its state. */
  skip?: readonly string[];
}

/** Classes whose objects may be read. */
const classes = new WeakMap<object, TrackedOptions>();

type Class = abstract new (...args: never[]) => unknown;

/**
 * Lets `track`, `flow`, and `memoProbe` read the objects of a class.
 *
 *     @tracked({ id: "id" }) class Cart { ... }    // or tracked({ id: "id" })(Cart)
 *
 * Private fields, `#items`, cannot be read.
 */
export function tracked<C extends Class>(cls: C, context?: ClassDecoratorContext): C;
export function tracked(
  options: TrackedOptions,
): <C extends Class>(cls: C, context?: ClassDecoratorContext) => C;
export function tracked(first: Class | TrackedOptions): unknown {
  if (typeof first === "function") {
    classes.set(first.prototype as object, {});
    return first;
  }
  return (cls: Class) => {
    classes.set(cls.prototype as object, first);
    return cls;
  };
}

function classOf(value: object): string {
  const prototype = Object.getPrototypeOf(value) as object | null;
  const constructor = prototype
    ? (Object.getOwnPropertyDescriptor(prototype, "constructor")?.value as unknown)
    : undefined;
  return typeof constructor === "function" && constructor.name ? constructor.name : "Object";
}

/** The name of the type of any value. */
export function typeName(value: unknown): string {
  if (value === null || typeof value !== "object") {
    return value === null ? "null" : typeof value;
  }
  return types.isProxy(value) ? "Proxy" : classOf(value);
}

function instance(value: object, prototype: object | null): void {
  let options: TrackedOptions | undefined;
  for (let owner = prototype; owner && !options; ) {
    options = classes.get(owner);
    owner = Object.getPrototypeOf(owner) as object | null;
  }
  const isLiteral = prototype === Object.prototype || prototype === null;
  if (!options && !isLiteral && !everyObject) {
    throw UNOBSERVABLE;
  }
  if (!options && "next" in value && typeof value.next === "function") {
    throw UNOBSERVABLE;
  }
  tag(wire.TAG_OBJECT);
  text(classOf(value));
  if (options?.id !== undefined) {
    encodeInto(Object.getOwnPropertyDescriptor(value, options.id)?.value);
  } else if (everyObject) {
    writeAddress(addressOf(value));
  } else {
    tag(wire.TAG_NULL);
  }
  let names = Object.keys(value);
  if (options?.skip) {
    const { skip } = options;
    names = names.filter((name) => !skip.includes(name));
  }
  // The order in which properties were added says nothing about the content.
  fields(value, isLiteral ? names.sort() : names);
}

function encodeObject(value: object): void {
  if (types.isProxy(value)) {
    throw UNOBSERVABLE;
  }
  const prototype = Object.getPrototypeOf(value) as object | null;
  if (Array.isArray(value)) {
    list(value);
  } else if (prototype === Object.prototype || prototype === null || classes.has(prototype)) {
    instance(value, prototype);
  } else if (types.isMap(value)) {
    map(value);
  } else if (types.isSet(value)) {
    set(value);
  } else if (ArrayBuffer.isView(value)) {
    view(value);
  } else if (types.isArrayBuffer(value)) {
    tag(wire.TAG_BYTES);
    raw(new Uint8Array(value as ArrayBuffer));
  } else if (types.isDate(value)) {
    byText("Date", String(Date.prototype.getTime.call(value)));
  } else if (types.isRegExp(value)) {
    byText("RegExp", `${RegExp.prototype.toString.call(value)}${value.lastIndex}`);
  } else if (value instanceof URL) {
    byText("URL", value.href);
  } else if (types.isBoxedPrimitive(value)) {
    object(`boxed ${classOf(value)}`, 1);
    text("value");
    encodeInto(value.valueOf());
  } else if (types.isPromise(value) || types.isWeakMap(value) || types.isWeakSet(value)) {
    throw UNOBSERVABLE;
  } else {
    instance(value, prototype);
  }
}

function encodeInto(value: unknown): void {
  switch (typeof value) {
    case "string":
      string(value);
      return;
    case "number":
      number(value);
      return;
    case "boolean":
      tag(value ? wire.TAG_TRUE : wire.TAG_FALSE);
      return;
    case "undefined":
      // `null` is another value.
      object("undefined", 0);
      return;
    case "bigint":
      if (value >= Number.MIN_SAFE_INTEGER && value <= Number.MAX_SAFE_INTEGER) {
        // 1n is another value than 1.
        object("BigInt", 1);
        text("value");
      }
      bigInteger(value);
      return;
    case "symbol": {
      const key = Symbol.keyFor(value);
      if (key === undefined) {
        throw UNOBSERVABLE;
      }
      byText("Symbol", key);
      return;
    }
    case "function":
      // It may have changed what it captured.
      throw UNOBSERVABLE;
    default:
  }
  if (value === null) {
    tag(wire.TAG_NULL);
    return;
  }
  // Also ends at an object that contains itself.
  if (depth >= MAX_DEPTH) {
    throw UNOBSERVABLE;
  }
  depth++;
  encodeObject(value as object);
  depth--;
}

/** Runs `write` with an empty buffer. The result is valid until the next call. */
function collect(write: () => void): Uint8Array | undefined {
  const [before, isEvery] = [end, everyObject];
  const start = end;
  depth = 0;
  try {
    write();
    return bytes.subarray(start, end);
  } catch {
    return undefined;
  } finally {
    end = before;
    everyObject = isEvery;
    if (bytes.length > 2 ** 20) {
      bytes = Buffer.allocUnsafeSlow(4096);
    }
  }
}

/**
 * The bytes of a value, valid until the next call, or none when a part of it cannot be
 * read. `every` also reads objects of classes that nobody declared, as `track` does.
 */
export function encode(value: unknown, every = false): Uint8Array | undefined {
  return collect(() => {
    everyObject = every;
    encodeInto(value);
  });
}

const isConstant = (value: unknown) =>
  value === null || (typeof value !== "object" && typeof value !== "function");

/**
 * `(type name, address, size, value)`. The address shows that two calls wrote to the same
 * object, whatever it contained.
 */
export function encodeDatum(value: unknown): Uint8Array | undefined {
  return collect(() => {
    tag(wire.TAG_LIST);
    count(4);
    string(typeName(value));
    if (isConstant(value)) {
      tag(wire.TAG_NULL);
      tag(wire.TAG_NULL);
    } else if (ArrayBuffer.isView(value) && value.buffer instanceof ArrayBuffer) {
      writeAddress(addressOf(value.buffer) + value.byteOffset);
      number(value.byteLength);
    } else {
      writeAddress(addressOf(value as object));
      number(1);
    }
    const start = end;
    try {
      encodeInto(value);
    } catch {
      end = start;
      tag(wire.TAG_UNOBSERVABLE);
    }
  });
}
