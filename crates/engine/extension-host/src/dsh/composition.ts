/**
 * Immutable, reviewed DSH entry trees in the existing
 * Cordis owner. Patch/expression/group/isolation semantics are upstream's.
 * There is no session writer, prompt builder, skill parser or process launcher.
 */
import { Context, Service, type Fiber } from '@deepseek-ai/cordis'
import { FiberState } from './fiber-state.ts'
import { readFile } from 'node:fs/promises'
import { isAbsolute, relative, resolve, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { Loader, EntryTree, Group, type Entry, type EntryGroup, type EntryOptions } from '@deepseek-ai/cordis-plugin-loader'
import type { InactivePart } from '../protocol.generated.ts'
import { ownerStorage } from '../owner-storage.ts'
import {reviewedMcpModule} from './mcp.ts'
import {reviewedSkillModule} from './skill-filesystem.ts'
import {reviewedHookModule} from './shell-hooks.ts'
import {admitReviewedClosure,explainImportError,importReviewedModule} from './resolve-hooks.ts'
import { describeMissingServices, PROVIDED_SERVICES, REFUSED_SERVICES } from './missing-services.ts'
import { PERSONA, reviewedPersonaModule } from './persona.ts'
import { AGENT_PRESETS, defineReviewedAgentPresets, issuePresetReceipt, revokePresetReceipt, type PresetCatalog, type PreparedPreset } from './agent-presets.ts'
import { digest, MAX_ROWS, plainRelative, reviewComposition, SHA256, UNSUPPORTED_ROWS, type CompositionReview, type ReviewedComposition, type ReviewedModule } from './composition-review.ts'
import { reviewedCotTranslationModule } from './cot-translation.ts'
import compatibility from './compatibility.json' with { type: 'json' }

/** Upstream Group needs its existing Loader during child creation. Declare
 * that dependency for the host's strict Cordis service access checks. */
class ReviewedGroup extends Group { static inject = ['loader'] }

/** A Loader that uses upstream lifecycle/config logic without native internals. */
export class ReviewedLoader extends Loader {
  constructor(ctx: Context, config: Loader.Config) {
    super(ctx, config)
    this.builtins.group = ReviewedGroup
  }
}

// Loader installs global Cordis lifecycle observers. One host root must own
// exactly one loader; one loader per tree would duplicate interpolation.
const loaders = new WeakMap<Context, { ctx: Context; fiber: Fiber }>()

/** HostRoot calls this before any Native owner can activate. */
export function installCompositionLoader(root: Context): void {
  if (loaders.has(root)) return
  const ctx = root.isolate('loader')
  const fiber = ctx.plugin(ReviewedLoader, {})
  loaders.set(root, { ctx, fiber })
}

class ReviewedTree extends EntryTree {
  private readonly base: string
  private readonly modules: ReadonlyMap<string, ReviewedModule>
  private readonly spec: ReviewedComposition

  constructor(ctx: Context, base: string, spec: ReviewedComposition) {
    super(ctx)
    this.base = base
    this.spec = spec
    const modules = new Map<string, ReviewedModule>()
    if (!Array.isArray(spec.modules) || spec.modules.length > MAX_ROWS || !spec.files || Object.keys(spec.files).length > 16384) throw new Error('invalid reviewed module closure')
    for (const module of spec.modules) {
      if (!module || typeof module.name !== 'string' || module.name.length === 0 || module.name.length > 4096 || modules.has(module.name) || !plainRelative(module.path) || !SHA256.test(module.sha256)
        || spec.files[module.path] !== module.sha256) throw new Error('module map differs from reviewed closure')
      modules.set(module.name, module)
    }
    this.modules = modules
  }

  /** A reviewed composition is input; teardown and self-disposal never rewrite it. */
  commit(): void {}

  private readonly importFailures = new Map<string, unknown>()

  importFailure(name: string): { error: unknown } | undefined {
    return this.importFailures.has(name) ? { error: this.importFailures.get(name) } : undefined
  }

  override import(name: string): unknown {
    this.importFailures.delete(name)
    const record = (error: unknown): never => {
      this.importFailures.set(name, error)
      throw error
    }
    try {
      const imported = this.importRow(name)
      return imported instanceof Promise ? imported.catch(record) : imported
    } catch (error) {
      return record(error)
    }
  }

  private importRow(name: string): unknown {
    if (name === PERSONA) return reviewedPersonaModule
    if (name === AGENT_PRESETS) return defineReviewedAgentPresets(mountReviewedComposition)
    if (name === 'cordis:group' || name === '@deepseek-ai/cordis-plugin-group') return ReviewedGroup
    if(name==='@deepseek-ai/dsh-mcp-client')return reviewedMcpModule()
    if(name==='@deepseek-ai/dsh-skill-filesystem')return reviewedSkillModule()
    if(name==='@deepseek-ai/dsh-hooks-claude-code')return reviewedHookModule('claude-code',fileURLToPath(this.base),this.spec.files)
    if(name==='@deepseek-ai/dsh-hooks-codex')return reviewedHookModule('codex',fileURLToPath(this.base),this.spec.files)
    const rowBridge = Object.hasOwn(compatibility.row_bridges, name)
      ? (compatibility.row_bridges as Record<string, string>)[name]
      : undefined
    if (rowBridge === 'host-spine') return Object.freeze({ name, apply() {} })
    if (rowBridge === 'cot-translation') return reviewedCotTranslationModule()
    if (UNSUPPORTED_ROWS.has(name)) throw new Error(`${name}: ${UNSUPPORTED_ROWS.get(name)}`)
    const module = this.modules.get(name)
    if (!module) throw new Error(`row requires ${JSON.stringify(name)}, absent from the reviewed module closure`)
    return this.importReviewed(module)
  }

  private async importReviewed(module: ReviewedModule): Promise<unknown> {
    const root = fileURLToPath(this.base)
    const path = resolve(root, module.path)
    const inside = relative(root, path)
    if (inside.startsWith(`..${sep}`) || inside === '..' || isAbsolute(inside)) throw new Error('module escapes reviewed bundle')
    if (this.spec.files[module.path] !== module.sha256 || digest(await readFile(path)) !== module.sha256) throw new Error('module changed after review')
    // Transitive module bytes remain covered by the existing Rust Native
    // receipt, immutable staging and per-call liveness checks. Native code is
    // not contained from co-resident arbitrary Native code by this helper.
    return importReviewedModule(this.base,module.path)
  }
}

export interface CompositionMount {
  readonly tree: EntryTree
  dispose(): Promise<void>
}

interface ReviewedMountConfig {
  baseUrl: string
  spec: ReviewedComposition
  inactive: InactivePart[]
  review: CompositionReview
  releaseClosure: () => void
}

const mountedTrees = new WeakMap<ReviewedMountConfig, CompositionMount>()

/** Validate configured rows too: upstream logs a failed create before it can
 * enter tree.store, so iterating only the store would acknowledge no work. */
function validateInventory(group: EntryGroup): void {
  for (const row of group.data) {
    const entry = group.tree.store[row.id]
    if (!entry || entry.parent !== group || entry.options !== row) {
      throw new Error(`composition row ${JSON.stringify(row.id ?? row.name)} was not created`)
    }
    if (entry.disabled) continue
    if (entry.subgroup) validateInventory(entry.subgroup)
    if (entry.subtree) validateInventory(entry.subtree.root)
  }
}

function rowLabel(entry: Entry): string {
  return String(entry.options.id ?? entry.options.name)
}

/** Take out the rows whose module the closure does not hold, naming each. */
function withoutAbsentRows(rows: EntryOptions[], absent: ReadonlySet<string>, inactive: InactivePart[]): EntryOptions[] {
  return rows.filter((row) => {
    if (typeof row.name === 'string' && absent.has(row.name)) {
      if (row.disabled !== true) inactive.push({ part: String(row.id ?? row.name), reason: `\`${row.name}\` is not part of this plugin and Codewhale has no replacement for it` })
      return false
    }
    if (Array.isArray(row.config) && (row.group === true || row.name === 'cordis:group' || row.name === '@deepseek-ai/cordis-plugin-group')) row.config = withoutAbsentRows(row.config, absent, inactive)
    return true
  })
}

function describeCause(error: unknown): string {
  return error instanceof Error ? `${error.name}: ${error.message}` : String(error)
}

function fiberStateName(state: number): string {
  return Object.entries(FiberState).find(([, value]) => value === state)?.[0] ?? String(state)
}

/** Trusted carrier, following upstream PresetTree's explicit loader inject.
 * The Native wrapper never gains a second loader or a global service grant. */
class ReviewedCarrier {
  static inject = ['loader']
  private readonly tree: ReviewedTree
  private disposed = false

  constructor(private readonly ctx: Context, private readonly config: ReviewedMountConfig) {
    this.tree = new ReviewedTree(ctx, config.baseUrl, config.spec)
    mountedTrees.set(config, { tree: this.tree, dispose: () => this.dispose() })
  }

  private async dispose(): Promise<void> {
    if (this.disposed) return
    this.disposed = true
    const fibers = [...new Set([...this.tree.entries()].map(entry => entry.fiber)
      .filter((fiber): fiber is Fiber => fiber !== undefined))].reverse()
    const pending = this.tree.getTasks()
    let stopError: unknown
    try { this.tree.root.stop() } catch (error) { stopError = error }
    const outcomes = await Promise.allSettled([
      ...pending,
      ...fibers.map(fiber => Promise.resolve().then(() => fiber.dispose())),
    ])
    try {
      await this.tree.await()
      if (stopError !== undefined) throw stopError
      const failed = outcomes.find((outcome): outcome is PromiseRejectedResult => outcome.status === 'rejected')
      if (failed) throw failed.reason
    } finally { this.config.releaseClosure() }
  }

  /** Why a row is not running, once it had its chance to start. */
  private async rowProblem(entry: Entry): Promise<Error | undefined> {
    const row = `composition row ${JSON.stringify(rowLabel(entry))}`
    if (!entry.fiber || entry.fiber.uid === null) {
      const failure = this.tree.importFailure(entry.options.name)
      return new Error(failure !== undefined
        ? `${row} failed activation: ${describeCause(explainImportError(failure.error))}`
        : `${row} failed activation (${entry.fiber ? `fiber ${fiberStateName(entry.fiber.state)}` : 'no fiber'}); see the logged error above`, failure !== undefined ? { cause: failure.error } : undefined)
    }
    try {
      await entry.fiber.await()
    } catch (error) {
      return new Error(`${row} failed activation: ${describeCause(error)}`, { cause: error })
    }
    const missing = Object.keys(entry.fiber.inject).filter(name => entry.fiber!.ctx.get(name) === undefined)
    if (missing.length) return new Error(`${row} requires ${describeMissingServices(missing)}`)
    if (entry.fiber.state !== FiberState.ACTIVE) return new Error(`${row} is not active (fiber ${fiberStateName(entry.fiber.state)})`)
    return undefined
  }

  async *[Service.init]() {
    yield () => this.dispose()
    await this.tree.root.update(this.config.review.entries)
    await this.tree.await()
    validateInventory(this.tree.root)
    const stopped = new Set<Entry>()
    let first: Error | undefined
    for (let settled = false; !settled;) {
      settled = true
      for (const entry of [...this.tree.entries()]) {
        if (entry.disabled || stopped.has(entry)) continue
        const problem = await this.rowProblem(entry)
        if (problem === undefined) continue
        first ??= problem
        stopped.add(entry)
        settled = false
        this.config.inactive.push({ part: rowLabel(entry), reason: problem.message })
        await entry.fiber?.dispose()
        await this.tree.await()
      }
    }
    const running = [...this.tree.entries()].some(entry => !entry.disabled && !entry.subgroup && !stopped.has(entry))
    if (first !== undefined && !running) throw first
    const leaked = leakedServices(this.ctx, this.ctx.fiber)
    if (leaked.length) throw new Error(`composition published shared-root services: ${leaked.join(', ')}`)
  }
}

/** A service the host does not know is the composition's own. It gets a label that no other plugin can name, where
 * upstream would publish it to every plugin; the host's own services keep the shared label. */
function ownServiceScope(shared: Record<string, symbol>): Record<string, symbol> {
  const labels = new Map<string, symbol>()
  return new Proxy(Object.create(shared) as Record<string, symbol>, {
    get(target, name) {
      if (typeof name !== 'string' || PROVIDED_SERVICES.has(name) || REFUSED_SERVICES.has(name)) return Reflect.get(target, name)
      let label = labels.get(name)
      if (label === undefined) labels.set(name, label = Symbol(name))
      return label
    },
  })
}

/** Called only from the reviewed generated native entry, under its owner. */
export async function mountReviewedComposition(ctx: Context, baseUrl: string, spec: ReviewedComposition): Promise<CompositionMount> {
  const review = reviewComposition(spec)
  const owner = ownerStorage.getStore()
  const inactive: InactivePart[] = []
  if (spec.dsh_version !== undefined) {
    if (typeof spec.dsh_version !== 'string' || !/^[0-9A-Za-z.-]{1,64}$/.test(spec.dsh_version)) throw new Error('invalid DSH version in the reviewed composition')
    if (owner) owner.dshVersion = spec.dsh_version
  }
  if (spec.absent !== undefined) {
    if (!Array.isArray(spec.absent) || spec.absent.length > MAX_ROWS || spec.absent.some(name => typeof name !== 'string')) throw new Error('invalid absent rows in the reviewed composition')
    review.entries = withoutAbsentRows(review.entries, new Set(spec.absent), inactive)
  }
  // Anonymous legacy structural groups are explicit Group fibers; preserve the
  // source patch identity comparison and normalize only the mounted projection.
  function groups(rows: EntryOptions[]) { for (const row of rows) { if (row.group===true && row.name===undefined) row.name='cordis:group'; if (row.name===AGENT_PRESETS) row.isolate = { ...row.isolate, agentPresets: true }; if ((row.group===true || row.name==='cordis:group' || row.name==='@deepseek-ai/cordis-plugin-group') && Array.isArray(row.config)) groups(row.config) } }
  groups(review.entries)
  const installed = loaders.get(ctx[Context.root])
  if (!installed) throw new Error('composition loader was not installed by this host')
  await installed.fiber.await()
  const loaderCtx = ctx.extend({
    baseUrl,
    [Context.isolate]: Object.assign(Object.create(ownServiceScope(ctx[Context.isolate])), {
      loader: installed.ctx[Context.isolate].loader,
      translator: Symbol('translator'),
    }),
  })
  const config: ReviewedMountConfig = { baseUrl, spec, review, inactive, releaseClosure: admitReviewedClosure(baseUrl, spec.files) }
  const carrier = loaderCtx.plugin(ReviewedCarrier, config)
  let disposed = false
  const dispose = async () => {
    if (disposed) return
    disposed = true
    try {
      await mountedTrees.get(config)?.dispose()
      await carrier.dispose()
    } finally { config.releaseClosure() }
  }
  ctx.effect(() => dispose, 'reviewed DSH composition teardown')
  try {
    await carrier.await()
    const mount = mountedTrees.get(config)
    if (!mount || carrier.state !== FiberState.ACTIVE) throw new Error('reviewed composition carrier did not activate')
    owner?.inactive.push(...inactive)
    return { tree: mount.tree, dispose }
  } catch (error) {
    await dispose().catch(() => undefined)
    throw error
  }
}

/** Reused fiber-identity/root-realm audit from DSH agent-presets/src/mount.ts. */
function leakedServices(ctx: Context, mount: Fiber): string[] {
  const rootIsolate = ctx[Context.root][Context.isolate]
  const leaked: string[] = []
  for (const key of Object.getOwnPropertySymbols(ctx.reflect.store)) {
    const impl = ctx.reflect.store[key]
    if (impl === undefined) continue
    let current = impl.ctx.fiber
    while (current !== mount && current.parent.fiber !== current) current = current.parent.fiber
    if (current === mount && rootIsolate[impl.name] === key) leaked.push(impl.name)
  }
  return leaked.sort((left, right) => left.localeCompare(right))
}

/** Installer-created Native entry mounts the raw roster row and its selected
 * subtree in one existing owner scope. No process-wide selected preset exists. */
export async function mountReviewedPreset(ctx: Context, baseUrl: string, spec: ReviewedComposition, catalog: PresetCatalog, selected: PreparedPreset): Promise<CompositionMount> {
  if (!selected) throw new Error('agent-presets: explicit selection is required when no default is configured')
  const entries = structuredClone(reviewComposition(spec).entries)
  const snapshot = { catalog, selected, base_url: baseUrl }
  const receipt = issuePresetReceipt(snapshot)
  let found = 0
  function prepare(rows: EntryOptions[]) {
    for (const row of rows) {
      if (row.group === true || row.name === 'cordis:group' || row.name === '@deepseek-ai/cordis-plugin-group') {
        prepare(row.config as EntryOptions[])
      } else if (row.name === AGENT_PRESETS) {
        found++
        row.isolate = { ...row.isolate, agentPresets: true }
        row.config = { codewhale_reviewed: snapshot, codewhale_receipt: receipt }
      }
    }
  }
  prepare(entries)
  if (found !== 1) {
    revokePresetReceipt(receipt)
    throw new Error('exactly one raw roster row is required for a selected preset')
  }
  const source = JSON.stringify([{ insert: entries }])
  let top: CompositionMount
  try {
    top = await mountReviewedComposition(ctx, baseUrl, { ...spec, layers: [{ path: 'selected-preset.json', sha256: digest(source), source }] })
  } finally {
    revokePresetReceipt(receipt)
  }
  try {
    // Service injection requires ACTIVE. Build the raw roster's scope first,
    // then mount its selected subtree, matching upstream's later standing mount.
    const entry = [...top.tree.entries()].find(entry => entry.options.name === AGENT_PRESETS && !entry.disabled)
    const roster = entry?.ctx.get('agentPresets' as any) as { mountSelected(): Promise<unknown> } | undefined
    if (!roster) throw new Error('selected raw roster did not become active')
    await roster.mountSelected()
    return top
  } catch (error) { await top.dispose(); throw error }
}
