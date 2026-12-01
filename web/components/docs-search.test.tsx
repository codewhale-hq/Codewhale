import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DocsSearch, isDocsSearchShortcut } from "./docs-search";
import type { ShortcutKeyEvent } from "@/lib/slash-shortcut";

function keyEvent(
  overrides: Partial<ShortcutKeyEvent & { shiftKey?: boolean }> = {},
): ShortcutKeyEvent & { shiftKey?: boolean } {
  return {
    key: "/",
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    isComposing: false,
    target: { tagName: "BODY", isContentEditable: false },
    ...overrides,
  };
}

describe("DocsSearch keyboard shortcuts and hint badge", () => {
  it("accepts Ctrl+K, Cmd+K, and unmodified / outside editable fields", () => {
    expect(isDocsSearchShortcut(keyEvent({ key: "/" }))).toBe(true);
    expect(isDocsSearchShortcut(keyEvent({ key: "k", ctrlKey: true }))).toBe(true);
    expect(isDocsSearchShortcut(keyEvent({ key: "K", metaKey: true }))).toBe(true);
    expect(
      isDocsSearchShortcut(keyEvent({ key: "k", ctrlKey: true, target: { tagName: "INPUT" } })),
    ).toBe(true);
  });

  it("ignores / inside editable controls and ignores modified K combinations", () => {
    expect(isDocsSearchShortcut(keyEvent({ key: "/", target: { tagName: "INPUT" } }))).toBe(false);
    expect(isDocsSearchShortcut(keyEvent({ key: "/", target: { tagName: "TEXTAREA" } }))).toBe(false);
    expect(isDocsSearchShortcut(keyEvent({ key: "/", target: { tagName: "SELECT" } }))).toBe(false);
    expect(
      isDocsSearchShortcut(keyEvent({ key: "/", target: { tagName: "DIV", isContentEditable: true } })),
    ).toBe(false);
    expect(isDocsSearchShortcut(keyEvent({ key: "k", ctrlKey: true, shiftKey: true }))).toBe(false);
    expect(isDocsSearchShortcut(keyEvent({ key: "k", ctrlKey: true, altKey: true }))).toBe(false);
    expect(isDocsSearchShortcut(keyEvent({ key: "k", ctrlKey: true, isComposing: true }))).toBe(false);
  });

  it("renders visible Ctrl+K and / hint badges with aria-keyshortcuts", () => {
    const html = renderToStaticMarkup(<DocsSearch locale="en" />);
    expect(html).toContain('aria-keyshortcuts="/ Control+k Meta+k"');
    expect(html).toContain("docs-search-shortcut");
    expect(html).toContain("<kbd>Ctrl+K</kbd>");
    expect(html).toContain("<kbd>/</kbd>");
  });
});
