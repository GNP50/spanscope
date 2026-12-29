# spanscope for JavaScript and TypeScript

Find out which functions make a program slow, and why.

```sh
npm install spanscope-javascript
```

```ts
import { metric, span, trace } from "spanscope-javascript";

const run = trace({ root: true }, async function run(rows: string[]) {
  const parsed = span("parse", () => rows.map(parse));
  metric("rows", rows.length);
  return await save(parsed);
});

const parse = trace({ memoProbe: true }, function parse(row: string) { /* ... */ });
```

The profile is written when the program ends. Open it with:

```sh
npx spanscope report spanscope.json --open
```

Or measure a program without a change to it:

```sh
npx spanscope run app.js
```

| Question | How to ask |
| --- | --- |
| Where does the time go? | `trace(fn)`, `span("name", work)`, `traceClass` |
| Do the same arguments come back? | `trace({ memoProbe: true }, fn)`, then `memo(fn)` |
| Does it get slower with larger input? | `trace({ size: (rows) => rows.length }, fn)` |
| Which calls could run at the same time? | `trace({ flow: { reads: [...], writes: [...], result: true } }, fn)` |
| Which function changes an object? | `trace({ track: ["cart"] }, fn)`, with `tracked({ id: "number" })` on its class |

Works with promises, `Promise.all`, generators, worker threads, and Express. A traced call
costs about half a microsecond more. Set `SPANSCOPE_ENABLED=0` to switch everything off.

Node.js 22.15 or later, as an ES module: CommonJS code can `require` it too. The package
contains a compiled library, so you need no compiler. In Bun, Deno, and browsers it records
nothing. Licensed under MIT or Apache-2.0, at your option.
