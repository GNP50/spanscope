/** The program behind the live report: a shop that handles orders. */

import { setTimeout as sleep } from "node:timers/promises";
import { attribute, metric, outcome, trace, tracked } from "spanscope-javascript";

const COUNTRIES = ["IT", "FR", "DE"];

class Cart {
  total = 0;
  number: number;
  prices: number[];
  constructor(number: number, prices: number[]) {
    this.number = number;
    this.prices = prices;
  }
}
tracked({ id: "number" })(Cart);

const handleOrder = trace({ root: true }, async function handleOrder(number: number) {
  const items = 250 << (number % 6);
  const country = COUNTRIES[number % 3];
  metric("items", items);
  attribute("country", country);
  const codes = unique(Array.from({ length: items }, (_, at) => at));
  const cart = new Cart(
    number % 4,
    codes.slice(0, 8).map((code) => code + number),
  );
  addUp(cart);
  shippingCost(country);
  const stock = await reserveStock(cart.prices);
  const taxes = await computeTaxes(cart.prices);
  await writeInvoice(stock, taxes);
  outcome(number % 10 === 9 ? "refused" : "paid");
});

const unique = trace({ size: (codes) => codes.length }, function unique(codes: number[]) {
  const seen: number[] = [];
  for (const code of codes) {
    if (!seen.includes(code)) {
      seen.push(code);
    }
  }
  return seen;
});

const addUp = trace({ track: ["cart"] }, function addUp(cart: Cart) {
  cart.total = cart.prices.reduce((sum, price) => sum + price);
});

const shippingCost = trace(
  { memoProbe: { result: true } },
  function shippingCost(country: string) {
    const end = performance.now() + 1;
    while (performance.now() < end);
    return country.length;
  },
);

const reserveStock = trace({ flow: true }, async function reserveStock(prices: number[]) {
  await sleep(4);
  return prices.map((price) => price + 1);
});

const computeTaxes = trace({ flow: true }, async function computeTaxes(prices: number[]) {
  await sleep(3);
  return prices.map((price) => price * 0.2);
});

const writeInvoice = trace(
  { flow: true },
  async function writeInvoice(stock: number[], taxes: number[]) {
    await sleep(1);
    return [...stock, ...taxes].reduce((sum, one) => sum + one);
  },
);

for (let number = 0; number < 60; number++) {
  await handleOrder(number);
}
