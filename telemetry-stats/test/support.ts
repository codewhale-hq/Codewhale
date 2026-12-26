import type { D1Like, D1Statement, SqlRunner } from "../src/types";

export const INSTALL_A = "3f2b1c4e-5a6d-4e7f-8a9b-0c1d2e3f4a5b";
export const INSTALL_B = "9a8b7c6d-5e4f-4a3b-9c2d-1e0f9a8b7c6d";

export function fakeRunner(respond: (sql: string) => unknown[], source: SqlRunner["source"] = "binding") {
  const seen: string[] = [];
  const runner: SqlRunner = {
    source,
    async run(sql) {
      seen.push(sql);
      return respond(sql);
    },
  };
  return { runner, seen };
}

export function answer(sql: string): unknown[] {
  if (sql.includes("AS stored")) return [{ day: "2026-11-10", stored: "900", estimated: "1000", weighted_rows: "120" }];
  if (sql.includes("AS exits")) return sql.includes("blob6 AS version") ? [{ version: "0.10.3", exit_class: "error", exits: "21", reports: "20" }] : [{ day: "2026-11-10", ids: "2", exits: "40" }];
  if (sql.includes("blob19 AS schema")) return [{ day: "2026-11-10", schema: "3", starts: "6" }, { day: "2026-11-10", schema: "4", starts: "4" }];
  if (sql.includes("AS ids, ") && sql.includes("AS starts")) return [{ day: "2026-11-10", ids: "3", starts: "9", index1: INSTALL_A }, { day: "2026-11-11", ids: "4", starts: "11" }];
  if (sql.includes("AS ids FROM")) return [{ ids: "17", index1: INSTALL_A }];
  if (sql.includes("AS reports")) {
    if (sql.includes("blob15 AS provider")) return [{ provider: "deepseek", model: "deepseek-v4-pro", turns_ok: "90", turns_failed: "10", reports: "25" }, { provider: "deepseek", model: "private-tuned-model-7f3a", turns_ok: "5", turns_failed: "1", reports: "2" }];
    if (sql.includes("blob16 AS tool")) return [{ tool: "bash", calls: "700", errors: "30", reports: "40" }, { tool: "rare_tool", calls: "3", errors: "3", reports: "1" }];
    if (sql.includes("AS first_seen")) return [{ version: "0.10.3", reports: "30", first_seen: "2026-11-10 09:00:00" }, { version: "0.10.4", reports: "3", first_seen: "2026-11-11 09:00:00" }];
    return [{ version: "0.10.3", reports: "30", starts: "200" }, { version: "0.10.4", reports: "3", starts: "5" }];
  }
  if (sql.includes("codewhale_telemetry_health")) return [{ outcome: "accepted", schema: "7", reject_class: "", batches: "95" }, { outcome: "rejected", schema: "7", reject_class: "unknown_key", batches: "5" }];
  if (sql.includes("blob1 = 'session_start'")) {
    const key = sql.includes("blob6 AS key") ? "0.10.3" : sql.includes("blob2 AS key") ? "tui" : sql.includes("blob3 AS key") ? "macos" : "all";
    return [
      { day: "2026-11-10", key, installs: key === "all" ? "4" : "24", sessions: key === "all" ? "10" : "30", index1: INSTALL_A, install_id: INSTALL_A },
      { day: "2026-11-11", key, installs: key === "all" ? "5" : "25", sessions: "32" },
    ];
  }
  if (sql.includes("blob1 = 'session_end'")) return [{ day: "2026-11-10", surface: "tui", reporters: "25", turns: "30", tool_calls: "90" }, { day: "2026-11-10", surface: "exec", reporters: "1", turns: "5", tool_calls: "1" }];
  if (sql.includes("blob1 = 'tool_usage'")) return [{ day: "2026-11-10", tool: "bash", reporters: "20", calls: "70", errors: "3" }];
  if (sql.includes("blob1 = 'model_usage' AND double1")) return [{ day: "2026-11-10", installs: "2" }];
  if (sql.includes("blob1 = 'model_usage'")) return [{ day: "2026-11-10", provider: "deepseek", reporters: "25", model: "other", turns_ok: "8", turns_failed: "1", input_tokens: "1000", output_tokens: "200" }, { day: "2026-11-10", provider: "deepseek", reporters: "20", model: "deepseek-v4-pro", turns_ok: "2", turns_failed: "0", input_tokens: "50", output_tokens: "5" }];
  if (sql.includes("'install_or_upgrade'")) return [{ day: "2026-11-10", installs: "3" }];
  if (sql.includes("'funnel_usage'")) return [
    { day: "2026-11-10", counters: JSON.stringify({ home_view: 4, install_view: 2 }), weight: "2" },
    { day: "2026-11-10", counters: JSON.stringify({ home_view: 1, install_view: 0 }), weight: "1" },
  ];
  return [];
}

export class FakeD1 implements D1Like {
  rows = new Map<string, { day: string; metric: string; dim: string; key: string; value: number }>();
  prepare(sql: string): D1Statement {
    const db = this;
    let args: unknown[] = [];
    const stmt: D1Statement & { run(): void } = {
      bind(...values: unknown[]) {
        args = values;
        return stmt;
      },
      async all() {
        if (sql.includes("FROM daily_totals")) {
          const [from, ...metrics] = args as string[];
          return { results: [...db.rows.values()].filter((r) => r.dim === "all" && r.day >= from && metrics.includes(r.metric)) as never[] };
        }
        return { results: [] };
      },
      async first() {
        const days = [...db.rows.values()].filter((row) => !sql.includes("legacy_all_starts") || row.metric === "legacy_all_starts").map((r) => r.day).sort();
        return { day: days.length ? days[days.length - 1] : null } as never;
      },
      run() {
        const [day, metric, dim, key, value] = args as [string, string, string, string, number];
        db.rows.set(`${day}|${metric}|${dim}|${key}`, { day, metric, dim, key, value });
      },
    };
    return stmt;
  }
  async batch(statements: D1Statement[]) {
    for (const s of statements) (s as unknown as { run(): void }).run();
    return [];
  }
}
