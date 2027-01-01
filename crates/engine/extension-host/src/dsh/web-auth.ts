import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'

export type WebAuthPolicy = 'anonymous' | 'required' | 'deny'

export interface WebAuthRequest {
  readonly headers: Readonly<Record<string, string>>
  readonly method: string
  readonly url: URL
  readonly transport: 'http'
  readonly signal: AbortSignal
}

export type WebAuthenticationRule = WebAuthPolicy | ((request: WebAuthRequest) => WebAuthPolicy)

export interface RequestRejection { status: number; message: string }

const POLICIES: ReadonlySet<unknown> = new Set(['anonymous', 'required', 'deny'])

export function webAuthRule(auth: unknown, where: string): WebAuthenticationRule {
  if (auth === undefined) return 'required'
  if (typeof auth === 'function' || POLICIES.has(auth)) return auth as WebAuthenticationRule
  throw new RpcError(ErrorCode.InvalidParams, `${where} auth must be 'required', 'anonymous', 'deny' or a function that returns one of them`)
}

export function rejectRoute(rule: WebAuthenticationRule, request: WebAuthRequest): RequestRejection | undefined {
  let policy: unknown = rule
  if (typeof rule === 'function') {
    try {
      policy = rule(request)
    } catch {
      return { status: 403, message: 'forbidden: the route access rule failed' }
    }
  }
  if (!POLICIES.has(policy)) return { status: 403, message: 'forbidden: the route access rule returned no known policy' }
  if (policy === 'deny') return { status: 403, message: 'forbidden: the route refuses every request' }
  return sourceRejection(request.headers) ?? undefined
}

type HeaderBag = Record<string, string | string[] | undefined>

function first(value: string | string[] | undefined): string | undefined {
  return Array.isArray(value) ? value[0] : value
}

function isLoopbackHost(raw: string | undefined): boolean {
  const trimmed = raw?.trim().toLowerCase()
  if (!trimmed) return true
  let host = trimmed
  if (host.startsWith('[')) {
    const close = host.indexOf(']')
    if (close < 0) return false
    host = host.slice(1, close)
  } else {
    const colon = host.indexOf(':')
    if (colon >= 0) host = host.slice(0, colon)
  }
  if (host === 'localhost' || host.endsWith('.localhost') || host === '::1') return true
  const match = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(host)
  if (!match) return false
  const octets = match.slice(1).map(Number)
  return octets[0] === 127 && octets.every((n) => n >= 0 && n <= 255)
}

export function sourceRejection(headers: HeaderBag | undefined): RequestRejection | null {
  if (!headers) return null
  if (!isLoopbackHost(first(headers.host))) return { status: 403, message: 'forbidden: host is not loopback' }
  if (first(headers['sec-fetch-site'])?.toLowerCase() === 'cross-site') {
    return { status: 403, message: 'forbidden: cross-site request rejected' }
  }
  return null
}
