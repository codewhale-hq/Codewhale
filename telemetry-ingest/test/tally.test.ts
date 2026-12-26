import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { MODEL_IDS, PROVIDER_IDS } from "../src/catalog.generated";
import {
  HEALTH_COUNTER_FIELDS,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OUTCOME_COUNTER_FIELDS,
  OUTCOME_OS_COUNTER_FIELDS,
  SHELL_COUNTER_FIELDS,
  SHELL_OS_COUNTER_FIELDS,
  validateBatch,
  type LocalBatch,
  type LocalEvent,
} from "../src/schema";
import {
  OTHER_KEY,
  REPORTS_KEY,
  TALLY_METRICS,
  TALLY_ROWS_PER_STATEMENT,
  closedModel,
  closedProvider,
  closedVersion,
  parseVersionLines,
  reducedVersion,
  shiftDay,
  tallyIncrements,
  tallySql,
  utcDay,
  writeTally,
  type Increment,
} from "../src/tally";
import { LOCAL_VERSION_LINES, fakeTally, tallyKey } from "./support";

const DAY = "2026-12-20";
const LINES = parseVersionLines(LOCAL_VERSION_LINES);
const golden = (): LocalBatch =>
  JSON.parse(readFileSync(new URL("./golden/local-aggregates-v7.json", import.meta.url), "utf8"));
const sample = <Name extends LocalEvent["event"]>(name: Name) =>
  golden().events.find((event) => event.event === name) as Extract<LocalEvent, { event: Name }>;
const batchOf = (events: LocalEvent[], overrides: Partial<LocalBatch> = {}): LocalBatch => {
  const batch = { ...golden(), ...overrides, events } as LocalBatch;
  const result = validateBatch(batch);
  expect(result.ok ? "accepted" : result.reason).toBe("accepted");
  return batch;
};
const tally = (batch: LocalBatch, day = DAY): Increment[] => tallyIncrements(batch, day, LINES);
const row = (day: string, metric: string, k1: string, k2: string, k3: string, k4: string, value: number): Increment =>
  ({ day, metric, k1, k2, k3, k4, value });
const ingest = (events: number, day = DAY): Increment[] => [
  row(day, "ingest", "7", "", "", "batches", 1),
  row(day, "ingest", "7", "", "", "events", events),
];
const only = (metric: string, increments: Increment[]): Increment[] =>
  increments.filter((increment) => increment.metric === metric);
const nonZero = <Field extends string>(fields: readonly Field[], counters: Record<Field, number>): Field[] =>
  fields.filter((field) => counters[field] !== 0);

describe("day and version reduction", () => {
  it("takes the receipt day in UTC", () => {
    expect(utcDay(new Date("2026-12-20T23:59:59Z"))).toBe("2026-12-20");
    expect(utcDay(new Date("2026-12-21T00:00:00Z"))).toBe("2026-12-21");
    expect(utcDay(new Date("2026-12-20T20:30:00-05:00"))).toBe("2026-12-21");
  });

  it.each([
    ["2026-12-20", 0, "2026-12-20"],
    ["2026-12-20", 7, "2026-12-13"],
    ["2026-12-02", 3, "2026-11-29"],
    ["2026-12-01", 1, "2026-11-30"],
    ["2027-01-03", 7, "2026-12-27"],
    ["2027-01-01", 1, "2026-12-31"],
    ["2028-03-01", 1, "2028-02-29"],
    ["2027-03-01", 1, "2027-02-28"],
  ])("shifts %s back %i days to %s", (day, daysAgo, expected) => {
    expect(shiftDay(day, daysAgo)).toBe(expected);
  });

  it.each([
    ["0.10.5", "0.10.5"],
    ["0.10.5-rc.1", "0.10.5-pre"],
    ["0.10.5-beta", "0.10.5-pre"],
    ["1.0.0-0.3.7", "1.0.0-pre"],
    ["12.34.56", "12.34.56"],
  ])("reduces %s to %s", (version, expected) => {
    expect(reducedVersion(version)).toBe(expected);
  });
});

describe("closed keys", () => {
  it("reads the released lines from a comma-separated list and ignores anything else", () => {
    expect([...parseVersionLines("0.10,0.11")]).toEqual(["0.10", "0.11"]);
    expect([...parseVersionLines(" 0.10 , 1.0,99.999 ")]).toEqual(["0.10", "1.0", "99.999"]);
    expect([...parseVersionLines("0.10,0.10")]).toEqual(["0.10"]);
    for (const value of [undefined, "", " ", ",", "0", "0.10.5", "v0.10", "0.x", "00.10", "0.010", "100.1", "1.1000", "*", "0.10;0.11"]) {
      expect([...parseVersionLines(value)], String(value)).toEqual([]);
    }
  });

  it.each([
    ["0.10.5", "0.10.5"],
    ["0.10.0-rc.1", "0.10.0-pre"],
    ["0.11.999", "0.11.999"],
    ["0.9.12", "other"],
    ["0.12.0", "other"],
    ["1.10.5", "other"],
    ["10.10.5", "other"],
    ["99.999.999-x", "other"],
  ])("stores version %s as %s", (version, expected) => {
    expect(closedVersion(version, LINES)).toBe(expected);
  });

  it("stores every version as other when no line is configured", () => {
    for (const lines of [parseVersionLines(undefined), parseVersionLines(""), new Set<string>()]) {
      expect(closedVersion("0.10.5", lines)).toBe("other");
    }
    const increments = tallyIncrements(golden(), DAY);
    expect(JSON.stringify(increments)).not.toContain("0.10.5");
    expect(new Set(increments.filter((item) => item.metric === "outcome").map((item) => item.k3))).toEqual(new Set(["other"]));
  });

  it("uses other for an unlisted version in every metric that keys by version", () => {
    const increments = tally(batchOf(golden().events, { app_version: "0.12.3" }));
    expect(JSON.stringify(increments)).not.toContain("0.12.3");
    const keyed = (metric: string) => [...new Set(only(metric, increments).map((item) => (metric === "activity_version" ? item.k1 : item.k3)))];
    for (const metric of ["activity_version", "outcome", "model", "shell", "health"]) {
      expect(keyed(metric), metric).toEqual([OTHER_KEY]);
    }
  });

  it("stores a known provider id lowercased and anything else as other", () => {
    expect(PROVIDER_IDS.size).toBe(52);
    for (const id of PROVIDER_IDS) expect(closedProvider(id)).toBe(id);
    expect(closedProvider("siliconflow-CN")).toBe("siliconflow-cn");
    expect(closedProvider("modelstudio-coding-plan-anthropic")).toBe("modelstudio-coding-plan-anthropic");
    for (const value of ["acme-internal-gw", "db01-corp-example", "other", "open-ai", "anthropic2", ""]) {
      expect(closedProvider(value), value).toBe(OTHER_KEY);
    }
  });

  it("stores a bundled catalog model id and anything else as other", () => {
    expect(MODEL_IDS.size).toBeGreaterThan(100);
    for (const id of MODEL_IDS) expect(closedModel(id)).toBe(id);
    for (const value of ["acme-private-model-v2", "someone@example.com", "users/someone/private-repo", "other", "claude-opus-5-5x", ""]) {
      expect(closedModel(value), value).toBe(OTHER_KEY);
    }
  });
});

describe("one case per metric row", () => {
  it("activity_gap adds one per activity_day under home or the surface", () => {
    const home = sample("activity_day");
    const increments = tally(batchOf([
      home,
      { ...home, scope: "surface", gap_days: 31, age_days: 31 },
      { ...home, level: "launch", run_class: "ci", gap_days: null, age_days: 0 },
    ], { surface: "tui" }));
    expect(only("activity_gap", increments)).toEqual([
      row(DAY, "activity_gap", "home", "interactive", "engaged", "3", 1),
      row(DAY, "activity_gap", "tui", "interactive", "engaged", "31", 1),
      row(DAY, "activity_gap", "home", "ci", "launch", "new", 1),
    ]);
  });

  it("activity_age adds one per activity_day with the age as the last key", () => {
    const home = sample("activity_day");
    const increments = tally(batchOf([
      home,
      { ...home, scope: "surface", gap_days: null, age_days: 0 },
      { ...home, scope: "surface", level: "launch", gap_days: 31, age_days: 31 },
    ], { surface: "web-app" }));
    expect(only("activity_age", increments)).toEqual([
      row(DAY, "activity_age", "home", "interactive", "engaged", "12", 1),
      row(DAY, "activity_age", "web-app", "interactive", "engaged", "0", 1),
      row(DAY, "activity_age", "web-app", "interactive", "launch", "31", 1),
    ]);
  });

  it("activity_first_return adds one when the gap equals the age, up to 30 days", () => {
    const home = sample("activity_day");
    const increments = tally(batchOf([
      { ...home, gap_days: 1, age_days: 1 },
      { ...home, scope: "surface", gap_days: 30, age_days: 30 },
      { ...home, run_class: "automation", gap_days: 31, age_days: 31 },
      { ...home, run_class: "service", gap_days: null, age_days: 0 },
      { ...home, run_class: "ci", gap_days: 3, age_days: 12 },
      { ...home, run_class: "dev", gap_days: 7, age_days: 7 },
    ], { surface: "exec" }));
    expect(only("activity_first_return", increments)).toEqual([
      row(DAY, "activity_first_return", "home", "interactive", "engaged", "1", 1),
      row(DAY, "activity_first_return", "exec", "interactive", "engaged", "30", 1),
      row(DAY, "activity_first_return", "home", "dev", "engaged", "7", 1),
    ]);
  });

  it("activity_version adds one per home-scope activity_day under the reduced version", () => {
    const home = sample("activity_day");
    const increments = tally(batchOf([
      home, { ...home, scope: "surface" }, { ...home, level: "launch", run_class: "service" },
    ], { app_version: "0.11.0-rc.2" }));
    expect(only("activity_version", increments)).toEqual([
      row(DAY, "activity_version", "0.11.0-pre", "interactive", "engaged", "", 1),
      row(DAY, "activity_version", "0.11.0-pre", "service", "launch", "", 1),
    ]);
  });

  it("activity_os adds one per home-scope activity_day under the operating system", () => {
    const home = sample("activity_day");
    const increments = tally(batchOf([
      home, { ...home, scope: "surface" }, { ...home, run_class: "automation" },
    ], { os: "linux" }));
    expect(only("activity_os", increments)).toEqual([
      row(DAY, "activity_os", "linux", "interactive", "engaged", "", 1),
      row(DAY, "activity_os", "linux", "automation", "engaged", "", 1),
    ]);
  });

  it("activation adds one per stage report", () => {
    const increments = tally(batchOf([
      { event: "activation", stage: "first_launch", run_class: "interactive", days_ago: 0, elapsed: "lt_5m", failed_before: "0" },
      { event: "activation", stage: "model_ready", run_class: "interactive", days_ago: 0, elapsed: "5_60m", failed_before: "0" },
      sample("activation"),
    ]));
    expect(only("activation", increments)).toEqual([
      row(DAY, "activation", "desktop", "interactive", "first_launch", "lt_5m", 1),
      row(DAY, "activation", "desktop", "interactive", "model_ready", "5_60m", 1),
      row(DAY, "activation", "desktop", "interactive", "first_turn_ok", "5_60m", 1),
    ]);
  });

  it("activation_failed_before adds one per first_turn_ok only", () => {
    const increments = tally(batchOf([
      { event: "activation", stage: "first_turn_submitted", run_class: "dev", days_ago: 0, elapsed: "lt_5m", failed_before: "0" },
      sample("activation"),
      { ...sample("activation"), run_class: "dev", failed_before: "0" },
    ]));
    expect(only("activation_failed_before", increments)).toEqual([
      row(DAY, "activation_failed_before", "desktop", "interactive", "first_turn_ok", "1_2", 1),
      row(DAY, "activation_failed_before", "desktop", "dev", "first_turn_ok", "0", 1),
    ]);
  });

  it("feature adds one per feature key", () => {
    const increments = tally(batchOf([
      sample("feature_day"),
      { event: "feature_day", run_class: "automation", days_ago: 0, features: { mcp: "returning", agent: "first" } },
    ]));
    expect(only("feature", increments)).toEqual([
      row(DAY, "feature", "desktop", "interactive", "agent", "repeat", 1),
      row(DAY, "feature", "desktop", "interactive", "code_mode", "first", 1),
      row(DAY, "feature", "desktop", "automation", "agent", "first", 1),
      row(DAY, "feature", "desktop", "automation", "mcp", "returning", 1),
    ]);
  });

  it("outcome adds each counter value and one report under surface, run class and version", () => {
    const event = sample("outcome_usage");
    const increments = tally(batchOf([event]));
    expect(only("outcome", increments)).toEqual([
      ...nonZero(OUTCOME_COUNTER_FIELDS, event.counters).map((field) =>
        row(DAY, "outcome", "desktop", "interactive", "0.10.5", field, event.counters[field])),
      row(DAY, "outcome", "desktop", "interactive", "0.10.5", "reports", 1),
    ]);
    expect(only("outcome", increments)).toHaveLength(24);
  });

  it("outcome_os adds only the nine key counters and one report under the operating system", () => {
    const event = sample("outcome_usage");
    const increments = tally(batchOf([event], { os: "windows" }));
    expect(OUTCOME_OS_COUNTER_FIELDS).toEqual([
      "sessions", "sessions_with_turn", "sessions_ended_on_failure", "turns_submitted", "turns_ok",
      "turns_failed", "turns_interrupted", "tool_calls", "tool_errors",
    ]);
    expect(nonZero(OUTCOME_OS_COUNTER_FIELDS, event.counters)).toHaveLength(9);
    expect(only("outcome_os", increments)).toEqual([
      ...OUTCOME_OS_COUNTER_FIELDS.map((field) =>
        row(DAY, "outcome_os", "windows", "interactive", "", field, event.counters[field])),
      row(DAY, "outcome_os", "windows", "interactive", "", "reports", 1),
    ]);
  });

  it("model adds each counter value and one report under provider, model and version", () => {
    const event = sample("model_outcome");
    const increments = tally(batchOf([event, { ...event, provider: "openai", model: "other" }]));
    const fields = nonZero(MODEL_OUTCOME_COUNTER_FIELDS, event.counters);
    expect(fields).toHaveLength(10);
    expect(only("model", increments)).toEqual([
      ...fields.map((field) => row(DAY, "model", "anthropic", "claude-opus-5-5", "0.10.5", field, event.counters[field])),
      row(DAY, "model", "anthropic", "claude-opus-5-5", "0.10.5", "reports", 1),
      ...fields.map((field) => row(DAY, "model", "openai", "other", "0.10.5", field, event.counters[field])),
      row(DAY, "model", "openai", "other", "0.10.5", "reports", 1),
    ]);
  });

  it("model stores an unknown provider or model as other and never as the submitted string", () => {
    const event = sample("model_outcome");
    const submitted = [
      ["acme-internal-gw", "acme-private-model-v2"],
      ["db01-corp-example", "someone@example.com"],
      ["anthropic", "users/someone/private-repo/src/secret.rs"],
      ["sk-live-4f9a2b7c", "claude-opus-5-5"],
      ["siliconflow-CN", "gpu-box-7.corp.example.com:8080"],
    ];
    const increments = tally(batchOf(submitted.map(([provider, model]) => ({ ...event, provider, model }))));
    const pairs = [...new Set(only("model", increments).map((item) => `${item.k1}|${item.k2}`))];
    expect(pairs).toEqual(["other|other", "anthropic|other", "other|claude-opus-5-5", "siliconflow-cn|other"]);
    expect(only("model", increments).find((item) => item.k1 === "other" && item.k2 === "other" && item.k4 === "reports")?.value).toBe(2);
    const text = JSON.stringify(increments);
    for (const value of submitted.flat().filter((item) => item !== "anthropic" && item !== "claude-opus-5-5")) {
      expect(text, value).not.toContain(value);
    }
  });

  it("picker adds opens, selections and one batch under the surface", () => {
    const increments = tally(batchOf([sample("provider_picker_usage")], { surface: "tui" }));
    expect(only("picker", increments)).toEqual([
      row(DAY, "picker", "tui", "", "", "opens", 6),
      row(DAY, "picker", "tui", "", "", "selections", 4),
      row(DAY, "picker", "tui", "", "", "batches", 1),
    ]);
  });

  it("shell adds each counter value and one report under surface and version with no operating system", () => {
    const event = sample("shell_usage");
    const increments = tally(batchOf([event], { surface: "web-app", os: "linux" }));
    expect(only("shell", increments)).toEqual([
      ...nonZero(SHELL_COUNTER_FIELDS, event.counters).map((field) =>
        row(DAY, "shell", "web-app", "", "0.10.5", field, event.counters[field])),
      row(DAY, "shell", "web-app", "", "0.10.5", "reports", 1),
    ]);
    expect(only("shell", increments)).toHaveLength(30);
  });

  it("shell_os adds only the nine key counters and one report under surface and operating system", () => {
    const event = sample("shell_usage");
    const increments = tally(batchOf([event], { surface: "web-app", os: "linux" }));
    expect(SHELL_OS_COUNTER_FIELDS).toEqual([
      "window_ready", "first_run_view", "engine_blocked_view", "engine_blocked_recovered",
      "model_setup_started", "model_setup_done", "message_sent", "reply_ok", "reply_failed",
    ]);
    expect(nonZero(SHELL_OS_COUNTER_FIELDS, event.counters)).toHaveLength(9);
    expect(only("shell_os", increments)).toEqual([
      ...SHELL_OS_COUNTER_FIELDS.map((field) =>
        row(DAY, "shell_os", "web-app", "linux", "", field, event.counters[field])),
      row(DAY, "shell_os", "web-app", "linux", "", "reports", 1),
    ]);
  });

  it("feedback adds one per response with none for a missing reason", () => {
    const increments = tally(batchOf([
      sample("feedback_response"),
      { event: "feedback_response", prompt: "was_this_helpful", answer: "yes", reason: null },
      { event: "feedback_response", prompt: "setup_blocker", answer: "no", reason: null },
      { event: "feedback_response", prompt: "was_this_helpful", answer: "yes", reason: null },
    ]));
    expect(only("feedback", increments)).toEqual([
      row(DAY, "feedback", "desktop", "did_that_fix_it", "no", "wrong_result", 1),
      row(DAY, "feedback", "desktop", "was_this_helpful", "yes", "none", 2),
      row(DAY, "feedback", "desktop", "setup_blocker", "no", "none", 1),
    ]);
  });

  it("health adds each counter value and one report under surface and version", () => {
    const event = sample("client_health");
    const increments = tally(batchOf([event], { surface: "serve" }));
    expect(only("health", increments)).toEqual([
      row(DAY, "health", "serve", "", "0.10.5", "flush_ok", 3),
      row(DAY, "health", "serve", "", "0.10.5", "flush_failed", 1),
      row(DAY, "health", "serve", "", "0.10.5", "reports", 1),
    ]);
    expect(HEALTH_COUNTER_FIELDS).toContain("restart_loop_suppressed");
  });

  it("ingest adds one batch and the number of events under schema 7", () => {
    expect(tally(batchOf([sample("activation")])).slice(-2)).toEqual(ingest(1));
    expect(only("ingest", tally(golden()))).toEqual(ingest(9));
  });

  it("names exactly the seventeen metrics of the storage table", () => {
    expect(TALLY_METRICS).toHaveLength(17);
    const produced = new Set(tally(batchOf([
      ...golden().events,
      { ...sample("activity_day"), days_ago: 1, gap_days: 5, age_days: 5 },
    ])).map((increment) => increment.metric));
    expect([...produced].sort()).toEqual([...TALLY_METRICS].sort());
  });
});

describe("tally rules", () => {
  it("dates activity, activation and feature facts by days_ago and everything else by receipt", () => {
    const increments = tally(batchOf([
      { ...sample("activity_day"), days_ago: 3 },
      { ...sample("activation"), days_ago: 2 },
      { ...sample("feature_day"), days_ago: 7 },
      sample("outcome_usage"),
      sample("model_outcome"),
      sample("provider_picker_usage"),
      sample("shell_usage"),
      sample("feedback_response"),
      sample("client_health"),
    ]), "2026-12-02");
    const days = (metric: string) => [...new Set(only(metric, increments).map((increment) => increment.day))];
    for (const metric of ["activity_gap", "activity_age", "activity_version", "activity_os"]) {
      expect(days(metric), metric).toEqual(["2026-11-29"]);
    }
    expect(days("activation")).toEqual(["2026-11-30"]);
    expect(days("activation_failed_before")).toEqual(["2026-11-30"]);
    expect(days("feature")).toEqual(["2026-11-25"]);
    for (const metric of ["outcome", "outcome_os", "model", "picker", "shell", "shell_os", "feedback", "health", "ingest"]) {
      expect(days(metric), metric).toEqual(["2026-12-02"]);
    }
  });

  it("writes no zero-valued counter", () => {
    const zero = <Field extends string>(fields: readonly Field[]) =>
      Object.fromEntries(fields.map((field) => [field, 0])) as Record<Field, number>;
    const increments = tally(batchOf([
      { ...sample("outcome_usage"), counters: zero(OUTCOME_COUNTER_FIELDS) },
      { ...sample("model_outcome"), counters: zero(MODEL_OUTCOME_COUNTER_FIELDS) },
      { ...sample("shell_usage"), counters: zero(SHELL_COUNTER_FIELDS) },
      { ...sample("client_health"), counters: zero(HEALTH_COUNTER_FIELDS) },
      { ...sample("provider_picker_usage"), counters: { opens: 1, selections: 0 } },
    ]));
    expect(increments).toEqual([
      row(DAY, "outcome", "desktop", "interactive", "0.10.5", "reports", 1),
      row(DAY, "outcome_os", "macos", "interactive", "", "reports", 1),
      row(DAY, "model", "anthropic", "claude-opus-5-5", "0.10.5", "reports", 1),
      row(DAY, "shell", "desktop", "", "0.10.5", "reports", 1),
      row(DAY, "shell_os", "desktop", "macos", "", "reports", 1),
      row(DAY, "health", "desktop", "", "0.10.5", "reports", 1),
      row(DAY, "picker", "desktop", "", "", "opens", 1),
      row(DAY, "picker", "desktop", "", "", "batches", 1),
      ...ingest(5),
    ]);
    for (const increment of tally(golden())) {
      expect(increment.value).toBeGreaterThan(0);
      expect(Number.isInteger(increment.value)).toBe(true);
    }
  });

  it("merges increments that share a key", () => {
    const model = sample("model_outcome");
    const feedback = sample("feedback_response");
    const increments = tally(batchOf([
      { ...model, model: "private-model-a" }, { ...model, model: "private-model-b" }, feedback, feedback, feedback,
    ]));
    const keys = increments.map(tallyKey);
    expect(new Set(keys).size).toBe(keys.length);
    expect(only("model", increments).find((increment) => increment.k4 === "turns_ok")?.value).toBe(18);
    expect(only("model", increments).find((increment) => increment.k4 === "reports")?.value).toBe(2);
    expect(only("feedback", increments)).toEqual([row(DAY, "feedback", "desktop", "did_that_fix_it", "no", "wrong_result", 3)]);
    expect(only("ingest", increments)).toEqual(ingest(5));
  });

  it("keeps same-named facts on different days apart", () => {
    const increments = tally(batchOf([
      { ...sample("activity_day"), days_ago: 0 }, { ...sample("activity_day"), days_ago: 1 },
    ]));
    expect(only("activity_gap", increments).map((increment) => [increment.day, increment.value])).toEqual([
      ["2026-12-20", 1], ["2026-12-19", 1],
    ]);
  });

  it("counts one report per contributing event in every summed key group", () => {
    const increments = tally(batchOf([
      sample("outcome_usage"),
      sample("model_outcome"),
      { ...sample("model_outcome"), model: "other" },
      sample("shell_usage"),
      sample("client_health"),
      sample("provider_picker_usage"),
      sample("activity_day"),
      sample("feedback_response"),
    ]));
    const reports = increments.filter((increment) => increment.k4 === REPORTS_KEY);
    expect(REPORTS_KEY).toBe("reports");
    expect(reports.map((increment) => [increment.metric, increment.value])).toEqual([
      ["outcome", 1], ["outcome_os", 1], ["model", 1], ["model", 1], ["shell", 1], ["shell_os", 1], ["health", 1],
    ]);
    for (const report of reports) {
      const group = increments.filter((increment) =>
        increment.metric === report.metric && increment.k1 === report.k1 && increment.k2 === report.k2 && increment.k3 === report.k3);
      expect(group.length, tallyKey(report)).toBeGreaterThan(1);
    }
    for (const fields of [OUTCOME_COUNTER_FIELDS, MODEL_OUTCOME_COUNTER_FIELDS, SHELL_COUNTER_FIELDS, HEALTH_COUNTER_FIELDS]) {
      expect(fields as readonly string[]).not.toContain(REPORTS_KEY);
    }
  });

  it("never stores a version and an operating system in the same row", () => {
    const batch = batchOf(golden().events, { surface: "web-app", os: "linux", app_version: "0.11.2-rc.1" });
    for (const increment of tally(batch)) {
      const keys = [increment.k1, increment.k2, increment.k3, increment.k4];
      expect(keys.includes("0.11.2-pre") && keys.includes("linux"), tallyKey(increment)).toBe(false);
    }
    const metricsWith = (value: string) =>
      [...new Set(tally(batch)
        .filter((increment) => [increment.k1, increment.k2, increment.k3].includes(value))
        .map((increment) => increment.metric))];
    expect(metricsWith("0.11.2-pre")).toEqual(["activity_version", "outcome", "model", "shell", "health"]);
    expect(metricsWith("linux")).toEqual(["activity_os", "outcome_os", "shell_os"]);
  });

  it("keeps the operating system totals too short to mirror the version totals", () => {
    expect(OUTCOME_OS_COUNTER_FIELDS).toHaveLength(9);
    expect(SHELL_OS_COUNTER_FIELDS).toHaveLength(9);
    for (const field of OUTCOME_OS_COUNTER_FIELDS) expect(OUTCOME_COUNTER_FIELDS).toContain(field);
    for (const field of SHELL_OS_COUNTER_FIELDS) expect(SHELL_COUNTER_FIELDS).toContain(field);
    const increments = tally(golden());
    const names = (metric: string) => new Set(only(metric, increments).map((item) => item.k4));
    expect([...names("outcome_os")].every((name) => name === REPORTS_KEY || (OUTCOME_OS_COUNTER_FIELDS as readonly string[]).includes(name))).toBe(true);
    expect([...names("shell_os")].every((name) => name === REPORTS_KEY || (SHELL_OS_COUNTER_FIELDS as readonly string[]).includes(name))).toBe(true);
    expect(names("outcome").size).toBeGreaterThan(names("outcome_os").size);
    expect(names("shell").size).toBeGreaterThan(names("shell_os").size);
  });

  it("stores only marginal totals for activity", () => {
    const increments = tally(golden());
    for (const increment of increments.filter((item) => item.metric.startsWith("activity_"))) {
      const keys = [increment.k1, increment.k2, increment.k3, increment.k4];
      const holdsVersion = keys.includes("0.10.5");
      const holdsOs = keys.includes("macos");
      const holdsSpan = increment.metric === "activity_gap" || increment.metric === "activity_age" || increment.metric === "activity_first_return";
      expect([holdsVersion, holdsOs, holdsSpan].filter(Boolean), tallyKey(increment)).toHaveLength(1);
    }
  });

  it("stores nothing but closed keys from the golden batch", () => {
    const batch = golden();
    const text = JSON.stringify(tally(batch));
    expect(text).not.toContain(batch.install_id);
    expect(text).not.toContain(batch.sent_at);
    for (const increment of tally(batch)) {
      expect(Object.keys(increment)).toEqual(["day", "metric", "k1", "k2", "k3", "k4", "value"]);
      expect(TALLY_METRICS).toContain(increment.metric);
      expect(increment.day).toBe(DAY);
    }
  });
});

describe("the tally statement", () => {
  it("is the additive upsert of the contract, with one to fourteen rows", () => {
    expect(TALLY_ROWS_PER_STATEMENT).toBe(14);
    expect(tallySql(1)).toBe(
      "INSERT INTO exact_daily (day, metric, k1, k2, k3, k4, value) VALUES (?, ?, ?, ?, ?, ?, ?) " +
      "ON CONFLICT(day, metric, k1, k2, k3, k4) DO UPDATE SET value = value + excluded.value",
    );
    for (let rows = 1; rows <= 14; rows += 1) {
      const sql = tallySql(rows);
      expect(sql.match(/\?/g)).toHaveLength(rows * 7);
      expect(sql.match(/\?/g)?.length ?? 0).toBeLessThan(100);
      expect(sql.match(/\(\?, \?, \?, \?, \?, \?, \?\)/g)).toHaveLength(rows);
      expect(sql.startsWith("INSERT INTO exact_daily (day, metric, k1, k2, k3, k4, value) VALUES (")).toBe(true);
      expect(sql.endsWith(" ON CONFLICT(day, metric, k1, k2, k3, k4) DO UPDATE SET value = value + excluded.value")).toBe(true);
    }
    for (const rows of [0, 15, -1, 1.5, Number.NaN]) expect(() => tallySql(rows)).toThrow(RangeError);
  });
});

describe("the tally writer", () => {
  it("binds fourteen rows per statement in a single batch", async () => {
    const increments = tally(golden());
    const fake = fakeTally();
    await writeTally(fake.db, increments);
    const full = Math.floor(increments.length / 14);
    const rest = increments.length % 14;
    expect(rest).toBeGreaterThan(0);
    expect(fake.queries).toEqual([tallySql(14), tallySql(rest)]);
    expect(fake.batches).toBe(1);
    expect(fake.statements).toBe(full + 1);
    expect(fake.rows).toEqual(increments);
  });

  it("uses one statement shape when the rows divide evenly", async () => {
    const increments = tally(golden()).slice(0, 28);
    const fake = fakeTally();
    await writeTally(fake.db, increments);
    expect(fake.queries).toEqual([tallySql(14)]);
    expect(fake.statements).toBe(2);
    expect(fake.rows).toEqual(increments);
  });

  it("adds repeated batches onto the same totals", async () => {
    const fake = fakeTally();
    for (let index = 0; index < 3; index += 1) await writeTally(fake.db, tally(golden()));
    expect(fake.totals.get(tallyKey(row(DAY, "ingest", "7", "", "", "batches", 0)))).toBe(3);
    expect(fake.totals.get(tallyKey(row(DAY, "ingest", "7", "", "", "events", 0)))).toBe(27);
    expect(fake.totals.get(tallyKey(row(DAY, "outcome", "desktop", "interactive", "0.10.5", "turns_ok", 0)))).toBe(27);
  });

  it("sends nothing for an empty list and surfaces a database failure to its caller", async () => {
    const empty = fakeTally();
    await writeTally(empty.db, []);
    expect(empty.queries).toEqual([]);
    expect(empty.batches).toBe(0);
    await expect(writeTally(fakeTally("fail").db, tally(golden()))).rejects.toThrow();
    await expect(writeTally(fakeTally("throw").db, tally(golden()))).rejects.toThrow();
  });
});
