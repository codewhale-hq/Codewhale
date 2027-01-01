import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { activate, startHost } from './harness.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const hash = (value) => createHash('sha256').update(value).digest('hex')

function temporary(t) {
  const root = mkdtempSync(join(tmpdir(), 'cw-dsh-04-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  return root
}

function pluginFile(t, source) {
  const entry = join(temporary(t), 'index.mjs')
  writeFileSync(entry, source)
  return entry
}

const EARLIER = `
import { Context, Service } from '@deepseek-ai/cordis'
import { defineTool } from '@deepseek-ai/dsh-tools'
class Shared extends Service {
  constructor(ctx) { super(ctx, 'earlierShared') }
  config(base, head) { return this[Service.resolveConfig](base, head) }
}
export const name = 'earlier'
export const inject = ['tools']
export async function apply(ctx) {
  const order = []
  ctx.on('earlier/order', () => { order.push('second') })
  ctx.on('earlier/order', () => { order.push('first') }, true)
  ctx.emit('earlier/order')
  await ctx.plugin(Shared)
  const shared = ctx.get('earlierShared')
  ctx.tools.register(defineTool({
    name: 'earlier_probe', description: 'd', parameters: {},
    output: { schema: { type: 'object', additionalProperties: true }, render: (_args, value) => [{ type: 'text', text: JSON.stringify(value) }] },
    async execute() {
      return { root: ctx.root === ctx[Context.root], order, config: shared.config({ a: 1, b: 1 }, { b: 2 }) }
    },
  }))
}
`

const CURRENT = `
import { Context, Service } from '@deepseek-ai/cordis'
import { defineTool } from '@deepseek-ai/dsh-tools'
class Shared extends Service {
  constructor(ctx) { super(ctx, 'current.shared') }
  settings() { return this[Service.resolveIntercept]() }
}
export const name = 'current'
export const inject = { tools: null }
export async function apply(ctx) {
  const order = []
  ctx.on('current/order', () => { order.push('second') })
  ctx.on('current/order', () => { order.push('first') }, { prepend: true })
  ctx.emit('current/order')
  await ctx.plugin(Shared)
  const names = []
  await ctx.plugin({ inject: ['current:shared'], apply(inner) { names.push(inner['current:shared'] !== undefined, inner.fiber.signal instanceof AbortSignal) } })
  ctx.tools.register(defineTool({
    name: 'current_probe', description: 'd', parameters: {},
    output: { schema: { type: 'object', additionalProperties: true }, render: (_args, value) => [{ type: 'text', text: JSON.stringify(value) }] },
    async execute() { return { root: ctx[Context.root] !== undefined, order, names } },
  }))
}
`

test('a DSH 0.2.x plugin and a DSH 0.4 plugin run together in one host', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const earlier = await activate(host, 'earlier', pluginFile(t, EARLIER))
  const current = await activate(host, 'current', pluginFile(t, CURRENT))
  assert.equal(earlier.result.status, 'ok', earlier.result.diagnostic)
  assert.equal(current.result.status, 'ok', current.result.diagnostic)
  const call = async (name) => {
    const { handle } = host.registry.find((row) => row.op === 'register' && row.spec?.name === name)
    return (await host.call('tool/call', { handle, input: {}, call_id: name, deadline_ms: 5000 })).structured
  }
  assert.deepEqual(await call('earlier_probe'), { root: true, order: ['first', 'second'], config: { a: 1, b: 2 } })
  assert.deepEqual(await call('current_probe'), { root: true, order: ['first', 'second'], names: [true, true] })
  assert.deepEqual(await host.call('ext/deactivate', { owner: earlier.ref }), { disposed: true, leaked: [] })
  assert.deepEqual((await call('current_probe')).order, ['first', 'second'])
})

function composition(t, files, layer) {
  const root = temporary(t)
  mkdirSync(join(root, 'source'))
  const modules = Object.entries(files).map(([path, source]) => {
    writeFileSync(join(root, 'source', path), source)
    return { name: `./${path}`, path, sha256: hash(source) }
  })
  const spec = { version: 1, layers: [{ path: 'base.yml', sha256: hash(layer), source: layer }], modules, files: Object.fromEntries(modules.map((m) => [m.path, m.sha256])) }
  writeFileSync(join(root, 'composition.json'), JSON.stringify(spec))
  const entry = join(root, 'index.mjs')
  writeFileSync(entry, `import {mountReviewedComposition} from '@codewhale/dsh-composition'; import spec from './composition.json' with {type:'json'}; export async function apply(ctx) {await mountReviewedComposition(ctx,new URL('./source/',import.meta.url).href,spec)}`)
  return entry
}

for (const [provided, consumed] of [['timer', 'std:timer'], ['std:timer', 'timer']]) {
  test(`a composition timer provided as ${provided} satisfies a row that injects ${consumed}`, async (t) => {
    const host = await startHost()
    t.after(() => host.stop())
    const entry = composition(t, {
      'timer.mjs': `import {Service} from '@deepseek-ai/cordis'; export default class T extends Service { constructor(ctx) { super(ctx, ${JSON.stringify(provided)}) } tick() { return 'ticked' } }`,
      'user.mjs': `export const inject = ['prompt', ${JSON.stringify(consumed)}]; export function apply(ctx) { ctx.prompt.registerSection({ id: 'timer', text: ctx[${JSON.stringify(consumed)}].tick() }) }`,
    }, `- insert:\n  - id: scope\n    name: cordis:group\n    group: true\n    isolate: { ${JSON.stringify(provided)}: true }\n    config:\n    - { id: t, name: ./timer.mjs }\n    - { id: u, name: ./user.mjs }\n`)
    const { ref, result } = await activate(host, 'timers', entry)
    assert.equal(result.status, 'ok', result.diagnostic)
    assert.ok(host.registry.some((row) => row.kind === 'prompt_section' && row.spec.description === 'ticked'))
    assert.deepEqual(await host.call('ext/deactivate', { owner: ref }), { disposed: true, leaked: [] })
  })
}

function review(layer) {
  const spec = { version: 1, layers: [{ path: 'base.yml', sha256: hash(layer), source: layer }], modules: [], files: {} }
  return spawnSync(process.execPath, [join(here, '..', 'dist', 'dsh-composition-review.mjs')], { input: JSON.stringify(spec), encoding: 'utf8', timeout: 5000 })
}

test('reviewed YAML keeps the scalar, alias, expression and key rules it had before the parser change', () => {
  const layer = [
    '- insert:', '  - id: a', '    name: ./a.mjs', '    config:', '      &shared',
    '      plain: yes', '      yes: True', '      none: ~', '      empty:', '      hex: 0x1F', '      octal: 0o17',
    '      leading: 017', '      under: 1_000', '      exp: 1e3', '      date: 2024-01-01', '      quoted: "\\x41"',
    '      expr: !!js 1 + 1', '      block: |', '        x', '        y', '      <<: { merged: no }',
    '  - id: b', '    name: ./b.mjs', '    config: *shared',
  ].join('\n')
  const result = review(layer)
  assert.equal(result.status, 0, result.stderr)
  const { entries } = JSON.parse(result.stdout)
  assert.deepEqual(entries[0].config, {
    plain: 'yes', yes: true, none: null, empty: null, hex: 31, octal: 15, leading: 17, under: '1_000', exp: 1000,
    date: '2024-01-01', quoted: 'A', expr: { __jsExpr: '1 + 1' }, block: 'x\ny\n', '<<': { merged: 'no' },
  })
  assert.deepEqual(entries[1].config, entries[0].config)
})

test('reviewed YAML refuses duplicate keys, several documents, unknown tags and non-plain values', () => {
  const row = (config) => `- insert:\n  - id: a\n    name: ./a.mjs\n    config: ${config}\n`
  for (const layer of [row('{ a: 1, a: 2 }'), `${row('{}')}---\n- {}\n`, row('!unknown x'), row('{ a: !!set { x } }'), row('{ a: !!binary aGk= }'), row('{ a: !!timestamp 2024-01-01 }'), row('*missing')]) {
    assert.notEqual(review(layer).status, 0, layer)
  }
})

test('reviewing a patch that replaces a group config is reproducible', () => {
  const layer = '- insert:\n  - { id: g, name: cordis:group, group: true, config: [] }\n- id: g\n  config:\n  - name: ./anonymous.mjs\n'
  const first = review(layer)
  assert.equal(first.status, 0, first.stderr)
  assert.equal(first.stdout, review(layer).stdout)
  assert.deepEqual(JSON.parse(first.stdout).entries[0].config, [{ name: './anonymous.mjs' }])
})

const toolHandle = (host, name) => host.registry.findLast((row) => row.op === 'register' && row.kind === 'tool' && row.spec.name === name).handle
const callTool = async (host, name, extra = {}) => host.call('tool/call', { handle: toolHandle(host, name), input: {}, call_id: name, deadline_ms: 5000, ...extra })

async function activateSource(host, t, id, source) {
  return activate(host, id, pluginFile(t, source))
}

test('dsh-tools serves the 0.4 definition surface and keeps the runtime classes out', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const ok = await activateSource(host, t, 'surface', `
import assert from 'node:assert/strict'
import * as tools from '@deepseek-ai/dsh-tools'
import '@deepseek-ai/dsh-tools/types'
import * as pipeline from '@deepseek-ai/dsh-tools/pipeline'
import { HarnessError } from '@deepseek-ai/dsh-error'
export function apply() {
  for (const name of ['HostUnavailableError', 'HostUnsupportedError', 'ToolCompositionError', 'ToolContextUnavailableError', 'ToolNotFoundError', 'ToolRegistryUnavailableError']) assert.ok(tools[name].prototype instanceof HarnessError, name)
  assert.equal(new tools.ToolNotFoundError('x', 'use run_code').message, 'unknown tool "x": use run_code')
  assert.equal(new tools.ToolNotFoundError('x', ['a', 'b']).message, 'unknown tool "x"; tools you can call directly: a, b')
  const definition = tools.defineTool({ name: 'a', description: 'd', parameters: {}, host: 'bound', guidance: { order: 'TOOLS', text: 'hi' }, output: { schema: { type: 'json' }, render: () => [] }, execute: async () => null })
  assert.equal(definition.host, 'bound')
  assert.equal(definition.guidance.text, 'hi')
  const step = pipeline.ToolStep.capture({ getAll: () => [definition] })
  assert.ok(step.declares(definition) && !step.declares({ ...definition }))
  assert.equal(tools.ToolRuntime, undefined)
  assert.equal(tools.ToolStep, undefined)
  assert.deepEqual(Object.keys(pipeline).sort(), ['DEFAULT_MAX_PARALLEL_TOOL_CALLS', 'ToolStep'])
}
`)
  assert.equal(ok.result.status, 'ok', ok.result.diagnostic)
  for (const source of ["import { ToolRuntime } from '@deepseek-ai/dsh-tools'; export function apply() {}", "import { ToolExecutionPipeline } from '@deepseek-ai/dsh-tools/pipeline'; export function apply() {}"]) {
    assert.equal((await activateSource(host, t, 'runtime-import', source)).result.status, 'failed')
  }
})

test('tool guidance becomes one prompt section for each section name and leaves with its last tool', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const { result } = await activateSource(host, t, 'guidance', `
export const inject = ['tools']
export function apply(ctx) {
  const tool = (name, guidance) => ctx.tools.register({ name, description: 'd', parameters: { type: 'object' }, guidance, execute: async () => null })
  tool('alone', { order: 'TOOLS', text: 'Use alone sparingly.' })
  const text = (names) => 'Files: ' + names.join(', ')
  tool('write_a', { section: 'tool:files', order: 'TOOLS', text })
  const dispose = tool('read_a', { section: 'tool:files', order: 'TOOLS', text })
  ctx.tools.register({ name: 'drop', description: 'd', parameters: { type: 'object' }, async execute() { await dispose(); return null } })
}
`)
  assert.equal(result.status, 'ok', result.diagnostic)
  const live = () => {
    const gone = new Set(host.registry.filter((row) => row.op === 'unregister').map((row) => row.handle))
    return host.registry.filter((row) => row.op === 'register' && row.kind === 'prompt_section' && !gone.has(row.handle)).map((row) => [row.spec.name, row.spec.description])
  }
  assert.deepEqual(live(), [['tool-alone', 'Use alone sparingly.'], ['tool-files', 'Files: read_a, write_a']])
  await callTool(host, 'drop')
  await callTool(host, 'alone')
  assert.deepEqual(live(), [['tool-alone', 'Use alone sparingly.'], ['tool-files', 'Files: write_a']])
  for (const guidance of ["'text'", '{ text: 3 }', "{ section: 4, text: 'x' }", '{ text: async () => "later" }']) {
    const bad = await activateSource(host, t, 'bad-guidance', `export const inject = ['tools']; export function apply(ctx) { ctx.tools.register({ name: 'g', guidance: ${guidance}, execute() {} }) }`)
    assert.equal(bad.result.status, 'failed', guidance)
  }
})

test('a tool that targets another machine is refused before its body runs', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const { result } = await activateSource(host, t, 'hosts', `
export const inject = ['tools']
export function apply(ctx) {
  let runs = 0
  const tool = (name, fields) => ctx.tools.register({ name, description: 'd', parameters: { type: 'object' }, async execute() { return ++runs }, ...fields })
  const remote = () => ({ id: 'build-box', cwd: '/srv' })
  tool('local', { host: 'bound', resolveHost: () => undefined, origin: { name: 'local' } })
  tool('bound', { host: 'bound', resolveHost: remote })
  tool('unsupported', { resolveHost: remote })
  tool('later', { host: 'bound', resolveHost: async () => undefined })
  tool('throws', { host: 'bound', resolveHost() { throw new Error('no route to host') } })
  tool('explicit', { host: 'explicit', resolveHost: remote })
}
`)
  assert.equal(result.status, 'ok', result.diagnostic)
  assert.equal((await callTool(host, 'local')).structured, 1)
  await assert.rejects(callTool(host, 'bound'), /host "build-box" is unavailable/)
  await assert.rejects(callTool(host, 'unsupported'), /runs only on the local host/)
  await assert.rejects(callTool(host, 'later'), /is unavailable/)
  await assert.rejects(callTool(host, 'throws'), /no route to host/)
  assert.equal((await callTool(host, 'explicit')).structured, 2)
  for (const fields of ["host: 'remote'", "resolveHost: 'build-box'", "origin: 'x'"]) {
    const bad = await activateSource(host, t, 'bad-host', `export const inject = ['tools']; export function apply(ctx) { ctx.tools.register({ name: 'h', ${fields}, execute() {} }) }`)
    assert.equal(bad.result.status, 'failed', fields)
  }
})

test('timeoutMs ends the call, aborts its signal and cancels what it asked the core for', async (t) => {
  const host = await startHost({ coreCall: () => new Promise(() => {}) })
  t.after(() => host.stop())
  const { result } = await activateSource(host, t, 'timeouts', `
export const inject = ['tools']
export function apply(ctx) {
  let aborted = 0
  const tool = (name, timeoutMs, execute) => ctx.tools.register({ name, description: 'd', parameters: { type: 'object' }, ...(timeoutMs === undefined ? {} : { timeoutMs }), execute })
  tool('deaf', 40, (_input, exec) => { exec.signal.addEventListener('abort', () => aborted++); return new Promise(() => {}) })
  tool('nested', 40, (_input, exec) => exec.core.call('read_file', {}))
  tool('quick', 2000, async (_input, exec) => ({ aborted: exec.signal.aborted }))
  tool('long', Number.MAX_SAFE_INTEGER, async () => 'done')
  tool('count', undefined, async () => aborted)
}
`)
  assert.equal(result.status, 'ok', result.diagnostic)
  await assert.rejects(callTool(host, 'deaf'), /tool call timed out after 40ms/)
  assert.equal((await callTool(host, 'count')).structured, 1)
  await assert.rejects(callTool(host, 'nested', { ticket: 'ticket-1' }), /tool call timed out after 40ms/)
  if (host.cancels.length === 0) await host.waitFor((message) => message.method === '$/cancel')
  assert.deepEqual(host.cancels, [host.coreCalls[0].id])
  assert.deepEqual((await callTool(host, 'quick')).structured, { aborted: false })
  assert.equal((await callTool(host, 'long')).structured, 'done')
})

test('listeners that would gate web access are refused, also through the root context', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  for (const event of ['webserver/authorize', 'webserver/request', 'webserver/upgrade']) {
    for (const ctx of ['ctx', "ctx[Symbol.for('cordis.root')]"]) {
      const { result } = await activateSource(host, t, 'gate', `export function apply(ctx) { ${ctx}.on('${event}', () => ({ kind: 'deny', status: 403 })) }`)
      assert.equal(result.status, 'failed', `${event} on ${ctx}`)
      assert.match(result.diagnostic, /never runs in Codewhale/)
    }
  }
})

test('agent/request-finish and agent/request-error listeners load with a warning', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  for (const event of ['agent/request-finish', 'agent/request-error']) {
    const { result } = await activateSource(host, t, 'outcomes', `export function apply(ctx) { ctx.on('${event}', (_payload, next) => next()) }`)
    assert.equal(result.status, 'ok', result.diagnostic)
    assert.ok(host.logs.some((row) => row.level === 'warn' && row.msg.startsWith(`${event} listeners do not run`)))
  }
})

const CHILDREN = `
import { join } from 'node:path'
export const inject = ['tools', 'subagents', 'agents', 'workspaceRegistry']
export function apply(ctx) {
  const stopped = []
  ctx.on('workspace/session-stop', ({ sessionId, sessionIds }) => { stopped.push([sessionId, [...sessionIds]]) })
  const tool = (name, execute) => ctx.tools.register({ name, description: 'd', parameters: { type: 'object' }, async execute(input, exec) {
    try { return await execute(input, exec) } catch (error) { return { refused: error.message } }
  } })
  const prompt = [{ type: 'text', text: 'Review the diff' }]
  tool('shapes', async (_input, { agent: parent }) => {
    const nested = await ctx.subagents.startActivation({ provider: 'spawn', childId: 'earlier', request: { parent, prompt } })
    const flat = await ctx.subagents.startActivation({ provider: 'spawn', label: 'review', name: 'reviewer', childId: 'current', delivery: 'caller', parent, prompt, maxDepth: 1, signal: new AbortController().signal })
    const auto = await ctx.subagents.startActivation({ provider: 'spawn', delivery: 'caller', parent, prompt })
    const result = await flat.result
    await flat.dispose()
    return { names: [nested.name, flat.name, auto.name], generated: auto.childId.length > 0, stop: result.stopReason, stopped }
  })
  tool('start', async (input, { agent: parent }) => {
    await ctx.subagents.startActivation({ provider: 'spawn', parent, prompt, ...input })
    return 'started'
  })
  tool('both', async (_input, { agent: parent }) => { await ctx.subagents.startActivation({ provider: 'spawn', parent, prompt, request: { parent, prompt } }) })
  tool('twice', async (_input, { agent: parent }) => {
    for (let i = 0; i < 2; i++) await ctx.subagents.startActivation({ provider: 'spawn', name: 'same', parent, prompt })
  })
  tool('create', async (input) => {
    const order = []
    const { agent, dispose } = await ctx.agents.create({
      sessionId: 'created', agentOptions: { model: 'small' }, ...input,
      setup: (agentCtx) => { order.push('setup'); agentCtx.tools.restrict({ deny: ['exec_shell'] }) },
    })
    await agent.whenIdle()
    order.push('idle')
    agent.followup({ role: 'user', content: prompt })
    agent.steer({ role: 'user', content: [{ type: 'text', text: 'Hurry' }] })
    await agent.whenIdle()
    await dispose()
    let closed
    try { agent.followup({ content: prompt }) } catch (error) { closed = error.message }
    return { id: agent.id, cwd: agent.session.header.cwd, order, closed, stopped }
  })
  tool('workspace', async () => {
    const registry = ctx.workspaceRegistry
    const [workspace] = registry.list()
    const { environments } = registry
    const environment = environments.require(workspace.defaultEnvironmentId)
    const errors = []
    for (const attempt of [() => environments.require('other'), () => environments.setResources(workspace.defaultEnvironmentId, []), () => workspace.setTitle('x')]) {
      try { await attempt() } catch (error) { errors.push(error.message) }
    }
    return {
      earlier: registry.get(workspace.path) !== undefined && workspace.id === workspace.path,
      main: environments.mainDirectory(workspace.defaultEnvironmentId) === workspace.path,
      same: environments.get(environment.id).id === environment.id,
      none: environments.get('other') === undefined,
      resources: environment.resources, sessionIds: workspace.sessionIds, errors,
      unavailable: await environments.unavailable([...environment.resources, { kind: 'dir', path: join(workspace.path, 'absent') }]),
    }
  })
}
`

const childCore = (params, _id, method) => method === 'subagent/result'
  ? { stop_reason: 'end_turn', output: [{ type: 'text', text: 'ok' }], omitted_blocks: 0 }
  : method === 'subagent/dispose' ? {} : { child_id: params.child_id, message_id: 'message-1' }

test('sub-agents accept the 0.2.x and 0.4 request shapes, and agents.create starts a child on its first message', async (t) => {
  const host = await startHost({ subagent: childCore })
  t.after(() => host.stop())
  const { result } = await activateSource(host, t, 'children', CHILDREN)
  assert.equal(result.status, 'ok', result.diagnostic)
  const workspace = temporary(t)
  const root = { session_id: 'session-root', workspace, subagent_ticket: 'ticket-1' }
  const call = async (name, input = {}, identity = root) => (await callTool(host, name, { input, ...identity })).structured

  assert.deepEqual(await call('shapes'), { names: ['agent-1', 'reviewer', 'agent-2'], generated: true, stop: 'end_turn', stopped: [['current', ['current']]] })
  const starts = host.subagents.filter((row) => row.method === 'subagent/start')
  assert.deepEqual(starts.map((row) => row.prompt), Array(3).fill('Review the diff'))
  assert.ok(starts.every((row) => row.member_name === undefined))

  const before = host.subagents.length
  for (const [input, reason] of [[{ maxDepth: 0 }, /maxDepth 0/], [{ name: 'lead' }, /child name/], [{ name: 'Bad Name' }, /child name/], [{ cwd: '/elsewhere' }, /cwd/], [{ agentPreset: 'other' }, /agentPreset/]]) {
    assert.match((await call('start', input)).refused, reason)
  }
  assert.match((await call('both')).refused, /give the child task once/)
  assert.equal(host.subagents.length, before)
  assert.match((await call('twice')).refused, /already in use/)

  const from = host.subagents.length
  const created = await call('create')
  assert.deepEqual(created, { id: 'created', cwd: workspace, order: ['idle', 'setup'], closed: 'the agent is disposed', stopped: [['current', ['current']], ['created', ['created']]] })
  const sent = host.subagents.slice(from)
  assert.deepEqual(sent.map((row) => row.method), ['subagent/start', 'subagent/prompt', 'subagent/result', 'subagent/dispose'])
  assert.equal(sent[0].model, 'small')
  assert.equal(sent[0].delivery, 'caller')
  assert.deepEqual(sent[0].denied_tools, ['exec_shell'])
  assert.deepEqual([sent[1].prompt, sent[1].mode], ['Hurry', 'steer'])
  assert.match((await call('create', { meta: { cwd: '/elsewhere' } })).refused, /cwd must be omitted/)
  assert.match((await call('create', { meta: { agentPreset: 'x' } })).refused, /agentPreset/)
  assert.match((await call('create', {}, { ...root, agent_id: 'child' })).refused, /root tool invocation/)
  assert.match((await call('create', {}, { session_id: 'session-root', workspace })).refused, /root tool invocation/)
})

test('a child that cannot start rejects whenIdle', async (t) => {
  const host = await startHost({ subagent: () => ({ error: { code: -32003, message: 'the user declined the child' } }) })
  t.after(() => host.stop())
  await activateSource(host, t, 'children', CHILDREN)
  const answer = await callTool(host, 'create', { session_id: 's', workspace: temporary(t), subagent_ticket: 't' })
  assert.deepEqual(answer.structured, { refused: 'the user declined the child' })
})

test('workspaces answer the 0.2.x path fields and the 0.4 environment fields', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  await activateSource(host, t, 'children', CHILDREN)
  const workspace = temporary(t)
  const answer = (await callTool(host, 'workspace', { session_id: 'session-root', workspace })).structured
  assert.deepEqual(answer, {
    earlier: true, main: true, same: true, none: true,
    resources: [{ kind: 'dir', path: workspace }], sessionIds: ['session-root'],
    errors: ["no environment has the id 'other'", 'workspaceRegistry is read-only in Codewhale', 'workspaceRegistry is read-only in Codewhale'],
    unavailable: [{ kind: 'dir', path: join(workspace, 'absent') }],
  })
})

test('MCP rows map the 0.4 startup timeout and refuse what the Engine cannot honor', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const mount = (config) => activate(host, 'mcp-row', composition(t, {}, JSON.stringify([{ insert: [{ id: 'm', name: '@deepseek-ai/dsh-mcp-client', config: { serverName: 'm', transport: 'streamable-http', url: 'http://127.0.0.1:3000/mcp', ...config } }] }])))
  const accepted = await mount({
    toolCallTimeoutMs: 60000, startupTimeoutMs: 15000, closeTimeoutMs: 5000, expandTemplates: false, maxInstructionBytes: 32768,
    reconnect: { enabled: true, initialDelayMs: 500, maxDelayMs: 30000, maxAttempts: 10 }, toolLoading: 'eager', catalogDescriptionMaxLength: 160,
  })
  assert.equal(accepted.result.status, 'ok', accepted.result.diagnostic)
  const definition = JSON.parse(host.registry.find((row) => row.kind === 'mcp_server').spec.description)
  assert.deepEqual(definition.extensions, { 'net.codewhale': { execute_timeout: 60, connect_timeout: 15 } })
  const registered = host.registry.length
  for (const config of [
    { startupTimeoutMs: 1500 }, { closeTimeoutMs: 1000 }, { expandTemplates: true }, { maxInstructionBytes: 100 }, { reconnect: { enabled: false } },
    { reconnect: { jitter: true } }, { toolLoading: 'on-demand' }, { catalogDescriptionMaxLength: 1 }, { oauth: { credentialKey: 'mcp-client/x' } },
  ]) {
    const { result } = await mount(config)
    assert.equal(result.status, 'failed', JSON.stringify(config))
    assert.match(result.diagnostic, /MCP/)
  }
  assert.equal(host.registry.length, registered)
})
