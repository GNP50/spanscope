/**
 * Collects events and hands them to the engine in blocks.
 *
 * Every thread has one buffer. Several requests take turns on a thread, so each event names
 * its call, and each call its parent. The format is described in
 * `site/src/content/docs/project/events.md`.
 */

import { createRequire } from "node:module";
import { basename, format, parse } from "node:path";
import * as v8 from "node:v8";
import * as thread from "node:worker_threads";
import { isFake, now } from "./clock.js";
import type { Config, OutputFormat } from "./ffi/spanscope_ffi.js";
import { VERSION } from "./version.js";
import * as wire from "./wire.js";

export type Library = typeof import("./ffi/spanscope_ffi.js");

/** Raised by explicit calls when nothing can be collected in this process. */
export class Unavailable extends Error {
  override name = "Unavailable";
}

export interface Settings {
  /** The file of the profile, `spanscope.json` if left out. */
  output?: string;
  format?: "json" | "gzip" | "text";
  /** The share of runs that are kept, from 0 to 1. */
  sampleRate?: number;
  /** How many runs are kept with all their details. */
  maxRoots?: number;
  /** Leaves the cost of tracing out of exclusive times. */
  subtractOverhead?: boolean;
  /** Allows to replace an existing file. */
  overwrite?: boolean;
  /** Name, version, and Git revision of the program. */
  program?: string;
  version?: string;
  gitSha?: string;
  /** Writes the profile when the program ends. True if left out. */
  autoFlush?: boolean;
}

/** 2048 events. */
const BLOCK = 64 * 1024;
const WORDS = BLOCK / 4;
const HIGH = 2 ** 32;

const { isMainThread, threadId } = thread;

let buffer = new ArrayBuffer(BLOCK);
let words = new Uint32Array(buffer);
/** The next free word. */
let next = 0;
/** Changes when the words before `next` are gone. */
let generation = 0;

let library: Library | undefined;
let track: number | undefined;
let hasStarted = false;

/** Whether events of this thread reach the engine. Read before every event. */
export let isCollecting = false;

/** Numbers of calls, spawns, and attachments, different in every thread. */
let lastId = threadId * 2 ** 40;
export const newId = (): number => ++lastId;

/** Appends one event. `head` is the kind, with the flags in the second byte. */
export function put(head: number, site: number, id: number, value: number, at: number): void {
  if (next === WORDS) {
    deliver();
  }
  const from = next;
  words[from] = head;
  words[from + 1] = site;
  words[from + 2] = id;
  words[from + 3] = id / HIGH;
  words[from + 4] = value;
  words[from + 5] = value / HIGH;
  words[from + 6] = at;
  words[from + 7] = at / HIGH;
  next = from + 8;
}

const bits = new Uint32Array(new Float64Array(1).buffer);
const double = new Float64Array(bits.buffer);

export function putNumber(head: number, site: number, id: number, value: number): void {
  put(head, site, id, 0, now());
  double[0] = value;
  words[next - 4] = bits[0]!;
  words[next - 3] = bits[1]!;
}

/** Appends an event with a payload, filled up to whole records. */
export function putPayload(head: number, site: number, id: number, payload: Uint8Array): void {
  const size = wire.RECORD_SIZE + Math.ceil(payload.length / wire.RECORD_SIZE) * wire.RECORD_SIZE;
  if (next * 4 + size > BLOCK) {
    deliver();
  }
  const isLarge = size > BLOCK;
  const [block, all, at] = [buffer, words, next];
  if (isLarge) {
    buffer = new ArrayBuffer(size);
    words = new Uint32Array(buffer);
    next = 0;
  }
  const start = next * 4;
  put(head | (wire.FLAG_PAYLOAD << 8), site, id, payload.length, now());
  const bytes = new Uint8Array(buffer, start + wire.RECORD_SIZE, size - wire.RECORD_SIZE);
  bytes.set(payload);
  bytes.fill(0, payload.length);
  next = (start + size) / 4;
  if (isLarge) {
    send();
    [buffer, words, next] = [block, all, at];
  }
}

export const encoder = new TextEncoder();

export function putText(head: number, site: number, id: number, text: string): void {
  putPayload(head, site, id, encoder.encode(text));
}

/** A place in the buffer to go back to, or to change what was written there. */
export interface Mark {
  at: number;
  generation: number;
}

export const mark = (): Mark => ({ at: next, generation });

/** Whether nothing was written since `place`. */
export const isAt = (place: Mark): boolean => place.at === next && place.generation === generation;

/** Forgets everything after `start`, if it is still here. */
export function rewind(start: Mark): boolean {
  if (start.generation !== generation) {
    return false;
  }
  next = start.at;
  return true;
}

/** Changes the head of a record, if it is still here. */
export function amend(place: Mark, record: number, head: number): boolean {
  if (place.generation !== generation) {
    return false;
  }
  words[place.at + record * 8] = head;
  return true;
}

function send(): void {
  const bytes = next * 4;
  next = 0;
  generation++;
  if (track === undefined || !library || !bytes) {
    return;
  }
  try {
    library.submitBytes(track, bytes === buffer.byteLength ? buffer : buffer.slice(0, bytes));
  } catch {
    try {
      library.lose(BigInt(bytes / wire.RECORD_SIZE));
    } catch {
      // The program goes on without a profile.
    }
  }
}

/** Called with the time that a delivery took, to leave it out of the open call. */
let onDelivery: (nanoseconds: number) => void = () => {};
export function setOnDelivery(callback: typeof onDelivery): void {
  onDelivery = callback;
}

/** Submits what was recorded. */
export function deliver(): void {
  const start = now();
  send();
  const spent = now() - start;
  if (spent > 0) {
    onDelivery(spent);
  }
}

/** `SPANSCOPE_ENABLED=0` turns the package off without a change to the program. */
export const isEnabled = !/^\s*(0|false|off)\s*$/i.test(process.env.SPANSCOPE_ENABLED ?? "1");

export function warn(message: string): void {
  process.stderr.write(`spanscope: ${message}\n`);
}

/** The engine. Loaded at the first use, so that a program without it still runs. */
export function engine(): Library {
  if (!library) {
    let loaded: Library;
    try {
      loaded = createRequire(import.meta.url)("./ffi.js") as Library;
      loaded.default.initialize();
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error);
      throw new Unavailable(`could not load the spanscope library: ${reason}`);
    }
    const version = loaded.contractVersion();
    if (version !== wire.CONTRACT_VERSION) {
      throw new Unavailable(
        `the library speaks version ${version} of the event format, this package version ` +
          `${wire.CONTRACT_VERSION}; reinstall spanscope-javascript`,
      );
    }
    library = loaded;
  }
  return library;
}

/** Bun and Deno have no hook that says which promise continues. */
function requireNode(): void {
  if (process.versions.bun || !v8.promiseHooks) {
    throw new Unavailable("asynchronous functions can only be followed in Node.js");
  }
}

/** Whether another process of Node started this one: `fork` or a cluster. */
const isChild = !process.versions.deno && process.channel !== undefined;

/** Every process writes its own profile: `shop.json` becomes `shop.1234.json`. */
function ownOutput(output: string | undefined): string | undefined {
  if (!isChild) {
    return output;
  }
  const path = parse(output ?? process.env.SPANSCOPE_OUTPUT ?? "spanscope.json");
  return format({ dir: path.dir, base: `${path.name}.${process.pid}${path.ext}` });
}

function programName(): string {
  const [, script] = process.argv;
  return script ? parse(basename(script)).name : "node";
}

const FORMATS = { json: 0, gzip: 1, text: 2 } satisfies Record<string, OutputFormat>;

let calibrate: () => [number, number] = () => [0, 0];
/** What measures the cost of a call. Passed in, because it needs the rest of the package. */
export function setCalibration(measure: typeof calibrate): void {
  calibrate = measure;
}

/** Starts the collection. Raises when that is impossible. */
export function start(settings: Settings = {}): void {
  requireNode();
  hasStarted = true;
  const ffi = engine();
  const config: Config = {
    originNs: isFake ? 0n : BigInt(now()),
    output: ownOutput(settings.output),
    format: settings.format === undefined ? undefined : FORMATS[settings.format],
    sampleRate: settings.sampleRate,
    maxRoots: settings.maxRoots,
    subtractOverhead: settings.subtractOverhead,
    overwrite: settings.overwrite,
    program: settings.program ?? programName(),
    version: settings.version,
    gitSha: settings.gitSha,
  };
  if (settings.format !== undefined && config.format === undefined) {
    throw new TypeError(`format is "json", "gzip", or "text", not "${settings.format}"`);
  }
  try {
    ffi.start(config, {
      language: "javascript",
      version: process.versions.node,
      package: "spanscope-javascript",
      packageVersion: VERSION,
      parallelism: ffi.Parallelism.Async,
    });
  } catch (error) {
    // Another thread may have been faster. The engine is one for the whole process.
    if (!openTrack(ffi)) {
      throw new TypeError(messageOf(error), { cause: error });
    }
    return;
  }
  if (!isFake) {
    const [inner, outer] = calibrate();
    ffi.calibrate(BigInt(inner), BigInt(outer), BigInt(inner), BigInt(outer));
  }
  openTrack(ffi);
  const automatic = !/^\s*(0|false|no)\s*$/i.test(process.env.SPANSCOPE_AUTO_FLUSH ?? "1");
  if (settings.autoFlush ?? automatic) {
    flushAtExit();
  }
}

/** The text of an error of the engine, without the names that UniFFI puts around it. */
function messageOf(error: unknown): string {
  const inner = (error as { inner?: unknown }).inner;
  const text = Array.isArray(inner) ? inner[0] : (error as Error).message;
  return String(text ?? error);
}

function openTrack(ffi: Library): boolean {
  try {
    // Node 22 does not tell a worker its name.
    const name = (thread as { threadName?: string }).threadName || "worker";
    track = ffi.trackOpen(isMainThread ? "main" : name);
  } catch {
    return false;
  }
  isCollecting = true;
  if (!isMainThread) {
    process.once("exit", () => {
      send();
      isCollecting = false;
      if (track !== undefined) {
        ffi.trackClose(track);
      }
    });
  }
  return true;
}

/** Tries to collect, at the first traced call of this thread. Returns whether it works. */
export function begin(): boolean {
  if (hasStarted || !isEnabled) {
    return isCollecting;
  }
  hasStarted = true;
  try {
    requireNode();
    if (!openTrack(engine())) {
      start();
    } else if (isMainThread) {
      // A worker was faster.
      flushAtExit();
    }
  } catch (error) {
    warn(`${messageOf(error)}; the program runs without a profile`);
  }
  return isCollecting;
}

const SIGNALS = ["SIGINT", "SIGTERM", "SIGHUP"] as const;

let finish = () => {};
/** Called once, before the profile is written at the end of the program. */
export function beforeLastFlush(callback: () => void): void {
  finish = callback;
}

function flushAtExit(): void {
  const lastFlush = () => {
    try {
      finish();
      flush();
    } catch (error) {
      warn(`could not write the profile: ${messageOf(error)}`);
    }
  };
  // Also after `process.exit()` and after an error that nobody caught.
  // In a worker before its track ends.
  process.prependOnceListener("exit", lastFlush);
  if (!isMainThread) {
    return;
  }
  for (const signal of SIGNALS) {
    // A signal ends Node without `exit`, and servers end with one.
    const onSignal = () => {
      if (process.listenerCount(signal) > 1) {
        return;
      }
      process.removeListener(signal, onSignal);
      process.removeListener("exit", lastFlush);
      lastFlush();
      process.kill(process.pid, signal);
    };
    process.on(signal, onSignal);
  }
}

/** Writes everything recorded until now and returns the path of the profile. */
export function flush(): string {
  if (!isCollecting) {
    throw new Unavailable("spanscope collects nothing in this process");
  }
  send();
  try {
    return engine().flush(track, BigInt(now()));
  } catch (error) {
    throw new Error(messageOf(error), { cause: error });
  }
}

/** Measures something with events that no profile sees. */
export function apart<T>(work: () => T): T {
  const before = [buffer, words, next, isCollecting, track] as const;
  buffer = new ArrayBuffer(BLOCK);
  words = new Uint32Array(buffer);
  next = 0;
  isCollecting = true;
  track = undefined;
  try {
    return work();
  } finally {
    [buffer, words, next, isCollecting, track] = before;
    generation++;
  }
}

/** The times of the events recorded inside `apart`, which start again at none. */
export function takeTimes(): number[] {
  const times: number[] = [];
  for (let at = 6; at < next; at += 8) {
    times.push(words[at + 1]! * HIGH + words[at]!);
  }
  next = 0;
  return times;
}

const names = new Map<string, number>();

/** Registers a place in the code. -1 when the engine takes no more. */
export function siteId(name: string, file: string, line: number, tags: readonly string[]): number {
  try {
    return engine().site(name, file, line, [...tags]);
  } catch {
    return -1;
  }
}

/** Registers the name of a metric, an attribute, a datum, or a cache once. */
export function nameId(name: string): number | undefined {
  let id = names.get(name);
  if (id === undefined) {
    try {
      id = engine().intern(name);
      names.set(name, id);
    } catch {
      return undefined;
    }
  }
  return id;
}


/** For the tests: the events that were not delivered yet, as text. */
export function dump(): string {
  const kinds = Object.entries(wire).filter(([name]) => name.startsWith("KIND_"));
  const lines: string[] = [];
  for (let at = 0; at < next; at += 8) {
    const [head = 0, site, id, , value, , time] = words.subarray(at, at + 8);
    const kind = kinds.find(([, number]) => number === (head & 255))?.[0].slice(5);
    lines.push(`${time} ${kind} flags=${(head >> 8) & 255} site=${site} ${id} ${value}`);
  }
  return lines.join("\n");
}
