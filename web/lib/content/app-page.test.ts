import { describe, expect, it } from "vitest";
import { APP_COPY, APP_SHOTS, WORKING_HERO } from "./app-page";
import { AVAILABILITY_ROWS } from "./availability";
import desktopMedia from "../../data/desktop-media.json";
import nextMedia from "../../data/desktop-media-0.10.6.json";

function strings(value: unknown): string[] {
  if (typeof value === "string") return [value];
  if (Array.isArray(value)) return value.flatMap(strings);
  if (value && typeof value === "object") return Object.values(value).flatMap(strings);
  return [];
}

describe("/app copy", () => {
  const text = strings([APP_COPY, AVAILABILITY_ROWS.filter((row) => row.id === "desktop")]).join("\n");

  it("offers no download and never links the hosted app", () => {
    expect(text).not.toMatch(/downloads\.codewhale\.net|app\.codewhale\.net/);
    expect(text).not.toMatch(/\.dmg|\.exe|\.msi|waitlist/i);
  });

  it("names no price, plan, hours, date or UI toolkit", () => {
    expect(text).not.toMatch(/\$\d|per month|hours|GPUI|figma/i);
    expect(text).not.toMatch(/\bplans?\b|pricing/);
  });

  it("pairs every capture with alt text, under one caption and a scope that names the build and the model", () => {
    const captured = /Codewhale Desktop (\d+\.\d+\.\d+) for macOS, the published build/.exec(desktopMedia.capture.surface)?.[1];
    expect(captured).toBeTruthy();
    expect(APP_COPY.shotsScope.en).toContain(`released ${captured} desktop app`);
    expect(APP_COPY.shotsScope.zh).toContain(captured);
    expect(APP_COPY.shotsScope.en).not.toContain("development build");
    expect(APP_COPY.shotsScope.en).toContain(desktopMedia.capture.provider);
    expect(APP_SHOTS.length).toBeGreaterThan(4);
    const files = desktopMedia.shots.map((shot) => shot.id);
    for (const shot of APP_SHOTS) {
      expect(files, shot.file).toContain(shot.file);
      if ("narrow" in shot) expect(files, shot.narrow).toContain(shot.narrow);
      for (const locale of ["en", "zh"] as const) {
        expect(shot.alt[locale].length, `${shot.file} alt`).toBeGreaterThan(locale === "en" ? 40 : 20);
      }
    }
    const next: string[] = nextMedia.shots.map((shot) => shot.id);
    expect(next.includes(WORKING_HERO.shot.narrow)).toBe(next.includes(WORKING_HERO.shot.file));
    expect(WORKING_HERO.shot.alt.en.length).toBeGreaterThan(40);
    expect(WORKING_HERO.shot.alt.zh.length).toBeGreaterThan(20);
    for (const locale of ["en", "zh"] as const) expect(APP_COPY.heroCaption[locale].length).toBeGreaterThan(10);
  });
});
