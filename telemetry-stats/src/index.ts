import { accessConfigured, verifyAccess } from "./access";
import { exactWindow, loadAnnotations, loadExactData, loadStoreSize } from "./exact-store";
import type { Annotation, ExactData, StoreSize } from "./exact-store";
import { addDays } from "./metrics/days";
import { AE_RETENTION_DAYS, collectLegacy } from "./legacy";
import type { LegacyData, LegacyWindow } from "./legacy";
import { CATALOG, renderCatalogMarkdown } from "./metrics/catalog";
import { buildOverview } from "./overview";
import { CAVEATS, collectStats, startOfUtcDay, utcDay } from "./queries";
import { rollupDaily } from "./rollup";
import { createRunner } from "./sql";
import type { D1Like, Env, StatRow } from "./types";

const DAY_MS = 86_400_000;
const CACHE_SECONDS = 300;
const TREND_METRICS = ["active_installs", "sessions", "turns", "tool_calls"];

const OVERVIEW_DEFAULT_DAYS = 28;
const OVERVIEW_MAX_DAYS = 90;
const CONTENT_SECURITY_POLICY = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const cache = new Map<string, { at: number; body: string }>();

export function resetResponseCache(): void {
  cache.clear();
}

export type LegacyLoader = (window: LegacyWindow) => Promise<LegacyData | null>;

export interface RouteSources {
  legacy?: LegacyLoader;
}

function reply(body: string, status = 200, cacheable = false, contentType = "application/json; charset=utf-8"): Response {
  return new Response(body, {
    status,
    headers: {
      "content-type": contentType,
      "cache-control": cacheable ? `private, max-age=${CACHE_SECONDS}` : "no-store",
      "x-content-type-options": "nosniff",
    },
  });
}

function daysParam(url: URL, fallback: number, max: number): number {
  const raw = url.searchParams.get("days");
  if (raw === null) return fallback;
  const days = Number(raw);
  if (!Number.isInteger(days) || days < 1 || days > max) return fallback;
  return days;
}

export async function handleFetch(request: Request, env: Env, now: Date = new Date()): Promise<Response> {
  if (request.method !== "GET" && request.method !== "HEAD") return reply("{}", 405);
  if (!accessConfigured(env)) return reply(JSON.stringify({ error: "access_not_configured" }), 503);
  if (!(await verifyAccess(request, env, fetch, now.getTime()))) return reply(JSON.stringify({ error: "forbidden" }), 403);
  return route(request, env, now);
}

async function overview(env: Env, now: Date, days: number, sources: RouteSources): Promise<string> {
  const through = utcDay(new Date(startOfUtcDay(now).getTime() - DAY_MS));
  const window = exactWindow(through, days);
  const endExclusive = startOfUtcDay(now);
  const floor = endExclusive.getTime() - AE_RETENTION_DAYS * DAY_MS;
  const legacyWindow: LegacyWindow = {
    dailyFrom: new Date(Math.max(floor, Date.parse(`${window.daily_from}T00:00:00Z`))),
    periodFrom: new Date(Math.max(floor, Date.parse(`${window.current_from}T00:00:00Z`))),
    endExclusive,
  };
  const loadLegacy: LegacyLoader =
    sources.legacy ??
    (async (range) => {
      const runner = createRunner(env);
      return runner ? collectLegacy(runner, range) : null;
    });
  const exactTask = (async (): Promise<{ data: ExactData | null; annotations: Annotation[]; store: StoreSize | null; error: string | null }> => {
    if (!env.DB) return { data: null, annotations: [], store: null, error: "no_exact_store" };
    try {
      const data = await loadExactData(env.DB, window);
      const annotations = await loadAnnotations(env.DB, window.current_from, through).catch(() => []);
      const store = await loadStoreSize(env.DB, addDays(through, -6)).catch(() => null);
      return { data, annotations, store, error: null };
    } catch {
      return { data: null, annotations: [], store: null, error: "exact_store_unavailable" };
    }
  })();
  const legacyTask = (async (): Promise<{ data: LegacyData | null; error: string | null }> => {
    try {
      const data = await loadLegacy(legacyWindow);
      return { data, error: data ? null : "no_analytics_source" };
    } catch {
      return { data: null, error: "query_failed" };
    }
  })();
  const [exact, legacy] = await Promise.all([exactTask, legacyTask]);
  if (legacy.data && env.DB && legacy.data.daily_from > window.daily_from) {
    const kept = await keptLegacyDays(env.DB, window.daily_from, legacy.data.daily_from).catch(() => []);
    if (kept.length > 0) legacy.data = { ...legacy.data, daily: [...kept, ...legacy.data.daily], daily_from: kept[0].day };
  }
  return JSON.stringify(buildOverview({ now, days, exact: exact.data, exactError: exact.error, legacy: legacy.data, legacyError: legacy.error, annotations: exact.annotations, store: exact.store }));
}

async function keptLegacyDays(db: D1Like, from: string, before: string): Promise<StatRow[]> {
  const result = await db
    .prepare("SELECT day, metric, value FROM daily_totals WHERE dim = 'all' AND key = 'all' AND day >= ? AND day < ? AND (metric LIKE 'legacy_%' OR metric LIKE 'sampling_%') ORDER BY day LIMIT 20000")
    .bind(from, before)
    .all<Record<string, unknown>>();
  const out: StatRow[] = [];
  for (const row of result.results ?? []) {
    const day = String(row.day);
    const metric = String(row.metric);
    const value = Number(row.value);
    if (!/^\d{4}-\d\d-\d\d$/.test(day) || !/^(legacy|sampling)_[a-z0-9_]{1,60}$/.test(metric) || !Number.isFinite(value) || value < 0) continue;
    out.push({ day, metric, dim: "all", key: "all", value });
  }
  return out;
}

async function asset(request: Request, env: Env): Promise<Response> {
  if (!env.ASSETS) return reply(JSON.stringify({ error: "not_found" }), 404);
  const response = await env.ASSETS.fetch(request);
  const headers = new Headers(response.headers);
  headers.set("content-security-policy", CONTENT_SECURITY_POLICY);
  headers.set("x-content-type-options", "nosniff");
  headers.set("referrer-policy", "no-referrer");
  headers.set("cache-control", "private, no-cache");
  return new Response(response.body, { status: response.status, statusText: response.statusText, headers });
}

export async function route(request: Request, env: Env, now: Date = new Date(), sources: RouteSources = {}): Promise<Response> {
  if (request.method !== "GET" && request.method !== "HEAD") return reply("{}", 405);
  const url = new URL(request.url);
  if (url.pathname === "/api/v2/overview") {
    const days = daysParam(url, OVERVIEW_DEFAULT_DAYS, OVERVIEW_MAX_DAYS);
    const key = `overview:${days}`;
    const cached = cache.get(key);
    if (cached && now.getTime() - cached.at < CACHE_SECONDS * 1000) return reply(cached.body, 200, true);
    const body = await overview(env, now, days, sources);
    cache.set(key, { at: now.getTime(), body });
    return reply(body, 200, true);
  }
  if (url.pathname === "/api/v2/catalog") {
    if (url.searchParams.get("format") === "md") return reply(renderCatalogMarkdown(), 200, true, "text/markdown; charset=utf-8");
    return reply(JSON.stringify({ catalog: CATALOG }), 200, true);
  }
  if (url.pathname === "/api/stats") {
    const days = daysParam(url, 14, 31);
    const cached = cache.get(`stats:${days}`);
    if (cached && now.getTime() - cached.at < CACHE_SECONDS * 1000) return reply(cached.body, 200, true);
    const runner = createRunner(env);
    if (!runner) return reply(JSON.stringify({ error: "no_analytics_source" }), 503);
    const to = new Date(startOfUtcDay(now).getTime() + DAY_MS);
    const from = new Date(to.getTime() - days * DAY_MS);
    try {
      const rows = await collectStats(runner, from, to);
      const body = JSON.stringify({
        source: runner.source,
        generated_at: now.toISOString(),
        from: utcDay(from),
        to: utcDay(new Date(to.getTime() - DAY_MS)),
        rows,
        caveats: CAVEATS,
      });
      cache.set(`stats:${days}`, { at: now.getTime(), body });
      return reply(body, 200, true);
    } catch {
      return reply(JSON.stringify({ error: "query_failed" }), 502);
    }
  }
  if (url.pathname === "/api/trend") {
    if (!env.DB) return reply(JSON.stringify({ error: "no_rollup_store" }), 503);
    const days = daysParam(url, 365, 1100);
    const from = utcDay(new Date(startOfUtcDay(now).getTime() - days * DAY_MS));
    const placeholders = TREND_METRICS.map(() => "?").join(",");
    const result = await env.DB.prepare(
      `SELECT day, metric, dim, key, value FROM daily_totals WHERE dim = 'all' AND day >= ? AND metric IN (${placeholders}) ORDER BY day`,
    )
      .bind(from, ...TREND_METRICS)
      .all();
    return reply(JSON.stringify({ from, rows: result.results ?? [] }), 200, true);
  }
  return asset(request, env);
}

export default {
  fetch: (request: Request, env: Env) => handleFetch(request, env),
  async scheduled(_controller: unknown, env: Env): Promise<void> {
    const runner = createRunner(env);
    if (!runner || !env.DB) return;
    await rollupDaily(runner, env.DB);
  },
};
