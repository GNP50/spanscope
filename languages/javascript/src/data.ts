/** What a traced function tells about its data: `size`, `memoProbe`, `flow`, `track`. */

import { now } from "./clock.js";
import { argumentsOf, parametersOf } from "./parameters.js";
import { nameId, put, putPayload, putText, warn } from "./record.js";
import type { AnyFunction, TraceOptions } from "./trace.js";
import { encode, encodeDatum } from "./values.js";
import * as wire from "./wire.js";

const EXIT = wire.FLAG_EXIT << 8;
const MORE = wire.FLAG_MORE << 8;

/** What `memoProbe` compares. */
export interface Probe<F extends AnyFunction = AnyFunction> {
  /** Gets the arguments and returns what the result depends on. */
  key?: (this: ThisParameterType<F>, ...args: Parameters<F>) => unknown;
  /** Also compares the results. */
  result?: boolean;
  /**
   * Writes the most frequent arguments into the profile. Leave it out where they may hold
   * passwords or personal data.
   */
  values?: boolean;
}

/**
 * The data that a function reads and writes. An argument may be in both. `order.rows` names
 * a property of an argument, `this.rows` one of the object. What is left out counts as
 * irrelevant.
 */
export interface Flow {
  reads?: readonly string[];
  writes?: readonly string[];
  /** The result is new data. */
  result?: boolean;
}

/** Gets one argument, or a property of it. */
interface Path {
  name: string;
  /** Which argument; -1 for `this`. */
  position: number;
  properties: string[];
}

function read(path: Path, self: unknown, args: readonly unknown[]): unknown {
  let value = path.position < 0 ? self : args[path.position];
  for (const property of path.properties) {
    value = (value as Record<string, unknown> | undefined)?.[property];
  }
  return value;
}

/** Writes what one function declared, before and after each call. */
export class Recorder {
  readonly #size: AnyFunction | undefined;
  readonly #probe: Probe | undefined;
  readonly #count: number;
  readonly #reads: Path[] = [];
  readonly #writes: Path[] = [];
  readonly #hasResult: boolean = false;
  readonly #track: Path[];

  constructor(fn: AnyFunction, options: TraceOptions<never>) {
    const { size, memoProbe, flow, track = [] } = options as TraceOptions;
    this.#size = size;
    this.#probe = memoProbe === true ? {} : memoProbe || undefined;
    this.#count = memoProbe ? argumentsOf(fn) : 0;
    const names = flow || track.length ? parametersOf(fn) : [];
    const find = (option: string, texts: readonly string[]) =>
      texts.flatMap((text) => {
        const [first = "", ...properties] = text.split(".");
        const position = first === "this" ? -1 : names.indexOf(first);
        if (position < 0 && first !== "this") {
          // Not an error: a program whose names a bundler shortened must still run.
          warn(`${option} names "${text}", which is no parameter of ${fn.name || "a function"}`);
          return [];
        }
        return [{ name: text, position, properties }];
      });
    if (flow === true) {
      this.#reads = names.map((name, position) => ({
        name: name || `argument ${position + 1}`,
        position,
        properties: [],
      }));
      this.#hasResult = true;
    } else if (flow) {
      this.#reads = find("flow", flow.reads ?? []);
      this.#writes = find("flow", flow.writes ?? []);
      this.#hasResult = flow.result ?? false;
    }
    if (typeof track === "string") {
      throw new TypeError('track takes a list of names, such as track: ["cart"]');
    }
    this.#track = find("track", track);
  }

  before(call: number, self: unknown, args: unknown[]): void {
    const start = now();
    if (this.#size) {
      const size = this.#size.apply(self, args) as number;
      put(wire.KIND_SIZE, 0, call, Math.max(0, Math.trunc(size) || 0), now());
    }
    if (this.#probe) {
      this.#arguments(call, this.#probe, self, args);
    }
    accesses(call, 0, this.#reads, self, args);
    this.#tracked(call, 0, self, args);
    worked(call, start);
  }

  after(call: number, self: unknown, args: unknown[], result: unknown): void {
    if (!this.#probe?.result && !this.#writes.length && !this.#hasResult && !this.#track.length) {
      return;
    }
    const start = now();
    if (this.#probe?.result) {
      const encoded = encode(result);
      if (encoded) {
        putPayload(wire.KIND_PROBE_RESULT, 0, call, encoded);
      }
    }
    accesses(call, EXIT | (this.#hasResult ? MORE : 0), this.#writes, self, args);
    if (this.#hasResult) {
      datum(wire.KIND_FLOW | EXIT, "result", call, result);
    }
    this.#tracked(call, EXIT, self, args);
    worked(call, start);
  }

  #arguments(call: number, options: Probe, self: unknown, args: unknown[]): void {
    const compared: unknown = options.key
      ? options.key.apply(self, args)
      : args.slice(0, this.#count);
    const encoded = encode(compared);
    if (!encoded) {
      put(wire.KIND_PROBE_ARGUMENTS, 0, call, 0, now());
      return;
    }
    putPayload(wire.KIND_PROBE_ARGUMENTS, 0, call, encoded);
    if (options.values) {
      putText(wire.KIND_PROBE_TEXT, 0, call, describe(compared).slice(0, 1000));
    }
  }

  #tracked(call: number, flags: number, self: unknown, args: unknown[]): void {
    for (const path of this.#track) {
      const encoded = encode(read(path, self, args), true);
      if (encoded) {
        putPayload(wire.KIND_TRACK | flags, 0, call, encoded);
      }
    }
  }
}

function describe(value: unknown): string {
  const one = (item: unknown) => {
    try {
      return JSON.stringify(item) ?? String(item);
    } catch {
      return String(item);
    }
  };
  return Array.isArray(value) ? value.map(one).join(", ") : one(value);
}

/** The time that reading the data took is no work of the program. */
function worked(call: number, start: number): void {
  const spent = now() - start;
  if (spent > 0) {
    put(wire.KIND_OVERHEAD, 0, call, spent, now());
  }
}

function accesses(
  call: number,
  flags: number,
  paths: readonly Path[],
  self: unknown,
  args: readonly unknown[],
): void {
  for (const [position, path] of paths.entries()) {
    const more = position + 1 < paths.length ? MORE : flags & MORE;
    datum(wire.KIND_FLOW | (flags & ~MORE) | more, path.name, call, read(path, self, args));
  }
}

function datum(head: number, name: string, call: number, value: unknown): void {
  const id = nameId(name);
  const encoded = encodeDatum(value);
  if (id !== undefined && encoded) {
    putPayload(head, id, call, encoded);
  }
}
