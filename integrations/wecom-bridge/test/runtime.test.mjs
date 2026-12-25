import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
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
      send: (msgid, content, fromUserId = "fixture-user") => this.listeners("message")[0]({ body: {
        msgid, chatid: "fixture-chat", from: { userid: fromUserId }, msgtype: "text", text: { content }
      } }),
      sendMedia: (msgid, msgtype, payload) => this.listeners("message")[0]({ body: {
        msgid, chatid: "fixture-chat", from: { userid: "fixture-user" }, msgtype, [msgtype]: payload
      } }),
      sendRaw: (body) => this.listeners("message")[0]({ body }),
      onReply: (hook) => { this.replyHook = hook; },
      onDownload: (hook) => { this.downloadHook = hook; },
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
  async downloadFile(url, aeskey) {
    if (this.downloadHook) return this.downloadHook(url, aeskey);
    throw new Error("unexpected downloadFile");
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
  scenario = async ({ send }) => send("message-1", "Send an example"), input = null, timeoutMs = 900_000, requestTimeoutMs = 15_000, approvalTimeoutMs = null, allowlist = "fixture-user", initialThreadMap = null, threadMapPath = null
} = {}) {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom #replies-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await writeFile(path.join(dir, "transport.mjs"), transport(scenario, input));
  const mapPath = threadMapPath || path.join(dir, "thread-map.json");
  if (initialThreadMap) {
    await writeFile(mapPath, JSON.stringify(initialThreadMap));
  }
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
      WECOM_CHAT_ALLOWLIST: allowlist,
      WECOM_THREAD_MAP_PATH: mapPath,
      CODEWHALE_RUNTIME_TOKEN: "fixture-token",
      CODEWHALE_RUNTIME_URL: `http://127.0.0.1:${server.address().port}`,
      CODEWHALE_WORKSPACE: dir,
      CODEWHALE_TURN_TIMEOUT_MS: String(timeoutMs),
      CODEWHALE_RUNTIME_REQUEST_TIMEOUT_MS: String(requestTimeoutMs),
      ...(approvalTimeoutMs !== null ? { WECOM_APPROVAL_TIMEOUT_MS: String(approvalTimeoutMs) } : {}),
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

test("/interrupt does not resurrect a turn that finished before the POST replies", async (t) => {
  let stream;
  let releaseInterrupt;
  let interruptEnteredResolve;
  const interruptEntered = new Promise((resolve) => { interruptEnteredResolve = resolve; });
  const interruptGate = new Promise((resolve) => { releaseInterrupt = resolve; });
  const { calls, result } = await runBridge(t, async (route, response) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return {
        latest_seq: stream ? 1 : 0,
        turns: stream ? [{ id: "turn-1", status: "in_progress" }] : []
      };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        stream = response;
        stream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(stream, 1, 1, [delta("working")]);
        return;
      case "POST /v1/threads/thread-1/turns/turn-1/interrupt":
        interruptEnteredResolve();
        await interruptGate;
        return { id: "turn-1", status: "interrupted" };
      case "POST /fixture/wait-interrupt":
        await interruptEntered;
        return {};
      case "POST /fixture/finish-and-release":
        writeEvents(stream, 1, 2, [terminal()]);
        stream.end();
        return {};
      case "POST /fixture/release-interrupt":
        releaseInterrupt();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let resolvePreview;
      const preview = new Promise((resolve) => { resolvePreview = resolve; });
      onReply(({ messageId, finish }) => {
        if (messageId === "turn" && !finish) resolvePreview();
      });
      const turn = send("turn", "Run work");
      await preview;
      const interrupt = send("interrupt", "/interrupt");
      await control("/fixture/wait-interrupt");
      await control("/fixture/finish-and-release");
      await turn;
      await control("/fixture/release-interrupt");
      await interrupt;
      return { chat: await readChat() };
    }
  });
  assert.ok(calls.some((call) => call.messageId === "interrupt" && call.text === "Interrupt requested for turn-1"));
  assert.equal(result.chat.threadId, "thread-1");
  assert.equal(result.chat.activeTurnId, null);
});

test("/interrupt does not overwrite /new rebinding or track an unwatched runtime turn", async (t) => {
  let threadCount = 0;
  let stream;
  let releaseInterrupt;
  let interruptEnteredResolve;
  const interruptEntered = new Promise((resolve) => { interruptEnteredResolve = resolve; });
  const interruptGate = new Promise((resolve) => { releaseInterrupt = resolve; });
  let runningOnThread2 = false;
  const { calls, result } = await runBridge(t, async (route, response) => {
    switch (route) {
      case "POST /v1/threads": return { id: `thread-${++threadCount}` };
      case "GET /v1/threads/thread-1": return {
        latest_seq: stream ? 1 : 0,
        turns: stream ? [{ id: "turn-1", status: "in_progress" }] : []
      };
      case "GET /v1/threads/thread-2": return {
        latest_seq: 2,
        turns: runningOnThread2 ? [{ id: "turn-tui", status: "in_progress" }] : []
      };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        stream = response;
        stream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(stream, 1, 1, [delta("working")]);
        return;
      case "POST /v1/threads/thread-1/turns/turn-1/interrupt":
        interruptEnteredResolve();
        await interruptGate;
        return { id: "turn-1", status: "interrupted" };
      case "POST /v1/threads/thread-2/turns/turn-tui/interrupt":
        return { id: "turn-tui", status: "interrupted" };
      case "POST /fixture/wait-interrupt":
        await interruptEntered;
        return {};
      case "POST /fixture/enable-tui-turn":
        runningOnThread2 = true;
        return {};
      case "POST /fixture/release-interrupt":
        releaseInterrupt();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let resolvePreview;
      const preview = new Promise((resolve) => { resolvePreview = resolve; });
      onReply(({ messageId, finish }) => {
        if (messageId === "turn" && !finish) resolvePreview();
      });
      void send("turn", "Run work");
      await preview;
      const interrupt = send("interrupt-1", "/interrupt");
      await control("/fixture/wait-interrupt");
      await send("rebind", "/new");
      await control("/fixture/release-interrupt");
      await interrupt;
      const afterRebind = await readChat();
      await control("/fixture/enable-tui-turn");
      await send("interrupt-tui", "/interrupt");
      const afterUnwatched = await readChat();
      return { afterRebind, afterUnwatched };
    }
  });
  assert.equal(result.afterRebind.threadId, "thread-2");
  assert.equal(result.afterRebind.activeTurnId, null);
  assert.ok(calls.some((call) => call.messageId === "interrupt-tui" && call.text === "Interrupt requested for turn-tui"));
  assert.equal(result.afterUnwatched.threadId, "thread-2");
  assert.equal(result.afterUnwatched.activeTurnId, null);
});

test("media download and handler errors redact WECOM_BOT_SECRET and CODEWHALE_RUNTIME_TOKEN", async (t) => {
  const { calls } = await runBridge(t, () => ({}), {
    scenario: async ({ sendMedia, onDownload }) => {
      onDownload(async () => {
        throw { errcode: 40001, errmsg: "secret=fixture-secret token=fixture-token" };
      });
      await sendMedia("media-1", "file", { url: "https://example.invalid/file", aeskey: "abc" });
      return {};
    }
  });
  const reply = calls.find((call) => call.messageId === "media-1" && call.text.startsWith("Download failed"));
  assert.ok(reply, `expected download failure reply, got: ${JSON.stringify(calls)}`);
  assert.equal(reply.text.includes("fixture-secret"), false);
  assert.equal(reply.text.includes("fixture-token"), false);
  assert.equal(reply.text.includes("[object Object]"), false);
  assert.match(reply.text, /errcode=40001: secret=<redacted> token=<redacted>/);
});

test("/interrupt targets the live runtime turn when a stale activeTurnId remains from timeout", async (t) => {
  let liveTurnId = "turn-1";
  const interrupted = [];
  const { calls, result } = await runBridge(t, (route, response) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return {
        latest_seq: 1,
        turns: liveTurnId === "turn-1" ? [] : [{ id: liveTurnId, status: "in_progress" }]
      };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        response.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(response, 1, 1, [delta("partial")]);
        return;
      case "POST /fixture/start-turn-2":
        liveTurnId = "turn-2";
        return {};
      case "POST /v1/threads/thread-1/turns/turn-2/steer":
        return {};
      case "POST /v1/threads/thread-1/turns/turn-2/interrupt":
        interrupted.push("turn-2");
        return { id: "turn-2", status: "interrupted" };
    }
  }, {
    timeoutMs: 120,
    scenario: async ({ send, control, readChat }) => {
      await send("turn-1", "First prompt");
      await control("/fixture/start-turn-2");
      await send("steer", "Nudge live turn");
      await send("interrupt", "/interrupt");
      return { chat: await readChat() };
    }
  });
  assert.deepEqual(interrupted, ["turn-2"]);
  assert.ok(calls.some((call) => call.messageId === "interrupt" && call.text === "Interrupt requested for turn-2"));
  assert.equal(result.chat.activeTurnId, "turn-1");
});

test("a detached old observer cannot hijack natural-language approval after /new", async (t) => {
  let threadCount = 0;
  let oldStream;
  let newStream;
  const approved = [];
  const { calls } = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: `thread-${++threadCount}` };
      case "GET /v1/threads/thread-1": return { latest_seq: 0, turns: [] };
      case "GET /v1/threads/thread-2": return {
        latest_seq: newStream ? 1 : 0,
        turns: newStream ? [{ id: "turn-2", status: "in_progress" }] : [],
        pending_approvals: newStream && !approved.length ? [{ id: "approval-new", turn_id: "turn-2" }] : []
      };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "POST /v1/threads/thread-2/turns": return { turn: { id: "turn-2" } };
      case "GET /v1/threads/thread-1/events":
        oldStream = response;
        oldStream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(oldStream, 1, 1, [delta("old")]);
        return;
      case "GET /v1/threads/thread-2/events":
        newStream = response;
        newStream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(newStream, 2, 1, [["approval.required", { approval_id: "approval-new" }]]);
        return;
      case "POST /fixture/emit-old-approval":
        writeEvents(oldStream, 1, 2, [["approval.required", { approval_id: "approval-old" }], delta("-after")]);
        return {};
      case "POST /v1/approvals/approval-new": {
        let body = "";
        for await (const chunk of request) body += chunk;
        approved.push({ id: "approval-new", body: JSON.parse(body) });
        return {};
      }
      case "POST /fixture/finish-both":
        writeEvents(newStream, 2, 2, [delta("approved new"), terminal()]);
        newStream.end();
        writeEvents(oldStream, 1, 4, [terminal()]);
        oldStream.end();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control }) => {
      let oldPreviewResolve;
      let newApprovalResolve;
      let oldAfterApprovalResolve;
      const oldPreview = new Promise((resolve) => { oldPreviewResolve = resolve; });
      const newApproval = new Promise((resolve) => { newApprovalResolve = resolve; });
      const oldAfterApproval = new Promise((resolve) => { oldAfterApprovalResolve = resolve; });
      onReply(({ messageId, text, finish }) => {
        if (messageId === "old" && !finish && text === "old") oldPreviewResolve();
        if (messageId === "next" && text.includes("approval_id=approval-new")) newApprovalResolve();
        if (messageId === "old" && !finish && text === "old-after") oldAfterApprovalResolve();
      });
      const oldTurn = send("old", "Old prompt");
      await oldPreview;
      await send("rebind", "/new");
      const newTurn = send("next", "New prompt");
      await newApproval;
      await control("/fixture/emit-old-approval");
      await oldAfterApproval;
      await send("nl-approve", "yes");
      await control("/fixture/finish-both");
      await Promise.all([oldTurn, newTurn]);
      return {};
    }
  });
  assert.deepEqual(approved, [{ id: "approval-new", body: { decision: "allow", remember: false } }]);
  assert.equal(calls.some((call) => call.text.includes("approval-old")), false);
  assert.ok(calls.some((call) => call.messageId === "nl-approve" && call.text === "Approval approval-new: allow"));
});

test("concurrent prompts serialize admission so the second prompt preserves turn order and approvals", async (t) => {
  let turnPosts = 0;
  let firstPostEnteredResolve;
  let releaseFirstPost;
  let secondStream;
  const firstPostEntered = new Promise((resolve) => { firstPostEnteredResolve = resolve; });
  const firstPostGate = new Promise((resolve) => { releaseFirstPost = resolve; });
  const postPrompts = [];
  const approved = [];
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return {
        latest_seq: turnPosts === 0 ? 0 : (turnPosts === 1 ? 2 : 3),
        turns: secondStream && !approved.length ? [{ id: "turn-2", status: "in_progress" }] : [],
        pending_approvals: secondStream && !approved.length ? [{ id: "approval-2", turn_id: "turn-2" }] : []
      };
      case "POST /v1/threads/thread-1/turns": {
        let body = "";
        for await (const chunk of request) body += chunk;
        postPrompts.push(JSON.parse(body).prompt);
        const current = ++turnPosts;
        if (current === 1) {
          firstPostEnteredResolve();
          await firstPostGate;
        }
        return { turn: { id: `turn-${current}` } };
      }
      case "GET /v1/threads/thread-1/events":
        if (new URL(request.url, "http://localhost").searchParams.get("since_seq") === "0") {
          response.writeHead(200, { "content-type": "text/event-stream" });
          writeEvents(response, 1, 1, [delta("first"), terminal()]);
          response.end();
          return;
        }
        secondStream = response;
        secondStream.writeHead(200, { "content-type": "text/event-stream" });
        secondStream.write(`data: ${JSON.stringify({
          event: "approval.required", payload: { approval_id: "approval-2" }, thread_id: "thread-1", turn_id: "turn-2", seq: 3
        })}\n\n`);
        return;
      case "POST /v1/approvals/approval-2": {
        let body = "";
        for await (const chunk of request) body += chunk;
        approved.push(JSON.parse(body));
        return {};
      }
      case "POST /fixture/wait-first-post":
        await firstPostEntered;
        return {};
      case "POST /fixture/release-first-post":
        releaseFirstPost();
        return {};
      case "POST /fixture/finish-second":
        secondStream.write(
          `data: ${JSON.stringify({ event: "item.delta", payload: { kind: "agent_message", delta: "second approved" }, thread_id: "thread-1", turn_id: "turn-2", seq: 4 })}\n\n` +
          `data: ${JSON.stringify({ event: "turn.completed", payload: { turn: { status: "completed" } }, thread_id: "thread-1", turn_id: "turn-2", seq: 5 })}\n\n`
        );
        secondStream.end();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let secondApprovalResolve;
      const secondApproval = new Promise((resolve) => { secondApprovalResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "second" && text.includes("approval_id=approval-2")) secondApprovalResolve();
      });
      const first = send("first", "Prompt A");
      await control("/fixture/wait-first-post");
      const second = send("second", "Prompt B");
      await control("/fixture/release-first-post");
      await secondApproval;
      await send("approve", "yes");
      await control("/fixture/finish-second");
      await Promise.all([first, second]);
      return { chat: await readChat() };
    }
  });
  assert.deepEqual(postPrompts, ["Prompt A", "Prompt B"]);
  assert.deepEqual(approved, [{ decision: "allow", remember: false }]);
  assert.ok(calls.some((call) => call.messageId === "approve" && call.text === "Approval approval-2: allow"));
  assert.equal(result.chat.activeTurnId, null);
});

test("queued prompt refuses instead of redirecting when /resume switches threads while waiting", async (t) => {
  let threadCount = 0;
  let firstPostEnteredResolve;
  let releaseFirstPost;
  const firstPostEntered = new Promise((resolve) => { firstPostEnteredResolve = resolve; });
  const firstPostGate = new Promise((resolve) => { releaseFirstPost = resolve; });
  const submitted = [];
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: `thread-${++threadCount}` };
      case "GET /v1/threads/thread-1": return { latest_seq: 0, turns: [] };
      case "GET /v1/threads/thread-2": return { latest_seq: 0, turns: [] };
      case "POST /v1/threads/thread-1/turns": {
        let body = "";
        for await (const chunk of request) body += chunk;
        submitted.push({ thread: "thread-1", prompt: JSON.parse(body).prompt });
        firstPostEnteredResolve();
        await firstPostGate;
        return { turn: { id: "turn-1" } };
      }
      case "POST /v1/threads/thread-2/turns": {
        let body = "";
        for await (const chunk of request) body += chunk;
        submitted.push({ thread: "thread-2", prompt: JSON.parse(body).prompt });
        return { turn: { id: "turn-2" } };
      }
      case "GET /v1/threads/thread-1/events":
        response.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(response, 1, 1, [delta("first"), terminal()]);
        response.end();
        return;
      case "POST /fixture/wait-first-post":
        await firstPostEntered;
        return {};
      case "POST /fixture/release-first-post":
        releaseFirstPost();
        return {};
    }
  }, {
    scenario: async ({ send, control, readChat }) => {
      await send("create-1", "/new");
      await send("create-2", "/new");
      await send("back-1", "/resume thread-1");
      const first = send("first", "Prompt A");
      await control("/fixture/wait-first-post");
      const second = send("second", "Prompt B");
      await send("switch-2", "/resume thread-2");
      await control("/fixture/release-first-post");
      await Promise.all([first, second]);
      return { chat: await readChat() };
    }
  });
  assert.deepEqual(submitted, [{ thread: "thread-1", prompt: "Prompt A" }]);
  assert.ok(calls.some((call) => call.messageId === "second" && call.text.includes("switched threads")));
  assert.equal(result.chat.threadId, "thread-2");
});

test("same-thread /resume during an in-flight turn POST preserves cursor, origin, and approval", async (t) => {
  let postEnteredResolve;
  let releasePost;
  let stream;
  const postEntered = new Promise((resolve) => { postEnteredResolve = resolve; });
  const postGate = new Promise((resolve) => { releasePost = resolve; });
  const approved = [];
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return {
        latest_seq: stream ? 1 : 0,
        turns: stream && !approved.length ? [{ id: "turn-1", status: "in_progress" }] : [],
        pending_approvals: stream && !approved.length ? [{ id: "approval-1", turn_id: "turn-1" }] : []
      };
      case "POST /v1/threads/thread-1/turns":
        postEnteredResolve();
        await postGate;
        return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        stream = response;
        stream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(stream, 1, 1, [["approval.required", { approval_id: "approval-1" }]]);
        return;
      case "POST /v1/approvals/approval-1": {
        let body = "";
        for await (const chunk of request) body += chunk;
        approved.push(JSON.parse(body));
        return {};
      }
      case "POST /fixture/wait-post":
        await postEntered;
        return {};
      case "POST /fixture/release-post":
        releasePost();
        return {};
      case "POST /fixture/finish":
        writeEvents(stream, 1, 2, [delta("done"), terminal()]);
        stream.end();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let approvalResolve;
      const approvalSeen = new Promise((resolve) => { approvalResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "prompt" && text.includes("approval_id=approval-1")) approvalResolve();
      });
      await send("create", "/new");
      const turn = send("prompt", "Run tool");
      await control("/fixture/wait-post");
      await send("same-resume", "/resume thread-1");
      await control("/fixture/release-post");
      await approvalSeen;
      const midChat = await readChat();
      await send("approve", "yes");
      await control("/fixture/finish");
      await turn;
      return { midChat, finalChat: await readChat() };
    }
  });
  assert.equal(result.midChat.activeTurnId, "turn-1");
  assert.deepEqual(approved, [{ decision: "allow", remember: false }]);
  assert.ok(calls.some((call) => call.messageId === "approve" && call.text === "Approval approval-1: allow"));
  assert.equal(result.finalChat.activeTurnId, null);
});

test("delayed steer reply does not block a later steer and timed-out admission unblocks the next prompt", async (t) => {
  const steers = [];
  let stream;
  let secondSteerResolve;
  const secondSteerArrived = new Promise((resolve) => { secondSteerResolve = resolve; });
  const { calls } = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return {
        latest_seq: stream ? 1 : 0,
        turns: stream ? [{ id: "turn-1", status: "in_progress" }] : []
      };
      case "POST /v1/threads/thread-1/turns": return { turn: { id: "turn-1" } };
      case "GET /v1/threads/thread-1/events":
        stream = response;
        stream.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(stream, 1, 1, [delta("working")]);
        return;
      case "POST /v1/threads/thread-1/turns/turn-1/steer": {
        let body = "";
        for await (const chunk of request) body += chunk;
        steers.push(JSON.parse(body).prompt);
        if (steers.length === 2) secondSteerResolve();
        return {};
      }
      case "POST /fixture/wait-second-steer":
        await secondSteerArrived;
        return {};
      case "POST /fixture/finish":
        writeEvents(stream, 1, 2, [delta(" done"), terminal()]);
        stream.end();
        return {};
    }
  }, {
    scenario: async ({ send, onReply, control }) => {
      let workingResolve;
      let steer1ReplyStartedResolve;
      let releaseSteer1Reply;
      const working = new Promise((resolve) => { workingResolve = resolve; });
      const steer1ReplyStarted = new Promise((resolve) => { steer1ReplyStartedResolve = resolve; });
      const steer1ReplyGate = new Promise((resolve) => { releaseSteer1Reply = resolve; });
      onReply(async ({ messageId, text, finish }) => {
        if (messageId === "first" && !finish && text === "working") workingResolve();
        if (messageId === "steer-1" && text.startsWith("[running] forwarded")) {
          steer1ReplyStartedResolve();
          await steer1ReplyGate;
        }
      });
      const turn = send("first", "Start");
      await working;
      const s1 = send("steer-1", "First steer");
      await steer1ReplyStarted;
      const s2 = send("steer-2", "Second steer");
      await control("/fixture/wait-second-steer");
      releaseSteer1Reply();
      await Promise.all([s1, s2]);
      await control("/fixture/finish");
      await turn;
      return {};
    }
  });
  assert.deepEqual(steers, ["First steer", "Second steer"]);
  assert.ok(calls.some((call) => call.messageId === "steer-2" && call.text.includes("Second steer")));

  let posts = 0;
  const completedPrompts = [];
  const timedOut = await runBridge(t, async (route, response, request) => {
    switch (route) {
      case "POST /v1/threads": return { id: "thread-1" };
      case "GET /v1/threads/thread-1": return { latest_seq: 0, turns: [] };
      case "POST /v1/threads/thread-1/turns": {
        let body = "";
        for await (const chunk of request) body += chunk;
        const prompt = JSON.parse(body).prompt;
        if (++posts === 1) return new Promise(() => {});
        completedPrompts.push(prompt);
        return { turn: { id: "turn-1" } };
      }
      case "GET /v1/threads/thread-1/events":
        response.writeHead(200, { "content-type": "text/event-stream" });
        writeEvents(response, 1, 1, [delta("recovered"), terminal()]);
        response.end();
        return;
    }
  }, {
    requestTimeoutMs: 120,
    scenario: async ({ send }) => {
      await send("create", "/new");
      const stuck = send("stuck", "Hung admission");
      const next = send("next", "Recovered prompt");
      await Promise.all([stuck, next]);
      return {};
    }
  });
  assert.deepEqual(completedPrompts, ["Recovered prompt"]);
  assert.ok(timedOut.calls.some((call) => call.messageId === "stuck" && call.text.includes("Check /threads")));
  assert.ok(timedOut.calls.some((call) => call.messageId === "next" && call.text === "recovered"));
});

test("timed-out turn POST reconciles across 409 conflict, reports uncertainty on 404, and skips terminal replays", async (t) => {
  const operations = new Map();
  let lookupAttempts = 0;
  let stream;
  const approved = [];
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: stream ? 1 : 0,
        turns: stream && !approved.length ? [{ id: "turn-1", status: "in_progress" }] : [],
        pending_approvals: stream && !approved.length ? [{ id: "approval-1", turn_id: "turn-1" }] : []
      };
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      if (parsed.prompt === "Already done") {
        return { turn: { id: "turn-done", status: "completed" }, idempotent_replay: true };
      }
      if (parsed.prompt === "Missing receipt") {
        return new Promise(() => {});
      }
      if (parsed.operation_key) {
        operations.set(parsed.operation_key, { id: "turn-1", thread_id: "thread-1", status: "in_progress" });
      }
      return new Promise(() => {});
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      const key = decodeURIComponent(route.split("/").at(-1));
      const record = operations.get(key);
      if (!record) return null;
      if (++lookupAttempts === 1) {
        response.writeHead(409, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "admission in progress" } }));
        return;
      }
      return record;
    }
    if (route === "GET /v1/threads/thread-1/events") {
      stream = response;
      stream.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(stream, 1, 1, [["approval.required", { approval_id: "approval-1" }]]);
      return;
    }
    if (route === "POST /v1/approvals/approval-1") {
      let body = "";
      for await (const chunk of request) body += chunk;
      approved.push(JSON.parse(body));
      return {};
    }
    if (route === "POST /fixture/finish") {
      writeEvents(stream, 1, 2, [delta("reconciled"), terminal()]);
      stream.end();
      return {};
    }
  }, {
    requestTimeoutMs: 150,
    scenario: async ({ send, onReply, control, readChat }) => {
      let approvalResolve;
      const approvalSeen = new Promise((resolve) => { approvalResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "prompt" && text.includes("approval_id=approval-1")) approvalResolve();
      });
      await send("create", "/new");
      const turn = send("prompt", "Slow response turn");
      await approvalSeen;
      await send("approve", "yes");
      await control("/fixture/finish");
      await turn;
      await send("replay", "Already done");
      const afterReplay = await readChat();
      await send("unknown", "Missing receipt");
      return { afterReplay, finalChat: await readChat() };
    }
  });
  assert.ok(lookupAttempts >= 2);
  assert.deepEqual(approved, [{ decision: "allow", remember: false }]);
  assert.ok(calls.some((call) => call.messageId === "prompt" && call.text === "reconciled"));
  assert.ok(calls.some((call) => call.messageId === "approve" && call.text === "Approval approval-1: allow"));
  assert.equal(result.afterReplay.activeTurnId, null);
  assert.ok(calls.some((call) => call.messageId === "replay" && call.text === "Turn turn-done already completed."));
  assert.equal(calls.some((call) => call.messageId === "replay" && call.text.includes("Started turn")), false);
  assert.ok(calls.some((call) => call.messageId === "unknown" && call.text.includes("Check /threads")));
  assert.equal(calls.some((call) => call.messageId === "unknown" && call.text.includes("Failed to handle")), false);
  assert.equal(result.finalChat.activeTurnId, null);
});

test("transient startup capability failure retries, dropped POST response reconciles, and duplicate msgid does not double-steer", async (t) => {
  let infoCalls = 0;
  let steerCalls = 0;
  let stream;
  const operations = new Map();
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      infoCalls += 1;
      if (infoCalls === 1) {
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "starting" } }));
        return;
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: stream ? 1 : 0,
        turns: stream ? [{ id: "turn-1", status: "in_progress" }] : []
      };
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      if (parsed.operation_key) {
        operations.set(parsed.operation_key, { id: "turn-1", thread_id: "thread-1", status: "in_progress" });
      }
      response.writeHead(201, { "content-type": "application/json", "content-length": "200" });
      response.write("{\"turn\":");
      response.destroy();
      return;
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      const key = decodeURIComponent(route.split("/").at(-1));
      return operations.get(key) || null;
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-1/steer") {
      steerCalls += 1;
      return {};
    }
    if (route === "GET /v1/threads/thread-1/events") {
      stream = response;
      stream.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(stream, 1, 1, [delta("alive")]);
      return;
    }
    if (route === "POST /fixture/finish") {
      writeEvents(stream, 1, 2, [delta(" done"), terminal()]);
      stream.end();
      return {};
    }
  }, {
    scenario: async ({ send, onReply, control, readChat }) => {
      let aliveResolve;
      const alive = new Promise((resolve) => { aliveResolve = resolve; });
      onReply(({ messageId, text, finish }) => {
        if (messageId === "dup-msg" && !finish && text === "alive") aliveResolve();
      });
      await send("create", "/new");
      const first = send("dup-msg", "Start with dropped 201");
      await alive;
      await send("dup-msg", "Start with dropped 201");
      await control("/fixture/finish");
      await first;
      return { chat: await readChat() };
    }
  });
  assert.ok(infoCalls >= 2);
  assert.equal(steerCalls, 0);
  assert.ok(calls.some((call) => call.messageId === "dup-msg" && call.text === "alive done"));
  assert.equal(calls.some((call) => call.text.includes("Failed to handle")), false);
  assert.equal(result.chat.activeTurnId, null);
});

test("stalled capability probe does not block POST, /new during capability retry blocks old-thread POST, truncated 503 skips lookup, and terminal recovery streams answer", async (t) => {
  let infoCalls = 0;
  let lookupCalls = 0;
  let threadCounter = 0;
  let releaseSecondInfo;
  let fastTurnCompleted = false;
  const postedThreads = [];
  const operations = new Map();
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      infoCalls += 1;
      if (infoCalls === 1) {
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "booting" } }));
        return;
      }
      if (infoCalls === 2) {
        return new Promise(() => {});
      }
      if (infoCalls === 3) {
        return new Promise((resolve) => {
          releaseSecondInfo = () => resolve({ capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } });
        });
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /fixture/release-info") {
      releaseSecondInfo?.();
      return {};
    }
    if (route === "POST /v1/threads") {
      threadCounter += 1;
      return { id: `thread-${threadCounter}` };
    }
    if (route.startsWith("GET /v1/threads/") && !route.includes("/events") && !route.includes("/turn-operations/")) {
      if (route === "GET /v1/threads/thread-2" && fastTurnCompleted) {
        return { latest_seq: 2, turns: [{ id: "turn-2", status: "completed" }] };
      }
      return { latest_seq: 0, turns: [] };
    }
    if (route.endsWith("/turns")) {
      const threadId = route.split("/")[3];
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      postedThreads.push({ threadId, prompt: parsed.prompt });
      if (parsed.prompt === "After stalled probe") {
        return { turn: { id: "turn-1", status: "in_progress" } };
      }
      if (parsed.prompt === "Truncated 503") {
        response.writeHead(503, { "content-type": "application/json", "content-length": "100" });
        response.flushHeaders();
        response.write("{\"error\":", () => setTimeout(() => response.destroy(), 10));
        return;
      }
      if (parsed.prompt === "Fast dropped 201") {
        fastTurnCompleted = true;
        if (parsed.operation_key) {
          operations.set(parsed.operation_key, { id: "turn-2", thread_id: threadId, status: "completed" });
        }
        response.writeHead(201, { "content-type": "application/json", "content-length": "100" });
        response.flushHeaders();
        response.write("{\"turn\":", () => setTimeout(() => response.destroy(), 10));
        return;
      }
      if (parsed.prompt === "Dropped 200 replay") {
        if (parsed.operation_key) {
          operations.set(parsed.operation_key, { id: "turn-2", thread_id: threadId, status: "completed" });
        }
        response.writeHead(200, { "content-type": "application/json", "content-length": "100" });
        response.flushHeaders();
        response.write("{\"turn\":", () => setTimeout(() => response.destroy(), 10));
        return;
      }
      return { turn: { id: "turn-unexpected", status: "in_progress" } };
    }
    if (route.includes("/turn-operations/")) {
      lookupCalls += 1;
      const key = decodeURIComponent(route.split("/").at(-1));
      return operations.get(key) || null;
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("probe-ok"), terminal()]);
      response.end();
      return;
    }
    if (route === "GET /v1/threads/thread-2/events") {
      const sinceSeq = Number(new URL(request.url, "http://localhost").searchParams.get("since_seq") || "0");
      response.writeHead(200, { "content-type": "text/event-stream" });
      if (sinceSeq < 2) {
        writeEvents(response, 2, 1, [delta("recovered-answer"), terminal()]);
        response.end();
      }
      return;
    }
  }, {
    requestTimeoutMs: 120,
    scenario: async ({ send, control, readChat }) => {
      await send("c1", "/new");
      await send("m1", "After stalled probe");
      const switched = send("m2", "Should abort after /new");
      await new Promise((resolve) => setTimeout(resolve, 25));
      await send("c2", "/new");
      await control("/fixture/release-info");
      await switched;
      await send("m3", "Truncated 503");
      await send("m4", "Fast dropped 201");
      await send("m5", "Dropped 200 replay");
      return { chat: await readChat() };
    }
  });
  assert.deepEqual(
    postedThreads,
    [
      { threadId: "thread-1", prompt: "After stalled probe" },
      { threadId: "thread-2", prompt: "Truncated 503" },
      { threadId: "thread-2", prompt: "Fast dropped 201" },
      { threadId: "thread-2", prompt: "Dropped 200 replay" }
    ]
  );
  assert.equal(lookupCalls, 2);
  assert.ok(calls.some((call) => call.messageId === "m1" && call.text === "probe-ok"));
  assert.ok(calls.some((call) => call.messageId === "m2" && call.text.includes("switched threads")));
  assert.ok(calls.some((call) => call.messageId === "m3" && call.text.includes("Failed to handle WeCom message")));
  assert.equal(calls.some((call) => call.messageId === "m3" && call.text.includes("Check /threads")), false);
  assert.ok(calls.some((call) => call.messageId === "m4" && call.text === "recovered-answer"));
  assert.equal(calls.some((call) => call.messageId === "m4" && call.text.includes("already completed")), false);
  assert.ok(calls.some((call) => call.messageId === "m5" && call.text === "Turn turn-2 already completed."));
  assert.equal(result.chat.activeTurnId, null);
});

test("post-restart redelivery checks operation key before steering and empty 2xx POST recovers via operation lookup", async (t) => {
  const redeliveredKey = createHash("sha256")
    .update("wecom:fixture-chat:thread-1:prior-msg")
    .digest("hex");
  const operations = new Map([
    [redeliveredKey, { id: "turn-old", thread_id: "thread-1", status: "completed" }]
  ]);
  let activeTurnRunning = true;
  const steerPrompts = [];
  const { calls, result } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: 0,
        turns: activeTurnRunning ? [{ id: "turn-live", status: "in_progress" }] : []
      };
    }
    if (route === "POST /fixture/idle") {
      activeTurnRunning = false;
      return {};
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-live/steer") {
      let body = "";
      for await (const chunk of request) body += chunk;
      steerPrompts.push(JSON.parse(body).prompt);
      return {};
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      if (parsed.operation_key) {
        operations.set(parsed.operation_key, { id: "turn-1", thread_id: "thread-1", status: "in_progress" });
      }
      response.writeHead(200, { "content-type": "application/json" });
      response.end("{}");
      return;
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      const key = decodeURIComponent(route.split("/").at(-1));
      return operations.get(key) || null;
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("recovered-empty-200"), terminal()]);
      response.end();
      return;
    }
  }, {
    requestTimeoutMs: 150,
    scenario: async ({ send, control, readChat }) => {
      await send("c1", "/new");
      await send("prior-msg", "Redelivered after restart");
      await send("fresh-steer", "Steer live turn");
      await control("/fixture/idle");
      await send("empty-200", "Trigger empty 200");
      return { chat: await readChat() };
    }
  });
  assert.deepEqual(steerPrompts, ["Steer live turn"]);
  assert.ok(calls.some((call) => call.messageId === "prior-msg" && call.text === "Turn turn-old already completed."));
  assert.ok(calls.some((call) => call.messageId === "fresh-steer" && call.text.includes("forwarded to the active turn")));
  assert.ok(calls.some((call) => call.messageId === "empty-200" && call.text === "recovered-empty-200"));
  assert.equal(calls.some((call) => call.text.includes("Started turn (unknown)")), false);
  assert.equal(result.chat.activeTurnId, null);
});

test("unknown capabilities suppress steering on restart and pre-submission thread GET failure allows redelivery", async (t) => {
  let infoUnavailable = true;
  let threadGetCount = 0;
  let activeTurnRunning = true;
  let steerCalls = 0;
  const { calls, result } = await runBridge(t, async (route, response) => {
    if (route === "GET /v1/runtime/info") {
      if (infoUnavailable) {
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "unavailable" } }));
        return;
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "POST /fixture/recover") {
      infoUnavailable = false;
      activeTurnRunning = false;
      return {};
    }
    if (route === "GET /v1/threads/thread-1") {
      threadGetCount += 1;
      if (activeTurnRunning) {
        return { latest_seq: 0, turns: [{ id: "turn-live", status: "in_progress" }] };
      }
      if (threadGetCount === 2) {
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "transient detail failure" } }));
        return;
      }
      return { latest_seq: 0, turns: [] };
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-live/steer") {
      steerCalls += 1;
      return {};
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      return { turn: { id: "turn-1", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("redelivered-ok"), terminal()]);
      response.end();
      return;
    }
  }, {
    requestTimeoutMs: 150,
    scenario: async ({ send, control, readChat }) => {
      await send("c1", "/new");
      await send("blocked-steer", "Redelivered while info 503");
      await control("/fixture/recover");
      await send("retry-msg", "Try after transient GET 503");
      await send("retry-msg", "Try after transient GET 503");
      return { chat: await readChat() };
    }
  });
  assert.equal(steerCalls, 0);
  assert.ok(calls.some((call) => call.messageId === "blocked-steer" && call.text.includes("already has active turn")));
  assert.ok(calls.some((call) => call.messageId === "retry-msg" && call.text.includes("Failed to handle WeCom message")));
  assert.ok(calls.some((call) => call.messageId === "retry-msg" && call.text === "redelivered-ok"));
  assert.equal(result.chat.activeTurnId, null);
});

test("idle thread preserves operation_key during capability outage and steer uses its own bounded deadline", async (t) => {
  let infoUnavailable = true;
  let activeTurnRunning = false;
  const completedKey = createHash("sha256").update("wecom:fixture-chat:thread-1:idle-replay").digest("hex");
  const createdKeys = [];
  let steerCalls = 0;
  const { calls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      if (infoUnavailable) {
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "unavailable" } }));
        return;
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "POST /fixture/active-slow") {
      infoUnavailable = false;
      activeTurnRunning = true;
      return {};
    }
    if (route === "GET /v1/threads/thread-1") {
      if (activeTurnRunning) {
        await new Promise((resolve) => setTimeout(resolve, 70));
        return { latest_seq: 0, turns: [{ id: "turn-live", status: "in_progress" }] };
      }
      return { latest_seq: 0, turns: [{ id: "turn-done", status: "completed" }] };
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      await new Promise((resolve) => setTimeout(resolve, 70));
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      createdKeys.push(parsed.operation_key || null);
      if (parsed.operation_key === completedKey) {
        return { idempotent_replay: true, turn: { id: "turn-done", status: "completed" } };
      }
      return { turn: { id: "turn-dup", status: "in_progress" } };
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-live/steer") {
      steerCalls += 1;
      return {};
    }
  }, {
    requestTimeoutMs: 120,
    scenario: async ({ send, control }) => {
      await send("c1", "/new");
      await send("idle-replay", "Redelivered while info 503");
      await control("/fixture/active-slow");
      await send("slow-steer", "Steer after slow preflight");
    }
  });
  assert.deepEqual(createdKeys, [completedKey]);
  assert.ok(calls.some((call) => call.messageId === "idle-replay" && call.text === "Turn turn-done already completed."));
  assert.equal(steerCalls, 1);
  assert.ok(calls.some((call) => call.messageId === "slow-steer" && call.text.includes("forwarded to the active turn")));
});

test("409 lookup stays retryable, 504 reconciles or suppresses duplicate steer, malformed 200 info retries, and persisted msgid blocks cross-thread redelivery after restart", async (t) => {
  let infoCallCount = 0;
  let activeTurnRunning = true;
  let lookup409Once = true;
  let steer504Once = true;
  let steerCalls = 0;
  let post504Once = true;
  let postCount = 0;
  const operations = new Map();
  const { calls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      infoCallCount += 1;
      if (infoCallCount === 1) {
        response.writeHead(200, { "content-type": "text/html" });
        response.end("<html>proxy gateway</html>");
        return;
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-2" };
    if (route === "POST /fixture/idle") {
      activeTurnRunning = false;
      return {};
    }
    if (route === "GET /v1/threads/thread-2") {
      return {
        latest_seq: 0,
        turns: activeTurnRunning ? [{ id: "turn-live", status: "in_progress" }] : []
      };
    }
    if (route.startsWith("GET /v1/threads/thread-2/turn-operations/")) {
      const key = decodeURIComponent(route.split("/").at(-1));
      if (operations.has(key)) return operations.get(key);
      if (lookup409Once) {
        lookup409Once = false;
        response.writeHead(409, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "claim in flight" } }));
        return;
      }
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-2/turns/turn-live/steer") {
      steerCalls += 1;
      if (steer504Once) {
        steer504Once = false;
        response.writeHead(504, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "gateway timeout" } }));
        return;
      }
      return {};
    }
    if (route === "POST /v1/threads/thread-2/turns") {
      postCount += 1;
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      if (parsed.operation_key) {
        operations.set(parsed.operation_key, { id: "turn-504", thread_id: "thread-2", status: "in_progress" });
      }
      if (post504Once) {
        post504Once = false;
        response.writeHead(504, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "gateway timeout" } }));
        return;
      }
      return { turn: { id: "turn-normal", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-2/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      response.write([
        `data: ${JSON.stringify({ event: "item.delta", payload: { kind: "agent_message", delta: "reconciled-504" }, thread_id: "thread-2", turn_id: "turn-504", seq: 1 })}\n\n`,
        `data: ${JSON.stringify({ event: "turn.completed", payload: { turn: { status: "completed" } }, thread_id: "thread-2", turn_id: "turn-504", seq: 2 })}\n\n`
      ].join(""));
      response.end();
      return;
    }
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-2" } },
      threadOwners: [{ threadId: "thread-2", chatId: "fixture-chat", scope: "" }],
      messages: ["fixture-chat:old-thread-msg"]
    },
    requestTimeoutMs: 150,
    scenario: async ({ send, control }) => {
      await send("old-thread-msg", "Must not run on thread-2 after restart");
      await send("retry-409", "First hit 409 then steer 504");
      await send("retry-409", "First hit 409 then steer 504");
      await send("retry-409", "Duplicate after ambiguous steer 504 must be skipped");
      await control("/fixture/idle");
      await send("post-504", "Reconcile after gateway 504");
    }
  });
  assert.ok(infoCallCount >= 2);
  assert.equal(calls.some((call) => call.messageId === "old-thread-msg"), false);
  assert.equal(steerCalls, 1);
  assert.equal(postCount, 1);
  assert.ok(calls.some((call) => call.messageId === "retry-409" && call.text === "This message is already being processed."));
  assert.ok(calls.some((call) => call.messageId === "post-504" && call.text === "reconciled-504"));
});

test("persisted msgid survives /new and restart mid-stream, 502 with 404 lookup retries, error-body 200 info retries, and redelivered yes cannot approve another turn", async (t) => {
  const sharedDir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom-restart-"));
  t.after(() => rm(sharedDir, { recursive: true, force: true }));
  const sharedMapPath = path.join(sharedDir, "thread-map.json");

  let threadCount = 0;
  let stream1;
  let firstInfoCalls = 0;
  const firstRunKeys = [];
  await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      firstInfoCalls += 1;
      if (firstInfoCalls === 1) {
        return { error: "upstream unavailable" };
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") {
      threadCount += 1;
      return { id: `thread-${threadCount}` };
    }
    if (route.startsWith("GET /v1/threads/") && !route.includes("/events") && !route.includes("/turn-operations/")) {
      return { latest_seq: 0, turns: [] };
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      firstRunKeys.push(parsed.operation_key || null);
      return { turn: { id: "turn-1", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-1/events") {
      stream1 = response;
      stream1.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(stream1, 1, 1, [delta("streaming")]);
      return;
    }
  }, {
    threadMapPath: sharedMapPath,
    requestTimeoutMs: 120,
    scenario: async ({ send, onReply }) => {
      let streamedResolve;
      const streamed = new Promise((resolve) => { streamedResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "old-yes" && text === "streaming") streamedResolve();
      });
      await send("c1", "/new");
      send("old-yes", "yes");
      await streamed;
      await send("c2", "/new");
    }
  });
  assert.ok(firstInfoCalls >= 2);
  assert.equal(firstRunKeys.length, 1);
  assert.ok(typeof firstRunKeys[0] === "string" && firstRunKeys[0].length === 64);

  let post502Once = true;
  let thread2Posts = 0;
  const approvals = [];
  let stream2;
  const { calls: secondCalls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-2") {
      return {
        latest_seq: stream2 ? 1 : 0,
        turns: stream2 && !approvals.length ? [{ id: "turn-2", status: "in_progress" }] : [],
        pending_approvals: stream2 && !approvals.length ? [{ id: "approval-2", turn_id: "turn-2" }] : []
      };
    }
    if (route.startsWith("GET /v1/threads/thread-2/turn-operations/")) {
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-2/turns") {
      thread2Posts += 1;
      if (post502Once) {
        post502Once = false;
        response.writeHead(502, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "bad gateway" } }));
        return;
      }
      return { turn: { id: "turn-2", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-2/events") {
      stream2 = response;
      stream2.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(stream2, 2, 1, [["approval.required", { approval_id: "approval-2" }]]);
      return;
    }
    if (route === "POST /v1/approvals/approval-2") {
      let body = "";
      for await (const chunk of request) body += chunk;
      approvals.push(JSON.parse(body));
      writeEvents(stream2, 2, 2, [delta("approved-fresh"), terminal()]);
      stream2.end();
      return {};
    }
  }, {
    threadMapPath: sharedMapPath,
    requestTimeoutMs: 120,
    scenario: async ({ send, onReply }) => {
      let approvalResolve;
      const approvalSeen = new Promise((resolve) => { approvalResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "retry-502" && text.includes("approval_id=approval-2")) approvalResolve();
      });
      await send("old-yes", "yes");
      await send("retry-502", "Retry after unconfirmed 502");
      const activeTurn = send("retry-502", "Retry after unconfirmed 502");
      await approvalSeen;
      await send("old-yes", "yes");
      await send("fresh-yes", "yes");
      await activeTurn;
    }
  });
  assert.equal(thread2Posts, 2);
  assert.deepEqual(approvals, [{ decision: "allow", remember: false }]);
  assert.equal(secondCalls.some((call) => call.messageId === "old-yes"), false);
  assert.ok(secondCalls.some((call) => call.messageId === "fresh-yes" && call.text === "Approval approval-2: allow"));
  assert.ok(secondCalls.some((call) => call.messageId === "retry-502" && call.text === "approved-fresh"));
});

test("refused yes does not retarget, pre-POST claim survives /new restart, 409-to-404 retries, malformed capability flags retry, and /compact shares implicit create", async (t) => {
  const sharedDir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom-r17-"));
  t.after(() => rm(sharedDir, { recursive: true, force: true }));
  const sharedMapPath = path.join(sharedDir, "thread-map.json");

  let threadCreates = 0;
  let infoCalls = 0;
  let postReachedResolve;
  const postReached = new Promise((resolve) => { postReachedResolve = resolve; });
  await runBridge(t, async (route, response) => {
    if (route === "GET /v1/runtime/info") {
      infoCalls += 1;
      if (infoCalls === 1) {
        return { capabilities: { turn_operation_idempotency: "yes", turn_operation_lookup: "yes" } };
      }
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") {
      threadCreates += 1;
      if (threadCreates === 1) {
        await new Promise((resolve) => setTimeout(resolve, 25));
      }
      return { id: `thread-${threadCreates}` };
    }
    if (route === "POST /v1/threads/thread-1/compact") {
      return { turn: { id: "turn-compact" } };
    }
    if (route.startsWith("GET /v1/threads/") && !route.includes("/events") && !route.includes("/turn-operations/")) {
      return { latest_seq: 0, turns: [] };
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      postReachedResolve();
      return new Promise(() => {});
    }
    if (route === "POST /fixture/wait-post") {
      await postReached;
      return {};
    }
  }, {
    threadMapPath: sharedMapPath,
    requestTimeoutMs: 500,
    scenario: async ({ send, control }) => {
      const compactPromise = send("cmp-1", "/compact");
      const promptPromise = send("inflight-before-receipt", "Start before crash");
      void promptPromise;
      await Promise.all([compactPromise, control("/fixture/wait-post")]);
      await send("switch-new", "/new");
    }
  });
  assert.equal(threadCreates, 2);
  assert.ok(infoCalls >= 2);

  let post409To404Count = 0;
  let lookup409To404Attempt = 0;
  let approvalTurnStarted = false;
  let approval1Missing = false;
  let approval1Post404 = true;
  const decidedApprovals = [];
  let stream2;
  const { calls: secondCalls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-2") {
      if (approvalTurnStarted && !decidedApprovals.length) {
        return {
          latest_seq: 1,
          turns: [{ id: "turn-2", status: "in_progress" }],
          pending_approvals: approval1Missing
            ? [{ id: "approval-next", turn_id: "turn-2" }]
            : [{ id: "approval-gone", turn_id: "turn-2" }]
        };
      }
      return { latest_seq: 0, turns: [] };
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route.startsWith("GET /v1/threads/thread-2/turn-operations/")) {
      lookup409To404Attempt += 1;
      if (lookup409To404Attempt === 1) {
        response.writeHead(409, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "claim rolling back" } }));
        return;
      }
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-2/turns") {
      let body = "";
      for await (const chunk of request) body += chunk;
      const parsed = JSON.parse(body);
      if (parsed.prompt === "Roll back 409 to 404") {
        post409To404Count += 1;
        if (post409To404Count === 1) {
          response.writeHead(502, { "content-type": "application/json" });
          response.end(JSON.stringify({ error: { message: "bad gateway" } }));
          return;
        }
        approvalTurnStarted = true;
        return { turn: { id: "turn-2", status: "in_progress" } };
      }
      return { turn: { id: "turn-unexpected", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-2/events") {
      stream2 = response;
      stream2.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(stream2, 2, 1, [["approval.required", { approval_id: "approval-gone" }]]);
      return;
    }
    if (route === "POST /fixture/second-approval") {
      approval1Missing = true;
      writeEvents(stream2, 2, 2, [["approval.required", { approval_id: "approval-next" }]]);
      return {};
    }
    if (route.startsWith("POST /v1/approvals/")) {
      const approvalId = route.split("/").at(-1);
      if (approvalId === "approval-gone" && approval1Post404) {
        approval1Post404 = false;
        response.writeHead(404, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "approval expired" } }));
        return;
      }
      decidedApprovals.push(approvalId);
      writeEvents(stream2, 2, 3, [delta("r17-done"), terminal()]);
      stream2.end();
      return {};
    }
  }, {
    threadMapPath: sharedMapPath,
    requestTimeoutMs: 140,
    scenario: async ({ send, onReply, control }) => {
      let firstApprovalResolve;
      const firstApprovalSeen = new Promise((resolve) => { firstApprovalResolve = resolve; });
      let secondApprovalResolve;
      const secondApprovalSeen = new Promise((resolve) => { secondApprovalResolve = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "retry-409-404" && text.includes("approval_id=approval-gone")) firstApprovalResolve();
        if (messageId === "retry-409-404" && text.includes("approval_id=approval-next")) secondApprovalResolve();
      });
      await send("inflight-before-receipt", "Must not duplicate on thread-2");
      await send("inflight-before-receipt", "Must not duplicate on thread-2");
      await send("retry-409-404", "Roll back 409 to 404");
      const active = send("retry-409-404", "Roll back 409 to 404");
      await firstApprovalSeen;
      await send("refused-yes", "yes");
      await control("/fixture/second-approval");
      await secondApprovalSeen;
      await send("refused-yes", "yes");
      await send("fresh-allow", "yes");
      await active;
    }
  });
  const interruptedNotices = secondCalls.filter((call) => call.messageId === "inflight-before-receipt");
  assert.equal(interruptedNotices.length, 1);
  assert.ok(interruptedNotices[0].text.includes("interrupted before Runtime confirmed"));
  assert.equal(post409To404Count, 2);
  assert.ok(lookup409To404Attempt >= 2);
  assert.deepEqual(decidedApprovals, ["approval-next"]);
  assert.ok(secondCalls.some((call) => call.messageId === "refused-yes" && call.text.includes("Failed to handle")));
  assert.ok(secondCalls.some((call) => call.messageId === "fresh-allow" && call.text === "Approval approval-next: allow"));
  assert.ok(secondCalls.some((call) => call.messageId === "retry-409-404" && call.text === "r17-done"));
});

test("recovery preserves claim on retryable stream.end, skips settled approvals, and handles mid-lookup binding switches", async (t) => {
  const retryOpKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-retry-sse").digest("hex");
  const switchOpKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-switch-rec").digest("hex");
  let sseAttempt = 0;
  let activeStream = null;
  let steered = [];
  let approvalCalls = [];
  let thread2TurnStarts = 0;
  let releaseSwitchLookup;
  const switchLookupPaused = new Promise((resolve) => { releaseSwitchLookup = resolve; });
  let markSwitchLookupEntered;
  const switchLookupEntered = new Promise((resolve) => { markSwitchLookupEntered = resolve; });

  const { calls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") {
      return { id: "thread-2" };
    }
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: 3,
        turns: [{ id: "turn-sse-1", status: "in_progress" }],
        pending_approvals: []
      };
    }
    if (route === "GET /v1/threads/thread-2") {
      return { latest_seq: 0, turns: [], pending_approvals: [] };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${retryOpKey}`) {
      return { turn: { id: "turn-sse-1", status: "in_progress", thread_id: "thread-1" } };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${switchOpKey}`) {
      markSwitchLookupEntered();
      await switchLookupPaused;
      return { turn: { id: "turn-rec-1", status: "in_progress", thread_id: "thread-1" } };
    }
    if (route.startsWith("GET /v1/threads/thread-1/turn-operations/")) {
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "GET /v1/threads/thread-1/events") {
      sseAttempt += 1;
      response.writeHead(200, { "content-type": "text/event-stream" });
      if (sseAttempt === 1) {
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sse-1", seq: 1, event: "item.delta", payload: { kind: "agent_message", delta: "partial-before-drop" } })}\n\n`);
        response.end(`data: ${JSON.stringify({ thread_id: "thread-1", event: "stream.end", payload: { retryable: true, reason: "replay_failed" } })}\n\n`);
        return;
      }
      activeStream = response;
      activeStream.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sse-1", seq: 1, event: "approval.required", payload: { approval_id: "approval-settled", tool_name: "shell" } })}\n\n`);
      activeStream.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sse-1", seq: 2, event: "approval.decided", payload: { approval_id: "approval-settled", decision: "allow" } })}\n\n`);
      activeStream.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sse-1", seq: 3, event: "item.delta", payload: { kind: "agent_message", delta: "still-running" } })}\n\n`);
      return;
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-sse-1/steer") {
      let body = "";
      for await (const chunk of request) body += chunk;
      steered.push(JSON.parse(body).prompt);
      activeStream.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sse-1", seq: 4, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      activeStream.end();
      return { ok: true };
    }
    if (route.startsWith("POST /v1/approvals/")) {
      approvalCalls.push(route);
      return {};
    }
    if (route === "POST /v1/threads/thread-2/turns") {
      thread2TurnStarts += 1;
      return { turn: { id: "turn-t2", status: "completed" } };
    }
    if (route === "POST /fixture/wait-switch-lookup") {
      await switchLookupEntered;
      return {};
    }
    if (route === "POST /fixture/release-switch-lookup") {
      releaseSwitchLookup();
      return {};
    }
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-retry-sse": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: retryOpKey, actorId: "wecom-user:fixture-user", sinceSeq: 0, retryable: true, at: Date.now() }),
        "fixture-chat:msg-switch-rec": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: switchOpKey, actorId: "wecom-user:fixture-user", sinceSeq: 0, retryable: true, at: Date.now() })
      },
      messages: []
    },
    scenario: async ({ send, onReply, control }) => {
      let sawRunningDelta;
      const runningDeltaSeen = new Promise((resolve) => { sawRunningDelta = resolve; });
      onReply(({ messageId, text }) => {
        if (messageId === "msg-retry-sse" && text.includes("still-running")) sawRunningDelta();
      });
      await send("msg-retry-sse", "recover me");
      const recovered = send("msg-retry-sse", "recover me");
      await runningDeltaSeen;
      await send("msg-steer-yes", "yes");
      await recovered;

      const switchRec = send("msg-switch-rec", "already accepted");
      await control("/fixture/wait-switch-lookup");
      await send("msg-new-thread", "/new");
      await control("/fixture/release-switch-lookup");
      await switchRec;
    }
  });

  assert.equal(sseAttempt, 2);
  assert.deepEqual(approvalCalls, []);
  assert.deepEqual(steered, ["yes"]);
  assert.equal(thread2TurnStarts, 0);
  assert.ok(!calls.some((call) => call.text.includes("approval-settled")));
  assert.ok(calls.some((call) => call.messageId === "msg-retry-sse" && call.text === "still-running"));
  assert.ok(calls.some((call) => call.messageId === "msg-steer-yes" && call.text.includes("forwarded to the active turn")));
  assert.ok(calls.some((call) => call.messageId === "msg-switch-rec" && call.text.includes("already accepted on thread thread-1 (turn turn-rec-1)")));
});

test("already-switched terminal recovery preserves claim until resume, unresolved terminal idempotent replay streams from saved cursor, and malformed approval entry preserves natural-language retry", async (t) => {
  const switchedKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-switched-term").digest("hex");
  const replayKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-replay-term").digest("hex");
  let replayLookupCount = 0;
  let malformedApprovalOnce = true;
  const approvedDecisions = [];
  const sseRequests = [];

  const { calls } = await runBridge(t, async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      return { latest_seq: 10, turns: [{ id: "turn-replay-1", status: "completed" }], pending_approvals: [] };
    }
    if (route === "GET /v1/threads/thread-2") {
      const pending = malformedApprovalOnce
        ? [{ id: "approval-malformed" }]
        : [{ id: "approval-malformed", turn_id: "turn-apr-1" }];
      return { latest_seq: 0, turns: [], pending_approvals: pending };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${switchedKey}`) {
      return { turn: { id: "turn-sw-1", thread_id: "thread-1", status: "completed" } };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${replayKey}`) {
      replayLookupCount += 1;
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      return { idempotent_replay: true, turn: { id: "turn-replay-1", status: "completed" } };
    }
    if (route.startsWith("GET /v1/threads/thread-1/events")) {
      const reqUrl = request.url || route;
      sseRequests.push(reqUrl);
      response.writeHead(200, { "content-type": "text/event-stream" });
      if (reqUrl.includes("since_seq=3")) {
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sw-1", seq: 4, event: "item.delta", payload: { kind: "agent_message", delta: "recovered-after-resume" } })}\n\n`);
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-sw-1", seq: 5, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      } else if (reqUrl.includes("since_seq=5")) {
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-replay-1", seq: 6, event: "item.delta", payload: { kind: "agent_message", delta: "recovered-from-replay-cursor" } })}\n\n`);
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-replay-1", seq: 7, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      }
      response.end();
      return;
    }
    if (route === "POST /v1/approvals/approval-malformed") {
      let body = "";
      for await (const chunk of request) body += chunk;
      approvedDecisions.push(JSON.parse(body));
      return {};
    }
    if (route === "POST /fixture/fix-approval") {
      malformedApprovalOnce = false;
      return {};
    }
  }, {
    initialThreadMap: {
      chats: {
        "fixture-chat": {
          threadId: "thread-2",
          lastSeq: 0,
          activeTurnId: null,
          turnOrigins: [
            { threadId: "thread-2", turnId: "turn-apr-1", actorId: "wecom-user:fixture-user" }
          ]
        }
      },
      threadOwners: [
        { threadId: "thread-1", chatId: "fixture-chat", scope: "" },
        { threadId: "thread-2", chatId: "fixture-chat", scope: "" }
      ],
      inflight: {
        "fixture-chat:msg-switched-term": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: switchedKey, actorId: "wecom-user:fixture-user", sinceSeq: 3, retryable: true, at: Date.now() }),
        "fixture-chat:msg-replay-term": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: replayKey, actorId: "wecom-user:fixture-user", sinceSeq: 5, retryable: true, at: Date.now() }),
        "fixture-chat:msg-malformed-yes": JSON.stringify({ kind: "approval", approvalId: "approval-malformed", at: Date.now() })
      },
      messages: []
    },
    scenario: async ({ send, control }) => {
      await send("msg-malformed-yes", "yes");
      await control("/fixture/fix-approval");
      await send("msg-malformed-yes", "yes");
      await send("msg-switched-term", "originally on thread-1");
      await send("msg-resume-t1", "/resume thread-1");
      await send("msg-switched-term", "originally on thread-1");
      await send("msg-replay-term", "replayed terminal turn");
    }
  });

  assert.equal(replayLookupCount, 1);
  assert.ok(sseRequests.some((route) => route.includes("since_seq=3")));
  assert.ok(sseRequests.some((route) => route.includes("since_seq=5")));
  assert.ok(calls.some((call) => call.messageId === "msg-switched-term" && call.text === "Turn turn-sw-1 already completed."));
  assert.ok(calls.some((call) => call.messageId === "msg-switched-term" && call.text === "recovered-after-resume"));
  assert.ok(calls.some((call) => call.messageId === "msg-replay-term" && call.text === "recovered-from-replay-cursor"));
  assert.equal(approvedDecisions.length, 1);
  assert.equal(approvedDecisions[0].decision, "allow");
  assert.ok(calls.some((call) => call.messageId === "msg-malformed-yes" && call.text.includes("Approval approval-malformed: allow")));
});

test("failed approval snapshot does not kill a healthy turn stream and retry keeps saved cursor on disk before POST returns", async (t) => {
  const retryKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-keep-cursor").digest("hex");
  const sharedDir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom-r32-"));
  t.after(() => rm(sharedDir, { recursive: true, force: true }));
  const sharedMapPath = path.join(sharedDir, "thread-map.json");
  let postInflightCursor = null;
  let approvalThreadGets = 0;

  const { calls } = await runBridge(t, async (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      approvalThreadGets += 1;
      if (approvalThreadGets >= 2 && approvalThreadGets <= 4) {
        await new Promise((resolve) => setTimeout(resolve, 250));
        if (response.destroyed || response.writableEnded) return;
        response.writeHead(503, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "temporary outage" } }));
        return;
      }
      return { latest_seq: 10, turns: [], pending_approvals: [] };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${retryKey}`) {
      response.writeHead(404, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "not found" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      const map = JSON.parse(await readFile(sharedMapPath, "utf8"));
      const raw = map?.inflight?.["fixture-chat:msg-keep-cursor"];
      postInflightCursor = raw ? JSON.parse(raw).sinceSeq : null;
      return { idempotent_replay: true, turn: { id: "turn-live-503", status: "in_progress" } };
    }
    if (route.startsWith("GET /v1/threads/thread-1/events")) {
      response.writeHead(200, { "content-type": "text/event-stream" });
      response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-live-503", seq: 6, event: "approval.required", payload: { approval_id: "approval-503", tool_name: "shell" } })}\n\n`);
      response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-live-503", seq: 7, event: "item.delta", payload: { kind: "agent_message", delta: "survived-503-approval-read" } })}\n\n`);
      response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-live-503", seq: 8, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      response.end();
      return;
    }
  }, {
    threadMapPath: sharedMapPath,
    timeoutMs: 500,
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-keep-cursor": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: retryKey, actorId: "wecom-user:fixture-user", sinceSeq: 5, retryable: true, at: Date.now() })
      },
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-keep-cursor", "continue streaming despite 503 approval check");
    }
  });

  assert.equal(postInflightCursor, 5);
  assert.ok(!calls.some((call) => call.text.includes("approval-503")));
  assert.ok(calls.some((call) => call.messageId === "msg-keep-cursor" && call.text === "survived-503-approval-read"));
});

test("stalled approval check after stream.end times out boundedly and stale approval snapshot cannot overwrite a newer approval hint", async (t) => {
  let threadGetCount = 0;
  let streamRef = null;
  let releaseStaleApprovalA;
  const staleApprovalAGate = new Promise((resolve) => { releaseStaleApprovalA = resolve; });
  const approvedIds = [];

  const { calls } = await runBridge(t, async (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      threadGetCount += 1;
      if (threadGetCount === 2) {
        await staleApprovalAGate;
        return { latest_seq: 1, turns: [{ id: "turn-order-1", status: "in_progress" }], pending_approvals: [{ id: "approval-a", turn_id: "turn-order-1" }] };
      }
      if (threadGetCount === 3) {
        return { latest_seq: 3, turns: [{ id: "turn-order-1", status: "in_progress" }], pending_approvals: [{ id: "approval-b", turn_id: "turn-order-1" }] };
      }
      return { latest_seq: 0, turns: [], pending_approvals: [{ id: "approval-b", turn_id: "turn-order-1" }] };
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      return { turn: { id: "turn-order-1", status: "in_progress" } };
    }
    if (route.startsWith("GET /v1/threads/thread-1/events")) {
      streamRef = response;
      streamRef.writeHead(200, { "content-type": "text/event-stream" });
      streamRef.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-order-1", seq: 1, event: "approval.required", payload: { approval_id: "approval-a", tool_name: "shell" } })}\n\n`);
      streamRef.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-order-1", seq: 2, event: "approval.decided", payload: { approval_id: "approval-a", decision: "allow" } })}\n\n`);
      streamRef.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-order-1", seq: 3, event: "approval.required", payload: { approval_id: "approval-b", tool_name: "shell" } })}\n\n`);
      return;
    }
    if (route === "POST /v1/approvals/approval-b") {
      approvedIds.push("approval-b");
      streamRef.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-order-1", seq: 4, event: "item.delta", payload: { kind: "agent_message", delta: "approved-b-ok" } })}\n\n`);
      streamRef.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-order-1", seq: 5, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      streamRef.end();
      return {};
    }
    if (route === "POST /v1/approvals/approval-a") {
      approvedIds.push("approval-a");
      return {};
    }
    if (route === "POST /fixture/release-a") {
      releaseStaleApprovalA();
      return {};
    }
  }, {
    requestTimeoutMs: 200,
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      messages: []
    },
    scenario: async ({ send, onReply, control }) => {
      let releaseApprovalBPublished;
      const approvalBPublished = new Promise((resolve) => { releaseApprovalBPublished = resolve; });
      onReply(({ text }) => {
        if (text.includes("approval_id=approval-b")) releaseApprovalBPublished();
      });
      const turnDone = send("msg-order-ab", "trigger two approvals");
      await approvalBPublished;
      await control("/fixture/release-a");
      await new Promise((resolve) => setTimeout(resolve, 40));
      await send("msg-yes-b", "yes");
      await turnDone;
    }
  });

  assert.deepEqual(approvedIds, ["approval-b"]);
  assert.ok(!calls.some((call) => call.text.includes("approval_id=approval-a")));
  assert.ok(calls.some((call) => call.messageId === "msg-order-ab" && call.text === "approved-b-ok"));
});

test("abrupt SSE EOF invalidates pending approval snapshot checks before redelivery attaches a replacement observer", async (t) => {
  const retryKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-eof-redeliver").digest("hex");
  let threadGetCount = 0;
  let sseAttempt = 0;
  let stream2Ref = null;
  let releaseDelayedApprovalA;
  const delayedApprovalAGate = new Promise((resolve) => { releaseDelayedApprovalA = resolve; });
  const approvedIds = [];

  const { calls } = await runBridge(t, async (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      threadGetCount += 1;
      if (threadGetCount === 2) {
        await delayedApprovalAGate;
        return { latest_seq: 1, turns: [{ id: "turn-eof-1", status: "in_progress" }], pending_approvals: [{ id: "approval-a", turn_id: "turn-eof-1" }] };
      }
      return { latest_seq: 3, turns: [{ id: "turn-eof-1", status: "in_progress" }], pending_approvals: [{ id: "approval-b", turn_id: "turn-eof-1" }] };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${retryKey}`) {
      return { turn: { id: "turn-eof-1", thread_id: "thread-1", status: "in_progress" } };
    }
    if (route.startsWith("GET /v1/threads/thread-1/events")) {
      sseAttempt += 1;
      if (sseAttempt === 1) {
        response.writeHead(200, { "content-type": "text/event-stream" });
        response.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-eof-1", seq: 1, event: "approval.required", payload: { approval_id: "approval-a", tool_name: "shell" } })}\n\n`);
        setTimeout(() => response.end(), 20);
        return;
      }
      stream2Ref = response;
      stream2Ref.writeHead(200, { "content-type": "text/event-stream" });
      stream2Ref.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-eof-1", seq: 2, event: "approval.decided", payload: { approval_id: "approval-a", decision: "allow" } })}\n\n`);
      stream2Ref.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-eof-1", seq: 3, event: "approval.required", payload: { approval_id: "approval-b", tool_name: "shell" } })}\n\n`);
      return;
    }
    if (route === "POST /v1/approvals/approval-b") {
      approvedIds.push("approval-b");
      stream2Ref.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-eof-1", seq: 4, event: "item.delta", payload: { kind: "agent_message", delta: "redelivered-b-ok" } })}\n\n`);
      stream2Ref.write(`data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-eof-1", seq: 5, event: "turn.completed", payload: { turn: { status: "completed" } } })}\n\n`);
      stream2Ref.end();
      return {};
    }
    if (route === "POST /v1/approvals/approval-a") {
      approvedIds.push("approval-a");
      return {};
    }
    if (route === "POST /fixture/release-a") {
      releaseDelayedApprovalA();
      return {};
    }
  }, {
    requestTimeoutMs: 500,
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [{ chatId: "fixture-chat", threadId: "thread-1", turnId: "turn-eof-1", actorId: "wecom-user:fixture-user" }],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-eof-redeliver": JSON.stringify({ kind: "turn", threadId: "thread-1", operationKey: retryKey, actorId: "wecom-user:fixture-user", sinceSeq: 0, retryable: true, at: Date.now() })
      },
      messages: []
    },
    scenario: async ({ send, onReply, control }) => {
      let releaseApprovalBPublished;
      const approvalBPublished = new Promise((resolve) => { releaseApprovalBPublished = resolve; });
      onReply(({ text }) => {
        if (text.includes("approval_id=approval-b")) releaseApprovalBPublished();
      });
      await send("msg-eof-redeliver", "trigger eof then redeliver");
      const redeliverDone = send("msg-eof-redeliver", "trigger eof then redeliver");
      await approvalBPublished;
      await control("/fixture/release-a");
      await new Promise((resolve) => setTimeout(resolve, 40));
      await send("msg-yes-eof-b", "yes");
      await redeliverDone;
    }
  });

  assert.equal(sseAttempt, 2);
  assert.deepEqual(approvedIds, ["approval-b"]);
  assert.ok(!calls.some((call) => call.text.includes("approval_id=approval-a")));
  assert.ok(calls.some((call) => call.messageId === "msg-eof-redeliver" && call.text === "redelivered-b-ok"));
});

test("wecom: inflight turn recovery refuses cross-sender redelivery without contacting turn-operations", async (t) => {
  const opKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-cross-sender").digest("hex");
  const requests = [];
  const { calls } = await runBridge(t, (route) => {
    requests.push(route);
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      return { latest_seq: 0, turns: [] };
    }
    return undefined;
  }, {
    allowlist: "alice,mallory",
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [{ chatId: "fixture-chat", threadId: "thread-1", turnId: "turn-alice", actorId: "wecom-user:alice" }],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-cross-sender": JSON.stringify({
          kind: "turn",
          threadId: "thread-1",
          operationKey: opKey,
          actorId: "wecom-user:alice",
          sinceSeq: 0,
          at: Date.now()
        })
      },
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-cross-sender", "replay alice prompt", "mallory");
    }
  });

  assert.ok(!requests.some((route) => route.includes("/turn-operations/")));
  assert.ok(calls.some((call) => /belongs to another sender/i.test(call.text)));
});

test("wecom: inflight turn recovery refuses a boundThreadId this chat no longer owns", async (t) => {
  const opKey = createHash("sha256").update("wecom:fixture-chat:thread-other:msg-unowned").digest("hex");
  const requests = [];
  const { calls } = await runBridge(t, (route) => {
    requests.push(route);
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-owned") {
      return { latest_seq: 0, turns: [] };
    }
    return undefined;
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-owned", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [],
      threadOwners: [{ threadId: "thread-owned", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-unowned": JSON.stringify({
          kind: "turn",
          threadId: "thread-other",
          operationKey: opKey,
          actorId: "wecom-user:fixture-user",
          sinceSeq: 0,
          at: Date.now()
        })
      },
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-unowned", "recover foreign thread");
    }
  });

  assert.ok(!requests.some((route) => route.includes("thread-other")));
  assert.ok(calls.some((call) => /no longer owns/i.test(call.text)));
});

test("wecom: item.delta and parallel approval.required events both deliver approval prompts", async (t) => {
  const { calls } = await runBridge(t, (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: 0,
        turns: [],
        pending_approvals: [
          { id: "appr-1", turn_id: "turn-1", tool_name: "shell" },
          { id: "appr-2", turn_id: "turn-1", tool_name: "shell" }
        ]
      };
    }
    if (route === "POST /v1/threads/thread-1/turns") return { turn: { id: "turn-1" } };
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [
        ["approval.required", { approval_id: "appr-1", tool_name: "shell" }],
        delta("working while waiting"),
        ["approval.required", { approval_id: "appr-2", tool_name: "shell" }],
      ]);
      setTimeout(() => {
        writeEvents(response, 1, 4, [terminal("completed")]);
        response.end();
      }, 150);
      return;
    }
    return undefined;
  }, {
    scenario: async ({ send }) => {
      await send("msg-parallel-approvals", "run parallel tools");
    }
  });

  assert.ok(calls.some((call) => call.text.includes("approval_id=appr-1")));
  assert.ok(calls.some((call) => call.text.includes("approval_id=appr-2")));
});

test("wecom: expired persisted approval claim is cleared instead of replayed", async (t) => {
  const requests = [];
  await runBridge(t, (route, response) => {
    requests.push(route);
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") return { latest_seq: 0, turns: [] };
    if (route === "POST /v1/threads/thread-1/turns") return { turn: { id: "turn-2" } };
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("treated as prompt"), terminal("completed")]);
      response.end();
      return;
    }
    return undefined;
  }, {
    approvalTimeoutMs: 500,
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [{ chatId: "fixture-chat", threadId: "thread-1", turnId: "turn-1", actorId: "wecom-user:fixture-user" }],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-stale-yes": JSON.stringify({
          kind: "approval",
          approvalId: "stale-approval-1",
          decision: "allow",
          at: Date.now() - 10_000
        })
      },
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-stale-yes", "yes");
    }
  });

  assert.ok(!requests.some((route) => route.includes("/v1/approvals/stale-approval-1")));
});

test("wecom: an expired approval redelivery never answers a newer pending approval", async (t) => {
  const approvals = [];
  let stream;
  const { calls } = await runBridge(t, (route, response) => {
    if (route.startsWith("POST /v1/approvals/")) {
      approvals.push(route);
      return {};
    }
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") {
      return {
        latest_seq: 0,
        turns: stream ? [{ id: "turn-1", status: "in_progress" }] : [],
        pending_approvals: stream ? [{ id: "appr-new", turn_id: "turn-1", tool_name: "shell" }] : []
      };
    }
    if (route === "POST /v1/threads/thread-1/turns") return { turn: { id: "turn-1" } };
    if (route === "GET /v1/threads/thread-1/events") {
      stream = response;
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [["approval.required", { approval_id: "appr-new", tool_name: "shell" }]]);
      return;
    }
    if (route === "POST /fixture/finish") {
      writeEvents(stream, 1, 2, [terminal("completed")]);
      stream.end();
      return {};
    }
    return undefined;
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-stale-yes": JSON.stringify({
          kind: "approval",
          approvalId: "appr-old",
          at: Date.now() - 600_000
        })
      },
      messages: []
    },
    scenario: async ({ send, onReply, control }) => {
      let prompted;
      const approvalPrompt = new Promise((resolve) => { prompted = resolve; });
      onReply(({ text }) => { if (text.includes("approval_id=appr-new")) prompted(); });
      const turn = send("msg-new-prompt", "run a tool");
      await approvalPrompt;
      await send("msg-stale-yes", "yes");
      await control("/fixture/finish");
      await turn;
      return {};
    }
  });

  assert.deepEqual(approvals, []);
  assert.ok(calls.some((call) => call.messageId === "msg-stale-yes" && /expired/i.test(call.text)));
});

test("wecom: a full claim list retires old claims as handled instead of running them again", async (t) => {
  const inflight = {};
  for (let index = 0; index < 500; index += 1) {
    inflight[`fixture-chat:old-${index}`] = JSON.stringify({
      kind: "turn",
      threadId: "thread-1",
      operationKey: `op-${index}`,
      actorId: "wecom-user:fixture-user",
      at: index + 1
    });
  }
  let turns = 0;
  await runBridge(t, (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") return { latest_seq: 0, turns: [] };
    if (route === "POST /v1/threads/thread-1/turns") {
      turns += 1;
      return { turn: { id: `turn-${turns}` } };
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, turns, [delta("done"), terminal("completed")]);
      response.end();
      return;
    }
    return undefined;
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight,
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-new", "one more prompt");
      await send("old-0", "replayed prompt");
    }
  });

  assert.equal(turns, 1);
});

test("wecom: unsupported msgtypes get the pairing notice in DMs and are ignored from strangers in groups", async (t) => {
  const { calls } = await runBridge(t, () => ({}), {
    scenario: async ({ sendRaw }) => {
      await sendRaw({ msgid: "grp-loc", chatid: "group-chat", chattype: "group", from: { userid: "stranger" }, msgtype: "location" });
      await sendRaw({ msgid: "dm-unauth", chatid: "other-chat", chattype: "single", from: { userid: "stranger" }, msgtype: "location" });
      await sendRaw({ msgid: "dm-auth", chatid: "fixture-chat", chattype: "single", from: { userid: "fixture-user" }, msgtype: "location" });
    }
  });
  assert.equal(calls.some((call) => call.messageId === "grp-loc"), false);
  assert.match(calls.find((call) => call.messageId === "dm-unauth")?.text || "", /not in WECOM_CHAT_ALLOWLIST/);
  assert.match(calls.find((call) => call.messageId === "dm-auth")?.text || "", /Only text, voice, image, video and file messages are supported \(got location\)/);
});

test("wecom: non-completed turns preserve streamed partial text in the final update and skip blank preview deltas", async (t) => {
  const chunks = await repliesFor(t, [
    delta("\n\n"),
    delta("Partial answer before failure"),
    ["turn.lifecycle", { status: "failed", error: "provider timeout" }]
  ]);
  const previews = chunks.filter((reply) => !reply.finish);
  assert.equal(previews.some((reply) => reply.text.trim().length === 0), false);
  assert.equal(previews.at(-1)?.text, "\n\nPartial answer before failure");
  const final = chunks.filter((reply) => reply.finish).at(-1);
  assert.equal(final?.text, "Partial answer before failure\n\nTurn failed.\nprovider timeout");
});

test("wecom: 409 active turn conflicts reply cleanly on fresh prompts, recover inflight retries, keep claims on inconclusive lookup, and handle /compact 409", async (t) => {
  let postTurnAttempts = 0;
  let retryLookupCalls = 0;
  let inconclusiveLookupCalls = 0;
  let retry404LookupCalls = 0;
  let compactCalls = 0;
  const retryKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-retry").digest("hex");
  const inconclusiveKey = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-inconclusive").digest("hex");
  const retry404Key = createHash("sha256").update("wecom:fixture-chat:thread-1:msg-retry-404").digest("hex");
  const { calls } = await runBridge(t, (route, response) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "GET /v1/threads/thread-1") return { latest_seq: 0, turns: [] };
    if (route === "POST /v1/threads/thread-1/turns") {
      postTurnAttempts += 1;
      response.writeHead(409, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "Thread already has an active turn" } }));
      return;
    }
    if (route === "POST /v1/threads/thread-1/compact") {
      compactCalls += 1;
      response.writeHead(409, { "content-type": "application/json" });
      response.end(JSON.stringify({ error: { message: "Thread already has an active command" } }));
      return;
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${retryKey}`) {
      retryLookupCalls += 1;
      if (retryLookupCalls === 1) {
        response.writeHead(404, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "not found" } }));
        return;
      }
      return { turn: { id: "turn-1", thread_id: "thread-1", status: "in_progress" } };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${inconclusiveKey}`) {
      inconclusiveLookupCalls += 1;
      if (inconclusiveLookupCalls === 1) {
        response.writeHead(404, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "not found" } }));
        return;
      }
      if (inconclusiveLookupCalls === 2) {
        response.writeHead(500, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "internal error" } }));
        return;
      }
      return { turn: { id: "turn-1", thread_id: "thread-1", status: "in_progress" } };
    }
    if (route === `GET /v1/threads/thread-1/turn-operations/${retry404Key}`) {
      retry404LookupCalls += 1;
      if (retry404LookupCalls <= 2) {
        response.writeHead(404, { "content-type": "application/json" });
        response.end(JSON.stringify({ error: { message: "not found" } }));
        return;
      }
      return { turn: { id: "turn-1", thread_id: "thread-1", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("recovered answer"), terminal("completed")]);
      response.end();
      return;
    }
    return undefined;
  }, {
    initialThreadMap: {
      chats: { "fixture-chat": { threadId: "thread-1", lastSeq: 0, activeTurnId: null } },
      turnOrigins: [],
      threadOwners: [{ threadId: "thread-1", chatId: "fixture-chat", scope: "" }],
      inflight: {
        "fixture-chat:msg-retry": JSON.stringify({
          kind: "turn",
          threadId: "thread-1",
          operationKey: retryKey,
          actorId: "wecom-user:fixture-user",
          sinceSeq: 0,
          at: Date.now()
        }),
        "fixture-chat:msg-inconclusive": JSON.stringify({
          kind: "turn",
          threadId: "thread-1",
          operationKey: inconclusiveKey,
          actorId: "wecom-user:fixture-user",
          sinceSeq: 0,
          at: Date.now()
        }),
        "fixture-chat:msg-retry-404": JSON.stringify({
          kind: "turn",
          threadId: "thread-1",
          operationKey: retry404Key,
          actorId: "wecom-user:fixture-user",
          sinceSeq: 0,
          at: Date.now()
        })
      },
      messages: []
    },
    scenario: async ({ send }) => {
      await send("msg-fresh", "Fresh prompt hitting 409");
      await send("msg-retry", "Retry prompt hitting early 409");
      await send("msg-inconclusive", "Inconclusive retry hitting 409 then 500");
      await send("msg-inconclusive", "Inconclusive retry hitting 409 then 500");
      await send("msg-retry-404", "Retry prompt hitting 409 then 404");
      await send("msg-retry-404", "Retry prompt hitting 409 then 404");
      await send("msg-compact", "/compact");
    }
  });
  assert.equal(compactCalls, 1);
  assert.equal(postTurnAttempts, 4);
  assert.equal(
    calls.find((call) => call.messageId === "msg-fresh")?.text,
    "This conversation is busy with another turn or command. Wait for it to finish, then resend your message."
  );
  assert.ok(
    calls.some((call) => call.messageId === "msg-retry" && call.finish && call.text === "recovered answer")
  );
  const inconclusiveCalls = calls.filter((call) => call.messageId === "msg-inconclusive");
  assert.equal(
    inconclusiveCalls[0]?.text,
    "This conversation is busy with another turn or command; could not confirm whether your message started. Check /threads before resending."
  );
  assert.ok(
    inconclusiveCalls.some((call) => call.finish && call.text === "recovered answer")
  );
  const retry404Calls = calls.filter((call) => call.messageId === "msg-retry-404");
  assert.equal(
    retry404Calls[0]?.text,
    "This conversation is busy with another turn or command; could not confirm whether your message started. Check /threads before resending."
  );
  assert.ok(
    retry404Calls.some((call) => call.finish && call.text === "recovered answer")
  );
  assert.equal(
    calls.find((call) => call.messageId === "msg-compact")?.text,
    "This conversation is busy with another turn or command. Wait for it to finish, or send /interrupt to stop a running turn, then send /compact again."
  );
});

test("wecom: an allowlisted sender in a group is told about an unsupported message type", async (t) => {
  const { calls } = await runBridge(t, () => ({}), {
    scenario: async ({ sendRaw }) => {
      const mixed = { msg_item: [{ msgtype: "text", text: { content: "/ds fix this" } }] };
      await sendRaw({ msgid: "member", chatid: "group-chat", chattype: "group", from: { userid: "fixture-user" }, msgtype: "mixed", mixed });
      await sendRaw({ msgid: "stranger", chatid: "group-chat", chattype: "group", from: { userid: "stranger" }, msgtype: "mixed", mixed });
    }
  });
  assert.deepEqual(calls.map(({ messageId, text }) => [messageId, text]), [
    ["member", "Only text, voice, image, video and file messages are supported (got mixed)."]
  ]);
});

const REFUSED_TURN = "This conversation is busy with another turn or command. Wait for it to finish, then resend your message.";
const REFUSED_STEER =
  "Your message could not be added to the active turn, so it did not run. Wait for the turn to finish or send /interrupt, then resend your message.";

async function refuseFirstPrompt(t, { via, scenario }) {
  const prompts = [];
  let refusals = 0;
  const mapDir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom-refused-"));
  t.after(() => rm(mapDir, { recursive: true, force: true }));
  const threadMapPath = path.join(mapDir, "thread-map.json");
  const refuse = (response, message) => {
    refusals += 1;
    response.writeHead(409, { "content-type": "application/json" });
    response.end(JSON.stringify({ error: { message } }));
  };
  const handle = async (route, response, request) => {
    if (route === "GET /v1/runtime/info") {
      return { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: true } };
    }
    if (route === "POST /v1/threads") return { id: "thread-1" };
    if (route === "GET /v1/threads/thread-1") {
      return { latest_seq: 0, turns: via === "steer" && refusals === 0 ? [{ id: "turn-0", status: "in_progress" }] : [] };
    }
    if (route === "POST /v1/threads/thread-1/turns/turn-0/steer") {
      refuse(response, "turn is not active");
      return;
    }
    if (route === "POST /v1/threads/thread-1/turns") {
      if (via === "turn" && refusals === 0) {
        refuse(response, "Thread already has an active command");
        return;
      }
      let raw = "";
      for await (const chunk of request) raw += chunk;
      prompts.push(JSON.parse(raw).prompt);
      return { turn: { id: "turn-1", thread_id: "thread-1", status: "in_progress" } };
    }
    if (route === "GET /v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      writeEvents(response, 1, 1, [delta("done"), terminal()]);
      response.end();
    }
  };
  const { calls } = await runBridge(t, handle, { scenario, threadMapPath });
  const restart = (nextScenario) => runBridge(t, handle, { scenario: nextScenario, threadMapPath });
  return { calls, prompts, restart, refusals: () => refusals };
}

for (const [via, notice] of [["turn", REFUSED_TURN], ["steer", REFUSED_STEER]]) {
  test(`wecom: a message refused by a busy ${via} request does not run again when redelivered`, async (t) => {
    const { calls, prompts, restart, refusals } = await refuseFirstPrompt(t, {
      via,
      scenario: async ({ send }) => {
        await send("original", "original");
        await send("resent", "resent");
        await send("original", "original");
      }
    });
    assert.equal(refusals(), 1);
    assert.deepEqual(calls.filter(({ messageId }) => messageId === "original").map(({ text }) => text), [notice]);
    assert.deepEqual(prompts, ["resent"]);
    await restart(async ({ send }) => send("original", "original"));
    assert.deepEqual(prompts, ["resent"]);
  });

  test(`wecom: a busy ${via} refusal that could not be delivered leaves the message retryable`, async (t) => {
    const { calls, prompts, refusals } = await refuseFirstPrompt(t, {
      via,
      scenario: async ({ send, onReply }) => {
        let offline = true;
        onReply(() => { if (offline) throw new Error("socket down"); });
        await send("original", "original");
        offline = false;
        await send("original", "original");
      }
    });
    assert.equal(refusals(), 1);
    assert.equal(calls[0]?.text, notice);
    assert.deepEqual(prompts, ["original"]);
  });
}

test("wecom: /compact in a chat with no conversation creates none", async (t) => {
  const routes = [];
  const { calls } = await runBridge(t, (route) => {
    routes.push(route);
    return {
      "POST /v1/threads": { id: "thread-1" },
      "POST /v1/threads/thread-1/compact": { turn: { id: "turn-compact" } }
    }[route];
  }, { scenario: async ({ send }) => send("compact", "/compact") });
  assert.deepEqual(routes.filter((route) => route.startsWith("POST ")), []);
  assert.deepEqual(calls.map(({ text }) => text), ["No runtime thread recorded for this chat."]);
});
