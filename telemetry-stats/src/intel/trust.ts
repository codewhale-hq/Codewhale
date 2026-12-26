import { dayNumber } from "../metrics/days";

export type TrustStatus = "good" | "watch" | "poor" | "not_measured";

export interface TrustItem {
  id: string;
  label: string;
  status: TrustStatus;
  value: number | null;
  display: string;
  unit: string;
  threshold: string;
  detail: string;
  required: boolean;
  graded: boolean;
  metric: string | null;
  problem: string | null;
}

export interface TrustPanel {
  grade: Exclude<TrustStatus, "not_measured">;
  rule: string;
  blockers: string[];
  items: TrustItem[];
}

export interface TrustInput {
  exactShare: number | null;
  samplingStoredShare: number | null;
  samplingWeightedShare: number | null;
  samplingMeasurable: boolean;
  oldSchemaShare: number | null;
  restartLoopShare: number | null;
  flushFailureRate: number | null;
  flushAttempts: number;
  ingestRejectRate: number | null;
  ingestBatches: number;
  exactLatestDay: string | null;
  legacyLatestDay: string | null;
  through: string;
  coverage: { id: string; label: string; short: string; present: boolean }[];
  legacyFailed: string[];
  legacyAvailable: boolean;
  exactAvailable: boolean;
  store?: { rows: number; recent_rows: number } | null;
}

export const TRUST_RULE = "Worst graded item wins: poor if any is poor; watch if any is on watch or a required item is not measured; otherwise good. Legacy-row items stop being graded once exact totals cover at least 80% of interactive activity.";
export const LEGACY_GRADED_BELOW = 0.8;
export const STORE_ROWS = { watch: 5_000_000, poor: 20_000_000 };
export const STORE_RECENT_ROWS = { watch: 140_000, poor: 700_000 };

function pct(value: number, digits = 1): string {
  return `${(value * 100).toFixed(digits)}%`;
}

function higherIsBetter(value: number | null, good: number, watch: number): TrustStatus {
  if (value === null) return "not_measured";
  return value >= good ? "good" : value >= watch ? "watch" : "poor";
}

function lowerIsBetter(value: number | null, good: number, watch: number): TrustStatus {
  if (value === null) return "not_measured";
  return value < good ? "good" : value < watch ? "watch" : "poor";
}

export function buildTrust(input: TrustInput): TrustPanel {
  const items: TrustItem[] = [];
  const legacyGraded = input.exactShare === null || input.exactShare < LEGACY_GRADED_BELOW;
  const legacyItems = new Set(["ae_sampling", "legacy_schema", "restart_loop"]);
  const add = (item: Omit<TrustItem, "graded" | "problem">, problem: string) =>
    items.push({ ...item, graded: legacyItems.has(item.id) ? legacyGraded : true, problem: item.status === "good" ? null : problem });
  const list = (words: string[]) => (words.length <= 1 ? words.join("") : `${words.slice(0, -1).join(", ")} or ${words[words.length - 1]}`);

  add({
    id: "exact_share",
    label: "Activity measured exactly",
    status: higherIsBetter(input.exactShare, 0.8, 0.2),
    value: input.exactShare,
    display: input.exactShare === null ? "Not measured" : pct(input.exactShare, 0),
    unit: "share",
    threshold: "Good at 80% or more, watch from 20%, poor below 20%.",
    detail: input.exactShare === null
      ? "Coverage needs exact totals and a nonzero count of legacy interactive id-days for the last 7 complete days."
      : "Exact launch device-days divided by legacy interactive id-days over the last 7 complete days, capped at 100%. Schema 7 clients also send legacy rows, so the legacy ids are the whole. Below this share the headline figures rest on sampled rows keyed by rotating ids.",
    required: true,
    metric: "schema7_adoption",
  }, input.exactShare === null ? "the share of activity measured exactly is unknown" : input.exactShare === 0 ? "no activity is measured exactly yet" : `only ${pct(input.exactShare, 0)} of activity is measured exactly`);

  add({
    id: "ae_sampling",
    label: "Analytics Engine rows stored",
    status: !input.samplingMeasurable ? "not_measured" : higherIsBetter(input.samplingStoredShare, 0.98, 0.9),
    value: input.samplingStoredShare,
    display: input.samplingStoredShare === null ? "Not measured" : `${pct(input.samplingStoredShare)} stored`,
    unit: "share",
    threshold: "Good at 98% or more of estimated rows stored, watch from 90%, poor below 90%.",
    detail: !input.samplingMeasurable
      ? "Sample weights are only visible through the SQL API; this source does not expose them."
      : input.samplingWeightedShare === null
        ? "Stored rows divided by rows estimated from sample weights over the last 7 complete days."
        : `Stored rows divided by rows estimated from sample weights over the last 7 complete days. ${pct(input.samplingWeightedShare)} of stored rows carry a weight above 1.`,
    required: false,
    metric: "sampling_quality",
  }, !input.samplingMeasurable || input.samplingStoredShare === null
    ? "Analytics Engine sampling cannot be measured from this source"
    : input.samplingWeightedShare !== null
      ? `${pct(input.samplingWeightedShare, 0)} of stored rows carry a sampling weight`
      : `only ${pct(input.samplingStoredShare, 0)} of estimated rows are stored`);

  add({
    id: "legacy_schema",
    label: "Starts from schema 3 and older",
    status: lowerIsBetter(input.oldSchemaShare, 0.05, 0.25),
    value: input.oldSchemaShare,
    display: input.oldSchemaShare === null ? "Not measured" : pct(input.oldSchemaShare, 0),
    unit: "share",
    threshold: "Good below 5% of starts, watch below 25%, poor at 25% or more.",
    detail: "Old clients lack the fields that separate interactive use from automation and report fewer outcomes.",
    required: false,
    metric: "schema_mix",
  }, input.oldSchemaShare === null ? "the schema mix of starts is unknown" : `${pct(input.oldSchemaShare, 0)} of starts come from schema 3 or older`);

  add({
    id: "restart_loop",
    label: "Restart-loop share of raw starts",
    status: lowerIsBetter(input.restartLoopShare, 0.02, 0.1),
    value: input.restartLoopShare,
    display: input.restartLoopShare === null ? "Not measured" : pct(input.restartLoopShare, 0),
    unit: "share",
    threshold: "Good below 2%, watch below 10%, poor at 10% or more.",
    detail: "Serve exits within a minute with an error, divided by all raw starts, over the last 7 complete days. These are excluded from reach but inflate every raw total.",
    required: false,
    metric: "legacy_restart_loop",
  }, input.restartLoopShare === null ? "the restart-loop share of raw starts is unknown" : `${pct(input.restartLoopShare, 0)} of raw starts are restart-loop exits`);

  add({
    id: "flush_failure",
    label: "Client upload failures",
    status: input.flushAttempts < 50 ? "not_measured" : lowerIsBetter(input.flushFailureRate, 0.02, 0.1),
    value: input.flushAttempts < 50 ? null : input.flushFailureRate,
    display: input.flushAttempts < 50 || input.flushFailureRate === null ? "Not measured" : pct(input.flushFailureRate),
    unit: "share",
    threshold: "Good below 2% of uploads, watch below 10%, poor at 10% or more. Needs 50 uploads.",
    detail: input.flushAttempts < 50 ? "Reported by schema 7 clients; fewer than 50 uploads were reported in the period." : "Uploads that reached the network and were not accepted, as reported by clients that later got through.",
    required: false,
    metric: "flush_failure_rate",
  }, input.flushAttempts < 50 || input.flushFailureRate === null ? "client upload failures are not measured yet" : `${pct(input.flushFailureRate)} of client uploads fail`);

  add({
    id: "ingest_rejects",
    label: "Batches rejected by the collector",
    status: input.ingestBatches < 50 ? "not_measured" : lowerIsBetter(input.ingestRejectRate, 0.01, 0.05),
    value: input.ingestBatches < 50 ? null : input.ingestRejectRate,
    display: input.ingestBatches < 50 || input.ingestRejectRate === null ? "Not measured" : pct(input.ingestRejectRate),
    unit: "share",
    threshold: "Good below 1% of batches, watch below 5%, poor at 5% or more. Needs 50 batches.",
    detail: input.ingestBatches < 50 ? "The collector health dataset is absent or has fewer than 50 batches in the period." : "Rejected, rate-limited and failed-to-tally batches divided by all batches seen by the collector.",
    required: false,
    metric: null,
  }, input.ingestBatches < 50 || input.ingestRejectRate === null ? "collector rejections are not measured yet" : `${pct(input.ingestRejectRate)} of batches are rejected by the collector`);

  const latest = [input.exactLatestDay, input.legacyLatestDay].filter((day): day is string => day !== null).sort().pop() ?? null;
  const age = latest === null ? null : Math.max(0, dayNumber(input.through) - dayNumber(latest));
  add({
    id: "freshness",
    label: "Data freshness",
    status: age === null ? "poor" : age <= 0 ? "good" : age <= 1 ? "watch" : "poor",
    value: age,
    display: latest === null ? "No data" : age === 0 ? `Through ${latest}` : `Latest ${latest}, ${age} day${age === 1 ? "" : "s"} behind`,
    unit: "days behind",
    threshold: "Good when the last complete UTC day has data, watch at 1 day behind, poor at 2 or more.",
    detail: `Expected data through ${input.through}. Exact totals: ${input.exactLatestDay ?? "none"}. Legacy rows: ${input.legacyLatestDay ?? "none"}.`,
    required: true,
    metric: null,
  }, age === null ? "no data has arrived" : `the newest data is ${age} day${age === 1 ? "" : "s"} behind`);

  const missing = input.coverage.filter((item) => !item.present);
  add({
    id: "coverage",
    label: "Reporting coverage",
    status: !input.exactAvailable ? "not_measured" : missing.length === 0 ? "good" : missing.length === input.coverage.length ? "poor" : "watch",
    value: input.coverage.length - missing.length,
    display: `${input.coverage.length - missing.length} of ${input.coverage.length} present`,
    unit: "counter groups",
    threshold: "Good when every counter group reports, watch when some are missing, poor when all are.",
    detail: missing.length === 0 ? "Desktop, web, picker and feedback counters all reported in the period." : `No reports in the period from: ${missing.map((item) => item.label).join(", ")}.`,
    required: true,
    metric: null,
  }, !input.exactAvailable ? "reporting coverage cannot be checked without the exact store" : `no ${list(missing.map((item) => item.short))} counters are arriving`);

  add({
    id: "sources",
    label: "Sources answering",
    status: !input.legacyAvailable && !input.exactAvailable ? "poor" : !input.legacyAvailable || !input.exactAvailable || input.legacyFailed.length > 0 ? "watch" : "good",
    value: input.legacyFailed.length,
    display: !input.legacyAvailable && !input.exactAvailable ? "No source available" : input.legacyFailed.length > 0 ? `${input.legacyFailed.length} legacy quer${input.legacyFailed.length === 1 ? "y" : "ies"} failed` : !input.exactAvailable ? "Exact store unavailable" : !input.legacyAvailable ? "Legacy source unavailable" : "Both sources answered",
    unit: "failed queries",
    threshold: "Good when both sources answer every query, watch when one source or any query is missing, poor when neither answers.",
    detail: input.legacyFailed.length > 0 ? `Failed: ${input.legacyFailed.join(", ")}.` : "The exact store is the daily totals table; the legacy source is Analytics Engine.",
    required: true,
    metric: null,
  }, !input.legacyAvailable && !input.exactAvailable
    ? "neither source is answering"
    : input.legacyFailed.length > 0
      ? `${input.legacyFailed.length} legacy quer${input.legacyFailed.length === 1 ? "y" : "ies"} failed`
      : !input.exactAvailable
        ? "the exact store is not answering"
        : "the legacy source is not answering");

  const store = input.store ?? null;
  const whole = (value: number) => Math.round(value).toLocaleString("en-US");
  const storeStatus: TrustStatus = store === null
    ? "not_measured"
    : store.rows >= STORE_ROWS.poor || store.recent_rows >= STORE_RECENT_ROWS.poor
      ? "poor"
      : store.rows >= STORE_ROWS.watch || store.recent_rows >= STORE_RECENT_ROWS.watch
        ? "watch"
        : "good";
  add({
    id: "store_size",
    label: "Totals store size",
    status: storeStatus,
    value: store?.rows ?? null,
    display: store === null ? "Not measured" : `${whole(store.rows)} rows, ${whole(store.recent_rows)} dated in the last 7 days`,
    unit: "rows",
    threshold: `Good below ${whole(STORE_RECENT_ROWS.watch)} rows dated in the last 7 days and ${whole(STORE_ROWS.watch)} rows in all; watch from there; poor at ${whole(STORE_RECENT_ROWS.poor)} in 7 days or ${whole(STORE_ROWS.poor)} in all.`,
    detail: store === null
      ? "The exact totals store did not answer, so its size is unknown."
      : "Rows in the exact totals table, and rows whose day falls in the last 7 days. The collector accepts reports without authentication, so a sender of well-formed fake batches can grow the table and distort totals; unusual growth is the sign to look for.",
    required: false,
    metric: null,
  }, store === null
    ? "the size of the totals store is unknown"
    : store.recent_rows >= STORE_RECENT_ROWS.watch
      ? `the totals store gained ${whole(store.recent_rows)} rows dated in the last 7 days`
      : `the totals store holds ${whole(store.rows)} rows`);

  const graded = items.filter((item) => item.graded);
  const poor = graded.filter((item) => item.status === "poor");
  const watch = graded.filter((item) => item.status === "watch" || (item.status === "not_measured" && item.required));
  const grade = poor.length > 0 ? "poor" : watch.length > 0 ? "watch" : "good";
  return { grade, rule: TRUST_RULE, blockers: (poor.length > 0 ? poor : watch).map((item) => item.problem ?? item.label), items };
}
