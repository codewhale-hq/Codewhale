import { dayRange } from "./days";
import type { ExactIndex } from "./exact-index";
import { cell, reportCount } from "./suppress";
import type { Cell } from "./types";

export const FEATURES = [
  "agent", "fleet", "workflow", "mcp", "skills", "code_mode", "web_search",
  "memory", "automations", "plan", "review", "hooks", "plugins",
] as const;
export type Feature = (typeof FEATURES)[number];

export const FEATURE_LABELS: Record<Feature, string> = {
  agent: "Agent (sub-agents)",
  fleet: "Fleet",
  workflow: "Workflows",
  mcp: "MCP tools",
  skills: "Skills",
  code_mode: "Code Mode",
  web_search: "Web search",
  memory: "Memory",
  automations: "Automations",
  plan: "Plan",
  review: "Review",
  hooks: "Hooks",
  plugins: "Plugins",
};

export interface FeatureCounts {
  first: number;
  repeat: number;
  returning: number;
}

export interface FeatureUse {
  first: Cell<number>;
  repeat: Cell<number>;
  returning: Cell<number>;
  device_days: number;
  repeat_share: Cell<number | null>;
  share_of_engaged_days: number | null;
}

export interface FeatureRow {
  feature: Feature;
  label: string;
  reports: Cell<number>;
  use: Cell<FeatureUse>;
}

export function featureCounts(index: ExactIndex, from: string, to: string, runClass: string, feature: string): FeatureCounts {
  const out: FeatureCounts = { first: 0, repeat: 0, returning: 0 };
  for (const row of index.between("feature", from, to)) {
    if (row.k2 !== runClass || row.k3 !== feature) continue;
    if (row.k4 === "first" || row.k4 === "repeat" || row.k4 === "returning") out[row.k4] += row.value;
  }
  return out;
}

export function featureUse(counts: FeatureCounts, engagedDeviceDays: number): Cell<FeatureUse> {
  const days = counts.first + counts.repeat + counts.returning;
  return cell(days, {
    first: reportCount(counts.first),
    repeat: reportCount(counts.repeat),
    returning: reportCount(counts.returning),
    device_days: days,
    repeat_share: cell(counts.repeat, days > 0 ? counts.repeat / days : null),
    share_of_engaged_days: engagedDeviceDays > 0 ? days / engagedDeviceDays : null,
  });
}

export function featureAdoption(index: ExactIndex, from: string, to: string, engagedDeviceDays: number, runClass = "interactive"): FeatureRow[] {
  return FEATURES.map((feature) => {
    const counts = featureCounts(index, from, to, runClass, feature);
    return {
      feature,
      label: FEATURE_LABELS[feature],
      reports: reportCount(counts.first + counts.repeat + counts.returning),
      use: featureUse(counts, engagedDeviceDays),
    };
  });
}

export function featureDaily(index: ExactIndex, from: string, to: string, feature: string, runClass = "interactive"): { day: string; first: number; repeat: number; returning: number }[] {
  return dayRange(from, to).map((day) => ({ day, ...featureCounts(index, day, day, runClass, feature) }));
}
