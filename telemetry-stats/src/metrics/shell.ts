import { REPLY_WAIT_BUCKETS, distribution } from "./distribution";
import { groupCounters, n } from "./exact-index";
import { reportCount, visibleOrder, cell, rate, reportsOf } from "./suppress";
import type { Cell, Distribution, ExactRow, Rate } from "./types";

export const SHELL_FUNNEL = ["window_ready", "model_setup_done", "workspace_opened", "message_sent", "reply_ok"] as const;

export const SHELL_FUNNEL_LABELS: Record<(typeof SHELL_FUNNEL)[number], string> = {
  window_ready: "Window ready",
  model_setup_done: "Model setup finished",
  workspace_opened: "Workspace opened",
  message_sent: "Message sent",
  reply_ok: "Reply completed",
};

export const SHELL_VIEWS = [
  ["settings_opened", "Settings"],
  ["privacy_settings_opened", "Privacy settings"],
  ["model_picker_opened", "Model picker"],
  ["fleet_opened", "Fleet"],
  ["plugins_opened", "Plugins"],
  ["skills_opened", "Skills"],
  ["connectors_opened", "Connectors"],
  ["automations_opened", "Automations"],
  ["feedback_opened", "Feedback"],
] as const;

export interface ShellSummary {
  window_ready: number;
  funnel: { step: string; label: string; count: number; per_window: number | null }[];
  engine_blocked: Rate;
  engine_blocked_recovered: Rate;
  engine_blocked_unrecovered: number;
  model_setup: Rate;
  sign_in_failed: Rate;
  reply_failed: Rate;
  reply_interrupted: Rate;
  retry_recovered: Rate;
  reply_wait: Distribution;
  views: { id: string; label: string; opens: number; per_window: number | null }[];
  model_selected: number;
  fleet_mission_created: number;
  feedback_submitted: number;
  session_created: number;
  steer_sent: number;
  first_run_view: number;
}

export function summarizeShell(c: Record<string, number>): ShellSummary {
  const windows = n(c, "window_ready");
  const replies = n(c, "reply_ok") + n(c, "reply_failed") + n(c, "reply_interrupted");
  const blocked = n(c, "engine_blocked_view");
  return {
    window_ready: windows,
    funnel: SHELL_FUNNEL.map((step) => ({ step, label: SHELL_FUNNEL_LABELS[step], count: n(c, step), per_window: windows > 0 ? n(c, step) / windows : null })),
    engine_blocked: rate(blocked, windows),
    engine_blocked_recovered: rate(n(c, "engine_blocked_recovered"), blocked),
    engine_blocked_unrecovered: Math.max(0, blocked - n(c, "engine_blocked_recovered")),
    model_setup: rate(n(c, "model_setup_done"), n(c, "model_setup_started")),
    sign_in_failed: rate(n(c, "sign_in_failed"), n(c, "sign_in_ok") + n(c, "sign_in_failed")),
    reply_failed: rate(n(c, "reply_failed"), replies),
    reply_interrupted: rate(n(c, "reply_interrupted"), replies),
    retry_recovered: rate(n(c, "retry_recovered"), n(c, "retry_clicked")),
    reply_wait: distribution(c, REPLY_WAIT_BUCKETS),
    views: SHELL_VIEWS.map(([id, label]) => ({ id, label, opens: n(c, id), per_window: windows > 0 ? n(c, id) / windows : null })),
    model_selected: n(c, "model_selected"),
    fleet_mission_created: n(c, "fleet_mission_created"),
    feedback_submitted: n(c, "feedback_submitted"),
    session_created: n(c, "session_created"),
    steer_sent: n(c, "steer_sent"),
    first_run_view: n(c, "first_run_view"),
  };
}

export function shellUsage(rows: readonly ExactRow[]): { all: ShellSummary; by_surface: { surface: string; reports: Cell<number>; summary: Cell<ShellSummary> }[]; reports: number; present: boolean } {
  const shell = rows.filter((row) => row.metric === "shell");
  const total: Record<string, number> = {};
  for (const row of shell) total[row.k4] = (total[row.k4] ?? 0) + row.value;
  const bySurface = groupCounters(shell, (row) => row.k1);
  return {
    present: shell.length > 0,
    all: summarizeShell(total),
    reports: reportsOf(total),
    by_surface: [...bySurface]
      .map(([surface, c]) => ({ surface, reports: reportsOf(c), summary: cell(reportsOf(c), summarizeShell(c)) }))
      .sort((a, b) => visibleOrder(b.reports) - visibleOrder(a.reports) || a.surface.localeCompare(b.surface))
      .map((row) => ({ ...row, reports: reportCount(row.reports) })),
  };
}
