import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ALL_LOCALES } from "./i18n/config";
import { getChrome } from "./i18n/dictionaries";
import { NextRequest } from "next/server";
import { middleware } from "../middleware";
import { footerDocsLinks, footerLegalLinks, footerProductLinks, footerProjectLinks, navLinks, signInLink } from "./i18n/links";
import { PERMANENT_ROUTE_REDIRECTS, REDIRECTED_ROUTES } from "./route-redirects";
import { AVAILABILITY_ROWS, describeRow } from "./content/availability";
import { aptInstallLines, desktopDownload, desktopDownloads, linuxDownloads, parseDesktopRelease, type DesktopReleaseFact } from "./desktop-release";
import { FOUNDER_SWITCHES, FOUNDER_SWITCH_VALUES } from "./founder-switches";
import { STATE_CHROME_KEY, SURFACE_IDS, SURFACE_STATES, stateLabel, surfaceCapabilities, surfaceState } from "./surface-states";
import { DesktopDownloadBlock, LinuxDownloadBlock } from "../components/desktop-download";
import HomePage from "../app/[locale]/page";
import ContributePage from "../app/[locale]/contribute/page";
import { extractHtmlText } from "./test-html-text";

const holder = vi.hoisted(() => ({ release: null as unknown }));
vi.mock("./desktop-release", async (importOriginal) => {
  const real = await importOriginal<typeof import("./desktop-release")>();
  return {
    ...real,
    get DESKTOP_RELEASE() {
      return holder.release;
    },
  };
});
vi.mock("next/navigation", () => ({ redirect: vi.fn(), notFound: vi.fn(), usePathname: () => "/en", useRouter: () => ({}) }));

const WEB = new URL("..", import.meta.url).pathname;
const LOCALES = ALL_LOCALES.map((entry) => entry.code);
const SHA = "a".repeat(64);

const fixture: DesktopReleaseFact = {
  tag: "v1.2.3",
  version: "1.2.3",
  publishedAt: "2026-12-01T10:00:00Z",
  readAt: "2026-12-01T11:00:00Z",
  url: "https://github.com/codewhale-hq/codewhale-app/releases/tag/v1.2.3",
  assets: [
    {
      name: "Codewhale-1.2.3-arm64.dmg",
      platform: "macos",
      size: 123_456_789,
      sha256: SHA,
      signed: true,
      notarized: true,
      url: "https://github.com/codewhale-hq/codewhale-app/releases/download/v1.2.3/Codewhale-1.2.3-arm64.dmg",
    },
  ],
};

const APT = {
  repository: "https://downloads.codewhale.net/desktop/apt",
  keyUrl: "https://downloads.codewhale.net/desktop/apt/codewhale-archive-keyring.asc",
  suite: "stable",
  component: "main",
  architecture: "amd64" as const,
  package: "codewhale-desktop",
  keyFingerprint: "FE6EED0815F6796F0617D07A8D1B59648C382CE9",
};
const APPIMAGE_SHA = "c".repeat(64);
const deb = {
  name: "codewhale-desktop_1.2.3_amd64.deb",
  platform: "linux",
  kind: "deb",
  arch: "x64",
  size: 98_000_000,
  sha256: "d".repeat(64),
  url: "https://downloads.codewhale.net/apt/pool/main/c/codewhale-desktop/codewhale-desktop_1.2.3_amd64.deb",
  apt: APT,
} as const;
const appImage = {
  name: "Codewhale-1.2.3-x64.AppImage",
  platform: "linux",
  kind: "appimage",
  arch: "x64",
  size: 105_300_000,
  sha256: APPIMAGE_SHA,
  url: "https://downloads.codewhale.net/desktop/Codewhale-1.2.3-x64.AppImage",
} as const;
const withLinux = { ...fixture, assets: [...fixture.assets, deb, appImage] } as DesktopReleaseFact;

type Page = (props: { params: Promise<{ locale: string }>; searchParams: Promise<Record<string, string>> }) => Promise<unknown> | unknown;
const render = async (page: Page, locale = "en") =>
  renderToStaticMarkup((await page({ params: Promise.resolve({ locale }), searchParams: Promise.resolve({}) })) as never);

beforeEach(() => {
  holder.release = null;
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("network down"); }));
  vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("every surface state has copy in every locale", () => {
  it.each(LOCALES)("%s", (locale) => {
    const chrome = getChrome(locale);
    for (const state of SURFACE_STATES) {
      const label = stateLabel(state, locale);
      expect(label, `${locale} ${state}`).toBeTruthy();
      expect(label).toBe(chrome[STATE_CHROME_KEY[state]]);
    }
    expect(chrome.numbersAsOf).toContain("{date}");
    expect(chrome.downloadVersion).toContain("{version}");
    expect(chrome.downloadSize).toContain("{size}");
    for (const key of ["downloadMacos", "downloadFile", "downloadChecksum", "downloadSigned", "downloadLinux", "downloadAptTitle", "downloadAptTrust", "downloadAppImage", "downloadAppImageTrust"] as const) expect(chrome[key]).toBeTruthy();
  });

  it("gives every state its own word within a locale", () => {
    for (const locale of LOCALES) {
      const labels = SURFACE_STATES.map((state) => stateLabel(state, locale));
      expect(new Set(labels).size, locale).toBe(labels.length);
    }
  });

  it("maps every state to a chrome key", () => {
    expect(Object.keys(STATE_CHROME_KEY).sort()).toEqual([...SURFACE_STATES].sort());
  });
});

describe("today's surface states", () => {
  it("are the committed values", () => {
    expect(Object.fromEntries(SURFACE_IDS.map((id) => [id, surfaceState(id)]))).toEqual({
      terminal: "released",
      "local-browser": "released",
      vscode: "available",
      desktop: "dev",
      "hosted-web": "not_open",
      "cloud-computers": "invite_only",
      accounts: "open",
      phone: "not_public",
      "computer-use": "beta",
    });
  });

  it("read in English and Chinese as the permitted wording", () => {
    expect(stateLabel("dev", "en")).toBe("Development build");
    expect(stateLabel("not_open", "en")).toBe("Not open yet");
    expect(stateLabel("invite_only", "en")).toBe("Invite-only");
    expect(stateLabel("dev", "zh")).toBe("开发版本");
    expect(stateLabel("not_open", "zh")).toBe("暂未开放");
  });

  it("render the status of every availability row from its state", () => {
    for (const row of AVAILABILITY_ROWS) {
      const view = describeRow(row, "en");
      expect(view.status).toBe(stateLabel(surfaceState(row.id), "en"));
      expect(view.downloads).toEqual([]);
    }
  });

  it("agree with the sign-in page, which says cloud computers are invite-only", async () => {
    const { ACCOUNT_ENTRY_COPY } = await import("./content/account-entry");
    expect(surfaceState("cloud-computers")).toBe("invite_only");
    expect(ACCOUNT_ENTRY_COPY.lede.en).toMatch(/invite-only/);
  });
});

describe("founder-set switches", () => {
  it("default to off, each with the decision that set it", () => {
    expect(FOUNDER_SWITCH_VALUES).toEqual({ cloudInvitationsOpen: false, plansPublished: false, cloudComputersBeyondInvite: false, namedVendorAgentsOverAcp: false, accountSignInOffered: false });
    for (const entry of Object.values(FOUNDER_SWITCHES)) expect(entry.decision).toMatch(/§\d/);
  });

  it("are not read from the environment", () => {
    const source = readFileSync(join(WEB, "lib/founder-switches.ts"), "utf8");
    expect(source).not.toMatch(/process\.env|import\.meta\.env|getEnv/);
  });

  it("open a request path only for cloud computers and only when the cloud switch is on", () => {
    const on = { ...FOUNDER_SWITCH_VALUES, cloudInvitationsOpen: true };
    expect(surfaceCapabilities("cloud-computers").requestAccess).toBe(false);
    expect(surfaceCapabilities("cloud-computers", { switches: on }).requestAccess).toBe(true);
    for (const id of SURFACE_IDS.filter((candidate) => candidate !== "cloud-computers")) {
      expect(surfaceCapabilities(id, { switches: on }).requestAccess, id).toBe(false);
    }
  });

  it("never link a surface that is not open or not public", () => {
    expect(surfaceCapabilities("hosted-web").link).toBe(false);
    expect(surfaceCapabilities("phone").link).toBe(false);
    expect(surfaceCapabilities("terminal").link).toBe(true);
  });
});

describe("the desktop download", () => {
  it("is the published macOS release today, and without release data the desktop is a development build", () => {
    const published = parseDesktopRelease(JSON.parse(readFileSync(join(WEB, "data/desktop-published-release.json"), "utf8")));
    expect(published).not.toBeNull();
    expect(desktopDownloads(published).map((download) => download.arch)).toEqual(["arm64", "x64"]);
    expect(surfaceState("desktop", { desktopRelease: published })).toBe("released");
    expect(surfaceCapabilities("desktop", { desktopRelease: published }).download).toBe(true);
    expect(surfaceState("desktop", { desktopRelease: null })).toBe("dev");
    expect(desktopDownload(null)).toBeNull();
  });

  it("is offered only for a signed, notarized macOS asset with a checksum", () => {
    expect(parseDesktopRelease(fixture)).toEqual(fixture);
    const asset = fixture.assets[0];
    const variants: unknown[] = [
      { ...fixture, assets: [{ ...asset, signed: false }] },
      { ...fixture, assets: [{ ...asset, notarized: false }] },
      { ...fixture, assets: [{ ...asset, sha256: null }] },
      { ...fixture, assets: [{ ...asset, sha256: "abc" }] },
      { ...fixture, assets: [{ ...asset, platform: "windows" }] },
      { ...fixture, assets: [{ ...asset, size: 0 }] },
      { ...fixture, assets: [{ ...asset, url: "http://github.com/codewhale-hq/x.dmg" }] },
      { ...fixture, assets: [{ ...asset, url: "https://example.com/x.dmg" }] },
      { ...fixture, tag: "1.2.3" },
      { ...fixture, version: "9.9.9" },
      { ...fixture, publishedAt: "never" },
      { ...fixture, assets: [] },
    ];
    for (const variant of variants) expect(desktopDownload(parseDesktopRelease(variant)), JSON.stringify(variant)).toBeNull();
  });

  it("makes the desktop state released and shows version, size and checksum", () => {
    expect(surfaceState("desktop", { desktopRelease: fixture })).toBe("released");
    const row = AVAILABILITY_ROWS.find((candidate) => candidate.id === "desktop")!;
    const view = describeRow(row, "en", fixture);
    expect(view.status).toBe("Released");
    expect(view.detail).not.toMatch(/No public download/);
    const html = renderToStaticMarkup(DesktopDownloadBlock({ downloads: view.downloads, locale: "en" }));
    expect(html).toContain('aria-label="Download · macOS"');
    expect(html).not.toContain("Apple silicon");
    expect(html).toContain(fixture.assets[0].url);
    expect(html).toContain("Version 1.2.3");
    expect(html).toContain("123.5 MB");
    expect(html).toContain(SHA);
  });

  it("offers the Apple silicon and Intel installers separately, each with its own size and checksum", () => {
    const arm = fixture.assets[0];
    const intelSha = "b".repeat(64);
    const intel = { ...arm, name: "Codewhale-1.2.3-x64.dmg", size: 234_567_890, sha256: intelSha, url: arm.url.replace("arm64", "x64") };
    const both = { ...fixture, assets: [intel, arm] };
    expect(desktopDownloads(both).map((download) => download.arch)).toEqual(["arm64", "x64"]);
    expect(desktopDownload(both)?.url).toBe(arm.url);
    const html = renderToStaticMarkup(DesktopDownloadBlock({ downloads: desktopDownloads(both), locale: "en" }));
    expect(html.indexOf("Apple silicon")).toBeGreaterThan(-1);
    expect(html.indexOf("Intel")).toBeGreaterThan(html.indexOf("Apple silicon"));
    for (const expected of [arm.url, intel.url, SHA, intelSha, "123.5 MB", "234.6 MB"]) expect(html).toContain(expected);
    const names = [...html.matchAll(/aria-label="([^"]*)"/g)].map((match) => match[1]);
    expect(names).toEqual(["Download · macOS · Apple silicon", "Download · macOS · Intel"]);
  });

  it.each(["en", "zh"])("renders on /app in %s only when the release object is present", async (locale) => {
    const { default: AppPage } = await import("../app/[locale]/app/page");
    for (const page of [AppPage]) {
      holder.release = null;
      expect(await render(page as Page, locale)).not.toContain(SHA);
      holder.release = fixture;
      const html = await render(page as Page, locale);
      expect(html).toContain(SHA);
      expect(html).toContain(getChrome(locale).downloadMacos);
      expect(html).toContain("1.2.3");
    }
  });

  it("links the desktop app in the footer only while a desktop download is published", () => {
    const chrome = getChrome("en");
    holder.release = null;
    expect(footerProductLinks("en", chrome).map((link) => link.href)).not.toContain("/en/app");
    holder.release = fixture;
    expect(footerProductLinks("en", chrome)[0]).toEqual({ href: "/en/app", label: chrome.navDesktop });
  });
});

describe("the Linux desktop download", () => {
  it("parses only the exact deb and AppImage shapes", () => {
    expect(parseDesktopRelease(withLinux)).toEqual(withLinux);
    const bad: unknown[] = [
      { ...deb, notarized: true },
      { ...deb, signed: true },
      { ...appImage, notarized: true },
      { ...appImage, signed: true },
      { ...appImage, apt: APT },
      { ...appImage, sha256: undefined },
      { ...deb, sha256: "abc" },
      { ...deb, apt: undefined },
      { ...deb, apt: { ...APT, repository: "https://example.com/apt" } },
      { ...deb, apt: { ...APT, repository: "http://downloads.codewhale.net/apt" } },
      { ...deb, apt: { ...APT, keyUrl: "http://downloads.codewhale.net/k.asc" } },
      { ...deb, apt: { ...APT, keyUrl: "https://downloads.codewhale.net/k.asc; rm -rf ~" } },
      { ...deb, apt: { ...APT, package: "codewhale desktop" } },
      { ...deb, apt: { ...APT, suite: "$(id)" } },
      { ...deb, apt: { ...APT, extra: "x" } },
      { ...deb, apt: { ...APT, architecture: undefined } },
      { ...deb, apt: { ...APT, architecture: "i386" } },
      { ...deb, apt: { ...APT, architecture: "amd64; id" } },
      { ...deb, apt: { ...APT, keyFingerprint: undefined } },
      { ...deb, apt: { ...APT, keyFingerprint: APT.keyFingerprint.toLowerCase() } },
      { ...deb, apt: { ...APT, keyFingerprint: APT.keyFingerprint.slice(1) } },
      { ...deb, apt: { ...APT, keyFingerprint: `${APT.keyFingerprint}0` } },
      { ...deb, apt: { ...APT, keyFingerprint: `${APT.keyFingerprint.slice(0, 39)}G` } },
      { ...deb, apt: { ...APT, keyUrl: "https://downloads.codewhale.net/desktop/apt/" } },
      { ...deb, apt: { ...APT, keyUrl: "https://downloads.codewhale.net/desktop/apt/.asc" } },
      { ...deb, arch: "arm64" },
      { ...appImage, arch: undefined },
      { ...appImage, kind: "rpm" },
      { ...appImage, kind: undefined },
      { ...appImage, url: "https://example.com/x.AppImage" },
    ];
    for (const asset of bad) expect(parseDesktopRelease({ ...fixture, assets: [...fixture.assets, asset] }), JSON.stringify(asset)).toBeNull();
  });

  it("leaves the macOS download and the primary download unchanged", () => {
    expect(desktopDownloads(withLinux)).toEqual(desktopDownloads(fixture));
    expect(desktopDownload(withLinux)).toEqual(desktopDownload(fixture));
    expect(linuxDownloads(fixture)).toBeNull();
    expect(linuxDownloads(null)).toBeNull();
  });

  it("labels Linux independently when macOS moves ahead and rejects conflicting Linux packages", () => {
    const newerMac = { ...withLinux, tag: "v1.2.4", version: "1.2.4" };
    const linux = linuxDownloads(newerMac)!;
    expect(linux.version).toBe("1.2.3");
    expect(renderToStaticMarkup(LinuxDownloadBlock({ linux, locale: "en" }))).toContain("Version 1.2.3");
    const newerImage = { ...appImage, name: appImage.name.replace("1.2.3", "1.2.4"), url: appImage.url.replace("1.2.3", "1.2.4") };
    expect(linuxDownloads({ ...newerMac, assets: [deb, newerImage] })).toBeNull();
    expect(linuxDownloads({ ...newerMac, assets: [{ ...appImage, url: newerImage.url }] })).toBeNull();
  });

  it("renders the apt lines, the key URL and the AppImage checksum", () => {
    const linux = linuxDownloads(withLinux)!;
    const lines = aptInstallLines(linux.apt!).split("\n");
    expect(lines).toEqual([
      "sudo install -d -m 0755 /etc/apt/keyrings",
      "curl -fsSL https://downloads.codewhale.net/desktop/apt/codewhale-archive-keyring.asc | sudo tee /etc/apt/keyrings/codewhale-archive-keyring.asc >/dev/null",
      'echo "deb [arch=amd64 signed-by=/etc/apt/keyrings/codewhale-archive-keyring.asc] https://downloads.codewhale.net/desktop/apt stable main" | sudo tee /etc/apt/sources.list.d/codewhale.list >/dev/null',
      "sudo apt update && sudo apt install codewhale-desktop",
    ]);
    expect(lines.join("\n")).not.toContain("gpg");
    const html = renderToStaticMarkup(LinuxDownloadBlock({ linux, locale: "en" }));
    expect(html).toContain(APT.keyUrl);
    expect(html).toContain("FE6E ED08 15F6 796F 0617 D07A 8D1B 5964 8C38 2CE9");
    expect(html).toContain("should have the fingerprint");
    expect(html).toContain(APPIMAGE_SHA);
    expect(html).toContain(appImage.url);
    expect(html).toContain("105.3 MB");
    expect(html).toContain("does not update itself yet");
    expect(html).not.toMatch(/notarized/i);
  });

  it("says macOS only, or macOS and Linux, from the data on the page and the row", async () => {
    const row = AVAILABILITY_ROWS.find((candidate) => candidate.id === "desktop")!;
    expect(describeRow(row, "en", fixture).detail).not.toContain("Linux");
    expect(describeRow(row, "en", withLinux).detail).toContain("macOS and Linux");
    expect(describeRow(row, "zh", withLinux).detail).toContain("Linux");
    const { appHeaderCopy } = await import("./content/app-page");
    const macOnly = appHeaderCopy("en", fixture);
    expect(macOnly.notes.mac).toContain(`Version ${fixture.version} for macOS`);
    expect(macOnly.notes.linux).toBe("");
    expect(macOnly.notes.other).not.toContain("Linux");
    expect(macOnly.description).not.toContain("Linux");
    const both = appHeaderCopy("en", withLinux);
    expect(both.notes.linux).toContain(`Version ${fixture.version} for Linux x64`);
    expect(both.notes.other).toContain("Linux x64");
    expect(both.description).toContain("macOS and Linux");
    expect(appHeaderCopy("en", null).notes).toEqual({ mac: "", linux: "", other: appHeaderCopy("en", fixture).notes.other });
  });

  it.each(["en", "zh"])("leads /app in %s with the download when the record has one, and with the terminal when it has none", async (locale) => {
    const { default: AppPage } = await import("../app/[locale]/app/page");
    const { APP_COPY } = await import("./content/app-page");
    const copy = locale === "zh" ? "zh" : "en";

    holder.release = withLinux;
    const released = await render(AppPage as Page, locale);
    const hero = released.slice(released.indexOf("<header"), released.indexOf("</header>"));
    expect(hero).toContain(`href="${fixture.assets[0].url}"`);
    expect(hero).toContain('href="#download"');
    expect(hero).toContain(APP_COPY.title[copy]);
    expect(hero).toContain(APP_COPY.lede[copy]);
    expect(hero).not.toContain(APP_COPY.actions.install[copy]);
    expect(hero.match(/<img /g)).toHaveLength(2);
    expect(released).toContain('id="download"');
    expect(released).toContain('id="download-linux"');
    expect(released).toContain('id="first-task"');
    expect(released.indexOf('id="download"')).toBeLessThan(released.indexOf('id="app-runs"'));
    expect(released).toContain(APP_COPY.closingDesktopTitle[copy]);
    expect(released).not.toContain(APP_COPY.closingTitle[copy]);
    const pageIds = [...released.matchAll(/ id="([^"]+)"/g)].map((match) => match[1]);
    expect(new Set(pageIds).size).toBe(pageIds.length);
    const table = released.slice(released.indexOf("<table"), released.indexOf("</table>"));
    expect(table.match(/<tr/g)).toHaveLength(6);
    expect(table).not.toContain('href="#download"');

    holder.release = null;
    const unreleased = await render(AppPage as Page, locale);
    expect(unreleased).not.toContain('id="download"');
    expect(unreleased).not.toContain('id="first-task"');
    expect(unreleased).not.toContain('href="#download"');
    expect(unreleased).toContain(APP_COPY.titleNoDownload[copy]);
    expect(unreleased).toContain(APP_COPY.ledeNoDownload[copy]);
    expect(unreleased).not.toContain(APP_COPY.title[copy]);
    expect(unreleased).not.toContain(APP_COPY.lede[copy]);
    expect(unreleased).toContain(APP_COPY.actions.install[copy]);
    expect(unreleased).toContain(APP_COPY.closingTitle[copy]);
  });

  it.each(["en", "zh"])("renders on /app in %s only when Linux assets are present, and macOS-only output is unchanged", async (locale) => {
    const { default: AppPage } = await import("../app/[locale]/app/page");
    holder.release = fixture;
    const macOnly = await render(AppPage as Page, locale);
    expect(macOnly).toContain(SHA);
    expect(macOnly).not.toContain("apt install");
    expect(macOnly).not.toContain(APPIMAGE_SHA);
    expect(macOnly).not.toMatch(/Linux x64 (computer|电脑)/);
    holder.release = withLinux;
    const both = await render(AppPage as Page, locale);
    expect(both).toContain(SHA);
    expect(both).toContain(APPIMAGE_SHA);
    expect(both).toContain(APT.keyUrl);
    expect(both).toContain(`sudo apt update &amp;&amp; sudo apt install ${APT.package}`);
    expect(both).toMatch(/Linux x64 (computer|电脑)/);
    holder.release = { ...fixture, assets: [deb, appImage] } as DesktopReleaseFact;
    expect(await render(AppPage as Page, locale)).not.toContain(APPIMAGE_SHA);
  });
});

const PAGES: [string, () => Promise<{ default: unknown }>][] = [
  ["", () => import("../app/[locale]/page")],
  ["app", () => import("../app/[locale]/app/page")],
  ["install", () => import("../app/[locale]/install/page")],
  ["signin", () => import("../app/[locale]/signin/page")],
  ["faq", () => import("../app/[locale]/faq/page")],
  ["features", () => import("../app/[locale]/features/page")],
  ["models", () => import("../app/[locale]/models/page")],
  ["plugins", () => import("../app/[locale]/plugins/page")],
  ["computer-use", () => import("../app/[locale]/computer-use/page")],
  ["contribute", () => import("../app/[locale]/contribute/page")],
  ["docs", () => import("../app/[locale]/docs/page")],
  ["docs/constitution", () => import("../app/[locale]/docs/constitution/page")],
];

describe("with both founder switches off, no page offers a download or a request path", () => {
  const pages = PAGES;
  const INSTALLER = /\.(?:dmg|pkg|msi|exe)(?:["?#]|$)|downloads\.codewhale\.net/i;
  const REQUEST_PATH = /request access|request an invite|request an invitation|join the waitlist|waitlist|apply for access/i;

  it.each(["en", "zh"])("holds in %s", async (locale) => {
    const downloadWords = [getChrome("en").downloadMacos, getChrome("zh").downloadMacos];
    for (const [name, load] of pages) {
      const html = await render((await load()).default as Page, locale);
      const text = extractHtmlText(html, { stripScripts: true, tagReplacement: " " });
      const hrefs = [...html.matchAll(/href="([^"]*)"/g)].map((match) => match[1]);
      expect(hrefs.find((href) => INSTALLER.test(href)), `${locale}/${name} installer link`).toBeUndefined();
      expect(text.match(REQUEST_PATH)?.[0], `${locale}/${name} request path`).toBeUndefined();
      for (const word of downloadWords) expect(text, `${locale}/${name} download button`).not.toContain(word);
    }
  });
});

describe("no page links to a missing or gone route", () => {
  const ROUTE_ROOT = join(WEB, "app/[locale]");
  const REDIRECTS = new Set([...REDIRECTED_ROUTES, "signup", "terms", "privacy", "legal"]);

  function routeExists(path: string): boolean {
    const segments = path.split("/").filter(Boolean);
    if (segments.length === 0) return true;
    if (REDIRECTS.has(segments[0])) return true;
    let dir = ROUTE_ROOT;
    for (const segment of segments) {
      if (existsSync(join(dir, segment))) {
        dir = join(dir, segment);
        continue;
      }
      const dynamic = existsSync(dir) && readdirSync(dir).find((entry) => /^\[[^.\]]+\]$/.test(entry));
      if (!dynamic) return false;
      dir = join(dir, dynamic);
    }
    return existsSync(join(dir, "page.tsx"));
  }

  it.each(["en", "zh"])("answers every header and footer link in %s with a page that exists", (locale) => {
    const chrome = getChrome(locale);
    const links = [
      ...navLinks(locale, chrome),
      signInLink(locale, chrome),
      ...footerProductLinks(locale, chrome),
      ...footerDocsLinks(locale, chrome),
      ...footerProjectLinks(locale, chrome),
      ...footerLegalLinks(locale, chrome, "Usage"),
    ];
    for (const link of links.filter((l) => l.href.startsWith("/"))) {
      const path = link.href.replace(/#.*$/, "").replace(new RegExp(`^/${locale}`), "");
      expect(routeExists(path), `${locale} chrome link ${link.href}`).toBe(true);
      expect(REDIRECTED_ROUTES.includes(path.split("/")[1] ?? ""), `${link.href} is a redirect`).toBe(false);
    }
    for (const link of links.filter((l) => !l.href.startsWith("/"))) expect(link.href, link.label).toMatch(/^https:\/\//);
  });

  it.each(["", "/en", "/zh", "/ar"])("redirects every merged route permanently to a page that exists, under %s", (prefix) => {
    for (const [segment, target] of Object.entries(PERMANENT_ROUTE_REDIRECTS)) {
      const res = middleware(new NextRequest(new URL(`https://codewhale.net${prefix}/${segment}`), {
        headers: new Headers({ host: "codewhale.net", "accept-language": "ar" }),
      }));
      const locale = prefix.slice(1) || "ar";
      expect(res.status, `${prefix}/${segment}`).toBe(308);
      expect(res.headers.get("location"), `${prefix}/${segment}`).toBe(`https://codewhale.net/${locale}${target}`);
      expect(routeExists(target.replace(/#.*$/, "")), `${target} exists`).toBe(true);
    }
  });

  it("never links the hosted app root while its state is not open", async () => {
    expect(surfaceState("hosted-web")).toBe("not_open");
    for (const [path, load] of PAGES) {
      const page = await load();
      for (const locale of ["en", "zh"]) {
        const html = await render(page.default as Page, locale);
        const hrefs = [...html.matchAll(/href="([^"]*)"/g)].map((match) => match[1]);
        const root = hrefs.find((href) => /^https:\/\/app\.codewhale\.net\/?(?:[?#].*)?$/.test(href));
        expect(root, `${locale}/${path} links the hosted app root`).toBeUndefined();
      }
    }
  });

  it("links only to localized pages that exist", async () => {
    for (const [path, load] of PAGES) {
      const page = await load();
      const html = await render(page.default as Page, "en");
      const hrefs = [...html.matchAll(/href="(\/en(?:\/[^"?#]*)?)(?:[?#][^"]*)?"/g)].map((match) => match[1]);
      for (const href of hrefs) expect(routeExists(href.replace(/^\/en/, "")), `/en/${path} links ${href}`).toBe(true);
    }
  });
});

describe("numbers from the build-time snapshot carry the date they were read", () => {
  beforeEach(() => {
    const { readAt } = JSON.parse(readFileSync(join(WEB, "data/repo-stats-snapshot.json"), "utf8")) as { readAt: string };
    vi.useFakeTimers({ toFake: ["Date"], now: Date.parse(readAt) + 60_000 });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it.each(LOCALES)("on the home page in %s", async (locale) => {
    const snapshot = JSON.parse(readFileSync(join(WEB, "data/repo-stats-snapshot.json"), "utf8")) as { readAt: string };
    const date = new Intl.DateTimeFormat(getChrome(locale).dateLocale, { dateStyle: "medium", timeZone: "UTC" }).format(new Date(snapshot.readAt));
    const label = getChrome(locale).numbersAsOf.replace("{date}", date);
    const html = await render(HomePage as Page, locale);
    const counts = [...html.matchAll(/<p class="home-accounts tabular"[^>]*>/g)].map((match) => match[0]);
    expect(counts).toHaveLength(1);
    expect(counts[0]).toContain(`title="${label}"`);
    expect(html).toContain(`<span class="sr-only"> ${label}</span>`);
    expect(html.replace(/<span class="sr-only">[^<]*<\/span>/g, "").replace(/title="[^"]*"/g, "")).not.toContain(label);
  });

  it("on /contribute", async () => {
    expect(await render(ContributePage as Page)).toMatch(/title="As of [^"]+"/);
  });
});
