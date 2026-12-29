import { metric, span, trace } from "spanscope-javascript";

const addUp = trace(function addUp(numbers: number[]) {
  return numbers.reduce((sum, one) => sum + one);
});

const run = trace({ root: true }, function run(lines: string[]) {
  const numbers = span("parse", () => lines.map(Number));
  metric("lines", lines.length);
  return addUp(numbers);
});

console.log(run(["10", "20", "12"]));
