import { readFileSync } from "node:fs";
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";
import { TERMINAL_SCREENSHOT } from "./media-manifest";

const webRoot = new URL("../", import.meta.url);

function pngDimensions(src: string): [number, number] {
  const image = readFileSync(new URL(`public/${src}`, webRoot));
  expect(image.subarray(1, 4).toString("ascii")).toBe("PNG");
  return [image.readUInt32BE(16), image.readUInt32BE(20)];
}

describe("media manifest integrity", () => {
  it("keeps the terminal capture tied to its measured file and captured build", () => {
    const src = TERMINAL_SCREENSHOT.src.slice(1);
    const bytes = readFileSync(new URL(`public/${src}`, webRoot));
    expect(createHash("sha256").update(bytes).digest("hex")).toBe(TERMINAL_SCREENSHOT.sha256);
    expect(pngDimensions(src)).toEqual([TERMINAL_SCREENSHOT.width, TERMINAL_SCREENSHOT.height]);
    expect(TERMINAL_SCREENSHOT.sourceCommit).toMatch(/^[0-9a-f]{40}$/);
  });
});
