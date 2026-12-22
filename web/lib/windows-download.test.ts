import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { DesktopDownloads } from "../components/desktop-download";
import { DesktopHeroDownloadView } from "../components/desktop-hero-download";
import published from "../data/desktop-published-release.json";
import { AVAILABILITY_ROWS, describeRow } from "./content/availability";
import { APP_COPY, appHeaderCopy } from "./content/app-page";
import { GETTING_STARTED_STEPS, desktopStepText } from "./content/getting-started";
import { INSTALL_COPY } from "./content/install";
import { windowsDesktopCopy } from "./content/windows-desktop";
import { getDocsFirstTime } from "./i18n/dictionaries";
import { buildInstallMarkdown, buildLlmsTxt } from "./llms-txt";
import { desktopDownloads, linuxDownloads, parseDesktopRelease, windowsDownload } from "./desktop-release";

vi.mock("next/navigation", () => ({ usePathname: () => "/en/app", useRouter: () => ({}) }));

const name = "Codewhale-0.10.6-x64-setup.exe";
const asset = {
  name,
  platform: "windows",
  arch: "x64",
  size: 210_000_000,
  sha256: "a".repeat(64),
  signed: true,
  publisher: "Example Publisher, Inc.",
  url: `https://downloads.codewhale.net/desktop/${name}`,
};
const others = published.assets.filter((entry) => (entry.platform as string) !== "windows");
const withWindows = (patch: Record<string, unknown> = {}) => parseDesktopRelease({ ...published, assets: [...others, { ...asset, ...patch }] });

describe("Windows desktop download", () => {
  it("offers nothing until the record names a signed installer", () => {
    const release = parseDesktopRelease({ ...published, assets: others });
    expect(release).not.toBeNull();
    expect(windowsDownload(release)).toBeNull();
  });

  it("reads a signed x64 installer beside the Mac and Linux files", () => {
    const release = withWindows();
    expect(windowsDownload(release)).toEqual({ version: "0.10.6", name, size: asset.size, sha256: asset.sha256, publisher: asset.publisher, url: asset.url });
    expect(desktopDownloads(release)).toHaveLength(2);
    expect(linuxDownloads(release)).not.toBeNull();
  });

  it.each([{ signed: false }, { signed: undefined }, { publisher: " " }, { arch: "arm64" }, { sha256: "x" }, { url: "https://example.com/setup.exe" }, { extra: true }])("refuses the record for %o", (patch) => {
    expect(withWindows(patch)).toBeNull();
  });

  it("refuses an installer name that is not versioned or not the file it links", () => {
    expect(windowsDownload(withWindows({ name: "Codewhale-x64-setup.exe" }))).toBeNull();
    expect(windowsDownload(withWindows({ url: "https://downloads.codewhale.net/desktop/other.exe" }))).toBeNull();
  });

  it.each(["en", "zh", "de"])("shows the publisher, checksum and every limit in %s", (locale) => {
    const release = withWindows();
    const windows = windowsDownload(release)!;
    const html = renderToStaticMarkup(createElement(DesktopDownloads, { downloads: desktopDownloads(release), linux: linuxDownloads(release), windows, windowsId: "download-windows", locale }));
    const copy = windowsDesktopCopy(locale, windows);
    expect(copy.limits).toHaveLength(3);
    for (const text of [asset.url, asset.sha256, copy.signed, copy.limitsTitle, ...copy.limits, 'id="download-windows"']) expect(html).toContain(text);
    expect(html).not.toContain("{publisher}");
  });

  it("makes the installer the primary action on Windows", () => {
    const html = renderToStaticMarkup(
      createElement(DesktopHeroDownloadView, {
        platform: "windows",
        mac: [],
        macNote: "",
        linux: null,
        windows: { href: asset.url, label: "Download for Windows", note: "note", file: true, lang: "en" },
        all: { href: "#download", label: "", more: "All", note: "" },
      }),
    );
    expect(html).toContain(`href="${asset.url}" class="btn btn-primary btn-lg"`);
  });

  it("replaces the pending-signing note once the installer is listed", () => {
    const row = AVAILABILITY_ROWS.find(({ id }) => id === "desktop")!;
    expect(describeRow(row, "en", withWindows()).detail).toContain("Also available for Windows 11");
    expect(describeRow(row, "en", withWindows()).detail).not.toContain("pending");
    expect(describeRow(row, "en", parseDesktopRelease({ ...published, assets: others })).detail).toContain("pending code signing");
  });

  it.each(["en", "zh"] as const)("names Windows in the first-time guide, setup path and app page in %s only once it is listed", (locale) => {
    const listed = withWindows();
    const unlisted = parseDesktopRelease({ ...published, assets: others });
    const none = INSTALL_COPY.desktopWindows[locale];
    const install = GETTING_STARTED_STEPS.find(({ id }) => id === "install")!;
    const guide = (release: typeof listed) => JSON.stringify(getDocsFirstTime(locale, release));

    expect(guide(listed)).toContain("Windows 11 x64");
    expect(guide(listed)).not.toContain(none);
    expect(guide(unlisted)).toContain(none);
    expect(getDocsFirstTime(locale, listed).sections.map(({ id, blocks }) => [id, blocks.length])).toEqual(
      getDocsFirstTime(locale, unlisted).sections.map(({ id, blocks }) => [id, id === "what-you-need" ? blocks.length - 1 : blocks.length]),
    );
    expect(desktopStepText(install, listed)![locale]).not.toContain(none);
    expect(desktopStepText(install, unlisted)![locale]).toContain(none);
    expect(appHeaderCopy(locale, listed).description).toBe(APP_COPY.metadataWithWindows.description[locale]);
    expect(appHeaderCopy(locale, listed).notes.other).toBe(APP_COPY.notes.otherWithWindows[locale]);
    expect(appHeaderCopy(locale, unlisted).description).toBe(APP_COPY.metadataWithLinux.description[locale]);
  });

  it("offers the installer in the text files agents read", () => {
    const listed = { surface: { desktopRelease: withWindows() } };
    expect(buildInstallMarkdown(listed)).toContain(asset.url);
    expect(buildInstallMarkdown(listed)).not.toContain(INSTALL_COPY.desktopWindows.en);
    expect(buildLlmsTxt(listed)).toContain(INSTALL_COPY.metaDescriptionWindows.en);
  });
});
