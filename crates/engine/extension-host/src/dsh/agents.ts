import { createHash, randomUUID } from 'node:crypto'
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { isAbsolute, join } from 'node:path'
import type { OwnerRecord, ToolInvocation } from '../root.ts'
import { teamStateRequest } from './webserver.ts'
import { Service } from '@deepseek-ai/cordis'
import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'
import { PERSONA_PREFIX_SECTION } from './dsh-message-compat.js'
import type { AdapterHost, DshAdapter } from './adapters.ts'
import { rootOf } from './cordis-api.ts'

export function teamStorageWorkspace(owner: OwnerRecord, workspace: string) {
  if (!owner.bundledFirstParty || !owner.dataDir || !isAbsolute(owner.dataDir) || !isAbsolute(workspace)) {
    throw new RpcError(ErrorCode.NotAvailable, 'Agent Teams requires a private data directory and an absolute workspace')
  }
  return join(owner.dataDir, 'workspaces', createHash('sha256').update(workspace).digest('hex'))
}

const MEMBER_LABEL = /^agent-teams:[^:]+:.+$/

function memberRecordPath(owner: OwnerRecord, id: string) {
  if (!owner.bundledFirstParty || !owner.dataDir || !isAbsolute(owner.dataDir)) return undefined
  return join(owner.dataDir, 'members', `${createHash('sha256').update(id).digest('hex')}.json`)
}

function rememberMember(owner: OwnerRecord, id: string, session: { header: { parentSession: string, cwd: string } }, label: string, denied: Set<string>) {
  const path = memberRecordPath(owner, id)
  if (!path) return
  mkdirSync(join(path, '..'), { recursive: true })
  writeFileSync(path, JSON.stringify({ id, label, denied: [...denied], parentSession: session.header.parentSession, cwd: session.header.cwd }))
}

function forgetMember(owner: OwnerRecord, id: string) {
  const path = memberRecordPath(owner, id)
  if (path) rmSync(path, { force: true })
}

function rememberedMember(owner: OwnerRecord, id: string, parent: any) {
  const path = memberRecordPath(owner, id)
  if (!path) return undefined
  let record: any
  try { record = JSON.parse(readFileSync(path, 'utf8')) }
  catch { return undefined }
  if (!record || record.id !== id || typeof record.label !== 'string' || !MEMBER_LABEL.test(record.label)
    || record.parentSession !== parent?.id || record.cwd !== parent?.session?.header?.cwd) return undefined
  if (record.denied !== undefined && (!Array.isArray(record.denied)
    || record.denied.some((tool: unknown) => typeof tool !== 'string' || !tool))) {
    throw new RpcError(ErrorCode.NotAvailable, 'Cannot restore the saved team member permissions')
  }
  return { label: record.label as string, denied: (record.denied ?? []) as string[] }
}

export const HOST_PROMPT_QUEUE = Symbol.for('dsh.subagent.queuePrompt')
export const HOST_PROMPT_DELIVER = Symbol.for('dsh.subagent.deliverPrompt')

const SPAWN_PROVIDER = Object.freeze({
  name: 'spawn',
  inheritsParentContext: false,
  continuable: true,
  capabilities: Object.freeze({ persona: true, toolFilter: true, agentOptions: true, agentPreset: false, depthLimit: true }),
})
const FORK_PROVIDER = Object.freeze({
  name: 'fork',
  inheritsParentContext: true,
  continuable: true,
  capabilities: Object.freeze({ persona: true, toolFilter: true, agentOptions: true, agentPreset: false, depthLimit: true }),
})
const PERSONA_ORDER = 0

function plain(value: unknown, allowed: string[], what: string): Record<string, unknown> {
  if (value === null || typeof value !== 'object' || Array.isArray(value)
    || ![Object.prototype, null].includes(Object.getPrototypeOf(value))) throw new RpcError(ErrorCode.InvalidParams, `expected a plain ${what} object`)
  const result: Record<string, unknown> = Object.create(null)
  for (const key of Reflect.ownKeys(value)) {
    const descriptor = Object.getOwnPropertyDescriptor(value, key)!
    if (typeof key !== 'string' || !allowed.includes(key) || !('value' in descriptor)) throw new RpcError(ErrorCode.NotAvailable, `unsupported ${what} property ${String(key)}`)
    if (descriptor.value !== undefined) result[key] = descriptor.value
  }
  return result
}

function promptText(content: unknown): string {
  if (typeof content === 'string') {
    if (content.trim().length === 0) throw new RpcError(ErrorCode.InvalidParams, 'prompt must be non-empty text')
    return content
  }
  if (!Array.isArray(content) || content.length === 0) throw new RpcError(ErrorCode.InvalidParams, 'prompt must be a non-empty content array')
  return content.map((block: unknown) => {
    const item = plain(block, ['type', 'text'], 'prompt block')
    if (item.type !== 'text' || typeof item.text !== 'string') throw new RpcError(ErrorCode.NotAvailable, 'only text prompt blocks are supported')
    return item.text
  }).join('')
}

function checkChildId(childId: unknown): string {
  if (typeof childId !== 'string' || !/^[A-Za-z0-9_.:-]{1,128}$/.test(childId)) {
    throw new RpcError(ErrorCode.InvalidParams, 'childId must be 1-128 letters, digits, or _.:-')
  }
  return childId
}

async function deliverSubagentPrompt(
  host: AdapterHost,
  ctx: unknown,
  parent: unknown,
  childId: unknown,
  content: unknown,
  mode: 'queue' | 'steer' | 'followup' | 'message',
  signal?: unknown,
  restart?: (request: Record<string, unknown>, denied: string[]) => Promise<{ messageId: string }>,
): Promise<string> {
  const owner = host.ownerOf(ctx)
  const id = checkChildId(childId)
  const prompt = promptText(content)
  if (signal !== undefined && !(signal instanceof AbortSignal)) {
    throw new RpcError(ErrorCode.InvalidParams, 'signal must be an AbortSignal')
  }
  const invocation = host.liveInvocation(ctx)
  if (!invocation || invocation.agent === undefined || (parent !== undefined && parent !== invocation.agent)) {
    throw new RpcError(ErrorCode.NotAvailable, 'subagent delivery requires the exact live calling agent as parent')
  }
  if (invocation.owner !== owner) throw new RpcError(ErrorCode.NotAvailable, 'subagents service owner is no longer current')
  if (invocation.delegated || invocation.subagentTicket === undefined) {
    throw new RpcError(ErrorCode.NotAvailable, 'child delivery is only available to a root tool invocation')
  }
  assertChildParent(invocation, id)
  const child = children.get(invocation.owner)?.get(id)
  const assignment = child && assignmentId(prompt)
  if (assignment && child?.openAttempt) {
    throw new RpcError(ErrorCode.Refused, 'Reassign the unfinished task before starting another attempt')
  }
  const combined = signal === undefined ? invocation.signal : AbortSignal.any([invocation.signal, signal])
  combined.throwIfAborted()
  const saved = !child && restart ? rememberedMember(invocation.owner, id, invocation.agent) : undefined
  if (saved && restart) {
    const activation = await restart({
      provider: 'spawn', label: saved.label, childId: id, delivery: 'parent',
      request: { parent: invocation.agent, prompt: content },
      ...(signal === undefined ? {} : { signal }),
    }, saved.denied)
    return activation.messageId
  }
  const receipt = await host.rpc.request<any>('subagent/prompt', {
    owner: invocation.owner.ref,
    ticket: invocation.subagentTicket,
    child_id: id,
    prompt,
    mode,
  }, combined)
  if (receipt === null || typeof receipt !== 'object' || typeof receipt.message_id !== 'string') {
    throw new RpcError(ErrorCode.Internal, 'invalid subagent prompt receipt')
  }
  if (child) child.stopped = false
  if (child && assignment) child.openAttempt = assignment
  if (child) trackTeamMail(child, prompt)
  activeFor(invocation).add(id)
  return receipt.message_id
}

type ChildSetup = (childCtx: any) => () => void
type PreStep = (payload: any, next: () => Promise<any>) => Promise<any>
function assignmentId(prompt: string) {
  if (!prompt.startsWith('AgentTeams automatic task assignment from the shared task list.')) return undefined
  const id = [...prompt.matchAll(/^Attempt id: (\S+)$/gm)].at(-1)?.[1]
  if (!id) throw new RpcError(ErrorCode.InvalidParams, 'Team task is missing its attempt ID')
  return id
}

export function recordTeamAttempt(owner: OwnerRecord, id: string, result: unknown) {
  const child = children.get(owner)?.get(id)
  if (!child || child.stopped || !result || typeof result !== 'object' || !('status' in result)
    || !('attempt_id' in result) || typeof result.attempt_id !== 'string') return
  if (result.status === 'claimed' || result.status === 'in_progress') {
    child.openAttempt = result.attempt_id
  } else if (result.attempt_id === child.openAttempt
    && (result.status === 'completed' || result.status === 'failed' || result.status === 'cancelled')) {
    child.openAttempt = undefined
  }
}

function trackTeamMail(child: ChildRecord, prompt: string) {
  if (prompt.startsWith('AgentTeams inbox receipt: ')) child.mail.add(prompt)
}

export function teamMailForStep(owner: OwnerRecord, id: string) {
  const child = children.get(owner)?.get(id)
  if (!child?.mail.size) return undefined
  const mail = [...child.mail]
  const messages = mail.map(text => ({
    role: 'user', source: { kind: 'agent-teams' }, content: [{ type: 'text', text }],
  }))
  return {
    messages,
    discard() {
      for (const prompt of mail) child.mail.delete(prompt)
    },
    acknowledgeStatus(value: unknown) {
      if (!value || typeof value !== 'object' || !('member_inbox' in value) || !Array.isArray(value.member_inbox)) return
      for (const message of value.member_inbox) {
        if (!message || typeof message.from !== 'string' || typeof message.content !== 'string') continue
        const match = mail.find(prompt => {
          if (!child.mail.has(prompt)) return false
          const body = prompt.slice(prompt.indexOf('\n\n') + 2)
          const sender = 'AgentTeams message from ' + message.from
          const split = body.indexOf('\n\n')
          return (body.startsWith(sender + ':') || body.startsWith(sender + ' for task '))
            && split >= 0 && body.slice(split + 2) === message.content
        })
        if (match) child.mail.delete(match)
      }
    },
    admitted(decision: unknown[]) {
      if (decision.length !== mail.length) return false
      if (!messages.every((message, i) => {
        if (decision[i] === message) return false
        const body = (decision[i] as typeof message | undefined)?.content
        const prompt = mail[i]!
        const separator = prompt.indexOf('\n\n')
        return separator >= 0 && body?.length === 1 && body[0]?.type === 'text'
          && body[0].text === prompt.slice(separator + 2)
      })) return false
      this.discard()
      return true
    },
  }
}

type ChildRecord = {
  mail: Set<string>
  stopped: boolean
  openAttempt: string | undefined
  session: ReturnType<typeof memberSession>
  steps: Set<PreStep>
  disposers: Set<() => void>
}
const children = new WeakMap<OwnerRecord, Map<string, ChildRecord>>()
const activeMembers = new WeakMap<ToolInvocation, Set<string>>()

function activeFor(invocation: ToolInvocation) {
  let active = activeMembers.get(invocation)
  if (!active) {
    active = new Set(invocation.teamActiveMembers)
    activeMembers.set(invocation, active)
  }
  return active
}

function memberSession(parent: any, id: string, label: string) {
  const { cwd, version } = parent.session.header
  const config = Object.freeze({ ...parent.options })
  const data = Object.freeze({ mode: 'continuable', label, agentProvider: config.provider, agentModel: config.model })
  const events = Object.freeze([Object.freeze({ type: 'subagent/start', data })])
  const header = Object.freeze({ id, parentSession: parent.id, origin: 'subagent', delegationDepth: 1, cwd, version })
  return Object.freeze({ id, header, events, ownEvents: () => events, requestHeader: () => ({ ...header, config }) })
}

export function bundledChildSession(owner: OwnerRecord, id: string) {
  return children.get(owner)?.get(id)?.session
}

function assertChildParent(invocation: ToolInvocation, id: string) {
  const session = bundledChildSession(invocation.owner, id)
  const parent = invocation.agent as any
  if (session && (session.header.parentSession !== parent.id || session.header.cwd !== parent.session.header.cwd)) {
    throw new RpcError(ErrorCode.NotAvailable, 'team member belongs to another captain or workspace')
  }
}

export async function runBundledPreStep(
  owner: OwnerRecord,
  payload: { agent: { id: string }, messages: unknown[], turn: string, signal: AbortSignal },
  next: () => Promise<any>,
): Promise<any> {
  const child = children.get(owner)?.get(payload.agent.id)
  if (!child || child.steps.size === 0) return { kind: 'reject' }
  const steps = child.steps.values()
  async function advance(): Promise<any> {
    payload.signal.throwIfAborted()
    if (children.get(owner)?.get(payload.agent.id) !== child) return { kind: 'reject' }
    const step = steps.next()
    return step.done ? next() : step.value(payload, advance)
  }
  return advance()
}

function retireChild(owner: OwnerRecord, id: string, forget = true) {
  if (forget) forgetMember(owner, id)
  const child = children.get(owner)?.get(id)
  if (!child) return
  children.get(owner)!.delete(id)
  for (const dispose of child.disposers) dispose()
}

export function clearCaptainChildrenState(owner: OwnerRecord, captain: string, cwd: string) {
  const records = children.get(owner)
  if (!records) return
  for (const child of records.values()) {
    if (child.session.header.parentSession === captain && child.session.header.cwd === cwd) {
      child.stopped = true
      child.openAttempt = undefined
      child.mail.clear()
    }
  }
}

export function retireCaptainChildren(owner: OwnerRecord, captain: string, cwd: string) {
  const records = children.get(owner)
  if (!records) return
  for (const [id, child] of [...records.entries()]) {
    if (child.session.header.parentSession === captain && child.session.header.cwd === cwd) {
      retireChild(owner, id)
    }
  }
}

export function createBundledSubagentsView(host: AdapterHost, ctx: any): Record<PropertyKey, unknown> {
  const setups = new Set<ChildSetup>()
  const startActivation = (request: any, savedDenied?: string[]) => startChild(host, ctx, request, { setups, ...(savedDenied && { savedDenied }) })
  const provider = Object.freeze({ ...SPAWN_PROVIDER, prepareContinuable: startActivation })
  const providers = Object.freeze(['spawn'])
  return {
    getProvider(name: unknown) {
      return name === 'spawn' ? provider : undefined
    },
    listProviders() { return providers },
    list() { return providers },
    startActivation,
    async followup(parent: unknown, childId: unknown, content: unknown, options?: { signal?: AbortSignal }) {
      return deliverSubagentPrompt(host, ctx, parent, childId, content, 'followup', options?.signal, startActivation)
    },
    async sendMessage(sender: unknown, targetId: unknown, content: unknown, options?: { signal?: AbortSignal }) {
      return deliverSubagentPrompt(host, ctx, sender, targetId, content, 'message', options?.signal, startActivation)
    },
    async [HOST_PROMPT_QUEUE](parent: unknown, childId: unknown, content: unknown, _source: unknown, signal?: AbortSignal) {
      return deliverSubagentPrompt(host, ctx, parent, childId, content, 'queue', signal, startActivation)
    },
    async [HOST_PROMPT_DELIVER](parent: unknown, childId: unknown, content: unknown, _source: unknown, signal?: AbortSignal, delivery?: unknown) {
      const mode = delivery === 'steer' ? 'steer' : 'queue'
      return deliverSubagentPrompt(host, ctx, parent, childId, content, mode, signal, startActivation)
    },
    registerContinuableSetup(setup: ChildSetup) {
      const owner = host.ownerOf(ctx)
      if (!owner?.bundledFirstParty) throw new RpcError(ErrorCode.NotAvailable, 'registerContinuableSetup requires a bundled plugin owner')
      if (typeof setup !== 'function') throw new RpcError(ErrorCode.InvalidParams, 'expected a continuable setup function')
      setups.add(setup)
      return () => {
        setups.delete(setup)
        for (const id of [...(children.get(owner)?.keys() ?? [])]) retireChild(owner, id, false)
      }
    },
    async drainChildren(parent: unknown, ids: unknown) {
      const owner = host.ownerOf(ctx)
      const invocation = host.liveInvocation(ctx)
      if (!invocation || invocation.agent === undefined || (parent !== undefined && parent !== invocation.agent)) {
        throw new RpcError(ErrorCode.NotAvailable, 'drainChildren requires the exact live calling agent as parent')
      }
      if (invocation.owner !== owner) throw new RpcError(ErrorCode.NotAvailable, 'subagents service owner is no longer current')
      if (invocation.teamControl?.action === 'halt' && parent === invocation.agent && Array.isArray(ids)) {
        const checked = ids.map(checkChildId)
        invocation.teamControl.drain(checked)
        for (const childId of checked) {
          const child = children.get(invocation.owner)?.get(childId)
          if (child) {
            child.stopped = true
            child.openAttempt = undefined
            child.mail.clear()
          }
        }
        return
      }
      if (invocation.delegated || invocation.subagentTicket === undefined) {
        throw new RpcError(ErrorCode.NotAvailable, 'drainChildren is only available to a root tool invocation')
      }
      if (!Array.isArray(ids)) throw new RpcError(ErrorCode.InvalidParams, 'ids must be an array')
      for (const rawId of ids) {
        const childId = checkChildId(rawId)
        assertChildParent(invocation, childId)
        const receipt = await host.rpc.request<{ retained?: boolean }>('subagent/dispose', {
          owner: invocation.owner.ref,
          ticket: invocation.subagentTicket,
          child_id: childId,
        }, invocation.signal)
        activeFor(invocation).delete(childId)
        const child = children.get(invocation.owner)?.get(childId)
        if (!receipt?.retained) {
          retireChild(invocation.owner, childId)
          await stopSession(host, ctx, childId)
        } else if (child) {
          child.openAttempt = undefined
          child.mail.clear()
        }
      }
    },
    drainContinuableChildren(this: any, parent: unknown, ids: unknown) {
      return this.drainChildren(parent, ids)
    },
  }
}

interface ChildStart {
  setups?: Set<ChildSetup>
  savedDenied?: string[]
  prepare?: (agent: unknown) => unknown
}

const childNames = new WeakMap<ToolInvocation, Set<string>>()

function claimChildName(invocation: ToolInvocation, requested: unknown): string {
  const taken = childNames.get(invocation) ?? new Set<string>()
  childNames.set(invocation, taken)
  let name = requested
  if (name === undefined) {
    let ordinal = 1
    while (taken.has(`agent-${ordinal}`)) ordinal++
    name = `agent-${ordinal}`
  }
  if (typeof name !== 'string' || !/^[a-z][a-z0-9-]{0,31}$/.test(name) || name === 'lead') {
    throw new RpcError(ErrorCode.InvalidParams, 'child name must be 1-32 lower-case letters, digits or hyphens, start with a letter, and not be `lead`')
  }
  if (taken.has(name)) throw new RpcError(ErrorCode.InvalidParams, `child name ${name} is already in use`)
  taken.add(name)
  return name
}

function activationRequest(input: Record<string, unknown>): Record<string, unknown> {
  const nested = input.request !== undefined
  const source = nested ? plain(input.request, ['parent', 'prompt', 'agentOptions', 'maxDepth'], 'spawn request') : input
  if (nested && ['parent', 'prompt', 'agentOptions', 'maxDepth'].some(key => input[key] !== undefined)) {
    throw new RpcError(ErrorCode.InvalidParams, 'give the child task once: inside `request` or beside `provider`')
  }
  const { maxDepth } = source
  if (maxDepth !== undefined && (!Number.isSafeInteger(maxDepth) || (maxDepth as number) < 0)) {
    throw new RpcError(ErrorCode.InvalidParams, 'maxDepth must be a non-negative integer')
  }
  if (maxDepth === 0) throw new RpcError(ErrorCode.Refused, 'maxDepth 0 does not allow a child agent')
  return source
}

async function stopSession(host: AdapterHost, ctx: any, sessionId: string): Promise<void> {
  const owner = host.ownerOf(ctx)
  const request = Object.freeze({ sessionId, sessionIds: Object.freeze([sessionId]) })
  await Promise.all(ownerListeners(host, ctx, owner, 'workspace/session-stop').map(async (callback) => {
    try {
      await callback(request)
    } catch (error) {
      host.log('warn', `workspace/session-stop listener failed: ${error instanceof Error ? error.message : String(error)}`, owner)
    }
  }))
}

function ownerListeners(host: AdapterHost, ctx: any, owner: OwnerRecord | undefined, name: string): Function[] {
  return (rootOf(ctx)?.events?._hooks?.[name] ?? [])
    .filter((hook: any) => hook.ctx !== undefined && host.ownerOf(hook.ctx) === owner)
    .map((hook: any) => hook.callback)
}

async function childResult(host: AdapterHost, call: ToolInvocation, childId: string) {
  const value = await host.rpc.request<any>('subagent/result', { owner: call.owner.ref, ticket: call.subagentTicket, child_id: childId }, call.signal)
  if (value === null || typeof value !== 'object' || typeof value.stop_reason !== 'string' || !Array.isArray(value.output)) {
    throw new RpcError(ErrorCode.Internal, 'invalid child result receipt')
  }
  return Object.freeze({
    stopReason: value.stop_reason as string,
    output: Object.freeze(value.output.map((block: any) => Object.freeze({ type: 'text', text: String(block.text) }))),
    ...(value.omitted_blocks > 0 ? { diagnostic: `${value.omitted_blocks} non-text output block(s) are not supported` } : {}),
  })
}

async function startChild(host: AdapterHost, ctx: any, request: any, { setups, savedDenied, prepare }: ChildStart = {}) {
  const owner = host.ownerOf(ctx)
  const input = plain(request, ['provider', 'label', 'name', 'childId', 'request', 'parent', 'prompt', 'agentOptions', 'maxDepth', 'signal', 'delivery'], 'activation')
  if (input.provider !== 'spawn' && input.provider !== 'fork') throw new RpcError(ErrorCode.NotAvailable, 'only the spawn and fork providers are available')
  const spawn = activationRequest(input)
  const options = spawn.agentOptions === undefined ? {} : plain(spawn.agentOptions, setups ? ['model', 'provider', 'reasoningEffort'] : ['model'], 'agentOptions')
  if (options.model !== undefined && typeof options.model !== 'string') throw new RpcError(ErrorCode.InvalidParams, 'agentOptions.model must be a string')
  const delivery = input.delivery === undefined ? 'parent' : input.delivery
  if (delivery !== 'caller' && delivery !== 'parent') throw new RpcError(ErrorCode.InvalidParams, 'delivery must be caller or parent')
  const childId = checkChildId(input.childId === undefined ? randomUUID() : input.childId)
  const prompt = promptText(spawn.prompt)
  if (input.signal !== undefined && !(input.signal instanceof AbortSignal)) throw new RpcError(ErrorCode.InvalidParams, 'signal must be an AbortSignal')
  const invocation = host.liveInvocation(ctx)
  if (!invocation || invocation.agent === undefined || spawn.parent !== invocation.agent) {
    throw new RpcError(ErrorCode.NotAvailable, 'startActivation requires the exact live calling agent as parent')
  }
  if (invocation.owner !== owner) throw new RpcError(ErrorCode.NotAvailable, 'subagents service owner is no longer current')
  if (invocation.delegated || invocation.subagentTicket === undefined) throw new RpcError(ErrorCode.NotAvailable, 'child agents are only available to a root tool invocation')
  const signal = input.signal === undefined ? invocation.signal : AbortSignal.any([invocation.signal, input.signal as AbortSignal])
  signal.throwIfAborted()
  let member: ChildRecord | undefined
  if (setups) {
    const parent = invocation.agent as any
    if (!owner?.bundledFirstParty || input.provider !== 'spawn' || delivery !== 'parent'
      || typeof input.label !== 'string' || !MEMBER_LABEL.test(input.label)) {
      throw new RpcError(ErrorCode.NotAvailable, 'expected a bundled Agent Teams spawn with parent delivery')
    }
    if (Object.keys(options).some(key => options[key] !== parent.options?.[key])) {
      throw new RpcError(ErrorCode.NotAvailable, 'team members must use the approved parent model route')
    }
    if (children.get(owner)?.has(childId)) throw new RpcError(ErrorCode.InvalidParams, 'member already exists')
    member = { mail: new Set(), stopped: false, openAttempt: assignmentId(prompt), session: memberSession(parent, childId, input.label), steps: new Set(), disposers: new Set() }
    trackTeamMail(member, prompt)
  }
  let persona: string | undefined
  const denied = new Set<string>()
  let open = true
  const sealed = () => { if (!open) throw new RpcError(ErrorCode.NotAvailable, 'the child creation window has closed') }
  const child = Object.freeze({
    id: childId,
    ...(member && { session: member.session }),
    ctx: Object.freeze({
      ...(member && {
        on(name: string, callback: PreStep) {
          sealed()
          if (name !== 'agent/pre-step') {
            if (['agent/error', 'agent/request-finish', 'agent/request-error', 'session/event'].includes(name)) return () => undefined
            throw new RpcError(ErrorCode.NotAvailable, 'unsupported child lifecycle event')
          }
          member!.steps.add(callback)
          return () => member!.steps.delete(callback)
        },
      }),
      systemPrompt: Object.freeze({
        getSectionOrder(name: unknown) {
          sealed()
          if (name !== 'DEPLOYMENT_PERSONA_PREFIX') throw new RpcError(ErrorCode.NotAvailable, 'only the deployment persona slot is available')
          return PERSONA_ORDER
        },
        section(section: unknown) {
          sealed()
          const value = plain(section, ['name', 'order', 'text'], 'system prompt section')
          if (value.name !== PERSONA_PREFIX_SECTION || value.order !== PERSONA_ORDER || typeof value.text !== 'string') {
            throw new RpcError(ErrorCode.NotAvailable, 'only the child deployment persona section is supported')
          }
          if (persona !== undefined) throw new RpcError(ErrorCode.InvalidParams, 'the child persona is already set')
          if (Buffer.byteLength(value.text) > 32 * 1024) throw new RpcError(ErrorCode.InvalidParams, 'child persona exceeds 32768 bytes')
          persona = value.text
          return () => undefined
        },
      }),
      tools: Object.freeze({
        restrict(filter: unknown) {
          sealed()
          const value = plain(filter, ['deny'], 'tool filter')
          if (!Array.isArray(value.deny) || value.deny.some(name => typeof name !== 'string' || name === '')) throw new RpcError(ErrorCode.InvalidParams, 'deny must be a list of tool names')
          for (const name of value.deny as string[]) denied.add(name)
          return () => undefined
        },
        guard() {
          sealed()
          throw new RpcError(ErrorCode.NotAvailable, 'child tools.guard is not supported; use child.ctx.tools.restrict({ deny }) or root ctx.tools.guard')
        },
      }),
    }),
  })
  const name = claimChildName(invocation, input.name)
  const listeners = ownerListeners(host, ctx, owner, 'agent/created')
  const call = invocation
  const rpc = (method: string, params: Record<string, unknown>, abort: AbortSignal) =>
    host.rpc.request<any>(method, { owner: call.owner.ref, ticket: call.subagentTicket, child_id: childId, ...params }, abort)
  let started
  try {
    if (member && setups) {
      const records = children.get(call.owner) ?? new Map<string, ChildRecord>()
      children.set(call.owner, records)
      records.set(childId, member)
      const childCtx = Object.create(child.ctx, { agent: { value: child, enumerable: true } })
      for (const setup of setups) member.disposers.add(setup(childCtx))
      if (!persona || !denied.size || !member.steps.size) {
        throw new RpcError(ErrorCode.NotAvailable, 'Agent Teams did not install the required member policy')
      }
      for (const tool of savedDenied ?? []) denied.add(tool)
      denied.add('agent')
    }
    await prepare?.(child)
    await Promise.all(listeners.map(async (callback: Function) => callback({ agent: child })))
    open = false
    signal.throwIfAborted()
    const memberName = member ? (input.label as string).replace(/^agent-teams:[^:]+:/, '').trim() : ''
    started = await rpc('subagent/start', {
      prompt,
      ...(memberName && Buffer.byteLength(memberName) <= 256 && !/\p{Cc}/u.test(memberName) && { member_name: memberName }),
      ...(member || options.model === undefined ? {} : { model: options.model }),
      ...(persona === undefined ? {} : { persona }),
      denied_tools: [...denied],
      delivery,
    }, signal)
    if (started === null || typeof started !== 'object' || started.child_id !== childId || typeof started.message_id !== 'string') {
      throw new RpcError(ErrorCode.Internal, 'invalid child activation receipt')
    }
  } catch (error) {
    childNames.get(call)?.delete(name)
    if (member) retireChild(call.owner, childId, false)
    throw error
  } finally {
    open = false
  }
  if (member) {
    rememberMember(call.owner, childId, member.session, input.label as string, denied)
    activeFor(call).add(childId)
  }
  let result: ReturnType<typeof childResult> | undefined
  let disposed: Promise<void> | undefined
  return Object.freeze({
    childId,
    name,
    messageId: started.message_id,
    get result() {
      result ??= childResult(host, call, childId)
      return result
    },
    dispose() {
      disposed ??= rpc('subagent/dispose', {}, call.signal).then(() => {
        if (member) retireChild(call.owner, childId)
        return stopSession(host, ctx, childId)
      })
      return disposed
    },
  })
}

function defineSubagents(host: AdapterHost): new (ctx: any) => Service {
  class SubagentsShim extends Service {
    constructor(ctx: any) { super(ctx, 'subagents') }
    getProvider(name: unknown) {
      if (name === 'spawn') return SPAWN_PROVIDER
      if (name === 'fork') return FORK_PROVIDER
      return undefined
    }
    listProviders() { return Object.freeze(['spawn', 'fork']) }
    startActivation(request: any) { return startChild(host, this.ctx, request) }
  }
  Object.freeze(SubagentsShim.prototype)
  return SubagentsShim
}

async function createAgent(host: AdapterHost, ctx: any, options: unknown) {
  const input = plain(options, ['sessionId', 'meta', 'agentOptions', 'setup', 'signal'], 'agent creation')
  const meta = input.meta === undefined ? {} : plain(input.meta, ['cwd', 'parentSession', 'origin', 'delegationDepth'], 'agent metadata')
  const agentOptions = input.agentOptions === undefined ? undefined : plain(input.agentOptions, ['model'], 'agentOptions')
  if (input.setup !== undefined && typeof input.setup !== 'function') throw new RpcError(ErrorCode.InvalidParams, 'setup must be a function')
  if (input.signal !== undefined && !(input.signal instanceof AbortSignal)) throw new RpcError(ErrorCode.InvalidParams, 'signal must be an AbortSignal')
  const id = checkChildId(input.sessionId === undefined ? randomUUID() : input.sessionId)
  const invocation = host.liveInvocation(ctx)
  const parent = invocation?.agent as any
  if (!invocation || parent === undefined || invocation.delegated || invocation.subagentTicket === undefined) {
    throw new RpcError(ErrorCode.NotAvailable, 'agents.create is only available to a root tool invocation')
  }
  if (invocation.owner.bundledFirstParty) throw new RpcError(ErrorCode.NotAvailable, 'bundled plugins start children through subagents.startActivation')
  const cwd = parent.session.header.cwd
  for (const [key, expected] of Object.entries({ cwd, parentSession: parent.id, origin: 'subagent', delegationDepth: 1 })) {
    if (meta[key] !== undefined && meta[key] !== expected) {
      throw new RpcError(ErrorCode.NotAvailable, `agents.create starts a child of the calling agent in its workspace; ${key} must be omitted or ${JSON.stringify(expected)}`)
    }
  }
  ;(input.signal as AbortSignal | undefined)?.throwIfAborted()
  const setup = input.setup as ((agentCtx: unknown, agent: unknown) => unknown) | undefined
  let activation: Awaited<ReturnType<typeof startChild>> | undefined
  let deliveries: Promise<unknown> = Promise.resolve()
  let pending = 0
  let closed = false
  const send = (message: unknown, mode: 'followup' | 'steer') => {
    if (closed) throw new RpcError(ErrorCode.NotAvailable, 'the agent is disposed')
    const content = message !== null && typeof message === 'object' && !Array.isArray(message) ? (message as { content?: unknown }).content : message
    promptText(content)
    pending++
    deliveries = deliveries.then(async () => {
      if (activation) {
        await deliverSubagentPrompt(host, ctx, parent, id, content, mode)
        return
      }
      activation = await startChild(host, ctx, {
        provider: 'spawn', childId: id, delivery: 'caller',
        ...(input.signal === undefined ? {} : { signal: input.signal }),
        request: { parent, prompt: content, ...(agentOptions && { agentOptions }) },
      }, setup ? { prepare: (child: any) => setup(child.ctx, child) } : {})
    })
    deliveries.catch((error) => host.log('warn', `agent ${id} did not receive a message: ${error instanceof Error ? error.message : String(error)}`, invocation.owner))
  }
  const settled = async () => {
    for (let seen = -1; seen !== pending;) {
      seen = pending
      await deliveries
      if (activation) await childResult(host, invocation, id)
    }
  }
  const header = Object.freeze({ id, cwd, parentSession: parent.id, origin: 'subagent', delegationDepth: 1 })
  const agent = Object.freeze({
    id,
    session: Object.freeze({ id, header }),
    options: Object.freeze({ ...agentOptions }),
    followup: (message: unknown) => send(message, 'followup'),
    steer: (message: unknown) => send(message, 'steer'),
    whenIdle: settled,
  })
  let disposal: Promise<void> | undefined
  return Object.freeze({
    agent,
    dispose() {
      closed = true
      disposal ??= deliveries.catch(() => undefined).then(() => activation?.dispose())
      return disposal
    },
  })
}

function defineAgents(host: AdapterHost): new (ctx: any) => Service {
  class AgentsShim extends Service {
    constructor(ctx: any) { super(ctx, 'agents') }
    list() {
      const invocation = host.liveInvocation(this.ctx)
      return invocation?.agent ? [invocation.agent] : []
    }
    get(id: unknown) {
      const invocation = host.liveInvocation(this.ctx)
      if (typeof id !== 'string') return undefined
      if (!invocation?.agent) {
        const request = teamStateRequest(host.ownerOf(this.ctx))
        if (!request?.active.has(id)) return undefined
        const member = bundledChildSession(request.owner, id)
        if (member?.header.parentSession === request.captain
          && member.header.cwd === teamStorageWorkspace(request.owner, request.workspace)) {
          return Object.freeze({ id, status: 'running' })
        }
        return undefined
      }
      const agent = invocation.agent as any
      if (agent.id === id) return invocation.agent
      if (!invocation.delegated && invocation.owner.bundledFirstParty && activeFor(invocation).has(id)) {
        const session = bundledChildSession(invocation.owner, id)
        if (session?.header.parentSession === agent.id && session?.header.cwd === agent.session.header.cwd) {
          return Object.freeze({ id, session, status: 'running' })
        }
      }
      return undefined
    }
    async create(options: unknown = {}) { return createAgent(host, this.ctx, options) }
  }
  Object.freeze(AgentsShim.prototype)
  return AgentsShim
}

export const DSH_AGENT_ADAPTERS: readonly DshAdapter[] = Object.freeze([
  { service: 'subagents', define: defineSubagents },
  { service: 'agents', define: defineAgents },
])
