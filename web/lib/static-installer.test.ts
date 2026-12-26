import { beforeEach, describe, expect, it, vi } from "vitest";
import { fetchWithStaticInstaller } from "./static-installer";

function ctx(): unknown {
  return {
    waitUntil: vi.fn(),
    passThroughOnException: vi.fn(),
  };
}

describe("static installer route", () => {
  const fallbackFetch = vi.fn(async () => new Response("fallback", { status: 200 }));

  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("serves /install.sh from the static asset binding before OpenNext fallback", async () => {
    const assetFetch = vi.fn(async () =>
      new Response("#!/bin/sh\necho codewhale\n", {
        headers: { "content-type": "application/octet-stream" },
      }),
    );

    const response = await fetchWithStaticInstaller(
      new Request("https://codewhale.net/install.sh"),
      { ASSETS: { fetch: assetFetch } },
      ctx(),
      fallbackFetch,
    );

    expect(assetFetch).toHaveBeenCalledOnce();
    expect(fallbackFetch).not.toHaveBeenCalled();
    expect(response.headers.get("content-type")).toBe("text/x-shellscript; charset=utf-8");
    expect(response.headers.get("cache-control")).toBe("public, max-age=300");
    expect(response.headers.get("strict-transport-security")).toContain("max-age=63072000");
    expect(response.headers.get("x-content-type-options")).toBe("nosniff");
    expect(response.headers.get("x-frame-options")).toBe("DENY");
    expect(response.headers.get("content-security-policy")).toBe(
      "frame-ancestors 'none'; object-src 'none'; base-uri 'self'",
    );
    expect(await response.text()).toContain("echo codewhale");
  });

  it("redirects insecure or www /install.sh requests to canonical HTTPS with security headers", async () => {
    const assetFetch = vi.fn();
    for (const req of [
      new Request("http://codewhale.net/install.sh"),
      new Request("http://www.codewhale.net/install.sh"),
      new Request("https://www.codewhale.net/install.sh"),
      new Request("https://codewhale.net/install.sh", {
        headers: { host: "codewhale.net", "x-forwarded-proto": "http" },
      }),
    ]) {
      const response = await fetchWithStaticInstaller(
        req,
        { ASSETS: { fetch: assetFetch } },
        ctx(),
        fallbackFetch,
      );
      expect(response.status).toBe(308);
      expect(response.headers.get("location")).toBe("https://codewhale.net/install.sh");
      expect(response.headers.get("strict-transport-security")).toContain("max-age=63072000");
      expect(response.headers.get("x-content-type-options")).toBe("nosniff");
    }
    expect(assetFetch).not.toHaveBeenCalled();
    expect(fallbackFetch).not.toHaveBeenCalled();
  });

  it("delegates non-installer paths to the OpenNext handler", async () => {
    const assetFetch = vi.fn();

    const response = await fetchWithStaticInstaller(
      new Request("https://codewhale.net/install"),
      { ASSETS: { fetch: assetFetch } },
      ctx(),
      fallbackFetch,
    );

    expect(assetFetch).not.toHaveBeenCalled();
    expect(fallbackFetch).toHaveBeenCalledOnce();
    expect(await response.text()).toBe("fallback");
  });
});
