/** `memo`: keeps the results of a function that depends only on its arguments. */

import { openCall } from "./call.js";
import { begin, isCollecting, nameId, put, putText } from "./record.js";
import { now } from "./clock.js";
import { argumentsOf } from "./parameters.js";
import type { AnyFunction } from "./trace.js";
import { encode } from "./values.js";
import * as wire from "./wire.js";

/** A stored result differs from a new one: the function depends on something else. */
export class VerifyError extends Error {
  override name = "VerifyError";
}

/** Counters of a cache. */
export interface MemoStats {
  hits: number;
  misses: number;
  inserts: number;
  evictions: number;
  bypasses: number;
  verifyFailures: number;
  entries: number;
  /** Estimated, and only counted with `maxBytes`. */
  bytes: number;
}

export interface MemoOptions<F extends AnyFunction = AnyFunction> {
  /** Gets the arguments and returns only what the result depends on. */
  key?: (this: ThisParameterType<F>, ...args: Parameters<F>) => unknown;
  maxEntries?: number;
  maxBytes?: number;
  /** What happens in a full cache: keep what is there, or start again. */
  onFull?: "skip" | "clear";
  /** An environment variable that switches the cache off with "0". */
  toggle?: string;
  /**
   * Computes every result again and compares, always or when the environment variable of
   * this name is "1". A difference raises `VerifyError`.
   */
  verify?: boolean | string;
  name?: string;
  /** Also stores `null` and `undefined`. */
  cacheNullish?: boolean;
}

/** An undocumented but old method of `Buffer`, twice as fast as `toString("latin1")`. */
interface Latin1 {
  latin1Slice(): string;
}

interface Entry {
  result: unknown;
  size: number;
}

class Cache {
  readonly results = new Map<string, Entry>();
  bytes = 0;
  /** `MEMO_HIT` to `MEMO_VERIFY_FAILURE`. */
  readonly counts = [0, 0, 0, 0, 0, 0];

  constructor(readonly name: string) {}

  count(operation: number, amount = 1): void {
    this.counts[operation] = (this.counts[operation] ?? 0) + amount;
    this.tell(operation, amount);
  }

  tell(operation: number, amount: number): void {
    if (isCollecting || begin()) {
      const name = nameId(this.name);
      if (name !== undefined) {
        put(wire.KIND_MEMO, name, operation, amount, now());
      }
    }
  }

  /** `memo.<name>` of the run says whether it needed the function. */
  outcome(what: string): void {
    const call = openCall();
    if (call && isCollecting) {
      const name = nameId(`memo.${this.name}`);
      if (name !== undefined) {
        putText(wire.KIND_ATTRIBUTE, name, call.id, what);
      }
    }
  }

  insert(key: string, result: unknown, size: number, options: MemoOptions): void {
    const { maxEntries, maxBytes, onFull } = options;
    const isFull =
      (maxEntries !== undefined && this.results.size >= maxEntries) ||
      (maxBytes !== undefined && this.bytes + size > maxBytes);
    if (isFull) {
      const fits = maxBytes === undefined || size <= maxBytes;
      if (onFull !== "clear" || !fits || maxEntries === 0) {
        return;
      }
      const dropped = this.results.size;
      this.results.clear();
      this.bytes = 0;
      if (dropped) {
        this.count(wire.MEMO_EVICTION, dropped);
      }
    }
    this.results.set(key, { result, size });
    this.bytes += size;
    this.count(wire.MEMO_INSERT);
    this.tellSize();
  }

  tellSize(): void {
    this.tell(wire.MEMO_ENTRIES, this.results.size);
    this.tell(wire.MEMO_BYTES, this.bytes);
  }

  remove(key: string, result: unknown): void {
    const entry = this.results.get(key);
    if (entry && entry.result === result) {
      this.results.delete(key);
      this.bytes -= entry.size;
      this.tellSize();
    }
  }

  stats(): MemoStats {
    const [hits, misses, inserts, evictions, bypasses, verifyFailures] = this.counts as [
      number,
      number,
      number,
      number,
      number,
      number,
    ];
    const entries = this.results.size;
    const { bytes } = this;
    return { hits, misses, inserts, evictions, bypasses, verifyFailures, entries, bytes };
  }
}

/** Weak, so that a cache made at run time goes away with its function. */
const caches = new Set<WeakRef<Cache>>();
const collected = new FinalizationRegistry<WeakRef<Cache>>((cache) => caches.delete(cache));

function cachesOf(name: string): Cache[] {
  return [...caches].flatMap((one) => one.deref() ?? []).filter((cache) => cache.name === name);
}

/** The counters of the functions cached under `name`, added up. */
export function memoStats(name: string): MemoStats | undefined {
  const found = cachesOf(name).map((cache) => cache.stats());
  const [first, ...others] = found;
  if (!first) {
    return undefined;
  }
  for (const other of others) {
    for (const key of Object.keys(first) as (keyof MemoStats)[]) {
      first[key] += other[key];
    }
  }
  return first;
}

/** Empties the caches called `name` and returns how many results they held. */
export function memoClear(name: string): number {
  let entries = 0;
  for (const cache of cachesOf(name)) {
    entries += cache.results.size;
    cache.results.clear();
    cache.bytes = 0;
    cache.tellSize();
  }
  return entries;
}

type MemoDecorator<F extends AnyFunction> = (method: F, context?: ClassMethodDecoratorContext) => F;

/**
 * Keeps the results of a pure function.
 *
 *     const area = memo(function area(width: number, height: number) { ... });
 *     const price = memo({ key: (order) => order.id, maxEntries: 1000 }, loadPrice);
 *     class Shop { @memo({ key: (id) => id }) price(id: number) { ... } }
 *
 * All arguments are compared by their content. Callers share the stored object, so nobody
 * may change it. Of an asynchronous function the promise is stored: calls that come while
 * the first one still waits share its result, and one that fails is not kept. Works with and
 * without a profile, also with `SPANSCOPE_ENABLED=0`.
 */
export function memo<F extends AnyFunction>(fn: F): F;
export function memo<F extends AnyFunction>(options: MemoOptions<NoInfer<F>>, fn: F): F;
export function memo<F extends AnyFunction = AnyFunction>(
  options: MemoOptions<F>,
): MemoDecorator<F>;
export function memo(first: MemoOptions | AnyFunction, second?: AnyFunction): unknown {
  if (typeof first === "function") {
    return keep(first, {}, (second as unknown as DecoratorContext | undefined) !== undefined);
  }
  if (second !== undefined) {
    return keep(second, first, false);
  }
  return (fn: AnyFunction, context?: DecoratorContext) => keep(fn, first, context !== undefined);
}

function keep(fn: AnyFunction, options: MemoOptions, isMethod: boolean): AnyFunction {
  const { key, maxBytes, onFull = "skip", toggle, verify = false, cacheNullish = false } = options;
  if (typeof fn !== "function") {
    throw new TypeError("memo needs a function");
  }
  const type = (fn as { [Symbol.toStringTag]?: string })[Symbol.toStringTag] ?? "";
  if (type.endsWith("GeneratorFunction")) {
    throw new TypeError(
      `${fn.name}: memo cannot keep a generator, which runs only once; cache the function ` +
        "that computes the values",
    );
  }
  if (isMethod && !key) {
    throw new TypeError(
      `${fn.name}: say with key which parts of the object the result depends on`,
    );
  }
  if (onFull !== "skip" && onFull !== "clear") {
    throw new TypeError('onFull is "skip" or "clear"');
  }
  const count = argumentsOf(fn);
  const cache = new Cache(options.name ?? (fn.name || "anonymous"));
  const reference = new WeakRef(cache);
  caches.add(reference);
  collected.register(cache, reference);

  const memoized = function (this: unknown, ...args: unknown[]): unknown {
    if (toggle !== undefined && process.env[toggle] === "0") {
      cache.count(wire.MEMO_BYPASS);
      cache.outcome("bypass");
      return fn.apply(this, args);
    }
    const encoded = encode(key ? key.apply(this, args) : args.length > count ? args.slice(0, count) : args);
    if (!encoded) {
      throw new TypeError(
        `${cache.name}: an argument cannot be compared by its content; say with key what the ` +
          "result depends on",
      );
    }
    // The fastest text with one character for each byte.
    const text = (encoded as unknown as Latin1).latin1Slice();
    const found = cache.results.get(text);
    if (found) {
      cache.count(wire.MEMO_HIT);
      cache.outcome("hit");
      if (verify === true || (verify && process.env[verify] === "1")) {
        return compare(cache, found.result, fn.apply(this, args));
      }
      return found.result;
    }
    cache.count(wire.MEMO_MISS);
    cache.outcome("miss");
    let result: unknown = fn.apply(this, args);
    if (result instanceof Promise) {
      const kept: Promise<unknown> = result.then(
        (value) => {
          if ((value === undefined || value === null) && !cacheNullish) {
            cache.remove(text, kept);
          }
          return value;
        },
        (error: unknown) => {
          cache.remove(text, kept);
          throw error;
        },
      );
      result = kept;
    } else if ((result === undefined || result === null) && !cacheNullish) {
      return result;
    }
    const size = maxBytes === undefined ? 0 : text.length + (encode(result)?.length ?? 0);
    cache.insert(text, result, size, { ...options, onFull });
    return result;
  };
  Object.defineProperty(memoized, "name", { value: fn.name, configurable: true });
  Object.defineProperty(memoized, "length", { value: fn.length, configurable: true });
  return memoized;
}

type DecoratorContext = ClassMethodDecoratorContext;

function compare(cache: Cache, stored: unknown, again: unknown): unknown {
  if (stored instanceof Promise && again instanceof Promise) {
    return Promise.all([stored, again]).then(([one, other]) => compare(cache, one, other));
  }
  const bytes = encode(stored);
  const copy = bytes && Buffer.from(bytes);
  const other = encode(again);
  if (copy && other ? copy.equals(other) : Object.is(stored, again)) {
    return stored;
  }
  cache.count(wire.MEMO_VERIFY_FAILURE);
  throw new VerifyError(
    `${cache.name} returned another result for the same arguments: it depends on something ` +
      "that is not part of the key",
  );
}
