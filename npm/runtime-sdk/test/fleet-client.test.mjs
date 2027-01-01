import assert from "node:assert/strict";
import { once } from "node:events";
import { createServer } from "node:http";
import test from "node:test";
import {
  CodeWhaleRuntimeClient,
  RuntimeApiError,
  RuntimeCapabilityError,
  createRuntimeClient,
} from "../index.js";

function jsonResponse(body, init = {}) {
  return new Response(JSON.stringify(body), {
    status: init.status ?? 200,
    headers: { "content-type": "application/json", ...(init.headers ?? {}) },
  });
}

function fakeFetch(responseFactory) {
  const calls = [];
  const fetch = async (url, init) => {
    calls.push({ url: url.toString(), init });
    return responseFactory(url, init, calls.length);
  };
  fetch.calls = calls;
  return fetch;
}

test("createRuntimeClient returns CodeWhaleRuntimeClient instance", () => {
  const fetch = fakeFetch(() => jsonResponse({}));
  const client = createRuntimeClient({ fetch });

  assert.ok(client instanceof CodeWhaleRuntimeClient);
  assert.equal(client.baseUrl, "http://127.0.0.1:7878/");
});

test("listFleetRuns calls the Runtime API with bearer auth", async () => {
  const fetch = fakeFetch(() =>
    jsonResponse({
      status: { runs: 1, workers: {} },
      runs: [{ id: "run-1", name: "smoke", tasks: [], labels: {} }],
    }),
  );
  const client = createRuntimeClient({
    baseUrl: "http://127.0.0.1:7878",
    token: "token-1",
    fetch,
  });

  const response = await client.listFleetRuns();

  assert.equal(response.runs[0].id, "run-1");
  assert.equal(fetch.calls[0].url, "http://127.0.0.1:7878/v1/fleet/runs");
  assert.equal(fetch.calls[0].init.method, "GET");
  assert.equal(fetch.calls[0].init.headers.get("authorization"), "Bearer token-1");
  assert.equal(fetch.calls[0].init.redirect, "error");
});

test("fleet event paths cannot send runtime credentials outside the configured origin", async () => {
  const fetch = fakeFetch(() => jsonResponse({ events: [] }));
  const client = createRuntimeClient({ baseUrl: "http://127.0.0.1:7878/", token: "fixture-token", fetch });
  for (const path of [
    "https://example.invalid/events", "//example.invalid/events", "\\\\example.invalid/events",
    "http://127.0.0.1:7879/events", "https://127.0.0.1:7878/events",
    "data:application/json,%7B%7D", "file:///tmp/events", "http://user:password@127.0.0.1:7878/events",
  ]) {
    await assert.rejects(client.fleetEvents("run-1", { path }).next(), /configured HTTP\(S\) origin/);
  }
  assert.equal(fetch.calls.length, 0, "no rejected destination reaches fetch");
});

test("fleet event paths preserve safe relative and same-origin URL semantics", async () => {
  const fetch = fakeFetch(() => jsonResponse({ events: [] }));
  const client = createRuntimeClient({ baseUrl: "http://127.0.0.1:7878/runtime/", token: "fixture-token", fetch });
  for (const path of ["events", "/events", "http://127.0.0.1:7878/events", "//127.0.0.1:7878/events"]) {
    assert.deepEqual(await client.fleetEvents("run-1", { path, after: "cursor/a", limit: 5 }).next(), { value: undefined, done: true });
  }
  assert.deepEqual(fetch.calls.map(({ url }) => new URL(url).pathname), ["/runtime/events", "/events", "/events", "/events"]);
  for (const { url, init } of fetch.calls) {
    assert.equal(new URL(url).searchParams.get("after"), "cursor/a");
    assert.equal(new URL(url).searchParams.get("limit"), "5");
    assert.equal(init.headers.get("authorization"), "Bearer fixture-token");
    assert.equal(init.redirect, "error");
  }
});

test("authenticated runtime GET and POST reject actual redirects before a second request", async (t) => {
  const escaped = [];
  const destination = createServer((req, res) => {
    escaped.push({ url: req.url, authorization: req.headers.authorization });
    res.writeHead(200, { "content-type": "application/json" }).end("{}");
  });
  destination.listen(0, "127.0.0.1");
  await once(destination, "listening");
  t.after(() => new Promise(resolve => { destination.close(resolve); destination.closeAllConnections(); }));
  const received = [];
  const source = createServer((req, res) => {
    received.push({ method: req.method, url: req.url, authorization: req.headers.authorization });
    if (req.url !== "/v1/fleet/runs") {
      escaped.push({ url: req.url, authorization: req.headers.authorization });
      res.writeHead(200, { "content-type": "application/json" }).end("{}");
      return;
    }
    res.writeHead(307, { location: req.method === "GET" ? "/unexpected" : `http://127.0.0.1:${destination.address().port}/unexpected` }).end();
  });
  source.listen(0, "127.0.0.1");
  await once(source, "listening");
  t.after(() => new Promise(resolve => { source.close(resolve); source.closeAllConnections(); }));
  const client = createRuntimeClient({ baseUrl: `http://127.0.0.1:${source.address().port}`, token: "fixture-token" });
  await assert.rejects(client.listFleetRuns(), TypeError);
  await assert.rejects(client.createFleetRun({ name: "local-only" }), TypeError);
  assert.deepEqual(received.map(({ method }) => method), ["GET", "POST"]);
  assert.ok(received.every(({ authorization }) => authorization === "Bearer fixture-token"));
  assert.deepEqual(escaped, [], "neither a same-origin nor an off-origin redirect is followed");
});

test("worker and run actions use POST endpoints", async () => {
  const fetch = fakeFetch((url) =>
    jsonResponse(
      url.pathname.endsWith("/stop")
        ? {
            action: "stop",
            run_id: "run-1",
            stopped: 1,
            status: { runs: 1, workers: {} },
          }
        : {
            action: url.pathname.endsWith("/restart")
              ? "restart"
              : url.pathname.endsWith("/stop")
                ? "stop"
                : "interrupt",
            worker: { worker_id: "w1", artifacts: [] },
          },
    ),
  );
  const client = new CodeWhaleRuntimeClient({ fetch });

  await client.interruptWorker("w1");
  await client.stopWorker("w1");
  await client.restartWorker("w1");
  await client.startFleetRun("run-1");
  await client.stopFleetRun("run-1");

  assert.deepEqual(
    fetch.calls.map((call) => [new URL(call.url).pathname, call.init.method]),
    [
      ["/v1/fleet/workers/w1/interrupt", "POST"],
      ["/v1/fleet/workers/w1/stop", "POST"],
      ["/v1/fleet/workers/w1/restart", "POST"],
      ["/v1/fleet/runs/run-1/start", "POST"],
      ["/v1/fleet/runs/run-1/stop", "POST"],
    ],
  );
});

test("managed Fleet helpers send explicit launch metadata and reconnect cursors", async () => {
  const fetch = fakeFetch((url) =>
    jsonResponse(
      url.pathname.endsWith("/events/replay")
        ? { run_id: "run-1", events: [], has_more: false, history_truncated: false }
        : { execution: "awaiting_start", run: { id: "run-1" }, warnings: [] },
    ),
  );
  const client = new CodeWhaleRuntimeClient({ fetch });
  const spec = {
    target: "this_computer",
    coordinator_thread_id: "thread-1",
    roles: [{ name: "reviewer", agent_profile: "reviewer", expected_revision: "rev-1" }],
    workflow: {
      id: "review",
      kind: "parallel",
      tasks: [
        {
          id: "review",
          name: "Review",
          instructions: "Review.",
          worker: { role: "reviewer", agent_profile: "reviewer", expected_revision: "rev-1", provider: "openai", model: "example" },
          budget: { max_steps: 0 },
        },
      ],
    },
  };

  await client.createFleetRun(spec);
  const legacySpec = { target: "this_computer", roles: [{ name: "reviewer" }], workflow: { id: "review", kind: "parallel", tasks: [] } };
  await client.createFleetRun(legacySpec);
  await client.replayFleetEvents("run-1", { after: "fev1_cursor_worker", limit: 25 });

  assert.deepEqual(JSON.parse(fetch.calls[0].init.body), spec);
  assert.equal(JSON.parse(fetch.calls[0].init.body).workflow.tasks[0].budget.max_steps, 0);
  assert.deepEqual(JSON.parse(fetch.calls[1].init.body), legacySpec);
  const replayUrl = new URL(fetch.calls[2].url);
  assert.equal(replayUrl.pathname, "/v1/fleet/runs/run-1/events/replay");
  assert.equal(replayUrl.searchParams.get("after"), "fev1_cursor_worker");
  assert.equal(replayUrl.searchParams.get("limit"), "25");
});

test("unsupported fleet capabilities raise typed errors", async () => {
  const fetch = fakeFetch(() => jsonResponse({ error: "not found" }, { status: 404 }));
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.createFleetRun({ name: "future" }),
    (error) =>
      error instanceof RuntimeCapabilityError &&
      error.capability === "fleet_run_create" &&
      error.status === 404,
  );

  await assert.rejects(
    async () => {
      for await (const _event of client.fleetEvents("run-1")) {
        throw new Error("unexpected event");
      }
    },
    (error) =>
      error instanceof RuntimeCapabilityError &&
      error.capability === "fleet_event_stream" &&
      error.status === 404,
  );
});

test("fleetEvents replays JSON event fixtures regardless of media type casing", async (t) => {
  const fixture = {
    seq: 1,
    run_id: "run-1",
    worker_id: "w1",
    task_id: "task-1",
    timestamp: "2026-06-13T00:00:00Z",
    label: "running",
    payload: { state: "running" },
  };

  for (const contentType of [
    "application/json",
    "Application/JSON; charset=UTF-8",
    "application/problem+json",
    "Application/Vnd.CodeWhale+JSON ; charset=utf-8",
  ]) {
    await t.test(contentType, async () => {
      const fetch = fakeFetch(() =>
        jsonResponse({ events: [fixture] }, { headers: { "content-type": contentType } }),
      );
      const client = new CodeWhaleRuntimeClient({ fetch });
      const events = [];
      for await (const event of client.fleetEvents("run-1")) {
        events.push(event);
      }
      assert.deepEqual(events, [fixture]);
    });
  }
});

test("fleetEvents parses text/event-stream frames", async () => {
  const encoder = new TextEncoder();
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(
        encoder.encode(
          'id: fev1_heartbeat_worker\nevent: fleet.worker.heartbeat\ndata: {"cursor":"fev1_heartbeat_worker","event":"fleet.worker.heartbeat","run_id":"run-1","worker_id":"w1","task_id":"task-1","timestamp":"2026-06-13T00:00:01Z","worker_seq":2,"payload":{"state":"heartbeat","memory_mb":128}}\n\n',
        ),
      );
      controller.close();
    },
  });
  const fetch = fakeFetch(
    () =>
      new Response(body, {
        status: 200,
        headers: { "content-type": "text/event-stream" },
      }),
  );
  const client = new CodeWhaleRuntimeClient({ fetch });

  const events = [];
  for await (const event of client.fleetEvents("run-1", { after: "fev1_previous", limit: 10 })) {
    events.push(event);
  }

  assert.equal(events.length, 1);
  assert.equal(events[0].payload.state, "heartbeat");
  assert.equal(events[0].payload.memory_mb, 128);
  const eventUrl = new URL(fetch.calls[0].url);
  assert.equal(eventUrl.searchParams.get("after"), "fev1_previous");
  assert.equal(eventUrl.searchParams.get("limit"), "10");
  assert.equal(fetch.calls[0].init.headers.get("accept"), "text/event-stream");
});

test("fleetEvents uses the frame's final event name and last valid ID", async () => {
  const frame = [
    "event: fleet.worker.heartbeat",
    "id: fev1_previous",
    "event: fleet.worker.exited",
    "id: fev1_exit",
    "id: fev1_invalid\u0000cursor",
    'data: {"worker_id":"w1"}',
    "",
    "",
  ].join("\n");
  const fetch = fakeFetch(() => new Response(frame, { headers: { "content-type": "text/event-stream" } }));
  const client = new CodeWhaleRuntimeClient({ fetch });
  const events = [];
  for await (const event of client.fleetEvents("run-1")) {
    events.push(event);
  }
  assert.deepEqual(events, [{ worker_id: "w1", event: "fleet.worker.exited", cursor: "fev1_exit" }]);
});

test("fleetEvents cancels an idle read when aborted", async (t) => {
  const server = createServer((_request, response) => {
    response.writeHead(200, { "content-type": "text/event-stream" });
    response.write('data: {"event":"fleet.worker.heartbeat"}\n\n');
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve) => {
    server.close(resolve);
    server.closeAllConnections();
  }));

  const client = new CodeWhaleRuntimeClient({ baseUrl: `http://127.0.0.1:${server.address().port}` });
  const controller = new AbortController();
  const events = client.fleetEvents("run-1", { signal: controller.signal });
  assert.deepEqual(await events.next(), { value: { event: "fleet.worker.heartbeat" }, done: false });
  const pending = events.next();
  const deadline = new Promise((resolve) => {
    const timer = setTimeout(resolve, 1000);
    t.after(() => clearTimeout(timer));
  });
  controller.abort();
  await assert.rejects(Promise.race([pending, deadline]), { name: "AbortError" });
});

test("fleetEvents preserves SSE control event names", async () => {
  const encoder = new TextEncoder();
  const body = new ReadableStream({
    start(controller) {
      controller.enqueue(
        encoder.encode(
          'event: fleet.replay.cursor_unavailable\r\ndata: {"run_id":"run-1","reload_projection":true}\r\n\r\n',
        ),
      );
      controller.close();
    },
  });
  const client = new CodeWhaleRuntimeClient({
    fetch: fakeFetch(
      () =>
        new Response(body, {
          status: 200,
          headers: { "content-type": "text/event-stream" },
        }),
    ),
  });

  const events = [];
  for await (const event of client.fleetEvents("run-1")) {
    events.push(event);
  }

  assert.deepEqual(events, [
    {
      event: "fleet.replay.cursor_unavailable",
      run_id: "run-1",
      reload_projection: true,
    },
  ]);
});

test("ordinary HTTP errors remain RuntimeApiError", async () => {
  const fetch = fakeFetch(() => jsonResponse({ error: "bad" }, { status: 500 }));
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.getFleetRun("run-1"),
    (error) =>
      error instanceof RuntimeApiError &&
      !(error instanceof RuntimeCapabilityError) &&
      error.status === 500 &&
      error.method === "GET" &&
      error.path === "/v1/fleet/runs/run-1" &&
      error.body === '{"error":"bad"}',
  );
});

test("oversized HTTP error bodies are truncated and canceled without another pull", async () => {
  const prefix = "x".repeat(4096);
  let pulls = 0;
  let canceled = false;
  const body = new ReadableStream({
    pull(controller) {
      pulls += 1;
      if (pulls > 1) throw new Error("unexpected extra pull");
      controller.enqueue(new TextEncoder().encode(`${prefix}extra`));
    },
    cancel() {
      canceled = true;
    },
  }, { highWaterMark: 0 });
  const fetch = fakeFetch(() => new Response(body, { status: 503 }));
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.listFleetRuns(),
    (error) =>
      error instanceof RuntimeApiError &&
      error.status === 503 &&
      error.method === "GET" &&
      error.path === "/v1/fleet/runs" &&
      error.body === `${prefix}...`,
  );
  assert.equal(pulls, 1);
  assert.equal(canceled, true);
  assert.equal(body.locked, false);
});

test("an oversized HTTP error is reported while the caller holds an unread copy", { timeout: 5000 }, async () => {
  const copies = [];
  const fetch = fakeFetch(() => {
    const response = new Response("x".repeat(20000), { status: 500 });
    copies.push(response.clone());
    return response;
  });
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.listFleetRuns(),
    (error) => error instanceof RuntimeApiError && error.body === `${"x".repeat(4096)}...`,
  );
  assert.equal(copies.length, 1);
});

test("HTTP error body limits count UTF-16 units without splitting surrogate pairs", async () => {
  const encoder = new TextEncoder();
  for (const [prefix, expectedSuffix] of [
    ["service unavailable: ", "🐋"],
    ["x".repeat(4094), "🐋"],
    ["x".repeat(4095), "..."],
  ]) {
    const bytes = encoder.encode(`\uFEFF${prefix}🐋`);
    const body = new ReadableStream({
      start(controller) {
        controller.enqueue(bytes.subarray(0, 1));
        controller.enqueue(bytes.subarray(1, bytes.length - 2));
        controller.enqueue(bytes.subarray(bytes.length - 2));
        controller.close();
      },
    });
    const fetch = fakeFetch(() => new Response(body, { status: 500 }));
    const client = new CodeWhaleRuntimeClient({ fetch });

    await assert.rejects(
      () => client.listFleetRuns(),
      (error) => error instanceof RuntimeApiError && error.body === `${prefix}${expectedSuffix}`,
    );
    assert.equal(body.locked, false);
  }
});

test("HTTP error bodies flush incomplete UTF-8 at EOF before applying the limit", async () => {
  const prefix = "x".repeat(4096);
  const bytes = new TextEncoder().encode(`${prefix}🐋`);
  const fetch = fakeFetch(() => new Response(bytes.subarray(0, bytes.length - 1), { status: 500 }));
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.listFleetRuns(),
    (error) => error instanceof RuntimeApiError && error.body === `${prefix}...`,
  );
});

test("HTTP error body read failures preserve any diagnostic prefix", async () => {
  const encoder = new TextEncoder();
  for (const prefix of ["upstream unavailable", ""]) {
    let pulls = 0;
    const body = new ReadableStream({
      pull(controller) {
        pulls += 1;
        if (pulls === 1 && prefix) {
          controller.enqueue(encoder.encode(prefix));
          return;
        }
        throw new Error("connection lost");
      },
    }, { highWaterMark: 0 });
    const fetch = fakeFetch(() => new Response(body, { status: 503 }));
    const client = new CodeWhaleRuntimeClient({ fetch });

    await assert.rejects(
      () => client.listFleetRuns(),
      (error) => error instanceof RuntimeApiError && error.status === 503 && error.body === prefix,
    );
    assert.equal(body.locked, false);
  }
});

test("text-only mock responses still report bounded capability errors", async () => {
  const prefix = "x".repeat(4096);
  const fetch = fakeFetch(() => ({ ok: false, status: 501, text: async () => `${prefix}extra` }));
  const client = new CodeWhaleRuntimeClient({ fetch });

  await assert.rejects(
    () => client.createFleetRun({ name: "future" }),
    (error) =>
      error instanceof RuntimeCapabilityError &&
      error.capability === "fleet_run_create" &&
      error.status === 501 &&
      error.method === "POST" &&
      error.path === "/v1/fleet/runs" &&
      error.body === `${prefix}...`,
  );
});
