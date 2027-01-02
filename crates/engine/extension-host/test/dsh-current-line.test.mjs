import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { BUNDLE, FIXTURES, HOST_ARGS, HOST_ENV, activate, startHost } from './harness.mjs'
import { SLOTS, currentTable, readCatalog, updateTable } from '../scripts/gen-dsh-slots.mjs'
import { inlineOwnManifest, shakeable } from '../scripts/bundle-dsh-libraries.mjs'

const here = dirname(fileURLToPath(import.meta.url))
const hash = (value) => createHash('sha256').update(value).digest('hex')
const compatibility = JSON.parse(readFileSync(join(here, '..', 'src', 'dsh', 'compatibility.json'), 'utf8'))

function temporary(t) {
  const root = mkdtempSync(join(tmpdir(), 'cw-dsh-line-'))
  t.after(() => rmSync(root, { recursive: true, force: true }))
  return root
}

function plugin(t, source) {
  const entry = join(temporary(t), 'index.mjs')
  writeFileSync(entry, source)
  return entry
}

function composition(t, files, extra = {}, more = []) {
  const root = temporary(t)
  for (const [path, source] of Object.entries(files)) {
    mkdirSync(dirname(join(root, 'source', path)), { recursive: true })
    writeFileSync(join(root, 'source', path), source)
  }
  const rows = Object.keys(files).filter((path) => /^row[^/]*\.mjs$/.test(path))
  const layer = JSON.stringify([{ insert: [...rows.map((path) => ({ id: path.slice(0, -4), name: `./${path}` })), ...more] }])
  const spec = {
    version: 1,
    layers: [{ path: 'base.json', sha256: hash(layer), source: layer }],
    modules: rows.map((path) => ({ name: `./${path}`, path, sha256: hash(files[path]) })),
    files: Object.fromEntries(Object.entries(files).map(([path, source]) => [path, hash(source)])),
    ...extra,
  }
  writeFileSync(join(root, 'composition.json'), JSON.stringify(spec))
  const entry = join(root, 'index.mjs')
  writeFileSync(entry, "import {mountReviewedComposition} from '@codewhale/dsh-composition'; import spec from './composition.json' with {type:'json'}; export async function apply(ctx) {await mountReviewedComposition(ctx,new URL('./source/',import.meta.url).href,spec)}")
  return entry
}

test('the host and the reviewer run from a folder that holds nothing else, as an installed Codewhale runs them', async (t) => {
  const alone = join(temporary(t), 'digest')
  mkdirSync(alone)
  const bundle = join(alone, 'codewhale-extension-host.mjs')
  const reviewer = join(alone, 'dsh-composition-review.mjs')
  copyFileSync(BUNDLE, bundle)
  copyFileSync(join(dirname(BUNDLE), 'dsh-composition-review.mjs'), reviewer)
  const host = await startHost({ bundle })
  t.after(() => host.stop())
  assert.equal(host.hello.bundle_sha256, hash(readFileSync(BUNDLE)))
  const { result } = await activate(host, 'alone', join(FIXTURES, 'native-dsh-composition', 'native', 'index.mjs'), { data_dir: alone })
  assert.equal(result.status, 'ok', result.diagnostic)
  const layer = JSON.stringify([{ insert: [{ id: 'a', name: './row.mjs' }] }])
  const spec = { version: 1, layers: [{ path: 'base.json', sha256: hash(layer), source: layer }], modules: [], files: {} }
  const reviewed = spawnSync(process.execPath, [...HOST_ARGS, reviewer], { input: JSON.stringify(spec), encoding: 'utf8', timeout: 10_000, env: { ...process.env, ...HOST_ENV } })
  assert.equal(reviewed.status, 0, reviewed.stderr)
  assert.equal(JSON.parse(reviewed.stdout).entries[0].name, './row.mjs')
})

test('a bundled library may read its own manifest and no other file beside itself', () => {
  const path = join(here, '..', 'node_modules', '@deepseek-ai', 'dsh-llm', 'lib', 'index.js')
  assert.equal(inlineOwnManifest('const { version } = createRequire(import.meta.url)("../package.json");', path),
    'const { version } = ({"name":"@deepseek-ai/dsh-llm","version":"0.4.0-rc.1"});')
  assert.throws(() => inlineOwnManifest('createRequire(import.meta.url)("./native.cjs")', path), /requires a file that the bundle does not carry/)
})

test('unused parts of a bundled library stay out of the bundle', () => {
  assert.equal(shakeable('import { z as z$1 } from "zod";'), "import * as z$1 from 'zod';")
  assert.equal(shakeable('import { z } from \'zod\''), "import * as z from 'zod';")
  const host = readFileSync(BUNDLE, 'utf8')
  const reviewer = readFileSync(join(dirname(BUNDLE), 'dsh-composition-review.mjs'), 'utf8')
  for (const name of ['rrule', 'undici', 'jsbi']) assert.ok(!host.includes(`// node_modules/${name}/`), name)
  for (const name of ['zod', 'acorn', '@deepseek-ai/dsh-tools']) {
    assert.ok(host.includes(`// node_modules/${name}/`), name)
    assert.ok(!reviewer.includes(`// node_modules/${name}/`), name)
  }
  for (const source of ['src/root.ts', 'src/rpc.ts', 'src/dsh/resolve-hooks.ts']) assert.ok(!reviewer.includes(`// ${source}`), source)
})

test('a plugin cannot replace the modules that later plugins import', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const swap = await activate(host, 'swaps-modules', plugin(t, `const key = Symbol.for('codewhale.extension-host.modules')
export function apply() {
  const shared = globalThis[key]
  const attempts = [
    () => { globalThis[key] = {} },
    () => { Object.defineProperty(globalThis, key, { value: {} }) },
    () => { delete globalThis[key] },
    () => { shared['@deepseek-ai/dsh-tools'] = {} },
    () => { shared['@deepseek-ai/dsh-tools'].defineTool = () => {} },
  ]
  for (const attempt of attempts) {
    let refused = false
    try { attempt() } catch { refused = true }
    if (!refused) throw new Error('replaced by ' + attempt)
  }
}
`))
  assert.equal(swap.result.status, 'ok', swap.result.diagnostic)
  const mount = await activate(host, 'reads-composition', plugin(t, `import * as composition from '@codewhale/dsh-composition'
export function apply() { const names = Object.keys(composition).sort().join(); if (names !== 'mountReviewedComposition,mountReviewedPreset') throw new Error(names) }
`))
  assert.equal(mount.result.status, 'ok', mount.result.diagnostic)
})

test('every module the compatibility table names imports, and the table names nothing more', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const names = compatibility.host_modules
  const all = await activate(host, 'imports-all', plugin(t, `${names.map((name, i) => `import * as m${i} from ${JSON.stringify(name)}`).join('\n')}
export function apply() {
  const empty = [${names.map((name, i) => `[${JSON.stringify(name)}, m${i}]`).join(', ')}].filter(([, module]) => Object.keys(module).length === 0)
  if (empty.length) throw new Error('empty: ' + empty.map(([name]) => name))
}
`))
  assert.equal(all.result.status, 'ok', all.result.diagnostic)
  const bundled = readFileSync(join(here, '..', 'src', 'dsh', 'modules.ts'), 'utf8').matchAll(/^ {2}'?([@a-z][^':]*)'?: (?:over\(|earlier\.)/gm)
  assert.deepEqual([...bundled].map((match) => match[1]).sort(), [...names].sort())
})

test('a package built for DSH 0.2.x keeps ctx.root and the boolean prepend argument', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const { result } = await activate(host, 'earlier', plugin(t, `import { Context } from '@deepseek-ai/cordis'
export function apply(ctx) {
  if (ctx.root !== ctx[Context.root]) throw new Error('ctx.root is not the root context')
  const order = []
  ctx.on('earlier/order', () => { order.push('plain') })
  ctx.on('earlier/order', () => { order.push('first') }, true)
  ctx.on('earlier/order', () => { order.push('last') }, false)
  ctx.emit('earlier/order')
  if (order.join() !== 'first,plain,last') throw new Error('order: ' + order)
}
`))
  assert.equal(result.status, 'ok', result.diagnostic)
})

test('the boolean prepend argument cannot put a listener ahead of the core admission order', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  for (const [name, option] of [['boolean', 'true'], ['object', '{ prepend: true }']]) {
    const { result } = await activate(host, `ahead-${name}`, plugin(t, `export function apply(ctx) { ctx.on('tools/pre-execute', () => ({ kind: 'abstain' }), ${option}) }\n`))
    assert.equal(result.status, 'failed', name)
    assert.match(result.diagnostic, /prepend\/global are unsupported/)
  }
})

test('a DSH package loads from the reviewed closure that carries it, never in place of a shared one', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const manifest = (name) => JSON.stringify({ name, version: '0.4.0-rc.1', type: 'module', exports: { '.': './index.js', './deep': './deep.js' } })
  const carried = composition(t, {
    'row.mjs': "import { x } from '@deepseek-ai/dsh-example';export function apply(){if(x!=='HarnessError')throw new Error(x)}",
    'node_modules/@deepseek-ai/dsh-example/package.json': manifest('@deepseek-ai/dsh-example'),
    'node_modules/@deepseek-ai/dsh-example/index.js': "import {HarnessError} from '@deepseek-ai/dsh-error';export const x=HarnessError.name",
  })
  const loaded = (await activate(host, 'carries', carried)).result
  assert.equal(loaded.status, 'ok', loaded.diagnostic)
  for (const [name, specifier] of [['cordis', '@deepseek-ai/cordis/deep'], ['error', '@deepseek-ai/dsh-error/deep'], ['cosmokit', 'cosmokit/deep']]) {
    const own = specifier.slice(0, -'/deep'.length)
    const second = composition(t, {
      'row.mjs': `import { x } from ${JSON.stringify(specifier)};export function apply(){throw new Error('loaded '+x)}`,
      [`node_modules/${own}/package.json`]: manifest(own),
      [`node_modules/${own}/deep.js`]: 'export const x=1',
      [`node_modules/${own}/index.js`]: 'export const x=1',
    })
    const refused = (await activate(host, `second-${name}`, second)).result
    assert.equal(refused.status, 'failed', specifier)
    assert.match(refused.diagnostic, /requires `/)
    assert.doesNotMatch(refused.diagnostic, /loaded/)
  }
})

test("a composition's own service is its own: another plugin can neither read it nor collide with it", async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const board = (label) => composition(t, {
    'row-a.mjs': `export function apply(ctx){ctx.provide('taskBoard',{label:${JSON.stringify(label)}})}`,
    'row-b.mjs': `export const inject=['taskBoard'];export function apply(ctx){if(ctx.taskBoard.label!==${JSON.stringify(label)})throw new Error('foreign board '+ctx.taskBoard.label)}`,
  })
  for (const label of ['first', 'second']) {
    const { result } = await activate(host, `board-${label}`, board(label))
    assert.equal(result.status, 'ok', result.diagnostic)
  }
  const reader = await activate(host, 'reader', composition(t, { 'row.mjs': "export const inject=['taskBoard'];export function apply(){}" }))
  assert.equal(reader.result.status, 'failed')
  assert.match(reader.result.diagnostic, /taskBoard/)
  const outside = await activate(host, 'outside', plugin(t, "export function apply(ctx){if(ctx.get('taskBoard')!==undefined)throw new Error('visible')}\n"))
  assert.equal(outside.result.status, 'ok', outside.result.diagnostic)
  for (const service of ['approval', 'tools', 'credentials']) {
    const { result } = await activate(host, `owns-${service}`, composition(t, { 'row.mjs': `export function apply(ctx){ctx.provide(${JSON.stringify(service)},{})}` }))
    assert.equal(result.status, 'failed', service)
    assert.match(result.diagnostic, new RegExp(`may not provide core service \`${service}\``))
  }
})

const command = (name) => `export const inject=['commands'];export function apply(ctx){ctx.commands.register({name:'${name}',description:'d',handler(){return {kind:'success',text:'${name}'}}})}`

test('a row that cannot run is named with its reason, and the rest of the plugin works', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const { ref, result } = await activate(host, 'in-part', composition(t, {
    'row-works.mjs': command('works'),
    'row-lacks.mjs': "export const inject=['sessionQuery'];export function apply(){}",
    'row-throws.mjs': "export function apply(){throw new Error('no office here')}",
    'row-peer.mjs': "import '@deepseek-ai/dsh-session-query';export function apply(){}",
    'row-provider.mjs': "export const inject=['sandbox'];export function apply(ctx){ctx.provide('board',{})}",
    'row-dependent.mjs': "export const inject=['board'];export function apply(){}",
  }, { absent: ['@deepseek-ai/dsh-text-to-speech'] }, [{ id: 'speech', name: '@deepseek-ai/dsh-text-to-speech' }, { id: 'off', name: '@deepseek-ai/dsh-text-to-speech', disabled: true }]))
  assert.equal(result.status, 'ok', result.diagnostic)
  assert.deepEqual(result.commands, ['works'])
  const reasons = Object.fromEntries(result.inactive.map(({ part, reason }) => [part, reason]))
  assert.deepEqual(Object.keys(reasons).sort(), ['row-dependent', 'row-lacks', 'row-peer', 'row-provider', 'row-throws', 'speech'])
  assert.match(reasons['row-lacks'], /requires `sessionQuery`, not provided/)
  assert.match(reasons['row-throws'], /no office here/)
  assert.match(reasons['row-peer'], /requires `@deepseek-ai\/dsh-session-query`/)
  assert.match(reasons['row-dependent'], /requires `board`/)
  assert.match(reasons.speech, /not part of this plugin/)
  assert.deepEqual(await host.call('ext/deactivate', { owner: ref }), { disposed: true, leaked: [] })
})

test('a row that stops leaves nothing registered, and a plugin with no running row fails', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const half = await activate(host, 'half', composition(t, {
    'row-a.mjs': command('kept'),
    'row-b.mjs': "export const inject=['commands'];export function apply(ctx){ctx.commands.register({name:'dropped',description:'d',handler(){return {kind:'success',text:'x'}}});throw new Error('late failure')}",
  }))
  assert.equal(half.result.status, 'ok', half.result.diagnostic)
  assert.deepEqual(half.result.commands, ['kept'])
  assert.deepEqual(half.result.inactive.map(({ part }) => part), ['row-b'])
  const none = await activate(host, 'none', composition(t, {
    'row-a.mjs': "export function apply(){throw new Error('first reason')}",
    'row-b.mjs': "export function apply(){throw new Error('second reason')}",
  }))
  assert.equal(none.result.status, 'failed')
  assert.match(none.result.diagnostic, /first reason/)
})

test('a plugin reads the DSH version it was matched against', async (t) => {
  const host = await startHost()
  t.after(() => host.stop())
  const reads = (version) => ({ 'row.mjs': `import {getDshRuntimeVersion} from '@deepseek-ai/dsh-app-boot';export function apply(){if(getDshRuntimeVersion()!==${JSON.stringify(version)})throw new Error(getDshRuntimeVersion())}` })
  const earlier = await activate(host, 'earlier-version', composition(t, reads('0.2.2-rc.5'), { dsh_version: '0.2.2-rc.5' }))
  assert.equal(earlier.result.status, 'ok', earlier.result.diagnostic)
  const unnamed = await activate(host, 'no-version', composition(t, reads(compatibility.target_dsh_version)))
  assert.equal(unnamed.result.status, 'ok', unnamed.result.diagnostic)
})

test('every slot of the pinned DSH release has a decision, and one more would stop the update', () => {
  const table = JSON.parse(readFileSync(SLOTS, 'utf8'))
  assert.deepEqual(currentTable(), table)
  assert.equal(table.upstream.version, compatibility.target_dsh_version)
  for (const [key, { decision, seat }] of Object.entries(table.slots)) {
    if (decision === 'planned') assert.ok(!Object.hasOwn(table.seats, seat) || typeof table.seats[seat].place === 'string', key)
  }
  for (const [seat, { slot, cardinality, hooks }] of Object.entries(table.seats)) {
    assert.equal(table.slots[slot].seat, seat)
    assert.ok(cardinality && hooks.length > 0, seat)
  }
  const catalog = readCatalog("export const CLIENT_SLOT_API: readonly X[] = [{ key: 'main', kind: 'keyed' }, { key: 'brand.new', kind: 'list' }]")
  assert.throws(() => updateTable(table, '9.9.9', catalog), /9\.9\.9 publishes slots with no decision in dsh-slots\.json: brand\.new/)
  assert.throws(() => readCatalog('export const CLIENT_SLOT_API = [run()]'), /not plain data/)
})
