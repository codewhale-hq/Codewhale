import type { LegacyModel, LegacyTool } from "../legacy";
import { STAGE_LABELS } from "../metrics/activation";
import type { ActivationFunnel } from "../metrics/activation";
import { PROMPT_LABELS } from "../metrics/feedback";
import { UNCATALOGUED_NOTE, UNLISTED, isUncatalogued, modelLabel } from "../metrics/labels";
import type { ModelRow, ModelStats } from "../metrics/models";
import type { RecoveryRow } from "../metrics/outcomes";
import type { ShellSummary } from "../metrics/shell";
import { MIN_CELL_REPORTS, isSuppressed } from "../metrics/suppress";
import type { Confidence, Source } from "../metrics/types";

export const STRUGGLE_WEIGHTS = {
  activation_drop: 20,
  failure_not_recovered: 1,
  model_excess_failure: 1,
  uncatalogued_excess_failure: 0.2,
  tool_excess_error: 0.02,
  engine_blocked: 10,
  feedback_no: 10,
  restart_loop: 20,
} as const;

export const STRUGGLE_MIN_MODEL_TURNS = 100;
export const STRUGGLE_MIN_TOOL_CALLS = 200;

export type StruggleKind = keyof typeof STRUGGLE_WEIGHTS;

export interface Evidence {
  label: string;
  value: number;
  unit: string;
}

export interface StruggleItem {
  id: string;
  kind: StruggleKind;
  rank: number;
  statement: string;
  evidence: Evidence[];
  source: Source;
  confidence: Confidence;
  metric: string;
  affected: number;
  affected_unit: string;
  note: string | null;
  weight: number;
  score: number;
  why: string;
}

export interface StruggleInput {
  activation: ActivationFunnel | null;
  recovery: RecoveryRow[] | null;
  models: { models: ModelRow[]; all: ModelStats } | null;
  legacyModels: LegacyModel[] | null;
  legacyTools: LegacyTool[] | null;
  shell: ShellSummary | null;
  feedbackNo: { prompt: string; reason: string; label: string; count: number }[];
  restartLoop: { mean_daily_ids: number; exits: number; share_of_starts: number | null; days: number } | null;
}

const CONFIDENCE_ORDER: Record<Confidence, number> = { high: 0, medium: 1, low: 2 };

function whole(value: number): string {
  return Math.round(value).toLocaleString("en-US");
}

function percent(value: number): string {
  return `${(value * 100).toFixed(1)}%`;
}

function subject(provider: string, model: string): string {
  if (!isUncatalogued(model)) return modelLabel(provider, model);
  return provider === UNLISTED ? "Uncatalogued models reached through an unlisted provider" : `Uncatalogued models reached through ${provider} or a compatible endpoint`;
}

function round(value: number): number {
  return Math.round(value * 10) / 10;
}

type Draft = Omit<StruggleItem, "rank" | "weight" | "score" | "why" | "note"> & { note?: string };

export function rankStruggles(input: StruggleInput): StruggleItem[] {
  const drafts: Draft[] = [];

  const drop = input.activation?.largest_drop;
  if (input.activation && drop && drop.lost >= MIN_CELL_REPORTS) {
    const before = input.activation.stages.find((stage) => stage.stage === drop.from)?.count ?? 0;
    drafts.push({
      id: `activation:${drop.from}:${drop.to}`,
      kind: "activation_drop",
      statement: `“${STAGE_LABELS[drop.to]}” had ${whole(drop.lost)} fewer reports than “${STAGE_LABELS[drop.from]}” in the period.`,
      note: "Stage counts come from different days and may cover different devices.",
      evidence: [
        { label: STAGE_LABELS[drop.from], value: before, unit: "devices" },
        { label: STAGE_LABELS[drop.to], value: before - drop.lost, unit: "devices" },
        { label: "Ratio of stage counts", value: drop.step_rate, unit: "share" },
      ],
      source: "exact",
      confidence: "medium",
      metric: "activation_funnel",
      affected: drop.lost,
      affected_unit: "new devices",
    });
  }

  for (const row of input.recovery ?? []) {
    if (row.not_recovered < MIN_CELL_REPORTS) continue;
    drafts.push({
      id: `failure:${row.failure_class}`,
      kind: "failure_not_recovered",
      statement: `${whole(row.not_recovered)} failed turns in “${row.label}” were not followed by a success: ${whole(row.repeat_failure)} failed again and ${whole(row.unresolved)} had no retry observed.`,
      evidence: [
        { label: "Failed again", value: row.repeat_failure, unit: "turns" },
        { label: "No retry observed", value: row.unresolved, unit: "turns" },
        { label: "Recovered", value: row.recovered, unit: "turns" },
      ],
      source: "exact",
      confidence: "high",
      metric: "recovery_after_failure",
      affected: row.not_recovered,
      affected_unit: "failed turns",
    });
  }

  const exactModels = input.models?.models.some((row) => !isSuppressed(row.stats)) ? input.models : null;
  if (exactModels) {
    const average = exactModels.all.failure.rate;
    for (const model of exactModels.models) {
      if (isSuppressed(model.stats) || average === null || model.stats.turns < STRUGGLE_MIN_MODEL_TURNS) continue;
      const turns = model.stats.turns;
      const failed = model.stats.failure.numerator;
      const excess = failed - turns * average;
      if (excess < 1 || model.stats.failure.rate === null) continue;
      const uncatalogued = isUncatalogued(model.model);
      drafts.push({
        id: `model:${model.provider}/${model.model}`,
        kind: uncatalogued ? "uncatalogued_excess_failure" : "model_excess_failure",
        note: uncatalogued ? UNCATALOGUED_NOTE : undefined,
        statement: `${subject(model.provider, model.model)} failed ${percent(model.stats.failure.rate)} of ${whole(turns)} turns; the all-model rate is ${percent(average)}. That is ${whole(excess)} failures above the average.`,
        evidence: [
          { label: "Completed turns", value: turns, unit: "turns" },
          { label: "Failed turns", value: failed, unit: "turns" },
          { label: "All-model failure rate", value: average, unit: "share" },
        ],
        source: "exact",
        confidence: "medium",
        metric: "model_performance",
        affected: round(excess),
        affected_unit: "failed turns above average",
      });
    }
  } else if (input.legacyModels) {
    let ok = 0;
    let failed = 0;
    for (const model of input.legacyModels) {
      if (isSuppressed(model.stats)) continue;
      ok += model.stats.turns_ok;
      failed += model.stats.turns_failed;
    }
    const average = ok + failed > 0 ? failed / (ok + failed) : null;
    for (const model of input.legacyModels) {
      if (isSuppressed(model.stats) || average === null || model.stats.turns < STRUGGLE_MIN_MODEL_TURNS || model.stats.failure_rate === null) continue;
      const excess = model.stats.turns_failed - model.stats.turns * average;
      if (excess < 1) continue;
      const uncatalogued = isUncatalogued(model.model);
      drafts.push({
        id: `model:${model.provider}/${model.model}`,
        kind: uncatalogued ? "uncatalogued_excess_failure" : "model_excess_failure",
        note: uncatalogued ? UNCATALOGUED_NOTE : undefined,
        statement: `${subject(model.provider, model.model)} failed an estimated ${percent(model.stats.failure_rate)} of ${whole(model.stats.turns)} reported turns; the rate across reported models is ${percent(average)}. That is about ${whole(excess)} failures above the average.`,
        evidence: [
          { label: "Reported turns (estimate)", value: model.stats.turns, unit: "turns" },
          { label: "Failed turns (estimate)", value: model.stats.turns_failed, unit: "turns" },
          { label: "Rate across reported models", value: average, unit: "share" },
        ],
        source: "legacy",
        confidence: "low",
        metric: "legacy_model_outcomes",
        affected: round(excess),
        affected_unit: "failed turns above average",
      });
    }
  }

  let toolCalls = 0;
  let toolErrors = 0;
  for (const tool of input.legacyTools ?? []) {
    if (isSuppressed(tool.stats)) continue;
    toolCalls += tool.stats.calls;
    toolErrors += tool.stats.errors;
  }
  const toolAverage = toolCalls > 0 ? toolErrors / toolCalls : null;
  for (const tool of input.legacyTools ?? []) {
    if (isSuppressed(tool.stats) || toolAverage === null || tool.stats.calls < STRUGGLE_MIN_TOOL_CALLS || tool.stats.error_rate === null) continue;
    const excess = tool.stats.errors - tool.stats.calls * toolAverage;
    if (excess < MIN_CELL_REPORTS) continue;
    drafts.push({
      id: `tool:${tool.tool}`,
      kind: "tool_excess_error",
      statement: `${tool.tool}: an estimated ${whole(tool.stats.errors)} of ${whole(tool.stats.calls)} calls were unsuccessful (${percent(tool.stats.error_rate)}); the rate across reported tools is ${percent(toolAverage)}. That is about ${whole(excess)} above the average.`,
      evidence: [
        { label: "Calls (estimate)", value: tool.stats.calls, unit: "calls" },
        { label: "Unsuccessful (estimate)", value: tool.stats.errors, unit: "calls" },
        { label: "Rate across reported tools", value: toolAverage, unit: "share" },
      ],
      source: "legacy",
      confidence: "low",
      metric: "legacy_tool_errors",
      affected: round(excess),
      affected_unit: "unsuccessful calls above average",
    });
  }

  if (input.shell && input.shell.engine_blocked_unrecovered >= MIN_CELL_REPORTS && input.shell.engine_blocked.rate !== null) {
    const shell = input.shell;
    drafts.push({
      id: "shell:engine_blocked",
      kind: "engine_blocked",
      statement: `The application showed the Engine-unavailable view ${whole(shell.engine_blocked.numerator)} times across ${whole(shell.window_ready)} windows (${percent(shell.engine_blocked.rate as number)}); ${whole(shell.engine_blocked_unrecovered)} did not recover.`,
      evidence: [
        { label: "Engine-unavailable views", value: shell.engine_blocked.numerator, unit: "views" },
        { label: "Windows ready", value: shell.window_ready, unit: "windows" },
        { label: "Recovered", value: shell.engine_blocked_recovered.numerator, unit: "views" },
      ],
      source: "exact",
      confidence: "medium",
      metric: "engine_blocked_rate",
      affected: shell.engine_blocked_unrecovered,
      affected_unit: "blocked windows",
    });
  }

  for (const reason of input.feedbackNo) {
    if (reason.count < MIN_CELL_REPORTS) continue;
    const prompt = PROMPT_LABELS[reason.prompt as keyof typeof PROMPT_LABELS] ?? reason.prompt;
    drafts.push({
      id: `feedback:${reason.prompt}:${reason.reason}`,
      kind: "feedback_no",
      statement: `“${reason.label}” was chosen ${whole(reason.count)} times as the reason for answering no to “${prompt}”.`,
      evidence: [{ label: `No, because: ${reason.label}`, value: reason.count, unit: "answers" }],
      source: "exact",
      confidence: "low",
      metric: "feedback",
      affected: reason.count,
      affected_unit: "answers",
    });
  }

  const loop = input.restartLoop;
  if (loop && loop.exits >= STRUGGLE_MIN_TOOL_CALLS && loop.mean_daily_ids >= 1) {
    const share = loop.share_of_starts === null ? "" : `, equal to ${percent(loop.share_of_starts)} of all raw starts`;
    drafts.push({
      id: "legacy:restart_loop",
      kind: "restart_loop",
      statement: `About ${whole(loop.mean_daily_ids)} rotating ids a day produced an estimated ${whole(loop.exits)} serve exits within a minute of starting in ${loop.days} day${loop.days === 1 ? "" : "s"}${share}.`,
      evidence: [
        { label: "Serve exits under a minute with an error (estimate)", value: loop.exits, unit: "exits" },
        { label: "Rotating ids a day, mean", value: round(loop.mean_daily_ids), unit: "rotating ids" },
      ],
      source: "legacy",
      confidence: "medium",
      metric: "legacy_restart_loop",
      affected: round(loop.mean_daily_ids),
      affected_unit: "rotating ids a day",
    });
  }

  return drafts
    .map((draft) => {
      const weight = STRUGGLE_WEIGHTS[draft.kind];
      const score = round(draft.affected * weight);
      return { ...draft, note: draft.note ?? null, weight, score, why: `${whole(draft.affected)} ${draft.affected_unit} × weight ${weight} = ${whole(score)}` };
    })
    .sort((a, b) => b.score - a.score || CONFIDENCE_ORDER[a.confidence] - CONFIDENCE_ORDER[b.confidence] || a.id.localeCompare(b.id))
    .map((item, index) => ({ ...item, rank: index + 1 }));
}
