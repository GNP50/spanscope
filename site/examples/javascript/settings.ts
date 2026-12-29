import { flush, init, trace } from "spanscope-javascript";

init({
  output: "checkout.json",
  sampleRate: 0.5, // half of the runs
  version: "1.4.0",
  autoFlush: false,
});

const run = trace({ root: true }, function run() {});

for (let time = 0; time < 10; time++) {
  run();
}
flush(); // throws when it cannot write
