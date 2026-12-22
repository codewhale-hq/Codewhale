/**
 * Shared-content contracts: the locale-aware vocabulary and getting-started
 * modules that pages render from. These tests pin the copy to the repo's
 * public fact matrix and to real routes/documents, so the localization lane
 * can extend the modules without ever drifting from runtime truth.
 */
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  ADVISORY_ROLE,
  CONTROL_MODES,
  MEASUREMENT_PRINCIPLES,
  PERMISSION_POSTURES,
  PRODUCT_TERMS,
  ROUTE_IDENTITY,
} from "./vocabulary";
import { GETTING_STARTED_STEPS, GUIDE_NEXT_LINKS, GUIDE_TRACK_LABELS, desktopStepText } from "./getting-started";
import { DESKTOP_RELEASE, desktopDownloads, windowsDownload } from "../desktop-release";
import { docsFirstTime as enFirstTime, docsFirstTimeTerminal as enFirstTimeTerminal } from "../i18n/dictionaries/en/docs-first-time";
import { docsFirstTime as zhFirstTime, docsFirstTimeTerminal as zhFirstTimeTerminal } from "../i18n/dictionaries/zh/docs-first-time";
import * as arGuide from "../i18n/dictionaries/ar/docs-guide";
import * as caGuide from "../i18n/dictionaries/ca/docs-guide";
import * as deGuide from "../i18n/dictionaries/de/docs-guide";
import * as enGuide from "../i18n/dictionaries/en/docs-guide";
import * as frGuide from "../i18n/dictionaries/fr/docs-guide";
import * as hiGuide from "../i18n/dictionaries/hi/docs-guide";
import * as itGuide from "../i18n/dictionaries/it/docs-guide";
import * as plGuide from "../i18n/dictionaries/pl/docs-guide";
import * as trGuide from "../i18n/dictionaries/tr/docs-guide";
import * as zhGuide from "../i18n/dictionaries/zh/docs-guide";
import type { DocsBlock } from "../i18n/dictionaries/types";

const root = new URL("../../../", import.meta.url);

function repoText(path: string): string {
  return readFileSync(new URL(path, root), "utf8");
}

const matrix = JSON.parse(repoText("docs/public-surface-facts.json")) as {
  product: { terminology: Record<string, string> };
  install: { recommended: string };
  control: { modes: string[]; permissionPostures: string[] };
};

const BANNED_COPY = /\bAgent mode\b|Agent 模式|\bYOLO\b|approval_mode|first-class|一级支持/;

describe("shared product vocabulary", () => {
  it("keeps the execution nouns verbatim with the public fact matrix", () => {
    expect(PRODUCT_TERMS.map((t) => t.term)).toEqual(["Fleet", "Workflow", "Lane", "Runtime"]);
    for (const term of PRODUCT_TERMS) {
      expect(term.short.en, term.term).toBe(matrix.product.terminology[term.term]);
    }
  });

  it("keeps mode and posture names exact", () => {
    expect(CONTROL_MODES.map((t) => t.term)).toEqual(matrix.control.modes);
    expect(PERMISSION_POSTURES.map((t) => t.term)).toEqual(matrix.control.permissionPostures);
    for (const term of [...CONTROL_MODES, ...PERMISSION_POSTURES]) {
      expect(term.kind).toMatch(/^mode$|^permission-posture$/);
    }
  });

  it("has complete en/zh pairs everywhere and no banned legacy copy", () => {
    const pairs = [
      ...PRODUCT_TERMS.flatMap((t) => [t.short, t.long]),
      ...[...CONTROL_MODES, ...PERMISSION_POSTURES, ...ROUTE_IDENTITY].map((t) => t.description),
      ADVISORY_ROLE.description,
      ...MEASUREMENT_PRINCIPLES,
    ];
    for (const pair of pairs) {
      expect(pair.en.trim().length).toBeGreaterThan(0);
      expect(pair.zh.trim().length).toBeGreaterThan(0);
      expect(pair.en).not.toBe(pair.zh);
      expect(`${pair.en}\n${pair.zh}`).not.toMatch(BANNED_COPY);
    }
  });

  it("states measurement truth without claiming results", () => {
    expect(MEASUREMENT_PRINCIPLES.length).toBeGreaterThanOrEqual(3);
    const combined = MEASUREMENT_PRINCIPLES.map((p) => p.en).join("\n");
    // No fabricated numbers: the module must not publish any benchmark score.
    expect(combined).not.toMatch(/\b\d+(\.\d+)?\s?(%|percent|tokens\/s|tok\/s)\b/i);
    expect(combined).toContain("no benchmark leaderboard");
    expect(combined).toContain("provider, model, requested and effective reasoning");
  });

  it("separates requested and effective reasoning and names route provenance", () => {
    const requested = ROUTE_IDENTITY.find((r) => r.term === "Requested reasoning");
    const effective = ROUTE_IDENTITY.find((r) => r.term === "Effective reasoning");
    const source = ROUTE_IDENTITY.find((r) => r.term === "Routing source");
    expect(requested).toBeTruthy();
    expect(effective?.description.en).toContain("unavailable");
    expect(source?.description.en).toContain("provenance");
    for (const tier of ["off", "low", "medium", "high", "max", "auto"]) {
      expect(requested!.description.en).toContain(tier);
    }
  });

  it("uses Advisor publicly and keeps old advisory names as aliases only", () => {
    expect(ADVISORY_ROLE.term).toBe("Advisor");
    expect(ADVISORY_ROLE.description.en).toContain("oracle");
    expect(ADVISORY_ROLE.description.en).toContain("consultant");
    expect(ADVISORY_ROLE.description.en).toContain("compatibility aliases");
  });
});

describe("shared getting-started path", () => {
  it("connects a provider before the first task, with Fleet optional afterward", () => {
    expect(GETTING_STARTED_STEPS.map((s) => s.id)).toEqual([
      "install",
      "connect-provider",
      "first-session",
      "verify-answer",
      "fleet-workflow",
    ]);
    const required = GETTING_STARTED_STEPS.filter((step) => !step.optional);
    expect(required.map((step) => step.id)).toEqual([
      "install", "connect-provider", "first-session", "verify-answer",
    ]);
    expect(GETTING_STARTED_STEPS.find((step) => step.id === "fleet-workflow")?.optional).toBe(true);
    expect(required.find((step) => step.id === "first-session")?.prompt).toBeDefined();
  });

  it("points every step and next link at a real on-site route", () => {
    // A link is real when its locale-relative route has an app-router page.
    const routeExists = (href: string) =>
      existsSync(new URL(`../../app/[locale]${href}/page.tsx`, import.meta.url));
    for (const step of GETTING_STARTED_STEPS) {
      expect(routeExists(step.link.href), step.link.href).toBe(true);
      expect(step.title.en.trim().length).toBeGreaterThan(0);
      expect(step.title.zh.trim().length).toBeGreaterThan(0);
      expect(`${step.body.en}\n${step.body.zh}`).not.toMatch(BANNED_COPY);
    }
    for (const link of GUIDE_NEXT_LINKS) {
      expect(routeExists(link.href), link.href).toBe(true);
    }
    // Hooks discovery is a first-class next step, not buried prose.
    expect(GUIDE_NEXT_LINKS.some((l) => l.href === "/docs/hooks")).toBe(true);
  });

  it("keeps offline setup documented without requiring it before a first task", () => {
    // The keyless-launch claim must stay backed by documented runtime
    // behavior. Assert the meaning docs/GUIDE.md owes this step -- a first
    // launch that opens the composer before any decision, and a provider
    // step that keeps an explicit offline route -- rather than one frozen
    // sentence, which is what broke when the first-run flow was rewritten.
    // Heading-level hashes only: shell comments inside the fenced install
    // snippets start with a single "#" and must not end the section slice.
    const guide = repoText("docs/GUIDE.md");
    const firstLaunch = guide.split(/^#{2,} .*First Launch.*$/m)[1]?.split(/^#{2,} /m)[0] ?? "";
    expect(firstLaunch, "docs/GUIDE.md must keep a First Launch section").not.toBe("");
    expect(firstLaunch).toMatch(/opens the composer/i);
    expect(firstLaunch).toMatch(/offline route/i);
  });

  it("uses only documented commands", () => {
    const guide = repoText("docs/GUIDE.md");
    // docs/FLEET.md keeps its filename (published links, receipts) while
    // leading with the Fleet noun; see its naming/compatibility section.
    const fleetDoc = repoText("docs/FLEET.md");
    const install = GETTING_STARTED_STEPS.find((s) => s.id === "install")!;
    expect(install.commands[0]).toBe(matrix.install.recommended);
    expect(repoText("docs/INSTALL.md")).toContain(install.commands[0]);
    expect(guide).toContain("codewhale doctor");
    const provider = GETTING_STARTED_STEPS.find((s) => s.id === "connect-provider")!;
    expect(provider.commands).toContain("codewhale auth set --provider deepseek");
    expect(guide).toContain("codewhale auth set --provider deepseek");
    const fleet = GETTING_STARTED_STEPS.find((s) => s.id === "fleet-workflow")!;
    for (const command of fleet.commands) {
      expect(`${fleetDoc}\n${guide}`, command).toContain(command);
    }
  });

  it("shows desktop text only while a desktop download exists, and keeps every command terminal-side", () => {
    const withDesktop = GETTING_STARTED_STEPS.filter((step) => step.desktop);
    expect(withDesktop.map((step) => step.id)).toEqual(["install", "connect-provider", "first-session"]);
    for (const step of GETTING_STARTED_STEPS) {
      expect(desktopStepText(step, null), step.id).toBeNull();
    }
    if (desktopDownloads(DESKTOP_RELEASE).length > 0) {
      for (const step of withDesktop) expect(desktopStepText(step, DESKTOP_RELEASE), step.id).toBe((windowsDownload(DESKTOP_RELEASE) && step.desktopWindows) || step.desktop);
    }
    for (const [step, copy] of withDesktop.flatMap((step) => [step.desktop!, step.desktopWindows].flatMap((copy) => (copy ? [[step, copy] as const] : [])))) {
      const text = `${copy.en}\n${copy.zh}`;
      expect(copy.zh.trim().length, step.id).toBeGreaterThan(0);
      expect(text, step.id).not.toMatch(BANNED_COPY);
      expect(text, step.id).not.toMatch(/codewhale\s+-|codewhale\s+[a-z]|(^|\s)\/[a-z]/m);
      expect(text, step.id).not.toMatch(/\d+\.\d+\.\d+/);
    }
    for (const label of Object.values(GUIDE_TRACK_LABELS)) {
      expect(label.en.trim().length).toBeGreaterThan(0);
      expect(label.zh).not.toBe(label.en);
    }
  });

  it("keeps a terminal-only first-time page and guide lede for when no desktop download exists", () => {
    const blockText = (block: DocsBlock) =>
      "p" in block ? block.p : "code" in block ? block.code : "rows" in block ? block.rows.flat().join(" ") : "steps" in block ? block.steps.join(" ") : "list" in block ? block.list.join(" ") : block.note;
    const desktopWords = /desktop app|Codewhale Desktop|桌面应用|#desktop|macOS 13/i;
    for (const [desktop, terminal] of [[enFirstTime, enFirstTimeTerminal], [zhFirstTime, zhFirstTimeTerminal]] as const) {
      expect(desktop.sections.map((section) => section.id)).toEqual(expect.arrayContaining(["desktop-app", "terminal-app"]));
      const kept = desktop.sections.filter((section) => !["desktop-app", "terminal-app"].includes(section.id)).map((section) => section.id);
      expect(terminal.sections.map((section) => section.id)).toEqual(kept);
      const text = [terminal.metaDescription, terminal.lede, ...terminal.sections.flatMap((section) => [section.title, ...section.blocks.map(blockText)])].join(" ");
      expect(text).not.toMatch(desktopWords);
    }
    for (const guide of [arGuide, caGuide, deGuide, enGuide, frGuide, hiGuide, itGuide, plGuide, trGuide, zhGuide]) {
      expect(guide.docsGuideTerminal.metaDescription).not.toBe(guide.docsGuide.metaDescription);
      expect(guide.docsGuideTerminal.overviewLead).not.toBe(guide.docsGuide.overviewLead);
      expect(`${guide.docsGuideTerminal.metaDescription} ${guide.docsGuideTerminal.overviewLead}`).not.toMatch(desktopWords);
    }
  });

  it("keeps repo source documents resolvable", () => {
    for (const path of ["docs/GUIDE.md", "docs/KEYBINDINGS.md", "docs/FLEET.md", "docs/MODES.md"]) {
      expect(existsSync(new URL(path, root)), path).toBe(true);
    }
  });
});
