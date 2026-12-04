import test from 'node:test'
import assert from 'node:assert/strict'
import { transformStockSnapshot } from '../dist/stock-adapters.mjs'
import { createHarnessModule } from '../dist/builtin/harness.mjs'

const project = (operation, input) => ({ kind: 'stock_adapter', operation, input })
const metadata = value => transformStockSnapshot(value).result.metadata
const owner = { plugin_id: 'host:harness', generation: 4, owner_token: 'opaque-fixture-owner' }
const params = extra => ({ owner, execution_id: 'captured-one', ticket: 'opaque-fixture-ticket', deadline_ms: 1000, ...extra })

const parser = value => ({ ok: true, value })
const error = message => ({ ok: false, error: message })
const data = extra => project('validate_data', { format: 'auto', source: 'inline', extension: null, json: error('JSON diagnostic'), toml: error('TOML diagnostic'), ...extra })
test('data auto selects JSON then TOML, while a file extension pins its parser', () => {
  assert.deepEqual(metadata(data({ json: parser({ kind: 'array', entries: 3 }), toml: parser({ kind: 'table', keys: ['a'] }) })), { valid: true, format: 'json', source: 'inline', summary: { top_level: 'array', entries: 3 } })
  assert.equal(metadata(data({ toml: parser({ kind: 'table', keys: ['a'] }) })).format, 'toml')
  const pinned = transformStockSnapshot(data({ extension: 'json', toml: parser({ kind: 'table', keys: [] }) })).result
  assert.equal(pinned.success, false); assert.equal(pinned.content, 'Invalid JSON: JSON diagnostic')
})
test('data previews preserve Core captured ordering, ten-key cap and primitive types', () => {
  const keys = ['😀', '\ue000', 'z', 'a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', '__proto__']
  for (const captured of [keys, keys.slice().sort((a, b) => Buffer.compare(Buffer.from(a), Buffer.from(b)))]) {
    const summary = metadata(data({ json: parser({ kind: 'object', keys: captured }) })).summary
    assert.deepEqual(summary.keys_preview, captured.slice(0, 10))
    assert.equal(summary.entries, 12)
  }
  for (const kind of ['string', 'number', 'boolean', 'null']) assert.equal(metadata(data({ json: parser({ kind }) })).summary.top_level, kind)
  for (const kind of ['string', 'integer', 'float', 'boolean', 'datetime']) assert.equal(metadata(data({ format: 'toml', toml: parser({ kind }) })).summary.top_level, kind)
})
test('parser diagnostics remain exact captured bytes and auto errors are unchanged', () => {
  const result = transformStockSnapshot(data({ json: error('line 1:\n  bad 😀'), toml: error('toml\nspan') })).result
  assert.equal(result.content, 'Validation failed in auto mode: content is neither valid JSON nor TOML.')
  assert.deepEqual(result.metadata, { valid: false, format: 'auto', source: 'inline', json_error: 'line 1:\n  bad 😀', toml_error: 'toml\nspan' })
})
test('malformed, unknown and oversized snapshots refuse instead of producing results', () => {
  for (const value of [null, {}, project('fetch', {}), project('finance_quote', {}), data({ json: parser({ kind: 'object', keys: ['a', 'a'] }) }), data({ json: parser({ kind: 'array', entries: -1 }) }), data({ source: 'x'.repeat(1024 * 1024) })]) assert.throws(() => transformStockSnapshot(value))
})

test('actual pinned harness transforms one captured reply and sends only an opaque ticket', async () => {
  const calls = []
  const runner = createHarnessModule({ async request(method, input) { calls.push([method, input]); return data({ json: parser({ kind: 'array', entries: 3 }) }) } }, owner)
  const result = await runner.run(params(), new AbortController().signal)
  assert.equal(result.result.metadata.valid, true)
  assert.deepEqual(calls, [['exec/redeem', { owner, execution_id: 'captured-one', ticket: 'opaque-fixture-ticket' }]])
  await runner.dispose()
})
test('wrong owner cannot redeem a stock operation and malformed reply has no fallback', async () => {
  let calls = 0
  const runner = createHarnessModule({ async request() { calls++; return project('unknown', {}) } }, owner)
  await assert.rejects(runner.run(params({ owner: { ...owner, plugin_id: 'native' } }), new AbortController().signal), /stale/)
  assert.equal(calls, 0)
  await assert.rejects(runner.run(params(), new AbortController().signal), /unadmitted/)
  assert.equal(calls, 1); await runner.dispose()
})
test('stock cancellation and owner disposal settle before a late captured reply', async () => {
  let finish
  const controller = new AbortController()
  const runner = createHarnessModule({ request() { return new Promise(resolve => { finish = resolve }) } }, owner)
  const pending = runner.run(params(), controller.signal)
  controller.abort()
  await assert.rejects(pending, /cancelled/)
  finish(data({})); await runner.dispose()
  await assert.rejects(runner.run(params(), new AbortController().signal), /stale/)
})
