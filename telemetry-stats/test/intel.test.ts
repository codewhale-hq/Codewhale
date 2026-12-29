import { describe, expect, it } from "vitest";
import { ANOMALY_Z, detectAnomaly, median, scanSeries } from "../src/intel/anomaly";
import type { SeriesPoint } from "../src/intel/anomaly";
import { compareLegacyExits, compareReleases, compareVersions, judge, twoProportionZ } from "../src/intel/release";
import { STRUGGLE_WEIGHTS, rankStruggles } from "../src/intel/struggle";
import type { StruggleInput } from "../src/intel/struggle";
import { weeklySummary } from "../src/intel/summary";
import { buildTrust } from "../src/intel/trust";
import type { TrustInput } from "../src/intel/trust";
import { activationFunnel } from "../src/metrics/activation";
import { addDays } from "../src/metrics/days";
import { ExactIndex } from "../src/metrics/exact-index";
import { modelPerformance } from "../src/metrics/models";
import { recoveryRows } from "../src/metrics/outcomes";
import { summarizeShell } from "../src/metrics/shell";
import type { ExactRow } from "../src/metrics/types";

const DAY = "2026-12-18";
const weekly = (values: (number | null)[], latest: number | null, weight?: number): SeriesPoint[] => [
  ...values.map((value, index) => ({ day: addDays(DAY, -7 * (index + 1)), value, weight })),
  { day: DAY, value: latest, weight },
];

describe("anomaly detection", () => {
  it("takes the median of an odd and an even list", () => {
    expect(median([3, 1, 2])).toBe(2);
    expect(median([4, 1, 3, 2])).toBe(2.5);
  });

  it.each([
    ["a large drop against a steady baseline", [300, 310, 295, 305, 290, 315], 150, "anomaly", "down"],
    ["a large rise", [300, 310, 295, 305, 290, 315], 520, "anomaly", "up"],
    ["a change inside normal variation", [300, 310, 295, 305, 290, 315], 322, "normal", "up"],
    ["a statistically clear change under 20 percent", [300, 300, 300, 300, 301, 299], 345, "normal", "up"],
    ["three baseline weeks", [300, 310, 295], 10, "insufficient_history", null],
    ["a baseline too small to judge", [6, 8, 5, 7, 9], 30, "insufficient_volume", null],
    ["no value on the day", [300, 310, 295, 305], null, "insufficient_history", null],
  ])("count series: %s", (_name, baseline, latest, status, direction) => {
    const result = detectAnomaly(weekly(baseline as number[], latest as number | null), DAY, "count");
    expect(result.status).toBe(status);
    expect(result.direction).toBe(status === "anomaly" || status === "normal" ? direction : null);
  });

  it("reports magnitude, baseline and a z-score past the threshold", () => {
    const result = detectAnomaly(weekly([300, 310, 295, 305, 290, 315], 150), DAY, "count");
    expect(result).toMatchObject({ baseline_median: 302.5, baseline_weeks: 6, value: 150 });
    expect(result.change).toBeCloseTo(-152.5 / 302.5, 10);
    expect(Math.abs(result.z as number)).toBeGreaterThan(ANOMALY_Z);
  });

  it("uses only the same weekday, at most eight weeks back, and skips missing weeks", () => {
    const points = [...weekly([300, null, 310, 295, 305, 290, 315, 300, 1, 1], 150), { day: addDays(DAY, -1), value: 9999 }, { day: addDays(DAY, -3), value: 1 }];
    const result = detectAnomaly(points, DAY, "count");
    expect(result.baseline_weeks).toBe(7);
    expect(result.baseline_median).toBe(300);
  });

  it("does not flag a rate that moves within its own sampling noise, and needs enough denominators", () => {
    expect(detectAnomaly(weekly([0.05, 0.05, 0.05, 0.05, 0.05], 0.08, 60), DAY, "rate").status).toBe("normal");
    expect(detectAnomaly(weekly([0.05, 0.05, 0.05, 0.05, 0.05], 0.12, 5000), DAY, "rate")).toMatchObject({ status: "anomaly", direction: "up" });
    expect(detectAnomaly(weekly([0.05, 0.05, 0.05, 0.05, 0.05], 0.5, 20), DAY, "rate").status).toBe("insufficient_volume");
  });

  it("stays finite when the baseline has no variation", () => {
    const result = detectAnomaly(weekly([100, 100, 100, 100], 400), DAY, "count");
    expect(result.status).toBe("anomaly");
    expect(Number.isFinite(result.z)).toBe(true);
    expect(detectAnomaly(weekly([100, 100, 100, 100], 100), DAY, "count")).toMatchObject({ status: "normal", z: 0 });
  });

  it("marks a finding as a concern only in the direction that is worse for the series", () => {
    const points = weekly([300, 310, 295, 305, 290, 315], 520);
    const base = { id: "x", label: "X", metric: "engaged_devices_daily", kind: "count" as const, unit: "devices", points };
    expect(scanSeries({ ...base, worse: "down" }, [DAY])[0]).toMatchObject({ status: "anomaly", concern: false });
    expect(scanSeries({ ...base, worse: "up" }, [DAY])[0].concern).toBe(true);
    expect(scanSeries({ ...base, worse: "either" }, [DAY])[0].concern).toBe(true);
  });
});

describe("release comparison", () => {
  const outcome = (failed: number, ok: number, extra: Record<string, number> = {}) => ({ turns_ok: ok, turns_failed: failed, sessions_with_turn: (ok + failed) / 5, sessions_ended_on_failure: failed / 5, tool_calls: 10 * (ok + failed), tool_errors: 0.4 * (ok + failed), ttft_lt_1s: ok, ttft_gte_10s: ok / 50, reports: 400, ...extra });

  it("orders versions numerically and puts a pre-release below its release", () => {
    expect(["0.9.12", "0.10.2", "0.10.10", "0.10.10-pre", "1.0.0"].sort(compareVersions)).toEqual(["0.9.12", "0.10.2", "0.10.10-pre", "0.10.10", "1.0.0"]);
  });

  it("computes the pooled two-proportion z statistic", () => {
    expect(twoProportionZ(120, 1000, 60, 1000)).toBeCloseTo(4.688, 2);
    expect(twoProportionZ(0, 100, 0, 100)).toBe(0);
    expect(twoProportionZ(1, 0, 1, 10)).toBeNull();
  });

  it.each([
    ["a clear increase", [120, 1000, 60, 1000], "regressed"],
    ["a clear decrease", [30, 1000, 80, 1000], "improved"],
    ["a difference that is not significant", [66, 1000, 60, 1000], "no_clear_change"],
    ["a significant but tiny difference", [10_300, 1_000_000, 10_000, 1_000_000], "no_clear_change"],
    ["too few observations on one side", [30, 150, 60, 1000], "insufficient_data"],
  ])("verdict: %s", (_name, numbers, verdict) => {
    const [a, b, c, d] = numbers as number[];
    expect(judge(a, b, c, d).verdict).toBe(verdict);
  });

  it("compares the newest released version with enough volume against the one before", () => {
    const versions = new Map([
      ["0.11.2-pre", outcome(900, 100)],
      ["0.11.1", outcome(240, 1760)],
      ["0.11.0", outcome(500, 9500)],
      ["0.10.9", outcome(60, 940)],
      ["0.12.0", outcome(5, 95, { reports: 30 })],
      ["0.12.1", outcome(500, 500, { reports: 4 })],
    ]);
    const health = new Map([["0.11.1", { flush_ok: 950, flush_failed: 50, reports: 40 }], ["0.11.0", { flush_ok: 9500, flush_failed: 500, reports: 100 }]]);
    const result = compareReleases(versions, health);
    expect(result).toMatchObject({ status: "compared", newest: "0.11.1", previous: "0.11.0" });
    const byId = Object.fromEntries(result.measures.map((measure) => [measure.id, measure]));
    expect(byId.turn_failure).toMatchObject({ verdict: "regressed", newest: { events: 240, total: 2000, rate: 0.12 }, previous: { events: 500, total: 10_000, rate: 0.05 } });
    expect(byId.turn_failure.difference).toBeCloseTo(0.07, 10);
    expect(byId.sessions_ended_on_failure.verdict).toBe("regressed");
    expect(byId.tool_error.verdict).toBe("no_clear_change");
    expect(byId.ttft_slow.verdict).toBe("no_clear_change");
    expect(byId.flush_failure.verdict).toBe("no_clear_change");
    expect(result.versions.map((item) => item.version)).toEqual(["0.12.0", "0.11.2-pre", "0.11.1", "0.11.0", "0.10.9"]);
  });

  it("says so when there is nothing to compare", () => {
    expect(compareReleases(new Map([["0.11.1", outcome(10, 190)]]), new Map())).toMatchObject({ status: "insufficient_data", newest: "0.11.1", previous: null, measures: [] });
    expect(compareReleases(new Map(), new Map()).reason).toContain("No released version");
  });
});

const row = (metric: string, k1: string, k2: string, k3: string, k4: string, value: number): ExactRow => ({ day: "2026-12-10", metric, k1, k2, k3, k4, value });

function struggleInput(): StruggleInput {
  const activation = activationFunnel(new ExactIndex([row("activation", "tui", "interactive", "first_launch", "lt_5m", 500), row("activation", "tui", "interactive", "first_turn_submitted", "lt_5m", 420), row("activation", "tui", "interactive", "first_turn_ok", "lt_5m", 400)]), "2026-12-10", "2026-12-10");
  const models = modelPerformance([
    row("model", "anthropic", "claude-opus-5-5", "0.11.0", "turns_ok", 9500), row("model", "anthropic", "claude-opus-5-5", "0.11.0", "turns_failed", 500), row("model", "anthropic", "claude-opus-5-5", "0.11.0", "reports", 300),
    row("model", "moonshot", "kimi-k3", "0.11.0", "turns_ok", 800), row("model", "moonshot", "kimi-k3", "0.11.0", "turns_failed", 200), row("model", "moonshot", "kimi-k3", "0.11.0", "reports", 60),
    row("model", "xai", "grok-5", "0.11.0", "turns_failed", 900), row("model", "xai", "grok-5", "0.11.0", "reports", 3),
  ]);
  return {
    activation,
    recovery: recoveryRows({ recovered_provider: 300, repeat_failure_provider: 150, unresolved_provider: 100, unresolved_auth: 12 }),
    models,
    legacyModels: null,
    legacyTools: [
      { tool: "bash", stats: { calls: 100_000, errors: 5000, error_rate: 0.05 } },
      { tool: "read", stats: { calls: 100_000, errors: 1000, error_rate: 0.01 } },
      { tool: "secret_tool", stats: { suppressed: true } },
    ],
    shell: summarizeShell({ window_ready: 1000, engine_blocked_view: 80, engine_blocked_recovered: 30 }),
    feedbackNo: [{ prompt: "did_that_fix_it", reason: "wrong_result", label: "Wrong result", count: 34 }, { prompt: "did_that_fix_it", reason: "slow", label: "Too slow", count: 6 }],
    restartLoop: { mean_daily_ids: 6, exits: 150_000, share_of_starts: 0.78, days: 28 },
  };
}

describe("struggle ranking", () => {
  it("scores each item as affected volume times its documented weight and ranks by score", () => {
    const items = rankStruggles(struggleInput());
    for (const item of items) {
      expect(item.weight).toBe(STRUGGLE_WEIGHTS[item.kind]);
      expect(item.score).toBeCloseTo(item.affected * item.weight, 1);
      expect(item.why).toContain(`weight ${item.weight}`);
      expect(item.evidence.length).toBeGreaterThan(0);
    }
    expect(items.map((item) => item.rank)).toEqual(items.map((_, index) => index + 1));
    expect([...items].sort((a, b) => b.score - a.score).map((item) => item.id)).toEqual(items.map((item) => item.id));
    expect(Object.fromEntries(items.map((item) => [item.id, item.score]))).toEqual({
      "activation:first_launch:first_turn_submitted": 1600,
      "shell:engine_blocked": 500,
      "feedback:did_that_fix_it:wrong_result": 340,
      "failure:provider": 250,
      "model:moonshot/kimi-k3": 65.5,
      "legacy:restart_loop": 120,
      "tool:bash": 40,
    });
    expect(items[0].statement).toBe("“First turn submitted” had 80 fewer reports than “First launch” in the period.");
  });

  it("leaves out anything under the minimum volume, suppressed cells and items at or below average", () => {
    const ids = rankStruggles(struggleInput()).map((item) => item.id);
    expect(ids).not.toContain("failure:auth");
    expect(ids).not.toContain("feedback:did_that_fix_it:slow");
    expect(ids).not.toContain("model:xai/grok-5");
    expect(ids).not.toContain("model:anthropic/claude-opus-5-5");
    expect(ids).not.toContain("tool:read");
    expect(ids).not.toContain("tool:secret_tool");
  });

  it("labels the source and confidence of every item and falls back to legacy models without exact ones", () => {
    const input = struggleInput();
    input.models = null;
    input.legacyModels = [
      { provider: "deepseek", model: "deepseek-v4", stats: { turns_ok: 9000, turns_failed: 1000, turns: 10_000, failure_rate: 0.1 } },
      { provider: "anthropic", model: "claude-opus-5-5", stats: { turns_ok: 9900, turns_failed: 100, turns: 10_000, failure_rate: 0.01 } },
      { provider: "xai", model: "grok-5", stats: { suppressed: true } },
    ];
    const items = rankStruggles(input);
    const legacyModel = items.find((item) => item.id === "model:deepseek/deepseek-v4");
    expect(legacyModel).toMatchObject({ source: "legacy", confidence: "low", affected: 450 });
    expect(legacyModel?.statement).toContain("estimated");
    expect(items.find((item) => item.kind === "activation_drop")).toMatchObject({ source: "exact" });
    expect(items.find((item) => item.id === "legacy:restart_loop")?.statement).toBe("About 6 rotating ids a day produced an estimated 150,000 serve exits within a minute of starting in 28 days, equal to 78.0% of all raw starts.");
  });

  it("keeps visible legacy comparisons until an exact model clears the threshold", () => {
    const input = struggleInput();
    input.legacyModels = [
      { provider: "deepseek", model: "deepseek-v4", stats: { turns_ok: 9000, turns_failed: 1000, turns: 10_000, failure_rate: 0.1 } },
      { provider: "anthropic", model: "claude-opus-5-5", stats: { turns_ok: 9900, turns_failed: 100, turns: 10_000, failure_rate: 0.01 } },
    ];
    for (const reports of [19, 20]) {
      input.models = modelPerformance([
        row("model", "xai", "grok-5", "0.11.0", "turns_failed", 900),
        row("model", "xai", "grok-5", "0.11.0", "reports", reports),
      ]);
      const items = rankStruggles(input);
      expect(items.some((item) => item.id === "model:deepseek/deepseek-v4" && item.source === "legacy")).toBe(reports === 19);
      expect(items.some((item) => item.id === "model:xai/grok-5")).toBe(false);
    }
  });

  it("names uncatalogued models for what they are and weights them below catalogued ones", () => {
    const input = struggleInput();
    input.models = null;
    input.legacyModels = [
      { provider: "openai", model: "other", stats: { turns_ok: 300, turns_failed: 700, turns: 1000, failure_rate: 0.7 } },
      { provider: "moonshot", model: "kimi-k3", stats: { turns_ok: 800, turns_failed: 200, turns: 1000, failure_rate: 0.2 } },
      { provider: "anthropic", model: "claude-opus-5-5", stats: { turns_ok: 18_000, turns_failed: 0, turns: 18_000, failure_rate: 0 } },
    ];
    const items = rankStruggles(input);
    const custom = items.find((item) => item.id === "model:openai/other");
    const catalogued = items.find((item) => item.id === "model:moonshot/kimi-k3");
    expect(custom).toMatchObject({ kind: "uncatalogued_excess_failure", weight: 0.2, affected: 655, score: 131 });
    expect(custom?.statement.startsWith("Uncatalogued models reached through openai or a compatible endpoint failed an estimated 70.0% of 1,000 reported turns")).toBe(true);
    expect(catalogued?.statement.startsWith("moonshot / kimi-k3 failed an estimated 20.0% of 1,000 reported turns")).toBe(true);
    expect(custom?.note).toContain("custom and self-hosted models");
    expect(catalogued).toMatchObject({ kind: "model_excess_failure", weight: 1, affected: 155, score: 155, note: null });
    expect((catalogued?.rank as number) < (custom?.rank as number)).toBe(true);
    expect(STRUGGLE_WEIGHTS.uncatalogued_excess_failure).toBeLessThan(STRUGGLE_WEIGHTS.model_excess_failure);
    expect(rankStruggles({ activation: null, recovery: null, models: null, legacyModels: null, legacyTools: null, shell: null, feedbackNo: [], restartLoop: null })).toEqual([]);
  });
});

function trustInput(overrides: Partial<TrustInput> = {}): TrustInput {
  return {
    exactShare: 0.9, samplingStoredShare: 0.99, samplingWeightedShare: 0.01, samplingMeasurable: true, oldSchemaShare: 0.01, restartLoopShare: 0.01,
    flushFailureRate: 0.01, flushAttempts: 1000, ingestRejectRate: 0.001, ingestBatches: 1000, exactLatestDay: "2026-12-19", legacyLatestDay: "2026-12-19", through: "2026-12-19",
    coverage: [{ id: "desktop_shell", label: "Desktop application counters", short: "application", present: true }, { id: "picker", label: "Provider picker counts", short: "picker", present: true }],
    legacyFailed: [], legacyAvailable: true, exactAvailable: true, store: { rows: 400_000, recent_rows: 30_000 }, ...overrides,
  };
}

describe("trust panel", () => {
  it("is good only when every graded item is within its threshold", () => {
    const panel = buildTrust(trustInput());
    expect(panel.grade).toBe("good");
    expect(panel.blockers).toEqual([]);
    expect(panel.items.every((item) => item.status === "good")).toBe(true);
    expect(panel.items.map((item) => item.id)).toEqual(["exact_share", "ae_sampling", "legacy_schema", "restart_loop", "flush_failure", "ingest_rejects", "freshness", "coverage", "sources", "store_size"]);
    expect(panel.items.find((item) => item.id === "store_size")).toMatchObject({ status: "good", display: "400,000 rows, 30,000 dated in the last 7 days", required: false });
    for (const item of panel.items) expect(item.threshold.length).toBeGreaterThan(20);
  });

  it("describes production today as poor and names what causes it", () => {
    const panel = buildTrust(trustInput({ exactShare: 0, samplingStoredShare: 0.87, samplingWeightedShare: 0.14, oldSchemaShare: 0.66, restartLoopShare: 0.78, flushFailureRate: null, flushAttempts: 0, ingestRejectRate: null, ingestBatches: 0, exactLatestDay: null, coverage: [
      { id: "desktop_shell", label: "Desktop application counters", short: "application", present: false },
      { id: "web_shell", label: "Web application counters", short: "web", present: false },
      { id: "picker", label: "Provider picker counts", short: "picker", present: false },
      { id: "feedback", label: "Feedback answers", short: "feedback", present: false },
    ] }));
    expect(panel.grade).toBe("poor");
    expect(panel.blockers).toEqual([
      "no activity is measured exactly yet",
      "14% of stored rows carry a sampling weight",
      "66% of starts come from schema 3 or older",
      "78% of raw starts are restart-loop exits",
      "no application, web, picker or feedback counters are arriving",
    ]);
    expect(panel.items.filter((item) => item.status === "good").every((item) => item.problem === null)).toBe(true);
    expect(panel.items.find((item) => item.id === "flush_failure")?.problem).toBe("client upload failures are not measured yet");
    const byId = Object.fromEntries(panel.items.map((item) => [item.id, item]));
    expect(byId.ae_sampling).toMatchObject({ status: "poor", display: "87.0% stored" });
    expect(byId.flush_failure).toMatchObject({ status: "not_measured", value: null });
    expect(byId.ingest_rejects.status).toBe("not_measured");
    expect(byId.freshness.status).toBe("good");
  });

  it.each([
    ["sampling on watch", { samplingStoredShare: 0.95, exactShare: 0.5 }, "watch", ["only 50% of activity is measured exactly", "1% of stored rows carry a sampling weight"]],
    ["legacy problems once exact covers most activity", { samplingStoredShare: 0.5, oldSchemaShare: 0.9, restartLoopShare: 0.9 }, "good", []],
    ["data two days behind", { exactLatestDay: "2026-12-17", legacyLatestDay: "2026-12-17" }, "poor", ["the newest data is 2 days behind"]],
    ["data one day behind", { exactLatestDay: "2026-12-18", legacyLatestDay: "2026-12-18" }, "watch", ["the newest data is 1 day behind"]],
    ["a failed legacy query", { legacyFailed: ["models"] }, "watch", ["1 legacy query failed"]],
    ["no source at all", { legacyAvailable: false, exactAvailable: false, exactShare: null, exactLatestDay: null, legacyLatestDay: null }, "poor", ["no data has arrived", "neither source is answering"]],
    ["upload failures above ten percent", { flushFailureRate: 0.2 }, "poor", ["20.0% of client uploads fail"]],
    ["only some counters missing", { coverage: [{ id: "desktop_shell", label: "Desktop application counters", short: "application", present: true }, { id: "web_shell", label: "Web application counters", short: "web", present: false }, { id: "feedback", label: "Feedback answers", short: "feedback", present: false }] }, "watch", ["no web or feedback counters are arriving"]],
    ["sampling not exposed by the source", { samplingMeasurable: false, samplingStoredShare: null }, "good", []],
    ["a totals store growing fast", { store: { rows: 900_000, recent_rows: 150_000 } }, "watch", ["the totals store gained 150,000 rows dated in the last 7 days"]],
    ["a totals store flooded in a week", { store: { rows: 900_000, recent_rows: 700_000 } }, "poor", ["the totals store gained 700,000 rows dated in the last 7 days"]],
    ["a very large totals store", { store: { rows: 20_000_000, recent_rows: 10 } }, "poor", ["the totals store holds 20,000,000 rows"]],
    ["a totals store whose size is unknown", { store: null }, "good", []],
  ])("grades %s", (_name, overrides, grade, blockers) => {
    const panel = buildTrust(trustInput(overrides as Partial<TrustInput>));
    expect(panel.grade).toBe(grade);
    expect(panel.blockers).toEqual(blockers);
  });
});

describe("weekly summary", () => {
  const gap = (day: string, k4: string, value: number): ExactRow => ({ day, metric: "activity_gap", k1: "home", k2: "interactive", k3: "engaged", k4, value });
  const ageRow = (day: string, k4: string, value: number): ExactRow => ({ day, metric: "activity_age", k1: "home", k2: "interactive", k3: "engaged", k4, value });
  const feature = (day: string, name: string, value: number): ExactRow => ({ day, metric: "feature", k1: "", k2: "interactive", k3: name, k4: "repeat", value });
  const release = compareReleases(new Map(), new Map());
  const trust = buildTrust(trustInput());

  it("writes plain sentences with numbers for the last complete ISO week", () => {
    const activity = new ExactIndex([
      gap("2026-12-07", "new", 30), gap("2026-12-07", "31", 370), gap("2026-12-09", "2", 200),
      gap("2026-11-30", "new", 40), gap("2026-11-30", "31", 280),
      ageRow("2026-11-30", "0", 40), ageRow("2026-12-07", "7", 10), ageRow("2026-11-23", "0", 50), ageRow("2026-11-30", "7", 20),
    ]);
    const summary = weeklySummary({
      through: "2026-12-16", headlineSource: "exact", activity,
      feature: new ExactIndex([feature("2026-12-08", "agent", 120), feature("2026-12-01", "agent", 80), feature("2026-12-08", "skills", 40), feature("2026-12-01", "skills", 70), feature("2026-12-08", "fleet", 500), feature("2026-12-01", "fleet", 3)]),
      legacyDaily: null, release, legacyRelease: null, struggles: rankStruggles(struggleInput()), trust,
    });
    expect(summary.week).toEqual({ from: "2026-12-07", to: "2026-12-13" });
    expect(summary.previous).toEqual({ from: "2026-11-30", to: "2026-12-06" });
    const text = Object.fromEntries(summary.sections.map((section) => [section.id, section.sentences]));
    expect(text.usage).toEqual([
      "400 devices were engaged in the week of Dec 7 to Dec 13; the week before had 320 (up 25.0%).",
      "30 of them were new devices, against 40 new devices the week before.",
    ]);
    expect(text.retention).toEqual(["Of 40 devices that started in the week of Nov 30, 25.0% (10) were engaged again exactly 7 days later. For the cohort a week earlier it was 40.0% (20 of 50)."]);
    expect(text.features).toEqual(["Repeat use rose most for Agent (sub-agents): 120 repeat device-days, up from 80.", "Repeat use fell most for Skills: 40 repeat device-days, down from 70."]);
    expect(text.release).toEqual(["No released version has 200 completed turns in the period."]);
    expect(text.priorities).toHaveLength(3);
    expect(text.priorities[0].startsWith("1. “First turn submitted” had 80 fewer reports")).toBe(true);
    expect(text.trust).toEqual(["Telemetry trust is good: every checklist item is within its threshold."]);
    expect(summary.text.split("\n")).toHaveLength(6);
    expect(summary.text).not.toMatch(/great|strong|healthy|impressive|significant|undefined|NaN/i);
  });

  it("falls back to legacy daily means, labelled as rotating ids, when there are no exact reports", () => {
    const legacyDaily = ["2026-12-07", "2026-12-08", "2026-11-30"].map((day, index) => ({ day, metric: "legacy_interactive_reach_ids", dim: "all", key: "all", value: [200, 240, 110][index] }));
    const legacyRelease = compareLegacyExits([
      { version: "0.10.5", exit_class: "ok", exits: 9000 }, { version: "0.10.5", exit_class: "error", exits: 900 }, { version: "0.10.5", exit_class: "panic", exits: 100 },
      { version: "0.10.4", exit_class: "ok", exits: 3800 }, { version: "0.10.4", exit_class: "error", exits: 200 },
      { version: "0.10.6-pre", exit_class: "error", exits: 5000 }, { version: "0.10.3", exit_class: "error", exits: 150 },
    ]);
    expect(legacyRelease).toMatchObject({ status: "compared", newest: "0.10.5", previous: "0.10.4", measure: { verdict: "regressed", newest: { events: 1000, total: 10_000, rate: 0.1 }, previous: { events: 200, total: 4000, rate: 0.05 } } });
    expect(compareLegacyExits([{ version: "0.10.5", exit_class: "ok", exits: 9000 }])).toMatchObject({ status: "insufficient_data", newest: "0.10.5", previous: null, measure: null });
    const needsExact = { ...release, reason: "Release comparison needs exact turn outcomes, which arrive with schema 7 clients." };
    const summary = weeklySummary({ through: "2026-12-13", headlineSource: "legacy", activity: null, feature: null, legacyDaily, release: needsExact, legacyRelease, struggles: [], trust: buildTrust(trustInput({ exactShare: 0, restartLoopShare: 0.5 })) });
    const text = Object.fromEntries(summary.sections.map((section) => [section.id, section.sentences]));
    expect(text.usage).toEqual(["Interactive rotating ids averaged 220 a day in the week of Dec 7 to Dec 13; the week before averaged 110 (up 100.0%). These are sampled rows keyed by rotating ids, not people."]);
    expect(text.retention).toEqual(["Retention needs exact schema 7 reports; rotating ids cannot be followed over time."]);
    expect(text.features[0]).toContain("none have arrived");
    expect(text.priorities).toEqual(["Nothing reached the minimum volume to rank this period."]);
    expect(text.release).toEqual([
      "Release comparison needs exact turn outcomes, which arrive with schema 7 clients.",
      "From legacy rows, sampled: in 0.10.5, an estimated 10.0% of terminal sessions ended in an error or a panic (1,000 of 10,000) against 5.0% in 0.10.4: worse.",
    ]);
    expect(text.trust[0]).toBe("Telemetry trust is poor because no activity is measured exactly yet; 50% of raw starts are restart-loop exits.");
  });

  it("is deterministic", () => {
    const input = { through: "2026-12-13", headlineSource: "legacy" as const, activity: null, feature: null, legacyDaily: [], release, legacyRelease: null, struggles: [], trust };
    expect(weeklySummary(input)).toEqual(weeklySummary(input));
  });
});

it("requires enough health reports on both releases even when there are many attempts", () => {
  const outcomes = new Map(["0.10.1", "0.10.2"].map((version) => [version, { reports: 20, turns_ok: 500 }]));
  for (const [before, after] of [[1, 20], [20, 19], [20, 20]]) {
    const health = new Map<string, Record<string, number>>([["0.10.1", { reports: before, flush_ok: 1000 }], ["0.10.2", { reports: after, flush_failed: 1000 }]]);
    const result = compareReleases(outcomes, health);
    expect(result.measures.some((metric) => metric.id === "flush_failure")).toBe(before >= 20 && after >= 20);
  }
});

it("excludes releases with hidden exit classes instead of assuming all other exits succeeded", () => {
  const result = compareLegacyExits([
    { version: "0.10.1", exit_class: "ok", exits: 900 },
    { version: "0.10.2", exit_class: "ok", exits: 800 },
    { version: "0.10.2", exit_class: "error", exits: { suppressed: true } },
  ]);
  expect(result).toMatchObject({ status: "insufficient_data", newest: "0.10.1" });
});
