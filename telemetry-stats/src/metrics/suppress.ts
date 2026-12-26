import type { Cell, Rate, Suppressed } from "./types";

export const MIN_CELL_REPORTS = 20;
export const REPORTS_KEY = "reports";

export function reportsOf(counters: Record<string, number>): number {
  return counters[REPORTS_KEY] ?? 0;
}

export function visibleOrder(reports: number, value = reports): number {
  return reports < MIN_CELL_REPORTS ? -1 : value;
}

export const SUPPRESSED: Suppressed = { suppressed: true };

export function cell<T>(reports: number, value: T): Cell<T> {
  return reports < MIN_CELL_REPORTS ? SUPPRESSED : value;
}

export function reportCount(reports: number): Cell<number> {
  return cell(reports, reports);
}

export function isSuppressed<T>(value: Cell<T>): value is Suppressed {
  return typeof value === "object" && value !== null && (value as Suppressed).suppressed === true;
}

export function rate(numerator: number, denominator: number): Rate {
  return { numerator, denominator, rate: denominator > 0 ? numerator / denominator : null };
}
