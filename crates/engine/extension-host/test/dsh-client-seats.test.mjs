import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { appAliases, SLOTS, updateTable } from '../scripts/gen-dsh-slots.mjs'
import { registrations } from '../scripts/scan-dsh-clients.mjs'

test('published clients are parsed as data and an inject request does not count as a registration', () => {
  const facts = registrations([
    'throw new Error("do not run");',
    'ctx.slots.inject("shell.overlay", () => {});',
    'ctx.slots.register({name:"conversation.composer", order:1}, Component);',
    'ctx.slots.register({name:"conversation.composer"}, Other);',
    "x['slots']['register']({['name']: `sidebar.section`}, Other);",
    'ctx.slots.register({name:"stale", ...opts}, Component);',
    'ctx.slots.register({name: x}, Component);',
    'other.register({name:"not-a-slot"}, Other);',
    'require("./helper.js");',
  ].join('\n'))
  assert.deepEqual(facts, { registered: ['conversation.composer', 'sidebar.section'], injected: ['shell.overlay'], dynamic: 2, relative: ['./helper.js'] })
})

test('a duplicate, computed or unrecognized App alias is refused', () => {
  const aliases = (value) => appAliases(`export const DSH_SLOT_KEYS: object = Object.freeze({ "seat": Object.freeze([${value}]) })`)
  assert.deepEqual([...aliases('"slot"')], [['slot', 'seat']])
  assert.throws(() => aliases('"slot","slot"'), /more than once/)
  assert.throws(() => aliases('lookup()'), /not plain data/)
  assert.throws(() => updateTable({ slots: { main: { seat: 'new', decision: 'seat' } } }, '1', []), /no renderer/)
  assert.throws(() => updateTable({ slots: {} }, '1', [{ key: 'x' }, { key: 'x' }]), /duplicate/)
})

test('every literal registration has a decision, including aliases outside the current upstream catalog', () => {
  const report = JSON.parse(readFileSync(new URL('../../../../scripts/dsh-plugin-acceptance/dsh-client-seats.json', import.meta.url)))
  const table = JSON.parse(readFileSync(SLOTS, 'utf8'))
  assert.equal(report.upstream.version, table.upstream.version)
  assert.deepEqual(report.usage.map((u) => u.slot).sort(), [...new Set(report.clients.flatMap((c) => c.registered))].sort())
  for (const usage of report.usage) {
    const entry = table.slots[usage.slot]
    assert.equal(usage.decision, entry.decision)
    assert.equal(usage.upstream_entries, entry.upstreamEntries ?? null)
    assert.deepEqual(usage.renderer_surfaces, entry.decision === 'seat' ? table.renderers[entry.seat].surfaces : [])
    assert.deepEqual(usage.bundles, [...new Set(report.clients.filter((c) => c.registered.includes(usage.slot)).map((c) => c.bundle))].sort())
    assert.equal(usage.count, usage.bundles.length)
  }
})
