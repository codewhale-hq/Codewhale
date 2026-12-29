import { fetchWithoutRedirects } from "./bounded-body";
import { withPublicFallback } from "./github-auth";

/** The helper has its own release lifecycle, independent of the Codewhale CLI. */
export const COMPUTER_USE_REPO = "https://github.com/codewhale-hq/codewhale-cu-plugin";
const API = "https://api.github.com/repos/codewhale-hq/codewhale-cu-plugin";
/** Hosts GitHub redirects release downloads through; anything else is refused. */
const RELEASE_HOSTS = new Set(["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"]);

type RecordValue = Record<string, unknown>;
function record(value: unknown): RecordValue {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? value as RecordValue : {};
}

export type ComputerUseRelease = {
  status: "ready";
  version: string;
  url: string;
  downloadUrl: string;
  receiptUrl: string;
  sha256: string;
  size: number;
  /** Which independent evidence confirmed the archive: GitHub's asset digest via the API, or the packager's receipt via the release web endpoint. */
  verification: "github-digest" | "receipt";
  /** The notarized drag-to-Applications disk image, when the release carries one that its receipt qualifies. */
  dmg?: { downloadUrl: string; size: number; sha256: string };
  windows?: { downloadUrl: string; size: number; sha256: string; signed: boolean; receiptUrl: string; checksumsUrl?: string };
} | { status: "pending" | "unavailable" };

const IMAGE_LIMIT = 256 * 1024 * 1024;
const imageName = (version: string) => `Codewhale-Computer-Use-${version}-macos-universal.dmg`;
const windowsName = (version: string) => `Codewhale-Computer-Use-${version}-windows-x64-preview.zip`;
/** The receipt's disk-image entry, or null when absent or malformed. Absence is allowed; a malformed entry withholds the image only. */
function receiptImage(receipt: RecordValue, version: string) {
  if (!("dmg" in receipt)) return null;
  const image = record(receipt.dmg);
  return image.archive === imageName(version) && image.notarized === true
    && typeof image.sha256 === "string" && /^[0-9a-f]{64}$/.test(image.sha256)
    && Number.isSafeInteger(image.size) && (image.size as number) > 0 && (image.size as number) <= IMAGE_LIMIT
    ? { sha256: image.sha256, size: image.size as number } : null;
}

function receiptWindows(value: unknown, version: string) {
  const meta = record(value);
  return meta.version === version && meta.platform === "windows-x64" && typeof meta.signed === "boolean"
    ? { signed: meta.signed } : null;
}

function releaseAssets(value: unknown) {
  const release = record(value);
  const version = typeof release.tag_name === "string"
    ? /^v(\d+\.\d+\.\d+)$/.exec(release.tag_name)?.[1] : undefined;
  if (!version || release.draft !== false || release.prerelease !== false
    || typeof release.published_at !== "string" || !Number.isFinite(Date.parse(release.published_at))
    || release.html_url !== `${COMPUTER_USE_REPO}/releases/tag/v${version}`
    || !Array.isArray(release.assets)) return null;
  const assets = release.assets.map(record);
  const archive = `Codewhale-Computer-Use-${version}-macos-universal.zip`;
  const asset = (name: string) => {
    const matches = assets.filter(a => a.name === name);
    const a = matches[0];
    return matches.length === 1 && a.state === "uploaded"
      && a.browser_download_url === `${COMPUTER_USE_REPO}/releases/download/v${version}/${name}` ? a : null;
  };
  const zip = asset(archive), receipt = asset("release.json");
  if (!zip || !receipt || !Number.isSafeInteger(zip.size)
    || (zip.size as number) <= 0 || (zip.size as number) > 256 * 1024 * 1024
    || !Number.isSafeInteger(receipt.size) || (receipt.size as number) <= 0
    || (receipt.size as number) > 16 * 1024
    || typeof zip.digest !== "string" || !/^sha256:[0-9a-f]{64}$/.test(zip.digest)) return null;
  const image = asset(imageName(version));
  const dmg = image && Number.isSafeInteger(image.size) && (image.size as number) > 0 && (image.size as number) <= IMAGE_LIMIT
    && typeof image.digest === "string" && /^sha256:[0-9a-f]{64}$/.test(image.digest) ? image : null;
  const winArchive = asset(windowsName(version));
  const windows = winArchive && Number.isSafeInteger(winArchive.size) && (winArchive.size as number) > 0 && (winArchive.size as number) <= IMAGE_LIMIT
    && typeof winArchive.digest === "string" && /^sha256:[0-9a-f]{64}$/.test(winArchive.digest) ? winArchive : null;
  const winReceiptRaw = asset("windows-preview.json");
  const windowsReceipt = winReceiptRaw && Number.isSafeInteger(winReceiptRaw.size) && (winReceiptRaw.size as number) > 0
    && (winReceiptRaw.size as number) <= 16 * 1024 ? winReceiptRaw : null;
  const winSumsRaw = asset("SHA256SUMS-windows.txt");
  const windowsChecksums = winSumsRaw && Number.isSafeInteger(winSumsRaw.size) && (winSumsRaw.size as number) > 0
    && (winSumsRaw.size as number) <= 16 * 1024 ? winSumsRaw : null;
  return { version, archive, zip, receipt, dmg, windows, windowsReceipt, windowsChecksums };
}

/** A tag alone is not a download. Require the packager's qualification receipt
 * to match the uploaded archive and GitHub's independently computed digest. */
export function qualifiedComputerUseRelease(release: unknown, value: unknown, windowsValue?: unknown): ComputerUseRelease {
  const assets = releaseAssets(release), receipt = record(value);
  if (!assets) return { status: "pending" };
  const { version, archive, zip } = assets;
  const sha256 = (zip.digest as string).slice(7);
  if (receipt.version !== version || receipt.archive !== archive || receipt.platform !== "macos"
    || receipt.arch !== "universal" || receipt.notarized !== true
    || receipt.sha256 !== sha256 || receipt.size !== zip.size) return { status: "pending" };
  // The image is offered only when the receipt and GitHub's digest agree on it; otherwise the archive alone is offered.
  const image = receiptImage(receipt, version);
  const dmg = assets.dmg && image && (assets.dmg.digest as string).slice(7) === image.sha256 && assets.dmg.size === image.size
    ? { downloadUrl: assets.dmg.browser_download_url as string, size: image.size, sha256: image.sha256 } : undefined;
  const winMeta = assets.windows && assets.windowsReceipt ? receiptWindows(windowsValue, version) : null;
  const windows = assets.windows && assets.windowsReceipt && winMeta
    ? {
        downloadUrl: assets.windows.browser_download_url as string,
        size: assets.windows.size as number,
        sha256: (assets.windows.digest as string).slice(7),
        signed: winMeta.signed,
        receiptUrl: assets.windowsReceipt.browser_download_url as string,
        ...(assets.windowsChecksums ? { checksumsUrl: assets.windowsChecksums.browser_download_url as string } : {}),
      } : undefined;
  return {
    status: "ready", version, sha256, size: zip.size as number,
    url: `${COMPUTER_USE_REPO}/releases/tag/v${version}`,
    downloadUrl: zip.browser_download_url as string,
    receiptUrl: assets.receipt.browser_download_url as string,
    verification: "github-digest",
    ...(dmg ? { dmg } : {}),
    ...(windows ? { windows } : {}),
  };
}

async function boundedText(response: Response, limit: number): Promise<string> {
  if (!response.body) throw new Error("Missing release response");
  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let length = 0, text = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      length += value.byteLength;
      if (length > limit) throw new Error("Release response exceeds size limit");
      text += decoder.decode(value, { stream: true });
    }
    return text + decoder.decode();
  } finally { await reader.cancel(); reader.releaseLock(); }
}

async function boundedJson(response: Response, limit: number): Promise<unknown> {
  return JSON.parse(await boundedText(response, limit));
}

function parseChecksumsLine(text: string, expectedFile: string): string | null {
  const matches: string[] = [];
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    const match = /^([0-9a-f]{64})[ \t]+\*?(.+)$/.exec(line);
    if (match && match[2].trim() === expectedFile) matches.push(match[1]);
  }
  return matches.length === 1 ? matches[0] : null;
}

const RECEIPT_CACHE_TTL_MS = 300_000;
const RECEIPT_CACHE_MAX_ENTRIES = 16;
const receiptCache = new Map<string, { value: unknown; expiresAt: number }>();

export function resetComputerUseReceiptCache(): void {
  receiptCache.clear();
}

function getCachedReceipt(key: string, now: number): unknown | undefined {
  const entry = receiptCache.get(key);
  if (!entry) return undefined;
  if (entry.expiresAt <= now) {
    receiptCache.delete(key);
    return undefined;
  }
  return entry.value;
}

function setCachedReceipt(key: string, value: unknown, now: number): void {
  for (const [k, entry] of receiptCache) {
    if (entry.expiresAt <= now) receiptCache.delete(k);
  }
  if (receiptCache.has(key)) receiptCache.delete(key);
  while (receiptCache.size >= RECEIPT_CACHE_MAX_ENTRIES) {
    const oldest = receiptCache.keys().next().value;
    if (oldest === undefined) break;
    receiptCache.delete(oldest);
  }
  receiptCache.set(key, { value, expiresAt: now + RECEIPT_CACHE_TTL_MS });
}

function isAllowedReleaseUrl(url: URL): boolean {
  return (
    url.protocol === "https:" &&
    RELEASE_HOSTS.has(url.hostname) &&
    url.port === "" &&
    url.username === "" &&
    url.password === ""
  );
}

const WEB_HEADERS = { "User-Agent": "codewhale-web" };

/** Request a release web endpoint, following at most three 302s and only onto GitHub's release hosts over https. */
async function fetchReleaseWeb(url: string, method: "GET" | "HEAD" = "GET"): Promise<Response> {
  const initial = new URL(url);
  if (!isAllowedReleaseUrl(initial)) throw new Error(`Release host refused: ${initial.hostname}`);
  for (let hops = 0; ; hops++) {
    const response = await fetch(url, { method, cache: "no-store", redirect: "manual", headers: WEB_HEADERS, signal: AbortSignal.timeout(5000) });
    if (![301, 302, 307, 308].includes(response.status)) return response;
    await response.body?.cancel().catch(() => undefined);
    const location = response.headers.get("location");
    if (!location) throw new Error("Release redirect without a location");
    const target = new URL(location, url);
    if (hops >= 3 || !isAllowedReleaseUrl(target)) {
      throw new Error(`Release redirect refused: ${target.hostname}`);
    }
    url = target.href;
  }
}

async function receiptQualifiedWindows(version: string) {
  try {
    const receiptUrl = `${COMPUTER_USE_REPO}/releases/download/v${version}/windows-preview.json`;
    const winRes = await fetchReleaseWeb(receiptUrl);
    if (!winRes.ok) {
      await winRes.body?.cancel();
      return undefined;
    }
    const winMeta = receiptWindows(await boundedJson(winRes, 16 * 1024), version);
    if (!winMeta) return undefined;
    const checksumsUrl = `${COMPUTER_USE_REPO}/releases/download/v${version}/SHA256SUMS-windows.txt`;
    const sumsRes = await fetchReleaseWeb(checksumsUrl);
    if (!sumsRes.ok) {
      await sumsRes.body?.cancel();
      return undefined;
    }
    const fileName = windowsName(version);
    const sha256 = parseChecksumsLine(await boundedText(sumsRes, 16 * 1024), fileName);
    if (!sha256) return undefined;
    const downloadUrl = `${COMPUTER_USE_REPO}/releases/download/v${version}/${fileName}`;
    const head = await fetchReleaseWeb(downloadUrl, "HEAD");
    await head.body?.cancel();
    if (!head.ok) return undefined;
    const size = Number(head.headers.get("content-length"));
    if (!Number.isSafeInteger(size) || size <= 0 || size > IMAGE_LIMIT) return undefined;
    return { downloadUrl, size, sha256, signed: winMeta.signed, receiptUrl, checksumsUrl };
  } catch {
    return undefined;
  }
}

/** Resolve the download without the GitHub API: read the latest receipt from the
 * release web endpoint, then confirm GitHub serves the archive the receipt names. */
async function receiptQualifiedRelease(): Promise<ComputerUseRelease> {
  try {
    const response = await fetchReleaseWeb(`${COMPUTER_USE_REPO}/releases/latest/download/release.json`);
    if (!response.ok) {
      await response.body?.cancel().catch(() => undefined);
      return { status: response.status === 404 ? "pending" : "unavailable" };
    }
    const receipt = record(await boundedJson(response, 16 * 1024));
    const version = typeof receipt.version === "string" && /^\d+\.\d+\.\d+$/.test(receipt.version) ? receipt.version : null;
    const archive = `Codewhale-Computer-Use-${version}-macos-universal.zip`;
    if (!version || receipt.platform !== "macos" || receipt.arch !== "universal" || receipt.notarized !== true
      || receipt.archive !== archive || typeof receipt.sha256 !== "string" || !/^[0-9a-f]{64}$/.test(receipt.sha256)
      || !Number.isSafeInteger(receipt.size) || (receipt.size as number) <= 0
      || (receipt.size as number) > 256 * 1024 * 1024) return { status: "unavailable" };
    const served = async (name: string) => {
      const head = await fetch(`${COMPUTER_USE_REPO}/releases/download/v${version}/${name}`, { method: "HEAD", cache: "no-store", redirect: "manual", headers: WEB_HEADERS, signal: AbortSignal.timeout(5000) });
      await head.body?.cancel();
      return head.status === 302 || head.status === 200;
    };
    const downloadUrl = `${COMPUTER_USE_REPO}/releases/download/v${version}/${archive}`;
    if (!(await served(archive))) return { status: "unavailable" };
    const image = receiptImage(receipt, version);
    const dmg = image && (await served(imageName(version)))
      ? { downloadUrl: `${COMPUTER_USE_REPO}/releases/download/v${version}/${imageName(version)}`, ...image } : undefined;
    const windows = await receiptQualifiedWindows(version);
    return {
      status: "ready", version, sha256: receipt.sha256, size: receipt.size as number,
      url: `${COMPUTER_USE_REPO}/releases/tag/v${version}`, downloadUrl,
      receiptUrl: `${COMPUTER_USE_REPO}/releases/download/v${version}/release.json`,
      verification: "receipt",
      ...(dmg ? { dmg } : {}),
      ...(windows ? { windows } : {}),
    };
  } catch (error) {
    console.error("computer-use release fallback failed", error instanceof Error ? error.message : String(error));
    return { status: "unavailable" };
  }
}

export async function getComputerUseRelease(token?: string): Promise<ComputerUseRelease> {
  // Match the site's offline build policy; ISR resolves availability after deployment.
  if (process.env.NEXT_PHASE === "phase-production-build") return { status: "unavailable" };
  try {
    const options = { next: { revalidate: 300 }, signal: AbortSignal.timeout(5000) };
    const response = await withPublicFallback(token, (auth) => fetchWithoutRedirects(`${API}/releases/latest`, {
      ...options,
      headers: { Accept: "application/vnd.github+json", "User-Agent": "codewhale-web", "X-GitHub-Api-Version": "2022-11-28", ...auth },
    }));
    if (!response.ok) {
      await response.body?.cancel().catch(() => undefined);
      if (response.status === 404) return { status: "pending" };
      console.error("computer-use release check", response.status);
      return receiptQualifiedRelease();
    }
    const release = await boundedJson(response, 128 * 1024);
    const assets = releaseAssets(release);
    if (!assets) return { status: "pending" };
    const receiptUrl = assets.receipt.browser_download_url as string;
    const cacheKey = JSON.stringify([assets.version, receiptUrl, assets.zip.digest, assets.receipt.size, assets.receipt.digest, assets.dmg?.digest]);
    let parsed = getCachedReceipt(cacheKey, Date.now());
    if (parsed === undefined) {
      try {
        const receipt = await fetchReleaseWeb(receiptUrl);
        if (!receipt.ok) {
          await receipt.body?.cancel().catch(() => undefined);
          return { status: "unavailable" };
        }
        parsed = await boundedJson(receipt, 16 * 1024);
      } catch {
        return { status: "unavailable" };
      }
      const qualified = qualifiedComputerUseRelease(release, parsed);
      if (qualified.status !== "ready") return qualified;
      setCachedReceipt(cacheKey, parsed, Date.now());
    }
    let windowsReceipt: unknown;
    if (assets.windows && assets.windowsReceipt) {
      const windowsUrl = assets.windowsReceipt.browser_download_url as string;
      const windowsKey = JSON.stringify([assets.version, windowsUrl, assets.windows.digest, assets.windowsReceipt.size, assets.windowsReceipt.digest]);
      windowsReceipt = getCachedReceipt(windowsKey, Date.now());
      if (windowsReceipt === undefined) {
        try {
          const winRes = await fetchReleaseWeb(windowsUrl);
          if (winRes.ok) windowsReceipt = await boundedJson(winRes, 16 * 1024);
          else await winRes.body?.cancel().catch(() => undefined);
          if (receiptWindows(windowsReceipt, assets.version)) setCachedReceipt(windowsKey, windowsReceipt, Date.now());
        } catch {}
      }
    }
    return qualifiedComputerUseRelease(release, parsed, windowsReceipt);
  } catch (error) {
    console.error("computer-use release check failed", error instanceof Error ? error.message : String(error));
    return receiptQualifiedRelease();
  }
}
