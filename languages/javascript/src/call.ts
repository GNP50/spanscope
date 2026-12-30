/**
 * The open calls, and which of them runs now.
 *
 * A synchronous call only sets `current`. An asynchronous one is also in an
 * `AsyncLocalStorage`, which brings it back after an `await`. Node tells through the promise
 * hooks when that happens, so the time in which an asynchronous function computes is as
 * exact as that of a synchronous one.
 */

import { AsyncLocalStorage } from "node:async_hooks";
import { inspect } from "node:util";
import * as v8 from "node:v8";
import { isFake, now } from "./clock.js";
import * as record from "./record.js";
import { newId, put } from "./record.js";
import * as wire from "./wire.js";

export const END = wire.KIND_END;
export const CANCELLED = wire.KIND_END | (wire.FLAG_CANCELLED << 8);
export const ROOT = wire.FLAG_ROOT << 8;
const ASYNC = wire.FLAG_ASYNC << 8;
const LAST = wire.FLAG_LAST << 8;
const RESUME = wire.KIND_RESUME;
const SUSPEND = wire.KIND_SUSPEND;
const ATTACH = wire.KIND_ATTACH | ASYNC;
const DETACH = wire.KIND_DETACH | ASYNC;
const OVERHEAD = wire.KIND_OVERHEAD;

/** A synchronous call. */
export class SyncCall {
  readonly owner = undefined;
  hasEnded = false;
  constructor(
    readonly id: number,
    readonly parent: Open | undefined,
  ) {}
}

/** A call that can stop and go on. */
export class AsyncCall {
  /**
   * The asynchronous function that this belongs to: itself, or for a block the one around
   * it. None while nobody knows whether the function is asynchronous.
   */
  owner: AsyncCall | undefined = this;
  hasEnded = false;
  /** Runs for a call of another thread, whose number this has. */
  isRemote = false;
  /** Connects the steps after the first one with the call that waits for them. */
  spawn = 0;
  attachment = 0;
  /** Whether the end of the attachment is written. A promise can settle between two steps. */
  isDetached = false;
  /** Whether the promise of the call is settled, and since when. */
  isSettled = false;
  settledAt = 0;
  /** Called when the promise is settled, if its own `then` cannot be used. */
  onSettled: (() => void) | undefined;
  /** When the last step stopped. */
  stoppedAt = 0;
  steps = 0;
  /** Spawns that ended while this call waited. */
  ended: number[] = [];

  constructor(
    readonly id: number,
    readonly parent: Open | undefined,
  ) {}
}

export type Open = AsyncCall | SyncCall;

/** What runs now: the innermost open call of the code on the stack. */
export let current: Open | undefined;
export function setCurrent(call: Open | undefined): void {
  current = call;
}

export const storage = new AsyncLocalStorage<AsyncCall | undefined>();

/** The run that everything belongs to when the program does not say what its runs are. */
let program: AsyncCall | undefined;

/** Starts that run. The result ends it. */
export function startProgram(site: number): () => void {
  const run = new AsyncCall(newId(), undefined);
  run.owner = undefined;
  processorTime();
  put(wire.KIND_START | ROOT | ASYNC | (wire.FLAG_DETACHED << 8), site, run.id, 0, now());
  program = run;
  return () => {
    program = undefined;
    end(run, true, false);
  };
}

/** The innermost open call, also in the callback of a timer or an event. */
export function openCall(): Open | undefined {
  let call: Open | undefined = current ?? storage.getStore();
  while (call?.hasEnded) {
    call = call.parent;
  }
  return call ?? program;
}

record.setOnDelivery((time) => put(OVERHEAD, 0, current?.id ?? 0, time, now()));

/** Nanoseconds that measuring one step adds inside of a call, and to who asks for it. */
let stepCost = 0;
let stepCostOutside = 0;
/** Set by the calibration. The engine knows only the cost of whole calls. */
export function setStepCost(inside: number, outside: number): void {
  stepCost = inside;
  stepCostOutside = outside;
}

/** Leaves the cost of the steps out of the call that asked for them, such as a loop. */
export function forgive(steps: number): void {
  if (stepCostOutside && current) {
    put(OVERHEAD, 0, current.id, steps * stepCostOutside, now());
  }
}

/** Tells how busy the process is while a run is open. */
export function processorTime(): void {
  if (!isFake) {
    const { user, system } = process.cpuUsage();
    put(wire.KIND_PROCESSOR, 0, 0, (user + system) * 1000, now());
  }
}

/** `call` and the blocks around it run from here on. */
export function resume(call: AsyncCall): void {
  const owner = call.owner as AsyncCall;
  const at = now();
  if (owner.attachment) {
    put(ATTACH, 0, owner.attachment, owner.spawn, at);
  }
  resumeInside(call, owner, at);
  owner.steps++;
  current = call;
}

function resumeInside(call: AsyncCall, owner: AsyncCall, at: number): void {
  if (call !== owner) {
    resumeInside(call.parent as AsyncCall, owner, at);
  }
  if (!call.isRemote) {
    put(RESUME, 0, call.id, 0, at);
  }
}

/** The step of `owner` ends, and `before` goes on. */
export function suspend(owner: AsyncCall, before: Open | undefined): void {
  const at = now();
  for (let call = current; call !== owner && call?.owner === owner; ) {
    put(SUSPEND, 0, call.id, 0, at);
    call = call.parent as AsyncCall;
  }
  if (!owner.isRemote) {
    if (owner.isSettled && stepCost) {
      put(OVERHEAD, 0, owner.id, owner.steps * stepCost, at);
    }
    put(SUSPEND, 0, owner.id, 0, at);
  }
  if (owner.attachment) {
    owner.isDetached = owner.isSettled;
    put(owner.isSettled ? DETACH | LAST : DETACH, 0, owner.attachment, 0, at);
  }
  owner.stoppedAt = at;
  current = before;
}

/** The call has waited for work that is ready, and goes on because of it. */
function join(owner: AsyncCall): void {
  const at = now();
  for (const spawn of owner.ended) {
    put(wire.KIND_JOIN, 0, spawn, owner.id, at);
    put(wire.KIND_RELEASE, 0, spawn, 0, at);
  }
}

/** From here on the steps of `call` are work that its parent has started. */
export function connect(call: AsyncCall, parent: Open): void {
  call.attachment = newId();
  call.isDetached = false;
  if (parent.owner?.isRemote) {
    // Another thread has started it, and waits for it.
    call.spawn = parent.owner.spawn;
    return;
  }
  call.spawn = newId();
  put(wire.KIND_SPAWN, 0, call.spawn, parent.id, now());
}

/** The work of `call` runs from here on. */
export function attachHere(call: AsyncCall, at: number): void {
  put(ATTACH, 0, call.attachment, call.spawn, at);
}

/** The work that `connect` started is done. */
export function disconnect(call: AsyncCall, at: number): void {
  if (!call.spawn) {
    return;
  }
  if (!call.isDetached) {
    attachHere(call, at);
    put(DETACH | LAST, 0, call.attachment, 0, at);
  }
  if (call.isRemote || call.parent?.owner?.isRemote) {
    // The other thread says when it has waited.
    return;
  }
  let waiting = call.parent;
  while (waiting && !waiting.owner) {
    waiting = waiting.parent;
  }
  const owner = waiting?.owner;
  if (owner && !owner.hasEnded) {
    owner.ended.push(call.spawn);
  } else {
    put(wire.KIND_RELEASE, 0, call.spawn, 0, at);
  }
  call.spawn = call.attachment = 0;
}

// The hooks. `CALL` is on the promises that asynchronous functions return.

const CALL = Symbol("spanscope");
type Marked = Promise<unknown> & { [CALL]?: AsyncCall };

/**
 * The context in which a promise goes on. Node 22 installs it in a hook of its own, which may
 * run after ours, and until then keeps it in the promise.
 */
const STORE = (storage as { kResourceStore?: symbol }).kResourceStore;
const storeOf: (promise: Promise<unknown>) => AsyncCall | undefined =
  STORE === undefined
    ? () => storage.getStore()
    : (promise) => (promise as unknown as Record<symbol, AsyncCall | undefined>)[STORE];

let lastSettled: unknown;
/** The step that runs now because of a promise, and where its events are. */
let step: AsyncCall | undefined;
let stepStart = record.mark();
let stepBegun = stepStart;
let stepAt = 0;
/** Shorter steps without an event are parts of `await` and `Promise.all`, not of a function. */
const SHORTEST = isFake ? 0 : 300;
let isHooked = false;

/** Follows promises from now on. Programs without asynchronous calls do not pay for it. */
export function hook(): void {
  if (isHooked || !record.isCollecting) {
    return;
  }
  isHooked = true;
  v8.promiseHooks.createHook({
    before(promise) {
      const call = storeOf(promise);
      if (call === undefined || current !== undefined || !record.isCollecting) {
        return;
      }
      const open = running(call);
      if (!open) {
        return;
      }
      step = open.owner as AsyncCall;
      stepStart = record.mark();
      resume(open);
      if (step.ended.length) {
        join(step);
      }
      stepBegun = record.mark();
      stepAt = now();
    },
    after() {
      if (step) {
        endStep(step, now() - stepAt <= SHORTEST);
      }
    },
    settled(promise) {
      const call = (promise as Marked)[CALL];
      if (call) {
        call.isSettled = true;
        call.settledAt = now();
        if (call.onSettled) {
          queueMicrotask(call.onSettled);
          call.onSettled = undefined;
        }
      }
      lastSettled = promise;
    },
  });
}

/** The innermost block or function of `call` that is still open. */
function running(call: AsyncCall): AsyncCall | undefined {
  const { owner } = call;
  if (!owner || owner.hasEnded) {
    return undefined;
  }
  let open = call;
  while (open.hasEnded) {
    open = open.parent as AsyncCall;
  }
  return open;
}

/**
 * Runs `work` from the callback of a timer or an event as a step of the call that started
 * the timer. Without that, nothing would explain why it runs.
 */
export function visit<T>(call: AsyncCall, work: () => T): T {
  resume(call);
  try {
    return work();
  } finally {
    suspend(call.owner as AsyncCall, undefined);
  }
}

/** Ends the step of a promise, or forgets it if nothing has happened in it. */
function endStep(owner: AsyncCall, isShort: boolean): void {
  step = undefined;
  if (isShort && !owner.isSettled && record.isAt(stepBegun) && record.rewind(stepStart)) {
    owner.steps--;
    current = undefined;
    return;
  }
  owner.ended.length = 0;
  suspend(owner, undefined);
}

/** The step in which a promise tells that it is settled is not one of the program. */
function forgetStep(call: AsyncCall): void {
  if (step === call) {
    const { isSettled } = call;
    call.isSettled = false;
    endStep(call, true);
    call.isSettled = isSettled;
  }
}

function settledAt(call: AsyncCall): number {
  return call.isSettled ? Math.max(call.settledAt, call.stoppedAt) : now();
}

export function end(call: AsyncCall, isRoot: boolean, isCancelled: boolean, at = now()): void {
  if (isRoot) {
    processorTime();
  }
  for (const spawn of call.ended) {
    put(wire.KIND_RELEASE, 0, spawn, 0, at);
  }
  call.hasEnded = true;
  put(isCancelled ? CANCELLED : END, 0, call.id, 0, at);
}

const isPlain = (value: unknown): value is Promise<unknown> =>
  value instanceof Promise &&
  Object.getPrototypeOf(value) === Promise.prototype &&
  Object.keys(value).length === 0;

/**
 * Waits for a promise on behalf of `call` and passes its result on.
 *
 * Must be called inside `storage.run(call)`. A promise with a class or properties of its
 * own comes back unchanged. Then nobody can see whether it fails.
 */
export function follow(
  call: AsyncCall,
  promise: Promise<unknown>,
  done: (isCancelled: boolean, at: number, value?: unknown) => void,
): Promise<unknown> {
  (promise as Marked)[CALL] = call;
  if (promise === lastSettled) {
    call.isSettled = true;
    call.settledAt = now();
  }
  lastSettled = undefined;
  const settle = (isCancelled: boolean, value?: unknown) => {
    forgetStep(call);
    const at = settledAt(call);
    disconnect(call, at);
    done(isCancelled, at, value);
  };
  if (!isPlain(promise)) {
    // Its `then` would hide from Node that nobody handles an error.
    const state = inspect(promise, { depth: 0, customInspect: false });
    if (state.includes("<pending>")) {
      call.onSettled = () => settle(false);
    } else {
      queueMicrotask(() => settle(state.includes("<rejected>")));
    }
    return promise;
  }
  return promise.then(
    (value) => {
      settle(false, value);
      return value;
    },
    (error: unknown) => {
      settle(true);
      throw error;
    },
  );
}
