import type { DataPointSink } from "./datapoint";

export const HEALTH_OUTCOMES = ["accepted", "rejected", "rate_limited", "tally_failed"] as const;

export const HEALTH_REJECT_CLASSES = [
  "not_json", "schema_version", "envelope", "event", "too_large",
] as const;

export type HealthOutcome = (typeof HEALTH_OUTCOMES)[number];
export type HealthRejectClass = (typeof HEALTH_REJECT_CLASSES)[number];

export const HEALTH_BLOB_COLUMNS = ["outcome", "schema_version", "reject_class"] as const;

export const UNKNOWN_SCHEMA = "unknown";

export function healthPoint(
  outcome: HealthOutcome,
  schema: number | null,
  rejectClass?: HealthRejectClass,
): { indexes: string[]; blobs: string[] } {
  return {
    indexes: [outcome],
    blobs: [outcome, schema === null ? UNKNOWN_SCHEMA : String(schema), rejectClass ?? ""],
  };
}

export function writeHealth(
  sink: DataPointSink | undefined,
  outcome: HealthOutcome,
  schema: number | null,
  rejectClass?: HealthRejectClass,
): void {
  if (sink === undefined) return;
  try {
    sink.writeDataPoint(healthPoint(outcome, schema, rejectClass));
  } catch {
    return;
  }
}
