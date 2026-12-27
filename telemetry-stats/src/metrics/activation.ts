import type { ExactIndex } from "./exact-index";
import { distribution } from "./distribution";
import { cell, reportCount } from "./suppress";
import type { Cell, Distribution } from "./types";

export interface BandedCounts {
  total: number;
  buckets: { id: string; label: string; count: Cell<number>; share: Cell<number | null> }[];
}

function banded(source: Distribution): BandedCounts {
  return { total: source.total, buckets: source.buckets.map((bucket) => ({ id: bucket.id, label: bucket.label, count: cell(bucket.count, bucket.count), share: cell(bucket.count, bucket.share) })) };
}

export const STAGES = ["first_launch", "model_ready", "first_turn_submitted", "first_turn_ok"] as const;
export type Stage = (typeof STAGES)[number];

export const STAGE_LABELS: Record<Stage, string> = {
  first_launch: "First launch",
  model_ready: "Model ready",
  first_turn_submitted: "First turn submitted",
  first_turn_ok: "First successful turn",
};

export const ELAPSED = [
  { id: "lt_5m", label: "under 5 min" },
  { id: "5_60m", label: "5–60 min" },
  { id: "1_24h", label: "1–24 h" },
  { id: "1_7d", label: "1–7 days" },
  { id: "gte_7d", label: "7 days or more" },
] as const;

export const FAILED_BEFORE = [
  { id: "0", label: "no failed turn first" },
  { id: "1_2", label: "1–2 failed turns first" },
  { id: "3_plus", label: "3 or more failed turns first" },
] as const;

export interface ActivationStage {
  stage: Stage;
  label: string;
  count: number;
  share_of_first_launch: number | null;
  step_rate: number | null;
  lost_from_previous: number | null;
  elapsed: BandedCounts;
}

export interface ActivationFunnel {
  run_class: string;
  stages: ActivationStage[];
  failed_before: BandedCounts;
  largest_drop: { from: Stage; to: Stage; lost: number; step_rate: number } | null;
  by_surface: { surface: string; stages: Cell<Record<Stage, Cell<number>>> }[];
  model_ready_observed: boolean;
}

export function activationCounts(index: ExactIndex, from: string, to: string, runClass: string, surface?: string): Record<Stage, number> {
  const out: Record<Stage, number> = { first_launch: 0, model_ready: 0, first_turn_submitted: 0, first_turn_ok: 0 };
  for (const row of index.between("activation", from, to)) {
    if (row.k2 !== runClass || (surface !== undefined && row.k1 !== surface)) continue;
    if (row.k3 in out) out[row.k3 as Stage] += row.value;
  }
  return out;
}

export function activationFunnel(index: ExactIndex, from: string, to: string, runClass = "interactive"): ActivationFunnel {
  const rows = index.between("activation", from, to).filter((row) => row.k2 === runClass);
  const counts = activationCounts(index, from, to, runClass);
  const observed = counts.model_ready > 0;
  const path: readonly Stage[] = STAGES.filter((stage) => stage !== "model_ready");
  const stages: ActivationStage[] = STAGES.map((stage) => {
    const position = path.indexOf(stage);
    const previous = position > 0 ? counts[path[position - 1]] : null;
    const elapsed: Record<string, number> = {};
    for (const row of rows) if (row.k3 === stage) elapsed[row.k4] = (elapsed[row.k4] ?? 0) + row.value;
    return {
      stage,
      label: STAGE_LABELS[stage],
      count: counts[stage],
      share_of_first_launch: position >= 0 && counts.first_launch > 0 ? counts[stage] / counts.first_launch : null,
      step_rate: previous !== null && previous > 0 ? counts[stage] / previous : null,
      lost_from_previous: previous !== null ? Math.max(0, previous - counts[stage]) : null,
      elapsed: banded(distribution(elapsed, ELAPSED)),
    };
  });
  let largest: ActivationFunnel["largest_drop"] = null;
  for (let i = 1; i < path.length; i += 1) {
    const before = counts[path[i - 1]];
    const lost = before - counts[path[i]];
    if (before > 0 && lost > 0 && (!largest || lost > largest.lost)) {
      largest = { from: path[i - 1], to: path[i], lost, step_rate: counts[path[i]] / before };
    }
  }
  const failed: Record<string, number> = {};
  for (const row of index.between("activation_failed_before", from, to)) {
    if (row.k2 === runClass && row.k3 === "first_turn_ok") failed[row.k4] = (failed[row.k4] ?? 0) + row.value;
  }
  const surfaces = [...new Set(rows.map((row) => row.k1))].sort();
  return {
    run_class: runClass,
    stages,
    failed_before: banded(distribution(failed, FAILED_BEFORE)),
    largest_drop: largest,
    by_surface: surfaces.map((surface) => {
      const own = activationCounts(index, from, to, runClass, surface);
      return { surface, stages: cell(own.first_launch, {
        first_launch: reportCount(own.first_launch),
        model_ready: reportCount(own.model_ready),
        first_turn_submitted: reportCount(own.first_turn_submitted),
        first_turn_ok: reportCount(own.first_turn_ok),
      }) };
    }),
    model_ready_observed: observed,
  };
}
