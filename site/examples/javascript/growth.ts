import { trace } from "spanscope-javascript";

const unique = trace({ size: (items) => items.length }, function unique(items: number[]) {
  const seen: number[] = [];
  for (const item of items) {
    if (!seen.includes(item)) {
      seen.push(item);
    }
  }
  return seen;
});

const run = trace({ root: true }, function run() {
  for (const size of [500, 1000, 2000, 4000, 8000]) {
    for (let time = 0; time < 3; time++) {
      unique(Array.from({ length: size }, (_, at) => at));
    }
  }
});

run();
