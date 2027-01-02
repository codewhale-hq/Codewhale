import { createHash } from 'node:crypto'
import { isAbsolute } from 'node:path'
import type { EntryOptions } from '@deepseek-ai/cordis-plugin-loader'
import { applyEntryPatches, parseEntryYaml, type PatchOptions } from '@deepseek-ai/cordis-plugin-include'
import compatibility from './compatibility.json' with { type: 'json' }

const MAX_LAYERS = 64
const MAX_SOURCE_BYTES = 1024 * 1024
const MAX_DATA_BYTES = 4 * 1024 * 1024
const MAX_DATA_NODES = 100_000
export const MAX_ROWS = 1024
const MAX_DEPTH = 32
export const SHA256 = /^[a-f0-9]{64}$/

export interface ReviewedLayer {
  /** Original selected layer, for nonexecuting diagnostics. */
  path: string
  sha256: string
  /** Exact UTF-8 source; include's schema retains unevaluated !!js nodes. */
  source: string
}

export interface ReviewedModule {
  /** Exact row name; relative names are resolved during Rust staging. */
  name: string
  /** Path relative to the immutable Codewhale bundle root. */
  path: string
  sha256: string
}

export interface ReviewedComposition {
  version: 1
  layers: ReviewedLayer[]
  modules: ReviewedModule[]
  /** Original source/asset closure. Rust additionally hashes generated files. */
  files: Record<string, string>
  /** Row names with no code in the closure. Their rows are named and left out. */
  absent?: string[]
  /** The newest supported DSH release the package's own ranges admit. */
  dsh_version?: string
}

export interface CompositionReview {
  version: 1
  /** Upstream's exact effective data. Expression nodes are still data. */
  entries: EntryOptions[]
  warnings: string[]
  skipped: {row?:string;package?:string;reason:string;layer:string;patch:number}[]
  layers: { path: string; sha256: string }[]
}

export function digest(bytes: string | Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex')
}

export function plainRelative(path: string): boolean {
  return typeof path === 'string' && path.length > 0 && path.length <= 4096 && !isAbsolute(path)
    && !path.startsWith('/') && !/[\\:\u0000-\u001f\u007f]/u.test(path)
    && path.split('/').every(part => part !== '' && part !== '.' && part !== '..')
}

/** Bound traversal before clone/stringification, including repeated YAML aliases. */
function boundData(root: unknown): void {
  let nodes = 0
  let bytes = 0
  const ancestors = new Set<object>()
  function visit(value: unknown, depth: number) {
    if (++nodes > MAX_DATA_NODES || depth > MAX_DEPTH) throw new Error('composition data exceeds its resource limit')
    if (typeof value === 'string') bytes += Buffer.byteLength(value)
    if (bytes > MAX_DATA_BYTES) throw new Error('composition expanded text exceeds 4 MiB')
    if (value === null || typeof value !== 'object') return
    if (ancestors.has(value)) throw new Error('cyclic configuration data is unsupported')
    ancestors.add(value)
    if (!Array.isArray(value) && Object.getPrototypeOf(value) !== Object.prototype && Object.getPrototypeOf(value) !== null) {
      throw new Error('composition configuration must be plain data')
    }
    for (const [key, child] of Object.entries(value)) {
      bytes += Buffer.byteLength(key)
      visit(child, depth + 1)
    }
    ancestors.delete(value)
  }
  visit(root, 0)
}

function assignmentSafe(value: object): void {
  // Patch/entry fields are assigned onto helper objects. Nested configuration
  // remains literal data; ordinary constructor/prototype config keys are valid.
  if (Object.hasOwn(value, '__proto__')) throw new Error('prototype-mutating entry field is unsupported')
}

function checkRows(rows: EntryOptions[], depth = 0, count = { value: 0 }): void {
  if (depth > MAX_DEPTH) throw new Error('composition entry nesting exceeds 32 levels')
  for (const row of rows) {
    if (++count.value > MAX_ROWS) throw new Error('composition exceeds 1024 entry rows')
    if (row === null || typeof row !== 'object' || Array.isArray(row)) throw new Error('entry row must be an object')
    assignmentSafe(row)
    if (row.id !== undefined && (typeof row.id !== 'string' || row.id.length > 512)) throw new Error('entry id must be a bounded string')
    const isolate = (row as { isolate?: unknown }).isolate
    if (isolate !== undefined && isolate !== null && (typeof isolate !== 'object' || Array.isArray(isolate) || Object.hasOwn(isolate, 'translator'))) {
      throw new Error('composition row cannot override translator isolation')
    }
    if (!(row.group===true && row.name===undefined) && (typeof row.name !== 'string' || row.name.length === 0 || row.name.length > 4096)) throw new Error('entry name must be a bounded string')
    if ((row.group || row.name==='cordis:group' || row.name==='@deepseek-ai/cordis-plugin-group') && Array.isArray(row.config)) checkRows(row.config, depth + 1, count)
  }
}

/** Raw preset files are entry lists; apply the same bounded data/row guards
 * before the borrowed recursive discovery/inventory code sees them. */
export function parsePresetComposition(source: string): EntryOptions[] {
  if (Buffer.byteLength(source) > MAX_SOURCE_BYTES) throw new Error('preset source exceeds its limit')
  const rows = parseEntryYaml(source)
  boundData(rows)
  if (!Array.isArray(rows)) throw new Error('preset composition must be an entry list')
  checkRows(rows as EntryOptions[])
  return rows as EntryOptions[]
}

/** Trusted pure reviewer: never imports row modules or evaluates expressions. */
export function reviewComposition(spec: ReviewedComposition): CompositionReview {
  if (!spec || spec.version !== 1 || !Array.isArray(spec.layers) || spec.layers.length === 0 || spec.layers.length > MAX_LAYERS) {
    throw new Error('composition needs 1–64 reviewed layers')
  }
  let sourceBytes = 0
  const patches: PatchOptions[] = []
  const locations: {layer:string;patch:number}[] = []
  const layers: CompositionReview['layers'] = []
  for (const layer of spec.layers) {
    if (!layer || !plainRelative(layer.path) || typeof layer.source !== 'string' || typeof layer.sha256 !== 'string' || !SHA256.test(layer.sha256)) throw new Error('invalid reviewed layer')
    sourceBytes += Buffer.byteLength(layer.source)
    if (sourceBytes > MAX_SOURCE_BYTES || digest(layer.source) !== layer.sha256) throw new Error('layer source changed or exceeds 1 MiB')
    let parsed: unknown
    try { parsed = parseEntryYaml(layer.source) } catch { throw new Error('invalid DSH patch data') }
    if (!Array.isArray(parsed)) throw new Error('DSH patch layer must be a list')
    boundData(parsed)
    for (const patch of parsed) {
      if (!patch || typeof patch !== 'object' || Array.isArray(patch)) throw new Error('patch must be an object')
      assignmentSafe(patch)
      if (patch.insert !== undefined && patch.insert !== null) {
        if (!Array.isArray(patch.insert)) throw new Error('patch insert must be a list')
        checkRows(patch.insert)
      }
    }
    patches.push(...parsed)
    locations.push(...parsed.map((_,i)=>({layer:layer.path,patch:i+1})))
    layers.push({ path: layer.path, sha256: layer.sha256 })
  }
  boundData(patches)
  const warnings: string[] = []
  const skipped: CompositionReview['skipped'] = []
  let entries: EntryOptions[] = []
  for (const [i,patch] of patches.entries()) {
    entries = applyEntryPatches(entries,[patch],(message,...args)=>{
      let index=0
      const reason=message.replace(/%C/g,()=>JSON.stringify(args[index++]))
      warnings.push(reason)
      skipped.push({...(typeof patch.id==='string'?{row:patch.id}:{}),...(typeof patch.name==='string'?{package:patch.name}:{}),reason,...locations[i]})
    }).data
  }
  boundData(entries)
  checkRows(entries)
  return { version: 1, entries, warnings, skipped, layers }
}

/** Known DSH rows that need an unavailable broker/service or replace core authority. */
export const UNSUPPORTED_ROWS = new Map<string,string>()

/** These fixed Core adapters resolve without a package-provided module. */
export function hasReviewedRowBridge(name:string): boolean { return Object.hasOwn(compatibility.row_bridges, name) }

/** Readiness uses the same known Core service boundary as final import. */
export function compositionRowProblem(name:string): string | undefined { return UNSUPPORTED_ROWS.get(name) }
