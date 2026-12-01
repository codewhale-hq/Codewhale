import { describe, expect, it } from "vitest";
import { docsMarkdownSlug } from "./docs-copy-markdown";
import { RELEASE_DOCS } from "@/lib/release-docs";

const SLUGS = RELEASE_DOCS.topics.map((topic) => topic.slug);

describe("docsMarkdownSlug", () => {
  it("resolves doc guide slugs for English and Chinese routes", () => {
    expect(docsMarkdownSlug("/en/docs/guide", "en", SLUGS)).toBe("guide");
    expect(docsMarkdownSlug("/en/docs/modes/", "en", SLUGS)).toBe("modes");
    expect(docsMarkdownSlug("/zh/docs/sandbox", "zh", SLUGS)).toBe("sandbox");
    expect(docsMarkdownSlug("/en/docs/plugin-authoring", "en", SLUGS)).toBe("plugin-authoring");
  });

  it("returns null for the docs hub, mismatched locales, nested paths, or missing slugs", () => {
    expect(docsMarkdownSlug("/en/docs", "en", SLUGS)).toBeNull();
    expect(docsMarkdownSlug("/en/docs/", "en", SLUGS)).toBeNull();
    expect(docsMarkdownSlug("/zh/docs/guide", "en", SLUGS)).toBeNull();
    expect(docsMarkdownSlug("/en/docs/guide/extra", "en", SLUGS)).toBeNull();
    expect(docsMarkdownSlug("/en/docs/unknown-slug", "en", SLUGS)).toBeNull();
  });
});
