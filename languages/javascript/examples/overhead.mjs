/**
 * Measures what a traced call costs, in nanoseconds more than the plain call.
 *
 *     node examples/overhead.mjs [rounds]
 */

import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { init, memo, span, trace } from "spanscope-javascript";

const CALLS = 20_000;
const rounds = Number(process.argv[2] ?? 9);
init({ output: join(mkdtempSync(join(tmpdir(), "spanscope-")), "profile.json"), autoFlush: false });

// Inside a run, where every call is recorded in full.
const run = trace({ root: true, name: "run" }, (work) => {
  const start = process.hrtime.bigint();
  for (let value = 0; value < CALLS; value++) {
    work(value);
  }
  return Number(process.hrtime.bigint() - start) / CALLS;
});

const runAsync = trace({ root: true, name: "run" }, async (work) => {
  const start = process.hrtime.bigint();
  for (let value = 0; value < CALLS; value++) {
    await work(value);
  }
  return Number(process.hrtime.bigint() - start) / CALLS;
});

// Each case has a function of its own, so that none shares its compiled code.
const body = () => (value) => value;
const waiting = () => async (value) => {
  await null;
  return value;
};
const cases = {
  "trace": [run, body(), trace({ name: "plain" }, body())],
  "span(name, work)": [run, body(), (value) => span("block", () => value)],
  "size": [run, body(), trace({ name: "size", size: () => 1 }, body())],
  "memoProbe": [run, body(), trace({ name: "probe", memoProbe: true }, body())],
  "flow": [run, body(), trace({ name: "flow", flow: true }, body())],
  "memo, a hit": [run, body(), memo({ name: "memo", key: () => 1 }, body())],
  "trace, one await": [runAsync, waiting(), trace({ name: "async" }, waiting())],
};

const results = Object.fromEntries(Object.keys(cases).map((name) => [name, []]));
for (let round = 0; round < rounds; round++) {
  for (const [name, [measure, plain, measured]] of Object.entries(cases)) {
    const before = await measure(plain);
    results[name].push((await measure(measured)) - before);
  }
}
console.log(`Node ${process.versions.node}, ${rounds} rounds of ${CALLS} calls, median (range)`);
for (const [name, found] of Object.entries(results)) {
  found.sort((a, b) => a - b);
  const [low, middle, high] = [0, found.length >> 1, found.length - 1].map((at) => found[at]);
  console.log(`${name.padEnd(18)} ${middle.toFixed(0).padStart(6)} ns (${low.toFixed(0)} to ${high.toFixed(0)})`);
}
