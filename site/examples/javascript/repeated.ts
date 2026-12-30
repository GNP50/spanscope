import { trace } from "spanscope-javascript";

const shippingCost = trace(
  { memoProbe: { result: true } },
  function shippingCost(country: string, kilograms: number) {
    pause(1); // a slow lookup
    return country.length * kilograms;
  },
);

const run = trace({ root: true }, function run() {
  for (let order = 0; order < 60; order++) {
    shippingCost(["IT", "FR", "DE"][order % 3], 2);
  }
});

function pause(milliseconds: number) {
  const end = performance.now() + milliseconds;
  while (performance.now() < end);
}

run();
