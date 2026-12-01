/**
 * search-utils.ts — shared keyword-search utilities for docs and FAQ.
 *
 * Pure functions extracted from the client components so they can be unit-tested
 * without a DOM. Used by DocsSearch and FaqSearch.
 */

import type { DocTopic } from "./docs-map";

const CATEGORY_LABELS: Record<string, { en: string; zh: string }> = {
  "getting-started": { en: "Getting started", zh: "入门" },
  "core-concepts": { en: "Core concepts", zh: "核心概念" },
  reference: { en: "Reference", zh: "参考" },
  extending: { en: "Extending", zh: "扩展" },
  operations: { en: "Operations & community", zh: "运维与社区" },
};

/**
 * Build a lowercase haystack string for a DocTopic, searching across both
 * locales, source files, category name, and id/slug.
 */
export function docTopicHaystack(t: DocTopic): string {
  const sources = Array.isArray(t.repoSource) ? t.repoSource : [t.repoSource];
  const parts = [
    t.id,
    t.slug,
    t.label.en,
    t.label.zh,
    t.description.en,
    t.description.zh,
    ...sources,
    t.category,
    CATEGORY_LABELS[t.category]?.en ?? "",
    CATEGORY_LABELS[t.category]?.zh ?? "",
  ];
  if (t.id === "fleet") parts.push("pod");
  return normalizeQuery(parts.join(" "));
}

/**
 * Filter DocTopics by keyword query. Returns indices into the input array.
 * Empty/whitespace query returns all indices.
 */
export function filterDocTopics(topics: DocTopic[], query: string): number[] {
  const q = normalizeQuery(query);
  if (!q) return topics.map((_, i) => i);
  return topics
    .map((t, i) => ({ i, hay: docTopicHaystack(t) }))
    .filter(({ hay }) => hay.includes(q))
    .map(({ i }) => i);
}

/**
 * Normalize a query for matching.
 */
export function normalizeQuery(query: string): string {
  return query.trim().toLowerCase().replace(/\s+/g, " ");
}

/**
 * Check whether a query matches a haystack (case-insensitive substring).
 */
export function matches(haystack: string, query: string): boolean {
  const q = normalizeQuery(query);
  if (!q) return true;
  return normalizeQuery(haystack).includes(q);
}

/** The three pieces a highlighted match splits a string into. */
export interface HighlightSpan {
  before: string;
  match: string;
  after: string;
}

/**
 * Locate `query` inside `text`, case-insensitively, in `text`'s own indices.
 *
 * The obvious form — `text.toLowerCase().indexOf(q)`, then slicing `text`
 * with that index — assumes lowercasing preserves length. It does not:
 * `"İ".toLowerCase()` is two code units, so every index after a dotted
 * capital I in the haystack is off by one and the highlight lands on the
 * wrong characters. Turkish is a routed locale, so this is reachable the
 * moment localized copy enters the search haystack.
 *
 * A position map keeps the three returned pieces exactly reassembling `text`.
 * Returns null when there is no match (including an empty query).
 */
export function highlightSpan(text: string, query: string): HighlightSpan | null {
  const q = normalizeQuery(query);
  if (!q) return null;

  let folded = "";
  const sourceStart: number[] = [];
  const sourceEnd: number[] = [];
  for (let i = 0; i < text.length; ) {
    if (/\s/.test(text[i])) {
      const start = i;
      while (i < text.length && /\s/.test(text[i])) i += 1;
      folded += " ";
      sourceStart.push(start);
      sourceEnd.push(i);
      continue;
    }
    const runStart = i;
    while (i < text.length && !/\s/.test(text[i])) {
      const char = String.fromCodePoint(text.codePointAt(i)!);
      i += char.length;
    }
    const run = text.slice(runStart, i);
    const lowered = run.toLowerCase();
    folded += lowered;
    const runStarts: number[] = [];
    const runEnds: number[] = [];
    for (let j = runStart; j < i; ) {
      const char = String.fromCodePoint(text.codePointAt(j)!);
      const next = j + char.length;
      const charLower = char.toLowerCase();
      for (let k = 0; k < charLower.length; k++) {
        runStarts.push(j);
        runEnds.push(next);
      }
      j = next;
    }
    if (runStarts.length === lowered.length) {
      for (let k = 0; k < runStarts.length; k++) {
        sourceStart.push(runStarts[k]);
        sourceEnd.push(runEnds[k]);
      }
    } else {
      for (let k = 0; k < lowered.length; k++) {
        sourceStart.push(runStart);
        sourceEnd.push(i);
      }
    }
  }

  const idx = folded.indexOf(q);
  if (idx === -1) return null;

  const start = sourceStart[idx];
  const end = sourceEnd[idx + q.length - 1];

  return {
    before: text.slice(0, start),
    match: text.slice(start, end),
    after: text.slice(end),
  };
}
