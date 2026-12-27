import { afterEach, describe, expect, it, vi } from "vitest";
import { MODEL_IDS, PROVIDER_IDS } from "../../telemetry-ingest/src/catalog.generated";
import collector from "../../telemetry-ingest/src/index";
import { simulate } from "./support/simulate.mjs";
import { asD1, openDatabase } from "./support/sqlite-d1.mjs";
import { createMemorySink } from "./support/tally.mjs";

const POPULATION = { days: 45, preexisting: 60, arrivalsPerDay: 5, automationDevices: 8, ciPerDay: 3, devDevices: 2, internalDevices: 2, serviceDevices: 3 };
const ENDPOINT = "https://telemetry.test/v1/telemetry";
const LINES = "0.10,0.11";
const CLOSED = { releasedLines: new Set(LINES.split(",")), providers: PROVIDER_IDS, models: MODEL_IDS };
const limiter = { limit: async () => ({ success: true }) };

interface Row {
  day: string;
  metric: string;
  k1: string;
  k2: string;
  k3: string;
  k4: string;
  value: number;
}

function post(batch: unknown): Request {
  return new Request(ENDPOINT, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(batch) });
}

const sorted = (rows: Row[]) =>
  rows
    .map(({ day, metric, k1, k2, k3, k4, value }) => ({ day, metric, k1, k2, k3, k4, value }))
    .sort((a, b) => JSON.stringify([a.day, a.metric, a.k1, a.k2, a.k3, a.k4]).localeCompare(JSON.stringify([b.day, b.metric, b.k1, b.k2, b.k3, b.k4])));

afterEach(() => vi.useRealTimers());

describe("simulated devices through the real collector", () => {
  it("stores exactly the totals the reader assumes, and nothing else", async () => {
    const database = openDatabase();
    const points: { indexes?: string[]; blobs?: string[]; doubles?: number[] }[] = [];
    const env = { TELEMETRY: { writeDataPoint: (point: (typeof points)[number]) => void points.push(point) }, TALLY: asD1(database), INGEST_RATE_LIMITER: limiter, LOCAL_VERSION_LINES: LINES };
    const expected = createMemorySink(CLOSED);
    const queue: { batch: Record<string, unknown>; day: string }[] = [];
    simulate(POPULATION, {
      accept(batch: Record<string, unknown>, day: string) {
        queue.push({ batch, day });
        expected.accept(batch, day);
      },
    });
    expect(queue.length).toBeGreaterThan(1000);

    vi.useFakeTimers();
    const submitted = new Set<string>();
    let pickers = 0;
    for (const { batch, day } of queue) {
      vi.setSystemTime(new Date(`${day}T12:00:00Z`));
      submitted.add(String(batch.install_id));
      pickers += (batch.events as { event: string }[]).filter((event) => event.event === "provider_picker_usage").length;
      const response = await collector.fetch(post(batch), env);
      expect(response.status).toBe(204);
    }
    vi.useRealTimers();

    const stored = database.prepare("SELECT day, metric, k1, k2, k3, k4, value FROM exact_daily").all() as unknown as Row[];
    expect(sorted(stored)).toEqual(sorted(expected.rows() as Row[]));

    expect(submitted.size).toBe(queue.length);
    expect(points).toHaveLength(pickers);
    const everything = JSON.stringify(stored) + JSON.stringify(points);
    for (const id of submitted) expect(everything.includes(id)).toBe(false);
    for (const point of points) expect(point.indexes?.[0]).toMatch(/^picker:[0-9a-f-]{36}$/);
  }, 180_000);

  it("refuses a simulated batch that carries anything outside the contract", async () => {
    const database = openDatabase();
    const env = { TELEMETRY: { writeDataPoint: () => undefined }, TALLY: asD1(database), INGEST_RATE_LIMITER: limiter, LOCAL_VERSION_LINES: LINES };
    const batches: Record<string, unknown>[] = [];
    simulate({ ...POPULATION, days: 8 }, { accept: (batch: Record<string, unknown>) => void batches.push(batch) });
    const sample = batches.find((batch) => (batch.events as { event: string }[]).some((event) => event.event === "outcome_usage")) as Record<string, unknown>;
    const events = sample.events as Record<string, unknown>[];
    const hostile = [
      { ...sample, cwd: "/Users/someone/project" },
      { ...sample, events: [{ ...events[0], prompt_text: "fix the login bug" }, ...events.slice(1)] },
      { ...sample, events: events.map((event) => (event.event === "outcome_usage" ? { ...event, counters: { ...(event.counters as object), last_error: "401 invalid key sk-abc" } } : event)) },
      { ...sample, events: [...events, { event: "model_outcome", provider: "custom", model: "Acme Internal GPT", counters: {} }] },
      { ...sample, install_id: "not-a-uuid" },
      { ...sample, git_sha: "0123456789ab" },
    ];
    for (const batch of hostile) {
      const response = await collector.fetch(post(batch), env);
      expect(response.status).toBe(400);
    }
    expect(database.prepare("SELECT count(*) AS n FROM exact_daily").get()).toEqual({ n: 0 });
  });
});
