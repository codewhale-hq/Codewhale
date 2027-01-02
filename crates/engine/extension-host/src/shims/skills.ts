/** Reviewed bundle roots contribute to Rust's existing skill catalog. */
import { Service } from '@deepseek-ai/cordis'
import type { RpcPeer } from '../rpc.ts'
import type { CommandsHost, NormalizedCommand } from './commands.ts'
import { OwnedRegistrations, type OwnedEntry, type OwnerBase } from './owned.ts'

export const MAX_SKILL_ROOTS_PER_OWNER = 8
export const MAX_SKILL_ROOTS_PER_HOST = 64
export interface SkillRootDefinition { readonly path: string }
export interface LocalSkillRoot<O extends OwnerBase = OwnerBase> extends OwnedEntry<O> {}

export function normalizeSkillRoot(value: unknown): SkillRootDefinition {
  if (typeof value !== 'object' || value === null || Array.isArray(value)
    || Object.keys(value).some(key => key !== 'path')) throw new TypeError('skill root supports only path')
  const { path } = value as { path?: unknown }
  if (typeof path !== 'string' || !path || Buffer.byteLength(path, 'utf8') > 512
    || /[\\:\u0000-\u001f\u007f-\u009f]/u.test(path)
    || path.split('/').some(part => !part || part === '.' || part === '..')) {
    throw new TypeError('skill root path must be a bounded bundle-relative path with normal slash-separated components')
  }
  return Object.freeze({ path })
}

export class SkillRoots<O extends OwnerBase> {
  private readonly registrations: OwnedRegistrations<O, LocalSkillRoot<O>>
  private readonly owners = new Map<O, Map<string, () => void>>()
  private count = 0
  constructor(rpc: RpcPeer, ownedBy: (owner: O) => Map<number, LocalSkillRoot<O>>, warn: (message: string, owner: O) => void) {
    this.registrations = new OwnedRegistrations(rpc, 'skill_root', ownedBy, warn)
  }
  register(owner: O, definition: SkillRootDefinition): () => void {
    if (owner.state !== 'activating' && owner.state !== 'active') throw new Error('skill owner is not live')
    const { path } = normalizeSkillRoot(definition)
    const roots = this.owners.get(owner) ?? new Map<string, () => void>()
    if (roots.has(path)) throw new Error('skill root is already registered; dispose it before registering it again')
    if (roots.size >= MAX_SKILL_ROOTS_PER_OWNER || this.count >= MAX_SKILL_ROOTS_PER_HOST) throw new RangeError('skill root owner or host registration limit reached')
    const undo = this.registrations.add({ owner, name: path, disposed: false }, { name: path, description: '' })
    const dispose = () => {
      if (roots.get(path) !== dispose) return
      roots.delete(path)
      this.count--
      if (!roots.size) this.owners.delete(owner)
      undo()
    }
    roots.set(path, dispose)
    this.owners.set(owner, roots)
    this.count++
    return dispose
  }
  forget(owner: O) {
    for (const dispose of [...(this.owners.get(owner)?.values() ?? [])]) dispose()
    this.registrations.forget(owner)
  }
}

interface Candidate {
  name: string
  invocation: { userInvocable: boolean }
  provider: string
}

interface Lookup {
  cwd?: string
  signal: AbortSignal
}

interface Provider {
  name: string
  list(options: Lookup): Promise<Candidate[] | { candidates: Candidate[], complete: boolean }>
  get(candidate: Candidate, options: Lookup): Promise<(Candidate & { content: string }) | undefined>
}

type ProviderFactory = (control: { signal: AbortSignal, invalidate(): void }) => Provider

function previewCommand(provider: Provider, lifetime: AbortSignal, revision: () => number): NormalizedCommand {
  const name = provider?.name
  if (typeof name !== 'string' || !/^[a-z][a-z0-9_-]{0,56}$/.test(name) || name === 'runtime'
    || typeof provider.list !== 'function' || typeof provider.get !== 'function') {
    throw new TypeError('skills.registerProvider requires a named provider with list and get')
  }
  const visible = (item?: Candidate) => item?.invocation?.userInvocable === true && item.provider === name
    && typeof item.name === 'string' && /^[a-z0-9][a-z0-9-]{0,63}$/.test(item.name)
  return {
    name: 'skills-' + name,
    description: 'List or preview a skill from ' + name,
    argumentHint: '[skill-name]',
    async handler(call) {
      const signal = AbortSignal.any([lifetime, call.signal])
      const options: Lookup = { signal, ...(call.workspace ? { cwd: call.workspace } : {}) }
      const generation = revision()
      const check = () => {
        signal.throwIfAborted()
        if (generation !== revision()) throw new Error('Skill provider changed during lookup. Try again.')
      }
      check()
      const result = await provider.list(options)
      check()
      const entries = Array.isArray(result) ? result : result.candidates
      if (!Array.isArray(entries) || entries.length > 256) throw new Error('Skill provider exceeded its preview limit')
      const candidates = entries.filter(visible)
      if (!call.args) {
        const list = candidates.map(item => item.name).join('\n') || 'No user-invocable skills available.'
        return Array.isArray(result) || result.complete ? list : list + '\nDiscovery is incomplete.'
      }
      const match = candidates.find(item => item.name === call.args)
      if (!match) return { kind: 'error', text: 'Skill unavailable for preview.' }
      const skill = await provider.get(match, options)
      check()
      if (!skill || !visible(skill) || skill.name !== call.args || typeof skill.content !== 'string'
        || Buffer.byteLength(skill.content, 'utf8') > 32768) {
        return { kind: 'error', text: 'Skill unavailable for preview.' }
      }
      return skill.content
    },
  }
}

export function defineSkillsService<O extends OwnerBase>(host: CommandsHost<O> & { skillRoots: SkillRoots<O> }) {
  class SkillsShim extends Service {
    constructor(ctx: any) { super(ctx, 'skills') }
    registerProvider(create: ProviderFactory): () => void {
      const owner = host.ownerOf(this.ctx)
      if (!owner) throw new Error('skills.registerProvider called outside a plugin owner')
      const controller = new AbortController()
      let generation = 0
      try {
        const provider = create({ signal: controller.signal, invalidate: () => { generation++ } })
        const command = previewCommand(provider, controller.signal, () => generation)
        return this.ctx.effect(() => {
          const dispose = host.addCommand(owner, command)
          return () => {
            controller.abort()
            dispose()
          }
        }, `skills.registerProvider(${JSON.stringify(provider.name)})`)
      } catch (error) {
        controller.abort()
        throw error
      }
    }
    registerRoot(definition: SkillRootDefinition): () => void {
      const ctx: any = this.ctx
      const owner = host.ownerOf(ctx)
      if (!owner) throw new Error('skills.registerRoot called outside a plugin owner')
      const root = normalizeSkillRoot(definition)
      return ctx.effect(() => host.skillRoots.register(owner, root), `skills.registerRoot(${JSON.stringify(root.path)})`)
    }
  }
  Object.freeze(SkillsShim.prototype)
  return SkillsShim
}
