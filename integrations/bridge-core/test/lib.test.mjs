import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";

import {
  activeTurnBlock,
  commandAction,
  createRuntimeClient,
  envFirst,
  errorText,
  parseBool,
  parseCommand,
  parseEnvText,
  parseList,
  parseQuestionAnswers,
  parseTextContent,
  preservedChatStateFields,
  readJsonSafe,
  readSse,
  splitAtCodePoint,
  splitMessage,
  stripGroupPrefix,
  ThreadStore,
  writeFileDurable,
  observeTurn
} from "../src/lib.mjs";

test("env and primitive parsers handle bridge env conventions", () => {
  assert.equal(envFirst({ A: "", B: " value " }, "A", "B"), "value");
  assert.deepEqual(parseList(" a, b ,, "), ["a", "b"]);
  assert.equal(parseBool("yes"), true);
  assert.equal(parseBool("0", true), false);
  assert.deepEqual(parseEnvText("export A='one'\nB=\"two\"\n# nope"), { A: "one", B: "two" });
  assert.deepEqual(parseEnvText("A='\nB=\"\nEMPTY=\"\""), { A: "'", B: '"', EMPTY: "" });
});

test("parseTextContent supports plain text and JSON text/content wrappers", () => {
  assert.equal(parseTextContent("hello"), "hello");
  assert.equal(parseTextContent(JSON.stringify({ text: "hello" })), "hello");
  assert.equal(parseTextContent(JSON.stringify({ content: "hello" })), "hello");
  assert.equal(parseTextContent(JSON.stringify({ text: "   ", content: "fallback" })), "fallback");
  assert.equal(parseTextContent(JSON.stringify({ text: "" })), "");
});

test("stripGroupPrefix supports direct chat types and prefixed group text", () => {
  assert.deepEqual(
    stripGroupPrefix("inspect", {
      chatType: "private",
      requirePrefix: true,
      prefix: "/cw",
      directChatTypes: ["private"]
    }),
    { accepted: true, text: "inspect" }
  );
  assert.deepEqual(
    stripGroupPrefix("/cw inspect", {
      chatType: "group",
      requirePrefix: true,
      prefix: "/cw",
      directChatTypes: ["private"]
    }),
    { accepted: true, text: "inspect" }
  );
});

test("stripGroupPrefix accepts prompts after a line break or tab", () => {
  const options = { chatType: "group", requirePrefix: true, prefix: "/cw" };
  const prompt = "Inspect this\n  indented example";
  assert.deepEqual(stripGroupPrefix(`/cw\n${prompt}`, options), { accepted: true, text: prompt });
  assert.deepEqual(stripGroupPrefix(`/cw\t${prompt}`, options), { accepted: true, text: prompt });
  assert.deepEqual(stripGroupPrefix(`/cwbot ${prompt}`, options), { accepted: false, text: "" });
  assert.deepEqual(stripGroupPrefix("/cw", options), { accepted: true, text: "/help" });
});

test("commands map common actions while menu/start stay opt in", () => {
  assert.deepEqual(parseCommand("/allow@CodeWhaleBot ap_1 remember", { stripBotMention: true }), {
    name: "allow",
    args: "ap_1 remember"
  });
  assert.deepEqual(parseCommand("/allow@CodeWhaleBot ap_1 remember"), {
    name: "allow@codewhalebot",
    args: "ap_1 remember"
  });
  assert.deepEqual(commandAction(parseCommand("/status")), { kind: "status" });
  assert.deepEqual(commandAction(parseCommand("/menu")), { kind: "prompt", prompt: "/menu" });
  assert.deepEqual(commandAction(parseCommand("/menu"), { allowMenu: true }), { kind: "menu" });
  assert.deepEqual(commandAction(parseCommand("/start"), { allowStart: true }), { kind: "help" });
});

test("multi-select questions accept comma-separated option labels", () => {
  const question = {
    id: "actions",
    multi_select: true,
    options: [{ label: "Inspect files" }, { label: "List tests" }, { label: "Open, then close" }]
  };
  const request = { questions: [question] };
  const answer = (label) => ({ id: question.id, label, value: label });
  const selected = [answer("Inspect files"), answer("List tests")];
  assert.deepEqual(parseQuestionAnswers(request, "inspect files, List tests"), selected);
  assert.deepEqual(parseQuestionAnswers(request, "Inspect files，List tests"), selected);
  assert.deepEqual(parseQuestionAnswers(request, "1, 2"), selected);
  assert.deepEqual(parseQuestionAnswers(request, "Open, then close"), [answer("Open, then close")]);
  assert.equal(parseQuestionAnswers(request, "Inspect files, Unknown"), null);
  assert.equal(parseQuestionAnswers({ questions: [{ ...question, multi_select: false }] }, "Inspect files, List tests"), null);
});

test("state/message/runtime helpers preserve bridge behavior", () => {
  assert.deepEqual(
    preservedChatStateFields({ model: "m", replyToMessageId: "r", ignored: true }, [
      "model",
      "replyToMessageId"
    ]),
    { model: "m", replyToMessageId: "r" }
  );
  assert.deepEqual(splitMessage("a🧪b", 2), ["a🧪", "b"]);
  assert.deepEqual(splitMessage("alpha beta gamma", 12), ["alpha beta ", "gamma"]);
  const fenced = splitMessage("```js\nconst first = 1;\nconst second = 2;\n```\nDone", 24);
  assert.ok(fenced.length > 1);
  assert.equal(fenced[0].endsWith("\n```"), true);
  assert.equal(fenced[1].startsWith("```js\n"), true);
  assert.equal(fenced.at(-1).includes("Done"), true);
  for (const chunk of fenced) {
    assert.ok(Array.from(chunk).length <= 24);
    assert.equal((chunk.match(/```/g) || []).length % 2, 0);
  }
  assert.deepEqual(activeTurnBlock({ turns: [{ id: "t1", status: "queued" }] }), {
    turnId: "t1",
    message: "Thread already has active turn t1. Wait for it to finish or send /interrupt."
  });
  assert.deepEqual(activeTurnBlock({ turns: [{ status: "in_progress" }] }, null), {
    turnId: "",
    message: "Thread already has active turn (unknown). Wait for it to finish or send /interrupt."
  });
});

test("a long first code line does not produce a fence-only reply", () => {
  const opening = "```text\n";
  const closing = "\n```";
  const line = "x".repeat(3600);
  const chunks = splitMessage(`${opening}${line}${closing}`);

  assert.equal(chunks.length, 2);
  for (const chunk of chunks) {
    assert.ok(chunk.startsWith(opening));
    assert.ok(chunk.endsWith(closing));
    assert.ok(Array.from(chunk).length <= 3500);
  }
  assert.equal(chunks.map((chunk) => chunk.slice(opening.length, -closing.length)).join(""), line);

  const prefixed = splitMessage(`\n${opening}${line}${closing}`);
  assert.equal(prefixed.length, 2);
  assert.ok(prefixed[0].trimStart().startsWith(opening));
  assert.ok(prefixed[0].includes("xxx"));

  const proseThenCode = splitMessage(`Intro line\n${opening}${"y".repeat(60)}${closing}`, 30);
  assert.equal(proseThenCode[0], "Intro line\n");
  assert.ok(proseThenCode[1].startsWith(opening));
  assert.ok(proseThenCode[1].includes("yyy"));
  for (const chunk of proseThenCode) {
    assert.ok(Array.from(chunk).length <= 30);
    assert.equal((chunk.match(/```/g) || []).length % 2, 0);
  }
});

test("splitMessage preserves an outer Markdown fence around literal shorter fences", () => {
  const opening = "````markdown\n";
  const closing = "````";
  const example = "```js\n" + 'console.log("示例");\n'.repeat(260) + "```\n";
  const chunks = splitMessage(`${opening}${example}${closing}`, 3500, 3800);

  assert.ok(chunks.length > 1);
  for (const chunk of chunks) {
    assert.ok(chunk.startsWith(opening), "each reply reopens the outer four-backtick fence");
    assert.ok(chunk.endsWith(`\n${closing}`), "each reply closes the outer four-backtick fence");
    assert.ok(Array.from(chunk).length <= 3500);
    assert.ok(Buffer.byteLength(chunk, "utf8") <= 3800);
  }
  assert.equal(chunks.map((chunk) => chunk.slice(opening.length, -closing.length)).join(""), example);
});

test("splitMessage keeps the original text when there is no room to wrap a wide fence", () => {
  const marker = "`".repeat(12);
  const text = `${marker}md\nhello\nworld\n${marker}`;
  for (const [maxChars, maxBytes] of [[24, 0], [100, 24]]) {
    const chunks = splitMessage(text, maxChars, maxBytes);
    assert.ok(chunks.length > 1);
    assert.ok(chunks.every((chunk) => Array.from(chunk).length <= maxChars));
    assert.ok(!maxBytes || chunks.every((chunk) => Buffer.byteLength(chunk, "utf8") <= maxBytes));
    assert.equal(chunks.join(""), text);
  }
});

test("ThreadStore supports chat state, message dedupe, and action tokens", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-core-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath, {
      messageLimit: 2,
      actions: true,
      actionLimit: 2
    });

    await store.setChat("chat-a", { threadId: "thread-a" });
    assert.equal((await store.getChat("chat-a")).threadId, "thread-a");

    assert.equal(await store.recordMessage("m1"), false);
    assert.equal(await store.recordMessage("m1"), true);
    assert.equal(await store.recordMessage("m2"), false);
    assert.equal(await store.recordMessage("m3"), false);
    assert.deepEqual(store.data.messages, ["m2", "m3"]);

    const token = await store.putAction({ kind: "resume", threadId: "thread-a" }, { chatId: "chat-a" });
    assert.equal((await store.getAction(token, { chatId: "chat-a" })).kind, "resume");
    assert.equal((await store.takeAction(token, { chatId: "chat-a" })).threadId, "thread-a");
    assert.equal(await store.getAction(token, { chatId: "chat-a" }), null);

    const saved = await ThreadStore.open(statePath, { messageLimit: 2, actions: true });
    assert.equal((await saved.getChat("chat-a")).threadId, "thread-a");
    assert.deepEqual(saved.data.messages, ["m2", "m3"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("action tokens remain distinct when clock and legacy randomness repeat", async (t) => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-action-tokens-"));
  try {
    const store = await ThreadStore.open(path.join(dir, "state.json"), { actions: true });
    t.mock.method(Date, "now", () => 1);
    t.mock.method(Math, "random", () => 0.5);
    const first = await store.putAction({ threadId: "thread-a" }, { chatId: "chat-a" });
    const second = await store.putAction({ threadId: "thread-b" }, { chatId: "chat-a" });
    assert.notEqual(first, second);
    assert.match(first, /^[a-f0-9]{32}$/);
    assert.equal((await store.getAction(first, { chatId: "chat-a" })).threadId, "thread-a");
    assert.equal((await store.getAction(second, { chatId: "chat-a" })).threadId, "thread-b");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("readJsonSafe tolerates empty and non-JSON bodies", async () => {
  assert.deepEqual(await readJsonSafe(new Response("")), {});
  assert.deepEqual(await readJsonSafe(new Response('{"ok":true}')), { ok: true });
  assert.equal(await readJsonSafe(new Response("plain text")), "plain text");
});

test("readSse reassembles events split across chunks and strips CR", async () => {
  const response = {
    body: (async function* () {
      yield Buffer.from('event: item.delta\r\ndata: {"seq":1}\r\n\r');
      yield Buffer.from('\nevent: turn.completed\r\ndata: {"seq":2}\n\n');
    })()
  };
  const events = [];
  for await (const event of readSse(response)) events.push(event);
  assert.deepEqual(events, [
    { event: "item.delta", data: '{"seq":1}' },
    { event: "turn.completed", data: '{"seq":2}' }
  ]);
});

test("createRuntimeClient sends bearer auth and surfaces runtime errors", async () => {
  const calls = [];
  const originalFetch = globalThis.fetch;
  globalThis.fetch = async (url, options) => {
    calls.push({ url: String(url), options });
    if (String(url).endsWith("/fail")) {
      return new Response(JSON.stringify({ error: { message: "down" } }), { status: 503 });
    }
    return new Response(JSON.stringify({ ok: true }));
  };
  try {
    const { runtimeJson, authHeaders } = createRuntimeClient({
      runtimeUrl: "http://127.0.0.1:7878",
      runtimeToken: "token-1"
    });
    assert.deepEqual(authHeaders(), { authorization: "Bearer token-1" });

    assert.deepEqual(await runtimeJson("/v1/threads", { method: "POST", body: { a: 1 } }), {
      ok: true
    });
    assert.equal(calls[0].url, "http://127.0.0.1:7878/v1/threads");
    assert.equal(calls[0].options.method, "POST");
    assert.equal(calls[0].options.headers.authorization, "Bearer token-1");
    assert.equal(calls[0].options.headers["content-type"], "application/json");
    assert.equal(calls[0].options.body, JSON.stringify({ a: 1 }));

    await runtimeJson("/health", { auth: false });
    assert.equal(calls[1].options.method, "GET");
    assert.deepEqual(calls[1].options.headers, {});

    await assert.rejects(() => runtimeJson("/fail"), /Runtime API request failed \(503\): down/);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("ThreadStore batches rapid saves into coalesced durable writes", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-core-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath);
    let writes = 0;
    const originalWrite = store.writeSnapshot.bind(store);
    store.writeSnapshot = async () => {
      writes += 1;
      return originalWrite();
    };

    await Promise.all(
      Array.from({ length: 25 }, (_, index) =>
        store.setChat(`chat-${index}`, { threadId: `thread-${index}` })
      )
    );
    assert.ok(writes <= 2, `expected coalesced writes, saw ${writes}`);

    const saved = await ThreadStore.open(statePath);
    assert.equal((await saved.getChat("chat-0")).threadId, "thread-0");
    assert.equal((await saved.getChat("chat-24")).threadId, "thread-24");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("ThreadStore persists numeric cursors", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-core-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath);

    assert.equal(store.getCursor("telegram.update_offset", 7), 7);
    assert.equal(await store.setCursor("telegram.update_offset", 42), 42);
    assert.equal(store.getCursor("telegram.update_offset"), 42);

    const saved = await ThreadStore.open(statePath);
    assert.equal(saved.getCursor("telegram.update_offset"), 42);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("writeFileDurable replaces the file through unique temp names and leaves none behind", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-core-"));
  try {
    const target = path.join(dir, "sync-buf.txt");
    // Concurrent writers used to share one fixed `.tmp` path and race on it.
    await Promise.all(Array.from({ length: 8 }, (_, index) => writeFileDurable(target, `cursor-${index}`)));
    assert.match(await readFile(target, "utf8"), /^cursor-[0-7]$/);
    assert.deepEqual(await readdir(dir), ["sync-buf.txt"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("Windows sharing locks retry replacement and preserve old bytes on refusal", { skip: process.platform !== "win32", timeout: 30000 }, async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-lock-"));
  const target = path.join(dir, "state.txt");
  const lockers = [];
  async function lock() {
    const child = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-Command",
      '$file = [System.IO.File]::Open($env:CODEWHALE_TEST_LOCK_FILE, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::Read); try { [Console]::WriteLine("LOCKED"); [Console]::Out.Flush(); [Console]::ReadLine() | Out-Null } finally { $file.Dispose() }'],
    { env: { ...process.env, CODEWHALE_TEST_LOCK_FILE: target }, stdio: ["pipe", "pipe", "pipe"] });
    lockers.push(child);
    // The child may already have exited when failure cleanup releases its pipe.
    child.stdin.on("error", () => {});
    await new Promise((resolve, reject) => {
      let output = "", errors = "";
      const timeout = setTimeout(() => reject(new Error(`file lock did not open: ${errors}`)), 10000);
      child.once("error", (error) => { clearTimeout(timeout); reject(error); });
      child.once("exit", (code) => { clearTimeout(timeout); reject(new Error(`file lock exited ${code}: ${errors}`)); });
      child.stderr.on("data", (data) => { errors += data; });
      child.stdout.on("data", (data) => {
        output += data;
        if (output.includes("LOCKED")) { clearTimeout(timeout); resolve(); }
      });
    });
    return child;
  }
  try {
    await writeFileDurable(target, "old");
    const transient = await lock();
    const release = setTimeout(() => transient.stdin.end("release\n"), 200);
    try { await writeFileDurable(target, "new"); } finally { clearTimeout(release); if (!transient.stdin.writableEnded) transient.stdin.end("release\n"); }
    assert.equal(await readFile(target, "utf8"), "new");
    assert.deepEqual(await readdir(dir), ["state.txt"]);

    const held = await lock();
    const started = Date.now();
    await assert.rejects(writeFileDurable(target, "must-not-publish"), (error) => ["EPERM", "EACCES", "EBUSY"].includes(error.code));
    assert.ok(Date.now() - started < 10000, "permanent refusal must stay bounded");
    assert.equal(await readFile(target, "utf8"), "new", "failed publication retains the old record");
    assert.deepEqual(await readdir(dir), ["state.txt"], "failed publication cleans up its temporary file");
    held.stdin.end("release\n");
  } finally {
    await Promise.all(lockers.map((child) => new Promise((resolve) => {
      if (child.exitCode !== null || child.signalCode !== null) return resolve();
      child.once("exit", resolve);
      if (!child.stdin.writableEnded) child.stdin.end("release\n");
      child.kill();
    })));
    await rm(dir, { recursive: true, force: true });
  }
});

test("ThreadStore claims survive a restart: finished messages skip, an in-flight one is reported", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-core-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(await store.claimMessage("u:1"), "new");
    await store.completeMessage("u:1");
    assert.equal(await store.claimMessage("u:2"), "new");
    // The process dies here, before completeMessage("u:2").
    const restarted = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(await restarted.claimMessage("u:1"), "done");
    assert.equal(await restarted.claimMessage("u:2"), "interrupted");
    assert.equal(await restarted.claimMessage("u:2"), "interrupted", "keep the claim until the report succeeds");
    await restarted.completeMessage("u:2");
    assert.equal(await restarted.claimMessage("u:2"), "done", "reported once, then an ordinary duplicate");
    assert.equal(await restarted.claimMessage("u:3"), "new");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

// ─── splitMessage byte cap ───────────────────────────────────────

test("splitMessage splits CJK text by bytes when a byte cap is set", () => {
  const cjk = "横".repeat(4000); // 4000 chars = 12000 UTF-8 bytes
  const chunks = splitMessage(cjk, 3500, 3800);
  assert.ok(chunks.length >= 3, `expected >=3 chunks, got ${chunks.length}`);
  for (const c of chunks) assert.ok(Buffer.byteLength(c, "utf8") <= 3800);
  assert.equal(chunks.join(""), cjk);
});

test("splitMessage byte cap keeps code fences balanced and splits on lines", () => {
  let reply = "下面是修改后的代码：\n```js\n";
  for (let i = 0; i < 120; i += 1) reply += `const v${i} = ${i}; // 这是第${i}行的中文注释说明\n`;
  reply += "```\n完成。";
  const chunks = splitMessage(reply, 3500, 3800);
  assert.ok(chunks.length > 1);
  for (const chunk of chunks) {
    assert.ok(Buffer.byteLength(chunk, "utf8") <= 3800);
    assert.equal((chunk.match(/^```/gm) || []).length % 2, 0, chunk.slice(-40));
  }
  assert.equal(chunks[0].endsWith("\n```"), true);
  assert.equal(chunks[1].startsWith("```js\nconst v"), true);
});

test("splitMessage keeps short messages single under a byte cap", () => {
  assert.deepEqual(splitMessage("hello", 3500, 3800), ["hello"]);
  const mixed = "字".repeat(100) + "x".repeat(100); // 400 bytes
  assert.equal(splitMessage(mixed, 3500, 3800).length, 1);
});

test("splitMessage byte cap is opt-in", () => {
  const cjk = "横".repeat(4000);
  const chunks = splitMessage(cjk, 3500, 0);
  assert.equal(chunks.length, 2); // char limit only
  assert.ok(Buffer.byteLength(chunks[0], "utf8") > 3800);
});

test("splitAtCodePoint never leaves half a surrogate pair on either side", () => {
  assert.deepEqual(splitAtCodePoint("ab😀cd", 3), ["ab", "😀cd"]);
  assert.deepEqual(splitAtCodePoint("ab😀cd", 4), ["ab😀", "cd"]);
  assert.deepEqual(splitAtCodePoint("abc", 10), ["abc", ""]);
});

test("observeTurn advances the cursor only after a record's effect succeeds", async () => {
  const threadId = "thread-1";
  const events = [
    { seq: 1, thread_id: threadId, turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "hi" } },
    { seq: 2, thread_id: threadId, turn_id: "turn-1", event: "approval.required", payload: { id: "a1" } }
  ];
  const body = events.map((record) => `data: ${JSON.stringify(record)}\n\n`).join("");
  const cursors = [];
  await assert.rejects(observeTurn({
    fetchEvents: async () => new Response(body),
    threadId,
    turnId: "turn-1",
    sinceSeq: 0,
    timeoutMs: 1000,
    saveCursor: async (cursor) => { cursors.push(cursor); },
    onApproval: async () => { throw new Error("send failed"); },
    onTerminal: async () => {}
  }), /send failed/);
  assert.deepEqual(cursors, [{ lastSeq: 1, responseText: "hi" }]);
});

test("errorText keeps the reason for a failure and hides the request attached to it", () => {
  const config = { headers: { Authorization: "Bearer fixture-token" } };
  const error = Object.assign(
    new Error("fetch failed", { cause: new Error("connect ECONNREFUSED 127.0.0.1:1") }),
    { config }
  );
  assert.match(errorText(error), /fetch failed[^]*Caused by: connect ECONNREFUSED/);
  const text = errorText([error, { message: "bad request", config }]);
  assert.match(text, /bad request/);
  assert.doesNotMatch(text, /fixture-token/);
  assert.equal(errorText("plain text"), "plain text");
});

test("a failed claim write does not turn redelivery into an interruption", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-claim-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath, { messageLimit: 10 });
    const realWriteSnapshot = store.writeSnapshot.bind(store);
    let failFirstWrite = true;
    store.writeSnapshot = async () => {
      if (failFirstWrite) {
        failFirstWrite = false;
        throw new Error("transient disk failure");
      }
      return realWriteSnapshot();
    };

    let handled = 0;
    let interrupted = 0;
    const handle = async () => { handled += 1; };
    const reportInterrupted = async () => { interrupted += 1; };

    await assert.rejects(
      store.handleMessageOnce("msg-1", handle, reportInterrupted),
      /transient disk failure/
    );
    assert.equal(handled, 0);
    assert.equal(interrupted, 0);
    assert.equal(Object.hasOwn(store.data.inflight, "msg-1"), false);

    await store.handleMessageOnce("msg-1", handle, reportInterrupted);
    await store.handleMessageOnce("msg-1", handle, reportInterrupted);
    assert.equal(handled, 1);
    assert.equal(interrupted, 0);

    const reopened = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(Object.hasOwn(reopened.data.inflight, "msg-1"), false);
    assert.deepEqual(reopened.data.messages, ["msg-1"]);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("coalesced saves isolate claim durability and rollback across write failures", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-coalesce-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath, { messageLimit: 10, privateMode: true });
    const realWriteSnapshot = store.writeSnapshot.bind(store);

    let firstWriteStarted;
    let releaseFirstWrite;
    const firstWriteGate = new Promise((resolve) => { releaseFirstWrite = resolve; });
    const firstWriteReady = new Promise((resolve) => { firstWriteStarted = resolve; });
    let writeCall = 0;
    store.writeSnapshot = async (serialized) => {
      writeCall += 1;
      if (writeCall === 1) {
        firstWriteStarted();
        await firstWriteGate;
        return realWriteSnapshot(serialized);
      }
      if (writeCall === 2) {
        throw new Error("second write failed");
      }
      return realWriteSnapshot(serialized);
    };

    const firstClaim = store.claimMessage("msg-1");
    await firstWriteReady;
    const secondClaim = store.claimMessage("msg-2");
    releaseFirstWrite();

    assert.equal(await firstClaim, "new");
    await assert.rejects(secondClaim, /second write failed/);
    assert.equal(Object.hasOwn(store.data.inflight, "msg-1"), true);
    assert.equal(Object.hasOwn(store.data.inflight, "msg-2"), false);

    const afterFirstFailure = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(Object.hasOwn(afterFirstFailure.data.inflight, "msg-1"), true);
    assert.equal(Object.hasOwn(afterFirstFailure.data.inflight, "msg-2"), false);

    let failWriteStarted;
    let releaseFailWrite;
    const failWriteGate = new Promise((resolve) => { releaseFailWrite = resolve; });
    const failWriteReady = new Promise((resolve) => { failWriteStarted = resolve; });
    let phaseTwoCall = 0;
    store.writeSnapshot = async (serialized) => {
      phaseTwoCall += 1;
      if (phaseTwoCall === 1) {
        failWriteStarted();
        await failWriteGate;
        throw new Error("first write failed");
      }
      return realWriteSnapshot(serialized);
    };

    const failingClaim = store.claimMessage("msg-3");
    await failWriteReady;
    const followUpSave = store.setChat("chat-1", { threadId: "thread-1" });
    releaseFailWrite();

    await assert.rejects(failingClaim, /first write failed/);
    await followUpSave;
    assert.equal(Object.hasOwn(store.data.inflight, "msg-3"), false);

    const reopened = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(Object.hasOwn(reopened.data.inflight, "msg-1"), true);
    assert.equal(Object.hasOwn(reopened.data.inflight, "msg-3"), false);
    assert.equal((await reopened.getChat("chat-1")).threadId, "thread-1");
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("synchronous serialization failure rolls back claim before follow-up save", async () => {
  const dir = await mkdtemp(path.join(tmpdir(), "codewhale-bridge-sync-fail-"));
  try {
    const statePath = path.join(dir, "thread-map.json");
    const store = await ThreadStore.open(statePath, { messageLimit: 10 });
    store.data.chats["chat-bad"] = { bad: 1n };

    const failingClaim = store.claimMessage("msg-sync");
    const repairSave = store.setChat("chat-bad", { bad: 1 });

    await assert.rejects(failingClaim, TypeError);
    await repairSave;
    assert.equal(Object.hasOwn(store.data.inflight, "msg-sync"), false);

    const reopened = await ThreadStore.open(statePath, { messageLimit: 10 });
    assert.equal(Object.hasOwn(reopened.data.inflight, "msg-sync"), false);
    assert.equal((await reopened.getChat("chat-bad")).bad, 1);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
});

test("createRuntimeClient preserves HTTP status on truncated non-2xx body and preserves AbortError on caller abort", async () => {
  const realFetch = globalThis.fetch;
  try {
    const { createRuntimeClient } = await import("../src/lib.mjs");
    const client = createRuntimeClient({
      runtimeUrl: "http://127.0.0.1:1",
      runtimeToken: "secret-token",
      runtimeRequestTimeoutMs: 5000
    });

    globalThis.fetch = async () => ({
      ok: false,
      status: 503,
      headers: new Headers(),
      body: {
        async *[Symbol.asyncIterator]() {
          throw new Error("premature close");
        }
      }
    });
    await assert.rejects(
      client.runtimeJson("/v1/health"),
      (err) => err?.status === 503 && /premature close/.test(err.message)
    );

    const controller = new AbortController();
    globalThis.fetch = async () => ({
      ok: false,
      status: 503,
      headers: new Headers(),
      body: {
        async *[Symbol.asyncIterator]() {
          controller.abort();
          const abortErr = new Error("The operation was aborted");
          abortErr.name = "AbortError";
          throw abortErr;
        }
      }
    });
    await assert.rejects(
      client.runtimeJson("/v1/health", { signal: controller.signal }),
      (err) => err?.name === "AbortError"
    );
  } finally {
    globalThis.fetch = realFetch;
  }
});
