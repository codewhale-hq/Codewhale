import { fetchWithoutRedirects, OUTBOUND_MAX_BYTES, readBoundedBody } from "./bounded-body";

const FALLBACK_BASE = "https://api.deepseek.com";
const FALLBACK_MODEL = "deepseek-flash";

export interface ChatMessage {
  role: "system" | "user" | "assistant";
  content: string;
}

interface ChatResponse {
  choices: { message: { content: string } }[];
  usage?: { prompt_tokens?: number; completion_tokens?: number };
}

export interface DeepSeekEnv {
  baseUrl?: string;
  model?: string;
}

export async function chat(
  messages: ChatMessage[],
  apiKey: string,
  jsonMode = false,
  dsEnv?: DeepSeekEnv
): Promise<string> {
  const data = await requestChat(messages, apiKey, jsonMode, dsEnv, { temperature: 0.4, maxTokens: 4096 });
  return data.choices[0]?.message?.content ?? "";
}

const PATH_SEGMENT_RE = /^[A-Za-z0-9._-]+$/;

export function validateDeepSeekBaseUrl(raw: string): string {
  if (!raw || /[\s\\\x00-\x1f\x7f?#%;]/.test(raw) || !/^https:\/\/[^/?#@\\]+(\/[^?#\\]*)?$/.test(raw)) {
    throw new Error("invalid DEEPSEEK_BASE_URL");
  }
  let parsed: URL;
  try {
    parsed = new URL(raw);
  } catch {
    throw new Error("invalid DEEPSEEK_BASE_URL");
  }
  const host = parsed.hostname.toLowerCase();
  if (
    parsed.protocol !== "https:" ||
    parsed.port !== "" ||
    parsed.username !== "" ||
    parsed.password !== "" ||
    parsed.search !== "" ||
    parsed.hash !== "" ||
    !host ||
    host.startsWith("[") ||
    host.includes(":") ||
    host.startsWith(".") ||
    host.endsWith(".") ||
    host.includes("..") ||
    !host.includes(".") ||
    /^\d+\.\d+\.\d+\.\d+$/.test(host) ||
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host.endsWith(".local") ||
    host.endsWith(".internal")
  ) {
    throw new Error("invalid DEEPSEEK_BASE_URL");
  }
  const rawPathStart = raw.indexOf("/", "https://".length);
  const rawPath = rawPathStart === -1 ? "" : raw.slice(rawPathStart).replace(/\/+$/, "");
  if (rawPath !== "") {
    const segments = rawPath.slice(1).split("/");
    for (const segment of segments) {
      if (segment === "." || segment === ".." || !PATH_SEGMENT_RE.test(segment)) {
        throw new Error("invalid DEEPSEEK_BASE_URL");
      }
    }
  }
  const pathname = parsed.pathname.replace(/\/+$/, "");
  if (pathname !== rawPath) {
    throw new Error("invalid DEEPSEEK_BASE_URL");
  }
  return `${parsed.origin}${pathname}`;
}

export async function requestChat(
  messages: ChatMessage[],
  apiKey: string,
  jsonMode: boolean,
  dsEnv: DeepSeekEnv | undefined,
  options: { temperature: number; maxTokens: number },
): Promise<ChatResponse> {
  const base = validateDeepSeekBaseUrl(dsEnv?.baseUrl ?? process.env.DEEPSEEK_BASE_URL ?? FALLBACK_BASE);
  const model = dsEnv?.model ?? process.env.DEEPSEEK_MODEL ?? FALLBACK_MODEL;
  const res = await fetchWithoutRedirects(`${base}/v1/chat/completions`, {
    method: "POST",
    signal: AbortSignal.timeout(180_000),
    headers: {
      "Content-Type": "application/json",
      Authorization: `Bearer ${apiKey}`,
    },
    body: JSON.stringify({
      model,
      messages,
      temperature: options.temperature,
      max_tokens: options.maxTokens,
      reasoning_effort: "high",
      ...(jsonMode ? { response_format: { type: "json_object" } } : {}),
    }),
  });
  let bytes: Uint8Array;
  try {
    bytes = await readBoundedBody(res, res.ok ? OUTBOUND_MAX_BYTES : 4096);
  } catch (cause) {
    throw new Error(`DeepSeek ${res.status}: ${cause instanceof Error ? cause.message : "body read failed"}`, { cause });
  }
  const text = new TextDecoder().decode(bytes);
  if (!res.ok) throw new Error(`DeepSeek ${res.status}: ${text}`);
  return JSON.parse(text) as ChatResponse;
}
