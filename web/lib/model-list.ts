import { MODEL_LIST_KEY, storeOf, type ModelListStore, type SourceMetadata } from "./model-list-response";
import providerDescriptors from "../../crates/config/assets/provider_descriptors.json";
import { buildDirectory, DIRECTORY_BYTES, DIRECTORY_KEY, readDirectory } from "./model-directory";
import {
  MODEL_LIST_UPSTREAM,
  REFRESH_EVERY_MS,
  acceptsLargeChange,
  addEarlyModels,
  countModelList,
  dropProblem,
  earlyModelProblems,
  readModelList,
  servedModelList,
  shippedProviderNames,
  sizeProblem,
  type EarlyModelFile,
  type ModelList,
  type ModelListCounts,
} from "./model-list-rules.mjs";

export const MODEL_LIST_CRON = "*/15 * * * *";
export const MODEL_LIST_SOURCE_KEY = "model-list:upstream";
export const MODEL_LIST_STATE_KEY = "model-list:state";
export const EARLY_MODELS_URL =
  "https://raw.githubusercontent.com/codewhale-hq/Codewhale/main/web/data/early-models.json";
export const MAX_LIST_BYTES = 24 * 1024 * 1024;
const MAX_EARLY_BYTES = 256 * 1024;
const shipped = shippedProviderNames(providerDescriptors);
const labels = new Map([...providerDescriptors.providers, ...providerDescriptors.descriptors]
  .map((row) => [row.id, ("web" in row && row.web?.label) || row.label]));

interface ModelListState {
  refreshedAt: string;
  upstreamEtag: string | null;
  counts: ModelListCounts;
  early: { etag: string | null; file: EarlyModelFile } | null;
  listed: string[];
  usedLargeChange?: string | null;
}

async function readText(body: ReadableStream<Uint8Array> | null, maxBytes: number): Promise<string> {
  const reader = body?.getReader();
  const decoder = new TextDecoder("utf-8", { fatal: true });
  let text = "", total = 0;
  while (reader) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > maxBytes) {
      await reader.cancel().catch(() => undefined);
      throw new Error(`larger than ${maxBytes} bytes`);
    }
    text += decoder.decode(value, { stream: true });
  }
  return text + decoder.decode();
}

async function fetchChanged(url: string, etag: string | null, maxBytes: number, timeoutMs: number) {
  const response = await fetch(url, {
    headers: { "User-Agent": "codewhale-web-models", ...(etag ? { "If-None-Match": etag } : {}) },
    redirect: "manual",
    signal: AbortSignal.timeout(timeoutMs),
  });
  if (etag && response.status === 304) return null;
  if (!response.ok) {
    await response.body?.cancel().catch(() => undefined);
    throw new Error(`HTTP ${response.status}`);
  }
  return { text: await readText(response.body, maxBytes), etag: response.headers.get("etag") };
}

function* listParts({ models, providers }: ModelList) {
  yield `{"models":${JSON.stringify(models)},"providers":{`;
  let separator = "";
  for (const [id, provider] of Object.entries(providers)) {
    yield `${separator}${JSON.stringify(id)}:${JSON.stringify(provider)}`;
    separator = ",";
  }
  yield "}}";
}

export async function packModelList(list: ModelList): Promise<{ bytes: ArrayBuffer; hash: string }> {
  const parts = listParts(list);
  const encoder = new TextEncoder();
  let total = 0;
  const source = new ReadableStream<BufferSource>({
    pull(controller) {
      const { done, value } = parts.next();
      if (done) return controller.close();
      const chunk = encoder.encode(value);
      total += chunk.byteLength;
      if (total > 32 * 1024 * 1024) throw new Error("catalog exceeds the app's 32 MiB limit");
      controller.enqueue(chunk);
    },
  });
  const bytes = await new Response(source.pipeThrough(new CompressionStream("gzip"))).arrayBuffer();
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return { bytes, hash: Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("") };
}

function gunzip(bytes: ArrayBuffer): ReadableStream<Uint8Array> {
  return new Response(bytes).body!.pipeThrough(new DecompressionStream("gzip"));
}

async function readSource(kv: ModelListStore, state: ModelListState): Promise<ModelList> {
  const { value, metadata } = await kv.getWithMetadata(MODEL_LIST_SOURCE_KEY, "arrayBuffer");
  if (!value) throw new Error("it is missing");
  if ((metadata as SourceMetadata | null)?.etag !== state.upstreamEtag) throw new Error("it is another version");
  const { list, dropped } = readModelList(JSON.parse(await readText(gunzip(value), MAX_LIST_BYTES)));
  const counts = countModelList(list, shipped);
  if (dropped.length || sizeProblem(counts) || dropProblem(counts, state.counts)) throw new Error("stored list is incomplete");
  return list;
}

async function readState(kv: ModelListStore): Promise<ModelListState | null> {
  const raw = await kv.get(MODEL_LIST_STATE_KEY);
  if (!raw) return null;
  try {
    const state = JSON.parse(raw) as ModelListState;
    return Number.isFinite(Date.parse(state.refreshedAt)) && state.counts?.shipped && !sizeProblem(state.counts) &&
      Array.isArray(state.listed) && (!state.early || !earlyModelProblems(state.early.file).length)
      ? state : null;
  } catch {
    return null;
  }
}

const reasonOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

export async function refreshModelList(env: object, now: number): Promise<"unchanged" | "published"> {
  const kv = storeOf(env);
  if (!kv) throw new Error("[model-list] CURATED_KV not bound");
  const problems: string[] = [];
  const finish = <T>(result: T): T => {
    if (problems.length) throw new Error(`[model-list] ${problems.join("; ")}`);
    return result;
  };

  const state = await readState(kv);
  let early = state?.early ?? null;
  try {
    const fetched = await fetchChanged(EARLY_MODELS_URL, early?.etag ?? null, MAX_EARLY_BYTES, 15_000);
    if (fetched) {
      const file = JSON.parse(fetched.text) as EarlyModelFile;
      const invalid = earlyModelProblems(file);
      if (invalid.length) throw new Error(invalid.join(", "));
      early = { etag: fetched.etag, file };
    }
  } catch (error) {
    problems.push(`early-models.json not used: ${reasonOf(error)}`);
  }

  const earlyChanged = JSON.stringify(early?.file) !== JSON.stringify(state?.early?.file);
  const requested = Date.parse(early?.file.refresh_requested ?? "");
  const refreshed = Date.parse(state?.refreshedAt ?? "");
  const due = !state || now - refreshed >= REFRESH_EVERY_MS || (requested <= now && requested > refreshed);
  if (state && !due && !earlyChanged) {
    if (early?.etag !== state.early?.etag) await kv.put(MODEL_LIST_STATE_KEY, JSON.stringify({ ...state, early }));
    return finish("unchanged");
  }

  let list: ModelList | null = null;
  let source = state && { refreshedAt: state.refreshedAt, upstreamEtag: state.upstreamEtag, counts: state.counts };
  let usedLargeChange = state?.usedLargeChange ?? null;
  try {
    const refreshedAt = new Date(now).toISOString();
    let fetched = await fetchChanged(MODEL_LIST_UPSTREAM, state?.upstreamEtag ?? null, MAX_LIST_BYTES, 60_000);
    if (!fetched) {
      try {
        list = await readSource(kv, state!);
        source = { ...source!, refreshedAt };
      } catch (error) {
        console.warn(`[model-list] stored Models.dev copy not used, fetching it again: ${reasonOf(error)}`);
        fetched = await fetchChanged(MODEL_LIST_UPSTREAM, null, MAX_LIST_BYTES, 60_000);
      }
    }
    if (fetched) {
      const read = readModelList(JSON.parse(fetched.text));
      const counts = countModelList(read.list, shipped);
      const tooSmall = sizeProblem(counts);
      if (tooSmall) throw new Error(tooSmall);
      const problem = dropProblem(counts, state?.counts ?? null);
      const accepted = problem && acceptsLargeChange(early?.file ?? null, now, usedLargeChange);
      if (problem && !accepted) throw new Error(problem);
      if (read.dropped.length) {
        console.warn(`[model-list] left out ${read.dropped.length} unreadable entries: ${read.dropped.slice(0, 5).join(", ")}`);
      }
      const { bytes } = await packModelList(read.list);
      await kv.put(MODEL_LIST_SOURCE_KEY, bytes, { metadata: { etag: fetched.etag } });
      list = read.list;
      source = { refreshedAt, upstreamEtag: fetched.etag, counts };
      if (accepted) {
        console.warn(`[model-list] accepted a large change: ${problem}`);
        usedLargeChange = early!.file.accept_large_change_until;
      }
    }
  } catch (error) {
    problems.push(`Models.dev not used: ${reasonOf(error)}`);
    if (!earlyChanged) return finish("unchanged");
  }
  if (!source) return finish("unchanged");
  if (!list) {
    try {
      list = await readSource(kv, state!);
    } catch (error) {
      problems.push(`stored Models.dev copy not used: ${reasonOf(error)}`);
      return finish("unchanged");
    }
  }

  const { applied, listed, unknownProvider } = addEarlyModels(list, early?.file ?? null, shipped, state?.listed);
  if (unknownProvider.length) problems.push(`early models on an unknown provider: ${unknownProvider.join(", ")}`);
  const directory = readDirectory(buildDirectory(list, source.refreshedAt, shipped, labels));
  const index = JSON.stringify(directory);
  if (!directory || new TextEncoder().encode(index).length > DIRECTORY_BYTES) throw new Error("[model-list] invalid directory");
  const { bytes, hash } = await packModelList(servedModelList(list));
  await kv.put(MODEL_LIST_KEY, bytes, { metadata: { hash, updated: source.refreshedAt } });
  await kv.put(DIRECTORY_KEY, index);
  await kv.put(MODEL_LIST_STATE_KEY, JSON.stringify({ ...source, early, listed, usedLargeChange } satisfies ModelListState));
  console.log(`[model-list] published ${source.counts.rows} models, ${applied.length} added early, refreshed ${source.refreshedAt}`);
  return finish("published");
}
