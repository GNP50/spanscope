import assert from "node:assert/strict";
import { trace, tracked } from "spanscope-javascript";

class Cart {
  total = 0;
  number: number;
  prices: number[];
  constructor(number: number, prices: number[]) {
    this.number = number;
    this.prices = prices;
  }
}
tracked({ id: "number" })(Cart); // or as a decorator

const addUp = trace({ track: ["cart"] }, function addUp(cart: Cart) {
  cart.total = cart.prices.reduce((sum, price) => sum + price);
});

const check = trace({ track: ["cart"] }, function check(cart: Cart) {
  assert(cart.total > 0);
});

const run = trace({ root: true }, function run(cart: Cart) {
  addUp(cart);
  addUp(cart); // changes nothing
  check(cart);
});

run(new Cart(7, [10, 20]));
