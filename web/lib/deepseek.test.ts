import { afterEach, describe, expect, it, vi } from "vitest";
import { requestChat, validateDeepSeekBaseUrl } from "./deepseek";

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("DeepSeek outbound URL validation and redirect policy", () => {
  it("accepts clean https base URLs including Cloudflare AI Gateway paths", () => {
    expect(validateDeepSeekBaseUrl("https://api.deepseek.com")).toBe("https://api.deepseek.com");
    expect(validateDeepSeekBaseUrl("https://api.deepseek.com/")).toBe("https://api.deepseek.com");
    const gateway = "https://gateway.ai.cloudflare.com/v1/00000000000000000000000000000000/codewhale-web/deepseek";
    expect(validateDeepSeekBaseUrl(gateway)).toBe(gateway);
  });

  it.each([
    "",
    "http://api.deepseek.com",
    "http://127.0.0.1:8080",
    "http://localhost:8080",
    "file:///etc/passwd",
    "https://127.0.0.1",
    "https://127.0.0.1:8443",
    "https://127.1",
    "https://2130706433",
    "https://0x7f000001",
    "https://0177.0.0.1",
    "https://localhost",
    "https://foo.localhost",
    "https://service.local",
    "https://metadata.google.internal",
    "https://intranet",
    "https://api.deepseek.com.",
    "https://api.deepseek.com./",
    "https://[::1]",
    "https://[::ffff:127.0.0.1]",
    "https://169.254.169.254",
    "https://10.0.0.1",
    "https://172.16.0.1",
    "https://192.168.1.1",
    "https://0.0.0.0",
    "https://[fc00::1]",
    "https://[fe80::1]",
    "https://api.deepseek.com:8443",
    "https://user:pass@api.deepseek.com",
    "https://@api.deepseek.com",
    "https://api.deepseek.com?key=1",
    "https://api.deepseek.com#frag",
    "https://api.deepseek.com/v1/../v2",
    "https://api.deepseek.com/v1/./v2",
    "https://api.deepseek.com//v1",
    "https://gateway.ai.cloudflare.com/v1/acct%2f../other",
    "https://gateway.ai.cloudflare.com/v1/acct%5c../other",
    "https://gateway.ai.cloudflare.com/v1/acct%252e%252e/other",
    "https://gateway.ai.cloudflare.com/v1/acct%3fadmin=1",
    "https://gateway.ai.cloudflare.com/v1/acct%23frag",
    "https://gateway.ai.cloudflare.com/v1/acct%00/x",
    "https://api.deepseek.com/v1/..;/x",
    "https://api.deepseek.com\n",
  ])("rejects unsafe DEEPSEEK_BASE_URL %s without making a network request", async (badUrl) => {
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);
    expect(() => validateDeepSeekBaseUrl(badUrl)).toThrow("invalid DEEPSEEK_BASE_URL");
    await expect(
      requestChat(
        [{ role: "user", content: "hi" }],
        "sk-fixture",
        false,
        { baseUrl: badUrl },
        { temperature: 0.2, maxTokens: 64 },
      ),
    ).rejects.toThrow("invalid DEEPSEEK_BASE_URL");
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("refuses redirects on authenticated chat fetches", async () => {
    const fetchMock = vi.fn<typeof fetch>(async () =>
      Response.json({ choices: [{ message: { content: "ok" } }] }),
    );
    vi.stubGlobal("fetch", fetchMock);
    await requestChat(
      [{ role: "user", content: "hi" }],
      "sk-fixture",
      false,
      { baseUrl: "https://api.deepseek.com/" },
      { temperature: 0.2, maxTokens: 64 },
    );
    expect(fetchMock).toHaveBeenCalledOnce();
    expect(fetchMock.mock.calls[0][0]).toBe("https://api.deepseek.com/v1/chat/completions");
    expect(fetchMock.mock.calls[0][1]?.redirect).toBe("manual");

    fetchMock.mockResolvedValueOnce(Response.redirect("https://evil.example/", 307));
    await expect(requestChat(
      [{ role: "user", content: "hi" }],
      "sk-fixture",
      false,
      { baseUrl: "https://api.deepseek.com/" },
      { temperature: 0.2, maxTokens: 64 },
    )).rejects.toThrow("Redirect refused: 307");
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});
