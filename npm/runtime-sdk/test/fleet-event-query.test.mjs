import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import test from "node:test";
import { createRuntimeClient } from "../index.js";

test("fleet stream options replace matching query keys in supplied paths", async (t) => {
  const requests = [];
  const record = { id: "event-1", type: "fleet.run.started" };
  const server = createServer((request, response) => {
    const url = new URL(request.url, "http://127.0.0.1");
    requests.push(url);
    if (["after", "limit"].some(key => url.searchParams.getAll(key).length !== 1)) {
      response.writeHead(400).end("Duplicate or missing event query option");
      return;
    }
    response.writeHead(200, { "Content-Type": "text/event-stream" });
    response.end(`data: ${JSON.stringify(record)}\n\n`);
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise(resolve => {
    server.close(resolve);
    server.closeAllConnections();
  }));
  const baseUrl = `http://127.0.0.1:${server.address().port}/runtime/`;
  const client = createRuntimeClient({ baseUrl });
  const query = "?mode=all&after=stale&limit=1&worker=one%2Ftwo&worker=three";

  for (const path of [`events?${query}`, `/events?${query}#details`]) {
    const events = [];
    for await (const event of client.fleetEvents("run-1", { path, after: "cursor/a", limit: 5 })) {
      events.push(event);
    }
    assert.deepEqual(events, [record]);
  }

  assert.deepEqual(requests.map(url => url.pathname), ["/runtime/events", "/events"]);
  for (const { searchParams } of requests) {
    assert.deepEqual(searchParams.getAll("after"), ["cursor/a"]);
    assert.deepEqual(searchParams.getAll("limit"), ["5"]);
    assert.equal(searchParams.get("?mode"), "all");
    assert.deepEqual(searchParams.getAll("worker"), ["one/two", "three"]);
  }
});

test("replayFleetEvents merges options into supplied paths", async () => {
  const seen = [];
  const client = createRuntimeClient({
    baseUrl: "http://127.0.0.1:7878/runtime/",
    fetch: async (url) => {
      seen.push(new URL(url));
      return new Response(JSON.stringify({ run_id: "run-1", events: [], has_more: false, history_truncated: false }), {
        headers: { "content-type": "application/json" },
      });
    },
  });
  await client.replayFleetEvents("run-1", {
    path: "/events/replay?mode=all&after=old&limit=1#frag",
    after: "cur-2",
    limit: 20,
  });
  assert.equal(seen.length, 1);
  assert.equal(seen[0].pathname, "/events/replay");
  assert.deepEqual(seen[0].searchParams.getAll("after"), ["cur-2"]);
  assert.deepEqual(seen[0].searchParams.getAll("limit"), ["20"]);
  assert.equal(seen[0].searchParams.get("mode"), "all");
});
