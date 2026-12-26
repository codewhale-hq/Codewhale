import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HEALTH_OUTCOMES, HEALTH_REJECT_CLASSES, UNKNOWN_SCHEMA } from "../src/health";
import worker from "../src/index";
import { KNOWN_SCHEMA_VERSIONS, MAX_BODY_BYTES, type LocalBatch } from "../src/schema";
import { parseVersionLines, tallyIncrements, tallySql } from "../src/tally";
import { LOCAL_VERSION_LINES, harness, localHarness, post, postJson, tallyKey } from "./support";

type Json = Record<string, any>;

const NOW = new Date("2026-12-20T23:59:30Z");
const DAY = "2026-12-20";
const LINES = parseVersionLines(LOCAL_VERSION_LINES);
const read = (path: string): Json => JSON.parse(readFileSync(new URL(path, import.meta.url), "utf8"));
const golden = (): Json => read("./golden/local-aggregates-v7.json");
const historical = [1, 2, 3, 4, 5, 6].map((version) =>
  [version, version === 5 ? "./golden/browser-v5.json" : `../../crates/telemetry/tests/golden/v${version}.json`] as const);
const expected = (batch: Json) => tallyIncrements(batch as LocalBatch, DAY, LINES);
const failed = [{ indexes: ["tally_failed"], blobs: ["tally_failed", "7", ""], doubles: [] }];
const accepted = [{ indexes: ["accepted"], blobs: ["accepted", "7", ""], doubles: [] }];

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"], now: NOW });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("schema 7 without its required bindings", () => {
  it("answers 503 and writes nothing when the totals database is not bound", async () => {
    const { env, written, health, limited } = harness({ health: true, rateLimit: true, ingestRateLimit: true });
    const response = await worker.fetch(postJson(golden()), env);
    expect(response.status).toBe(503);
    expect(await response.text()).toBe("");
    expect(written).toHaveLength(0);
    expect(limited).toEqual([]);
    expect(health).toEqual(failed);
  });

  it("answers 503 and writes nothing when the route rate limiter is not bound", async () => {
    const { env, written, health, tally } = harness({ tally: "ok", health: true, rateLimit: true, versionLines: LOCAL_VERSION_LINES });
    const response = await worker.fetch(postJson(golden()), env);
    expect(response.status).toBe(503);
    expect(await response.text()).toBe("");
    expect(written).toHaveLength(0);
    expect(tally?.queries).toEqual([]);
    expect(tally?.batches).toBe(0);
    expect(health).toEqual(failed);
  });

  it.each(historical)("leaves schema %i accepted and stored as before", async (_version, path) => {
    const batch = read(path);
    const plain = harness();
    expect((await worker.fetch(postJson(batch), plain.env)).status).toBe(204);
    expect(plain.written).toHaveLength(batch.events.length);

    const bound = harness({ tally: "fail", health: true, versionLines: LOCAL_VERSION_LINES });
    expect((await worker.fetch(postJson(batch), bound.env)).status).toBe(204);
    expect(bound.written).toEqual(plain.written);
    expect(bound.tally?.queries).toEqual([]);
    expect(bound.tally?.batches).toBe(0);
    expect(bound.health).toEqual([{ indexes: ["accepted"], blobs: ["accepted", String(batch.schema_version), ""], doubles: [] }]);
  });

  it.each(historical)("still keys the per-install limit on the install id for schema %i", async (_version, path) => {
    const batch = read(path);
    const { env, limited } = harness({ rateLimit: true, ingestRateLimit: true });
    expect((await worker.fetch(postJson(batch), env)).status).toBe(204);
    expect(limited).toEqual([batch.install_id]);
    const blocked = harness({ rateLimit: false });
    expect((await worker.fetch(postJson(batch), blocked.env)).status).toBe(429);
    expect(blocked.written).toHaveLength(0);
  });
});

describe("schema 7 with the totals database", () => {
  it("keeps schema 7 first-party even with the legacy processor fully configured", async () => {
    const outgoing = vi.fn();
    vi.stubGlobal("fetch", outgoing);
    const { env, tally } = localHarness();
    const response = await worker.fetch(postJson(golden()), {
      ...env,
      POSTHOG_HOST: "https://us.i.posthog.com",
      POSTHOG_PROJECT_TOKEN: "phc_local_test_fixture",
      POSTHOG_IP_SAFE_EGRESS_VERIFIED: "true",
    });
    expect(response.status).toBe(204);
    expect(tally?.rows).toEqual(expected(golden()));
    expect(outgoing).not.toHaveBeenCalled();
  });

  it("answers 204 with no body and adds exactly the contract totals", async () => {
    const outgoing = vi.fn();
    vi.stubGlobal("fetch", outgoing);
    const { env, tally, health } = localHarness({ health: true });
    const response = await worker.fetch(postJson(golden()), env);
    expect(response.status).toBe(204);
    expect(await response.text()).toBe("");
    expect(response.headers.get("content-type")).toBeNull();
    const rows = expected(golden());
    expect(tally?.rows).toEqual(rows);
    expect(tally?.batches).toBe(1);
    expect(tally?.statements).toBe(Math.ceil(rows.length / 14));
    expect(tally?.queries).toEqual([tallySql(14), tallySql(rows.length % 14)]);
    expect(health).toEqual(accepted);
    expect(outgoing).not.toHaveBeenCalled();
  });

  it("dates the totals by the receipt day of the collector clock", async () => {
    const { env, tally } = localHarness();
    await worker.fetch(postJson(golden()), env);
    vi.setSystemTime(new Date("2026-12-21T00:00:05Z"));
    await worker.fetch(postJson({ ...golden(), install_id: "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d" }), env);
    const batches = (day: string) => tally?.totals.get(tallyKey({ day, metric: "ingest", k1: "7", k2: "", k3: "", k4: "batches" }));
    expect([batches("2026-12-20"), batches("2026-12-21")]).toEqual([1, 1]);
  });

  it("writes an Analytics Engine row for the picker event and no other", async () => {
    const { env, written } = localHarness();
    await worker.fetch(postJson(golden()), env);
    expect(written).toHaveLength(1);
    expect(written[0].indexes).toEqual([expect.stringMatching(/^picker:[0-9a-f-]{36}$/)]);
    expect(written[0].blobs).toEqual(["provider_picker_usage", "desktop", ...Array(16).fill(""), "7", "9"]);
    expect(written[0].doubles).toEqual([6, 4, ...Array(18).fill(0)]);

    const withoutPicker = localHarness();
    const batch = golden();
    batch.events = batch.events.filter((event: Json) => event.event !== "provider_picker_usage");
    expect((await worker.fetch(postJson(batch), withoutPicker.env)).status).toBe(204);
    expect(withoutPicker.written).toHaveLength(0);
    expect(withoutPicker.tally?.rows.length).toBeGreaterThan(0);
  });

  it("stores the throwaway UUID, the client timestamp and the full version suffix nowhere", async () => {
    const { env, written, health, tally, limited, ingestLimited } = localHarness({ health: true, rateLimit: true });
    const batch: Json = { ...golden(), app_version: "0.10.5-rc.7.internal" };
    expect((await worker.fetch(postJson(batch), env)).status).toBe(204);
    const stored = JSON.stringify([written, health, tally?.rows, tally?.queries, limited, ingestLimited]);
    expect(stored).not.toContain(batch.install_id);
    expect(stored).not.toContain(batch.install_id.slice(0, 8));
    expect(stored).not.toContain(batch.sent_at);
    expect(stored).not.toContain("rc.7.internal");
    expect(stored).toContain("0.10.5-pre");
  });

  it("never hands the throwaway UUID to the per-install rate limiter", async () => {
    const allowed = localHarness({ rateLimit: true });
    expect((await worker.fetch(postJson(golden()), allowed.env)).status).toBe(204);
    expect(allowed.limited).toEqual([]);
    expect(allowed.ingestLimited).toEqual(["/v1/telemetry"]);

    const refusing = localHarness({ rateLimit: false, health: true });
    expect((await worker.fetch(postJson(golden()), refusing.env)).status).toBe(204);
    expect(refusing.limited).toEqual([]);
    expect(refusing.health).toEqual(accepted);
  });

  it("applies the route rate limit before any write", async () => {
    const { env, written, tally, health } = localHarness({ ingestRateLimit: false, health: true });
    expect((await worker.fetch(postJson(golden()), env)).status).toBe(429);
    expect(written).toHaveLength(0);
    expect(tally?.batches).toBe(0);
    expect(health.map((point) => point.indexes)).toEqual([["rate_limited"]]);
  });

  it("waits for the totals write before answering or writing anything else", async () => {
    const { env, written, health, tally } = localHarness({ health: true });
    let release = (): void => undefined;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const inner = tally!.db.batch.bind(tally!.db);
    tally!.db.batch = async (statements) => { await gate; return inner(statements); };
    let answered = false;
    const pending = worker.fetch(postJson(golden()), env).then((response) => {
      answered = true;
      return response;
    });
    for (let turn = 0; turn < 20; turn += 1) await new Promise((resolve) => setTimeout(resolve, 0));
    expect(answered).toBe(false);
    expect(written).toHaveLength(0);
    expect(health).toHaveLength(0);
    expect(tally?.rows).toHaveLength(0);
    release();
    const response = await pending;
    expect(response.status).toBe(204);
    expect(tally?.rows.length).toBeGreaterThan(0);
    expect(written).toHaveLength(1);
    expect(health.map((point) => point.indexes)).toEqual([["accepted"]]);
  });

  it.each(["fail", "throw"] as const)("answers 503 and writes nothing when the database write would %s", async (mode) => {
    const { env, written, health, tally } = localHarness({ tally: mode, health: true, rateLimit: true });
    const response = await worker.fetch(postJson(golden()), env);
    expect(response.status).toBe(503);
    expect(await response.text()).toBe("");
    expect(tally?.rows).toHaveLength(0);
    expect(written).toHaveLength(0);
    expect(health).toEqual(failed);
  });

  it("writes the picker row only after the totals are stored", async () => {
    const picker = read("./golden/provider-picker-v7.json");
    const failing = localHarness({ tally: "fail", health: true });
    expect((await worker.fetch(postJson(picker), failing.env)).status).toBe(503);
    expect(failing.written).toHaveLength(0);
    const working = localHarness({ health: true });
    expect((await worker.fetch(postJson(picker), working.env)).status).toBe(204);
    expect(working.written).toHaveLength(1);
    expect(working.tally?.batches).toBe(1);
  });

  it("answers 204 once the totals are stored even if the picker row cannot be written", async () => {
    const { env, written, health, tally } = localHarness({ telemetry: "throw", health: true });
    const response = await worker.fetch(postJson(golden()), env);
    expect(response.status).toBe(204);
    expect(await response.text()).toBe("");
    expect(written).toHaveLength(0);
    expect(tally?.batches).toBe(1);
    expect(tally?.rows).toEqual(expected(golden()));
    expect(tally?.totals.get(tallyKey({ day: DAY, metric: "ingest", k1: "7", k2: "", k3: "", k4: "batches" }))).toBe(1);
    expect(health).toEqual(accepted);
  });

  it("answers 204 once the totals are stored even if the health point cannot be written", async () => {
    const { env, written, tally } = localHarness({ health: "throw" });
    expect((await worker.fetch(postJson(golden()), env)).status).toBe(204);
    expect(written).toHaveLength(1);
    expect(tally?.batches).toBe(1);
    const both = localHarness({ health: "throw", telemetry: "throw" });
    expect((await worker.fetch(postJson(golden()), both.env)).status).toBe(204);
    expect(both.tally?.batches).toBe(1);
  });

  it("stores a retried batch once the database recovers", async () => {
    const { env, written, health, tally } = localHarness({ health: true });
    const inner = tally!.db.batch.bind(tally!.db);
    let failures = 2;
    tally!.db.batch = async (statements) => {
      if (failures > 0) {
        failures -= 1;
        throw new Error("D1_ERROR: transient");
      }
      return inner(statements);
    };
    const statuses: number[] = [];
    for (let attempt = 0; attempt < 3; attempt += 1) {
      statuses.push((await worker.fetch(postJson(golden()), env)).status);
    }
    expect(statuses).toEqual([503, 503, 204]);
    expect(written).toHaveLength(1);
    expect(tally?.totals.get(tallyKey({ day: DAY, metric: "ingest", k1: "7", k2: "", k3: "", k4: "batches" }))).toBe(1);
    expect(health.map((point) => point.indexes[0])).toEqual(["tally_failed", "tally_failed", "accepted"]);
  });

  it("never lets a failing health sink change the answer", async () => {
    for (const [tally, status] of [["ok", 204], ["fail", 503]] as const) {
      const { env } = localHarness({ tally, health: "throw" });
      expect((await worker.fetch(postJson(golden()), env)).status).toBe(status);
    }
    const { env, written } = harness({ health: "throw" });
    expect((await worker.fetch(postJson(read("../../crates/telemetry/tests/golden/v1.json")), env)).status).toBe(204);
    expect(written).toHaveLength(4);
    expect((await worker.fetch(postJson({ nope: true }), env)).status).toBe(400);
    expect((await worker.fetch(post("{"), env)).status).toBe(400);
  });

  it("adds repeated batches onto the same daily totals", async () => {
    const { env, tally } = localHarness();
    for (let index = 0; index < 4; index += 1) {
      const batch = { ...golden(), install_id: crypto.randomUUID() };
      expect((await worker.fetch(postJson(batch), env)).status).toBe(204);
    }
    const total = (metric: string, k1: string, k2: string, k3: string, k4: string) =>
      tally?.totals.get(tallyKey({ day: DAY, metric, k1, k2, k3, k4 }));
    expect(total("ingest", "7", "", "", "batches")).toBe(4);
    expect(total("ingest", "7", "", "", "events")).toBe(36);
    expect(total("activity_gap", "home", "interactive", "engaged", "3")).toBe(4);
    expect(total("outcome", "desktop", "interactive", "0.10.5", "turns_ok")).toBe(36);
    expect(total("outcome", "desktop", "interactive", "0.10.5", "reports")).toBe(4);
    expect(total("feedback", "desktop", "did_that_fix_it", "no", "wrong_result")).toBe(4);
  });
});

describe("closed keys at the handler", () => {
  it.each([
    ["no variable", undefined],
    ["an empty variable", ""],
    ["a variable with no valid line", "latest, v0.10, 0.10.5"],
    ["a variable without this line", "0.11,1.0"],
  ])("stores the version as other with %s", async (_label, versionLines) => {
    const { env, tally } = harness({ tally: "ok", ingestRateLimit: true, versionLines });
    expect((await worker.fetch(postJson(golden()), env)).status).toBe(204);
    expect(JSON.stringify(tally?.rows)).not.toContain("0.10.5");
    expect(tally?.totals.get(tallyKey({ day: DAY, metric: "outcome", k1: "desktop", k2: "interactive", k3: "other", k4: "reports" }))).toBe(1);
    expect(tally?.totals.get(tallyKey({ day: DAY, metric: "activity_version", k1: "other", k2: "interactive", k3: "engaged", k4: "" }))).toBe(1);
  });

  it("stores a version from a listed line and other for the rest", async () => {
    const { env, tally } = localHarness();
    for (const app_version of ["0.10.5", "0.11.0-rc.1", "0.12.0", "7.7.7"]) {
      expect((await worker.fetch(postJson({ ...golden(), app_version }), env)).status).toBe(204);
    }
    const versions = new Set(tally?.rows.filter((row) => row.metric === "outcome").map((row) => row.k3));
    expect([...versions]).toEqual(["0.10.5", "0.11.0-pre", "other"]);
    expect(JSON.stringify(tally?.rows)).not.toMatch(/0\.12\.0|7\.7\.7/);
  });
});

describe("privacy regression", () => {
  const FORBIDDEN_KEYS = ["path", "prompt", "model_name", "error", "url", "query"];
  const SECRET = "/Users/someone/private-repo/src/secret.rs";

  function mutations(): Array<[string, Json]> {
    const cases: Array<[string, Json]> = [];
    const visit = (pick: (root: Json) => Json, where: string): void => {
      for (const key of FORBIDDEN_KEYS) {
        for (const value of [SECRET, 1, null, { nested: SECRET }]) {
          const root = golden();
          pick(root)[key] = value;
          cases.push([`${where}.${key} = ${JSON.stringify(value)}`, root]);
        }
      }
      const node = pick(golden());
      for (const [key, child] of Object.entries(node)) {
        if (Array.isArray(child)) {
          child.forEach((item, index) => {
            if (typeof item === "object" && item !== null) visit((root) => pick(root)[key][index], `${where}.${key}[${index}]`);
          });
        } else if (typeof child === "object" && child !== null) {
          visit((root) => pick(root)[key], `${where}.${key}`);
        }
      }
    };
    visit((root) => root, "batch");
    return cases;
  }

  it("visits the envelope, every event and every nested object", () => {
    const places = new Set(mutations().map(([name]) => name.split(" = ")[0].replace(/\.[a-z_]+$/, "")));
    expect([...places].sort()).toEqual([
      "batch",
      ...Array.from({ length: 9 }, (_, index) => `batch.events[${index}]`),
      "batch.events[2].features",
      "batch.events[3].counters",
      "batch.events[4].counters",
      "batch.events[5].counters",
      "batch.events[6].counters",
      "batch.events[8].counters",
    ].sort());
  });

  it("refuses an extra key at any nesting level with 400 and zero writes", async () => {
    const { env, written, health, tally } = localHarness({ health: true });
    const cases = mutations();
    expect(cases).toHaveLength(16 * FORBIDDEN_KEYS.length * 4);
    for (const [name, body] of cases) {
      const response = await worker.fetch(postJson(body), env);
      expect(response.status, name).toBe(400);
      expect(await response.text()).toBe("");
    }
    expect(written).toHaveLength(0);
    expect(tally?.queries).toEqual([]);
    expect(tally?.batches).toBe(0);
    expect(health).toHaveLength(cases.length);
    expect(JSON.stringify(health)).not.toContain("secret");
    expect(new Set(health.map((point) => JSON.stringify(point)))).toEqual(new Set([
      JSON.stringify({ indexes: ["rejected"], blobs: ["rejected", "7", "envelope"], doubles: [] }),
      JSON.stringify({ indexes: ["rejected"], blobs: ["rejected", "7", "event"], doubles: [] }),
    ]));
  });

  it("refuses content smuggled into closed fields with 400 and zero writes", async () => {
    const smuggled: Json[] = [];
    const push = (change: (batch: Json) => void): void => {
      const batch = golden();
      change(batch);
      smuggled.push(batch);
    };
    push((batch) => { batch.surface = SECRET; });
    push((batch) => { batch.os = "darwin-27.3.0-hostname.local"; });
    push((batch) => { batch.app_version = "0.10.5+/Users/someone"; });
    push((batch) => { batch.app_version = "0.10.5-rc 1"; });
    push((batch) => { batch.install_id = "someone@example.com"; });
    push((batch) => { batch.events[0].run_class = "someone@example.com"; });
    push((batch) => { batch.events[1].elapsed = "cargo build --release"; });
    push((batch) => { batch.events[2].features = { "mcp:github/private-repo": "first" }; });
    push((batch) => { batch.events[2].features.agent = "refactor the billing module"; });
    push((batch) => { batch.events[3].counters.sessions = SECRET; });
    push((batch) => { batch.events[4].provider = "Acme Internal Gateway"; });
    push((batch) => { batch.events[4].provider = "acme_internal_gateway"; });
    push((batch) => { batch.events[4].model = "Acme Private Model v2"; });
    push((batch) => { batch.events[4].model = "sk-ant-api03 secret"; });
    push((batch) => { batch.events[5].counters.opens = "anthropic"; });
    push((batch) => { batch.events[6].counters.window_ready = { title: "secret.rs" }; });
    push((batch) => { batch.events[7].reason = "the agent deleted src/secret.rs"; });
    push((batch) => { batch.events[7].prompt = "why did it fail on my repo?"; });
    push((batch) => { batch.events[8].counters.flush_failed = "ECONNREFUSED 10.0.0.12:443"; });
    const { env, written, health, tally } = localHarness({ health: true });
    for (const [index, body] of smuggled.entries()) {
      const response = await worker.fetch(postJson(body), env);
      expect(response.status, `case ${index}`).toBe(400);
    }
    expect(written).toHaveLength(0);
    expect(tally?.batches).toBe(0);
    expect(JSON.stringify(health)).not.toMatch(/secret|someone|Acme|acme|anthropic|ECONNREFUSED|cargo|darwin/);
  });

  it.each([
    ["an email address as the model", "anthropic", "someone@example.com", "anthropic", "other"],
    ["a path as the model", "anthropic", "users/someone/private-repo/src/secret.rs", "anthropic", "other"],
    ["a key-like string as the model", "openai", "sk-ant-api03-4f9a2b7c1d8e", "openai", "other"],
    ["a private model name", "openrouter", "acme-private-model-v2", "openrouter", "other"],
    ["a hostname as the model", "custom", "gpu-box-7.corp.example.com:8080", "custom", "other"],
    ["a hostname as the provider", "gpu-box-7-corp-example-com", "claude-opus-5-5", "other", "claude-opus-5-5"],
    ["a provider table name", "acme-internal-gateway", "claude-opus-5-5", "other", "claude-opus-5-5"],
    ["a key-like string as the provider", "sk-live-4f9a2b7c1d8e", "other", "other", "other"],
    ["an account-like provider", "someone-example-com", "someone@example.com", "other", "other"],
  ])("accepts %s but stores only other", async (_label, provider, model, storedProvider, storedModel) => {
    const { env, written, health, tally, limited, ingestLimited } = localHarness({ health: true, rateLimit: true });
    const batch = golden();
    batch.events[4] = { ...batch.events[4], provider, model };
    const response = await worker.fetch(postJson(batch), env);
    expect(response.status).toBe(204);
    const models = tally?.rows.filter((row) => row.metric === "model") ?? [];
    expect(models.length).toBeGreaterThan(0);
    expect(new Set(models.map((row) => `${row.k1}|${row.k2}`))).toEqual(new Set([`${storedProvider}|${storedModel}`]));
    const stored = JSON.stringify([written, health, tally?.rows, tally?.queries, limited, ingestLimited]);
    for (const submitted of [provider, model]) {
      if (submitted === storedProvider || submitted === storedModel) continue;
      expect(stored, submitted).not.toContain(submitted);
    }
  });

  it("stores no string from a batch that is not a closed key", async () => {
    const { env, tally } = localHarness();
    const batch = golden();
    batch.events[4] = { ...batch.events[4], provider: "acme-internal-gateway", model: "acme-private-model-v2" };
    batch.app_version = "3.14.15-internal.build.7";
    expect((await worker.fetch(postJson(batch), env)).status).toBe(204);
    const allowed = new Set<string>([
      "", "7", "home", "desktop", "macos", "interactive", "engaged", "other", "new", "none", "reports", "batches", "events",
      "first_turn_ok", "5_60m", "1_2", "agent", "code_mode", "repeat", "first", "did_that_fix_it", "no", "wrong_result",
      "opens", "selections", "3", "12",
    ]);
    for (const row of tally?.rows ?? []) {
      for (const key of [row.k1, row.k2, row.k3]) expect(allowed, `${row.metric}: ${key}`).toContain(key);
      expect(row.k4 === "" || /^[a-z0-9_]+$/.test(row.k4), `${row.metric}: ${row.k4}`).toBe(true);
    }
    expect(JSON.stringify(tally?.rows)).not.toMatch(/acme|3\.14\.15|internal/);
  });
});

describe("ingest health", () => {
  const point = (outcome: string, schema: string, rejectClass = "") =>
    ({ indexes: [outcome], blobs: [outcome, schema, rejectClass], doubles: [] });

  it("is skipped silently when the dataset is not bound", async () => {
    const { env, health } = localHarness();
    expect((await worker.fetch(postJson(golden()), env)).status).toBe(204);
    expect((await worker.fetch(postJson({}), env)).status).toBe(400);
    expect(health).toHaveLength(0);
  });

  it.each(KNOWN_SCHEMA_VERSIONS)("counts an accepted schema %i batch under its version", async (version) => {
    const batch = version === 7 ? golden() : read(historical[version - 1][1]);
    const { env, health } = localHarness({ health: true });
    expect((await worker.fetch(postJson(batch), env)).status).toBe(204);
    expect(health).toEqual([point("accepted", String(version))]);
  });

  it("counts rejects by closed class and never by reason", async () => {
    const { env, health } = localHarness({ health: true });
    const cases: Array<[Request, number, ReturnType<typeof point>]> = [
      [post("not json at all"), 400, point("rejected", UNKNOWN_SCHEMA, "not_json")],
      [post(new Uint8Array([0xff, 0xfe, 0x7b])), 400, point("rejected", UNKNOWN_SCHEMA, "not_json")],
      [post("x".repeat(MAX_BODY_BYTES + 1)), 413, point("rejected", UNKNOWN_SCHEMA, "too_large")],
      [postJson({ ...golden(), schema_version: 99 }), 400, point("rejected", UNKNOWN_SCHEMA, "schema_version")],
      [postJson({ ...golden(), schema_version: "7" }), 400, point("rejected", UNKNOWN_SCHEMA, "schema_version")],
      [postJson({ ...golden(), schema_version: "/etc/passwd" }), 400, point("rejected", UNKNOWN_SCHEMA, "schema_version")],
      [postJson([golden()]), 400, point("rejected", UNKNOWN_SCHEMA, "envelope")],
      [postJson("secret prompt text"), 400, point("rejected", UNKNOWN_SCHEMA, "envelope")],
      [postJson({ ...golden(), tty: true }), 400, point("rejected", "7", "envelope")],
      [postJson({ ...golden(), app_version: "100.0.0" }), 400, point("rejected", "7", "envelope")],
      [postJson({ ...golden(), path: "/Users/someone" }), 400, point("rejected", "7", "envelope")],
      [postJson({ ...golden(), events: [] }), 400, point("rejected", "7", "event")],
      [postJson({ ...golden(), events: [golden().events[0], golden().events[0]] }), 400, point("rejected", "7", "event")],
      [postJson({ ...golden(), events: [{ event: "session_start", source: "interactive" }] }), 400, point("rejected", "7", "event")],
      [postJson({ ...read(historical[5][1]), events: [{ event: "prompt", text: "secret prompt text" }] }), 400, point("rejected", "6", "event")],
      [postJson({ ...read(historical[0][1]), surface: "desktop" }), 400, point("rejected", "1", "envelope")],
    ];
    for (const [request, status, expectedPoint] of cases) {
      const before = health.length;
      expect((await worker.fetch(request, env)).status).toBe(status);
      expect(health.slice(before)).toEqual([expectedPoint]);
    }
    expect(JSON.stringify(health)).not.toMatch(/secret|passwd|someone/);
  });

  it("counts a declared oversize body as too_large", async () => {
    const { env, health } = harness({ health: true });
    const request = post("{}");
    request.headers.set("content-length", String(MAX_BODY_BYTES + 1));
    expect((await worker.fetch(request, env)).status).toBe(413);
    expect(health).toEqual([point("rejected", UNKNOWN_SCHEMA, "too_large")]);
  });

  it("counts both rate limits, with the version only once the body has been read", async () => {
    const early = localHarness({ ingestRateLimit: false, health: true });
    expect((await worker.fetch(postJson(golden()), early.env)).status).toBe(429);
    expect(early.health).toEqual([point("rate_limited", UNKNOWN_SCHEMA)]);
    const late = harness({ rateLimit: false, health: true });
    expect((await worker.fetch(postJson(read(historical[5][1])), late.env)).status).toBe(429);
    expect(late.health).toEqual([point("rate_limited", "6")]);
  });

  it("does not count requests that are refused before the size check", async () => {
    const { env, health } = harness({ health: true });
    const get = new Request("https://telemetry.invalid/v1/telemetry", { method: "GET" });
    expect((await worker.fetch(get, env)).status).toBe(405);
    expect((await worker.fetch(post("{}", { path: "/" }), env)).status).toBe(404);
    expect((await worker.fetch(post("{}", { contentType: "text/plain" }), env)).status).toBe(415);
    expect(health).toHaveLength(0);
  });

  it("only ever writes the closed outcome, version and reject class", async () => {
    const { env, health } = localHarness({ tally: "fail", health: true, rateLimit: true, ingestRateLimit: 5 });
    const bodies: unknown[] = [
      golden(), read(historical[0][1]), { ...golden(), tty: 1 }, { schema_version: 3 }, null, 7,
      { ...golden(), events: [{}] }, golden(), golden(),
    ];
    for (const body of bodies) await worker.fetch(postJson(body), env);
    expect(health).toHaveLength(bodies.length);
    for (const row of health) {
      expect(row.indexes).toHaveLength(1);
      expect(HEALTH_OUTCOMES).toContain(row.indexes[0]);
      expect(row.blobs).toHaveLength(3);
      expect(row.blobs[0]).toBe(row.indexes[0]);
      expect([UNKNOWN_SCHEMA, ...KNOWN_SCHEMA_VERSIONS.map(String)]).toContain(row.blobs[1]);
      expect(["", ...HEALTH_REJECT_CLASSES]).toContain(row.blobs[2]);
      expect(row.blobs[2] !== "").toBe(row.indexes[0] === "rejected");
      expect(row.doubles).toEqual([]);
    }
    expect(new Set(health.map((row) => row.indexes[0]))).toEqual(new Set(HEALTH_OUTCOMES));
  });
});
