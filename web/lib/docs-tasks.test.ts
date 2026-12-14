import { existsSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DOC_TOPICS, docTopicHref } from "./docs-map";
import { desktopDownloads } from "./desktop-release";
import { DOC_TASKS, docTaskHaystack, taskTopic } from "./docs-tasks";
import { getDocsShell, EN_DOCS_SHELL } from "./i18n/dictionaries";

const webRoot = new URL("../", import.meta.url);

/** Locale-relative route → the app-router page that must exist for it. */
function pageFileFor(href: string): string {
  return `app/[locale]${href}/page.tsx`;
}

describe("task-based docs index", () => {
  it("points every task at a first-party page that exists", () => {
    expect(DOC_TASKS.length).toBeGreaterThanOrEqual(12);
    for (const task of DOC_TASKS) {
      expect(task.href.startsWith("/"), `${task.id} href`).toBe(true);
      expect(existsSync(new URL(pageFileFor(task.href), webRoot)), `${task.id}: ${task.href}`).toBe(true);
    }
  });

  it("keeps ids unique and every task attached to a registered topic", () => {
    const ids = DOC_TASKS.map((t) => t.id);
    expect(new Set(ids).size).toBe(ids.length);
    for (const task of DOC_TASKS) {
      const topic = taskTopic(task);
      expect(topic, `${task.id} → ${task.topicId}`).toBeDefined();
      // A task that lives on its topic's own page must agree with docs-map
      // about that page's route, so the two registries cannot drift apart.
      if (topic && topic.hasPage) {
        expect(docTopicHref(topic, "en"), `${task.id} route`).toBe(`/en${task.href}`);
      }
    }
  });

  it("keeps labels, descriptions, and keywords bilingual", () => {
    for (const task of DOC_TASKS) {
      for (const pair of [task.label, task.description, task.keywords]) {
        expect(pair.en.trim().length, `${task.id} en`).toBeGreaterThan(0);
        expect(pair.zh.trim().length, `${task.id} zh`).toBeGreaterThan(0);
      }
    }
  });

  it("covers the public reference set: auth, fleet, providers, trust, troubleshooting", () => {
    const topicIds = new Set(DOC_TASKS.map((t) => t.topicId));
    for (const id of ["auth", "fleet", "providers", "trust", "troubleshooting", "subagents"]) {
      expect(topicIds.has(id), id).toBe(true);
      expect(DOC_TOPICS.some((t) => t.id === id && t.hasPage), `${id} page`).toBe(true);
    }
  });

  it("searches across both languages regardless of locale", () => {
    const hay = DOC_TASKS.map(docTaskHaystack);
    expect(hay.some((h) => h.includes("workflow"))).toBe(true);
    expect(hay.some((h) => h.includes("工作流"))).toBe(true);
    expect(hay.some((h) => h.includes("/docs/trust"))).toBe(true);
  });

  it("keeps the hub search strings dictionary-driven with token parity", () => {
    for (const locale of ["en", "zh", "ja", "und"]) {
      const t = getDocsShell(locale);
      expect(t.searchMatches).toContain("{matched}");
      expect(t.searchMatches).toContain("{total}");
      expect(t.searchMatches).toContain("{query}");
      expect(t.searchNoMatches).toContain("{query}");
      expect(t.helpSource).toContain("{name}");
      expect(t.releasePublished).toContain("{tag}");
      expect(t.releaseDescribes).toContain("{tag}");
    }
    expect(getDocsShell("zh").tasksHeading).not.toBe(EN_DOCS_SHELL.tasksHeading);
  });

  describe("desktop task", () => {
    afterEach(() => {
      vi.doUnmock("./desktop-release");
      vi.resetModules();
    });

    async function tasksWith(downloads: unknown[]) {
      vi.resetModules();
      vi.doMock("./desktop-release", async (importOriginal) => ({
        ...(await importOriginal<typeof import("./desktop-release")>()),
        desktopDownloads: () => downloads,
      }));
      return (await import("./docs-tasks")).DOC_TASKS;
    }

    it("leads with the desktop download only while a desktop download is published", () => {
      expect(DOC_TASKS[0].id === "desktop").toBe(desktopDownloads().length > 0);
    });

    it("puts the desktop download first, before the terminal install, when one is published", async () => {
      const tasks = await tasksWith(desktopDownloads().length > 0 ? desktopDownloads() : [{}]);
      expect(tasks.map((t) => t.id).slice(0, 2)).toEqual(["desktop", "install"]);
      expect(tasks[0].href).toBe("/install");
    });

    it("drops the desktop task and starts with the terminal install when no download is published", async () => {
      const tasks = await tasksWith([]);
      expect(tasks.some((t) => t.id === "desktop")).toBe(false);
      expect(tasks[0].id).toBe("install");
      expect(tasks[0].label).toEqual({ en: "Install Codewhale", zh: "安装 Codewhale" });
    });
  });
});
