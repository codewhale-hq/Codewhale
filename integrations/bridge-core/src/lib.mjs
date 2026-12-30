import { AsyncLocalStorage } from "node:async_hooks";
import { chmod, mkdir, open, readFile, rename, rm } from "node:fs/promises";
import { inspect } from "node:util";
import path from "node:path";
import { randomBytes } from "node:crypto";
import { setTimeout as delay } from "node:timers/promises";

const DEFAULT_ACTION_TTL_MS = 24 * 60 * 60 * 1000;
const activeSaveWrite = new AsyncLocalStorage();

export const THREAD_NOT_OWNED_MESSAGE = "This chat can only use threads it started. Send /new to start a new thread.";

function normalizeCursorValue(value, fallback = 0) {
  const number = Number(value);
  if (Number.isFinite(number) && number >= 0) return Math.floor(number);
  const fallbackNumber = Number(fallback);
  if (Number.isFinite(fallbackNumber) && fallbackNumber >= 0) return Math.floor(fallbackNumber);
  return 0;
}

async function chmodBestEffort(filePath, mode) {
  try {
    await chmod(filePath, mode);
  } catch (error) {
    if (process.platform !== "win32") throw error;
  }
}

/**
 * Replace `filePath` so a crash leaves either the old bytes or the new ones:
 * a unique temporary name (two processes sharing a state dir never write the
 * same temp file), fsync before the rename, and a best-effort directory fsync
 * after it so the rename itself survives power loss where the OS allows.
 */
export async function writeFileDurable(filePath, contents, { mode = 0o600, privateMode = false } = {}) {
  const dir = path.dirname(filePath);
  const tmp = path.join(dir, `.${path.basename(filePath)}.${process.pid}.${randomBytes(6).toString("hex")}.tmp`);
  let handle = null;
  try {
    handle = await open(tmp, "wx", mode);
    if (privateMode && process.platform !== "win32") await handle.chmod(mode);
    await handle.writeFile(contents);
    await handle.sync();
    await handle.close();
    handle = null;
    for (let attempt = 0; ; attempt++) {
      try {
        await rename(tmp, filePath);
        break;
      } catch (error) {
        // Windows readers/other writers can temporarily deny replacement.
        // Never unlink the old record to make the rename succeed.
        if (process.platform !== "win32" || !["EPERM", "EACCES", "EBUSY"].includes(error.code) || attempt >= 10) throw error;
        await delay(50 * (attempt + 1));
      }
    }
  } catch (error) {
    await handle?.close().catch(() => {});
    await rm(tmp, { force: true }).catch(() => {});
    throw error;
  }
  let dirHandle = null;
  try {
    dirHandle = await open(dir, "r");
    await dirHandle.sync();
  } catch {
    // Windows and some filesystems cannot fsync a directory.
  } finally {
    await dirHandle?.close().catch(() => {});
  }
}

export class ThreadStore {
  static async open(filePath, options = {}) {
    const store = new this(filePath, options);
    await store.load();
    return store;
  }

  constructor(filePath, options = {}) {
    this.filePath = filePath;
    this.options = {
      messageLimit: options.messageLimit || 0,
      actions: options.actions === true,
      actionLimit: options.actionLimit || 200,
      actionTtlMs: options.actionTtlMs || DEFAULT_ACTION_TTL_MS,
      privateMode: options.privateMode === true,
      ownerLimit: options.ownerLimit || options.actionLimit || 200,
      legacyOwnerScope: typeof options.legacyOwnerScope === "function" ? options.legacyOwnerScope : () => ""
    };
    this.data = { chats: {} };
    this.queuedOps = [];
    this.saveRunning = false;
    this.inFlightSerialized = null;
    this.pendingFinishCondition = null;
    this.handlingMessages = new Map();
    this.ensureShape();
  }

  ensureShapeOn(target) {
    const data = target && typeof target === "object" ? target : {};
    if (!data.chats || typeof data.chats !== "object") data.chats = {};
    if (!Array.isArray(data.threadOwners)) data.threadOwners = [];
    if (this.options.messageLimit > 0 && !Array.isArray(data.messages)) {
      data.messages = [];
    }
    if (this.options.messageLimit > 0 && (!data.inflight || typeof data.inflight !== "object" || Array.isArray(data.inflight))) {
      data.inflight = {};
    }
    if (this.options.actions && (!data.actions || typeof data.actions !== "object")) {
      data.actions = {};
    }
    if (data.cursors && typeof data.cursors !== "object") {
      data.cursors = {};
    }
    return data;
  }

  ensureShape() {
    this.data = this.ensureShapeOn(this.data);
  }

  async load() {
    try {
      const raw = await readFile(this.filePath, "utf8");
      const parsed = JSON.parse(raw);
      const unmigrated = !parsed || typeof parsed !== "object" || !Array.isArray(parsed.threadOwners);
      this.data = parsed;
      this.ensureShape();
      if (unmigrated) this.data.threadOwners = this.legacyThreadOwners();
    } catch (error) {
      if (error.code !== "ENOENT") throw error;
    }
  }

  enqueueOp(op) {
    return new Promise((resolve, reject) => {
      this.queuedOps.push({ ...op, resolve, reject });
      if (!this.saveRunning) {
        this.saveRunning = true;
        void this.flushQueue();
      }
    });
  }

  runMutation(apply) {
    return this.enqueueOp({ kind: "mutation", apply });
  }

  /**
   * Claim one inbound message before acting on it. "new": handle it now (it
   * is recorded as in flight first, durably). "done": a finished duplicate.
   * "interrupted": an earlier process claimed it and stopped before
   * completeMessage. The caller reports the unknown outcome and completes
   * the claim after the report succeeds.
   */
  async claimMessage(messageKey) {
    if (!messageKey || this.options.messageLimit <= 0) return "new";
    return this.runMutation((data) => {
      const inflight = data.inflight;
      if (Object.hasOwn(inflight, messageKey)) return { dirty: false, value: "interrupted" };
      if (data.messages.includes(messageKey)) return { dirty: false, value: "done" };
      if (Object.keys(inflight).length >= this.options.messageLimit) {
        throw new Error("Too many unfinished bridge messages. Reconcile their outcomes before accepting more.");
      }
      const claimTimestamp = new Date().toISOString();
      inflight[messageKey] = claimTimestamp;
      return {
        dirty: true,
        value: "new",
        undo: (live) => {
          if (live.inflight) delete live.inflight[messageKey];
        }
      };
    });
  }

  /** Mark a claimed message handled after its action or interruption report finishes. */
  async completeMessage(messageKey) {
    if (!messageKey || this.options.messageLimit <= 0) return;
    await this.runMutation((data) => {
      if (!data.inflight || !Object.hasOwn(data.inflight, messageKey)) {
        return { dirty: false, value: undefined };
      }
      const prevClaim = data.inflight[messageKey];
      const prevMessages = Array.isArray(data.messages) ? [...data.messages] : null;
      delete data.inflight[messageKey];
      if (Array.isArray(data.messages) && !data.messages.includes(messageKey)) {
        data.messages.push(messageKey);
        data.messages = data.messages.slice(-this.options.messageLimit);
      }
      return {
        dirty: true,
        value: undefined,
        undo: (live) => {
          if (live.inflight) live.inflight[messageKey] = prevClaim;
          if (prevMessages !== null) live.messages = prevMessages;
        }
      };
    });
  }

  async handleMessageOnce(messageKey, handle, reportInterrupted) {
    if (!messageKey || this.options.messageLimit <= 0) return handle();
    if (this.handlingMessages.has(messageKey)) return this.handlingMessages.get(messageKey);
    const pending = Promise.resolve().then(async () => {
      const claim = await this.claimMessage(messageKey);
      if (claim === "done") return;
      if (claim === "interrupted") await reportInterrupted();
      else await handle();
      await this.completeMessage(messageKey);
    }).finally(() => this.handlingMessages.delete(messageKey));
    this.handlingMessages.set(messageKey, pending);
    return pending;
  }

  async recordMessage(messageKey, chatId = null, patch = null) {
    if (patch && !chatId) throw new Error("Durable admission requires a chat binding");
    if (!messageKey || this.options.messageLimit <= 0) {
      if (patch) throw new Error("Durable admission requires message retention");
      return false;
    }
    return this.runMutation((data) => {
      if (data.messages.includes(messageKey)) return { dirty: false, value: true };
      const nextChat = chatId && patch
        ? JSON.parse(JSON.stringify({ ...data.chats[chatId], ...patch }))
        : null;
      const prevMessages = [...data.messages];
      const hadChat = Boolean(chatId && patch && Object.hasOwn(data.chats, chatId));
      const prevChat = hadChat ? data.chats[chatId] : undefined;
      data.messages.push(messageKey);
      data.messages = data.messages.slice(-this.options.messageLimit);
      if (chatId && patch) {
        data.chats[chatId] = nextChat;
      }
      return {
        dirty: true,
        value: false,
        undo: (live) => {
          live.messages = prevMessages;
          if (chatId && patch) {
            if (hadChat) live.chats[chatId] = prevChat;
            else delete live.chats[chatId];
          }
        }
      };
    });
  }

  getCursor(name, fallback = 0) {
    if (!name) return normalizeCursorValue(fallback);
    this.ensureShape();
    return normalizeCursorValue(this.data.cursors?.[name], fallback);
  }

  async setCursor(name, value) {
    if (!name) return normalizeCursorValue(value);
    const cursor = normalizeCursorValue(value);
    return this.runMutation((data) => {
      const hadCursorsObj = Boolean(data.cursors && typeof data.cursors === "object");
      if (!hadCursorsObj) {
        data.cursors = {};
      }
      if (data.cursors[name] === cursor) {
        if (!hadCursorsObj) delete data.cursors;
        return { dirty: false, value: cursor };
      }
      const hadCursor = Object.hasOwn(data.cursors, name);
      const prevCursor = hadCursor ? data.cursors[name] : undefined;
      data.cursors[name] = cursor;
      return {
        dirty: true,
        value: cursor,
        undo: (live) => {
          if (!hadCursorsObj) {
            delete live.cursors;
          } else if (live.cursors) {
            if (hadCursor) live.cursors[name] = prevCursor;
            else delete live.cursors[name];
          }
        }
      };
    });
  }

  async getChat(chatId) {
    return this.data.chats[chatId] || null;
  }

  listChats() {
    return Object.entries(this.data.chats || {});
  }

  async setChat(chatId, state) {
    return this.runMutation((data) => {
      const raw = JSON.stringify(state);
      const next = raw === undefined ? undefined : JSON.parse(raw);
      const hadChat = Object.hasOwn(data.chats, chatId);
      const prevChat = hadChat ? data.chats[chatId] : undefined;
      if (next === undefined) {
        delete data.chats[chatId];
      } else {
        data.chats[chatId] = next;
      }
      return {
        dirty: true,
        value: state,
        undo: (live) => {
          if (hadChat) live.chats[chatId] = prevChat;
          else delete live.chats[chatId];
        }
      };
    });
  }

  async patchChat(chatId, patch) {
    const finishCondition = this.pendingFinishCondition?.chatId === chatId
      ? this.pendingFinishCondition
      : null;
    if (finishCondition) this.pendingFinishCondition = null;
    return this.runMutation((data) => {
      const current = data.chats[chatId];
      if (finishCondition &&
          (!current || current.threadId !== finishCondition.threadId || current.activeTurnId !== finishCondition.turnId)) {
        return { dirty: false, value: current || null };
      }
      const hadChat = Object.hasOwn(data.chats, chatId);
      const prevChat = hadChat ? data.chats[chatId] : undefined;
      const next = JSON.parse(JSON.stringify({ ...(current || {}), ...patch }));
      data.chats[chatId] = next;
      return {
        dirty: true,
        value: next,
        undo: (live) => {
          if (hadChat) live.chats[chatId] = prevChat;
          else delete live.chats[chatId];
        }
      };
    });
  }

  legacyThreadOwners() {
    const chatsByThread = new Map();
    const reference = (threadId, chatId) => {
      if (!chatsByThread.has(threadId)) chatsByThread.set(threadId, new Set());
      chatsByThread.get(threadId).add(chatId);
    };
    const candidates = [];
    for (const [chatId, state] of Object.entries(this.data.chats || {})) {
      if (!state || typeof state !== "object") continue;
      const own = [];
      for (const entry of Array.isArray(state.threadBindings) ? state.threadBindings : []) {
        if (!entry?.threadId || !entry.actorId) continue;
        reference(entry.threadId, chatId);
        own.push({ threadId: entry.threadId, chatId, scope: String(entry.actorId) });
      }
      if (state.threadId) {
        reference(state.threadId, chatId);
        const scope = this.options.legacyOwnerScope(chatId, state);
        if (typeof scope === "string") own.push({ threadId: state.threadId, chatId, scope, legacy: true });
      }
      candidates.push(...own.slice(-this.options.ownerLimit));
    }
    const seen = new Set();
    return candidates.filter((entry) => {
      const key = JSON.stringify([entry.threadId, entry.chatId, entry.scope]);
      if (seen.has(key) || chatsByThread.get(entry.threadId).size !== 1) return false;
      seen.add(key);
      return true;
    });
  }

  ownsThread(chatId, threadId, scope = "") {
    if (!chatId || !threadId) return false;
    return this.data.threadOwners.some((entry) => entry.legacy !== true && entry.threadId === threadId && entry.chatId === chatId && entry.scope === scope);
  }

  ownershipPending(chatId, threadId, scope = "") {
    if (!chatId || !threadId || this.ownsThread(chatId, threadId, scope)) return false;
    return this.data.threadOwners.some((entry) => entry.legacy === true && entry.threadId === threadId && entry.chatId === chatId && entry.scope === scope);
  }

  legacyOwnerCount() {
    return this.data.threadOwners.filter((entry) => entry.legacy === true).length;
  }

  async verifyLegacyOwners(runtimeJson, accept, { concurrency = 8 } = {}) {
    const ids = [...new Set(this.data.threadOwners.filter((entry) => entry.legacy === true).map((entry) => entry.threadId))];
    const verdicts = new Map();
    for (let index = 0; index < ids.length; index += concurrency) {
      await Promise.all(ids.slice(index, index + concurrency).map(async (threadId) => {
        try {
          const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(threadId)}`);
          verdicts.set(threadId, accept(detail?.thread ?? detail) === true);
        } catch (error) {
          if (error?.status === 404) verdicts.set(threadId, false);
        }
      }));
    }
    if (verdicts.size) {
      await this.runMutation((data) => {
        const prevOwners = [...data.threadOwners];
        data.threadOwners = data.threadOwners.flatMap((entry) => {
          if (entry.legacy !== true || !verdicts.has(entry.threadId)) return [entry];
          if (!verdicts.get(entry.threadId)) return [];
          const { legacy, ...confirmed } = entry;
          return [confirmed];
        });
        return {
          dirty: true,
          value: undefined,
          undo: (live) => {
            live.threadOwners = prevOwners;
          }
        };
      });
    }
    return this.legacyOwnerCount();
  }

  requireOwnedThread(chatId, threadId, scope = "") {
    if (!this.ownsThread(chatId, threadId, scope)) throw new ThreadOwnershipError(THREAD_NOT_OWNED_MESSAGE);
  }

  ownedThreadIds(chatId, scope = "") {
    if (!chatId) return [];
    return this.data.threadOwners
      .filter((entry) => entry.legacy !== true && entry.chatId === chatId && entry.scope === scope)
      .map((entry) => entry.threadId)
      .reverse();
  }

  async recordThreadOwner(chatId, threadId, scope = "") {
    if (!chatId || !threadId) throw new ThreadOwnershipError(THREAD_NOT_OWNED_MESSAGE);
    await this.runMutation((data) => {
      const held = data.threadOwners.find((entry) => entry.threadId === threadId);
      if (held) {
        if (held.chatId !== chatId || held.scope !== scope) {
          throw new ThreadOwnershipError(THREAD_NOT_OWNED_MESSAGE);
        }
        return { dirty: false, value: undefined };
      }
      const prevOwners = [...data.threadOwners];
      const owners = [...data.threadOwners, { threadId, chatId, scope }];
      const mine = owners.filter((entry) => entry.chatId === chatId);
      const evicted = new Set(mine.slice(0, Math.max(0, mine.length - this.options.ownerLimit)));
      data.threadOwners = owners.filter((entry) => !evicted.has(entry));
      return {
        dirty: true,
        value: undefined,
        undo: (live) => {
          live.threadOwners = prevOwners;
        }
      };
    });
  }

  async finishObservedTurn(chatId, threadId, turnId) {
    if (!turnId) return;
    if (!this.saveRunning && this.queuedOps.length === 0) {
      const current = this.data.chats[chatId];
      if (!current || current.threadId !== threadId || current.activeTurnId !== turnId) return;
    }
    const prev = this.pendingFinishCondition;
    const condition = { chatId, threadId, turnId };
    this.pendingFinishCondition = condition;
    try {
      await this.patchChat(chatId, { activeTurnId: null, updatedAt: new Date().toISOString() });
    } finally {
      if (this.pendingFinishCondition === condition) {
        this.pendingFinishCondition = prev;
      }
    }
  }

  /**
   * Record only a turn accepted by Runtime, before its events are delivered.
   * A later sender cannot overwrite that turn's origin. Records use the chat's
   * existing lifecycle and action retention bound; retired records fail closed.
   * This does not authenticate the platform SDK or pin replacement credentials.
   */
  async recordTurnOrigin(chatId, threadId, turnId, actorId) {
    return this.runMutation((data) => {
      const current = data.chats[chatId];
      if (!current || current.threadId !== threadId || !turnId || !actorId) {
        throw new ApprovalOwnershipError("accepted turn needs its current chat, thread and initiating human");
      }
      const origins = Array.isArray(current.turnOrigins) ? current.turnOrigins : [];
      const existing = origins.find((origin) => origin.threadId === threadId && origin.turnId === turnId);
      if (existing) {
        if (existing.actorId !== actorId) throw new ApprovalOwnershipError("turn origin cannot change");
        return { dirty: false, value: existing };
      }
      const origin = { threadId, turnId, actorId };
      const hadChat = Object.hasOwn(data.chats, chatId);
      const prevChat = hadChat ? data.chats[chatId] : undefined;
      const next = JSON.parse(JSON.stringify({
        ...current,
        turnOrigins: [...origins.filter((entry) => entry.threadId === threadId), origin].slice(-this.options.actionLimit)
      }));
      data.chats[chatId] = next;
      return {
        dirty: true,
        value: origin,
        undo: (live) => {
          if (hadChat) live.chats[chatId] = prevChat;
          else delete live.chats[chatId];
        }
      };
    });
  }

  turnOriginOn(data, chatId, threadId, turnId) {
    const state = data.chats?.[chatId];
    if (!state || state.threadId !== threadId || !turnId) return null;
    return (Array.isArray(state.turnOrigins) ? state.turnOrigins : [])
      .find((origin) => origin.threadId === threadId && origin.turnId === turnId && origin.actorId) || null;
  }

  turnOrigin(chatId, threadId, turnId) {
    return this.turnOriginOn(this.data, chatId, threadId, turnId);
  }

  async putAction(action, owner) {
    if (!this.options.actions) return "";
    const binding = actionOwner(owner);
    if (!binding.chatId) throw new ApprovalOwnershipError("button action needs its receiving chat");
    return this.runMutation((data) => {
      if (action.kind === "approval" &&
          (!binding.threadId || !binding.turnId || !binding.actorId ||
           this.turnOriginOn(data, binding.chatId, binding.threadId, binding.turnId)?.actorId !== binding.actorId)) {
        throw new ApprovalOwnershipError("approval button needs the accepted turn and initiating human");
      }
      const now = Date.now();
      const token = randomBytes(16).toString("hex");
      const record = JSON.parse(JSON.stringify({
        ...action,
        owner: binding,
        createdAt: new Date(now).toISOString()
      }));
      const prevActions = { ...(data.actions || {}) };
      if (!data.actions || typeof data.actions !== "object") data.actions = {};
      data.actions[token] = record;
      this.pruneActionsOn(data, now);
      return {
        dirty: true,
        value: token,
        undo: (live) => {
          live.actions = prevActions;
        }
      };
    });
  }

  findActionOn(data, token, owner = null, now = Date.now()) {
    if (!token || !this.options.actions) return null;
    const cutoff = now - this.options.actionTtlMs;
    const fresh = Object.entries(data.actions || {}).filter(([, entry]) => {
      const time = Date.parse(entry?.createdAt || "");
      return Number.isFinite(time) && time >= cutoff;
    });
    const active = fresh.slice(-this.options.actionLimit);
    const match = active.find(([key]) => key === token);
    if (!match) return null;
    const action = match[1];
    // Legacy unbound buttons cannot prove which chat received authority.
    if (!action.owner || !sameOwner(action.owner, owner)) return null;
    if (action.kind === "approval" &&
        (!action.owner.threadId || !action.owner.turnId || !action.owner.actorId ||
         this.turnOriginOn(data, action.owner.chatId, action.owner.threadId, action.owner.turnId)?.actorId !== action.owner.actorId)) return null;
    return action;
  }

  async getAction(token, owner = null) {
    this.ensureShape();
    return this.findActionOn(this.data, token, owner);
  }

  async takeAction(token, owner = null) {
    if (!token || !this.options.actions) return null;
    return this.runMutation((data) => {
      const action = this.findActionOn(data, token, owner);
      if (!action) return { dirty: false, value: null };
      const prevActions = { ...(data.actions || {}) };
      delete data.actions[token];
      return {
        dirty: true,
        value: action,
        undo: (live) => {
          live.actions = prevActions;
        }
      };
    });
  }

  pruneActionsOn(data, now = Date.now()) {
    if (!this.options.actions) return;
    const cutoff = now - this.options.actionTtlMs;
    const fresh = Object.entries(data.actions || {}).filter(([, action]) => {
      const time = Date.parse(action?.createdAt || "");
      return Number.isFinite(time) && time >= cutoff;
    });
    data.actions = Object.fromEntries(fresh.slice(-this.options.actionLimit));
  }

  pruneActions() {
    this.pruneActionsOn(this.data);
  }

  save() {
    const active = activeSaveWrite.getStore();
    if (active && active.store === this) {
      return this.writeSnapshot(active.serialized);
    }
    // Batch bursts of small updates: saves issued while a write is in flight
    // coalesce into a single follow-up write. The returned promise resolves
    // only after this mutation is durable on disk (temp file + rename).
    return this.enqueueOp({ kind: "save" });
  }

  async flushQueue() {
    try {
      while (this.queuedOps.length > 0) {
        const batch = this.queuedOps.splice(0);
        const pendingWaiters = [];
        const undos = [];
        let needsWrite = false;
        try {
          this.ensureShape();
          for (const op of batch) {
            if (op.kind === "save") {
              needsWrite = true;
              pendingWaiters.push({ op, value: undefined });
              continue;
            }
            let outcome;
            try {
              outcome = op.apply(this.data);
            } catch (opError) {
              op.reject(opError);
              continue;
            }
            if (!outcome.dirty && !needsWrite) {
              op.resolve(outcome.value);
              continue;
            }
            if (outcome.dirty) {
              needsWrite = true;
              if (outcome.undo) undos.push(outcome.undo);
            }
            pendingWaiters.push({ op, value: outcome.value });
          }
          if (!needsWrite) {
            continue;
          }
          const serialized = `${JSON.stringify(this.data, null, 2)}\n`;
          this.inFlightSerialized = serialized;
          try {
            if (this.save === ThreadStore.prototype.save) {
              await this.writeSnapshot(serialized);
            } else {
              await activeSaveWrite.run({ store: this, serialized }, () => this.save());
            }
          } finally {
            this.inFlightSerialized = null;
          }
        } catch (error) {
          for (let idx = undos.length - 1; idx >= 0; idx -= 1) {
            undos[idx](this.data);
          }
          const toReject = pendingWaiters.length > 0
            ? pendingWaiters.map((entry) => entry.op)
            : batch;
          for (let idx = toReject.length - 1; idx >= 0; idx -= 1) {
            toReject[idx].reject(error);
          }
          await Promise.resolve();
          continue;
        }
        for (const entry of pendingWaiters) {
          entry.op.resolve(entry.value);
        }
      }
    } finally {
      this.inFlightSerialized = null;
      this.saveRunning = false;
    }
  }

  async writeSnapshot(serialized = this.inFlightSerialized ?? `${JSON.stringify(this.data, null, 2)}\n`) {
    const dir = path.dirname(this.filePath);
    await mkdir(dir, { recursive: true, mode: 0o700 });
    if (this.options.privateMode) await chmodBestEffort(dir, 0o700);
    await writeFileDurable(this.filePath, serialized, {
      mode: 0o600,
      privateMode: this.options.privateMode
    });
  }
}

function actionOwner(owner) {
  return {
    chatId: String(owner?.chatId ?? ""),
    ...(owner?.threadId ? { threadId: String(owner.threadId) } : {}),
    ...(owner?.turnId ? { turnId: String(owner.turnId) } : {}),
    ...(owner?.actorId ? { actorId: String(owner.actorId) } : {})
  };
}

function sameOwner(stored, owner) {
  if (!owner) return false;
  const wanted = actionOwner(owner);
  if (!stored.chatId || stored.chatId !== wanted.chatId) return false;
  return (!stored.threadId || stored.threadId === wanted.threadId) &&
    (!stored.actorId || stored.actorId === wanted.actorId) &&
    (!stored.turnId || !wanted.turnId || stored.turnId === wanted.turnId);
}

export class ApprovalOwnershipError extends Error {
  constructor(message) {
    super(message);
    this.name = "ApprovalOwnershipError";
  }
}

export class ThreadOwnershipError extends Error {
  constructor(message = THREAD_NOT_OWNED_MESSAGE) {
    super(message);
    this.name = "ThreadOwnershipError";
  }
}

export async function settleLegacyOwners(store, runtimeJson, accept, { retryMs = 30_000, timeoutMs = 15_000, onSettled = null } = {}) {
  const bounded = (route) => runtimeJson(route, { signal: AbortSignal.timeout(timeoutMs) });
  const run = async (retried) => {
    const pendingBefore = new Set(
      (store.data?.threadOwners || []).filter((entry) => entry.legacy === true).map((entry) => entry.threadId)
    );
    const remaining = await store.verifyLegacyOwners(bounded, accept).catch(() => store.legacyOwnerCount());
    if (retried && typeof onSettled === "function" && pendingBefore.size) {
      const stillPending = new Set(
        (store.data?.threadOwners || []).filter((entry) => entry.legacy === true).map((entry) => entry.threadId)
      );
      const settled = new Set([...pendingBefore].filter((id) => !stillPending.has(id)));
      if (settled.size) {
        await Promise.resolve(onSettled(settled)).catch((error) => {
          console.error("failed after settling legacy thread owners", errorText(error));
        });
      }
    }
    if (remaining > 0) setTimeout(() => void run(true), retryMs).unref();
  };
  await run(false);
}

export function createdByBridge(thread, { systemPrompt, workspace }) {
  return thread?.system_prompt === systemPrompt && String(thread?.workspace ?? "") === workspace;
}

export async function listOwnedThreads(store, runtimeJson, chatId, scope = "", limit = 8) {
  const ids = store.ownedThreadIds(chatId, scope);
  if (!ids.length) return [];
  const query = new URLSearchParams({ limit: String(limit), include_archived: "true", thread_ids: ids.join(",") });
  const rows = await runtimeJson(`/v1/threads/summary?${query}`);
  return (Array.isArray(rows) ? rows : []).filter((thread) => store.ownsThread(chatId, thread?.id, scope)).slice(0, limit);
}

/**
 * Runtime owns pending approvals and their turn ids. The existing chat store
 * owns the immutable human who initiated that accepted turn. Admission to a
 * group, a newer sender or a legacy unbound button does not grant this authority.
 */
export async function decideApproval(runtimeJson, { store, chatId, actorId, approvalId, decision, remember = false, turnId = null, ownsThread = null }) {
  if (decision !== "allow" && decision !== "deny") throw new ApprovalOwnershipError("decision must be allow or deny");
  const state = await store.getChat(chatId);
  const threadId = state?.threadId;
  if (!threadId) throw new ApprovalOwnershipError("this chat has no Runtime thread yet");
  if (typeof ownsThread === "function" && !ownsThread(threadId)) throw new ThreadOwnershipError(THREAD_NOT_OWNED_MESSAGE);
  if (!actorId) throw new ApprovalOwnershipError("missing initiating human");
  if (!approvalId) throw new ApprovalOwnershipError("missing approval id");
  const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(threadId)}`);
  const pending = detail?.pending_approvals ?? detail?.thread?.pending_approvals ?? [];
  const approval = pending.find((entry) => (entry?.id ?? entry?.approval_id) === approvalId);
  const pendingTurnId = approval?.turn_id;
  if (!pendingTurnId || (turnId && pendingTurnId !== turnId) ||
      store.turnOrigin(chatId, threadId, pendingTurnId)?.actorId !== actorId) {
    throw new ApprovalOwnershipError("approval needs its accepted turn's initiating human in this chat");
  }
  await runtimeJson(`/v1/approvals/${encodeURIComponent(approvalId)}`, {
    method: "POST",
    body: { decision, remember: remember === true }
  });
}

/**
 * Settle a stored approval button: look it up for this owner, deliver the
 * decision, and consume the token only once the Runtime accepted it. A failed
 * POST leaves the button usable.
 */
export async function settleStoredApproval(store, token, owner, deliver) {
  const stored = await store.getAction(token, owner);
  if (!stored || stored.kind !== "approval") return null;
  await deliver(stored);
  await store.takeAction(token, owner);
  return stored;
}

export function envFirst(env, ...names) {
  for (const name of names) {
    const value = env?.[name];
    if (value != null && String(value).trim()) return String(value).trim();
  }
  return "";
}

export function parseList(raw) {
  return String(raw || "")
    .split(",")
    .map((item) => item.trim())
    .filter(Boolean);
}

export function parseBool(raw, fallback = false) {
  if (raw == null || raw === "") return fallback;
  return ["1", "true", "yes", "on"].includes(String(raw).trim().toLowerCase());
}

export function parseEnvText(raw) {
  const env = {};
  for (const line of String(raw || "").split(/\r?\n/)) {
    const trimmed = line.trim();
    if (!trimmed || trimmed.startsWith("#")) continue;
    const normalized = trimmed.startsWith("export ") ? trimmed.slice(7).trim() : trimmed;
    const index = normalized.indexOf("=");
    if (index <= 0) continue;
    const key = normalized.slice(0, index).trim();
    let value = normalized.slice(index + 1).trim();
    if (
      value.length >= 2 &&
      ((value.startsWith('"') && value.endsWith('"')) ||
        (value.startsWith("'") && value.endsWith("'")))
    ) {
      value = value.slice(1, -1);
    }
    env[key] = value;
  }
  return env;
}

export function cleanEnvValue(value) {
  return String(value ?? "").trim();
}

export function isPlaceholderValue(value) {
  const normalized = cleanEnvValue(value).toLowerCase();
  return (
    !normalized ||
    normalized.includes("replace-with") ||
    normalized.includes("xxxxxxxx") ||
    normalized === "changeme"
  );
}

export function parseTextContent(content, keys = ["text", "content"]) {
  if (typeof content !== "string") return "";
  try {
    const parsed = JSON.parse(content);
    let firstString = null;
    for (const key of keys) {
      if (typeof parsed?.[key] === "string") {
        if (parsed[key].trim()) return parsed[key];
        if (firstString === null) firstString = parsed[key];
      }
    }
    if (firstString !== null) return firstString;
  } catch {
    return content;
  }
  return content;
}

export function stripGroupPrefix(text, { chatType, requirePrefix, prefix, directChatTypes = [] }) {
  const trimmed = String(text || "").trim();
  if (!trimmed) return { accepted: false, text: "" };
  if (!requirePrefix || directChatTypes.includes(chatType)) {
    return { accepted: true, text: trimmed };
  }
  const marker = prefix || "/ds";
  if (trimmed === marker) return { accepted: true, text: "/help" };
  if (trimmed.startsWith(marker) && /\s/u.test(trimmed.charAt(marker.length))) {
    return { accepted: true, text: trimmed.slice(marker.length).trim() };
  }
  return { accepted: false, text: "" };
}

export function parseCommand(text, options = {}) {
  const trimmed = String(text || "").trim();
  if (!trimmed.startsWith("/")) return { name: "prompt", args: trimmed };
  const [head, ...rest] = trimmed.split(/\s+/);
  const rawName = head.slice(1);
  const name = (options.stripBotMention ? rawName.split("@")[0] : rawName).toLowerCase();
  return {
    name,
    args: name === "prompt" ? trimmed.slice(head.length).trimStart() : rest.join(" ")
  };
}

export function parseApprovalDecisionArgs(args) {
  const parts = String(args || "")
    .split(/\s+/)
    .filter(Boolean);
  return {
    approvalId: parts[0] || "",
    remember: parts.slice(1).includes("remember")
  };
}

export function commandAction(command, options = {}) {
  const allowMenu = options.allowMenu === true;
  const allowStart = options.allowStart === true;
  switch (command.name) {
    case "start":
      if (allowStart) return { kind: "help" };
      break;
    case "help":
      return { kind: "help" };
    case "menu":
      if (allowMenu) return { kind: "menu" };
      break;
    case "status":
      return { kind: "status" };
    case "threads":
      return { kind: "threads" };
    case "new":
      return { kind: "new_thread" };
    case "resume":
      return { kind: "resume", threadId: command.args };
    case "interrupt":
      return { kind: "interrupt" };
    case "compact":
      return { kind: "compact" };
    case "model":
      return { kind: "set_model", modelName: command.args };
    case "allow":
      return { kind: "approval", decision: "allow", ...parseApprovalDecisionArgs(command.args) };
    case "deny":
      return { kind: "approval", decision: "deny", ...parseApprovalDecisionArgs(command.args) };
    case "prompt":
      return { kind: "prompt", prompt: command.args };
    default:
      break;
  }
  return {
    kind: "prompt",
    prompt: `/${command.name}${command.args ? ` ${command.args}` : ""}`
  };
}

export function preservedChatStateFields(state = {}, fields = ["model", "authorizedIdentity"]) {
  const preserved = {};
  for (const field of fields) {
    if (Object.prototype.hasOwnProperty.call(state || {}, field)) {
      preserved[field] = state[field] || null;
    }
  }
  return preserved;
}

export function splitMessage(text, maxChars = 3500, maxBytes = 0) {
  const value = String(text || "");
  const limit = Math.max(1, Math.floor(Number(maxChars) || 3500));
  // Materialize code points once; all chunking below works on index ranges
  // instead of re-running Array.from over the shrinking remainder.
  const chars = Array.from(value);
  const byteLimit = Math.floor(Number(maxBytes) || 0);
  let chunks;
  if (chars.length <= limit && (byteLimit <= 0 || Buffer.byteLength(value, "utf8") <= byteLimit)) {
    chunks = value ? [value] : [];
  } else {
    chunks = [];
    let offset = 0;
    let openFence = null;
    while (offset < chars.length) {
      const next = takeRenderedSplitMessageChunk(chars, offset, limit, openFence, byteLimit);
      chunks.push(next.chunk);
      offset = next.offset;
      openFence = next.openFence;
    }
  }
  if (byteLimit <= 0) return chunks;
  // Transport caps such as WeCom's 4096-byte message limit are measured in
  // UTF-8 bytes, not characters: a 3500-character CJK reply is ~10.5 KB and
  // gets silently truncated. Split any oversized chunk on code-point bounds.
  return chunks.flatMap((chunk) => splitChunkByBytes(chunk, byteLimit));
}

export function splitAtCodePoint(text, maxChars) {
  const value = String(text || "");
  let cut = Math.min(value.length, Math.max(1, Math.floor(maxChars)));
  const code = value.charCodeAt(cut - 1);
  if (cut < value.length && cut > 1 && code >= 0xd800 && code <= 0xdbff) cut -= 1;
  return [value.slice(0, cut), value.slice(cut)];
}

function splitChunkByBytes(chunk, maxBytes) {
  const out = [];
  let buf = "";
  let size = 0;
  for (const ch of String(chunk || "")) {
    const b = Buffer.byteLength(ch, "utf8");
    if (size + b > maxBytes && buf) {
      out.push(buf);
      buf = "";
      size = 0;
    }
    buf += ch;
    size += b;
  }
  if (buf) out.push(buf);
  return out;
}

function codeFenceContinuation(fence, maxChars, maxBytes) {
  if (fence === null) return "";
  const prefix = `${fence.marker}${fence.info}\n`;
  const closingLength = fence.marker.length + 1;
  if (charLength(prefix) + closingLength >= maxChars) return "";
  if (maxBytes > 0 && Buffer.byteLength(prefix, "utf8") + closingLength + 4 > maxBytes) return "";
  return prefix;
}

function takeRenderedSplitMessageChunk(chars, offset, maxChars, openFence, maxBytes = 0) {
  const prefix = codeFenceContinuation(openFence, maxChars, maxBytes);
  const prefixLength = charLength(prefix);
  let payloadLimit = Math.max(1, maxChars - prefixLength);

  while (true) {
    let splitAt = splitMessageChunkEnd(chars, offset, payloadLimit);
    let payload = chars.slice(offset, splitAt).join("");
    if (openFence === null && splitAt < chars.length) {
      if (/^\s*`{3,}[^\r\n`]*\r?\n\s*$/.test(payload)) {
        splitAt = Math.min(offset + payloadLimit, chars.length);
        payload = chars.slice(offset, splitAt).join("");
      } else {
        const trailingFence = /\n`{3,}[^\r\n`]*\r?\n\s*$/.exec(payload);
        if (trailingFence && updateCodeFenceState(null, payload.slice(0, trailingFence.index + 1)) === null) {
          splitAt = offset + charLength(payload.slice(0, trailingFence.index + 1));
          payload = chars.slice(offset, splitAt).join("");
        }
      }
    }
    const body = `${prefix}${payload}`;
    const nextOpenFence = updateCodeFenceState(openFence, payload);
    const suffix = splitAt < chars.length && codeFenceContinuation(nextOpenFence, maxChars, maxBytes)
      ? `${body.endsWith("\n") ? "" : "\n"}${nextOpenFence.marker}`
      : "";
    const overflow = prefixLength + (splitAt - offset) + suffix.length - maxChars;
    const byteOverflow = maxBytes > 0 ? Buffer.byteLength(`${body}${suffix}`, "utf8") - maxBytes : 0;
    if ((overflow <= 0 && byteOverflow <= 0) || payloadLimit === 1) {
      return { chunk: `${body}${suffix}`, offset: splitAt, openFence: nextOpenFence };
    }
    payloadLimit = Math.max(1, payloadLimit - Math.max(overflow, Math.ceil(byteOverflow / 4)));
  }
}

function splitMessageChunkEnd(chars, offset, maxChars) {
  if (chars.length - offset <= maxChars) return chars.length;
  return offset + preferredSplitIndex(chars, offset, maxChars);
}

function preferredSplitIndex(chars, offset, maxChars) {
  const limit = Math.min(chars.length - offset, maxChars);
  for (let i = limit - 1; i > 0; i -= 1) {
    if (chars[offset + i] === "\n") return i + 1;
  }
  for (let i = limit - 1; i > 0; i -= 1) {
    if (/\s/u.test(chars[offset + i])) return i + 1;
  }
  return limit;
}

function charLength(text) {
  let length = 0;
  for (const _ of text) length += 1;
  return length;
}

function updateCodeFenceState(openFence, text) {
  let current = openFence;
  for (const [, marker, rest] of text.matchAll(/^(`{3,})([^\r\n`]*)\r?$/gm)) {
    if (current === null) {
      current = { marker, info: rest.trim() };
    } else if (marker.length >= current.marker.length && !rest.trim()) {
      current = null;
    }
  }
  return current;
}

export async function readJsonSafe(response, { jsonOnly = false } = {}) {
  const limit = response.ok ? 8 * 1024 * 1024 : 4096;
  const oversized = () => {
    if (response.ok) throw new Error("Runtime response exceeds the size limit");
    return jsonOnly ? null : "Runtime error body exceeds the size limit";
  };
  if (Number(response.headers.get("content-length")) > limit) {
    await response.body?.cancel().catch(() => {});
    return oversized();
  }
  const decoder = new TextDecoder();
  let size = 0;
  let text = "";
  if (response.body) {
    for await (const chunk of response.body) {
      size += chunk.byteLength;
      if (size > limit) return oversized();
      text += decoder.decode(chunk, { stream: true });
    }
    text += decoder.decode();
  }
  if (!text) return jsonOnly ? null : {};
  try {
    return JSON.parse(text);
  } catch {
    return jsonOnly ? null : text;
  }
}

const MAX_EVENT_BYTES = 2 * 1024 * 1024;

export async function* readSse(response) {
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let line = Buffer.allocUnsafe(1024);
  let length = 0, frameBytes = 0, afterCr = false;
  let event = "", data = "", sawData = false;

  for await (const chunk of response.body) {
    for (const byte of chunk) {
      const pairedLf = afterCr && byte === 10;
      afterCr = byte === 13;
      if (pairedLf && frameBytes === 0) continue;
      if (++frameBytes > MAX_EVENT_BYTES) throw new Error("Runtime event frame exceeds the size limit");
      if (pairedLf) continue;
      if (byte !== 10 && byte !== 13) {
        if (length === line.length) {
          const larger = Buffer.allocUnsafe(Math.min(MAX_EVENT_BYTES, line.length * 2));
          line.copy(larger);
          line = larger;
        }
        line[length++] = byte;
        continue;
      }
      if (length === 0) {
        if (sawData || event) yield { event, data };
        event = "";
        data = "";
        sawData = false;
        frameBytes = 0;
        continue;
      }
      const field = decoder.decode(line.subarray(0, length));
      length = 0;
      const colon = field.indexOf(":");
      const name = colon < 0 ? field : field.slice(0, colon);
      const value = colon < 0 ? "" : field.slice(colon + (field[colon + 1] === " " ? 2 : 1));
      if (name === "event") event = value;
      if (name === "data") {
        data += (sawData ? "\n" : "") + value;
        sawData = true;
      }
    }
  }
  if (frameBytes) throw new Error("Runtime event stream ended inside a frame");
}

export async function* readThreadEvents(response, threadId) {
  if (!threadId) throw new Error("Missing expected Runtime thread identity");
  for await (const { data } of readSse(response)) {
    if (!data) continue;
    const record = JSON.parse(data);
    if (record?.thread_id !== threadId || typeof record.event !== "string" || !record.event) {
      throw new Error("Invalid Runtime event or thread identity");
    }
    if (record.event === "stream.end") {
      yield record;
      return;
    }
    if (!Number.isSafeInteger(record.seq) || record.seq < 0) throw new Error("Invalid Runtime event sequence");
    yield record;
  }
  throw new Error("Runtime event stream ended before a terminal event");
}

export function createRuntimeClient({ runtimeUrl, runtimeToken, runtimeRequestTimeoutMs }) {
  function authHeaders() {
    return { authorization: `Bearer ${runtimeToken}` };
  }

  async function runtimeJson(route, options = {}) {
    const response = await fetch(`${runtimeUrl}${route}`, {
      method: options.method || "GET",
      headers: {
        ...(options.auth === false ? {} : authHeaders()),
        ...(options.body ? { "content-type": "application/json" } : {})
      },
      body: options.body ? JSON.stringify(options.body) : undefined,
      signal: options.signal || (runtimeRequestTimeoutMs ? AbortSignal.timeout(runtimeRequestTimeoutMs) : undefined)
    });
    let body;
    try {
      body = await readJsonSafe(response);
    } catch (readError) {
      if (
        !response.ok &&
        !options.signal?.aborted &&
        readError?.name !== "AbortError" &&
        readError?.name !== "TimeoutError"
      ) {
        const error = new Error(compactRuntimeError(response.status, readError?.message || "failed to read response body"));
        error.status = response.status;
        error.cause = readError;
        throw error;
      }
      throw readError;
    }
    if (!response.ok) {
      const error = new Error(compactRuntimeError(response.status, body));
      error.status = response.status;
      throw error;
    }
    return body;
  }

  return { runtimeJson, authHeaders };
}

export function errorText(error) {
  if (Array.isArray(error)) return error.map(errorText).join(" ");
  if (!(error instanceof Error)) return typeof error === "string" ? error : inspect(error, { depth: 0 });
  const reason = error.cause?.message || error.cause?.code;
  return reason ? `${error.stack}\nCaused by: ${reason}` : error.stack;
}

export function compactRuntimeError(status, body) {
  const message =
    body?.error?.message ||
    body?.message ||
    (typeof body === "string" ? body : JSON.stringify(body));
  return `Runtime API request failed (${status}): ${message}`;
}

export function questionText(request) {
  const questions = Array.isArray(request?.questions) ? request.questions : [];
  const lines = ["需要你回答 / Codewhale is asking"];
  for (const [index, question] of questions.entries()) {
    const prefix = questions.length > 1 ? `${index + 1}. ` : "";
    lines.push(`${prefix}${question.header ? `${question.header}: ` : ""}${question.question || ""}`);
    for (const [optionIndex, option] of (question.options || []).entries()) {
      const description = String(option.description || "").trim();
      lines.push(`  ${optionIndex + 1}) ${option.label}${option.description ? ` - ${description.length > 120 ? `${description.slice(0, 119)}…` : description}` : ""}`);
    }
  }
  lines.push(questions.length > 1
    ? "每行回答一个问题，可回复选项编号或文字。/ Answer one question per line, by option number or in words."
    : "回复选项编号或文字。/ Reply with an option number or in words.");
  return lines.join("\n");
}

export function parseQuestionAnswers(request, text) {
  const questions = Array.isArray(request?.questions) ? request.questions : [];
  if (!questions.length) return null;
  const replies = questions.length > 1
    ? String(text || "").split(/\n+/).map((line) => line.trim()).filter(Boolean)
    : [String(text || "").trim()];
  if (replies.length !== questions.length || replies.some((reply) => !reply)) return null;
  const answers = [];
  for (const [index, question] of questions.entries()) {
    const reply = replies[index];
    const options = question.options || [];
    const byLabel = (label) => label
      ? options.filter((option) => option.label.toLowerCase() === label.toLowerCase())
      : [];
    const picks = question.multi_select ? reply.split(/[\s,，、]+/u).filter(Boolean) : [reply];
    let chosen = picks.every((pick) => /^\d+$/.test(pick) && Number(pick) >= 1 && Number(pick) <= options.length)
      ? picks.map((pick) => options[Number(pick) - 1])
      : byLabel(reply);
    if (!chosen.length && question.multi_select) {
      const named = reply.split(/[,，、]/u).map((label) => byLabel(label.trim()));
      if (named.length > 1 && named.every((matches) => matches.length)) chosen = named.flat();
    }
    if (chosen.length) {
      for (const option of chosen) answers.push({ id: question.id, label: option.label, value: option.label });
    } else if (question.allow_free_text || !options.length) {
      answers.push({ id: question.id, label: "Other", value: reply });
    } else {
      return null;
    }
  }
  return answers;
}

export async function admitTurn({ runtimeJson, pending, capabilities, persistPending, ensureThread }) {
  if (!pending?.request || (pending.operationKey && pending.request.operation_key !== pending.operationKey)) {
    throw new Error("Invalid retained turn admission");
  }
  if (pending.operationKey && (capabilities?.turn_operation_idempotency !== true || capabilities?.turn_operation_lookup !== true)) {
    return { pending, turn: null, uncertain: true };
  }
  if (!pending.threadId) {
    const threadId = await ensureThread(pending.threadRequest);
    if (!threadId) throw new Error("Turn admission requires a durable thread binding");
    pending = { ...pending, threadId };
    await persistPending(pending);
  }
  if (pending.sinceSeq === null) {
    const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(pending.threadId)}`);
    if (latestRunningTurn(detail)) return { pending, turn: null, blocked: true };
    pending = { ...pending, sinceSeq: Number(detail.latest_seq || 0) };
    await persistPending(pending);
  }
  let turn;
  if (pending.submitted) {
    if (!pending.operationKey || capabilities?.turn_operation_idempotency !== true || capabilities?.turn_operation_lookup !== true) {
      return { pending, turn: null, uncertain: true };
    }
    try {
      turn = await runtimeJson(`/v1/threads/${encodeURIComponent(pending.threadId)}/turn-operations/${encodeURIComponent(pending.operationKey)}`);
    } catch (error) {
      if (error.status !== 404) throw error;
      const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(pending.threadId)}`);
      if (latestRunningTurn(detail)) return { pending, turn: null, blocked: true };
    }
  }
  if (!turn) {
    pending = { ...pending, submitted: true };
    await persistPending(pending);
    const result = await runtimeJson(`/v1/threads/${encodeURIComponent(pending.threadId)}/turns`, {
      method: "POST", body: pending.request
    });
    turn = result?.turn;
  }
  if (!turn?.id || turn.thread_id !== pending.threadId) throw new Error("Invalid Engine admission receipt");
  return { pending, turn };
}

export function latestRunningTurn(detail) {
  const turns = Array.isArray(detail?.turns) ? detail.turns : [];
  for (let index = turns.length - 1; index >= 0; index -= 1) {
    const turn = turns[index];
    if (["queued", "in_progress"].includes(turn?.status)) return turn;
  }
  return null;
}

export function activeTurnBlock(detail, state = {}) {
  const runningTurn = latestRunningTurn(detail);
  if (!runningTurn) return null;
  const activeTurnId = state?.activeTurnId || "";
  return {
    turnId: runningTurn.id || activeTurnId,
    message: `Thread already has active turn ${
      runningTurn.id || activeTurnId || "(unknown)"
    }. Wait for it to finish or send /interrupt.`
  };
}

export function turnTerminalStatus(record) {
  if (record.event === "turn.completed") return record.payload?.turn?.status || "completed";
  if (record.event !== "turn.lifecycle") return null;
  const status = record.payload?.turn?.status || record.payload?.status;
  return ["failed", "canceled", "interrupted"].includes(status) ? status : null;
}

export function turnOutcomeText({ status, text, error }) {
  if (status === "completed") return text.trim() || "Turn completed.";
  return `Turn ${status}.${error ? `\n${error}` : ""}`;
}

export async function observeTurn({
  fetchEvents,
  threadId,
  turnId,
  sinceSeq,
  responseText = "",
  timeoutMs,
  saveCursor,
  onDelta = (text) => text,
  onApproval = async () => {},
  onTerminal,
  onTimeout = async () => {}
}) {
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), timeoutMs);
  let text = responseText;
  let latestSeq = Number(sinceSeq || 0);
  try {
    const response = await fetchEvents(latestSeq, controller.signal);
    if (!response.ok) throw new Error(compactRuntimeError(response.status, await readJsonSafe(response)));
    for await (const record of readThreadEvents(response, threadId)) {
      if (record.event === "stream.end") return false;
      latestSeq = Math.max(latestSeq, Number(record.seq || 0));
      if (turnId && record.turn_id === turnId) {
        if (record.event === "item.delta" && record.payload?.kind === "agent_message") {
          text = await onDelta(text + (record.payload.delta || ""));
        }
        if (record.event === "approval.required") await onApproval(record.payload || {});
        const status = turnTerminalStatus(record);
        if (status) {
          const error = record.payload?.turn?.error || record.payload?.error || "";
          await onTerminal({ status, text, error });
          await saveCursor({ lastSeq: latestSeq, responseText: "" });
          return true;
        }
      }
      await saveCursor({ lastSeq: latestSeq, responseText: text });
    }
    return false;
  } catch (error) {
    if (error.name !== "AbortError") throw error;
    await onTimeout(text);
    return false;
  } finally {
    clearTimeout(timeout);
  }
}
