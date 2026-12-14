import { readFileSync } from "node:fs";
import { buildInstallGuide } from "../scripts/install-guide-lib.mjs";
import { FACTS } from "./facts.generated";
import { CONSTITUTION_SCENES } from "./content/constitution";
import { INSTALL_COPY } from "./content/install";
import { desktopDownloads } from "./desktop-release";
import { describe, expect, it } from "vitest";
import { getDocSearchSections } from "./docs-article-search";
import { rankDocSections, searchDocSections } from "./doc-search-match";

describe("article section search", () => {
  it("finds commands and body-only text at the rendered section in English and Chinese", () => {
    expect(searchDocSections(getDocSearchSections("en"), "codewhale auth clear"))
      .toEqual(expect.arrayContaining([expect.objectContaining({ href: "/docs/auth#which-key", excerpt: expect.stringContaining("codewhale auth clear") })]));
    expect(searchDocSections(getDocSearchSections("zh"), "--api-key-stdin"))
      .toEqual(expect.arrayContaining([expect.objectContaining({ href: "/docs/auth#save-key" })]));
    expect(searchDocSections(getDocSearchSections("en"), "Read one source file"))
      .toEqual(expect.arrayContaining([expect.objectContaining({ href: "/docs/guide#first-session" })]));
    expect(searchDocSections(getDocSearchSections("en"), "  ")).toEqual([]);
    expect(searchDocSections(getDocSearchSections("en"), "no-such-command-12345")).toEqual([]);
    expect(getDocSearchSections("en").map((section) => section.text).join(" ")).not.toContain("Source documents: docs/INSTALL.md §8, docs/PROVIDERS.md, docs/CODEWHALE_AGENT.md");
  });

  it("matches a phrase across repeated whitespace in the query and the section", () => {
    const query = "Read  one source file";
    const href = "/docs/guide#first-session";
    const sections = getDocSearchSections("en");
    expect(searchDocSections(sections, query)).toEqual(expect.arrayContaining([expect.objectContaining({ href })]));

    const fixture = { href, pageTitle: "Guide", title: "First session", text: "Read one\n  source file." };
    expect(searchDocSections([fixture], "Read one source file"))
      .toEqual([{ ...fixture, excerpt: "Read one source file." }]);
  });

  it("aligns section excerpts after Unicode case-expanding characters", () => {
    const prefix = "İ".repeat(260);
    const fixture = {
      href: "/docs/guide#tr",
      pageTitle: "Guide",
      title: "Kurulum",
      text: `${prefix} hedef-kelime sonu`,
    };
    const [matched] = searchDocSections([fixture], "hedef-kelime");
    expect(matched.excerpt).toContain("hedef-kelime");

    const [ranked] = rankDocSections([fixture], "kurulum hedef-kelime");
    expect(ranked.excerpt).toContain("hedef-kelime");
  });

  it("finds body-only content on every custom documentation destination at existing anchors", () => {
    for (const locale of ["en", "zh"] as const) {
      const sections = getDocSearchSections(locale);
      const desktopFirst = desktopDownloads().length > 0;
      const searches = [
        ["winget install --id", desktopFirst ? "/install#terminal" : "/install#install-overview"],
        ...(desktopFirst ? [[INSTALL_COPY.desktopStep5[locale], "/install#desktop"]] : []),
        ["codewhale --version", "/install#install-verify"],
        ["DEEPSEEK_API_KEY", "/models#providers-title"],
        ["/plugin trust <name>", "/plugins#safe-title"],
        ["extension_host", "/plugins#reference-title"],
        [".codewhale/constitution.json", "/constitution#constitution-rank"],
        [CONSTITUTION_SCENES[2].trace, "/constitution#constitution-trace"],
      ];
      for (const [query, href] of searches) {
        expect(searchDocSections(sections, query), `${locale}: ${query}`)
          .toEqual(expect.arrayContaining([expect.objectContaining({ href })]));
      }
      for (const model of FACTS.models) {
        expect(searchDocSections(sections, model.id)).toEqual(expect.arrayContaining([expect.objectContaining({ href: "/models#models-title" })]));
      }
      for (const provider of FACTS.providers) {
        expect(searchDocSections(sections, provider.env)).toEqual(expect.arrayContaining([expect.objectContaining({ href: "/models#providers-title" })]));
      }
      for (const path of ["install", "models", "plugins", "constitution"]) {
        const source = readFileSync(new URL(`../app/[locale]/${path === "constitution" ? "docs/constitution" : path}/page.tsx`, import.meta.url), "utf8");
        const ids = new Set([...source.matchAll(/(?:id|titleId)="([^"]+)"/g)].map(match => match[1]));
        const pageSections = sections.filter(section => section.href.startsWith(`/${path}#`));
        expect(pageSections.length).toBeGreaterThan(0);
        for (const section of pageSections) expect(ids.has(section.href.split("#")[1]), section.href).toBe(true);
      }
    }
  });

  it("derives install search sections from the same visible Markdown and heading ids", () => {
    const guide = buildInstallGuide('# Setup\n\n## Notes\n\n1. Run this:\n\n   ```sh\n   echo nested\n   ```\n\n| Need | Reason |\n| --- | --- |\n| curl | Download |\n\n[Visible label](https://example.com/hidden-url)\n\n## Notes\n\nSecond body.\n');
    expect(guide.searchSections.map((section: { id: string }) => section.id)).toEqual(["setup", "notes", "notes-1"]);
    expect(guide.searchSections[1].text).toContain("echo nested");
    expect(guide.searchSections[1].text).toContain("curl Download");
    expect(guide.searchSections[1].text).toContain("Visible label");
    expect(guide.searchSections[1].text).not.toContain("hidden-url");
    expect(guide.searchSections[2].text).toContain("Second body.");
    expect(buildInstallGuide("Visible introduction.\n\n## Section\n\nBody.").preamble).toBe("Visible introduction.");
  });

});
