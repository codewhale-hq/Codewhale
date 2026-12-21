import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { ThreadStore } from "../../bridge-core/src/lib.mjs";
import { DingTalkBridge, createReplySender, readConfig } from "../src/lib.mjs";

const webhook = (id) => `https://oapi.dingtalk.com/robot/sendBySession?route=${id}`;
const confirmed = () => Response.json({ errcode: 0 });

async function fixture(t, { now = () => 1000, getAccessToken = async () => "token", respond = confirmed } = {}) {
  const dir = await mkdtemp(join(tmpdir(), "dingtalk-reply-route-"));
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
  const posts = [];
  const bridge = new DingTalkBridge({
    config, store, now,
    sendReply: createReplySender({
      now, client: { getAccessToken },
      fetchImpl: async (url, { method, body }) => {
        posts.push([url, method, JSON.parse(body).text.content]);
        return respond(url);
      },
    }),
  });
  async function receive(id, command, expiresAt) {
    assert.equal(await bridge.accept({
      headers: { messageId: id },
      data: JSON.stringify({
        chatbotCorpId: "tenant", senderCorpId: "tenant", senderStaffId: "staff",
        conversationId: "chat", conversationType: "1", msgtype: "text", msgId: id,
        text: { content: command }, sessionWebhook: webhook(id), sessionWebhookExpiredTime: expiresAt,
      }),
    }, () => {}), true);
    while (bridge.tasks.size) await Promise.all(bridge.tasks.values());
    return store.listChats()[0][1].outbox;
  }
  return { posts, receive };
}

test("a route that expires during token lookup retries the same reply on a fresh webhook", async (t) => {
  let clock = 1000;
  let tokenReads = 0;
  const { posts, receive } = await fixture(t, {
    now: () => clock,
    getAccessToken: async () => {
      if (++tokenReads === 1) clock = 2001;
      return "token";
    },
  });
  const [waiting] = await receive("old", "/help", 2000);
  assert.equal(tokenReads, 1);
  assert.deepEqual(posts, []);
  assert.equal(waiting.status, "awaiting_route");
  assert.equal(waiting.index, 0);

  const outbox = await receive("fresh", "/status", 3000);
  assert.equal(outbox.length, 2);
  assert.deepEqual(outbox[0], { ...waiting, status: "sent", index: 1 });
  assert.equal(outbox[1].status, "sent");
  assert.deepEqual(posts, outbox.map(({ chunks: [content] }) => [webhook("fresh"), "POST", content]));
});

for (const [failure, rejectPost] of [
  ["fetch rejection", () => { throw new Error("DingTalk reply route is invalid or expired"); }],
  ["HTTP failure", () => Response.json({ errcode: 0 }, { status: 500 })],
]) {
  test(`a webhook ${failure} stays uncertain even after a route refresh`, async (t) => {
    const { posts, receive } = await fixture(t, {
      respond: (url) => url === webhook("old") ? rejectPost() : confirmed(),
    });
    const [uncertain] = await receive("old", "/help", 2000);
    assert.equal(uncertain.status, "uncertain");
    assert.equal(uncertain.index, 0);
    assert.deepEqual(posts, [[webhook("old"), "POST", uncertain.chunks[0]]]);

    const [retained, sent] = await receive("fresh", "/status", 3000);
    assert.deepEqual(retained, uncertain);
    assert.equal(sent.status, "sent");
    assert.deepEqual(posts, [[webhook("old"), "POST", uncertain.chunks[0]], [webhook("fresh"), "POST", sent.chunks[0]]]);
  });
}
