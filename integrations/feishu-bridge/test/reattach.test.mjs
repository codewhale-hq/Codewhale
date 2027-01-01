import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import * as bridgeCore from "../../bridge-core/src/lib.mjs";
import { startStub } from "../../bridge-core/test/support/stub-server.mjs";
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
  let compactCalls = 0;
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
      compactCalls += 1;
      if (compactStatus === 409) {
        res.statusCode = 409;
        res.end(JSON.stringify({ error: { message: "Thread already has an active command" } }));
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
  const { compactThread, handleCommand } = loadFunctions(["compactThread", "handleCommand"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: runtime.runtimeJson,
    sendText: async (chatId, text, options) => {
      sent.push({ chatId, text, options });
    }
  });

  const lastSent = () => ({ text: sent.at(-1)?.text, options: sent.at(-1)?.options });
  const busy = "This chat already has an active turn or pending reply delivery. Wait for it to finish or send /interrupt.";

  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c1"));
  assert.equal(createCalls, 0);
  assert.deepEqual(lastSent(), {
    text: "No runtime thread recorded for this chat.",
    options: { replyToMessageId: "om_c1" }
  });

  await store.recordThreadOwner("oc_chat", "thr-1");
  await store.setChat("oc_chat", { threadId: "thr-1", activeTurnId: "turn-1", lastSeq: 1 });
  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c2"));
  assert.deepEqual(lastSent(), { text: busy, options: { replyToMessageId: "om_c2" } });
  assert.equal(compactCalls, 0);

  await store.patchChat("oc_chat", { activeTurnId: null });
  activeTurnTasks.set("oc_chat", {});
  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c3"));
  assert.deepEqual(lastSent(), { text: busy, options: { replyToMessageId: "om_c3" } });
  assert.equal(compactCalls, 0);
  activeTurnTasks.clear();

  await store.setChat("oc_other", { threadId: "thr-1", activeTurnId: null, lastSeq: 1 });
  await assert.rejects(
    compactThread("oc_other", makeIdentity("oc_other", "om_other")),
    bridgeCore.ThreadOwnershipError
  );
  assert.equal(compactCalls, 0);

  await compactThread("oc_chat", makeIdentity("oc_chat", "om_c4"));
  assert.deepEqual(lastSent(), {
    text: "This thread is busy with another turn or command. Wait for it to finish, then send /compact again.",
    options: { replyToMessageId: "om_c4" }
  });
  assert.equal(compactCalls, 1);

  compactStatus = 200;
  await handleCommand("oc_chat", feishuLib.parseCommand("/compact"), makeIdentity("oc_chat", "om_c5"));
  assert.deepEqual(lastSent(), {
    text: "Compaction started: turn-cmp",
    options: { replyToMessageId: "om_c5" }
  });
  assert.equal(compactCalls, 2);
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
  assert.equal(sent[0].text, "This thread is busy with another turn or command. Wait for it to finish, then resend your message.");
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
  const text = `${"a".repeat(9)}${"\n".repeat(25)}b`;
  assert.ok(bridgeCore.splitMessage(text, 10).some((chunk) => !chunk.trim()));
  await sendText("oc_chat", text, { replyToMessageId: "om_ws" });
  assert.deepEqual(delivered.map((chunk) => chunk.trim()), ["a".repeat(9), "b"]);
});

test("runPrompt stays silent when a 409 arrives after its task was cancelled", async (t) => {
  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", { threadId: "thr-1", activeTurnId: null, lastSeq: 0 });
  });
  const sent = [];
  const activeTurnTasks = new Map();
  let posts = 0;
  const { runPrompt } = loadFunctions(["ensureThread", "turnActor", "runPrompt"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    runtimeJson: async (_path, options) => {
      if (options?.method !== "POST") return { id: "thr-1", latest_seq: 0, turns: [] };
      posts += 1;
      activeTurnTasks.get("oc_chat").controller.abort();
      throw Object.assign(new Error("Thread already has an active turn"), { status: 409 });
    },
    config: { model: "auto" },
    sendText: async (chatId, text) => sent.push(text)
  });

  await runPrompt("oc_chat", "hello", makeIdentity("oc_chat", "om_cancelled")).catch(() => {});
  assert.equal(posts, 1);
  assert.deepEqual(sent, []);
});

function groupEvent(messageId, messageType, content, chatId = "oc_group") {
  return {
    sender: { sender_id: { open_id: "ou_alice" } },
    message: {
      chat_id: chatId,
      message_id: messageId,
      chat_type: "group",
      message_type: messageType,
      content: JSON.stringify(content)
    }
  };
}

test("a group rich text message is answered only when it carries the group prefix", async (t) => {
  const { store } = await withStore(t);
  const sent = [];
  const config = {
    allowlist: ["oc_group"],
    allowGroups: true,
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
    handleCommand: async () => assert.fail("rich text must not run a command"),
    sendText: async (chatId, text, options) => sent.push({ chatId, text, options })
  });
  const post = (text, title = "") => ({ title, content: [[{ tag: "text", text }]] });

  await handleIncomingMessage(groupEvent("om_plain", "post", post("lunch at noon?")));
  await handleIncomingMessage(groupEvent("om_near", "post", post("/dsx deploy")));
  await handleIncomingMessage(groupEvent("om_image", "image", { image_key: "/ds img" }));
  await handleIncomingMessage(groupEvent("om_file", "file", post("/ds deploy it")));
  await handleIncomingMessage(groupEvent("om_odd", "post", { title: 7, content: [null, [null, { tag: "text" }]] }));
  await handleIncomingMessage(groupEvent("om_null", "post", null));
  assert.deepEqual(sent, []);

  const notice = (messageId) => ({
    chatId: "oc_group",
    text: "Only text messages are supported in this first bridge.",
    options: { replyToMessageId: messageId }
  });
  await handleIncomingMessage(groupEvent("om_body", "post", post("/ds deploy it")));
  await handleIncomingMessage(groupEvent("om_title", "post", post("details", "/ds deploy it")));
  assert.deepEqual(sent, [notice("om_body"), notice("om_title")]);

  await handleIncomingMessage(groupEvent("om_unlisted", "post", post("/ds deploy it"), "oc_unlisted"));
  assert.match(sent.at(-1).text, /not in CODEWHALE_CHAT_ALLOWLIST/);

  config.allowGroups = false;
  await handleIncomingMessage(groupEvent("om_disabled", "post", post("/ds deploy it")));
  assert.equal(sent.length, 3);
});

test("refusals retry after a failed send, stay bounded, and notices reply to their own message", async (t) => {
  const { store } = await withStore(t, async (s) => {
    s.data.inflight.om_cut_off = "2026-01-01T00:00:00.000Z";
    await s.save();
  });
  const sent = [];
  const seenReplyOnlyMessages = new Set();
  let failSend = true;
  const { handleIncomingMessage } = loadFunctions(["handleIncomingMessage"], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    seenReplyOnlyMessages,
    config: { allowlist: ["oc_chat"], allowGroups: false, allowUnlisted: false },
    handleCommand: async () => {
      throw new bridgeCore.ThreadOwnershipError();
    },
    sendText: async (chatId, text, options) => {
      if (failSend) throw new Error("delivery failed");
      sent.push({ chatId, text, options });
    }
  });
  const event = (chatId, messageId, messageType = "text") => ({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: {
      chat_id: chatId,
      message_id: messageId,
      chat_type: "p2p",
      message_type: messageType,
      content: JSON.stringify({ text: "/compact" })
    }
  });

  await assert.rejects(handleIncomingMessage(event("oc_stranger", "om_retry")), /delivery failed/);
  failSend = false;
  await handleIncomingMessage(event("oc_stranger", "om_retry"));
  await handleIncomingMessage(event("oc_stranger", "om_retry"));
  assert.equal(sent.length, 1);
  assert.deepEqual(sent[0].options, { replyToMessageId: "om_retry" });

  await handleIncomingMessage(event("oc_chat", "om_not_owned"));
  assert.deepEqual(sent.at(-1), {
    chatId: "oc_chat",
    text: bridgeCore.THREAD_NOT_OWNED_MESSAGE,
    options: { replyToMessageId: "om_not_owned" }
  });

  await handleIncomingMessage(event("oc_chat", "om_cut_off"));
  assert.match(sent.at(-1).text, /^The bridge was interrupted while handling this message/);
  assert.deepEqual(sent.at(-1).options, { replyToMessageId: "om_cut_off" });

  for (let i = 0; i < 520; i += 1) {
    await handleIncomingMessage(event("oc_stranger", `om_many_${i}`, "image"));
  }
  assert.equal(seenReplyOnlyMessages.size, 500);
  assert.equal(seenReplyOnlyMessages.has("om_many_519"), true);
  assert.equal(seenReplyOnlyMessages.has("om_retry"), false);
});

async function withLostTurn(t, { tracked = true, turnTimeoutMs = 30000 } = {}) {
  const state = { lookupsFail: false, turnStatus: "completed", conflict: "No active turn on thread thr-1" };
  const requests = [];
  const runtime = await withRuntime(t, (req, res) => {
    const request = `${req.method} ${req.url}`;
    requests.push(request);
    const json = (status, body) => {
      res.writeHead(status, { "content-type": "application/json", connection: "close" });
      res.end(JSON.stringify(body));
    };
    if (request === "GET /v1/threads/thr-1") {
      if (state.recheckFails && requests.filter((item) => item === request).length > state.recheckFails) {
        return Promise.resolve(state.onRecheck?.()).then(() => json(503, { message: "runtime starting" }));
      }
      if (state.lookupsFail && requests.includes("POST /v1/threads/thr-1/turns/turn-1/interrupt")) {
        return json(503, { message: "runtime starting" });
      }
      return json(200, { id: "thr-1", latest_seq: 2, turns: [{ id: "turn-1", status: state.turnStatus }] });
    }
    if (request === "POST /v1/threads/thr-1/turns/turn-1/interrupt") {
      if (state.onInterrupt) state.onInterrupt();
      return json(409, { error: { message: state.conflict } });
    }
    if (request === "POST /v1/threads/thr-1/compact") return json(202, { turn: { id: "turn-cmp" } });
    if (request === "POST /v1/threads" || request === "GET /v1/threads/thr-2") {
      return json(200, { id: "thr-2", latest_seq: 0, turns: [] });
    }
    if (request.startsWith("GET /v1/threads/thr-1/events")) {
      res.writeHead(200, { "content-type": "text/event-stream", connection: "close" });
      if (state.turnStatus !== "completed") {
        res.flushHeaders();
        return;
      }
      res.end([
        { seq: 1, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "late answer" } },
        { seq: 2, thread_id: "thr-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { status: "completed" } } }
      ].map((record) => `data: ${JSON.stringify(record)}\n\n`).join(""));
      return;
    }
    json(404, {});
  });
  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-1");
    await s.setChat("oc_chat", {
      threadId: "thr-1",
      activeTurnId: tracked ? "turn-1" : null,
      activeReplyToMessageId: tracked ? "om_first" : null,
      lastSeq: 0,
      responseText: "",
      authorizedIdentity: makeIdentity()
    });
  });
  const sent = [];
  const activeTurnTasks = new Map();
  const { handleIncomingMessage } = loadFunctions([
    "handleIncomingMessage", "handleCommand", "compactThread", "interruptActiveTurn",
    "reattachActiveTurns", "streamTurnEvents", "resumeThread", "ensureThread"
  ], {
    ...bridgeCore,
    ...feishuLib,
    threadStore: store,
    activeTurnTasks,
    FEISHU_SYSTEM_PROMPT: "test prompt",
    seenReplyOnlyMessages: new Set(),
    runtimeJson: runtime.runtimeJson,
    authHeaders: runtime.authHeaders,
    config: {
      runtimeUrl: runtime.runtimeUrl,
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs
    },
    sendText: async (chatId, text, options) => sent.push({ text, options })
  });
  const say = async (text, messageId) => {
    const before = sent.length;
    await handleIncomingMessage({
      sender: { sender_id: { open_id: "ou_alice" } },
      message: {
        chat_id: "oc_chat",
        message_id: messageId,
        chat_type: "p2p",
        message_type: "text",
        content: JSON.stringify({ text })
      }
    });
    return sent.slice(before);
  };
  return { state, requests, store, activeTurnTasks, say };
}

const UNCONFIRMED = "Turn turn-1 could not be interrupted, and its result is not confirmed yet. Send /interrupt to try again, or /new to start over.";

for (const conflict of [
  "No active turn on thread thr-1",
  "Turn turn-1 is not active on thread thr-1",
  "Thread is not loaded"
]) {
  test(`/interrupt delivers the saved answer and frees the chat after "${conflict}"`, async (t) => {
    const { state, store, requests, say } = await withLostTurn(t);
    state.conflict = conflict;

    assert.match((await say("/compact", "om_c1"))[0].text, /already has an active turn/);
    assert.equal(requests.length, 0);

    assert.deepEqual(await say("/interrupt", "om_i1"), [
      { text: "late answer", options: { replyToMessageId: "om_first" } },
      { text: "Turn turn-1 is no longer running.", options: { replyToMessageId: "om_i1" } }
    ]);
    assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
    assert.deepEqual(store.data.inflight, {});

    assert.equal((await say("/compact", "om_c2"))[0].text, "Compaction started: turn-cmp");
  });
}

test("/interrupt does not claim the turn stopped when its result cannot be read", async (t) => {
  const { state, store, say } = await withLostTurn(t);
  state.lookupsFail = true;

  assert.deepEqual(await say("/interrupt", "om_i1"), [
    { text: UNCONFIRMED, options: { replyToMessageId: "om_i1" } }
  ]);
  assert.equal((await store.getChat("oc_chat")).activeTurnId, "turn-1");

  state.lookupsFail = false;
  assert.deepEqual((await say("/interrupt", "om_i2")).map(({ text }) => text), [
    "late answer",
    "Turn turn-1 is no longer running."
  ]);
});

test("/interrupt does not claim the turn stopped while the runtime still lists it as running", async (t) => {
  const { state, store, say } = await withLostTurn(t, { turnTimeoutMs: 200 });
  state.turnStatus = "in_progress";

  const replies = (await say("/interrupt", "om_i1")).map(({ text }) => text);
  assert.equal(replies[0], "Reattaching to active turn turn-1 from seq 0.");
  assert.match(replies[1], /^Turn observation timed out/);
  assert.equal(replies[2], UNCONFIRMED);
  assert.equal((await store.getChat("oc_chat")).activeTurnId, "turn-1");
});

for (const tracked of [true, false]) {
  test(`/interrupt says so when the runtime cannot be checked ${tracked ? "after the answer arrived" : "for an unrecorded turn"}`, async (t) => {
    const { state, store, say } = await withLostTurn(t, { tracked });
    if (!tracked) state.turnStatus = "in_progress";
    state.recheckFails = tracked ? 2 : 1;
    const unchecked = "Turn turn-1 could not be interrupted, and the runtime could not be checked just now. Send /interrupt to try again.";
    assert.deepEqual((await say("/interrupt", "om_i1")).map(({ text }) => text), tracked ? ["late answer", unchecked] : [unchecked]);
    assert.deepEqual(store.data.inflight, {});
  });
}

test("/interrupt stays silent when the chat moves during a failed check", async (t) => {
  const { state, store, say } = await withLostTurn(t);
  await store.recordThreadOwner("oc_chat", "thr-2");
  state.recheckFails = 2;
  state.onRecheck = () => store.patchChat("oc_chat", { threadId: "thr-2" });
  assert.deepEqual((await say("/interrupt", "om_i1")).map(({ text }) => text), ["late answer"]);
  assert.equal((await store.getChat("oc_chat")).threadId, "thr-2");
});

for (const command of ["/new", "/resume thr-2"]) {
  test(`/interrupt makes no claim about the old turn when ${command} moves the chat while it waits`, async (t) => {
    const { state, requests, store, say } = await withLostTurn(t);
    state.turnStatus = "in_progress";
    await store.recordThreadOwner("oc_chat", "thr-2");

    const interrupted = say("/interrupt", "om_i1");
    while (!requests.some((request) => request.includes("/events"))) await new Promise((resolve) => setTimeout(resolve, 5));
    await say(command, "om_m1");

    const texts = (await interrupted).map(({ text }) => text);
    assert.equal(texts[0], "Reattaching to active turn turn-1 from seq 0.");
    assert.ok(!texts.some((text) => text === UNCONFIRMED || text.endsWith("is no longer running.")), texts.join("\n"));
    assert.equal((await store.getChat("oc_chat")).threadId, "thr-2");
  });
}

test("/interrupt leaves a turn that is already being followed to its follower", async (t) => {
  const { activeTurnTasks, requests, say } = await withLostTurn(t);
  const follower = { threadId: "thr-1", observing: true };
  activeTurnTasks.set("oc_chat", follower);

  assert.deepEqual((await say("/interrupt", "om_i1")).map(({ text }) => text), [UNCONFIRMED]);
  assert.equal(activeTurnTasks.get("oc_chat"), follower);
  assert.ok(!requests.some((request) => request.includes("/events")));
});

test("/interrupt checks an unrecorded turn again before saying it stopped", async (t) => {
  const { state, say } = await withLostTurn(t, { tracked: false });
  state.turnStatus = "in_progress";
  assert.deepEqual((await say("/interrupt", "om_i1")).map(({ text }) => text), [UNCONFIRMED]);

  state.onInterrupt = () => {
    state.turnStatus = "completed";
  };
  assert.deepEqual((await say("/interrupt", "om_i2")).map(({ text }) => text), [
    "Turn turn-1 is no longer running."
  ]);
});

test("/interrupt still reports other conflicts as failures", async (t) => {
  const { state, say } = await withLostTurn(t);
  state.conflict = "thread permissions changed during update";
  await assert.rejects(say("/interrupt", "om_i1"), /thread permissions changed/);
});

test("the running bridge answers a repeated image message once", async (t) => {
  const stub = await startStub();
  const dir = await mkdtemp(path.join(tmpdir(), "cw-feishu-repeat-"));
  const registerUrl = new URL("../../bridge-core/test/support/register.mjs", import.meta.url).href;
  const child = spawn(process.execPath, ["--import", registerUrl, indexPath], {
    cwd: dir,
    stdio: "ignore",
    env: {
      PATH: process.env.PATH,
      FAKE_CHAT_URL: stub.url,
      CODEWHALE_RUNTIME_URL: stub.url,
      CODEWHALE_RUNTIME_TOKEN: "fixture-only",
      CODEWHALE_WORKSPACE: "/fixture",
      CODEWHALE_CHAT_ALLOWLIST: "oc_chat",
      FEISHU_APP_ID: "fixture-app",
      FEISHU_APP_SECRET: "fixture-only",
      FEISHU_THREAD_MAP_PATH: path.join(dir, "thread-map.json")
    }
  });
  t.after(async () => {
    if (child.exitCode === null && child.signalCode === null) {
      child.kill("SIGKILL");
      await once(child, "exit");
    }
    await stub.close();
    await rm(dir, { recursive: true, force: true });
  });
  const push = (messageId, messageType, text) => stub.state.inbound.feishu.push({
    sender: { sender_id: { open_id: "ou_alice" } },
    message: {
      chat_id: "oc_chat",
      message_id: messageId,
      chat_type: "p2p",
      message_type: messageType,
      content: JSON.stringify({ text })
    }
  });
  const replied = async (pattern) => {
    const deadline = Date.now() + 10000;
    while (!stub.state.replies.some(({ text }) => pattern.test(text))) {
      assert.ok(Date.now() < deadline, `no reply matching ${pattern}`);
      assert.equal(child.exitCode, null, "the bridge exited early");
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
  };

  push("om_image", "image", "");
  await replied(/^Only text messages/);
  push("om_image", "image", "");
  push("om_help", "text", "/help");
  await replied(/^Codewhale phone bridge commands/);
  assert.equal(stub.state.replies.filter(({ text }) => text.startsWith("Only text messages")).length, 1);
});

test("reattach still streams and clears activeTurnId when the reattach notice fails", async (t) => {
  const seenRequests = [];
  const runtime = await withRuntime(t, async (req, res) => {
    seenRequests.push(`${req.method} ${req.url}`);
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
      const events = [
        { seq: 2, thread_id: "thr-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "recovered reply" } },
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
      activeReplyToMessageId: "om_1",
      lastSeq: 1,
      responseText: "",
      authorizedIdentity: makeIdentity("oc_chat", "om_1")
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
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000
    },
    sendText: async (chatId, text, options) => {
      if (text.startsWith("Bridge restarted. Reattaching")) {
        throw new Error("feishu rate limit");
      }
      sent.push({ chatId, text, options });
    }
  });

  await reattachActiveTurns();

  assert.ok(seenRequests.includes("GET /v1/threads/thr-1/events?since_seq=1"));
  assert.ok(sent.some((msg) => msg.chatId === "oc_chat" && msg.text === "recovered reply" && msg.options.replyToMessageId === "om_1"));
  assert.equal((await store.getChat("oc_chat")).activeTurnId, null);
  assert.equal(activeTurnTasks.size, 0);
});

test("reattach still clears stale activeTurnId when the missing-turn notice fails", async (t) => {
  const runtime = await withRuntime(t, async (req, res) => {
    res.setHeader("connection", "close");
    if (req.url === "/v1/threads/thr-missing") {
      res.setHeader("content-type", "application/json");
      res.end(JSON.stringify({
        id: "thr-missing",
        latest_seq: 9,
        turns: []
      }));
      return;
    }
    res.statusCode = 404;
    res.end("{}");
  });

  const { store } = await withStore(t, async (s) => {
    await s.recordThreadOwner("oc_chat", "thr-missing");
    await s.setChat("oc_chat", {
      threadId: "thr-missing",
      activeTurnId: "turn-gone",
      activeReplyToMessageId: "om_gone",
      lastSeq: 3,
      responseText: "partial",
      authorizedIdentity: makeIdentity("oc_chat", "om_gone")
    });
  });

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
      allowlist: ["oc_chat"],
      allowGroups: false,
      allowUnlisted: false,
      maxReplyChars: 3500,
      turnTimeoutMs: 5000
    },
    sendText: async () => {
      throw new Error("feishu unavailable");
    }
  });

  await reattachActiveTurns();

  const chat = await store.getChat("oc_chat");
  assert.equal(chat.activeTurnId, null);
  assert.equal(chat.activeReplyToMessageId, null);
  assert.equal(chat.lastSeq, 9);
  assert.equal(chat.responseText, "");
  assert.equal(activeTurnTasks.size, 0);
});
