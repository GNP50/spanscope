/** Connects work in other threads with the call that started it. */

import { AsyncCall, current, follow, hook, openCall, resume, storage, suspend } from "./call.js";
import { now } from "./clock.js";
import { begin, deliver, isCollecting, newId, put } from "./record.js";
import * as wire from "./wire.js";

/**
 * The call that was open in `propagate()`. Plain data: send it to a worker in `workerData`
 * or with `postMessage`.
 */
export interface Context {
  readonly parent: number;
  readonly spawn: number;
}

/**
 * Remembers the open call for work that a worker does.
 *
 *     const context = propagate();
 *     worker.postMessage({ rows, context });
 *     const [answer] = await once(worker, "message");
 *     join(context);
 *
 * and in the worker `attach(context, () => parse(rows))`. Work in the same thread, such as
 * promises and timers, is followed without this.
 */
export function propagate(): Context {
  const parent = isCollecting ? openCall() : undefined;
  if (!parent) {
    return { parent: 0, spawn: 0 };
  }
  const spawn = newId();
  put(wire.KIND_SPAWN, 0, spawn, parent.id, now());
  // The start of the work must be known before the work itself.
  deliver();
  return { parent: parent.id, spawn };
}

/** Runs `work`, also an asynchronous function, as part of the call of `context`. */
export function attach<T>(context: Context, work: () => T): T {
  if (!context.spawn || !(isCollecting || begin())) {
    return work();
  }
  const before = current;
  const call = new AsyncCall(context.parent, undefined);
  call.isRemote = true;
  call.spawn = context.spawn;
  call.attachment = newId();
  const done = () => {
    call.hasEnded = true;
    // Whoever waits for this work goes on after it: the engine must know first.
    deliver();
  };
  hook();
  resume(call);
  let isWaiting = false;
  try {
    return storage.run(call, () => {
      const result = work();
      isWaiting = result instanceof Promise;
      return isWaiting ? (follow(call, result as Promise<unknown>, done) as T) : result;
    });
  } finally {
    call.isSettled ||= !isWaiting;
    suspend(call, before);
    if (!isWaiting) {
      done();
    }
  }
}

/** Declares that the open call has waited for all the work of `context`. */
export function join(context: Context): void {
  if (context.spawn && isCollecting) {
    put(wire.KIND_JOIN, 0, context.spawn, context.parent, now());
    put(wire.KIND_RELEASE, 0, context.spawn, 0, now());
  }
}
