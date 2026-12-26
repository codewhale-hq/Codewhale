export type ModelRow = Record<string, unknown> & { id: string };
export interface ModelList {
  models: Record<string, ModelRow>;
  providers: Record<string, Record<string, unknown> & { id: string; models: Record<string, ModelRow> }>;
}
export interface ModelListCounts {
  providers: number;
  rows: number;
  models: number;
  shipped: Record<string, number>;
}
export interface EarlyModel {
  provider: string;
  added: string;
  source: string;
  row: ModelRow;
}
export interface EarlyModelFile {
  refresh_requested: string | null;
  accept_large_change_until: string | null;
  models: EarlyModel[];
}
export const MAX_DROP: number;
export const MAX_PROVIDER_DROP: number;
export const MODEL_LIST_PATH: string;
export const MODEL_LIST_UPSTREAM: string;
export const UPDATED_HEADER: string;
export const REFRESH_EVERY_MS: number;
export const LARGE_CHANGE_MS: number;
export const LIST_MINIMUM: { providers: number; rows: number; models: number };
export function rowProblem(row: unknown): string | null;
export function isLabel(value: unknown): value is string;
export function readModelList(document: unknown): { list: ModelList; dropped: string[] };
export function servedModelList(list: ModelList): ModelList;
interface ShippedProvider {
  id: string;
  aliases?: string[];
  retired?: boolean;
}
export function shippedProviderNames(descriptors: {
  providers: ShippedProvider[];
  descriptors: ShippedProvider[];
}): Map<string, string>;
export function countModelList(list: ModelList, shippedNames: Map<string, string>): ModelListCounts;
export function sizeProblem(counts: ModelListCounts): string | null;
export function dropProblem(next: ModelListCounts, previous: ModelListCounts | null): string | null;
export function earlyModelProblems(file: unknown): string[];
export function earlyKey(entry: EarlyModel): string;
export function acceptsLargeChange(file: EarlyModelFile | null, now: number, used?: string | null): boolean;
export function addEarlyModels(
  list: ModelList,
  file: EarlyModelFile | null,
  shipped: Map<string, string>,
  previouslyListed?: string[],
): { applied: [string, string][]; listed: string[]; unknownProvider: string[] };
