import { beforeEach, describe, expect, it, vi } from "vitest";
const mocks = vi.hoisted(() => ({
  getAgentEnv: vi.fn(), safeEqual: vi.fn(), createSession: vi.fn(), limit: vi.fn(),
}));
vi.mock("@/lib/community-agent", () => mocks);
import { POST } from "@/app/api/admin/login/route";

const STRONG_TOKEN = "local-fixture-token-0123456789-abcdefghij";
const LONE_SURROGATES = Array.from({ length: 16 }, (_, index) => String.fromCharCode(0xd800 + index)).join("").repeat(2);

function request(token = "wrong", ip = "127.0.0.1", headers: Record<string, string | null> = {}) {
  const merged = new Headers({
    "Content-Type": "application/x-www-form-urlencoded",
    "CF-Connecting-IP": ip,
    Origin: "https://codewhale.net",
  });
  for (const [k, v] of Object.entries(headers)) {
    if (v === null) merged.delete(k);
    else merged.set(k, v);
  }
  return new Request("https://codewhale.net/api/admin/login?locale=en", {
    method: "POST",
    headers: merged,
    body: new URLSearchParams({ token }),
  });
}
beforeEach(() => {
  vi.resetAllMocks();
  mocks.getAgentEnv.mockResolvedValue({ MAINTAINER_TOKEN: STRONG_TOKEN, ADMIN_LOGIN_LIMITER: { limit: mocks.limit }, CURATED_KV: {} });
  mocks.limit.mockResolvedValue({ success: true });
  mocks.safeEqual.mockResolvedValue(false);
  mocks.createSession.mockResolvedValue("session-id");
});
describe("admin login attempt boundary", () => {
  it("bounds repeated guesses independently of token and forged IP", async () => {
    let attempts = 0;
    mocks.limit.mockImplementation(async () => ({ success: ++attempts <= 5 }));
    for (let index = 0; index < 7; index++) {
      const response = await POST(request(`guess-${index}`, `192.0.2.${index}`));
      expect(response.status).toBe(index < 5 ? 303 : 429);
      if (index >= 5) {
        expect(response.headers.get("Retry-After")).toBe("60");
        expect(response.headers.get("Location")).toBeNull();
      }
      expect(response.headers.get("Cache-Control")).toBe("no-store");
    }
    expect(mocks.safeEqual).toHaveBeenCalledTimes(7);
    expect(mocks.createSession).not.toHaveBeenCalled();
    expect(mocks.limit.mock.calls.map(([options]) => options.key)).toEqual(Array(7).fill("codewhale-web:admin-login"));
  });
  it("does not let five external guesses lock out a correct credential", async () => {
    let attempts = 0;
    mocks.limit.mockImplementation(async () => ({ success: ++attempts <= 5 }));
    mocks.safeEqual.mockImplementation(async (submitted: string) => submitted === STRONG_TOKEN);
    for (let index = 0; index < 5; index++) {
      expect((await POST(request(`guess-${index}`, `192.0.2.${index}`))).status).toBe(303);
    }
    expect((await POST(request("guess-5", "192.0.2.99"))).status).toBe(429);
    const response = await POST(request(STRONG_TOKEN, "198.51.100.7"));
    expect(response.status).toBe(303);
    expect(response.headers.get("Location")).toBe("https://codewhale.net/en/admin");
    expect(response.headers.get("Set-Cookie")).toContain("mt_sid=session-id");
    expect(mocks.limit).toHaveBeenCalledTimes(6);
    expect(mocks.createSession).toHaveBeenCalledOnce();
  });
  it("does not create a session after refusal", async () => {
    mocks.limit.mockResolvedValue({ success: false });
    expect((await POST(request("wrong"))).status).toBe(429);
    expect(mocks.safeEqual).toHaveBeenCalledOnce();
    expect(mocks.createSession).not.toHaveBeenCalled();
    mocks.safeEqual.mockResolvedValue(true);
    expect((await POST(request(STRONG_TOKEN))).status).toBe(303);
    expect(mocks.createSession).toHaveBeenCalledOnce();
  });
  it("fails closed if the binding is missing or unavailable", async () => {
    mocks.getAgentEnv.mockResolvedValueOnce({ MAINTAINER_TOKEN: STRONG_TOKEN });
    expect((await POST(request())).status).toBe(503);
    mocks.limit.mockRejectedValue(new Error("binding unavailable"));
    expect((await POST(request())).status).toBe(503);
    expect(mocks.safeEqual).toHaveBeenCalledTimes(2);
    expect(mocks.createSession).not.toHaveBeenCalled();
  });
  it("refuses to run with a configured token below the minimum strength", async () => {
    const weakTokens = [
      "x", "configured", "a".repeat(31), "a".repeat(32), " ".repeat(40), "password".repeat(4),
      "Password1".repeat(4), "0123456".repeat(5), "\u{1F433}".repeat(16), "L".repeat(600), LONE_SURROGATES,
    ];
    for (const weak of weakTokens) {
      mocks.getAgentEnv.mockResolvedValueOnce({ MAINTAINER_TOKEN: weak, ADMIN_LOGIN_LIMITER: { limit: mocks.limit }, CURATED_KV: {} });
      mocks.safeEqual.mockResolvedValue(true);
      const response = await POST(request(weak));
      expect(response.status).toBe(503);
      expect(response.headers.get("Cache-Control")).toBe("no-store");
      expect(await response.text()).toContain("at least 32 characters");
    }
    expect(mocks.limit).not.toHaveBeenCalled();
    expect(mocks.safeEqual).not.toHaveBeenCalled();
    expect(mocks.createSession).not.toHaveBeenCalled();
  });
  it("accepts a token of exactly the minimum length", async () => {
    const exact = "abcdefghijklmnopqrstuvwxyz012345";
    expect(exact).toHaveLength(32);
    mocks.getAgentEnv.mockResolvedValueOnce({ MAINTAINER_TOKEN: exact, ADMIN_LOGIN_LIMITER: { limit: mocks.limit }, CURATED_KV: {} });
    mocks.safeEqual.mockResolvedValue(true);
    expect((await POST(request(exact))).status).toBe(303);
  });
  it("accepts a 32-character hex secret with fewer than 16 distinct characters", async () => {
    const hex = "3f9a3f9a1c7e1c7e3f9a1c7e5b2d5b2d";
    expect(new Set(hex).size).toBeLessThan(16);
    mocks.getAgentEnv.mockResolvedValueOnce({ MAINTAINER_TOKEN: hex, ADMIN_LOGIN_LIMITER: { limit: mocks.limit }, CURATED_KV: {} });
    mocks.safeEqual.mockResolvedValue(true);
    expect((await POST(request(hex))).status).toBe(303);
  });
  it("rejects missing or cross-site origins before consuming rate-limit tokens", async () => {
    const cases: Record<string, string | null>[] = [
      { Origin: null },
      { Origin: "" },
      { Origin: "null" },
      { Origin: "https://evil.example" },
      { Origin: "https://codewhale.net/" },
      { Origin: "http://codewhale.net" },
      { Origin: "https://codewhale.net", "Sec-Fetch-Site": "cross-site" },
      { Origin: "https://codewhale.net", "Sec-Fetch-Site": "same-site" },
    ];
    for (const override of cases) {
      const req = request(STRONG_TOKEN, "192.0.2.9", override);
      const response = await POST(req);
      expect(response.status).toBe(403);
      expect(response.headers.get("Cache-Control")).toBe("no-store");
      expect(req.bodyUsed).toBe(false);
    }
    expect(mocks.limit).not.toHaveBeenCalled();
    expect(mocks.safeEqual).not.toHaveBeenCalled();
    expect(mocks.createSession).not.toHaveBeenCalled();
  });
  it("retains the authenticated session and redirect after an allowed attempt", async () => {
    mocks.safeEqual.mockResolvedValue(true);
    const response = await POST(request(STRONG_TOKEN));
    expect(response.status).toBe(303);
    expect(response.headers.get("Location")).toBe("https://codewhale.net/en/admin");
    const cookie = response.headers.get("Set-Cookie");
    expect(cookie).toContain("mt_sid=session-id");
    expect(cookie).toContain("HttpOnly");
    expect(cookie).toContain("Secure");
    expect(cookie?.toLowerCase()).toContain("samesite=strict");
    expect(mocks.createSession).toHaveBeenCalledOnce();
  });
});
