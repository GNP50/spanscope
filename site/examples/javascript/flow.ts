import { trace } from "spanscope-javascript";
import { setTimeout as sleep } from "node:timers/promises";

// `flow: true`: every argument is read, the result is new.
const reserveStock = trace({ flow: true }, async function reserveStock(order: number[]) {
  await sleep(4);
  return order.map((price) => price + 1);
});

const computeTaxes = trace({ flow: true }, async function computeTaxes(order: number[]) {
  await sleep(3);
  return order.map((price) => price * 0.2);
});

// The same, written out. `writes` names arguments that a function changes.
const writeInvoice = trace(
  { flow: { reads: ["stock", "taxes"], result: true } },
  async function writeInvoice(stock: number[], taxes: number[]) {
    await sleep(1);
    return [...stock, ...taxes].reduce((sum, one) => sum + one);
  },
);

const run = trace({ root: true }, async function run(order: number[]) {
  const stock = await reserveStock(order);
  const taxes = await computeTaxes(order);
  await writeInvoice(stock, taxes);
});

for (let number = 1; number < 13; number++) {
  await run(Array.from({ length: 8 }, (_, item) => number * 10 + item));
}
