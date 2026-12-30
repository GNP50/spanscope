import { once } from "node:events";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
import { attach, join, propagate, trace } from "spanscope-javascript";

const download = trace(function download(page: number) {
  return page * 2;
});

const run = trace({ root: true }, async function run() {
  const context = propagate(); // plain data, to send to the workers
  const workers = [1, 2, 3].map(
    (page) => new Worker(new URL(import.meta.url), { workerData: { context, page } }),
  );
  const answers = await Promise.all(workers.map((worker) => once(worker, "message")));
  join(context); // it has waited for all of them
  return answers;
});

if (isMainThread) {
  await run();
} else {
  const { context, page } = workerData;
  parentPort?.postMessage(attach(context, () => download(page)));
}
