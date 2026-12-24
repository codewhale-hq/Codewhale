import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { ThreadStore } from "../../bridge-core/src/lib.mjs";
import { DingTalkBridge, readConfig } from "../src/lib.mjs";

const notice = "[Response exceeds the bridge text limit; inspect the Engine transcript.]";

function event(seq, name, payload) {
  return { seq, event: name, thread_id: "thread-1", turn_id: "turn-1", payload };
}

function streamEnd() {
  return { event: "stream.end", thread_id: "thread-1", retryable: false };
}

function delta(seq, text) {
  return event(seq, "item.delta", { kind: "agent_message", delta: text });
}

test("a truncated DingTalk reply keeps its notice last after reopening the turn", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-reply-limit-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = readConfig({
    CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
    CODEWHALE_RUNTIME_TOKEN: "fixture",
    DINGTALK_CLIENT_ID: "fixture-app",
    DINGTALK_CLIENT_SECRET: "fixture",
    DINGTALK_TENANT_ALLOWLIST: "tenant",
    DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
    DINGTALK_STATE_PATH: join(dir, "state.json"),
  });
  const original = await ThreadStore.open(config.statePath, { privateMode: true });
  await original.patchChat("chat", {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity: { botTenant: "tenant", senderTenant: "tenant", staffId: "staff", conversationId: "chat", kind: "1" },
    actorId: "dingtalk:tenant:staff",
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "x".repeat(999_999) },
  });
  const requests = [];
  async function readReply(store, records) {
    const bridge = new DingTalkBridge({
      config,
      store,
      runtimeFetch: async (url) => {
        requests.push(url);
        return new Response(records.map(record => `data: ${JSON.stringify(record)}\n\n`).join(""));
      },
      sendReply: async () => assert.fail("This fixture has no live delivery route"),
    });
    try {
      await bridge.runTurn("chat");
    } finally {
      await bridge.stop();
    }
  }

  await readReply(original, [delta(1, "y"), streamEnd()]);
  assert.equal((await original.getChat("chat")).active.text.length, 1_000_000);
  await readReply(original, [delta(2, "z"), streamEnd()]);

  const resumed = await ThreadStore.open(config.statePath, { privateMode: true });
  await readReply(resumed, [delta(3, "TAIL"), streamEnd()]);
  await readReply(resumed, [event(4, "turn.completed", {})]);
  const { active, outbox } = await resumed.getChat("chat");
  assert.deepEqual(requests.map(url => new URL(url, config.runtimeUrl).searchParams.get("since_seq")), ["0", "1", "2", "3"]);
  assert.equal(active, null);
  assert.equal(outbox.length, 1);
  assert.ok(outbox[0].chunks.at(-1).endsWith(notice));
  assert.doesNotMatch(outbox[0].chunks.join(""), /TAIL/);
});

test("DingTalk reply truncation does not split a UTF-16 surrogate pair", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-surrogate-limit-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = readConfig({
    CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
    CODEWHALE_RUNTIME_TOKEN: "fixture",
    DINGTALK_CLIENT_ID: "fixture-app",
    DINGTALK_CLIENT_SECRET: "fixture",
    DINGTALK_TENANT_ALLOWLIST: "tenant",
    DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
    DINGTALK_STATE_PATH: join(dir, "state.json"),
  });
  const store = await ThreadStore.open(config.statePath, { privateMode: true });
  await store.patchChat("chat", {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity: { botTenant: "tenant", senderTenant: "tenant", staffId: "staff", conversationId: "chat", kind: "1" },
    actorId: "dingtalk:tenant:staff",
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: `${"a".repeat(999_899)}🧪${"b".repeat(100)}` },
  });
  const bridge = new DingTalkBridge({
    config,
    store,
    runtimeFetch: async () => new Response(
      [delta(1, "c"), event(2, "turn.completed", {})].map((r) => `data: ${JSON.stringify(r)}\n\n`).join("")
    ),
    sendReply: async () => assert.fail("This fixture has no live delivery route"),
  });
  try {
    await bridge.runTurn("chat");
  } finally {
    await bridge.stop();
  }
  const { outbox } = await store.getChat("chat");
  const full = outbox[0].chunks.join("");
  assert.ok(full.endsWith(notice));
  assert.equal(full.isWellFormed(), true);
});

test("DingTalk /answer without an active thread reports no pending question without calling the Runtime", async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-answer-no-thread-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const config = readConfig({
    CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
    CODEWHALE_RUNTIME_TOKEN: "fixture",
    DINGTALK_CLIENT_ID: "fixture-app",
    DINGTALK_CLIENT_SECRET: "fixture",
    DINGTALK_TENANT_ALLOWLIST: "tenant",
    DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
    DINGTALK_STATE_PATH: join(dir, "state.json"),
  });
  const store = await ThreadStore.open(config.statePath, { messageLimit: 2000, privateMode: true });
  const runtimeCalls = [];
  const sent = [];
  const bridge = new DingTalkBridge({
    config,
    store,
    now: () => 1000,
    runtimeJson: async (route) => {
      runtimeCalls.push(route);
      throw new Error(`unexpected runtime call ${route}`);
    },
    sendReply: async (_route, content) => {
      sent.push(content);
    },
  });
  try {
    assert.equal(await bridge.accept({
      headers: { messageId: "m-answer" },
      data: JSON.stringify({
        chatbotCorpId: "tenant", senderCorpId: "tenant", senderStaffId: "staff",
        conversationId: "chat", conversationType: "1", msgtype: "text", msgId: "m-answer",
        text: { content: "/answer q1 yes" },
        sessionWebhook: "https://oapi.dingtalk.com/robot/sendBySession?route=fresh",
        sessionWebhookExpiredTime: 5000,
      }),
    }, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
  } finally {
    await bridge.stop();
  }
  assert.deepEqual(runtimeCalls, []);
  assert.deepEqual(sent, ["That question is not pending for your current turn."]);
});

for (const [label, terminalEvent, expectedSuffix] of [
  ["failed turn with error", event(2, "turn.completed", { turn: { status: "failed", error: "tool boom" } }), "Turn failed.\ntool boom"],
  ["canceled lifecycle turn", event(2, "turn.lifecycle", { status: "canceled" }), "Turn canceled."],
]) {
  test(`DingTalk preserves partial text and appends status for ${label}`, async (t) => {
    const dir = await mkdtemp(join(tmpdir(), "dingtalk-terminal-status-"));
    t.after(() => rm(dir, { recursive: true, force: true }));
    const config = readConfig({
      CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
      CODEWHALE_RUNTIME_TOKEN: "fixture",
      DINGTALK_CLIENT_ID: "fixture-app",
      DINGTALK_CLIENT_SECRET: "fixture",
      DINGTALK_TENANT_ALLOWLIST: "tenant",
      DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
      DINGTALK_STATE_PATH: join(dir, "state.json"),
    });
    const store = await ThreadStore.open(config.statePath, { privateMode: true });
    await store.patchChat("chat", {
      clientId: config.clientId,
      runtimeUrl: config.runtimeUrl,
      identity: { botTenant: "tenant", senderTenant: "tenant", staffId: "staff", conversationId: "chat", kind: "1" },
      actorId: "dingtalk:tenant:staff",
      threadId: "thread-1",
      active: { turnId: "turn-1", seq: 0, text: "" },
    });
    const bridge = new DingTalkBridge({
      config,
      store,
      runtimeFetch: async () => new Response(
        [delta(1, "partial answer"), terminalEvent].map((r) => `data: ${JSON.stringify(r)}\n\n`).join("")
      ),
      sendReply: async () => assert.fail("This fixture has no live delivery route"),
    });
    try {
      await bridge.runTurn("chat");
    } finally {
      await bridge.stop();
    }
    const { active, outbox } = await store.getChat("chat");
    assert.equal(active, null);
    assert.equal(outbox.length, 1);
    assert.equal(outbox[0].chunks.join(""), `partial answer\n\n${expectedSuffix}`);
  });
}

test("completed turn preserves leading indentation in streamed text", async () => {
  const dir = await mkdtemp(join(tmpdir(), "codewhale-dingtalk-indent-"));
  const config = readConfig({
    CODEWHALE_RUNTIME_URL: "http://127.0.0.1:7878",
    CODEWHALE_RUNTIME_TOKEN: "fixture",
    DINGTALK_CLIENT_ID: "fixture-app",
    DINGTALK_CLIENT_SECRET: "fixture",
    DINGTALK_TENANT_ALLOWLIST: "tenant",
    DINGTALK_ACTOR_ALLOWLIST: "tenant:staff",
    DINGTALK_STATE_PATH: join(dir, "state.json"),
  });
  const store = await ThreadStore.open(config.statePath, { privateMode: true });
  await store.patchChat("chat", {
    clientId: config.clientId,
    runtimeUrl: config.runtimeUrl,
    identity: { botTenant: "tenant", senderTenant: "tenant", staffId: "staff", conversationId: "chat", kind: "1" },
    actorId: "dingtalk:tenant:staff",
    threadId: "thread-1",
    active: { turnId: "turn-1", seq: 0, text: "" },
  });
  const indented = "    if ok:\n        return value\n";
  const bridge = new DingTalkBridge({
    config,
    store,
    runtimeFetch: async () => new Response(
      [
        { seq: 1, thread_id: "thread-1", turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: indented } },
        { seq: 2, thread_id: "thread-1", turn_id: "turn-1", event: "turn.completed", payload: { turn: { id: "turn-1", status: "completed" } } },
      ].map((r) => `data: ${JSON.stringify(r)}\n\n`).join("")
    ),
    sendReply: async () => assert.fail("This fixture has no live delivery route"),
  });
  try {
    await bridge.runTurn("chat");
  } finally {
    await bridge.stop();
  }
  const { active, outbox } = await store.getChat("chat");
  assert.equal(active, null);
  assert.equal(outbox.length, 1);
  assert.equal(outbox[0].chunks.join(""), indented);
});
