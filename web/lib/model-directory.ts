import { isLabel, type ModelList } from "./model-list-rules.mjs";

export const DIRECTORY_KEY = "model-list:directory";
export const DIRECTORY_BYTES = 2 * 1024 * 1024;

export interface DirectoryRoute {
  provider: string;
  id: string;
  name?: string;
  context: number | null;
  output: number | null;
}

export interface DirectoryModel {
  key: string;
  name: string;
  date: string | null;
  routes: DirectoryRoute[];
}

export interface ModelDirectory {
  updated: string;
  providers: { id: string; label: string }[];
  models: DirectoryModel[];
}

function validDate(value: unknown): value is string {
  return typeof value === "string" && /^\d{4}-\d{2}-\d{2}$/.test(value) &&
    Number.isFinite(Date.parse(value)) && new Date(value).toISOString().startsWith(value);
}

function limit(value: unknown): number | null {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0 ? value : null;
}

function sharedModelIds(list: ModelList, shipped: Map<string, string>) {
  const ids = new Map<string, string | null>();
  for (const [provider, { models }] of Object.entries(list.providers)) {
    if (!shipped.has(provider.toLowerCase())) continue;
    for (const row of Object.values(models)) {
      const base = row.canonical_model_id ?? row.base_model;
      if (!row.id.includes("/") || !isLabel(base)) continue;
      ids.set(row.id, ids.has(row.id) && ids.get(row.id) !== base ? null : base);
    }
  }
  return ids;
}

export function buildDirectory(
  list: ModelList,
  updated: string,
  shipped: Map<string, string>,
  labels: Map<string, string>,
): ModelDirectory {
  const models = new Map<string, DirectoryModel>();
  const providers: ModelDirectory["providers"] = [];
  const shared = sharedModelIds(list, shipped);
  for (const [id, provider] of Object.entries(list.providers)) {
    const target = shipped.get(id.toLowerCase());
    const label = target && labels.get(target);
    if (!label) continue;
    let included = false;
    for (const row of Object.values(provider.models)) {
      const modalities = row.modalities as { input?: string[]; output?: string[] } | undefined;
      if ([modalities?.input, modalities?.output].some((side) => side?.length && !side.some((m) => m.toLowerCase() === "text"))) continue;
      if (String(row.status).trim().toLowerCase() === "deprecated") continue;
      const canonical = row.canonical_model_id ?? row.base_model ?? shared.get(row.id);
      const base = isLabel(canonical) ? list.models[canonical] : undefined;
      const key = isLabel(canonical) ? canonical.toLowerCase() : row.id.includes("/") ? row.id.toLowerCase() : `${id}/${row.id}`;
      const name = isLabel(base?.name) ? base.name : isLabel(row.name) ? row.name : row.id;
      const date = validDate(base?.release_date) ? base.release_date : validDate(row.release_date) ? row.release_date : null;
      const model = models.get(key) ?? { key, name, date, routes: [] as DirectoryRoute[] };
      const limits = row.limit as { context?: number; output?: number } | undefined;
      model.routes.push({
        provider: id, id: row.id,
        ...(isLabel(row.name) && model.name !== row.name ? { name: row.name } : {}),
        context: limit(limits?.context), output: limit(limits?.output),
      });
      if (date && (!model.date || date < model.date)) model.date = date;
      models.set(key, model);
      included = true;
    }
    if (included) providers.push({ id, label });
  }
  const duplicates = new Set(providers.filter((p, i) => providers.findIndex((v) => v.label === p.label) !== i).map((p) => p.label));
  for (const p of providers) if (duplicates.has(p.label)) p.label = `${p.label} (${p.id})`;
  providers.sort((a, b) => a.label.localeCompare(b.label, "en"));
  const rank = new Map(providers.map((p, index) => [p.id, index]));
  for (const model of models.values()) model.routes.sort((a, b) => rank.get(a.provider)! - rank.get(b.provider)!);
  return {
    updated, providers,
    models: [...models.values()].sort((a, b) => (b.date ?? "").localeCompare(a.date ?? "") || a.name.localeCompare(b.name, "en")),
  };
}

export function readDirectory(value: unknown): ModelDirectory | null {
  const directory = value as ModelDirectory | null;
  if (!directory || typeof directory.updated !== "string" || !Number.isFinite(Date.parse(directory.updated)) ||
      !Array.isArray(directory.providers) || !Array.isArray(directory.models) || !directory.models.length) return null;
  const providers = new Set<string>();
  for (const p of directory.providers) {
    if (!isLabel(p?.id) || !isLabel(p.label) || providers.has(p.id)) return null;
    providers.add(p.id);
  }
  const seen = new Set<string>();
  for (const model of directory.models) {
    if (!isLabel(model?.key) || seen.has(model.key) || !isLabel(model.name) || !(model.date === null || validDate(model.date)) ||
        !Array.isArray(model.routes) || !model.routes.length) return null;
    seen.add(model.key);
    for (const route of model.routes) {
      if (!providers.has(route?.provider) || !isLabel(route.id) || (route.name !== undefined && !isLabel(route.name)) ||
          limit(route.context) !== route.context || limit(route.output) !== route.output) return null;
    }
  }
  return directory;
}

const normalize = (text: string) => text.toLowerCase().replace(/[\s._:/-]+/g, "");

export function filterDirectory(directory: ModelDirectory, query: string, provider: string): DirectoryModel[] {
  const terms = query.trim().split(/\s+/).map(normalize).filter(Boolean);
  if (!provider && !terms.length) return directory.models;
  const labels = new Map(directory.providers.map((p) => [p.id, p.label]));
  return directory.models.flatMap((model) => {
    const routes = model.routes.filter((route) => {
      if (provider && route.provider !== provider) return false;
      const text = normalize([model.name, model.key, route.name, route.id, route.provider, labels.get(route.provider)].join(" | "));
      return terms.every((term) => text.includes(term));
    });
    if (!routes.length) return [];
    const name = routes.length === 1 ? routes[0].name ?? model.name : model.name;
    return [{ ...model, name, routes }];
  });
}
