import { cell, visibleOrder, MIN_CELL_REPORTS } from "./suppress";
import type { Cell, ExactRow } from "./types";

export const PROMPTS = ["did_that_fix_it", "was_this_helpful", "setup_blocker"] as const;
export const ANSWERS = ["yes", "no", "skip", "ignored", "never_ask"] as const;
export const REASONS = ["setup", "slow", "wrong_result", "permissions", "confusing", "other"] as const;

export const PROMPT_LABELS: Record<(typeof PROMPTS)[number], string> = {
  did_that_fix_it: "Did that fix it?",
  was_this_helpful: "Was this response helpful?",
  setup_blocker: "What prevented you from completing setup?",
};

export const REASON_LABELS: Record<(typeof REASONS)[number] | "none", string> = {
  setup: "Setup",
  slow: "Too slow",
  wrong_result: "Wrong result",
  permissions: "Permissions",
  confusing: "Confusing",
  other: "Other",
  none: "No reason given",
};

export interface PromptSummary {
  prompt: string;
  label: string;
  shown: number;
  answers: Record<(typeof ANSWERS)[number], number>;
  answered: number;
  response_rate: number | null;
  yes_share_of_answered: number | null;
  reasons: { reason: string; label: string; count: Cell<number> }[];
}

export function feedbackSummary(rows: readonly ExactRow[]): { prompts: PromptSummary[]; shown: number; present: boolean; no_reasons: { prompt: string; reason: string; label: string; count: number }[] } {
  const feedback = rows.filter((row) => row.metric === "feedback");
  const noReasons: { prompt: string; reason: string; label: string; count: number }[] = [];
  const prompts = PROMPTS.map((prompt) => {
    const answers = { yes: 0, no: 0, skip: 0, ignored: 0, never_ask: 0 };
    const reasons = new Map<string, number>();
    for (const row of feedback) {
      if (row.k2 !== prompt) continue;
      if (row.k3 in answers) answers[row.k3 as keyof typeof answers] += row.value;
      if (row.k3 === "no") reasons.set(row.k4, (reasons.get(row.k4) ?? 0) + row.value);
    }
    const shown = ANSWERS.reduce((sum, answer) => sum + answers[answer], 0);
    const answered = answers.yes + answers.no;
    const reasonRows = [...REASONS, "none" as const]
      .map((reason) => ({ reason, label: REASON_LABELS[reason], raw: reasons.get(reason) ?? 0 }))
      .sort((a, b) => visibleOrder(b.raw) - visibleOrder(a.raw));
    for (const row of reasonRows) if (row.reason !== "none" && row.raw >= MIN_CELL_REPORTS) noReasons.push({ prompt, reason: row.reason, label: row.label, count: row.raw });
    return {
      prompt,
      label: PROMPT_LABELS[prompt],
      shown,
      answers,
      answered,
      response_rate: shown > 0 ? answered / shown : null,
      yes_share_of_answered: answered > 0 ? answers.yes / answered : null,
      reasons: reasonRows.map((row) => ({ reason: row.reason, label: row.label, count: cell(row.raw, row.raw) })),
    };
  });
  return { prompts, shown: prompts.reduce((sum, prompt) => sum + prompt.shown, 0), present: feedback.length > 0, no_reasons: noReasons };
}
