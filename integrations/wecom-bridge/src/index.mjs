import { WSClient, generateReqId } from "@wecom/aibot-node-sdk";
import { createHash } from "node:crypto";
import { mkdir, writeFile } from "node:fs/promises";
import path from "node:path";

import {
  activeTurnBlock,
  assertWecomAck,
  commandAction,
  createStreamReply,
  formatPublicError,
  helpText,
  incomingIdentity,
  isAllowed,
  latestRunningTurn,
  pairingRefusalText,
  parseBool,
  parseCommand,
  parseList,
  sanitizeFilename,
  parseApprovalDecisionArgs,
  isApprovalResponse,
  isDenyResponse,
  patchTurnCursor,
  preservedChatStateFields,
  requiredEnv,
  splitMessage,
  stripGroupPrefix,
  ThreadStore
} from "./lib.mjs";
import {
  ApprovalOwnershipError,
  createRuntimeClient,
  decideApproval as decideRuntimeApproval,
  createdByBridge,
  listOwnedThreads,
  settleLegacyOwners,
  THREAD_NOT_OWNED_MESSAGE,
  ThreadOwnershipError,
  observeTurn,
  turnOutcomeText
} from "../../bridge-core/src/lib.mjs";

/** Map of chatId -> latest pending approval info for natural-language approval. */
const pendingApprovals = new Map();
const bindingGenerations = new Map();
const chatAdmissionChains = new Map();
const inFlightPromptMessages = new Set();
const handledPromptMessages = new Set();
const activeObserverTurns = new Map();
const pendingImplicitThreadCreates = new Map();
const MAX_UNFINISHED_CLAIMS = 500;

const config = {
  botId: requiredEnv("WECOM_BOT_ID"),
  botSecret: requiredEnv("WECOM_BOT_SECRET"),
  runtimeUrl: (process.env.CODEWHALE_RUNTIME_URL || "http://127.0.0.1:7878").replace(/\/+$/, ""),
  runtimeToken: requiredEnv("CODEWHALE_RUNTIME_TOKEN"),
  workspace: process.env.CODEWHALE_WORKSPACE || process.cwd(),
  mediaDir: process.env.WECOM_MEDIA_DIR || "",
  model: process.env.CODEWHALE_MODEL || "auto",
  mode: process.env.CODEWHALE_MODE || "agent",
  allowShell: parseBool(process.env.CODEWHALE_ALLOW_SHELL, true),
  trustMode: parseBool(process.env.CODEWHALE_TRUST_MODE, false),
  autoApprove: parseBool(process.env.CODEWHALE_AUTO_APPROVE, false),
  allowlist: parseList(process.env.WECOM_CHAT_ALLOWLIST),
  allowUnlisted: parseBool(process.env.WECOM_ALLOW_UNLISTED, false),
  threadMapPath: process.env.WECOM_THREAD_MAP_PATH || "/var/lib/codewhale-wecom-bridge/thread-map.json",
  maxReplyChars: Number(process.env.WECOM_MAX_REPLY_CHARS || 3500),
  maxReplyBytes: Number(process.env.WECOM_MAX_REPLY_BYTES || 3800),
  turnTimeoutMs: Number(process.env.CODEWHALE_TURN_TIMEOUT_MS || 900000),
  runtimeRequestTimeoutMs: Number(process.env.CODEWHALE_RUNTIME_REQUEST_TIMEOUT_MS || 15000),
  approvalTimeoutMs: Number(process.env.CODEWHALE_APPROVAL_TIMEOUT_MS || 300000)
};

const MAX_TIMEOUT_MS = 2_147_483_647;
if (!Number.isInteger(config.runtimeRequestTimeoutMs) || config.runtimeRequestTimeoutMs < 1 || config.runtimeRequestTimeoutMs > MAX_TIMEOUT_MS) {
  throw new Error(`CODEWHALE_RUNTIME_REQUEST_TIMEOUT_MS must be an integer between 1 and ${MAX_TIMEOUT_MS}`);
}
if (!(config.approvalTimeoutMs > 0)) {
  throw new Error("CODEWHALE_APPROVAL_TIMEOUT_MS must be a positive number of milliseconds");
}

setInterval(() => {
  const now = Date.now();
  for (const [chatId, approval] of pendingApprovals) {
    if (now - approval.timestamp > config.approvalTimeoutMs) pendingApprovals.delete(chatId);
  }
}, Math.min(120_000, config.approvalTimeoutMs)).unref?.();

const { runtimeJson, authHeaders } = createRuntimeClient(config);

const WECOM_SYSTEM_PROMPT =
  "You are being controlled from a WeCom (企业微信) phone chat. Keep status updates concise. Ask for tool approvals when needed; do not assume mobile messages imply blanket approval.";

const threadStore = await ThreadStore.open(config.threadMapPath, { messageLimit: 1000 });
await settleLegacyOwners(threadStore, runtimeJson, (thread) => createdByBridge(thread, { systemPrompt: WECOM_SYSTEM_PROMPT, workspace: config.workspace }));
let runtimeCapabilities = null;
async function loadRuntimeCapabilities(timeoutMs = Math.min(config.runtimeRequestTimeoutMs, 5_000)) {
  if (runtimeCapabilities !== null) return runtimeCapabilities;
  const probeTimeoutMs = Number.isInteger(timeoutMs) && timeoutMs >= 1 && timeoutMs <= MAX_TIMEOUT_MS
    ? timeoutMs
    : 5_000;
  const controller = typeof AbortController === "function" ? new AbortController() : null;
  const timer = controller ? setTimeout(() => controller.abort(), probeTimeoutMs) : null;
  try {
    const info = await runtimeJson("/v1/runtime/info", controller ? { signal: controller.signal } : undefined);
    if (!info || typeof info !== "object" || Array.isArray(info) || "error" in info) return null;
    if ("capabilities" in info) {
      if (!info.capabilities || typeof info.capabilities !== "object" || Array.isArray(info.capabilities)) {
        return null;
      }
      const caps = info.capabilities;
      for (const flag of ["turn_operation_idempotency", "turn_operation_lookup"]) {
        if (flag in caps && typeof caps[flag] !== "boolean") return null;
      }
      const hasValidCapabilities =
        typeof caps.turn_operation_idempotency === "boolean" ||
        typeof caps.turn_operation_lookup === "boolean" ||
        Object.keys(caps).length === 0 ||
        Object.values(caps).every((value) => typeof value === "boolean" || typeof value === "number");
      if (!hasValidCapabilities) return null;
      runtimeCapabilities = caps;
    } else if (
      info.service === "codewhale-runtime-api" ||
      typeof info.runtime_api_version === "string" ||
      typeof info.codewhale_version === "string" ||
      typeof info.version === "string"
    ) {
      runtimeCapabilities = {};
    } else {
      return null;
    }
  } catch (error) {
    if (error?.status === 404) {
      runtimeCapabilities = {};
    } else {
      return null;
    }
  } finally {
    if (timer) clearTimeout(timer);
  }
  return runtimeCapabilities;
}
await loadRuntimeCapabilities();

const client = new WSClient({
  botId: config.botId,
  secret: config.botSecret
});

client.on("message", async (frame) => {
  try {
    await handleIncomingMessage(frame);
  } catch (error) {
    await reportHandlerError(frame, "Failed to handle WeCom message", error);
  }
});

client.on("event", async (frame) => {
  try {
    await handleEvent(frame);
  } catch (error) {
    await reportHandlerError(frame, "Failed to handle WeCom event", error);
  }
});

client.on("error", (error) => {
  console.error("WeCom client error:", error);
});

console.log("Starting CodeWhale WeCom bridge");
console.log(`Runtime: ${config.runtimeUrl}`);
console.log(`Workspace: ${config.workspace}`);
if (!config.allowlist.length && !config.allowUnlisted) {
  console.log("No allowlist configured. Incoming chats will receive their IDs and be refused.");
}

client.connect();

function splitReply(text) {
  // WeCom caps one message at 4096 UTF-8 bytes; without the byte cap a
  // char-split chunk of CJK text is truncated silently.
  return splitMessage(text, config.maxReplyChars, config.maxReplyBytes);
}

function replyChunks(frame, chunks, shouldContinue = null) {
  return chunks.reduce(
    (chain, chunk) => chain.then(async () => {
      if (shouldContinue && !shouldContinue()) return;
      assertWecomAck(await client.replyStream(frame, generateReqId("stream"), chunk, true));
    }),
    Promise.resolve()
  );
}

function splitNonEmptyReply(text) {
  return splitReply(text).filter((chunk) => chunk.trim().length > 0);
}

function replyText(frame, text, shouldContinue = null) {
  return replyChunks(frame, splitNonEmptyReply(text), shouldContinue);
}

function isMediaMessage(msgtype) {
  return msgtype === "video" || msgtype === "file" || msgtype === "image";
}

function mediaStorageDir() {
  return config.mediaDir || path.join(config.workspace, "media");
}

async function handleMediaMessage(frame, body, identity) {
  const kind = body.msgtype;
  const content = body.video || body.file || body.image || {};
  if (!content.url) {
    await replyText(frame, "The media message carried no downloadable URL.");
    return;
  }
  const zh = kind === "video" ? "video" : kind === "image" ? "image" : "file";
  // Download URLs stay valid for ~5 minutes; tell the user before starting.
  await replyText(frame, `Received ${zh}, downloading (the link is valid for ~5 minutes)…`);
  try {
    const { buffer, filename } = await client.downloadFile(content.url, content.aeskey);
    const dir = mediaStorageDir();
    await mkdir(dir, { recursive: true });
    const fallbackExt = kind === "image" ? "jpg" : kind === "video" ? "mp4" : "bin";
    const name = sanitizeFilename(filename, `upload-${Date.now()}.${fallbackExt}`);
    let target = path.join(dir, name);
    try {
      await writeFile(target, buffer, { flag: "wx" });
    } catch (error) {
      if (error?.code !== "EEXIST") throw error;
      target = path.join(dir, `${Date.now()}-${Math.random().toString(36).slice(2, 8)}-${name}`);
      await writeFile(target, buffer, { flag: "wx" });
    }
    await replyText(
      frame,
      `Saved ${path.basename(target)} (${(buffer.length / 1048576).toFixed(1)} MB) to ${target}\n` +
        `Send follow-up instructions in chat to use it.`
    );
  } catch (error) {
    await replyText(
      frame,
      `Download failed (links expire after ~5 minutes; large files should be re-sent promptly): ${publicBridgeError(error)}`
    );
  }
}

async function reportHandlerError(frame, context, error) {
  console.error(context, error);
  try {
    await replyText(frame, `${context}: ${publicBridgeError(error)}`);
  } catch (replyError) {
    console.error("Failed to report WeCom bridge error", replyError);
  }
}

function publicBridgeError(error) {
  let message = formatPublicError(error);
  for (const secret of [config.runtimeToken, config.botSecret]) {
    if (secret) message = message.replaceAll(secret, "<redacted>");
  }
  return message.slice(0, 500);
}

async function handleIncomingMessage(frame) {
  const body = frame.body || {};
  const identity = incomingIdentity(body);
  console.log(`Incoming message: chatId=${identity.chatId} userId=${identity.userId} chatType=${identity.chatType}`);
  if (!identity.chatId || !identity.messageId) return;

  const supportedTextOrVoice = !body.msgtype || body.msgtype === "text" || body.msgtype === "voice";
  const mediaMessage = isMediaMessage(body.msgtype);
  if (!supportedTextOrVoice && !mediaMessage) {
    if (!isAllowed(identity, config.allowlist, config.allowUnlisted)) {
      if (identity.chatType === "group") return;
      await replyText(frame, pairingRefusalText(identity));
      return;
    }
    await replyText(frame, `Only text, voice, image, video and file messages are supported (got ${body.msgtype}).`);
    return;
  }

  const textContent = body.msgtype === "voice" ? (body.voice?.content || "") : (body.text?.content || "");
  // Media frames carry no text and must not go through the group-prefix
  // filter, which rejects empty text and would drop them silently.
  const scoped = isMediaMessage(body.msgtype)
    ? { accepted: true, text: "" }
    : stripGroupPrefix(textContent, {
        chatType: identity.chatType,
        requirePrefix: identity.chatType === "group",
        prefix: "/ds"
      });
  if (!scoped.accepted) return;

  if (!isAllowed(identity, config.allowlist, config.allowUnlisted)) {
    await replyText(frame, pairingRefusalText(identity));
    return;
  }

  if (isMediaMessage(body.msgtype)) {
    await handleMediaMessage(frame, body, identity);
    return;
  }

  const command = parseCommand(scoped.text);
  try {
    await handleCommand(identity.chatId, command, frame);
  } catch (error) {
    if (!(error instanceof ThreadOwnershipError)) throw error;
    await replyText(frame, THREAD_NOT_OWNED_MESSAGE);
  }
}

async function handleEvent(frame) {
  const body = frame.body || {};
  const eventType = body.event?.eventtype || "";
  if (eventType === "enter_chat") {
    const chatId = body.chatid;
    if (chatId) {
      assertWecomAck(await client.replyWelcome(frame, { msgtype: "text", text: { content: "欢迎使用 CodeWhale！发送 /help 查看可用命令。" } }));
    }
  }
}

async function handleCommand(chatId, command, frame) {
  const action = commandAction(command);
  switch (action.kind) {
    case "help":
      await replyText(frame, helpText());
      return;
    case "status":
      await sendStatus(chatId, frame);
      return;
    case "threads":
      await sendThreads(chatId, frame);
      return;
    case "new_thread": {
      const state = await ensureThread(chatId, { forceNew: true });
      await replyText(frame, `Created thread ${state.threadId}`);
      return;
    }
    case "resume":
      await resumeThread(chatId, action.threadId, frame);
      return;
    case "interrupt":
      await interruptActiveTurn(chatId, frame);
      return;
    case "compact":
      await compactThread(chatId, frame);
      return;
    case "approval":
      await decideApproval(chatId, action, frame);
      return;
    case "set_model":
      await setChatModel(chatId, action.modelName, frame);
      return;
    case "prompt": {
      const inFlightPrompts = typeof inFlightPromptMessages !== "undefined" ? inFlightPromptMessages : null;
      const seenPrompts = typeof handledPromptMessages !== "undefined" ? handledPromptMessages : null;
      const promptDedupeKey = (inFlightPrompts || seenPrompts || typeof threadStore?.recordMessage === "function") && frame?.body?.msgid
        ? `${chatId}:${frame.body.msgid}`
        : null;
      const persistedInflight = promptDedupeKey && threadStore?.data?.inflight &&
        typeof threadStore.data.inflight === "object"
        ? threadStore.data.inflight
        : null;
      const persistedInflightRaw = persistedInflight && Object.hasOwn(persistedInflight, promptDedupeKey)
        ? persistedInflight[promptDedupeKey]
        : null;
      let persistedInflightObj = null;
      if (typeof persistedInflightRaw === "string" && persistedInflightRaw.startsWith("{")) {
        try { persistedInflightObj = JSON.parse(persistedInflightRaw); } catch {}
      }
      const persistedApproval = persistedInflightObj?.kind === "approval" &&
        typeof persistedInflightObj.approvalId === "string" &&
        persistedInflightObj.approvalId
        ? persistedInflightObj
        : null;
      const hasNonApprovalInflight = persistedInflightRaw !== null && persistedInflightObj?.kind !== "approval";
      if (promptDedupeKey) {
        const persistedMessages = Array.isArray(threadStore?.data?.messages) ? threadStore.data.messages : null;
        if (
          inFlightPrompts?.has(promptDedupeKey) ||
          seenPrompts?.has(promptDedupeKey) ||
          persistedMessages?.includes(promptDedupeKey)
        ) return;
      }
      // Check if this is a natural-language approval/deny response
      // This map supplies an approval id for convenience only. Runtime's
      // pending turn and its durable initiating human still decide authority.
      const pending = pendingApprovals.has(chatId) ? pendingApprovals.get(chatId) : null;
      const livePending = pending && Date.now() - pending.timestamp < config.approvalTimeoutMs ? pending : null;
      const livePersistedApproval = persistedApproval &&
        Number.isFinite(Number(persistedApproval.at)) &&
        Date.now() - Number(persistedApproval.at) < config.approvalTimeoutMs
        ? persistedApproval
        : null;
      if (persistedApproval && !livePersistedApproval && promptDedupeKey) {
        if (typeof threadStore?.completeMessage === "function") {
          await threadStore.completeMessage(promptDedupeKey).catch(() => {});
        }
        await replyText(frame, "That approval request expired. Answer the current prompt with a new message.");
        return;
      }
      const targetApprovalId = livePending?.approvalId || livePersistedApproval?.approvalId || null;
      if (!hasNonApprovalInflight && targetApprovalId) {
        const decision = isApprovalResponse(action.prompt)
          ? "allow"
          : (isDenyResponse(action.prompt) ? "deny" : null);
        if (decision) {
          if (promptDedupeKey) inFlightPrompts?.add(promptDedupeKey);
          let committedApprovalClaim = false;
          let finalizeApprovalClaim = false;
          try {
            if (promptDedupeKey) {
              if (livePersistedApproval && livePending && livePersistedApproval.approvalId !== livePending.approvalId) {
                if (typeof threadStore?.completeMessage === "function") {
                  await threadStore.completeMessage(promptDedupeKey).catch(() => {});
                } else if (typeof threadStore?.recordMessage === "function") {
                  await threadStore.recordMessage(promptDedupeKey).catch(() => {});
                }
                if (seenPrompts) {
                  seenPrompts.delete(promptDedupeKey);
                  seenPrompts.add(promptDedupeKey);
                  if (seenPrompts.size > 1000) {
                    const oldest = seenPrompts.values().next().value;
                    if (oldest !== undefined) seenPrompts.delete(oldest);
                  }
                }
                return;
              }
              const approvalId = livePersistedApproval ? livePersistedApproval.approvalId : targetApprovalId;
              if (persistedInflight && typeof threadStore?.save === "function") {
                const hadPrevious = Object.hasOwn(persistedInflight, promptDedupeKey);
                const previousValue = hadPrevious ? persistedInflight[promptDedupeKey] : undefined;
                const restoreRetired = hadPrevious ? () => {} : retireOldestClaims(persistedInflight);
                persistedInflight[promptDedupeKey] = JSON.stringify({
                  kind: "approval",
                  approvalId,
                  retryable: true,
                  at: Date.now()
                });
                try {
                  await threadStore.save();
                } catch {
                  if (hadPrevious) {
                    persistedInflight[promptDedupeKey] = previousValue;
                  } else {
                    delete persistedInflight[promptDedupeKey];
                  }
                  restoreRetired();
                  await replyText(frame, "Failed to save approval state; please retry.");
                  return;
                }
                committedApprovalClaim = true;
              } else if (typeof threadStore?.recordMessage === "function") {
                try {
                  await threadStore.recordMessage(promptDedupeKey);
                } catch {
                  await replyText(frame, "Failed to save approval state; please retry.");
                  return;
                }
              }
            }
            const approvalId = livePersistedApproval ? livePersistedApproval.approvalId : targetApprovalId;
            const action2 = { kind: "approval", decision, approvalId };
            try {
              if (await decideApproval(chatId, action2, frame)) {
                if (pendingApprovals.get(chatId)?.approvalId === approvalId) {
                  pendingApprovals.delete(chatId);
                }
              }
              finalizeApprovalClaim = true;
            } catch (error) {
              const transientApprovalError = typeof error?.status !== "number" || error.status >= 500 || error.status === 429;
              if (!transientApprovalError) {
                finalizeApprovalClaim = true;
              }
              throw error;
            }
          } finally {
            if (promptDedupeKey) {
              if (finalizeApprovalClaim) {
                if (committedApprovalClaim && typeof threadStore?.completeMessage === "function") {
                  await threadStore.completeMessage(promptDedupeKey).catch(() => {});
                }
                if (seenPrompts) {
                  seenPrompts.delete(promptDedupeKey);
                  seenPrompts.add(promptDedupeKey);
                  if (seenPrompts.size > 1000) {
                    const oldest = seenPrompts.values().next().value;
                    if (oldest !== undefined) seenPrompts.delete(oldest);
                  }
                }
              }
              inFlightPrompts?.delete(promptDedupeKey);
            }
          }
          return;
        }
      }
      await runPrompt(chatId, action.prompt, frame);
      return;
    }
    default:
      await replyText(frame, helpText());
  }
}

async function ensureThread(chatId, { forceNew = false, signal } = {}) {
  const existing = await threadStore.getChat(chatId);
  if (existing?.threadId && !forceNew) {
    threadStore.requireOwnedThread(chatId, existing.threadId);
    return existing;
  }

  const sharedCreates = !forceNew && typeof pendingImplicitThreadCreates !== "undefined"
    ? pendingImplicitThreadCreates
    : null;
  if (sharedCreates?.has(chatId)) {
    const shared = await sharedCreates.get(chatId);
    const current = await threadStore.getChat(chatId);
    if (current?.threadId) {
      threadStore.requireOwnedThread(chatId, current.threadId);
      return current;
    }
    return shared;
  }

  const runCreate = async () => {
    const latestBeforeCreate = await threadStore.getChat(chatId);
    if (latestBeforeCreate?.threadId && !forceNew) {
      threadStore.requireOwnedThread(chatId, latestBeforeCreate.threadId);
      return latestBeforeCreate;
    }
    const effectiveModel = latestBeforeCreate?.model || existing?.model || config.model;
    const generationBeforeCreate = typeof bindingGenerations !== "undefined"
      ? (bindingGenerations.get(chatId) || 0)
      : 0;

    const thread = await runtimeJson("/v1/threads", {
      method: "POST",
      body: {
        model: effectiveModel,
        workspace: config.workspace,
        mode: config.mode,
        allow_shell: config.allowShell,
        trust_mode: config.trustMode,
        auto_approve: config.autoApprove,
        archived: false,
        system_prompt: WECOM_SYSTEM_PROMPT
      },
      ...(signal ? { signal } : {})
    });

    const state = {
      ...preservedChatStateFields(latestBeforeCreate || existing),
      threadId: thread.id,
      lastSeq: 0,
      activeTurnId: null,
      updatedAt: new Date().toISOString()
    };
    await threadStore.recordThreadOwner(chatId, thread.id);
    if (!forceNew) {
      const concurrent = await threadStore.getChat(chatId);
      if (typeof bindingGenerations !== "undefined" &&
          (bindingGenerations.get(chatId) || 0) !== generationBeforeCreate) {
        return null;
      }
      const latestChat = threadStore.data?.chats?.[chatId] || concurrent;
      if (latestChat?.threadId) {
        threadStore.requireOwnedThread(chatId, latestChat.threadId);
        return latestChat;
      }
    }
    if (forceNew && typeof bindingGenerations !== "undefined") {
      bindingGenerations.set(chatId, (bindingGenerations.get(chatId) || 0) + 1);
    }
    await threadStore.setChat(chatId, state);
    if (forceNew && typeof pendingApprovals !== "undefined") pendingApprovals.delete(chatId);
    return state;
  };

  if (!sharedCreates) return runCreate();
  const createPromise = runCreate().finally(() => {
    if (sharedCreates.get(chatId) === createPromise) sharedCreates.delete(chatId);
  });
  sharedCreates.set(chatId, createPromise);
  return createPromise;
}

function retireOldestClaims(inflightMap) {
  const overflow = Object.keys(inflightMap).length - (MAX_UNFINISHED_CLAIMS - 1);
  if (overflow <= 0) return () => {};
  const retired = Object.entries(inflightMap)
    .map(([key, raw]) => {
      if (typeof raw !== "string" || !raw.startsWith("{")) {
        return { key, raw, at: Date.parse(raw) || 0, retryable: false };
      }
      try {
        const claim = JSON.parse(raw);
        const retryable = claim?.retryable === true || claim?.kind === "approval";
        return { key, raw, at: Number(claim?.at || 0), retryable };
      } catch {
        return { key, raw, at: 0, retryable: false };
      }
    })
    .sort((a, b) => Number(b.retryable) - Number(a.retryable) || a.at - b.at)
    .slice(0, overflow);
  const keys = new Set(retired.map((claim) => claim.key));
  for (const key of keys) delete inflightMap[key];
  threadStore.data.messages = [...(threadStore.data.messages || []).filter((key) => !keys.has(key)), ...keys]
    .slice(-threadStore.options.messageLimit);
  return () => {
    for (const claim of retired) inflightMap[claim.key] = claim.raw;
    threadStore.data.messages = threadStore.data.messages.filter((key) => !keys.has(key));
  };
}

function turnActor(identity) {
  return identity?.userId ? `wecom-user:${identity.userId}` : "";
}

async function runPrompt(chatId, prompt, frame) {
  if (!prompt.trim()) {
    await replyText(frame, helpText());
    return;
  }
  const actorId = turnActor(incomingIdentity(frame.body));
  if (!actorId) throw new ApprovalOwnershipError("turn needs its initiating human");
  const inFlightPrompts = typeof inFlightPromptMessages !== "undefined" ? inFlightPromptMessages : null;
  const seenPrompts = typeof handledPromptMessages !== "undefined" ? handledPromptMessages : null;
  const promptDedupeKey = (inFlightPrompts || seenPrompts || typeof threadStore?.recordMessage === "function") && frame?.body?.msgid
    ? `${chatId}:${frame.body.msgid}`
    : null;
  if (promptDedupeKey) {
    const persistedMessages = Array.isArray(threadStore?.data?.messages) ? threadStore.data.messages : null;
    if (
      inFlightPrompts?.has(promptDedupeKey) ||
      seenPrompts?.has(promptDedupeKey) ||
      persistedMessages?.includes(promptDedupeKey)
    ) return;
    inFlightPrompts?.add(promptDedupeKey);
  }
  let reachedSubmission = false;
  let persistedPromptDedupe = false;
  let durablePrePostClaimed = false;
  const claimDurablePrePost = async (metadata = null) => {
    if (!promptDedupeKey) return true;
    const inflightMap = threadStore?.data?.inflight;
    if (inflightMap && typeof inflightMap === "object" && typeof threadStore?.save === "function") {
      if (!durablePrePostClaimed) {
        const persistedMessages = Array.isArray(threadStore?.data?.messages) ? threadStore.data.messages : null;
        if (persistedMessages?.includes(promptDedupeKey) || Object.hasOwn(inflightMap, promptDedupeKey)) {
          return false;
        }
        const restoreRetired = retireOldestClaims(inflightMap);
        inflightMap[promptDedupeKey] = metadata
          ? JSON.stringify({ at: Date.now(), ...metadata })
          : new Date().toISOString();
        try {
          await threadStore.save();
        } catch (saveError) {
          delete inflightMap[promptDedupeKey];
          restoreRetired();
          throw saveError;
        }
        durablePrePostClaimed = true;
        return true;
      }
      if (metadata && Object.hasOwn(inflightMap, promptDedupeKey)) {
        const previousValue = inflightMap[promptDedupeKey];
        inflightMap[promptDedupeKey] = JSON.stringify({ at: Date.now(), ...metadata });
        try {
          await threadStore.save();
        } catch (saveError) {
          inflightMap[promptDedupeKey] = previousValue;
          throw saveError;
        }
      }
      return true;
    }
    if (typeof threadStore?.claimMessage !== "function") return true;
    if (!durablePrePostClaimed) {
      const claim = await threadStore.claimMessage(promptDedupeKey);
      if (claim !== "new") return false;
      durablePrePostClaimed = true;
    }
    return true;
  };
  const releaseDurablePrePost = async () => {
    if (!promptDedupeKey || !durablePrePostClaimed) return;
    durablePrePostClaimed = false;
    if (threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
      delete threadStore.data.inflight[promptDedupeKey];
      if (typeof threadStore.save === "function") {
        await threadStore.save().catch(() => {});
      }
    }
  };
  const markPromptSubmitted = async () => {
    reachedSubmission = true;
    if (!promptDedupeKey || persistedPromptDedupe) return;
    persistedPromptDedupe = true;
    durablePrePostClaimed = false;
    if (seenPrompts) {
      seenPrompts.delete(promptDedupeKey);
      seenPrompts.add(promptDedupeKey);
      if (seenPrompts.size > 1000) {
        const oldest = seenPrompts.values().next().value;
        if (oldest !== undefined) seenPrompts.delete(oldest);
      }
    }
    if (threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey) &&
        typeof threadStore?.completeMessage === "function") {
      await threadStore.completeMessage(promptDedupeKey).catch(() => {});
    } else if (typeof threadStore?.recordMessage === "function") {
      await threadStore.recordMessage(promptDedupeKey).catch(() => {});
    }
  };
  try {
  const generations = typeof bindingGenerations !== "undefined" ? bindingGenerations : null;
  const admissionChains = typeof chatAdmissionChains !== "undefined" ? chatAdmissionChains : null;
  const observers = typeof activeObserverTurns !== "undefined" ? activeObserverTurns : null;
  const queuedThreadId = threadStore.data?.chats?.[chatId]?.threadId || null;
  const queuedGeneration = generations?.get(chatId) || 0;
  const threadChangedWhileQueued = () =>
    (generations && (generations.get(chatId) || 0) !== queuedGeneration) ||
    (queuedThreadId !== null && threadStore.data?.chats?.[chatId]?.threadId !== queuedThreadId);
  const switchedThreadReply =
    "This chat switched threads before your message was sent. Send it again to run on the current thread.";
  let releaseAdmission = null;
  if (admissionChains) {
    const previous = admissionChains.get(chatId) || Promise.resolve();
    let release;
    const current = new Promise((resolve) => { release = resolve; });
    admissionChains.set(chatId, current);
    await previous;
    releaseAdmission = () => {
      if (!release) return;
      const done = release;
      release = null;
      done();
      if (admissionChains.get(chatId) === current) admissionChains.delete(chatId);
    };
  }
  let state;
  let turnId;
  let sinceSeq;
  let deferredReply = null;
  let settleAfterReply = false;
  let skipPromptReply = false;
  let observerEntry = null;
  let isTerminalTurn = false;
  let deferMarkUntilStream = false;
  const admissionController = typeof AbortController === "function" ? new AbortController() : null;
  const admissionTimeoutMs = Number.isInteger(config.runtimeRequestTimeoutMs) &&
    config.runtimeRequestTimeoutMs >= 1 && config.runtimeRequestTimeoutMs <= 2_147_483_647
    ? config.runtimeRequestTimeoutMs
    : 15_000;
  const admissionTimer = admissionController ? setTimeout(() => admissionController.abort(), admissionTimeoutMs) : null;
  const admissionSignal = admissionController?.signal;
  try {
  admission: {
  const existingInflightRaw = promptDedupeKey && threadStore?.data?.inflight &&
    typeof threadStore.data.inflight === "object" &&
    Object.hasOwn(threadStore.data.inflight, promptDedupeKey)
    ? threadStore.data.inflight[promptDedupeKey]
    : null;
  let existingInflight = null;
  if (typeof existingInflightRaw === "string" && existingInflightRaw.startsWith("{")) {
    try { existingInflight = JSON.parse(existingInflightRaw); } catch {}
  }
  const hasTurnRecoveryClaim = Boolean(
    existingInflight?.kind === "turn" &&
    typeof existingInflight?.threadId === "string" &&
    typeof existingInflight?.operationKey === "string"
  );
  const handlePrePostThreadSwitch = async () => {
    if (hasTurnRecoveryClaim) {
      deferredReply = "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
    } else if (existingInflightRaw !== null) {
      await markPromptSubmitted();
      deferredReply = "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
    } else {
      await markPromptSubmitted();
      deferredReply = switchedThreadReply;
    }
  };
  if (threadChangedWhileQueued()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  state = await ensureThread(chatId, admissionSignal ? { signal: admissionSignal } : undefined);
  if (!state || threadChangedWhileQueued()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  const bindingGeneration = generations?.get(chatId) || 0;
  const sameBinding = () =>
    (!generations || (generations.get(chatId) || 0) === bindingGeneration) &&
    threadStore.data?.chats?.[chatId]?.threadId === state.threadId;
  const effectiveModel = state?.model || config.model;
  const detail = await runtimeJson(
    `/v1/threads/${encodeURIComponent(state.threadId)}`,
    admissionSignal ? { signal: admissionSignal } : undefined
  );
  if (!sameBinding()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  const activeBlock = activeTurnBlock(detail, state);
  const capabilities = typeof loadRuntimeCapabilities === "function"
    ? await loadRuntimeCapabilities(Math.min(admissionTimeoutMs, 5_000))
    : (typeof runtimeCapabilities !== "undefined" ? runtimeCapabilities : null);
  if (!sameBinding()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  const supportsOperationLookup = capabilities?.turn_operation_idempotency === true &&
    capabilities?.turn_operation_lookup === true;
  const shouldSendOperationKey = capabilities === null
    ? typeof loadRuntimeCapabilities === "function"
    : supportsOperationLookup;
  const operationKey = shouldSendOperationKey && typeof createHash === "function" && frame.body?.msgid
    ? createHash("sha256").update(`wecom:${chatId}:${state.threadId}:${frame.body.msgid}`).digest("hex")
    : null;
  let recoveredExistingTurn = null;
  let recoveredExistingSinceSeq = 0;
  if (existingInflightRaw !== null) {
    const boundThreadId = typeof existingInflight?.threadId === "string" ? existingInflight.threadId : null;
    const boundOpKey = typeof existingInflight?.operationKey === "string" ? existingInflight.operationKey : null;
    const retrySameThread = existingInflight?.kind === "turn" && Boolean(boundThreadId) && boundThreadId === state.threadId;
    if (existingInflight?.kind === "turn" && existingInflight?.accepted === true && boundThreadId && boundThreadId !== state.threadId) {
      skipPromptReply = true;
      break admission;
    }
    if (existingInflight?.kind === "turn" && boundThreadId && boundOpKey && supportsOperationLookup) {
      if (typeof existingInflight.actorId !== "string" || !existingInflight.actorId || existingInflight.actorId !== actorId) {
        deferredReply = "This interrupted message belongs to another sender and cannot be recovered.";
        break admission;
      }
      if (typeof threadStore?.ownershipPending === "function" && threadStore.ownershipPending(chatId, boundThreadId)) {
        deferredReply =
          "This message was interrupted while thread ownership is still settling; check /threads before retrying.";
        break admission;
      }
      if (typeof threadStore?.ownsThread === "function" && !threadStore.ownsThread(chatId, boundThreadId)) {
        await markPromptSubmitted();
        deferredReply = "This message belonged to a thread this chat no longer owns.";
        break admission;
      }
      const recController = typeof AbortController === "function" ? new AbortController() : null;
      const recTimer = recController ? setTimeout(() => recController.abort(), Math.min(admissionTimeoutMs, 5_000)) : null;
      let recStatus = null;
      let recTurn = null;
      try {
        const recovered = await runtimeJson(
          `/v1/threads/${encodeURIComponent(boundThreadId)}/turn-operations/${encodeURIComponent(boundOpKey)}`,
          recController ? { signal: recController.signal } : undefined
        );
        const candidate = recovered?.turn || recovered;
        if (typeof candidate?.id === "string" && candidate.id && (!candidate.thread_id || candidate.thread_id === boundThreadId)) {
          recTurn = candidate;
        } else {
          recStatus = "ambiguous";
        }
      } catch (recError) {
        if (recError?.status === 404) {
          recStatus = 404;
        } else if (recError?.status === 409) {
          recStatus = 409;
        } else {
          recStatus = "ambiguous";
        }
      } finally {
        if (recTimer) clearTimeout(recTimer);
      }
      if (recTurn) {
        const recTerminal = ["completed", "failed", "canceled", "interrupted"].includes(recTurn.status);
        const liveObserved = Boolean(
          observers?.get(chatId)?.threadId === state.threadId && observers?.get(chatId)?.turnId === recTurn.id
        );
        if (!sameBinding() || boundThreadId !== state.threadId) {
          if (promptDedupeKey && threadStore?.data?.inflight &&
              Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
            threadStore.data.inflight[promptDedupeKey] = JSON.stringify({
              kind: "turn",
              threadId: boundThreadId,
              operationKey: boundOpKey,
              actorId: existingInflight.actorId,
              originRecorded: existingInflight?.originRecorded === true,
              sinceSeq: Number.isInteger(existingInflight?.sinceSeq) && existingInflight.sinceSeq >= 0
                ? existingInflight.sinceSeq
                : 0,
              turnId: recTurn.id,
              accepted: true,
              retryable: true,
              at: Date.now()
            });
            if (typeof threadStore.save === "function") {
              await threadStore.save().catch(() => {});
            }
          }
          deferredReply = recTerminal
            ? `Turn ${recTurn.id} already ${recTurn.status}.`
            : `Your message was already accepted on thread ${boundThreadId} (turn ${recTurn.id}); check /threads instead of resending.`;
          break admission;
        }
        if (!liveObserved) {
          recoveredExistingTurn = recTurn;
          recoveredExistingSinceSeq = Number.isInteger(existingInflight?.sinceSeq) && existingInflight.sinceSeq >= 0
            ? existingInflight.sinceSeq
            : 0;
        } else {
          deferredReply = recTerminal
            ? `Turn ${recTurn.id} already ${recTurn.status}.`
            : `Turn ${recTurn.id} is already running.`;
          break admission;
        }
      } else if (recStatus === 409) {
        deferredReply = "This message is already being processed.";
        break admission;
      } else if (recStatus === 404 && !sameBinding()) {
        deferredReply =
          "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
        break admission;
      } else if (recStatus === 404 && retrySameThread) {
        durablePrePostClaimed = true;
      } else if (recStatus === "ambiguous") {
        deferredReply =
          "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
        break admission;
      } else {
        await markPromptSubmitted();
        deferredReply =
          "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
        break admission;
      }
    } else if (existingInflight?.kind === "turn" && boundThreadId && boundOpKey && capabilities === null) {
      deferredReply =
        "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
      break admission;
    } else {
      await markPromptSubmitted();
      deferredReply =
        "This message was interrupted before Runtime confirmed it; check /threads before retrying.";
      break admission;
    }
  }
  if (!recoveredExistingTurn && activeBlock) {
    if (existingInflightRaw !== null) {
      durablePrePostClaimed = false;
      deferredReply = activeBlock.message;
      break admission;
    }
    if (typeof patchTurnCursor === "function") {
      await patchTurnCursor(threadStore, chatId, state.threadId, activeBlock.turnId, {});
    }
    if (!sameBinding()) {
      await markPromptSubmitted();
      deferredReply = switchedThreadReply;
      break admission;
    }
    if (capabilities === null && frame.body?.msgid && typeof loadRuntimeCapabilities === "function") {
      deferredReply = activeBlock.message;
      break admission;
    }
    if (supportsOperationLookup && operationKey) {
      const checkController = typeof AbortController === "function" ? new AbortController() : null;
      const checkTimer = checkController ? setTimeout(() => checkController.abort(), Math.min(admissionTimeoutMs, 5_000)) : null;
      let operationExists = false;
      try {
        const existing = await runtimeJson(
          `/v1/threads/${encodeURIComponent(state.threadId)}/turn-operations/${encodeURIComponent(operationKey)}`,
          checkController ? { signal: checkController.signal } : undefined
        );
        const candidate = existing?.turn || existing;
        if (typeof candidate?.id === "string" && candidate.id && (!candidate.thread_id || candidate.thread_id === state.threadId)) {
          operationExists = true;
          await markPromptSubmitted();
          deferredReply = ["completed", "failed", "canceled", "interrupted"].includes(candidate.status)
            ? `Turn ${candidate.id} already ${candidate.status}.`
            : `Turn ${candidate.id} is already running.`;
        } else {
          operationExists = true;
          deferredReply = activeBlock.message;
        }
      } catch (lookupError) {
        if (lookupError?.status === 409) {
          operationExists = true;
          deferredReply = "This message is already being processed.";
        } else if (lookupError?.status !== 404) {
          operationExists = true;
          deferredReply = activeBlock.message;
        }
      } finally {
        if (checkTimer) clearTimeout(checkTimer);
      }
      if (operationExists) {
        break admission;
      }
      if (!sameBinding()) {
        await markPromptSubmitted();
        deferredReply = switchedThreadReply;
        break admission;
      }
    }
    // The turn is still running: forward the message as steering guidance
    // instead of dropping it. The steer may be dropped by the engine if the
    // turn moved on first; the Runtime reports that verdict.
    if (!await claimDurablePrePost({ kind: "steer", threadId: state.threadId, turnId: activeBlock.turnId })) break admission;
    if (!sameBinding()) {
      await markPromptSubmitted();
      deferredReply = switchedThreadReply;
      break admission;
    }
    const steerController = typeof AbortController === "function" ? new AbortController() : null;
    const steerTimer = steerController ? setTimeout(() => steerController.abort(), admissionTimeoutMs) : null;
    try {
      await runtimeJson(
        `/v1/threads/${encodeURIComponent(state.threadId)}/turns/${encodeURIComponent(activeBlock.turnId)}/steer`,
        { method: "POST", body: { prompt }, ...(steerController ? { signal: steerController.signal } : {}) }
      );
      await markPromptSubmitted();
      deferredReply = `[running] forwarded to the active turn: ${prompt.slice(0, 80)}`;
    } catch (steerError) {
      deferredReply = activeBlock.message;
      if (typeof steerError?.status !== "number" || steerError.status === 500 || steerError.status === 502 || steerError.status === 504) {
        await markPromptSubmitted();
      } else if (existingInflightRaw !== null) {
        durablePrePostClaimed = false;
        if (promptDedupeKey && threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
          threadStore.data.inflight[promptDedupeKey] = existingInflightRaw;
          if (typeof threadStore.save === "function") {
            await threadStore.save().catch(() => {});
          }
        }
      } else {
        await releaseDurablePrePost();
        settleAfterReply = true;
        deferredReply =
          "Your message could not be added to the active turn, so it did not run. Wait for the turn to finish or send /interrupt, then resend your message.";
      }
    } finally {
      if (steerTimer) clearTimeout(steerTimer);
    }
    break admission;
  }
  let turnResponse;
  let recoveredFromAmbiguousPost = false;
  let prePostTerminalTurnIds = new Set();
  const hasSavedTurnClaim = existingInflight?.kind === "turn" &&
    typeof existingInflight?.threadId === "string" &&
    existingInflight.threadId === state.threadId &&
    Number.isInteger(existingInflight?.sinceSeq) &&
    existingInflight.sinceSeq >= 0;
  if (recoveredExistingTurn) {
    sinceSeq = recoveredExistingSinceSeq;
    recoveredFromAmbiguousPost = true;
    turnResponse = { turn: recoveredExistingTurn };
  } else {
  const observedTurn = observers?.get(chatId);
  const observerOwnsActiveTurn = Boolean(
    state.activeTurnId &&
    observedTurn?.threadId === state.threadId &&
    observedTurn?.turnId === state.activeTurnId
  );
  if (state.activeTurnId && !observerOwnsActiveTurn) {
    if (typeof patchTurnCursor === "function") {
      await patchTurnCursor(threadStore, chatId, state.threadId, state.activeTurnId, { activeTurnId: null });
    } else if (threadStore.data?.chats?.[chatId]?.threadId === state.threadId &&
        threadStore.data?.chats?.[chatId]?.activeTurnId === state.activeTurnId) {
      await threadStore.patchChat(chatId, { activeTurnId: null });
    }
  }
  if (!sameBinding()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  sinceSeq = Number(detail.latest_seq || state.lastSeq || 0);
  prePostTerminalTurnIds = new Set(
    (Array.isArray(detail?.turns) ? detail.turns : [])
      .filter((turn) => ["completed", "failed", "canceled", "interrupted"].includes(turn?.status))
      .map((turn) => turn?.id)
      .filter(Boolean)
  );

  const persistedSinceSeq = hasSavedTurnClaim ? existingInflight.sinceSeq : sinceSeq;
  if (!await claimDurablePrePost({ kind: "turn", threadId: state.threadId, operationKey, actorId, sinceSeq: persistedSinceSeq })) break admission;
  if (!sameBinding()) {
    await handlePrePostThreadSwitch();
    break admission;
  }
  const postController = typeof AbortController === "function" ? new AbortController() : null;
  const postTimer = postController ? setTimeout(() => postController.abort(), admissionTimeoutMs) : null;
  try {
    turnResponse = await runtimeJson(
      `/v1/threads/${encodeURIComponent(state.threadId)}/turns`,
      {
        method: "POST",
        body: {
          prompt,
          input_summary: prompt.slice(0, 200),
          model: effectiveModel,
          mode: config.mode,
          allow_shell: config.allowShell,
          trust_mode: config.trustMode,
          auto_approve: config.autoApprove,
          ...(operationKey ? { operation_key: operationKey } : {})
        },
        ...(postController ? { signal: postController.signal } : {})
      }
    );
    if (!turnResponse || typeof turnResponse !== "object" || typeof turnResponse.turn?.id !== "string" || !turnResponse.turn.id) {
      throw new Error("Invalid Runtime turn receipt");
    }
    if (!operationKey) {
      await markPromptSubmitted();
    }
  } catch (error) {
    if (postTimer) clearTimeout(postTimer);
    const activeTurnConflict = error?.status === 409 && /has an active (?:turn|command)/i.test(String(error.message || ""));
    if (activeTurnConflict) {
      let recoveredFromConflict = null;
      let conflictInProgress = false;
      if (existingInflightRaw !== null && supportsOperationLookup && operationKey) {
        const conflictController = typeof AbortController === "function" ? new AbortController() : null;
        const conflictTimer = conflictController
          ? setTimeout(() => conflictController.abort(), Math.min(admissionTimeoutMs, 5_000))
          : null;
        try {
          const recovered = await runtimeJson(
            `/v1/threads/${encodeURIComponent(state.threadId)}/turn-operations/${encodeURIComponent(operationKey)}`,
            conflictController ? { signal: conflictController.signal } : undefined
          );
          const candidate = recovered?.turn || recovered;
          if (typeof candidate?.id === "string" && candidate.id && (!candidate.thread_id || candidate.thread_id === state.threadId)) {
            recoveredFromConflict = candidate;
          }
        } catch (lookupError) {
          if (lookupError?.status === 409) {
            conflictInProgress = true;
          }
        } finally {
          if (conflictTimer) clearTimeout(conflictTimer);
        }
      }
      if (recoveredFromConflict) {
        recoveredFromAmbiguousPost = true;
        turnResponse = { turn: recoveredFromConflict };
      } else if (existingInflightRaw !== null) {
        durablePrePostClaimed = false;
        if (promptDedupeKey && threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
          threadStore.data.inflight[promptDedupeKey] = existingInflightRaw;
          if (typeof threadStore.save === "function") {
            await threadStore.save().catch(() => {});
          }
        }
        deferredReply = conflictInProgress
          ? "This message is already being processed."
          : "This conversation is busy with another turn or command; could not confirm whether your message started. Check /threads before resending.";
        break admission;
      } else {
        await releaseDurablePrePost();
        settleAfterReply = true;
        deferredReply =
          "This conversation is busy with another turn or command. Wait for it to finish, then resend your message.";
        break admission;
      }
    } else {
    const ambiguousTransportError = typeof error?.status !== "number" || error.status === 500 || error.status === 502 || error.status === 504;
    if (!ambiguousTransportError) {
      if (existingInflightRaw !== null) {
        durablePrePostClaimed = false;
        if (promptDedupeKey && threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
          threadStore.data.inflight[promptDedupeKey] = existingInflightRaw;
          if (typeof threadStore.save === "function") {
            await threadStore.save().catch(() => {});
          }
        }
      } else {
        await releaseDurablePrePost();
      }
      throw error;
    }
    const uncertainReply =
      "Timed out waiting for Runtime to confirm your prompt; it may still be running. Check /threads before retrying.";
    if (!operationKey) {
      await markPromptSubmitted();
      deferredReply = uncertainReply;
      break admission;
    }
    const lookupDeadline = Date.now() + admissionTimeoutMs;
    let recoveredTurn = null;
    let lastLookupStatus = null;
    while (Date.now() < lookupDeadline) {
      const remainingMs = Math.max(1, lookupDeadline - Date.now());
      const lookupController = typeof AbortController === "function" ? new AbortController() : null;
      const lookupTimer = lookupController ? setTimeout(() => lookupController.abort(), remainingMs) : null;
      try {
        const recovered = await runtimeJson(
          `/v1/threads/${encodeURIComponent(state.threadId)}/turn-operations/${encodeURIComponent(operationKey)}`,
          lookupController ? { signal: lookupController.signal } : undefined
        );
        const candidate = recovered?.turn || recovered;
        if (typeof candidate?.id === "string" && candidate.id && (!candidate.thread_id || candidate.thread_id === state.threadId)) {
          recoveredTurn = candidate;
        } else {
          lastLookupStatus = "ambiguous";
        }
        break;
      } catch (lookupError) {
        if (lookupError?.status === 404) {
          lastLookupStatus = 404;
        } else if (lookupError?.status === 409) {
          lastLookupStatus = 409;
        } else {
          lastLookupStatus = "ambiguous";
          break;
        }
        const sleepMs = Math.min(100, lookupDeadline - Date.now());
        if (sleepMs <= 0) break;
        await new Promise((resolve) => setTimeout(resolve, sleepMs));
      } finally {
        if (lookupTimer) clearTimeout(lookupTimer);
      }
    }
    if (recoveredTurn) {
      if (!operationKey) {
        await markPromptSubmitted();
      }
      recoveredFromAmbiguousPost = true;
      turnResponse = { turn: recoveredTurn };
    } else {
      const keepForRecoveryLookup = (supportsOperationLookup || capabilities === null) && Boolean(operationKey);
      if (keepForRecoveryLookup) {
        if (promptDedupeKey && threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
          threadStore.data.inflight[promptDedupeKey] = JSON.stringify({
            kind: "turn",
            threadId: state.threadId,
            operationKey,
            actorId,
            sinceSeq: hasSavedTurnClaim ? existingInflight.sinceSeq : sinceSeq,
            retryable: true,
            at: Date.now()
          });
          if (typeof threadStore.save === "function") {
            await threadStore.save().catch(() => {});
          }
        }
      } else {
        await markPromptSubmitted();
      }
      deferredReply = uncertainReply;
      break admission;
    }
    }
  } finally {
    if (postTimer) clearTimeout(postTimer);
  }
  }

  turnId = turnResponse.turn?.id;
  const turnStatus = turnResponse.turn?.status;
  isTerminalTurn = ["completed", "failed", "canceled", "interrupted"].includes(turnStatus);
  if (hasSavedTurnClaim && (turnResponse.idempotent_replay === true || recoveredFromAmbiguousPost)) {
    sinceSeq = existingInflight.sinceSeq;
  }
  const recoveredPreExistingTerminal = recoveredFromAmbiguousPost && !hasSavedTurnClaim && Boolean(turnId) && prePostTerminalTurnIds.has(turnId);
  if (isTerminalTurn && ((!hasSavedTurnClaim && turnResponse.idempotent_replay === true) || recoveredPreExistingTerminal)) {
    await markPromptSubmitted();
    deferredReply = `Turn ${turnId || "(unknown)"} already ${turnStatus}.`;
    break admission;
  }
  const alreadyObserved = Boolean(
    turnId &&
    sameBinding() &&
    ((observers?.get(chatId)?.threadId === state.threadId && observers?.get(chatId)?.turnId === turnId) ||
      (!recoveredExistingTurn && !hasSavedTurnClaim && threadStore.data?.chats?.[chatId]?.activeTurnId === turnId))
  );
  if ((turnResponse.idempotent_replay === true || recoveredFromAmbiguousPost) && alreadyObserved) {
    if (isTerminalTurn) {
      await markPromptSubmitted();
    }
    deferredReply = `Turn ${turnId} is already running.`;
    break admission;
  }
  let originRecorded = existingInflight?.originRecorded === true;
  if (!isTerminalTurn && sameBinding()) {
    if (turnId && actorId && !(recoveredExistingTurn && originRecorded)) {
      await threadStore.recordTurnOrigin(chatId, state.threadId, turnId, actorId);
      originRecorded = true;
    }
    if (sameBinding()) {
      await threadStore.patchChat(chatId, {
        activeTurnId: turnId || null,
        lastSeq: sinceSeq,
        responseText: "",
        updatedAt: new Date().toISOString()
      });
    }
  }
  deferMarkUntilStream = Boolean(operationKey || recoveredExistingTurn) && Boolean(observers);
  if (deferMarkUntilStream && promptDedupeKey && threadStore?.data?.inflight &&
      Object.hasOwn(threadStore.data.inflight, promptDedupeKey)) {
    threadStore.data.inflight[promptDedupeKey] = JSON.stringify({
      kind: "turn",
      threadId: state.threadId,
      operationKey: operationKey || existingInflight?.operationKey || null,
      actorId: existingInflight?.actorId || actorId,
      originRecorded,
      sinceSeq,
      turnId,
      accepted: true,
      retryable: true,
      at: Date.now()
    });
    if (typeof threadStore.save === "function") {
      await threadStore.save().catch(() => {});
    }
  }
  if (!sameBinding()) {
    if (!deferMarkUntilStream && isTerminalTurn) {
      await markPromptSubmitted();
    }
    deferredReply = isTerminalTurn
      ? `Turn ${turnId || "(unknown)"} already ${turnStatus}.`
      : `Your message was already accepted on thread ${state.threadId} (turn ${turnId || "(unknown)"}); check /threads instead of resending.`;
    break admission;
  }
  if (!deferMarkUntilStream) {
    await markPromptSubmitted();
    if (!sameBinding()) {
      deferredReply = isTerminalTurn
        ? `Turn ${turnId || "(unknown)"} already ${turnStatus}.`
        : `Your message was already accepted on thread ${state.threadId} (turn ${turnId || "(unknown)"}); check /threads instead of resending.`;
      break admission;
    }
  }
  if (!isTerminalTurn && observers && turnId) {
    observerEntry = { threadId: state.threadId, turnId };
    observers.set(chatId, observerEntry);
  }
  }
  } finally {
    if (admissionTimer) clearTimeout(admissionTimer);
    releaseAdmission?.();
  }
  if (skipPromptReply) {
    if (observers && observerEntry && observers.get(chatId) === observerEntry) {
      observers.delete(chatId);
    }
    return;
  }
  if (deferredReply !== null) {
    if (observers && observerEntry && observers.get(chatId) === observerEntry) {
      observers.delete(chatId);
    }
    await replyText(frame, deferredReply);
    if (settleAfterReply) await markPromptSubmitted();
    return;
  }
  try {
    if (!isTerminalTurn) {
      try {
        await replyText(frame, `Started turn ${turnId || "(unknown)"}`);
      } catch (error) {
        console.error("Failed to send WeCom turn start notice", error);
      }
    }

    const streamOptions = (isTerminalTurn || deferMarkUntilStream)
      ? {
          skipApprovals: isTerminalTurn,
          onStreamProgress: deferMarkUntilStream ? markPromptSubmitted : undefined
        }
      : undefined;
    const streamCompleted = streamOptions
      ? await streamTurnEvents(chatId, frame, state.threadId, turnId, sinceSeq, streamOptions)
      : await streamTurnEvents(chatId, frame, state.threadId, turnId, sinceSeq);
    if (streamCompleted) {
      await threadStore.finishObservedTurn(chatId, state.threadId, turnId);
    }
  } finally {
    if (observers && observerEntry && observers.get(chatId) === observerEntry) {
      observers.delete(chatId);
    }
  }
  } finally {
    if (promptDedupeKey) {
      inFlightPrompts?.delete(promptDedupeKey);
      if (reachedSubmission && !persistedPromptDedupe) {
        await markPromptSubmitted();
      }
    }
  }
}

async function finishStream(streamer, frame, text) {
  const chunks = splitNonEmptyReply(text);
  const [first = "", ...rest] = chunks.length ? chunks : splitReply(text);
  try {
    await streamer.update(first, true);
  } catch {
    return replyText(frame, text);
  }
  await replyChunks(frame, rest);
}

async function streamTurnEvents(chatId, frame, threadId, turnId, sinceSeq, options = {}) {
  const streamer = createStreamReply(client, frame, { genId: () => generateReqId("stream") });
  let previewLimitReached = false;
  let streamProgressMarked = false;
  let turnEnded = false;
  let latestApprovalSeq = 0;
  const decidedApprovalIds = new Set();
  const snapshotTimeoutMs = Number.isInteger(config.runtimeRequestTimeoutMs) &&
    config.runtimeRequestTimeoutMs >= 1 && config.runtimeRequestTimeoutMs <= 2_147_483_647
    ? Math.min(config.runtimeRequestTimeoutMs, 5_000)
    : 5_000;
  const approvalAbort = typeof AbortController === "function" ? new AbortController() : null;
  const approvalChecks = new Set();
  const markStreamProgress = async () => {
    if (streamProgressMarked) return;
    streamProgressMarked = true;
    if (typeof options?.onStreamProgress === "function") {
      await options.onStreamProgress();
    }
  };
  let completed;
  try {
    completed = await observeTurn({
    fetchEvents: async (seq, signal) => {
      const response = await fetch(
        `${config.runtimeUrl}/v1/threads/${encodeURIComponent(threadId)}/events?since_seq=${seq}`,
        { headers: authHeaders(), signal }
      );
      if (
        response?.ok &&
        typeof Response === "function" &&
        typeof TransformStream === "function" &&
        typeof TextDecoder === "function" &&
        typeof response.body?.pipeThrough === "function"
      ) {
        const decoder = new TextDecoder();
        let carry = "";
        const inspectLine = (line) => {
          if (!line.startsWith("data:")) return;
          const raw = line.slice(5).trim();
          if (!raw || (!raw.includes("approval.decided") && !raw.includes("approval.timeout"))) return;
          try {
            const parsed = JSON.parse(raw);
            if (
              (parsed?.event === "approval.decided" || parsed?.event === "approval.timeout") &&
              (!parsed?.thread_id || parsed.thread_id === threadId) &&
              (!turnId || parsed?.turn_id === turnId)
            ) {
              const decidedId = parsed?.payload?.approval_id || parsed?.payload?.id;
              if (typeof decidedId === "string" && decidedId) {
                decidedApprovalIds.add(decidedId);
                if (pendingApprovals.get(chatId)?.approvalId === decidedId) {
                  pendingApprovals.delete(chatId);
                }
              }
            }
          } catch {}
        };
        const tap = new TransformStream({
          transform(chunk, controller) {
            const text = carry + decoder.decode(chunk, { stream: true });
            const lines = text.split("\n");
            carry = lines.pop() || "";
            for (const line of lines) inspectLine(line);
            controller.enqueue(chunk);
          },
          flush() {
            const tail = carry + decoder.decode();
            if (tail) inspectLine(tail);
          }
        });
        return new Response(response.body.pipeThrough(tap), {
          status: response.status,
          statusText: response.statusText,
          headers: response.headers
        });
      }
      return response;
    },
    threadId,
    turnId,
    sinceSeq,
    timeoutMs: config.turnTimeoutMs,
    saveCursor: (cursor) => patchTurnCursor(threadStore, chatId, threadId, turnId, cursor),
    onDelta: async (text) => {
      if (!previewLimitReached && String(text || "").trim().length > 0) {
        previewLimitReached = splitReply(text).length > 1;
        if (!previewLimitReached) await streamer.update(text, false).catch(() => {});
      }
      return text;
    },
    onApproval: (approval) => {
      if (options?.skipApprovals || turnEnded) return;
      const approvalId = approval.approval_id || approval.id;
      if (!approvalId || decidedApprovalIds.has(approvalId)) return;
      const myApprovalSeq = ++latestApprovalSeq;
      const isApprovalStillLive = () => {
        if (turnEnded || decidedApprovalIds.has(approvalId)) return false;
        const current = threadStore.data?.chats?.[chatId];
        return Boolean(turnId) &&
          current?.threadId === threadId &&
          (current?.activeTurnId === undefined || current?.activeTurnId === turnId);
      };
      if (!isApprovalStillLive()) return;
      const check = (async () => {
        if (typeof runtimeJson === "function") {
          let pendingList = null;
          let lastError = null;
          for (let attempt = 0; attempt < 3; attempt += 1) {
            if (!isApprovalStillLive()) return;
            const attemptController = typeof AbortController === "function" ? new AbortController() : null;
            const onOuterAbort = () => attemptController?.abort();
            if (attemptController && approvalAbort) {
              if (approvalAbort.signal.aborted) return;
              approvalAbort.signal.addEventListener("abort", onOuterAbort, { once: true });
            }
            const attemptTimer = attemptController
              ? setTimeout(() => attemptController.abort(), snapshotTimeoutMs)
              : null;
            try {
              const freshDetail = await runtimeJson(
                `/v1/threads/${encodeURIComponent(threadId)}`,
                attemptController ? { signal: attemptController.signal } : undefined
              );
              const rawPending = Array.isArray(freshDetail?.pending_approvals)
                ? freshDetail.pending_approvals
                : (Array.isArray(freshDetail?.thread?.pending_approvals) ? freshDetail.thread.pending_approvals : null);
              if (!rawPending) {
                throw new Error("Invalid Runtime thread detail: missing pending_approvals");
              }
              for (const entry of rawPending) {
                const entryId = entry?.id ?? entry?.approval_id;
                if (!entry || typeof entry !== "object" || typeof entryId !== "string" || !entryId || typeof entry.turn_id !== "string" || !entry.turn_id) {
                  throw new Error("Invalid Runtime thread detail: malformed pending_approvals entry");
                }
              }
              pendingList = rawPending;
              lastError = null;
              break;
            } catch (error) {
              lastError = error;
              if (attempt < 2 && isApprovalStillLive()) {
                await new Promise((resolve) => setTimeout(resolve, 50));
              }
            } finally {
              if (attemptTimer) clearTimeout(attemptTimer);
              if (attemptController && approvalAbort) {
                approvalAbort.signal.removeEventListener("abort", onOuterAbort);
              }
            }
          }
          if (lastError) {
            return;
          }
          const stillPending = pendingList.some((entry) =>
            (entry.id ?? entry.approval_id) === approvalId &&
            entry.turn_id === turnId
          );
          if (!stillPending) return;
        }
        if (!isApprovalStillLive()) return;
        if (myApprovalSeq === latestApprovalSeq) {
          pendingApprovals.set(chatId, {
            approvalId,
            toolName: approval.tool_name || "unknown",
            description: approval.description || "",
            timestamp: Date.now()
          });
        }
        await replyText(
          frame,
          [
            "审批请求",
            `tool=${approval.tool_name || "unknown"}`,
            `approval_id=${approvalId}`,
            approval.description || "",
            "",
            `回复 /allow ${approvalId}`,
            `回复 /deny ${approvalId}`,
            "也可以直接回复「允许」或「拒绝」"
          ]
            .filter(Boolean)
            .join("\n"),
          isApprovalStillLive
        );
      })()
        .catch(() => {})
        .finally(() => {
          approvalChecks.delete(check);
        });
      approvalChecks.add(check);
    },
    onTerminal: async (outcome) => {
      turnEnded = true;
      approvalAbort?.abort();
      const statusText = turnOutcomeText(outcome);
      const partial = outcome.status !== "completed" ? String(outcome.text || "").trim() : "";
      await finishStream(streamer, frame, partial ? `${partial}\n\n${statusText}` : statusText);
      await markStreamProgress();
    },
    onTimeout: async (text) => {
      turnEnded = true;
      approvalAbort?.abort();
      const notice = `Turn observation timed out after ${Math.round(config.turnTimeoutMs / 1000)}s.`;
      await finishStream(streamer, frame, [text, notice].filter(Boolean).join("\n\n"));
    }
  });
    if (!turnEnded && approvalChecks.size > 0) {
      let waitTimer = null;
      try {
        await Promise.race([
          Promise.allSettled([...approvalChecks]),
          new Promise((resolve) => {
            waitTimer = setTimeout(() => {
              turnEnded = true;
              approvalAbort?.abort();
              resolve();
            }, snapshotTimeoutMs);
          })
        ]);
      } finally {
        if (waitTimer) clearTimeout(waitTimer);
      }
    }
  } finally {
    turnEnded = true;
    approvalAbort?.abort();
  }
  return completed;
}

async function sendStatus(chatId, frame) {
  const [health, runtimeInfo, workspace] = await Promise.all([
    runtimeJson("/health", { auth: false }),
    runtimeJson("/v1/runtime/info"),
    runtimeJson("/v1/workspace/status")
  ]);
  await replyText(
    frame,
    [
      `runtime=${health.status || "unknown"}`,
      `version=${runtimeInfo.version || "unknown"}`,
      `bind=${runtimeInfo.bind_host}:${runtimeInfo.port}`,
      `auth_required=${runtimeInfo.auth_required}`,
      `workspace=${workspace.workspace}`,
      `git_repo=${workspace.git_repo}`,
      workspace.branch ? `branch=${workspace.branch}` : "",
      `staged=${workspace.staged} unstaged=${workspace.unstaged} untracked=${workspace.untracked}`
    ]
      .filter(Boolean)
      .join("\n")
  );
}

async function sendThreads(chatId, frame) {
  const threads = await listOwnedThreads(threadStore, runtimeJson, chatId);
  if (!threads.length) {
    await replyText(frame, "No threads started by this chat yet.");
    return;
  }
  await replyText(
    frame,
    threads
      .map((thread) => {
        const status = thread.latest_turn_status || "none";
        return `${thread.id} [${status}] ${thread.title || thread.preview || ""}`;
      })
      .join("\n")
  );
}

async function resumeThread(chatId, args, frame) {
  const threadId = args.trim();
  if (!threadId) {
    await replyText(frame, "Usage: /resume <thread_id>");
    return;
  }
  if (!threadStore.ownsThread(chatId, threadId)) {
    await replyText(frame, THREAD_NOT_OWNED_MESSAGE);
    return;
  }
  const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(threadId)}`);
  const existing = await threadStore.getChat(chatId);
  if (existing?.threadId === threadId) {
    await replyText(frame, `Resumed thread ${threadId}`);
    return;
  }
  if (typeof bindingGenerations !== "undefined") {
    bindingGenerations.set(chatId, (bindingGenerations.get(chatId) || 0) + 1);
  }
  await threadStore.setChat(chatId, {
    ...preservedChatStateFields(existing),
    threadId,
    lastSeq: Number(detail.latest_seq || 0),
    activeTurnId: null,
    updatedAt: new Date().toISOString()
  });
  if (typeof pendingApprovals !== "undefined") pendingApprovals.delete(chatId);
  await replyText(frame, `Resumed thread ${threadId}`);
}

async function interruptActiveTurn(chatId, frame) {
  const state = await threadStore.getChat(chatId);
  if (!state?.threadId) {
    await replyText(frame, "No runtime thread recorded for this chat.");
    return;
  }
  threadStore.requireOwnedThread(chatId, state.threadId);
  const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}`);
  const runningTurn = latestRunningTurn(detail);
  const turnId = runningTurn?.id || state.activeTurnId;
  if (!turnId) {
    await replyText(frame, "No active turn recorded for this chat.");
    return;
  }
  await runtimeJson(
    `/v1/threads/${encodeURIComponent(state.threadId)}/turns/${encodeURIComponent(turnId)}/interrupt`,
    { method: "POST" }
  );
  await patchTurnCursor(threadStore, chatId, state.threadId, turnId, {});
  await replyText(frame, `Interrupt requested for ${turnId}`);
}

async function compactThread(chatId, frame) {
  const state = await threadStore.getChat(chatId);
  if (!state?.threadId) {
    await replyText(frame, "No runtime thread recorded for this chat.");
    return;
  }
  threadStore.requireOwnedThread(chatId, state.threadId);
  try {
    const result = await runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}/compact`, {
      method: "POST",
      body: { reason: "phone bridge request" }
    });
    await replyText(frame, `Compaction started: ${result.turn?.id || "unknown turn"}`);
  } catch (error) {
    if (error?.status === 409 && /has an active (?:turn|command)/i.test(String(error.message || ""))) {
      await replyText(frame, "This conversation is busy with another turn or command. Wait for it to finish, or send /interrupt to stop a running turn, then send /compact again.");
      return;
    }
    throw error;
  }
}

async function decideApproval(chatId, action, frame) {
  const decision = action.decision;
  // WeCom approvals are text: a session-wide "remember" is never taken from
  // a chat message.
  const { approvalId } =
    action.approvalId != null ? action : parseApprovalDecisionArgs(action.args);
  const remember = false;
  if (!approvalId) {
    await replyText(frame, `Usage: /${decision} <approval_id>`);
    return false;
  }
  const validatedRuntimeJson = async (route, options) => {
    const data = await runtimeJson(route, options);
    if (!options?.method && route.startsWith("/v1/threads/")) {
      const rawPending = Array.isArray(data?.pending_approvals)
        ? data.pending_approvals
        : (Array.isArray(data?.thread?.pending_approvals) ? data.thread.pending_approvals : null);
      if (!rawPending) {
        throw new Error("Invalid Runtime thread detail: missing pending_approvals");
      }
      for (const entry of rawPending) {
        const entryId = entry?.id ?? entry?.approval_id;
        if (!entry || typeof entry !== "object" || typeof entryId !== "string" || !entryId || typeof entry.turn_id !== "string" || !entry.turn_id) {
          throw new Error("Invalid Runtime thread detail: malformed pending_approvals entry");
        }
      }
    }
    return data;
  };
  try {
    await decideRuntimeApproval(validatedRuntimeJson, { store: threadStore, chatId, actorId: turnActor(incomingIdentity(frame.body)), approvalId, decision, remember, ownsThread: (threadId) => threadStore.ownsThread(chatId, threadId) });
  } catch (error) {
    if (error instanceof ThreadOwnershipError) {
      await replyText(frame, THREAD_NOT_OWNED_MESSAGE);
      return false;
    }
    if (!(error instanceof ApprovalOwnershipError)) throw error;
    await replyText(frame, `Approval ${approvalId} is not waiting in this chat.`);
    return false;
  }

  await replyText(frame, `Approval ${approvalId}: ${decision}${remember ? " and remember" : ""}`);
  return true;
}

async function setChatModel(chatId, modelName, frame) {
  if (!modelName || modelName === "default") {
    await threadStore.patchChat(chatId, {
      model: null,
      updatedAt: new Date().toISOString()
    });
    await replyText(frame, `Reset per-chat model. Using bridge default: ${config.model}`);
    return;
  }
  await threadStore.patchChat(chatId, {
    model: modelName,
    updatedAt: new Date().toISOString()
  });
  await replyText(frame, `Per-chat model set to: ${modelName}`);
}
