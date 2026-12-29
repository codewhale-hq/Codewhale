import { readdirSync, readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

const MIGRATIONS = new URL("../../migrations/", import.meta.url);

export function openDatabase(path = ":memory:", options = {}) {
  const database = new DatabaseSync(path, options);
  if (!options.readOnly) {
    for (const name of readdirSync(MIGRATIONS).filter((file) => file.endsWith(".sql")).sort()) {
      database.exec(readFileSync(new URL(name, MIGRATIONS), "utf8"));
    }
  }
  return database;
}

export function asD1(database, { readOnly = false } = {}) {
  const guard = (sql) => {
    if (readOnly && !/^\s*SELECT\b/i.test(sql)) throw new Error("this store is read-only");
  };
  const bound = (sql, args) => ({
    bind(...values) {
      return bound(sql, values);
    },
    async all() {
      return { results: database.prepare(sql).all(...args).map((row) => ({ ...row })) };
    },
    async first() {
      const row = database.prepare(sql).get(...args);
      return row ? { ...row } : null;
    },
    run() {
      return database.prepare(sql).run(...args);
    },
  });
  const prepare = (sql) => {
    guard(sql);
    return bound(sql, []);
  };
  return {
    prepare,
    async batch(statements) {
      database.exec("BEGIN");
      try {
        const out = statements.map((statement) => statement.run());
        database.exec("COMMIT");
        return out;
      } catch (error) {
        database.exec("ROLLBACK");
        throw error;
      }
    },
  };
}
