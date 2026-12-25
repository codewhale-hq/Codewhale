import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { ThreadStore } from "../../bridge-core/src/lib.mjs";
import { DingTalkBridge, createReplySender, incoming, readConfig } from "../src/lib.mjs";

const webhook = (id) => `https://oapi.dingtalk.com/robot/sendBySession?route=${id}`;

function makeFrame(id, content, expiresAt = 9000) {
  return {
    headers: { messageId: id },
    data: JSON.stringify({
      chatbotCorpId: "tenant",
      senderCorpId: "tenant",
      senderStaffId: "staff",
      conversationId: "chat",
      conversationType: "1",
      msgtype: "text",
      msgId: id,
      text: { content },
      sessionWebhook: webhook(id),
      sessionWebhookExpiredTime: expiresAt,
    }),
  };
}

function makeConfig(dir) {
  return readConfig({
    CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
    CODEWHALE_RUNTIME_TOKEN: "fixture",
    DINGTALK_CLIENT_ID: "fixture-app",
    DINGTALK_CLIENT_SECRET: "fixture",
    DINGTALK_TENANT_ALLOWLIST: "tenant",
    DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
    DINGTALK_STATE_PATH: join(dir, "state.json"),
  });
}

function httpError(status, message) {
  const error = new Error(message);
  error.status = status;
  return error;
}

function sse(records) {
  return new Response(records.map((record) => `data: ${JSON.stringify(record)}\n\n`).join(""));
}

test("DingTalk acknowledges already-processed duplicate redeliveries even when the outbox is full", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-dup-full-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  const firstFrame = makeFrame("msg-1", "/help", 9000);
  const { chatId } = incoming(config, firstFrame, 1000);
  try {
    let acks = 0;
    assert.equal(await bridge.accept(firstFrame, () => { acks += 1; }), true);
    assert.equal(acks, 1);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
    assert.equal(sent.length, 1);

    const pendingOutbox = Array.from({ length: 100 }, (_, i) => ({
      id: `pending-${i}`,
      chunks: [`queued-${i}`],
      index: 0,
      status: "uncertain",
    }));
    await store.patchChat(chatId, { outbox: pendingOutbox });

    assert.equal(await bridge.accept(firstFrame, () => { acks += 1; }), true);
    assert.equal(acks, 2);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
    assert.equal((await store.getChat(chatId)).inbox.length, 0);
    assert.equal(sent.length, 1);

    await assert.rejects(
      bridge.accept(makeFrame("msg-2", "/status", 9000), () => { acks += 1; }),
      /DingTalk durable queue is full/
    );
    assert.equal(acks, 2);
  } finally {
    await bridge.stop();
  }
});

test("DingTalk duplicate redelivery refreshes an expired webhook and drains a full outbox without requeuing", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-dup-refresh-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 5000,
    sendReply: async (route, content) => {
      sent.push([route.url, content]);
    },
  });
  const firstFrame = makeFrame("msg-dup-route", "/help", 9000);
  const { chatId } = incoming(config, firstFrame, 5000);
  try {
    let acks = 0;
    assert.equal(await bridge.accept(firstFrame, () => { acks += 1; }), true);
    assert.equal(acks, 1);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
    assert.equal(sent.length, 1);

    const waiting = Array.from({ length: 100 }, (_, i) => ({
      id: `wait-${i}`,
      chunks: [`queued-${i}`],
      index: 0,
      status: "awaiting_route",
    }));
    await store.patchChat(chatId, {
      route: { url: webhook("expired"), expiresAt: 2000 },
      outbox: waiting,
    });

    assert.equal(await bridge.accept(firstFrame, () => { acks += 1; }), true);
    assert.equal(acks, 2);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());

    const drained = await store.getChat(chatId);
    assert.equal(drained.route.url, webhook("msg-dup-route"));
    assert.equal(drained.inbox.length, 0);
    assert.equal(drained.outbox.every((item) => item.status === "sent"), true);
    assert.equal(sent.length, 101);
    assert.equal(sent.slice(1).every(([url]) => url === webhook("msg-dup-route")), true);
  } finally {
    await bridge.stop();
  }
});

test("DingTalk duplicate redelivery refreshes an expired webhook while a reply is sending", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-dup-sending-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  let clock = 1000;
  let tokenLookupStarted;
  const tokenStarted = new Promise((resolve) => { tokenLookupStarted = resolve; });
  let releaseToken;
  const tokenGate = new Promise((resolve) => { releaseToken = resolve; });
  let tokenCalls = 0;
  const posts = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => clock,
    sendReply: createReplySender({
      now: () => clock,
      client: {
        getAccessToken: async () => {
          tokenCalls += 1;
          if (tokenCalls === 1) {
            tokenLookupStarted();
            await tokenGate;
          }
          return "token";
        },
      },
      fetchImpl: async (url, { body }) => {
        posts.push([url, JSON.parse(body).text.content]);
        return Response.json({ errcode: 0 });
      },
    }),
  });
  const firstFrame = makeFrame("msg-send-dup", "/help", 2000);
  const dupFreshFrame = makeFrame("msg-send-dup", "/help", 9000);
  const { chatId } = incoming(config, firstFrame, 1000);
  try {
    assert.equal(await bridge.accept(firstFrame, () => {}), true);
    await tokenStarted;
    clock = 1999;

    let dupAcks = 0;
    assert.equal(await bridge.accept(dupFreshFrame, () => { dupAcks += 1; }), true);
    assert.equal(dupAcks, 1);

    clock = 2001;
    releaseToken();
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());

    const chat = await store.getChat(chatId);
    assert.equal(chat.route.expiresAt, 9000);
    assert.equal(chat.outbox.length, 1);
    assert.equal(chat.outbox[0].status, "sent");
    assert.equal(posts.length, 1);
    assert.equal(posts[0][0], webhook("msg-send-dup"));
  } finally {
    releaseToken();
    await bridge.stop();
  }
});

test("DingTalk /stop on 409 clears active turn when catch-up hits an oversized SSE frame", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-oversized-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-big", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "saved prefix" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const oversized = {
    seq: 1,
    thread_id: "thread-1",
    turn_id: "turn-1",
    event: "item.completed",
    payload: { kind: "agent_message", text: "x".repeat(2 * 1024 * 1024 + 64) },
  };
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([
      oversized,
      { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
    ]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge.handle(chatId, { messageKey: "msg-stop-big", text: "/stop" });
    await bridge.flush(chatId);
  } finally {
    await bridge.stop();
  }
  const chat = await store.getChat(chatId);
  assert.equal(chat.active, null);
  assert.deepEqual(sent, [
    "saved prefix",
    "Turn turn-1 is no longer running; an oversized Engine event exceeded the bridge size limit. Inspect the Engine transcript.",
  ]);
});

test("DingTalk /stop on 409 preserves active turn when runtime returns HTTP 503 with an oversized error body", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-503-error-body-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-503", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        throw httpError(503, "Runtime API request failed (503): Runtime error body exceeds the size limit");
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([{ event: "stream.end", thread_id: "thread-1", retryable: false }]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const after = await store.getChat(chatId);
  assert.equal(after.threadId, "thread-1");
  assert.equal(after.active?.turnId, "turn-1");
  assert.equal(after.active?.resetThreadOnTerminal, undefined);
  assert.deepEqual(sent, ["Stop conflicted and the runtime could not be checked. Send /stop to try again."]);
});

test("DingTalk does not discard a task or unbind the thread on a transient HTTP 503 with an oversized error body", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-503-error-body-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-503", "Keep this task", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
  });

  let detailCalls = 0;
  let turnPosts = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1") {
        detailCalls += 1;
        if (detailCalls === 1) {
          throw httpError(503, "Runtime API request failed (503): Runtime error body exceeds the size limit");
        }
        return { id: "thread-1", latest_seq: 0, turns: [] };
      }
      if (routePath === "/v1/threads/thread-1/turns" && options.method === "POST") {
        turnPosts += 1;
        return { turn: { id: "turn-1", thread_id: "thread-1" } };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([
      { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Retried on same thread." } },
      { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
    ]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const after = await store.getChat(chatId);
  assert.equal(detailCalls, 2);
  assert.equal(turnPosts, 1);
  assert.equal(after.threadId, "thread-1");
  assert.deepEqual(sent, ["Retried on same thread."]);
});

test("DingTalk /stop rolls back clearing active turn when store save fails", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-save-rollback-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-fail", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const originalSave = store.save.bind(store);
  let failNextClear = true;
  store.save = async () => {
    const state = store.data?.chats?.[chatId];
    if (failNextClear && state && state.active === null) {
      failNextClear = false;
      throw new Error("simulated disk error");
    }
    return originalSave();
  };

  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([
      { event: "stream.end", thread_id: "thread-1", retryable: false },
    ]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const reopened = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const persisted = await reopened.getChat(chatId);
  assert.equal(persisted.threadId, "thread-1");
  assert.equal(persisted.active?.turnId, "turn-1");
  assert.equal(sent.length, 1);
  assert.match(sent[0], /could not be confirmed/i);
});

test("DingTalk background runTurn clears oversized SSE replay when thread detail confirms completion", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-bg-oversized-detail-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-init", "hello", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  let detailChecks = 0;
  let streamCalls = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath) => {
      if (routePath === "/v1/threads/thread-1") {
        detailChecks += 1;
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => {
      streamCalls += 1;
      return sse([
        { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Partial before giant frame." } },
        { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "item.completed", payload: { kind: "agent_message", text: "x".repeat(2 * 1024 * 1024 + 64) } },
      ]);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge.runTurn(chatId);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const after = await store.getChat(chatId);
  assert.equal(streamCalls, 1);
  assert.equal(detailChecks, 1);
  assert.equal(after.active, null);
  assert.equal(after.threadId, "thread-1");
  assert.equal(sent.length, 1);
  assert.match(sent[0], /Partial before giant frame/);
  assert.match(sent[0], /oversized Engine event exceeded the bridge size limit/);
});

test("DingTalk /stop does not repeat oversized-event warning when background runTurn already recovered it", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-bg-dedup-oversized-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-race", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const oversized = {
    seq: 1,
    thread_id: "thread-1",
    turn_id: "turn-1",
    event: "item.completed",
    payload: { kind: "agent_message", text: "x".repeat(2 * 1024 * 1024 + 64) },
  };
  let releaseCatchup;
  const catchupGate = new Promise((resolve) => { releaseCatchup = resolve; });
  let fetchCount = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => {
      fetchCount += 1;
      if (fetchCount === 1) {
        await catchupGate;
      }
      return sse([oversized]);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    const stopHandle = bridge.handle(chatId, { messageKey: "msg-stop-race", text: "/stop" });
    while (fetchCount < 1) await new Promise((r) => setTimeout(r, 5));
    await bridge.runTurn(chatId);
    releaseCatchup();
    await stopHandle;
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const warnings = sent.filter((text) => /oversized Engine event exceeded the bridge size limit/.test(text));
  assert.equal(warnings.length, 1);
  assert.equal(sent.includes("Turn turn-1 is no longer running."), true);
});

test("DingTalk /stop waits for rolled-back background recovery save so oversized-event warning is not lost", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-rollback-race-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-rb-race", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "saved prefix" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const oversized = {
    seq: 1,
    thread_id: "thread-1",
    turn_id: "turn-1",
    event: "item.completed",
    payload: { kind: "agent_message", text: "x".repeat(2 * 1024 * 1024 + 64) },
  };
  const originalSave = store.save.bind(store);
  let bgSaveStarted;
  let releaseBgSave;
  const enteredBgSave = new Promise((resolve) => { bgSaveStarted = resolve; });
  const allowBgSave = new Promise((resolve) => { releaseBgSave = resolve; });
  let failBgOnce = true;
  store.save = async () => {
    const state = store.data?.chats?.[chatId];
    if (failBgOnce && state?.active === null && (state.outbox || []).some((item) => item.id === "turn-1:oversized")) {
      failBgOnce = false;
      bgSaveStarted();
      await allowBgSave;
      throw new Error("transient bg save failure");
    }
    return originalSave();
  };

  let interruptCalls = 0;
  let stopDetailReturned;
  const stopCheckedDetail = new Promise((resolve) => { stopDetailReturned = resolve; });
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        interruptCalls += 1;
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        if (interruptCalls > 0) stopDetailReturned();
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([oversized]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    const bg = bridge.runTurn(chatId);
    await enteredBgSave;
    const initialState = { ...(await store.getChat(chatId)), active: { turnId: "turn-1", seq: 0, text: "saved prefix" } };
    const stopHandle = bridge.handle(chatId, { messageKey: "msg-stop-rb-race", text: "/stop" }, initialState);
    await stopCheckedDetail;
    await new Promise((r) => setTimeout(r, 10));
    releaseBgSave();
    await Promise.all([bg, stopHandle]);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  assert.equal(interruptCalls, 1);
  assert.equal(sent.some((text) => /No owned active turn/.test(text)), false);
  const warnings = sent.filter((text) => /oversized Engine event exceeded the bridge size limit/.test(text));
  assert.equal(warnings.length, 1);
});

test("DingTalk retries oversized turn recovery automatically after a transient store save failure", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-bg-save-retry-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-init", "hello", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const originalSave = store.save.bind(store);
  let failOnce = true;
  store.save = async () => {
    const state = store.data?.chats?.[chatId];
    if (failOnce && state && state.active === null) {
      failOnce = false;
      throw new Error("transient disk error");
    }
    return originalSave();
  };

  let streamCalls = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath) => {
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => {
      streamCalls += 1;
      return sse([
        { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Prefix." } },
        { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "item.completed", payload: { kind: "agent_message", text: "x".repeat(2 * 1024 * 1024 + 64) } },
      ]);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge.runTurn(chatId);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const after = await store.getChat(chatId);
  assert.equal(streamCalls, 2);
  assert.equal(after.active, null);
  assert.equal(after.threadId, "thread-1");
  assert.equal(sent.length, 1);
  assert.match(sent[0], /oversized Engine event exceeded the bridge size limit/);
});

test("DingTalk rolls back and replays terminal event when consume save fails", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-consume-save-rollback-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-consume-rollback", "hello", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const originalSave = store.save.bind(store);
  let failOnce = true;
  store.save = async () => {
    const state = store.data?.chats?.[chatId];
    if (failOnce && state && state.active === null) {
      failOnce = false;
      throw new Error("transient consume save error");
    }
    return originalSave();
  };

  let fetches = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath) => {
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => {
      fetches += 1;
      return sse([
        { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Final answer." } },
        { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
      ]);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge.runTurn(chatId);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const after = await store.getChat(chatId);
  assert.equal(fetches, 2);
  assert.equal(after.active, null);
  assert.equal(after.threadId, "thread-1");
  assert.deepEqual(sent, ["Final answer."]);
});

test("DingTalk graceful shutdown during /stop 409 catch-up persists reply for restart delivery", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-shutdown-reply-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-shutdown", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  let interruptCalled = false;
  let catchupStarted;
  const enteredCatchup = new Promise((resolve) => { catchupStarted = resolve; });
  const bridge1 = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        interruptCalled = true;
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async (_routePath, signal) => {
      if (interruptCalled) catchupStarted();
      await new Promise((_resolve, reject) => {
        signal.addEventListener("abort", () => reject(new Error("aborted")), { once: true });
      });
    },
    sendReply: async () => {},
  });
  assert.equal(await bridge1.accept(frame, () => {}), true);
  await enteredCatchup;
  assert.equal(await bridge1.accept(makeFrame("msg-help-queued", "/help", 9000), () => {}), true);
  await bridge1.stop();

  const reopened = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const sent = [];
  const bridge2 = new DingTalkBridge({
    config,
    store: reopened,
    now: () => 1000,
    runtimeJson: async (routePath) => {
      if (routePath === "/v1/runtime/info") return { capabilities: {} };
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([
      { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Final after restart." } },
      { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
    ]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge2.start();
    while (bridge2.tasks.size) await Promise.all(bridge2.tasks.values());
  } finally {
    await bridge2.stop();
  }
  assert.equal((await reopened.getChat(chatId)).active, null);
  assert.equal(sent.some((text) => /Turn turn-1 is no longer running/.test(text)), true);
  assert.equal(sent.some((text) => text === "Final after restart."), true);
  assert.equal(sent.some((text) => /Send a task, \/status, \/stop/.test(text)), true);
  assert.equal(sent.some((text) => /Its result is uncertain/.test(text)), false);
});

test("DingTalk does not dispatch a command after bridge.stop() during inbox claim save", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-during-claim-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-claim", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
    inbox: [{ messageKey: "msg-stop-claim", text: "/stop" }],
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const originalSave = store.save.bind(store);
  let claimSaveStarted;
  let releaseClaimSave;
  const enteredClaimSave = new Promise((resolve) => { claimSaveStarted = resolve; });
  const allowClaimSave = new Promise((resolve) => { releaseClaimSave = resolve; });
  let interceptOnce = true;
  store.save = async () => {
    const entry = store.data?.chats?.[chatId]?.inbox?.[0];
    if (interceptOnce && entry?.processing) {
      interceptOnce = false;
      claimSaveStarted();
      await allowClaimSave;
    }
    return originalSave();
  };

  let interruptCalls = 0;
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async () => {
      interruptCalls += 1;
      return {};
    },
    sendReply: async () => {},
  });
  const drainPromise = bridge.drain(chatId);
  await enteredClaimSave;
  const stopPromise = bridge.stop();
  releaseClaimSave();
  await Promise.all([drainPromise, stopPromise]);
  assert.equal(interruptCalls, 0);
});

test("DingTalk /stop on 409 catches up unread terminal events and frees the chat", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-catchup-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop", "/stop", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): Turn is not active");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([
      { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "Final answer." } },
      { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
    ]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const chat = await store.getChat(chatId);
  assert.equal(chat.active, null);
  assert.ok(sent.includes("Final answer."));
  assert.ok(sent.includes("Turn turn-1 is no longer running."));
});

test("DingTalk /stop on 409 recovers failed turn output after non-retryable stream.end", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-failed-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-stop-fail", "/interrupt", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 2, text: "partial output" },
  });
  await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
        throw httpError(409, "Runtime API request failed (409): No active turn");
      }
      if (routePath === "/v1/threads/thread-1") {
        return { id: "thread-1", turns: [{ id: "turn-1", status: "failed", error: "provider boom" }] };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async () => sse([{ event: "stream.end", thread_id: "thread-1", retryable: false }]),
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const chat = await store.getChat(chatId);
  assert.equal(chat.active, null);
  assert.deepEqual(sent, [
    "partial output\n\nTurn failed.\nprovider boom",
    "Turn turn-1 is no longer running.",
  ]);
});

for (const [label, detailHandler, fetchHandler, expectedMessage] of [
  [
    "runtime still reports the turn running",
    async () => ({ id: "thread-1", turns: [{ id: "turn-1", status: "in_progress" }] }),
    async () => sse([{ event: "stream.end", thread_id: "thread-1", retryable: false }]),
    "Turn turn-1 could not be stopped yet. Send /stop to try again.",
  ],
  [
    "runtime check fails",
    async () => { throw new Error("runtime unreachable"); },
    async () => sse([{ event: "stream.end", thread_id: "thread-1", retryable: false }]),
    "Stop conflicted and the runtime could not be checked. Send /stop to try again.",
  ],
  [
    "runtime omits turns list",
    async () => ({ id: "thread-1" }),
    async () => sse([{ event: "stream.end", thread_id: "thread-1", retryable: false }]),
    "Stop conflicted and the runtime could not be checked. Send /stop to try again.",
  ],
  [
    "catch-up stream fails transiently",
    async () => ({ id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] }),
    async () => new Response("unavailable", { status: 503 }),
    "Turn turn-1 is no longer running; retrieving its final output. Use /status to check.",
  ],
  [
    "catch-up stream ends with retryable stream.end",
    async () => ({ id: "thread-1", turns: [{ id: "turn-1", status: "completed" }] }),
    async () => sse([
      { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "prefix " } },
      { event: "stream.end", thread_id: "thread-1", retryable: true, reason: "runtime_shutdown" },
    ]),
    "Turn turn-1 is no longer running; retrieving its final output. Use /status to check.",
  ],
]) {
  test(`DingTalk /stop on 409 preserves active turn when ${label}`, async (t) => {
    const dir = await mkdtemp(join(tmpdir(), "dingtalk-stop-keep-"));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const config = makeConfig(dir);
    const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
    const frame = makeFrame("msg-stop-keep", "/stop", 9000);
    const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
    await store.patchChat(chatId, {
      clientId: config.clientId,
      runtimeUrl: config.runtimeUrl,
      identity,
      actorId,
      route,
      threadId: "thread-1",
      active: { turnId: "turn-1", seq: 0, text: "" },
    });
    await store.recordTurnOrigin(chatId, "thread-1", "turn-1", actorId);

    const sent = [];
    const bridge = new DingTalkBridge({
      config,
      store,
      now: () => 1000,
      retryDelayMs: 50,
      catchupTimeoutMs: 50,
      runtimeJson: async (routePath, options = {}) => {
        if (routePath === "/v1/threads/thread-1/turns/turn-1/interrupt" && options.method === "POST") {
          throw httpError(409, "Runtime API request failed (409): Turn is not active");
        }
        if (routePath === "/v1/threads/thread-1") {
          return detailHandler();
        }
        throw new Error(`unexpected runtimeJson ${routePath}`);
      },
      runtimeFetch: fetchHandler,
      sendReply: async (_route, content) => {
        sent.push(content);
      },
    });
    try {
      await bridge.handle(chatId, { messageKey: "msg-stop-keep", text: "/stop" });
      await bridge.flush(chatId);
    } finally {
      await bridge.stop();
    }
    const chat = await store.getChat(chatId);
    assert.equal(chat.active?.turnId, "turn-1");
    assert.deepEqual(sent, [expectedMessage]);
  });
}

test("DingTalk resets and retries a fresh busy 409 admission without operation_key", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-busy-409-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-busy", "run the check", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
  });

  let turnPosts = 0;
  let threadGets = 0;
  const seenSinceSeqs = [];
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1") {
        threadGets += 1;
        return { id: "thread-1", latest_seq: threadGets === 1 ? 3 : 10, turns: [] };
      }
      if (routePath === "/v1/threads/thread-1/turns" && options.method === "POST") {
        turnPosts += 1;
        if (turnPosts === 1) {
          throw httpError(409, "Runtime API request failed (409): Thread already has an active turn");
        }
        return { turn: { id: "turn-2", thread_id: "thread-1" } };
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    runtimeFetch: async (routePath) => {
      seenSinceSeqs.push(new URL(routePath, config.runtimeUrl).searchParams.get("since_seq"));
      return sse([
        { seq: 11, thread_id: "thread-1", turn_id: "turn-2", event: "item.delta", payload: { kind: "agent_message", delta: "Retried ok." } },
        { seq: 12, thread_id: "thread-1", turn_id: "turn-2", event: "turn.completed", payload: { turn: { id: "turn-2", status: "completed" } } },
      ]);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept(frame, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const chat = await store.getChat(chatId);
  assert.equal(turnPosts, 2);
  assert.deepEqual(seenSinceSeqs, ["10"]);
  assert.equal(chat.pendingAdmission, null);
  assert.equal(chat.active, null);
  assert.deepEqual(sent, [
    "Another turn is running in this Engine thread. Your task is retained until it finishes.",
    "Retried ok.",
  ]);
});

test("DingTalk keeps an already-submitted admission uncertain without operation_key", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-submitted-uncertain-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = makeConfig(dir);
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const frame = makeFrame("msg-submitted", "already sent", 9000);
  const { chatId, identity, actorId, route } = incoming(config, frame, 1000);
  await store.patchChat(chatId, {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity,
    actorId,
    route,
    threadId: "thread-1",
    pendingAdmission: {
      messageKey: "already-submitted",
      actorId,
      operationKey: null,
      threadId: "thread-1",
      submitted: true,
      sinceSeq: 4,
      request: { prompt: "already sent" },
    },
  });

  let turnPosts = 0;
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    retryDelayMs: 10,
    runtimeJson: async (routePath, options = {}) => {
      if (routePath === "/v1/threads/thread-1/turns" && options.method === "POST") {
        turnPosts += 1;
      }
      throw new Error(`unexpected runtimeJson ${routePath}`);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    await bridge.runTurn(chatId);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  const chat = await store.getChat(chatId);
  assert.equal(turnPosts, 0);
  assert.equal(chat.pendingAdmission?.submitted, true);
  assert.deepEqual(sent, [
    "Task admission is uncertain and cannot be retried safely. An operator must reconcile the Engine receipt.",
  ]);
});
