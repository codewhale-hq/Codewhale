import { describe, expect, it } from "vitest";
import { LEGACY_CLASSES, RESTART_LOOP, allLegacySql, collectLegacy, legacyDailyPlans, legacyDailyRows, legacyFirstSeenPlan, legacyModelPlan, legacyToolPlan, legacyVersionPlan, legacyWindowPlans, multiDayPlan } from "../src/legacy";
import { rollupDaily } from "../src/rollup";
import { answer, FakeD1, fakeRunner, INSTALL_A } from "./support";

const FROM = new Date("2026-11-10T00:00:00Z");
const TO = new Date("2026-11-12T00:00:00Z");
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;

function outerSelect(sql: string): string {
  let depth = 0;
  const from = [...sql].findIndex((_, index) => {
    if (sql[index] === "(") depth += 1;
    if (sql[index] === ")") depth -= 1;
    return depth === 0 && sql.startsWith(" FROM ", index);
  });
  return sql.slice(0, from);
}

describe("legacy plans", () => {
  it("never selects an id column into a result, in either dialect", () => {
    for (const source of ["binding", "rest"] as const) {
      const all = allLegacySql(source, FROM, TO);
      expect(all.length).toBeGreaterThan(20);
      for (const sql of all) {
        expect(sql.startsWith("SELECT ")).toBe(true);
        expect(sql).not.toContain(";");
        expect(outerSelect(sql).replaceAll("count(DISTINCT index1)", "")).not.toMatch(/index1|install_id/);
        expect(sql.replaceAll("count(DISTINCT index1)", "").replace("SELECT index1 AS grouped,", "")).not.toMatch(/index1|install_id/);
      }
    }
  });

  it("groups by id only inside the multi-day subquery, whose outer query returns one count", () => {
    const { sql } = multiDayPlan("rest", "multi_day_7d", FROM, TO);
    expect(outerSelect(sql)).toBe("SELECT count() AS ids");
    expect(sql).toContain("GROUP BY grouped) WHERE active_days >= 2");
    expect(sql).toContain("blob2 = 'tui' AND blob8 = 'true' AND blob11 IN ('interactive', 'resume', 'fork')");
  });

  it("separates the classes with the documented filters", () => {
    const byId = Object.fromEntries(legacyDailyPlans("rest", FROM, TO).map((plan) => [plan.id, plan.sql]));
    expect(Object.keys(byId)).toEqual(["daily_all", "daily_interactive_terminal", "daily_desktop", "daily_interactive_reach", "daily_automation", "daily_service", "daily_ci", "daily_unstamped", "daily_restart_loop", "daily_schema_mix", "daily_sampling"]);
    expect(byId.daily_all).toContain("blob1 = 'session_start' GROUP BY day");
    expect(byId.daily_desktop).toContain("AND blob2 = 'desktop' GROUP BY");
    expect(byId.daily_automation).toContain("AND blob2 = 'exec' GROUP BY");
    expect(byId.daily_service).toContain("AND blob2 IN ('serve', 'mcp-server') GROUP BY");
    expect(byId.daily_ci).toContain("AND blob11 = 'ci' GROUP BY");
    expect(byId.daily_unstamped).toContain("AND blob7 = '' GROUP BY");
    expect(byId.daily_interactive_reach).toContain(`AND ${LEGACY_CLASSES.interactive_reach} GROUP BY`);
    expect(byId.daily_restart_loop).toContain(RESTART_LOOP);
    expect(RESTART_LOOP).toBe("blob1 = 'session_end' AND blob2 = 'serve' AND blob12 = 'lt_1m' AND blob13 = 'error'");
  });

  it("weights sums by sample interval on the SQL API and never weights distinct ids", () => {
    for (const sql of legacyDailyPlans("rest", FROM, TO).map((plan) => plan.sql)) {
      expect(sql).toMatch(/_sample_interval|blob19/);
      expect(sql).not.toMatch(/_sample_interval \* count|count\(DISTINCT index1\) \*/);
    }
    const sampling = legacyDailyPlans("rest", FROM, TO).find((plan) => plan.id === "daily_sampling");
    expect(sampling?.sql).toContain("count() AS stored, sum(_sample_interval) AS estimated, countIf(_sample_interval > 1) AS weighted_rows");
    const binding = legacyDailyPlans("binding", FROM, TO);
    expect(binding.some((plan) => plan.id === "daily_sampling")).toBe(false);
    for (const plan of binding) expect(plan.sql).not.toMatch(/_sample_interval/);
    expect(legacyModelPlan("rest", FROM, TO).sql).toContain("sum(_sample_interval * double1) AS turns_ok");
  });

  it("asks each window as one query over the whole window", () => {
    const plans = legacyWindowPlans("rest", TO);
    expect(plans.map((plan) => plan.id)).toEqual(["reach_7d", "reach_7d_previous", "reach_30d", "reach_30d_previous", "terminal_7d", "terminal_30d", "desktop_7d", "desktop_30d", "multi_day_7d", "multi_day_30d"]);
    expect(plans[0].sql).toContain("timestamp >= toDateTime('2026-11-05 00:00:00') AND timestamp < toDateTime('2026-11-12 00:00:00')");
    expect(plans[1].sql).toContain("timestamp >= toDateTime('2026-10-29 00:00:00') AND timestamp < toDateTime('2026-11-05 00:00:00')");
    expect(plans[2].sql).toContain("toDateTime('2026-10-13 00:00:00')");
    expect(plans[0].sql).not.toContain("GROUP BY");
    expect(plans[0].parse([{ ids: "1358" }])).toBe(1358);
    expect(plans[0].parse([])).toBe(0);
    expect(() => plans[0].parse([{ ids: "-4" }])).toThrow();
  });

  it("validates every value on the way out and suppresses cells under 20 ids", () => {
    const models = legacyModelPlan("rest", FROM, TO).parse([
      { provider: "deepseek", model: "deepseek-v4-pro", turns_ok: "90", turns_failed: "10", reports: "25", index1: INSTALL_A },
      { provider: "deepseek", model: INSTALL_A, turns_ok: "5", turns_failed: "1", reports: "30" },
      { provider: "deepseek", model: "Private Model!", turns_ok: "7", turns_failed: "1", reports: "30" },
      { provider: "acme", model: "small", turns_ok: "500", turns_failed: "400", reports: "19" },
    ]);
    expect(models).toHaveLength(3);
    expect(models).toEqual(expect.arrayContaining([
      { provider: "deepseek", model: "deepseek-v4-pro", stats: { turns_ok: 90, turns_failed: 10, turns: 100, failure_rate: 0.1 } },
      { provider: "other", model: "other", stats: { suppressed: true } },
      { provider: "deepseek", model: "other", stats: { turns_ok: 12, turns_failed: 2, turns: 14, failure_rate: 2 / 14 } },
    ]));
    expect(JSON.stringify(models)).not.toMatch(UUID);
    expect(JSON.stringify(models)).not.toMatch(/Private|900|500/);
    const tools = legacyToolPlan("rest", FROM, TO).parse([{ tool: "bash", calls: "700", errors: "30", reports: "40" }, { tool: "mcp__acme__secret", calls: "9", errors: "9", reports: "1" }]);
    expect(tools).toEqual([{ tool: "bash", stats: { calls: 700, errors: 30, error_rate: 30 / 700 } }, { tool: "other", stats: { suppressed: true } }]);
    const versions = legacyVersionPlan("rest", FROM, TO).parse([{ version: "0.10.5", reports: "30", starts: "200" }, { version: "0.10.6-acme.internal", reports: "50", starts: "60" }, { version: "0.10.4", reports: "3", starts: "5" }]);
    expect(versions).toEqual([
      { version: "0.10.5", ids: 30, starts: 200 },
      { version: "other", ids: 50, starts: 60 },
      { version: "0.10.4", ids: { suppressed: true }, starts: { suppressed: true } },
    ]);
    const firstSeen = legacyFirstSeenPlan("rest", FROM, TO).parse([{ version: "0.10.5", reports: "30", first_seen: "2026-11-10 09:00:00" }, { version: "0.10.6-acme.internal", reports: "50", first_seen: "2026-11-11 01:00:00" }, { version: "0.10.4", reports: "3", first_seen: "2026-11-11 09:00:00" }]);
    expect(firstSeen).toEqual([{ version: "0.10.5", first_seen: "2026-11-10" }]);
    expect(() => legacyToolPlan("rest", FROM, TO).parse([{ tool: "bash", calls: "NaN", errors: "1", reports: "40" }])).toThrow();
  });

  it("turns daily answers into whole-population rows with no ids", async () => {
    const { runner } = fakeRunner((sql) => (answer(sql) as Record<string, unknown>[]).map((row) => ({ ...row, index1: INSTALL_A })), "rest");
    const rows = await legacyDailyRows(runner, FROM, TO);
    const pick = (metric: string, day = "2026-11-10") => rows.find((row) => row.metric === metric && row.day === day)?.value;
    expect(pick("legacy_interactive_terminal_ids")).toBe(3);
    expect(pick("legacy_interactive_terminal_starts", "2026-11-11")).toBe(11);
    expect(pick("legacy_restart_loop_exits")).toBe(40);
    expect(pick("legacy_schema_3_starts")).toBe(6);
    expect(pick("sampling_stored_rows")).toBe(900);
    expect(new Set(rows.map((row) => `${row.dim}|${row.key}`))).toEqual(new Set(["all|all"]));
    expect(JSON.stringify(rows)).not.toMatch(UUID);
  });

  it("counts versions, models, tools and exits over the selected period and looks for first-seen days over the long window", async () => {
    const dailyFrom = new Date("2026-09-01T00:00:00Z");
    const periodFrom = new Date("2026-11-05T00:00:00Z");
    const { runner, seen } = fakeRunner(answer, "rest");
    const data = await collectLegacy(runner, { dailyFrom, periodFrom, endExclusive: TO });
    const long = "toDateTime('2026-09-01 00:00:00')";
    const period = "toDateTime('2026-11-05 00:00:00')";
    const find = (marker: string) => seen.filter((sql) => sql.includes(marker));
    expect(find("AS first_seen")).toHaveLength(1);
    expect(find("AS first_seen")[0]).toContain(long);
    const versionMix = find("blob6 AS version, count(DISTINCT index1) AS reports").filter((sql) => !sql.includes("first_seen"));
    expect(versionMix).toHaveLength(1);
    expect(versionMix[0]).toContain(period);
    expect(versionMix[0]).not.toContain(long);
    for (const marker of ["blob15 AS provider", "blob16 AS tool", "exit_class", "codewhale_telemetry_health"]) {
      expect(find(marker), marker).toHaveLength(1);
      expect(find(marker)[0], marker).toContain(period);
    }
    expect(find("GROUP BY day").every((sql) => sql.includes(long))).toBe(true);
    expect(data).toMatchObject({ daily_from: "2026-09-01", period_from: "2026-11-05", first_seen_from: "2026-09-01", first_seen: [{ version: "0.10.3", first_seen: "2026-11-10" }] });
    expect(data.versions).toEqual([{ version: "0.10.3", ids: 30, starts: 200 }, { version: "0.10.4", ids: { suppressed: true }, starts: { suppressed: true } }]);
  });

  it("collects the bridge, isolates a failing plan and treats a missing health dataset as not measured", async () => {
    const window = { dailyFrom: FROM, periodFrom: FROM, endExclusive: TO };
    const ok = await collectLegacy(fakeRunner(answer, "rest").runner, window);
    expect(ok.failed).toEqual([]);
    expect(ok).toMatchObject({ source: "rest", daily_from: "2026-11-10", through: "2026-11-11", windows: { reach_7d: 17, multi_day_30d: 17 } });
    expect(ok.models?.[0]).toMatchObject({ provider: "deepseek", model: "deepseek-v4-pro" });
    expect(ok.models?.[1]).toEqual({ provider: "deepseek", model: "other", stats: { suppressed: true } });
    expect(ok.exits).toEqual([{ version: "0.10.3", exit_class: "error", exits: 21 }]);
    expect(ok.ingest_health).toEqual([{ outcome: "accepted", schema: "7", reject_class: "none", batches: 95 }, { outcome: "rejected", schema: "7", reject_class: "unknown_key", batches: 5 }]);
    const broken = await collectLegacy(fakeRunner((sql) => {
      if (sql.includes("codewhale_telemetry_health")) throw new Error("unknown table");
      if (sql.includes("blob16 AS tool")) throw new Error("boom");
      return answer(sql);
    }, "rest").runner, window);
    expect(broken.failed).toEqual(["tools"]);
    expect(broken.tools).toBeNull();
    expect(broken.ingest_health).toBeNull();
    expect(broken.models).not.toBeNull();
  });

  it("keeps the legacy day totals in the rollup as whole-population counts", async () => {
    const db = new FakeD1();
    await rollupDaily(fakeRunner(answer).runner, db, new Date("2026-11-12T02:17:00Z"));
    expect(db.rows.get("2026-11-10|legacy_interactive_terminal_ids|all|all")?.value).toBe(3);
    expect(db.rows.get("2026-11-10|legacy_restart_loop_exits|all|all")?.value).toBe(40);
    expect(db.rows.get("2026-11-10|legacy_schema_3_starts|all|all")?.value).toBe(6);
    expect(db.rows.has("2026-11-10|sampling_stored_rows|all|all")).toBe(false);
    const viaRest = new FakeD1();
    await rollupDaily(fakeRunner(answer, "rest").runner, viaRest, new Date("2026-11-12T02:17:00Z"));
    expect(viaRest.rows.get("2026-11-10|sampling_stored_rows|all|all")?.value).toBe(900);
    expect(JSON.stringify([...viaRest.rows.values()])).not.toMatch(/install_id|index1|[0-9a-f]{8}-[0-9a-f]{4}-/);
  });
});

it("uses the collector catalog and keeps private names and hidden ranking out of the report", async () => {
  const models = legacyModelPlan("rest", FROM, TO).parse([
    { provider: "siliconflow-CN", model: "deepseek-v4-pro", turns_ok: 70, turns_failed: 5, reports: 20 },
    { provider: "modelstudio-coding-plan-anthropic", model: "private-tuned-model", turns_ok: 20, turns_failed: 7, reports: 20 },
    { provider: "xai", model: "other", turns_ok: 5000, turns_failed: 100, reports: 1 },
    { provider: "anthropic", model: "other", turns_ok: 1, turns_failed: 0, reports: 1 },
  ]);
  expect(models.map((row) => row.provider)).toEqual(["siliconflow-cn", "modelstudio-coding-plan-anthropic", "anthropic", "xai"]);
  expect(models[1].model).toBe("other");
  const data = await collectLegacy(fakeRunner((sql) => sql.includes("exit_class")
    ? [{ version: "0.10.1", exit_class: "error", exits: "999", reports: "19" }]
    : answer(sql)).runner, { dailyFrom: FROM, periodFrom: FROM, endExclusive: TO });
  expect(data.exits).toEqual([{ version: "0.10.1", exit_class: "error", exits: { suppressed: true } }]);
  expect(JSON.stringify(data)).not.toContain("private-tuned-model");
});
