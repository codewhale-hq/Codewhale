import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";

const run = promisify(execFile);
const entry = fileURLToPath(new URL("../src/index.mjs", import.meta.url));

const transport = (scenario, input) => `
import { EventEmitter } from "node:events";
import { readFile } from "node:fs/promises";
let id = 0;
const calls = [];
export const generateReqId = () => String(++id);
export class WSClient extends EventEmitter {
  connect() {
    const run = (${scenario});
    run({
      input: ${JSON.stringify(input)},
      send: (msgid, content) => this.listeners("message")[0]({ body: {
        msgid, chatid: "fixture-chat", from: { userid: "fixture-user" }, msgtype: "text", text: { content }
      } }),
      onReply: (hook) => { this.replyHook = hook; },
      control: async (route) => {
        const response = await fetch(process.env.CODEWHALE_RUNTIME_URL + route, { method: "POST" });
        if (!response.ok) throw new Error("Fixture request failed: " + route);
      },
      readChat: async () => JSON.parse(await readFile(process.env.WECOM_THREAD_MAP_PATH, "utf8")).chats["fixture-chat"]
    }).then((result) => {
      process.stdout.write("REPLIES " + JSON.stringify({ calls, result }) + "\\n", () => process.exit(0));
    }, (error) => {
      console.error(error);
      process.exit(1);
    });
  }
  async replyStream(frame, id, text, finish) {
    const reply = { messageId: frame.body.msgid, id, text, finish };
    calls.push(reply);
    await this.replyHook?.(reply);
  }
}
`;

const loader = `
export function resolve(specifier, context, nextResolve) {
  if (specifier === "@wecom/aibot-node-sdk") {
    return { url: new URL("./transport.mjs", import.meta.url).href, shortCircuit: true };
  }
  return nextResolve(specifier, context);
}
`;

async function runBridge(t, handleRequest, {
  scenario = async ({ send }) => send("message-1", "Send an example"), input = null, timeoutMs = 900_000
} = {}) {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom #replies-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await writeFile(path.join(dir, "transport.mjs"), transport(scenario, input));
  const loaderPath = path.join(dir, "loader.mjs");
  await writeFile(loaderPath, loader);

  const server = createServer(async (request, response) => {
    const route = new URL(request.url, "http://localhost").pathname;
    const body = await handleRequest(`${request.method} ${route}`, response, request);
    if (response.headersSent) return;
    response.writeHead(body ? 200 : 404, { "content-type": "application/json" });
    response.end(JSON.stringify(body ?? { error: route }));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => new Promise((resolve) => {
    server.close(resolve);
    server.closeAllConnections();
  }));

  const { stdout } = await run(process.execPath, ["--experimental-loader", pathToFileURL(loaderPath).href, entry], {
    timeout: 8_000,
    env: {
      WECOM_BOT_ID: "fixture-bot",
      WECOM_BOT_SECRET: "fixture-secret",
      WECOM_CHAT_ALLOWLIST: "fixture-user",
      WECOM_THREAD_MAP_PATH: path.join(dir, "thread-map.json"),
      CODEWHALE_RUNTIME_TOKEN: "fixture-token",
      CODEWHALE_RUNTIME_URL: `http://127.0.0.1:${server.address().port}`,
      CODEWHALE_WORKSPACE: dir,
      CODEWHALE_TURN_TIMEOUT_MS: String(timeoutMs),
    },
  });
  const receipt = stdout.split("\n").find((line) => line.startsWith("REPLIES "));
  assert.ok(receipt);
  return JSON.parse(receipt.slice("REPLIES ".length));
}

function writeEvents(response, n, seq, events) {
  response.write(events.map(([event, payload], index) => `data: ${JSON.stringify({
    event, payload, thread_id: `thread-${n}`, turn_id: `turn-${n}`, seq: seq + index,
  })}\n\n`).join(""));
}

const delta = (text) => ["item.delta", { kind: "agent_message", delta: text }];
const terminal = (status = "completed") => ["turn.completed", { turn: { status } }];

async function repliesFor(t, events, { endStream = true, timeoutMs = 900_000 } = {}) {
  const { calls: [started, ...replies] } = await runBridge(t, (route, response) => {
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, events);
      if (endStream) response.end();
      return;
    }
    return {
      "POST /v1/threads": { id: "thread-1" },
      "GET /v1/threads/thread-1": { latest_seq: 0, turns: [] },
      "POST /v1/threads/thread-1/turns": { turn: { id: "turn-1" } },
    }[route];
  }, { timeoutMs });
  assert.equal(started?.text, "Started turn turn-1");
  return replies.map(({ id, text, finish }) => ({ id, text, finish }));
}

test("a long WeCom reply stays within the message cap and arrives in full", async (t) => {
  const preview = "例".repeat(800);
  const remainder = "题".repeat(1500);
  const chunks = await repliesFor(t, [
    ["item.delta", { kind: "agent_message", delta: preview }],
    ["item.delta", { kind: "agent_message", delta: remainder }],
    ["turn.completed", { turn: { id: "turn-1", status: "completed" } }],
  ]);
  assert.ok(chunks.every((reply) => Buffer.byteLength(reply.text) <= 3800),
    `reply sizes: ${chunks.map((reply) => Buffer.byteLength(reply.text)).join(", ")}`);
  assert.equal(chunks[0].text, preview);
  assert.equal(chunks[0].finish, false);
  const finished = chunks.filter((reply) => reply.finish);
  assert.equal(finished.length, 2);
  assert.equal(finished[0].id, chunks[0].id);
  assert.notEqual(finished[0].id, finished[1].id);
  assert.equal(finished.map((reply) => reply.text).join(""), preview + remainder);
});

test("an observation timeout finishes the open WeCom preview", async (t) => {
  const partial = "Partial answer";
  const chunks = await repliesFor(t, [
    ["item.delta", { kind: "agent_message", delta: partial }],
  ], { endStream: false, timeoutMs: 1_000 });
  assert.equal(chunks.length, 2);
  const [preview, finished] = chunks;
  assert.equal(preview.finish, false);
  assert.equal(preview.text, partial);
  assert.deepEqual(finished, {
    id: preview.id,
    text: `${partial}\n\nTurn observation timed out after 1s.`,
    finish: true,
  });
});

test("a rejected WeCom start notice does not prevent turn completion", async (t) => {
  const requests = [];
  const answer = "Example answer";
  const { calls, result } = await runBridge(t, (route, response) => {
    requests.push(route);
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return { latest_seq: 0, turns: [] };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        response.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(response, 1, 1, [delta(answer), terminal()]);
        response.end();
        return;
    }
  }, {
    scenario: async ({ send, onReply, readChat }) => {
      let activeTurnIdAtNotice;
      onReply(async ({ text }) => {
        if (text === "Started turn turn-1") {
          activeTurnIdAtNotice = (await readChat()).activeTurnId;
          throw new Error("Fixture start notice rejected");
        }
      });
      await send("message-1", "Send an example");
      return { activeTurnIdAtNotice, finished: await readChat() };
    }
  });
  assert.equal(requests.filter((route) => route === "POST /v1/threads/thread-1/turns").length, 1);
  assert.equal(requests.filter((route) => route === "GET /v1/threads/thread-1/events").length, 1);
  assert.deepEqual(calls.map(({ text, finish }) => [text, finish]), [
    ["Started turn turn-1", true],
    [answer, false],
    [answer, true],
  ]);
  assert.equal(result.activeTurnIdAtNotice, "turn-1");
  assert.equal(result.finished.activeTurnId, null);
});

test("/new isolates the new WeCom reply and cursor from the old observer", async (t) => {
  let threadCount = 0;
  let oldStream;
  const { calls, result } = await runBridge(t, (route, response) => {
    switch (route) {
      case "POST /v1/threads": return { id: `thread-${++threadCount}` };
      case "GET /v1/threads/thread-1": return { latest_seq: 0, turns: [] };
      case "GET /v1/threads/thread-2": return { latest_seq: 10, turns: [] };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "POST /v1/threads/thread-2/turns": return { turn: { id: "turn-2" } };
      case "GET /v1/threads/thread-1/events":
        oldStream = response;
        oldStream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(oldStream, 1, 1, [delta("O")]);
        return;
      case "POST /fixture/old-delta":
        writeEvents(oldStream, 1, 2, [delta("LD"), delta("")]);
        return {};
      case "GET /v1/threads/thread-2/events":
        response.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(response, 2, 11, [delta("NEW"), terminal()]);
        response.end();
        return;
      case "POST /fixture/finish-old":
        writeEvents(oldStream, 1, 4, [terminal()]);
        oldStream.end();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let resolveFirstPreview;
      let resolveAfterLateDelta;
      const firstPreview = new Promise((resolve) => { resolveFirstPreview = resolve; });
      const afterLateDelta = new Promise((resolve) => { resolveAfterLateDelta = resolve; });
      let latePreviews = 0;
      onReply(async ({ messageId, text, finish }) => {
        if (messageId === "old" && !finish && text === "O") resolveFirstPreview();
        if (messageId === "old" && !finish && text === "OLD" && ++latePreviews === 2) resolveAfterLateDelta();
        if (messageId === "next" && text === "Started turn turn-2") {
          await control("/fixture/old-delta");
          await afterLateDelta;
        }
      });
      const old = send("old", "First prompt");
      await firstPreview;
      await send("switch", "/new");
      await send("next", "Second prompt");
      const before = await readChat();
      await control("/fixture/finish-old");
      await old;
      return { before, after: await readChat() };
    }
  });
  const finals = (messageId) => calls.filter((reply) => reply.messageId === messageId && reply.finish).map((reply) => reply.text);
  assert.deepEqual(finals("next"), ["Started turn turn-2", "NEW"]);
  assert.deepEqual(finals("old"), ["Started turn turn-1", "OLD"]);
  assert.equal(result.before.threadId, "thread-2");
  assert.equal(result.before.lastSeq, 12);
  assert.equal(result.before.activeTurnId, null);
  assert.equal(result.before.responseText, "");
  assert.deepEqual(result.after, result.before);
});

for (const [decision, status, reply] of [["allow", "completed", "Approved answer"], ["deny", "canceled", "Turn canceled."]]) {
  test(`/${decision} leaves cursor tracking to the turn's ${status} event`, async (t) => {
    let stream;
    const decisions = [];
    const { calls, result } = await runBridge(t, async (route, response, request) => {
      switch (route) {
        case "POST /v1/threads": return { id: "thread-1" };
        case "GET /v1/threads/thread-1": return {
          latest_seq: stream ? 1 : 0,
          turns: stream ? [{ id: "turn-1", status: "in_progress" }] : [],
          pending_approvals: stream && !decisions.length ? [{ id: "approval-1", turn_id: "turn-1" }] : [],
        };
        case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
        case "POST /v1/threads/thread-1/turns/turn-1/steer": return {};
        case "GET /v1/threads/thread-1/events":
          stream = response;
          stream.writeHead(200, { "content-type": "text/event-stream" });
          writeEvents(stream, 1, 1, [["approval.required", { approval_id: "approval-1" }]]);
          return;
        case "POST /v1/approvals/approval-1": {
          let body = "";
          for await (const chunk of request) body += chunk;
          decisions.push(JSON.parse(body));
          return {};
        }
        case "POST /fixture/settle":
          writeEvents(stream, 1, 2, status === "completed"
            ? [delta("Approved answer"), terminal()]
            : [["turn.lifecycle", { status }]]);
          stream.end();
          return {};
      }
    }, {
      input: decision,
      scenario: async ({ send, onReply, control, readChat, input }) => {
        let resolveApproval;
        const approval = new Promise((resolve) => { resolveApproval = resolve; });
        onReply(({ text }) => { if (text.includes("approval_id=approval-1")) resolveApproval(); });
        const turn = send("turn", "Do something requiring approval");
        await approval;
        await send("decision", `/${input} approval-1`);
        const { activeTurnId } = await readChat();
        if (input === "allow") await send("follow-up", "More detail");
        await control("/fixture/settle");
        await turn;
        return { activeTurnId, finished: await readChat() };
      }
    });
    assert.deepEqual(decisions, [{ decision, remember: false }]);
    if (decision === "allow") {
      assert.ok(calls.some(({ messageId, text }) => messageId === "follow-up" && text === "[running] forwarded to the active turn: More detail"));
    }
    assert.equal(calls.filter(({ messageId, finish }) => messageId === "turn" && finish).at(-1)?.text, reply);
    assert.equal(result.activeTurnId, "turn-1");
    assert.equal(result.finished.lastSeq, status === "completed" ? 3 : 2);
    assert.equal(result.finished.activeTurnId, null);
  });
}
