import buildSnapshot from "../data/repo-stats-snapshot.json";
import { collectRepoSnapshot } from "../scripts/repo-activity-lib.mjs";
import { readRepoStatsSnapshot } from "./github";
import { getEnv, readBoundedKvJson } from "./kv";
import { liveRecord, readRepoActivity, type RepoActivity } from "./repo-activity";

export const REPO_SNAPSHOT_KV_KEY = "repo-stats:current";
export const REPO_SNAPSHOT_MAX_BYTES = 2_000_000;

const BUILD_SNAPSHOT: unknown = buildSnapshot;

export function isRepoSnapshot(raw: unknown): boolean {
  return readRepoStatsSnapshot(raw).stars !== null && readRepoActivity(raw) !== null;
}

function readAtMs(raw: unknown): number {
  return Date.parse((raw as { readAt: string }).readAt);
}

export function resolveRepoSnapshot(build: unknown, cached: unknown): unknown {
  if (!isRepoSnapshot(cached)) return build;
  if (!isRepoSnapshot(build)) return cached;
  return readAtMs(cached) > readAtMs(build) ? cached : build;
}

export function freshRepoActivity(raw: unknown, now: number = Date.now()): RepoActivity | null {
  return liveRecord(raw, now).fresh ? readRepoActivity(raw) : null;
}

export async function getRepoSnapshot(): Promise<unknown> {
  if (process.env.NEXT_PHASE === "phase-production-build") return BUILD_SNAPSHOT;
  try {
    const env = await getEnv();
    const cached = await readBoundedKvJson(env.CURATED_KV, REPO_SNAPSHOT_KV_KEY, REPO_SNAPSHOT_MAX_BYTES);
    return resolveRepoSnapshot(BUILD_SNAPSHOT, cached);
  } catch {
    return BUILD_SNAPSHOT;
  }
}

export interface RepoStatsRefreshResult {
  ok: boolean;
  reason?: string;
  readAt?: string;
  stars?: number;
  merged?: number;
}

export async function runRepoStatsRefresh(
  env: {
    CURATED_KV?: { put(key: string, value: string): Promise<void> };
    GITHUB_TOKEN?: string;
    GITHUB_REPO?: string;
  },
  collect: typeof collectRepoSnapshot = collectRepoSnapshot,
): Promise<RepoStatsRefreshResult> {
  const kv = env.CURATED_KV;
  if (!kv) return { ok: false, reason: "CURATED_KV not bound" };

  let snapshot: Awaited<ReturnType<typeof collectRepoSnapshot>>;
  try {
    snapshot = await collect({ repo: env.GITHUB_REPO, token: env.GITHUB_TOKEN });
  } catch (error) {
    const reason = `GitHub read failed: ${error instanceof Error ? error.message : String(error)}`;
    console.warn(`[repo-stats] ${reason}; stored snapshot left alone`);
    return { ok: false, reason };
  }
  const value = JSON.stringify(snapshot);
  if (!isRepoSnapshot(snapshot) || new TextEncoder().encode(value).byteLength > REPO_SNAPSHOT_MAX_BYTES) {
    const reason = "collected snapshot was invalid or too large";
    console.warn(`[repo-stats] ${reason}; stored snapshot left alone`);
    return { ok: false, reason };
  }

  await kv.put(REPO_SNAPSHOT_KV_KEY, value);
  return { ok: true, readAt: snapshot.readAt, stars: snapshot.stars, merged: snapshot.activity.merged.length };
}
