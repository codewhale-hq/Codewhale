import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import InstallPage, { generateMetadata } from "@/app/[locale]/install/page";
import { getFacts } from "@/lib/facts";
import { claimAvailability, runtimeCapabilityContext } from "@/lib/capabilities";
import { INSTALL_COPY } from "@/lib/content/install";
import { DESKTOP_RELEASE, desktopDownloads, linuxDownloads, windowsDownload } from "@/lib/desktop-release";
import { getHome } from "@/lib/i18n/dictionaries";

const record = vi.hoisted(() => ({ hidden: false }));

vi.mock("@/lib/desktop-release", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/lib/desktop-release")>();
  return {
    ...actual,
    get DESKTOP_RELEASE() {
      return record.hidden ? null : actual.DESKTOP_RELEASE;
    },
  };
});

afterEach(() => {
  record.hidden = false;
});

async function render(locale: string, hidden = false): Promise<string> {
  record.hidden = hidden;
  return renderToStaticMarkup(await InstallPage({ params: Promise.resolve({ locale }) }));
}

const renderWithoutDesktop = (locale: string) => render(locale, true);

const ids = (html: string) => [...html.matchAll(/\sid="([^"_][^"]*)"/g)].map((match) => match[1]);
const hasDesktop = desktopDownloads(DESKTOP_RELEASE).length > 0;

describe("install page", () => {
  it("prints the published release version and never a hand-typed one", async () => {
    const facts = await getFacts();
    const version = facts.latestPublishedRelease?.version;
    expect(version).toBeTruthy();
    for (const html of [await render("en"), await renderWithoutDesktop("en")]) {
      expect(html).toContain(`v${version}`);
      expect(html).toContain(`<code>codewhale ${version}</code>`);
    }
  });

  it("shows the uninstall command only when the published release has it", async () => {
    const facts = await getFacts();
    const released = claimAvailability({ feature: "unix-uninstall" }, runtimeCapabilityContext(facts)) === "released";
    const html = await render("en");
    expect(html.includes("codewhale uninstall")).toBe(released);
  });

  it("states what the installer adds to the profile and never tells people to open a new terminal because it changed PATH", async () => {
    const html = await render("en");
    expect(html).toContain("# &gt;&gt;&gt; codewhale PATH &gt;&gt;&gt;");
    expect(html).toContain("--no-modify-path");
    expect(html).toContain('id="mirrors"');
    expect(html).not.toContain("Open a new terminal if the installer changed your PATH");
  });

  it.runIf(hasDesktop)("leads with the desktop downloads from the record, then the whole terminal guide", async () => {
    for (const locale of ["en", "zh"]) {
      const html = await render(locale);
      const order = ids(html);
      expect(order.indexOf("install-overview"), locale).toBe(0);
      expect(order.indexOf("desktop"), locale).toBeGreaterThan(0);
      expect(order.indexOf("terminal"), locale).toBeGreaterThan(order.indexOf("desktop"));

      const desktopPart = html.slice(html.indexOf('id="desktop"'), html.indexOf('id="terminal"'));
      for (const download of desktopDownloads(DESKTOP_RELEASE)) {
        expect(desktopPart, download.url).toContain(`href="${download.url}"`);
        expect(desktopPart, download.url).toContain(download.sha256);
      }
      const linux = linuxDownloads(DESKTOP_RELEASE);
      expect(desktopPart.includes('id="desktop-linux"'), locale).toBe(linux !== null);
      if (linux?.appImage) expect(desktopPart).toContain(`href="${linux.appImage.url}"`);
      expect(desktopPart).toContain('href="#terminal"');
      expect(desktopPart).toContain('id="desktop-first-task"');
      const windows = windowsDownload(DESKTOP_RELEASE);
      const noWindows = locale === "zh" ? INSTALL_COPY.desktopWindows.zh : INSTALL_COPY.desktopWindows.en;
      expect(desktopPart.includes(noWindows), locale).toBe(windows === null);
      expect(desktopPart.includes('id="desktop-windows"'), locale).toBe(windows !== null);
      if (windows) for (const fact of [`href="${windows.url}"`, windows.sha256, windows.publisher]) expect(desktopPart).toContain(fact);
      expect(desktopPart).toContain(locale === "zh" ? INSTALL_COPY.desktopFirstTitle.zh : INSTALL_COPY.desktopFirstTitle.en);
      expect(html).toContain(getHome(locale).sectionStartBody.split("`")[0]);

      const fallback = await renderWithoutDesktop(locale);
      const terminalIds = order.slice(order.indexOf("terminal-title") + 1);
      expect(terminalIds, locale).toEqual(ids(fallback).filter((id) => id !== "install-overview"));
    }
  });

  it("falls back to the terminal-first page, with no desktop words or links, when the record has no download", async () => {
    for (const locale of ["en", "zh"]) {
      const html = await renderWithoutDesktop(locale);
      const order = ids(html);
      expect(order, locale).not.toContain("desktop");
      expect(order, locale).not.toContain("terminal");
      expect(html).not.toContain("downloads.codewhale.net");
      expect(html).not.toContain(".dmg");
      for (const copy of [INSTALL_COPY.desktopTitle, INSTALL_COPY.desktopNeed, INSTALL_COPY.desktopWindows, INSTALL_COPY.terminalTitle]) {
        expect(html, copy.en).not.toContain(locale === "zh" ? copy.zh : copy.en);
      }
      expect(html).toContain(getHome(locale).terminalStartBody.split("`")[0]);
      expect(html).not.toContain(getHome(locale).sectionStartBody.split("`")[0]);
    }
  });

  it("titles the page for downloading only when the record has a download", async () => {
    const params = Promise.resolve({ locale: "en" });
    const withDesktop = await generateMetadata({ params });
    record.hidden = true;
    const without = await generateMetadata({ params });
    expect(without.title).toBe(INSTALL_COPY.metaTitleTerminal.en);
    expect(without.description).toBe(INSTALL_COPY.metaDescriptionTerminal.en);
    expect(withDesktop.title).toBe(hasDesktop ? INSTALL_COPY.metaTitle.en : INSTALL_COPY.metaTitleTerminal.en);
  });
});
