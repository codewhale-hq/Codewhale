import { FIRST_RESPONSE_BUCKETS, TTFT_BUCKETS, distribution, percentile } from "./distribution";
import { n } from "./exact-index";
import { rate } from "./suppress";
import type { Distribution, Percentile, Rate } from "./types";

export const FAILURE_CLASSES = ["provider", "network", "auth", "other"] as const;
export type FailureClass = (typeof FAILURE_CLASSES)[number];

export const FAILURE_CLASS_LABELS: Record<FailureClass, string> = {
  provider: "Provider answered with an error",
  network: "No response from the network",
  auth: "Credentials missing or rejected",
  other: "Other failures",
};

export interface RecoveryRow {
  failure_class: FailureClass;
  label: string;
  recovered: number;
  repeat_failure: number;
  unresolved: number;
  total: number;
  recovered_share: number | null;
  not_recovered: number;
}

export interface OutcomeSummary {
  sessions: number;
  sessions_with_turn: number;
  turns_submitted: number;
  turns_completed: number;
  turn_success: Rate;
  turn_failure: Rate;
  turn_interruption: Rate;
  auto_retries_per_turn: Rate;
  ok_after_retry: Rate;
  sessions_ended_on_failure: Rate;
  recovery: RecoveryRow[];
  ttft: Distribution;
  ttft_p50: Percentile;
  ttft_p90: Percentile;
  ttft_slow: Rate;
  first_response: Distribution;
  first_response_none: Rate;
  tool_calls: number;
  tool_error: Rate;
  tool_error_recovered: Rate;
  tool_cancelled: Rate;
  code_mode: { offered: number; used: number; succeeded: number; used_rate: number | null; succeeded_rate: number | null };
}

export function turnsCompleted(c: Record<string, number>): number {
  return n(c, "turns_ok") + n(c, "turns_failed") + n(c, "turns_interrupted");
}

export function ttftTotal(c: Record<string, number>): number {
  return TTFT_BUCKETS.reduce((sum, bucket) => sum + n(c, bucket.id), 0);
}

export function recoveryRows(c: Record<string, number>): RecoveryRow[] {
  return FAILURE_CLASSES.map((failureClass) => {
    const recovered = n(c, `recovered_${failureClass}`);
    const repeat = n(c, `repeat_failure_${failureClass}`);
    const unresolved = n(c, `unresolved_${failureClass}`);
    const total = recovered + repeat + unresolved;
    return {
      failure_class: failureClass,
      label: FAILURE_CLASS_LABELS[failureClass],
      recovered,
      repeat_failure: repeat,
      unresolved,
      total,
      recovered_share: total > 0 ? recovered / total : null,
      not_recovered: repeat + unresolved,
    };
  });
}

export function summarizeOutcomes(c: Record<string, number>): OutcomeSummary {
  const completed = turnsCompleted(c);
  const firstResponseTotal = FIRST_RESPONSE_BUCKETS.reduce((sum, bucket) => sum + n(c, bucket.id), 0) + n(c, "first_response_none");
  return {
    sessions: n(c, "sessions"),
    sessions_with_turn: n(c, "sessions_with_turn"),
    turns_submitted: n(c, "turns_submitted"),
    turns_completed: completed,
    turn_success: rate(n(c, "turns_ok"), completed),
    turn_failure: rate(n(c, "turns_failed"), completed),
    turn_interruption: rate(n(c, "turns_interrupted"), completed),
    auto_retries_per_turn: rate(n(c, "auto_retries"), n(c, "turns_submitted")),
    ok_after_retry: rate(n(c, "turns_ok_after_retry"), n(c, "turns_ok")),
    sessions_ended_on_failure: rate(n(c, "sessions_ended_on_failure"), n(c, "sessions_with_turn")),
    recovery: recoveryRows(c),
    ttft: distribution(c, TTFT_BUCKETS),
    ttft_p50: percentile(c, TTFT_BUCKETS, 0.5),
    ttft_p90: percentile(c, TTFT_BUCKETS, 0.9),
    ttft_slow: rate(n(c, "ttft_gte_10s"), ttftTotal(c)),
    first_response: distribution(c, [...FIRST_RESPONSE_BUCKETS, { id: "first_response_none", label: "no successful turn" }]),
    first_response_none: rate(n(c, "first_response_none"), firstResponseTotal),
    tool_calls: n(c, "tool_calls"),
    tool_error: rate(n(c, "tool_errors"), n(c, "tool_calls")),
    tool_error_recovered: rate(n(c, "tool_errors_recovered"), n(c, "tool_errors")),
    tool_cancelled: rate(n(c, "tool_cancelled"), n(c, "tool_calls")),
    code_mode: {
      offered: n(c, "code_mode_offered"),
      used: n(c, "code_mode_used"),
      succeeded: n(c, "code_mode_succeeded"),
      used_rate: n(c, "code_mode_offered") > 0 ? n(c, "code_mode_used") / n(c, "code_mode_offered") : null,
      succeeded_rate: n(c, "code_mode_used") > 0 ? n(c, "code_mode_succeeded") / n(c, "code_mode_used") : null,
    },
  };
}
