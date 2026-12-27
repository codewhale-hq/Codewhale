export interface ExactRow {
  day: string;
  metric: string;
  k1: string;
  k2: string;
  k3: string;
  k4: string;
  value: number;
}

export type Source = "exact" | "legacy" | "derived";
export type Confidence = "high" | "medium" | "low";

export interface Descriptor {
  id: string;
  label: string;
  definition: string;
  unit: string;
  source: Source;
  confidence: Confidence;
  caveats: string[];
}

export interface Suppressed {
  suppressed: true;
}

export type Cell<T> = T | Suppressed;

export interface Track {
  scope: string;
  runClass: string;
  level: string;
}

export interface Distribution {
  buckets: { id: string; label: string; count: number; share: number | null }[];
  total: number;
}

export interface Percentile {
  value: number | null;
  at_least: number | null;
  unit: string;
  method: "bucket_interpolated";
}

export interface Rate {
  numerator: number;
  denominator: number;
  rate: number | null;
}
