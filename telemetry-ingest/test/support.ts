import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

import { MODEL_IDS } from "../src/catalog.generated";
import type { DataPoint } from "../src/datapoint";
import type { Env } from "../src/index";
import { INGEST_PATH } from "../src/route";
import {
  FEATURES,
  LOCAL_MAX_COUNTER,
  LOCAL_MAX_EVENTS,
  MAX_DAYS_AGO,
  MAX_MODEL_OUTCOMES,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OUTCOME_COUNTER_FIELDS,
  RUN_CLASSES,
  SHELL_COUNTER_FIELDS,
} from "../src/schema";
import type { D1Like, D1StatementLike } from "../src/tally";

/** `docs/TELEMETRY.md` — the published schema, and the thing we must match. */
export const DOC = readFileSync(
  new URL("../../docs/TELEMETRY.md", import.meta.url),
  "utf8",
);

/**
 * `crates/telemetry/tests/golden/v1.json` — the client's own pinned v1 wire
 * form. Reading the real file rather than a hand-written fixture is the point:
 * the Rust suite already welds this file to the doc and to the serializer, so
 * an endpoint that accepts it byte for byte is welded to both by transitivity.
 */
export const GOLDEN_PATH = fileURLToPath(
  new URL("../../crates/telemetry/tests/golden/v1.json", import.meta.url),
);

export const GOLDEN_TEXT = readFileSync(GOLDEN_PATH, "utf8");

/** A fresh deep copy of the golden batch. */
export function goldenBatch(): Record<string, unknown> {
  return JSON.parse(GOLDEN_TEXT) as Record<string, unknown>;
}

export interface TallyRow {
  day: string;
  metric: string;
  k1: string;
  k2: string;
  k3: string;
  k4: string;
  value: number;
}

export interface FakeTally {
  db: D1Like;
  queries: string[];
  rows: TallyRow[];
  batches: number;
  statements: number;
  totals: Map<string, number>;
}

interface FakeStatement extends D1StatementLike {
  query: string;
  values: unknown[];
}

export function tallyKey(row: Omit<TallyRow, "value">): string {
  return [row.day, row.metric, row.k1, row.k2, row.k3, row.k4].join("|");
}

export function fakeTally(mode: "ok" | "fail" | "throw" = "ok"): FakeTally {
  const fake: FakeTally = {
    queries: [],
    rows: [],
    batches: 0,
    statements: 0,
    totals: new Map(),
    db: {
      prepare(query) {
        if (mode === "throw") throw new Error("D1_ERROR: no such table: exact_daily");
        fake.queries.push(query);
        const statement = (values: unknown[]): FakeStatement => ({
          query,
          values,
          bind: (...bound: unknown[]) => statement(bound),
        });
        return statement([]);
      },
      async batch(statements) {
        fake.batches += 1;
        if (mode === "fail") throw new Error("D1_ERROR: no such table: exact_daily");
        const rows: TallyRow[] = [];
        for (const statement of statements as FakeStatement[]) {
          const placeholders = statement.query.match(/\?/g)?.length ?? 0;
          if (placeholders !== statement.values.length || placeholders % 7 !== 0) {
            throw new Error("D1_ERROR: wrong number of bound parameters");
          }
          for (let offset = 0; offset < statement.values.length; offset += 7) {
            const [day, metric, k1, k2, k3, k4, value] = statement.values.slice(offset, offset + 7) as [
              string, string, string, string, string, string, number,
            ];
            rows.push({ day, metric, k1, k2, k3, k4, value });
          }
        }
        fake.statements += statements.length;
        for (const row of rows) {
          fake.rows.push(row);
          fake.totals.set(tallyKey(row), (fake.totals.get(tallyKey(row)) ?? 0) + row.value);
        }
        return [];
      },
    },
  };
  return fake;
}

export interface Harness {
  env: Env;
  written: DataPoint[];
  health: DataPoint[];
  tally: FakeTally | null;
  limited: string[];
  ingestLimited: string[];
}

/** An `Env` whose bindings record instead of calling Cloudflare. */
export function harness(
  options: {
    rateLimit?: boolean;
    ingestRateLimit?: boolean | number;
    tally?: "ok" | "fail" | "throw";
    health?: boolean | "throw";
    telemetry?: "throw";
    versionLines?: string;
  } = {},
): Harness {
  const written: DataPoint[] = [];
  const health: DataPoint[] = [];
  const limited: string[] = [];
  const ingestLimited: string[] = [];
  const tally = options.tally === undefined ? null : fakeTally(options.tally);
  const env: Env = {
    TELEMETRY: {
      writeDataPoint(point) {
        if (options.telemetry === "throw") throw new Error("dataset unavailable");
        written.push({
          indexes: point.indexes ?? [],
          blobs: point.blobs ?? [],
          doubles: point.doubles ?? [],
        });
      },
    },
  };
  if (tally !== null) env.TALLY = tally.db;
  if (options.versionLines !== undefined) env.LOCAL_VERSION_LINES = options.versionLines;
  if (options.health === "throw") {
    env.HEALTH = {
      writeDataPoint() {
        throw new Error("health sink unavailable");
      },
    };
  } else if (options.health === true) {
    env.HEALTH = {
      writeDataPoint(point) {
        health.push({
          indexes: point.indexes ?? [],
          blobs: point.blobs ?? [],
          doubles: point.doubles ?? [],
        });
      },
    };
  }
  if (options.rateLimit !== undefined) {
    env.RATE_LIMITER = {
      async limit({ key }) {
        limited.push(key);
        return { success: options.rateLimit === true };
      },
    };
  }
  if (options.ingestRateLimit !== undefined) {
    const ingestRateLimit = options.ingestRateLimit;
    const counts = new Map<string, number>();
    env.INGEST_RATE_LIMITER = {
      async limit({ key }) {
        ingestLimited.push(key);
        if (typeof ingestRateLimit === "boolean") {
          return { success: ingestRateLimit };
        }
        const next = (counts.get(key) ?? 0) + 1;
        counts.set(key, next);
        return { success: next <= ingestRateLimit };
      },
    };
  }
  return { env, written, health, tally, limited, ingestLimited };
}

const ORIGIN = "https://telemetry.invalid";

/** A POST shaped the way `crates/telemetry/src/client.rs` shapes it. */
export function post(
  body: BodyInit,
  init: { path?: string; contentType?: string | null } = {},
): Request {
  const headers = new Headers();
  if (init.contentType !== null) {
    headers.set("content-type", init.contentType ?? "application/json");
  }
  return new Request(`${ORIGIN}${init.path ?? INGEST_PATH}`, {
    method: "POST",
    headers,
    body,
  });
}

/** A POST of a JSON value. */
export function postJson(value: unknown): Request {
  return post(JSON.stringify(value));
}

export const LOCAL_VERSION_LINES = "0.10,0.11";

const filled = (fields: readonly string[], value: number): Record<string, number> =>
  Object.fromEntries(fields.map((field) => [field, value]));

export function worstCaseBatch(): Record<string, unknown> {
  const models = [...MODEL_IDS].slice(0, MAX_MODEL_OUTCOMES);
  const featureDays = RUN_CLASSES.flatMap((run_class) =>
    Array.from({ length: MAX_DAYS_AGO + 1 }, (_, days_ago) => ({ run_class, days_ago })),
  ).slice(0, LOCAL_MAX_EVENTS - 2 - MAX_MODEL_OUTCOMES);
  return {
    schema_version: 7,
    notice_version: 9,
    sent_at: "2026-12-20T12:00:00Z",
    install_id: "9c1d2e3f-4a5b-4c6d-8e7f-0a1b2c3d4e5f",
    app_version: "0.10.5",
    git_sha: null,
    surface: "desktop",
    os: "macos",
    arch: "other",
    libc: "none",
    tty: false,
    events: [
      { event: "outcome_usage", run_class: "interactive", counters: filled(OUTCOME_COUNTER_FIELDS, LOCAL_MAX_COUNTER) },
      { event: "shell_usage", counters: filled(SHELL_COUNTER_FIELDS, LOCAL_MAX_COUNTER) },
      ...models.map((model) => ({
        event: "model_outcome",
        provider: "anthropic",
        model,
        counters: filled(MODEL_OUTCOME_COUNTER_FIELDS, LOCAL_MAX_COUNTER),
      })),
      ...featureDays.map(({ run_class, days_ago }) => ({
        event: "feature_day",
        run_class,
        days_ago,
        features: Object.fromEntries(FEATURES.map((feature) => [feature, "repeat"])),
      })),
    ],
  };
}

export function localHarness(options: Parameters<typeof harness>[0] = {}): Harness {
  return harness({ tally: "ok", ingestRateLimit: true, versionLines: LOCAL_VERSION_LINES, ...options });
}
