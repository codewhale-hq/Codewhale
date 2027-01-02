import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { runInNewContext } from "node:vm";

class Element {
  value = "";
  textContent = "";
  children: Element[] = [];
  handlers = new Map<string, (event: any) => void>();
  classes = new Set<string>();
  classList = {
    add: (name: string) => this.classes.add(name),
    toggle: (name: string, on: boolean) => on ? this.classes.add(name) : this.classes.delete(name),
  };
  addEventListener(name: string, fn: (event: any) => void): void { this.handlers.set(name, fn); }
  setAttribute(): void {}
  removeAttribute(): void {}
  appendChild(child: Element): void { this.children.push(child); }
  querySelector(): null { return null; }
  focus(): void {}
  fire(name: string, event: object = {}): void { this.handlers.get(name)?.(event); }
}

function webview() {
  const source = readFileSync(join(__dirname, "../../src/chat.ts"), "utf8");
  const template = source.match(/function chatScript\(\): string \{\s*return (`[\s\S]*?`);\s*\}/)?.[1];
  assert.ok(template);
  const script = runInNewContext(template) as string;
  const elements = new Map<string, Element>();
  const element = (id: string) => {
    if (!elements.has(id)) { elements.set(id, new Element()); }
    return elements.get(id)!;
  };
  const messages: any[] = [];
  let receive: (event: { data: any }) => void = () => {};
  runInNewContext(script, {
    crypto: globalThis.crypto,
    acquireVsCodeApi: () => ({ postMessage: (message: any) => messages.push(message) }),
    document: { getElementById: element, createElement: () => new Element() },
    window: { addEventListener: (_: string, fn: typeof receive) => { receive = fn; } },
  });
  return { element, messages, receive: (event: { data: any }) => receive(event) };
}

test("steering preserves rejected and newer drafts across turn and thread changes", () => {
  const { element, messages, receive } = webview();
  const sync = (thread: string, turn?: string) => receive({ data: { type: "sync", activeThreadId: thread, streaming: !!turn, streamingTurnId: turn } });
  const input = element("steer-input");
  const type = (text: string) => { input.value = text; input.fire("input"); };
  const submit = () => input.fire("keydown", { key: "Enter", preventDefault() {} });
  const result = (ok: boolean) => receive({ data: { ...messages[messages.length - 1], type: "steerResult", ok } });

  sync("a", "turn-a");
  type("Use the staging config");
  submit();
  element("btn-steer").fire("click");
  assert.equal(messages.filter((m) => m.command === "steer").length, 1);
  sync("a");
  result(false);
  assert.equal(input.value, "Use the staging config");
  assert.equal(element("steer-box").classes.has("hidden"), false);
  sync("a", "turn-a");
  submit();
  result(true);
  assert.equal(input.value, "");
  type("first");
  submit();
  type("newer");
  result(true);
  assert.equal(input.value, "newer");
  submit();
  sync("b", "turn-b");
  type("other thread");
  result(false);
  assert.equal(input.value, "other thread");
  sync("a", "turn-a");
  assert.equal(input.value, "newer");
  submit();
  sync("b", "turn-b");
  result(true);
  assert.equal(input.value, "other thread");
  sync("a", "turn-a");
  assert.equal(input.value, "");
});

test("host acknowledges the original turn and reports a refusal after a thread switch", async () => {
  const source = readFileSync(join(__dirname, "../chat.js"), "utf8");
  const exported: any = {};
  const posted: any[] = [];
  const errors: string[] = [];
  let rejectRequest: (error: Error) => void = () => {};
  let request: unknown[] = [];
  const vscode = { window: { showErrorMessage: (message: string) => errors.push(message) } };
  runInNewContext(source, {
    exports: exported,
    require: (id: string) => {
      if (id === "vscode") { return vscode; }
      if (id === "./api") {
        return {
          steerTurn: (...args: unknown[]) => {
            request = args;
            return new Promise((_resolve, reject) => { rejectRequest = reject; });
          },
          isAuthError: () => false,
        };
      }
      if (id.startsWith("./")) { return {}; }
      return require(id);
    },
  });
  const view = new exported.ChatView({}, async () => ({}), { appendLine() {} });
  view.activeThreadId = "a";
  view.streamingTurnId = "turn-a";
  view.view = { webview: { postMessage: (message: unknown) => posted.push(message) } };
  view.webviewReady = true;
  const pending = view.steer("a", "turn-a", " Use the staging config ");
  await new Promise<void>((resolve) => setImmediate(resolve));
  assert.deepEqual(request.slice(1), ["a", "turn-a", "Use the staging config"]);
  view.activeThreadId = "b";
  view.streamingTurnId = undefined;
  rejectRequest(new Error("refused"));
  await pending;
  assert.equal(posted[0].threadId, "a");
  assert.equal(posted[0].turnId, "turn-a");
  assert.equal(posted[0].text, " Use the staging config ");
  assert.equal(posted[0].ok, false);
  assert.match(errors[0], /refused/);
});

test("an accepted prompt leaves the composer after a thread switch", () => {
  const { element, messages, receive } = webview();
  const prompt = element("prompt");
  const sync = (thread: string) => receive({ data: { type: "sync", activeThreadId: thread } });
  const submit = (text: string) => {
    prompt.value = text;
    prompt.fire("keydown", { key: "Enter", preventDefault() {} });
    return messages[messages.length - 1].sendId;
  };
  const accept = (sendId: string) => receive({ data: { type: "composerResult", ok: true, sendId } });

  sync("a");
  const first = submit("deploy it");
  sync("b");
  accept(first);
  assert.equal(prompt.value, "");

  sync("a");
  const second = submit("run it");
  sync("b");
  const third = submit("run it");
  accept(second);
  assert.equal(prompt.value, "run it");
  accept(third);
  assert.equal(prompt.value, "");
});
