import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { InstallCodeBlock } from "./install-code-block";
import { siteCss } from "@/lib/site-css";

const webRoot = new URL("../", import.meta.url);
const readWeb = (relativePath: string) => readFileSync(new URL(relativePath, webRoot), "utf8");

describe("InstallCodeBlock", () => {
  it("renders a single-line piped install command without splitting the pipe segment", () => {
    const cmd = "curl -fsSL https://codewhale.net/install.sh | sh";
    const html = renderToStaticMarkup(<InstallCodeBlock cmd={cmd} />);
    expect(html).toContain('class="code-block code-block-single"');
    expect(html).toContain(cmd);
    expect(html).not.toContain("code-seg-pipe");
    expect(html).toContain("Copy");
  });

  it("keeps single-line install commands non-wrapping and horizontally scrollable on narrow viewports", () => {
    const css = siteCss();
    const mobileBlock = css.slice(css.lastIndexOf("@media (max-width: 35rem)"));
    expect(mobileBlock).toContain(".code pre.code-block-single");
    expect(mobileBlock).toContain("white-space: pre;");
    expect(mobileBlock).toContain("overflow-x: auto;");
    expect(mobileBlock).toContain("overflow-wrap: normal;");
    expect(mobileBlock).toContain("text-indent: 0;");
  });

  it("keys transient copy and route state to prop or pathname identity across interactive surfaces", () => {
    expect(readWeb("components/install-code-block.tsx")).toContain("const copied = copiedCmd === cmd;");
    expect(readWeb("components/docs-preview/page-actions.tsx")).toContain("const copied = copiedHref === markdownHref;");
    expect(readWeb("components/ratatui/explorer.tsx")).toContain("const status = result && result.text === text ? result.kind : \"idle\";");
    expect(readWeb("components/docs-preview/toc.tsx")).toContain("const active = headings.some((heading) => heading.id === current)");
    expect(readWeb("components/mobile-menu.tsx")).toContain("const open = openPathname !== null && openPathname === pathname;");
    expect(readWeb("components/locale-switcher.tsx")).toContain("const { search, hash } = window.location;");
  });
});
