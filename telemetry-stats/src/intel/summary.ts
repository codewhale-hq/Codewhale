import type { StatRow } from "../types";
import { HEADLINE_TRACK, windowActives, windowNew } from "../metrics/activity";
import { addDays, dayRange, lastCompleteWeek } from "../metrics/days";
import type { ExactIndex } from "../metrics/exact-index";
import { FEATURES, FEATURE_LABELS, featureCounts } from "../metrics/features";
import { pooledRetention } from "../metrics/retention";
import { MIN_CELL_REPORTS } from "../metrics/suppress";
import type { LegacyReleaseSignal, ReleaseComparison } from "./release";
import type { StruggleItem } from "./struggle";
import type { TrustPanel } from "./trust";

export interface SummarySection {
  id: "usage" | "retention" | "features" | "release" | "priorities" | "trust";
  title: string;
  sentences: string[];
}

export interface WeeklySummary {
  week: { from: string; to: string };
  previous: { from: string; to: string };
  headline_source: "exact" | "legacy";
  sections: SummarySection[];
  text: string;
}

export interface SummaryInput {
  through: string;
  headlineSource: "exact" | "legacy";
  coverageUnknown?: boolean;
  activity: ExactIndex | null;
  feature: ExactIndex | null;
  legacyDaily: readonly StatRow[] | null;
  release: ReleaseComparison;
  legacyRelease: LegacyReleaseSignal | null;
  struggles: readonly StruggleItem[];
  trust: TrustPanel;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

function human(day: string): string {
  return `${MONTHS[Number(day.slice(5, 7)) - 1]} ${Number(day.slice(8, 10))}`;
}

function whole(value: number): string {
  return Math.round(value).toLocaleString("en-US");
}

function percent(value: number, digits = 1): string {
  return `${(value * 100).toFixed(digits)}%`;
}

function change(current: number, previous: number): string {
  if (previous <= 0) return current > 0 ? "up from none" : "unchanged";
  const delta = (current - previous) / previous;
  if (Math.abs(delta) < 0.0005) return "unchanged";
  return `${delta > 0 ? "up" : "down"} ${percent(Math.abs(delta))}`;
}

function legacyMean(rows: readonly StatRow[], metric: string, from: string, to: string): { mean: number; days: number } {
  const byDay = new Map<string, number>();
  for (const row of rows) if (row.metric === metric) byDay.set(row.day, row.value);
  const days = dayRange(from, to).filter((day) => byDay.has(day));
  const total = days.reduce((sum, day) => sum + (byDay.get(day) ?? 0), 0);
  return { mean: days.length > 0 ? total / days.length : 0, days: days.length };
}

const GRADE_TEXT = { good: "good", watch: "on watch", poor: "poor" } as const;

const VERDICT_TEXT = { regressed: "worse", improved: "better" } as const;

export function weeklySummary(input: SummaryInput): WeeklySummary {
  const week = lastCompleteWeek(input.through);
  const previous = { from: addDays(week.from, -7), to: addDays(week.to, -7) };
  const sections: SummarySection[] = [];

  const usage: string[] = [];
  const exactWeek = input.activity ? windowActives(input.activity, HEADLINE_TRACK, week.to, 7) : 0;
  if (input.activity && exactWeek > 0) {
    const before = windowActives(input.activity, HEADLINE_TRACK, previous.to, 7);
    usage.push(`${whole(exactWeek)} devices were engaged in the week of ${human(week.from)} to ${human(week.to)}; the week before had ${whole(before)} (${change(exactWeek, before)}).`);
    const fresh = windowNew(input.activity, HEADLINE_TRACK, week.to, 7);
    const freshBefore = windowNew(input.activity, HEADLINE_TRACK, previous.to, 7);
    usage.push(`${whole(fresh)} of them were new devices, against ${whole(freshBefore)} new devices the week before.`);
    if (input.coverageUnknown) usage.push("These figures cover reporting schema 7 clients. Their share of interactive activity is unknown.");
    else if (input.headlineSource === "legacy") usage.push("These exact figures cover only devices on schema 7 clients, which are still a minority of activity.");
  }
  if (input.legacyDaily && (input.headlineSource === "legacy" || exactWeek === 0)) {
    const now = legacyMean(input.legacyDaily, "legacy_interactive_reach_ids", week.from, week.to);
    const before = legacyMean(input.legacyDaily, "legacy_interactive_reach_ids", previous.from, previous.to);
    if (now.days > 0) {
      const compare = before.days > 0 ? `; the week before averaged ${whole(before.mean)} (${change(now.mean, before.mean)})` : "";
      usage.push(`Interactive rotating ids averaged ${whole(now.mean)} a day in the week of ${human(week.from)} to ${human(week.to)}${compare}. These are sampled rows keyed by rotating ids, not people.`);
    }
  }
  if (usage.length === 0) usage.push(`No usage data was available for the week of ${human(week.from)} to ${human(week.to)}.`);
  sections.push({ id: "usage", title: "Usage", sentences: usage });

  const retention: string[] = [];
  if (input.activity && exactWeek > 0) {
    const cohorts = pooledRetention(input.activity, HEADLINE_TRACK, addDays(week.from, -7), addDays(week.to, -7), week.to)[7];
    const earlier = pooledRetention(input.activity, HEADLINE_TRACK, addDays(week.from, -14), addDays(week.to, -14), previous.to)[7];
    if (cohorts.cohort < MIN_CELL_REPORTS || cohorts.rate === null) {
      retention.push(`Too few devices started in the week of ${human(addDays(week.from, -7))} to report Day 7 retention.`);
    } else {
      const compare = earlier.cohort >= MIN_CELL_REPORTS && earlier.rate !== null ? ` For the cohort a week earlier it was ${percent(earlier.rate)} (${whole(earlier.returned)} of ${whole(earlier.cohort)}).` : "";
      retention.push(`Of ${whole(cohorts.cohort)} devices that started in the week of ${human(addDays(week.from, -7))}, ${percent(cohorts.rate)} (${whole(cohorts.returned)}) were engaged again exactly 7 days later.${compare}`);
    }
  } else {
    retention.push("Retention needs exact schema 7 reports; rotating ids cannot be followed over time.");
  }
  sections.push({ id: "retention", title: "Retention", sentences: retention });

  const features: string[] = [];
  if (input.feature && input.feature.has("feature")) {
    const deltas = FEATURES.map((feature) => {
      const now = featureCounts(input.feature as ExactIndex, week.from, week.to, "interactive", feature).repeat;
      const before = featureCounts(input.feature as ExactIndex, previous.from, previous.to, "interactive", feature).repeat;
      return { feature, now, before, delta: now - before };
    }).filter((item) => item.now >= MIN_CELL_REPORTS && item.before >= MIN_CELL_REPORTS);
    const gained = [...deltas].sort((a, b) => b.delta - a.delta || a.feature.localeCompare(b.feature))[0];
    const lost = [...deltas].sort((a, b) => a.delta - b.delta || a.feature.localeCompare(b.feature))[0];
    if (!gained) features.push(`No feature had ${MIN_CELL_REPORTS} or more repeat reports in both weeks.`);
    else {
      if (gained.delta > 0) features.push(`Repeat use rose most for ${FEATURE_LABELS[gained.feature]}: ${whole(gained.now)} repeat device-days, up from ${whole(gained.before)}.`);
      if (lost.delta < 0) features.push(`Repeat use fell most for ${FEATURE_LABELS[lost.feature]}: ${whole(lost.now)} repeat device-days, down from ${whole(lost.before)}.`);
      if (features.length === 0) features.push("Repeat use was unchanged for every feature with enough reports.");
    }
  } else {
    features.push("Feature use needs exact schema 7 reports; none have arrived.");
  }
  sections.push({ id: "features", title: "Features", sentences: features });

  const release: string[] = [];
  if (input.release.status !== "compared") release.push(input.release.reason ?? "No release comparison is available.");
  else {
    const clear = input.release.measures.filter((measure) => measure.verdict === "regressed" || measure.verdict === "improved");
    for (const measure of clear) {
      const verdict = VERDICT_TEXT[measure.verdict as keyof typeof VERDICT_TEXT];
      release.push(`In ${input.release.newest}, ${measure.label.toLowerCase()} was ${percent(measure.newest.rate ?? 0)} (${whole(measure.newest.events)} of ${whole(measure.newest.total)}) against ${percent(measure.previous.rate ?? 0)} in ${input.release.previous}: ${verdict}.`);
    }
    if (!clear.some((measure) => measure.verdict === "regressed")) release.push(`No measure in ${input.release.newest} was clearly worse than in ${input.release.previous}.`);
    const thin = input.release.measures.filter((measure) => measure.verdict === "insufficient_data").length;
    if (thin > 0) release.push(`${thin} of ${input.release.measures.length} measures had too little data to compare.`);
  }
  const signal = input.legacyRelease;
  if (input.release.status !== "compared" && signal && signal.status === "compared" && signal.measure) {
    const measure = signal.measure;
    const verdict = measure.verdict === "regressed" ? "worse" : measure.verdict === "improved" ? "better" : measure.verdict === "insufficient_data" ? "too little data to judge" : "no clear difference";
    release.push(`From legacy rows, sampled: in ${signal.newest}, an estimated ${percent(measure.newest.rate ?? 0)} of terminal sessions ended in an error or a panic (${whole(measure.newest.events)} of ${whole(measure.newest.total)}) against ${percent(measure.previous.rate ?? 0)} in ${signal.previous}: ${verdict}.`);
  }
  sections.push({ id: "release", title: "Latest release", sentences: release });

  const top = input.struggles.slice(0, 3);
  sections.push({
    id: "priorities",
    title: "Top priorities",
    sentences: top.length > 0 ? top.map((item, index) => `${index + 1}. ${item.statement}`) : ["Nothing reached the minimum volume to rank this period."],
  });

  const trust = input.trust;
  sections.push({
    id: "trust",
    title: "Telemetry trust",
    sentences: [trust.grade === "good" ? "Telemetry trust is good: every checklist item is within its threshold." : `Telemetry trust is ${GRADE_TEXT[trust.grade]} because ${trust.blockers.join("; ")}.`],
  });

  return {
    week,
    previous,
    headline_source: input.headlineSource,
    sections,
    text: sections.map((section) => `${section.title}. ${section.sentences.join(" ")}`).join("\n"),
  };
}
