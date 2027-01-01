import * as Lark from "@larksuiteoapi/node-sdk";

import {
  activeTurnBlock,
  commandAction,
  envFirst,
  helpText,
  incomingIdentity,
  isAllowed,
  latestRunningTurn,
  pairingRefusalText,
  postHasGroupPrefix,
  parseBool,
  parseCommand,
  parseList,
  parseApprovalDecisionArgs,
  parseTextContent,
  patchTurnCursor,
  preservedChatStateFields,
  splitMessage,
  FEISHU_MAX_TEXT_CHARS,
  stripGroupPrefix
} from "./lib.mjs";
import {
  ApprovalOwnershipError,
  createdByBridge,
  createRuntimeClient,
  decideApproval as decideRuntimeApproval,
  errorText,
  listOwnedThreads,
  settleLegacyOwners,
  THREAD_NOT_OWNED_MESSAGE,
  ThreadOwnershipError,
  ThreadStore as CoreThreadStore,
  splitAtCodePoint,
  observeTurn,
  turnOutcomeText
} from "../../bridge-core/src/lib.mjs";

class ThreadStore extends CoreThreadStore {
  constructor(filePath) {
    super(filePath, { messageLimit: 200 });
  }
}

const config = {
  appId: requiredEnv("FEISHU_APP_ID"),
  appSecret: requiredEnv("FEISHU_APP_SECRET"),
  domain: process.env.FEISHU_DOMAIN || "feishu",
  runtimeUrl: (envFirst(process.env, "CODEWHALE_RUNTIME_URL", "DEEPSEEK_RUNTIME_URL") || "http://127.0.0.1:7878").replace(/\/+$/, ""),
  runtimeToken: envFirst(process.env, "CODEWHALE_RUNTIME_TOKEN", "DEEPSEEK_RUNTIME_TOKEN") || requiredEnv("CODEWHALE_RUNTIME_TOKEN"),
  workspace: envFirst(process.env, "CODEWHALE_WORKSPACE", "DEEPSEEK_WORKSPACE") || process.cwd(),
  model: envFirst(process.env, "CODEWHALE_MODEL", "DEEPSEEK_MODEL") || "auto",
  mode: envFirst(process.env, "CODEWHALE_MODE", "DEEPSEEK_MODE") || "agent",
  allowShell: parseBool(envFirst(process.env, "CODEWHALE_ALLOW_SHELL", "DEEPSEEK_ALLOW_SHELL"), true),
  trustMode: parseBool(envFirst(process.env, "CODEWHALE_TRUST_MODE", "DEEPSEEK_TRUST_MODE"), false),
  autoApprove: parseBool(envFirst(process.env, "CODEWHALE_AUTO_APPROVE", "DEEPSEEK_AUTO_APPROVE"), false),
  allowlist: parseList(envFirst(process.env, "CODEWHALE_CHAT_ALLOWLIST", "DEEPSEEK_CHAT_ALLOWLIST")),
  allowUnlisted: parseBool(envFirst(process.env, "CODEWHALE_ALLOW_UNLISTED", "DEEPSEEK_ALLOW_UNLISTED"), false),
  threadMapPath:
    process.env.FEISHU_THREAD_MAP_PATH ||
    "/var/lib/codewhale-feishu-bridge/thread-map.json",
  allowGroups: parseBool(process.env.FEISHU_ALLOW_GROUPS, false),
  requirePrefixInGroup: parseBool(process.env.FEISHU_REQUIRE_PREFIX_IN_GROUP, true),
  groupPrefix: process.env.FEISHU_GROUP_PREFIX || "/ds",
  maxReplyChars: clampReplyChars(process.env.FEISHU_MAX_REPLY_CHARS, 3500, FEISHU_MAX_TEXT_CHARS),
  turnTimeoutMs: Number(envFirst(process.env, "CODEWHALE_TURN_TIMEOUT_MS", "DEEPSEEK_TURN_TIMEOUT_MS") || 900000)
};

const { runtimeJson, authHeaders } = createRuntimeClient(config);

const sdkLogger = Object.fromEntries(["error", "warn", "info", "debug", "trace"].map(
  (level) => [level, (...parts) => console[level](`[${level}]:`, ...parts.map(errorText))]
));

const sdkConfig = {
  logger: sdkLogger,
  appId: config.appId,
  appSecret: config.appSecret,
  domain: resolveLarkDomain(config.domain)
};

const client = new Lark.Client(sdkConfig);
const wsClient = new Lark.WSClient({
  ...sdkConfig,
  loggerLevel: Lark.LoggerLevel?.info
});

const FEISHU_SYSTEM_PROMPT =
  "You are being controlled from a Feishu/Lark phone chat. Keep status updates concise. Ask for tool approvals when needed; do not assume mobile messages imply blanket approval.";

const threadStore = await ThreadStore.open(config.threadMapPath);
const activeTurnTasks = new Map();
const seenReplyOnlyMessages = new Set();
await settleLegacyOwners(
  threadStore,
  runtimeJson,
  (thread) => createdByBridge(thread, { systemPrompt: FEISHU_SYSTEM_PROMPT, workspace: config.workspace }),
  { onSettled: (settledThreadIds) => reattachActiveTurns(settledThreadIds) }
);

const dispatcher = new Lark.EventDispatcher({ logger: sdkLogger }).register({
  "im.message.receive_v1": async (data) => {
    void handleIncomingMessage(data).catch((error) => {
      console.error("failed to handle incoming Feishu message", errorText(error));
    });
  }
});

console.log("Starting Codewhale Feishu bridge");
console.log(`Runtime: ${config.runtimeUrl}`);
console.log(`Workspace: ${config.workspace}`);
if (!config.allowlist.length && !config.allowUnlisted) {
  console.log("No allowlist configured. Incoming chats will receive their IDs and be refused.");
}

wsClient.start({ eventDispatcher: dispatcher });
void reattachActiveTurns().catch((error) => {
  console.error("failed to reattach active Feishu bridge turns", errorText(error));
});

async function handleIncomingMessage(event) {
  const identity = incomingIdentity(event);
  if (!identity.chatId || !identity.messageId) return;

  const isNonText = Boolean(identity.messageType && identity.messageType !== "text");
  let scoped = null;
  if (isNonText) {
    if (identity.chatType !== "p2p") {
      if (!config.allowGroups) return;
      const hasPrefix = identity.messageType === "post" &&
        postHasGroupPrefix(event.message?.content, config.groupPrefix);
      if (config.requirePrefixInGroup && !hasPrefix) return;
    }
  } else {
    const rawText = parseTextContent(event.message?.content || "");
    scoped = stripGroupPrefix(rawText, {
      chatType: identity.chatType,
      requirePrefix: config.requirePrefixInGroup,
      prefix: config.groupPrefix
    });
    if (!scoped.accepted) return;
  }

  const replyOptions = { replyToMessageId: identity.messageId };
  const sendReplyOnly = async (text) => {
    const legacyInflight = Boolean(
      threadStore?.data?.inflight && Object.hasOwn(threadStore.data.inflight, identity.messageId)
    );
    if (!legacyInflight && threadStore?.data?.messages?.includes(identity.messageId)) return;
    const seen = typeof seenReplyOnlyMessages !== "undefined" ? seenReplyOnlyMessages : null;
    if (seen?.has(identity.messageId)) return;
    seen?.add(identity.messageId);
    if (seen && seen.size > 500) {
      const oldest = seen.values().next().value;
      if (oldest !== undefined) seen.delete(oldest);
    }
    try {
      await sendText(identity.chatId, text, replyOptions);
      if (legacyInflight && typeof threadStore.completeMessage === "function") {
        await threadStore.completeMessage(identity.messageId);
      }
    } catch (error) {
      seen?.delete(identity.messageId);
      throw error;
    }
  };

  if (identity.chatType !== "p2p" && !config.allowGroups) {
    await sendReplyOnly(
      "Group chat control is disabled for this bridge. DM the bot, or set FEISHU_ALLOW_GROUPS=true and allowlist this chat."
    );
    return;
  }

  if (!isAllowed(identity, config.allowlist, config.allowUnlisted)) {
    await sendReplyOnly(pairingRefusalText(identity));
    return;
  }

  if (isNonText) {
    await sendReplyOnly("Only text messages are supported in this first bridge.");
    return;
  }

  await threadStore.handleMessageOnce(identity.messageId, async () => {
    // Only an admitted sender may change delivery/recovery provenance.
    const { chatId, chatType, openId, unionId, userId } = identity;
    await threadStore.patchChat(chatId, {
      authorizedIdentity: { chatId, chatType, openId, unionId, userId },
      replyToMessageId: identity.messageId,
      updatedAt: new Date().toISOString()
    });

    const command = parseCommand(scoped.text);
    try {
      await handleCommand(identity.chatId, command, identity);
    } catch (error) {
      if (!(error instanceof ThreadOwnershipError)) throw error;
      await sendText(identity.chatId, THREAD_NOT_OWNED_MESSAGE, replyOptions);
    }
  }, () => sendText(
    identity.chatId,
    "The bridge was interrupted while handling this message. Check /status before sending it again.",
    replyOptions
  ));
}

async function handleCommand(chatId, command, identity) {
  const action = commandAction(command);
  switch (action.kind) {
    case "help":
      await sendText(chatId, helpText());
      return;
    case "status":
      await sendStatus(chatId);
      return;
    case "threads":
      await sendThreads(chatId);
      return;
    case "new_thread": {
      const state = await ensureThread(chatId, { forceNew: true });
      await sendText(chatId, `Created thread ${state.threadId}`);
      return;
    }
    case "resume":
      await resumeThread(chatId, action.threadId);
      return;
    case "interrupt":
      await interruptActiveTurn(chatId);
      return;
    case "compact":
      await compactThread(chatId, identity);
      return;
    case "approval":
      await decideApproval(chatId, action, identity);
      return;
    case "set_model":
      await setChatModel(chatId, action.modelName);
      return;
    case "prompt":
      await runPrompt(chatId, action.prompt, identity);
      return;
    default:
      await sendText(chatId, helpText());
  }
}

async function ensureThread(chatId, { forceNew = false, signal = null, task = null } = {}) {
  const existing = await threadStore.getChat(chatId);
  if (existing?.threadId && !forceNew) {
    threadStore.requireOwnedThread(chatId, existing.threadId);
    return existing;
  }

  // Use per-chat model if set, fall back to bridge-level default.
  // / 优先使用 per-chat 模型（/model 命令设置），否则用桥接级别的默认模型。
  const effectiveModel = existing?.model || config.model;

  const thread = await runtimeJson("/v1/threads", {
    method: "POST",
    ...(signal ? { signal } : {}),
    body: {
      model: effectiveModel,
      workspace: config.workspace,
      mode: config.mode,
      allow_shell: config.allowShell,
      trust_mode: config.trustMode,
      auto_approve: config.autoApprove,
      archived: false,
      system_prompt: FEISHU_SYSTEM_PROMPT
    }
  });
  if (signal?.aborted) return null;

  const state = {
    ...preservedChatStateFields(existing),
    threadId: thread.id,
    lastSeq: 0,
    activeTurnId: null,
    activeReplyToMessageId: null,
    responseText: "",
    updatedAt: new Date().toISOString()
  };
  await threadStore.recordThreadOwner(chatId, thread.id);
  if (signal?.aborted) return null;
  const previousTask = forceNew && typeof activeTurnTasks !== "undefined"
    ? activeTurnTasks.get(chatId)
    : null;
  if (previousTask) {
    previousTask.controller?.abort();
    if (activeTurnTasks.get(chatId) === previousTask) {
      activeTurnTasks.delete(chatId);
    }
  }
  if (task && !forceNew) {
    task.threadId = thread.id;
    task.observing = true;
  }
  await threadStore.setChat(chatId, state);
  return state;
}

function turnActor(identity) {
  for (const kind of ["openId", "userId", "unionId"]) {
    if (identity?.[kind]) return `feishu-${kind}:${identity[kind]}`;
  }
  return "";
}

async function runPrompt(chatId, prompt, identity) {
  const replyTarget = identity?.messageId || null;
  if (!prompt.trim()) {
    await sendText(chatId, helpText(), replyTarget ? { replyToMessageId: replyTarget } : undefined);
    return;
  }
  const actorId = turnActor(identity);
  if (!actorId) throw new ApprovalOwnershipError("turn needs its initiating human");
  const hasTasks = typeof activeTurnTasks !== "undefined";
  if (hasTasks && activeTurnTasks.has(chatId)) {
    await sendText(
      chatId,
      "This chat already has an active turn or pending reply delivery. Wait for it to finish or send /interrupt.",
      replyTarget ? { replyToMessageId: replyTarget } : undefined
    );
    return;
  }
  const controller = typeof AbortController === "function" ? new AbortController() : null;
  const task = { chatId, threadId: null, observing: false, controller };
  if (hasTasks) activeTurnTasks.set(chatId, task);
  try {
    const state = await ensureThread(chatId, { signal: controller?.signal || null, task });
    if (!state || controller?.signal.aborted) return;
    task.threadId = state.threadId;
    const turnReplyToMessageId = replyTarget || state?.replyToMessageId || null;
    const deliveryOptions = { replyToMessageId: turnReplyToMessageId };
    if (state?.activeTurnId) {
      await sendText(
        chatId,
        `Thread already has active turn ${state.activeTurnId} pending delivery. Wait for it to finish or send /interrupt.`,
        deliveryOptions
      );
      return;
    }
    // Use per-chat model for this turn (may differ from the thread's
    // creation model if the user ran /model after the thread was created).
    // / 使用 per-chat 模型执行本轮对话（如果用户在创建线程后切换过模型）。
    const effectiveModel = state?.model || config.model;
    task.observing = true;
    const detail = await runtimeJson(
      `/v1/threads/${encodeURIComponent(state.threadId)}`,
      controller ? { signal: controller.signal } : undefined
    );
    if (controller?.signal.aborted) return;
    const activeBlock = activeTurnBlock(detail, state);
    if (activeBlock) {
      await sendText(chatId, activeBlock.message, deliveryOptions);
      return;
    }
    const sinceSeq = Number(detail.latest_seq || state.lastSeq || 0);

    let turnResponse;
    try {
      turnResponse = await runtimeJson(
        `/v1/threads/${encodeURIComponent(state.threadId)}/turns`,
        {
          method: "POST",
          ...(controller ? { signal: controller.signal } : {}),
          body: {
            prompt,
            input_summary: prompt.slice(0, 200),
            model: effectiveModel,
            mode: config.mode,
            allow_shell: config.allowShell,
            trust_mode: config.trustMode,
            auto_approve: config.autoApprove
          }
        }
      );
    } catch (error) {
      if (error?.status === 409 && /has an active (?:turn|command)/i.test(String(error.message || ""))) {
        if (controller?.signal.aborted) return;
        await sendText(
          chatId,
          "This thread is busy with another turn or command. Wait for it to finish, then resend your message.",
          deliveryOptions
        );
        return;
      }
      throw error;
    }

    const turnId = turnResponse.turn?.id;
    const isCurrentTask = () =>
      !controller?.signal.aborted &&
      (!hasTasks || activeTurnTasks.get(chatId) === task) &&
      (threadStore.data?.chats?.[chatId]?.threadId ?? state.threadId) === state.threadId;
    if (!isCurrentTask()) return;
    // A turn the Runtime accepted keeps streaming even when its origin cannot be
    // recorded; its approvals then fail closed and are decided from the TUI.
    if (turnId && actorId) {
      await threadStore.recordTurnOrigin(chatId, state.threadId, turnId, actorId);
    }
    if (!isCurrentTask()) return;
    await threadStore.patchChat(chatId, {
      activeTurnId: turnId || null,
      activeReplyToMessageId: turnReplyToMessageId,
      lastSeq: sinceSeq,
      responseText: "",
      updatedAt: new Date().toISOString()
    });
    if (!isCurrentTask()) return;
    try {
      await sendText(chatId, `Started turn ${turnId || "(unknown)"}`, deliveryOptions);
    } catch (error) {
      console.error("failed to send Feishu turn start notice", errorText(error));
    }

    if (!isCurrentTask()) return;
    if (await streamTurnEvents(chatId, state.threadId, turnId, sinceSeq, { ...deliveryOptions, ...(controller ? { signal: controller.signal } : {}) })) {
      await threadStore.finishObservedTurn(chatId, state.threadId, turnId);
    }
  } catch (error) {
    const aborted = error?.name === "AbortError" || error?.cause?.name === "AbortError";
    if (!controller?.signal.aborted || !aborted) throw error;
  } finally {
    if (hasTasks && activeTurnTasks.get(chatId) === task) activeTurnTasks.delete(chatId);
  }
}

async function reattachActiveTurns(onlyThreadIds = null, noticePrefix = "Bridge restarted. ") {
  const tasks = typeof activeTurnTasks === "undefined" ? null : activeTurnTasks;
  const recoveries = [];
  for (const [chatId, state] of threadStore.listChats()) {
    if (!state?.threadId || !state.activeTurnId) continue;
    if (onlyThreadIds && !onlyThreadIds.has(state.threadId)) continue;
    const identity = state.authorizedIdentity;
    if (!identity || identity.chatId !== chatId ||
        !["p2p", "group"].includes(identity.chatType) ||
        (identity.chatType !== "p2p" && !config.allowGroups) ||
        !isAllowed(identity, config.allowlist, config.allowUnlisted)) continue;
    if (threadStore.ownershipPending(chatId, state.threadId)) continue;
    if (!threadStore.ownsThread(chatId, state.threadId)) {
      recoveries.push(
        patchTurnCursor(threadStore, chatId, state.threadId, state.activeTurnId, {
          activeTurnId: null,
          activeReplyToMessageId: null
        }).catch((error) => {
          console.error(`failed to clear unowned Feishu turn ${state.activeTurnId} for ${chatId}`, errorText(error));
        })
      );
      continue;
    }
    if (tasks?.has(chatId)) continue;

    const threadId = state.threadId;
    const turnId = state.activeTurnId;
    const sinceSeq = Number(state.lastSeq || 0);
    const replyToMessageId = state.activeReplyToMessageId ?? state.replyToMessageId ?? null;
    const deliveryOptions = { replyToMessageId };
    const controller = typeof AbortController === "function" ? new AbortController() : null;
    const task = { threadId, turnId, observing: true, controller };
    tasks?.set(chatId, task);
    recoveries.push((async () => {
      try {
        const detail = await runtimeJson(
          `/v1/threads/${encodeURIComponent(threadId)}`,
          controller ? { signal: controller.signal } : undefined
        );
        if (controller?.signal.aborted) return;
        const turns = Array.isArray(detail?.turns) ? detail.turns : null;
        const savedTurn = turns ? turns.find((turn) => turn?.id === turnId) || null : null;
        if (turns && !savedTurn) {
          try {
            await sendText(
              chatId,
              `${noticePrefix}Recorded turn ${turnId} was not found on ${threadId}.`,
              deliveryOptions
            );
          } catch (error) {
            console.error(`failed to send Feishu missing turn notice for ${chatId}`, errorText(error));
          }
          if (controller?.signal.aborted) return;
          await patchTurnCursor(threadStore, chatId, threadId, turnId, {
            activeTurnId: null,
            activeReplyToMessageId: null,
            lastSeq: Number(detail.latest_seq || sinceSeq || 0),
            responseText: ""
          });
          return;
        }

        const isRunning = !savedTurn || ["queued", "in_progress"].includes(savedTurn.status);
        if (isRunning) {
          try {
            await sendText(
              chatId,
              `${noticePrefix}Reattaching to active turn ${turnId} from seq ${sinceSeq}.`,
              deliveryOptions
            );
          } catch (error) {
            console.error(`failed to send Feishu reattach notice for ${chatId}`, errorText(error));
          }
          if (controller?.signal.aborted) return;
        }

        const latestSeq = detail?.latest_seq != null ? Number(detail.latest_seq) : null;
        const hasReplayEvents = isRunning || latestSeq === null || latestSeq > sinceSeq;
        let completed = false;
        if (hasReplayEvents) {
          completed = await streamTurnEvents(chatId, threadId, turnId, sinceSeq, {
            ...deliveryOptions,
            ...(controller ? { signal: controller.signal } : {})
          });
          if (controller?.signal.aborted) return;
        }
        if (!completed && savedTurn && !isRunning) {
          const current = await threadStore.getChat(chatId);
          if (current?.threadId === threadId && current?.activeTurnId === turnId) {
            const fallbackText = turnOutcomeText({
              status: savedTurn.status,
              text: current.responseText || "",
              error: savedTurn.error || ""
            });
            await sendText(chatId, fallbackText, deliveryOptions);
            completed = true;
          }
        }
        if (completed) {
          await patchTurnCursor(threadStore, chatId, threadId, turnId, {
            activeTurnId: null,
            activeReplyToMessageId: null,
            responseText: ""
          });
        }
      } catch (error) {
        const aborted = error?.name === "AbortError" || error?.cause?.name === "AbortError";
        if (!controller?.signal.aborted || !aborted) {
          console.error(`failed to reattach Feishu turn ${turnId} for ${chatId}`, errorText(error));
        }
      } finally {
        if (tasks?.get(chatId) === task) tasks.delete(chatId);
      }
    })());
  }
  await Promise.all(recoveries);
}

async function streamTurnEvents(chatId, threadId, turnId, sinceSeq, options = {}) {
  let sentProgressAt = Date.now();
  let terminalDelivered = false;
  const current = await threadStore.getChat(chatId);
  const replyToMessageId = Object.prototype.hasOwnProperty.call(options || {}, "replyToMessageId")
    ? (options.replyToMessageId || null)
    : (current?.activeReplyToMessageId ?? current?.replyToMessageId ?? null);
  const deliveryOptions = { replyToMessageId };
  const initialResponseText =
    current?.threadId === threadId && current?.activeTurnId === turnId
      ? (current.responseText || "")
      : "";
  const externalSignal = options.signal || null;
  let cleanupSignal = null;
  try {
    return await observeTurn({
      fetchEvents: (seq, signal) => {
        cleanupSignal?.();
        cleanupSignal = null;
        let fetchSignal = signal;
        if (externalSignal && typeof AbortController === "function") {
          const combined = new AbortController();
          const abortCombined = () => combined.abort();
          if (signal.aborted || externalSignal.aborted) {
            combined.abort();
          } else {
            signal.addEventListener("abort", abortCombined, { once: true });
            externalSignal.addEventListener("abort", abortCombined, { once: true });
            cleanupSignal = () => {
              signal.removeEventListener("abort", abortCombined);
              externalSignal.removeEventListener("abort", abortCombined);
            };
          }
          fetchSignal = combined.signal;
        }
        return fetch(
          `${config.runtimeUrl}/v1/threads/${encodeURIComponent(threadId)}/events?since_seq=${seq}`,
          {
            headers: authHeaders(),
            signal: fetchSignal
          }
        );
      },
      threadId,
      turnId,
      sinceSeq,
      responseText: initialResponseText,
      timeoutMs: config.turnTimeoutMs,
      saveCursor: (cursor) => patchTurnCursor(
        threadStore,
        chatId,
        threadId,
        turnId,
        terminalDelivered
          ? { ...cursor, activeTurnId: null, activeReplyToMessageId: null }
          : cursor
      ),
      onDelta: async (text) => {
        if (externalSignal?.aborted) return text;
        const now = Date.now();
        if (text.length <= config.maxReplyChars || now - sentProgressAt <= 15000) return text;
        const [head, rest] = splitAtCodePoint(text, config.maxReplyChars);
        await sendText(chatId, head, deliveryOptions);
        sentProgressAt = now;
        return rest;
      },
      onApproval: (approval) => {
        if (externalSignal?.aborted) return;
        return sendText(
          chatId,
          [
            "Approval required",
            `tool=${approval.tool_name || "unknown"}`,
            `approval_id=${approval.approval_id || approval.id}`,
            approval.description || "",
            "",
            `Reply /allow ${approval.approval_id || approval.id}`,
            `Reply /deny ${approval.approval_id || approval.id}`
          ]
            .filter(Boolean)
            .join("\n"),
          deliveryOptions
        );
      },
      onTerminal: async (outcome) => {
        if (externalSignal?.aborted) return;
        await sendText(chatId, turnOutcomeText(outcome), deliveryOptions);
        terminalDelivered = true;
      },
      onTimeout: () => {
        if (externalSignal?.aborted) return;
        return sendText(
          chatId,
          `Turn observation timed out after ${Math.round(config.turnTimeoutMs / 1000)}s.`,
          deliveryOptions
        );
      }
    });
  } finally {
    cleanupSignal?.();
  }
}

async function sendStatus(chatId) {
  const [health, runtimeInfo, workspace] = await Promise.all([
    runtimeJson("/health", { auth: false }),
    runtimeJson("/v1/runtime/info"),
    runtimeJson("/v1/workspace/status")
  ]);
  await sendText(
    chatId,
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

async function sendThreads(chatId) {
  const threads = await listOwnedThreads(threadStore, runtimeJson, chatId);
  if (!threads.length) {
    await sendText(chatId, "No threads started by this chat yet.");
    return;
  }
  await sendText(
    chatId,
    threads
      .map((thread) => {
        const status = thread.latest_turn_status || "none";
        return `${thread.id} [${status}] ${thread.title || thread.preview || ""}`;
      })
      .join("\n")
  );
}

async function resumeThread(chatId, args) {
  const threadId = args.trim();
  if (!threadId) {
    await sendText(chatId, "Usage: /resume <thread_id>");
    return;
  }
  if (!threadStore.ownsThread(chatId, threadId)) {
    await sendText(chatId, THREAD_NOT_OWNED_MESSAGE);
    return;
  }
  const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(threadId)}`);
  const existing = await threadStore.getChat(chatId);
  const previousTask = typeof activeTurnTasks !== "undefined"
    ? activeTurnTasks.get(chatId)
    : null;
  if (existing?.threadId === threadId && previousTask?.observing && previousTask.threadId === threadId) {
    await sendText(chatId, `Resumed thread ${threadId}`);
    return;
  }
  if (previousTask) {
    previousTask.controller?.abort();
    if (activeTurnTasks.get(chatId) === previousTask) {
      activeTurnTasks.delete(chatId);
    }
  }
  await threadStore.setChat(chatId, {
    ...preservedChatStateFields(existing),
    threadId,
    lastSeq: Number(detail.latest_seq || 0),
    activeTurnId: null,
    activeReplyToMessageId: null,
    responseText: "",
    updatedAt: new Date().toISOString()
  });
  await sendText(chatId, `Resumed thread ${threadId}`);
}

async function interruptActiveTurn(chatId) {
  const state = await threadStore.getChat(chatId);
  if (!state?.threadId) {
    await sendText(chatId, "No runtime thread recorded for this chat.");
    return;
  }
  threadStore.requireOwnedThread(chatId, state.threadId);
  const detail = await runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}`);
  const runningTurn = latestRunningTurn(detail);
  const turnId = state.activeTurnId || runningTurn?.id;
  if (!turnId) {
    await sendText(chatId, "No active turn recorded for this chat.");
    return;
  }
  try {
    await runtimeJson(
      `/v1/threads/${encodeURIComponent(state.threadId)}/turns/${encodeURIComponent(
        turnId
      )}/interrupt`,
      { method: "POST" }
    );
  } catch (error) {
    if (error?.status !== 409 || !/No active turn|is not active|is not loaded/i.test(String(error.message || ""))) {
      throw error;
    }
    let unconfirmed = false;
    if (state.activeTurnId) {
      if (!activeTurnTasks.has(chatId)) await reattachActiveTurns(new Set([state.threadId]), "");
      const chat = await threadStore.getChat(chatId);
      if (chat?.threadId !== state.threadId) return;
      unconfirmed = chat.activeTurnId === turnId;
    }
    let unchecked = false;
    if (!unconfirmed) {
      try {
        const latest = await runtimeJson(`/v1/threads/${encodeURIComponent(state.threadId)}`);
        unconfirmed = latestRunningTurn(latest)?.id === turnId;
      } catch (readError) {
        console.warn(`failed to check Feishu turn ${turnId} after an interrupt conflict`, errorText(readError));
        unchecked = true;
      }
      if ((await threadStore.getChat(chatId))?.threadId !== state.threadId) return;
    }
    await sendText(
      chatId,
      unchecked
        ? `Turn ${turnId} could not be interrupted, and the runtime could not be checked just now. Send /interrupt to try again.`
        : unconfirmed
        ? `Turn ${turnId} could not be interrupted, and its result is not confirmed yet. Send /interrupt to try again, or /new to start over.`
        : `Turn ${turnId} is no longer running.`,
      { replyToMessageId: state.replyToMessageId || null }
    );
    return;
  }
  await patchTurnCursor(threadStore, chatId, state.threadId, turnId, {});
  await sendText(chatId, `Interrupt requested for ${turnId}`);
}

async function compactThread(chatId, identity = null) {
  const deliveryOptions = identity?.messageId ? { replyToMessageId: identity.messageId } : undefined;
  const current = await threadStore.getChat(chatId);
  if ((typeof activeTurnTasks !== "undefined" && activeTurnTasks.has(chatId)) || current?.activeTurnId) {
    await sendText(
      chatId,
      "This chat already has an active turn or pending reply delivery. Wait for it to finish or send /interrupt.",
      deliveryOptions
    );
    return;
  }
  if (!current?.threadId) {
    await sendText(chatId, "No runtime thread recorded for this chat.", deliveryOptions);
    return;
  }
  threadStore.requireOwnedThread(chatId, current.threadId);
  try {
    const result = await runtimeJson(`/v1/threads/${encodeURIComponent(current.threadId)}/compact`, {
      method: "POST",
      body: { reason: "phone bridge request" }
    });
    await sendText(chatId, `Compaction started: ${result.turn?.id || "unknown turn"}`, deliveryOptions);
  } catch (error) {
    if (error?.status === 409 && /has an active (?:turn|command)/i.test(String(error.message || ""))) {
      await sendText(
        chatId,
        "This thread is busy with another turn or command. Wait for it to finish, then send /compact again.",
        deliveryOptions
      );
      return;
    }
    throw error;
  }
}

async function decideApproval(chatId, action, identity) {
  const decision = action.decision;
  const { approvalId, remember } =
    action.approvalId != null ? action : parseApprovalDecisionArgs(action.args);
  if (!approvalId) {
    await sendText(chatId, `Usage: /${decision} <approval_id>${decision === "allow" ? " [remember]" : ""}`);
    return;
  }
  try {
    await decideRuntimeApproval(runtimeJson, { store: threadStore, chatId, actorId: turnActor(identity), approvalId, decision, remember, ownsThread: (threadId) => threadStore.ownsThread(chatId, threadId) });
  } catch (error) {
    if (error instanceof ThreadOwnershipError) {
      await sendText(chatId, THREAD_NOT_OWNED_MESSAGE);
      return;
    }
    if (!(error instanceof ApprovalOwnershipError)) throw error;
    await sendText(chatId, `Approval ${approvalId} is not waiting in this chat.`);
    return;
  }
  await sendText(chatId, `Approval ${approvalId}: ${decision}${remember ? " and remember" : ""}`);
}

async function setChatModel(chatId, modelName) {
  // /model <name> — set per-chat model; "default" or empty resets to bridge default.
  // / /model "default" 或空参数 — 恢复桥接级别的默认模型。
  if (!modelName || modelName === "default") {
    await threadStore.patchChat(chatId, {
      model: null,
      updatedAt: new Date().toISOString()
    });
    await sendText(chatId, `Reset per-chat model. Using bridge default: ${config.model}`);
    return;
  }
  await threadStore.patchChat(chatId, {
    model: modelName,
    updatedAt: new Date().toISOString()
  });
  await sendText(chatId, `Per-chat model set to: ${modelName}`);
}

async function sendText(chatId, text, options = {}) {
  // Try reply API first — keeps bot responses inside the same Feishu
  // thread/topic instead of spawning new standalone topics.
  // / 优先使用 reply API，确保 bot 回复留在话题群的同一条话题内。
  const hasExplicitReplyTarget = Object.prototype.hasOwnProperty.call(options || {}, "replyToMessageId");
  const state = hasExplicitReplyTarget ? null : await threadStore.getChat(chatId);
  const replyToMessageId = hasExplicitReplyTarget
    ? (options.replyToMessageId || null)
    : (state?.replyToMessageId || null);

  const replyMessage =
    replyToMessageId
      ? client.im?.v1?.message?.reply?.bind(client.im.v1.message) ||
        client.im?.message?.reply?.bind(client.im.message)
      : null;
  const createMessage =
    client.im?.v1?.message?.create?.bind(client.im.v1.message) ||
    client.im?.message?.create?.bind(client.im.message);
  if (!createMessage) {
    throw new Error("Lark SDK client does not expose im message create API");
  }

  let canReply = Boolean(replyMessage);
  const chunks = splitMessage(text, config.maxReplyChars).filter((chunk) => chunk.trim().length > 0);
  for (const chunk of chunks) {
    const body = {
      msg_type: "text",
      content: JSON.stringify({ text: chunk })
    };
    if (canReply) {
      try {
        const result = await replyMessage({
          path: { message_id: replyToMessageId },
          data: body
        });
        if (result?.code) {
          throw new Error(`Feishu message reply failed (${result.code})`);
        }
        continue;
      } catch (error) {
        canReply = false;
        console.warn("Feishu reply API failed; falling back to message create", errorText(error));
      }
    }
    const result = await createMessage({
      params: { receive_id_type: "chat_id" },
      data: { ...body, receive_id: chatId }
    });
    if (result?.code) {
      throw new Error(`Feishu message create failed (${result.code})`);
    }
  }
}

function clampReplyChars(raw, fallback, max) {
  const parsed = Number(raw || fallback);
  if (!Number.isFinite(parsed) || parsed <= 0) return fallback;
  return Math.min(Math.floor(parsed), max);
}

function requiredEnv(name) {
  const value = process.env[name];
  if (!value || !value.trim()) {
    throw new Error(`${name} is required`);
  }
  return value.trim();
}

function resolveLarkDomain(domain) {
  const normalized = String(domain || "feishu").toLowerCase();
  if (normalized === "lark") return Lark.Domain?.Lark || "https://open.larksuite.com";
  if (normalized === "feishu") return Lark.Domain?.Feishu || "https://open.feishu.cn";
  return domain;
}
