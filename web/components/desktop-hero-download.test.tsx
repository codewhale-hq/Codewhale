import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import type { HomePlatform } from "../lib/home-platform";
import { DesktopHeroDownload, DesktopHeroDownloadView, type DesktopHeroDownloadProps } from "./desktop-hero-download";

vi.mock("next/navigation", () => ({
  usePathname: () => "/en/app",
  useRouter: () => ({}),
}));

const BASE = "https://downloads.codewhale.net/desktop";
const props: DesktopHeroDownloadProps = {
  mac: [
    { url: `${BASE}/Codewhale-1.2.3-arm64.dmg`, label: "Download for macOS · Apple silicon" },
    { url: `${BASE}/Codewhale-1.2.3-x64.dmg`, label: "Download for macOS · Intel" },
  ],
  macNote: "mac note",
  linux: {
    aptHref: "#download-linux",
    aptLabel: "Install with apt",
    appImageUrl: `${BASE}/Codewhale-1.2.3-x86_64.AppImage`,
    appImageLabel: "Download the AppImage",
    note: "linux note",
  },
  windows: { href: "/en/install#terminal", label: "Install the terminal app", note: "windows note" },
  all: { href: "#download", label: "See the downloads", more: "All downloads and checksums", note: "other note" },
};

const NOTES = ["mac note", "linux note", "windows note", "other note"];
const FILE = /\.(dmg|deb|AppImage)$/;
const hrefs = (html: string) => [...html.matchAll(/href="([^"]*)"/g)].map((match) => match[1]);
const view = (platform: HomePlatform | null, overrides: Partial<DesktopHeroDownloadProps> = {}) =>
  renderToStaticMarkup(createElement(DesktopHeroDownloadView, { ...props, ...overrides, platform }));
const notes = (html: string) => NOTES.filter((note) => html.includes(note));

describe("DesktopHeroDownload", () => {
  it("server-renders both disk images, Apple silicon first and primary, with the Mac note", () => {
    const html = renderToStaticMarkup(createElement(DesktopHeroDownload, props));
    expect(hrefs(html)).toEqual([...props.mac.map((download) => download.url), "#download"]);
    expect(html).toContain('data-platform="neutral"');
    expect(html.indexOf("btn-primary")).toBeLessThan(html.indexOf("btn-secondary"));
    expect(notes(html)).toEqual(["mac note"]);
  });

  it("offers the same two disk images on a Mac", () => {
    const html = view("macos");
    expect(hrefs(html)).toEqual([...props.mac.map((download) => download.url), "#download"]);
    expect(notes(html)).toEqual(["mac note"]);
  });

  it("offers apt first and the AppImage second on Linux x64, with the Linux note", () => {
    const html = view("linux-x64");
    expect(hrefs(html)).toEqual(["#download-linux", props.linux!.appImageUrl, "#download"]);
    expect(notes(html)).toEqual(["linux note"]);
  });

  it("makes the AppImage the primary action on Linux x64 when there is no apt source", () => {
    const html = view("linux-x64", { linux: { ...props.linux!, aptHref: null } });
    expect(hrefs(html)).toEqual([props.linux!.appImageUrl, "#download"]);
    expect(html).not.toContain("btn-secondary");
  });

  it("sends Windows to the terminal app with the Windows note and no file", () => {
    const html = view("windows");
    expect(hrefs(html)).toEqual(["/en/install#terminal", "#download"]);
    expect(notes(html)).toEqual(["windows note"]);
  });

  it.each([
    ["linux-arm64", props.linux],
    ["other", props.linux],
    ["linux-x64", null],
    ["linux-x64", { ...props.linux!, aptHref: null, appImageUrl: null }],
  ] as const)("links the download list once, never a file, on %s", (platform, linux) => {
    const html = view(platform, { linux });
    expect(hrefs(html)).toEqual(["#download"]);
    expect(hrefs(html).some((href) => FILE.test(href))).toBe(false);
    expect(notes(html)).toEqual(["other note"]);
  });

  it("keeps one primary action in every layout", () => {
    for (const platform of [null, "macos", "linux-x64", "linux-arm64", "windows", "other"] as const) {
      expect(view(platform).match(/btn-primary/g), String(platform)).toHaveLength(1);
    }
  });
});
