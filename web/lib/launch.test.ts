import { describe, expect, it, vi } from "vitest";
import NEXT from "../data/desktop-media-0.10.6.json";
import { APP_COPY, appFeatures, appHero, appShotsScope, WORKING_HERO } from "./content/app-page";
import { capturedVersion, desktopMedia, hasDesktopShot, mediaForShot, NEXT_MEDIA, RELEASED_MEDIA } from "./desktop-media";
import { DESKTOP_RELEASE } from "./desktop-release";
import { compareVersions } from "./features";
import { appWhaleVersion, APP_WHALE_SINCE } from "./app-whale";

const release = (version: string) => ({ ...DESKTOP_RELEASE!, version });

describe("what the site says before and after 0.10.6 is published", () => {
  it("turns the launch preview on only in development, and only when asked", async () => {
    const preview = async (mode: string, asked: string) => {
      vi.stubEnv("NODE_ENV", mode);
      vi.stubEnv("CODEWHALE_LAUNCH_PREVIEW", asked);
      vi.resetModules();
      return (await import("./launch-preview")).LAUNCH_PREVIEW;
    };
    try {
      expect(await preview("production", "1")).toBe(false);
      expect(await preview("test", "1")).toBe(false);
      expect(await preview("development", "")).toBe(false);
      expect(await preview("development", "1")).toBe(true);
    } finally {
      vi.unstubAllEnvs();
      vi.resetModules();
    }
  });

  it("puts the whale in the app only from the release that has it", () => {
    expect(appWhaleVersion(release("0.10.5"), false)).toBeNull();
    expect(appWhaleVersion(null, false)).toBeNull();
    expect(appWhaleVersion(release("0.10.6"), false)).toBe("0.10.6");
    expect(appWhaleVersion(release("0.11.0"), false)).toBe("0.11.0");
    expect(appWhaleVersion(release("0.10.5"), true)).toBe(APP_WHALE_SINCE);
  });

  it("shows the captures that belong to the version it names", () => {
    expect(desktopMedia(null)).toBe(RELEASED_MEDIA);
    expect(desktopMedia("0.10.6")).toBe(NEXT_MEDIA);
    expect(mediaForShot("models", NEXT_MEDIA)).toBe(NEXT_MEDIA);
    expect(appHero(NEXT_MEDIA)).toBe(hasDesktopShot("working", NEXT_MEDIA) ? WORKING_HERO : null);
    expect(hasDesktopShot("review", NEXT_MEDIA)).toBe(false);
    expect(appHero(RELEASED_MEDIA)?.shot).toBe(APP_COPY.heroShot);
    expect(hasDesktopShot("approval", NEXT_MEDIA)).toBe(false);
    expect(mediaForShot("approval", NEXT_MEDIA)).toBe(RELEASED_MEDIA);
    expect(capturedVersion(RELEASED_MEDIA)).toBeNull();
    expect(capturedVersion(desktopMedia("0.10.7"))).toBe("0.10.6");
    expect(appShotsScope("en", null)).toBe(APP_COPY.shotsScope.en);
    expect(appShotsScope("en", "0.10.6")).toContain("0.10.6");
    for (const media of [RELEASED_MEDIA, NEXT_MEDIA]) {
      const features = appFeatures(media);
      expect(features.length).toBeGreaterThan(1);
      for (const feature of features) expect(hasDesktopShot(feature.shot.file, media), feature.shot.file).toBe(true);
    }
    expect(appFeatures(RELEASED_MEDIA)).toHaveLength(APP_COPY.features.length);
  });

  it("needs captures that match the published build once 0.10.6 is the desktop release", () => {
    const order = DESKTOP_RELEASE ? compareVersions(DESKTOP_RELEASE.version, NEXT.capture.version) : null;
    if (order !== null && order >= 0) {
      if (NEXT.capture.build !== "published") expect(NEXT.capture.comparedWithPublished).toEqual({ commit: expect.stringMatching(/^[0-9a-f]{40}$/), result: expect.stringMatching(/\S/) });
      expect(appHero(NEXT_MEDIA)).toBe(WORKING_HERO);
      const shown = appFeatures(NEXT_MEDIA).map((feature) => feature.id);
      expect(shown).toEqual(expect.arrayContaining(["sessions", "plugins"]));
    }
    else expect(["candidate", "published"]).toContain(NEXT.capture.build);
  });
});
