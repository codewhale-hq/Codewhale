import { Context } from '@deepseek-ai/cordis'
import { HarnessError } from '@deepseek-ai/dsh-error'
import { normalizeApiKey } from '@deepseek-ai/dsh-credentials'
import { scopeTarget } from '@deepseek-ai/dsh-scope'
import { deriveEventMessage } from '@deepseek-ai/dsh-session'

/** Cordis 4.3 dropped `ctx.root` and the boolean third argument of `ctx.on`; packages built for DSH 0.2.x use both. */
export function acceptEarlierContextCalls(root: Context): void {
  if (!Object.hasOwn(Context.prototype, 'root')) {
    Object.defineProperty(Context.prototype, 'root', { get(this: Context) { return this[Context.root] } })
  }
  const events = root.events as unknown as { on(name: string, listener: unknown, options?: unknown): () => void }
  const on = events.on
  events.on = function (name, listener, options) {
    return on.call(this, name, listener, typeof options === 'boolean' ? { prepend: options } : options)
  }
}

const brand = (value: string): string => value

export const brands = Object.freeze({
  CommandDefinitionId: brand,
  CommandId: brand,
  JobId: brand,
  BrowserSessionId: brand,
  ComputerSessionId: brand,
  MessageId: brand,
  ToolCallId: brand,
  LlmAttemptId: brand,
  ProviderRequestId: brand,
  ReasoningEffortId: brand,
  BrowserUseProviderName: brand,
  ComputerUseProviderName: brand,
})

export const agent = Object.freeze({ agentCarrier: (agent: object) => scopeTarget(agent as never, agent as never) })

export const credentials = Object.freeze({
  resolveCredential: async (ctx: { credentials?: { resolve?(ref: string): Promise<unknown> } }, ref: string) => ctx?.credentials?.resolve?.(ref),
  describeCredential: async (ctx: { credentials?: { describe?(ref: string): Promise<unknown> } }, ref: string) => ctx?.credentials?.describe?.(ref),
})

export const llm = Object.freeze({
  normalizeApiKey,
  assertUsableApiKey: (value: unknown): asserts value is string => {
    if (typeof value !== 'string' || normalizeApiKey(value) === undefined) throw new HarnessError('the API key is empty or not printable', 'INVALID_CREDENTIAL')
  },
})

export function isSurfaceEligibleType(type: unknown): boolean {
  return typeof type === 'string' && (
    type === 'message/user'
    || type === 'message/assistant'
    || type === 'tool/call'
    || type === 'tool/result'
  )
}

export function foldSurface(events: readonly unknown[]): readonly unknown[] {
  if (!Array.isArray(events)) return []
  return events.filter((event: any) => event && typeof event === 'object' && isSurfaceEligibleType(event.type))
}

export const sessionSurface = Object.freeze({ foldSurface, isSurfaceEligibleType, deriveEventMessage })

export function settingsNamespace(name: unknown): string {
  if (typeof name !== 'string' || name.trim().length === 0 || name.length > 128) throw new TypeError('settingsNamespace requires a non-empty string')
  return name.trim()
}

export const settings = Object.freeze({
  settingsNamespace,
  installSettingsSection: (_ctx: unknown, namespace: string, _section?: unknown): (() => void) => {
    settingsNamespace(namespace)
    return () => undefined
  },
})

export function parseSkillFrontmatter(markdown: unknown): { frontmatter: Record<string, string>, body: string } {
  if (typeof markdown !== 'string') return { frontmatter: {}, body: '' }
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/.exec(markdown)
  if (!match) return { frontmatter: {}, body: markdown }
  const frontmatter: Record<string, string> = {}
  for (const line of match[1].split(/\r?\n/)) {
    const idx = line.indexOf(':')
    if (idx <= 0) continue
    const key = line.slice(0, idx).trim()
    const val = line.slice(idx + 1).trim().replace(/^["']|["']$/g, '')
    if (key) frontmatter[key] = val
  }
  return { frontmatter, body: match[2] }
}

export const skill = Object.freeze({ parseSkillFrontmatter })

export const subagent = Object.freeze({ STRUCTURED_OUTPUT_TOOL: 'structured_output' })

class ToolActivationError extends HarnessError {
  constructor(message: string) { super(message, 'TOOL_ACTIVATION_FAILED'); this.name = 'ToolActivationError' }
}

class ToolExecutorUnavailableError extends HarnessError {
  constructor(message = 'no tool executor is active') { super(message, 'TOOL_EXECUTOR_UNAVAILABLE'); this.name = 'ToolExecutorUnavailableError' }
}

export const tools = Object.freeze({ HarnessError, ToolActivationError, ToolExecutorUnavailableError })
