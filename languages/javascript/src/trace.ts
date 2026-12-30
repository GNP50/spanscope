/** `trace`, `traced`, and `span`. */

import { isFake, now } from "./clock.js";
import {
  AsyncCall,
  CANCELLED,
  attachHere,
  connect,
  current,
  disconnect,
  END,
  end,
  follow,
  forgive,
  hook,
  type Open,
  openCall,
  processorTime,
  resume,
  ROOT,
  setCurrent,
  setStepCost,
  storage,
  suspend,
  SyncCall,
  visit,
} from "./call.js";
import { type Flow, type Probe, Recorder } from "./data.js";
import * as record from "./record.js";
import { newId, put } from "./record.js";
import { callerOf, type Place } from "./source.js";
import * as wire from "./wire.js";

const START = wire.KIND_START;
const ASYNC = wire.FLAG_ASYNC << 8;
const RESUME = wire.KIND_RESUME;

// biome-ignore lint: any function at all.
export type AnyFunction = (this: any, ...args: any[]) => any;

export interface SpanOptions {
  /** Each call is a run of its own, to compare with other runs. */
  root?: boolean;
  /** Texts to group functions by. */
  tags?: readonly string[];
}

export interface TraceOptions<F extends AnyFunction = AnyFunction> extends SpanOptions {
  /** The name in the profile. If left out, that of the function. */
  name?: string;
  /** Tells how large the input of a call is, to see how the time grows with it. */
  size?: (this: ThisParameterType<F>, ...args: Parameters<F>) => number;
  /** Compares the arguments of the calls, to see whether a cache would help. */
  memoProbe?: boolean | Probe<F>;
  /** Follows data from one function to the next, to see what could run at the same time. */
  flow?: boolean | Flow;
  /** Names of arguments whose changes are recorded. */
  track?: readonly string[];
}

/** What a function gives back, as far as it is known before the first call. */
const enum Kind {
  Unknown,
  Sync,
  Async,
}

/** A traced place in the code. The engine learns about it at the first call. */
export class Site {
  id = -1;
  isKnown = false;
  readonly root: boolean;
  readonly flags: number;
  kind = Kind.Unknown;

  constructor(
    public name: string,
    readonly place: Place,
    options: SpanOptions,
  ) {
    this.root = options.root ?? false;
    this.flags = this.root ? ROOT : 0;
    this.tags = options.tags ?? [];
  }

  readonly tags: readonly string[];

  /** Whether its calls can be recorded. */
  register(): boolean {
    if (!this.isKnown) {
      this.isKnown = true;
      this.id = record.siteId(this.name, this.place.file, this.place.line, this.tags);
    }
    return this.id >= 0;
  }
}

/** Whether calls of `site` are recorded now. */
export function isReady(site: Site): boolean {
  return (record.isCollecting || record.begin()) && (site.id >= 0 || site.register());
}

/** What the options of a function add to a call. */
type Recording = {
  before: (id: number) => unknown;
  after: (id: number, values: unknown, result: unknown) => void;
};

/** Runs `work` as a call of `site`. The parts of it that differ are in the callers. */
function measureSync<T>(site: Site, parent: Open | undefined, work: () => T, data?: Recording): T {
  const before = current;
  const call = new SyncCall(newId(), parent);
  if (site.root) {
    processorTime();
  }
  put(START | site.flags, site.id, call.id, parent ? parent.id : 0, now());
  setCurrent(call);
  let result: T;
  try {
    const values = data?.before(call.id);
    result = work();
    data?.after(call.id, values, result);
  } catch (error) {
    finishSync(site, call, before, CANCELLED);
    throw error;
  }
  finishSync(site, call, before, END);
  return result;
}

function finishSync(site: Site, call: SyncCall, before: Open | undefined, head: number): void {
  if (site.root) {
    processorTime();
  }
  setCurrent(before);
  call.hasEnded = true;
  put(head, 0, call.id, 0, now());
}

/**
 * Runs `work` as a call of `site` that may give back a promise.
 *
 * Whether a function without the word `async` does that shows only at its end. The first
 * call therefore begins like a synchronous one, and its events are changed when it was not.
 */
function measureAny(site: Site, parent: Open | undefined, work: () => unknown, data?: Recording) {
  hook();
  const isKnown = site.kind === Kind.Async;
  const before = current;
  const call = new AsyncCall(newId(), parent);
  if (site.root) {
    processorTime();
  }
  const at = now();
  const place = isKnown ? undefined : record.mark();
  const flags = START | site.flags;
  if (isKnown && parent) {
    // Its caller goes on when it waits, so from the start it is work of its own.
    connect(call, parent);
    attachHere(call, at);
  }
  put(isKnown ? flags | ASYNC : flags, site.id, call.id, parent ? parent.id : 0, at);
  if (isKnown) {
    put(RESUME, 0, call.id, 0, at);
  } else {
    put(wire.KIND_OVERHEAD, 0, call.id, 0, at);
    call.owner = undefined;
  }
  call.steps = 1;
  setCurrent(call);
  const values = data?.before(call.id);
  let result: unknown;
  try {
    result = storage.run(call, () => {
      const found = work();
      if (!(found instanceof Promise)) {
        site.kind ||= Kind.Sync;
        return found;
      }
      site.kind = Kind.Async;
      if (place) {
        if (!record.amend(place, 0, flags | ASYNC) || !record.amend(place, 1, RESUME)) {
          return found;
        }
        call.owner = call;
      }
      return follow(call, found, (isCancelled, at, value) => {
        if (!isCancelled) {
          data?.after(call.id, values, value);
        }
        end(call, site.root, isCancelled, at);
      });
    });
  } catch (error) {
    stop(site, call, before, true);
    throw error;
  }
  if (call.owner && result instanceof Promise) {
    suspend(call, before);
    if (parent && !call.spawn && !call.isSettled) {
      connect(call, parent);
    }
  } else {
    stop(site, call, before, false);
  }
  return result;
}

/** Ends a call that has returned without a promise. */
function stop(site: Site, call: AsyncCall, before: Open | undefined, isCancelled: boolean): void {
  if (call.owner) {
    call.isSettled = true;
    suspend(call, before);
    disconnect(call, call.stoppedAt);
  } else {
    setCurrent(before);
  }
  end(call, site.root, isCancelled);
}

/** Measures `work` as a call of `site`, which must be ready. */
export function measure<T>(site: Site, work: () => T, data?: Recording): T {
  const parent = openCall();
  if (current === undefined && parent?.owner) {
    return visit(parent as AsyncCall, () => measureIn(site, parent, work, data));
  }
  return measureIn(site, parent, work, data);
}

function measureIn<T>(site: Site, parent: Open | undefined, work: () => T, data?: Recording): T {
  return site.kind === Kind.Sync
    ? measureSync(site, parent, work, data)
    : (measureAny(site, parent, work, data) as T);
}

/** The usual function without options: nothing here is more than the events need. */
function plain(site: Site, fn: AnyFunction): AnyFunction {
  return function (this: unknown, ...args: unknown[]) {
    if (new.target) {
      return Reflect.construct(fn, args, new.target);
    }
    if (!record.isCollecting || site.id < 0) {
      site.name ||= methodName(this, fn);
      if (!isReady(site)) {
        return fn.apply(this, args);
      }
    }
    const parent = current;
    if (site.kind !== Kind.Sync || parent === undefined || site.root) {
      return measure(site, () => fn.apply(this, args));
    }
    const call = new SyncCall(newId(), parent);
    put(START, site.id, call.id, parent.id, now());
    setCurrent(call);
    let result: unknown;
    try {
      result = fn.apply(this, args);
    } catch (error) {
      setCurrent(parent);
      call.hasEnded = true;
      put(CANCELLED, 0, call.id, 0, now());
      throw error;
    }
    setCurrent(parent);
    call.hasEnded = true;
    put(END, 0, call.id, 0, now());
    if (result instanceof Promise) {
      site.kind = Kind.Async;
    }
    return result;
  };
}

/** A function that tells about its input, its data, or its arguments. */
function recorded(site: Site, fn: AnyFunction, recorder: Recorder): AnyFunction {
  return function (this: unknown, ...args: unknown[]) {
    site.name ||= methodName(this, fn);
    if (!isReady(site)) {
      return fn.apply(this, args);
    }
    return measure(site, () => fn.apply(this, args), {
      before: (id) => recorder.before(id, this, args),
      after: (id, values, result) => recorder.after(id, this, args, result),
    });
  };
}

type Step = "next" | "return" | "throw";

/** A generator function. Its call begins with the first `next`, like the function itself. */
function generator(site: Site, fn: AnyFunction): AnyFunction {
  return function (this: unknown, ...args: unknown[]) {
    const inner = fn.apply(this, args) as Generator;
    site.name ||= methodName(this, fn);
    let call: AsyncCall | undefined;
    const run = (method: Step, value: unknown): IteratorResult<unknown> => {
      if (!call && (method !== "next" || !isReady(site))) {
        return inner[method](value);
      }
      if (call?.hasEnded) {
        return inner[method](value);
      }
      const before = current;
      call ??= startSteps(site);
      resume(call);
      let hasEnded = true;
      let isCancelled = true;
      try {
        const result = inner[method](value);
        hasEnded = result.done ?? false;
        isCancelled = false;
        return result;
      } finally {
        call.isSettled = hasEnded;
        suspend(call, before);
        if (hasEnded) {
          end(call, site.root, isCancelled);
          forgive(call.steps);
        }
      }
    };
    return derived(inner, run);
  };
}

function asyncGenerator(site: Site, fn: AnyFunction): AnyFunction {
  return function (this: unknown, ...args: unknown[]) {
    const inner = fn.apply(this, args) as AsyncGenerator;
    site.name ||= methodName(this, fn);
    let call: AsyncCall | undefined;
    const run = (method: Step, value: unknown): Promise<IteratorResult<unknown>> => {
      if ((!call && (method !== "next" || !isReady(site))) || call?.hasEnded) {
        return inner[method](value);
      }
      hook();
      const before = current;
      call ??= startSteps(site);
      const open = call;
      open.isSettled = false;
      open.settledAt = 0;
      resume(open);
      let isDone = false;
      const promise = storage.run(open, () => {
        const result = inner[method](value).then((step) => {
          isDone = step.done ?? false;
          return step;
        });
        return follow(open, result, (isCancelled, at) => {
          if ((isCancelled || isDone) && !open.hasEnded) {
            end(open, site.root, isCancelled, at);
          }
        });
      });
      suspend(open, before);
      const waiting = openCall();
      if (waiting) {
        connect(open, waiting);
      }
      return promise as Promise<IteratorResult<unknown>>;
    };
    return derived(inner, run);
  };
}

function startSteps(site: Site): AsyncCall {
  const parent = openCall();
  const call = new AsyncCall(newId(), parent);
  if (site.root) {
    processorTime();
  }
  put(START | ASYNC | site.flags, site.id, call.id, parent?.id ?? 0, now());
  return call;
}

/** An iterator like `inner`, with its class and its helpers, whose steps are measured. */
function derived(inner: object, run: (method: Step, value: unknown) => unknown): object {
  const steps = Object.create(Object.getPrototypeOf(inner) as object) as Record<Step, unknown>;
  for (const method of ["next", "return", "throw"] as const) {
    const step = (value: unknown) => run(method, value);
    Object.defineProperty(steps, method, { value: step, writable: true, configurable: true });
  }
  return steps;
}

/** `Class.method`, once an object of the class is known. */
function methodName(self: unknown, fn: AnyFunction): string {
  const name = fn.name.replace(/^get /, "") || "anonymous";
  if (typeof self === "function") {
    return `${self.name}.${name}`;
  }
  let owner = self as object | null | undefined;
  try {
    while (owner && typeof owner === "object") {
      const { constructor } = owner;
      if (Object.hasOwn(owner, "constructor") && constructor.name && Object.hasOwn(owner, name)) {
        return `${constructor.name}.${name}`;
      }
      owner = Object.getPrototypeOf(owner) as object | null;
    }
  } catch {
    // A proxy, or a getter that throws.
  }
  const type = (self as object | undefined)?.constructor?.name;
  return type && type !== "Object" ? `${type}.${name}` : name;
}

const KINDS: Record<string, (site: Site, fn: AnyFunction) => AnyFunction> = {
  GeneratorFunction: generator,
  AsyncGeneratorFunction: asyncGenerator,
};

const typeOf = (fn: AnyFunction) =>
  (fn as { [Symbol.toStringTag]?: string })[Symbol.toStringTag] ?? "Function";

/** The traced version of a function that is made again and again, such as a closure. */
export function wrapAt(site: Site, fn: AnyFunction): AnyFunction {
  const type = typeOf(fn);
  if (type === "AsyncFunction") {
    site.kind = Kind.Async;
  }
  const traced = (KINDS[type] ?? plain)(site, fn);
  copyProperties(fn, traced);
  return traced;
}

/** Name, number of parameters, prototype, and what the program has added. */
function copyProperties(fn: AnyFunction, traced: AnyFunction): void {
  for (const key of Reflect.ownKeys(fn)) {
    if (key === "prototype") {
      traced.prototype = fn.prototype;
    } else if (key !== "arguments" && key !== "caller") {
      Object.defineProperty(traced, key, Object.getOwnPropertyDescriptor(fn, key) as object);
    }
  }
}

/** Makes the traced version of `fn`. An empty name is found at the first call. */
export function wrap<F extends AnyFunction>(
  fn: F,
  options: TraceOptions<F>,
  place: Place,
  name: string,
): F {
  const site = new Site(options.name ?? name, place, options);
  const type = typeOf(fn);
  const { size, memoProbe, flow, track } = options;
  let traced: AnyFunction;
  if (size || memoProbe || flow || track?.length) {
    if (type !== "Function" && (size || memoProbe || track?.length || type !== "AsyncFunction")) {
      throw new TypeError(
        `${options.name ?? fn.name}: size, memoProbe, and track need a function that returns ` +
          "without stopping; use them on the synchronous functions it calls",
      );
    }
    site.kind = type === "AsyncFunction" ? Kind.Async : Kind.Sync;
    traced = recorded(site, fn, new Recorder(fn, options));
  } else {
    site.kind = type === "AsyncFunction" ? Kind.Async : Kind.Unknown;
    traced = (KINDS[type] ?? plain)(site, fn);
  }
  copyProperties(fn, traced);
  return traced as F;
}

function check(fn: unknown, by: string): asserts fn is AnyFunction {
  if (typeof fn !== "function") {
    throw new TypeError(`${by} needs a function, not ${fn === null ? "null" : typeof fn}`);
  }
  if (/^class\b/.test(Function.prototype.toString.call(fn))) {
    throw new TypeError(`${by} measures functions; use traceClass for the methods of a class`);
  }
}

/**
 * Measures every call of a function. The result has the type of the function.
 *
 *     const parse = trace(function parse(text: string) { ... });
 *     const load = trace({ root: true }, async (path: string) => { ... });
 */
export function trace<F extends AnyFunction>(fn: F): F;
export function trace<F extends AnyFunction>(options: TraceOptions<NoInfer<F>>, fn: F): F;
export function trace(first: TraceOptions | AnyFunction, second?: AnyFunction): AnyFunction {
  const fn = typeof first === "function" ? first : second;
  check(fn, "trace");
  const options = typeof first === "function" ? {} : first;
  const place = callerOf(trace);
  return wrap(fn, options, place, fn.name || `anonymous:${place.line}`);
}

type Method = ClassMethodDecoratorContext | ClassGetterDecoratorContext;
type Field = ClassFieldDecoratorContext;

type Decorator<F extends AnyFunction> = {
  (method: F, context: ClassMethodDecoratorContext): F;
  <T>(getter: () => T, context: ClassGetterDecoratorContext): () => T;
  (field: undefined, context: ClassFieldDecoratorContext): (value: F) => F;
};

/** `trace` for a method, getter, or field with a function, as a standard decorator. */
export function traced<F extends AnyFunction>(method: F, context: Method): F;
export function traced<F extends AnyFunction = AnyFunction>(
  options?: TraceOptions<F>,
): Decorator<F>;
export function traced(first?: unknown, context?: Method | Field): unknown {
  const place = callerOf(traced);
  const decorate = (options: TraceOptions) => (value: unknown, context: Method | Field) => {
    if (context.kind === "field") {
      return function (this: object, fn: unknown) {
        check(fn, "traced");
        const owner = typeof this === "function" ? (this as { name: string }) : this.constructor;
        return wrap(fn, options, place, `${owner.name}.${String(context.name)}`);
      };
    }
    if (typeof context !== "object" || !["method", "getter"].includes(context.kind)) {
      throw new TypeError("traced is a standard decorator; turn off experimentalDecorators");
    }
    check(value, "traced");
    return wrap(value, options, place, "");
  };
  if (context !== undefined || typeof first === "function") {
    return decorate({})(first, context as Method);
  }
  return decorate((first as TraceOptions | undefined) ?? {});
}

/** Measures the methods that a class defines itself. Also works as a decorator. */
export function traceClass<C extends abstract new (...args: never[]) => unknown>(
  cls: C,
  _context?: ClassDecoratorContext,
): C {
  const place = callerOf(traceClass);
  for (const owner of [cls.prototype as object, cls]) {
    for (const key of Object.getOwnPropertyNames(owner)) {
      const property = Object.getOwnPropertyDescriptor(owner, key);
      const value: unknown = property?.value;
      if (key === "constructor" || typeof value !== "function" || !property?.configurable) {
        continue;
      }
      if (!/^class\b/.test(Function.prototype.toString.call(value))) {
        const name = `${cls.name}.${key}`;
        const traced = wrap(value as AnyFunction, {}, place, name);
        Object.defineProperty(owner, key, { ...property, value: traced });
      }
    }
  }
  return cls;
}

const blocks = new Map<string, Site>();

/** One name is one place: to look at the stack every time would cost more than the call. */
function blockSite(name: string, options: SpanOptions, inside: typeof span): Site {
  const key = options.root ? `root ${name}` : name;
  let site = blocks.get(key);
  if (!site) {
    site = new Site(name, callerOf(inside), options);
    if (blocks.size < 1 << 16) {
      blocks.set(key, site);
    }
  }
  return site;
}

/** An open block. `using` closes it, or `end()`. */
export class Span implements Disposable {
  readonly #site: Site | undefined;
  readonly #call: Open | undefined;
  readonly #outer: AsyncCall | undefined;

  constructor(site: Site) {
    if (!isReady(site)) {
      return;
    }
    this.#site = site;
    const parent = openCall();
    if (site.root) {
      processorTime();
    }
    const at = now();
    if (current && !current.owner) {
      const call = new SyncCall(newId(), parent);
      this.#call = call;
      put(START | site.flags, site.id, call.id, parent?.id ?? 0, at);
      setCurrent(call);
      return;
    }
    // It may stay open while the function around it waits, and stops and goes on with it.
    hook();
    const call = new AsyncCall(newId(), parent);
    this.#call = call;
    if (current) {
      call.owner = current.owner;
    }
    this.#outer = storage.getStore();
    put(START | ASYNC | site.flags, site.id, call.id, parent?.id ?? 0, at);
    put(RESUME, 0, call.id, 0, at);
    setCurrent(call);
    storage.enterWith(call);
  }

  end(): void {
    this.#end(false);
  }

  [Symbol.dispose](): void {
    this.#end(false);
  }

  #end(isCancelled: boolean): void {
    const call = this.#call;
    if (!call || !this.#site || call.hasEnded) {
      return;
    }
    if (call instanceof SyncCall) {
      finishSync(this.#site, call, current === call ? call.parent : current, END);
      return;
    }
    const isOwn = call.owner === call;
    if (current === call) {
      put(wire.KIND_SUSPEND, 0, call.id, 0, now());
      setCurrent(isOwn ? undefined : call.parent);
    }
    storage.enterWith(this.#outer);
    end(call, this.#site.root, isCancelled);
  }
}

/**
 * Measures a block.
 *
 *     using _ = span("parse");        // until the end of the block
 *     span("parse", () => parse());   // this call, also of an async function
 *
 * All blocks of one name count as one place, where the first of them is. Use the form with
 * `using` inside of traced functions. Elsewhere in an asynchronous function, code that runs
 * while it waits could count as part of the block.
 */
export function span(name: string, options?: SpanOptions): Span;
export function span<T>(name: string, work: () => T): T;
export function span<T>(name: string, options: SpanOptions, work: () => T): T;
export function span(name: string, second?: SpanOptions | (() => unknown), third?: () => unknown) {
  const [options, work] = typeof second === "function" ? [{}, second] : [second ?? {}, third];
  if (!record.isCollecting && !record.begin()) {
    return work ? work() : new Span(new Site(name, { file: "", line: 0 }, options));
  }
  const site = blockSite(name, options, span as typeof span);
  if (!work) {
    return new Span(site);
  }
  return isReady(site) ? measure(site, work) : work();
}

/** Declares the size of the input of the innermost traced function. */
export function size(value: number): void {
  if (record.isCollecting && current) {
    put(wire.KIND_SIZE, 0, current.id, Math.max(0, Math.trunc(value) || 0), now());
  }
}

// The calibration.

const ROUNDS = 12;
const CALLS = 400;

/** The fastest round: an estimate that is too high would hide real work. */
function fastest(plain: () => void, traced: () => void): [number, number] {
  let inner = Number.POSITIVE_INFINITY;
  let pair = Number.POSITIVE_INFINITY;
  for (let round = 0; round < ROUNDS; round++) {
    let start = now();
    plain();
    const expected = now() - start;
    record.takeTimes();
    start = now();
    traced();
    const total = now() - start;
    // The times come in pairs: something starts, and it stops.
    const times = record.takeTimes().slice(0, CALLS * 2);
    let inside = 0;
    for (let at = 0; at < times.length; at += 2) {
      inside += (times[at + 1] as number) - (times[at] as number);
    }
    inner = Math.min(inner, Math.max(0, inside - expected) / CALLS);
    pair = Math.min(pair, Math.max(0, total - expected) / CALLS);
  }
  return [Math.trunc(inner), Math.trunc(Math.max(0, pair - inner))];
}

/** Nanoseconds that tracing adds inside of a call, and to whoever calls it. */
function calibrate(): [number, number] {
  const place = { file: "", line: 0 };
  const name = "spanscope.calibrate";
  const empty = () => {};
  const traced = wrap(empty, {}, place, name);
  const outer = wrap((work: () => [number, number]) => work(), {}, place, name);
  const steps = function* () {
    // One more than counted, because the first and the last step do more.
    for (let step = 0; step <= CALLS; step++) {
      yield;
    }
  };
  const tracedSteps = wrap(steps, {}, place, name);
  const repeat = (fn: () => void) => () => {
    for (let call = 0; call < CALLS; call++) {
      fn();
    }
  };
  const drain = (generator: () => Generator) => () => {
    const found = generator();
    found.next();
    record.takeTimes();
    for (const _ of found) {
      // Only the steps count.
    }
  };
  return record.apart(() => {
    traced();
    outer(() => [0, 0]);
    return outer(() => {
      setStepCost(...fastest(drain(steps), drain(tracedSteps)));
      return fastest(repeat(empty), repeat(traced));
    });
  });
}

if (!isFake) {
  record.setCalibration(calibrate);
}
