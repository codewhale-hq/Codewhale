import { beforeAll, beforeEach, describe, expect, it } from "vitest";
import { resetAccessCache } from "../src/access";
import { handleFetch, resetResponseCache, route } from "../src/index";
import type { LegacyData, LegacyWindow } from "../src/legacy";
import { CATALOG } from "../src/metrics/catalog";
import { answer, FakeD1, INSTALL_A } from "./support";
import { legacyFixture } from "./support/legacy-fixture.mjs";
import { simulate } from "./support/simulate.mjs";
import { asD1, openDatabase } from "./support/sqlite-d1.mjs";
import { createSqliteSink } from "./support/tally.mjs";

const TEAM = "codewhale";
const AUD = "aud-123";
const NOW = new Date("2026-12-20T12:00:00Z");
const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i;
const TOP_LEVEL = ["generated_at", "data_through", "period", "suppression", "sources", "headline", "series", "retention", "activation", "surfaces", "features", "outcomes", "models", "shell", "feedback", "picker", "health", "legacy", "anomalies", "release", "struggles", "weekly_summary", "trust", "annotations", "catalog"];

const b64 = (input: ArrayBuffer | string) => {
  const bytes = typeof input === "string" ? new TextEncoder().encode(input) : new Uint8Array(input);
  return btoa(String.fromCharCode(...bytes)).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};

async function signer() {
  const pair = (await crypto.subtle.generateKey({ name: "RSASSA-PKCS1-v1_5", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]), hash: "SHA-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const jwk = (await crypto.subtle.exportKey("jwk", pair.publicKey)) as JsonWebKey;
  const token = async (claims: Record<string, unknown>) => {
    const head = b64(JSON.stringify({ alg: "RS256", kid: "k1" }));
    const body = b64(JSON.stringify(claims));
    const sig = await crypto.subtle.sign("RSASSA-PKCS1-v1_5", pair.privateKey, new TextEncoder().encode(`${head}.${body}`));
    return `${head}.${body}.${b64(sig)}`;
  };
  return { jwk: { ...jwk, kid: "k1" }, token };
}

function workerEnv(queries: string[] = []) {
  return {
    ACCESS_TEAM_DOMAIN: TEAM,
    ACCESS_AUD: AUD,
    ANALYTICS_SQL: {
      async query({ query }: { query: string }) {
        queries.push(query);
        return { data: (answer(query) as Record<string, unknown>[]).map((row) => ({ ...row, index1: INSTALL_A })) };
      },
    },
    DB: new FakeD1(),
    ASSETS: { fetch: async () => new Response("<!doctype html><title>x</title>", { headers: { "content-type": "text/html; charset=utf-8" } }) },
  };
}

describe("v2 API behind Access", () => {
  beforeEach(() => {
    resetAccessCache();
    resetResponseCache();
  });

  it("fails closed on every new route: 503 without Access configuration, 403 without a valid token, 405 for writes", async () => {
    for (const path of ["/api/v2/overview", "/api/v2/catalog", "/api/v2/catalog?format=md", "/", "/app.js"]) {
      const request = new Request(`https://stats.test${path}`);
      expect((await handleFetch(request, { ...workerEnv(), ACCESS_AUD: "" }, NOW)).status, path).toBe(503);
      expect((await handleFetch(request, { ...workerEnv(), ACCESS_TEAM_DOMAIN: "" }, NOW)).status, path).toBe(503);
      expect((await handleFetch(request, workerEnv(), NOW)).status, path).toBe(403);
      expect((await handleFetch(new Request(`https://stats.test${path}`, { headers: { "cf-access-jwt-assertion": "a.b.c" } }), workerEnv(), NOW)).status, path).toBe(403);
      expect((await handleFetch(new Request(`https://stats.test${path}`, { method: "POST" }), workerEnv(), NOW)).status, path).toBe(405);
    }
  });

  it("serves the overview and the catalog with a valid token, cached, with no install id anywhere", async () => {
    const { jwk, token } = await signer();
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async () => new Response(JSON.stringify({ keys: [jwk] }))) as typeof fetch;
    try {
      const queries: string[] = [];
      const env = workerEnv(queries);
      const headers = { "cf-access-jwt-assertion": await token({ iss: `https://${TEAM}.cloudflareaccess.com`, aud: [AUD], exp: NOW.getTime() / 1000 + 600 }) };
      const response = await handleFetch(new Request("https://stats.test/api/v2/overview?days=7", { headers }), env, NOW);
      expect(response.status).toBe(200);
      expect(response.headers.get("cache-control")).toBe("private, max-age=300");
      expect(response.headers.get("x-content-type-options")).toBe("nosniff");
      const text = await response.text();
      expect(text).not.toMatch(UUID);
      expect(text).not.toMatch(/install_id|index1/);
      const body = JSON.parse(text);
      expect(Object.keys(body)).toEqual(TOP_LEVEL);
      expect(body).toMatchObject({ data_through: "2026-12-19", period: { days: 7, from: "2026-12-13", to: "2026-12-19", previous_from: "2026-12-06", previous_to: "2026-12-12" } });
      expect(body.sources.legacy).toMatchObject({ available: true, source: "binding", failed: [] });
      expect(body.sources.exact).toMatchObject({ available: true, has_data: false });
      expect(body.headline.source).toBe("legacy");
      expect(body.legacy.windows.values.reach_7d).toBe(17);
      const before = queries.length;
      expect(before).toBeGreaterThan(20);
      await handleFetch(new Request("https://stats.test/api/v2/overview?days=7", { headers }), env, NOW);
      expect(queries.length).toBe(before);
      const expired = { "cf-access-jwt-assertion": await token({ iss: `https://${TEAM}.cloudflareaccess.com`, aud: [AUD], exp: 1 }) };
      expect((await handleFetch(new Request("https://stats.test/api/v2/overview?days=7", { headers: expired }), env, NOW)).status).toBe(403);

      const catalog = await handleFetch(new Request("https://stats.test/api/v2/catalog", { headers }), env, NOW);
      expect((await catalog.json()).catalog).toHaveLength(CATALOG.length);
      const markdown = await handleFetch(new Request("https://stats.test/api/v2/catalog?format=md", { headers }), env, NOW);
      expect(markdown.headers.get("content-type")).toBe("text/markdown; charset=utf-8");
      expect(await markdown.text()).toContain("# Codewhale metrics dictionary");

      const page = await handleFetch(new Request("https://stats.test/", { headers }), env, NOW);
      expect(page.status).toBe(200);
      const csp = page.headers.get("content-security-policy") ?? "";
      expect(csp).toContain("default-src 'none'");
      expect(csp).toContain("script-src 'self'");
      expect(csp).not.toMatch(/unsafe-inline|unsafe-eval|https?:/);
      expect((await handleFetch(new Request("https://stats.test/api/stats?days=7", { headers }), env, NOW)).status).toBe(200);
      expect((await handleFetch(new Request("https://stats.test/api/trend", { headers }), env, NOW)).status).toBe(200);
    } finally {
      globalThis.fetch = realFetch;
    }
  });
});

describe("route without the Access gate", () => {
  let database: ReturnType<typeof openDatabase>;
  let release: { version: string; day: string };
  const legacy = async (window: LegacyWindow) => legacyFixture(window, { interactiveScale: 0.05 }) as LegacyData;

  beforeAll(() => {
    database = openDatabase();
    database.exec("BEGIN");
    release = simulate({ days: 70, preexisting: 90, arrivalsPerDay: 7, automationDevices: 8, ciPerDay: 4, devDevices: 2, internalDevices: 2, serviceDevices: 4 }, createSqliteSink(database)).release;
    database.exec("COMMIT");
    database.prepare("INSERT INTO annotations (day, kind, label) VALUES (?, ?, ?)").run("2026-12-15", "incident", "Provider outage");
    expect(() => database.prepare("INSERT INTO annotations (day, kind, label) VALUES (?, ?, ?)").run("2026-12-16", "nonsense", "ignored")).toThrow();
  }, 60_000);

  beforeEach(() => resetResponseCache());

  it("returns everything the dashboard needs in one response, each metric with its descriptor", async () => {
    const response = await route(new Request("http://127.0.0.1/api/v2/overview?days=28"), { DB: asD1(database, { readOnly: true }) }, NOW, { legacy });
    expect(response.status).toBe(200);
    const text = await response.text();
    expect(text).not.toMatch(UUID);
    const body = JSON.parse(text);
    expect(Object.keys(body)).toEqual(TOP_LEVEL);
    expect(body.headline.source).toBe("exact");
    expect(body.headline.adoption.share).toBeGreaterThan(0.5);
    const descriptorKeys = ["id", "label", "definition", "unit", "source", "confidence", "caveats"];
    for (const metric of [...body.headline.exact, ...body.headline.legacy]) {
      for (const field of descriptorKeys) expect(metric[field], `${metric.id}.${field}`).toBeDefined();
      expect(metric).toHaveProperty("value");
      expect(metric).toHaveProperty("previous");
      expect(metric).toHaveProperty("change");
    }
    for (const section of ["retention", "activation", "surfaces", "features", "outcomes", "models", "shell", "feedback", "picker", "health", "anomalies", "release", "struggles", "trust"]) {
      for (const field of descriptorKeys) expect(body[section][field], `${section}.${field}`).toBeDefined();
    }
    expect(body.headline.exact.map((metric: { id: string }) => metric.id)).toEqual(["engaged_devices_daily", "engaged_devices_7d", "engaged_devices_28d", "new_devices", "returning_devices", "stickiness"]);
    expect(body.headline.legacy.every((metric: { source: string; confidence: string }) => metric.source === "legacy" && metric.confidence === "low")).toBe(true);
    expect(body.series.days).toHaveLength(28);
    expect(body.series.days[27]).toMatchObject({ day: "2026-12-19", exact: { engaged: expect.any(Number) }, legacy: { interactive_ids: expect.any(Number) } });
    expect(body.retention.curve).toHaveLength(31);
    expect(body.retention.callouts.map((item: { n: number }) => item.n)).toEqual([1, 7, 30]);
    expect(body.activation.funnel.stages).toHaveLength(4);
    expect(body.features.rows).toHaveLength(13);
    expect(body.release).toMatchObject({ status: "compared", newest: release.version });
    expect(body.struggles.items.length).toBeGreaterThan(2);
    expect(body.weekly_summary.sections.map((section: { id: string }) => section.id)).toEqual(["usage", "retention", "features", "release", "priorities", "trust"]);
    expect(body.trust.items.length).toBe(10);
    const storeItem = body.trust.items.find((item: { id: string }) => item.id === "store_size");
    const rows = (database.prepare("SELECT COUNT(*) AS n FROM exact_daily").get() as { n: number }).n;
    const recent = (database.prepare("SELECT COUNT(*) AS n FROM exact_daily WHERE day >= '2026-12-13'").get() as { n: number }).n;
    expect(storeItem).toMatchObject({ status: "good", value: rows, display: `${rows.toLocaleString("en-US")} rows, ${recent.toLocaleString("en-US")} dated in the last 7 days` });
    expect(recent).toBeGreaterThan(0);
    expect(body.suppression.why).toContain("does not make it impossible");
    expect(body.catalog.filter((entry: { source: string }) => entry.source === "exact").every((entry: { caveats: string[] }) => entry.caveats.some((caveat) => caveat.includes("without authentication")))).toBe(true);
    expect(text).not.toMatch(/cannot be reconstructed/);
    expect(body.annotations).toContainEqual({ day: "2026-12-15", kind: "incident", label: "Provider outage", derived: false });
    expect(body.annotations.some((item: { label: string }) => item.label === "ignored")).toBe(false);
    expect(body.catalog).toHaveLength(CATALOG.length);
    const ids = new Set(body.catalog.map((entry: { id: string }) => entry.id));
    for (const finding of body.anomalies.latest) expect(ids.has(finding.metric), finding.metric).toBe(true);
    for (const item of body.struggles.items) expect(ids.has(item.metric), item.metric).toBe(true);
    for (const item of body.trust.items) if (item.metric !== null) expect(ids.has(item.metric), item.metric).toBe(true);
  });

  it("measures adoption as exact launch device-days over legacy interactive id-days, capped at 100%", async () => {
    const at = async (interactiveScale: number) => {
      resetResponseCache();
      const loader = async (window: LegacyWindow) => legacyFixture(window, { interactiveScale }) as LegacyData;
      return (await (await route(new Request("http://127.0.0.1/api/v2/overview?days=28"), { DB: asD1(database, { readOnly: true }) }, NOW, { legacy: loader })).json()) as { headline: { source: string; adoption: { share: number; exact_launch_device_days_7d: number; legacy_interactive_id_days_7d: number; definition: string }; exact: { confidence: string }[] }; trust: { items: { id: string; status: string; value: number }[] } };
    };
    const mostly = await at(0.05);
    expect(mostly.headline.adoption.exact_launch_device_days_7d).toBeGreaterThan(mostly.headline.adoption.legacy_interactive_id_days_7d);
    expect(mostly.headline.adoption.share).toBe(1);
    expect(mostly.headline.source).toBe("exact");
    const partial = await at(20);
    const adoption = partial.headline.adoption;
    expect(adoption.share).toBeCloseTo(adoption.exact_launch_device_days_7d / adoption.legacy_interactive_id_days_7d, 12);
    expect(adoption.share).toBeLessThan(0.5);
    expect(adoption.share).toBeGreaterThan(0);
    expect(adoption.definition).toContain("divided by legacy interactive id-days");
    expect(partial.headline.source).toBe("legacy");
    expect(partial.headline.exact.every((metric) => metric.confidence === "low")).toBe(true);
    expect(partial.trust.items.find((item) => item.id === "exact_share")).toMatchObject({ value: adoption.share });
  });

  it("accepts 1 to 90 days and falls back to 28 otherwise", async () => {
    const days = async (query: string) => (await (await route(new Request(`http://127.0.0.1/api/v2/overview${query}`), { DB: asD1(database, { readOnly: true }) }, NOW, { legacy })).json()).period.days;
    expect(await days("?days=90")).toBe(90);
    resetResponseCache();
    expect(await days("?days=91")).toBe(28);
    resetResponseCache();
    expect(await days("?days=abc")).toBe(28);
    resetResponseCache();
    expect(await days("")).toBe(28);
  });

  it("stays useful and says so when a source is missing", async () => {
    const neither = await (await route(new Request("http://127.0.0.1/api/v2/overview"), {}, NOW)).json();
    expect(neither.sources).toMatchObject({ exact: { available: false, error: "no_exact_store" }, legacy: { available: false, error: "no_analytics_source" } });
    expect(neither.headline).toMatchObject({ source: "legacy", exact: [], legacy: [] });
    expect(neither.trust.grade).toBe("poor");
    resetResponseCache();
    const failing = { legacy: async () => { throw new Error("boom"); } };
    const exactOnly = await (await route(new Request("http://127.0.0.1/api/v2/overview"), { DB: asD1(database, { readOnly: true }) }, NOW, failing)).json();
    expect(exactOnly.sources.legacy).toMatchObject({ available: false, error: "query_failed" });
    expect(exactOnly.headline.source).toBe("exact");
    resetResponseCache();
    const broken = { prepare: () => { throw new Error("no such table: exact_daily"); }, batch: async () => [] };
    const legacyOnly = await (await route(new Request("http://127.0.0.1/api/v2/overview"), { DB: broken }, NOW, { legacy })).json();
    expect(legacyOnly.sources.exact).toMatchObject({ available: false, error: "exact_store_unavailable" });
    expect(legacyOnly.headline.source).toBe("legacy");
    expect(legacyOnly.headline.legacy.length).toBeGreaterThan(3);
    expect(legacyOnly.retention.available).toBe(false);
    expect(legacyOnly.weekly_summary.text).toContain("rotating ids, not people");
    expect(legacyOnly.period).toMatchObject({ days: 28, from: "2026-11-22", to: "2026-12-19" });
    for (const name of ["tools", "versions", "exits"]) expect(legacyOnly.legacy[name].window, name).toEqual({ from: "2026-11-22", to: "2026-12-19", days: 28 });
    expect(legacyOnly.models.legacy.window).toEqual({ from: "2026-11-22", to: "2026-12-19", days: 28 });
    expect(legacyOnly.legacy.daily_days).toBe(28);
    expect(legacyOnly.legacy.versions.rows.every((row: Record<string, unknown>) => !("first_seen" in row))).toBe(true);
    expect(legacyOnly.annotations).toContainEqual({ day: "2026-12-08", kind: "release", label: "v0.10.5", derived: true });
    const custom = legacyOnly.models.legacy.models.find((row: { provider: string; model: string }) => row.provider === "openai" && row.model === "other");
    expect(custom).toMatchObject({ label: "openai or compatible endpoint, uncatalogued models", uncatalogued: true });
    const ranked = legacyOnly.struggles.items as { id: string; kind: string; weight: number; statement: string; note: string | null; rank: number }[];
    expect(ranked.find((item) => item.id === "model:openai/other")).toMatchObject({ kind: "uncatalogued_excess_failure", weight: 0.2 });
    expect(ranked.find((item) => item.id === "model:openai/other")?.note).toContain("describes no single one");
    expect(ranked.find((item) => item.id === "legacy:restart_loop")?.statement).toContain("within a minute of starting in 28 days");
    expect(legacyOnly.release).toMatchObject({ status: "insufficient_data", reason: "Release comparison needs exact turn outcomes, which arrive with schema 7 clients.", legacy: { status: "compared", newest: "0.10.5", previous: "0.10.4", source: "legacy", confidence: "low" } });
    const sections = Object.fromEntries(legacyOnly.weekly_summary.sections.map((section: { id: string; sentences: string[] }) => [section.id, section.sentences.join(" ")]));
    expect(sections.release).toContain("needs exact turn outcomes");
    expect(sections.release).toContain("From legacy rows, sampled: in 0.10.5");
    expect(sections.release).not.toContain("200 completed turns");
    expect(sections.trust).toMatch(/^Telemetry trust is poor because /);
    expect(sections.trust).toContain("of raw starts are restart-loop exits");
    expect(sections.trust).not.toMatch(/Activity measured exactly|Analytics Engine rows stored/);
  });

  it("fills legacy days older than Analytics Engine keeps from the stored day totals", async () => {
    const store = openDatabase();
    const insert = store.prepare("INSERT INTO daily_totals (day, metric, dim, key, value) VALUES (?, ?, ?, ?, ?)");
    insert.run("2026-09-21", "legacy_interactive_reach_ids", "all", "all", 123);
    insert.run("2026-09-21", "legacy_all_starts", "all", "all", 9000);
    insert.run("2026-09-21", "active_installs", "version", "0.9", 5);
    insert.run("2026-12-01", "legacy_interactive_reach_ids", "all", "all", 999_999);
    const body = await (await route(new Request("http://127.0.0.1/api/v2/overview?days=90"), { DB: asD1(store, { readOnly: true }) }, NOW, { legacy })).json();
    expect(body.period).toMatchObject({ from: "2026-09-21", previous_from: "2026-06-23" });
    expect(body.legacy.daily_from).toBe("2026-09-21");
    expect(body.series.days[0]).toMatchObject({ day: "2026-09-21", legacy: { interactive_ids: 123, all_starts: 9000 } });
    expect(body.series.days[1].legacy.interactive_ids).toBeLessThan(100);
    expect(JSON.stringify(body.series)).not.toContain("999999");
  });
});

describe("minimum report counts on the wire", () => {
  beforeEach(() => resetResponseCache());

  it("checks each time period and each group independently, including nested counts", async () => {
    const store = openDatabase();
    const add = store.prepare("INSERT INTO exact_daily VALUES (?, ?, ?, ?, ?, ?, ?)");
    const now = "2026-12-19";
    add.run("2026-11-10", "activity_gap", "tui", "interactive", "engaged", "new", 3);
    add.run("2026-12-01", "activity_gap", "tui", "interactive", "engaged", "new", 20);
    add.run(now, "activity_gap", "tui", "interactive", "engaged", "new", 1);
    add.run(now, "activity_gap", "desktop", "interactive", "engaged", "new", 6);
    add.run(now, "activity_gap", "home", "interactive", "engaged", "new", 7);
    add.run(now, "activity_gap", "home", "ci", "launch", "new", 2);
    add.run("2026-12-01", "activity_age", "home", "interactive", "engaged", "0", 4);
    add.run("2026-12-08", "activity_age", "home", "interactive", "engaged", "7", 1);
    add.run("2026-12-08", "activity_first_return", "home", "interactive", "engaged", "7", 1);
    add.run(now, "feature", "tui", "interactive", "agent", "repeat", 5);
    add.run(now, "feature", "tui", "interactive", "agent", "first", 23);
    add.run(now, "feature", "tui", "interactive", "skills", "first", 3);
    add.run(now, "outcome", "tui", "ci", "1.0.0", "reports", 1);
    add.run(now, "activity_version", "1.0.0", "interactive", "engaged", "", 2);
    add.run(now, "model", "openai", "other", "1.0.0", "reports", 5);
    add.run(now, "picker", "desktop", "", "", "batches", 3);
    add.run(now, "shell", "desktop", "", "1.0.0", "reports", 1);
    add.run(now, "feedback", "desktop", "did_that_fix_it", "no", "slow", 3);
    const body = await (await route(new Request("https://stats.test/api/v2/overview?days=7"), { DB: asD1(store, { readOnly: true }) }, NOW)).json();
    const hidden = { suppressed: true };
    expect(body.surfaces.by_surface).toContainEqual(expect.objectContaining({ surface: "desktop", reports: hidden, devices: hidden }));
    expect(body.surfaces.by_surface).toContainEqual(expect.objectContaining({ surface: "tui", devices: expect.objectContaining({ engaged_28d: 21, engaged_7d: hidden, engaged_28d_previous: hidden, mean_daily: hidden }) }));
    expect(body.surfaces.multi_surface_excess).toBeNull();
    expect(body.surfaces.run_classes).toContainEqual(expect.objectContaining({ run_class: "ci", launch_device_days: hidden, mean_daily_launch: hidden }));
    for (const point of [body.retention.curve[7], body.retention.callouts[1], body.retention.first_week_return]) {
      expect(point).toMatchObject({ cohort: hidden, returned: hidden, rate: null, too_few: true });
    }
    expect(body.features.rows[0].use).toMatchObject({ first: 23, repeat: hidden, repeat_share: hidden });
    expect(body.features.rows).toContainEqual(expect.objectContaining({ feature: "skills", reports: hidden, use: hidden }));
    expect(body.outcomes.by_run_class[0].reports).toEqual(hidden);
    expect(body.release.version_mix_7d[0].reports).toEqual(hidden);
    expect(body.models.models[0].reports).toEqual(hidden);
    expect(body.models.models[0].versions[0].reports).toEqual(hidden);
    expect(body.models.providers[0].reports).toEqual(hidden);
    expect(body.picker.by_surface[0].batches).toEqual(hidden);
    expect(body.shell.by_surface[0].reports).toEqual(hidden);
    expect(body.feedback.prompts[0]).toEqual({ prompt: "did_that_fix_it", label: "Did that fix it?", suppressed: true });
    store.close();
  });

  it("reports unknown coverage when legacy reach failed or had no reports", async () => {
    const store = openDatabase();
    const add = store.prepare("INSERT INTO exact_daily VALUES (?, ?, ?, ?, ?, ?, ?)");
    for (const level of ["engaged", "launch"]) add.run("2026-12-19", "activity_gap", "home", "interactive", level, "new", 30);
    for (const failed of [true, false]) {
      resetResponseCache();
      const loader = async (window: LegacyWindow) => {
        const legacy = legacyFixture(window, { interactiveScale: failed ? 1 : 0 }) as LegacyData;
        if (failed) legacy.failed.push("daily_interactive_reach");
        return legacy;
      };
      const body = await (await route(new Request("https://stats.test/api/v2/overview"), { DB: asD1(store, { readOnly: true }) }, NOW, { legacy: loader })).json();
      expect(body.headline.adoption.share).toBeNull();
      expect(body.headline.exact[0].confidence).toBe("low");
      expect(body.headline.rule).toContain("Coverage is unknown");
      expect(body.trust.items[0].status).toBe("not_measured");
    }
    store.close();
  });

  it("omits daily breakdowns below twenty reporting ids while retaining whole-population sums", async () => {
    const env = {
      ANALYTICS_SQL: {
        async query({ query }: { query: string }) {
          return { data: (answer(query) as Record<string, unknown>[]).map((row) => ({ ...row, installs: "19", reporters: "19" })) };
        },
      },
    };
    const body = await (await route(new Request("https://stats.test/api/stats?days=7"), env, NOW)).json();
    expect(body.rows.some((row: { metric: string }) => row.metric === "turns")).toBe(true);
    expect(body.rows.every((row: { dim: string }) => row.dim === "all" || row.dim === "funnel")).toBe(true);
  });
});
