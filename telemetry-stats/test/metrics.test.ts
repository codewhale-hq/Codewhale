import { describe, expect, it } from "vitest";
import { activationFunnel } from "../src/metrics/activation";
import { HEADLINE_TRACK, activitySeries, dailyActives, dailyNew, stickiness, windowActives, windowNew } from "../src/metrics/activity";
import { CATALOG, descriptor, renderCatalogMarkdown } from "../src/metrics/catalog";
import { addDays, dayRange, lastCompleteWeek, weekStart, weekday } from "../src/metrics/days";
import { TTFT_BUCKETS, percentile } from "../src/metrics/distribution";
import { ExactIndex } from "../src/metrics/exact-index";
import { featureAdoption } from "../src/metrics/features";
import { feedbackSummary } from "../src/metrics/feedback";
import { clientHealth } from "../src/metrics/health";
import { modelPerformance } from "../src/metrics/models";
import { summarizeOutcomes } from "../src/metrics/outcomes";
import { pickerUsage } from "../src/metrics/picker";
import { cohortCurve, cohortWeeks, firstWeekReturn, pooledRetention } from "../src/metrics/retention";
import { shellUsage } from "../src/metrics/shell";
import { MIN_CELL_REPORTS, cell, isSuppressed } from "../src/metrics/suppress";
import type { ExactRow } from "../src/metrics/types";

const row = (day: string, metric: string, k1: string, k2: string, k3: string, k4: string, value: number): ExactRow => ({ day, metric, k1, k2, k3, k4, value });
const gap = (day: string, k4: string, value: number, scope = "home") => row(day, "activity_gap", scope, "interactive", "engaged", k4, value);
const age = (day: string, k4: string, value: number) => row(day, "activity_age", "home", "interactive", "engaged", k4, value);

describe("days", () => {
  it("uses Monday-start UTC weeks", () => {
    expect(weekday("2026-12-14")).toBe(0);
    expect(weekday("2026-12-20")).toBe(6);
    expect(weekStart("2026-12-17")).toBe("2026-12-14");
    expect(lastCompleteWeek("2026-12-19")).toEqual({ from: "2026-12-07", to: "2026-12-13" });
    expect(lastCompleteWeek("2026-12-20")).toEqual({ from: "2026-12-14", to: "2026-12-20" });
    expect(dayRange("2026-02-27", "2026-03-01")).toEqual(["2026-02-27", "2026-02-28", "2026-03-01"]);
    expect(() => addDays("2026-13-01", 1)).toThrow();
  });
});

describe("activity", () => {
  const index = new ExactIndex([
    gap("2026-12-01", "new", 3),
    gap("2026-12-01", "31", 5),
    gap("2026-12-01", "1", 10),
    gap("2026-12-02", "1", 12),
    gap("2026-12-02", "2", 4),
    gap("2026-12-02", "new", 1),
    gap("2026-12-03", "2", 6),
    gap("2026-12-03", "3", 2),
    gap("2026-12-03", "1", 9),
    gap("2026-12-01", "new", 100, "tui"),
    row("2026-12-01", "activity_gap", "home", "automation", "engaged", "new", 50),
    row("2026-12-01", "activity_gap", "home", "interactive", "launch", "new", 70),
  ]);

  it("counts daily, new and returning devices on one track only", () => {
    expect(dailyActives(index, HEADLINE_TRACK, "2026-12-01")).toBe(18);
    expect(dailyNew(index, HEADLINE_TRACK, "2026-12-01")).toBe(3);
    expect(dailyActives(index, { ...HEADLINE_TRACK, scope: "tui" }, "2026-12-01")).toBe(100);
    expect(dailyActives(index, HEADLINE_TRACK, "2026-11-30")).toBe(0);
  });

  it.each([
    ["one day is the daily count", "2026-12-03", 1, 17],
    ["two days: day 2 in full, day 3 only gaps over one", "2026-12-03", 2, 17 + 8],
    ["three days: the first day in full, then gaps reaching before it", "2026-12-03", 3, 18 + 4 + 1 + 2],
    ["window ending earlier", "2026-12-02", 2, 18 + 4 + 1],
  ])("rolling window: %s", (_name, end, size, expected) => {
    expect(windowActives(index, HEADLINE_TRACK, end as string, size as number)).toBe(expected);
  });

  it("counts a 31-or-more gap as outside any window up to 31 days and refuses longer windows", () => {
    const only = new ExactIndex([gap("2026-12-31", "31", 7), gap("2026-12-31", "30", 2)]);
    expect(windowActives(only, HEADLINE_TRACK, "2026-12-31", 31)).toBe(7);
    expect(windowActives(only, HEADLINE_TRACK, "2026-12-31", 30)).toBe(9);
    expect(() => windowActives(only, HEADLINE_TRACK, "2026-12-31", 32)).toThrow(RangeError);
    expect(() => windowActives(only, HEADLINE_TRACK, "2026-12-31", 0)).toThrow(RangeError);
  });

  it("derives the series, new-in-window and stickiness from the same rows", () => {
    const series = activitySeries(index, HEADLINE_TRACK, "2026-12-01", "2026-12-03");
    expect(series.map((point) => point.active)).toEqual([18, 17, 17]);
    expect(series[2]).toMatchObject({ new: 0, returning: 17, active_7d: 9, active_28d: 9, active_30d: 9 });
    expect(windowNew(index, HEADLINE_TRACK, "2026-12-03", 3)).toBe(4);
    const stick = stickiness(index, HEADLINE_TRACK, "2026-12-03", 3);
    expect(stick.window).toBe(25);
    expect(stick.ratio).toBeCloseTo((18 + 17 + 17) / 3 / 25, 10);
    expect(stickiness(index, HEADLINE_TRACK, "2026-01-01").ratio).toBeNull();
  });
});

describe("retention", () => {
  const rows = [
    age("2026-12-01", "0", 100),
    age("2026-12-02", "1", 40),
    age("2026-12-08", "7", 25),
    age("2026-12-31", "30", 10),
    age("2026-12-02", "0", 50),
    age("2026-12-03", "1", 30),
    age("2026-12-09", "7", 5),
    row("2026-12-02", "activity_first_return", "home", "interactive", "engaged", "1", 40),
    row("2026-12-04", "activity_first_return", "home", "interactive", "engaged", "3", 12),
    row("2026-12-09", "activity_first_return", "home", "interactive", "engaged", "8", 9),
    row("2026-12-02", "activity_age", "tui", "interactive", "engaged", "1", 999),
  ];
  const index = new ExactIndex(rows);

  it("reports a cohort day only once day C+N has fully elapsed", () => {
    const curve = cohortCurve(index, HEADLINE_TRACK, "2026-12-01", "2026-12-08");
    expect(curve[0]).toMatchObject({ cohort: 100, returned: 100, rate: 1 });
    expect(curve[1]).toMatchObject({ cohort: 100, returned: 40, rate: 0.4 });
    expect(curve[7]).toMatchObject({ cohort: 100, returned: 25, rate: 0.25, cohort_days: 1 });
    expect(curve[8]).toMatchObject({ cohort: 0, returned: 0, rate: null, cohort_days: 0 });
    expect(curve).toHaveLength(31);
  });

  it("pools numerators and denominators over the cohorts that have elapsed", () => {
    const early = pooledRetention(index, HEADLINE_TRACK, "2026-12-01", "2026-12-02", "2026-12-08");
    expect(early[1]).toMatchObject({ cohort: 150, returned: 70, cohort_days: 2 });
    expect(early[7]).toMatchObject({ cohort: 100, returned: 25, cohort_days: 1 });
    const later = pooledRetention(index, HEADLINE_TRACK, "2026-12-01", "2026-12-02", "2026-12-31");
    expect(later[7]).toMatchObject({ cohort: 150, returned: 30 });
    expect(later[30]).toMatchObject({ cohort: 100, returned: 10, cohort_days: 1 });
  });

  it("counts a first return within seven days of the cohort day", () => {
    expect(firstWeekReturn(index, HEADLINE_TRACK, "2026-12-01", "2026-12-01", "2026-12-08")).toEqual({ cohort: 100, returned: 52, rate: 0.52, cohort_days: 1 });
    expect(firstWeekReturn(index, HEADLINE_TRACK, "2026-12-01", "2026-12-01", "2026-12-07").cohort_days).toBe(0);
  });

  it("builds weekly cohorts, leaves unelapsed cells empty and suppresses small cohorts", () => {
    const weeks = cohortWeeks(new ExactIndex([...rows, age("2026-12-08", "0", 5), age("2026-12-09", "1", 4)]), HEADLINE_TRACK, "2026-12-01", "2026-12-20");
    expect(weeks.map((week) => week.week)).toEqual(["2026-11-30", "2026-12-07", "2026-12-14"]);
    expect(weeks[0].cohort).toBe(150);
    expect(weeks[0].cells.find((item) => item.n === 1)).toEqual({ n: 1, rate: 70 / 150, returned: 70 });
    expect(weeks[0].cells.find((item) => item.n === 14)?.rate).toBe(0);
    expect(weeks[0].cells.find((item) => item.n === 21)).toEqual({ n: 21, rate: null, returned: null });
    expect(weeks[1].cells.find((item) => item.n === 1)).toEqual({ n: 1, rate: { suppressed: true }, returned: { suppressed: true } });
  });
});

describe("activation and features", () => {
  const a = (day: string, stage: string, elapsed: string, value: number, surface = "tui", runClass = "interactive") => row(day, "activation", surface, runClass, stage, elapsed, value);
  const index = new ExactIndex([
    a("2026-12-01", "first_launch", "lt_5m", 200),
    a("2026-12-01", "first_launch", "lt_5m", 15, "desktop"),
    a("2026-12-01", "model_ready", "lt_5m", 150),
    a("2026-12-01", "model_ready", "5_60m", 30),
    a("2026-12-02", "first_turn_submitted", "lt_5m", 120),
    a("2026-12-02", "first_turn_ok", "5_60m", 110),
    a("2026-12-02", "first_launch", "lt_5m", 999, "exec", "ci"),
    row("2026-12-02", "activation_failed_before", "tui", "interactive", "first_turn_ok", "0", 80),
    row("2026-12-02", "activation_failed_before", "tui", "interactive", "first_turn_ok", "1_2", 25),
    row("2026-12-02", "activation_failed_before", "tui", "interactive", "first_turn_ok", "3_plus", 5),
    row("2026-12-01", "feature", "tui", "interactive", "agent", "first", 30),
    row("2026-12-01", "feature", "desktop", "interactive", "agent", "repeat", 60),
    row("2026-12-02", "feature", "tui", "interactive", "agent", "returning", 10),
    row("2026-12-02", "feature", "tui", "interactive", "fleet", "first", 19),
    row("2026-12-02", "feature", "tui", "automation", "fleet", "first", 500),
  ]);

  it("builds the funnel with step rates, the largest drop and both distributions", () => {
    const funnel = activationFunnel(index, "2026-12-01", "2026-12-02");
    expect(funnel.stages.map((stage) => stage.count)).toEqual([215, 180, 120, 110]);
    expect(funnel.stages[1].step_rate).toBeNull();
    expect(funnel.stages[2].step_rate).toBeCloseTo(120 / 215, 10);
    expect(funnel.stages[3].share_of_first_launch).toBeCloseTo(110 / 215, 10);
    expect(funnel.largest_drop).toEqual({ from: "first_launch", to: "first_turn_submitted", lost: 95, step_rate: 120 / 215 });
    const hidden = { suppressed: true };
    expect(funnel.stages[1].elapsed.buckets.map((bucket) => bucket.count)).toEqual([150, 30, hidden, hidden, hidden]);
    expect(funnel.stages[1].elapsed.total).toBe(180);
    expect(funnel.failed_before.buckets.map((bucket) => bucket.share)).toEqual([80 / 110, 25 / 110, hidden]);
    expect(funnel.failed_before.buckets.map((bucket) => bucket.count)).toEqual([80, 25, hidden]);
    expect(JSON.stringify(funnel.failed_before)).not.toMatch(/"count":5\b/);
    expect(funnel.by_surface).toEqual([
      { surface: "desktop", stages: { suppressed: true } },
      { surface: "tui", stages: { first_launch: 200, model_ready: 180, first_turn_submitted: 120, first_turn_ok: 110 } },
    ]);
  });

  it("skips model ready when no client reports it", () => {
    const funnel = activationFunnel(new ExactIndex([a("2026-12-01", "first_launch", "lt_5m", 100), a("2026-12-01", "first_turn_submitted", "lt_5m", 70), a("2026-12-01", "first_turn_ok", "lt_5m", 65)]), "2026-12-01", "2026-12-01");
    expect(funnel.model_ready_observed).toBe(false);
    expect(funnel.stages[2].step_rate).toBe(0.7);
    expect(funnel.largest_drop).toMatchObject({ from: "first_launch", to: "first_turn_submitted", lost: 30 });
  });

  it("reports feature use for the interactive class and suppresses features under the minimum", () => {
    const rows = featureAdoption(index, "2026-12-01", "2026-12-02", 400);
    const agent = rows.find((item) => item.feature === "agent");
    expect(agent).toMatchObject({ reports: 100, use: { first: 30, repeat: 60, returning: { suppressed: true }, device_days: 100, repeat_share: 0.6, share_of_engaged_days: 0.25 } });
    expect(rows.find((item) => item.feature === "fleet")).toMatchObject({ reports: { suppressed: true }, use: { suppressed: true } });
    expect(rows).toHaveLength(13);
  });
});

describe("outcomes", () => {
  const counters = {
    sessions: 100, sessions_with_turn: 80, sessions_ended_on_failure: 8, turns_submitted: 1000, turns_ok: 900, turns_failed: 60, turns_interrupted: 40,
    auto_retries: 50, turns_ok_after_retry: 30, recovered_provider: 20, repeat_failure_provider: 10, unresolved_provider: 10, recovered_auth: 2, unresolved_auth: 8,
    ttft_lt_1s: 400, ttft_1_3s: 400, ttft_3_10s: 100, ttft_gte_10s: 40, first_response_lt_30s: 50, first_response_none: 20, first_response_2_10m: 10,
    tool_calls: 5000, tool_errors: 250, tool_errors_recovered: 150, tool_cancelled: 50, code_mode_offered: 90, code_mode_used: 30, code_mode_succeeded: 24, reports: 100,
  };

  it("derives every rate from its documented numerator and denominator", () => {
    const summary = summarizeOutcomes(counters);
    expect(summary.turns_completed).toBe(1000);
    expect(summary.turn_success.rate).toBe(0.9);
    expect(summary.turn_failure.rate).toBe(0.06);
    expect(summary.turn_interruption.rate).toBe(0.04);
    expect(summary.auto_retries_per_turn.rate).toBe(0.05);
    expect(summary.sessions_ended_on_failure).toEqual({ numerator: 8, denominator: 80, rate: 0.1 });
    expect(summary.tool_error.rate).toBe(0.05);
    expect(summary.tool_error_recovered.rate).toBe(0.6);
    expect(summary.code_mode).toEqual({ offered: 90, used: 30, succeeded: 24, used_rate: 30 / 90, succeeded_rate: 0.8 });
    expect(summary.recovery.find((item) => item.failure_class === "provider")).toMatchObject({ recovered: 20, repeat_failure: 10, unresolved: 10, total: 40, recovered_share: 0.5, not_recovered: 20 });
    expect(summary.recovery.find((item) => item.failure_class === "network")).toMatchObject({ total: 0, recovered_share: null });
    expect(summary.first_response.total).toBe(80);
    expect(summary.first_response_none.rate).toBe(0.25);
    expect(summary.ttft.total).toBe(940);
    expect(summary.ttft_slow.rate).toBeCloseTo(40 / 940, 10);
  });

  it("interpolates percentiles inside a bucket and gives only a lower bound in the open bucket", () => {
    expect(percentile(counters, TTFT_BUCKETS, 0.5)).toEqual({ value: 1 + (70 / 400) * 2, at_least: null, unit: "s", method: "bucket_interpolated" });
    expect(percentile(counters, TTFT_BUCKETS, 0.9).value).toBeCloseTo(3 + (46 / 100) * 7, 10);
    expect(percentile(counters, TTFT_BUCKETS, 0.99)).toEqual({ value: null, at_least: 10, unit: "s", method: "bucket_interpolated" });
    expect(percentile({}, TTFT_BUCKETS, 0.5).value).toBeNull();
    expect(() => percentile(counters, TTFT_BUCKETS, 1)).toThrow();
  });

  it("returns null rates, never zero, when nothing was counted", () => {
    const empty = summarizeOutcomes({});
    expect(empty.turn_success.rate).toBeNull();
    expect(empty.ttft_p50.value).toBeNull();
    expect(empty.code_mode.used_rate).toBeNull();
  });
});

describe("breakdowns and the minimum-cell rule", () => {
  const m = (provider: string, model: string, version: string, counter: string, value: number) => row("2026-12-01", "model", provider, model, version, counter, value);
  const rows = [
    m("anthropic", "claude-opus-5-5", "0.11.0", "turns_ok", 900), m("anthropic", "claude-opus-5-5", "0.11.0", "turns_failed", 100), m("anthropic", "claude-opus-5-5", "0.11.0", "reports", 30),
    m("anthropic", "claude-opus-5-5", "0.11.1", "turns_ok", 50), m("anthropic", "claude-opus-5-5", "0.11.1", "reports", 5),
    m("anthropic", "claude-opus-5-5", "0.11.0", "ttft_lt_1s", 500), m("anthropic", "claude-opus-5-5", "0.11.0", "ttft_1_3s", 500), m("anthropic", "claude-opus-5-5", "0.11.0", "wall_5_30s", 1000),
    m("xai", "grok-5", "0.11.0", "turns_ok", 5000), m("xai", "grok-5", "0.11.0", "reports", 19),
  ];

  it("has one threshold and applies it to the report count, not to the volume", () => {
    expect(MIN_CELL_REPORTS).toBe(20);
    expect(cell(19, 5)).toEqual({ suppressed: true });
    expect(cell(20, 5)).toBe(5);
    expect(isSuppressed(cell(0, { a: 1 }))).toBe(true);
    const performance = modelPerformance(rows);
    const grok = performance.models.find((item) => item.model === "grok-5");
    expect(grok).toMatchObject({ reports: { suppressed: true }, turns: { suppressed: true }, stats: { suppressed: true } });
    expect(JSON.stringify(grok)).not.toContain("5000");
    const opus = performance.models.find((item) => item.model === "claude-opus-5-5");
    expect(opus).toMatchObject({ reports: 35, turns: 1050 });
    expect(opus?.stats).toMatchObject({ failure: { numerator: 100, denominator: 1050 }, ttft_p50: { value: 1 }, wall_p50: { value: 17.5 } });
    expect(opus?.versions).toEqual([expect.objectContaining({ version: "0.11.0", reports: 30 }), { version: "0.11.1", reports: { suppressed: true }, stats: { suppressed: true } }]);
    expect(performance.all.turns).toBe(6050);
    expect(performance.reports).toBe(54);
    expect(performance.providers.find((item) => item.provider === "xai")?.stats).toEqual({ suppressed: true });
  });

  it("never reads the report count as a counter", () => {
    const summary = summarizeOutcomes({ reports: 1000, turns_ok: 10 });
    expect(summary.turns_completed).toBe(10);
    expect(JSON.stringify(summary)).not.toContain("1000");
    expect(clientHealth([row("2026-12-01", "health", "tui", "", "0.11.0", "reports", 12)])).toMatchObject({ present: false, flush_ok: 0 });
  });

  it("summarizes the application shell per surface with its own report count", () => {
    const s = (surface: string, counter: string, value: number) => row("2026-12-01", "shell", surface, "", "0.11.0", counter, value);
    const usage = shellUsage([
      s("desktop", "window_ready", 200), s("desktop", "engine_blocked_view", 20), s("desktop", "engine_blocked_recovered", 5), s("desktop", "message_sent", 900), s("desktop", "reply_ok", 800), s("desktop", "reply_failed", 100),
      s("desktop", "reply_wait_lt_10s", 600), s("desktop", "reply_wait_gte_120s", 200), s("desktop", "settings_opened", 30), s("desktop", "reports", 150),
      s("web-app", "window_ready", 40), s("web-app", "reports", 12),
    ]);
    expect(usage.all.window_ready).toBe(240);
    expect(usage.reports).toBe(162);
    expect(usage.all.engine_blocked).toEqual({ numerator: 20, denominator: 240, rate: 20 / 240 });
    expect(usage.all.engine_blocked_unrecovered).toBe(15);
    expect(usage.all.funnel.map((step) => step.count)).toEqual([240, 0, 0, 900, 800]);
    expect(usage.all.reply_failed.rate).toBeCloseTo(100 / 900, 10);
    expect(usage.all.reply_wait.buckets[0].share).toBe(0.75);
    expect(usage.all.views.find((view) => view.id === "settings_opened")).toMatchObject({ opens: 30, per_window: 0.125 });
    expect(usage.by_surface).toEqual([expect.objectContaining({ surface: "desktop", reports: 150 }), { surface: "web-app", reports: { suppressed: true }, summary: { suppressed: true } }]);
  });

  it("reports feedback per prompt with n, the answer mix and suppressed small reasons", () => {
    const f = (prompt: string, answer: string, reason: string, value: number) => row("2026-12-01", "feedback", "", prompt, answer, reason, value);
    const summary = feedbackSummary([f("did_that_fix_it", "yes", "none", 60), f("did_that_fix_it", "no", "wrong_result", 25), f("did_that_fix_it", "no", "slow", 4), f("did_that_fix_it", "no", "none", 1), f("did_that_fix_it", "ignored", "none", 90), f("did_that_fix_it", "never_ask", "none", 20)]);
    const prompt = summary.prompts[0];
    expect(prompt).toMatchObject({ shown: 200, answered: 90, response_rate: 0.45, answers: { yes: 60, no: 30, skip: 0, ignored: 90, never_ask: 20 } });
    expect(prompt.yes_share_of_answered).toBeCloseTo(60 / 90, 10);
    expect(prompt.reasons).toHaveLength(7);
    expect(prompt.reasons[0]).toEqual({ reason: "wrong_result", label: "Wrong result", count: 25 });
    expect(prompt.reasons.slice(1).map((reason) => reason.count)).toEqual(Array(6).fill({ suppressed: true }));
    expect(summary.prompts[1]).toMatchObject({ shown: 0, response_rate: null });
    expect(summary.no_reasons).toEqual([{ prompt: "did_that_fix_it", reason: "wrong_result", label: "Wrong result", count: 25 }]);
  });

  it("reports picker opens, selections and rate, suppressing a surface with few batches", () => {
    const p = (surface: string, counter: string, value: number) => row("2026-12-01", "picker", surface, "", "", counter, value);
    const usage = pickerUsage([p("tui", "opens", 100), p("tui", "selections", 40), p("tui", "batches", 30), p("desktop", "opens", 9), p("desktop", "selections", 9), p("desktop", "batches", 4)]);
    expect(usage.all).toEqual({ opens: 109, selections: 49, batches: 34, selection_rate: 49 / 109 });
    expect(usage.by_surface).toEqual([{ surface: "tui", batches: 30, counts: { opens: 100, selections: 40, batches: 30, selection_rate: 0.4 } }, { surface: "desktop", batches: { suppressed: true }, counts: { suppressed: true } }]);
  });

  it("computes the client flush failure rate from both flush counters", () => {
    const h = (counter: string, value: number) => row("2026-12-01", "health", "tui", "", "0.11.0", counter, value);
    expect(clientHealth([h("flush_ok", 950), h("flush_failed", 50), h("reports_expired", 7), h("events_dropped", 2), h("restart_loop_suppressed", 300), h("reports", 400)])).toMatchObject({
      flush_failure: { numerator: 50, denominator: 1000, rate: 0.05 }, reports_expired: 7, events_dropped: 2, restart_loop_suppressed: 300, present: true,
    });
  });
});

describe("catalog", () => {
  it("describes every metric completely and uniquely", () => {
    const ids = new Set<string>();
    for (const entry of CATALOG) {
      expect(entry.id).toMatch(/^[a-z0-9_]+$/);
      expect(ids.has(entry.id)).toBe(false);
      ids.add(entry.id);
      expect(entry.label.length).toBeGreaterThan(3);
      expect(entry.definition.length).toBeGreaterThan(40);
      expect(entry.unit.length).toBeGreaterThan(0);
      expect(["exact", "legacy", "derived"]).toContain(entry.source);
      expect(["high", "medium", "low"]).toContain(entry.confidence);
      expect(entry.caveats.length).toBeGreaterThan(0);
    }
    expect(CATALOG.filter((entry) => entry.source === "legacy").every((entry) => entry.confidence !== "high")).toBe(true);
    expect(CATALOG.filter((entry) => entry.id.startsWith("legacy_") && entry.unit === "rotating ids").every((entry) => entry.caveats.some((caveat) => caveat.includes("not people")))).toBe(true);
    expect(() => descriptor("missing")).toThrow();
    expect(descriptor("stickiness", { confidence: "low", caveats: ["extra"] })).toMatchObject({ confidence: "low", caveats: expect.arrayContaining(["extra"]) });
    expect(descriptor("stickiness").caveats).not.toContain("extra");
  });

  it("renders the dictionary as markdown with one section per metric", () => {
    const markdown = renderCatalogMarkdown();
    expect(markdown.startsWith("# Codewhale metrics dictionary\n")).toBe(true);
    expect(markdown.match(/^## /gm)).toHaveLength(CATALOG.length);
    expect(markdown).toContain("- Id: `retention_day_n`");
    expect(markdown).toContain("fewer than 20 reports");
    expect(markdown).not.toMatch(/undefined|\[object/);
  });
});

it("measures common activation stages without a false drop when only Desktop reports model readiness", () => {
  const entries = ["first_launch", "first_turn_submitted", "first_turn_ok"].flatMap((stage) => [
    row("2026-12-01", "activation", "tui", "interactive", stage, "lt_5m", 100),
    row("2026-12-01", "activation", "desktop", "interactive", stage, "lt_5m", 20),
  ]);
  entries.push(row("2026-12-01", "activation", "desktop", "interactive", "model_ready", "lt_5m", 20));
  const funnel = activationFunnel(new ExactIndex(entries), "2026-12-01", "2026-12-01");
  expect(funnel.largest_drop).toBeNull();
  expect(funnel.stages[1]).toMatchObject({ count: 20, step_rate: null, share_of_first_launch: null });
  expect(funnel.stages[2].step_rate).toBe(1);
});

it("keeps reasons chosen by one respondent indistinguishable from unchosen reasons", () => {
  const summary = (reason: string) => feedbackSummary([
    row("2026-12-01", "feedback", "", "did_that_fix_it", "yes", "none", 20),
    row("2026-12-01", "feedback", "", "did_that_fix_it", "no", reason, 1),
  ]);
  expect(summary("permissions")).toEqual(summary("slow"));
  expect(summary("permissions")).toEqual(summary("none"));
});
