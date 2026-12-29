import type { Distribution, Percentile } from "./types";

export interface BucketSpec {
  id: string;
  label: string;
  lower: number;
  upper: number | null;
}

export const TTFT_BUCKETS: BucketSpec[] = [
  { id: "ttft_lt_1s", label: "under 1 s", lower: 0, upper: 1 },
  { id: "ttft_1_3s", label: "1–3 s", lower: 1, upper: 3 },
  { id: "ttft_3_10s", label: "3–10 s", lower: 3, upper: 10 },
  { id: "ttft_gte_10s", label: "10 s or more", lower: 10, upper: null },
];

export const WALL_BUCKETS: BucketSpec[] = [
  { id: "wall_lt_5s", label: "under 5 s", lower: 0, upper: 5 },
  { id: "wall_5_30s", label: "5–30 s", lower: 5, upper: 30 },
  { id: "wall_30_120s", label: "30–120 s", lower: 30, upper: 120 },
  { id: "wall_gte_120s", label: "120 s or more", lower: 120, upper: null },
];

export const FIRST_RESPONSE_BUCKETS: BucketSpec[] = [
  { id: "first_response_lt_30s", label: "under 30 s", lower: 0, upper: 30 },
  { id: "first_response_30_120s", label: "30–120 s", lower: 30, upper: 120 },
  { id: "first_response_2_10m", label: "2–10 min", lower: 120, upper: 600 },
  { id: "first_response_gte_10m", label: "10 min or more", lower: 600, upper: null },
];

export const REPLY_WAIT_BUCKETS: BucketSpec[] = [
  { id: "reply_wait_lt_10s", label: "under 10 s", lower: 0, upper: 10 },
  { id: "reply_wait_10_30s", label: "10–30 s", lower: 10, upper: 30 },
  { id: "reply_wait_30_120s", label: "30–120 s", lower: 30, upper: 120 },
  { id: "reply_wait_gte_120s", label: "120 s or more", lower: 120, upper: null },
];

export function distribution(counts: Record<string, number>, buckets: readonly { id: string; label: string }[]): Distribution {
  const total = buckets.reduce((sum, bucket) => sum + (counts[bucket.id] ?? 0), 0);
  return {
    total,
    buckets: buckets.map((bucket) => {
      const count = counts[bucket.id] ?? 0;
      return { id: bucket.id, label: bucket.label, count, share: total > 0 ? count / total : null };
    }),
  };
}

export function percentile(counts: Record<string, number>, buckets: readonly BucketSpec[], p: number, unit = "s"): Percentile {
  if (!(p > 0 && p < 1)) throw new RangeError("percentile must be between 0 and 1");
  const total = buckets.reduce((sum, bucket) => sum + (counts[bucket.id] ?? 0), 0);
  const empty: Percentile = { value: null, at_least: null, unit, method: "bucket_interpolated" };
  if (total <= 0) return empty;
  const target = p * total;
  let seen = 0;
  for (const bucket of buckets) {
    const count = counts[bucket.id] ?? 0;
    if (count > 0 && seen + count >= target) {
      if (bucket.upper === null) return { ...empty, at_least: bucket.lower };
      return { ...empty, value: bucket.lower + ((target - seen) / count) * (bucket.upper - bucket.lower) };
    }
    seen += count;
  }
  return empty;
}
