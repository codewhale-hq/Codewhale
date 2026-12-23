import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { desktopDownloads, linuxDownloads, parseDesktopRelease } from "../lib/desktop-release";
import type { HomePlatform } from "../lib/home-platform";
import { HeroGetStarted, HeroGetStartedView, type HeroGetStartedProps } from "./hero-get-started";

vi.mock("next/navigation", () => ({
  usePathname: () => "/en",
  useRouter: () => ({}),
}));

const BASE = "https://downloads.codewhale.net/desktop";
const SHA = "a".repeat(64);
const FIXTURE = parseDesktopRelease({
  tag: "v1.2.3",
  version: "1.2.3",
  publishedAt: "2026-12-13T00:00:00Z",
  url: `${BASE}/latest-mac.yml`,
  readAt: "2026-12-13T00:00:00Z",
  assets: [
    { name: "Codewhale-1.2.3-arm64.dmg", platform: "macos", size: 1, sha256: SHA, signed: true, notarized: true, url: `${BASE}/Codewhale-1.2.3-arm64.dmg` },
    { name: "Codewhale-1.2.3-x64.dmg", platform: "macos", size: 1, sha256: SHA, signed: true, notarized: true, url: `${BASE}/Codewhale-1.2.3-x64.dmg` },
    {
      name: "codewhale-desktop_1.2.3_amd64.deb",
      platform: "linux",
      kind: "deb",
      arch: "x64",
      size: 1,
      sha256: SHA,
      url: `${BASE}/apt/pool/main/c/codewhale-desktop/codewhale-desktop_1.2.3_amd64.deb`,
      apt: {
        repository: `${BASE}/apt`,
        keyUrl: `${BASE}/apt/codewhale-archive-keyring.asc`,
        suite: "stable",
        component: "main",
        architecture: "amd64",
        package: "codewhale-desktop",
        keyFingerprint: "F".repeat(40),
      },
    },
    { name: "Codewhale-1.2.3-x86_64.AppImage", platform: "linux", kind: "appimage", arch: "x64", size: 1, sha256: SHA, url: `${BASE}/Codewhale-1.2.3-x86_64.AppImage` },
  ],
});

function props(overrides: Partial<HeroGetStartedProps> = {}): HeroGetStartedProps {
  return {
    id: "get-started",
    locale: "en",
    downloads: desktopDownloads(FIXTURE),
    linux: linuxDownloads(FIXTURE),
    text: {
      downloadMacos: "Download for macOS",
      downloadAptTitle: "Install with apt",
      downloadAppImage: "Download the AppImage",
      macNote: "mac note",
      linuxNote: "linux note",
      windowsNote: "windows note",
      desktopLink: "desktop link",
      preferTerminal: "prefer terminal",
      archName: { arm64: "Apple silicon", x64: "Intel" },
    },
    terminal: { installAria: "Install command", copy: "Copy", copied: "Copied", installNote: "Version 9.9.9", readTheCode: "Read the code", codeUrl: "https://github.com/codewhale-hq/codewhale" },
    ...overrides,
  };
}

function hrefs(html: string): string[] {
  return [...html.matchAll(/href="([^"]*)"/g)].map((match) => match[1].replaceAll("&amp;", "&"));
}

const FILE = /\.(dmg|deb|AppImage)$/;
const view = (platform: HomePlatform | null, overrides: Partial<HeroGetStartedProps> = {}) =>
  renderToStaticMarkup(createElement(HeroGetStartedView, { ...props(overrides), platform }));

describe("HeroGetStarted", () => {
  it("parses the fixture record", () => {
    expect(FIXTURE).not.toBeNull();
  });

  it("server-renders the neutral layout with both disk images, the apt page link and the terminal box", () => {
    const html = renderToStaticMarkup(createElement(HeroGetStarted, props()));
    const links = hrefs(html);
    expect(links).toContain(`${BASE}/Codewhale-1.2.3-arm64.dmg`);
    expect(links).toContain(`${BASE}/Codewhale-1.2.3-x64.dmg`);
    expect(links).toContain("/en/install#desktop-linux");
    expect(links).not.toContain(`${BASE}/Codewhale-1.2.3-x86_64.AppImage`);
    expect(links.indexOf(`${BASE}/Codewhale-1.2.3-arm64.dmg`)).toBeLessThan(links.indexOf(`${BASE}/Codewhale-1.2.3-x64.dmg`));
    expect(html).toContain('data-platform="neutral"');
    expect(html).toContain('id="get-started"');
    expect(html.indexOf(".dmg")).toBeLessThan(html.indexOf("hero-install"));
  });

  it("names no architecture when the record has a single disk image", () => {
    const html = view("macos", { downloads: desktopDownloads(FIXTURE).slice(0, 1) });
    expect(hrefs(html).filter((href) => href.endsWith(".dmg"))).toHaveLength(1);
    expect(html).toContain("Download for macOS</a>");
    expect(html).not.toContain("Apple silicon");
  });

  it("names the AppImage, not apt, in the neutral Linux link when the record has no apt source", () => {
    const html = view(null, { linux: { ...linuxDownloads(FIXTURE)!, apt: null } });
    expect(hrefs(html)).toContain("/en/install#desktop-linux");
    expect(html).toContain("Download the AppImage");
    expect(html).not.toContain("Install with apt");
  });

  it("leaves out the apt link when the record has no Linux downloads", () => {
    const links = hrefs(view(null, { linux: null }));
    expect(links).not.toContain("/en/install#desktop-linux");
    expect(links.filter((href) => href.endsWith(".dmg"))).toHaveLength(2);
  });

  it("drops the Linux link on macOS and keeps both disk images", () => {
    const links = hrefs(view("macos"));
    expect(links.filter((href) => href.endsWith(".dmg"))).toHaveLength(2);
    expect(links).not.toContain("/en/install#desktop-linux");
  });

  it("offers apt first and the AppImage second on Linux x64, and no disk image", () => {
    const links = hrefs(view("linux-x64"));
    expect(links.indexOf("/en/install#desktop-linux")).toBeGreaterThan(-1);
    expect(links.indexOf("/en/install#desktop-linux")).toBeLessThan(links.indexOf(`${BASE}/Codewhale-1.2.3-x86_64.AppImage`));
    expect(links.some((href) => href.endsWith(".dmg"))).toBe(false);
  });

  it("links the Linux lane and no file on Linux x64 when the record has an AppImage but no apt source", () => {
    const links = hrefs(view("linux-x64", { linux: { ...linuxDownloads(FIXTURE)!, apt: null } }));
    expect(links).toContain("/en/install#desktop-linux");
    expect(links.some((href) => FILE.test(href))).toBe(false);
  });

  it("sends Linux x64 without Linux downloads to the install page instead", () => {
    const links = hrefs(view("linux-x64", { linux: null }));
    expect(links.some((href) => FILE.test(href))).toBe(false);
    expect(links).toContain("/en/install#desktop");
  });

  it("puts the terminal first on Windows, opens the Windows tab and links no desktop file", () => {
    const html = view("windows");
    const links = hrefs(html);
    expect(links.some((href) => FILE.test(href))).toBe(false);
    expect(links.some((href) => href.includes("/install#desktop"))).toBe(false);
    expect(html).toMatch(/<button[^>]*aria-pressed="true"[^>]*>Windows<\/button>/);
  });

  it("links the Windows installer before the platform is known and leads with it on Windows", () => {
    const href = `${BASE}/Codewhale-1.2.3-x64-setup.exe`;
    const text = { ...props().text, windowsDownload: { href, label: "Download for Windows", note: "signed note", lang: "en" } };
    expect(hrefs(view(null, { text }))).toContain(href);
    expect(hrefs(view(null))).not.toContain(href);
    expect(hrefs(view("macos", { text }))).not.toContain(href);
    const windows = view("windows", { text });
    expect(windows).toContain(`href="${href}" class="btn btn-lg btn-primary"`);
    expect(windows).not.toContain("windows note");
  });

  it.each(["linux-arm64", "other"] as const)("puts the terminal first on %s and links the install page, never a file", (platform) => {
    const html = view(platform);
    const links = hrefs(html);
    expect(links.some((href) => FILE.test(href))).toBe(false);
    expect(links).toContain("/en/install#desktop");
    expect(html.indexOf("hero-install")).toBeLessThan(html.indexOf("/en/install#desktop"));
  });

  it("renders nothing for an empty record", () => {
    const empty = { downloads: desktopDownloads(null), linux: linuxDownloads(null) };
    expect(renderToStaticMarkup(createElement(HeroGetStarted, props(empty)))).toBe("");
    expect(view("macos", empty)).toBe("");
  });
});
