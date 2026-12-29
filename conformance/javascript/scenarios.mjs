/** The scenarios of `conformance/scenarios/`, written the usual way for JavaScript. */

import { once } from "node:events";
import { setImmediate as giveWay } from "node:timers/promises";
import { isMainThread, parentPort, Worker, workerData } from "node:worker_threads";
import * as spanscope from "../../languages/javascript/dist/index.js";
import { advance } from "../../languages/javascript/dist/testing.js";

const { trace } = spanscope;

function nested() {
  const run = trace({ root: true }, function run() {
    advance(100);
    for (let call = 0; call < 3; call++) {
      parse();
    }
    spanscope.span("report", () => advance(400));
    advance(7);
  });
  const parse = trace({ name: "parse", tags: ["text", "cpu"] }, () => {
    advance(200);
    token();
    token();
  });
  const token = trace({ name: "token" }, () => advance(50));
  run();
}

function recursion() {
  const run = trace({ root: true }, function run() {
    visit(40);
    visit(2);
  });
  const visit = trace({ name: "visit" }, (depth) => {
    advance(10);
    if (depth > 1) {
      visit(depth - 1);
    }
    advance(1);
  });
  run();
}

function errors() {
  const run = trace({ root: true }, function run(isCaught) {
    advance(10);
    try {
      outer();
    } catch (error) {
      if (!isCaught) {
        throw error;
      }
    }
    advance(10);
  });
  const outer = trace(function outer() {
    advance(20);
    inner();
    advance(1_000);
  });
  const inner = trace(function inner() {
    advance(30);
    throw new Error("expected");
  });
  run(true);
  try {
    run(false);
  } catch {}
}

function metrics() {
  const run = trace({ root: true }, function run(number) {
    spanscope.metric("rows", 10 * number);
    spanscope.metric("ratio", 0.5);
    spanscope.metric("invalid", Number.NaN);
    spanscope.attribute("source", "csv");
    spanscope.attribute("città", "Milano");
    inside();
    spanscope.outcome(number === 0 ? "empty" : "ok");
    advance(10);
  });
  const inside = trace(function inside() {
    advance(10);
    spanscope.metric("ratio", 0.75);
    spanscope.attribute("long", "x".repeat(5_000));
  });
  for (let number = 0; number < 3; number++) {
    run(number);
  }
}

function growth() {
  const run = trace({ root: true }, function run() {
    for (const size of [8, 16, 32, 64, 128, 256]) {
      for (let call = 0; call < 3; call++) {
        search(size);
      }
    }
  });
  const search = trace({ size: (size) => size }, function search(size) {
    advance(100 * size * size);
  });
  run();
}

function repeated() {
  const run = trace({ root: true }, function run() {
    for (let call = 0; call < 30; call++) {
      eta(1.5, call % 3);
    }
  });
  const eta = trace({ memoProbe: { result: true } }, function eta(length, rate) {
    advance(1_000);
    return length * rate;
  });
  run();
}

function inconsistent() {
  const run = trace({ root: true }, function run() {
    for (let call = 0; call < 20; call++) {
      nextId("order", call);
    }
  });
  const nextId = trace(
    { name: "next_id", memoProbe: { key: (kind) => kind, result: true } },
    (kind, counter) => {
      advance(1_000);
      return `${kind}-${counter}`;
    },
  );
  run();
}

const numbers = (start) => Array.from({ length: 8 }, (_, at) => start * 10 + at);

function parallel() {
  const run = trace({ root: true }, function run(order) {
    advance(10);
    combine(stock(order), rates(order));
    advance(10);
  });
  const stock = trace({ flow: true }, function stock(order) {
    advance(4_000);
    return order.map((value) => value + 1);
  });
  const rates = trace({ flow: true }, function rates(order) {
    advance(3_000);
    return order.map((value) => value * 2);
  });
  const combine = trace({ flow: true }, function combine(stock, rates) {
    advance(1_000);
    return stock.map((value, at) => value * rates[at]);
  });
  for (let number = 1; number < 13; number++) {
    run(numbers(number));
  }
}

function conflict() {
  const run = trace({ root: true }, function run(totals) {
    add(totals);
    scale(totals);
  });
  const flow = { reads: ["totals"], writes: ["totals"] };
  const change = (name, by) =>
    trace({ name, flow }, (totals) => {
      advance(2_000);
      for (const at of totals.keys()) {
        totals[at] = by(totals[at]);
      }
    });
  const add = change("add", (total) => total + 1);
  const scale = change("scale", (total) => total * 3);
  for (let number = 1; number < 13; number++) {
    run(numbers(number));
  }
}

/** Only threads of their own work at the same time, so this scenario uses workers. */
async function threads() {
  const run = trace({ root: true }, async function run() {
    advance(100);
    for (let start = 1; start < 3; start++) {
      const context = spanscope.propagate();
      // Each worker has a fake clock of its own.
      const now = start === 1 ? 100 : 450;
      const worker = new Worker(new URL(import.meta.url), {
        name: "worker",
        workerData: { context, now },
      });
      await once(worker, "exit");
      advance(300);
      spanscope.join(context);
      advance(50);
    }
  });
  await run();
}

const load = trace({ name: "load" }, () => advance(300));

async function asyncInterleaved() {
  const run = trace({ root: true }, async function run() {
    advance(10);
    await Promise.all([load(1), load(2)]);
    advance(10);
  });
  const load = trace(async function load(steps) {
    advance(100);
    for (let step = 0; step < steps; step++) {
      await null;
      parse();
    }
  });
  const parse = trace(function parse() {
    advance(40);
  });
  await run();
}

/** JavaScript cannot stop a function from outside: it ends itself, with an error. */
async function cancelled() {
  const run = trace({ root: true }, async function run() {
    advance(10);
    const controller = new AbortController();
    const waiting = wait(controller.signal);
    advance(500);
    controller.abort();
    await waiting.catch(() => {});
    advance(10);
  });
  const wait = trace(async function wait(signal) {
    advance(100);
    await giveWay(undefined, { signal });
  });
  await run();
}

function objects() {
  const run = trace({ root: true }, function run(carts) {
    for (const cart of carts) {
      audit(cart);
      reprice(cart);
      reprice(cart);
      audit(cart);
    }
  });
  class Cart {
    total = 0;
    constructor(id) {
      this.id = id;
      this.items = [id, 20, 30];
    }
  }
  spanscope.tracked({ id: "id" })(Cart);
  const reprice = trace({ track: ["cart"] }, function reprice(cart) {
    advance(200);
    cart.total = cart.items.reduce((sum, item) => sum + item);
  });
  const audit = trace({ track: ["cart"] }, function audit(cart) {
    advance(100);
    return cart.total > 0;
  });
  for (let time = 0; time < 2; time++) {
    run([new Cart(7), new Cart(8)]);
  }
}

function memo() {
  const run = trace({ root: true }, function run() {
    return [1, 1, 2, 3, 3, 2, 1].map(square).reduce((sum, value) => sum + value);
  });
  const square = trace(
    { name: "square" },
    spanscope.memo({ name: "square", maxEntries: 2 }, (value) => {
      advance(1_000);
      return value * value;
    }),
  );
  console.log(run());
}

function sampling() {
  const run = trace({ root: true }, function run() {
    advance(10);
    inside();
  });
  const inside = trace(function inside() {
    advance(10);
  });
  for (let time = 0; time < 40; time++) {
    run();
  }
}

function disabled() {
  const options = { root: true, size: (values) => values.length, memoProbe: { result: true } };
  const run = trace(options, function run(values) {
    spanscope.metric("values", values.length);
    return values.map((value) => square(value)).reduce((sum, value) => sum + value);
  });
  const square = trace(
    { flow: true },
    spanscope.memo(function square(value) {
      return value * value;
    }),
  );
  console.log(run([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]));
}

const scenarios = {
  async_interleaved: asyncInterleaved,
  cancelled,
  conflict,
  disabled,
  errors,
  growth,
  inconsistent,
  memo,
  metrics,
  nested,
  objects,
  parallel,
  recursion,
  repeated,
  sampling,
  threads,
};

if (isMainThread) {
  spanscope.init({ program: "conformance", subtractOverhead: false, autoFlush: false });
  await scenarios[process.argv[2]]();
  try {
    spanscope.flush();
  } catch (error) {
    if (!(error instanceof spanscope.Unavailable)) {
      throw error;
    }
  }
} else {
  advance(workerData.now);
  spanscope.attach(workerData.context, load);
  parentPort.close();
}
