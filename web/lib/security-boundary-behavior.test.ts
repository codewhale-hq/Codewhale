import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const securityMocks = vi.hoisted(() => ({
  agentChat: vi.fn(),
  deleteSession: vi.fn(),
  getAgentEnv: vi.fn(),
  validateSession: vi.fn(),
}));

vi.mock("@/lib/community-agent", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./community-agent")>();
  return {
    ...actual,
    agentChat: securityMocks.agentChat,
    deleteSession: securityMocks.deleteSession,
    getAgentEnv: securityMocks.getAgentEnv,
    validateSession: securityMocks.validateSession,
  };
});

import { POST as adminLogout } from "../app/api/admin/logout/route";
import { POST as adminPost } from "../app/api/admin/post/route";
import { reviewedBodyHash } from "./community-agent";
import { hasJsonContentType, isAllowedSiteOrigin } from "./same-origin";

class FakeKv {
  readonly values = new Map<string, string>();
  readonly reads: string[] = [];
  readonly deleted: string[] = [];

  async get(key: string): Promise<string | null> {
    this.reads.push(key);
    return this.values.get(key) ?? null;
  }

  async put(key: string, value: string): Promise<void> {
    this.values.set(key, value);
  }

  async list(options?: { prefix?: string; limit?: number }): Promise<{ keys: { name: string }[] }> {
    const prefix = options?.prefix ?? "";
    const limit = options?.limit ?? Number.POSITIVE_INFINITY;
    return {
      keys: [...this.values.keys()]
        .filter((key) => key.startsWith(prefix))
        .slice(0, limit)
        .map((name) => ({ name })),
    };
  }

  async delete(key: string): Promise<void> {
    this.deleted.push(key);
    this.values.delete(key);
  }
}

function inputUrl(input: string | URL | Request): string {
  if (typeof input === "string") return input;
  return input instanceof URL ? input.toString() : input.url;
}

beforeEach(() => {
  securityMocks.agentChat.mockReset();
  securityMocks.deleteSession.mockReset();
  securityMocks.getAgentEnv.mockReset();
  securityMocks.validateSession.mockReset();
  securityMocks.validateSession.mockResolvedValue(true);
});

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe("public security boundaries", () => {
  it("rejects a non-draft admin key before any draft KV read or delete", async () => {
    const kv = new FakeKv();
    kv.values.set("agent:state:latest", JSON.stringify({ state: "running" }));
    securityMocks.getAgentEnv.mockResolvedValue({
      CURATED_KV: kv,
      MAINTAINER_TOKEN: "local-fixture-token-0123456789-abcdefghij",
    });

    const response = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
      },
      body: JSON.stringify({ action: "discard", draftKey: "agent:state:latest" }),
    }));

    await expect(response.json()).resolves.toEqual({ error: "invalid draftKey namespace" });
    expect(response.status).toBe(400);
    expect(securityMocks.validateSession).toHaveBeenCalledOnce();
    expect(kv.reads).toEqual([]);
    expect(kv.deleted).toEqual([]);
    expect(kv.values.has("agent:state:latest")).toBe(true);
  });

  it("posts bodyZh when lang=zh and no editedBody is supplied", async () => {
    const draft = {
      id: "42",
      type: "linkcheck",
      targetNumber: 42,
      bodyEn: "English body",
      bodyZh: "中文正文",
      generatedAt: "2026-01-01T00:00:00.000Z",
      posted: false,
    };
    const kv = new FakeKv();
    kv.values.set("draft:linkcheck:42", JSON.stringify(draft));

    const capturedBodies: string[] = [];
    const mockFetch = vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
      const url = inputUrl(input);
      if (url.includes("/issues/42/comments")) {
        const reqBody = JSON.parse((init?.body as string) ?? "{}");
        capturedBodies.push(reqBody.body);
        return new Response(JSON.stringify({ id: 1 }), { status: 201, headers: { "content-type": "application/json" } });
      }
      throw new Error(`unexpected URL: ${url}`);
    });
    vi.stubGlobal("fetch", mockFetch);

    securityMocks.getAgentEnv.mockResolvedValue({
      CURATED_KV: kv,
      MAINTAINER_TOKEN: "local-fixture-token-0123456789-abcdefghij",
      MAINTAINER_GITHUB_PAT: "ghp_test",
      GITHUB_REPO: "codewhale-hq/Codewhale",
    });

    const response = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
      },
      body: JSON.stringify({
        action: "post",
        draftKey: "draft:linkcheck:42",
        lang: "zh",
        reviewedSha256: await reviewedBodyHash("中文正文"),
      }),
    }));

    await expect(response.json()).resolves.toMatchObject({ ok: true });
    expect(capturedBodies).toHaveLength(1);
    expect(capturedBodies[0]).toBe("中文正文");
    expect(mockFetch.mock.calls[0][1]?.redirect).toBe("manual");
  });

  it("fails closed on /api/admin/post when Origin is missing or cross-site or content-type is non-JSON", async () => {
    const kv = new FakeKv();
    securityMocks.getAgentEnv.mockResolvedValue({
      CURATED_KV: kv,
      MAINTAINER_TOKEN: "local-fixture-token-0123456789-abcdefghij",
    });

    for (const headers of [
      { "content-type": "application/json", cookie: "mt_sid=test-session" },
      { "content-type": "application/json", cookie: "mt_sid=test-session", origin: "https://evil.example" },
      { "content-type": "application/json", cookie: "mt_sid=test-session", origin: "https://codewhale.net", "sec-fetch-site": "cross-site" },
    ] as Record<string, string>[]) {
      const response = await adminPost(new Request("https://codewhale.net/api/admin/post", {
        method: "POST",
        headers,
        body: JSON.stringify({ action: "discard", draftKey: "draft:linkcheck:42" }),
      }));
      expect(response.status).toBe(403);
      expect(response.headers.get("Cache-Control")).toBe("no-store");
    }
    expect(securityMocks.validateSession).not.toHaveBeenCalled();

    const badType = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: {
        "content-type": "application/jsonp",
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
      },
      body: JSON.stringify({ action: "discard", draftKey: "draft:linkcheck:42" }),
    }));
    expect(badType.status).toBe(415);
  });

  it("bounds /api/admin/post request bodies without trusting Content-Length", async () => {
    securityMocks.getAgentEnv.mockResolvedValue({ CURATED_KV: new FakeKv(), MAINTAINER_TOKEN: "[redacted]" });
    const headers = {
      "content-type": "application/json",
      cookie: "mt_sid=test-session",
      origin: "https://codewhale.net",
    };
    const chunked = new ReadableStream<Uint8Array>({
      start(controller) {
        for (let i = 0; i < 8; i++) controller.enqueue(new Uint8Array(10_000).fill(65));
        controller.close();
      },
    });
    const over = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers,
      body: chunked,
      duplex: "half",
    } as RequestInit));
    expect(over.status).toBe(413);

    const badLength = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: { ...headers, "content-length": "not-a-number" },
      body: "{}",
    }));
    expect(badLength.status).toBe(400);

    const wrongType = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: { ...headers, "content-type": "text/plain" },
      body: "{}",
    }));
    expect(wrongType.status).toBe(415);
  });

  it("rejects invalid GITHUB_REPO and bounds oversized GitHub error bodies on /api/admin/post", async () => {
    const draft = {
      id: "42",
      type: "linkcheck",
      targetNumber: 42,
      bodyEn: "English body",
      bodyZh: "中文正文",
      generatedAt: "2026-01-01T00:00:00.000Z",
      posted: false,
    };
    const kv = new FakeKv();
    kv.values.set("draft:linkcheck:42", JSON.stringify(draft));
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    securityMocks.getAgentEnv.mockResolvedValue({
      CURATED_KV: kv,
      MAINTAINER_TOKEN: "local-fixture-token-0123456789-abcdefghij",
      MAINTAINER_GITHUB_PAT: "ghp_test",
      GITHUB_REPO: "../evil",
    });

    const invalidRepoRes = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
      },
      body: JSON.stringify({
        action: "post",
        draftKey: "draft:linkcheck:42",
        lang: "en",
        reviewedSha256: await reviewedBodyHash("English body"),
      }),
    }));
    expect(invalidRepoRes.status).toBe(500);
    expect(fetchMock).not.toHaveBeenCalled();

    let cancelled = false;
    const hugeBody = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array(5_000).fill(65));
      },
      cancel() {
        cancelled = true;
      },
    });
    vi.stubGlobal("fetch", vi.fn(async () => new Response(hugeBody, { status: 422 })));
    securityMocks.getAgentEnv.mockResolvedValue({
      CURATED_KV: kv,
      MAINTAINER_TOKEN: "local-fixture-token-0123456789-abcdefghij",
      MAINTAINER_GITHUB_PAT: "ghp_test",
      GITHUB_REPO: "codewhale-hq/Codewhale",
    });
    const oversizedErrRes = await adminPost(new Request("https://codewhale.net/api/admin/post", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
      },
      body: JSON.stringify({
        action: "post",
        draftKey: "draft:linkcheck:42",
        lang: "en",
        reviewedSha256: await reviewedBodyHash("English body"),
      }),
    }));
    expect(oversizedErrRes.status).toBe(502);
    expect(cancelled).toBe(true);
    const payload = await oversizedErrRes.json() as { error: string };
    expect(payload.error.length).toBeLessThan(200);
  });

  it("enforces exact Origin on /api/admin/logout before deleting the session", async () => {
    const kv = new FakeKv();
    securityMocks.getAgentEnv.mockResolvedValue({ CURATED_KV: kv });

    for (const headers of [
      { cookie: "mt_sid=test-session" },
      { cookie: "mt_sid=test-session", origin: "https://evil.example" },
      { cookie: "mt_sid=test-session", origin: "https://codewhale.net", "sec-fetch-site": "cross-site" },
    ] as Record<string, string>[]) {
      const denied = await adminLogout(new Request("https://codewhale.net/api/admin/logout?locale=en", {
        method: "POST",
        headers,
      }));
      expect(denied.status).toBe(403);
      expect(denied.headers.get("Set-Cookie")).toBeNull();
    }
    expect(securityMocks.deleteSession).not.toHaveBeenCalled();

    const allowed = await adminLogout(new Request("https://codewhale.net/api/admin/logout?locale=en", {
      method: "POST",
      headers: {
        cookie: "mt_sid=test-session",
        origin: "https://codewhale.net",
        "sec-fetch-site": "same-origin",
      },
    }));
    expect(allowed.status).toBe(303);
    expect(securityMocks.deleteSession).toHaveBeenCalledOnce();
    expect(allowed.headers.get("Set-Cookie")).toContain("Max-Age=0");
  });

  it("restricts loopback origins to matching development requests and rejects comma-combined content types", () => {
    for (const origin of ["http://localhost:3000", "http://127.0.0.1:3000", "http://[::1]:3000"]) {
      const req = new Request(`${origin}/api/admin/post`, { method: "POST", headers: { origin } });
      expect(isAllowedSiteOrigin(req, true), origin).toBe(true);
      expect(isAllowedSiteOrigin(req, false), origin).toBe(false);
    }
    const crossPort = new Request("http://localhost:3000/api/admin/post", {
      method: "POST",
      headers: { origin: "http://localhost:3001" },
    });
    expect(isAllowedSiteOrigin(crossPort, true)).toBe(false);
    expect(hasJsonContentType(new Headers({ "content-type": "application/json; charset=utf-8" }))).toBe(true);
    expect(hasJsonContentType(new Headers({ "content-type": "application/json; charset=utf-8, text/plain" }))).toBe(false);
  });
});
