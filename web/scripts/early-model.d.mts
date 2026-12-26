import type { EarlyModel, ModelList } from "../lib/model-list-rules.mjs";
export function resolveProvider(name: string, list: ModelList, shipped: Map<string, string>): string;
export function earlyModelFrom(
  list: ModelList,
  shipped: Map<string, string>,
  target: string,
  options: Record<string, string | boolean | undefined>,
  now: number,
): EarlyModel;
export function lostModels(before: ModelList, after: ModelList, shipped: Map<string, string>): string[];
export function run(argv: string[], options?: { now?: number; print?: (line: string) => void }): Promise<number>;
