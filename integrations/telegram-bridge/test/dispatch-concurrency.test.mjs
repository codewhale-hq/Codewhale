import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import * as bridgeCore from "../../bridge-core/src/lib.mjs";
import * as telegramLib from "../src/lib.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));

async function readBridgeSource() {
  return fs.readFile(path.join(__dirname, "../src/index.mjs"), "utf8");
}

function extractFunction(source, name) {
  const asyncMarker = `async function ${name}`;
  const marker = source.includes(asyncMarker) ? asyncMarker : `function ${name}`;
  const start = source.indexOf(marker);
  assert.notEqual(start, -1, `${name} should exist`);

  let depth = 0;
  let opened = false;
  const bodyStart = source.indexOf("{", source.indexOf(")", start));
  for (let index = bodyStart; index < source.length; index += 1) {
    const char = source[index];
    if (char === "{") {
      depth += 1;
      opened = true;
    } else if (char === "}") {
      depth -= 1;
      if (opened && depth === 0) {
        return source.slice(start, index + 1);
      }
    }
  }
  assert.fail(`${name} body should close`);
}

test("prompt command persists admission before starting background recovery", async () => {
  const source = await readBridgeSource();
  const handleCommand = extractFunction(source, "handleCommand");
  const promptCase = handleCommand.slice(handleCommand.indexOf('case "prompt":'));

  assert.match(source, /const activeTurnTasks = new Map\(\);/);
  assert.match(promptCase, /await startPromptTurn\(chatId, action\.prompt, identity\);/);
  assert.doesNotMatch(promptCase, /await\s+runPrompt\(/);

  const starter = extractFunction(source, "startPromptTurn");
  assert.ok(
    starter.indexOf("await threadStore.recordMessage") < starter.lastIndexOf("startTrackedTurnStream(chatId)"),
    "prompt and inbound receipt must be durable before admission starts"
  );
});

test("stale callback acknowledgements cannot skip modal actions", async () => {
  const source = await readBridgeSource();
  const callbackHandler = extractFunction(source, "handleCallbackQuery");

  assert.doesNotMatch(callbackHandler, /await\s+answerCallback\(query\.id,\s*"Working\.\.\."\)/);
  assert.match(callbackHandler, /answerCallback\(query\.id,\s*"Working\.\.\."\)\.catch/);
  assert.match(callbackHandler, /await handleModalAction\(identity\.chatId, action, query, identity\);/);
});

test("polling persists offsets only after successful update handling", async () => {
  const source = await readBridgeSource();
  const startup = source.slice(
    source.indexOf("const threadStore = await ThreadStore.open"),
    source.indexOf("function requestStop")
  );
  const pollTelegram = extractFunction(source, "pollTelegram");
  const markUpdateHandled = extractFunction(source, "markUpdateHandled");

  assert.match(
    startup,
    /let updateOffset = threadStore\.getCursor\(\s*"telegram\.update_offset",\s*Number\(process\.env\.TELEGRAM_UPDATE_OFFSET \|\| 0\)\s*\);/
  );
  assert.doesNotMatch(pollTelegram, /updateOffset = Math\.max\(updateOffset, update\.update_id \+ 1\)/);
  assert.match(pollTelegram, /await handleIncomingUpdate\(update\);\s*await markUpdateHandled\(update\);/);
  assert.match(
    pollTelegram,
    /catch \(error\) {\s*console\.error\("failed to handle incoming Telegram update", error\);\s*if \(isPermanentTelegramError\(error\)\) {\s*await markUpdateHandled\(update\);\s*continue;\s*}\s*await delay\(telegramRetryDelayMs\(error\)\);\s*break;\s*}/
  );
  assert.match(markUpdateHandled, /const nextOffset = Math\.max\(updateOffset, Number\(update\.update_id\) \+ 1\);/);
  assert.match(markUpdateHandled, /await threadStore\.setCursor\("telegram\.update_offset", updateOffset\);/);
});

test("polling conflicts use bounded escalation instead of a flat retry loop", async () => {
  const source = await readBridgeSource();
  const pollTelegram = extractFunction(source, "pollTelegram");

  assert.match(source, /telegramPollingConflictDelayMs/);
  assert.match(pollTelegram, /let pollingConflictAttempts = 0;/);
  assert.match(pollTelegram, /telegramPollingConflictDelayMs\(pollingConflictAttempts\)/);
  assert.match(pollTelegram, /pollingConflictAttempts \+= 1;/);
  assert.match(pollTelegram, /throw new Error\(/);
  assert.doesNotMatch(pollTelegram, /Retrying in 10s/);
  assert.doesNotMatch(pollTelegram, /await delay\(10000\)/);
});

test("callback replay is ignored before modal dispatch", async () => {
  const source = await readBridgeSource();
  const incomingHandler = extractFunction(source, "handleIncomingUpdate");
  const replayHelper = extractFunction(source, "isReplayCallbackUpdate");
  const storedAction = extractFunction(source, "handleStoredAction");
  const resumeCase = storedAction.slice(storedAction.indexOf('if (stored.kind === "resume")'));

  assert.match(incomingHandler, /if \(await isReplayCallbackUpdate\(update\)\) return;\s*await handleCallbackQuery\(update\.callback_query\);/);
  assert.match(replayHelper, /if \(update\.update_id == null\) return false;/);
  assert.match(replayHelper, /return threadStore\.recordMessage\(`callback:\$\{update\.update_id\}`\);/);
  assert.ok(
    resumeCase.indexOf("await threadStore.takeAction(action.token, owner);") <
      resumeCase.indexOf("await resumeThread(chatId, stored.threadId, identity);"),
    "resume callback actions should be consumed before dispatch"
  );
});

test("reattached streams are detached and shutdown preserves active turn state", async () => {
  const source = await readBridgeSource();
  const reattach = extractFunction(source, "reattachActiveTurns");
  const runPrompt = extractFunction(source, "runPrompt");

  assert.match(reattach, /startTrackedTurnStream\(chatId\);/);
  assert.doesNotMatch(reattach, /await\s+streamTurnEvents\(/);
  assert.match(source, /async function clearActiveTurn\(chatId\)/);
  assert.match(runPrompt, /if \(state\.turnTerminal \|\| await streamTurnEvents/);
  assert.match(runPrompt, /await clearActiveTurn\(chatId\);/);

  const trackedStream = extractFunction(source, "startTrackedTurnStream");
  assert.doesNotMatch(trackedStream, /clearActiveTurn/);
  assert.match(trackedStream, /while \(!stopping && !controller\.signal\.aborted\)/);
});

test("turn update sends retry without ending the stream", async () => {
  const source = await readBridgeSource();
  const streamTurnEvents = extractFunction(source, "streamTurnEvents");
  const sendTurnText = extractFunction(source, "sendTurnText");
  const telegramApi = extractFunction(source, "telegramApi");

  assert.doesNotMatch(streamTurnEvents, /await\s+sendText\(/);
  assert.match(streamTurnEvents, /await\s+sendTurnText\(/);
  assert.match(sendTurnText, /catch \(error\) {\s*console\.error\("failed to send Telegram turn update"/);
  assert.match(telegramApi, /method === "sendMessage" \? telegramSendRetryDelayMs\(error, attempt\) : null/);
});

test("turn streams keep Telegram typing visible and pause while waiting for approval", async () => {
  const source = await readBridgeSource();
  const streamTurnEvents = extractFunction(source, "streamTurnEvents");
  const sendTypingAction = extractFunction(source, "sendTypingAction");
  const telegramApiOnce = extractFunction(source, "telegramApiOnce");

  assert.match(source, /const TYPING_INTERVAL_MS = 2000;/);
  assert.match(source, /const TYPING_TIMEOUT_MS = 1500;/);
  assert.match(streamTurnEvents, /let typingPaused = false;/);
  assert.match(streamTurnEvents, /let typingInFlight = false;/);
  assert.match(streamTurnEvents, /const typingTimer = setInterval\(\(\) => {\s*void tickTyping\(\);/);
  assert.match(streamTurnEvents, /void tickTyping\(\);/);
  assert.match(streamTurnEvents, /const stopTypingEvent =/);
  assert.match(streamTurnEvents, /if \(typingPaused && !\["approval\.required", "user_input\.required"\]\.includes\(record\.event\) && !stopTypingEvent\)/);
  assert.match(streamTurnEvents, /typingPaused = true;/);
  assert.match(streamTurnEvents, /clearInterval\(typingTimer\);/);
  assert.match(sendTypingAction, /telegramApi\(\s*"sendChatAction"/);
  assert.match(sendTypingAction, /action: "typing"/);
  assert.match(sendTypingAction, /setTimeout\(\(\) => controller\.abort\(\), TYPING_TIMEOUT_MS\)/);
  assert.match(telegramApiOnce, /signal: options\.signal/);
});

test("turn streams debounce last-seq writes and flush before exit", async () => {
  const source = await readBridgeSource();
  const streamTurnEvents = extractFunction(source, "streamTurnEvents");
  const flushLastSeq = extractFunction(source, "flushLastSeq");
  const streamWithoutFlushHelper = streamTurnEvents.replace(flushLastSeq, "");
  const cursorWrite = /await threadStore\.patchChat\(chatId, \{ lastSeq: latestSeq, responseText\b/;

  assert.match(source, /const LAST_SEQ_FLUSH_INTERVAL_MS = 2000;/);
  assert.doesNotMatch(streamWithoutFlushHelper, cursorWrite);
  assert.match(streamTurnEvents, /await flushLastSeq\(false\);/);
  assert.match(streamTurnEvents, /await flushLastSeq\(true\);/);
  assert.match(flushLastSeq, /if \(latestSeq <= flushedSeq\) return;/);
  assert.match(flushLastSeq, /Date\.now\(\) - lastSeqFlushAt < LAST_SEQ_FLUSH_INTERVAL_MS/);
  assert.match(flushLastSeq, cursorWrite);
  assert.match(flushLastSeq, /flushedSeq = latestSeq;/);
});

test("Telegram sends MarkdownV2 with plain-text fallback on parse errors", async () => {
  const source = await readBridgeSource();
  const sendText = extractFunction(source, "sendText");

  assert.match(sendText, /telegramMessageBody\(chunk, \{ markdown: true, maxChars: config\.maxReplyChars \}\)/);
  assert.match(sendText, /isTelegramMarkdownParseError\(error\)/);
  assert.match(sendText, /telegramMessageBody\(chunk, \{ markdown: false, maxChars: config\.maxReplyChars \}\)/);
  assert.match(sendText, /await telegramApi\("sendMessage", fallbackBody\);/);
});

function deferred() {
  let resolve;
  const promise = new Promise((done) => { resolve = done; });
  return { promise, resolve };
}

async function interruptFixture(activeTurnId = "turn-1") {
  const chatId = "123";
  const threadId = "thread-1";
  const botAccountId = "fixture-bot";
  const runtimeUrl = "http://runtime.test";
  const threadRoute = `/v1/threads/${threadId}`;
  const identity = { chatId, chatType: "private", userId: chatId, isBot: false, messageKey: "follow-up" };
  const store = new bridgeCore.ThreadStore(null, { messageLimit: 500 });
  store.writeSnapshot = async () => {};
  await store.recordThreadOwner(chatId, threadId);
  await store.setChat(chatId, {
    threadId, activeTurnId, lastSeq: 2, authorizedIdentity: identity,
    updatedAt: "2000-01-01T00:00:00.000Z"
  });
  await store.recordTurnOrigin(chatId, threadId, "turn-1", `telegram-user:${identity.userId}`);

  const posted = deferred();
  const reply = deferred();
  let interrupted = false;
  const prompts = [];
  const scheduled = [];
  const sent = [];
  const env = {
    ...bridgeCore,
    ...telegramLib,
    createHash,
    threadStore: store,
    botAccountId,
    runtimeCapabilities: {},
    activeTurnTasks: new Map(),
    chatNoticeChains: new Map(),
    stopping: false,
    TYPING_INTERVAL_MS: 2000,
    LAST_SEQ_FLUSH_INTERVAL_MS: 2000,
    TELEGRAM_SYSTEM_PROMPT: "fixture prompt",
    config: { runtimeUrl, allowlist: [chatId], maxReplyChars: 3500, turnTimeoutMs: 5000, model: "auto" },
    authHeaders: () => ({}),
    runtimeJson: async (route, { method = "GET", body } = {}) => {
      switch (`${method} ${route}`) {
        case `GET ${threadRoute}`:
          return {
            latest_seq: interrupted ? 3 : 2,
            turns: [{ id: "turn-1", status: interrupted ? "interrupted" : "in_progress" }]
          };
        case `POST ${threadRoute}/turns/turn-1/interrupt`:
          interrupted = true;
          posted.resolve();
          await reply.promise;
          return {};
        case `POST ${threadRoute}/turns`:
          prompts.push(body.prompt);
          return { turn: { id: "turn-2", thread_id: threadId } };
        default:
          assert.fail(`Unexpected Runtime request: ${method} ${route}`);
      }
    },
    fetch: async (url) => {
      const cursor = Number(new URL(url).searchParams.get("since_seq"));
      assert.equal(url, `${runtimeUrl}${threadRoute}/events?since_seq=${cursor}`);
      assert.ok(interrupted);
      assert.ok(cursor === 2 || cursor === 3, `Unexpected SSE cursor: ${cursor}`);
      const event = cursor === 2
        ? { seq: 3, turn_id: "turn-1", event: "turn.lifecycle", payload: { status: "interrupted" } }
        : { seq: 4, turn_id: "turn-2", event: "turn.completed" };
      return new Response(`data: ${JSON.stringify({ thread_id: threadId, ...event })}\n\n`);
    },
    sendText: async (id, text, options) => { sent.push({ id, text, options }); },
    sendTypingAction: async () => {},
    startTrackedTurnStream: (id) => { scheduled.push(id); }
  };
  const source = await readBridgeSource();
  const functions = [
    "handleCommand", "interruptActiveTurn", "startPromptTurn", "turnActor", "runPrompt",
    "recoveryAllowed", "supportsAdmissionRecovery", "releaseUnownedRecovery", "clearActiveTurn",
    "streamTurnEvents", "sendTurnText", "retainTurnReply"
  ].map((name) => extractFunction(source, name)).join("\n");
  const { handleCommand, runPrompt } = new Function(...Object.keys(env),
    `${functions}\nreturn { handleCommand, runPrompt };`)(...Object.values(env));

  const command = (text) => handleCommand(chatId, telegramLib.parseCommand(text), identity);
  async function interruptWhile(beforeReply = async () => {}) {
    const interrupt = command("/interrupt");
    try {
      await Promise.race([
        posted.promise,
        interrupt.then(() => assert.fail("interrupt returned before posting to the Runtime"))
      ]);
      await beforeReply();
    } finally {
      reply.resolve();
      await interrupt;
    }
    assert.deepEqual(sent.at(-1), {
      id: chatId, text: "Interrupt requested for turn-1", options: { replyMarkup: telegramLib.controlKeyboard() }
    });
  }
  return { chatId, store, command, interruptWhile, runPrompt, prompts, scheduled, sent };
}

test("a late interrupt response does not resurrect a delivered turn or block the next prompt", async () => {
  const { chatId, store, command, interruptWhile, runPrompt, prompts, scheduled, sent } = await interruptFixture();
  let cleared;
  await interruptWhile(async () => {
    assert.equal(await runPrompt(chatId), true);
    cleared = await store.getChat(chatId);
    assert.equal(cleared.activeTurnId, null);
    assert.equal(cleared.lastSeq, 3);
  });
  assert.deepEqual(await store.getChat(chatId), cleared);

  await command("another prompt");
  assert.deepEqual(scheduled, [chatId]);
  assert.equal(await runPrompt(chatId), true);
  assert.deepEqual(prompts, ["another prompt"]);
  const current = await store.getChat(chatId);
  assert.equal(current.activeTurnId, null);
  assert.equal(current.lastSeq, 4);
  assert.deepEqual(sent.map(({ text }) => text), [
    "Turn interrupted.", "Interrupt requested for turn-1", "Started turn turn-2", "Turn completed."
  ]);
});

for (const [label, threadId] of [["a newer turn on the same thread", "thread-1"], ["a switched thread", "thread-2"]]) {
  test(`a late interrupt response leaves ${label} intact`, async () => {
    const { chatId, store, interruptWhile } = await interruptFixture();
    const replacement = { threadId, activeTurnId: "turn-2", lastSeq: 4, updatedAt: "2000-01-02T00:00:00.000Z" };
    await interruptWhile(() => store.setChat(chatId, replacement));
    assert.deepEqual(await store.getChat(chatId), replacement);
  });
}

test("interrupt acknowledges an unwatched Runtime turn without starting to track it", async () => {
  const { chatId, store, interruptWhile } = await interruptFixture(null);
  const before = await store.getChat(chatId);
  await interruptWhile();
  assert.deepEqual(await store.getChat(chatId), before);
});

test("interrupt leaves the active turn and cursor intact when the turn is still tracked", async () => {
  const { chatId, store, interruptWhile } = await interruptFixture();
  const before = await store.getChat(chatId);
  await interruptWhile();
  assert.deepEqual(await store.getChat(chatId), before);
});

async function telegramUnitFixture(t, { runtimeJson, fetchImpl, sendTextImpl, capabilities = { turn_operation_idempotency: true, turn_operation_lookup: true } } = {}) {
  const dir = await fs.mkdtemp(path.join(os.tmpdir(), "telegram-unit-"));
  t.after(() => fs.rm(dir, { recursive: true, force: true }));
  const store = await bridgeCore.ThreadStore.open(path.join(dir, "thread-map.json"), { messageLimit: 500, actions: true });
  const chatId = "chat-1";
  const botAccountId = "bot-1";
  const runtimeUrl = "http://127.0.0.1:7878";
  const identity = { chatId, chatType: "private", userId: "user-1", username: "@alice", isBot: false };
  const sent = [];
  const env = {
    ...bridgeCore,
    ...telegramLib,
    createHash,
    threadStore: store,
    botAccountId,
    runtimeCapabilities: capabilities,
    activeTurnTasks: new Map(),
    chatNoticeChains: new Map(),
    stopping: false,
    TYPING_INTERVAL_MS: 2000,
    LAST_SEQ_FLUSH_INTERVAL_MS: 2000,
    TELEGRAM_SYSTEM_PROMPT: "fixture prompt",
    config: { runtimeUrl, allowlist: [chatId], maxReplyChars: 3500, turnTimeoutMs: 5000, model: "auto" },
    authHeaders: () => ({}),
    runtimeJson: runtimeJson || (async (route, { method = "GET" } = {}) => assert.fail(`Unexpected Runtime request: ${method} ${route}`)),
    fetch: fetchImpl || (async (url) => assert.fail(`Unexpected fetch: ${url}`)),
    sendText: sendTextImpl || (async (id, text, options) => { sent.push({ id, text, options }); }),
    sendTypingAction: async () => {},
    startTrackedTurnStream: () => {}
  };
  const source = await readBridgeSource();
  const functions = [
    "serializeBusyNoticeMutation", "rejectBusyAdmission", "runPrompt", "compactThread", "ensureThread", "resumeThread", "turnActor", "recoveryAllowed",
    "supportsAdmissionRecovery", "releaseUnownedRecovery", "clearActiveTurn",
    "streamTurnEvents", "sendTurnText", "retainTurnReply", "sendStatus"
  ].map((name) => extractFunction(source, name)).join("\n");
  const api = new Function(...Object.keys(env),
    `${functions}\nreturn { runPrompt, compactThread, ensureThread, resumeThread, streamTurnEvents, sendStatus };`)(...Object.values(env));
  return { chatId, botAccountId, runtimeUrl, identity, store, sent, ...api };
}

test("non-completed turns preserve partial text and lifecycle errors on normal delivery", async (t) => {
  const cases = [
    {
      name: "failed lifecycle with partial text and error",
      events: [
        { seq: 1, turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "partial answer" } },
        { seq: 2, turn_id: "turn-1", event: "turn.lifecycle", payload: { status: "failed", error: "provider timeout" } }
      ],
      expected: "Turn failed.\nprovider timeout\n\npartial answer"
    },
    {
      name: "canceled lifecycle with partial text",
      events: [
        { seq: 1, turn_id: "turn-1", event: "item.delta", payload: { kind: "agent_message", delta: "halfway output" } },
        { seq: 2, turn_id: "turn-1", event: "turn.lifecycle", payload: { status: "canceled" } }
      ],
      expected: "Turn canceled.\n\nhalfway output"
    }
  ];
  for (const tc of cases) {
    const f = await telegramUnitFixture(t, {
      fetchImpl: async () => new Response(
        tc.events.map((e) => `data: ${JSON.stringify({ thread_id: "thread-1", ...e })}\n\n`).join("")
      )
    });
    await f.store.recordThreadOwner(f.chatId, "thread-1");
    await f.store.setChat(f.chatId, {
      threadId: "thread-1", activeTurnId: "turn-1", activeIdentity: f.identity,
      activeBotAccountId: f.botAccountId, activeRuntimeUrl: f.runtimeUrl, lastSeq: 0
    });
    assert.equal(await f.runPrompt(f.chatId), true, tc.name);
    assert.equal(f.sent.at(-1)?.text, tc.expected, tc.name);
  }
});

test("fresh 409 busy rejection clears pendingAdmission while recovery retry re-checks turn-operations", async (t) => {
  const fresh = await telegramUnitFixture(t, {
    runtimeJson: async (route, { method = "GET" } = {}) => {
      if (method === "GET" && route === "/v1/threads/thread-1") return { latest_seq: 0, turns: [] };
      if (method === "POST" && route === "/v1/threads/thread-1/turns") {
        const err = new Error("Runtime API request failed (409): Thread already has an active turn");
        err.status = 409;
        throw err;
      }
      assert.fail(`Unexpected request: ${method} ${route}`);
    }
  });
  await fresh.store.recordThreadOwner(fresh.chatId, "thread-1");
  await fresh.store.setChat(fresh.chatId, {
    threadId: "thread-1",
    pendingAdmission: {
      botAccountId: fresh.botAccountId, runtimeUrl: fresh.runtimeUrl, actorId: "telegram-user:user-1",
      identity: fresh.identity, messageKey: "m-1", operationKey: "op-1", threadId: "thread-1",
      submitted: false, sinceSeq: null, request: { prompt: "hello", operation_key: "op-1" }
    }
  });
  assert.equal(await fresh.runPrompt(fresh.chatId), true);
  assert.equal((await fresh.store.getChat(fresh.chatId)).pendingAdmission, null);
  assert.equal((await fresh.store.getChat(fresh.chatId)).pendingBusyNotices, null);
  assert.match(fresh.sent.at(-1)?.text || "", /Thread already has an active turn/);

  let failCount = 2;
  let releasedBeforeSend = false;
  let taskReleased = false;
  const retainedSent = [];
  const otherIdentity = { chatId: "chat-1", chatType: "private", userId: "user-2", username: "@bob", isBot: false };
  const failedNotice = await telegramUnitFixture(t, {
    runtimeJson: async (route, { method = "GET" } = {}) => {
      if (method === "GET" && (route === "/v1/threads/thread-1" || route === "/v1/threads/thread-2")) return { latest_seq: 0, turns: [] };
      if (method === "POST" && route === "/v1/threads") return { id: "thread-2" };
      if (method === "POST" && route === "/v1/threads/thread-1/turns") {
        const err = new Error("Runtime API request failed (409): Thread already has an active turn");
        err.status = 409;
        throw err;
      }
      if (method === "POST" && route === "/v1/threads/thread-1/compact") return { turn: { id: "turn-compact" } };
      if (route === "/health") return { status: "ok" };
      if (route === "/v1/runtime/info") return { version: "0.1", bind_host: "127.0.0.1", port: 7878, auth_required: false };
      if (route === "/v1/workspace/status") return { workspace: "/tmp", git_repo: false, staged: 0, unstaged: 0, untracked: 0 };
      assert.fail(`Unexpected request: ${method} ${route}`);
    },
    sendTextImpl: async (id, text, options) => {
      if (failCount > 0) {
        if (failCount === 2) releasedBeforeSend = taskReleased;
        failCount -= 1;
        throw new Error("Telegram API request failed (503)");
      }
      retainedSent.push({ id, text, options });
    }
  });
  await failedNotice.store.recordThreadOwner(failedNotice.chatId, "thread-1");
  await failedNotice.store.setChat(failedNotice.chatId, {
    threadId: "thread-1",
    pendingAdmission: {
      botAccountId: failedNotice.botAccountId, runtimeUrl: failedNotice.runtimeUrl, actorId: "telegram-user:user-1",
      identity: failedNotice.identity, messageKey: "m-503-a", operationKey: "op-503-a", threadId: "thread-1",
      submitted: false, sinceSeq: null, request: { prompt: "hello", operation_key: "op-503-a" }
    }
  });
  assert.equal(await failedNotice.runPrompt(failedNotice.chatId, { releaseTask: () => { taskReleased = true; } }), true);
  assert.equal(releasedBeforeSend, true);
  await failedNotice.store.patchChat(failedNotice.chatId, {
    pendingAdmission: {
      botAccountId: failedNotice.botAccountId, runtimeUrl: failedNotice.runtimeUrl, actorId: "telegram-user:user-2",
      identity: otherIdentity, messageKey: "m-503-b", operationKey: "op-503-b", threadId: "thread-1",
      submitted: false, sinceSeq: null, request: { prompt: "hello 2", operation_key: "op-503-b" }
    }
  });
  assert.equal(await failedNotice.runPrompt(failedNotice.chatId), true);
  assert.equal((await failedNotice.store.getChat(failedNotice.chatId)).pendingAdmission, null);
  assert.equal((await failedNotice.store.getChat(failedNotice.chatId)).pendingReply ?? null, null);
  assert.equal((await failedNotice.store.getChat(failedNotice.chatId)).pendingBusyNotices.length, 2);
  await failedNotice.compactThread(failedNotice.chatId);
  assert.equal(retainedSent.at(-1)?.text, "Compaction started: turn-compact");
  await failedNotice.ensureThread(failedNotice.chatId, { forceNew: true });
  await failedNotice.resumeThread(failedNotice.chatId, "thread-1", failedNotice.identity);
  assert.equal((await failedNotice.store.getChat(failedNotice.chatId)).pendingBusyNotices.length, 2);
  await failedNotice.sendStatus(failedNotice.chatId, failedNotice.identity);
  assert.deepEqual((await failedNotice.store.getChat(failedNotice.chatId)).pendingBusyNotices.map((n) => n.actorId), ["telegram-user:user-2"]);
  assert.ok(retainedSent.some(({ text }) => /Retained notice[\s\S]*Thread already has an active turn/.test(text)));
  await failedNotice.sendStatus(failedNotice.chatId, otherIdentity);
  assert.equal((await failedNotice.store.getChat(failedNotice.chatId)).pendingBusyNotices, null);

  let lookups = 0;
  const recovery = await telegramUnitFixture(t, {
    runtimeJson: async (route, { method = "GET" } = {}) => {
      if (method === "GET" && route === "/v1/threads/thread-1/turn-operations/op-2") {
        lookups += 1;
        if (lookups === 1) {
          const err = new Error("not found");
          err.status = 404;
          throw err;
        }
        return { id: "turn-own", thread_id: "thread-1", status: "in_progress" };
      }
      if (method === "GET" && route === "/v1/threads/thread-1") return { latest_seq: 0, turns: [] };
      if (method === "POST" && route === "/v1/threads/thread-1/turns") {
        const err = new Error("Runtime API request failed (409): Thread already has an active turn");
        err.status = 409;
        throw err;
      }
      assert.fail(`Unexpected request: ${method} ${route}`);
    },
    fetchImpl: async () => new Response(
      `data: ${JSON.stringify({ thread_id: "thread-1", turn_id: "turn-own", seq: 1, event: "turn.completed", payload: { turn: { id: "turn-own", status: "completed" } } })}\n\n`
    )
  });
  await recovery.store.recordThreadOwner(recovery.chatId, "thread-1");
  await recovery.store.setChat(recovery.chatId, {
    threadId: "thread-1",
    pendingAdmission: {
      botAccountId: recovery.botAccountId, runtimeUrl: recovery.runtimeUrl, actorId: "telegram-user:user-1",
      identity: recovery.identity, messageKey: "m-2", operationKey: "op-2", threadId: "thread-1",
      submitted: true, sinceSeq: 0, request: { prompt: "hello", operation_key: "op-2" }
    }
  });
  assert.equal(await recovery.runPrompt(recovery.chatId), true);
  assert.equal(lookups, 2);
  assert.equal((await recovery.store.getChat(recovery.chatId)).pendingAdmission, null);
  assert.deepEqual(recovery.sent.map(({ text }) => text), ["Started turn turn-own", "Turn completed."]);
});

test("compactThread refuses without creating a thread when no thread is recorded", async (t) => {
  const f = await telegramUnitFixture(t);
  await f.compactThread(f.chatId);
  assert.equal(f.sent.at(-1)?.text, "No runtime thread recorded for this chat.");
});

test("sendText skips whitespace-only chunks and never sends empty formatted fallback payloads", async () => {
  const source = await readBridgeSource();
  const sentBodies = [];
  const env = {
    ...bridgeCore,
    ...telegramLib,
    config: { maxReplyChars: 100 },
    telegramApi: async (_method, body) => { sentBodies.push(body); }
  };
  const sendText = new Function(...Object.keys(env), `${extractFunction(source, "sendText")}\nreturn sendText;`)(...Object.values(env));
  const payload = `Turn interrupted.\n\n${"a".repeat(81)}\n\n${"*".repeat(100)}\n\n${"b".repeat(101)}`;
  await sendText("chat-1", payload, { replyMarkup: telegramLib.controlKeyboard() });
  assert.ok(sentBodies.length >= 3);
  for (const body of sentBodies) {
    assert.ok(String(body.text || "").trim().length > 0, `blank chunk sent: ${JSON.stringify(body.text)}`);
    assert.ok(body.text.length <= 100, `chunk exceeded maxReplyChars: ${body.text.length}`);
  }
  assert.deepEqual(sentBodies.at(-1)?.reply_markup, telegramLib.controlKeyboard());
});
