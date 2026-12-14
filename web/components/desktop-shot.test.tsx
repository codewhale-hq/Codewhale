import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import media from "../data/desktop-media.json";
import { DesktopShot, desktopShotPointWidth } from "./desktop-shot";

const outputs = media.outputs as Record<string, { width: number; height: number }>;

describe("DesktopShot", () => {
  it("draws a light and a dark picture from the recorded files, with the image's own size", () => {
    const html = renderToStaticMarkup(DesktopShot({ id: "review", alt: "the app" }));
    expect(html.match(/<picture/g)).toHaveLength(2);
    const size = outputs["review-light-1600.webp"];
    expect(html).toContain(`width="${size.width}" height="${size.height}"`);
    for (const file of [...html.matchAll(/\/app\/shots\/([a-z0-9.-]+)/g)].map((match) => match[1])) expect(outputs[file], file).toBeTruthy();
  });

  it("swaps in the detail crop on a narrow screen, at the crop's own size", () => {
    const html = renderToStaticMarkup(DesktopShot({ id: "review", narrow: "review-panel", alt: "the app" }));
    const narrow = [...html.matchAll(/<source media="\(max-width: 40rem\)"[^>]*>/g)].map((match) => match[0]);
    expect(narrow).toHaveLength(4);
    const size = outputs["review-panel-light-1600.webp"];
    for (const source of narrow) {
      expect(source).toContain("review-panel-");
      expect(source).toContain(`width="${size.width}" height="${size.height}"`);
    }
    expect(html.indexOf("review-panel-")).toBeLessThan(html.indexOf("review-light-"));
  });

  it("gives a crop's width at the app's own size, from the capture's scale factor", () => {
    expect(media.capture.window).toContain("device scale factor 2");
    const crop = media.shots.find((shot) => shot.id === "session-list")!.crop!;
    expect(desktopShotPointWidth("session-list")).toBe(crop.width / 2);
    expect(desktopShotPointWidth("review")).toBeNull();
  });

  it("lists a crop narrower than the smallest output once", () => {
    const html = renderToStaticMarkup(DesktopShot({ id: "session-list", alt: "the session list" }));
    const sets = [...html.matchAll(/srcSet="([^"]*)"/g)].map((match) => match[1]);
    expect(sets.length).toBeGreaterThan(0);
    for (const set of sets) expect(set.split(", ")).toHaveLength(1);
  });
});
