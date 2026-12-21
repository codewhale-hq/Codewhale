export const ACTIVITY_WINDOW_DAYS = 30;
export const SEARCH_RESULT_CAP = 1000;
export const READ_DEADLINE_MS = 20_000;
export const READ_MAX_BYTES = 2_000_000;
export const DEFAULT_REPO = "codewhale-hq/Codewhale";

const DAY_MS = 24 * 60 * 60 * 1000;

export async function readCappedJson(url, { headers = {}, fetchImpl = fetch, deadlineMs = READ_DEADLINE_MS, maxBytes = READ_MAX_BYTES } = {}) {
  const response = await fetchImpl(url, { headers, signal: AbortSignal.timeout(deadlineMs) });
  if (!response.ok) throw Object.assign(new Error(`GitHub returned ${response.status} for ${url}`), { status: response.status });
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) throw new Error(`response for ${url} is larger than ${maxBytes} bytes`);
  const reader = response.body?.getReader();
  if (!reader) throw new Error(`response for ${url} has no body`);
  const chunks = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > maxBytes) {
      await reader.cancel();
      throw new Error(`response for ${url} is larger than ${maxBytes} bytes`);
    }
    chunks.push(value);
  }
  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes));
}

export function windowStart(readAtIso, days = ACTIVITY_WINDOW_DAYS) {
  const readAt = Date.parse(readAtIso);
  if (!Number.isFinite(readAt)) throw new Error("read date is not a date");
  return new Date(readAt - days * DAY_MS).toISOString();
}

export function mergedPullFromSearchItem(item) {
  if (!item || typeof item !== "object") return null;
  const mergedAt = item.pull_request?.merged_at;
  const login = item.user?.login;
  const avatar = item.user?.avatar_url;
  if (typeof mergedAt !== "string" || !Number.isFinite(Date.parse(mergedAt))) return null;
  if (typeof login !== "string" || !login || typeof avatar !== "string" || !avatar.startsWith("https://")) return null;
  if (!Number.isSafeInteger(item.number) || typeof item.title !== "string" || typeof item.html_url !== "string") return null;
  return {
    number: item.number,
    title: item.title,
    url: item.html_url,
    login,
    avatar,
    mergedAt,
    firstTime: item.author_association === "FIRST_TIME_CONTRIBUTOR",
  };
}

export function versionedMilestones(rows) {
  const candidates = [];
  for (const row of Array.isArray(rows) ? rows : []) {
    const match = typeof row?.title === "string" ? row.title.trim().match(/^v?(\d+(?:\.\d+)*)$/) : null;
    if (!match || row.state === "closed") continue;
    const open = row.open_issues;
    const closed = row.closed_issues;
    if (!Number.isSafeInteger(open) || !Number.isSafeInteger(closed) || open < 0 || closed < 0) continue;
    if (typeof row.html_url !== "string" || !row.html_url.startsWith("https://github.com/")) continue;
    candidates.push({ parts: match[1].split(".").map(Number), title: row.title.trim(), url: row.html_url, open, closed });
  }
  candidates.sort((a, b) => {
    for (let i = 0; i < Math.max(a.parts.length, b.parts.length); i += 1) {
      const diff = (a.parts[i] ?? 0) - (b.parts[i] ?? 0);
      if (diff !== 0) return diff;
    }
    return 0;
  });
  return candidates.map(({ title, url, open, closed }) => ({ title, url, open, closed }));
}

export async function collectRepoSnapshot({
  repo = DEFAULT_REPO,
  token,
  fetchImpl = fetch,
  now = () => Date.now(),
  sleep = (ms) => new Promise((done) => setTimeout(done, ms)),
} = {}) {
  const headers = { accept: "application/vnd.github+json", "user-agent": "codewhale-facts-sync" };
  if (token) headers.authorization = `Bearer ${token}`;
  const read = async (path) => {
    const url = `https://api.github.com${path}`;
    try {
      return await readCappedJson(url, { headers, fetchImpl });
    } catch (error) {
      if ((error.status !== 401 && error.status !== 403) || !headers.authorization) throw error;
      delete headers.authorization;
      return readCappedJson(url, { headers, fetchImpl });
    }
  };
  const count = (value) => (Number.isSafeInteger(value) && value >= 0 ? value : null);

  let lastSearch = null;
  async function searchMerged(range) {
    const query = encodeURIComponent(`repo:${repo} is:pr is:merged merged:${range}`);
    const pulls = [];
    let seen = 0;
    for (let page = 1; ; page += 1) {
      const wait = lastSearch === null ? 0 : lastSearch + (headers.authorization ? 2_200 : 7_000) - now();
      if (wait > 0) await sleep(wait);
      lastSearch = now();
      const body = await read(`/search/issues?q=${query}&per_page=100&page=${page}`);
      const total = count(body.total_count);
      if (body.incomplete_results || total === null || total > SEARCH_RESULT_CAP) {
        throw new Error(`GitHub search for merged:${range} is not complete`);
      }
      const items = Array.isArray(body.items) ? body.items : [];
      for (const item of items) {
        const pull = mergedPullFromSearchItem(item);
        if (pull) pulls.push(pull);
      }
      seen += items.length;
      if (seen >= total) return pulls;
      if (items.length === 0) throw new Error(`GitHub search for merged:${range} ended early`);
    }
  }

  const readAt = new Date(now()).toISOString();
  const repoRow = await read(`/repos/${repo}`);
  const openPullSearch = await read(`/search/issues?q=${encodeURIComponent(`repo:${repo} is:pr is:open`)}&per_page=1`);
  const stars = count(repoRow.stargazers_count);
  const forks = count(repoRow.forks_count);
  const openPulls = count(openPullSearch.total_count);
  const openTotal = count(repoRow.open_issues_count);
  if (!stars || forks === null || openPulls === null || openTotal === null) throw new Error("GitHub returned an unusable repository record");

  const merged = (await searchMerged(`>=${windowStart(readAt)}`)).sort((a, b) => Date.parse(b.mergedAt) - Date.parse(a.mergedAt));
  if (merged.length === 0) throw new Error("GitHub returned no merged pull requests");

  const milestoneRows = await read(`/repos/${repo}/milestones?state=open&per_page=100`);
  if (!Array.isArray(milestoneRows)) throw new Error("GitHub returned an unusable milestone list");
  const milestones = versionedMilestones(milestoneRows);

  return {
    stars,
    forks,
    openIssues: Math.max(0, openTotal - openPulls),
    openPulls,
    readAt,
    activity: { windowDays: ACTIVITY_WINDOW_DAYS, merged, milestones },
  };
}
