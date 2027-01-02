import { describe, expect, it } from "vitest";
import { RELEASE_BASELINE, type CapabilityContext } from "./capabilities";
import toolFacts from "../data/tool-schemas.generated.json";
import { toolRowsFor } from "./content/tools";
import { controlTermsFor } from "./content/vocabulary";
import { getDocsAccount } from "./content/docs-account";
import { resolveDocsPage } from "./docs-release";
import { FEATURE_CATALOGUE, type Feature } from "./features";
import {
  getDocsAuth, getDocsClaudeCode, getDocsConfiguration, getDocsFleet, getDocsHooks, getDocsMcp, getDocsModes, getDocsPet,
  getDocsReview, getDocsRuntimeApi, getDocsSandbox, getDocsSkills, getDocsSubagents, getDocsTroubleshooting, getDocsTrust,
  getDocsWeb, getDocsWork, getDocsFirstTime,
} from "./i18n/dictionaries";
import type { DocsBlock, DocsPageDict } from "./i18n/dictionaries/types";
import { DOC_TOPICS } from "./docs-map";

if (!RELEASE_BASELINE) throw new Error("release baseline missing");
const baseline = RELEASE_BASELINE;

const published: CapabilityContext = { release: { tag: baseline.tag, version: baseline.version }, baseline };

const DIAL_ROWS = ["modes", "permission-postures"];
const beforeTheDial: CapabilityContext = {
  release: published.release,
  baseline: {
    ...baseline,
    features: baseline.features.map((row) => (DIAL_ROWS.includes(row.id) ? { ...row, summary: "The row as an earlier release described it." } : row)),
  },
};

const atTheDial: CapabilityContext = {
  release: published.release,
  baseline: {
    ...baseline,
    features: [
      ...baseline.features.filter((row) => !DIAL_ROWS.includes(row.id)),
      ...FEATURE_CATALOGUE.features
        .filter((row) => DIAL_ROWS.includes(row.id))
        .map((row) => ({ id: row.id, name: row.name, summary: row.summary, status: row.status, since: row.since })),
    ],
  },
};

const presentUnreleased = FEATURE_CATALOGUE.features.map((row) => (row.id === "present-handoff" ? { ...row, since: "unreleased" } : row));

const raisedFeatures = FEATURE_CATALOGUE.features.map((row) => (row.since === "unreleased" ? { ...row, since: "99.0.0" } : row));

const raised: CapabilityContext = {
  release: { tag: "v99.0.0", version: "99.0.0" },
  baseline: {
    ...baseline,
    tag: "v99.0.0",
    version: "99.0.0",
    features: raisedFeatures.map((row) => ({ id: row.id, name: row.name, summary: row.summary, status: row.status, since: row.since })),
  },
};

function blockText(block: DocsBlock): string {
  if ("p" in block) return block.p;
  if ("code" in block) return block.code;
  if ("rows" in block) return block.rows.flat().join(" ");
  if ("steps" in block) return block.steps.join(" ");
  if ("list" in block) return block.list.join(" ");
  return block.note;
}

const bodyText = (page: DocsPageDict, context: CapabilityContext, features: readonly Feature[] = FEATURE_CATALOGUE.features) =>
  resolveDocsPage(page, context, features).sections.map((section) => `${section.title} ${section.blocks.map(blockText).join(" ")}`).join(" ");

const sourceText = (page: DocsPageDict, context: CapabilityContext, features: readonly Feature[] = FEATURE_CATALOGUE.features) =>
  resolveDocsPage(page, context, features).sourceSections.map((section) => `${section.title} ${section.blocks.map(blockText).join(" ")}`).join(" ");

const PAGES: Record<string, (locale: string) => DocsPageDict> = {
  account: getDocsAccount, auth: getDocsAuth, "claude-code": getDocsClaudeCode, configuration: getDocsConfiguration,
  fleet: getDocsFleet, hooks: getDocsHooks, mcp: getDocsMcp, modes: getDocsModes, pet: getDocsPet, review: getDocsReview,
  "runtime-api": getDocsRuntimeApi, sandbox: getDocsSandbox, skills: getDocsSkills, subagents: getDocsSubagents,
  troubleshooting: getDocsTroubleshooting, trust: getDocsTrust, web: getDocsWeb, work: getDocsWork,
  "first-time": (locale) => {
    const page = getDocsFirstTime(locale);
    return { ...page, sections: page.sections.filter((section) => section.id !== "desktop-app") };
  },
};

describe("docs describe the published release first", () => {
  it("keeps the permission dial and Accept Edits out of every docs body for a release whose tagged rows predate them", () => {
    for (const [slug, getPage] of Object.entries(PAGES)) {
      for (const locale of ["en", "zh"]) {
        const text = bodyText(getPage(locale), beforeTheDial);
        expect(text, `${locale}/${slug}`).not.toMatch(/Accept Edits/);
        expect(text, `${locale}/${slug}`).not.toMatch(/Ask → Accept Edits/);
      }
    }
    const vocabulary = controlTermsFor(beforeTheDial).body.map((row) => row.term);
    expect(vocabulary).toEqual(["Plan", "Work", "Operate", "Ask", "Auto-Review", "Full Access"]);
  });

  it("shows the in-source modes and dial only in the labelled section, and moves them into the body when a release carries them", () => {
    const modes = getDocsModes("en");
    expect(sourceText(modes, beforeTheDial)).toMatch(/Accept Edits/);
    expect(bodyText(modes, beforeTheDial)).toMatch(/Plan → Work → Operate/);
    expect(bodyText(modes, beforeTheDial)).toMatch(/Ask → Auto-Review → Full Access/);

    expect(sourceText(modes, atTheDial)).toBe("");
    expect(bodyText(modes, atTheDial)).toMatch(/Accept Edits/);

    expect(sourceText(modes, raised, raisedFeatures)).toBe("");
    expect(bodyText(modes, raised, raisedFeatures)).toMatch(/Ask → Accept Edits → Plan → Auto-Review → Full Access/);
    expect(bodyText(modes, raised, raisedFeatures)).not.toMatch(/Plan → Work → Operate/);

    const vocabulary = controlTermsFor(raised, raisedFeatures);
    expect(vocabulary.source).toEqual([]);
    expect(vocabulary.body.map((row) => row.term)).toEqual(["Plan", "Work", "Ask", "Accept Edits", "Auto-Review", "Full Access"]);
  });

  it("lists source-only tools in the labelled set and moves them into the list when released", () => {
    const current = toolRowsFor(published, presentUnreleased);
    expect(current.body.map((row) => row.name)).not.toContain("present");
    expect(current.source.map((row) => row.name)).toEqual(expect.arrayContaining(["present", "grep_files"]));
    const next = toolRowsFor(raised, raisedFeatures);
    expect(next.source).toEqual([]);
    expect(next.body.map((row) => row.name)).toEqual(expect.arrayContaining(["present", "grep_files"]));
    expect(next.body.map((row) => row.name)).not.toContain("workflow");
  });

  it("shows the published read inputs and keeps newer source inputs in the labelled set until released", () => {
    const reads = (version: string) => {
      const rows = toolRowsFor({ release: { tag: `v${version}`, version }, baseline: null });
      const details = (items: typeof rows.body) => items.filter((row) => row.name === "read").map((row) => row.detail.en);
      return { body: details(rows.body), source: details(rows.source) };
    };
    const before = reads("0.10.6");
    const after = reads(toolFacts.version);
    expect(before.body).toEqual(["path · column? · expected_hash? · limit? · max_bytes? · offset? · pages?"]);
    expect(before.source).toEqual([toolFacts.schemas.read.join(" · ")]);
    expect(before.source[0]).toContain("max_bytes?");
    expect(after.body).toEqual(before.source);
    expect(after.source).toEqual([]);
  });

  it("shows no source section with no published release", () => {
    const none: CapabilityContext = { release: null, baseline };
    expect(resolveDocsPage(getDocsModes("en"), none).sourceSections).toEqual([]);
  });

  it("names no other product in the claude-code page title, description, headings or topic label", () => {
    const other = /claude|codex|cursor|copilot|gemini|kimi|antigravity|alternative/i;
    for (const locale of ["en", "zh"]) {
      const page = getDocsClaudeCode(locale);
      expect(page.metaTitle).not.toMatch(other);
      expect(page.metaDescription).not.toMatch(other);
      expect(page.title).not.toMatch(other);
      for (const section of page.sections) expect(section.title).not.toMatch(other);
    }
    const topic = DOC_TOPICS.find((entry) => entry.slug === "claude-code");
    expect(topic?.label.en).not.toMatch(other);
    expect(topic?.description.en).not.toMatch(other);
  });
});
