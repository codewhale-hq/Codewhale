import { parse } from 'acorn'
import { transformSync } from 'esbuild'
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath, pathToFileURL } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const RUNNER = join(root, 'node_modules/@deepseek-ai/dsh-cordis-client-runner')
export const SLOTS = join(root, '../../plugins/assets/dsh-slots.json')
const FACTS = ['kind', 'scope', 'replaceRisk', 'summary']
const MOUNTS = {
  'customize.plugins.detail': ['customize/plugins/PluginsPage.tsx', '<PluginSlotFrame', 'On the plugin page under Customize, Plugins.'],
  'conversation.composer.dock': ['conversation/Composer.tsx', '<PluginSeat slot="conversation.composer.dock"', 'Below the conversation composer.'],
  'conversation.chat.node': ['conversation/Transcript.tsx', '<PluginSeat slot="conversation.chat.node"', 'In the conversation transcript.'],
  'workpane.panel': ['panels/plugin-panels.tsx', 'slot="workpane.panel"', 'In the work pane.'],
  'sidebar.section': ['sidebar/plugin-sections.tsx', '<PluginSeat slot="sidebar.section"', 'In the sidebar.'],
  'command.row': ['command/plugin-widgets.tsx', 'data-plugin-seat="command.row"', 'In the command list.'],
}

function renderers() {
  return Object.fromEntries(Object.entries(MOUNTS).map(([seat, [source, , where]]) =>
    [seat, { source: `apps/desktop/src/renderer/${source}`, surfaces: ['desktop', 'web'], where }]))
}

function frozen(node) {
  if (node?.type === 'CallExpression' && node.callee.object?.name === 'Object' && node.callee.property?.name === 'freeze' && node.arguments.length === 1) return node.arguments[0]
  throw new Error('expected a frozen slot map')
}

export function appAliases(typescript) {
  const program = parse(transformSync(typescript, { loader: 'ts' }).code, { ecmaVersion: 'latest', sourceType: 'module' })
  const bindings = program.body.flatMap((statement) => (statement.declaration ?? statement).declarations ?? [])
  const keys = frozen(bindings.find(({ id }) => id.name === 'DSH_SLOT_KEYS')?.init)
  const aliases = new Map()
  for (const item of keys.properties) {
    const seat = literal(item.key)
    for (const key of literal(frozen(item.value))) {
      if (aliases.has(key)) throw new Error(`App declares ${key} more than once`)
      aliases.set(key, seat)
    }
  }
  return aliases
}

export function checkApp(table, root) {
  const source = (path) => readFileSync(join(root, path), 'utf8')
  const aliases = appAliases(source('packages/ui/src/plugin-slots/contract.ts'))
  const mapped = Object.entries(table.slots).filter(([, v]) => v.decision === 'seat')
  for (const [slot, { seat }] of mapped) {
    if (aliases.get(slot) !== seat) throw new Error(`App does not map ${slot} to ${seat}`)
  }
  if (aliases.size !== mapped.length) throw new Error('App declares additional slot aliases')
  for (const [seat, { source: path }] of Object.entries(table.renderers)) {
    if (!source(path).includes(MOUNTS[seat][1])) throw new Error(`no renderer mount for ${seat} in ${path}`)
  }
  if (!source('apps/web/src/main.ts').includes("import '@renderer/main.tsx'") ||
      !source('apps/web/src/host/web-host.ts').includes('pluginUi: {')) throw new Error('web is missing the shared renderer or the plugin transport')
}

function literal(node) {
  if (node.type === 'Literal') return node.value
  if (node.type === 'TemplateLiteral' && node.expressions.length === 0) return node.quasis[0].value.cooked
  if (node.type === 'ArrayExpression') return node.elements.map(literal)
  if (node.type === 'ObjectExpression') return Object.fromEntries(node.properties.map((property) => [property.key.name ?? property.key.value, literal(property.value)]))
  throw new Error(`the slot catalog holds ${node.type}, not plain data`)
}

/** Read upstream's generated catalog as data; its module is never run. */
export function readCatalog(typescript) {
  const program = parse(transformSync(typescript, { loader: 'ts' }).code, { ecmaVersion: 'latest', sourceType: 'module' })
  for (const statement of program.body) {
    const declaration = statement.declaration ?? statement
    for (const { id, init } of declaration.type === 'VariableDeclaration' ? declaration.declarations : []) {
      if (id.name === 'CLIENT_SLOT_API') return literal(init)
    }
  }
  throw new Error('the slot catalog has no CLIENT_SLOT_API')
}

/** Refresh upstream's facts and keep our decisions. A slot without one stops the update. */
export function updateTable(table, version, catalog) {
  const upstream = new Map(catalog.map((slot) => [slot.key, slot]))
  if (upstream.size !== catalog.length) throw new Error('duplicate key in upstream slot catalog')
  const undecided = [...upstream.keys()].filter((key) => !Object.hasOwn(table.slots, key))
  if (undecided.length > 0) throw new Error(`DSH ${version} publishes slots with no decision in dsh-slots.json: ${undecided.join(', ')}`)
  const slots = Object.entries(table.slots).map(([key, { decision, seat, reason, external }]) => {
    const facts = upstream.get(key)
    if (!['seat', 'planned', 'none'].includes(decision)) throw new Error(`slot ${key} has no valid decision`)
    if (decision !== 'none' && !seat) throw new Error(`slot ${key} names no seat`)
    if (decision === 'seat' && !Object.hasOwn(MOUNTS, seat)) throw new Error(`slot ${key} has no renderer for ${seat}`)
    if (decision !== 'seat' && !reason) throw new Error(`slot ${key} gives no reason`)
    return [key, {
      decision,
      ...(seat ? { seat } : {}),
      ...(reason ? { reason } : {}),
      ...(facts
        ? { ...Object.fromEntries(FACTS.map((field) => [field, facts[field]])), upstreamEntries: facts.occupants.length }
        : external ? { external: true } : { earlier: true }),
    }]
  })
  return { upstream: { package: '@deepseek-ai/dsh-cordis-client-runner', version, slots: upstream.size }, renderers: renderers(), seats: table.seats, slots: Object.fromEntries(slots) }
}

export function currentTable(path = SLOTS) {
  const { version } = JSON.parse(readFileSync(join(RUNNER, 'package.json'), 'utf8'))
  return updateTable(JSON.parse(readFileSync(path, 'utf8')), version, readCatalog(readFileSync(join(RUNNER, 'src/client/slot-catalog.ts'), 'utf8')))
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const table = currentTable()
  const app = process.argv.indexOf('--app')
  if (app > 0) checkApp(table, process.argv[app + 1])
  const json = `${JSON.stringify(table, null, 2)}\n`
  if (process.argv.includes('--check')) {
    if (readFileSync(SLOTS, 'utf8') !== json) throw new Error('the DSH seat catalog needs regeneration')
  } else {
    writeFileSync(SLOTS, json)
    console.log(`wrote ${SLOTS}`)
  }
}
