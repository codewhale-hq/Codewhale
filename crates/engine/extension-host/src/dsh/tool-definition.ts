import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'
import { normalizePromptSection, type PromptSectionDefinition } from '../shims/prompt.ts'
import { HostUnavailableError, HostUnsupportedError, assertSupportedJsonSchema } from './dsh-tools-compat.js'

const HOST_MODES: ReadonlySet<unknown> = new Set(['bound', 'explicit', 'independent'])
const MAX_TIMER_MS = 2 ** 31 - 1

export function validateDefinition(definition: any) {
  if (!definition || typeof definition !== 'object') throw new TypeError('tool definition must be an object')
  const { name } = definition
  if (typeof name !== 'string' || name.length === 0) throw new TypeError('tool definition needs a name')
  if (typeof definition.execute !== 'function') throw new TypeError(`tool \`${name}\` needs an execute function`)
  if (definition.parameters !== undefined && (typeof definition.parameters !== 'object' || definition.parameters === null)) {
    throw new TypeError(`tool \`${name}\` parameters must be a JSON schema object`)
  }
  if (definition.output !== undefined) {
    if (!definition.output || typeof definition.output !== 'object' || typeof definition.output.render !== 'function') {
      throw new TypeError(`tool \`${name}\` output must declare a schema and render function`)
    }
    assertSupportedJsonSchema(definition.output.schema)
  }
  for (const field of ['when', 'projectContent', 'finalizeContent']) {
    if (definition[field] !== undefined) throw new TypeError(`tool \`${name}\` requires unsupported DSH execution field \`${field}\``)
  }
  if (definition.timeoutMs !== undefined && (typeof definition.timeoutMs !== 'number' || !Number.isFinite(definition.timeoutMs) || definition.timeoutMs <= 0)) {
    throw new TypeError(`tool \`${name}\` timeoutMs must be a finite positive number`)
  }
  if (definition.deferLoading !== undefined && typeof definition.deferLoading !== 'boolean') throw new TypeError(`tool \`${name}\` deferLoading must be boolean`)
  if (definition.host !== undefined && !HOST_MODES.has(definition.host)) {
    throw new TypeError(`tool \`${name}\` host must be 'bound', 'explicit' or 'independent'`)
  }
  if (definition.resolveHost !== undefined && typeof definition.resolveHost !== 'function') throw new TypeError(`tool \`${name}\` resolveHost must be a function`)
  if (definition.origin !== undefined && (typeof definition.origin !== 'object' || definition.origin === null)) throw new TypeError(`tool \`${name}\` origin must be a tool definition`)
  if (definition.guidance !== undefined) guidanceSection(name, definition.guidance, [name])
}

function guidanceSection(name: string, guidance: any, tools: readonly string[]): PromptSectionDefinition {
  if (!guidance || typeof guidance !== 'object' || Array.isArray(guidance)) throw new TypeError(`tool \`${name}\` guidance must be an object`)
  const text = typeof guidance.text === 'function' ? guidance.text([...tools].sort()) : guidance.text
  return normalizePromptSection({ id: guidanceId(name, guidance), text })
}

function guidanceId(name: string, guidance: any): string {
  const section = guidance.section ?? `tool:${name}`
  if (typeof section !== 'string') throw new TypeError(`tool \`${name}\` guidance section must be a string`)
  return section.toLowerCase().replace(/[^a-z0-9_-]/g, '-')
}

interface SharedSection { tools: { name: string, guidance: unknown }[], text: string, dispose: () => void }

export class ToolGuidance<O extends object> {
  private readonly owners = new WeakMap<O, Map<string, SharedSection>>()
  private readonly register: (owner: O, section: PromptSectionDefinition) => () => void

  constructor(register: (owner: O, section: PromptSectionDefinition) => () => void) {
    this.register = register
  }

  add(owner: O, definition: { name: string, guidance?: unknown }): () => void {
    const { name, guidance } = definition
    if (guidance === undefined) return () => undefined
    const sections = this.owners.get(owner) ?? new Map<string, SharedSection>()
    this.owners.set(owner, sections)
    const id = guidanceId(name, guidance)
    const tool = { name, guidance }
    this.render(owner, sections, id, [...(sections.get(id)?.tools ?? []), tool])
    let disposed = false
    return () => {
      if (disposed) return
      disposed = true
      const tools = sections.get(id)?.tools.filter((entry) => entry !== tool)
      if (tools) this.render(owner, sections, id, tools)
    }
  }

  private render(owner: O, sections: Map<string, SharedSection>, id: string, tools: SharedSection['tools']) {
    const current = sections.get(id)
    const latest = tools.at(-1)
    if (!latest) {
      sections.delete(id)
      current?.dispose()
      return
    }
    const section = guidanceSection(latest.name, latest.guidance, tools.map((entry) => entry.name))
    if (current?.text === section.text) {
      current.tools = tools
      return
    }
    current?.dispose()
    sections.set(id, { tools, text: section.text, dispose: this.register(owner, section) })
  }
}

export function assertLocalHost(definition: any, input: unknown, exec: unknown): void {
  if (definition.resolveHost === undefined || definition.host === 'explicit' || definition.host === 'independent') return
  const target = definition.resolveHost(input, exec)
  if (target === undefined) return
  const id = String(target?.id)
  throw definition.host === 'bound' ? new HostUnavailableError(id) : new HostUnsupportedError(definition.name, id)
}

export function startToolTimeout(definition: any): { signal: AbortSignal | undefined, expired: Promise<never>, clear(): void } {
  const { timeoutMs } = definition
  if (timeoutMs === undefined) return { signal: undefined, expired: new Promise<never>(() => undefined), clear: () => undefined }
  const controller = new AbortController()
  let clear = () => undefined as void
  const expired = new Promise<never>((_, reject) => {
    const timer = setTimeout(() => {
      const error = new RpcError(ErrorCode.ExecutionFailed, `tool call timed out after ${timeoutMs}ms`)
      reject(error)
      controller.abort(error)
    }, Math.min(timeoutMs, MAX_TIMER_MS))
    timer.unref()
    clear = () => clearTimeout(timer)
  })
  expired.catch(() => undefined)
  return { signal: controller.signal, expired, clear: () => clear() }
}
