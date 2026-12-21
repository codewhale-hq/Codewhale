import test from "node:test";
import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import fs from "node:fs/promises";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

function message(updateId, chatId, text) {
  return {
    update_id: updateId,
    message: {
      message_id: updateId,
      date: 0,
      chat: { id: chatId, type: "private" },
      from: { id: chatId, is_bot: false, first_name: "user" },
      text
    }
  };
}

test("an update whose reply is permanently refused does not block later updates", async (t) => {
  const pending = [message(500, 999, "hi"), message(501, 111, "/help")];
  const stats = { getUpdates: 0, sendTo999: 0, sendTo111: 0 };
  const server = http.createServer((req, res) => {
    let raw = "";
    req.on("data", (chunk) => (raw += chunk));
    req.on("end", () => {
      const body = raw ? JSON.parse(raw) : {};
      const method = req.url.split("/").pop();
      const reply = (status, payload) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(payload));
      };
      if (method === "getUpdates") {
        stats.getUpdates += 1;
        const result = pending.filter((update) => update.update_id >= (body.offset || 0));
        if (result.length) return reply(200, { ok: true, result });
        return setTimeout(() => reply(200, { ok: true, result: [] }), 200);
      }
      if (method === "sendMessage" && Number(body.chat_id) === 999) {
        stats.sendTo999 += 1;
        return reply(403, { ok: false, error_code: 403, description: "Forbidden: bot was blocked by the user" });
      }
      if (method === "sendMessage") {
        stats.sendTo111 += 1;
        return reply(200, { ok: true, result: { message_id: 1, chat: { id: body.chat_id } } });
      }
      return reply(200, { ok: true, result: true });
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "telegram-poll-loop-"));
  const bridge = spawn(process.execPath, [path.join(__dirname, "../src/index.mjs")], {
    env: {
      ...process.env,
      TELEGRAM_BOT_TOKEN: "123:test",
      TELEGRAM_API_BASE: `http://127.0.0.1:${server.address().port}`,
      TELEGRAM_CHAT_ALLOWLIST: "111",
      TELEGRAM_THREAD_MAP_PATH: path.join(stateDir, "thread-map.json"),
      TELEGRAM_POLL_TIMEOUT_SECONDS: "1",
      CODEWHALE_RUNTIME_URL: "http://127.0.0.1:9",
      CODEWHALE_RUNTIME_TOKEN: "test"
    },
    stdio: "ignore"
  });
  t.after(async () => {
    bridge.kill("SIGKILL");
    server.close();
    await fs.rm(stateDir, { recursive: true, force: true });
  });

  const deadline = Date.now() + 15000;
  while (stats.sendTo111 === 0 && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }

  assert.equal(stats.sendTo111, 1, `later update was never handled: ${JSON.stringify(stats)}`);
  assert.equal(stats.sendTo999, 1, `refused update was retried: ${JSON.stringify(stats)}`);
});

test("a 200 sendMessage response without ok=true is not treated as delivered", async (t) => {
  const pending = [message(600, 999, "hi")];
  const stats = { attempts: 0, offsets: [] };
  const server = http.createServer((req, res) => {
    let raw = "";
    req.on("data", (chunk) => (raw += chunk));
    req.on("end", () => {
      const body = raw ? JSON.parse(raw) : {};
      const method = req.url.split("/").pop();
      const reply = (status, payload) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(payload));
      };
      if (method === "getUpdates") {
        stats.offsets.push(body.offset ?? null);
        const result = pending.filter((update) => update.update_id >= (body.offset || 0));
        if (result.length) return reply(200, { ok: true, result });
        return setTimeout(() => reply(200, { ok: true, result: [] }), 200);
      }
      if (method === "sendMessage") {
        stats.attempts += 1;
        if (stats.attempts === 1) {
          res.writeHead(200, { "content-type": "text/plain" });
          res.end("");
          return;
        }
        return reply(200, { ok: true, result: { message_id: 2, chat: { id: body.chat_id } } });
      }
      return reply(200, { ok: true, result: true });
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "telegram-ack-"));
  const bridge = spawn(process.execPath, [path.join(__dirname, "../src/index.mjs")], {
    env: {
      ...process.env,
      TELEGRAM_BOT_TOKEN: "123:test",
      TELEGRAM_API_BASE: `http://127.0.0.1:${server.address().port}`,
      TELEGRAM_CHAT_ALLOWLIST: "111",
      TELEGRAM_THREAD_MAP_PATH: path.join(stateDir, "thread-map.json"),
      TELEGRAM_POLL_TIMEOUT_SECONDS: "1",
      CODEWHALE_RUNTIME_URL: "http://127.0.0.1:9",
      CODEWHALE_RUNTIME_TOKEN: "test"
    },
    stdio: "ignore"
  });
  t.after(async () => {
    bridge.kill("SIGKILL");
    server.close();
    await fs.rm(stateDir, { recursive: true, force: true });
  });

  const deadline = Date.now() + 15000;
  while ((stats.attempts < 2 || !stats.offsets.includes(601)) && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 50));
  }

  assert.equal(stats.attempts, 2, `unconfirmed 200 response was not retried: ${JSON.stringify(stats)}`);
  assert.ok(stats.offsets.includes(601), `update offset did not advance after ok=true: ${JSON.stringify(stats)}`);
});

test("unconfirmed progress is not resent and the initiator can retrieve the whole reply", async (t) => {
  const stateDir = await fs.mkdtemp(path.join(os.tmpdir(), "telegram-progress-"));
  t.after(() => fs.rm(stateDir, { recursive: true, force: true }));
  const confirmed = "A".repeat(256);
  const unconfirmed = "B".repeat(256);
  const updates = ["hello", "/status", "/status", "/status"].map((input, index) => {
    const update = message(700 + index, -111, input);
    update.message.chat.type = "group";
    update.message.from.id = index === 1 ? 222 : 111;
    return update;
  });
  const fixture = [new URL("../src/index.mjs", import.meta.url).href, updates, confirmed, unconfirmed];
  const { stdout } = await promisify(execFile)(process.execPath, [
    "--input-type=module", "--eval", `await (${runProgressFixture})(${JSON.stringify(fixture)});`
  ], {
    env: {
      ...process.env,
      TELEGRAM_BOT_TOKEN: "123:test",
      TELEGRAM_API_BASE: "http://telegram.test",
      TELEGRAM_CHAT_ALLOWLIST: "-111",
      TELEGRAM_ALLOW_GROUPS: "true",
      TELEGRAM_REQUIRE_PREFIX_IN_GROUP: "false",
      TELEGRAM_MAX_REPLY_CHARS: "256",
      TELEGRAM_THREAD_MAP_PATH: path.join(stateDir, "thread-map.json"),
      TELEGRAM_UPDATE_OFFSET: "0",
      CODEWHALE_RUNTIME_URL: "http://runtime.test",
      CODEWHALE_RUNTIME_TOKEN: "test",
      CODEWHALE_TURN_TIMEOUT_MS: "10000"
    },
    timeout: 10000
  });

  const { sends, cursors } = JSON.parse(stdout.trim().split("\n").at(-1));
  const replyTo = (id) => sends.filter((send) => send.updateId === id).map((send) => send.text).join("").replaceAll("\\", "");
  assert.deepEqual(cursors, ["0", "3"]);
  assert.ok(replyTo(702).includes(`Retained reply (the earlier delivery may have succeeded):\n\n${confirmed}${unconfirmed}TAIL`), replyTo(702));
  assert.match(replyTo(700), /retrieve the full reply with \/status/);
  assert.deepEqual(sends.filter(({ updateId, text }) => updateId === 700 && /A{10}|B{10}|TAIL/.test(text)).map(({ text }) => text), [confirmed, unconfirmed]);
  assert.doesNotMatch(replyTo(701), /Retained reply|TAIL/);
  assert.doesNotMatch(replyTo(703), /Retained reply|TAIL/);
});

async function runProgressFixture([entry, updates, confirmed, unconfirmed]) {
  const { readFile } = await import("node:fs/promises");
  let now = Date.now();
  Date.now = () => now;
  const sends = [];
  const cursors = [];
  let updateId;
  const turn = { id: "turn", thread_id: "thread", status: "completed" };
  const delta = (seq, delta) => ({ seq, event: "item.delta", payload: { kind: "agent_message", delta } });

  globalThis.fetch = async (url, { body } = {}) => {
    const route = new URL(url);
    const json = (payload, status = 200) => new Response(JSON.stringify(payload), { status });
    switch (route.pathname) {
      case "/bot123:test/getUpdates": {
        const update = updates.find((candidate) => candidate.update_id >= (JSON.parse(body).offset || 0));
        if (!update) {
          process.emit("SIGTERM");
          return json({ ok: true, result: [] });
        }
        if (update !== updates[0]) {
          const state = JSON.parse(await readFile(process.env.TELEGRAM_THREAD_MAP_PATH, "utf8"));
          if (cursors.length < 2 || state.chats["-111"].activeTurnId !== null) {
            await new Promise((resolve) => setTimeout(resolve, 10));
            return json({ ok: true, result: [] });
          }
        }
        updateId = update.update_id;
        return json({ ok: true, result: [update] });
      }
      case "/bot123:test/sendMessage": {
        const { text } = JSON.parse(body);
        sends.push({ updateId, text });
        if (updateId === updates[0].update_id) {
          if (text === confirmed || text === unconfirmed) now += 15001;
          if (text === unconfirmed) return json({ ok: false, error_code: 503 }, 503);
        }
        return json({ ok: true, result: { message_id: sends.length } });
      }
      case "/bot123:test/sendChatAction":
      case "/bot123:test/setMyCommands":
        return json({ ok: true, result: true });
      case "/v1/threads/thread/events": {
        const cursor = route.searchParams.get("since_seq");
        cursors.push(cursor);
        now += 15001;
        const records = cursor === "0"
          ? [delta(1, confirmed + unconfirmed[0]), delta(2, unconfirmed.slice(1) + "T"), delta(3, "A"), { event: "stream.end" }]
          : [delta(4, "IL"), { seq: 5, event: "turn.completed", payload: { turn } }];
        return new Response(records.map((record) => `data: ${JSON.stringify({ ...record, thread_id: "thread", turn_id: "turn" })}\n\n`).join(""));
      }
      case "/v1/threads": return json({ id: "thread" });
      case "/v1/threads/thread": return json({ latest_seq: 0, turns: [] });
      case "/v1/threads/thread/turns": return json({ turn });
      case "/health": return json({ status: "ok" });
      case "/v1/runtime/info": return json({ capabilities: {} });
      case "/v1/workspace/status": return json({ workspace: "test" });
      default: throw new Error(`Unexpected request: ${url}`);
    }
  };

  await import(entry);
  console.log(JSON.stringify({ sends, cursors }));
}
