import assert from "node:assert/strict";
import Module = require("node:module");
import { test } from "node:test";
import * as api from "../api";

const loader = Module as unknown as { _load: (...args: unknown[]) => unknown };
const originalLoad = loader._load;
loader._load = function (...args: unknown[]): unknown {
  if (args[0] === "vscode") {
    return { window: { showErrorMessage: () => undefined }, workspace: {}, commands: {} };
  }
  return originalLoad.apply(this, args);
};
const { ChatView } = require("../chat") as typeof import("../chat");
loader._load = originalLoad;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

function detail(id: string, items: api.ItemRecord[] = []): api.ThreadDetail {
  return { thread: { id, model: `model-${id}`, archived: false, updatedAt: "" }, turns: [], items,
    latestSeq: 0, pendingApprovals: [], pendingUserInputs: [] };
}

test("selection and stream ownership survive delayed sends and A-B-A loads", async () => {
  const mutable = api as unknown as Record<string, unknown>;
  const originals = { ...mutable };
  const streams: Array<api.EventStream & { closed: boolean }> = [];
  const firstSend = deferred<api.StartTurnResult>();
  const staleLoad = deferred<api.ThreadDetail>();
  let loadA = 0;
  mutable.getThreadDetail = async (_config: unknown, id: string) => {
    if (id === "A" && ++loadA === 2) { return staleLoad.promise; }
    return detail(id, id === "A" && loadA > 2 ? [{ id: "accepted", kind: "user_message", summary: "hello" }] : []);
  };
  mutable.openEventStream = (_config: unknown, threadId: string) => {
    const stream: api.EventStream & { closed: boolean } = {
      threadId, closed: false, onEvent: () => undefined, onError: () => undefined,
      close() { this.closed = true; },
    };
    streams.push(stream);
    return stream;
  };
  let started = false;
  mutable.startTurn = () => { started = true; return firstSend.promise; };
  try {
    const view = new ChatView({} as never, async () => ({ baseUrl: "http://localhost" }), { appendLine() {} } as never);
    const internals = view as any;
    await view.selectThread("A");
    const old = streams[0];
    const send = internals.sendPrompt("hello", 1);
    await new Promise<void>((resolve) => setImmediate(resolve));
    assert.equal(started, true);
    await view.selectThread("B");
    const b = streams[1];
    internals.chips = [{ id: "b-chip", label: "B", kind: "file", content: "B" }];
    firstSend.resolve({ thread: detail("A").thread, turn: { id: "turn-A", status: "queued" } });
    await send;
    old.onError(new Error("late"));
    old.onEvent({ seq: 9, event: "item.delta", itemId: "wrong", payload: { delta: "wrong" } });
    b.onEvent({ seq: 1, event: "item.delta", itemId: "right", payload: { delta: "B" } });
    assert.equal(internals.activeThreadId, "B");
    assert.equal(internals.activeDetail.thread.model, "model-B");
    assert.equal(b.closed, false);
    assert.equal(internals.lastSeq, 1);
    assert.equal(internals.items.has("wrong"), false);
    assert.equal(internals.items.has("right"), true);
    assert.equal(internals.chips[0].id, "b-chip");
    const loadingA = view.selectThread("A");
    await view.selectThread("B");
    await view.selectThread("A");
    staleLoad.resolve(detail("A", [{ id: "stale", kind: "user_message", summary: "stale" }]));
    await loadingA;
    assert.equal(internals.items.has("stale"), false);
    assert.equal(internals.items.has("accepted"), true);
    assert.equal(internals.itemOrder.filter((id: string) => id === "accepted").length, 1);
    internals.closeStream();
  } finally { Object.assign(mutable, originals); }
});

test("failed detail clears old fields and retry retains operation key", async () => {
  const mutable = api as unknown as Record<string, unknown>;
  const originals = { ...mutable };
  const keys: string[] = [];
  mutable.getThreadDetail = async (_config: unknown, id: string) => {
    if (id === "B") { throw new Error("unavailable"); }
    const result = detail(id);
    result.pendingUserInputs = [{ id: "question", questions: [] }];
    return result;
  };
  mutable.openEventStream = (_config: unknown, threadId: string) => ({ threadId, onEvent() {}, onError() {}, close() {} });
  mutable.startTurn = async (_config: unknown, _id: string, body: { operationKey: string }) => {
    keys.push(body.operationKey);
    if (keys.length === 1) { throw new Error("timeout"); }
    return { thread: detail("A").thread, turn: { id: "one", status: "queued" } };
  };
  try {
    const view = new ChatView({} as never, async () => ({ baseUrl: "http://localhost" }), { appendLine() {} } as never);
    const internals = view as any;
    await view.selectThread("A");
    await view.selectThread("B");
    assert.equal(internals.activeDetail, undefined);
    await view.selectThread("A");
    await internals.sendPrompt("hello", 1);
    await internals.sendPrompt("hello", 2);
    assert.equal(keys.length, 2);
    assert.equal(keys[0], keys[1]);
    internals.closeStream();
  } finally { Object.assign(mutable, originals); }
});

test("send waits for detail and removes only its captured attachments", async () => {
  const mutable = api as unknown as Record<string, unknown>;
  const originals = { ...mutable };
  const oldDetail = deferred<api.ThreadDetail>();
  const turn = deferred<api.StartTurnResult>();
  let loads = 0;
  mutable.getThreadDetail = async () => {
    if (++loads === 1) { return oldDetail.promise; }
    const fresh = detail("A", [{ id: "accepted", kind: "user_message", summary: "hello" }]);
    fresh.turns = [{ id: "turn-A", status: "in_progress" }];
    return fresh;
  };
  mutable.openEventStream = (_config: unknown, threadId: string) => ({ threadId, onEvent() {}, onError() {}, close() {} });
  mutable.startTurn = () => turn.promise;
  try {
    const view = new ChatView({} as never, async () => ({ baseUrl: "http://localhost" }), { appendLine() {} } as never);
    const internals = view as any;
    const loading = view.selectThread("A");
    internals.chips = [{ id: "old", label: "old", kind: "file", content: "old" }];
    const sending = internals.sendPrompt("hello", 1);
    internals.chips.push({ id: "new", label: "new", kind: "file", content: "new" });
    oldDetail.resolve(detail("A", [{ id: "history", kind: "user_message", summary: "history" }]));
    await loading;
    turn.resolve({ thread: detail("A").thread, turn: { id: "turn-A", status: "queued" } });
    await sending;
    assert.equal(internals.streamingTurnId, "turn-A");
    assert.deepEqual(internals.chips.map((chip: { id: string }) => chip.id), ["new"]);
    assert.equal(internals.items.get("history").summary, "history");
    assert.equal(internals.items.get(internals.itemOrder[1]).summary, "hello");
    internals.closeStream();
  } finally { Object.assign(mutable, originals); }
});


test("a send submitted while detail loads still targets its original thread", async () => {
  const mutable = api as unknown as Record<string, unknown>;
  const originals = { ...mutable };
  const load = deferred<api.ThreadDetail>();
  const sent: string[] = [];
  mutable.getThreadDetail = (_config: unknown, id: string) => id === "A" ? load.promise : Promise.resolve(detail(id));
  mutable.openEventStream = (_config: unknown, threadId: string) => ({ threadId, onEvent() {}, onError() {}, close() {} });
  mutable.startTurn = async (_config: unknown, id: string) => { sent.push(id); return { thread: detail(id).thread, turn: { id: "turn-A", status: "queued" } }; };
  try {
    const view = new ChatView({} as never, async () => ({ baseUrl: "http://localhost" }), { appendLine() {} } as never);
    const internals = view as any;
    const loading = view.selectThread("A");
    const sending = internals.sendPrompt("hello", "send-A");
    await view.selectThread("B");
    load.resolve(detail("A"));
    await loading;
    await sending;
    assert.deepEqual(sent, ["A"]);
    assert.equal(internals.activeThreadId, "B");
    internals.closeStream();
  } finally { Object.assign(mutable, originals); }
});
