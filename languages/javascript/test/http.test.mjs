import assert from "node:assert/strict";
import { test } from "node:test";
import { dist, script } from "./helper.mjs";

const HEAD = `
import { createServer, get } from "node:http";
import { once } from "node:events";
import { handler, requests } from ${JSON.stringify(new URL("http.js", dist).href)};
const ask = async (server, path) => {
  const [response] = await once(get({ port: server.address().port, path, agent: false }), "response");
  let text = "";
  for await (const part of response) text += part;
  return text;
};
const load = s.trace(async function load(url) { await new Promise((done) => setTimeout(done, 3)); return url; });
const render = s.trace(function render(text) { return text; });
`;

test("each request is a run", async () => {
  const { stdout, profile } = await script(
    `${HEAD}
    const server = createServer(handler(async (request, response) => {
      const text = await load(request.url);
      if (request.url === "/missing") response.statusCode = 404;
      response.end(render(text));
    }, { route: (request) => request.url.replace(/\\d+/, ":id").split("?")[0] })).listen(0);
    await once(server, "listening");
    console.log((await Promise.all(["/a/1?x=1", "/a/2", "/missing"].map((path) => ask(server, path)))).join());
    server.close();`,
    { isReal: true },
  );
  assert.equal(stdout, "/a/1?x=1,/a/2,/missing\n");
  const found = profile();
  assert.deepEqual(Object.keys(found.chains).sort(), ["request", "request > load", "request > render"]);
  const roots = found.data.roots.map((root) => [root.attributes, root.outcome]);
  const text = JSON.stringify(roots);
  assert.equal(roots.length, 3);
  assert.match(text, /\/a\/:id/);
  assert.match(text, /404/);
  assert.match(text, /GET/);
  for (const root of found.data.roots) {
    assert.equal(root.execution.status, "complete");
  }
  assert.equal(found.capture.dropped_records, 0);
});

test("a middleware, and a connection that closes early", async () => {
  const { profile } = await script(
    `${HEAD}
    const middleware = requests({ name: "page" });
    const server = createServer((request, response) => {
      middleware(request, response, async () => {
        if (request.url === "/never") { request.socket.destroy(); return; }
        response.end(render(await load("x")));
      });
    }).listen(0);
    await once(server, "listening");
    await ask(server, "/one?a");
    await ask(server, "/never").catch(() => {});
    await new Promise((done) => setTimeout(done, 20));
    server.close();`,
    { isReal: true },
  );
  const { page } = profile().chains;
  assert.deepEqual([page.count, page.cancelled], [2, 1]);
});

test("many requests take no memory with them", async () => {
  const { stdout } = await script(
    `const load = s.trace(async function load(n) { await null; return n; });
    const request = s.trace({ root: true }, async function request(n) {
      using_(); await Promise.all([load(n), load(n + 1)]); return s.span("block", () => n);
    });
    const using_ = () => { const block = s.span("open"); block.end(); };
    const used = () => { gc(); gc(); return process.memoryUsage().heapUsed; };
    for (let n = 0; n < 5000; n++) await request(n);
    const before = used();
    const rss = process.memoryUsage().rss;
    for (let n = 0; n < 100000; n++) await request(n);
    console.log(used() - before, process.memoryUsage().rss - rss);`,
    { isReal: true, flags: ["--expose-gc"] },
  );
  const [heap, all] = stdout.split(" ").map(Number);
  assert.ok(heap < 1_000_000, `heap grew by ${heap}`);
  assert.ok(all < 60_000_000, `memory grew by ${all}`);
});
