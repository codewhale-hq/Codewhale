import { expect, it, vi } from "vitest";
import config from "../cloudflare.config";
import { runLinkCheck, runSemanticDrift } from "./content-watch";
import { runFactsDrift } from "./facts-drift";
import { refreshModelList } from "./model-list";
import { runRepoStatsRefresh } from "./repo-snapshot";

vi.mock("cloudflare:workers", () => ({ DurableObject: class {} }));
vi.mock("./facts-drift", () => ({ runFactsDrift: vi.fn(async () => ({ ok: true })) }));
vi.mock("./repo-snapshot", () => ({ runRepoStatsRefresh: vi.fn(async () => ({ ok: true })) }));
vi.mock("./content-watch", () => ({ runLinkCheck: vi.fn(), runSemanticDrift: vi.fn() }));
vi.mock("./model-list", async (original) => ({ ...await original<typeof import("./model-list")>(), refreshModelList: vi.fn() }));

const WORKER: string = "../worker.ts";
const jobs = { runFactsDrift, runRepoStatsRefresh, runLinkCheck, runSemanticDrift, refreshModelList };
const EXPECTED: Record<string, (keyof typeof jobs)[]> = {
  "0 */6 * * *": ["runFactsDrift", "runRepoStatsRefresh"],
  "0 0 * * *": ["runLinkCheck", "runSemanticDrift"],
  "*/15 * * * *": ["refreshModelList"],
};

it("runs exactly the right job for each configured schedule", async () => {
  const worker = (await import(WORKER)).default as {
    scheduled(event: object, env: object, ctx: { waitUntil(work: Promise<unknown>): void }): Promise<void>;
  };
  const triggers = (config as unknown as { worker: { triggers: { type: string; schedule: string }[] } }).worker.triggers;
  const schedules = triggers.filter((trigger) => trigger.type === "scheduled").map((trigger) => trigger.schedule);
  expect(schedules).toEqual(Object.keys(EXPECTED));
  const env = { CURATED_KV: {} };
  for (const cron of schedules) {
    vi.clearAllMocks();
    const work: Promise<unknown>[] = [];
    await worker.scheduled({ cron, scheduledTime: 1234 }, env, { waitUntil: (job) => void work.push(job) });
    await Promise.all(work);
    const ran = (Object.keys(jobs) as (keyof typeof jobs)[]).filter((name) => vi.mocked(jobs[name]).mock.calls.length === 1);
    expect(ran, cron).toEqual(EXPECTED[cron]);
  }
  expect(refreshModelList).toHaveBeenCalledWith(env, 1234);
});
