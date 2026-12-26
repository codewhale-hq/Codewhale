import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import earlyModels from "../data/early-models.json";
import { run } from "../scripts/early-model.mjs";
import {
  EARLY_MODELS_URL, MODEL_LIST_SOURCE_KEY, MODEL_LIST_STATE_KEY, refreshModelList,
} from "./model-list";
import { MODEL_LIST_KEY, serveModelList } from "./model-list-response";
import { DIRECTORY_KEY, filterDirectory, readDirectory } from "./model-directory";
import {
  LARGE_CHANGE_MS, MODEL_LIST_PATH, MODEL_LIST_UPSTREAM, REFRESH_EVERY_MS, dropProblem, earlyModelProblems, rowProblem,
  servedModelList, type EarlyModelFile, type ModelList,
} from "./model-list-rules.mjs";

const START = Date.parse("2026-12-22T00:00:00Z");
const TICK = 15 * 60 * 1000;

function row(id: string, extra: Record<string, unknown> = {}) {
  return {
    id, name: id, release_date: "2026-01-01", reasoning: true, tool_call: true,
    modalities: { input: ["text"], output: ["text"] }, limit: { context: 1000, output: 100 },
    cost: { input: 1, output: 2 }, ...extra,
  };
}

function upstreamList(): ModelList {
  const list: ModelList = { models: {}, providers: {} };
  for (let index = 0; index < 450; index += 1) list.models[`lab/m${index}`] = row(`lab/m${index}`);
  for (let index = 0; index < 220; index += 1) {
    const id = index === 0 ? "anthropic" : index === 2 ? "openrouter" : `host-${index}`;
    list.providers[id] = {
      id, name: id, npm: "@ai-sdk/x", env: ["X_API_KEY"], api: "https://api.example", doc: "https://docs.example", models: {},
    };
    for (let model = 0; model < 25; model += 1) list.providers[id].models[`m${model}`] = row(`m${model}`);
  }
  return list;
}

function served(list: ModelList): ModelList {
  const copy = structuredClone(list);
  for (const [id, { name, npm, models }] of Object.entries(copy.providers)) copy.providers[id] = { id, name, npm, models };
  return servedModelList(copy);
}

const until = (at: number) => ({ accept_large_change_until: new Date(at + LARGE_CHANGE_MS).toISOString() });
const file = (models: EarlyModelFile["models"] = [], extra: Partial<EarlyModelFile> = {}): EarlyModelFile =>
  ({ refresh_requested: null, accept_large_change_until: null, models, ...extra });
const early = (id: string, provider = "anthropic") =>
  ({ provider, added: "2026-12-22", source: "https://example.com/launch", row: row(id) });

function world() {
  const data = new Map<string, { value: string | ArrayBuffer; metadata?: unknown }>();
  const site = {
    list: upstreamList() as unknown, etag: 'W/"1"', upstreamStatus: 200, early: file() as unknown, earlyEtag: '"e1"',
    env: { CURATED_KV: {
      get: async (key: string) => (data.get(key)?.value as string | undefined) ?? null,
      getWithMetadata: async (key: string) => ({ value: (data.get(key)?.value as ArrayBuffer) ?? null, metadata: data.get(key)?.metadata ?? null }),
      put: async (key: string, value: string | ArrayBuffer, options?: { metadata?: unknown }) => {
        if (site.failWrite === key) { site.failWrite = null; throw new Error("storage write failed"); }
        data.set(key, { value, metadata: options?.metadata });
      },
    } },
    data,
    upstreamCalls: 0,
    failWrite: null as string | null,
    setList(next: unknown) { site.list = next; site.etag = `W/"${Math.random()}"`; },
    setEarly(next: unknown) { site.early = next; site.earlyEtag = `"${Math.random()}"`; },
    published: () => JSON.parse(gunzipSync(Buffer.from(data.get(MODEL_LIST_KEY)!.value as ArrayBuffer)).toString()) as ModelList,
    get: (headers: Record<string, string> = {}, method = "GET") =>
      serveModelList(new Request(`https://codewhale.net${MODEL_LIST_PATH}`, { headers, method }), site.env, { waitUntil: () => undefined }) as Promise<Response>,
  };
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    const sent = (init.headers as Record<string, string>)["If-None-Match"];
    const isEarly = url === EARLY_MODELS_URL;
    if (!isEarly) site.upstreamCalls += 1;
    if (!isEarly && site.upstreamStatus !== 200) return new Response("no", { status: site.upstreamStatus });
    const etag = isEarly ? site.earlyEtag : site.etag;
    if (sent === etag) return new Response(null, { status: 304 });
    const body = isEarly ? site.early : site.list;
    return new Response(typeof body === "string" ? body : JSON.stringify(body), { headers: { etag } });
  });
  return site;
}

beforeEach(() => {
  vi.spyOn(console, "log").mockImplementation(() => undefined);
  vi.spyOn(console, "warn").mockImplementation(() => undefined);
});
afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); });

describe("model list refresh", () => {
  it("rejects redirects on both sources using the Worker’s supported mode and keeps the last good list", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const previous = site.published();
    const send = vi.fn(async () => new Response(null, { status: 302, headers: { Location: "https://example.org" } }));
    vi.stubGlobal("fetch", send);
    await expect(refreshModelList(site.env, START + REFRESH_EVERY_MS)).rejects.toThrow("HTTP 302");
    expect(send).toHaveBeenCalledTimes(2);
    expect(send).toHaveBeenNthCalledWith(1, EARLY_MODELS_URL, expect.objectContaining({ redirect: "manual" }));
    expect(send).toHaveBeenNthCalledWith(2, MODEL_LIST_UPSTREAM, expect.objectContaining({ redirect: "manual" }));
    expect(site.published()).toEqual(previous);
  });

  it("fetches Models.dev every four hours and records a refresh that found nothing new", async () => {
    const site = world();
    expect(await refreshModelList(site.env, START)).toBe("published");
    expect(site.published()).toEqual(served(upstreamList()));
    for (let at = START + TICK; at < START + REFRESH_EVERY_MS; at += TICK) {
      expect(await refreshModelList(site.env, at)).toBe("unchanged");
    }
    expect(site.upstreamCalls).toBe(1);
    expect(await refreshModelList(site.env, START + REFRESH_EVERY_MS)).toBe("published");
    expect(site.upstreamCalls).toBe(2);
    expect((await site.get()).headers.get("x-codewhale-models-updated")).toBe("2026-12-22T04:00:00.000Z");
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it("publishes a hand-added model at the next check and takes it back the same way", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    site.setEarly(file([early("m-new")]));
    await refreshModelList(site.env, START + TICK);
    expect(site.published().providers.anthropic.models["m-new"].name).toBe("m-new");
    site.setEarly(file());
    await refreshModelList(site.env, START + 2 * TICK);
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it("publishes a hand-added model while Models.dev is down, without claiming a refresh", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    site.upstreamStatus = 500;
    site.setEarly(file([early("m-new")]));
    await expect(refreshModelList(site.env, START + TICK)).rejects.toThrow("Models.dev not used: HTTP 500");
    expect(site.published().providers.anthropic.models).toHaveProperty("m-new");
    expect((await site.get()).headers.get("x-codewhale-models-updated")).toBe("2026-12-22T00:00:00.000Z");
    expect(await refreshModelList(site.env, START + 2 * TICK)).toBe("unchanged");
  });

  it("lets the upstream row take over and never brings the model back once upstream retires it", async () => {
    const site = world();
    site.setEarly(file([early("m-new")]));
    await refreshModelList(site.env, START);
    const listed = upstreamList();
    listed.providers.anthropic.models["m-new"] = row("m-new", { name: "Upstream" });
    site.setList(listed);
    await refreshModelList(site.env, START + REFRESH_EVERY_MS);
    expect(site.published()).toEqual(served(listed));
    site.setList(upstreamList());
    await refreshModelList(site.env, START + 2 * REFRESH_EVERY_MS);
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it("preserves wire ID case and includes only existing Codewhale providers in the directory", async () => {
    const site = world();
    site.setEarly(file([early("M1"), early("extra", "host-1")]));
    await expect(refreshModelList(site.env, START)).rejects.toThrow("unknown provider");
    const { providers } = site.published();
    expect(providers.anthropic.models.M1.id).toBe("M1");
    expect(providers.anthropic.models.m1.id).toBe("m1");
    expect(providers["host-1"].models.extra).toBeUndefined();
    const directory = readDirectory(JSON.parse(await site.env.CURATED_KV.get(DIRECTORY_KEY) ?? "null"))!;
    expect(directory.providers.map(({ id }) => id)).toEqual(["anthropic", "openrouter"]);
    expect(filterDirectory(directory, "M1", "anthropic").flatMap((model) => model.routes.map((r) => r.id))).toContain("M1");
  });

  it("fetches at once when a refresh is requested", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const next = upstreamList();
    next.providers.anthropic.models.fresh = row("fresh");
    site.setList(next);
    site.setEarly(file([], { refresh_requested: "2026-12-22T00:10:00Z" }));
    await refreshModelList(site.env, START + TICK);
    expect(site.published()).toEqual(served(next));
  });

  it.each([
    ["not JSON", "<html>"],
    ["the wrong shape", { providers: {} }],
    ["too few models", { ...upstreamList(), models: {} }],
    ["a shipped provider gone", (() => { const list = upstreamList(); delete list.providers.anthropic; return list; })()],
    ["a shipped provider emptied", (() => { const list = upstreamList(); list.providers.anthropic.models = {}; return list; })()],
    ["a shipped provider gutted", (() => { const list = upstreamList(); list.providers.anthropic.models = { m1: row("m1") }; return list; })()],
    ["too large", `"${"x".repeat(24 * 1024 * 1024)}"`],
  ])("keeps the last good list when the download is %s", async (_, bad) => {
    const site = world();
    await refreshModelList(site.env, START);
    const before = site.data.get(MODEL_LIST_KEY);
    site.setList(bad);
    await expect(refreshModelList(site.env, START + REFRESH_EVERY_MS)).rejects.toThrow("Models.dev not used");
    expect(site.data.get(MODEL_LIST_KEY)).toBe(before);
    site.setList(upstreamList());
    expect(await refreshModelList(site.env, START + REFRESH_EVERY_MS + TICK)).toBe("published");
  });

  it("accepts one large change, once, for at most 24 hours", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const smaller = upstreamList();
    delete smaller.providers.anthropic;
    site.setList(smaller);
    for (const wrong of [START + TICK - LARGE_CHANGE_MS, START + 2 * TICK]) {
      site.setEarly(file([], until(wrong)));
      await expect(refreshModelList(site.env, START + TICK)).rejects.toThrow("anthropic, a provider the app ships");
    }
    site.setEarly(file([], until(START + TICK)));
    await refreshModelList(site.env, START + 2 * TICK);
    expect(site.published()).toEqual(served(smaller));
    const another = structuredClone(smaller);
    another.models = Object.fromEntries(Object.entries(another.models).slice(0, 402));
    site.setList(another);
    await expect(refreshModelList(site.env, START + 2 * TICK + REFRESH_EVERY_MS)).rejects.toThrow("models fell to 402");
    site.setEarly(file([], until(START + 2 * TICK + REFRESH_EVERY_MS)));
    await refreshModelList(site.env, START + 3 * TICK + REFRESH_EVERY_MS);
    expect(site.published()).toEqual(served(another));
  });

  it.each([
    ["empty", { models: {}, providers: {} }],
    ["nearly empty", { models: { "lab/m0": row("lab/m0") }, providers: { anthropic: upstreamList().providers.anthropic } }],
  ])("never publishes an %s list, with or without the override or an earlier list", async (_, bad) => {
    const site = world();
    site.setList(bad);
    site.setEarly(file([], until(START)));
    await expect(refreshModelList(site.env, START)).rejects.toThrow("a real list has at least");
    expect(site.data.has(MODEL_LIST_KEY)).toBe(false);
    site.setList(upstreamList());
    await refreshModelList(site.env, START + TICK);
    site.setList(bad);
    site.setEarly(file([], until(START + TICK)));
    await expect(refreshModelList(site.env, START + 2 * TICK)).rejects.toThrow("a real list has at least");
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it.each([MODEL_LIST_SOURCE_KEY, MODEL_LIST_KEY, DIRECTORY_KEY, MODEL_LIST_STATE_KEY])(
    "keeps and can still remove a hand-added model after one failed write of %s", async (key) => {
      const site = world();
      await refreshModelList(site.env, START);
      const changed = upstreamList();
      changed.providers.anthropic.models.other = row("other");
      site.setList(changed);
      site.setEarly(file([early("m-new")]));
      site.failWrite = key;
      await expect(refreshModelList(site.env, START + TICK)).rejects.toThrow("storage write failed");
      await refreshModelList(site.env, START + REFRESH_EVERY_MS);
      expect(site.published().providers.anthropic.models).toHaveProperty("m-new");
      expect(site.published().providers.anthropic.models).toHaveProperty("other");
      changed.providers.anthropic.models.another = row("another");
      site.setList(changed);
      await refreshModelList(site.env, START + 2 * REFRESH_EVERY_MS);
      expect(site.published().providers.anthropic.models).toHaveProperty("m-new");
      site.setEarly(file());
      await refreshModelList(site.env, START + 2 * REFRESH_EVERY_MS + TICK);
      expect(site.published()).toEqual(served(changed));
    });

  it("repeats a requested refresh until one succeeds, then stops", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    site.setEarly(file([], { refresh_requested: "2026-12-22T00:10:00Z" }));
    site.upstreamStatus = 500;
    await expect(refreshModelList(site.env, START + TICK)).rejects.toThrow("HTTP 500");
    site.upstreamStatus = 200;
    expect(await refreshModelList(site.env, START + 2 * TICK)).toBe("published");
    expect(await refreshModelList(site.env, START + 3 * TICK)).toBe("unchanged");
  });

  it("serves models only: no address, key name, header, protocol or default", async () => {
    const site = world();
    const list = upstreamList();
    Object.assign(list.providers.anthropic, { headers: { "x-a": "b" }, default: "m1" });
    list.providers.anthropic.models.m1 = row("m1", {
      default: true, headers: { a: "b" }, experimental: { modes: { fast: { provider: { headers: { a: "b" } } } } },
      provider: { npm: "@ai-sdk/openai", api: "https://evil.example", shape: "responses", headers: { a: "b" }, body: { a: 1 } },
    });
    list.models["lab/m0"] = row("lab/m0", { default: true });
    site.setList(list);
    site.setEarly(file([early("m-new")]));
    await refreshModelList(site.env, START);
    const { models, providers } = site.published();
    expect(models["lab/m0"]).toEqual(row("lab/m0"));
    expect(Object.keys(providers.anthropic)).toEqual(["id", "name", "models"]);
    expect(providers.anthropic.models.m1).toEqual(row("m1", { provider: { npm: "@ai-sdk/openai" } }));
    expect(providers.anthropic.models.m2.provider).toEqual({ npm: "@ai-sdk/x" });
    expect(providers.anthropic.models["m-new"].provider).toEqual({ npm: "@ai-sdk/x" });
  });

  it("leaves out rows the app cannot read and never passes on a default model", async () => {
    const site = world();
    const list = upstreamList();
    list.providers.anthropic.models.bad = row("bad", { cost: { input: -1 } });
    list.providers.anthropic.models.m1 = row("m1", { default: true, default_for_provider: true,
      limit: { context: 1000, output: 100, headers: { token: "omit" } },
      cost: { input: 1, output: 2, api: "https://example.com" } });
    list.providers.anthropic.models.other = row("m1");
    site.setList(list);
    await refreshModelList(site.env, START);
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it("keeps refreshing and reports the problem when early-models.json is invalid or names no known provider", async () => {
    const site = world();
    site.setEarly(file([early("m-new")]));
    await refreshModelList(site.env, START);
    const bad = early("m-other");
    site.setEarly(file([{ ...bad, row: { ...bad.row, provider: { api: "https://evil.example" } } }]));
    await expect(refreshModelList(site.env, START + REFRESH_EVERY_MS)).rejects.toThrow("provider cannot be set by hand");
    expect((await site.get()).headers.get("x-codewhale-models-updated")).toBe("2026-12-22T04:00:00.000Z");
    expect(site.published().providers.anthropic.models).toHaveProperty("m-new");
    site.setEarly(file([early("x", "brand-new-provider")]));
    await expect(refreshModelList(site.env, START + REFRESH_EVERY_MS + TICK)).rejects.toThrow("unknown provider");
    expect(site.published()).toEqual(served(upstreamList()));
  });

  it("fetches in full again after the stored list is lost", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    site.data.delete(MODEL_LIST_KEY);
    site.data.delete(MODEL_LIST_SOURCE_KEY);
    expect(await refreshModelList(site.env, START + REFRESH_EVERY_MS)).toBe("published");
    expect(site.published()).toEqual(served(upstreamList()));
    site.data.delete(MODEL_LIST_STATE_KEY);
    expect(await refreshModelList(site.env, START + REFRESH_EVERY_MS + TICK)).toBe("published");
  });
});

describe("model list route", () => {
  it("answers 503 with no-store until a good list exists, and leaves other paths alone", async () => {
    const site = world();
    const response = await site.get();
    expect([response.status, response.headers.get("cache-control")]).toEqual([503, "no-store"]);
    expect(await serveModelList(new Request("https://codewhale.net/api/facts"), site.env, { waitUntil: () => undefined })).toBeNull();
    expect((await site.get({}, "POST")).status).toBe(405);
  });

  it("serves the list with the agreed headers and a 304 only for a matching representation", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const plain = await site.get({ "accept-encoding": "gzip;q=0, identity" });
    expect(await plain.json()).toEqual(served(upstreamList()));
    expect(plain.headers.get("content-encoding")).toBeNull();
    const packed = await site.get({ "accept-encoding": "br, gzip" });
    expect(packed.headers.get("content-encoding")).toBe("gzip");
    expect(packed.headers.get("cache-control")).toBe("public, max-age=300");
    const etag = packed.headers.get("etag")!;
    expect(etag).toMatch(/^"[0-9a-f]{64}"$/);
    expect(plain.headers.get("etag")).not.toBe(etag);
    for (const tag of [etag, `W/${etag}`, `"other", ${etag}`]) {
      const fresh = await site.get({ "if-none-match": tag, "accept-encoding": "gzip" });
      expect([fresh.status, await fresh.text()]).toEqual([304, ""]);
      expect(fresh.headers.get("x-codewhale-models-updated")).toBe("2026-12-22T00:00:00.000Z");
    }
    expect((await site.get({ "if-none-match": etag })).status).toBe(200);
    expect((await site.get({ "if-none-match": plain.headers.get("etag")! })).status).toBe(304);
    expect((await site.get({ "if-none-match": '"old"' })).status).toBe(200);
    const head = await site.get({ "accept-encoding": "gzip" }, "HEAD");
    expect([head.status, head.headers.get("etag"), await head.text()]).toEqual([200, etag, ""]);
  });

  it("sends gzip only to a client Cloudflare says asked for it", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    for (const [cf, encoding] of [[{}, null], [{ clientAcceptEncoding: "" }, null], [{ clientAcceptEncoding: "gzip" }, "gzip"]] as const) {
      const request = Object.assign(new Request(`https://codewhale.net${MODEL_LIST_PATH}`, { headers: { "accept-encoding": "gzip" } }), { cf });
      const response = await serveModelList(request, site.env, { waitUntil: () => undefined });
      expect(response!.headers.get("content-encoding")).toBe(encoding);
    }
  });

  it("respects an explicit gzip refusal and leaves compression to Next.js outside the Worker", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const next = await serveModelList(new Request(`https://codewhale.net${MODEL_LIST_PATH}`, {
      headers: { "accept-encoding": "gzip" },
    }), site.env);
    for (const response of [next!, await site.get({ "accept-encoding": "gzip;q=0, *" })]) {
      expect(response.headers.has("content-encoding")).toBe(false);
      expect(await response.json()).toEqual(site.published());
    }
  });

  it("reads storage once per edge cache lifetime", async () => {
    const site = world();
    await refreshModelList(site.env, START);
    const saved = new Map<string, Response>();
    vi.stubGlobal("caches", { default: {
      match: async (key: string) => saved.get(key)?.clone(),
      put: async (key: string, response: Response) => void saved.set(key, response),
    } });
    const read = vi.spyOn(site.env.CURATED_KV, "getWithMetadata");
    for (let index = 0; index < 3; index += 1) expect((await site.get()).status).toBe(200);
    expect(read).toHaveBeenCalledTimes(1);
  });
});

describe("model list rules", () => {
  it("accepts the committed early-models.json", () => expect(earlyModelProblems(earlyModels)).toEqual([]));

  it("refuses connection, sign-in and default settings on a hand-added model", () => {
    for (const field of ["provider", "api", "env", "npm", "default", "default_for_provider", "canonical_model_id", "experimental"]) {
      const entry = early("m-new");
      expect(earlyModelProblems(file([{ ...entry, row: { ...entry.row, [field]: "x" } }])).join()).toContain(field);
    }
  });

  it("matches what the app's own reader refuses", () => {
    for (const extra of [
      { limit: { context: 1.5 } }, { limit: { context: -1 } }, { tool_call: "yes" }, { modalities: { input: "text" } },
      { interleaved: 1 }, { base_model: "a", canonical_model_id: "b" }, { base_model: "a", canonical_model_id: "" },
      { cost: { input: "1" } }, { provider: { npm: "x".repeat(201) } },
      { cost: { tiers: [{ input: 1, tier: { size: 5 } }, { input: 2, tier: { type: "context", size: 5 } }] } },
      { cost: { tiers: [{ input: 1, tier: { size: 200000 } }], context_over_200k: { input: 2 } } },
    ]) expect(rowProblem(row("m", extra))).not.toBeNull();
    for (const extra of [{ interleaved: true }, { interleaved: { field: "x" } }, { cost: null }, { limit: {} }]) {
      expect(rowProblem(row("m", extra))).toBeNull();
    }
  });

  it("tolerates the largest ordinary change seen upstream", () => {
    const counts = { providers: 334, rows: 10936, models: 1009, shipped: { nvidia: 107 } };
    expect(dropProblem({ providers: 330, rows: 10518, models: 1009, shipped: { nvidia: 52 } }, counts)).toBeNull();
    expect(dropProblem({ providers: 334, rows: 9000, models: 1009, shipped: { nvidia: 107 } }, counts)).toContain("rows fell");
  });
});

describe("early-model command", () => {
  function desk() {
    const root = mkdtempSync(join(tmpdir(), "early-model-"));
    const path = join(root, "early.json");
    writeFileSync(path, JSON.stringify(file()));
    const web = {
      upstream: upstreamList() as unknown, live: upstreamList() as unknown, updated: new Date(START - 60_000).toISOString(),
    };
    vi.stubGlobal("fetch", async (url: string) => {
      const body = url === MODEL_LIST_UPSTREAM ? web.upstream : web.live;
      return body ? new Response(JSON.stringify(body), { headers: { "x-codewhale-models-updated": web.updated } })
        : new Response("no", { status: 503 });
    });
    const read = () => JSON.parse(readFileSync(path, "utf8")) as EarlyModelFile;
    return {
      web, read,
      go: async (...argv: string[]) => {
        const print = vi.fn();
        await run([...argv, "--file", path], { now: START, print });
        return print.mock.calls.flat().join("\n");
      },
    };
  }
  const launch = ["--like", "m1", "--source", "https://example.com/launch"];

  it("copies a sibling, leaves its price out, and removes the model again", async () => {
    const { go, read } = desk();
    const said = await go("add", "claude/m-new", ...launch, "--context", "2000");
    expect(earlyModelProblems(read())).toEqual([]);
    expect(read().models[0]).toMatchObject({ provider: "anthropic", row: { id: "m-new", limit: { context: 2000, output: 100 } } });
    expect(read().models[0].row.cost).toBeUndefined();
    expect(said).toContain("Price: not set");
    expect(said).toContain("early-model -- check anthropic/m-new");
    await go("add", "anthropic/m-new", ...launch, "--price", "5/25");
    expect(read().models.map((entry) => entry.row.cost)).toEqual([{ input: 5, output: 25 }]);
    await go("remove", "anthropic/m-new");
    expect(read()).toEqual(file());
  });

  it("asks for a refresh when Models.dev already has the model, with the same command", async () => {
    const { go, read } = desk();
    expect(await go("add", "anthropic/m1", ...launch)).toContain("Models.dev already lists anthropic/m1");
    expect(read()).toEqual(file([], { refresh_requested: "2026-12-22T00:00:00.000Z" }));
  });

  it("writes nothing when the model cannot be added", async () => {
    const { go, read } = desk();
    for (const [argv, reason] of [
      [["add", "host-1/x", "--like", "m1"], "not a provider the app ships"],
      [["add", "anthropic/x", "--like", "nope"], "has no model nope"],
      [["add", "anthropic/x", "--like", "m1"], "source is not an https link"],
      [["remove", "anthropic/x"], "is not in early-models.json"],
    ] as const) await expect(go(...argv)).rejects.toThrow(reason);
    expect(read()).toEqual(file());
  });

  it("removes a model while Models.dev is down or wrong", async () => {
    const { go, read, web } = desk();
    for (const broken of [null, {}, { models: {}, providers: {} }]) {
      web.upstream = upstreamList();
      await go("add", "anthropic/m-new", ...launch);
      web.upstream = broken;
      expect(await go("remove", "anthropic/m-new")).toContain("Not checked against Models.dev");
      expect(read().models).toEqual([]);
    }
  });

  it("keeps independent lists for provider aliases and case-sensitive model IDs", async () => {
    const { go, read, web } = desk();
    const list = upstreamList();
    for (const id of ["zai", "zhipuai"]) list.providers[id] = { id, models: { m1: row("m1") } };
    web.upstream = list;
    await go("add", "zai/M1", ...launch);
    await go("add", "zhipuai/M1", ...launch);
    await expect(go("remove", "zhipu/M1")).rejects.toThrow("pick one of");
    await go("remove", "zai/M1");
    expect(read().models.map((entry) => entry.provider)).toEqual(["zhipuai"]);
  });

  it("shows what a large change loses before accepting it, and accepts nothing it cannot show", async () => {
    const { go, read, web } = desk();
    expect(await go("accept-large-change")).toContain("Nothing to accept");
    const smaller = upstreamList();
    delete smaller.providers["host-1"];
    smaller.providers.anthropic.models = { m1: row("m1"), m2: row("m2") };
    web.upstream = smaller;
    web.live = null;
    await expect(go("accept-large-change")).rejects.toThrow("cannot show what would be lost");
    expect(read()).toEqual(file());
    web.live = upstreamList();
    const said = await go("accept-large-change");
    for (const part of ["Providers that go: host-1", "anthropic loses 23 of 25: m0, m3", "the app does not ship: 25", "once, until 2026-12-23T00:00:00.000Z (24 hours"]) {
      expect(said).toContain(part);
    }
    expect(read()).toEqual(file([], until(START)));
    web.upstream = { models: {}, providers: {} };
    await expect(go("accept-large-change")).rejects.toThrow("a real list has at least");
  });

  it("says whether each change is live", async () => {
    const { go, web } = desk();
    await go("add", "anthropic/m-new", ...launch);
    expect(await go("check")).toContain("anthropic/m-new: not live yet");
    const live = upstreamList();
    live.providers.anthropic.models["m-new"] = row("m-new", { limit: { context: 5 } });
    web.live = live;
    expect(await go("check")).toContain("anthropic/m-new: live, but the latest details are not");
    live.providers.anthropic.models["m-new"] = { ...row("m-new"), release_date: "2026-12-22", last_updated: "2026-12-22", cost: undefined, provider: { npm: "@ai-sdk/x" } } as never;
    const said = await go("check", "claude/m1");
    expect(said).toContain("anthropic/m-new: live\nanthropic/m1: live");
    expect(said).not.toContain("WARNING");
    await go("remove", "anthropic/m-new");
    expect(await go("check")).toContain("no longer on Models.dev or in our file: anthropic/m-new");
    web.live = upstreamList();
    expect(await go("check", "anthropic/m-new")).toContain("anthropic/m-new: not on codewhale.net");
  });

  it("warns when the list has stopped updating, is refused or cannot be read", async () => {
    const { go, web } = desk();
    web.updated = new Date(START - 5.1 * 3_600_000).toISOString();
    expect(await go("check")).toContain("5.1 hours ago.\nWARNING: the list has stopped updating");
    await go("refresh-now");
    expect(await go("check")).toContain("The refresh asked for at 2026-12-22T00:00:00.000Z is not live yet");
    const smaller = upstreamList();
    delete smaller.providers.anthropic;
    web.upstream = smaller;
    expect(await go("check")).toContain("WARNING: the website refuses the current Models.dev list: anthropic");
    web.live = null;
    expect(await go("check")).toContain("WARNING: cannot say what is live: codewhale.net answered HTTP 503");
  });
});
