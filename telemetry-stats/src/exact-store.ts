import { addDays } from "./metrics/days";
import type { ExactRow } from "./metrics/types";
import type { D1Like } from "./types";

export const EXACT_ROW_LIMIT = 100_000;

type Key = "k1" | "k2" | "k3" | "k4";
const KEYS: Key[] = ["k1", "k2", "k3", "k4"];

export interface Projection {
  metrics: string[];
  from: string;
  to: string;
  where?: Partial<Record<Key, string>>;
  collapse?: Key[];
  buckets?: string[];
  newReturning?: boolean;
}

export interface ExactWindow {
  through: string;
  days: number;
  current_from: string;
  previous_from: string;
  previous_to: string;
  daily_from: string;
  activity_from: string;
}

export function exactWindow(through: string, days: number): ExactWindow {
  const currentFrom = addDays(through, 1 - days);
  const previousFrom = addDays(currentFrom, -days);
  const baseline = addDays(currentFrom, -56);
  return {
    through,
    days,
    current_from: currentFrom,
    previous_from: previousFrom,
    previous_to: addDays(currentFrom, -1),
    daily_from: baseline < previousFrom ? baseline : previousFrom,
    activity_from: addDays(through, -Math.max(2 * days + 31, 120)),
  };
}

export type ExactData = Record<keyof ReturnType<typeof projections>, ExactRow[]>;

export function projections(window: ExactWindow) {
  const to = window.through;
  const buckets = [window.previous_from, window.current_from];
  const interactive = { k2: "interactive" };
  return {
    activity: { metrics: ["activity_gap", "activity_age", "activity_first_return"], from: window.activity_from, to, where: { k2: "interactive", k3: "engaged" } },
    launch: { metrics: ["activity_gap"], from: window.daily_from, to, where: { k1: "home", k2: "interactive", k3: "launch" }, newReturning: true },
    classes: { metrics: ["activity_gap"], from: window.previous_from, to, where: { k1: "home" }, collapse: ["k4"] },
    activation: { metrics: ["activation", "activation_failed_before"], from: window.previous_from, to },
    feature: { metrics: ["feature"], from: window.daily_from, to, where: interactive, collapse: ["k1"] },
    outcomeDaily: { metrics: ["outcome"], from: window.daily_from, to, where: interactive, collapse: ["k1", "k3"] },
    outcomeVersion: { metrics: ["outcome"], from: window.previous_from, to, where: interactive, collapse: ["k1"], buckets },
    outcomeSurface: { metrics: ["outcome"], from: window.previous_from, to, where: interactive, collapse: ["k3"], buckets },
    outcomeClass: { metrics: ["outcome"], from: window.previous_from, to, collapse: ["k1", "k3"], buckets },
    model: { metrics: ["model"], from: window.previous_from, to, buckets },
    shellDaily: { metrics: ["shell"], from: window.daily_from, to, collapse: ["k3"] },
    feedback: { metrics: ["feedback"], from: window.previous_from, to, collapse: ["k1"], buckets },
    picker: { metrics: ["picker"], from: window.previous_from, to },
    healthDaily: { metrics: ["health"], from: window.daily_from, to, collapse: ["k1", "k3"] },
    healthVersion: { metrics: ["health"], from: window.previous_from, to, collapse: ["k1"], buckets },
    ingest: { metrics: ["ingest"], from: window.daily_from, to },
    versions: { metrics: ["activity_version"], from: window.daily_from, to, where: { k2: "interactive", k3: "engaged" } },
    os: { metrics: ["activity_os"], from: window.previous_from, to, where: { k2: "interactive", k3: "engaged" }, buckets },
  } satisfies Record<string, Projection>;
}

export function projectionSql(projection: Projection): { sql: string; params: string[] } {
  const params: string[] = [];
  const buckets = [...(projection.buckets ?? [])].sort().reverse();
  let day = "day";
  if (buckets.length > 0) {
    const [oldest] = buckets.slice(-1);
    const cases = buckets.slice(0, -1).map((boundary) => {
      params.push(boundary, boundary);
      return "WHEN day >= ? THEN ?";
    });
    params.push(oldest);
    day = cases.length > 0 ? `CASE ${cases.join(" ")} ELSE ? END` : "?";
  }
  const collapse = new Set(projection.collapse ?? []);
  const columns = KEYS.map((key) => {
    if (collapse.has(key)) return `'' AS ${key}`;
    if (key === "k4" && projection.newReturning) return "CASE WHEN k4 = 'new' THEN 'new' ELSE 'returning' END AS k4";
    return key;
  });
  const where = ["day >= ?", "day <= ?", `metric IN (${projection.metrics.map(() => "?").join(", ")})`];
  params.push(projection.from, projection.to, ...projection.metrics);
  for (const key of KEYS) {
    const value = projection.where?.[key];
    if (value === undefined) continue;
    where.push(`${key} = ?`);
    params.push(value);
  }
  return {
    sql: `SELECT ${day} AS day, metric, ${columns.join(", ")}, SUM(value) AS value FROM exact_daily WHERE ${where.join(" AND ")} GROUP BY 1, 2, 3, 4, 5, 6 LIMIT ${EXACT_ROW_LIMIT + 1}`,
    params,
  };
}

export function projectRows(rows: readonly ExactRow[], projection: Projection): ExactRow[] {
  const buckets = [...(projection.buckets ?? [])].sort().reverse();
  const collapse = new Set(projection.collapse ?? []);
  const metrics = new Set(projection.metrics);
  const out = new Map<string, ExactRow>();
  for (const row of rows) {
    if (row.day < projection.from || row.day > projection.to || !metrics.has(row.metric)) continue;
    if (KEYS.some((key) => projection.where?.[key] !== undefined && row[key] !== projection.where[key])) continue;
    const projected: ExactRow = { ...row };
    if (buckets.length > 0) projected.day = buckets.find((boundary) => row.day >= boundary) ?? buckets[buckets.length - 1];
    for (const key of collapse) projected[key] = "";
    if (projection.newReturning) projected.k4 = row.k4 === "new" ? "new" : "returning";
    const id = [projected.day, projected.metric, projected.k1, projected.k2, projected.k3, projected.k4].join("\u0000");
    const existing = out.get(id);
    if (existing) existing.value += projected.value;
    else out.set(id, projected);
  }
  return [...out.values()];
}

export function projectExactData(rows: readonly ExactRow[], window: ExactWindow): ExactData {
  const specs = projections(window);
  return Object.fromEntries(Object.entries(specs).map(([name, projection]) => [name, projectRows(rows, projection)])) as ExactData;
}

function toRow(raw: Record<string, unknown>): ExactRow {
  const value = Number(raw.value);
  if (!Number.isFinite(value) || value < 0) throw new Error("invalid total in exact store");
  return { day: String(raw.day), metric: String(raw.metric), k1: String(raw.k1 ?? ""), k2: String(raw.k2 ?? ""), k3: String(raw.k3 ?? ""), k4: String(raw.k4 ?? ""), value };
}

export async function loadExactData(db: D1Like, window: ExactWindow): Promise<ExactData> {
  const specs = projections(window);
  const entries = await Promise.all(
    Object.entries(specs).map(async ([name, projection]) => {
      const { sql, params } = projectionSql(projection);
      const result = await db.prepare(sql).bind(...params).all<Record<string, unknown>>();
      const rows = result.results ?? [];
      if (rows.length > EXACT_ROW_LIMIT) throw new Error(`exact store returned too many rows for ${name}`);
      return [name, rows.map(toRow)] as const;
    }),
  );
  return Object.fromEntries(entries) as ExactData;
}

export interface StoreSize {
  rows: number;
  recent_rows: number;
  recent_from: string;
}

export async function loadStoreSize(db: D1Like, recentFrom: string): Promise<StoreSize> {
  const all = await db.prepare("SELECT COUNT(*) AS rows FROM exact_daily").first<Record<string, unknown>>();
  const recent = await db.prepare("SELECT COUNT(*) AS rows FROM exact_daily WHERE day >= ?").bind(recentFrom).first<Record<string, unknown>>();
  const rows = Number(all?.rows);
  const recentRows = Number(recent?.rows);
  if (!Number.isFinite(rows) || !Number.isFinite(recentRows) || rows < 0 || recentRows < 0) throw new Error("invalid row count in exact store");
  return { rows, recent_rows: recentRows, recent_from: recentFrom };
}

export interface Annotation {
  day: string;
  kind: "release" | "incident" | "note";
  label: string;
  derived: boolean;
}

const KINDS = new Set(["release", "incident", "note"]);

export async function loadAnnotations(db: D1Like, from: string, to: string): Promise<Annotation[]> {
  const result = await db.prepare("SELECT day, kind, label FROM annotations WHERE day >= ? AND day <= ? ORDER BY day, kind, label LIMIT 500").bind(from, to).all<Record<string, unknown>>();
  const out: Annotation[] = [];
  for (const row of result.results ?? []) {
    const day = String(row.day);
    const kind = String(row.kind);
    if (!/^\d{4}-\d\d-\d\d$/.test(day) || !KINDS.has(kind)) continue;
    out.push({ day, kind: kind as Annotation["kind"], label: String(row.label).slice(0, 80), derived: false });
  }
  return out;
}
