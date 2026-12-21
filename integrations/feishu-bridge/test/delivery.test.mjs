import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const entry = fileURLToPath(new URL("../src/index.mjs", import.meta.url));
const dataModule = (source) => `data:text/javascript;base64,${Buffer.from(source).toString("base64")}`;
const sdk = dataModule(`
  const failedRequest = (config) =>
    Object.assign(new Error("socket hang up"), { config, cause: { code: "ECONNRESET" } });
  export class Client {
    constructor({ appSecret, logger = console }) {
      this.appSecret = appSecret;
      this.logger = logger;
    }
    rejectWhenAsked() {
      if (process.env.FIXTURE_FAILED_REQUEST === "token") {
        const error = failedRequest({ data: JSON.stringify({ app_secret: this.appSecret }) });
        this.logger.error([error, { config: error.config }]);
        throw error;
      }
      if (process.env.FIXTURE_FAILED_REQUEST === "message") {
        throw failedRequest({ headers: { Authorization: "Bearer fixture-token" } });
      }
    }
    im = { v1: { message: {
      reply: async ({ path }) => {
        console.log("fixture reply", path.message_id);
        this.rejectWhenAsked();
        return { code: Number(process.env.FIXTURE_REPLY_CODE) };
      },
      create: async ({ data }) => {
        console.log("fixture create", data.receive_id);
        this.rejectWhenAsked();
        return { code: Number(process.env.FIXTURE_CREATE_CODE) };
      },
    } } };
  }
  export class EventDispatcher {
    register(handlers) { this.handlers = handlers; return this; }
  }
  export class WSClient {
    start({ eventDispatcher }) {
      void eventDispatcher.handlers["im.message.receive_v1"]({
        sender: { sender_id: { open_id: "fixture-sender" } },
        message: {
          chat_id: "fixture-chat", message_id: "fixture-message", chat_type: "p2p",
          message_type: "text", content: JSON.stringify({ text: "/help" }),
        },
      });
    }
  }
`);
const loader = dataModule(`
  export function resolve(specifier, context, next) {
    if (specifier === "@larksuiteoapi/node-sdk") {
      return { url: ${JSON.stringify(sdk)}, shortCircuit: true };
    }
    return next(specifier, context);
  }
`);

async function runBridge(t, replyCode, createCode, env = {}) {
  const root = await mkdtemp(join(tmpdir(), "cw-feishu-delivery-"));
  t.after(() => rm(root, { recursive: true, force: true }));
  return promisify(execFile)(process.execPath, ["--experimental-loader", loader, entry], {
    cwd: root,
    timeout: 7000,
    env: {
      PATH: process.env.PATH,
      FEISHU_APP_ID: "fixture-app",
      FEISHU_APP_SECRET: "fixture-only",
      FEISHU_THREAD_MAP_PATH: join(root, "thread-map.json"),
      CODEWHALE_RUNTIME_URL: "http://127.0.0.1:1",
      CODEWHALE_RUNTIME_TOKEN: "fixture-only",
      CODEWHALE_CHAT_ALLOWLIST: "fixture-chat",
      FIXTURE_REPLY_CODE: String(replyCode),
      FIXTURE_CREATE_CODE: String(createCode),
      ...env,
    },
  });
}

test("Feishu falls back to chat delivery when the reply API reports an error", async (t) => {
  const { stdout, stderr } = await runBridge(t, 230001, 0);
  assert.match(stdout, /fixture reply fixture-message/);
  assert.match(stdout, /fixture create fixture-chat/);
  assert.doesNotMatch(stderr, /failed to handle incoming Feishu message/);
});

test("Feishu reports an error when the fallback API also rejects the message", async (t) => {
  const { stdout, stderr } = await runBridge(t, 230001, 230002);
  assert.match(stdout, /fixture create fixture-chat/);
  assert.match(stderr, /Feishu message create failed \(230002\)/);
});

test("Feishu keeps a successfully delivered reply in its original conversation", async (t) => {
  const { stdout } = await runBridge(t, 0, 0);
  assert.match(stdout, /fixture reply fixture-message/);
  assert.doesNotMatch(stdout, /fixture create/);
});

for (const [request, secret] of [["message", "fixture-token"], ["token", "fixture-only"]]) {
  test(`Feishu logs a failed ${request} request without its credentials`, async (t) => {
    const { stdout, stderr } = await runBridge(t, 0, 0, { FIXTURE_FAILED_REQUEST: request });
    assert.match(stderr, /Feishu reply API failed[^]*socket hang up[^]*Caused by: ECONNRESET/);
    assert.match(stderr, /failed to handle incoming Feishu message[^]*socket hang up/);
    assert.ok(!`${stdout}${stderr}`.includes(secret), `the log contains ${secret}`);
  });
}
