import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { InstallCodeBlock } from "./install-code-block";
import { siteCss } from "@/lib/site-css";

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
});
