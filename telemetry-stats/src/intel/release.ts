import { n } from "../metrics/exact-index";
import type { LegacyExit } from "../legacy";
import { isSuppressed, MIN_CELL_REPORTS, reportsOf } from "../metrics/suppress";
import { ttftTotal, turnsCompleted } from "../metrics/outcomes";

export const RELEASE_MIN_TURNS = 200;
export const RELEASE_MIN_SAMPLE = 200;
export const RELEASE_Z = 2.58;
export const RELEASE_MIN_ABSOLUTE = 0.005;
export const RELEASE_MIN_RELATIVE = 0.1;

export type Verdict = "regressed" | "improved" | "no_clear_change" | "insufficient_data";

export interface ReleaseMeasure {
  id: string;
  label: string;
  metric: string;
  newest: { events: number; total: number; rate: number | null };
  previous: { events: number; total: number; rate: number | null };
  difference: number | null;
  relative: number | null;
  z: number | null;
  verdict: Verdict;
}

export interface ReleaseComparison {
  status: "compared" | "insufficient_data";
  reason: string | null;
  newest: string | null;
  previous: string | null;
  measures: ReleaseMeasure[];
  versions: { version: string; turns: number }[];
}

export function parseVersion(version: string): { parts: [number, number, number]; pre: boolean } | null {
  const match = /^(\d+)\.(\d+)\.(\d+)(-pre)?$/.exec(version);
  if (!match) return null;
  return { parts: [Number(match[1]), Number(match[2]), Number(match[3])], pre: match[4] !== undefined };
}

export function compareVersions(a: string, b: string): number {
  const left = parseVersion(a);
  const right = parseVersion(b);
  if (!left || !right) return left ? 1 : right ? -1 : a.localeCompare(b);
  for (let i = 0; i < 3; i += 1) if (left.parts[i] !== right.parts[i]) return left.parts[i] - right.parts[i];
  return left.pre === right.pre ? 0 : left.pre ? -1 : 1;
}

export function twoProportionZ(eventsA: number, totalA: number, eventsB: number, totalB: number): number | null {
  if (totalA <= 0 || totalB <= 0) return null;
  const pooled = (eventsA + eventsB) / (totalA + totalB);
  const spread = Math.sqrt(pooled * (1 - pooled) * (1 / totalA + 1 / totalB));
  if (spread === 0) return 0;
  return (eventsA / totalA - eventsB / totalB) / spread;
}

export function judge(newestEvents: number, newestTotal: number, previousEvents: number, previousTotal: number): Pick<ReleaseMeasure, "difference" | "relative" | "z" | "verdict"> {
  if (newestTotal < RELEASE_MIN_SAMPLE || previousTotal < RELEASE_MIN_SAMPLE) return { difference: null, relative: null, z: null, verdict: "insufficient_data" };
  const newest = newestEvents / newestTotal;
  const previous = previousEvents / previousTotal;
  const difference = newest - previous;
  const relative = previous > 0 ? difference / previous : null;
  const z = twoProportionZ(newestEvents, newestTotal, previousEvents, previousTotal);
  const clear = z !== null && Math.abs(z) >= RELEASE_Z && Math.abs(difference) >= RELEASE_MIN_ABSOLUTE && (relative === null || Math.abs(relative) >= RELEASE_MIN_RELATIVE);
  return { difference, relative, z, verdict: !clear ? "no_clear_change" : difference > 0 ? "regressed" : "improved" };
}

export const LEGACY_BAD_EXITS = ["error", "panic"];

export interface LegacyReleaseSignal {
  status: "compared" | "insufficient_data";
  newest: string | null;
  previous: string | null;
  measure: ReleaseMeasure | null;
}

export function compareLegacyExits(exits: readonly LegacyExit[]): LegacyReleaseSignal {
  const incomplete = new Set<string>();
  const totals = new Map<string, { bad: number; all: number }>();
  for (const row of exits) {
    const parsed = parseVersion(row.version);
    if (!parsed || parsed.pre) continue;
    if (isSuppressed(row.exits)) {
      incomplete.add(row.version);
      continue;
    }
    const entry = totals.get(row.version) ?? { bad: 0, all: 0 };
    entry.all += row.exits;
    if (LEGACY_BAD_EXITS.includes(row.exit_class)) entry.bad += row.exits;
    totals.set(row.version, entry);
  }
  const eligible = [...totals]
    .filter(([version, entry]) => !incomplete.has(version) && entry.all >= RELEASE_MIN_SAMPLE)
    .sort((a, b) => compareVersions(b[0], a[0]));
  if (eligible.length < 2) return { status: "insufficient_data", newest: eligible[0]?.[0] ?? null, previous: null, measure: null };
  const [[newest, a], [previous, b]] = eligible;
  const side = (entry: { bad: number; all: number }) => ({ events: Math.round(entry.bad), total: Math.round(entry.all), rate: entry.all > 0 ? entry.bad / entry.all : null });
  const left = side(a);
  const right = side(b);
  return {
    status: "compared",
    newest,
    previous,
    measure: { id: "legacy_bad_exit", label: "Terminal sessions ending in an error or a panic", metric: "legacy_release_signal", newest: left, previous: right, ...judge(left.events, left.total, right.events, right.total) },
  };
}

type Counters = Record<string, number>;

const MEASURES: { id: string; label: string; metric: string; from: "outcome" | "health"; events: (c: Counters) => number; total: (c: Counters) => number }[] = [
  { id: "turn_failure", label: "Turn failure rate", metric: "turn_failure_rate", from: "outcome", events: (c) => n(c, "turns_failed"), total: turnsCompleted },
  { id: "sessions_ended_on_failure", label: "Sessions ending on a failure", metric: "sessions_ended_on_failure", from: "outcome", events: (c) => n(c, "sessions_ended_on_failure"), total: (c) => n(c, "sessions_with_turn") },
  { id: "tool_error", label: "Tool error rate", metric: "tool_error_rate", from: "outcome", events: (c) => n(c, "tool_errors"), total: (c) => n(c, "tool_calls") },
  { id: "ttft_slow", label: "First output after 10 s or more", metric: "ttft", from: "outcome", events: (c) => n(c, "ttft_gte_10s"), total: ttftTotal },
  { id: "flush_failure", label: "Client upload failure rate", metric: "flush_failure_rate", from: "health", events: (c) => n(c, "flush_failed"), total: (c) => n(c, "flush_ok") + n(c, "flush_failed") },
];

export function compareReleases(outcomeByVersion: ReadonlyMap<string, Counters>, healthByVersion: ReadonlyMap<string, Counters>): ReleaseComparison {
  const versions = [...outcomeByVersion]
    .filter(([version, c]) => parseVersion(version) !== null && reportsOf(c) >= MIN_CELL_REPORTS)
    .map(([version, c]) => ({ version, turns: turnsCompleted(c) }))
    .sort((a, b) => compareVersions(b.version, a.version));
  const eligible = versions.filter((item) => !parseVersion(item.version)?.pre && item.turns >= RELEASE_MIN_TURNS);
  if (eligible.length < 2) {
    return {
      status: "insufficient_data",
      reason: eligible.length === 0 ? `No released version has ${RELEASE_MIN_TURNS} completed turns in the period.` : `Only ${eligible[0].version} has ${RELEASE_MIN_TURNS} completed turns in the period; nothing to compare it with.`,
      newest: eligible[0]?.version ?? null,
      previous: null,
      measures: [],
      versions,
    };
  }
  const [newest, previous] = eligible;
  const measures = MEASURES.flatMap((measure) => {
    const source = measure.from === "outcome" ? outcomeByVersion : healthByVersion;
    const a = source.get(newest.version) ?? {};
    const b = source.get(previous.version) ?? {};
    if (reportsOf(a) < MIN_CELL_REPORTS || reportsOf(b) < MIN_CELL_REPORTS) return [];
    const side = (c: Counters) => {
      const total = measure.total(c);
      return { events: measure.events(c), total, rate: total > 0 ? measure.events(c) / total : null };
    };
    const left = side(a);
    const right = side(b);
    return { id: measure.id, label: measure.label, metric: measure.metric, newest: left, previous: right, ...judge(left.events, left.total, right.events, right.total) };
  });
  return { status: "compared", reason: null, newest: newest.version, previous: previous.version, measures, versions };
}
