/** The mounted half of a reviewed DSH roster. Mounts use the one Loader; Rust
 * alone selects caller/AgentProfile ancestry and writes session/settings.
 */
import { Service } from '@deepseek-ai/cordis'
import { createHash, randomBytes } from 'node:crypto'
import { fileURLToPath } from 'node:url'
import { mountedCompositionRows } from './upstream/agent-presets/composition-inventory.ts'
import type { ReviewedComposition } from './composition-review.ts'
import type { CompositionMount } from './composition.ts'
import { fail, type PreparedPreset, type PresetCatalog } from './preset-review.ts'

export { AGENT_PRESETS, containedPackageModule, reviewAgentPresets, type PreparedPreset, type PresetCatalog, type PresetReviewInput } from './preset-review.ts'

export interface PresetMountConfig {
  catalog: PresetCatalog
  selected: PreparedPreset
  base_url: string
}
/** The raw roster row is a scope-local view of Core's captured selected entry.
 * Its subtree owns the real five contributions. It cannot select/reparent an
 * Agent, start a turn, write a session, or mutate roots/settings.
 */
const activePresetReceipts = new Map<string, string>()

export function issuePresetReceipt(snapshot: PresetMountConfig): string {
  const payload = JSON.stringify(snapshot)
  const receipt = createHash('sha256').update(randomBytes(32)).update(payload).digest('hex')
  activePresetReceipts.set(receipt, payload)
  return receipt
}

export function revokePresetReceipt(receipt: string): void {
  activePresetReceipts.delete(receipt)
}

export const REVIEWED_AGENT_PRESETS_BRAND = Symbol('codewhale.reviewedAgentPresets')

export function defineReviewedAgentPresets(mount: (ctx: any, base: string, spec: ReviewedComposition) => Promise<CompositionMount>) {
  class ReviewedAgentPresets extends Service {
    static inject = ['loader']
    private readonly snapshot?: PresetMountConfig
    private readonly selfCtx: any
    constructor(ctx: any, config?: { codewhale_reviewed?: PresetMountConfig; codewhale_receipt?: unknown }) {
      super(ctx, 'agentPresets')
      this.selfCtx = ctx
      if (config?.codewhale_reviewed !== undefined || config?.codewhale_receipt !== undefined) {
        const snapshot = config.codewhale_reviewed
        const receipt = typeof config.codewhale_receipt === 'string' ? config.codewhale_receipt : ''
        const expected = receipt ? activePresetReceipts.get(receipt) : undefined
        activePresetReceipts.delete(receipt)
        if (!snapshot || !expected || expected !== JSON.stringify(snapshot) || snapshot.catalog?.version !== 1 || !snapshot.catalog.presets.some(p => p.id === snapshot.selected?.metadata.id && !p.broken)) fail('raw roster needs an installer-minted preset receipt')
        this.snapshot = structuredClone(snapshot)
      }
    }
    private mounting?: Promise<CompositionMount | undefined>
    private mounted?: CompositionMount
    mountSelected() {
      const snapshot = this.snapshot
      if (!snapshot) return Promise.resolve(undefined)
      return this.mounting ??= mount(this.selfCtx, snapshot.base_url, snapshot.selected.composition).then(result => this.mounted = result)
    }
    async list() {
      const snapshot = this.snapshot
      if (!snapshot) return []
      return snapshot.catalog.presets.map(row => ({...structuredClone(row),path:fileURLToPath(new URL(snapshot.catalog.inventory[row.id].path,snapshot.base_url))}))
    }
    async remoteExportList() {
      const snapshot = this.snapshot
      if (!snapshot) return { presets: [], authorable: false, defaultId: undefined, modeSelectionEnabled: false }
      return {presets:snapshot.catalog.presets.map(({is_default,entry,...row})=>({...structuredClone(row),isDefault:is_default})),authorable:false,defaultId:this.defaultId,modeSelectionEnabled:snapshot.catalog.mode_selection_enabled}
    }
    get defaultId() { return this.snapshot?.catalog.default }
    get authorable() { return false }
    async resolve(id = this.defaultId) {
      const row = (await this.list()).find(p => p.id === id)
      if (!row) fail('preset not found')
      return row
    }
    composedPreset() { return this.snapshot?.selected.metadata.id }
    async compositionInventory() {
      const snapshot = this.snapshot
      if (!snapshot) return []
      return snapshot.catalog.presets.map(row => {
        const identity={id:row.id,trust:row.trust,...(row.name===undefined?{}:{name:row.name}),isDefault:row.id===this.defaultId}
        if (row.id===this.composedPreset() && this.mounted) return {...identity,rows:mountedCompositionRows(this.mounted.tree)}
        const read=snapshot.catalog.inventory[row.id]
        if (row.broken || 'broken' in read) return {...identity,broken:row.broken ?? ('broken' in read?read.broken:undefined),rows:[]}
        return {...identity,rows:structuredClone(read.rows)}
      })
    }
    async readDocument(id: string) {
      const snapshot = this.snapshot
      if (!snapshot || id !== this.composedPreset()) fail('read another preset through Core file authority')
      return { agentPreset: id, trust: snapshot.selected.metadata.trust, content: snapshot.selected.source }
    }
    select() { fail('select through Core AgentProfile/native preset selection before a turn') }
    recompose() { fail('Core owns the captured agent selection and blank-session check') }
    copy() { fail('copy through Core file/install/review/reload authority') }
    remove() { fail('delete through Core file/install/review/reload authority') }
  }
  Object.defineProperty(ReviewedAgentPresets.prototype, REVIEWED_AGENT_PRESETS_BRAND, { value: true })
  return ReviewedAgentPresets
}
