import { readFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { exactWindow, loadExactData, projectExactData } from "../src/exact-store";
import { activationCounts } from "../src/metrics/activation";
import { dailyActives, dailyNew, dailyReturning, windowActives } from "../src/metrics/activity";
import { addDays, dayRange } from "../src/metrics/days";
import { ExactIndex } from "../src/metrics/exact-index";
import { FEATURES, featureCounts } from "../src/metrics/features";
import { cohortSize, firstWeekReturn, pooledRetention, returnedOnDay } from "../src/metrics/retention";
import type { ExactRow, Track } from "../src/metrics/types";
import { buildOverview } from "../src/overview";
import * as ledger from "./support/ledger.mjs";
import { factKey, pack, simulate } from "./support/simulate.mjs";
import { asD1, openDatabase } from "./support/sqlite-d1.mjs";
import { OUTCOME_OS_COUNTERS, SHELL_OS_COUNTERS, createMemorySink, tallyBatch, writeRows } from "./support/tally.mjs";

const SMALL = { days: 84, preexisting: 140, arrivalsPerDay: 9, automationDevices: 14, ciPerDay: 6, devDevices: 4, internalDevices: 4, serviceDevices: 6 };
const HOME: Track = { scope: "home", runClass: "interactive", level: "engaged" };
const TRACKS: Track[] = [
  HOME,
  { scope: "home", runClass: "interactive", level: "launch" },
  { scope: "tui", runClass: "interactive", level: "engaged" },
  { scope: "desktop", runClass: "interactive", level: "engaged" },
  { scope: "home", runClass: "automation", level: "engaged" },
  { scope: "home", runClass: "ci", level: "launch" },
];
const key = (track: Track) => `${track.scope}|${track.level}|${track.runClass}`;

function secondDayOn(truth: { history: Map<string, Map<number, number[]>>; dayIndex: Map<string, number>; inCohort(device: number, first: number): boolean }, cohortDay: string, day: string): number {
  const start = truth.dayIndex.get(cohortDay) as number;
  const target = truth.dayIndex.get(day) as number;
  let total = 0;
  for (const [device, list] of truth.history.get(key(HOME)) ?? []) {
    if (list[0] === start && list[1] === target && truth.inCohort(device, start)) total += 1;
  }
  return total;
}

interface Batch {
  events: Record<string, unknown>[];
  [field: string]: unknown;
}

function run(options: Record<string, unknown>) {
  const sink = createMemorySink();
  const batches: Batch[] = [];
  const simulation = simulate(options, {
    accept(batch: Batch, day: string) {
      batches.push(batch);
      sink.accept(batch, day);
    },
  });
  const rows = sink.rows() as ExactRow[];
  return { simulation, rows, index: new ExactIndex(rows), batches };
}

describe("reference ledger", () => {
  it("reproduces every published vector", () => {
    const vectors = JSON.parse(readFileSync(new URL("./support/vectors.json", import.meta.url), "utf8"));
    expect(vectors.length).toBeGreaterThan(6);
    for (const vector of vectors) {
      const state = ledger.newLedger({ preexisting: vector.preexisting });
      const sends: unknown[] = [];
      for (const step of vector.steps) {
        if (step.op === "active") ledger.markActive(state, step);
        else if (step.op === "feature") ledger.markFeature(state, step);
        else if (step.op === "stage") ledger.markStage(state, step);
        else if (step.op === "failedTurn") ledger.noteFailedTurn(state, step);
        else if (step.op === "feedback") ledger.queueFeedback(state, step);
        else {
          const { events, taken } = ledger.takePending(state, step);
          const health = ledger.takeHealth(state);
          sends.push({ surface: step.surface, today: step.today, ok: step.ok, events: structuredClone(events), health: structuredClone(health) });
          if (step.ok) {
            ledger.acknowledge(state, taken);
            if (health) ledger.clearHealth(state, health);
          } else ledger.failed(state);
        }
      }
      expect(sends, vector.name).toEqual(vector.sends);
    }
  });
});

describe("simulated population, no permanent loss", () => {
  let world: ReturnType<typeof run>;
  beforeAll(() => {
    world = run(SMALL);
  }, 60_000);

  it("exercises failed sends and late facts without expiring any", () => {
    const { stats } = world.simulation;
    expect(stats.sends_failed).toBeGreaterThan(50);
    expect(stats.facts_expired).toBe(0);
    const late = world.batches.flatMap((batch) => batch.events).filter((event) => typeof event.days_ago === "number" && event.days_ago > 0);
    expect(late.length).toBeGreaterThan(50);
    expect(Math.max(...late.map((event) => event.days_ago as number))).toBeLessThanOrEqual(7);
  });

  it("emits strictly contract-shaped schema 7 batches with no stable identifier", () => {
    const envelope = ["app_version", "arch", "events", "git_sha", "install_id", "libc", "notice_version", "os", "schema_version", "sent_at", "surface", "tty"];
    const surfaces = new Set(["tui", "exec", "serve", "mcp-server", "desktop", "web-app", "vscode-extension"]);
    const ids = new Set<string>();
    for (const batch of world.batches) {
      expect(Object.keys(batch).sort()).toEqual(envelope);
      expect(batch).toMatchObject({ schema_version: 7, notice_version: 9, git_sha: null, arch: "other", libc: "none", tty: false });
      expect(String(batch.install_id)).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
      expect(String(batch.sent_at)).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/);
      expect(surfaces.has(String(batch.surface))).toBe(true);
      expect(batch.events.length).toBeGreaterThanOrEqual(1);
      expect(batch.events.length).toBeLessThanOrEqual(32);
      const count = (name: string) => batch.events.filter((event) => event.event === name).length;
      for (const single of ["outcome_usage", "provider_picker_usage", "shell_usage", "client_health"]) expect(count(single)).toBeLessThanOrEqual(1);
      expect(count("model_outcome")).toBeLessThanOrEqual(16);
      expect(count("feedback_response")).toBeLessThanOrEqual(4);
      if (count("shell_usage") > 0) expect(["desktop", "web-app"]).toContain(batch.surface);
      if (count("provider_picker_usage") > 0) expect(["tui", "desktop", "web-app"]).toContain(batch.surface);
      for (const event of batch.events) {
        if (event.event === "feedback_response") expect(Object.keys(event).sort()).toEqual(["answer", "event", "prompt", "reason"]);
        if (event.event === "activity_day") {
          expect(Object.keys(event).sort()).toEqual(["age_days", "days_ago", "event", "gap_days", "level", "run_class", "scope"]);
          expect(event.age_days === 0).toBe(event.gap_days === null);
        }
      }
      ids.add(String(batch.install_id));
    }
    expect(ids.size).toBe(world.batches.length);
  });

  it("never repeats a fact in a batch, keeps gap within age and every counter within the cap", () => {
    const windowOnly = new Set(["activation", "shell_usage", "feedback_response", "provider_picker_usage"]);
    let split = 0;
    for (const batch of world.batches) {
      const keys = batch.events.map((event) => factKey(event)).filter((key) => key !== null);
      expect(new Set(keys).size, JSON.stringify(keys)).toBe(keys.length);
      for (const event of batch.events) {
        if (event.event === "activity_day" && event.gap_days !== null) expect(event.gap_days as number).toBeLessThanOrEqual(event.age_days as number);
        if (typeof event.days_ago === "number") expect(event.days_ago).toBeLessThanOrEqual(7);
        if (event.counters) {
          const counters = Object.entries(event.counters as Record<string, number>);
          expect(counters.filter(([, value]) => !Number.isInteger(value) || value < 0 || value > 1_000_000)).toEqual([]);
        }
      }
      if (batch.surface === "desktop" || batch.surface === "web-app") {
        const kinds = new Set(batch.events.map((event) => windowOnly.has(String(event.event))));
        expect(kinds.size, "application window and Engine facts travel in separate batches").toBe(1);
        if (kinds.has(true)) split += 1;
      }
      const personal = batch.events.some((event) => ["shell_usage", "feedback_response", "provider_picker_usage"].includes(String(event.event)));
      if (personal) expect(batch.events.every((event) => event.run_class === undefined || event.run_class === "interactive")).toBe(true);
    }
    expect(split).toBeGreaterThan(100);
  });

  it("splits facts that would repeat into separate batches when packing", () => {
    const day = (ago: number) => ({ event: "activity_day", scope: "home", level: "engaged", run_class: "interactive", days_ago: ago, gap_days: 1, age_days: 9 });
    const model = (name: string) => ({ event: "model_outcome", provider: "anthropic", model: name, counters: {} });
    const answer = { event: "feedback_response", prompt: "did_that_fix_it", answer: "yes", reason: null };
    const packed = pack([day(0), day(1), day(0), model("a"), model("a"), model("b"), { event: "outcome_usage" }, { event: "outcome_usage" }, answer, answer, answer, answer, answer]);
    for (const events of packed) {
      const keys = events.map((event: Record<string, unknown>) => factKey(event)).filter((key: string | null) => key !== null);
      expect(new Set(keys).size).toBe(keys.length);
      expect(events.filter((event: Record<string, unknown>) => event.event === "feedback_response").length).toBeLessThanOrEqual(4);
      expect(events.length).toBeLessThanOrEqual(32);
    }
    expect(packed.flat()).toHaveLength(13);
    expect(packed.map((events: unknown[]) => events.length)).toEqual([2, 2, 3, 5, 1]);
    expect(pack(Array.from({ length: 70 }, (_, index) => day(index))).map((events: unknown[]) => events.length)).toEqual([32, 32, 6]);
  });

  it("reproduces true daily, rolling 7/28/30-day, new and returning devices exactly", () => {
    const { truth, days } = world.simulation;
    let checked = 0;
    for (const track of TRACKS) {
      for (const day of days) {
        expect(dailyActives(world.index, track, day), `${key(track)} ${day}`).toBe(truth.daily(key(track), day));
        expect(dailyNew(world.index, track, day), `new ${key(track)} ${day}`).toBe(truth.newOn(key(track), day));
        expect(dailyReturning(world.index, track, day)).toBe(truth.daily(key(track), day) - truth.newOn(key(track), day));
        for (const size of [7, 28, 30, 31]) {
          expect(windowActives(world.index, track, day, size), `${size}d ${key(track)} ${day}`).toBe(truth.window(key(track), day, size));
        }
        checked += 1;
      }
    }
    expect(checked).toBe(TRACKS.length * days.length);
    expect(truth.window(key(HOME), days[days.length - 1], 28)).toBeGreaterThan(300);
  });

  it("reproduces true Day-N retention and first-week return for every cohort, upgrading devices included", () => {
    const { truth, days } = world.simulation;
    const last = days[days.length - 1];
    const upgradeDays = days.filter((day) => truth.upgradingStarted(key(HOME), day) > 0);
    expect(upgradeDays.length).toBeGreaterThan(5);
    expect(upgradeDays.reduce((total, day) => total + truth.upgradingStarted(key(HOME), day, 1), 0)).toBeGreaterThan(10);
    let cohorts = 0;
    for (const cohortDay of days) {
      for (let n = 0; n <= 30; n += 1) {
        if (addDays(cohortDay, n) > last) break;
        const expected = truth.retention(key(HOME), cohortDay, n);
        expect(cohortSize(world.index, HOME, cohortDay)).toBe(expected.cohort);
        expect(returnedOnDay(world.index, HOME, cohortDay, n), `${cohortDay} day ${n}`).toBe(expected.returned);
      }
      if (addDays(cohortDay, 7) <= last) {
        const expected = truth.firstWeekReturn(key(HOME), cohortDay);
        expect(firstWeekReturn(world.index, HOME, cohortDay, cohortDay, last), cohortDay).toMatchObject(expected);
        cohorts += expected.cohort;
      }
    }
    expect(cohorts).toBeGreaterThan(300);
    const pooled = pooledRetention(world.index, HOME, days[0], last, last);
    for (const n of [1, 7, 30]) {
      let cohort = 0;
      let returned = 0;
      let cohortDays = 0;
      for (const day of days) {
        if (addDays(day, n) > last) continue;
        const expected = truth.retention(key(HOME), day, n);
        cohort += expected.cohort;
        returned += expected.returned;
        cohortDays += 1;
      }
      expect(pooled[n]).toEqual({ n, cohort, returned, rate: returned / cohort, cohort_days: cohortDays });
      expect(cohort).toBeGreaterThan(100);
    }
    expect(pooled[30].cohort_days).toBe(days.length - 30);
  });

  it("keeps devices that existed before the schema 7 client out of every cohort, and counts a surface they adopt much later as new", () => {
    const { truth, days } = world.simulation;
    const [first, last] = [days[0], days[days.length - 1]];
    const existing = truth.preexisting.size;
    expect(existing).toBeGreaterThan(100);
    const measuredNew = world.index.sum("activity_gap", first, last, (row) => row.k1 === "home" && row.k2 === "interactive" && row.k3 === "engaged" && row.k4 === "new");
    const cohortTotal = world.index.sum("activity_age", first, last, (row) => row.k1 === "home" && row.k2 === "interactive" && row.k3 === "engaged" && row.k4 === "0");
    expect(cohortTotal).toBe(measuredNew);
    expect(measuredNew).toBe(days.reduce((total, day) => total + truth.newOn(key(HOME), day), 0));
    expect(truth.lateTracksOnExistingDevices(key(HOME))).toBe(0);
    expect(truth.lateTracksOnExistingDevices("desktop|engaged|interactive")).toBeGreaterThan(3);
    expect(world.index.sum("activity_first_return", first, last, (row) => row.k1 === "home" && row.k2 === "interactive" && row.k3 === "engaged")).toBe(
      days.reduce((total, day) => {
        const index = days.indexOf(day);
        let count = 0;
        for (const cohortDay of days.slice(Math.max(0, index - 30), index)) {
          const expected = truth.retention(key(HOME), cohortDay, 0);
          if (expected.cohort === 0) continue;
          count += secondDayOn(truth, cohortDay, day);
        }
        return total + count;
      }, 0),
    );
  });

  it("reproduces true activation counts and feature use", () => {
    const { truth, days } = world.simulation;
    const [first, last] = [days[0], days[days.length - 1]];
    for (const runClass of ["interactive", "automation", "ci"]) {
      const counts = activationCounts(world.index, first, last, runClass);
      for (const stage of ["first_launch", "model_ready", "first_turn_submitted", "first_turn_ok"] as const) {
        expect(counts[stage], `${runClass} ${stage}`).toBe(truth.stage(runClass, stage, first, last));
      }
    }
    expect(activationCounts(world.index, first, last, "interactive").first_turn_ok).toBeGreaterThan(300);
    const mid = days[40];
    expect(activationCounts(world.index, mid, last, "interactive").first_launch).toBe(truth.stage("interactive", "first_launch", mid, last));
    for (const feature of FEATURES) {
      const counts = featureCounts(world.index, first, last, "interactive", feature);
      for (const stage of ["first", "repeat", "returning"] as const) expect(counts[stage], `${feature} ${stage}`).toBe(truth.feature("interactive", feature, stage, first, last));
    }
  });

  it("keeps delivered sums exact and shows what failed sends cost", () => {
    const { truth, days } = world.simulation;
    const [first, last] = [days[0], days[days.length - 1]];
    for (const counter of ["turns_ok", "turns_failed", "sessions", "tool_calls"]) {
      const measured = world.index.sum("outcome", first, last, (row) => row.k2 === "interactive" && row.k4 === counter);
      expect(measured).toBe(truth.sum("delivered", "outcome", "interactive", counter, first, last));
      expect(measured).toBeLessThan(truth.sum("generated", "outcome", "interactive", counter, first, last));
    }
    const sessions = world.index.sum("outcome", first, last, (row) => row.k4 === "sessions");
    expect(world.index.sum("outcome", first, last, (row) => row.k4 === "reports")).toBe(sessions);
    let answers = 0;
    for (const [id, generated] of truth.generated as Map<string, number>) {
      if (!id.startsWith("feedback|")) continue;
      const [, prompt, answer] = id.split("|");
      expect(world.index.sum("feedback", first, last, (row) => row.k2 === prompt && row.k3 === answer), id).toBe(generated);
      expect(truth.delivered.get(id)).toBe(generated);
      answers += generated;
    }
    expect(answers).toBeGreaterThan(50);
  });

  it("gives the same answers through SQL projections as through raw rows", async () => {
    const database = openDatabase();
    writeRows(database, world.rows);
    const last = world.simulation.days[world.simulation.days.length - 1];
    for (const days of [7, 28]) {
      const window = exactWindow(last, days);
      const viaSql = await loadExactData(asD1(database, { readOnly: true }), window);
      const viaRows = projectExactData(world.rows, window);
      const sorted = (rows: ExactRow[]) => rows.map((row) => [row.day, row.metric, row.k1, row.k2, row.k3, row.k4, row.value].join("|")).sort();
      for (const name of Object.keys(viaRows) as (keyof typeof viaRows)[]) expect(sorted(viaSql[name]), name).toEqual(sorted(viaRows[name]));
      const now = new Date(`${addDays(last, 1)}T12:00:00Z`);
      const overview = buildOverview({ now, days, exact: viaSql, exactError: null, legacy: null, legacyError: null, annotations: [] });
      expect(overview.data_through).toBe(last);
      expect(overview.headline.exact.find((metric) => metric.id === "engaged_devices_28d")?.value).toBe(world.simulation.truth.window(key(HOME), last, 28));
      expect(overview.headline.exact.find((metric) => metric.id === "engaged_devices_7d")?.value).toBe(world.simulation.truth.window(key(HOME), last, 7));
      expect(overview.series.days[overview.series.days.length - 1].exact?.engaged).toBe(world.simulation.truth.daily(key(HOME), last));
    }
  });

  it("finds the simulated release regression", () => {
    const { release, days } = world.simulation;
    const last = days[days.length - 1];
    const overview = buildOverview({ now: new Date(`${addDays(last, 1)}T12:00:00Z`), days: 28, exact: projectExactData(world.rows, exactWindow(last, 28)), exactError: null, legacy: null, legacyError: null, annotations: [] });
    expect(overview.release).toMatchObject({ status: "compared", newest: release.version, previous: release.previous });
    expect(overview.release.measures.find((measure) => measure.id === "turn_failure")?.verdict).toBe("regressed");
    expect(overview.release.measures.find((measure) => measure.id === "tool_error")?.verdict).toBe("no_clear_change");
    const flagged = overview.anomalies.flagged.map((finding) => finding.id);
    expect(flagged).toContain("turn_failure_rate");
    expect(overview.anomalies.markers.filter((marker) => marker.id === "turn_failure_rate").every((marker) => marker.day >= release.day)).toBe(true);
    expect(overview.annotations).toContainEqual({ day: release.day, kind: "release", label: `v${release.version}`, derived: true });
    expect(overview.weekly_summary.text).toContain(release.version);
  });
});

describe("simulated population with sends lost for more than 7 days", () => {
  it("never overcounts devices and reports how large the undercount is", () => {
    const world = run({ ...SMALL, mode: "lossy" });
    const { truth, days, stats } = world.simulation;
    expect(stats.facts_expired).toBeGreaterThan(100);
    const settled = days.slice(31);
    const bias = { daily: [] as number[], week: [] as number[], month: [] as number[] };
    for (const day of settled) {
      const pairs: [keyof typeof bias, number, number][] = [
        ["daily", dailyActives(world.index, HOME, day), truth.daily(key(HOME), day)],
        ["week", windowActives(world.index, HOME, day, 7), truth.window(key(HOME), day, 7)],
        ["month", windowActives(world.index, HOME, day, 28), truth.window(key(HOME), day, 28)],
      ];
      for (const [name, measured, actual] of pairs) {
        expect(measured, `${name} ${day}`).toBeLessThanOrEqual(actual);
        bias[name].push((measured - actual) / actual);
      }
    }
    const mean = (values: number[]) => values.reduce((sum, value) => sum + value, 0) / values.length;
    const lostShare = stats.facts_expired / (world.index.sum("activity_gap", days[0], days[days.length - 1]) + stats.facts_expired);
    expect(mean(bias.daily)).toBeLessThan(0);
    expect(mean(bias.daily)).toBeGreaterThan(-0.2);
    expect(mean(bias.month)).toBeGreaterThan(-0.2);
    expect(Math.abs(mean(bias.month))).toBeLessThanOrEqual(Math.abs(mean(bias.daily)) + 0.02);
    expect(lostShare).toBeGreaterThan(0.01);
    const last = days[days.length - 1];
    const clean = days.filter((day) => addDays(day, 7) <= last);
    let cohort = 0;
    let returned = 0;
    let measuredCohort = 0;
    let measuredReturned = 0;
    for (const day of clean) {
      const expected = truth.retention(key(HOME), day, 7);
      cohort += expected.cohort;
      returned += expected.returned;
      measuredCohort += cohortSize(world.index, HOME, day);
      measuredReturned += returnedOnDay(world.index, HOME, day, 7);
    }
    expect(measuredCohort).toBeLessThanOrEqual(cohort);
    expect(Math.abs(measuredReturned / measuredCohort - returned / cohort)).toBeLessThan(0.05);
    expect(mean(bias.week)).toBeLessThan(0);
  }, 60_000);
});

describe("contract tally", () => {
  it("writes the documented rows for one batch", () => {
    const rows = tallyBatch(
      {
        schema_version: 7, notice_version: 9, sent_at: "2026-12-10T10:00:00Z", install_id: "x", app_version: "0.11.1-beta.2", git_sha: null,
        surface: "desktop", os: "macos", arch: "other", libc: "none", tty: false,
        events: [
          { event: "activity_day", scope: "home", level: "engaged", run_class: "interactive", days_ago: 2, gap_days: 3, age_days: 3 },
          { event: "activity_day", scope: "surface", level: "engaged", run_class: "interactive", days_ago: 0, gap_days: null, age_days: 0 },
          { event: "shell_usage", counters: { window_ready: 2, message_sent: 0 } },
          { event: "model_outcome", provider: "anthropic", model: "claude-opus-5-5", counters: { turns_ok: 4, turns_failed: 0 } },
        ],
      },
      "2026-12-10",
    ) as ExactRow[];
    const find = (metric: string, k4: string, day = "2026-12-10") => rows.find((row) => row.metric === metric && row.k4 === k4 && row.day === day);
    expect(find("activity_gap", "3", "2026-12-08")).toMatchObject({ k1: "home", k2: "interactive", k3: "engaged", value: 1 });
    expect(find("activity_first_return", "3", "2026-12-08")).toBeDefined();
    expect(find("activity_version", "", "2026-12-08")).toMatchObject({ k1: "0.11.1-pre" });
    expect(find("activity_gap", "new")).toMatchObject({ k1: "desktop" });
    expect(find("shell", "window_ready")).toMatchObject({ k1: "desktop", k2: "", k3: "0.11.1-pre", value: 2 });
    expect(find("shell", "reports")).toMatchObject({ value: 1 });
    expect(find("shell_os", "window_ready")).toMatchObject({ k1: "desktop", k2: "macos", k3: "" });
    expect(find("shell_os", "reports")).toMatchObject({ value: 1 });
    expect(find("shell", "message_sent")).toBeUndefined();
    expect(find("model", "reports")).toMatchObject({ k1: "anthropic", k2: "claude-opus-5-5", value: 1 });
    expect(find("ingest", "events")).toMatchObject({ k1: "7", value: 4 });
  });

  it("keeps only the nine listed counters per operating system and closes keys on write", () => {
    expect(OUTCOME_OS_COUNTERS).toHaveLength(9);
    expect(SHELL_OS_COUNTERS).toHaveLength(9);
    const batch = {
      schema_version: 7, notice_version: 9, sent_at: "2026-12-10T10:00:00Z", install_id: "x", app_version: "3.4.5", git_sha: null,
      surface: "desktop", os: "linux", arch: "other", libc: "none", tty: false,
      events: [
        { event: "outcome_usage", run_class: "interactive", counters: { sessions: 1, turns_ok: 5, ttft_lt_1s: 5, auto_retries: 2, tool_errors: 1 } },
        { event: "shell_usage", counters: { window_ready: 1, reply_ok: 3, settings_opened: 2, reply_wait_lt_10s: 3 } },
        { event: "model_outcome", provider: "acme-cloud", model: "private-tuned-7", counters: { turns_ok: 5 } },
      ],
    };
    const open = tallyBatch(batch, "2026-12-10") as ExactRow[];
    const counters = (rows: ExactRow[], metric: string) => rows.filter((row) => row.metric === metric).map((row) => row.k4).sort();
    expect(counters(open, "outcome_os")).toEqual(["reports", "sessions", "tool_errors", "turns_ok"]);
    expect(counters(open, "outcome")).toEqual(["auto_retries", "reports", "sessions", "tool_errors", "ttft_lt_1s", "turns_ok"]);
    expect(counters(open, "shell_os")).toEqual(["reply_ok", "reports", "window_ready"]);
    expect(counters(open, "shell")).toEqual(["reply_ok", "reply_wait_lt_10s", "reports", "settings_opened", "window_ready"]);
    const lists = { releasedLines: new Set(["0.11"]), providers: new Set(["anthropic"]), models: new Set(["claude-opus-5-5"]) };
    const closedRows = tallyBatch(batch, "2026-12-10", lists as never) as ExactRow[];
    expect(closedRows.find((row) => row.metric === "model" && row.k4 === "turns_ok")).toMatchObject({ k1: "other", k2: "other", k3: "other", value: 5 });
    expect(closedRows.find((row) => row.metric === "outcome" && row.k4 === "turns_ok")).toMatchObject({ k3: "other" });
    expect(JSON.stringify(closedRows)).not.toMatch(/acme-cloud|private-tuned|3\.4\.5/);
  });
});
