import { MODEL_IDS, PROVIDER_IDS } from "./catalog.generated";
import type { LocalBatch } from "./schema";
import {
  FEATURES,
  HEALTH_COUNTER_FIELDS,
  LOCAL_SCHEMA_VERSION,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OUTCOME_COUNTER_FIELDS,
  OUTCOME_OS_COUNTER_FIELDS,
  PICKER_COUNTER_FIELDS,
  SHELL_COUNTER_FIELDS,
  SHELL_OS_COUNTER_FIELDS,
} from "./schema";

export interface Increment {
  day: string;
  metric: string;
  k1: string;
  k2: string;
  k3: string;
  k4: string;
  value: number;
}

export interface D1StatementLike {
  bind(...values: unknown[]): D1StatementLike;
}

export interface D1Like {
  prepare(query: string): D1StatementLike;
  batch(statements: D1StatementLike[]): Promise<unknown>;
}

export const TALLY_METRICS = [
  "activity_gap", "activity_age", "activity_first_return", "activity_version",
  "activity_os", "activation", "activation_failed_before", "feature", "outcome",
  "outcome_os", "model", "picker", "shell", "shell_os", "feedback", "health", "ingest",
] as const;

export type TallyMetric = (typeof TALLY_METRICS)[number];

export const MAX_FIRST_RETURN_DAYS = 30;

export const REPORTS_KEY = "reports";

export const OTHER_KEY = "other";

export const TALLY_ROWS_PER_STATEMENT = 14;

export function tallySql(rows: number): string {
  if (!Number.isInteger(rows) || rows < 1 || rows > TALLY_ROWS_PER_STATEMENT) {
    throw new RangeError("a tally statement holds 1 to 14 rows");
  }
  const values = Array.from({ length: rows }, () => "(?, ?, ?, ?, ?, ?, ?)").join(", ");
  return (
    `INSERT INTO exact_daily (day, metric, k1, k2, k3, k4, value) VALUES ${values} ` +
    "ON CONFLICT(day, metric, k1, k2, k3, k4) DO UPDATE SET value = value + excluded.value"
  );
}

const VERSION_LINE_RE = /^(0|[1-9]\d?)\.(0|[1-9]\d{0,2})$/;

export function parseVersionLines(value: string | undefined): ReadonlySet<string> {
  return new Set(
    (value ?? "")
      .split(",")
      .map((line) => line.trim())
      .filter((line) => VERSION_LINE_RE.test(line)),
  );
}

export function closedProvider(provider: string): string {
  const id = provider.toLowerCase();
  return PROVIDER_IDS.has(id) ? id : OTHER_KEY;
}

export function closedModel(model: string): string {
  return MODEL_IDS.has(model) ? model : OTHER_KEY;
}

export function closedVersion(appVersion: string, versionLines: ReadonlySet<string>): string {
  const [major, minor] = appVersion.split(".");
  return versionLines.has(`${major}.${minor}`) ? reducedVersion(appVersion) : OTHER_KEY;
}

const DAY_MS = 86_400_000;

export function utcDay(now: Date): string {
  return now.toISOString().slice(0, 10);
}

export function shiftDay(day: string, daysAgo: number): string {
  return new Date(Date.parse(`${day}T00:00:00Z`) - daysAgo * DAY_MS).toISOString().slice(0, 10);
}

export function reducedVersion(appVersion: string): string {
  const cut = appVersion.indexOf("-");
  return cut === -1 ? appVersion : `${appVersion.slice(0, cut)}-pre`;
}

export function tallyIncrements(
  batch: LocalBatch,
  receiptDay: string,
  versionLines: ReadonlySet<string> = new Set(),
): Increment[] {
  const merged = new Map<string, Increment>();
  const add = (
    day: string,
    metric: TallyMetric,
    k1: string,
    k2: string,
    k3: string,
    k4: string,
    value: number,
  ): void => {
    if (value === 0) return;
    const key = JSON.stringify([day, metric, k1, k2, k3, k4]);
    const existing = merged.get(key);
    if (existing === undefined) merged.set(key, { day, metric, k1, k2, k3, k4, value });
    else existing.value += value;
  };

  const { surface, os } = batch;
  const version = closedVersion(batch.app_version, versionLines);

  for (const event of batch.events) {
    switch (event.event) {
      case "activity_day": {
        const day = shiftDay(receiptDay, event.days_ago);
        const where = event.scope === "home" ? "home" : surface;
        const { run_class: runClass, level, gap_days: gap, age_days: age } = event;
        add(day, "activity_gap", where, runClass, level, gap === null ? "new" : String(gap), 1);
        add(day, "activity_age", where, runClass, level, String(age), 1);
        if (gap !== null && gap === age && age <= MAX_FIRST_RETURN_DAYS) {
          add(day, "activity_first_return", where, runClass, level, String(age), 1);
        }
        if (event.scope === "home") {
          add(day, "activity_version", version, runClass, level, "", 1);
          add(day, "activity_os", os, runClass, level, "", 1);
        }
        break;
      }
      case "activation": {
        const day = shiftDay(receiptDay, event.days_ago);
        add(day, "activation", surface, event.run_class, event.stage, event.elapsed, 1);
        if (event.stage === "first_turn_ok") {
          add(day, "activation_failed_before", surface, event.run_class, event.stage, event.failed_before, 1);
        }
        break;
      }
      case "feature_day": {
        const day = shiftDay(receiptDay, event.days_ago);
        for (const feature of FEATURES) {
          const stage = event.features[feature];
          if (stage !== undefined) add(day, "feature", surface, event.run_class, feature, stage, 1);
        }
        break;
      }
      case "outcome_usage":
        for (const field of OUTCOME_COUNTER_FIELDS) {
          add(receiptDay, "outcome", surface, event.run_class, version, field, event.counters[field]);
        }
        for (const field of OUTCOME_OS_COUNTER_FIELDS) {
          add(receiptDay, "outcome_os", os, event.run_class, "", field, event.counters[field]);
        }
        add(receiptDay, "outcome", surface, event.run_class, version, REPORTS_KEY, 1);
        add(receiptDay, "outcome_os", os, event.run_class, "", REPORTS_KEY, 1);
        break;
      case "model_outcome": {
        const provider = closedProvider(event.provider);
        const model = closedModel(event.model);
        for (const field of MODEL_OUTCOME_COUNTER_FIELDS) {
          add(receiptDay, "model", provider, model, version, field, event.counters[field]);
        }
        add(receiptDay, "model", provider, model, version, REPORTS_KEY, 1);
        break;
      }
      case "provider_picker_usage":
        for (const field of PICKER_COUNTER_FIELDS) {
          add(receiptDay, "picker", surface, "", "", field, event.counters[field]);
        }
        add(receiptDay, "picker", surface, "", "", "batches", 1);
        break;
      case "shell_usage":
        for (const field of SHELL_COUNTER_FIELDS) {
          add(receiptDay, "shell", surface, "", version, field, event.counters[field]);
        }
        for (const field of SHELL_OS_COUNTER_FIELDS) {
          add(receiptDay, "shell_os", surface, os, "", field, event.counters[field]);
        }
        add(receiptDay, "shell", surface, "", version, REPORTS_KEY, 1);
        add(receiptDay, "shell_os", surface, os, "", REPORTS_KEY, 1);
        break;
      case "feedback_response":
        add(receiptDay, "feedback", surface, event.prompt, event.answer, event.reason ?? "none", 1);
        break;
      case "client_health":
        for (const field of HEALTH_COUNTER_FIELDS) {
          add(receiptDay, "health", surface, "", version, field, event.counters[field]);
        }
        add(receiptDay, "health", surface, "", version, REPORTS_KEY, 1);
        break;
    }
  }

  const schema = String(LOCAL_SCHEMA_VERSION);
  add(receiptDay, "ingest", schema, "", "", "batches", 1);
  add(receiptDay, "ingest", schema, "", "", "events", batch.events.length);

  return [...merged.values()];
}

export async function writeTally(db: D1Like, increments: readonly Increment[]): Promise<void> {
  if (increments.length === 0) return;
  const prepared = new Map<number, D1StatementLike>();
  const statements: D1StatementLike[] = [];
  for (let start = 0; start < increments.length; start += TALLY_ROWS_PER_STATEMENT) {
    const rows = increments.slice(start, start + TALLY_ROWS_PER_STATEMENT);
    let statement = prepared.get(rows.length);
    if (statement === undefined) {
      statement = db.prepare(tallySql(rows.length));
      prepared.set(rows.length, statement);
    }
    statements.push(
      statement.bind(
        ...rows.flatMap(({ day, metric, k1, k2, k3, k4, value }) => [day, metric, k1, k2, k3, k4, value]),
      ),
    );
  }
  await db.batch(statements);
}
