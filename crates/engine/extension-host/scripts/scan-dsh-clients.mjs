import { parse } from 'acorn'
import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'

function stringValue(node) {
  if (node?.type === 'Literal' && typeof node.value === 'string') return node.value
  if (node?.type === 'TemplateLiteral' && node.expressions.length === 0) return node.quasis[0].value.cooked
}

function key(node) {
  const property = node?.property ?? node?.key
  return !node?.computed && property?.type === 'Identifier' ? property.name : stringValue(property)
}

function nameOf(options) {
  if (options?.type !== 'ObjectExpression') return
  for (let i = options.properties.length - 1; i >= 0; i--) {
    const prop = options.properties[i]
    if (prop.type === 'SpreadElement' || key(prop) === undefined) return
    if (key(prop) === 'name') return stringValue(prop.value)
  }
}

export function registrations(source) {
  const program = parse(source, { ecmaVersion: 'latest', sourceType: 'module', allowReturnOutsideFunction: true })
  const registered = new Set(), injected = new Set(), relative = new Set()
  let dynamic = 0
  const todo = [program]
  while (todo.length) {
    const node = todo.pop()
    for (const child of Object.values(node)) {
      if (Array.isArray(child)) {
        for (const item of child) if (item?.type) todo.push(item)
      } else if (child?.type) todo.push(child)
    }
    const imported = stringValue(node.source ?? (node.callee?.name === 'require' ? node.arguments?.[0] : undefined))
    if (imported?.startsWith('.')) relative.add(imported)
    if (node.type !== 'CallExpression') continue
    const receiver = node.callee.object
    if (key(receiver) !== 'slots' && !(receiver?.type === 'Identifier' && receiver.name === 'slots')) continue
    const method = key(node.callee)
    if (method !== 'register' && method !== 'inject') continue
    const slot = method === 'register' ? nameOf(node.arguments[0]) : stringValue(node.arguments[0])
    if (slot && /^[a-zA-Z][a-zA-Z0-9._-]{0,159}$/.test(slot)) (method === 'register' ? registered : injected).add(slot)
    else dynamic++
  }
  return { registered: [...registered].sort(), injected: [...injected].sort(), dynamic, relative: [...relative].sort() }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  for await (const line of createInterface({ input: process.stdin })) {
    const { owner, source } = JSON.parse(line)
    try {
      console.log(JSON.stringify({ owner, ...registrations(source) }))
    } catch (error) {
      throw new Error(`Cannot inspect ${owner}: ${error.message}`)
    }
  }
}
