# `telemetry-stats`

A separate, read-only Cloudflare Worker that serves the private founder
dashboard for Codewhale telemetry and the metrics API behind it. It is not a
route on `telemetry-ingest`, which stays write-only (see `docs/TELEMETRY.md`).

Nothing here is deployed. Deploying the Worker, creating the D1 database,
applying the migrations and setting up Cloudflare Access are the founder's
actions and have not been done.

## What the dashboard shows

One page for one reader, in this order: a generated summary of the last
complete week and the three things to fix first; usage; retention; activation;
surfaces; features; reliability; models and providers; releases; feedback; a
telemetry trust checklist; and a definitions drawer. Every figure carries its
source, a confidence and its known biases. No id is ever rendered and nothing
is fetched from a third party (the page ships its own fonts and sets a strict
Content-Security-Policy).

## Two sources, kept apart

| | Legacy rows | Exact totals |
| --- | --- | --- |
| Clients | schema 1 to 6 | schema 7 |
| Store | Analytics Engine `codewhale_telemetry`, one row per event | D1 `exact_daily`, one total per day and key |
| Keyed by | a rotating random id that is not a person | nothing: the device reports bounded facts and the collector adds them up |
| Quality | sampled at write time; ids from temporary homes and restart loops inflate raw totals | exact; a day whose report stays undelivered for more than 7 days is missing |
| Available | today | after the schema 7 client release; empty until then |

The dashboard is useful from the legacy rows alone and labels them "rotating
ids, sampled — not people". Headline figures switch to the exact totals once
they cover at least half of interactive activity; the share is shown, and exact
figures carry a lower confidence until they cover 80%. Retention, activation,
feature repeat use, recovery after a failure and latency exist only in the
exact totals.

How each number is derived is in `src/metrics/` and follows the
schema 7 section of [the telemetry page](../docs/TELEMETRY.md):

- `activity.ts`: daily, new, returning and rolling 7/28/30-day devices (a
  device is counted on its first active day inside the window).
- `retention.ts`: Day 0 to 30 retention by cohort and pooled, first-week
  return, weekly cohorts. A cohort is reported for day N only after day C+N has
  ended.
- `activation.ts`, `features.ts`, `outcomes.ts`, `models.ts`, `picker.ts`,
  `shell.ts`, `feedback.ts`, `health.ts`: the remaining sections.
- `suppress.ts`: one constant, `MIN_CELL_REPORTS = 20`. A breakdown cell built
  from fewer reports is returned as `{ "suppressed": true }`; totals are shown.
  For counter sums the report count is the `reports` row of the same key group.
- Keys are closed on write: a provider or model outside the generated lists
  and a version outside the released lines arrive as `other`. The reader keeps
  `other` in every total and labels it ("uncatalogued models", "unlisted
  provider", "other or unlisted version").
- The totals are marginal (no row holds both a version and an operating
  system), which limits what can be learned about one device without making it
  impossible: cells resting on one or two reports can be matched across
  totals. That is why small cells are suppressed.
- `catalog.ts`: every metric's definition, unit, source, confidence and
  caveats. `renderCatalogMarkdown()` and `/api/v2/catalog?format=md` produce
  the metrics dictionary from it.

`src/intel/` holds the judgment layer, all pure functions: `anomaly.ts`
(same-weekday median and MAD over the previous 4 to 8 weeks), `release.ts`
(two-proportion tests between the newest release and the one before),
`struggle.ts` (the ranked fix-first list and its written-down weights),
`summary.ts` (the weekly text) and `trust.ts` (the checklist and its grade,
including the size of the totals store, since the collector is unauthenticated
and well-formed fake batches could grow or distort it).

`src/legacy.ts` holds the Analytics Engine plans for the legacy bridge: per-day
ids and starts for interactive terminal, Desktop runtime, automation, service,
CI and unstamped builds; restart-loop candidates; schema mix; sampling quality
(SQL API only); 7- and 30-day distinct ids asked as whole-window queries; ids
seen on two or more days; model outcomes, tool errors, version mix and exits
for the selected period. The first day a version was seen, used for release
markers, is a separate query over the long series window. Every table states
its window, and rows under the reporting threshold are counted in one closing
line instead of being listed.
The only use of `index1` is `count(DISTINCT index1)`, plus one `GROUP BY`
inside a subquery whose outer query returns a single count. Every value is
validated on the way out and a value that looks like an id is reported as
`other`.

## Routes

Every route, the page included, requires a valid Cloudflare Access JWT
(`ACCESS_TEAM_DOMAIN`, `ACCESS_AUD`); without them the Worker answers 503.
workers.dev and preview URLs are off.

| Route | Returns |
| --- | --- |
| `/` | the dashboard |
| `/api/v2/overview?days=N` | everything the dashboard needs for the last N complete UTC days (default 28, max 90), cached 5 minutes |
| `/api/v2/catalog`, `?format=md` | the metric catalog as JSON or markdown |
| `/api/stats?days=N`, `/api/trend?days=N` | the earlier aggregate rows and kept trend. Daily breakdowns with fewer than 20 distinct reporting ids are omitted |

## Storage

- **Reads Analytics Engine in place.** Prefers the Analytics SQL Workers
  binding (`ANALYTICS_SQL`, Wrangler 4.145.0 or later, no token). If the
  binding does not work on the account, remove the `analytics` block from
  `wrangler.jsonc` and set `CF_ACCOUNT_ID` and `CF_API_TOKEN` (Account
  Analytics Read) as Worker secrets; the code falls back to the SQL API.
  Sampling quality is measured only through the SQL API, which exposes sample
  weights. The new plans have been run against neither dialect in production.
- **`migrations/0001_daily_totals.sql`**: a cron (`17 2 * * *` UTC) writes
  `daily_totals` rows for the whole-population dimension and the funnels only,
  never per version, tool or model. It now also keeps the legacy per-day class
  totals, so they outlive Analytics Engine's three-month window; the overview
  reads them for days Analytics Engine no longer holds. The job loads both series for one week at a time and writes in day order. A retry starts one day before the latest stored legacy start total. Counts only, never ids.
- **`migrations/0002_exact_daily.sql`**: the `exact_daily` table from the
  contract. The collector writes it; this Worker only reads it.
- **`migrations/0003_annotations.sql`**: release, incident and note markers
  for the charts. Add one with
  `wrangler d1 execute <db> --command "INSERT INTO annotations VALUES ('2026-12-13','release','v0.11.1')"`.
  Releases are also marked automatically from the first day a version has 20
  reports.

## Run it locally

`scripts/local.mjs` serves the same routes on `127.0.0.1` without Access. It
refuses to start if `ACCESS_AUD` is set or if asked to bind anything but
loopback, and it is not imported by `src/`, so the deployed Worker is
unaffected. It needs Node 22 or later; it bundles `src/` in memory with the
esbuild that Wrangler already installs, so there is no build step.

```
npm ci
npm run local:fixture                       # http://127.0.0.1:8787/
npm run local:fixture -- --scenario today   # exact totals empty, as production is now
CF_ACCOUNT_ID=... CF_API_TOKEN=... npm run local:live
```

- `--fixture` fills an in-memory SQLite database from the simulator in
  `test/support/simulate.mjs` (a population of devices driven through the
  reference ledger, with a release that regresses the failure rate 6 days
  before the end) and serves a canned legacy bridge shaped like production.
  Time is fixed at 2026-12-20 so the page is reproducible.
- `--live-readonly` reads the legacy bridge from Analytics Engine over the SQL
  API, sending single `SELECT` statements only, and reads exact totals from a
  local SQLite file (`--db <file>`, empty by default).
- `--port`, `--now <ISO time>`.

## Check it

```
npm ci && npm test && npm run typecheck && npm run check
```

The simulator tests are the proof of the arithmetic: with no report
permanently lost, daily, rolling 7/28/30-day, new and returning devices,
activation counts, feature use, Day-N retention and first-week return
reproduce the simulated ground truth exactly for every cohort, in a population
that includes devices upgrading from an earlier client (those never enter a
cohort). A second run loses reports for more than 7 days and measures the
undercount.

Deploying is the owner's action; see the review packet for the steps.
