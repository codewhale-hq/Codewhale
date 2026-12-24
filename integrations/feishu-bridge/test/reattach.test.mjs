import assert from "node:assert/strict";
import { createServer } from "node:http";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import * as bridgeCore from "../../bridge-core/src/lib.mjs";
import * as feishuLib from "../src/lib.mjs";

const indexPath = fileURLToPath(new URL("../src/index.mjs", import.meta.url));
const indexSource = await readFile(indexPath, "utf8");

function extract(source, name) {
  const marker = new RegExp(`^(?:async )?function ${name}\\(`, "m");
  const start = source.search(marker);
  assert.notEqual(start, -1, `missing function ${name}`);
  const rest = source.slice(start);
  const next = rest.slice(1).search(/\n(?:async )?function \w+\(/);
  return next === -1 ? rest : rest.slice(0, next + 1);
}

function loadFunctions(names, env) {
  const code = names.map((name) => extract(indexSource, name)).join("\n") + `\nreturn { ${names.join(", ")} };`;
  return new Function(...Object.keys(env), code)(...Object.values(env));
}

async function withStore(t, setup) {
  const dir = await mkdtemp(path.join(tmpdir(), "cw-feishu-reattach-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const filePath = path.join(dir, "thread-map.json");
  const store = await bridgeCore.ThreadStore.open(filePath, { messageLimit: 200 });
  if (setup) await setup(store);
  return { store, filePath };
}

async function withRuntime(t, handler) {
  const server = createServer(handler);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve) => server.close(resolve)));
  const runtimeUrl = `http://127.0.0.1:${server.address().port}`;
  return {
    runtimeUrl,
    ...bridgeCore.createRuntimeClient({ runtimeUrl, runtimeToken: "fixture-token" })
  };
}

function makeIdentity(chatId = "oc_chat", messageId = "om_orig") {
  return {
    chatId,
    chatType: "p2p",
    openId: "ou_alice",
    unionId: "",
    userId: "",
    messageId
  };
}

async function withInterruptFixture(t, activeTurnId = "turn-1") {
  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId,
      activeReplyToMessageId: activeTurnId ? "om_orig" : null,
      lastSeq: 2,
      responseText: activeTurnId ? "partial reply" : "",
      authorizedIdentity: makeIdentity(),
      updatedAt: "2000-01-01T00:00:00.000Z"
    });
  });

  const seenRequests = [];
  let interrupted = false;
  let beforeInterruptReply;
  const runtime = await withRuntime(t, async (req, res) => {
    const request = `${req.method} ${req.url}`;
    seenRequests.push(request);
    res.setHeader("connection", "close");
    res.setHeader("content-type", "application/json");
    switch (request) {
      case "GET /v1/threads/thr-1":
        res.end(JSON.stringify({
          id: "thr-1",
          latest_seq: interrupted ? 3 : 2,
          turns: [{ id: "turn-1", status: interrupted ? "interrupted" : "in_progress" }]
        }));
        return;
      case "POST /v1/threads/thr-1/turns/turn-1/interrupt":
        interrupted = true;
        try {
          await beforeInterruptReply?.();
        } catch (error) {
          res.statusCode = 500;
          res.end(JSON.stringify({ error: { message: error.message } }));
          return;
        }
        res.end(JSON.stringify({ id: "turn-1", status: "interrupted" }));
        return;
      case "POST /v1/threads":
      case "GET /v1/threads/thr-2":
        res.end(JSON.stringify({ id: "thr-2", latest_seq: 0, turns: [] }));
        return;
      case "POST /v1/threads/thr-1/turns":
        res.end(JSON.stringify({ turn: { id: "turn-2", thread_id: "thr-1" } }));
        return;
      case "GET /v1/threads/thr-1/events?since_seq=2":
      case "GET /v1/threads/thr-1/events?since_seq=3": {
        res.setHeader("content-type", "text/event-stream");
        const event = req.url.endsWith("=2")
          ? { seq: 3, turn_id: "turn-1", event: "turn.lifecycle", payload: { status: "interrupted" } }
          : { seq: 4, turn_id: "turn-2", event: "turn.completed", payload: { turn: { status: "completed" } } };
        res.end(`data: ${JSON.stringify({ thread_id: "thr-1", ...event })}\n\n`);
        return;
      }
      default:
        res.statusCode = 404;
        res.end("{}");
    }
  });

  const sent = [];
  const functions = loadFunctions([
    "handleCommand", "ensureThread", "turnActor", "runPrompt", "reattachActiveTurns",
    "streamTurnEvents", "resumeThread", "interruptActiveTurn"
  ], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks: new Map(),
    runtimeJson: runtime.runtimeJson,
    authHeaders: runtime.authHeaders,
    FEISHU_SYSTEM_PROMPT: "fixture prompt",
    config: {
      runtimeUrl: runtime.runtimeUrl,
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000,
      model: "auto"
    },
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  return {
    ...functions,
    store,
    seenRequests,
    sent,
    interrupt: (beforeReply) => {
      beforeInterruptReply = beforeReply;
      return functions.interruptActiveTurn("oc_chat");
    }
  };
}

test("reattach replays offline completed turn from lastSeq even when a newer turn is running", async (t) => {
  const seenRequests = [];
  const runtime = await withRuntime(t, (req, res) => {
    seenRequests.push(`${req.method} ${req.url}`);
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-1") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-1",
        latest_seq: 6,
        turns: [
          { id: "turn-1", status: "completed" },
          { id: "turn-2", status: "in_progress" }
        ]
      }));
      return;
    }
    if (req.url === "/v1/threads/thr-1/events?since_seq=2") {
      res.setHeader("content-type", "text/event-stream");
      const events = [
        { seq: 3, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "world!" } },
        { seq: 4, thread_id: "thr-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { status: "completed" } } },
        { seq: 5, thread_id: "thr-1", turn_id: "turn-2", event: "item.delta", payload: { kind: "agent_message", delta: "other turn" } }
      ];
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store, filePath } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      activeReplyToMessageId: "om_orig",
      replyToMessageId: "om_later_status",
      lastSeq: 2,
      responseText: "Hello ",
      authorizedIdentity: makeIdentity("oc_chat", "om_orig")
    });
  });

  const sent = [];
  const { reattachActiveTurns } = loadFunctions(["reattachActiveTurns", "streamTurnEvents"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks: new Map(),
    runtimeJson: runtime.runtimeJson,
    authHeaders: runtime.authHeaders,
    config: {
      runtimeUrl: runtime.runtimeUrl,
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000
    },
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  await reattachActiveTurns();

  assert.deepEqual(seenRequests, [
    "GET /v1/threads/thr-1",
    "GET /v1/threads/thr-1/events?since_seq=2"
  ]);
  assert.deepEqual(sent, [
    {
      chatId: "oc_chat",
      text: "Hello world!",
      options: { replyToMessageId: "om_orig" }
    }
  ]);

  const reopened = await bridgeCore.ThreadStore.open(filePath, { messageLimit: 200 });
  const finalState = await reopened.getChat("oc_chat");
  assert.equal(finalState.activeTurnId, null);
  assert.equal(finalState.activeReplyToMessageId, null);
  assert.equal(finalState.lastSeq, 4);
  assert.equal(finalState.responseText, "");
});

test("terminal cursor is preserved when delivery fails and cleared only after retry succeeds", async (t) => {
  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-1") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-1",
        latest_seq: 4,
        turns: [{ id: "turn-1", status: "completed" }]
      }));
      return;
    }
    if (req.url.startsWith("/v1/threads/thr-1/events?since_seq=")) {
      const since = Number(new URL(req.url, "http://localhost").searchParams.get("since_seq"));
      res.setHeader("content-type", "text/event-stream");
      const events = [
        { seq: 3, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "final answer" } },
        { seq: 4, thread_id: "thr-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ].filter((e) => e.seq > since);
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store, filePath } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      activeReplyToMessageId: "om_orig",
      lastSeq: 2,
      responseText: "",
      authorizedIdentity: makeIdentity("oc_chat", "om_orig")
    });
  });

  let shouldFail = true;
  const delivered = [];
  const { reattachActiveTurns } = loadFunctions(["reattachActiveTurns", "streamTurnEvents"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks: new Map(),
    runtimeJson: runtime.runtimeJson,
    authHeaders: runtime.authHeaders,
    config: {
      runtimeUrl: runtime.runtimeUrl,
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000
    },
    sendText: async (chatId, text, options) => {
      if (shouldFail) throw new Error("transient feishu send failure");
      delivered.push({ chatId, text, options });
    }
  });

  await reattachActiveTurns();

  const afterFailure = await (await bridgeCore.ThreadStore.open(filePath, { messageLimit: 200 })).getChat("oc_chat");
  assert.equal(afterFailure.activeTurnId, "turn-1");
  assert.equal(afterFailure.activeReplyToMessageId, "om_orig");
  assert.equal(afterFailure.lastSeq, 3);
  assert.equal(afterFailure.responseText, "final answer");
  assert.equal(delivered.length, 0);

  shouldFail = false;
  await reattachActiveTurns();

  assert.deepEqual(delivered, [
    {
      chatId: "oc_chat",
      text: "final answer",
      options: { replyToMessageId: "om_orig" }
    }
  ]);
  const afterSuccess = await (await bridgeCore.ThreadStore.open(filePath, { messageLimit: 200 })).getChat("oc_chat");
  assert.equal(afterSuccess.activeTurnId, null);
  assert.equal(afterSuccess.activeReplyToMessageId, null);
  assert.equal(afterSuccess.lastSeq, 4);
  assert.equal(afterSuccess.responseText, "");
});

test("cursor patches are guarded by (chatId, threadId, turnId) when chat rebinds mid-stream", async (t) => {
  const { store } = await withStore(t, async (s) => {
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      lastSeq: 1,
      responseText: "old"
    });
  });

  assert.equal(
    await feishuLib.patchTurnCursor(store, "oc_chat", "thr-1", "turn-1", { lastSeq: 2, responseText: "updated" }),
    true
  );
  assert.equal((await store.getChat("oc_chat")).lastSeq, 2);

  await store.setChat("oc_chat", {
    threadId: "thr-2",
    activeTurnId: null,
    lastSeq: 0,
    responseText: ""
  });

  assert.equal(
    await feishuLib.patchTurnCursor(store, "oc_chat", "thr-1", "turn-1", { lastSeq: 99, responseText: "stale" }),
    false
  );
  const current = await store.getChat("oc_chat");
  assert.equal(current.threadId, "thr-2");
  assert.equal(current.lastSeq, 0);
  assert.equal(current.responseText, "");
});

test("concurrent prompt cannot overwrite pending delivery state", async (t) => {
  let postTurnCount = 0;
  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    res.setHeader("content-type", "application/json");
    if (req.method === "POST" && req.url.endsWith("/turns")) {
      postTurnCount += 1;
      res.end(JSON.stringify({ turn: { id: `turn-new-${postTurnCount}`, thread_id: "thr-1" } }));
      return;
    }
    res.end(JSON.stringify({ id: "thr-1", latest_seq: 10, turns: [{ id: "turn-1", status: "completed" }] }));
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      activeReplyToMessageId: "om_orig",
      replyToMessageId: "om_second",
      lastSeq: 2,
      responseText: "unsent reply",
      authorizedIdentity: makeIdentity("oc_chat", "om_orig")
    });
  });

  const sent = [];
  const { runPrompt } = loadFunctions(["turnActor", "runPrompt"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks: new Map(),
    runtimeJson: runtime.runtimeJson,
    ensureThread: async () => store.getChat("oc_chat"),
    streamTurnEvents: async () => true,
    config: { model: "auto", mode: "agent", allowShell: true, trustMode: false, autoApprove: false },
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  await runPrompt("oc_chat", "another prompt", makeIdentity("oc_chat", "om_second"));

  assert.equal(postTurnCount, 0);
  assert.equal(sent.length, 1);
  assert.match(sent[0].text, /turn-1/);
  const persisted = await store.getChat("oc_chat");
  assert.equal(persisted.activeTurnId, "turn-1");
  assert.equal(persisted.activeReplyToMessageId, "om_orig");
  assert.equal(persisted.lastSeq, 2);
  assert.equal(persisted.responseText, "unsent reply");
});

test("interrupt does not resurrect a turn delivered before the POST replies and the next prompt starts", async (t) => {
  const { store, interrupt, reattachActiveTurns, runPrompt, seenRequests, sent } = await withInterruptFixture(t);

  await interrupt(reattachActiveTurns);
  const afterInterrupt = await store.getChat("oc_chat");
  assert.equal(afterInterrupt.activeTurnId, null);
  assert.equal(afterInterrupt.activeReplyToMessageId, null);
  assert.equal(afterInterrupt.lastSeq, 3);

  await runPrompt("oc_chat", "another prompt", makeIdentity("oc_chat", "om_second"));

  assert.deepEqual(seenRequests, [
    "GET /v1/threads/thr-1",
    "POST /v1/threads/thr-1/turns/turn-1/interrupt",
    "GET /v1/threads/thr-1",
    "GET /v1/threads/thr-1/events?since_seq=2",
    "GET /v1/threads/thr-1",
    "POST /v1/threads/thr-1/turns",
    "GET /v1/threads/thr-1/events?since_seq=3"
  ]);
  assert.deepEqual(sent.map(({ text }) => text), [
    "Turn interrupted.",
    "Interrupt requested for turn-1",
    "Started turn turn-2",
    "Turn completed."
  ]);
});

test("a rejected start notice still delivers the turn", async (t) => {
  const { store, interrupt, reattachActiveTurns, runPrompt, seenRequests, sent } = await withInterruptFixture(t);
  await interrupt(reattachActiveTurns);
  const deliver = sent.push.bind(sent);
  sent.push = (message) => {
    if (message.text === "Started turn turn-2") throw new Error("Fixture start notice rejected");
    return deliver(message);
  };

  await runPrompt("oc_chat", "another prompt", makeIdentity("oc_chat", "om_second"));

  assert.equal(seenRequests.at(-1), "GET /v1/threads/thr-1/events?since_seq=3");
  assert.equal(sent.at(-1).text, "Turn completed.");
  assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
});

for (const command of ["/new", "/resume thr-2"]) {
  test(`interrupt does not overwrite the turn cursor after ${command} rebinds the chat`, async (t) => {
    const { store, handleCommand, interrupt } = await withInterruptFixture(t);
    if (command !== "/new") await store.recordThreadOwner("oc_chat", "thr-2");

    let rebound;
    await interrupt(async () => {
      await handleCommand("oc_chat", feishuLib.parseCommand(command), makeIdentity());
      rebound = await store.patchChat("oc_chat", {
        activeTurnId: command === "/new" ? null : "turn-2",
        updatedAt: "2000-01-02T00:00:00.000Z"
      });
    });

    assert.equal(rebound.threadId, "thr-2");
    assert.deepEqual(await store.getChat("oc_chat"), rebound);
  });
}

test("interrupt does not overwrite a newer active turn on the same thread", async (t) => {
  const { store, interrupt } = await withInterruptFixture(t);
  let newerCursor;
  await interrupt(async () => {
    newerCursor = await store.patchChat("oc_chat", { activeTurnId: "turn-2", lastSeq: 4 });
  });

  assert.deepEqual(await store.getChat("oc_chat"), newerCursor);
});

test("interrupt requests cancellation of an unwatched runtime turn without tracking it", async (t) => {
  const { store, interrupt, seenRequests, sent } = await withInterruptFixture(t, null);
  const before = await store.getChat("oc_chat");

  await interrupt();

  assert.deepEqual(seenRequests, [
    "GET /v1/threads/thr-1",
    "POST /v1/threads/thr-1/turns/turn-1/interrupt"
  ]);
  assert.deepEqual(await store.getChat("oc_chat"), before);
  assert.deepEqual(sent.map(({ text }) => text), ["Interrupt requested for turn-1"]);
});

test("interrupt refreshes only updatedAt for a turn that is still tracked", async (t) => {
  const { store, interrupt } = await withInterruptFixture(t);
  const before = await store.getChat("oc_chat");

  await interrupt();

  const { updatedAt, ...state } = await store.getChat("oc_chat");
  assert.ok(Date.parse(updatedAt) > Date.parse(before.updatedAt));
  assert.deepEqual({ ...state, updatedAt: before.updatedAt }, before);
});

test("sendText honors pinned replyToMessageId even after chat replyToMessageId changes", async (t) => {
  const { store } = await withStore(t, async (s) => {
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      replyToMessageId: "om_newer"
    });
  });

  const repliedTo = [];
  const createdFor = [];
  const { sendText } = loadFunctions(["sendText"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    config: { maxReplyChars: 3500 },
    client: {
      im: {
        v1: {
          message: {
            reply: async ({ path: p }) => {
              repliedTo.push(p.message_id);
              return { code: 0 };
            },
            create: async ({ data }) => {
              createdFor.push(data.receive_id);
              return { code: 0 };
            }
          }
        }
      }
    }
  });

  await sendText("oc_chat", "pinned reply", { replyToMessageId: "om_orig" });
  await sendText("oc_chat", "chat level", { replyToMessageId: null });
  await sendText("oc_chat", "default reply");

  assert.deepEqual(repliedTo, ["om_orig", "om_newer"]);
  assert.deepEqual(createdFor, ["oc_chat"]);
});

test("reattach runs per-chat recoveries concurrently without head-of-line blocking", async (t) => {
  let slowStreamOpened;
  const slowOpened = new Promise((resolve) => {
    slowStreamOpened = resolve;
  });
  let releaseSlowStream;
  const slowGate = new Promise((resolve) => {
    releaseSlowStream = resolve;
  });
  let fastDelivered;
  const fastDone = new Promise((resolve) => {
    fastDelivered = resolve;
  });

  const seenRequests = [];
  const runtime = await withRuntime(t, async (req, res) => {
    seenRequests.push(`${req.method} ${req.url}`);
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-slow") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-slow",
        latest_seq: 1,
        turns: [{ id: "turn-slow", status: "in_progress" }]
      }));
      return;
    }
    if (req.url === "/v1/threads/thr-fast") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-fast",
        latest_seq: 3,
        turns: [{ id: "turn-fast", status: "completed" }]
      }));
      return;
    }
    if (req.url === "/v1/threads/thr-slow/events?since_seq=1") {
      res.setHeader("content-type", "text/event-stream");
      res.flushHeaders();
      slowStreamOpened();
      await slowGate;
      const events = [
        { seq: 2, thread_id: "thr-slow", turn_id: "turn-slow", event: "item.delta", payload: { kind: "agent_message", delta: "slow reply" } },
        { seq: 3, thread_id: "thr-slow", turn_id: "turn-slow", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ];
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    if (req.url === "/v1/threads/thr-fast/events?since_seq=1") {
      res.setHeader("content-type", "text/event-stream");
      const events = [
        { seq: 2, thread_id: "thr-fast", turn_id: "turn-fast", event: "item.delta", payload: { kind: "agent_message", delta: "fast reply" } },
        { seq: 3, thread_id: "thr-fast", turn_id: "turn-fast", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ];
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_slow", "thr-slow");
    await s.recordThreadOwner("oc_fast", "thr-fast");
    await s.setChat("oc_slow", {
      threadId: "thr-slow",
      activeTurnId: "turn-slow",
      activeReplyToMessageId: "om_slow",
      lastSeq: 1,
      responseText: "",
      authorizedIdentity: makeIdentity("oc_slow", "om_slow")
    });
    await s.setChat("oc_fast", {
      threadId: "thr-fast",
      activeTurnId: "turn-fast",
      activeReplyToMessageId: "om_fast",
      lastSeq: 1,
      responseText: "",
      authorizedIdentity: makeIdentity("oc_fast", "om_fast")
    });
  });

  const sent = [];
  const activeTurnTasks = new Map();
  const { reattachActiveTurns } = loadFunctions(["reattachActiveTurns", "streamTurnEvents"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: runtime.runtimeJson,
    authHeaders: runtime.authHeaders,
    config: {
      runtimeUrl: runtime.runtimeUrl,
      allowlist: ["oc_slow", "oc_fast"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000
    },
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
      if (chatId === "oc_fast" && text === "fast reply") {
        fastDelivered();
      }
    }
  });

  const firstRun = reattachActiveTurns();
  try {
    await Promise.race([
      Promise.all([slowOpened, fastDone]),
      new Promise((_, reject) => setTimeout(
        () => reject(new Error("timed out waiting for fast chat delivery while slow stream stayed open")),
        3000
      ).unref())
    ]);

    assert.equal((await store.getChat("oc_slow")).activeTurnId, "turn-slow");
    assert.equal(activeTurnTasks.has("oc_slow"), true);

    await reattachActiveTurns();
    assert.equal(
      seenRequests.filter((request) => request === "GET /v1/threads/thr-slow").length,
      1
    );
  } finally {
    releaseSlowStream();
  }
  await firstRun;

  assert.equal((await store.getChat("oc_fast")).activeTurnId, null);
  assert.equal((await store.getChat("oc_slow")).activeTurnId, null);
  assert.equal(activeTurnTasks.size, 0);
  assert.ok(sent.some((msg) => msg.chatId === "oc_fast" && msg.text === "fast reply" && msg.options.replyToMessageId === "om_fast"));
  assert.ok(sent.some((msg) => msg.chatId === "oc_slow" && msg.text === "slow reply" && msg.options.replyToMessageId === "om_slow"));
});

for (const rebindKind of ["new", "resume"]) {
  test(`/${rebindKind} retires an in-flight recovery task so the rebound thread accepts prompts`, async (t) => {
    let slowOpenedResolve;
    let slowClosedResolve;
    let releaseSlowStream;
    let slowStreamClosedBeforeRelease = false;
    const slowOpened = new Promise((resolve) => { slowOpenedResolve = resolve; });
    const slowClosed = new Promise((resolve) => { slowClosedResolve = resolve; });
    const slowHold = new Promise((resolve) => { releaseSlowStream = resolve; });

    const runtime = await withRuntime(t, async (req, res) => {
      res.setHeader("connection", "close");
      if (req.url === "/v1/threads/thr-1") {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({
          id: "thr-1",
          latest_seq: 1,
          turns: [{ id: "turn-1", status: "in_progress" }]
        }));
        return;
      }
      if (req.url === "/v1/threads/thr-1/events?since_seq=1") {
        res.setHeader("content-type", "text/event-stream");
        res.write(": waiting\n\n");
        req.on("close", () => {
          if (!res.writableEnded) {
            slowStreamClosedBeforeRelease = true;
            slowClosedResolve();
          }
          releaseSlowStream();
        });
        slowOpenedResolve();
        await slowHold;
        if (!res.writableEnded) {
          res.end();
        }
        return;
      }
      if (req.method === "POST" && req.url === "/v1/threads") {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ id: "thr-2" }));
        return;
      }
      if (req.url === "/v1/threads/thr-2") {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ id: "thr-2", latest_seq: 0, turns: [] }));
        return;
      }
      if (req.method === "POST" && req.url === "/v1/threads/thr-2/turns") {
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ turn: { id: "turn-2", thread_id: "thr-2" } }));
        return;
      }
      if (req.url === "/v1/threads/thr-2/events?since_seq=0") {
        res.setHeader("content-type", "text/event-stream");
        const events = [
          { seq: 1, thread_id: "thr-2", turn_id: "turn-2", event: "item.delta", payload: { kind: "agent_message", delta: "fresh thread reply" } },
          { seq: 2, thread_id: "thr-2", turn_id: "turn-2", event: "turn.completed", payload: { turn: { status: "completed" } } }
        ];
        res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
        return;
      }
      res.statusCode = 404;
      res.end("{}");
    });

    const { store } = await withStore(t, async (s) => {
      await s.recordThreadOwner("oc_chat", "thr-1");
      if (rebindKind === "resume") {
        await s.recordThreadOwner("oc_chat", "thr-2");
      }
      await s.setChat("oc_chat", {
        threadId: "thr-1",
        activeTurnId: "turn-1",
        activeReplyToMessageId: "om_old",
        lastSeq: 1,
        responseText: "",
        authorizedIdentity: makeIdentity("oc_chat", "om_old")
      });
    });

    const sent = [];
    const activeTurnTasks = new Map();
    const { reattachActiveTurns, ensureThread, resumeThread, runPrompt } = loadFunctions(
      ["reattachActiveTurns", "streamTurnEvents", "ensureThread", "resumeThread", "runPrompt", "turnActor"],
      {
        ...bridgeCore,
        ...feishuLib,
        threadStore: store,
        activeTurnTasks,
        runtimeJson: runtime.runtimeJson,
        authHeaders: runtime.authHeaders,
        FEISHU_SYSTEM_PROMPT: "fixture prompt",
        config: {
          runtimeUrl: runtime.runtimeUrl,
          allowlist: ["oc_chat"],
          allowGroups: false,
          allowUnlisted: false,
          maxReplyChars: 3500,
          turnTimeoutMs: 5000,
          model: "auto"
        },
        sendText: async (chatId, text, options) => {
          sent.push({ chatId, text, options });
        }
      }
    );

    const recovery = reattachActiveTurns();
    try {
      await Promise.race([
        slowOpened,
        new Promise((_, reject) => setTimeout(() => reject(new Error("timed out waiting for slow recovery stream")), 3000).unref())
      ]);
      assert.equal(activeTurnTasks.has("oc_chat"), true);

      if (rebindKind === "new") {
        await ensureThread("oc_chat", { forceNew: true });
      } else {
        await resumeThread("oc_chat", "thr-2");
      }
      assert.equal(activeTurnTasks.has("oc_chat"), false);

      await Promise.race([
        slowClosed,
        new Promise((_, reject) => setTimeout(() => reject(new Error("timed out waiting for retired stream abort")), 3000).unref())
      ]);
      assert.equal(slowStreamClosedBeforeRelease, true);

      await runPrompt("oc_chat", "hello on thr-2", makeIdentity("oc_chat", "om_new"));
    } finally {
      releaseSlowStream();
    }
    await recovery;

    assert.equal((await store.getChat("oc_chat")).threadId, "thr-2");
    assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
    assert.equal(activeTurnTasks.size, 0);
    assert.ok(sent.some((msg) => msg.text === "fresh thread reply" && msg.options?.replyToMessageId === "om_new"));
    assert.equal(sent.some((msg) => msg.text.includes("already has an active turn")), false);
    assert.equal(sent.some((msg) => msg.text.includes("timed out")), false);
  });
}

test("/resume targeting the current thread keeps its in-flight recovery and delivers the reply", async (t) => {
  let slowOpenedResolve;
  let releaseSlowStream;
  const slowOpened = new Promise((resolve) => { slowOpenedResolve = resolve; });
  const slowHold = new Promise((resolve) => { releaseSlowStream = resolve; });

  const runtime = await withRuntime(t, async (req, res) => {
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-1") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-1",
        latest_seq: 1,
        turns: [{ id: "turn-1", status: "in_progress" }]
      }));
      return;
    }
    if (req.url === "/v1/threads/thr-1/events?since_seq=1") {
      res.setHeader("content-type", "text/event-stream");
      res.write(": waiting\n\n");
      slowOpenedResolve();
      await slowHold;
      const events = [
        { seq: 2, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "still delivered" } },
        { seq: 3, thread_id: "thr-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ];
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      activeReplyToMessageId: "om_orig",
      lastSeq: 1,
      responseText: "",
      authorizedIdentity: makeIdentity("oc_chat", "om_orig")
    });
  });

  const sent = [];
  const activeTurnTasks = new Map();
  const { reattachActiveTurns, resumeThread } = loadFunctions(
    ["reattachActiveTurns", "streamTurnEvents", "resumeThread"],
    {
      ...bridgeCore,
      ...feishuLib,
      threadStore: store,
      activeTurnTasks,
      runtimeJson: runtime.runtimeJson,
      authHeaders: runtime.authHeaders,
      config: {
        runtimeUrl: runtime.runtimeUrl,
        allowlist: ["oc_chat"],
        allowGroups: false,
        allowUnlisted: false,
        maxReplyChars: 3500,
        turnTimeoutMs: 5000
      },
      sendText: async (chatId, text, options) => {
        sent.push({ chatId, text, options });
      }
    }
  );

  const recovery = reattachActiveTurns();
  try {
    await Promise.race([
      slowOpened,
      new Promise((_, reject) => setTimeout(() => reject(new Error("timed out waiting for recovery stream")), 3000).unref())
    ]);
    await resumeThread("oc_chat", "thr-1");
    assert.equal(activeTurnTasks.has("oc_chat"), true);
    assert.equal((await store.getChat("oc_chat")).activeTurnId, "turn-1");
  } finally {
    releaseSlowStream();
  }
  await recovery;

  assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
  assert.ok(sent.some((msg) => msg.text === "still delivered" && msg.options?.replyToMessageId === "om_orig"));
});

test("/resume targeting the current thread clears a stale cursor when no observer owns it", async (t) => {
  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-1") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-1",
        latest_seq: 5,
        turns: [{ id: "turn-1", status: "completed" }]
      }));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: "turn-1",
      activeReplyToMessageId: "om_old",
      lastSeq: 2,
      responseText: "partial",
      authorizedIdentity: makeIdentity("oc_chat", "om_old")
    });
  });

  const sent = [];
  const activeTurnTasks = new Map();
  const { resumeThread } = loadFunctions(["resumeThread"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: runtime.runtimeJson,
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  await resumeThread("oc_chat", "thr-1");

  const finalState = await store.getChat("oc_chat");
  assert.equal(finalState.threadId, "thr-1");
  assert.equal(finalState.activeTurnId, null);
  assert.equal(finalState.lastSeq, 5);
  assert.equal(finalState.responseText, "");
  assert.deepEqual(sent, [{ chatId: "oc_chat", text: "Resumed thread thr-1", options: undefined }]);
});

for (const pauseStage of ["preflight", "submit"]) {
  test(`/resume targeting the current thread preserves an in-flight prompt during ${pauseStage} and delivers its reply`, async (t) => {
    let stageEnteredResolve;
    let releaseStage;
    let detailGets = 0;
    const stageEntered = new Promise((resolve) => { stageEnteredResolve = resolve; });
    const stageGate = new Promise((resolve) => { releaseStage = resolve; });

    const runtime = await withRuntime(t, async (req, res) => {
      res.setHeader("connection", "close");
      if (req.url === "/v1/threads/thr-1") {
        detailGets += 1;
        if (pauseStage === "preflight" && detailGets === 1) {
          stageEnteredResolve();
          await stageGate;
        }
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ id: "thr-1", latest_seq: 0, turns: [] }));
        return;
      }
      if (req.method === "POST" && req.url === "/v1/threads/thr-1/turns") {
        if (pauseStage === "submit") {
          stageEnteredResolve();
          await stageGate;
        }
        res.setHeader("content-type", "application/json");
        res.end(JSON.stringify({ turn: { id: "turn-1", thread_id: "thr-1" } }));
        return;
      }
      if (req.url === "/v1/threads/thr-1/events?since_seq=0") {
        res.setHeader("content-type", "text/event-stream");
        const events = [
          { seq: 1, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "submitted reply" } },
          { seq: 2, thread_id: "thr-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { status: "completed" } } }
        ];
        res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
        return;
      }
      res.statusCode = 404;
      res.end("{}");
    });

    const { store } = await withStore(t, async (s) => {
      await s.recordThreadOwner("oc_chat", "thr-1");
      await s.setChat("oc_chat", {
        threadId: "thr-1",
        activeTurnId: null,
        activeReplyToMessageId: null,
        lastSeq: 0,
        responseText: "",
        authorizedIdentity: makeIdentity("oc_chat", "om_submit")
      });
    });

    const sent = [];
    const activeTurnTasks = new Map();
    const { runPrompt, resumeThread } = loadFunctions(
      ["ensureThread", "turnActor", "runPrompt", "streamTurnEvents", "resumeThread"],
      {
        ...bridgeCore,
        ...feishuLib,
        threadStore: store,
        activeTurnTasks,
        runtimeJson: runtime.runtimeJson,
        authHeaders: runtime.authHeaders,
        FEISHU_SYSTEM_PROMPT: "fixture prompt",
        config: {
          runtimeUrl: runtime.runtimeUrl,
          allowlist: ["oc_chat"],
          allowGroups: false,
          allowUnlisted: false,
          maxReplyChars: 3500,
          turnTimeoutMs: 5000,
          model: "auto"
        },
        sendText: async (chatId, text, options) => {
          sent.push({ chatId, text, options });
        }
      }
    );

    const promptRun = runPrompt("oc_chat", "submit work", makeIdentity("oc_chat", "om_submit"));
    try {
      await Promise.race([
        stageEntered,
        new Promise((_, reject) => setTimeout(() => reject(new Error(`timed out waiting for ${pauseStage}`)), 3000).unref())
      ]);
      await resumeThread("oc_chat", "thr-1");
      assert.equal(activeTurnTasks.has("oc_chat"), true);
    } finally {
      releaseStage();
    }
    await promptRun;

    assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
    assert.ok(sent.some((msg) => msg.text === "submitted reply" && msg.options?.replyToMessageId === "om_submit"));
  });
}

test("/resume targeting a newly created thread during its binding save preserves the first prompt", async (t) => {
  let setChatEnteredResolve;
  let releaseSetChat;
  const setChatEntered = new Promise((resolve) => { setChatEnteredResolve = resolve; });
  const setChatGate = new Promise((resolve) => { releaseSetChat = resolve; });

  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    if (req.method === "POST" && req.url === "/v1/threads") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ id: "thr-first" }));
      return;
    }
    if (req.url === "/v1/threads/thr-first") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ id: "thr-first", latest_seq: 0, turns: [] }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/threads/thr-first/turns") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({ turn: { id: "turn-first", thread_id: "thr-first" } }));
      return;
    }
    if (req.url === "/v1/threads/thr-first/events?since_seq=0") {
      res.setHeader("content-type", "text/event-stream");
      const events = [
        { seq: 1, thread_id: "thr-first", turn_id: "turn-first", event: "item.delta", payload: { kind: "agent_message", delta: "first prompt reply" } },
        { seq: 2, thread_id: "thr-first", turn_id: "turn-first", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ];
      res.end(events.map((e) => `data: ${JSON.stringify(e)}\n\n`).join(""));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t);
  const originalSetChat = store.setChat.bind(store);
  let pausedOnce = false;
  store.setChat = async (chatId, state) => {
    if (!pausedOnce && state?.threadId === "thr-first") {
      pausedOnce = true;
      store.data.chats[chatId] = state;
      setChatEnteredResolve();
      await setChatGate;
      await store.save();
      return state;
    }
    return originalSetChat(chatId, state);
  };

  const sent = [];
  const activeTurnTasks = new Map();
  const { runPrompt, resumeThread } = loadFunctions(
    ["ensureThread", "turnActor", "runPrompt", "streamTurnEvents", "resumeThread"],
    {
      ...bridgeCore,
      ...feishuLib,
      threadStore: store,
      activeTurnTasks,
      runtimeJson: runtime.runtimeJson,
      authHeaders: runtime.authHeaders,
      FEISHU_SYSTEM_PROMPT: "fixture prompt",
      config: {
        runtimeUrl: runtime.runtimeUrl,
        allowlist: ["oc_chat"],
        allowGroups: false,
        allowUnlisted: false,
        maxReplyChars: 3500,
        turnTimeoutMs: 5000,
        model: "auto"
      },
      sendText: async (chatId, text, options) => {
        sent.push({ chatId, text, options });
      }
    }
  );

  const promptRun = runPrompt("oc_chat", "first prompt", makeIdentity("oc_chat", "om_first"));
  try {
    await Promise.race([
      setChatEntered,
      new Promise((_, reject) => setTimeout(() => reject(new Error("timed out waiting for binding save")), 3000).unref())
    ]);
    await resumeThread("oc_chat", "thr-first");
    assert.equal(activeTurnTasks.has("oc_chat"), true);
  } finally {
    releaseSetChat();
  }
  await promptRun;

  assert.equal((await store.getChat("oc_chat")).threadId, "thr-first");
  assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
  assert.ok(sent.some((msg) => msg.text === "first prompt reply" && msg.options?.replyToMessageId === "om_first"));
});

test("handleIncomingMessage gates non-text messages behind group, allowlist, and deduplication checks", async (t) => {
  const { store } = await withStore(t);
  const sent = [];
  const commands = [];
  let failSend = false;
  const config = {
    allowlist: ["oc_allowed"],
    allowGroups: false,
    allowUnlisted: false,
    requirePrefixInGroup: true,
    groupPrefix: "/ds"
  };
  const { handleIncomingMessage } = loadFunctions(["handleIncomingMessage"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    seenReplyOnlyMessages: new Set(),
    config,
    handleCommand: async (chatId, command) => {
      commands.push({ chatId, command });
    },
    sendText: async (chatId, text, options) => {
      if (failSend) throw new Error("delivery failed");
      sent.push({ chatId, text, options });
    }
  });

  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_group" } },
    message: { chat_id: "oc_group", message_id: "om_g1", chat_type: "group", message_type: "image", content: "{}" }
  });
  assert.equal(sent.length, 0);

  config.allowGroups = true;
  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_group" } },
    message: { chat_id: "oc_group", message_id: "om_g2", chat_type: "group", message_type: "image", content: "{}" }
  });
  assert.equal(sent.length, 0);

  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_stranger" } },
    message: { chat_id: "oc_stranger", message_id: "om_unauth", chat_type: "p2p", message_type: "image", content: "{}" }
  });
  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_stranger" } },
    message: { chat_id: "oc_stranger", message_id: "om_unauth", chat_type: "p2p", message_type: "image", content: "{}" }
  });
  assert.equal(sent.length, 1);
  assert.match(sent[0].text, /not in CODEWHALE_CHAT_ALLOWLIST/);
  assert.deepEqual(sent[0].options, { replyToMessageId: "om_unauth" });

  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: { chat_id: "oc_allowed", message_id: "om_ok_img", chat_type: "p2p", message_type: "image", content: "{}" }
  });
  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: { chat_id: "oc_allowed", message_id: "om_ok_img", chat_type: "p2p", message_type: "image", content: "{}" }
  });
  assert.equal(sent.length, 2);
  assert.equal(sent[1].text, "Only text messages are supported in this first bridge.");
  assert.deepEqual(sent[1].options, { replyToMessageId: "om_ok_img" });

  failSend = true;
  for (let i = 0; i < 205; i += 1) {
    await assert.rejects(
      handleIncomingMessage({
        sender: { sender_id: { open_id: "ou_stranger" } },
        message: { chat_id: "oc_stranger", message_id: `om_fail_${i}`, chat_type: "p2p", message_type: "image", content: "{}" }
      }),
      /delivery failed/
    );
  }
  failSend = false;
  await handleIncomingMessage({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: { chat_id: "oc_allowed", message_id: "om_status_ok", chat_type: "p2p", message_type: "text", content: JSON.stringify({ text: "/status" }) }
  });
  assert.equal(commands.length, 1);
  assert.equal(commands[0].chatId, "oc_allowed");
  assert.equal(commands[0].command.name, "status");

  const { store: upgradeStore } = await withStore(t, async (s) => {
    for (let i = 0; i < 200; i += 1) {
      s.data.inflight[`om_legacy_${i}`] = "2026-01-01T00:00:00.000Z";
    }
    await s.save();
  });
  const upgradeSent = [];
  const upgradeCommands = [];
  const upgradeSeen = new Set();
  const { handleIncomingMessage: handleUpgraded } = loadFunctions(["handleIncomingMessage"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: upgradeStore,
    seenReplyOnlyMessages: upgradeSeen,
    config,
    handleCommand: async (chatId, command) => {
      upgradeCommands.push({ chatId, command });
    },
    sendText: async (chatId, text, options) => {
      upgradeSent.push({ chatId, text, options });
    }
  });
  await assert.rejects(
    handleUpgraded({
      sender: { sender_id: { open_id: "ou_alice" } },
      message: { chat_id: "oc_allowed", message_id: "om_blocked", chat_type: "p2p", message_type: "text", content: JSON.stringify({ text: "/status" }) }
    }),
    /Too many unfinished bridge messages/
  );
  await handleUpgraded({
    sender: { sender_id: { open_id: "ou_stranger" } },
    message: { chat_id: "oc_stranger", message_id: "om_legacy_0", chat_type: "p2p", message_type: "text", content: JSON.stringify({ text: "hello" }) }
  });
  assert.equal(Object.hasOwn(upgradeStore.data.inflight, "om_legacy_0"), false);
  assert.equal(upgradeStore.data.messages.includes("om_legacy_0"), true);
  assert.equal(upgradeSent.length, 1);
  upgradeSeen.clear();
  await handleUpgraded({
    sender: { sender_id: { open_id: "ou_stranger" } },
    message: { chat_id: "oc_stranger", message_id: "om_legacy_0", chat_type: "p2p", message_type: "text", content: JSON.stringify({ text: "hello" }) }
  });
  assert.equal(upgradeSent.length, 1);
  await handleUpgraded({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: { chat_id: "oc_allowed", message_id: "om_unblocked", chat_type: "p2p", message_type: "text", content: JSON.stringify({ text: "/status" }) }
  });
  assert.equal(upgradeCommands.length, 1);
  assert.equal(upgradeCommands[0].command.name, "status");
});

test("compactThread refuses missing threads or active turns and handles 409 conflicts cleanly", async (t) => {
  let createCalls = 0;
  let compactStatus = 409;
  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    res.setHeader("content-type", "application/json");
    if (req.method === "POST" && req.url === "/v1/threads") {
      createCalls += 1;
      res.end(JSON.stringify({ id: "thr-new" }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/threads/thr-1/compact") {
      if (compactStatus === 409) {
        res.statusCode = 409;
        res.end(JSON.stringify({ error: { message: "Thread already has an active turn" } }));
        return;
      }
      res.end(JSON.stringify({ turn: { id: "turn-cmp" } }));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t);
  const sent = [];
  const activeTurnTasks = new Map();
  const { compactThread } = loadFunctions(["compactThread"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: runtime.runtimeJson,
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c1"));
  assert.equal(createCalls, 0);
  assert.equal(sent.at(-1)?.text, "No runtime thread recorded for this chat.");

  await store.recordThreadOwner("oc_chat", "thr-1");
  await store.setChat("oc_chat", { threadId: "thr-1", activeTurnId: "turn-1", lastSeq: 1 });
  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c2"));
  assert.match(sent.at(-1)?.text || "", /already has an active turn/);

  await store.patchChat("oc_chat", { activeTurnId: null });
  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c3"));
  assert.equal(sent.at(-1)?.text, "Thread already has an active turn. Wait for it to finish or send /interrupt.");

  compactStatus = 200;
  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c4"));
  assert.equal(sent.at(-1)?.text, "Compaction started: turn-cmp");
});

test("runPrompt reports 409 active turn conflicts cleanly and sendText skips whitespace-only chunks", async (t) => {
  const runtime = await withRuntime(t, (req, res) => {
    res.setHeader("connection", "close");
    res.setHeader("content-type", "application/json");
    if (req.url === "/v1/threads/thr-1") {
      res.end(JSON.stringify({ id: "thr-1", latest_seq: 0, turns: [] }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/threads/thr-1/turns") {
      res.statusCode = 409;
      res.end(JSON.stringify({ error: { message: "Thread already has an active command" } }));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", { threadId: "thr-1", activeTurnId: null, lastSeq: 0 });
  });
  const sent = [];
  const activeTurnTasks = new Map();
  const { runPrompt } = loadFunctions(["ensureThread", "turnActor", "runPrompt"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: runtime.runtimeJson,
    config: { model: "auto", mode: "agent", allowShell: true, trustMode: false, autoApprove: false },
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  await runPrompt("oc_chat", "hello", makeIdentity("oc_chat", "om_409"));
  assert.equal(activeTurnTasks.has("oc_chat"), false);
  assert.equal(sent.length, 1);
  assert.equal(sent[0].text, "Thread already has an active turn. Wait for it to finish, then resend your message.");
  assert.deepEqual(sent[0].options, { replyToMessageId: "om_409" });

  const delivered = [];
  const { sendText } = loadFunctions(["sendText"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    config: { maxReplyChars: 10 },
    client: {
      im: {
        v1: {
          message: {
            reply: async ({ data }) => {
              delivered.push(JSON.parse(data.content).text);
              return { code: 0 };
            },
            create: async ({ data }) => {
              delivered.push(JSON.parse(data.content).text);
              return { code: 0 };
            }
          }
        }
      }
    }
  });
  await sendText("oc_chat", `${"a".repeat(9)}\n\n${"b".repeat(9)}`, { replyToMessageId: "om_ws" });
  assert.ok(delivered.length >= 2);
  for (const text of delivered) {
    assert.ok(text.trim().length > 0, `blank chunk delivered: ${JSON.stringify(text)}`);
  }
});
