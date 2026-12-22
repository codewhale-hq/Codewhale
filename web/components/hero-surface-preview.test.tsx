import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import HomePage from "../app/[locale]/page";
import FeaturesPage, { generateMetadata as featuresMetadata } from "../app/[locale]/features/page";
import { generateMetadata as installMetadata } from "../app/[locale]/install/page";
import { HeroSurfacePreview } from "./hero-surface-preview";
import { SITE_URL } from "../lib/page-meta";
import { hasDesktopShot, NEXT_MEDIA } from "../lib/desktop-media";
import { DESKTOP_RELEASE, desktopDownloads } from "../lib/desktop-release";
import { locales } from "../lib/i18n/config";
import { getHome } from "../lib/i18n/dictionaries";
import { surfaceState } from "../lib/surface-states";

vi.mock("next/navigation", () => ({
  redirect: vi.fn(),
  notFound: vi.fn(),
  usePathname: () => "/en",
  useRouter: () => ({}),
}));

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("HeroSurfacePreview and homepage surface presentation", () => {
  it("renders only the active terminal panel on initial render to keep DOM lean", () => {
    const html = renderToStaticMarkup(
      createElement(HeroSurfacePreview, {
        label: "Preview surface",
        terminalLabel: "Terminal app",
        desktopLabel: "Desktop app",
        terminal: createElement("div", { "data-testid": "terminal-panel" }, "terminal-content"),
        desktop: createElement("div", { "data-testid": "desktop-panel" }, "desktop-content"),
      }),
    );

    expect(html).toContain('role="tablist"');
    expect(html).toContain('aria-selected="true"');
    expect(html).toContain("Terminal app");
    expect(html).toContain("Desktop app");
    expect(html).toContain("terminal-content");
    expect(html).not.toContain("desktop-content");
  });

  it("opens on the desktop panel and lists its tab first when asked to", () => {
    const html = renderToStaticMarkup(
      createElement(HeroSurfacePreview, {
        label: "Preview surface",
        terminalLabel: "Terminal app",
        desktopLabel: "Desktop app",
        first: "desktop",
        terminal: createElement("div", null, "terminal-content"),
        desktop: createElement("div", null, "desktop-content"),
      }),
    );

    expect(html).toContain("desktop-content");
    expect(html).not.toContain("terminal-content");
    expect(html.indexOf("Desktop app")).toBeLessThan(html.indexOf("Terminal app"));
    expect(html).toMatch(/aria-selected="true"[^>]*>Desktop app</);
  });

  it("leads the home page with the desktop downloads when the record has them", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});
    const downloads = desktopDownloads(DESKTOP_RELEASE);
    expect(downloads.length).toBeGreaterThan(0);

    const html = renderToStaticMarkup(await HomePage({ params: Promise.resolve({ locale: "en" }) }));
    for (const download of downloads) expect(html).toContain(`href="${download.url}"`);
    expect(html.match(/id="home-hero-get-started"/g)).toHaveLength(1);
    expect(html.match(/class="home-install"/g)).toHaveLength(1);
    const start = html.slice(html.indexOf('class="home-start"'));
    expect(start).toContain('href="/en/app#download"');
    expect(start).toContain('href="/en/install#terminal"');
    expect(html.indexOf(downloads[0].url)).toBeLessThan(html.indexOf("hero-install"));
  });

  it("gives phones a close-up of the desktop capture, with alt text that fits both images", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});

    const html = renderToStaticMarkup(await HomePage({ params: Promise.resolve({ locale: "en" }) }));
    const [wide, narrow] = hasDesktopShot("working") ? ["/app/shots-0.10.6/working-", "working-close-"] : ["/app/shots/review-", "review-panel-"];
    const pictures = [...html.matchAll(/<picture[\s\S]*?<\/picture>/g)].map((match) => match[0]).filter((picture) => picture.includes(wide));
    expect(pictures).toHaveLength(desktopDownloads(DESKTOP_RELEASE).length > 0 ? 2 : 0);
    for (const picture of pictures) expect(picture).toMatch(new RegExp(`<source media="\\(max-width: 40rem\\)"[^>]*${narrow}`));
    for (const locale of locales) expect(getHome(locale).directionShotAlt, locale).not.toMatch(/Allow|Deny/);
  });

  it("never shows the review panel from 0.10.6", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.resetModules();
    vi.doMock("../lib/launch-preview", () => ({ LAUNCH_PREVIEW: true }));
    try {
      const { default: NextHome } = await import("../app/[locale]/page");
      const html = renderToStaticMarkup(await NextHome({ params: Promise.resolve({ locale: "en" }) }));
      expect(html).toContain(getHome("en").appWhaleBody);
      expect(html).not.toContain("Whale mode");
      expect(html.includes("/app/shots-0.10.6/working-close-")).toBe(hasDesktopShot("working", NEXT_MEDIA));
      expect(html).not.toMatch(/\/app\/shots[^"]*\/review-/);
    } finally {
      vi.doUnmock("../lib/launch-preview");
      vi.resetModules();
    }
  });

  it("falls back to the terminal-first home page without a desktop record", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.resetModules();
    vi.doMock("../lib/desktop-release", async (importOriginal) => ({
      ...(await importOriginal<typeof import("../lib/desktop-release")>()),
      DESKTOP_RELEASE: null,
    }));
    try {
      const { default: FallbackHome } = await import("../app/[locale]/page");
      const { getHome } = await import("../lib/i18n/dictionaries");
      const html = renderToStaticMarkup(await FallbackHome({ params: Promise.resolve({ locale: "en" }) }));
      expect(html).not.toMatch(/\.(dmg|deb|AppImage)"/);
      expect(html).not.toContain("/en/install#desktop");
      expect(html).not.toContain("get-started");
      expect(html).toContain("hero-install");
      expect(html).toContain(getHome("en").heroIntroTerminal.split("{brand}")[1].replaceAll("'", "&#x27;"));
    } finally {
      vi.doUnmock("../lib/desktop-release");
      vi.resetModules();
    }
  });

  it.each(["en", "zh"])("renders the headline and the surface switcher in %s", async (locale) => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});

    const element = await HomePage({ params: Promise.resolve({ locale }) });
    const html = renderToStaticMarkup(element);

    expect(html).toContain(getHome(locale).sectionModelHeading);
    if (locale === "en") {
      expect(html).toContain("The model can be anyone&#x27;s.");
      expect(html).toContain("The agent should be yours.");
    }
    if (surfaceState("desktop") === "released") {
      expect(html).toContain("data-hero-surface-preview");
    }
  });
});

describe("Features page capability overview", () => {
  it.each(["en", "zh"])("renders the 4-item capability overview above the catalogue in %s", async (locale) => {
    const element = await FeaturesPage({ params: Promise.resolve({ locale }) });
    const html = renderToStaticMarkup(element);

    const overviewIndex = html.indexOf('id="features-overview-title"');
    const catalogueIndex = html.indexOf('class="feature-catalogue"');
    expect(overviewIndex).toBeGreaterThan(-1);
    expect(catalogueIndex).toBeGreaterThan(overviewIndex);

    for (const id of ["any-model", "receipts-undo", "multi-agent-fleets", "os-sandbox"]) {
      expect(html).toContain(`id="${id}"`);
    }
    expect(html).toContain("/undo");
    expect(html).toContain("Fleet");
  });
});

describe("hreflang metadata completeness for /install and /features", () => {
  it.each(["en", "zh"])("advertises en, zh, and x-default on /install for %s", async (locale) => {
    const meta = await installMetadata({ params: Promise.resolve({ locale }) });
    const languages = meta.alternates?.languages as Record<string, string>;
    expect(languages.en).toBe(`${SITE_URL}/en/install`);
    expect(languages.zh).toBe(`${SITE_URL}/zh/install`);
    expect(languages["x-default"]).toBe(`${SITE_URL}/en/install`);
  });

  it.each(["en", "zh"])("advertises en, zh, and x-default on /features for %s", async (locale) => {
    const meta = await featuresMetadata({ params: Promise.resolve({ locale }) });
    const languages = meta.alternates?.languages as Record<string, string>;
    expect(languages.en).toBe(`${SITE_URL}/en/features`);
    expect(languages.zh).toBe(`${SITE_URL}/zh/features`);
    expect(languages["x-default"]).toBe(`${SITE_URL}/en/features`);
  });
});
