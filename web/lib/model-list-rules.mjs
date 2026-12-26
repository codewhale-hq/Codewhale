export const MODEL_LIST_PATH = "/api/models/catalog.json";
export const MODEL_LIST_UPSTREAM = "https://models.dev/catalog.json";
export const UPDATED_HEADER = "x-codewhale-models-updated";
export const REFRESH_EVERY_MS = 4 * 60 * 60 * 1000;
export const LARGE_CHANGE_MS = 24 * 60 * 60 * 1000;
export const MAX_DROP = 0.1;
export const MAX_PROVIDER_DROP = 0.75;
export const LIST_MINIMUM = { providers: 200, rows: 5000, models: 400 };

const EARLY_ROW_FIELDS = new Set([
  "id", "name", "description", "family", "knowledge", "release_date", "last_updated", "attachment", "reasoning",
  "reasoning_options", "interleaved", "tool_call", "structured_output", "temperature", "open_weights",
  "modalities", "limit", "cost",
]);
const ROW_FIELDS = new Set([
  ...EARLY_ROW_FIELDS, "type", "status", "canonical_model_id", "base_model", "license", "provider",
]);
const RATES = ["input", "output", "cache_read", "cache_write", "reasoning", "input_audio", "output_audio"];
const TEXT_FIELDS = ["name", "family", "description", "type", "knowledge", "release_date", "last_updated"];
const FLAG_FIELDS = ["attachment", "reasoning", "tool_call", "structured_output", "temperature", "open_weights"];

const absent = (value) => value === undefined || value === null;
const isObject = (value) => typeof value === "object" && value !== null && !Array.isArray(value);
const isText = (value) => typeof value === "string";
const isTexts = (value) => Array.isArray(value) && value.every(isText);
const isCount = (value) => Number.isSafeInteger(value) && value >= 0;
const isDate = (value) => isText(value) && /^\d{4}-\d{2}-\d{2}$/.test(value) &&
  Number.isFinite(Date.parse(value)) && new Date(value).toISOString().startsWith(value);
const isTime = (value) => isText(value) && /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$/.test(value) &&
  Number.isFinite(Date.parse(value));
export const isLabel = (value) => isText(value) && value.length > 0 && value.length <= 200 && value.trim() === value &&
  !/[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u202a-\u202e\u2066-\u2069]/u.test(value);
const optional = (row, fields, test) => fields.find((field) => !absent(row[field]) && !test(row[field]));

function costProblem(cost) {
  if (absent(cost)) return null;
  if (!isObject(cost)) return "cost is not an object";
  const bad = optional(cost, RATES, (rate) => Number.isFinite(rate) && rate >= 0);
  if (bad) return `cost.${bad} is not a valid price`;
  if (!absent(cost.tiers) && !Array.isArray(cost.tiers)) return "cost.tiers is not a list";
  const seen = new Set();
  for (const tier of cost.tiers ?? []) {
    if (!isObject(tier) || !isObject(tier.tier) || !isCount(tier.tier.size) ||
        !(tier.tier.type === undefined || isText(tier.tier.type))) return "cost.tiers has a malformed tier";
    const key = `${tier.tier.type ?? "context"}:${tier.tier.size}`;
    if (seen.has(key)) return "cost.tiers repeats a tier";
    seen.add(key);
    const problem = costProblem(tier);
    if (problem) return problem;
    if (key === "context:200000" && isObject(cost.context_over_200k) &&
        RATES.some((rate) => (tier[rate] ?? null) !== (cost.context_over_200k[rate] ?? null))) {
      return "cost.tiers and cost.context_over_200k disagree";
    }
  }
  return costProblem(cost.context_over_200k);
}

export function rowProblem(row) {
  if (!isObject(row)) return "row is not an object";
  if (!isLabel(row.id)) return "id is missing or malformed";
  const text = optional(row, [...TEXT_FIELDS, "base_model", "canonical_model_id", "status", "license"], isText);
  if (text) return `${text} is not text`;
  const flag = optional(row, FLAG_FIELDS, (value) => typeof value === "boolean");
  if (flag) return `${flag} is not true or false`;
  const list = optional(row, ["reasoning_options", "links", "weights", "benchmarks"], Array.isArray);
  if (list) return `${list} is not a list`;
  if (!absent(row.canonical_model_id) && !absent(row.base_model) && row.canonical_model_id.trim() !== row.base_model.trim()) {
    return "canonical_model_id and base_model disagree";
  }
  if (!absent(row.limit) && (!isObject(row.limit) || optional(row.limit, ["context", "input", "output"], isCount))) {
    return "limit is malformed";
  }
  if (!absent(row.modalities) && (!isObject(row.modalities) ||
      ["input", "output"].some((side) => row.modalities[side] !== undefined && !isTexts(row.modalities[side])))) {
    return "modalities is malformed";
  }
  const { interleaved, provider } = row;
  if (!absent(interleaved) && typeof interleaved !== "boolean" &&
      !(isObject(interleaved) && (absent(interleaved.field) || isText(interleaved.field)))) {
    return "interleaved is malformed";
  }
  if (!absent(provider) && (!isObject(provider) || optional(provider, ["npm"], isLabel) || optional(provider, ["api", "shape"], isText) ||
      optional(provider, ["body", "headers"], isObject) || !Object.values(provider.headers ?? {}).every(isText))) {
    return "provider is malformed";
  }
  return costProblem(row.cost);
}

function providerProblem(provider) {
  if (!isObject(provider)) return "provider is not an object";
  if (!isLabel(provider.id)) return "id is missing or malformed";
  const text = optional(provider, ["name"], isText) || optional(provider, ["npm"], isLabel);
  if (text) return `${text} is not text`;
  return isObject(provider.models) ? null : "models is missing";
}

function keepFields(object, fields) {
  if (!isObject(object)) return;
  for (const key of Object.keys(object)) if (!fields.includes(key)) delete object[key];
}

function keepCostFields(cost) {
  if (!cost) return;
  keepFields(cost, [...RATES, "tiers", "tier", "context_over_200k"]);
  keepFields(cost.tier, ["type", "size"]);
  for (const tier of cost.tiers ?? []) keepCostFields(tier);
  keepCostFields(cost.context_over_200k);
}

function keepModelFields(row) {
  for (const field of Object.keys(row)) if (!ROW_FIELDS.has(field)) delete row[field];
  keepFields(row.limit, ["context", "input", "output"]);
  keepFields(row.modalities, ["input", "output"]);
  keepFields(row.interleaved, ["field"]);
  keepCostFields(row.cost);
  if (row.reasoning_options) {
    row.reasoning_options = row.reasoning_options.filter((item) => isObject(item) && isText(item.type) &&
      !optional(item, ["min", "max"], isCount) && (absent(item.values) || isTexts(item.values)));
    for (const item of row.reasoning_options) keepFields(item, ["type", "values", "min", "max"]);
  }
  if (row.provider?.npm) row.provider = { npm: row.provider.npm };
  else delete row.provider;
}

export function readModelList(document) {
  if (!isObject(document) || !isObject(document.models) || !isObject(document.providers)) {
    throw new Error("not a model list: models or providers is missing");
  }
  const { models, providers } = document;
  const dropped = [];
  for (const [id, row] of Object.entries(models)) {
    const problem = rowProblem(row) || (id !== row.id && "id and key disagree");
    if (problem) { delete models[id]; dropped.push(`${id}: ${problem}`); }
    else keepModelFields(row);
  }
  for (const [providerId, provider] of Object.entries(providers)) {
    const problem = providerProblem(provider) || (provider.id !== providerId && "id and key disagree");
    if (problem) { delete providers[providerId]; dropped.push(`${providerId}: ${problem}`); continue; }
    for (const [id, row] of Object.entries(provider.models)) {
      const bad = rowProblem(row) || (id !== row.id && "id and key disagree");
      if (bad) { delete provider.models[id]; dropped.push(`${providerId}/${id}: ${bad}`); continue; }
      keepModelFields(row);
    }
    const { id, name, npm } = provider;
    providers[providerId] = { id, name, npm, models: provider.models };
  }
  return { list: { models, providers }, dropped };
}

export function servedModelList({ models, providers }) {
  return { models, providers: Object.fromEntries(Object.entries(providers).map(([key, { id, name, npm, models: rows }]) => [key, {
    id, name, models: npm ? Object.fromEntries(Object.entries(rows).map(([rowKey, row]) =>
      [rowKey, row.provider ? row : { ...row, provider: { npm } }])) : rows,
  }])) };
}

export function shippedProviderNames(descriptors) {
  return new Map([...descriptors.providers, ...descriptors.descriptors].filter((row) => !row.retired && row.id !== "custom")
    .flatMap((row) => [row.id, ...(row.aliases ?? [])].map((name) => [name.toLowerCase(), row.id])));
}

export function countModelList(list, shippedNames) {
  const shipped = {};
  let rows = 0;
  for (const [id, provider] of Object.entries(list.providers)) {
    const count = Object.keys(provider.models).length;
    rows += count;
    if (count && shippedNames.has(id.toLowerCase())) shipped[id] = count;
  }
  return { providers: Object.keys(list.providers).length, rows, models: Object.keys(list.models).length, shipped };
}

export function sizeProblem(counts) {
  const key = Object.keys(LIST_MINIMUM).find((name) => !(counts[name] >= LIST_MINIMUM[name]));
  return key ? `only ${counts[key]} ${key}, and a real list has at least ${LIST_MINIMUM[key]}` : null;
}

export function dropProblem(next, previous) {
  for (const key of ["providers", "rows", "models"]) {
    if (previous && next[key] < previous[key] * (1 - MAX_DROP)) return `${key} fell to ${next[key]} (was ${previous[key]})`;
  }
  for (const [id, before] of Object.entries(previous?.shipped ?? {})) {
    const now = next.shipped[id] ?? 0;
    if (!now) return `${id}, a provider the app ships, has no models left (was ${before})`;
    if (before >= 10 && now < before * (1 - MAX_PROVIDER_DROP)) return `${id} fell to ${now} models (was ${before})`;
  }
  return null;
}

export function earlyModelProblems(file) {
  if (!isObject(file) || !Array.isArray(file.models)) return ["the file needs a models list"];
  const problems = [];
  const unknown = Object.keys(file).filter((key) => !["refresh_requested", "accept_large_change_until", "models"].includes(key));
  if (unknown.length) problems.push(`unknown setting ${unknown.join(", ")}`);
  if (!absent(file.accept_large_change_until) && !isTime(file.accept_large_change_until)) {
    problems.push("accept_large_change_until is not a UTC time (2026-12-22T00:00:00Z)");
  }
  if (!absent(file.refresh_requested) && !(isText(file.refresh_requested) && Number.isFinite(Date.parse(file.refresh_requested)))) {
    problems.push("refresh_requested is not a time");
  }
  const seen = new Set();
  file.models.forEach((entry, index) => {
    const row = entry?.row;
    const label = isObject(row) && isText(row.id) ? `${entry.provider}/${row.id}` : `model ${index + 1}`;
    const say = (problem) => problems.push(`${label}: ${problem}`);
    if (!isObject(entry) || !isObject(row)) return say("needs provider, added, source and row");
    const extra = Object.keys(entry).filter((key) => !["provider", "added", "source", "row"].includes(key));
    if (extra.length) say(`unknown setting ${extra.join(", ")}`);
    if (!isText(entry.provider) || !/^[a-z0-9][a-z0-9._-]{0,63}$/i.test(entry.provider)) return say("provider is not a provider id");
    if (!isDate(entry.added)) say("added is not a date");
    if (!isText(entry.source) || !/^https:\/\/[^\s]+$/.test(entry.source)) say("source is not an https link");
    const refused = Object.keys(row).filter((key) => !EARLY_ROW_FIELDS.has(key));
    if (refused.length) say(`${refused.join(", ")} cannot be set by hand`);
    const problem = rowProblem(row);
    if (problem) return say(problem);
    const clean = structuredClone(row);
    keepModelFields(clean);
    if (JSON.stringify(clean) !== JSON.stringify(row)) say("unsupported model fields");
    if (!/^[A-Za-z0-9][A-Za-z0-9._:/@+-]{0,199}$/.test(row.id)) say("id has unexpected characters");
    if (!isLabel(row.name)) say("name is missing or malformed");
    if (!isDate(row.release_date)) say("release_date is not a date");
    if (!row.limit?.context) say("limit.context is missing");
    if (![row.modalities?.input, row.modalities?.output].every((side) => side?.includes("text"))) say("must read and write text");
    const key = earlyKey(entry);
    if (seen.has(key)) say("is listed twice");
    seen.add(key);
  });
  return problems;
}

export const earlyKey = (entry) => `${entry.provider.toLowerCase()}/${entry.row.id}`;

export function acceptsLargeChange(file, now, used = null) {
  const until = file?.accept_large_change_until;
  if (absent(until) || until === used) return false;
  const left = Date.parse(until) - now;
  return left > 0 && left <= LARGE_CHANGE_MS;
}

export function addEarlyModels(list, file, shipped, previouslyListed = []) {
  const known = new Set(previouslyListed);
  const applied = [], listed = [], unknownProvider = [];
  for (const entry of file?.models ?? []) {
    const key = earlyKey(entry);
    const provider = shipped.has(entry.provider.toLowerCase()) && Object.hasOwn(list.providers, entry.provider)
      ? list.providers[entry.provider] : null;
    if (known.has(key) || (provider && Object.hasOwn(provider.models, entry.row.id))) {
      listed.push(key);
    } else if (!provider) {
      unknownProvider.push(key);
    } else {
      provider.models[entry.row.id] = structuredClone(entry.row);
      applied.push([entry.provider, entry.row.id]);
    }
  }
  return { applied, listed, unknownProvider };
}
