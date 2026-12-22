import { describe, expect, it } from "vitest";
import {
  CATALOG_FEATURED,
  FEATURED_CONNECTORS,
  PLUGINS_COMING,
  PLUGINS_COMING_VERSION,
  pluginsComingApplies,
  pluginsDesktopCaption,
} from "./plugins";
import { CATALOG_PLUGINS, CONNECTORS } from "./connectors.generated";

describe("plugins page, what 0.10.3 adds", () => {
  it("shows the coming section only while the published release is older than 0.10.3", () => {
    expect(PLUGINS_COMING_VERSION).toBe("0.10.3");
    expect(pluginsComingApplies(null)).toBe(true);
    expect(pluginsComingApplies({ version: "0.10.2" })).toBe(true);
    expect(pluginsComingApplies({ version: "0.10.3" })).toBe(false);
    expect(pluginsComingApplies({ version: "0.11.0" })).toBe(false);
  });

  it("carries English and Chinese for every item", () => {
    for (const item of PLUGINS_COMING) {
      for (const text of [item.title, item.detail]) {
        expect(text.en.trim().length).toBeGreaterThan(0);
        expect(text.zh.trim().length).toBeGreaterThan(0);
        expect(text.zh).not.toBe(text.en);
      }
    }
  });
});

describe("plugins page, the desktop picture", () => {
  it("names the version the picture was taken from", () => {
    expect(pluginsDesktopCaption("en", null)).toContain("0.10.5");
    for (const locale of ["en", "zh"]) {
      expect(pluginsDesktopCaption(locale, "0.10.6")).toContain("0.10.6");
      expect(pluginsDesktopCaption(locale, "0.10.6")).not.toContain("0.10.5");
    }
  });
});

describe("plugins catalog alignment", () => {
  it("lists only featured plugins present in the generated marketplace catalog", () => {
    const names = new Set(CATALOG_PLUGINS.map((plugin) => plugin.name));
    for (const entry of CATALOG_FEATURED) {
      expect(names.has(entry.name), `missing featured plugin: ${entry.name}`).toBe(true);
    }
  });

  it("lists only featured connectors present in the generated connectors catalog", () => {
    const ids = new Set(CONNECTORS.map((connector) => connector.id));
    for (const id of FEATURED_CONNECTORS) {
      expect(ids.has(id), `missing featured connector: ${id}`).toBe(true);
    }
  });
});
