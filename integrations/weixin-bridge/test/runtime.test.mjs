import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const entry = fileURLToPath(new URL("../src/index.mjs", import.meta.url));
const WEIXIN_PROMPT = "You are being controlled from WeChat on a phone through iLink Bot. Keep answers short and plain: no wide tables, and long code only when asked. Ask for tool approvals when needed; do not assume mobile messages imply blanket approval.";
const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(check, message, timeout = 8000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) { if (await check()) return; await delay(25); }
  assert.fail(message);
}
function incoming(id, text, user = "alice", contextToken = "context-fixture") {
  return { message_id: id, from_user_id: user, message_type: 1, context_token: contextToken, item_list: [{ type: 1, text_item: { text } }] };
}
async function fixture(t, options = {}) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "weixin-runtime-"));
  const state = { polls: 0, batches: [], posts: [], sent: [], summaryQueries: [], lookups: 0, threadCreates: 0, compacts: 0, threadReads: [], streams: new Set(), turns: [], items: [], seq: 0, approvals: [], decisions: [], logs: "" };
  const json = (response, body, status = 200) => { response.writeHead(status, { "Content-Type": "application/json" }); response.end(JSON.stringify(body)); };
  const server = http.createServer(async (req, res) => {
    let raw = ""; for await (const chunk of req) raw += chunk;
    const body = raw ? JSON.parse(raw) : {};
    const url = new URL(req.url, "http://fixture");
    if (url.pathname.endsWith("/getupdates")) {
      state.polls++;
      await delay(35);
      if (res.destroyed) return;
      return json(res, { ret: 0, msgs: state.batches.shift() || [], get_updates_buf: String(state.polls) });
    }
    if (url.pathname.endsWith("/sendmessage")) {
      state.sent.push(body.msg);
      if (options.send) return options.send(res, body.msg, state, json);
      return json(res, { ret: 0, message_id: String(state.sent.length) });
    }
    if (url.pathname.includes("/msg/notify")) return json(res, { ret: 0 });
    if (url.pathname === "/v1/runtime/info") return json(res, { version: "fixture", capabilities: options.capabilities ?? { turn_operation_idempotency: true, turn_operation_lookup: true } });
    if (url.pathname === "/health") { await options.health?.(); return json(res, { status: "ok" }); }
    if (url.pathname === "/v1/workspace/status") return json(res, { workspace: dir });
    if (url.pathname === "/v1/threads" && req.method === "POST") {
      state.threadRequest = body;
      if (options.createThread) await options.createThread(state);
      return json(res, { id: `thread-${++state.threadCreates}` });
    }
    if (url.pathname === "/v1/threads/summary") { state.summaryQueries.push((url.searchParams.get("thread_ids") || "").split(",").filter(Boolean)); return json(res, options.summaries || []); }
    if (/^\/v1\/threads\/[^/]+$/.test(url.pathname)) {
      state.threadReads.push(url.pathname);
      if (options.failDetailUntil && Date.now() < options.failDetailUntil) return json(res, { error: "unavailable" }, 503);
      const id = url.pathname.split("/").at(-1);
      const foreign = options.foreignThreads?.includes(id);
      return json(res, { id, thread: { id, workspace: foreign ? "/other/project" : dir, system_prompt: foreign ? null : WEIXIN_PROMPT }, latest_seq: state.seq, turns: state.turns, items: state.items, pending_approvals: state.approvals });
    }
    if (url.pathname.endsWith("/compact")) { state.compacts++; return json(res, { turn: { id: "turn-compact" } }); }
    if (url.pathname.endsWith("/interrupt")) {
      state.interrupts = (state.interrupts || 0) + 1;
      if (options.interrupt) return options.interrupt(req, res, state, json);
      return json(res, { ok: true });
    }
    if (url.pathname === "/v1/threads/thread-1/turns") {
      state.posts.push(body);
      const turn = { id: `turn-${state.posts.length}`, thread_id: "thread-1", status: "in_progress" };
      state.turns = [turn];
      if (options.admission) return options.admission(req, res, turn, state, json);
      return json(res, { turn }, 201);
    }
    if (url.pathname.includes("/turn-operations/")) {
      state.lookups++;
      if (options.lookup) return options.lookup(res, state, json);
      return json(res, state.turns[0] || {}, state.turns.length ? 200 : 404);
    }
    if (url.pathname === "/v1/threads/thread-1/events") {
      res.writeHead(200, { "Content-Type": "text/event-stream" }); res.flushHeaders();
      state.streams.add(res); res.on("close", () => state.streams.delete(res));
      return;
    }
    if (req.method === "POST" && state.approvals.some(({ id }) => url.pathname === `/v1/approvals/${id}`)) {
      state.decisions.push(body);
      state.approvals = state.approvals.filter(({ id }) => url.pathname !== `/v1/approvals/${id}`);
      return json(res, {});
    }
    return json(res, { error: url.pathname }, 404);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const baseUrl = `http://127.0.0.1:${server.address().port}`;
  const account = { accountId: "bot-A", token: "fixture-bot-token", baseUrl };
  await fs.writeFile(path.join(dir, "account.json"), JSON.stringify(account));
  const children = [];
  state.start = (extra = {}) => {
    const child = spawn(process.execPath, [entry], { env: { ...process.env, CODEWHALE_RUNTIME_URL: baseUrl, CODEWHALE_RUNTIME_TOKEN: "fixture-runtime-token", CODEWHALE_WORKSPACE: dir, WEIXIN_STATE_DIR: dir, WEIXIN_CHAT_ALLOWLIST: "alice,bob", CODEWHALE_TURN_TIMEOUT_MS: "1500", ...extra }, stdio: ["ignore", "pipe", "pipe"] });
    children.push(child);
    child.stdout.on("data", (data) => { state.logs += data; });
    child.stderr.on("data", (data) => { state.logs += data; });
    return child;
  };
  state.disk = async () => { try { return JSON.parse(await fs.readFile(path.join(dir, "thread-map.json"), "utf8")); } catch { return {}; } };
  state.event = (event, payload, turnId = state.turns[0]?.id || "turn-1") => {
    state.seq++;
    const record = { event, payload, thread_id: "thread-1", turn_id: turnId, seq: state.seq };
    for (const response of state.streams) response.write(`data: ${JSON.stringify(record)}\n\n`);
  };
  state.complete = (text, status = "completed") => {
    state.items = [{ turn_id: state.turns[0].id, kind: "agent_message", detail: text, summary: "truncated" }];
    state.turns[0].status = status;
    state.event("turn.completed", { turn: state.turns[0] });
  };
  state.dir = dir; state.account = account;
  t.after(async () => {
    await Promise.all(children.map((child) => child.exitCode === null && child.signalCode === null && new Promise((resolve) => { child.once("exit", resolve); child.kill("SIGKILL"); })));
    for (const response of state.streams) response.destroy();
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
    await fs.rm(dir, { recursive: true, force: true });
  });
  return state;
}

test("multiline /prompt text reaches the Runtime with its indentation", async (t) => {
  const f = await fixture(t);
  const prompt = "Review this example:\n  first item\n  second  item\n\nThen summarize it.";
  f.batches.push([incoming(1, `/prompt ${prompt}`)]);
  f.start();

  await until(() => f.posts.length > 0, "prompt did not reach the Runtime");
  assert.equal(f.posts[0].prompt, prompt);
});

test("production process keeps polling and owner approvals live, dedupes real message IDs", async (t) => {
  const f = await fixture(t); f.batches.push([incoming(0, "private original prompt"), incoming(undefined, "must not run")]); f.start();
  await until(() => f.streams.size, "accepted turn did not start observation");
  const polls = f.polls;
  f.approvals = [{ id: "approval-1", turn_id: "turn-1", tool_name: "fixture-tool" }];
  f.event("approval.required", f.approvals[0]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("fixture-tool")), "approval notice missing");
  const code = f.sent.find((msg) => msg.item_list[0].text_item.text.includes("fixture-tool")).item_list[0].text_item.text.match(/Reply 1 ([a-z2-9]{6}) to allow/)[1];
  f.batches.push([incoming(0, "private original prompt"), incoming(2, "/allow approval-1", "bob"), incoming(3, `1 ${code}`)]);
  await until(() => f.decisions.length === 1 && f.polls > polls, "initiating owner could not approve or polling stopped during stream");
  assert.equal(f.posts.length, 1); assert.ok(f.polls > polls); assert.deepEqual(f.decisions, [{ decision: "allow", remember: false }]);
  f.event("item.delta", { kind: "agent_message", delta: "answer" }); f.complete("answer");
  await until(async () => !(await f.disk()).chats?.alice?.activeTurnId, "accepted output did not settle");
  const disk = await f.disk(); assert.ok(disk.messages.length >= 3); assert.equal(disk.chats.alice.contextToken, "context-fixture");
  assert.equal(f.logs.includes("private original prompt"), false);
});

async function holdAnswerAfterApprovals(t, answer) {
  const f = await fixture(t);
  f.batches.push([incoming(1, "Do the work")]);
  f.start({ WEIXIN_MAX_SENDS_PER_MESSAGE: "2" });
  await until(() => f.streams.size, "stream missing");

  for (const id of ["approval-1", "approval-2"]) {
    const approval = { id, turn_id: "turn-1", tool_name: "fixture-tool" };
    f.approvals = [approval];
    f.event("approval.required", approval);
    await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.outputs.some((entry) => entry.key === `approval:${id}:0` && entry.status === "accepted"), `approval notice missing for ${id}`);
    const response = await fetch(`${f.account.baseUrl}/v1/approvals/${id}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ decision: "allow", remember: false }),
    });
    assert.equal(response.status, 200);
  }

  f.event("item.delta", { kind: "agent_message", delta: answer });
  f.complete(answer);
  await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.outputs.some((entry) => entry.key === "result:0" && entry.status === "held"), "final answer was not held");
  assert.equal(f.sent.length, 2);
  return f;
}

test("a follow-up delivers the unseen answer after approval notices used the reply budget", async (t) => {
  const answer = "Finished the requested work.";
  const followUp = "Now summarize your result";
  const f = await holdAnswerAfterApprovals(t, answer);

  f.batches.push([incoming(2, followUp)]);
  await until(async () => {
    const chat = (await f.disk()).chats?.alice;
    return (chat?.turnDelivery?.terminal && !chat.activeTurnId) || f.posts.length > 1;
  }, "held final answer did not settle");
  assert.equal(f.posts.length, 1, "follow-up reached Runtime before it was resent");
  const replies = f.sent.slice(2).map((msg) => msg.item_list[0].text_item.text);
  assert.equal(replies.length, 2);
  assert.match(replies[0], /Your new message was not run yet; send it again after reading\./);
  assert.equal(replies[1], answer);

  f.batches.push([incoming(3, followUp)]);
  await until(() => f.posts.length === 2, "resent prompt did not reach Runtime");
  assert.equal(f.posts[1].prompt, followUp);
});

test("two sends deliver the first held chunk with instructions to retrieve the rest", async (t) => {
  const answer = "Phase one complete. ".repeat(175) + "This is the second part.";
  const f = await holdAnswerAfterApprovals(t, answer);
  f.batches.push([incoming(2, "What changed?")]);
  await until(() => f.sent.length === 4, "first chunk missing");
  const replies = () => f.sent.slice(2).map((msg) => msg.item_list[0].text_item.text);
  assert.match(replies()[0], /Reply 继续 or more/);
  assert.ok(replies()[1].startsWith("Phase one"));
  f.batches.push([incoming(3, "more")]);
  await until(async () => !(await f.disk()).chats.alice.activeTurnId, "remaining chunks did not settle");
  assert.equal(replies().slice(1).join(""), answer);
  assert.equal(f.posts.length, 1);
});

test("restart reattaches exact accepted turn and preserves accumulator across EOF", async (t) => {
  const f = await fixture(t); f.batches.push([incoming(1, "work")]); const first = f.start();
  await until(() => f.streams.size, "first stream missing"); f.event("item.delta", { kind: "agent_message", delta: "first " });
  await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.responseText === "first ", "delta was not durable");
  for (const response of f.streams) response.end();
  await delay(75); assert.equal((await f.disk()).chats.alice.activeTurnId, "turn-1");
  first.kill("SIGKILL"); await new Promise((resolve) => first.once("exit", resolve));
  f.items = [{ turn_id: "turn-1", kind: "agent_message", detail: "first second" }]; f.turns[0].status = "completed"; f.seq++;
  f.start(); await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "first second"), "restart lost final output");
  assert.equal(f.posts.length, 1); assert.equal(f.sent.filter((msg) => msg.item_list[0].text_item.text === "first second").length, 1);
});

test("ambiguous admission uses stable operation lookup rather than a duplicate POST", async (t) => {
  const f = await fixture(t, { admission: (_req, response) => response.destroy() }); f.batches.push([incoming(1, "work")]); f.start();
  await until(() => f.streams.size, "operation lookup did not recover accepted turn");
  assert.equal(f.posts.length, 1); assert.equal(f.lookups, 1); assert.match(f.posts[0].operation_key, /^[a-f0-9]{64}$/);
  assert.equal((await f.disk()).chats.alice.activeTurnId, "turn-1");
});

test("proven rejection holds the output until the member asks to continue; uncertain send is retained without resending", async (t) => {
  const f = await fixture(t, { send: (response, msg, state, json) => {
    if (state.sent.length === 1) return json(response, { ret: -2 });
    return response.destroy();
  } }); f.batches.push([incoming(1, "work")]); f.start();
  await until(() => f.streams.size, "stream missing"); f.event("item.delta", { kind: "agent_message", delta: "retained answer" }); f.complete("retained answer");
  await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.outputs?.[0]?.status === "held", "rejected send was not held");
  await delay(1200); assert.equal(f.sent.length, 1);
  f.batches.push([incoming(2, "继续")]);
  await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.outputs?.[0]?.status === "uncertain", "uncertain send was discarded");
  assert.equal(f.sent.length, 2); assert.equal(f.sent[0].client_id, f.sent[1].client_id);
  await delay(1200); assert.equal(f.sent.length, 2); assert.equal((await f.disk()).chats.alice.activeTurnId, "turn-1");
});

test("changed bot account cannot reuse or flush a retained old conversation", async (t) => {
  const f = await fixture(t); f.batches.push([incoming(1, "work")]); const first = f.start();
  await until(() => f.streams.size, "stream missing"); first.kill("SIGKILL"); await new Promise((resolve) => first.once("exit", resolve));
  f.items = [{ turn_id: "turn-1", kind: "agent_message", detail: "old private answer" }]; f.turns[0].status = "completed";
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(2, "new account prompt")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("pending turn or retained reply")), "replacement account prompt was not handled");
  assert.equal(f.posts.length, 1); assert.equal(f.sent.some((msg) => msg.item_list[0].text_item.text.includes("old private answer")), false);
  assert.equal(f.sent.find((msg) => msg.item_list[0].text_item.text.includes("pending turn or retained reply")).context_token, undefined);
  assert.equal((await f.disk()).chats.alice.turnDelivery.accountId, "bot-A");
});

test("unattributed legacy context token is not reused for an outgoing message", async (t) => {
  const f = await fixture(t);
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({
    chats: { alice: { bindingAccountId: "bot-A", contextToken: "legacy-context" } },
    messages: [], inflight: {},
  }));
  f.batches.push([incoming(1, "/help", "alice", "")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("显示此帮助")), "help response was not sent");
  assert.equal(f.sent.at(-1).context_token, undefined);
});

test("both Engine capability flags are required before reconciling an uncertain admission", async (t) => {
  const f = await fixture(t, { capabilities: { turn_operation_idempotency: true, turn_operation_lookup: false }, admission: (_req, response) => response.destroy() });
  f.batches.push([incoming(1, "legacy admission")]); f.start();
  await until(async () => (await f.disk()).chats?.alice?.pendingAdmission?.submitted, "uncertain request was not retained");
  const polls = f.polls; await until(() => f.polls > polls + 3, "uncertain admission stopped inbound polling");
  await delay(1100); assert.equal(f.posts.length, 1); assert.equal(f.lookups, 0); assert.equal(f.posts[0].operation_key, undefined);
  assert.equal((await f.disk()).chats.alice.pendingAdmission.request.prompt, "legacy admission");
});

test("pre-admission inflight claim recovers through the actual production store", async (t) => {
  const f = await fixture(t); const key = JSON.stringify(["bot-A", "alice", "1"]);
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: {}, messages: [key], inflight: { [key]: { at: "fixture" } } }));
  f.batches.push([incoming(1, "recover claimed prompt")]); f.start();
  await until(() => f.streams.size, "inflight prompt was silently skipped");
  assert.equal(f.posts.length, 1); assert.equal((await f.disk()).inflight[key], undefined);
  assert.equal((await f.disk()).chats.alice.turnDelivery.messageKey, key);
});

test("pending new-thread and turn descriptors stay frozen across restart configuration changes", async (t) => {
  const f = await fixture(t); const key = JSON.stringify(["bot-A", "alice", "1"]);
  const request = { prompt: "frozen prompt", input_summary: "frozen prompt", model: "frozen-model", mode: "agent", allow_shell: false, trust_mode: false, auto_approve: false, operation_key: "frozen-operation" };
  const threadRequest = { model: "frozen-model", workspace: "/frozen/workspace", mode: "agent", allow_shell: false, trust_mode: false, auto_approve: false, archived: false, system_prompt: "frozen system prompt" };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: { pendingAdmission: { accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: key, request, threadRequest, operationKey: request.operation_key, threadId: null, submitted: false, sinceSeq: null } } }, messages: [], inflight: {} }));
  f.start({ CODEWHALE_WORKSPACE: "/changed/workspace", CODEWHALE_MODEL: "changed-model", CODEWHALE_ALLOW_SHELL: "true" });
  await until(() => f.streams.size, "pending request did not recover");
  assert.deepEqual(f.threadRequest, threadRequest); assert.deepEqual(f.posts[0], request); assert.equal(f.posts.length, 1);
});

test("completed accepted conversation is not reused by a replacement bot account", async (t) => {
  const f = await fixture(t); f.batches.push([incoming(1, "work")]); const first = f.start();
  await until(() => f.streams.size, "stream missing"); f.event("item.delta", { kind: "agent_message", delta: "old answer" }); f.complete("old answer");
  await until(async () => (await f.disk()).chats?.alice?.turnDelivery?.terminal && !(await f.disk()).chats.alice.activeTurnId, "old turn did not settle");
  first.kill("SIGKILL"); await new Promise((resolve) => first.once("exit", resolve));
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(2, "replacement prompt")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("another or unverified bot account")), "completed old binding was silently reused");
  assert.equal(f.posts.length, 1); assert.equal((await f.disk()).chats.alice.bindingAccountId, "bot-A");
});

test("canceled turn retains and sends partial assistant output with terminal status", async (t) => {
  const f = await fixture(t); f.batches.push([incoming(1, "work")]); f.start();
  await until(() => f.streams.size, "stream missing"); f.event("item.delta", { kind: "agent_message", delta: "partial answer" }); f.complete("partial answer", "canceled");
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "partial answer\n\nTurn canceled."), "cancellation dropped partial output");
  assert.equal(f.posts.length, 1);
});

test("unanswered admission response leaves polling and status controls live", async (t) => {
  const f = await fixture(t, { admission: () => {} }); f.batches.push([incoming(1, "slow admission")]); f.start();
  await until(() => f.posts.length === 1, "admission request missing");
  const started = Date.now(); const polls = f.polls; f.batches.push([incoming(2, "/status")]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("user_id=alice")), "admission blocked status control until timeout", 3500);
  await until(() => f.polls > polls, "inbound polling did not advance while admission remained unanswered", 3500);
  assert.ok(Date.now() - started < 7000); assert.equal(f.posts.length, 1);
  assert.equal((await f.disk()).chats.alice.pendingAdmission.submitted, true);
});

test("replacement account explicitly starts fresh while retaining the old uncertain receipt", async (t) => {
  const f = await fixture(t);
  const old = { threadId: "old-thread", bindingAccountId: "bot-A", activeTurnId: "old-turn", contextToken: "old-context", turnDelivery: {
    accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: "old-key", turnId: "old-turn",
    outputs: [{ text: "old private answer", status: "uncertain", clientId: "old-client" }],
  } };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: old }, messages: [], inflight: {} }));
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(1, "/new", "alice", "bot-B-context")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "Created thread thread-1"), "replacement account remained blocked");
  const current = (await f.disk()).chats.alice;
  assert.equal(current.bindingAccountId, "bot-B"); assert.equal(current.activeTurnId, null); assert.equal(current.turnDelivery, undefined);
  assert.equal(current.contextToken, "bot-B-context"); assert.equal(current.contextTokenAccountId, "bot-B");
  const retained = Object.values(current.retiredAccountStates);
  assert.equal(retained.length, 1); assert.equal(retained[0].threadId, "old-thread");
  assert.deepEqual(retained[0].turnDelivery, old.turnDelivery); assert.equal(retained[0].activeTurnId, "old-turn");
  assert.equal(retained[0].contextToken, "old-context");
  assert.equal(f.sent.find((msg) => msg.item_list[0].text_item.text === "Created thread thread-1").context_token, "bot-B-context");
  await delay(1100); assert.equal(f.posts.length, 0); assert.deepEqual(f.threadReads, ["/v1/threads/old-thread"], "only the startup confirmation reads it");
  assert.equal(f.sent.some((msg) => msg.item_list[0].text_item.text.includes("old private answer")), false);
});

for (const receiptKind of ["pendingAdmission", "turnDelivery"]) test(`unbound ${receiptKind} keeps its account context until explicit replacement`, async (t) => {
  const f = await fixture(t);
  const receipt = { accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: "old-key",
    ...(receiptKind === "pendingAdmission"
      ? { request: { prompt: "old private prompt" }, submitted: false }
      : { outputs: [{ text: "old private answer", status: "uncertain" }] }),
  };
  const old = { contextToken: "bot-A-context", contextTokenAccountId: "bot-A", [receiptKind]: receipt };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: old }, messages: [], inflight: {} }));
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(1, "/help", "alice", "bot-B-context")]); f.start();
  await until(() => f.sent.length === 1, "new account help was not handled");
  assert.equal(f.sent[0].context_token, undefined);
  assert.equal((await f.disk()).chats.alice.contextToken, "bot-A-context");
  assert.deepEqual((await f.disk()).chats.alice[receiptKind], receipt);
  f.batches.push([incoming(2, "/new", "alice", "bot-B-context")]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "Created thread thread-1"), "explicit replacement did not complete");
  const current = (await f.disk()).chats.alice;
  const retained = Object.values(current.retiredAccountStates);
  assert.equal(retained.length, 1);
  assert.equal(retained[0].contextToken, "bot-A-context");
  assert.equal(retained[0].contextTokenAccountId, "bot-A");
  assert.deepEqual(retained[0][receiptKind], receipt);
  assert.equal(current.contextToken, "bot-B-context");
  assert.equal(current.contextTokenAccountId, "bot-B");
  assert.equal(current.bindingAccountId, "bot-B");
  assert.equal(current[receiptKind], undefined);
  assert.equal(f.sent.at(-1).context_token, "bot-B-context");
  assert.equal(f.posts.length, 0);
  assert.equal(f.threadReads.length, 0);
});

test("unattributed pending admission cannot have its context replaced by an inbound token", async (t) => {
  const f = await fixture(t);
  const old = { contextToken: "unattributed-context", pendingAdmission: { request: { prompt: "retained prompt" } } };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: old }, messages: [], inflight: {} }));
  f.batches.push([incoming(1, "/help")]); f.start();
  await until(() => f.sent.length === 1, "help was not handled");
  assert.equal(f.sent[0].context_token, undefined);
  assert.equal((await f.disk()).chats.alice.contextToken, old.contextToken);
  assert.deepEqual((await f.disk()).chats.alice.pendingAdmission, old.pendingAdmission);
  assert.equal(f.threadCreates, 0);
});

for (const limit of ["count", "bytes"]) test(`replacement account refuses ${limit} overflow without losing private receipts`, async (t) => {
  const f = await fixture(t);
  const retiredAccountStates = limit === "count"
    ? Object.fromEntries(Array.from({ length: 200 }, (_, i) => [`receipt-${i}`, { threadId: `old-${i}` }]))
    : { receipt: { prompt: "x".repeat(1024 * 1024) } };
  const old = { threadId: "old-thread", bindingAccountId: "bot-A", retiredAccountStates,
    pendingAdmission: { accountId: "bot-A", request: { prompt: "retained private prompt" } } };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: old }, messages: [], inflight: {} }));
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(1, "/new", "alice", "bot-B-context")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("Retired account receipt storage is full")), "retirement storage limit was not reported");
  const current = (await f.disk()).chats.alice;
  assert.equal(f.threadCreates, 0);
  assert.equal(current.threadId, old.threadId);
  assert.equal(current.bindingAccountId, old.bindingAccountId);
  assert.deepEqual(current.retiredAccountStates, retiredAccountStates);
  assert.deepEqual(current.pendingAdmission, old.pendingAdmission);
  assert.equal(f.posts.length, 0);
  assert.equal(f.sent.some((msg) => msg.item_list[0].text_item.text.includes("retained private prompt")), false);
});

test("same-account new-thread command cannot discard a pending admission", async (t) => {
  const f = await fixture(t, { admission: () => {} }); f.batches.push([incoming(1, "pending")]); f.start();
  await until(() => f.posts.length === 1, "pending admission missing");
  f.batches.push([incoming(2, "/new")]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("New conversation failed: This chat still has a pending turn or retained reply")), "same-account pending state was overwritten or the control gave no answer");
  assert.equal(f.threadCreates, 1); assert.equal((await f.disk()).chats.alice.pendingAdmission.request.prompt, "pending");
});

test("resume and thread summaries retain account-and-chat ownership across new conversations", async (t) => {
  const f = await fixture(t, { summaries: [
    { id: "thread-1", title: "Alice private title" }, { id: "unbound-thread", title: "Other account private title" },
  ] });
  f.batches.push([incoming(1, "/new"), incoming(2, "/resume thread-1", "bob"), incoming(3, "/threads", "bob"), incoming(4, "/threads")]);
  f.start();
  await until(() => f.sent.length === 4, "ownership controls were not handled");
  const texts = f.sent.map((msg) => msg.item_list[0].text_item.text);
  assert.match(texts[1], /not owned by this account and chat/);
  assert.match(texts[2], /No recent runtime threads owned/);
  assert.match(texts[3], /Alice private title/); assert.ok(!texts.some((text) => text.includes("Other account private title")));
  assert.deepEqual(f.summaryQueries, [["thread-1"]], "the bridge requests only locally bound threads owned by this account and chat");
  assert.equal(f.threadReads.length, 0, "rejected resume must not read another chat's thread");
  assert.equal((await f.disk()).chats.bob.threadId, undefined);
  f.batches.push([incoming(5, "/new"), incoming(6, "/resume thread-1")]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "Resumed thread thread-1"), "owner could not resume its prior conversation");
  assert.equal((await f.disk()).chats.alice.threadId, "thread-1"); assert.equal(f.threadCreates, 2); assert.equal(f.threadReads.length, 1);
});

test("replacement account cannot resume the retired account's owned thread", async (t) => {
  const f = await fixture(t);
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: { threadId: "thread-1", bindingAccountId: "bot-A" } }, messages: [], inflight: {} }));
  await fs.writeFile(path.join(f.dir, "account.json"), JSON.stringify({ ...f.account, accountId: "bot-B" }));
  f.batches.push([incoming(1, "/resume thread-1")]); f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("not owned by this account and chat")), "foreign account resumed a private conversation");
  assert.deepEqual(f.threadReads, ["/v1/threads/thread-1"], "only the startup confirmation reads it"); assert.equal((await f.disk()).chats.alice.bindingAccountId, "bot-A");
});

test("restart between durable thread binding and admission update keeps the frozen prompt", async (t) => {
  const f = await fixture(t); const key = JSON.stringify(["bot-A", "alice", "1"]);
  const request = { prompt: "durable prompt", input_summary: "durable prompt", model: "frozen-model", mode: "agent", allow_shell: false, trust_mode: false, auto_approve: false, operation_key: "frozen-operation" };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: {
    threadId: "thread-1", bindingAccountId: "bot-A", pendingAdmission: {
      accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: key, request,
      operationKey: request.operation_key, threadId: null, submitted: false, sinceSeq: null,
    },
  } }, messages: [key], inflight: { [key]: "interrupted" } }));
  f.batches.push([incoming(1, "durable prompt")]); f.start();
  await until(() => f.streams.size, "durable thread binding lost its pending prompt on restart");
  assert.equal(f.threadCreates, 0); assert.equal(f.posts.length, 1); assert.deepEqual(f.posts[0], request);
  assert.equal((await f.disk()).chats.alice.turnDelivery.messageKey, key);
});

const NOT_OWNED = "This chat can only use threads it started. Send /new to start a new thread.";
const sharedMap = (extra = {}) => JSON.stringify({ chats: {
  alice: { threadId: "thread-1", bindingAccountId: "bot-A" },
  bob: { threadId: "thread-1", bindingAccountId: "bot-A", ...extra },
}, messages: [], inflight: {} });

test("a chat on a thread shared in an existing thread map cannot compact it", async (t) => {
  const f = await fixture(t);
  await fs.writeFile(path.join(f.dir, "thread-map.json"), sharedMap());
  f.batches.push([incoming(1, "/compact", "bob")]); f.start();
  await until(() => f.sent.length === 1, "the compact request was not answered");
  assert.equal(f.sent[0].item_list[0].text_item.text, NOT_OWNED);
  assert.equal(f.compacts, 0, "compaction never reaches the shared thread");
});

test("an unsent admission aimed at a thread the chat does not own is dropped", async (t) => {
  const f = await fixture(t); const key = JSON.stringify(["bot-A", "bob", "1"]);
  const request = { prompt: "queued", input_summary: "queued", model: "m", mode: "agent", allow_shell: false, trust_mode: false, auto_approve: false, operation_key: "queued-operation" };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), sharedMap({ pendingAdmission: {
    accountId: "bot-A", actorId: "weixin-account:bot-A:user:bob", messageKey: key, request,
    operationKey: request.operation_key, threadId: "thread-1", submitted: false, sinceSeq: null,
  } }));
  f.start();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === NOT_OWNED), "the admission was neither sent nor dropped");
  assert.equal(f.posts.length, 0, "no turn reaches the shared thread");
  assert.equal((await f.disk()).chats.bob.pendingAdmission, null);
});

test("a chat bound at upgrade to a thread the bridge did not start cannot use it", async (t) => {
  const f = await fixture(t, { foreignThreads: ["thread-desktop"] });
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { bob: { threadId: "thread-desktop", bindingAccountId: "bot-A" } }, messages: [], inflight: {} }));
  f.batches.push([incoming(1, "/compact", "bob")]); f.start();
  await until(() => f.sent.length === 1, "the compact request was not answered");
  assert.equal(f.sent[0].item_list[0].text_item.text, NOT_OWNED);
  f.batches.push([incoming(2, "continue the desktop work", "bob")]);
  await until(() => f.sent.length === 2, "the prompt was not answered");
  assert.equal(f.sent[1].item_list[0].text_item.text, NOT_OWNED);
  assert.equal(f.compacts, 0); assert.equal(f.posts.length, 0, "nothing reaches the thread");
  assert.equal((await f.disk()).threadOwners.some((entry) => entry.threadId === "thread-desktop"), false);
});

test("a chat on a thread shared in an existing thread map cannot decide an approval on it", async (t) => {
  const f = await fixture(t);
  await fs.writeFile(path.join(f.dir, "thread-map.json"), sharedMap({ turnOrigins: [{ threadId: "thread-1", turnId: "turn-1", actorId: "weixin-account:bot-A:user:bob" }] }));
  f.approvals = [{ id: "approval-1", turn_id: "turn-1", tool_name: "fixture-tool" }];
  f.batches.push([incoming(1, "/allow approval-1", "bob")]); f.start();
  await until(() => f.sent.length === 1, "the approval was not answered");
  assert.equal(f.sent[0].item_list[0].text_item.text, NOT_OWNED);
  assert.deepEqual(f.decisions, [], "the decision never reaches the Runtime");
});

test("an unsent admission on a pending-ownership thread is preserved when Runtime thread reads return 503 at startup", async (t) => {
  const f = await fixture(t, { failDetailUntil: Date.now() + 3000 });
  const key = JSON.stringify(["bot-A", "alice", "1"]);
  const request = { prompt: "retained", input_summary: "retained", model: "m", mode: "agent", allow_shell: false, trust_mode: false, auto_approve: false, operation_key: "retained-operation" };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: {
    threadId: "thread-1", bindingAccountId: "bot-A",
    pendingAdmission: {
      accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: key, request,
      operationKey: request.operation_key, threadId: "thread-1", submitted: false, sinceSeq: null,
    },
  } }, messages: [], inflight: {} }));
  f.start();
  await until(() => f.posts.length === 1 || f.sent.some((msg) => msg.item_list[0].text_item.text === NOT_OWNED), "admission neither posted nor dropped", 40000);
  assert.equal(f.sent.some((msg) => msg.item_list[0].text_item.text === NOT_OWNED), false, "must not drop pending admission as unowned");
  assert.equal(f.posts.length, 1, "retained admission posts after ownership confirms");
  assert.equal(f.posts[0].prompt, "retained");
});

const texts = (f) => f.sent.map((msg) => msg.item_list[0].text_item.text);
const queuedNotices = (f) => texts(f).filter((text) => /Queued\. It will run next|Queued behind/.test(text));
const stop = async (child) => { child.kill("SIGKILL"); await new Promise((resolve) => child.once("exit", resolve)); };
const answerTurn = (f, text, status) => { f.event("item.delta", { kind: "agent_message", delta: text }); f.complete(text, status); };
const ownedChat = (extra = {}) => ({
  threadId: "thread-1", bindingAccountId: "bot-A",
  threadBindings: [{ threadId: "thread-1", actorId: "weixin-account:bot-A:user:alice" }], ...extra,
});

test("prompts sent during a turn are queued, survive a restart and redelivery, and run once in order", async (t) => {
  const f = await fixture(t);
  f.batches.push([incoming(1, "first")]);
  const child = f.start();
  await until(() => f.streams.size, "first turn did not start");
  f.batches.push([incoming(2, "second"), incoming(3, "third")]);
  await until(() => queuedNotices(f).length === 2, "queued notices missing");
  assert.match(queuedNotices(f)[0], /It will run next/);
  assert.match(queuedNotices(f)[1], /Queued behind 1 earlier message\./);
  f.batches.push([incoming(4, "/interrupt")]);
  await until(() => texts(f).some((text) => /Interrupt requested for turn-1\n.*Queued messages: 2\./.test(text)), "interrupt did not mention the queue");
  await until(async () => (await f.disk()).messages?.includes(JSON.stringify(["bot-A", "alice", "4"])), "interrupt was not completed");
  assert.equal(f.posts.length, 1);

  await stop(child);
  const disk = await f.disk();
  assert.deepEqual(disk.chats.alice.queuedPrompts.map((entry) => entry.request.prompt), ["second", "third"]);
  const third = JSON.stringify(["bot-A", "alice", "3"]);
  disk.messages = disk.messages.filter((key) => key !== third);
  disk.inflight[third] = "interrupted";
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify(disk));
  f.batches.push([incoming(2, "second"), incoming(3, "third")]);
  f.start();
  await until(async () => f.streams.size && !(await f.disk()).inflight[third], "restart did not settle the redelivery");

  for (const [index, answer] of ["one", "two", "three"].entries()) {
    await until(() => f.posts.length === index + 1 && f.streams.size === 1 && f.turns[0].id === `turn-${index + 1}`, `turn ${index + 1} missing`);
    await until(async () => (await f.disk()).chats.alice.turnDelivery?.turnId === `turn-${index + 1}`, "turn was not recorded");
    answerTurn(f, answer);
    await until(() => texts(f).includes(answer), `${answer} was not delivered`);
  }
  await until(async () => !(await f.disk()).chats.alice.activeTurnId, "last turn did not settle");
  await delay(1200);
  assert.deepEqual(f.posts.map((post) => post.prompt), ["first", "second", "third"]);
  assert.equal(new Set(f.posts.map((post) => post.operation_key)).size, 3);
  assert.equal(queuedNotices(f).length, 2, "each queued prompt gets one notice");
  assert.deepEqual((await f.disk()).chats.alice.queuedPrompts, []);
});

for (const busy of ["another client's turn", "this chat's turn"]) {
  for (const [name, fail] of [
    ["rejected", (res, json) => json(res, { ret: -2 })],
    ["answered with HTTP 500", (res, json) => json(res, {}, 500)],
    ["dropped", (res) => res.destroy()],
  ]) test(`a prompt queued behind ${busy} is kept and runs once when its notice is ${name}`, async (t) => {
    let failed = 0;
    const f = await fixture(t, { send: (res, msg, state, json) => {
      if (/Queued\. It will run next/.test(msg.item_list[0].text_item.text)) { failed++; return fail(res, json); }
      return json(res, { ret: 0, message_id: "x" });
    } });
    const own = busy === "this chat's turn";
    f.batches.push([incoming(1, own ? "first" : "/new")]);
    f.start();
    if (own) await until(() => f.streams.size, "first turn did not start");
    else {
      await until(() => texts(f).includes("Created thread thread-1"), "thread not created");
      f.turns = [{ id: "external-turn", thread_id: "thread-1", status: "in_progress" }];
    }
    f.batches.push([incoming(2, "important prompt")]);
    await until(() => failed === 1, "notice was not attempted");
    await delay(2200);
    f.batches.push([incoming(3, "/status")]);
    await until(() => texts(f).some((text) => text.includes("Queued messages: 1.")), "status does not show the queued prompt");
    assert.equal(f.posts.length, own ? 1 : 0);
    if (own) f.complete("first answer");
    else f.turns[0].status = "completed";
    await until(() => f.posts.at(-1)?.prompt === "important prompt", "the prompt was lost with its notice");
    await delay(1200);
    assert.equal(f.posts.length, own ? 2 : 1);
    assert.equal(failed, 1, "a failed notice must not be resent forever");
  });
}

for (const lookup of [true, false]) test(`a fresh busy 409 keeps the prompt unsubmitted and retries it ${lookup ? "with" : "without"} turn lookup`, async (t) => {
  let busy = true;
  const f = await fixture(t, {
    capabilities: { turn_operation_idempotency: lookup, turn_operation_lookup: lookup },
    admission: (_req, res, turn, state, json) => {
      if (!busy) return json(res, { turn }, 201);
      state.turns = [];
      return json(res, { error: { message: "Thread already has an active command" } }, 409);
    },
    lookup: (res, _state, json) => json(res, { error: { message: "Turn operation acceptance is incomplete; retry lookup" } }, 409),
  });
  f.batches.push([incoming(1, "raced prompt")]);
  const child = f.start();
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  await until(() => f.posts.length >= 2, "busy prompt was not retried");
  await until(async () => {
    const pending = (await f.disk()).chats.alice.pendingAdmission;
    return pending?.blocked === true && pending.submitted === false;
  }, "busy prompt was not returned to the unsubmitted, blocked state");
  await stop(child);
  busy = false;
  const refused = f.posts.length;
  f.start();
  await until(() => f.streams.size, "prompt did not run after the restart");
  assert.equal(f.posts.length, refused + 1);
  assert.ok(f.posts.every((post) => post.prompt === "raced prompt"));
  assert.equal(new Set(f.posts.map((post) => post.operation_key)).size, lookup ? f.posts.length : 1, "a refused key can stay reserved in the Engine");
  await delay(1200);
  assert.equal(f.posts.length, refused + 1, "the prompt ran twice");
  assert.equal(queuedNotices(f).length, 1);
});

test("a blocked admission saved by an earlier version still runs", async (t) => {
  const f = await fixture(t);
  f.turns = [{ id: "external-turn", thread_id: "thread-1", status: "in_progress" }];
  const request = { prompt: "saved prompt", input_summary: "saved prompt", model: "auto", mode: "agent", allow_shell: true, trust_mode: false, auto_approve: false };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: ownedChat({ pendingAdmission: {
    accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: JSON.stringify(["bot-A", "alice", "1"]),
    request, operationKey: null, threadId: "thread-1", submitted: false, sinceSeq: null, blocked: true,
  } }) }, messages: [], inflight: {} }));
  f.start();
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  f.turns[0].status = "completed";
  await until(() => f.streams.size, "saved prompt did not run");
  assert.deepEqual(f.posts, [request]);
});

test("a prompt that arrives while the conversation is being created stays queued", async (t) => {
  let release;
  const f = await fixture(t, { createThread: () => new Promise((resolve) => { release = resolve; }) });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => release, "thread creation missing");
  f.batches.push([incoming(2, "second")]);
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  release();
  await until(() => f.streams.size, "first turn did not start");
  await until(async () => (await f.disk()).chats.alice.turnDelivery, "first turn was not recorded");
  f.complete("one");
  await until(() => f.posts.length === 2, "second prompt was lost");
  assert.equal(f.posts[1].prompt, "second");
});

test("an unconfirmed reply is kept for review and does not stop the queue", async (t) => {
  const f = await fixture(t, { send: (res, msg, _state, json) => msg.item_list[0].text_item.text === "first answer" ? res.destroy() : json(res, { ret: 0, message_id: "x" }) });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => f.streams.size, "first turn did not start");
  f.batches.push([incoming(2, "second")]);
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  answerTurn(f, "first answer");
  await until(async () => (await f.disk()).chats.alice.turnDelivery.turnId === "turn-2", "queued prompt did not run");
  const [kept] = (await f.disk()).chats.alice.retainedReplies;
  assert.equal(kept.turnId, "turn-1");
  assert.deepEqual(kept.outputs.map(({ text, status }) => [text, status]), [["first answer", "uncertain"]]);
  f.batches.push([incoming(3, "/status")]);
  await until(() => texts(f).some((text) => text.includes("unconfirmed API acceptance")), "status hides the retained reply");
  assert.equal(texts(f).filter((text) => text === "first answer").length, 1);
});

test("a prompt behind an unconfirmed request is told it waits for a check", async (t) => {
  const f = await fixture(t, { capabilities: {}, admission: (_req, response) => response.destroy() });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => f.posts.length === 1, "admission request missing");
  await delay(300);
  f.batches.push([incoming(2, "second")]);
  await until(() => texts(f).some((text) => text.includes("an operator may need to check it")), "waiting notice missing");
  f.batches.push([incoming(3, "/status")]);
  await until(() => texts(f).some((text) => text.includes("Queued messages: 1. They are waiting for that request.")), "status hides why the queue waits");
  assert.ok(!texts(f).some((text) => /will run (?:next|in order)/.test(text)));
  assert.deepEqual((await f.disk()).chats.alice.queuedPrompts.map(({ request }) => request.prompt), ["second"]);
  assert.equal(f.posts.length, 1);
});

test("a prompt sent while the first is still being accepted gets the normal queued notice", async (t) => {
  let accept;
  const f = await fixture(t, { capabilities: {}, admission: (_req, response, turn, _state, json) => { accept = () => json(response, { turn }, 201); } });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => accept, "admission request missing");
  f.batches.push([incoming(2, "second"), incoming(3, "/status")]);
  await until(() => texts(f).some((text) => text.includes("Queued messages: 1. They will run in order.")), "status missing");
  assert.equal(queuedNotices(f).length, 1);
  assert.ok(!texts(f).some((text) => /operator/.test(text)));
  accept();
  await until(async () => (await f.disk()).chats.alice.turnDelivery?.turnId === "turn-1", "first turn was not recorded");
});

test("a prompt queued during a submission that gets lost is told once that it waits for a check", async (t) => {
  let drop;
  const f = await fixture(t, { capabilities: {}, admission: (_req, response) => { drop = () => response.destroy(); } });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => drop, "admission request missing");
  f.batches.push([incoming(2, "second")]);
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  drop();
  const corrections = () => texts(f).filter((text) => text.includes("an operator may need to check it")).length;
  await until(corrections, "correction missing");
  f.batches.push([incoming(3, "/status")]);
  await until(() => texts(f).some((text) => text.includes("They are waiting for that request.")), "status missing");
  assert.equal(corrections(), 1);
  assert.equal(queuedNotices(f).length, 1);
  assert.equal(f.posts.length, 1);
});

test("a prompt that releases the queue is also told when the one ahead gets lost", async (t) => {
  let drop;
  const f = await fixture(t, { capabilities: {}, admission: (_req, response) => { drop = () => response.destroy(); } });
  const saved = { accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice" };
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: ownedChat({
    turnDelivery: { ...saved, threadId: "thread-1", turnId: "turn-0", messageKey: "saved-0", nextSeq: 1, responseText: "", terminal: true, status: "completed",
      outputs: [{ key: "result:0", text: "one", status: "accepted", clientId: "a" }, { key: "result:1", text: "two", status: "held", clientId: "b" }] },
    queuedPrompts: [{ ...saved, messageKey: "saved-1", noticed: true, promised: true, request: { prompt: "second" }, threadRequest: {} }],
  }) }, messages: [], inflight: {} }));
  f.batches.push([incoming(3, "third")]);
  f.start();
  await until(() => drop, "queued prompt did not run");
  await until(() => queuedNotices(f).length === 1, "queued notice missing");
  drop();
  const corrections = () => texts(f).filter((text) => text.includes("an operator may need to check it")).length;
  await until(corrections, "correction missing");
  assert.equal(corrections(), 1);
  assert.equal(f.posts.length, 1);
  assert.equal(f.posts[0].prompt, "second");
  assert.deepEqual((await f.disk()).chats.alice.queuedPrompts.map(({ request }) => request.prompt), ["third"]);
});

test("/status reports a request that was accepted while the status was being read", async (t) => {
  let accept;
  let gate;
  let reading = false;
  const f = await fixture(t, {
    capabilities: {},
    admission: (_req, response, turn, _state, json) => { accept = () => json(response, { turn }, 201); },
    health: () => { reading = Boolean(gate); return gate; },
  });
  f.batches.push([incoming(1, "first")]);
  f.start();
  await until(() => accept, "admission request missing");
  let release;
  gate = new Promise((resolve) => { release = resolve; });
  f.batches.push([incoming(2, "/status")]);
  await until(() => reading, "status did not read the runtime");
  accept();
  await until(async () => (await f.disk()).chats.alice.activeTurnId === "turn-1", "first turn was not recorded");
  release();
  await until(() => texts(f).some((text) => text.includes("accepted_turn=turn-1")), "status missing");
  assert.ok(!texts(f).some((text) => /cannot confirm|Turn admission is pending/.test(text)));
});

test("a full queue says the new prompt was not added", async (t) => {
  const f = await fixture(t);
  f.turns = [{ id: "external-turn", thread_id: "thread-1", status: "in_progress" }];
  const saved = (id) => ({ accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: `saved-${id}`, noticed: true, request: { prompt: `saved ${id}` } });
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({ chats: { alice: ownedChat({
    pendingAdmission: { ...saved(0), operationKey: null, threadId: "thread-1", submitted: false, sinceSeq: null, blocked: true },
    queuedPrompts: Array.from({ length: 100 }, (_, index) => saved(index + 1)),
  }) }, messages: [], inflight: {} }));
  f.batches.push([incoming(1, "one too many")]);
  f.start();
  await until(() => texts(f).some((text) => text.includes("was not added and will not run")), "full queue was not reported");
  const { queuedPrompts } = (await f.disk()).chats.alice;
  assert.equal(queuedPrompts.length, 100);
  assert.equal(queuedPrompts.at(-1).request.prompt, "saved 100");
});

test("compact without a conversation says so and creates none", async (t) => {
  const f = await fixture(t);
  f.batches.push([incoming(1, "/compact")]);
  f.start();
  await until(() => f.sent.length === 1, "compact was not answered");
  assert.match(texts(f)[0], /No conversation to compact yet/);
  assert.equal(f.threadCreates, 0);
  assert.equal(f.compacts, 0);
});

for (const source of ["event", "snapshot"]) test(`a failed turn found by its ${source} includes the partial text and error`, async (t) => {
  const f = await fixture(t);
  f.batches.push([incoming(1, "work")]);
  const child = f.start();
  await until(() => f.streams.size, "stream missing");
  if (source === "snapshot") await stop(child);
  f.turns[0].error = "provider unavailable";
  answerTurn(f, "partial answer", "failed");
  if (source === "snapshot") f.start();
  await until(() => texts(f).includes("partial answer\n\nTurn failed.\nprovider unavailable"), "error detail missing");
});

test("submitted admission whose lookup misses before an early 409 busy check recovers its own turn on re-lookup", async (t) => {
  let lookups = 0;
  const f = await fixture(t, {
    lookup: (res, state, json) => {
      lookups += 1;
      if (lookups === 1) return json(res, { error: "not found" }, 404);
      return json(res, state.turns[0], 200);
    },
    admission: (_req, res, _turn, state, json) => {
      state.turns = [{ id: "turn-1", thread_id: "thread-1", status: "in_progress" }];
      return json(res, { error: { message: "Thread already has an active turn" } }, 409);
    },
  });
  const key = JSON.stringify(["bot-A", "alice", "1"]);
  const request = {
    prompt: "in flight prompt", input_summary: "in flight prompt", model: "auto", mode: "agent",
    allow_shell: true, trust_mode: false, auto_approve: false, operation_key: "in-flight-op",
  };
  f.turns = [{ id: "turn-1", thread_id: "thread-1", status: "in_progress" }];
  await fs.writeFile(path.join(f.dir, "thread-map.json"), JSON.stringify({
    chats: {
      alice: {
        threadId: "thread-1", bindingAccountId: "bot-A",
        threadBindings: [{ threadId: "thread-1", actorId: "weixin-account:bot-A:user:alice" }],
        pendingAdmission: {
          accountId: "bot-A", actorId: "weixin-account:bot-A:user:alice", messageKey: key, request,
          operationKey: request.operation_key, threadId: "thread-1", submitted: true, sinceSeq: 0,
        },
      },
    },
    messages: [], inflight: {},
  }));
  f.start();
  await until(() => f.streams.size > 0 && lookups === 2 && f.posts.length === 1, "re-looked-up turn stream missing");
  f.event("item.delta", { kind: "agent_message", delta: "replayed answer" });
  f.complete("replayed answer");
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "replayed answer"), "replayed answer not delivered");
  assert.equal(f.sent.some((msg) => msg.item_list[0].text_item.text.includes("Queued")), false);
});

test("interrupt does not resurrect cleared activeTurnId and compact refuses while a turn is active", async (t) => {
  let releaseInterrupt;
  const interruptStarted = new Promise((resolve) => {
    releaseInterrupt = resolve;
  });
  let finishInterrupt;
  const f = await fixture(t, {
    interrupt: async (_req, res, _state, json) => {
      releaseInterrupt();
      await new Promise((resolve) => { finishInterrupt = resolve; });
      return json(res, { ok: true });
    },
  });
  f.batches.push([incoming(1, "run task")]);
  f.start();
  await until(() => f.streams.size, "stream missing");

  f.batches.push([incoming(2, "/compact")]);
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text.includes("still has a pending turn")), "compact was not refused during active turn");
  assert.equal(f.compacts, 0);

  f.batches.push([incoming(3, "/interrupt")]);
  await interruptStarted;

  f.event("item.delta", { kind: "agent_message", delta: "done" });
  f.complete("done");
  await until(async () => (await f.disk()).chats?.alice?.activeTurnId === null, "turn did not settle");

  finishInterrupt();
  await until(() => f.sent.some((msg) => msg.item_list[0].text_item.text === "Interrupt requested for turn-1"), "interrupt reply missing");
  assert.equal((await f.disk()).chats.alice.activeTurnId, null, "interrupt must not resurrect cleared activeTurnId");
});
