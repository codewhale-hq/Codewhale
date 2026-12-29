import { MIN_CELL_REPORTS, cell, visibleOrder } from "./metrics/suppress";
import type { Cell } from "./metrics/types";
import { DAY, safeDay, safeKey, safeValue, utcDay, weighted, weightedCount, windowClause } from "./queries";
import type { Row } from "./queries";
import { HEALTH_DATASET, ROW_LIMIT, tableName } from "./sql";
import type { SqlRunner, StatRow } from "./types";

type Source = SqlRunner["source"];

const DAY_MS = 86_400_000;
const BATCH = 4;
export const AE_RETENTION_DAYS = 89;

const TERMINAL = "blob2 = 'tui' AND blob8 = 'true' AND blob11 IN ('interactive', 'resume', 'fork')";

export const LEGACY_CLASSES = {
  all: "",
  interactive_terminal: TERMINAL,
  desktop: "blob2 = 'desktop'",
  interactive_reach: `((${TERMINAL}) OR blob2 = 'desktop')`,
  automation: "blob2 = 'exec'",
  service: "blob2 IN ('serve', 'mcp-server')",
  ci: "blob11 = 'ci'",
  unstamped: "blob7 = ''",
} as const;

export type LegacyClass = keyof typeof LEGACY_CLASSES;

export const RESTART_LOOP = "blob1 = 'session_end' AND blob2 = 'serve' AND blob12 = 'lt_1m' AND blob13 = 'error'";

const EXIT_CLASS = /^[a-z][a-z_]{0,19}$/;
const INGEST_OUTCOMES = new Set(["accepted", "rejected", "rate_limited", "tally_failed"]);
const REJECT_CLASS = /^[a-z][a-z0-9_]{0,39}$/;

export interface LegacyPlan<T> {
  id: string;
  sql: string;
  parse(rows: Row[]): T;
}

function and(clause: string): string {
  return clause === "" ? "" : ` AND ${clause}`;
}

function all(day: string, metric: string, value: unknown): StatRow {
  return { day, metric, dim: "all", key: "all", value: safeValue(value) };
}

function schemaKey(value: unknown): string {
  const key = String(value ?? "").trim();
  return /^[1-9]$/.test(key) ? key : "other";
}

function token(value: unknown, pattern: RegExp): string {
  const key = String(value ?? "").trim();
  if (key === "") return "unknown";
  return pattern.test(key) ? key : "other";
}

export function legacyDailyPlans(source: Source, from: Date, to: Date): LegacyPlan<StatRow[]>[] {
  const table = tableName(source);
  const w = windowClause(source, from, to);
  const plans: LegacyPlan<StatRow[]>[] = (Object.keys(LEGACY_CLASSES) as LegacyClass[]).map((name) => ({
    id: `daily_${name}`,
    sql: `SELECT ${DAY} AS day, count(DISTINCT index1) AS ids, ${weightedCount(source)} AS starts FROM ${table} WHERE ${w} AND blob1 = 'session_start'${and(LEGACY_CLASSES[name])} GROUP BY day LIMIT ${ROW_LIMIT}`,
    parse: (rows) =>
      rows.flatMap((row) => {
        const day = safeDay(row.day);
        return [all(day, `legacy_${name}_ids`, row.ids), all(day, `legacy_${name}_starts`, row.starts)];
      }),
  }));
  plans.push({
    id: "daily_restart_loop",
    sql: `SELECT ${DAY} AS day, count(DISTINCT index1) AS ids, ${weightedCount(source)} AS exits FROM ${table} WHERE ${w} AND ${RESTART_LOOP} GROUP BY day LIMIT ${ROW_LIMIT}`,
    parse: (rows) =>
      rows.flatMap((row) => {
        const day = safeDay(row.day);
        return [all(day, "legacy_restart_loop_ids", row.ids), all(day, "legacy_restart_loop_exits", row.exits)];
      }),
  });
  plans.push({
    id: "daily_schema_mix",
    sql: `SELECT ${DAY} AS day, blob19 AS schema, ${weightedCount(source)} AS starts FROM ${table} WHERE ${w} AND blob1 = 'session_start' GROUP BY day, schema LIMIT ${ROW_LIMIT}`,
    parse: (rows) => {
      const merged = new Map<string, StatRow>();
      for (const row of rows) {
        const item = all(safeDay(row.day), `legacy_schema_${schemaKey(row.schema)}_starts`, row.starts);
        const id = `${item.day}|${item.metric}`;
        const existing = merged.get(id);
        if (existing) existing.value += item.value;
        else merged.set(id, item);
      }
      return [...merged.values()];
    },
  });
  if (source === "rest") {
    plans.push({
      id: "daily_sampling",
      sql: `SELECT ${DAY} AS day, count() AS stored, sum(_sample_interval) AS estimated, countIf(_sample_interval > 1) AS weighted_rows FROM ${table} WHERE ${w} GROUP BY day LIMIT ${ROW_LIMIT}`,
      parse: (rows) =>
        rows.flatMap((row) => {
          const day = safeDay(row.day);
          return [
            all(day, "sampling_stored_rows", row.stored),
            all(day, "sampling_estimated_rows", row.estimated),
            all(day, "sampling_weighted_rows", row.weighted_rows),
          ];
        }),
    });
  }
  return plans;
}

export interface LegacyModelStats {
  turns_ok: number;
  turns_failed: number;
  turns: number;
  failure_rate: number | null;
}

export interface LegacyModel {
  provider: string;
  model: string;
  stats: Cell<LegacyModelStats>;
}

export interface LegacyToolStats {
  calls: number;
  errors: number;
  error_rate: number | null;
}

export interface LegacyTool {
  tool: string;
  stats: Cell<LegacyToolStats>;
}

export interface LegacyVersion {
  version: string;
  ids: Cell<number>;
  starts: Cell<number>;
}

export interface LegacyFirstSeen {
  version: string;
  first_seen: string;
}

export interface LegacyExit {
  version: string;
  exit_class: string;
  exits: Cell<number>;
}

export interface IngestHealthRow {
  outcome: string;
  schema: string;
  reject_class: string;
  batches: number;
}

function merge<T extends { reports: number }>(map: Map<string, T>, key: string, next: T, add: (into: T, from: T) => void): void {
  const existing = map.get(key);
  if (!existing) {
    map.set(key, next);
    return;
  }
  add(existing, next);
  existing.reports = Math.max(existing.reports, next.reports);
}

export function legacyModelPlan(source: Source, from: Date, to: Date): LegacyPlan<LegacyModel[]> {
  return {
    id: "models",
    sql: `SELECT blob15 AS provider, blob16 AS model, ${weighted(source, "double1")} AS turns_ok, ${weighted(source, "double2")} AS turns_failed, count(DISTINCT index1) AS reports FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'model_usage' GROUP BY provider, model LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const merged = new Map<string, { provider: string; model: string; ok: number; failed: number; reports: number }>();
      for (const row of rows) {
        const provider = safeKey(row.provider, "provider");
        const model = safeKey(row.model, "model");
        merge(merged, `${provider}/${model}`, { provider, model, ok: safeValue(row.turns_ok), failed: safeValue(row.turns_failed), reports: safeValue(row.reports) }, (into, next) => {
          into.ok += next.ok;
          into.failed += next.failed;
        });
      }
      return [...merged.values()]
        .sort((a, b) => visibleOrder(b.reports, b.ok + b.failed) - visibleOrder(a.reports, a.ok + a.failed) || a.provider.localeCompare(b.provider) || a.model.localeCompare(b.model))
        .map((item) => {
          const turns = item.ok + item.failed;
          return {
            provider: item.provider,
            model: item.model,
            stats: item.reports < MIN_CELL_REPORTS ? { suppressed: true as const } : { turns_ok: item.ok, turns_failed: item.failed, turns, failure_rate: turns > 0 ? item.failed / turns : null },
          };
        });
    },
  };
}

export function legacyToolPlan(source: Source, from: Date, to: Date): LegacyPlan<LegacyTool[]> {
  return {
    id: "tools",
    sql: `SELECT blob16 AS tool, ${weighted(source, "double1")} AS calls, ${weighted(source, "double2")} AS errors, count(DISTINCT index1) AS reports FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'tool_usage' GROUP BY tool LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const merged = new Map<string, { tool: string; calls: number; errors: number; reports: number }>();
      for (const row of rows) {
        const tool = safeKey(row.tool, "tool");
        merge(merged, tool, { tool, calls: safeValue(row.calls), errors: safeValue(row.errors), reports: safeValue(row.reports) }, (into, next) => {
          into.calls += next.calls;
          into.errors += next.errors;
        });
      }
      return [...merged.values()]
        .sort((a, b) => visibleOrder(b.reports, b.calls) - visibleOrder(a.reports, a.calls) || a.tool.localeCompare(b.tool))
        .map((item) => ({
          tool: item.tool,
          stats: item.reports < MIN_CELL_REPORTS ? { suppressed: true as const } : { calls: item.calls, errors: item.errors, error_rate: item.calls > 0 ? item.errors / item.calls : null },
        }));
    },
  };
}

export function legacyVersionPlan(source: Source, from: Date, to: Date): LegacyPlan<LegacyVersion[]> {
  return {
    id: "versions",
    sql: `SELECT blob6 AS version, count(DISTINCT index1) AS reports, ${weightedCount(source)} AS starts FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'session_start' AND ${TERMINAL} AND blob7 != '' GROUP BY version LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const merged = new Map<string, { version: string; starts: number; reports: number }>();
      for (const row of rows) {
        const version = safeKey(row.version, "version");
        merge(merged, version, { version, starts: safeValue(row.starts), reports: safeValue(row.reports) }, (into, next) => {
          into.starts += next.starts;
        });
      }
      return [...merged.values()]
        .sort((a, b) => visibleOrder(b.reports, b.starts) - visibleOrder(a.reports, a.starts) || a.version.localeCompare(b.version))
        .map((item) => (item.reports < MIN_CELL_REPORTS ? { version: item.version, ids: { suppressed: true as const }, starts: { suppressed: true as const } } : { version: item.version, ids: item.reports, starts: item.starts }));
    },
  };
}

export function legacyFirstSeenPlan(source: Source, from: Date, to: Date): LegacyPlan<LegacyFirstSeen[]> {
  return {
    id: "version_first_seen",
    sql: `SELECT blob6 AS version, count(DISTINCT index1) AS reports, min(timestamp) AS first_seen FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'session_start' AND ${TERMINAL} AND blob7 != '' GROUP BY version LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const out = new Map<string, string>();
      for (const row of rows) {
        const version = safeKey(row.version, "version");
        if (version === "other" || version === "unknown" || safeValue(row.reports) < MIN_CELL_REPORTS || row.first_seen === null || row.first_seen === undefined) continue;
        const first = safeDay(row.first_seen);
        const existing = out.get(version);
        if (existing === undefined || first < existing) out.set(version, first);
      }
      return [...out].map(([version, first_seen]) => ({ version, first_seen })).sort((a, b) => a.first_seen.localeCompare(b.first_seen) || a.version.localeCompare(b.version));
    },
  };
}

export function legacyExitPlan(source: Source, from: Date, to: Date): LegacyPlan<LegacyExit[]> {
  return {
    id: "exits",
    sql: `SELECT blob6 AS version, blob13 AS exit_class, count(DISTINCT index1) AS reports, ${weightedCount(source)} AS exits FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'session_end' AND blob2 = 'tui' GROUP BY version, exit_class LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const merged = new Map<string, { version: string; exit_class: string; reports: number; exits: number }>();
      for (const row of rows) {
        const version = safeKey(row.version, "version");
        const exitClass = token(row.exit_class, EXIT_CLASS);
        merge(merged, `${version}|${exitClass}`, {
          version, exit_class: exitClass, reports: safeValue(row.reports), exits: safeValue(row.exits),
        }, (into, next) => { into.exits += next.exits; });
      }
      return [...merged.values()]
        .sort((a, b) => visibleOrder(b.reports, b.exits) - visibleOrder(a.reports, a.exits) || a.version.localeCompare(b.version) || a.exit_class.localeCompare(b.exit_class))
        .map(({ version, exit_class, reports, exits }) => ({ version, exit_class, exits: cell(reports, exits) }));
    },
  };
}

export function ingestHealthPlan(source: Source, from: Date, to: Date): LegacyPlan<IngestHealthRow[]> {
  return {
    id: "ingest_health",
    sql: `SELECT blob1 AS outcome, blob2 AS schema, blob3 AS reject_class, ${weightedCount(source)} AS batches FROM ${tableName(source, HEALTH_DATASET)} WHERE ${windowClause(source, from, to)} GROUP BY outcome, schema, reject_class LIMIT ${ROW_LIMIT}`,
    parse(rows) {
      const merged = new Map<string, IngestHealthRow>();
      for (const row of rows) {
        const outcome = INGEST_OUTCOMES.has(String(row.outcome)) ? String(row.outcome) : "other";
        const schema = schemaKey(row.schema);
        const rejectClass = String(row.reject_class ?? "") === "" ? "none" : token(row.reject_class, REJECT_CLASS);
        const id = `${outcome}|${schema}|${rejectClass}`;
        const existing = merged.get(id);
        if (existing) existing.batches += safeValue(row.batches);
        else merged.set(id, { outcome, schema, reject_class: rejectClass, batches: safeValue(row.batches) });
      }
      return [...merged.values()].sort((a, b) => b.batches - a.batches || a.outcome.localeCompare(b.outcome));
    },
  };
}

function single(rows: Row[], field: string): number {
  return rows.length === 0 ? 0 : safeValue(rows[0][field]);
}

export function distinctWindowPlan(source: Source, id: string, name: LegacyClass, from: Date, to: Date): LegacyPlan<number> {
  return {
    id,
    sql: `SELECT count(DISTINCT index1) AS ids FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'session_start'${and(LEGACY_CLASSES[name])}`,
    parse: (rows) => single(rows, "ids"),
  };
}

export function multiDayPlan(source: Source, id: string, from: Date, to: Date): LegacyPlan<number> {
  return {
    id,
    sql: `SELECT count() AS ids FROM (SELECT index1 AS grouped, count(DISTINCT ${DAY}) AS active_days FROM ${tableName(source)} WHERE ${windowClause(source, from, to)} AND blob1 = 'session_start' AND ${TERMINAL} GROUP BY grouped) WHERE active_days >= 2`,
    parse: (rows) => single(rows, "ids"),
  };
}

export const LEGACY_WINDOWS = [
  { id: "reach_7d", name: "interactive_reach", days: 7, back: 0 },
  { id: "reach_7d_previous", name: "interactive_reach", days: 7, back: 7 },
  { id: "reach_30d", name: "interactive_reach", days: 30, back: 0 },
  { id: "reach_30d_previous", name: "interactive_reach", days: 30, back: 30 },
  { id: "terminal_7d", name: "interactive_terminal", days: 7, back: 0 },
  { id: "terminal_30d", name: "interactive_terminal", days: 30, back: 0 },
  { id: "desktop_7d", name: "desktop", days: 7, back: 0 },
  { id: "desktop_30d", name: "desktop", days: 30, back: 0 },
] as const;

export const LEGACY_MULTI_DAY = [
  { id: "multi_day_7d", days: 7 },
  { id: "multi_day_30d", days: 30 },
] as const;

export type LegacyWindowId = (typeof LEGACY_WINDOWS)[number]["id"] | (typeof LEGACY_MULTI_DAY)[number]["id"];

export function legacyWindowPlans(source: Source, endExclusive: Date): LegacyPlan<number>[] {
  const end = endExclusive.getTime();
  return [
    ...LEGACY_WINDOWS.map((spec) => distinctWindowPlan(source, spec.id, spec.name, new Date(end - (spec.days + spec.back) * DAY_MS), new Date(end - spec.back * DAY_MS))),
    ...LEGACY_MULTI_DAY.map((spec) => multiDayPlan(source, spec.id, new Date(end - spec.days * DAY_MS), endExclusive)),
  ];
}

export interface LegacyData {
  source: Source | "fixture";
  daily_from: string;
  period_from: string;
  through: string;
  daily: StatRow[];
  windows: Partial<Record<LegacyWindowId, number>>;
  models: LegacyModel[] | null;
  tools: LegacyTool[] | null;
  versions: LegacyVersion[] | null;
  first_seen: LegacyFirstSeen[] | null;
  first_seen_from: string;
  exits: LegacyExit[] | null;
  ingest_health: IngestHealthRow[] | null;
  failed: string[];
}

export interface LegacyWindow {
  dailyFrom: Date;
  periodFrom: Date;
  endExclusive: Date;
}

export async function legacyDailyRows(runner: SqlRunner, from: Date, to: Date, failed?: string[]): Promise<StatRow[]> {
  const rows: StatRow[] = [];
  await runPlans(runner, legacyDailyPlans(runner.source, from, to), (_, parsed) => rows.push(...parsed), failed);
  return rows.sort((a, b) => a.day.localeCompare(b.day) || a.metric.localeCompare(b.metric));
}

async function runPlans<T>(runner: SqlRunner, plans: LegacyPlan<T>[], accept: (plan: LegacyPlan<T>, parsed: T) => void, failed?: string[]): Promise<void> {
  for (let i = 0; i < plans.length; i += BATCH) {
    await Promise.all(
      plans.slice(i, i + BATCH).map(async (plan) => {
        try {
          accept(plan, plan.parse((await runner.run(plan.sql)) as Row[]));
        } catch (error) {
          if (!failed) throw error;
          failed.push(plan.id);
        }
      }),
    );
  }
}

export async function collectLegacy(runner: SqlRunner, window: LegacyWindow): Promise<LegacyData> {
  const failed: string[] = [];
  const source = runner.source;
  const data: LegacyData = {
    source,
    daily_from: utcDay(window.dailyFrom),
    period_from: utcDay(window.periodFrom),
    through: utcDay(new Date(window.endExclusive.getTime() - DAY_MS)),
    daily: await legacyDailyRows(runner, window.dailyFrom, window.endExclusive, failed),
    windows: {},
    models: null,
    tools: null,
    versions: null,
    first_seen: null,
    first_seen_from: utcDay(window.dailyFrom),
    exits: null,
    ingest_health: null,
    failed,
  };
  await runPlans(runner, legacyWindowPlans(source, window.endExclusive), (plan, ids) => {
    data.windows[plan.id as LegacyWindowId] = ids;
  }, failed);
  await Promise.all([
    runPlans(runner, [legacyModelPlan(source, window.periodFrom, window.endExclusive)], (_, parsed) => { data.models = parsed; }, failed),
    runPlans(runner, [legacyToolPlan(source, window.periodFrom, window.endExclusive)], (_, parsed) => { data.tools = parsed; }, failed),
    runPlans(runner, [legacyVersionPlan(source, window.periodFrom, window.endExclusive)], (_, parsed) => { data.versions = parsed; }, failed),
    runPlans(runner, [legacyFirstSeenPlan(source, window.dailyFrom, window.endExclusive)], (_, parsed) => { data.first_seen = parsed; }, failed),
    runPlans(runner, [legacyExitPlan(source, window.periodFrom, window.endExclusive)], (_, parsed) => { data.exits = parsed; }, failed),
  ]);
  try {
    const plan = ingestHealthPlan(source, window.periodFrom, window.endExclusive);
    data.ingest_health = plan.parse((await runner.run(plan.sql)) as Row[]);
  } catch {
    data.ingest_health = null;
  }
  failed.sort();
  return data;
}

export function allLegacySql(source: Source, from: Date, to: Date): string[] {
  return [
    ...legacyDailyPlans(source, from, to),
    ...legacyWindowPlans(source, to),
    legacyModelPlan(source, from, to),
    legacyToolPlan(source, from, to),
    legacyVersionPlan(source, from, to),
    legacyFirstSeenPlan(source, from, to),
    legacyExitPlan(source, from, to),
    ingestHealthPlan(source, from, to),
  ].map((plan) => plan.sql);
}
