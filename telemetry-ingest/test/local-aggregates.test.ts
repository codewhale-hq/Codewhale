import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  ANSWERS,
  ELAPSED,
  FAILED_BEFORE,
  FEATURES,
  FEATURE_STAGES,
  HEALTH_COUNTER_FIELDS,
  LEVELS,
  LOCAL_EVENT_FIELDS,
  LOCAL_MAX_COUNTER,
  LOCAL_EVENT_NAMES,
  LOCAL_MAX_EVENTS,
  LOCAL_MAX_VERSION_MAJOR,
  LOCAL_MAX_VERSION_MINOR,
  LOCAL_MAX_VERSION_PATCH,
  LOCAL_SINGLETON_EVENTS,
  LOCAL_SURFACES,
  MAX_FEEDBACK_RESPONSES,
  MAX_MODEL_OUTCOMES,
  MODEL_OUTCOME_COUNTER_FIELDS,
  OSES,
  OUTCOME_COUNTER_FIELDS,
  PICKER_SURFACES,
  PROMPTS,
  REASONS,
  RUN_CLASSES,
  SCOPES,
  SHELL_COUNTER_FIELDS,
  SHELL_SURFACES,
  STAGES,
  SURFACES,
  validateBatch,
} from "../src/schema";

type Json = Record<string, any>;

const read = (path: string): Json => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
const golden = (): Json => read("./golden/local-aggregates-v7.json");
const sample = (name: string): Json => golden().events.find((event: Json) => event.event === name);
const wrap = (events: unknown[], overrides: Json = {}): Json => ({ ...golden(), ...overrides, events });
const accepts = (value: unknown): boolean => validateBatch(value).ok;
const reason = (value: unknown): string => {
  const result = validateBatch(value);
  return result.ok ? "accepted" : `${result.kind}: ${result.reason}`;
};
const one = (name: string, change: Json, overrides: Json = {}): Json =>
  wrap([{ ...sample(name), ...change }], overrides);
const without = (value: Json, key: string): Json => {
  const { [key]: _removed, ...rest } = value;
  return rest;
};
const activity = (change: Json = {}): Json => ({ ...sample("activity_day"), ...change });
const NOT_COUNTS = [undefined, null, true, "1", -1, 0.5, 1000001, 4294967295, 4294967296, Number.NaN, [], {}];
const distinctActivities = (count: number): Json[] => {
  const all: Json[] = [];
  for (const scope of SCOPES) {
    for (const level of LEVELS) {
      for (const run_class of RUN_CLASSES) {
        for (let days_ago = 0; days_ago <= 7; days_ago += 1) all.push(activity({ scope, level, run_class, days_ago }));
      }
    }
  }
  return all.slice(0, count);
};
const distinctFeatureDays = (count: number): Json[] =>
  RUN_CLASSES.flatMap((run_class) =>
    Array.from({ length: 8 }, (_, days_ago) => ({ ...sample("feature_day"), run_class, days_ago }))).slice(0, count);
const distinctActivations = (): Json[] =>
  RUN_CLASSES.flatMap((run_class) => STAGES.map((stage) => ({
    ...sample("activation"), run_class, stage,
    elapsed: stage === "first_launch" ? "lt_5m" : "5_60m",
    failed_before: stage === "first_turn_ok" ? "1_2" : "0",
  })));
const distinctModels = (count: number): Json[] =>
  Array.from({ length: count }, (_, index) => ({ ...sample("model_outcome"), model: `model-${index}` }));
const NOT_DAYS = [undefined, null, true, "0", -1, 0.5, 8, 4294967296];

const COUNTER_EVENTS: Array<[string, readonly string[], string]> = [
  ["outcome_usage", OUTCOME_COUNTER_FIELDS, "desktop"],
  ["model_outcome", MODEL_OUTCOME_COUNTER_FIELDS, "desktop"],
  ["shell_usage", SHELL_COUNTER_FIELDS, "desktop"],
  ["client_health", HEALTH_COUNTER_FIELDS, "desktop"],
];

describe("the schema 7 golden batch", () => {
  it("is accepted and carries exactly one event of every kind", () => {
    expect(reason(golden())).toBe("accepted");
    expect(golden().events.map((event: Json) => event.event).sort()).toEqual([...LOCAL_EVENT_NAMES].sort());
    for (const event of golden().events) {
      expect(Object.keys(event).sort()).toEqual([...LOCAL_EVENT_FIELDS[event.event]].sort());
    }
  });

  it("publishes the counts the contract names", () => {
    expect(LOCAL_EVENT_NAMES).toHaveLength(9);
    expect(OUTCOME_COUNTER_FIELDS).toHaveLength(37);
    expect(MODEL_OUTCOME_COUNTER_FIELDS).toHaveLength(12);
    expect(SHELL_COUNTER_FIELDS).toHaveLength(33);
    expect(HEALTH_COUNTER_FIELDS).toHaveLength(7);
    expect(FEATURES).toHaveLength(13);
    expect(RUN_CLASSES).toEqual(["interactive", "automation", "service", "ci", "dev", "internal"]);
    expect(LOCAL_SURFACES).toEqual(["tui", "exec", "serve", "mcp-server", "desktop", "web-app", "vscode-extension"]);
    for (const fields of [OUTCOME_COUNTER_FIELDS, MODEL_OUTCOME_COUNTER_FIELDS, SHELL_COUNTER_FIELDS, HEALTH_COUNTER_FIELDS, FEATURES]) {
      expect(new Set(fields).size).toBe(fields.length);
    }
  });
});

describe("the schema 7 envelope", () => {
  it.each(LOCAL_SURFACES)("accepts surface %s", (surface) => {
    expect(reason(wrap([activity()], { surface }))).toBe("accepted");
  });

  it("refuses every surface outside the schema 7 list", () => {
    const outside = SURFACES.filter((surface) => !(LOCAL_SURFACES as readonly string[]).includes(surface));
    expect(outside).toEqual(["cli", "app-server", "website", "control-plane"]);
    for (const surface of [...outside, "vscode", "", null, 7]) {
      expect(accepts(wrap([activity()], { surface })), String(surface)).toBe(false);
    }
  });

  it.each(OSES)("accepts the real operating system %s", (os) => {
    expect(reason(wrap([activity()], { os }))).toBe("accepted");
  });

  it("requires notice 9 and the fixed no-fingerprint fields", () => {
    const invalid: Json[] = [
      { notice_version: 8 }, { notice_version: 10 }, { notice_version: "9" },
      { git_sha: "0123456789ab" }, { arch: "aarch64" }, { arch: "x86_64" },
      { libc: "gnu" }, { libc: "musl" }, { tty: true }, { tty: "false" },
      { os: "plan9" }, { os: null },
      { install_id: "not-a-uuid" }, { install_id: "3F2A9C1E-0000-4000-8000-000000000001" },
      { install_id: "3f2a9c1e-0000-1000-8000-000000000001" },
      { sent_at: "2026-12-20T12:00:00.000Z" }, { sent_at: 1766800000 },
      { app_version: "v0.10.5" }, { app_version: "0.10" }, { app_version: `0.10.5-${"a".repeat(64)}` },
      { schema_version: "7" }, { schema_version: 8 }, { schema_version: 7.5 },
    ];
    for (const overrides of invalid) {
      expect(accepts(wrap([activity()], overrides)), JSON.stringify(overrides)).toBe(false);
    }
    expect(reason(wrap([activity()], { app_version: "0.10.5-rc.1" }))).toBe("accepted");
  });

  it("bounds the version to major 99, minor 999 and patch 999", () => {
    expect([LOCAL_MAX_VERSION_MAJOR, LOCAL_MAX_VERSION_MINOR, LOCAL_MAX_VERSION_PATCH]).toEqual([99, 999, 999]);
    for (const app_version of [
      "0.0.0", "0.10.5", "9.99.999", "99.999.999", "99.0.0", "1.0.0-rc.1", "99.999.999-beta.2", "10.100.100",
    ]) {
      expect(reason(wrap([activity()], { app_version })), app_version).toBe("accepted");
    }
    for (const app_version of [
      "100.0.0", "0.1000.0", "0.0.1000", "100.1000.1000", "1000000.1.1", "99.999.1000-rc.1",
      "01.0.0", "0.010.5", "0.10.05", "00.0.0", "007.1.1", "1.2", "1.2.3.4", "1.2.3-", "1.2.3+build",
      "12345678901234567890.1.2", "",
    ]) {
      expect(accepts(wrap([activity()], { app_version })), app_version).toBe(false);
      const result = validateBatch(wrap([activity()], { app_version }));
      expect(result.ok ? "accepted" : result.kind, app_version).toBe("envelope");
    }
  });

  it("leaves the version rule of schemas 1 to 6 as it was", () => {
    for (const version of [1, 2, 3, 4, 5, 6]) {
      const path = version === 5 ? "./golden/browser-v5.json" : `../../crates/telemetry/tests/golden/v${version}.json`;
      for (const app_version of ["100.0.0", "0.1000.0", "01.2.3", "1234.5678.9012-rc.1"]) {
        expect(reason({ ...read(path), app_version }), `schema ${version} ${app_version}`).toBe("accepted");
      }
    }
  });

  it("requires exactly the twelve envelope keys", () => {
    const batch = wrap([activity()]);
    for (const key of Object.keys(batch)) {
      expect(accepts(without(batch, key)), `missing ${key}`).toBe(false);
    }
    expect(Object.keys(batch)).toHaveLength(12);
    expect(accepts({ ...batch, consent_version: 4 })).toBe(false);
    expect(accepts({ ...batch, account_id: "acct_1" })).toBe(false);
  });

  it("carries 1 to 32 events", () => {
    expect(LOCAL_MAX_EVENTS).toBe(32);
    expect(accepts(wrap([]))).toBe(false);
    expect(reason(wrap([activity()]))).toBe("accepted");
    expect(reason(wrap(distinctActivities(32)))).toBe("accepted");
    expect(distinctActivities(33)).toHaveLength(33);
    expect(accepts(wrap(distinctActivities(33)))).toBe(false);
    expect(accepts({ ...golden(), events: { 0: activity() } })).toBe(false);
    expect(accepts(wrap([null]))).toBe(false);
    expect(accepts(wrap(["activity_day"]))).toBe(false);
    expect(accepts(wrap([[activity()]]))).toBe(false);
    expect(accepts(wrap([{ event: "unknown_event" }]))).toBe(false);
    expect(accepts(wrap([{ ...activity(), event: 7 }]))).toBe(false);
  });

  it("classifies rejections for the ingest health count", () => {
    const kind = (value: unknown) => {
      const result = validateBatch(value);
      return result.ok ? "accepted" : result.kind;
    };
    expect(kind([])).toBe("envelope");
    expect(kind({ ...golden(), schema_version: 8 })).toBe("schema_version");
    expect(kind({ ...golden(), tty: true })).toBe("envelope");
    expect(kind({ ...golden(), events: "none" })).toBe("envelope");
    expect(kind(wrap([]))).toBe("event");
    expect(kind(one("activity_day", { days_ago: 8 }))).toBe("event");
    expect(kind({ ...read("../../crates/telemetry/tests/golden/v1.json"), extra: 1 })).toBe("envelope");
    expect(kind({ ...read("../../crates/telemetry/tests/golden/v1.json"), events: [{ event: "nope" }] })).toBe("event");
  });
});

describe("activity_day", () => {
  it("accepts every scope, level and run class", () => {
    for (const scope of SCOPES) {
      for (const level of LEVELS) {
        for (const run_class of RUN_CLASSES) {
          expect(reason(one("activity_day", { scope, level, run_class }))).toBe("accepted");
        }
      }
    }
  });

  it("refuses values outside the shared enums", () => {
    for (const change of [
      { scope: "account" }, { scope: "tui" }, { scope: null },
      { level: "active" }, { level: 1 },
      { run_class: "human" }, { run_class: "Interactive" }, { run_class: null },
    ]) {
      expect(accepts(one("activity_day", change)), JSON.stringify(change)).toBe(false);
    }
  });

  it("bounds days_ago to 0 through 7", () => {
    for (let days = 0; days <= 7; days += 1) {
      expect(reason(one("activity_day", { days_ago: days }))).toBe("accepted");
    }
    for (const days of NOT_DAYS) {
      expect(accepts(one("activity_day", { days_ago: days })), String(days)).toBe(false);
    }
  });

  it("bounds gap_days to null or 1 through 31 and age_days to 0 through 31", () => {
    for (let days = 1; days <= 31; days += 1) {
      expect(reason(one("activity_day", { gap_days: days, age_days: days }))).toBe("accepted");
      expect(reason(one("activity_day", { gap_days: 1, age_days: days }))).toBe("accepted");
    }
    for (const gap of [0, 32, -1, 1.5, "3", true, undefined]) {
      expect(accepts(one("activity_day", { gap_days: gap, age_days: 12 })), `gap ${String(gap)}`).toBe(false);
    }
    for (const age of [32, -1, 1.5, "12", null, true, undefined]) {
      expect(accepts(one("activity_day", { gap_days: 3, age_days: age })), `age ${String(age)}`).toBe(false);
    }
  });

  it("never lets gap_days exceed age_days", () => {
    for (let age = 1; age <= 31; age += 1) {
      for (let gap = 1; gap <= 31; gap += 1) {
        expect(accepts(one("activity_day", { gap_days: gap, age_days: age })), `gap ${gap}, age ${age}`).toBe(gap <= age);
      }
    }
  });

  it("sets age_days to 0 exactly when gap_days is null", () => {
    expect(reason(one("activity_day", { gap_days: null, age_days: 0 }))).toBe("accepted");
    expect(reason(one("activity_day", { gap_days: 31, age_days: 31 }))).toBe("accepted");
    for (let age = 1; age <= 31; age += 1) {
      expect(accepts(one("activity_day", { gap_days: null, age_days: age })), `null gap, age ${age}`).toBe(false);
    }
    for (let gap = 1; gap <= 31; gap += 1) {
      expect(accepts(one("activity_day", { gap_days: gap, age_days: 0 })), `gap ${gap}, age 0`).toBe(false);
    }
  });
});

describe("activation", () => {
  it("accepts every stage, run class, elapsed bucket and failure bucket the contract allows", () => {
    for (const run_class of RUN_CLASSES) {
      expect(reason(one("activation", { run_class }))).toBe("accepted");
    }
    for (const elapsed of ELAPSED) {
      for (const failed_before of FAILED_BEFORE) {
        expect(reason(one("activation", { stage: "first_turn_ok", elapsed, failed_before }))).toBe("accepted");
      }
      for (const stage of ["model_ready", "first_turn_submitted"]) {
        expect(reason(one("activation", { stage, elapsed, failed_before: "0" }))).toBe("accepted");
      }
    }
    expect(reason(one("activation", { stage: "first_launch", elapsed: "lt_5m", failed_before: "0" }))).toBe("accepted");
    expect(STAGES).toEqual(["first_launch", "model_ready", "first_turn_submitted", "first_turn_ok"]);
  });

  it("reports lt_5m for first_launch and a failure count only for first_turn_ok", () => {
    for (const elapsed of ELAPSED.filter((value) => value !== "lt_5m")) {
      expect(accepts(one("activation", { stage: "first_launch", elapsed, failed_before: "0" })), elapsed).toBe(false);
    }
    for (const stage of STAGES.filter((value) => value !== "first_turn_ok")) {
      for (const failed_before of ["1_2", "3_plus"]) {
        expect(accepts(one("activation", { stage, elapsed: "lt_5m", failed_before })), `${stage} ${failed_before}`).toBe(false);
      }
    }
  });

  it("refuses unknown values and out-of-range days", () => {
    for (const change of [
      { stage: "first_tool" }, { stage: null }, { run_class: "bot" },
      { elapsed: "90s" }, { elapsed: 90 }, { failed_before: 0 }, { failed_before: "2" },
      ...NOT_DAYS.map((days_ago) => ({ days_ago })),
    ]) {
      expect(accepts(one("activation", change)), JSON.stringify(change)).toBe(false);
    }
    expect(reason(one("activation", { days_ago: 7 }))).toBe("accepted");
  });
});

describe("feature_day", () => {
  it("accepts every feature at every stage, alone and together", () => {
    for (const feature of FEATURES) {
      for (const stage of FEATURE_STAGES) {
        expect(reason(one("feature_day", { features: { [feature]: stage } }))).toBe("accepted");
      }
    }
    const all = Object.fromEntries(FEATURES.map((feature) => [feature, "repeat"]));
    expect(reason(one("feature_day", { features: all }))).toBe("accepted");
    for (const run_class of RUN_CLASSES) {
      expect(reason(one("feature_day", { run_class }))).toBe("accepted");
    }
  });

  it("refuses an empty, open or malformed feature set", () => {
    for (const features of [
      {}, [], null, "agent", ["agent"],
      { agent: "used" }, { agent: true }, { agent: null }, { agent: 1 },
      { browser: "first" }, { Agent: "first" }, { "mcp:github": "first" }, { agent: "first", my_tool: "first" },
      JSON.parse('{"__proto__": "first"}'), { constructor: "first" }, { toString: "first" },
    ]) {
      expect(accepts(one("feature_day", { features })), JSON.stringify(features)).toBe(false);
    }
    for (const days_ago of NOT_DAYS) {
      expect(accepts(one("feature_day", { days_ago })), String(days_ago)).toBe(false);
    }
    expect(accepts(one("feature_day", { run_class: "unknown" }))).toBe(false);
  });
});

describe("counter events", () => {
  it.each(COUNTER_EVENTS)("%s requires every counter as a whole number up to one million", (name, fields, surface) => {
    expect(LOCAL_MAX_COUNTER).toBe(1_000_000);
    expect(Object.keys(sample(name).counters)).toEqual([...fields]);
    const set = (field: string, value: unknown) =>
      one(name, { counters: { ...sample(name).counters, [field]: value } }, { surface });
    for (const field of fields) {
      expect(accepts(one(name, { counters: without(sample(name).counters, field) }, { surface })), `missing ${field}`).toBe(false);
      expect(reason(set(field, 0))).toBe("accepted");
      expect(reason(set(field, 1_000_000))).toBe("accepted");
      for (const value of NOT_COUNTS) {
        expect(accepts(set(field, value)), `${field} = ${String(value)}`).toBe(false);
      }
    }
    expect(accepts(set("extra_counter", 1))).toBe(false);
    for (const counters of [null, [], "counters", 1]) {
      expect(accepts(one(name, { counters }, { surface }))).toBe(false);
    }
  });

  it("outcome_usage takes a run class", () => {
    for (const run_class of RUN_CLASSES) {
      expect(reason(one("outcome_usage", { run_class }))).toBe("accepted");
    }
    for (const run_class of ["human", null, 1, undefined]) {
      expect(accepts(one("outcome_usage", { run_class }))).toBe(false);
    }
  });

  it("model_outcome follows the model_usage provider and model rules", () => {
    for (const [provider, model] of [
      ["anthropic", "claude-opus-5-5"], ["openai", "gpt-5.5"], ["openrouter", "other"],
      ["deepseek", "deepseek/deepseek-chat:free"], ["custom", "other"],
      ["siliconflow-CN", "other"], ["modelstudio-coding-plan-anthropic", "other"], ["a".repeat(40), "other"],
    ]) {
      expect(reason(one("model_outcome", { provider, model }))).toBe("accepted");
    }
    for (const change of [
      { provider: "Acme_Internal" }, { provider: "acme_internal_gateway" }, { provider: "" },
      { provider: "https://llm.internal" }, { provider: null }, { provider: "a".repeat(41) },
      { provider: "-leading" }, { provider: "trailing-" }, { provider: "has.dot" }, { provider: "someone@example" },
      { model: "My Private Model" }, { model: "Claude-Opus" }, { model: "" }, { model: null },
      { model: "a".repeat(129) }, { model: "model name" }, { model: "../secret" },
    ]) {
      expect(accepts(one("model_outcome", change)), JSON.stringify(change)).toBe(false);
    }
  });

  it.each([1, 2, 3, 4, 6])("the wider schema 7 provider shape never applies to schema %i", (version) => {
    const url = new URL(`../../crates/telemetry/tests/golden/v${version}.json`, import.meta.url);
    for (const provider of ["Private-Gateway", "a".repeat(33), "a".repeat(40)]) {
      expect(reason(one("model_outcome", { provider, model: "other" }))).toBe("accepted");
      for (const name of ["session_end", "model_usage"]) {
        const batch = JSON.parse(readFileSync(url, "utf8"));
        const event = batch.events.find((row: { event: string }) => row.event === name);
        if (event === undefined) continue;
        if (name === "session_end") event.providers = [provider];
        else event.provider = provider;
        expect(reason(batch), `${name} ${provider}`).toMatch(/not a provider id$/);
      }
    }
  });

  it("shell_usage requires the desktop or web-app surface", () => {
    expect(SHELL_SURFACES).toEqual(["desktop", "web-app"]);
    for (const surface of LOCAL_SURFACES) {
      expect(accepts(wrap([sample("shell_usage")], { surface })), surface).toBe(
        (SHELL_SURFACES as readonly string[]).includes(surface),
      );
    }
  });

  it("provider_picker_usage requires the tui, desktop or web-app surface", () => {
    for (const surface of LOCAL_SURFACES) {
      expect(accepts(wrap([sample("provider_picker_usage")], { surface })), surface).toBe(
        (PICKER_SURFACES as readonly string[]).includes(surface),
      );
    }
    const picker = (opens: unknown, selections: unknown) =>
      one("provider_picker_usage", { counters: { opens, selections } });
    expect(reason(picker(1, 0))).toBe("accepted");
    expect(reason(picker(200, 200))).toBe("accepted");
    for (const [opens, selections] of [[0, 0], [1, 2], [201, 0], [200, 201]]) {
      expect(accepts(picker(opens, selections)), `${opens}/${selections}`).toBe(false);
    }
  });
});

describe("feedback_response", () => {
  it("accepts every prompt and answer without a reason", () => {
    for (const prompt of PROMPTS) {
      for (const answer of ANSWERS) {
        expect(reason(one("feedback_response", { prompt, answer, reason: null }))).toBe("accepted");
      }
    }
  });

  it("allows a closed reason only on a no answer", () => {
    for (const value of REASONS) {
      expect(reason(one("feedback_response", { answer: "no", reason: value }))).toBe("accepted");
      for (const answer of ANSWERS.filter((item) => item !== "no")) {
        expect(accepts(one("feedback_response", { answer, reason: value })), `${answer} ${value}`).toBe(false);
      }
    }
  });

  it("refuses free text and unknown values", () => {
    for (const change of [
      { reason: "it deleted my file" }, { reason: "" }, { reason: 1 }, { reason: ["slow"] }, { reason: undefined },
      { prompt: "nps" }, { prompt: null }, { answer: "maybe" }, { answer: true },
      { comment: "free text" }, { text: "free text" },
    ]) {
      expect(accepts(one("feedback_response", { answer: "no", ...change })), JSON.stringify(change)).toBe(false);
    }
  });
});

describe("closed event field sets", () => {
  it.each(LOCAL_EVENT_NAMES)("%s refuses a missing or extra key", (name) => {
    const event = sample(name);
    for (const key of LOCAL_EVENT_FIELDS[name]) {
      expect(accepts(wrap([without(event, key)])), `missing ${key}`).toBe(false);
    }
    for (const key of ["install_id", "session_id", "surface", "sent_at", "note"]) {
      expect(accepts(wrap([{ ...event, [key]: "x" }])), `extra ${key}`).toBe(false);
    }
  });
});

describe("per-batch multiplicity", () => {
  it.each(LOCAL_SINGLETON_EVENTS)("allows at most one %s", (name) => {
    expect(reason(wrap([sample(name)]))).toBe("accepted");
    expect(accepts(wrap([sample(name), sample(name)]))).toBe(false);
  });

  it("allows at most 16 model_outcome and 4 feedback_response events", () => {
    expect(MAX_MODEL_OUTCOMES).toBe(16);
    expect(reason(wrap(distinctModels(16)))).toBe("accepted");
    expect(accepts(wrap(distinctModels(17)))).toBe(false);
    const feedback = (count: number) => Array.from({ length: count }, () => sample("feedback_response"));
    expect(MAX_FEEDBACK_RESPONSES).toBe(4);
    expect(reason(wrap(feedback(4)))).toBe("accepted");
    expect(accepts(wrap(feedback(5)))).toBe(false);
  });

  it("lets activity_day, feature_day and activation repeat as different facts", () => {
    expect(reason(wrap(distinctActivities(32)))).toBe("accepted");
    expect(reason(wrap(distinctFeatureDays(32)))).toBe("accepted");
    expect(distinctActivations()).toHaveLength(24);
    expect(reason(wrap(distinctActivations()))).toBe("accepted");
    const full = [
      ...distinctModels(16),
      ...Array.from({ length: 4 }, () => sample("feedback_response")),
      ...LOCAL_SINGLETON_EVENTS.map(sample),
      ...distinctFeatureDays(8),
    ];
    expect(full).toHaveLength(32);
    expect(reason(wrap(full))).toBe("accepted");
  });

  it("refuses the same activity_day fact twice", () => {
    const base = activity();
    expect(accepts(wrap([base, base]))).toBe(false);
    expect(accepts(wrap([base, { ...base, gap_days: 5, age_days: 20 }]))).toBe(false);
    expect(accepts(wrap([base, { ...base, gap_days: null, age_days: 0 }]))).toBe(false);
    for (const change of [{ scope: "surface" }, { level: "launch" }, { run_class: "ci" }, { days_ago: 1 }]) {
      expect(reason(wrap([base, { ...base, ...change }])), JSON.stringify(change)).toBe("accepted");
    }
  });

  it("refuses the same activation stage and run class twice", () => {
    const base = sample("activation");
    expect(accepts(wrap([base, base]))).toBe(false);
    expect(accepts(wrap([base, { ...base, days_ago: 3 }]))).toBe(false);
    expect(accepts(wrap([base, { ...base, elapsed: "1_24h", failed_before: "0" }]))).toBe(false);
    expect(reason(wrap([base, { ...base, run_class: "dev" }]))).toBe("accepted");
    expect(reason(wrap([base, { ...base, stage: "model_ready", failed_before: "0" }]))).toBe("accepted");
  });

  it("refuses the same feature_day run class and day twice", () => {
    const base = sample("feature_day");
    expect(accepts(wrap([base, base]))).toBe(false);
    expect(accepts(wrap([base, { ...base, features: { mcp: "first" } }]))).toBe(false);
    expect(reason(wrap([base, { ...base, days_ago: 1 }]))).toBe("accepted");
    expect(reason(wrap([base, { ...base, run_class: "automation" }]))).toBe("accepted");
  });

  it("refuses the same model_outcome provider and model twice", () => {
    const base = sample("model_outcome");
    expect(accepts(wrap([base, base]))).toBe(false);
    expect(accepts(wrap([base, { ...base, counters: { ...base.counters, turns_ok: 1 } }]))).toBe(false);
    expect(reason(wrap([base, { ...base, model: "other" }]))).toBe("accepted");
    expect(reason(wrap([base, { ...base, provider: "openrouter" }]))).toBe("accepted");
  });

  it("classifies a duplicate fact as an event rejection", () => {
    const result = validateBatch(wrap([activity(), activity()]));
    expect(result.ok ? "accepted" : result.kind).toBe("event");
  });
});

describe("schema isolation", () => {
  const historical = [1, 2, 3, 4, 5, 6].map((version) =>
    [version, version === 5 ? "./golden/browser-v5.json" : `../../crates/telemetry/tests/golden/v${version}.json`] as const);

  it.each(historical)("keeps every schema 7 event out of schema %i", (_version, path) => {
    const old = read(path);
    expect(reason(old)).toBe("accepted");
    for (const event of golden().events) {
      expect(accepts({ ...old, events: [event] }), `${event.event} alone`).toBe(false);
      expect(accepts({ ...old, events: [...old.events, event] }), `${event.event} appended`).toBe(false);
    }
  });

  it.each(historical)("keeps every schema %i event out of schema 7", (_version, path) => {
    const old = read(path);
    expect(old.events.length).toBeGreaterThan(0);
    for (const event of old.events) {
      expect(accepts(wrap([event])), `${event.event} alone`).toBe(false);
      expect(accepts(wrap([...golden().events, event])), `${event.event} appended`).toBe(false);
    }
  });

  it("refuses a schema 7 batch relabelled as an older schema and the reverse", () => {
    for (const [version, notice] of [[3, 5], [4, 6], [5, 7], [6, 8]]) {
      expect(accepts({ ...golden(), schema_version: version, notice_version: notice })).toBe(false);
    }
    for (const [, path] of historical) {
      expect(accepts({ ...read(path), schema_version: 7, notice_version: 9 })).toBe(false);
    }
  });
});

describe("the ledger reference vectors", () => {
  const vectors = read("./golden/ledger-vectors.json") as unknown as Array<{
    name: string;
    sends: Array<{ surface: string; events: Json[]; health: Json | null }>;
  }>;
  const sends = vectors.flatMap((vector) => vector.sends.map((send, index) => [`${vector.name} #${index + 1}`, send] as const));

  it("covers every vector send", () => {
    expect(vectors).toHaveLength(7);
    expect(sends).toHaveLength(20);
  });

  it.each(sends)("accepts the events of %s", (_name, send) => {
    const events = [...send.events, ...(send.health === null ? [] : [send.health])];
    expect(events.length).toBeGreaterThan(0);
    expect(reason(wrap(events, { surface: send.surface }))).toBe("accepted");
    if (send.events.length > 0) {
      expect(reason(wrap(send.events, { surface: send.surface }))).toBe("accepted");
    }
  });
});
