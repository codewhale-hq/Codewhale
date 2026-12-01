import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import HomePage from "../app/[locale]/page";
import FeaturesPage, { generateMetadata as featuresMetadata } from "../app/[locale]/features/page";
import { generateMetadata as installMetadata } from "../app/[locale]/install/page";
import { HeroSurfacePreview } from "./hero-surface-preview";
import { SITE_URL } from "../lib/page-meta";
import { stateLabel, surfaceState } from "../lib/surface-states";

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

  it.each(["en", "zh"])("renders hero surface availability line and switcher in %s", async (locale) => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("offline");
    }));
    vi.spyOn(console, "error").mockImplementation(() => {});

    const element = await HomePage({ params: Promise.resolve({ locale }) });
    const html = renderToStaticMarkup(element);

    const desktopLabel = stateLabel(surfaceState("desktop"), locale);
    const cloudLabel = stateLabel(surfaceState("cloud-computers"), locale);
    expect(html).toContain(desktopLabel);
    expect(html).toContain(cloudLabel);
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
  it.each(["en", "zh"])("renders the 5-item capability overview above the catalogue in %s", async (locale) => {
    const element = await FeaturesPage({ params: Promise.resolve({ locale }) });
    const html = renderToStaticMarkup(element);

    const overviewIndex = html.indexOf('id="features-overview-title"');
    const catalogueIndex = html.indexOf('class="feature-catalogue"');
    expect(overviewIndex).toBeGreaterThan(-1);
    expect(catalogueIndex).toBeGreaterThan(overviewIndex);

    for (const id of ["any-model", "receipts-undo", "multi-agent-fleets", "os-sandbox", "no-account"]) {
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
