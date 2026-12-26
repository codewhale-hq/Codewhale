import { afterEach, describe, expect, it, vi } from "vitest";
import {
  COMPUTER_USE_REPO,
  getComputerUseRelease,
  qualifiedComputerUseRelease,
  resetComputerUseReceiptCache,
} from "./computer-use-release";

const archive = "Codewhale-Computer-Use-0.3.0-macos-universal.zip";
const sha256 = "a".repeat(64);
const asset = (name: string, size: number) => ({ name, size, state: "uploaded",
  browser_download_url: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${name}`, digest: `sha256:${sha256}` });
const fixture = () => ({ tag_name: "v0.3.0", draft: false, prerelease: false,
  published_at: "2026-09-13T00:00:00Z", html_url: `${COMPUTER_USE_REPO}/releases/tag/v0.3.0`,
  assets: [asset(archive, 80000000), asset("release.json", 500)] });
const receipt = () => ({ version: "0.3.0", platform: "macos", arch: "universal", archive,
  sha256, size: 80000000, notarized: true });
const image = "Codewhale-Computer-Use-0.3.0-macos-universal.dmg";
const imageSha = "c".repeat(64);
const imageAsset = () => ({ ...asset(image, 81000000), digest: `sha256:${imageSha}` });
const imageReceipt = () => ({ ...receipt(), dmg: { archive: image, size: 81000000, sha256: imageSha, notarized: true } });
const windowsZip = "Codewhale-Computer-Use-0.3.0-windows-x64-preview.zip";
const windowsSha = "e".repeat(64);
const windowsAsset = () => ({ ...asset(windowsZip, 35000000), digest: `sha256:${windowsSha}` });
const windowsReceiptAsset = () => ({ ...asset("windows-preview.json", 160), digest: `sha256:${"f".repeat(64)}` });
const windowsSumsAsset = () => ({ ...asset("SHA256SUMS-windows.txt", 120), digest: `sha256:${"1".repeat(64)}` });
const windowsReceipt = () => ({ version: "0.3.0", platform: "windows-x64", source: "0".repeat(40), node: "v22.23.5", signed: false });

const API_LATEST = "https://api.github.com/repos/codewhale-hq/codewhale-cu-plugin/releases/latest";
const WEB_RECEIPT = `${COMPUTER_USE_REPO}/releases/latest/download/release.json`;
const OBJECT_URL = "https://objects.githubusercontent.com/github-production-release-asset/1/release.json?X-Amz-Signature=x";
const status = (code: number) => new Response(null, { status: code });
const redirect = (location: string) => new Response(null, { status: 302, headers: { location } });
const stub = (...responses: unknown[]) => {
  const fetcher = vi.fn();
  for (const r of responses) {
    if (r instanceof Error) fetcher.mockRejectedValueOnce(r); else fetcher.mockResolvedValueOnce(r);
  }
  vi.stubGlobal("fetch", fetcher);
  return fetcher;
};

afterEach(() => {
  resetComputerUseReceiptCache();
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
});

describe("Computer Use download qualification", () => {
  it("qualifies the canonical URLs returned after the repository transfer", () => {
    const release = fixture();
    release.html_url = "https://github.com/codewhale-hq/codewhale-cu-plugin/releases/tag/v0.3.0";
    release.assets[0].browser_download_url = "https://github.com/codewhale-hq/codewhale-cu-plugin/releases/download/v0.3.0/Codewhale-Computer-Use-0.3.0-macos-universal.zip";
    release.assets[1].browser_download_url = "https://github.com/codewhale-hq/codewhale-cu-plugin/releases/download/v0.3.0/release.json";
    expect(qualifiedComputerUseRelease(release, receipt())).toMatchObject({
      status: "ready", verification: "github-digest",
      url: "https://github.com/codewhale-hq/codewhale-cu-plugin/releases/tag/v0.3.0",
      downloadUrl: release.assets[0].browser_download_url,
    });
  });
  it.each(["Hmbown", "codewhale-hq-lookalike"])("refuses release metadata naming noncanonical owner %s", owner => {
    const release = fixture();
    const repo = `https://github.com/${owner}/codewhale-cu-plugin`;
    release.html_url = `${repo}/releases/tag/v0.3.0`;
    release.assets = release.assets.map(a => ({
      ...a, browser_download_url: `${repo}/releases/download/v0.3.0/${a.name}`,
    }));
    expect(qualifiedComputerUseRelease(release, receipt()).status).toBe("pending");
  });
  it("offers the exact archive when the release, receipt and GitHub digest agree", () => {
    expect(qualifiedComputerUseRelease(fixture(), receipt())).toMatchObject({
      status: "ready", version: "0.3.0", sha256, downloadUrl: asset(archive, 80000000).browser_download_url,
      verification: "github-digest",
    });
  });
  it.each([
    { notarized: false }, { version: "0.2.2" }, { size: 1 }, { sha256: "b".repeat(64) },
    { platform: "windows" }, { arch: "arm64" }, { archive: "unqualified.zip" },
  ])("withholds mismatched or unqualified receipts: %j", change => {
    expect(qualifiedComputerUseRelease(fixture(), { ...receipt(), ...change }).status).toBe("pending");
  });
  it("refuses drafts, prereleases, missing assets and foreign download URLs", () => {
    const foreign = fixture(); foreign.assets[0].browser_download_url = "https://example.com/app.zip";
    const duplicate = fixture(); duplicate.assets.push(duplicate.assets[0]);
    const unsigned = fixture(); unsigned.assets[0].digest = "";
    const tooLarge = fixture(); tooLarge.assets[0].size = 300 * 1024 * 1024;
    for (const release of [{ ...fixture(), draft: true }, { ...fixture(), prerelease: true },
      { ...fixture(), tag_name: "v0.3.0-rc1" }, { ...fixture(), assets: [] }, foreign, duplicate, unsigned, tooLarge]) {
      expect(qualifiedComputerUseRelease(release, receipt()).status).toBe("pending");
    }
  });
  it("loads only the canonical release and its matching receipt", async () => {
    const fetcher = stub(Response.json(fixture()), Response.json(receipt()));
    expect(await getComputerUseRelease()).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(fetcher.mock.calls.map(c => c[0])).toEqual([API_LATEST, `${COMPUTER_USE_REPO}/releases/download/v0.3.0/release.json`]);
    expect(fetcher.mock.calls[0][1].redirect).toBe("manual");
    expect(fetcher.mock.calls[1][1].redirect).toBe("manual");
  });
  it("routes API-path receipt download through fetchReleaseWeb with cache: no-store and refuses disallowed redirects", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const allowed = stub(Response.json(fixture()), redirect(OBJECT_URL), Response.json(receipt()));
    expect(await getComputerUseRelease("ghp_secret")).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(allowed.mock.calls.map(c => [c[0], c[1].redirect])).toEqual([
      [API_LATEST, "manual"],
      [`${COMPUTER_USE_REPO}/releases/download/v0.3.0/release.json`, "manual"],
      [OBJECT_URL, "manual"],
    ]);
    expect(allowed.mock.calls[1][1].cache).toBe("no-store");
    expect(allowed.mock.calls[2][1].cache).toBe("no-store");
    expect(allowed.mock.calls[1][1]).not.toHaveProperty("next");
    expect(allowed.mock.calls[2][1]).not.toHaveProperty("next");
    expect(allowed.mock.calls[1][1].headers).not.toHaveProperty("Authorization");
    expect(allowed.mock.calls[2][1].headers).not.toHaveProperty("Authorization");

    for (const badHop of [
      redirect("https://evil.example/release.json"),
      redirect("http://objects.githubusercontent.com/release.json"),
      redirect("https://objects.githubusercontent.com:8443/release.json"),
      redirect("https://user:pass@objects.githubusercontent.com/release.json"),
    ]) {
      resetComputerUseReceiptCache();
      const blocked = stub(Response.json(fixture()), badHop, Response.json(receipt()));
      expect((await getComputerUseRelease("ghp_secret")).status).toBe("unavailable");
      expect(blocked).toHaveBeenCalledTimes(2);
    }
  });
  it("cancels non-OK receipt bodies and caches verified receipts for 300s under one stable key", async () => {
    let cancelled = false;
    const errorStream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new Uint8Array([65]));
      },
      cancel() {
        cancelled = true;
      },
    });
    stub(Response.json(fixture()), new Response(errorStream, { status: 503 }));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    expect(cancelled).toBe(true);

    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-11-18T00:00:00Z"));
    const first = stub(Response.json(fixture()), redirect(OBJECT_URL), Response.json(receipt()));
    expect(await getComputerUseRelease()).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(first).toHaveBeenCalledTimes(3);

    const second = stub(Response.json(fixture()));
    expect(await getComputerUseRelease()).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(second).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(300_001);
    const expired = stub(Response.json(fixture()), redirect(OBJECT_URL), Response.json(receipt()));
    expect(await getComputerUseRelease()).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(expired).toHaveBeenCalledTimes(3);
  });
  it("sends the server-held token to the API exactly when one is passed, and never elsewhere", async () => {
    const fetcher = stub(status(404), status(404), status(404));
    await getComputerUseRelease("ghp_secret");
    await getComputerUseRelease();
    const headers = (call: number) => fetcher.mock.calls[call][1].headers as Record<string, string>;
    expect(headers(0).Authorization).toBe("Bearer ghp_secret");
    expect(headers(1)).not.toHaveProperty("Authorization");
    await getComputerUseRelease("");
    expect(headers(2)).not.toHaveProperty("Authorization");
  });
  it("reports no published installer when both the API and the release endpoint say so", async () => {
    const fetcher = stub(status(404));
    expect((await getComputerUseRelease()).status).toBe("pending");
    expect(fetcher).toHaveBeenCalledTimes(1);
  });
  it("falls back to the release web endpoint when the API refuses, and stays honest when that fails too", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    stub(status(403), status(404));
    expect((await getComputerUseRelease()).status).toBe("pending");
    expect(error).toHaveBeenCalledWith("computer-use release check", 403);
    stub(status(503), new Error("offline"));
    expect((await getComputerUseRelease("ghp_secret")).status).toBe("unavailable");
    stub(new Error("offline"), status(404));
    expect((await getComputerUseRelease("ghp_secret")).status).toBe("pending");
    expect(error).toHaveBeenCalledWith("computer-use release check failed", "offline");
    stub(status(403), status(500));
    expect((await getComputerUseRelease("ghp_secret")).status).toBe("unavailable");
    expect(error.mock.calls.flat().join(" ")).not.toContain("ghp_");
  });
  it("qualifies the download from the receipt when the API is unreachable", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetcher = stub(status(403), redirect(OBJECT_URL), Response.json(receipt()), redirect(OBJECT_URL), status(404));
    expect(await getComputerUseRelease()).toEqual({
      status: "ready", version: "0.3.0", sha256, size: 80000000, verification: "receipt",
      url: `${COMPUTER_USE_REPO}/releases/tag/v0.3.0`,
      downloadUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${archive}`,
      receiptUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/release.json`,
    });
    expect(fetcher.mock.calls.map(c => [c[0], c[1].method ?? "GET", c[1].redirect])).toEqual([
      [API_LATEST, "GET", "manual"], [WEB_RECEIPT, "GET", "manual"], [OBJECT_URL, "GET", "manual"],
      [`${COMPUTER_USE_REPO}/releases/download/v0.3.0/${archive}`, "HEAD", "manual"],
      [`${COMPUTER_USE_REPO}/releases/download/v0.3.0/windows-preview.json`, "GET", "manual"],
    ]);
    expect(fetcher.mock.calls.every(c => !("Authorization" in (c[1].headers ?? {})))).toBe(true);
  });
  it("accepts a directly served archive and a permanent redirect for the receipt", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    stub(status(403), new Response(null, { status: 301, headers: { location: OBJECT_URL } }), Response.json(receipt()), status(200), status(404));
    expect(await getComputerUseRelease()).toMatchObject({ status: "ready", verification: "receipt" });
  });
  it.each([
    ["a disallowed host", redirect("https://example.com/release.json")],
    ["a redirect without a location", new Response(null, { status: 302 })],
    ["plain http", redirect("http://objects.githubusercontent.com/release.json")],
  ])("refuses a receipt redirect onto %s", async (_label, hop) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetcher = stub(status(403), hop, Response.json(receipt()));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    expect(fetcher).toHaveBeenCalledTimes(2);
  });
  it("withholds the fallback when the receipt is unqualified or the archive is not served", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    stub(status(403), redirect(OBJECT_URL), Response.json({ ...receipt(), notarized: false }));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    stub(status(403), redirect(OBJECT_URL), Response.json(receipt()), status(404));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    const fetcher = stub(status(403), redirect(OBJECT_URL), redirect(OBJECT_URL), redirect(OBJECT_URL), redirect(OBJECT_URL), redirect(OBJECT_URL));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    expect(fetcher).toHaveBeenCalledTimes(5);
  });
  it("bounds malformed or oversized responses and does not fetch an unqualified receipt", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const fetcher = stub(new Response("x".repeat(128 * 1024 + 1)), new Error("offline"),
      Response.json({ ...fixture(), draft: true }));
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    expect((await getComputerUseRelease()).status).toBe("pending");
    expect(fetcher).toHaveBeenCalledTimes(3);
  });
  it("offers the disk image only when the receipt and GitHub's digest agree on it", () => {
    const withImage = { ...fixture(), assets: [...fixture().assets, imageAsset()] };
    expect(qualifiedComputerUseRelease(withImage, imageReceipt())).toMatchObject({
      status: "ready", dmg: { downloadUrl: imageAsset().browser_download_url, size: 81000000, sha256: imageSha },
    });
    // A release without the image, a receipt without the entry, or a mismatch all fall back to the archive alone.
    expect(qualifiedComputerUseRelease(fixture(), imageReceipt())).not.toHaveProperty("dmg");
    expect(qualifiedComputerUseRelease(withImage, receipt())).not.toHaveProperty("dmg");
    const mismatched = imageReceipt(); mismatched.dmg.sha256 = "d".repeat(64);
    expect(qualifiedComputerUseRelease(withImage, mismatched)).toMatchObject({ status: "ready" });
    expect(qualifiedComputerUseRelease(withImage, mismatched)).not.toHaveProperty("dmg");
    const unnotarized = imageReceipt(); unnotarized.dmg.notarized = false;
    expect(qualifiedComputerUseRelease(withImage, unnotarized)).not.toHaveProperty("dmg");
  });
  it("confirms the disk image is served before offering it from the receipt fallback", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let fetcher = stub(status(403), redirect(OBJECT_URL), Response.json(imageReceipt()), redirect(OBJECT_URL), redirect(OBJECT_URL), status(404));
    expect(await getComputerUseRelease()).toMatchObject({
      status: "ready", verification: "receipt",
      dmg: { downloadUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${image}`, size: 81000000, sha256: imageSha },
    });
    expect(fetcher.mock.calls[4][0]).toBe(`${COMPUTER_USE_REPO}/releases/download/v0.3.0/${image}`);
    expect(fetcher.mock.calls[4][1].method).toBe("HEAD");
    fetcher = stub(status(403), redirect(OBJECT_URL), Response.json(imageReceipt()), redirect(OBJECT_URL), status(404), status(404));
    const withoutImage = await getComputerUseRelease();
    expect(withoutImage).toMatchObject({ status: "ready", verification: "receipt" });
    expect(withoutImage).not.toHaveProperty("dmg");
    expect(fetcher).toHaveBeenCalledTimes(6);
  });
  it("qualifies the Windows x64 preview through the receipt fallback when the GitHub API is rate-limited", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const winHeadOk = new Response(null, { status: 200, headers: { "content-length": "33871500" } });
    const sums = new Response(`${windowsSha}  ${windowsZip}\r\n`, { status: 200 });
    const fetcher = stub(
      status(403),
      redirect(OBJECT_URL),
      Response.json(imageReceipt()),
      redirect(OBJECT_URL),
      redirect(OBJECT_URL),
      redirect(OBJECT_URL),
      Response.json(windowsReceipt()),
      redirect(OBJECT_URL),
      sums,
      redirect(OBJECT_URL),
      winHeadOk,
    );
    expect(await getComputerUseRelease()).toMatchObject({
      status: "ready",
      verification: "receipt",
      dmg: { downloadUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${image}`, size: 81000000, sha256: imageSha },
      windows: {
        downloadUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${windowsZip}`,
        size: 33871500,
        sha256: windowsSha,
        signed: false,
        receiptUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/windows-preview.json`,
        checksumsUrl: `${COMPUTER_USE_REPO}/releases/download/v0.3.0/SHA256SUMS-windows.txt`,
      },
    });
    expect(fetcher.mock.calls[9]).toEqual([
      `${COMPUTER_USE_REPO}/releases/download/v0.3.0/${windowsZip}`,
      expect.objectContaining({ method: "HEAD", redirect: "manual" }),
    ]);
    stub(
      status(403),
      redirect(OBJECT_URL),
      Response.json(receipt()),
      redirect(OBJECT_URL),
      redirect(OBJECT_URL),
      Response.json(windowsReceipt()),
      status(404),
    );
    const macOnly = await getComputerUseRelease();
    expect(macOnly).toMatchObject({ status: "ready", verification: "receipt" });
    expect(macOnly).not.toHaveProperty("windows");
  });
  it("offers the Windows x64 preview only when the uploaded archive and windows-preview.json agree", () => {
    const withWin = {
      ...fixture(),
      assets: [...fixture().assets, windowsAsset(), windowsReceiptAsset(), windowsSumsAsset()],
    };
    expect(qualifiedComputerUseRelease(withWin, receipt(), windowsReceipt())).toMatchObject({
      status: "ready",
      windows: {
        downloadUrl: windowsAsset().browser_download_url,
        size: 35000000,
        sha256: windowsSha,
        signed: false,
        receiptUrl: windowsReceiptAsset().browser_download_url,
        checksumsUrl: windowsSumsAsset().browser_download_url,
      },
    });
    expect(qualifiedComputerUseRelease(withWin, receipt())).not.toHaveProperty("windows");
    expect(qualifiedComputerUseRelease(withWin, receipt(), { ...windowsReceipt(), version: "0.2.9" })).toMatchObject({ status: "ready" });
    expect(qualifiedComputerUseRelease(withWin, receipt(), { ...windowsReceipt(), version: "0.2.9" })).not.toHaveProperty("windows");
    expect(qualifiedComputerUseRelease(withWin, receipt(), { ...windowsReceipt(), platform: "macos" })).not.toHaveProperty("windows");
    const withoutWinReceipt = { ...fixture(), assets: [...fixture().assets, windowsAsset()] };
    expect(qualifiedComputerUseRelease(withoutWinReceipt, receipt(), windowsReceipt())).not.toHaveProperty("windows");
  });
  it("loads windows-preview.json when present and keeps macOS ready if the Windows receipt fails", async () => {
    const withWin = {
      ...fixture(),
      assets: [...fixture().assets, windowsAsset(), windowsReceiptAsset(), windowsSumsAsset()],
    };
    let fetcher = stub(Response.json(withWin), Response.json(receipt()), Response.json(windowsReceipt()));
    expect(await getComputerUseRelease()).toMatchObject({
      status: "ready",
      verification: "github-digest",
      windows: {
        downloadUrl: windowsAsset().browser_download_url,
        size: 35000000,
        sha256: windowsSha,
        signed: false,
      },
    });
    expect(fetcher.mock.calls.map(c => c[0])).toEqual([
      API_LATEST,
      `${COMPUTER_USE_REPO}/releases/download/v0.3.0/release.json`,
      `${COMPUTER_USE_REPO}/releases/download/v0.3.0/windows-preview.json`,
    ]);
    expect(fetcher.mock.calls[2][1]).toMatchObject({ cache: "no-store", redirect: "manual" });
    expect(fetcher.mock.calls[2][1].headers).not.toHaveProperty("Authorization");
    fetcher = stub(Response.json(withWin));
    expect(await getComputerUseRelease()).toHaveProperty("windows");
    expect(fetcher).toHaveBeenCalledTimes(1);

    const replaced = { ...withWin, assets: withWin.assets.map(a => a.name === windowsZip ? { ...a, digest: `sha256:${"2".repeat(64)}` } : a) };
    fetcher = stub(Response.json(replaced), status(500));
    const macOnly = await getComputerUseRelease();
    expect(macOnly).toMatchObject({ status: "ready", verification: "github-digest" });
    expect(macOnly).not.toHaveProperty("windows");
    expect(fetcher.mock.calls.map(c => c[0])).toEqual([API_LATEST, windowsReceiptAsset().browser_download_url]);
  });
  it("keeps production builds offline without claiming that a release is available", async () => {
    vi.stubEnv("NEXT_PHASE", "phase-production-build");
    const fetcher = vi.fn(); vi.stubGlobal("fetch", fetcher);
    expect((await getComputerUseRelease()).status).toBe("unavailable");
    expect(fetcher).not.toHaveBeenCalled();
  });
});
