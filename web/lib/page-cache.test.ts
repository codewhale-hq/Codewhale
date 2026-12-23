import { describe, expect, it } from "vitest";
import { revalidatePageInBrowser } from "./page-cache";

const TIMED = "s-maxage=180, stale-while-revalidate=2592000";

function reply(contentType: string, cacheControl: string, status = 200) {
  return new Response("body", {
    status,
    headers: { "content-type": contentType, "cache-control": cacheControl, etag: '"abc"', vary: "rsc" },
  });
}

describe("revalidatePageInBrowser", () => {
  it.each(["text/html; charset=utf-8", "text/x-component"])("stops browsers reusing a saved %s page unchecked", async (type) => {
    const result = revalidatePageInBrowser(reply(type, TIMED, 404));
    expect(result.headers.get("cache-control")).toBe("public, max-age=0, must-revalidate");
    expect(result.status).toBe(404);
    expect(result.headers.get("etag")).toBe('"abc"');
    expect(result.headers.get("vary")).toBe("rsc");
    expect(await result.text()).toBe("body");
  });

  it("covers a not-modified reply, which has no content type", () => {
    const result = revalidatePageInBrowser(new Response(null, { status: 304, headers: { "cache-control": TIMED } }));
    expect(result.status).toBe(304);
    expect(result.headers.get("cache-control")).toBe("public, max-age=0, must-revalidate");
  });

  it.each([
    ["application/json", TIMED],
    ["text/html", "private, no-cache, no-store, max-age=0, must-revalidate"],
    ["text/html", "s-maxage=31536000"],
  ])("leaves %s with %s alone", (type, cacheControl) => {
    const original = reply(type, cacheControl);
    expect(revalidatePageInBrowser(original)).toBe(original);
  });
});
