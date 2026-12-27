import { addDays } from "../metrics/days";

export const ANOMALY_Z = 3.5;
export const ANOMALY_MIN_CHANGE = 0.2;
export const ANOMALY_MIN_WEEKS = 4;
export const ANOMALY_MAX_WEEKS = 8;
export const ANOMALY_MIN_COUNT = 20;
export const ANOMALY_MIN_DENOMINATOR = 50;
const MAD_SCALE = 0.6745;
const MEAN_AD_SCALE = 1.2533;
const Z_CAP = 99;

export interface SeriesPoint {
  day: string;
  value: number | null;
  weight?: number | null;
}

export interface AnomalyResult {
  status: "anomaly" | "normal" | "insufficient_history" | "insufficient_volume";
  day: string;
  value: number | null;
  baseline_median: number | null;
  baseline_mad: number | null;
  baseline_weeks: number;
  z: number | null;
  change: number | null;
  direction: "up" | "down" | null;
}

export function median(values: readonly number[]): number {
  if (values.length === 0) throw new RangeError("median of no values");
  const sorted = [...values].sort((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 === 1 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

export function detectAnomaly(series: readonly SeriesPoint[], day: string, kind: "count" | "rate"): AnomalyResult {
  const byDay = new Map(series.map((point) => [point.day, point]));
  const latest = byDay.get(day);
  const base: AnomalyResult = { status: "insufficient_history", day, value: latest?.value ?? null, baseline_median: null, baseline_mad: null, baseline_weeks: 0, z: null, change: null, direction: null };
  const baseline: SeriesPoint[] = [];
  for (let week = 1; week <= ANOMALY_MAX_WEEKS; week += 1) {
    const point = byDay.get(addDays(day, -7 * week));
    if (point && point.value !== null && Number.isFinite(point.value)) baseline.push(point);
  }
  base.baseline_weeks = baseline.length;
  if (!latest || latest.value === null || !Number.isFinite(latest.value) || baseline.length < ANOMALY_MIN_WEEKS) return base;
  const values = baseline.map((point) => point.value as number);
  const center = median(values);
  const mad = median(values.map((value) => Math.abs(value - center)));
  base.baseline_median = center;
  base.baseline_mad = mad;
  if (kind === "count") {
    if (center < ANOMALY_MIN_COUNT) return { ...base, status: "insufficient_volume" };
  } else {
    const weights = baseline.map((point) => point.weight ?? 0);
    if ((latest.weight ?? 0) < ANOMALY_MIN_DENOMINATOR || median(weights) < ANOMALY_MIN_DENOMINATOR) return { ...base, status: "insufficient_volume" };
  }
  const delta = latest.value - center;
  const change = center !== 0 ? delta / center : delta === 0 ? 0 : null;
  const meanAd = values.reduce((sum, value) => sum + Math.abs(value - center), 0) / values.length;
  const spread = mad > 0 ? mad / MAD_SCALE : MEAN_AD_SCALE * meanAd;
  const noise = kind === "count" ? Math.sqrt(Math.max(center, 0)) : Math.sqrt(Math.max(center * (1 - center), 0) / Math.max(latest.weight ?? 1, 1));
  const scale = Math.max(spread, noise);
  let z = scale > 0 ? delta / scale : delta === 0 ? 0 : Math.sign(delta) * Z_CAP;
  z = Math.max(-Z_CAP, Math.min(Z_CAP, z));
  const large = change === null ? delta !== 0 : Math.abs(change) >= ANOMALY_MIN_CHANGE;
  const flagged = Math.abs(z) >= ANOMALY_Z && large;
  return { ...base, status: flagged ? "anomaly" : "normal", z, change, direction: delta > 0 ? "up" : delta < 0 ? "down" : null };
}

export interface AnomalySeries {
  id: string;
  label: string;
  metric: string;
  kind: "count" | "rate";
  unit: string;
  worse: "up" | "down" | "either";
  points: SeriesPoint[];
}

export interface AnomalyFinding extends AnomalyResult {
  id: string;
  label: string;
  metric: string;
  unit: string;
  concern: boolean;
}

export function scanSeries(series: AnomalySeries, days: readonly string[]): AnomalyFinding[] {
  return days.map((day) => {
    const result = detectAnomaly(series.points, day, series.kind);
    const concern = result.status === "anomaly" && (series.worse === "either" || series.worse === result.direction);
    return { id: series.id, label: series.label, metric: series.metric, unit: series.unit, concern, ...result };
  });
}
