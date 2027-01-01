/**
 * Sandboxed Engine-brokered DSH webServer, connection, sessionTitle, and
 * profileContext adapters.
 *
 * Integration hookup (2 lines, owned by `dsh-host` / integration wave):
 * 1. In `crates/engine/extension-host/src/dsh/adapters.ts`:
 *      import { DSH_WEBSERVER_ADAPTERS } from './webserver.ts'
 *      // spread `...DSH_WEBSERVER_ADAPTERS` into `DSH_ADAPTERS`
 * 2. In both `compatibility.json` copies (`crates/engine/extension-host/src/dsh/compatibility.json`
 *    and `crates/plugins/assets/dsh-compatibility.json`):
 *      add `"webServer"`, `"connection"`, `"sessionTitle"`, `"profileContext"` to
 *      BOTH `provided_services.dsh` AND `refused_services`.
 */
import { AsyncLocalStorage } from 'node:async_hooks'
import { EventEmitter } from 'node:events'
import { isAbsolute, resolve } from 'node:path'
import { Service } from '@deepseek-ai/cordis'
import {
  ErrorCode,
  type PluginRouteDispatchParams,
  type PluginRouteDispatchResult,
  type PluginRouteHeaderWire,
} from '../protocol.ts'
import type { HostRoot, OwnerRecord } from '../root.ts'
import { RpcError } from '../rpc.ts'
import type { DshAdapter } from './adapters.ts'
import { rejectRoute, sourceRejection, webAuthRule, type WebAuthenticationRule } from './web-auth.ts'

export const MAX_REQUEST_BODY_BYTES = 4 * 1024 * 1024
export const MAX_RESPONSE_BODY_BYTES = 8 * 1024 * 1024
export const MAX_ROUTE_DEADLINE_MS = 15_000
const MAX_ROUTES_PER_OWNER = 256
const MAX_SESSION_TITLES = 1024
const ALLOWED_METHODS = new Set(['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'])

export interface NodeLikeRequest extends EventEmitter {
  method: string
  url: string
  headers: Record<string, string>
  httpVersion: string
  socket: { remoteAddress: string }
  connection: { remoteAddress: string }
  readableEnded: boolean
  destroyed: boolean
  destroy(): this
  [Symbol.asyncIterator](): AsyncGenerator<Buffer, void, unknown>
}

export interface NodeLikeResponse extends EventEmitter {
  statusCode: number
  statusMessage: string
  headersSent: boolean
  writableEnded: boolean
  finished: boolean
  setHeader(name: string, value: string | number | readonly string[]): this
  getHeader(name: string): string | string[] | undefined
  getHeaders(): Record<string, string | string[]>
  hasHeader(name: string): boolean
  removeHeader(name: string): void
  writeHead(
    statusCode: number,
    statusMessageOrHeaders?: string | Record<string, string | number | readonly string[]>,
    maybeHeaders?: Record<string, string | number | readonly string[]>,
  ): this
  flushHeaders(): void
  write(chunk: string | Uint8Array | Buffer, encoding?: BufferEncoding, cb?: () => void): boolean
  end(
    chunk?: string | Uint8Array | Buffer | (() => void),
    encoding?: BufferEncoding | (() => void),
    cb?: () => void,
  ): this
}

export interface OwnerPeer {
  readonly principal: { readonly kind: 'owner' }
  readonly signal: AbortSignal
}

export type NodeRouteHandler = (req: NodeLikeRequest, res: NodeLikeResponse, peer?: OwnerPeer) => void | Promise<void>

type RpcRouteHandler = (endpoint: string, payload: unknown, signal: AbortSignal, peer: OwnerPeer) => unknown | Promise<unknown>

export interface WebRouteInput {
  kind?: 'exact' | 'prefix'
  path: string
  method?: string
  methods?: readonly string[]
  auth?: WebAuthenticationRule
  handler: NodeRouteHandler
}

export interface FetchRouteInput {
  path: string
  methods?: readonly string[]
  requestBody?: string
  auth?: WebAuthenticationRule
  fetch: (request: Request) => Response | Promise<Response>
}

interface StoredRoute {
  readonly id: number
  readonly owner: OwnerRecord
  readonly kind: 'exact' | 'prefix'
  readonly path: string
  readonly methods: ReadonlySet<string> | undefined
  readonly mode: 'node' | 'fetch' | 'rpc'
  readonly auth: WebAuthenticationRule
  readonly nodeHandler?: NodeRouteHandler
  readonly fetchHandler?: (request: Request) => Response | Promise<Response>
  readonly rpcHandler?: RpcRouteHandler
}

let nextRouteId = 1
const routesByOwner = new Map<string, StoredRoute[]>()

function normalizePath(raw: unknown): string {
  if (typeof raw !== 'string' || raw.length === 0 || raw.length > 1024 || /[\x00-\x1f\x7f]/.test(raw)) {
    throw new RpcError(ErrorCode.InvalidParams, 'route path must be a non-empty single-line string')
  }
  const withSlash = raw.startsWith('/') ? raw : `/${raw}`
  if (withSlash.length > 1 && withSlash.endsWith('/')) {
    return withSlash.slice(0, -1)
  }
  return withSlash
}

function normalizeMethods(method?: unknown, methods?: unknown): ReadonlySet<string> | undefined {
  const list: string[] = []
  if (typeof method === 'string' && method.trim() !== '') {
    list.push(method.trim().toUpperCase())
  }
  if (Array.isArray(methods)) {
    for (const item of methods) {
      if (typeof item === 'string' && item.trim() !== '') {
        list.push(item.trim().toUpperCase())
      }
    }
  }
  return list.length > 0 ? new Set(list) : undefined
}

function addOwnerRoute(owner: OwnerRecord, route: Omit<StoredRoute, 'id' | 'owner'>): () => void {
  const ownerToken = owner.ref.owner_token
  let list = routesByOwner.get(ownerToken)
  if (!list) {
    list = []
    routesByOwner.set(ownerToken, list)
  }
  if (list.length >= MAX_ROUTES_PER_OWNER) {
    throw new RpcError(ErrorCode.Refused, `owner exceeded ${MAX_ROUTES_PER_OWNER} registered routes`)
  }
  const stored: StoredRoute = { ...route, id: nextRouteId++, owner }
  list.push(stored)
  let disposed = false
  return () => {
    if (disposed) return
    disposed = true
    const current = routesByOwner.get(ownerToken)
    if (!current) return
    const index = current.findIndex((entry) => entry.id === stored.id)
    if (index >= 0) current.splice(index, 1)
    if (current.length === 0) routesByOwner.delete(ownerToken)
  }
}

export function clearOwnerRoutes(ownerToken: string): void {
  routesByOwner.delete(ownerToken)
}

export function registeredRouteCount(ownerToken: string): number {
  return routesByOwner.get(ownerToken)?.length ?? 0
}

function createNodeRequest(
  method: string,
  url: string,
  headers: Record<string, string>,
  body: Buffer,
): NodeLikeRequest {
  const emitter = new EventEmitter() as NodeLikeRequest
  emitter.method = method
  emitter.url = url
  emitter.headers = { host: '127.0.0.1', ...headers }
  emitter.httpVersion = '1.1'
  emitter.socket = { remoteAddress: '127.0.0.1' }
  emitter.connection = emitter.socket
  emitter.readableEnded = false
  emitter.destroyed = false
  let streamed = false

  const emitBody = () => {
    if (streamed || emitter.destroyed) return
    streamed = true
    queueMicrotask(() => {
      if (emitter.destroyed) return
      if (body.length > 0) emitter.emit('data', body)
      emitter.readableEnded = true
      emitter.emit('end')
    })
  }

  const origOn = emitter.on.bind(emitter)
  emitter.on = ((event: string | symbol, listener: (...args: any[]) => void) => {
    origOn(event, listener)
    if (event === 'data' || event === 'end') emitBody()
    return emitter
  }) as typeof emitter.on

  emitter.destroy = () => {
    emitter.destroyed = true
    return emitter
  }

  emitter[Symbol.asyncIterator] = async function* () {
    streamed = true
    if (body.length > 0 && !emitter.destroyed) {
      yield body
    }
    emitter.readableEnded = true
  }

  return emitter
}

function createNodeResponse(onFinish: () => void): {
  res: NodeLikeResponse
  result: () => { status: number; headers: PluginRouteHeaderWire[]; body: Buffer }
} {
  const emitter = new EventEmitter() as NodeLikeResponse
  const headerMap = new Map<string, string[]>()
  const chunks: Buffer[] = []
  let totalBytes = 0

  const setOneHeader = (name: string, value: string | number | readonly string[]) => {
    const key = String(name).trim().toLowerCase()
    if (!key) return
    if (Array.isArray(value)) {
      headerMap.set(key, value.map((v) => String(v)))
    } else {
      headerMap.set(key, [String(value)])
    }
  }

  const appendChunk = (chunk: string | Uint8Array | Buffer, encoding?: BufferEncoding) => {
    const buf = Buffer.isBuffer(chunk)
      ? chunk
      : typeof chunk === 'string'
        ? Buffer.from(chunk, encoding ?? 'utf8')
        : Buffer.from(chunk)
    totalBytes += buf.length
    if (totalBytes > MAX_RESPONSE_BODY_BYTES) {
      throw new RpcError(ErrorCode.ExecutionFailed, `plugin route response exceeded ${MAX_RESPONSE_BODY_BYTES} bytes`)
    }
    if (buf.length > 0) chunks.push(buf)
  }

  emitter.statusCode = 200
  emitter.statusMessage = 'OK'
  emitter.headersSent = false
  emitter.writableEnded = false
  emitter.finished = false

  emitter.setHeader = (name, value) => {
    setOneHeader(name, value)
    return emitter
  }
  emitter.getHeader = (name) => {
    const values = headerMap.get(String(name).toLowerCase())
    if (!values) return undefined
    return values.length === 1 ? values[0] : [...values]
  }
  emitter.getHeaders = () => {
    const out: Record<string, string | string[]> = {}
    for (const [k, v] of headerMap) out[k] = v.length === 1 ? v[0] : [...v]
    return out
  }
  emitter.hasHeader = (name) => headerMap.has(String(name).toLowerCase())
  emitter.removeHeader = (name) => {
    headerMap.delete(String(name).toLowerCase())
  }
  emitter.writeHead = (statusCode, statusMessageOrHeaders, maybeHeaders) => {
    emitter.statusCode = statusCode
    let headersObj: Record<string, string | number | readonly string[]> | undefined
    if (typeof statusMessageOrHeaders === 'string') {
      emitter.statusMessage = statusMessageOrHeaders
      headersObj = maybeHeaders
    } else {
      headersObj = statusMessageOrHeaders
    }
    if (headersObj && typeof headersObj === 'object') {
      for (const [k, v] of Object.entries(headersObj)) {
        if (v !== undefined) setOneHeader(k, v)
      }
    }
    emitter.headersSent = true
    return emitter
  }
  emitter.flushHeaders = () => {
    emitter.headersSent = true
  }
  emitter.write = (chunk, encoding, cb) => {
    if (emitter.writableEnded) return false
    emitter.headersSent = true
    appendChunk(chunk, encoding)
    cb?.()
    return true
  }
  emitter.end = (chunk, encoding, cb) => {
    if (emitter.writableEnded) return emitter
    let callback = cb
    if (typeof chunk === 'function') {
      callback = chunk
    } else if (chunk !== undefined) {
      const enc = typeof encoding === 'function' ? undefined : encoding
      if (typeof encoding === 'function') callback = encoding
      appendChunk(chunk, enc)
    }
    emitter.headersSent = true
    emitter.writableEnded = true
    emitter.finished = true
    callback?.()
    emitter.emit('finish')
    onFinish()
    return emitter
  }

  return {
    res: emitter,
    result: () => {
      const headers: PluginRouteHeaderWire[] = []
      for (const [name, values] of headerMap) {
        for (const value of values) {
          headers.push({ name, value })
        }
      }
      return {
        status: emitter.statusCode,
        headers,
        body: Buffer.concat(chunks, totalBytes),
      }
    },
  }
}

function matchRoute(ownerToken: string, method: string, path: string): StoredRoute | undefined {
  const routes = routesByOwner.get(ownerToken)
  if (!routes || routes.length === 0) return undefined
  const upperMethod = method.toUpperCase()
  const methodMatches = (route: StoredRoute) => !route.methods || route.methods.has(upperMethod)

  for (const route of routes) {
    if (route.kind === 'exact' && route.path === path && methodMatches(route)) {
      return route
    }
  }
  let bestPrefix: StoredRoute | undefined
  for (const route of routes) {
    if (route.kind !== 'prefix' || !methodMatches(route)) continue
    const matches =
      route.path === '/'
      || path === route.path
      || path.startsWith(`${route.path}/`)
    if (matches && (!bestPrefix || route.path.length > bestPrefix.path.length)) {
      bestPrefix = route
    }
  }
  return bestPrefix
}

async function readBoundedResponseBody(response: Response): Promise<Buffer> {
  if (!response.body) return Buffer.alloc(0)
  const reader = response.body.getReader()
  const chunks: Buffer[] = []
  let total = 0
  try {
    while (true) {
      const { done, value } = await reader.read()
      if (done) break
      if (!value || value.byteLength === 0) continue
      total += value.byteLength
      if (total > MAX_RESPONSE_BODY_BYTES) {
        await reader.cancel().catch(() => undefined)
        throw new RpcError(ErrorCode.ExecutionFailed, `plugin route response exceeded ${MAX_RESPONSE_BODY_BYTES} bytes`)
      }
      chunks.push(Buffer.from(value.buffer, value.byteOffset, value.byteLength))
    }
    return Buffer.concat(chunks, total)
  } finally {
    reader.releaseLock()
  }
}

async function runFetchRoute(
  route: StoredRoute,
  method: string,
  urlPath: string,
  headers: Record<string, string>,
  body: Buffer,
  signal: AbortSignal,
): Promise<PluginRouteDispatchResult> {
  const init: RequestInit = {
    method,
    headers,
    signal,
    ...(method !== 'GET' && method !== 'HEAD' && body.length > 0 ? { body: new Uint8Array(body) } : {}),
  }
  const request = new Request(`http://127.0.0.1${urlPath}`, init)
  const response = await route.fetchHandler!(request)
  const bytes = await readBoundedResponseBody(response)
  const outHeaders: PluginRouteHeaderWire[] = []
  response.headers.forEach((value, name) => {
    outHeaders.push({ name, value })
  })
  return {
    matched: true,
    status: response.status,
    headers: outHeaders,
    ...(bytes.length > 0 ? { body_base64: bytes.toString('base64') } : {}),
  }
}

async function runRpcRoute(
  route: StoredRoute,
  path: string,
  body: Buffer,
  peer: OwnerPeer,
): Promise<PluginRouteDispatchResult> {
  let parsed: any = {}
  if (body.length > 0) {
    try {
      parsed = JSON.parse(body.toString('utf8'))
    } catch {
      const errBody = Buffer.from(JSON.stringify({ error: 'invalid JSON RPC payload' }), 'utf8')
      return {
        matched: true,
        status: 400,
        headers: [{ name: 'content-type', value: 'application/json; charset=utf-8' }],
        body_base64: errBody.toString('base64'),
      }
    }
  }
  const suffix = path.length > route.path.length ? path.slice(route.path.length + 1) : ''
  const endpoint = suffix || (typeof parsed?.endpoint === 'string' ? parsed.endpoint : '')
  const payload = suffix ? parsed : (parsed?.payload ?? {})
  const result = await route.rpcHandler!(endpoint, payload, peer.signal, peer)
  const outBuf = Buffer.from(JSON.stringify(result === undefined ? null : result), 'utf8')
  if (outBuf.length > MAX_RESPONSE_BODY_BYTES) {
    throw new RpcError(ErrorCode.ExecutionFailed, `plugin RPC response exceeded ${MAX_RESPONSE_BODY_BYTES} bytes`)
  }
  return {
    matched: true,
    status: 200,
    headers: [{ name: 'content-type', value: 'application/json; charset=utf-8' }],
    body_base64: outBuf.toString('base64'),
  }
}

const stateRequests = new AsyncLocalStorage<{ owner: OwnerRecord, workspace: string, captain: string, active: ReadonlySet<string>, signal: AbortSignal }>()

export function teamStateRequest(owner: OwnerRecord | undefined) {
  const request = stateRequests.getStore()
  if (!request || owner !== request.owner || owner.state !== 'active' || owner.disposing || request.signal.aborted) return undefined
  return request
}

function routeError(status: number, error: string, code?: string): PluginRouteDispatchResult {
  return {
    matched: true,
    status,
    headers: [{ name: 'content-type', value: 'application/json; charset=utf-8' }, { name: 'cache-control', value: 'no-store' }],
    body_base64: Buffer.from(JSON.stringify({ error, code })).toString('base64'),
  }
}

export async function dispatchPluginRoute(
  host: Pick<HostRoot, 'owners' | 'runTeamControl'>,
  params: PluginRouteDispatchParams,
  signal: AbortSignal,
  runWithOwner: <T>(owner: OwnerRecord, fn: () => Promise<T>) => Promise<T> = (_owner, fn) => fn(),
): Promise<PluginRouteDispatchResult> {
  const owner = host.owners.get(params.owner.owner_token)
  if (
    !owner
    || owner.state !== 'active'
    || owner.disposing
    || owner.ref.plugin_id !== params.owner.plugin_id
    || owner.ref.generation !== params.owner.generation
  ) {
    throw new RpcError(ErrorCode.NotAvailable, `plugin owner ${params.owner.plugin_id} is not active`)
  }
  const method = params.method.toUpperCase()
  if (!ALLOWED_METHODS.has(method)) {
    throw new RpcError(ErrorCode.InvalidParams, `unsupported HTTP method ${params.method}`)
  }
  const normalizedPath = normalizePath(params.path)
  if (params.body_base64 && params.body_base64.length > Math.ceil(MAX_REQUEST_BODY_BYTES / 3) * 4 + 4) {
    throw new RpcError(ErrorCode.InvalidParams, `request body exceeds ${MAX_REQUEST_BODY_BYTES} bytes`)
  }
  const body = params.body_base64 ? Buffer.from(params.body_base64, 'base64') : Buffer.alloc(0)
  if (body.length > MAX_REQUEST_BODY_BYTES) {
    throw new RpcError(ErrorCode.InvalidParams, `request body exceeds ${MAX_REQUEST_BODY_BYTES} bytes`)
  }
  const route = matchRoute(owner.ref.owner_token, method, normalizedPath)
  if (!route) {
    return { matched: false, status: 404, headers: [] }
  }
  if (route.owner.state !== 'active' || route.owner.disposing
    || (owner !== route.owner && !Array.from(owner.views?.values() ?? []).includes(route.owner))) {
    throw new RpcError(ErrorCode.NotAvailable, 'plugin route was withdrawn')
  }
  const stateRead = route.owner.bundledFirstParty && normalizedPath === '/plugins/dsh-agent-teams/state'
  const urlPath = params.query ? `${normalizedPath}?${params.query}` : normalizedPath
  if (stateRead) {
    const sessions = new URL(urlPath, 'http://127.0.0.1').searchParams.getAll('session')
    if (method !== 'GET' || !params.workspace || !isAbsolute(params.workspace)
      || !params.session_id || params.session_id.trim() !== params.session_id
      || sessions.length !== 1 || sessions[0] !== params.session_id) {
      throw new RpcError(ErrorCode.Refused, 'Agent Teams state requires the active conversation and workspace')
    }
  }
  const headers: Record<string, string> = {}
  for (const h of params.headers) {
    const key = h.name.trim().toLowerCase()
    if (!key) continue
    headers[key] = key in headers ? `${headers[key]}, ${h.value}` : h.value
  }
  const access = { headers: Object.freeze({ ...headers }), method, url: new URL(`http://127.0.0.1${urlPath}`), transport: 'http' as const, signal }
  const refusal = rejectRoute(route.auth, access)
  if (refusal) return routeError(refusal.status, refusal.message)
  let control: Parameters<HostRoot['runTeamControl']>[1] | undefined
  const halt = normalizedPath === '/plugins/dsh-agent-teams/halt'
  if (route.owner.bundledFirstParty && (halt || normalizedPath === '/plugins/dsh-agent-teams/plan')) {
    if (method !== 'POST') return routeError(405, 'Use POST for team controls')
    if (body.length > 1_000_000) return routeError(413, 'Request body is too large')
    let payload: unknown
    try { payload = JSON.parse(body.toString('utf8')) }
    catch { return routeError(400, 'Invalid JSON request body') }
    const { session_id: sessionId, workspace, model } = params
    if (!workspace || !isAbsolute(workspace) || !sessionId || sessionId.trim() !== sessionId
      || !payload || typeof payload !== 'object' || !('sessionId' in payload) || payload.sessionId !== sessionId
      || !('teamId' in payload) || typeof payload.teamId !== 'string' || !payload.teamId.trim()) {
      return routeError(403, 'A team control requires the active conversation and workspace')
    }
    const action = halt ? 'halt' : 'action' in payload ? payload.action : undefined
    if (action === 'approve') return routeError(409, 'Approve this plan explicitly in the captain chat to start the team.', 'team_approval_turn_required')
    if (action === 'continue') return routeError(409, 'Tell the captain what to change in the chat to continue planning.', 'team_feedback_turn_required')
    if (typeof action !== 'string' || (!halt && !['discard', 'update_member', 'update_task', 'add_task', 'remove_task'].includes(action))) {
      return routeError(400, 'Unknown team plan action')
    }
    control = { action, sessionId, workspace, model }
  }
  const deadlineMs = Math.min(Math.max(params.deadline_ms || MAX_ROUTE_DEADLINE_MS, 100), MAX_ROUTE_DEADLINE_MS)
  const timeoutController = new AbortController()
  const timer = setTimeout(() => timeoutController.abort(), deadlineMs)
  timer.unref?.()
  const combinedSignal = AbortSignal.any([signal, timeoutController.signal])
  const peer: OwnerPeer = Object.freeze({ principal: Object.freeze({ kind: 'owner' as const }), signal: combinedSignal })
  let onOuterAbort: (() => void) | undefined

  try {
    const run = runWithOwner(route.owner, async () => {
      if (route.mode === 'fetch') {
        return runFetchRoute(route, method, urlPath, headers, body, combinedSignal)
      }
      if (route.mode === 'rpc') {
        return runRpcRoute(route, normalizedPath, body, peer)
      }
      let resolveDone!: () => void
      const donePromise = new Promise<void>((resolve) => {
        resolveDone = resolve
      })
      const req = createNodeRequest(method, urlPath, headers, body)
      const { res, result } = createNodeResponse(resolveDone)
      const dispatch = () => route.nodeHandler!(req, res, peer)
      if (control) {
        await host.runTeamControl(route.owner, control, combinedSignal, async () => {
          await dispatch()
          return res.statusCode
        })
      } else if (stateRead && params.workspace && params.session_id) {
        await stateRequests.run({
          owner: route.owner, workspace: params.workspace, captain: params.session_id,
          active: new Set(params.team_active_members), signal: combinedSignal,
        }, dispatch)
      } else {
        await dispatch()
      }
      if (!res.writableEnded) {
        let onInnerAbort: (() => void) | undefined
        try {
          await Promise.race([
            donePromise,
            new Promise<never>((_, reject) => {
              onInnerAbort = () => reject(new RpcError(ErrorCode.Cancelled, 'plugin route timed out or cancelled'))
              if (combinedSignal.aborted) onInnerAbort()
              else combinedSignal.addEventListener('abort', onInnerAbort, { once: true })
            }),
          ])
        } finally {
          if (onInnerAbort) combinedSignal.removeEventListener('abort', onInnerAbort)
        }
      }
      const out = result()
      return {
        matched: true,
        status: out.status,
        headers: out.headers,
        ...(out.body.length > 0 ? { body_base64: out.body.toString('base64') } : {}),
      } satisfies PluginRouteDispatchResult
    })

    const aborted = new Promise<never>((_, reject) => {
      onOuterAbort = () => reject(new RpcError(ErrorCode.Cancelled, 'plugin route timed out or cancelled'))
      if (combinedSignal.aborted) onOuterAbort()
      else combinedSignal.addEventListener('abort', onOuterAbort, { once: true })
    })
    return await Promise.race([run, aborted])
  } finally {
    if (onOuterAbort) combinedSignal.removeEventListener('abort', onOuterAbort)
    clearTimeout(timer)
    if (stateRead || control) timeoutController.abort()
  }
}

export const webServerAdapter: DshAdapter = {
  service: 'webServer',
  define(host) {
    class WebServerService extends Service {
      readonly host = '127.0.0.1'
      readonly port = 0
      readonly basePath = ''

      constructor(ctx: any) {
        super(ctx, 'webServer')
      }

      getOrigin(): string {
        return 'http://127.0.0.1'
      }

      register(route: WebRouteInput): () => void {
        const owner = host.ownerOf(this.ctx)
        if (!owner) throw new Error('webServer.register called outside a plugin owner')
        if (!route || typeof route !== 'object' || typeof route.handler !== 'function') {
          throw new RpcError(ErrorCode.InvalidParams, 'webServer.register requires { path, handler }')
        }
        const kind = route.kind === 'prefix' ? 'prefix' : 'exact'
        const path = normalizePath(route.path)
        const methods = normalizeMethods(route.method, route.methods)
        const auth = webAuthRule(route.auth, 'webServer.register')
        return (this.ctx as any).effect(
          () => addOwnerRoute(owner, { kind, path, methods, mode: 'node', auth, nodeHandler: route.handler }),
          `webServer.register(${kind}:${path})`,
        )
      }

      registerRoute(route: WebRouteInput): () => void {
        return this.register(route)
      }

      route(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, handler })
      }

      get(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, method: 'GET', handler })
      }

      post(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, method: 'POST', handler })
      }

      put(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, method: 'PUT', handler })
      }

      patch(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, method: 'PATCH', handler })
      }

      delete(path: string, handler: NodeRouteHandler): () => void {
        return this.register({ kind: 'exact', path, method: 'DELETE', handler })
      }

      use(pathOrHandler: string | NodeRouteHandler, maybeHandler?: NodeRouteHandler): () => void {
        if (typeof pathOrHandler === 'function') {
          return this.register({ kind: 'prefix', path: '/', handler: pathOrHandler })
        }
        if (typeof maybeHandler !== 'function') {
          throw new RpcError(ErrorCode.InvalidParams, 'webServer.use requires a handler function')
        }
        return this.register({ kind: 'prefix', path: pathOrHandler, handler: maybeHandler })
      }

      registerUpgrade(spec?: { auth?: unknown }): () => void {
        webAuthRule(spec?.auth, 'webServer.registerUpgrade')
        return () => {}
      }

      tapIndex(_fn?: unknown): () => void {
        return () => {}
      }
    }
    Object.freeze(WebServerService.prototype)
    return WebServerService
  },
}

function rpcChannelAuth(options: unknown): WebAuthenticationRule {
  if (options === undefined) return 'required'
  if (options === null || typeof options !== 'object' || Array.isArray(options)) {
    throw new RpcError(ErrorCode.InvalidParams, 'connection.rpc.handle options must be an object')
  }
  const unsupported = Reflect.ownKeys(options).find((key) => key !== 'auth')
  if (unsupported !== undefined) {
    throw new RpcError(ErrorCode.NotAvailable, `connection.rpc.handle does not support the option ${String(unsupported)}`)
  }
  return webAuthRule((options as { auth?: unknown }).auth, 'connection.rpc.handle')
}

export const connectionAdapter: DshAdapter = {
  service: 'connection',
  define(host) {
    class ConnectionService extends Service {
      readonly isLoopback = true
      readonly connected = true
      readonly baseUrl = 'http://127.0.0.1'

      constructor(ctx: any) {
        super(ctx, 'connection')
      }

      requestRejection(req?: { headers?: Record<string, string | string[] | undefined> }) {
        const refusal = sourceRejection(req?.headers)
        return host.ownerOf(this.ctx)?.bundledFirstParty ? refusal?.status : refusal
      }

      get fetch() {
        const ctx = this.ctx
        return {
          register: (route: FetchRouteInput): () => void => {
            const owner = host.ownerOf(ctx)
            if (!owner) throw new Error('connection.fetch.register called outside a plugin owner')
            if (!route || typeof route !== 'object' || typeof route.fetch !== 'function') {
              throw new RpcError(ErrorCode.InvalidParams, 'connection.fetch.register requires { path, fetch }')
            }
            const path = normalizePath(route.path)
            const methods = normalizeMethods(undefined, route.methods)
            const auth = webAuthRule(route.auth, 'connection.fetch.register')
            if (route.requestBody !== undefined && route.requestBody !== 'buffered') {
              throw route.requestBody === 'streaming'
                ? new RpcError(ErrorCode.NotAvailable, `connection.fetch.register cannot stream request bodies; use requestBody 'buffered' (at most ${MAX_REQUEST_BODY_BYTES} bytes)`)
                : new RpcError(ErrorCode.InvalidParams, "connection.fetch.register requestBody must be 'buffered'")
            }
            return (ctx as any).effect(
              () => addOwnerRoute(owner, { kind: 'prefix', path, methods, mode: 'fetch', auth, fetchHandler: route.fetch }),
              `connection.fetch.register(${path})`,
            )
          },
        }
      }

      get rpc() {
        const ctx = this.ctx
        return {
          handle: (
            channel: string,
            handler: RpcRouteHandler,
            options?: unknown,
          ): () => void => {
            const owner = host.ownerOf(ctx)
            if (!owner) throw new Error('connection.rpc.handle called outside a plugin owner')
            if (typeof handler !== 'function') {
              throw new RpcError(ErrorCode.InvalidParams, 'connection.rpc.handle requires a handler function')
            }
            const path = normalizePath(channel)
            const auth = rpcChannelAuth(options)
            return (ctx as any).effect(
              () => addOwnerRoute(owner, { kind: 'prefix', path, methods: new Set(['POST']), mode: 'rpc', auth, rpcHandler: handler }),
              `connection.rpc.handle(${path})`,
            )
          },
        }
      }

      onReady(cb: () => void): () => void {
        if (typeof cb === 'function') queueMicrotask(cb)
        return () => {}
      }

      onNotification(_cb: (...args: unknown[]) => void): () => void {
        return () => {}
      }
    }
    Object.freeze(ConnectionService.prototype)
    return ConnectionService
  },
}

function extractSessionId(session: unknown): string | undefined {
  if (typeof session === 'string' && session.trim() !== '') return session.trim()
  if (!session || typeof session !== 'object') return undefined
  const obj = session as Record<string, unknown>
  if (typeof obj.id === 'string' && obj.id.trim() !== '') return obj.id.trim()
  if (typeof obj.sessionId === 'string' && obj.sessionId.trim() !== '') return obj.sessionId.trim()
  const header = obj.header
  if (header && typeof header === 'object' && typeof (header as Record<string, unknown>).id === 'string') {
    const id = ((header as Record<string, unknown>).id as string).trim()
    if (id !== '') return id
  }
  return undefined
}

export const sessionTitleAdapter: DshAdapter = {
  service: 'sessionTitle',
  define(host) {
    const titlesByOwner = new Map<string, Map<string, string>>()
    const listenersByOwner = new Map<string, Set<(sessionId: string, title: string) => void>>()

    const requireOwnerToken = (ctx: unknown): string => {
      const owner = host.ownerOf(ctx)
      if (!owner || owner.state === 'disposed' || owner.disposing) {
        throw new RpcError(ErrorCode.NotAvailable, 'sessionTitle requires an active plugin owner')
      }
      return owner.ref.owner_token
    }

    class SessionTitleService extends Service {
      constructor(ctx: any) {
        super(ctx, 'sessionTitle')
      }

      get(session: unknown): string | undefined {
        const ownerToken = requireOwnerToken(this.ctx)
        const id = extractSessionId(session)
        return id ? titlesByOwner.get(ownerToken)?.get(id) : undefined
      }

      rename(session: unknown, title: unknown): string {
        const ownerToken = requireOwnerToken(this.ctx)
        const id = extractSessionId(session)
        if (!id) throw new RpcError(ErrorCode.InvalidParams, 'sessionTitle.rename requires a session or session id')
        if (typeof title !== 'string') throw new RpcError(ErrorCode.InvalidParams, 'sessionTitle.rename requires a string title')
        const cleaned = title.replace(/[\r\n\t]+/g, ' ').trim().slice(0, 256)
        if (!cleaned) throw new RpcError(ErrorCode.InvalidParams, 'sessionTitle.rename requires a non-empty title')
        let titles = titlesByOwner.get(ownerToken)
        if (!titles) {
          titles = new Map()
          titlesByOwner.set(ownerToken, titles)
        }
        if (!titles.has(id) && titles.size >= MAX_SESSION_TITLES) {
          const oldest = titles.keys().next().value
          if (oldest !== undefined) titles.delete(oldest)
        }
        titles.set(id, cleaned)
        const listeners = listenersByOwner.get(ownerToken)
        if (listeners) {
          for (const listener of listeners) {
            try {
              listener(id, cleaned)
            } catch {
              // Listener failures stay isolated.
            }
          }
        }
        return cleaned
      }

      register(listener: (sessionId: string, title: string) => void): () => void {
        const ownerToken = requireOwnerToken(this.ctx)
        if (typeof listener !== 'function') {
          throw new RpcError(ErrorCode.InvalidParams, 'sessionTitle.register requires a function')
        }
        return (this.ctx as any).effect(() => {
          let listeners = listenersByOwner.get(ownerToken)
          if (!listeners) {
            listeners = new Set()
            listenersByOwner.set(ownerToken, listeners)
          }
          listeners.add(listener)
          return () => {
            const current = listenersByOwner.get(ownerToken)
            if (!current) return
            current.delete(listener)
            if (current.size === 0) listenersByOwner.delete(ownerToken)
          }
        }, 'sessionTitle.register')
      }
    }
    Object.freeze(SessionTitleService.prototype)
    return SessionTitleService
  },
}

export const profileContextAdapter: DshAdapter = {
  service: 'profileContext',
  define(host) {
    class ProfileContextService extends Service {
      readonly name = 'codewhale'
      readonly packageManager = 'npm'

      constructor(ctx: any) {
        super(ctx, 'profileContext')
      }

      get dir(): string {
        const owner = host.ownerOf(this.ctx)
        if (!owner?.dataDir || !isAbsolute(owner.dataDir)) {
          throw new RpcError(ErrorCode.NotAvailable, 'profileContext requires an active owner with a scoped dataDir')
        }
        return resolve(owner.dataDir)
      }

      get installAnchor(): string {
        return this.dir
      }
    }
    Object.freeze(ProfileContextService.prototype)
    return ProfileContextService
  },
}

export const DSH_WEBSERVER_ADAPTERS: readonly DshAdapter[] = [
  webServerAdapter,
  connectionAdapter,
  sessionTitleAdapter,
  profileContextAdapter,
]
