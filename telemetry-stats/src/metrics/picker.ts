import { groupCounters, n } from "./exact-index";
import { reportCount, visibleOrder, cell } from "./suppress";
import type { Cell, ExactRow } from "./types";

export interface PickerCounts {
  opens: number;
  selections: number;
  batches: number;
  selection_rate: number | null;
}

function summarize(c: Record<string, number>): PickerCounts {
  const opens = n(c, "opens");
  return { opens, selections: n(c, "selections"), batches: n(c, "batches"), selection_rate: opens > 0 ? n(c, "selections") / opens : null };
}

export function pickerUsage(rows: readonly ExactRow[]): { all: PickerCounts; by_surface: { surface: string; batches: Cell<number>; counts: Cell<PickerCounts> }[]; present: boolean } {
  const picker = rows.filter((row) => row.metric === "picker");
  const total: Record<string, number> = {};
  for (const row of picker) total[row.k4] = (total[row.k4] ?? 0) + row.value;
  return {
    present: picker.length > 0,
    all: summarize(total),
    by_surface: [...groupCounters(picker, (row) => row.k1)]
      .map(([surface, c]) => ({ surface, batches: n(c, "batches"), counts: cell(n(c, "batches"), summarize(c)) }))
      .sort((a, b) => visibleOrder(b.batches) - visibleOrder(a.batches) || a.surface.localeCompare(b.surface))
      .map((row) => ({ ...row, batches: reportCount(row.batches) })),
  };
}
