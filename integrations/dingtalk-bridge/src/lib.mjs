import { createHash } from "node:crypto";
import path from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import {
  admitTurn, decideApproval, latestRunningTurn, parseQuestionAnswers, questionText, readThreadEvents, splitAtCodePoint,
  splitMessage, turnOutcomeText, turnTerminalStatus
} from "../../bridge-core/src/lib.mjs";

const digest = (value) => createHash("sha256").update(JSON.stringify(value)).digest("hex");
const list = (value) => new Set(String(value || "").split(/[\s,]+/u).filter(Boolean));
const bool = (value, name) => {
  if (value === undefined || value === "false") return false;
  if (value === "true") return true;
  throw new Error(`${name} must be true or false`);
};
const required = (env, name) => {
  if (!env[name]?.trim()) throw new Error(`${name} is required`);
  return env[name].trim();
};

export function readConfig(env = process.env) {
  const runtime = new URL(required(env, "CODEWHALE_RUNTIME_URL"));
  if (runtime.username || runtime.password || runtime.search || runtime.hash ||
      (runtime.protocol !== "https:" && !(runtime.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(runtime.hostname)))) {
    throw new Error("Runtime URL requires HTTPS or loopback HTTP without credentials, query or fragment");
  }
  const config = {
    clientId: required(env, "DINGTALK_CLIENT_ID"), clientSecret: required(env, "DINGTALK_CLIENT_SECRET"),
    tenants: list(required(env, "DINGTALK_TENANT_ALLOWLIST")), actors: list(required(env, "DINGTALK_ACTOR_ALLOWLIST")),
    conversations: list(env.DINGTALK_CONVERSATION_ALLOWLIST), allowGroups: bool(env.DINGTALK_ALLOW_GROUPS, "DINGTALK_ALLOW_GROUPS"),
    runtimeUrl: runtime.href.replace(/\/$/u, ""), runtimeToken: required(env, "CODEWHALE_RUNTIME_TOKEN"),
    model: env.CODEWHALE_MODEL?.trim() || "auto", workspace: env.CODEWHALE_WORKSPACE?.trim() || null,
    allowShell: bool(env.CODEWHALE_ALLOW_SHELL, "CODEWHALE_ALLOW_SHELL"),
    statePath: path.resolve(env.DINGTALK_STATE_PATH || ".state/dingtalk.json"), runtimeRequestTimeoutMs: 15000
  };
  if (!config.tenants.size || !config.actors.size || (config.allowGroups && !config.conversations.size)) {
    throw new Error("DingTalk requires nonempty tenant and actor allowlists, and an explicit conversation allowlist for groups");
  }
  return config;
}

export function authorized(config, identity) {
  return Boolean(identity && config.tenants.has(identity.botTenant) && config.tenants.has(identity.senderTenant) &&
    config.actors.has(`${identity.senderTenant}:${identity.staffId}`) &&
    (identity.kind === "1" || (identity.kind === "2" && config.allowGroups && config.conversations.has(`${identity.botTenant}:${identity.conversationId}`))));
}

class ReplyRouteExpiredError extends Error {}

function validateReplyRoute(data, now, ExpiryError = Error) {
  const url = new URL(data.sessionWebhook);
  const expiresAt = data.sessionWebhookExpiredTime;
  if (url.protocol !== "https:" || url.hostname !== "oapi.dingtalk.com" || url.port || url.username || url.password || url.hash ||
      url.pathname !== "/robot/sendBySession" || !url.search || !Number.isSafeInteger(expiresAt)) {
    throw new Error("DingTalk reply route is invalid or expired");
  }
  if (expiresAt <= now) throw new ExpiryError("DingTalk reply route is invalid or expired");
  return { url: url.href, expiresAt };
}

export function replyRoute(data, now = Date.now()) {
  return validateReplyRoute(data, now);
}

export function incoming(config, frame, now = Date.now()) {
  if (typeof frame?.headers?.messageId !== "string" || typeof frame.data !== "string" || frame.data.length > 65536) return null;
  const data = JSON.parse(frame.data);
  const identity = {
    botTenant: data.chatbotCorpId, senderTenant: data.senderCorpId, staffId: data.senderStaffId,
    conversationId: data.conversationId, kind: data.conversationType
  };
  if (Object.values(identity).some((value) => typeof value !== "string" || !value || value.length > 512) || !authorized(config, identity) ||
      (identity.kind === "2" && data.isInAtList !== true) || data.msgtype !== "text" || typeof data.msgId !== "string" || !data.msgId ||
      typeof data.text?.content !== "string" || !data.text.content.trim() || data.text.content.length > 20000) return null;
  const tuple = [config.clientId, identity.botTenant, identity.conversationId, identity.senderTenant, identity.staffId];
  return {
    chatId: digest(tuple), actorId: `dingtalk:${identity.senderTenant}:${identity.staffId}`, identity,
    messageKey: digest([...tuple, data.msgId]), text: data.text.content.trim(), route: replyRoute(data, now)
  };
}

export function createReplySender({ client, fetchImpl = fetch, now = Date.now }) {
  return async (route, content) => {
    const data = { sessionWebhook: route.url, sessionWebhookExpiredTime: route.expiresAt };
    validateReplyRoute(data, now(), ReplyRouteExpiredError);
    const token = await client.getAccessToken();
    const { url } = validateReplyRoute(data, now(), ReplyRouteExpiredError);
    const response = await fetchImpl(url, {
      method: "POST", redirect: "error", signal: AbortSignal.timeout(15000),
      headers: { "content-type": "application/json", "x-acs-dingtalk-access-token": token },
      body: JSON.stringify({ msgtype: "text", text: { content } })
    });
    const result = await response.json();
    if (!response.ok || result?.errcode !== 0) throw new Error("DingTalk delivery was not confirmed");
  };
}

function isOversizedEventError(error) {
  return error?.status === undefined && /Runtime event frame exceeds the size limit/i.test(String(error?.message || ""));
}

export class DingTalkBridge {
  constructor({ config, store, runtimeJson, runtimeFetch, sendReply, now = Date.now, report = () => {}, retryDelayMs = 3000, catchupTimeoutMs = 5000 }) {
    Object.assign(this, { config, store, runtimeJson, runtimeFetch, sendReply, now, report, retryDelayMs, catchupTimeoutMs });
    this.serial = Promise.resolve();
    this.tasks = new Map();
    this.again = new Map();
    this.closed = false;
    this.abort = new AbortController();
    this.capabilities = {};
  }

  mutate(operation) {
    const result = this.serial.then(operation);
    this.serial = result.catch(() => {});
    return result;
  }

  async patchChatAtomic(chatId, patch) {
    const chats = this.store.data?.chats;
    const hadChat = Boolean(chats && Object.prototype.hasOwnProperty.call(chats, chatId));
    const previous = hadChat ? chats[chatId] : undefined;
    try {
      return await this.store.patchChat(chatId, patch);
    } catch (error) {
      if (chats) {
        if (hadChat) chats[chatId] = previous;
        else delete chats[chatId];
      }
      throw error;
    }
  }

  valid(state) {
    return state?.clientId === this.config.clientId && state.runtimeUrl === this.config.runtimeUrl && authorized(this.config, state.identity) &&
      state.actorId === `dingtalk:${state.identity.senderTenant}:${state.identity.staffId}`;
  }

  output(state, id, text) {
    const outbox = state.outbox || [];
    if (outbox.some((entry) => entry.id === id)) return outbox;
    return [...outbox.filter((entry) => entry.status !== "sent").concat(outbox.filter((entry) => entry.status === "sent").slice(-100)),
      { id, chunks: splitMessage(text || "Turn finished without a text response.", 2000), index: 0, status: "pending" }];
  }

  async start() {
    this.capabilities = (await this.runtimeJson("/v1/runtime/info"))?.capabilities || {};
    for (const [chatId] of this.store.listChats()) {
      await this.mutate(async () => {
        const state = await this.store.getChat(chatId);
        if (!this.valid(state)) return;
        let outbox = (state.outbox || []).map((entry) => entry.status === "sending" ? { ...entry, status: "uncertain" } : entry);
        const interrupted = (state.inbox || []).filter((entry) => entry.processing);
        for (const entry of interrupted) outbox = this.output({ outbox }, `${entry.messageKey}:uncertain`, "A previous command may have reached the Engine. Its result is uncertain; it was not repeated. Use /status to inspect the current turn.");
        await this.store.patchChat(chatId, { outbox, inbox: (state.inbox || []).filter((entry) => !entry.processing) });
      });
      this.kick(chatId);
    }
  }

  async accept(frame, acknowledge) {
    let message;
    try { message = incoming(this.config, frame, this.now()); } catch { message = null; }
    if (!message) { acknowledge(); return false; }
    let refreshOnly = false;
    await this.mutate(async () => {
      const state = await this.store.getChat(message.chatId) || {};
      if (state.clientId && !this.valid(state)) throw new Error("DingTalk binding no longer matches current policy");
      const inbox = state.inbox || [];
      const outbox = state.outbox || [];
      const pendingOutbox = outbox.filter((entry) => entry.status !== "sent");
      const seenMessages = Array.isArray(this.store.data?.messages) ? this.store.data.messages : [];
      const isDuplicate = inbox.some((entry) => entry.messageKey === message.messageKey)
        || state.pendingAdmission?.messageKey === message.messageKey
        || seenMessages.includes(message.messageKey);
      const needsRoute = pendingOutbox.some((entry) => entry.status === "pending" || entry.status === "awaiting_route" || entry.status === "sending");
      let routeExpired = false;
      if (state.clientId && needsRoute && message.route) {
        try { replyRoute({ sessionWebhook: state.route?.url, sessionWebhookExpiredTime: state.route?.expiresAt }, this.now()); }
        catch { routeExpired = true; }
      }
      if (isDuplicate) {
        const shouldRefreshRoute = Boolean(
          state.clientId && message.route && (routeExpired || message.route.expiresAt > (state.route?.expiresAt || 0))
        );
        if (shouldRefreshRoute) {
          await this.patchChatAtomic(message.chatId, { route: message.route });
          return;
        }
        await this.store.save();
        return;
      }
      if (inbox.length >= 100 || pendingOutbox.length >= 100) {
        if (routeExpired) {
          await this.patchChatAtomic(message.chatId, { route: message.route });
          refreshOnly = true;
          return;
        }
        throw new Error("DingTalk durable queue is full");
      }
      await this.store.recordMessage(message.messageKey, message.chatId, {
        clientId: this.config.clientId, runtimeUrl: this.config.runtimeUrl, identity: message.identity, actorId: message.actorId,
        route: message.route, inbox: [...inbox, { messageKey: message.messageKey, text: message.text }]
      });
      await this.store.save();
    });
    if (refreshOnly) {
      this.spawn(`output:${message.chatId}`, () => this.flush(message.chatId));
      throw new Error("DingTalk durable queue is full");
    }
    acknowledge();
    this.kick(message.chatId);
    return true;
  }

  spawn(key, operation) {
    if (this.closed) return;
    if (this.tasks.has(key)) { this.again.set(key, operation); return; }
    const task = Promise.resolve().then(operation).catch((error) => this.report(`DingTalk ${key} transport work retained for recovery: ${error?.stack || error?.message || String(error)}`))
      .finally(() => {
        this.tasks.delete(key);
        const next = this.again.get(key);
        this.again.delete(key);
        if (next) this.spawn(key, next);
      });
    this.tasks.set(key, task);
  }

  kick(chatId) {
    this.spawn(`inbox:${chatId}`, () => this.drain(chatId));
    this.spawn(`turn:${chatId}`, () => this.runTurn(chatId));
    this.spawn(`output:${chatId}`, () => this.flush(chatId));
  }

  async enqueue(chatId, id, text) {
    await this.mutate(async () => {
      const state = await this.store.getChat(chatId);
      await this.store.patchChat(chatId, { outbox: this.output(state, id, text) });
    });
    this.spawn(`output:${chatId}`, () => this.flush(chatId));
  }

  async drain(chatId) {
    for (;;) {
      if (this.closed) return;
      const claimed = await this.mutate(async () => {
        if (this.closed) return null;
        const state = await this.store.getChat(chatId);
        if (!this.valid(state) || !state.inbox?.length) return null;
        const entry = { ...state.inbox[0], processing: true };
        const nextState = await this.store.patchChat(chatId, { inbox: [entry, ...state.inbox.slice(1)] });
        return { entry, state: nextState };
      });
      if (!claimed || this.closed) return;
      const { entry, state } = claimed;
      try {
        await this.handle(chatId, entry, state);
      } catch {
        await this.enqueue(chatId, `${entry.messageKey}:error`, "The request could not be confirmed. It will not be repeated automatically. Use /status to inspect the retained state.");
      }
      await this.mutate(async () => {
        const current = await this.store.getChat(chatId);
        await this.store.patchChat(chatId, { inbox: current.inbox.filter((item) => item.messageKey !== entry.messageKey) });
      });
      this.spawn(`turn:${chatId}`, () => this.runTurn(chatId));
    }
  }

  async handle(chatId, entry, initialState = null) {
    const state = initialState || await this.mutate(() => this.store.getChat(chatId));
    const match = /^\/(\w+)(?:\s+([\s\S]*))?$/u.exec(entry.text);
    const command = match?.[1]?.toLowerCase();
    const argument = match?.[2]?.trim() || "";
    const reply = (text) => this.enqueue(chatId, `${entry.messageKey}:reply`, text);
    if (command === "help") return reply("Send a task, /status, /stop, /allow APPROVAL_ID, /deny APPROVAL_ID, or /answer QUESTION_ID followed by your answers. Group conversations require an @mention. Only the initiating human can act on a turn.");
    if (command === "status") return reply(`Thread: ${state.threadId || "not created"}\nTurn: ${state.active?.turnId || "none"}\nAdmission: ${state.pendingAdmission ? "retained; reconciliation pending" : state.threadCreateSubmitted && !state.threadId ? "thread creation uncertain" : "none"}\nUncertain deliveries: ${(state.outbox || []).filter((item) => item.status === "uncertain").length}`);
    if (["allow", "deny"].includes(command)) {
      if (!argument || /\s/u.test(argument)) return reply("Specify one approval ID.");
      await decideApproval(this.runtimeJson, { store: this.store, chatId, actorId: state.actorId, approvalId: argument, decision: command === "allow" ? "allow" : "deny", remember: false });
      return reply("Approval decision recorded.");
    }
    if (["stop", "interrupt"].includes(command)) {
      if (!state.active || this.store.turnOrigin(chatId, state.threadId, state.active.turnId)?.actorId !== state.actorId) return reply("No owned active turn to stop.");
      const turnId = state.active.turnId;
      try {
        await this.runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}/turns/${encodeURIComponent(turnId)}/interrupt`, { method: "POST" });
        return reply("Stop requested.");
      } catch (error) {
        if (error?.status !== 409 || !/No active turn|is not active|is not loaded/i.test(String(error.message || ""))) {
          throw error;
        }
        let detail = null;
        try {
          detail = await this.runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}`);
        } catch {
          return reply("Stop conflicted and the runtime could not be checked. Send /stop to try again.");
        }
        if (!Array.isArray(detail?.turns)) {
          return reply("Stop conflicted and the runtime could not be checked. Send /stop to try again.");
        }
        if (latestRunningTurn(detail)?.id === turnId) {
          return reply(`Turn ${turnId} could not be stopped yet. Send /stop to try again.`);
        }
        const savedTurn = detail.turns.find((item) => item?.id === turnId) || null;
        let catchupComplete = typeof this.runtimeFetch !== "function";
        let catchupOversized = false;
        if (!catchupComplete && !this.closed) {
          const current = await this.mutate(() => this.store.getChat(chatId));
          if (current?.threadId === state.threadId && current.active?.turnId === turnId) {
            const catchup = new AbortController();
            const timer = setTimeout(() => catchup.abort(), this.catchupTimeoutMs);
            timer.unref?.();
            try {
              const response = await this.runtimeFetch(
                `/v1/threads/${encodeURIComponent(state.threadId)}/events?since_seq=${current.active.seq}`,
                AbortSignal.any([this.abort.signal, catchup.signal])
              );
              if (response.ok) {
                for await (const record of readThreadEvents(response, state.threadId)) {
                  if (this.closed) break;
                  if (record.event === "stream.end") {
                    if (record.retryable === false) catchupComplete = true;
                    break;
                  }
                  await this.consume(chatId, record);
                  if ((await this.mutate(() => this.store.getChat(chatId)))?.active?.turnId !== turnId) {
                    catchupComplete = true;
                    break;
                  }
                }
              }
            } catch (catchupError) {
              if (isOversizedEventError(catchupError)) {
                catchupComplete = true;
                catchupOversized = true;
              }
            } finally {
              clearTimeout(timer);
              catchup.abort();
            }
          } else {
            catchupComplete = true;
          }
        }
        let stillActive = false;
        let flushNeeded = false;
        let replyPersisted = false;
        const stopReplyText = catchupOversized
          ? `Turn ${turnId} is no longer running; an oversized Engine event exceeded the bridge size limit. Inspect the Engine transcript.`
          : `Turn ${turnId} is no longer running.`;
        await this.mutate(async () => {
          const current = await this.store.getChat(chatId);
          if (current?.threadId !== state.threadId || current.active?.turnId !== turnId) return;
          if (!catchupComplete && (savedTurn || this.closed)) {
            stillActive = true;
            return;
          }
          let outbox = current.outbox || [];
          const savedText = current.active.text.trim() ? current.active.text : "";
          const savedStatus = savedTurn?.status;
          const savedError = savedTurn?.error || "";
          if (savedText || ["failed", "canceled", "interrupted"].includes(savedStatus)) {
            const outcome = !savedStatus || savedStatus === "completed"
              ? savedText
              : [savedText, turnOutcomeText({ status: savedStatus, text: "", error: savedError })].filter(Boolean).join("\n\n");
            outbox = this.output({ outbox }, `${turnId}:recovered`, outcome);
          }
          outbox = this.output({ outbox }, `${entry.messageKey}:reply`, stopReplyText);
          await this.patchChatAtomic(chatId, { active: null, outbox });
          replyPersisted = true;
          flushNeeded = true;
        });
        if (flushNeeded) this.spawn(`output:${chatId}`, () => this.flush(chatId));
        if (replyPersisted) return;
        if (stillActive) {
          return reply(`Turn ${turnId} is no longer running; retrieving its final output. Use /status to check.`);
        }
        return reply(`Turn ${turnId} is no longer running.`);
      }
    }
    if (command === "answer" && (!state.threadId || !state.active)) {
      return reply("That question is not pending for your current turn.");
    }
    if ((command === "answer" || !command) && state.threadId && state.active) {
      const detail = await this.runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}`);
      const inputId = argument.split(/\s/u)[0];
      const inputs = (detail.pending_user_inputs || []).filter((input) => input.turn_id === state.active?.turnId &&
        this.store.turnOrigin(chatId, state.threadId, input.turn_id)?.actorId === state.actorId);
      const input = command === "answer" ? inputs.find((item) => (item.id || item.input_id) === inputId) : inputs.length === 1 ? inputs[0] : null;
      if (input) {
        const answerText = command === "answer" ? argument.slice(inputId.length).trim() : entry.text;
        const answers = parseQuestionAnswers(input.request, answerText);
        if (!answers) return reply(questionText(input.request));
        await this.runtimeJson(`/v1/user-input/${encodeURIComponent(state.threadId)}/${encodeURIComponent(input.id || input.input_id)}`, { method: "POST", body: { answers } });
        return reply("Answer recorded.");
      }
      if (command === "answer") return reply("That question is not pending for your current turn.");
    }
    if (command) return reply("Unknown command. Use /help.");
    if (state.active || state.pendingAdmission) return reply("Your previous task is still active or awaiting reconciliation. Use /status or /stop.");
    const operationKey = this.capabilities.turn_operation_idempotency === true && this.capabilities.turn_operation_lookup === true ? `dingtalk-${entry.messageKey}` : null;
    const settings = { model: this.config.model, mode: "agent", allow_shell: this.config.allowShell, trust_mode: false, auto_approve: false };
    const pending = {
      messageKey: entry.messageKey, actorId: state.actorId, operationKey, threadId: state.threadId || null, submitted: false, sinceSeq: null,
      threadRequest: { ...settings, workspace: this.config.workspace, archived: false },
      request: { ...settings, prompt: entry.text, input_summary: entry.text, ...(operationKey ? { operation_key: operationKey } : {}) }
    };
    await this.mutate(async () => {
      const current = await this.store.getChat(chatId);
      await this.store.patchChat(chatId, { pendingAdmission: pending, inbox: current.inbox.filter((item) => item.messageKey !== entry.messageKey) });
    });
  }

  async runTurn(chatId) {
    while (!this.closed) {
      let state = await this.mutate(() => this.store.getChat(chatId));
      if (!this.valid(state)) return;
      try {
        if (state.pendingAdmission) {
          const initialPending = state.pendingAdmission;
          const wasSubmitted = Boolean(initialPending.submitted);
          let latestPending = initialPending;
          let admission;
          try {
            admission = await admitTurn({
              runtimeJson: this.runtimeJson, pending: initialPending, capabilities: this.capabilities,
              persistPending: (pendingAdmission) => {
                latestPending = pendingAdmission;
                return this.mutate(() => this.store.patchChat(chatId, { pendingAdmission }));
              },
              ensureThread: async (body) => {
                const existing = await this.mutate(async () => {
                  const current = await this.store.getChat(chatId);
                  if (current.threadId) return current.threadId;
                  if (current.threadCreateSubmitted) throw new Error("Thread creation is uncertain");
                  await this.store.patchChat(chatId, { threadCreateSubmitted: true });
                  return null;
                });
                if (existing) return existing;
                const thread = await this.runtimeJson("/v1/threads", { method: "POST", body });
                if (typeof thread?.id !== "string" || !thread.id) throw new Error("Invalid Engine thread receipt");
                await this.mutate(() => this.store.patchChat(chatId, { threadId: thread.id }));
                return thread.id;
              }
            });
          } catch (error) {
            if (!wasSubmitted && !latestPending.operationKey && error?.status === 409 && /has an active (?:turn|command)/i.test(String(error.message || ""))) {
              const resetPending = {
                ...latestPending,
                submitted: false,
                sinceSeq: null
              };
              await this.mutate(async () => {
                const current = await this.store.getChat(chatId);
                if (current?.pendingAdmission?.messageKey === initialPending.messageKey) {
                  await this.patchChatAtomic(chatId, { pendingAdmission: resetPending });
                }
              });
              admission = { pending: resetPending, turn: null, blocked: true };
            } else {
              throw error;
            }
          }
          if (!admission.turn) {
            await this.enqueue(chatId, `${initialPending.messageKey}:admission`, admission.uncertain ? "Task admission is uncertain and cannot be retried safely. An operator must reconcile the Engine receipt." : "Another turn is running in this Engine thread. Your task is retained until it finishes.");
            if (admission.uncertain) return;
            await delay(this.retryDelayMs, undefined, { signal: this.abort.signal }).catch(() => {});
            continue;
          }
          state = await this.mutate(async () => {
            await this.store.recordTurnOrigin(chatId, admission.pending.threadId, admission.turn.id, admission.pending.actorId);
            return this.store.patchChat(chatId, { pendingAdmission: null, active: { turnId: admission.turn.id, seq: admission.pending.sinceSeq, text: "" } });
          });
        }
        if (!state.active) return;
        const response = await this.runtimeFetch(`/v1/threads/${encodeURIComponent(state.threadId)}/events?since_seq=${state.active.seq}`, this.abort.signal);
        if (!response.ok) throw new Error("Engine event stream unavailable");
        for await (const record of readThreadEvents(response, state.threadId)) {
          if (this.closed) return;
          if (record.event === "stream.end") {
            if (record.retryable === false) return;
            break;
          }
          await this.consume(chatId, record);
          if (!(await this.mutate(() => this.store.getChat(chatId)))?.active) return;
        }
      } catch (error) {
        if (this.closed) return;
        const current = await this.mutate(() => this.store.getChat(chatId));
        if (current?.threadCreateSubmitted && !current.threadId) {
          const id = `${current.pendingAdmission?.messageKey || "thread"}:thread-uncertain`;
          await this.enqueue(chatId, id, "Engine thread creation is uncertain and will not be repeated. An operator must reconcile the original Engine request.");
          return;
        }
        if (current?.active && current.threadId && isOversizedEventError(error)) {
          const turnId = current.active.turnId;
          let confirmedEnded = false;
          let savedTurn = null;
          if (typeof this.runtimeJson === "function") {
            try {
              const detail = await this.runtimeJson(`/v1/threads/${encodeURIComponent(current.threadId)}`);
              if (Array.isArray(detail?.turns) && latestRunningTurn(detail)?.id !== turnId) {
                confirmedEnded = true;
                savedTurn = detail.turns.find((item) => item?.id === turnId) || null;
              }
            } catch {}
          }
          if (confirmedEnded) {
            let flushNeeded = false;
            try {
              await this.mutate(async () => {
                const latest = await this.store.getChat(chatId);
                if (latest?.threadId !== current.threadId || latest.active?.turnId !== turnId) return;
                let outbox = latest.outbox || [];
                const savedText = latest.active.text.trim() ? latest.active.text : "";
                const savedStatus = savedTurn?.status;
                const savedError = savedTurn?.error || "";
                const notice = `Turn ${turnId} is no longer running; an oversized Engine event exceeded the bridge size limit. Inspect the Engine transcript.`;
                const parts = [];
                if (savedText) parts.push(savedText);
                if (["failed", "canceled", "interrupted"].includes(savedStatus)) {
                  parts.push(turnOutcomeText({ status: savedStatus, text: "", error: savedError }));
                }
                parts.push(notice);
                outbox = this.output({ outbox }, `${turnId}:oversized`, parts.join("\n\n"));
                flushNeeded = true;
                await this.patchChatAtomic(chatId, { active: null, outbox });
              });
              if (flushNeeded) this.spawn(`output:${chatId}`, () => this.flush(chatId));
              return;
            } catch (saveError) {
              this.report(`DingTalk oversized turn recovery save failed; retrying: ${saveError?.message || String(saveError)}`);
            }
          }
        }
        this.report("DingTalk Engine connection interrupted; retained receipts will be reconciled");
      }
      await delay(this.retryDelayMs, undefined, { signal: this.abort.signal }).catch(() => {});
    }
  }

  async consume(chatId, record) {
    await this.mutate(async () => {
      const state = await this.store.getChat(chatId);
      if (!this.valid(state) || !state.active || !Number.isSafeInteger(record.seq) || record.seq <= state.active.seq) return;
      const active = { ...state.active, seq: record.seq };
      let outbox = state.outbox || [];
      let terminal = false;
      if (record.turn_id === active.turnId) {
        const payload = record.payload || {};
        const id = `${active.turnId}:${record.seq}`;
        if (record.event === "item.delta" && payload.kind === "agent_message" && typeof payload.delta === "string" && !active.textTruncated) {
          active.text += payload.delta;
          if (active.text.length > 1_000_000) {
            const [prefix] = splitAtCodePoint(active.text, 999_900);
            active.text = `${prefix}\n[Response exceeds the bridge text limit; inspect the Engine transcript.]`;
            active.textTruncated = true;
          }
        }
        if (record.event === "approval.required") {
          const approvalId = payload.id || payload.approval_id;
          outbox = this.output({ outbox }, id, `Approval required: ${payload.tool_name || "tool"}\n${payload.description || ""}\n${approvalId ? `/allow ${approvalId}\n/deny ${approvalId}` : "No approval ID was provided; use the Engine client."}`);
        }
        if (record.event === "user_input.required") {
          const inputId = payload.id || payload.input_id;
          outbox = this.output({ outbox }, id, `${questionText(payload.request)}\n${inputId ? `/answer ${inputId} followed by your answers.` : "No question ID was provided; use the Engine client."}`);
        }
        const terminalStatus = turnTerminalStatus(record);
        terminal = Boolean(terminalStatus);
        if (terminal) {
          const error = payload.turn?.error || payload.error || "";
          const text = active.text.trim() ? active.text : "";
          const outcome = terminalStatus === "completed"
            ? (text || "Turn completed.")
            : [text, turnOutcomeText({ status: terminalStatus, text: "", error })].filter(Boolean).join("\n\n");
          outbox = this.output({ outbox }, id, outcome);
        }
      }
      await this.patchChatAtomic(chatId, { active: terminal ? null : active, outbox });
    });
    this.spawn(`output:${chatId}`, () => this.flush(chatId));
  }

  async flush(chatId) {
    while (!this.closed) {
      const next = await this.mutate(async () => {
        const state = await this.store.getChat(chatId);
        if (!this.valid(state)) return null;
        const entry = (state.outbox || []).find((item) => item.status === "pending" || item.status === "awaiting_route");
        if (!entry) return null;
        try { replyRoute({ sessionWebhook: state.route?.url, sessionWebhookExpiredTime: state.route?.expiresAt }, this.now()); }
        catch {
          await this.store.patchChat(chatId, { outbox: state.outbox.map((item) => item.id === entry.id ? { ...item, status: "awaiting_route" } : item) });
          return null;
        }
        await this.store.patchChat(chatId, { outbox: state.outbox.map((item) => item.id === entry.id ? { ...item, status: "sending" } : item) });
        return { entry, route: state.route };
      });
      if (!next) return;
      let confirmed = false;
      let failureStatus = "uncertain";
      try {
        await this.sendReply(next.route, next.entry.chunks[next.entry.index]);
        confirmed = true;
      } catch (error) {
        if (error instanceof ReplyRouteExpiredError) failureStatus = "awaiting_route";
      }
      await this.mutate(async () => {
        const state = await this.store.getChat(chatId);
        await this.store.patchChat(chatId, { outbox: state.outbox.map((item) => item.id !== next.entry.id ? item : {
          ...item, index: confirmed ? item.index + 1 : item.index,
          status: confirmed ? item.index + 1 === item.chunks.length ? "sent" : "pending" : failureStatus
        }) });
      });
    }
  }

  async stop() {
    this.closed = true;
    this.abort.abort();
    await Promise.allSettled([...this.tasks.values()]);
    await this.serial;
  }
}
