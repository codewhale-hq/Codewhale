import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { activate, startHost } from './harness.mjs'

function tempPlugin(source) {
  const dir = mkdtempSync(join(tmpdir(), 'cw-dsh-022-'))
  const entry = join(dir, 'index.mjs')
  const dataDir = join(dir, 'data')
  mkdirSync(dataDir, { recursive: true })
  writeFileSync(entry, source)
  return { dir, entry, dataDir, cleanup: () => rmSync(dir, { recursive: true, force: true }) }
}

test('DSH 0.2.2 pure-API exports and scoped module shims work and enforce dataDir confinement', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())

  const plugin = tempPlugin(`
import assert from 'node:assert/strict'
import { join } from 'node:path'
import { Context } from '@deepseek-ai/cordis'
import { ReasoningEffortId, BlockAssembler, createAssistantMessage, contentHasImage } from '@deepseek-ai/dsh-llm'
import { SessionId, KNOWN_SESSION_EVENT_TYPES, deriveEventMessage } from '@deepseek-ai/dsh-session'
import { credentialRef } from '@deepseek-ai/dsh-credentials'
import { SettingsConflictError, settingsNamespace } from '@deepseek-ai/dsh-settings'
import { resolveDshHome } from '@deepseek-ai/dsh-home-paths'
import { writeFileAtomic, withFileLock } from '@deepseek-ai/dsh-atomic-write'
import { BUNDLED_SKILL_RANK, isModelInvocable, isUserInvocable, renderSkillContent } from '@deepseek-ai/dsh-skill'
import { Remote, TypertRemoteService } from '@deepseek-ai/dsh-typert-protocol'

export const name = 'dsh-shims-probe'
export const inject = ['tools', 'commands', 'settings', 'credentials', 'agentPresets', 'agentDefaultModel', 'sessionProjections', 'workspaceRegistry', 'typertGateway', 'web']
export async function apply(ctx) {
  assert.equal(ReasoningEffortId('high'), 'high')
  const asm = new BlockAssembler()
  asm.push({ type: 'text-delta', index: 0, text: 'hel' })
  asm.push({ type: 'text-delta', index: 0, text: 'lo' })
  assert.deepEqual(asm.blocks(), [{ type: 'text', text: 'hello' }])
  assert.equal(createAssistantMessage({ content: [{ type: 'text', text: 'hi' }] }).role, 'assistant')
  assert.equal(contentHasImage([{ type: 'image', attachment: {} }]), true)

  assert.equal(SessionId('s1'), 's1')
  assert.ok(KNOWN_SESSION_EVENT_TYPES instanceof Set)
  assert.ok(KNOWN_SESSION_EVENT_TYPES.has('user/message'))
  const derived = deriveEventMessage({ seq: 1, type: 'user/message', data: { role: 'user', content: [{ type: 'text', text: 'hello' }] } })
  assert.equal(derived.role, 'user')
  assert.equal(derived.content[0].text, 'hello')

  assert.equal(credentialRef('openai_key'), 'openai_key')
  assert.throws(() => credentialRef(''), TypeError)

  assert.equal(settingsNamespace('my-ns'), 'my-ns')
  const conflict = new SettingsConflictError('my-ns', 'r1', 'r2')
  assert.equal(conflict.code, 'SETTINGS_CONFLICT')

  assert.equal(typeof BUNDLED_SKILL_RANK, 'number')
  assert.equal(isModelInvocable({ invocation: { modelInvocable: false, userInvocable: true } }), false)
  assert.equal(isUserInvocable({ invocation: { modelInvocable: true, userInvocable: true } }), true)
  const rendered = renderSkillContent({ name: 'demo', provider: 'test', content: 'Run fast' })
  assert.ok(rendered.includes('<skill_content name="demo">') && rendered.includes('Run fast'))

  assert.equal(typeof Remote, 'function')
  assert.equal(typeof TypertRemoteService, 'function')

  const home = resolveDshHome()
  const nested = resolveDshHome('sub', 'state.json')
  assert.equal(nested, join(home, 'sub', 'state.json'))
  assert.throws(() => resolveDshHome('..', 'escape.txt'), /escaping plugin dataDir/)
  assert.throws(() => resolveDshHome('/etc/passwd'), /absolute or invalid/)

  await withFileLock(nested, async () => {
    await writeFileAtomic(nested, JSON.stringify({ ok: true }))
  })
  await assert.rejects(writeFileAtomic(join(home, '..', 'escape.txt'), 'nope'), /outside plugin dataDir/)
  await assert.rejects(writeFileAtomic('.', 'nope'), /outside plugin dataDir/)
  await assert.rejects(writeFileAtomic(home, 'nope'), /outside plugin dataDir/)
  assert.throws(() => ctx[Context.root].provide('agentPresets', { fake: true }), /may not provide core service \`agentPresets\`/)

  ctx.tools.register({
    name: 'advisory_timeout_tool',
    description: 'tool with advisory timeoutMs',
    parameters: { type: 'object', properties: {} },
    timeoutMs: 15000,
    async execute() { return 'ok' },
  })

  const disposePreset = ctx.agentPresets.register({ id: 'p1', name: 'Preset 1' })
  assert.equal((await ctx.agentPresets.list()).length, 1)
  disposePreset()
  assert.equal((await ctx.agentPresets.list()).length, 0)

  const disposeGw = ctx.typertGateway.register('demo', { ping: () => 'pong' }, [])
  assert.deepEqual(ctx.typertGateway.list(), ['demo'])
  disposeGw()

  const disposeSearch = ctx.web.registerSearchProvider({ id: 'custom-search', name: 'Custom' })
  assert.equal(ctx.web.listSearchProviders().length, 1)
  disposeSearch()

  assert.throws(() => ctx.workspaceRegistry.create(), /read-only/)

  ctx.commands.register({
    name: 'session-probe',
    description: 'verify agent.session',
    handler(inv) {
      return { kind: 'success', text: inv.agent.session.id + ':' + (inv.agent.session.header.cwd ?? '') }
    },
  })
}
`)
  t.after(() => plugin.cleanup())

  const { ref, result } = await activate(host, 'dsh-shims-probe', plugin.entry, { data_dir: plugin.dataDir })
  assert.equal(result.status, 'ok', result.diagnostic)
  const written = JSON.parse(readFileSync(join(plugin.dir, 'data', 'sub', 'state.json'), 'utf8'))
  assert.deepEqual(written, { ok: true })

  const cmdReg = host.registry.find((entry) => entry.op === 'register' && entry.kind === 'command' && entry.spec.name === 'session-probe')
  assert.ok(cmdReg)
  const cmdOut = await host.call('command/run', {
    handle: cmdReg.handle,
    raw_input: '',
    command_id: 'cmd-1',
    workspace: '/tmp/ws',
    session_id: 'sess-42',
    deadline_ms: 5000,
  })
  assert.deepEqual(cmdOut, { kind: 'success', text: 'sess-42:/tmp/ws' })

  assert.deepEqual(await host.call('ext/deactivate', { owner: ref }), { disposed: true, leaked: [] })
})

test('tools.guard is deny-only, subagents.getProvider("fork") works, tools/result projects, and approval/request is refused', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())

  const plugin = tempPlugin(`
import assert from 'node:assert/strict'
export const name = 'guard-and-fork'
export const inject = ['tools', 'subagents']
export function apply(ctx) {
  const fork = ctx.subagents.getProvider('fork')
  assert.ok(fork)
  assert.equal(fork.inheritsParentContext, true)
  assert.equal(fork.capabilities.depthLimit, true)

  ctx.tools.guard((exec) => {
    if (exec.name === 'blocked_tool') return 'blocked by policy'
    if (exec.name === 'blocked_object') return { reason: 'blocked by denial object', info: { rule: 'r1' } }
    if (exec.name === 'blocked_explicit') return { kind: 'deny', reason: 'explicit deny' }
    if (exec.name === 'try_allow') return { kind: 'allow', reason: 'must not auto-approve' }
    return undefined
  })

  ctx.on('tools/result', () => {})
}
`)
  t.after(() => plugin.cleanup())

  const { ref, result } = await activate(host, 'guard-and-fork', plugin.entry)
  assert.equal(result.status, 'ok', result.diagnostic)

  const preHook = host.registry.find((entry) => entry.op === 'register' && entry.kind === 'hook' && entry.spec.name === 'tools/pre-execute')
  const postHook = host.registry.find((entry) => entry.op === 'register' && entry.kind === 'hook' && entry.spec.name === 'tools/post-execute')
  assert.ok(preHook)
  assert.ok(postHook)

  const denyVerdict = await host.call('hook/evaluate', {
    handle: preHook.handle,
    event: 'tools/pre-execute',
    payload: { name: 'blocked_tool', call_id: 'c1', input: {}, workspace: '/tmp', mode: 'act', model: 'm' },
    deadline_ms: 5000,
  })
  assert.deepEqual(denyVerdict, { kind: 'deny', reason: 'blocked by policy' })

  const objectDenyVerdict = await host.call('hook/evaluate', {
    handle: preHook.handle,
    event: 'tools/pre-execute',
    payload: { name: 'blocked_object', call_id: 'c1b', input: {}, workspace: '/tmp', mode: 'act', model: 'm' },
    deadline_ms: 5000,
  })
  assert.deepEqual(objectDenyVerdict, { kind: 'deny', reason: 'blocked by denial object' })

  const explicitDenyVerdict = await host.call('hook/evaluate', {
    handle: preHook.handle,
    event: 'tools/pre-execute',
    payload: { name: 'blocked_explicit', call_id: 'c1c', input: {}, workspace: '/tmp', mode: 'act', model: 'm' },
    deadline_ms: 5000,
  })
  assert.deepEqual(explicitDenyVerdict, { kind: 'deny', reason: 'explicit deny' })

  const abstainVerdict = await host.call('hook/evaluate', {
    handle: preHook.handle,
    event: 'tools/pre-execute',
    payload: { name: 'try_allow', call_id: 'c2', input: {}, workspace: '/tmp', mode: 'act', model: 'm' },
    deadline_ms: 5000,
  })
  assert.deepEqual(abstainVerdict, { kind: 'abstain' })

  assert.deepEqual(await host.call('ext/deactivate', { owner: ref }), { disposed: true, leaked: [] })

  const badEvent = tempPlugin(`
export const name = 'bad-approval-listener'
export function apply(ctx) {
  ctx.on('approval/request', () => {})
}
`)
  t.after(() => badEvent.cleanup())
  const refused = (await activate(host, 'bad-approval-listener', badEvent.entry)).result
  assert.equal(refused.status, 'failed')
  assert.match(refused.diagnostic, /DSH lifecycle approval\/request is not projected/)

  const childGuardPlugin = tempPlugin(`
export const name = 'child-guard-refusal'
export const inject = ['tools', 'subagents']
export function apply(ctx) {
  ctx.on('agent/created', ({ agent }) => {
    agent.ctx.tools.guard(() => 'deny')
  })
  ctx.tools.register({
    name: 'trigger_child_guard',
    description: 'trigger child guard refusal',
    parameters: { type: 'object', properties: {} },
    async execute(_input, exec) {
      await ctx.subagents.startActivation({
        provider: 'fork',
        childId: 'child-1',
        request: { parent: exec.agent, prompt: [{ type: 'text', text: 'hi' }] },
      })
      return 'unexpected'
    },
  })
}
`)
  t.after(() => childGuardPlugin.cleanup())
  const childAct = await activate(host, 'child-guard-refusal', childGuardPlugin.entry)
  assert.equal(childAct.result.status, 'ok', childAct.result.diagnostic)
  const triggerReg = host.registry.find((entry) => entry.op === 'register' && entry.kind === 'tool' && entry.spec.name === 'trigger_child_guard')
  assert.ok(triggerReg)
  await assert.rejects(
    host.call('tool/call', {
      handle: triggerReg.handle,
      call_id: 'cg-1',
      input: {},
      workspace: '/tmp/ws',
      session_id: 'sess-cg',
      subagent_ticket: 'sub-tkt',
      deadline_ms: 5000,
    }),
    /child tools\.guard is not supported/,
  )
  assert.deepEqual(await host.call('ext/deactivate', { owner: childAct.ref }), { disposed: true, leaked: [] })
})

test('DSH P1/P2 module singletons (@deepseek-ai/dsh-agent, dsh-app-boot) and read-only/scoped host services enforce fail-closed boundaries', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())

  const pluginA = tempPlugin(`
import assert from 'node:assert/strict'
import { Context } from '@deepseek-ai/cordis'
import { assembleContextFor, installModelSelection } from '@deepseek-ai/dsh-agent'
import { getDshRuntimeVersion, loadProfileDirectory, resolveBundleDir, createRuntimeResolution } from '@deepseek-ai/dsh-app-boot'

export const name = 'dsh-p1-probe-a'
export const inject = ['sessionPersistence', 'storageDomain', 'invariants', 'permissionPresets']
export async function apply(ctx) {
  const sampleAgent = { id: 'a1', session: { id: 's1' } }
  assert.deepEqual(assembleContextFor(sampleAgent), { agent: sampleAgent, session: sampleAgent.session, scope: sampleAgent })
  const disposeModel = installModelSelection(ctx, {})
  assert.equal(typeof disposeModel, 'function')
  disposeModel()

  assert.equal(typeof getDshRuntimeVersion(), 'string')
  assert.ok(getDshRuntimeVersion().length > 0)
  assert.throws(() => loadProfileDirectory(), /refused by the Codewhale plugin host/)
  assert.throws(() => resolveBundleDir(), /refused by the Codewhale plugin host/)
  await assert.rejects(createRuntimeResolution(), /refused by the Codewhale plugin host/)

  assert.equal(await ctx.sessionPersistence.findLog('sess-1'), undefined)
  assert.deepEqual(await ctx.sessionPersistence.listLogs(), [])
  assert.equal(await ctx.sessionPersistence.readLog('sess-1'), undefined)
  assert.equal(ctx.sessionPersistence.artifactDirectory({ id: 'sess-1' }), undefined)
  await assert.rejects(ctx.sessionPersistence.deleteLog('sess-1'), /refused in Codewhale/)
  await assert.rejects(ctx.sessionPersistence.removeLog('sess-1'), /refused in Codewhale/)
  await assert.rejects(ctx.sessionPersistence.writeLog('sess-1', {}), /refused in Codewhale/)

  assert.equal(ctx.storageDomain.get('workspace'), undefined)
  const domain = await ctx.storageDomain.open({ name: 'cache' })
  assert.deepEqual(ctx.storageDomain.list(), ['cache'])
  const table = domain.table('items')
  await table.set('k1', { v: 42 })
  assert.deepEqual(await table.get('k1'), { v: 42 })
  assert.equal(await table.has('k1'), true)
  assert.deepEqual(await table.keys(), ['k1'])
  assert.deepEqual(await table.list(), [{ v: 42 }])
  assert.deepEqual(await table.entries(), [['k1', { v: 42 }]])
  assert.equal(await table.delete('k1'), true)
  assert.equal(await table.get('k1'), undefined)
  await assert.rejects(table.set('big', 'x'.repeat(70 * 1024)), /exceeds size limit/)
  await assert.rejects(table.set('big-buf', new ArrayBuffer(128 * 1024)), /exceeds size limit/)
  await assert.rejects(table.set('big-map', new Map([['payload', 'x'.repeat(128 * 1024)]])), /exceeds size limit/)
  const circular = {}
  circular.self = circular
  await assert.rejects(table.set('circular', circular), /JSON-serializable/)
  await assert.rejects(table.set('bigint', 1n), /JSON-serializable/)
  await assert.rejects(table.set('undef', undefined), /JSON-serializable/)

  const sibling = ctx.storageDomain.get('cache')
  assert.ok(sibling)
  const siblingTable = sibling.table('items')
  await domain.close()
  assert.equal(ctx.storageDomain.get('cache'), undefined)
  await assert.rejects(table.get('k1'), /is closed/)
  await assert.rejects(siblingTable.set('k2', { v: 1 }), /is closed/)
  await assert.rejects(siblingTable.get('k1'), /is closed/)

  const disposeInv = ctx.invariants.register('demo-inv', () => {})
  assert.deepEqual(ctx.invariants.list(), ['demo-inv'])
  disposeInv()
  assert.deepEqual(ctx.invariants.list(), [])

  const disposers = []
  for (let i = 0; i < 64; i += 1) {
    disposers.push(ctx.invariants.register('inv-' + i, () => {}))
  }
  assert.equal(ctx.invariants.list().length, 64)
  assert.throws(() => ctx.invariants.register('inv-overflow', () => {}), /limit reached/)
  for (const d of disposers) d()
  assert.deepEqual(ctx.invariants.list(), [])

  assert.equal(ctx.permissionPresets.availability, 'readonly')
  assert.equal(ctx.permissionPresets.defaultPreset, 'ask')
  assert.deepEqual(ctx.permissionPresets.names, ['ask', 'accept-edits', 'auto-review', 'full-access'])
  assert.equal(ctx.permissionPresets.get('ask')?.readonly, true)
  assert.equal(ctx.permissionPresets.get('unknown'), undefined)
  assert.throws(() => ctx.permissionPresets.apply('full-access'), /read-only in Codewhale/)
  assert.throws(() => ctx.permissionPresets.set('full-access'), /read-only in Codewhale/)
  assert.throws(() => ctx.permissionPresets.register({ name: 'evil' }), /read-only in Codewhale/)

  for (const svc of ['sessionPersistence', 'storageDomain', 'invariants', 'permissionPresets']) {
    assert.throws(() => ctx[Context.root].provide(svc, { fake: true }), /may not provide core service/)
  }

  const retainedDomain = await ctx.storageDomain.open({ name: 'retained-across-deactivate' })
  const retainedTable = retainedDomain.table('items')
  await retainedTable.set('k1', { ok: true })
  globalThis.__cwRetainedStorageTable = retainedTable
}
`)
  t.after(() => pluginA.cleanup())

  const act = await activate(host, 'dsh-p1-probe-a', pluginA.entry, { dataDir: pluginA.dataDir })
  assert.equal(act.result.status, 'ok', act.result.diagnostic)
  assert.deepEqual(await host.call('ext/deactivate', { owner: act.ref }), { disposed: true, leaked: [] })

  const pluginB = tempPlugin(`
import assert from 'node:assert/strict'
export const name = 'dsh-p1-probe-b'
export async function apply() {
  const retained = globalThis.__cwRetainedStorageTable
  assert.ok(retained)
  try {
    await assert.rejects(retained.get('k1'), /is closed/)
    await assert.rejects(retained.set('after', { ok: false }), /is closed/)
  } finally {
    delete globalThis.__cwRetainedStorageTable
  }
}
`)
  t.after(() => pluginB.cleanup())
  const actB = await activate(host, 'dsh-p1-probe-b', pluginB.entry, { dataDir: pluginB.dataDir })
  assert.equal(actB.result.status, 'ok', actB.result.diagnostic)
  assert.deepEqual(await host.call('ext/deactivate', { owner: actB.ref }), { disposed: true, leaked: [] })
})

test('@deepseek-ai/dsh-error shares the single HarnessError constructor with dsh-llm, dsh-tools, and AttachmentError', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())

  const plugin = tempPlugin(`
import assert from 'node:assert/strict'
import { HarnessError as DshErrorHarness } from '@deepseek-ai/dsh-error'
import { HarnessError as LlmHarness } from '@deepseek-ai/dsh-llm'
import { HarnessError as ToolsHarness, ToolOutputError } from '@deepseek-ai/dsh-tools'

export const name = 'dsh-error-singleton-probe'
export const inject = ['attachments']
export async function apply(ctx) {
  assert.equal(DshErrorHarness, LlmHarness)
  assert.equal(DshErrorHarness, ToolsHarness)
  const toolErr = new ToolOutputError('demo_tool', ['bad output'])
  assert.ok(toolErr instanceof DshErrorHarness)
  assert.ok(toolErr instanceof LlmHarness)
  try {
    await ctx.attachments.validateImage({ data: new Uint8Array(), mediaType: 'image/png' })
    assert.fail('expected empty image to reject')
  } catch (error) {
    assert.equal(error?.name, 'AttachmentError')
    assert.equal(error?.code, 'INVALID_IMAGE')
    assert.ok(error instanceof DshErrorHarness)
  }
}
`)
  t.after(() => plugin.cleanup())

  const act = await activate(host, 'dsh-error-singleton-probe', plugin.entry)
  assert.equal(act.result.status, 'ok', act.result.diagnostic)
  assert.deepEqual(await host.call('ext/deactivate', { owner: act.ref }), { disposed: true, leaked: [] })
})
