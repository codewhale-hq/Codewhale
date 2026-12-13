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

const transport = `
import { EventEmitter } from "node:events";
let id = 0;
const calls = [];
export const generateReqId = () => String(++id);
export class WSClient extends EventEmitter {
  connect() {
    const frame = { body: { msgid: "message-1", chatid: "fixture-chat", from: { userid: "fixture-user" },
      msgtype: "text", text: { content: "Send an example" } } };
    this.listeners("message")[0](frame).then(() => {
      process.stdout.write("REPLIES " + JSON.stringify(calls) + "\\n", () => process.exit(0));
    });
  }
  async replyStream(_frame, id, text, finish) {
    calls.push({ id, text, finish });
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

async function repliesFor(t, events, { endStream = true, timeoutMs = 900_000 } = {}) {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-wecom #replies-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  await writeFile(path.join(dir, "transport.mjs"), transport);
  const loaderPath = path.join(dir, "loader.mjs");
  await writeFile(loaderPath, loader);

  const server = createServer((request, response) => {
    const route = new URL(request.url, "http://localhost").pathname;
    if (route === "/v1/threads/thread-1/events") {
      response.writeHead(200, { "content-type": "text/event-stream" });
      response.write(events.map(([event, payload], index) => `data: ${JSON.stringify({
        event, payload, thread_id: "thread-1", turn_id: "turn-1", seq: index + 1,
      })}\n\n`).join(""));
      if (endStream) response.end();
      return;
    }
    const routes = {
      "POST /v1/threads": { id: "thread-1" },
      "GET /v1/threads/thread-1": { latest_seq: 0, turns: [] },
      "POST /v1/threads/thread-1/turns": { turn: { id: "turn-1" } },
    };
    const body = routes[`${request.method} ${route}`];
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
  const [started, ...replies] = JSON.parse(receipt.slice("REPLIES ".length));
  assert.equal(started?.text, "Started turn turn-1");
  return replies;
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
