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
