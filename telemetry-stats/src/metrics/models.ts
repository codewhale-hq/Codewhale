import { TTFT_BUCKETS, WALL_BUCKETS, distribution, percentile } from "./distribution";
import { groupCounters, n } from "./exact-index";
import { cell, rate, reportCount, reportsOf, visibleOrder } from "./suppress";
import type { Cell, Distribution, ExactRow, Percentile, Rate } from "./types";

export interface ModelStats {
  turns: number;
  success: Rate;
  failure: Rate;
  interruption: Rate;
  retries_per_turn: Rate;
  ttft: Distribution;
  ttft_p50: Percentile;
  ttft_p90: Percentile;
  wall: Distribution;
  wall_p50: Percentile;
}

export interface ModelRow {
  provider: string;
  model: string;
  turns: Cell<number>;
  reports: Cell<number>;
  stats: Cell<ModelStats>;
  versions: { version: string; reports: Cell<number>; stats: Cell<ModelStats> }[];
}

export function modelTurns(c: Record<string, number>): number {
  return n(c, "turns_ok") + n(c, "turns_failed") + n(c, "turns_interrupted");
}

export function modelStats(c: Record<string, number>): ModelStats {
  const turns = modelTurns(c);
  return {
    turns,
    success: rate(n(c, "turns_ok"), turns),
    failure: rate(n(c, "turns_failed"), turns),
    interruption: rate(n(c, "turns_interrupted"), turns),
    retries_per_turn: rate(n(c, "auto_retries"), turns),
    ttft: distribution(c, TTFT_BUCKETS),
    ttft_p50: percentile(c, TTFT_BUCKETS, 0.5),
    ttft_p90: percentile(c, TTFT_BUCKETS, 0.9),
    wall: distribution(c, WALL_BUCKETS),
    wall_p50: percentile(c, WALL_BUCKETS, 0.5),
  };
}

const SEP = "\u0000";

export function modelPerformance(rows: readonly ExactRow[]): { models: ModelRow[]; all: ModelStats; reports: number; providers: { provider: string; reports: Cell<number>; stats: Cell<ModelStats> }[] } {
  const model = rows.filter((row) => row.metric === "model");
  const byModel = groupCounters(model, (row) => `${row.k1}${SEP}${row.k2}`);
  const byVersion = groupCounters(model, (row) => `${row.k1}${SEP}${row.k2}${SEP}${row.k3}`);
  const byProvider = groupCounters(model, (row) => row.k1);
  const total: Record<string, number> = {};
  for (const row of model) total[row.k4] = (total[row.k4] ?? 0) + row.value;
  const models: ModelRow[] = [...byModel].map(([key, c]) => {
    const [provider, name] = key.split(SEP);
    const versions = [...byVersion]
      .filter(([versionKey]) => versionKey.startsWith(`${key}${SEP}`))
      .map(([versionKey, vc]) => ({ version: versionKey.split(SEP)[2], reports: reportsOf(vc), stats: cell(reportsOf(vc), modelStats(vc)) }))
      .sort((a, b) => visibleOrder(b.reports) - visibleOrder(a.reports) || a.version.localeCompare(b.version))
      .map((row) => ({ ...row, reports: reportCount(row.reports) }));
    return { provider, model: name, turns: cell(reportsOf(c), modelTurns(c)), reports: reportCount(reportsOf(c)), stats: cell(reportsOf(c), modelStats(c)), versions, order: visibleOrder(reportsOf(c), modelTurns(c)) };
  })
    .sort((a, b) => b.order - a.order || a.provider.localeCompare(b.provider) || a.model.localeCompare(b.model))
    .map(({ order: _order, ...row }) => row);
  const providers = [...byProvider]
    .map(([provider, c]) => ({ provider, reports: reportCount(reportsOf(c)), stats: cell(reportsOf(c), modelStats(c)), order: visibleOrder(reportsOf(c), modelTurns(c)) }))
    .sort((a, b) => b.order - a.order || a.provider.localeCompare(b.provider))
    .map(({ order: _order, ...row }) => row);
  return { models, all: modelStats(total), reports: reportsOf(total), providers };
}
