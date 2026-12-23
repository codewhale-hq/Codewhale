import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { collectRepoSnapshot, contributorsFromCommit, latestContributors } from "../scripts/repo-activity-lib.mjs";
import buildSnapshot from "../data/repo-stats-snapshot.json";
import { withPublicFallback } from "./github-auth";
import { LIVE_RECORD_MAX_AGE_MS } from "./repo-activity";
import { REPO_SNAPSHOT_KV_KEY, freshRepoActivity, isRepoSnapshot, resolveRepoSnapshot, runRepoStatsRefresh } from "./repo-snapshot";

const snapshotAt = (readAt: string, stars = 10) => ({
  stars,
  forks: 1,
  openIssues: 1,
  openPulls: 1,
  readAt,
  activity: { windowDays: 30, merged: [], milestones: [] },
});

function github(options: { rejectToken?: 401 | 403; empty?: boolean; noCommits?: boolean } = {}) {
  const calls: { path: string; authorized: boolean }[] = [];
  const fetchImpl = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = new URL(String(input));
    const authorized = "authorization" in ((init?.headers ?? {}) as Record<string, string>);
    calls.push({ path: url.pathname, authorized });
    if (authorized && options.rejectToken) return new Response("{}", { status: options.rejectToken });
    if (url.pathname === "/search/issues") {
      const query = url.searchParams.get("q") ?? "";
      if (query.includes("is:issue")) {
        const issue = { user: { login: "ines", avatar_url: "https://avatars.githubusercontent.com/ines" }, created_at: "2026-12-12T00:00:00Z" };
        return Response.json({ total_count: 1, incomplete_results: false, items: [issue] });
      }
      const items = query.includes("is:open") || options.empty ? [] : [{
        number: 7,
        title: "fix: one thing",
        html_url: "https://github.com/codewhale-hq/Codewhale/pull/7",
        user: { login: "alice", avatar_url: "https://avatars.githubusercontent.com/alice" },
        pull_request: { merged_at: "2026-12-13T00:00:00Z" },
        author_association: "CONTRIBUTOR",
      }];
      return Response.json({ total_count: items.length, incomplete_results: false, items });
    }
    if (url.pathname.endsWith("/milestones")) return Response.json([]);
    if (url.pathname.endsWith("/commits")) {
      if (options.noCommits) return new Response("{}", { status: 502 });
      return Response.json([{
        author: { login: "carol", avatar_url: "https://avatars.githubusercontent.com/carol" },
        commit: {
          committer: { date: "2026-12-11T00:00:00Z" },
          message: "fix: another thing\n\nCo-authored-by: Dan <12+dan-dev@users.noreply.github.com>",
        },
      }]);
    }
    return Response.json({ stargazers_count: 42, forks_count: 3, open_issues_count: 5 });
  });
  return { calls, fetchImpl: fetchImpl as unknown as typeof fetch };
}

const collectWith = (fetchImpl: typeof fetch) => (options?: { repo?: string; token?: string }) =>
  collectRepoSnapshot({ ...options, fetchImpl, now: () => Date.parse("2026-12-14T00:00:00Z"), sleep: async () => {} });

afterEach(() => {
  vi.restoreAllMocks();
});

describe("the GitHub snapshot the site refreshes itself", () => {
  it("serves whichever valid snapshot was read last", () => {
    const older = snapshotAt("2026-12-01T00:00:00Z");
    const newer = snapshotAt("2026-12-02T00:00:00Z");
    expect(resolveRepoSnapshot(older, newer)).toBe(newer);
    expect(resolveRepoSnapshot(newer, older)).toBe(newer);
    for (const broken of [null, {}, { ...newer, stars: 0 }, { ...newer, activity: null }]) {
      expect(resolveRepoSnapshot(older, broken)).toBe(older);
    }
  });

  it("drops activity older than the freshness limit instead of presenting it as recent", () => {
    const readAt = "2026-12-01T00:00:00Z";
    const at = Date.parse(readAt);
    expect(freshRepoActivity(snapshotAt(readAt), at + LIVE_RECORD_MAX_AGE_MS)).not.toBeNull();
    expect(freshRepoActivity(snapshotAt(readAt), at + LIVE_RECORD_MAX_AGE_MS + 1)).toBeNull();
  });

  it("stores a snapshot the pages accept", async () => {
    const put = vi.fn<(key: string, value: string) => Promise<void>>(async () => {});
    const { fetchImpl } = github();
    const result = await runRepoStatsRefresh({ CURATED_KV: { put }, GITHUB_TOKEN: "t" }, collectWith(fetchImpl));
    expect(result).toMatchObject({ ok: true, stars: 42, merged: 1 });
    expect(put).toHaveBeenCalledTimes(1);
    expect(put.mock.calls[0][0]).toBe(REPO_SNAPSHOT_KV_KEY);
    expect(isRepoSnapshot(JSON.parse(put.mock.calls[0][1]))).toBe(true);
  });

  it("credits everyone from the last week: merged work, issues, commits and co-authors", async () => {
    const snapshot = await collectWith(github().fetchImpl)();
    expect(snapshot.activity.contributors?.map(({ login }: { login: string }) => login)).toEqual(["alice", "ines", "carol", "dan-dev"]);
  });

  it("still refreshes the rest when the week's contributors cannot be read", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const snapshot = await collectWith(github({ noCommits: true }).fetchImpl)();
    expect(snapshot).toMatchObject({ stars: 42, activity: { merged: [{ login: "alice" }] } });
    expect(snapshot.activity.contributors).toBeUndefined();
    expect(warn).toHaveBeenCalledOnce();
    expect(isRepoSnapshot(snapshot)).toBe(true);
  });

  it("credits a co-author only through a GitHub address and lists each account once", () => {
    const row = {
      author: null,
      commit: {
        committer: { date: "2026-12-11T00:00:00Z" },
        message: "x\n\nCo-authored-by: Dan <12+dan@users.noreply.github.com>\nCo-Authored-By: Someone <someone@example.com>",
      },
    };
    const credited = contributorsFromCommit(row);
    expect(credited).toEqual([{ login: "dan", avatar: "https://avatars.githubusercontent.com/u/12?v=4", at: "2026-12-11T00:00:00Z" }]);
    const newer = { login: "Dan", avatar: "https://avatars.githubusercontent.com/u/12?v=4", at: "2026-12-12T00:00:00Z" };
    expect(latestContributors([...credited, newer])).toEqual([newer]);
  });

  it("keeps the stored snapshot when GitHub cannot be read", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const put = vi.fn(async () => {});
    const down = (async () => new Response("{}", { status: 503 })) as typeof fetch;
    const result = await runRepoStatsRefresh({ CURATED_KV: { put } }, collectWith(down));
    expect(result.ok).toBe(false);
    expect(put).not.toHaveBeenCalled();
  });

  it("keeps the stored snapshot when GitHub answers with no merged work", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const put = vi.fn(async () => {});
    const result = await runRepoStatsRefresh({ CURATED_KV: { put } }, collectWith(github({ empty: true }).fetchImpl));
    expect(result.ok).toBe(false);
    expect(put).not.toHaveBeenCalled();
    await expect(collectWith(github({ empty: true }).fetchImpl)()).rejects.toThrow("no merged pull requests");
  });

  it.each([401, 403] as const)("reads public data without the token when GitHub answers %s", async (status) => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const { calls, fetchImpl } = github({ rejectToken: status });
    const snapshot = await collectWith(fetchImpl)({ token: "expired" });
    expect(snapshot.stars).toBe(42);
    expect(calls.filter((call) => call.authorized)).toHaveLength(1);

    const token = `expired-${status}`;
    const statuses = [status, 200, 200];
    const sent: Record<string, string>[] = [];
    const send = async (auth: Record<string, string>) => {
      sent.push(auth);
      return { status: statuses.shift()! };
    };
    const response = await withPublicFallback(token, send);
    expect(response.status).toBe(200);
    expect(sent).toEqual([{ Authorization: `Bearer ${token}` }, {}]);
    if (status === 401) {
      await withPublicFallback(token, send);
      expect(sent.at(-1)).toEqual({});
    }
  });

  it("refreshes on the worker schedule and on every deploy", () => {
    const worker = readFileSync(new URL("../worker.ts", import.meta.url), "utf8");
    const deploy = readFileSync(new URL("../../.github/workflows/web.yml", import.meta.url), "utf8");
    expect(worker).toContain("runRepoStatsRefresh(agentEnv)");
    expect(deploy).toContain("npm run sync:repo-stats");
    expect(isRepoSnapshot(buildSnapshot)).toBe(true);
  });
});
