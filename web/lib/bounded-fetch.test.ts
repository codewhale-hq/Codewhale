import { FakeDraftClaimLock } from "./draft-claim-lock.fake";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fetchBoundedText, fetchWithoutRedirects } from "./bounded-body";
import { runDigest } from "./community-agent-tasks";
import { runLinkCheck } from "./content-watch";
import { deriveFactsFromRemote } from "./facts-drift";

afterEach(() => vi.unstubAllGlobals());

/** A peer that accepts the request and never answers until aborted. */
function hangingFetch() {
  return vi.fn((_: unknown, init?: RequestInit) => new Promise<Response>((_, reject) => {
    init?.signal?.addEventListener("abort", () => reject(init.signal!.reason), { once: true });
  }));
}

const WEB_DIR = fileURLToPath(new URL("..", import.meta.url));

function runtimeSources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return runtimeSources(path);
    return /\.(m?[jt]sx?)$/.test(entry.name) && !/\.(test|fake)\./.test(entry.name) ? [path] : [];
  });
}

describe("redirect refusal", () => {
  it("returns a direct answer and rejects every redirect without following it", async () => {
    const send = vi.fn<typeof fetch>(async () => new Response("ok"));
    const direct = await fetchWithoutRedirects("https://api.test/", { redirect: "follow", method: "POST" }, send);
    expect(await direct.text()).toBe("ok");
    expect(send).toHaveBeenCalledWith("https://api.test/", { redirect: "manual", method: "POST" });

    for (const status of [300, 301, 302, 303, 307, 308]) {
      send.mockClear();
      send.mockResolvedValueOnce(new Response("moved", { status, headers: { location: "https://evil.example/" } }));
      await expect(fetchWithoutRedirects("https://api.test/", {}, send)).rejects.toThrow(`Redirect refused: ${status}`);
      expect(send).toHaveBeenCalledOnce();
    }

    const opaque = Object.defineProperty(new Response(null), "type", { value: "opaqueredirect" });
    send.mockResolvedValueOnce(opaque);
    await expect(fetchWithoutRedirects("https://api.test/", {}, send)).rejects.toThrow("Redirect refused");
  });

  it("keeps the redirect mode that workerd rejects out of runtime source", () => {
    const rejected = /\bredirect["']?\s*:\s*["'`]error["'`]/;
    expect(rejected.test('fetch(url, { redirect: "error" })')).toBe(true);
    const files = [
      ...["app", "lib", "components"].flatMap((dir) => runtimeSources(join(WEB_DIR, dir))),
      ...["middleware.ts", "worker.ts"].map((name) => join(WEB_DIR, name)),
    ];
    expect(files.filter((file) => rejected.test(readFileSync(file, "utf8")))).toEqual([]);
  });
});

describe("bounded outbound reads", () => {
  it("gives up on a silent peer at the deadline and refuses an oversized body", async () => {
    vi.stubGlobal("fetch", hangingFetch());
    const started = Date.now();
    await expect(fetchBoundedText("https://slow.test", {}, { timeoutMs: 50 })).rejects.toThrow();
    expect(Date.now() - started).toBeLessThan(2_000);

    vi.stubGlobal("fetch", vi.fn(async () => new Response("x".repeat(64))));
    await expect(fetchBoundedText("https://big.test", {}, { maxBytes: 16 })).rejects.toThrow("payload too large");
    vi.stubGlobal("fetch", vi.fn(async () => new Response("gone", { status: 404 })));
    expect(await fetchBoundedText("https://missing.test")).toEqual({ ok: false, status: 404, text: "" });
  });

  it("puts every cron read of other hosts under a deadline", async () => {
    // Callers swallow transport errors, so record rather than assert inside.
    const seen = vi.fn(async () => new Response("{}", { status: 500 }));
    vi.stubGlobal("fetch", seen);
    await deriveFactsFromRemote();
    await runLinkCheck({ CURATED_KV: { get: async () => null, put: async () => undefined } } as never);
    const kv = { get: async () => null, put: async () => undefined, delete: async () => undefined, list: async () => ({ keys: [], list_complete: true }) };
    await runDigest({ CURATED_KV: kv, DRAFT_CLAIM_LOCK: new FakeDraftClaimLock(), DEEPSEEK_API_KEY: "k" } as never).catch(() => undefined);
    expect(seen.mock.calls.length).toBeGreaterThan(1);
    const unbounded = seen.mock.calls
      .filter((call) => !((call as unknown[])[1] as RequestInit | undefined)?.signal)
      .map((call) => String((call as unknown[])[0]));
    expect(unbounded).toEqual([]);
  });

  it("never follows redirects in fetchBoundedText and validates GITHUB_REPO in runDigest", async () => {
    const seen = vi.fn(async () => new Response("ok", { status: 200 }));
    vi.stubGlobal("fetch", seen);
    await fetchBoundedText("https://api.github.com/repos/codewhale-hq/Codewhale");
    expect((seen.mock.calls[0] as unknown as [string, RequestInit])[1]?.redirect).toBe("manual");

    const digestFetch = vi.fn(async () => new Response("[]", { status: 200 }));
    vi.stubGlobal("fetch", digestFetch);
    const kv = { get: async () => null, put: async () => undefined, delete: async () => undefined, list: async () => ({ keys: [], list_complete: true }) };
    const rejected = await runDigest({
      CURATED_KV: kv,
      DRAFT_CLAIM_LOCK: new FakeDraftClaimLock(),
      DEEPSEEK_API_KEY: "k",
      GITHUB_REPO: "owner/repo/extra",
    } as never);
    expect(rejected).toMatchObject({ ok: false });
    expect(digestFetch).not.toHaveBeenCalled();

    let cancelled = false;
    const huge = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array(5_000).fill(65));
      },
      cancel() {
        cancelled = true;
      },
    });
    const errorFetch = vi.fn(async (input: string | URL | Request) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.includes("/issues?")) return new Response(huge, { status: 502 });
      return new Response("[]", { status: 200 });
    });
    vi.stubGlobal("fetch", errorFetch);
    const failed = await runDigest({
      CURATED_KV: kv,
      DRAFT_CLAIM_LOCK: new FakeDraftClaimLock(),
      DEEPSEEK_API_KEY: "k",
      GITHUB_TOKEN: "ghp_test",
    } as never);
    expect(failed).toMatchObject({ ok: false });
    expect(cancelled).toBe(true);
    expect(
      errorFetch.mock.calls.every(
        (call) => ((call as unknown[])[1] as RequestInit | undefined)?.redirect === "manual",
      ),
    ).toBe(true);
  });
});
