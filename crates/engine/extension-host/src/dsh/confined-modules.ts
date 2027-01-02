import { randomBytes } from 'node:crypto'
import { lstat, mkdir, rename, rm, writeFile } from 'node:fs/promises'
import { dirname, isAbsolute, join, resolve } from 'node:path'
import { ownerStorage } from '../owner-storage.ts'
import { canonicalPath, insideKey, unlinkedKeyMatches } from './canonical-path.ts'
import compatibility from './compatibility.json' with { type: 'json' }
import { refuse } from './refusal.ts'

const MAX_ATOMIC_WRITE_BYTES = 16 * 1024 * 1024

function activeDataDir(operation: string): string {
  const owner = ownerStorage.getStore()
  if (!owner || typeof owner.dataDir !== 'string' || owner.dataDir.length === 0) {
    throw new Error(`${operation} requires an active plugin owner with a scoped dataDir`)
  }
  return canonicalPath(owner.dataDir)
}

function assertNoEscapingAncestor(dataRoot: string, target: string, operation: string): void {
  let current = target
  while (current.length >= dataRoot.length) {
    if (current === dataRoot) break
    try {
      const canonical = canonicalPath(current)
      const key = insideKey(dataRoot, current)
      if (key === undefined || key === '') {
        if (canonical !== dataRoot) {
          throw new Error(`${operation} refused symlink escaping plugin dataDir`)
        }
        break
      }
      if (!unlinkedKeyMatches(dataRoot, key, canonical)) {
        throw new Error(`${operation} refused symlink escaping plugin dataDir`)
      }
      break
    } catch (error: any) {
      if (error?.code === 'ENOENT') {
        const next = dirname(current)
        if (next === current) break
        current = next
        continue
      }
      throw error
    }
  }
}

function confinePathToDataDir(targetPath: unknown, operation: string): string {
  if (typeof targetPath !== 'string' || targetPath.length === 0 || /[\x00-\x1f\x7f]/.test(targetPath)) {
    throw new TypeError(`${operation} requires a valid file path string`)
  }
  const dataRoot = activeDataDir(operation)
  const resolved = isAbsolute(targetPath) ? resolve(targetPath) : resolve(dataRoot, targetPath)
  const rel = insideKey(dataRoot, resolved)
  if (rel === undefined || rel === '') {
    throw new Error(`${operation} refused path outside plugin dataDir`)
  }
  assertNoEscapingAncestor(dataRoot, dirname(resolved), operation)
  return resolved
}

const fileLocks = new Map<string, Promise<void>>()

export async function withFileLock<T>(targetPath: string, fn: () => Promise<T> | T): Promise<T> {
  const confined = confinePathToDataDir(targetPath, 'withFileLock')
  const prev = fileLocks.get(confined) ?? Promise.resolve()
  let release!: () => void
  const current = new Promise<void>((res) => { release = res })
  const chain = prev.then(() => current)
  fileLocks.set(confined, chain)
  await prev
  try {
    return await fn()
  } finally {
    release()
    if (fileLocks.get(confined) === chain) {
      fileLocks.delete(confined)
    }
  }
}

export async function writeFileAtomic(
  targetPath: string,
  data: string | Uint8Array,
  options?: { encoding?: BufferEncoding, mode?: number },
): Promise<void> {
  const dataRoot = activeDataDir('writeFileAtomic')
  const confined = confinePathToDataDir(targetPath, 'writeFileAtomic')
  const bytes = typeof data === 'string'
    ? Buffer.from(data, options?.encoding ?? 'utf8')
    : Buffer.from(data.buffer, data.byteOffset, data.byteLength)
  if (bytes.byteLength > MAX_ATOMIC_WRITE_BYTES) {
    throw new RangeError(`writeFileAtomic exceeds the ${MAX_ATOMIC_WRITE_BYTES} byte limit`)
  }
  try {
    const existing = await lstat(confined)
    if (existing.isSymbolicLink()) {
      throw new Error('writeFileAtomic refused symlink target')
    }
  } catch (error: any) {
    if (error?.code !== 'ENOENT') throw error
  }
  const parent = dirname(confined)
  await mkdir(parent, { recursive: true })
  const canonicalParent = canonicalPath(parent)
  const parentKey = insideKey(dataRoot, parent)
  if (parentKey === undefined || (parentKey === '' ? canonicalParent !== dataRoot : !unlinkedKeyMatches(dataRoot, parentKey, canonicalParent))) {
    throw new Error('writeFileAtomic refused symlink escaping plugin dataDir')
  }
  const tmpPath = join(canonicalParent, `.cw-atomic-${process.pid}-${randomBytes(8).toString('hex')}.tmp`)
  try {
    await writeFile(tmpPath, bytes, {
      flag: 'wx',
      ...(options?.mode !== undefined ? { mode: options.mode } : {}),
    })
    await rename(tmpPath, confined)
  } catch (error) {
    await rm(tmpPath, { force: true }).catch(() => undefined)
    throw error
  }
}

export const atomicWrite = Object.freeze({ writeFileAtomic, withFileLock })

function homePath(...segments: string[]): string {
  const dataRoot = activeDataDir('dsh-home-paths')
  for (const segment of segments) {
    if (typeof segment !== 'string' || segment.includes('\0') || isAbsolute(segment)) throw new Error('dsh-home-paths refused an absolute or invalid path segment')
  }
  const target = resolve(dataRoot, ...segments)
  const inside = insideKey(dataRoot, target)
  if (inside === undefined) throw new Error('dsh-home-paths refused a path escaping plugin dataDir')
  if (inside !== '') assertNoEscapingAncestor(dataRoot, target, 'dsh-home-paths')
  return target
}

function categoryPath(location: unknown, ...segments: string[]): string {
  const category = typeof location === 'string' ? location : (location as { category?: unknown } | undefined)?.category
  return homePath(typeof category === 'string' ? category : 'data', ...segments)
}

export const homePaths = Object.freeze({
  defaultDshHome: () => homePath(),
  resolveDshHome: (first?: unknown, ...segments: string[]) => typeof first === 'string' ? homePath(first, ...segments) : homePath(),
  dshHomePath: homePath,
  resolveDshPath: homePath,
  dshPath: categoryPath,
  dshCachePath: (first?: unknown, ...segments: string[]) => typeof first === 'string' ? homePath('cache', first, ...segments) : homePath('cache', ...segments),
  defaultAgentsHome: () => homePath('.agents'),
  resolveAgentsHome: () => homePath('.agents'),
})

const notAvailable = (call: string) => (): never => refuse('dsh-app-boot', call, 'Codewhale has no DSH profile to load')

export const appBoot = Object.freeze({
  getDshRuntimeVersion: (): string => ownerStorage.getStore()?.dshVersion ?? compatibility.target_dsh_version,
  loadProfileDirectory: notAvailable('loadProfileDirectory'),
  resolveBundleDir: notAvailable('resolveBundleDir'),
  createRuntimeResolution: async (): Promise<never> => notAvailable('createRuntimeResolution')(),
})

export const agent = Object.freeze({
  installModelSelection: (_ctx: unknown, _selection?: unknown): (() => void) => () => undefined,
})

export function foldSubagentDescriptor(events: readonly unknown[]): Record<string, unknown> {
  const out: Record<string, unknown> = { status: 'idle', count: 0 }
  if (!Array.isArray(events)) return out
  for (const ev of events as any[]) {
    if (!ev || typeof ev !== 'object') continue
    if (ev.type === 'subagent/start') {
      if (ev.data?.mode === 'continuable' && typeof ev.data.label === 'string') {
        out.mode = ev.data.mode
        out.label = ev.data.label
        out.agentProvider = ev.data.agentProvider
        out.agentModel = ev.data.agentModel
      }
      out.status = 'running'
      out.count = (out.count as number) + 1
    } else if (ev.type === 'subagent/end') {
      out.status = 'completed'
    }
  }
  return out
}

export function snapshotSubagentDescriptor(descriptor: unknown): Record<string, unknown> {
  if (!descriptor || typeof descriptor !== 'object') return { status: 'idle' }
  return structuredClone(descriptor as Record<string, unknown>)
}

export const subagent = Object.freeze({ foldSubagentDescriptor, snapshotSubagentDescriptor })

export const userApproval = Object.freeze({
  setApprovalPolicy: (_session: unknown, _policy: unknown): never => refuse('dsh-user-approval', 'setApprovalPolicy', 'Codewhale decides what needs approval, and a plugin cannot change it'),
})
