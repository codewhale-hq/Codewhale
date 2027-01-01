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
