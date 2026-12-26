import { MODEL_LIST_PATH, UPDATED_HEADER } from "./model-list-rules.mjs";

export const MODEL_LIST_KEY = "model-list:catalog";
const CACHE_KEY = `https://codewhale.net${MODEL_LIST_PATH}`;

interface ListMetadata {
  hash: string;
  updated: string;
}

export interface SourceMetadata {
  etag: string | null;
}

export interface ModelListStore {
  get(key: string): Promise<string | null>;
  getWithMetadata(key: string, type: "arrayBuffer"): Promise<{ value: ArrayBuffer | null; metadata: unknown }>;
  put(key: string, value: string | ArrayBuffer, options?: { metadata?: ListMetadata | SourceMetadata }): Promise<void>;
}

export function storeOf(env: object): ModelListStore | undefined {
  return (env as { CURATED_KV?: ModelListStore }).CURATED_KV;
}

function edgeCache(): Cache | undefined {
  return (globalThis as { caches?: { default?: Cache } }).caches?.default;
}

async function loadList(env: object, ctx?: { waitUntil(work: Promise<unknown>): void }): Promise<Response | null> {
  const cached = await edgeCache()?.match(CACHE_KEY).catch(() => undefined);
  if (cached) return cached;
  const stored = await storeOf(env)?.getWithMetadata(MODEL_LIST_KEY, "arrayBuffer");
  const metadata = stored?.metadata as Partial<ListMetadata> | null | undefined;
  if (!stored?.value || !metadata?.hash || !metadata.updated) return null;
  const packed = new Response(stored.value, {
    headers: {
      "Content-Type": "application/octet-stream",
      "Cache-Control": "public, max-age=300",
      "x-hash": metadata.hash,
      [UPDATED_HEADER]: metadata.updated,
    },
  });
  const saved = edgeCache()?.put(CACHE_KEY, packed.clone());
  if (saved) {
    const work = saved.catch(() => undefined);
    if (ctx) ctx.waitUntil(work);
    else await work;
  }
  return packed;
}

function acceptsGzip(request: Request): boolean {
  const cf = (request as { cf?: { clientAcceptEncoding?: string } }).cf;
  const accepted = (cf ? cf.clientAcceptEncoding : request.headers.get("accept-encoding")) ?? "";
  const encodings = accepted.toLowerCase().split(",").map((entry) => entry.trim().split(/\s*;\s*/));
  const match = encodings.find(([name]) => name === "gzip") ?? encodings.find(([name]) => name === "*");
  return !!match && !match.some((part) => /^q=0(?:\.0*)?$/.test(part));
}

export async function serveModelList(
  request: Request,
  env: object,
  ctx?: { waitUntil(work: Promise<unknown>): void },
): Promise<Response | null> {
  if (new URL(request.url).pathname !== MODEL_LIST_PATH) return null;
  if (request.method !== "GET" && request.method !== "HEAD") {
    return new Response(null, { status: 405, headers: { Allow: "GET, HEAD", "Cache-Control": "no-store" } });
  }
  const packed = await loadList(env, ctx).catch((error) => {
    console.warn(`[model-list] storage read failed: ${String(error)}`);
    return null;
  });
  if (!packed) {
    return Response.json({ error: "model list not available yet" }, { status: 503, headers: { "Cache-Control": "no-store" } });
  }

  const hash = packed.headers.get("x-hash")!;
  const gzip = ctx !== undefined && acceptsGzip(request);
  const headers = new Headers({
    "Cache-Control": "public, max-age=300",
    ETag: gzip ? `"${hash}"` : `"${hash}-plain"`,
    Vary: "Accept-Encoding",
    "X-Content-Type-Options": "nosniff",
    [UPDATED_HEADER]: packed.headers.get(UPDATED_HEADER)!,
  });
  const wanted = (request.headers.get("if-none-match") ?? "").split(",").map((tag) => tag.trim().replace(/^W\//, ""));
  const fresh = wanted.some((tag) => tag === "*" || tag === headers.get("etag"));
  if (fresh || request.method === "HEAD") await packed.body?.cancel().catch(() => undefined);
  if (fresh) return new Response(null, { status: 304, headers });

  headers.set("Content-Type", "application/json; charset=utf-8");
  if (gzip) headers.set("Content-Encoding", "gzip");
  if (request.method === "HEAD") return new Response(null, { headers });
  if (!gzip) return new Response(packed.body!.pipeThrough(new DecompressionStream("gzip")), { headers });
  return new Response(packed.body, { headers, encodeBody: "manual" } as ResponseInit);
}
