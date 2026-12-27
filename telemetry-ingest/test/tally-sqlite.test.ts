import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import { describe, expect, it } from "vitest";
import {
  FEATURES,
  HEALTH_COUNTER_FIELDS,
  LOCAL_MAX_COUNTER,
  LOCAL_MAX_EVENTS,
  MAX_MODEL_OUTCOMES,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OUTCOME_COUNTER_FIELDS,
  OUTCOME_OS_COUNTER_FIELDS,
  PICKER_COUNTER_FIELDS,
  SHELL_COUNTER_FIELDS,
  SHELL_OS_COUNTER_FIELDS,
  validateBatch,
  type LocalBatch,
} from "../src/schema";
import {
  TALLY_ROWS_PER_STATEMENT,
  parseVersionLines,
  tallyIncrements,
  writeTally,
  type D1Like,
  type D1StatementLike,
  type Increment,
} from "../src/tally";
import { LOCAL_VERSION_LINES, worstCaseBatch } from "./support";

const DAY = "2026-12-20";
const LINES = parseVersionLines(LOCAL_VERSION_LINES);
const DDL = readFileSync(new URL("../../telemetry-stats/migrations/0002_exact_daily.sql", import.meta.url), "utf8");
const golden = (): LocalBatch =>
  JSON.parse(readFileSync(new URL("./golden/local-aggregates-v7.json", import.meta.url), "utf8"));

interface SqliteStatement extends D1StatementLike {
  query: string;
  values: unknown[];
}

function sqliteTally(failAt = -1) {
  const sqlite = new DatabaseSync(":memory:");
  sqlite.exec(DDL);
  const state = { batches: 0, statements: 0, prepared: [] as string[] };
  const db: D1Like = {
    prepare(query) {
      state.prepared.push(query);
      const statement = (values: unknown[]): SqliteStatement => ({
        query,
        values,
        bind: (...bound: unknown[]) => statement(bound),
      });
      return statement([]);
    },
    async batch(statements) {
      state.batches += 1;
      sqlite.exec("BEGIN");
      try {
        for (const [index, statement] of (statements as SqliteStatement[]).entries()) {
          if (index === failAt) throw new Error("D1_ERROR: injected failure");
          sqlite.prepare(statement.query).run(...(statement.values as Array<string | number>));
          state.statements += 1;
        }
        sqlite.exec("COMMIT");
      } catch (error) {
        sqlite.exec("ROLLBACK");
        throw error;
      }
      return [];
    },
  };
  const rows = (): Increment[] =>
    sqlite.prepare("SELECT day, metric, k1, k2, k3, k4, value FROM exact_daily").all() as unknown as Increment[];
  const typesOfValue = (): string[] =>
    (sqlite.prepare("SELECT DISTINCT typeof(value) AS kind FROM exact_daily").all() as Array<{ kind: string }>).map((row) => row.kind);
  return { db, state, rows, typesOfValue };
}

const byKey = (rows: Increment[]): Map<string, number> =>
  new Map(rows.map((row) => [[row.day, row.metric, row.k1, row.k2, row.k3, row.k4].join("|"), Number(row.value)]));

describe("the tally statement against SQLite and the stats migration", () => {
  it("stores the golden batch exactly and adds a second copy on top", async () => {
    const increments = tallyIncrements(golden(), DAY, LINES);
    const store = sqliteTally();
    await writeTally(store.db, increments);
    expect(store.state.batches).toBe(1);
    expect(store.state.statements).toBe(Math.ceil(increments.length / TALLY_ROWS_PER_STATEMENT));
    expect(byKey(store.rows())).toEqual(byKey(increments));
    expect(store.typesOfValue()).toEqual(["integer"]);

    await writeTally(store.db, increments);
    expect(store.rows()).toHaveLength(increments.length);
    expect(byKey(store.rows())).toEqual(byKey(increments.map((increment) => ({ ...increment, value: increment.value * 2 }))));
  });

  it("stores the worst-case batch in the stated number of rows and statements", async () => {
    const batch = worstCaseBatch() as unknown as LocalBatch;
    const result = validateBatch(batch);
    expect(result.ok ? "accepted" : result.reason).toBe("accepted");
    expect(batch.events).toHaveLength(LOCAL_MAX_EVENTS);

    const perEvent: Record<string, number> = {
      outcome_usage: OUTCOME_COUNTER_FIELDS.length + 1 + OUTCOME_OS_COUNTER_FIELDS.length + 1,
      shell_usage: SHELL_COUNTER_FIELDS.length + 1 + SHELL_OS_COUNTER_FIELDS.length + 1,
      model_outcome: MODEL_OUTCOME_COUNTER_FIELDS.length + 1,
      feature_day: FEATURES.length,
      client_health: HEALTH_COUNTER_FIELDS.length + 1,
      activity_day: 5,
      provider_picker_usage: PICKER_COUNTER_FIELDS.length + 1,
      activation: 2,
      feedback_response: 1,
    };
    expect(perEvent).toEqual({
      outcome_usage: 48, shell_usage: 44, model_outcome: 13, feature_day: 13, client_health: 8,
      activity_day: 5, provider_picker_usage: 3, activation: 2, feedback_response: 1,
    });
    const slots = [
      perEvent.outcome_usage, perEvent.shell_usage, perEvent.client_health, perEvent.provider_picker_usage,
      ...Array.from({ length: MAX_MODEL_OUTCOMES }, () => perEvent.model_outcome),
      ...Array.from({ length: LOCAL_MAX_EVENTS }, () => perEvent.feature_day),
    ].sort((a, b) => b - a).slice(0, LOCAL_MAX_EVENTS);
    const worstRows = 2 + slots.reduce((sum, rows) => sum + rows, 0);
    expect(worstRows).toBe(484);

    const increments = tallyIncrements(batch, DAY, LINES);
    expect(increments).toHaveLength(worstRows);
    expect(Math.max(...increments.map((increment) => increment.value))).toBe(LOCAL_MAX_COUNTER);

    const store = sqliteTally();
    await writeTally(store.db, increments);
    expect(store.state.batches).toBe(1);
    expect(store.state.statements).toBe(35);
    expect(new Set(store.state.prepared).size).toBe(2);
    expect(store.rows()).toHaveLength(484);
    expect(byKey(store.rows())).toEqual(byKey(increments));

    for (let pass = 0; pass < 2; pass += 1) await writeTally(store.db, increments);
    expect(store.rows()).toHaveLength(484);
    expect(Math.max(...store.rows().map((row) => Number(row.value)))).toBe(3 * LOCAL_MAX_COUNTER);
    expect(store.typesOfValue()).toEqual(["integer"]);
  });

  it("stores nothing when one statement of the batch fails", async () => {
    const increments = tallyIncrements(worstCaseBatch() as unknown as LocalBatch, DAY, LINES);
    const store = sqliteTally(20);
    await expect(writeTally(store.db, increments)).rejects.toThrow("injected failure");
    expect(store.rows()).toHaveLength(0);
  });
});
