/**
 * Find out which functions make a program slow, and why.
 *
 *     import { trace } from "spanscope-javascript";
 *
 *     const run = trace({ root: true }, function run() { ... });
 *
 * The profile, `spanscope.json`, is written when the program ends, and
 * `npx spanscope report spanscope.json --open` shows it. Everything else is in the
 * documentation of the functions below.
 *
 * @module
 */

import { openCall } from "./call.js";
import * as record from "./record.js";
import * as wire from "./wire.js";

export { attach, type Context, join, propagate } from "./context.js";
export type { Flow, Probe } from "./data.js";
export { memo, memoClear, type MemoOptions, type MemoStats, memoStats, VerifyError } from "./memo.js";
export { flush, type Settings, Unavailable } from "./record.js";
export {
  size,
  type Span,
  span,
  type SpanOptions,
  trace,
  traceClass,
  traced,
  type TraceOptions,
} from "./trace.js";
export { tracked, type TrackedOptions } from "./values.js";
export { VERSION as version } from "./version.js";

/**
 * Sets what is recorded and where it goes. Only needed for other than the defaults.
 *
 * Call it once, before the first traced call. What is left out comes from environment
 * variables such as `SPANSCOPE_OUTPUT`, then from the defaults. Throws `Unavailable` when
 * nothing can be collected here, and `TypeError` for settings that are not valid.
 */
export function init(settings: record.Settings = {}): void {
  if (!record.isEnabled) {
    return;
  }
  if (record.isCollecting) {
    throw new TypeError("spanscope already collects: call init before the first traced call");
  }
  record.start(settings);
}

/** Sets a number of the open runs, for example how many rows were read. */
export function metric(name: string, value: number): void {
  const call = record.isCollecting ? openCall() : undefined;
  const id = call && record.nameId(name);
  if (id !== undefined) {
    record.putNumber(wire.KIND_METRIC, id, (call as { id: number }).id, value);
  }
}

/** Sets a text of the open runs, for example where the rows came from. */
export function attribute(name: string, value: unknown): void {
  const call = record.isCollecting ? openCall() : undefined;
  const id = call && record.nameId(name);
  if (id !== undefined) {
    record.putText(wire.KIND_ATTRIBUTE, id, (call as { id: number }).id, String(value));
  }
}

/** Says how the open runs ended, to compare runs that ended alike. */
export function outcome(value: unknown): void {
  const call = record.isCollecting ? openCall() : undefined;
  if (call) {
    record.putText(wire.KIND_OUTCOME, 0, call.id, String(value));
  }
}

/**
 * Writes the report of a profile, like `spanscope report`, and returns its output. Throws
 * when that fails.
 */
export function report(profile: string, ...options: string[]): string {
  const { success, output, errors } = record.engine().report([profile, ...options]);
  if (!success) {
    throw new Error(errors.trim());
  }
  return output;
}
