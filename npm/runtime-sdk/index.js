const DEFAULT_BASE_URL = "http://127.0.0.1:7878";
const MAX_ERROR_BODY_CHARS = 4096;

export class RuntimeApiError extends Error {
  constructor(message, options = {}) {
    super(message);
    this.name = "RuntimeApiError";
    this.status = options.status;
    this.method = options.method;
    this.path = options.path;
    this.body = options.body;
  }
}

export class RuntimeCapabilityError extends RuntimeApiError {
  constructor(capability, message, options = {}) {
    super(message, options);
    this.name = "RuntimeCapabilityError";
    this.capability = capability;
  }
}

export class CodeWhaleRuntimeClient {
  constructor(options = {}) {
    this.baseUrl = normalizeBaseUrl(options.baseUrl ?? DEFAULT_BASE_URL);
    this.token = options.token ?? null;
    this.fetchImpl = options.fetch ?? globalThis.fetch;
    if (typeof this.fetchImpl !== "function") {
      throw new TypeError("CodeWhaleRuntimeClient requires a fetch implementation");
    }
  }

  async deliverDynamicToolResult(call, result, options = {}) {
    const path = `/v1/threads/${segment(call.thread_id)}/turns/${segment(call.turn_id)}/tool-calls/${segment(call.call_id)}/result`;
    const response = await this.#rawRequest(path, {
      method: "POST", body: result, signal: options.signal, redirect: "error",
    });
    await response.body?.cancel();
    if (response.status !== 202) {
      throw new RuntimeApiError("Runtime dynamic-tool result did not return the expected acceptance", {
        method: "POST", path, status: response.status,
      });
    }
  }

  async createFleetRun(spec) {
    return this.#jsonRequest("/v1/fleet/runs", {
      method: "POST",
      body: spec,
      capability: "fleet_run_create",
    });
  }

  async startFleetRun(runId) {
    return this.#jsonRequest(`/v1/fleet/runs/${segment(runId)}/start`, {
      method: "POST",
      capability: "fleet_run_start",
    });
  }

  async replayFleetEvents(runId, options = {}) {
    const path = fleetEventPath(
      options.path ?? `/v1/fleet/runs/${segment(runId)}/events/replay`,
      options,
    );
    return this.#jsonRequest(path, {
      capability: "fleet_event_replay",
    });
  }

  async listFleetRuns() {
    return this.#jsonRequest("/v1/fleet/runs");
  }

  async getFleetRun(runId) {
    return this.#jsonRequest(`/v1/fleet/runs/${segment(runId)}`);
  }

  async listFleetWorkers(runId) {
    return this.#jsonRequest(`/v1/fleet/runs/${segment(runId)}/workers`);
  }

  async getFleetWorker(workerId) {
    return this.#jsonRequest(`/v1/fleet/workers/${segment(workerId)}`);
  }

  async interruptWorker(workerId) {
    return this.#jsonRequest(`/v1/fleet/workers/${segment(workerId)}/interrupt`, {
      method: "POST",
    });
  }

  async stopWorker(workerId) {
    return this.#jsonRequest(`/v1/fleet/workers/${segment(workerId)}/stop`, {
      method: "POST",
    });
  }

  async restartWorker(workerId) {
    return this.#jsonRequest(`/v1/fleet/workers/${segment(workerId)}/restart`, {
      method: "POST",
    });
  }

  async stopFleetRun(runId) {
    return this.#jsonRequest(`/v1/fleet/runs/${segment(runId)}/stop`, {
      method: "POST",
    });
  }

  async *fleetEvents(runId, options = {}) {
    const path = fleetEventPath(
      options.path ?? `/v1/fleet/runs/${segment(runId)}/events`,
      options,
    );
    const response = await this.#rawRequest(path, {
      method: "GET",
      capability: "fleet_event_stream",
      accept: "text/event-stream",
      signal: options.signal,
    });
    const contentType = response.headers.get("content-type") ?? "";
    if (/^[ \t]*application\/(?:[a-z0-9!#$&^_.+-]+\+)?json(?:[ \t]*;|$)/i.test(contentType)) {
      const payload = await response.json();
      const events = Array.isArray(payload) ? payload : (payload.events ?? []);
      for (const event of events) {
        yield event;
      }
      return;
    }
    if (!response.body) {
      throw new RuntimeApiError("Runtime API event response did not include a readable body", {
        method: "GET",
        path,
      });
    }
    for await (const event of parseEventStream(response.body)) {
      yield event;
    }
  }

  /** Read the existing durable thread journal. This never starts a turn. */
  async *threadEvents(threadId, options = {}) {
    const query = new URLSearchParams();
    for (const [key, value] of [["since_seq", options.sinceSeq], ["replay_limit", options.replayLimit]]) {
      if (value === undefined) continue;
      if (!Number.isSafeInteger(value) || value < 0) throw new TypeError(`${key} must be a nonnegative safe integer`);
      query.set(key, String(value));
    }
    if (options.includeProgress !== undefined && typeof options.includeProgress !== "boolean")
      throw new TypeError("includeProgress must be a boolean");
    if (options.includeProgress) query.set("progress", "true");
    const path = `/v1/threads/${segment(threadId)}/events?${query}`;
    const response = await this.#rawRequest(path, {
      method: "GET", capability: "thread_event_stream", accept: "text/event-stream",
      signal: options.signal, redirect: "error",
    });
    if (!response.body || !/^[ \t]*text\/event-stream(?:[ \t]*;|$)/i.test(response.headers.get("content-type") ?? "")) {
      await response.body?.cancel();
      throw new RuntimeApiError("Runtime thread response is not an event stream", { method: "GET", path });
    }
    if (options.includeProgress && response.headers.get("x-codewhale-event-progress") !== "1") {
      await response.body.cancel();
      throw new RuntimeCapabilityError("thread_event_progress", "Runtime does not support thread replay progress", { method: "GET", path, status: 501 });
    }
    yield* parseEventStream(response.body, { maxFrameChars: 2 * 1024 * 1024, requireBoundary: true });
  }

  async #jsonRequest(path, options = {}) {
    const response = await this.#rawRequest(path, options);
    if (response.status === 204) {
      return null;
    }
    return response.json();
  }

  async #rawRequest(path, options = {}) {
    const method = options.method ?? "GET";
    const base = new URL(this.baseUrl);
    const url = new URL(path, base);
    if (!["http:", "https:"].includes(url.protocol) || url.origin !== base.origin || url.username || url.password) {
      throw new TypeError("Runtime API requests must stay on the configured HTTP(S) origin without URL credentials");
    }
    const headers = new Headers(options.headers);
    headers.set("accept", options.accept ?? "application/json");
    if (this.token) {
      headers.set("authorization", `Bearer ${this.token}`);
    }
    const init = { method, headers };
    if (options.signal) init.signal = options.signal;
    // A redirect can change the request's destination or repeat a mutation.
    // Authenticated requests must not leave the origin checked above.
    if (headers.has("authorization")) init.redirect = "error";
    else if (options.redirect) init.redirect = options.redirect;
    if (options.body !== undefined) {
      headers.set("content-type", "application/json");
      init.body = JSON.stringify(options.body);
    }

    const response = await this.fetchImpl(url, init);
    if (response.ok) {
      return response;
    }

    const body = await readErrorBody(response);
    const errorOptions = { status: response.status, method, path, body };
    if (options.capability && [404, 405, 501].includes(response.status)) {
      throw new RuntimeCapabilityError(
        options.capability,
        `Runtime API capability '${options.capability}' is not available at ${method} ${path}`,
        errorOptions,
      );
    }
    throw new RuntimeApiError(
      `Runtime API request failed (${response.status}) for ${method} ${path}`,
      errorOptions,
    );
  }
}

export function createRuntimeClient(options = {}) {
  return new CodeWhaleRuntimeClient(options);
}

/** Distinguish a stream-end transport frame from thread journal/progress events. */
export function isThreadStreamEnd(event) {
  return event.event === "stream.end";
}

function normalizeBaseUrl(value) {
  return value.endsWith("/") ? value : `${value}/`;
}

function segment(value) {
  if (value === null || value === undefined || String(value).trim() === "") {
    throw new TypeError("Runtime API path segment must be a non-empty value");
  }
  const text = String(value);
  if (text === "." || text === ".." || /[\u0000-\u001f\u007f]/u.test(text)) {
    throw new TypeError("Runtime API path segment must identify a resource");
  }
  return encodeURIComponent(text);
}

function fleetEventPath(path, options) {
  const query = new URLSearchParams();
  if (options.after !== undefined && options.after !== null && String(options.after) !== "") {
    query.set("after", String(options.after));
  }
  if (options.limit !== undefined && options.limit !== null) {
    query.set("limit", String(options.limit));
  }
  if (query.size === 0) return path;
  return path.replace(/^([^?#]*)(\?[^#]*)?/, (_match, resource, existingQuery) => {
    const params = new URLSearchParams(existingQuery);
    for (const [key, value] of query) params.set(key, value);
    return `${resource}?${params}`;
  });
}

async function readErrorBody(response) {
  let reader;
  let text = "";
  try {
    const body = response.body;
    if (typeof body?.getReader !== "function") {
      return truncateErrorBody(await response.text());
    }

    reader = body.getReader();
    const decoder = new TextDecoder("utf-8");
    while (text.length <= MAX_ERROR_BODY_CHARS) {
      const { done, value } = await reader.read();
      if (done) {
        text += decoder.decode();
        if (text.length <= MAX_ERROR_BODY_CHARS) return text;
        break;
      }

      let offset = 0;
      while (offset < value.byteLength && text.length <= MAX_ERROR_BODY_CHARS) {
        const end = offset + (MAX_ERROR_BODY_CHARS + 1 - text.length);
        text += decoder.decode(value.subarray(offset, end), { stream: true });
        offset = end;
      }
    }
    await reader.cancel().catch(() => {});
  } catch {
    await reader?.cancel().catch(() => {});
  } finally {
    reader?.releaseLock();
  }
  return truncateErrorBody(text);
}

function truncateErrorBody(text) {
  if (text.length <= MAX_ERROR_BODY_CHARS) return text;
  const end = text.codePointAt(MAX_ERROR_BODY_CHARS - 1) > 0xffff
    ? MAX_ERROR_BODY_CHARS - 1
    : MAX_ERROR_BODY_CHARS;
  return `${text.slice(0, end)}...`;
}

async function* parseEventStream(body, { maxFrameChars = Infinity, requireBoundary = false } = {}) {
  const decoder = new TextDecoder("utf-8", { fatal: requireBoundary });
  let buffer = "";
  let skipLeadingLf = false;
  for await (const chunk of body) {
    const text = decoder.decode(chunk, { stream: true });
    if (!text) continue;
    buffer += skipLeadingLf && text.startsWith("\n") ? text.slice(1) : text;
    skipLeadingLf = false;
    let boundary;
    while ((boundary = eventStreamBoundary(buffer)) !== null) {
      if (boundary.index > maxFrameChars) throw new Error("Runtime event frame exceeds the size limit");
      const frame = buffer.slice(0, boundary.index);
      const next = boundary.index + boundary.length;
      // The LF of a split CRLF still belongs to the boundary just consumed.
      skipLeadingLf = next === buffer.length && buffer.endsWith("\r");
      buffer = buffer.slice(next);
      const event = parseSseFrame(frame);
      if (event !== undefined) {
        yield event;
      }
    }
    if (buffer.length > maxFrameChars) {
      // A trailing line ending can still become part of the frame separator.
      const lineEnding = /\r\n$|[\r\n]$/.exec(buffer.slice(-2))?.[0] ?? "";
      if (buffer.length - lineEnding.length > maxFrameChars) {
        throw new Error("Runtime event frame exceeds the size limit");
      }
    }
  }
  buffer += decoder.decode();
  if (requireBoundary && buffer.trim()) throw new Error("Runtime event stream ended inside a frame");
  const event = parseSseFrame(buffer);
  if (event !== undefined) {
    yield event;
  }
}

function eventStreamBoundary(buffer) {
  const match = /(?:\r?\n|\r(?!\n))(?:\r\n|[\r\n])/.exec(buffer);
  return match ? { index: match.index, length: match[0].length } : null;
}

function parseSseFrame(frame) {
  const lines = frame.split(/\r\n|[\r\n]/);
  const eventName = lines
    .findLast((line) => line.startsWith("event:"))
    ?.slice("event:".length)
    .trimStart();
  const eventId = lines
    .findLast((line) => line.startsWith("id:") && !line.includes("\u0000"))
    ?.slice("id:".length)
    .trimStart();
  const data = lines
    .filter((line) => line.startsWith("data:"))
    .map((line) => line.slice("data:".length).trimStart())
    .join("\n");
  if (!data || data === "[DONE]") {
    return undefined;
  }
  const parsed = JSON.parse(data);
  if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
    if (eventName && parsed.event === undefined) {
      parsed.event = eventName;
    }
    if (eventId && parsed.cursor === undefined) {
      parsed.cursor = eventId;
    }
  }
  return parsed;
}
