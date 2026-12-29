import { setTimeout as sleep } from "node:timers/promises";
import { trace } from "spanscope-javascript";

// Its active time leaves out the time it waits.
const download = trace(async function download(page: number) {
  await sleep(10);
  return page;
});

const run = trace({ root: true }, async function run() {
  await Promise.all([download(1), download(2)]);
});

await run();
