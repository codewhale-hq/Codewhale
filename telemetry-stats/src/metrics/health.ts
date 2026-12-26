import { n } from "./exact-index";
import { REPORTS_KEY, rate } from "./suppress";
import type { ExactRow, Rate } from "./types";

export interface ClientHealth {
  flush_ok: number;
  flush_failed: number;
  flush_failure: Rate;
  events_dropped: number;
  reports_expired: number;
  spools_recovered: number;
  spools_expired: number;
  restart_loop_suppressed: number;
  present: boolean;
}

export function summarizeHealth(c: Record<string, number>): ClientHealth {
  const attempts = n(c, "flush_ok") + n(c, "flush_failed");
  return {
    flush_ok: n(c, "flush_ok"),
    flush_failed: n(c, "flush_failed"),
    flush_failure: rate(n(c, "flush_failed"), attempts),
    events_dropped: n(c, "events_dropped"),
    reports_expired: n(c, "reports_expired"),
    spools_recovered: n(c, "spools_recovered"),
    spools_expired: n(c, "spools_expired"),
    restart_loop_suppressed: n(c, "restart_loop_suppressed"),
    present: Object.keys(c).some((key) => key !== REPORTS_KEY),
  };
}

export function clientHealth(rows: readonly ExactRow[]): ClientHealth {
  const total: Record<string, number> = {};
  for (const row of rows) if (row.metric === "health") total[row.k4] = (total[row.k4] ?? 0) + row.value;
  return summarizeHealth(total);
}
