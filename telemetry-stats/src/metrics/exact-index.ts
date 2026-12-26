import { dayNumber, dayRange } from "./days";
import type { ExactRow } from "./types";

export type RowFilter = (row: ExactRow) => boolean;

export class ExactIndex {
  private readonly byMetric = new Map<string, Map<string, ExactRow[]>>();

  constructor(rows: readonly ExactRow[]) {
    for (const row of rows) {
      let days = this.byMetric.get(row.metric);
      if (!days) this.byMetric.set(row.metric, (days = new Map()));
      const list = days.get(row.day);
      if (list) list.push(row);
      else days.set(row.day, [row]);
    }
  }

  on(metric: string, day: string): readonly ExactRow[] {
    return this.byMetric.get(metric)?.get(day) ?? [];
  }

  days(metric: string): string[] {
    return [...(this.byMetric.get(metric)?.keys() ?? [])].sort();
  }

  between(metric: string, from: string, to: string): ExactRow[] {
    const days = this.byMetric.get(metric);
    if (!days) return [];
    const out: ExactRow[] = [];
    if (days.size <= dayNumber(to) - dayNumber(from) + 1) {
      for (const [day, rows] of days) if (day >= from && day <= to) out.push(...rows);
      return out;
    }
    for (const day of dayRange(from, to)) {
      const rows = days.get(day);
      if (rows) out.push(...rows);
    }
    return out;
  }

  sumOn(metric: string, day: string, filter?: RowFilter): number {
    let total = 0;
    for (const row of this.on(metric, day)) if (!filter || filter(row)) total += row.value;
    return total;
  }

  sum(metric: string, from: string, to: string, filter?: RowFilter): number {
    let total = 0;
    for (const row of this.between(metric, from, to)) if (!filter || filter(row)) total += row.value;
    return total;
  }

  latestDay(metrics?: readonly string[]): string | null {
    let latest: string | null = null;
    for (const [metric, days] of this.byMetric) {
      if (metrics && !metrics.includes(metric)) continue;
      for (const day of days.keys()) if (latest === null || day > latest) latest = day;
    }
    return latest;
  }

  has(metric: string): boolean {
    return (this.byMetric.get(metric)?.size ?? 0) > 0;
  }
}

export function counters(rows: readonly ExactRow[], filter?: RowFilter): Record<string, number> {
  const out: Record<string, number> = {};
  for (const row of rows) {
    if (filter && !filter(row)) continue;
    out[row.k4] = (out[row.k4] ?? 0) + row.value;
  }
  return out;
}

export function groupCounters(rows: readonly ExactRow[], keyOf: (row: ExactRow) => string, filter?: RowFilter): Map<string, Record<string, number>> {
  const out = new Map<string, Record<string, number>>();
  for (const row of rows) {
    if (filter && !filter(row)) continue;
    const key = keyOf(row);
    let group = out.get(key);
    if (!group) out.set(key, (group = {}));
    group[row.k4] = (group[row.k4] ?? 0) + row.value;
  }
  return out;
}

export function n(record: Record<string, number>, key: string): number {
  return record[key] ?? 0;
}
