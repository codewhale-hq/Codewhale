import { createRequire } from 'node:module'
import { readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import vm from 'node:vm'

const [scriptPath, frameDir, seat, dshSlot] = process.argv.slice(2)
const here = dirname(fileURLToPath(import.meta.url))
const contract = JSON.parse(readFileSync(join(here, 'client_frame.json'), 'utf8'))
const frameRequire = createRequire(join(frameDir, 'index.js'))
const React = frameRequire('react')
const { renderToStaticMarkup } = frameRequire('react-dom/server')

const report = { rendered: false, markup: 0, registered: 0, services_missing: [], modules_missing: [], problems: [] }
const note = (list, value) => { if (!report[list].includes(value)) report[list].push(value) }
const text = (error) => String(error?.message ?? error).replace(/\s+/g, ' ').slice(0, 240)
const disposer = () => undefined

function store(initial) {
  let value = initial
  const listeners = new Set()
  const api = {
    getSnapshot: () => value,
    get: () => value,
    set(next) { value = typeof next === 'function' ? next(value) : next; for (const listener of listeners) listener() },
    subscribe(listener) { listeners.add(listener); return () => listeners.delete(listener) },
  }
  return api
}

function element(tag = 'div') {
  const children = []
  const target = {
    tagName: String(tag).toUpperCase(), nodeType: 1, style: { setProperty: disposer, removeProperty: disposer }, dataset: {}, children, childNodes: children,
    classList: { add: disposer, remove: disposer, toggle: disposer, contains: () => false },
    append: (...nodes) => { children.push(...nodes) }, appendChild: (node) => { children.push(node); return node },
    insertBefore: (node) => node, removeChild: (node) => node, remove: disposer, setAttribute: disposer, getAttribute: () => null, removeAttribute: disposer,
    addEventListener: disposer, removeEventListener: disposer, querySelector: () => null, querySelectorAll: () => [], contains: () => false,
    getBoundingClientRect: () => ({ x: 0, y: 0, top: 0, left: 0, width: 0, height: 0, right: 0, bottom: 0 }), focus: disposer, cloneNode: () => element(tag),
    getContext: () => null,
  }
  return target
}

const documentStub = {
  ...element('html'), documentElement: element('html'), head: element('head'), body: element('body'), activeElement: null, readyState: 'complete', visibilityState: 'visible',
  createElement: element, createElementNS: (_ns, tag) => element(tag), createTextNode: (value) => ({ nodeType: 3, textContent: value }), createDocumentFragment: () => element('fragment'),
  getElementById: () => null, getElementsByTagName: () => [],
}

const loader = { outer: null, inner: null, running: false }
class Observer { observe() {} unobserve() {} disconnect() {} takeRecords() { return [] } }
const memory = () => { const map = new Map(); return { getItem: (key) => map.get(key) ?? null, setItem: (key, value) => map.set(key, String(value)), removeItem: (key) => map.delete(key), clear: () => map.clear(), key: () => null, get length() { return map.size } } }
const world = {
  console: { log: disposer, info: disposer, warn: disposer, error: disposer, debug: disposer }, setTimeout, clearTimeout, setInterval: () => 0, clearInterval: disposer, queueMicrotask, structuredClone,
  URL, URLSearchParams, TextEncoder, TextDecoder, AbortController, AbortSignal, Event, EventTarget, Headers, Request, Response, Blob, File, FormData, performance, crypto: globalThis.crypto, atob, btoa,
  requestAnimationFrame: () => 0, cancelAnimationFrame: disposer, requestIdleCallback: () => 0, getComputedStyle: () => ({ getPropertyValue: () => '' }),
  matchMedia: () => ({ matches: false, addEventListener: disposer, removeEventListener: disposer, addListener: disposer, removeListener: disposer }),
  ResizeObserver: Observer, MutationObserver: Observer, IntersectionObserver: Observer, localStorage: memory(), sessionStorage: memory(),
  navigator: { userAgent: 'codewhale-survey', language: 'en', languages: ['en'], platform: '', clipboard: {} }, location: new URL('http://127.0.0.1/plugin-host.html'), history: { pushState: disposer, replaceState: disposer },
  document: documentStub, addEventListener: disposer, removeEventListener: disposer, dispatchEvent: () => true, innerWidth: 1280, innerHeight: 800, devicePixelRatio: 1,
  fetch: () => Promise.reject(new TypeError('the plugin may only fetch its own routes')),
  Element: class Element {}, HTMLElement: class HTMLElement {}, Node: class Node {}, SVGElement: class SVGElement {}, CSSStyleSheet: class CSSStyleSheet { replaceSync() {} }, WebSocket: class WebSocket {}, Image: class Image {},
  __ModuleLoader__: { load(registration) { if (!loader.outer) loader.outer = registration; else if (loader.running) loader.inner = registration } },
}
world.window = world
world.self = world
world.globalThis = world
world.parent = world
world.top = world
vm.createContext(world)

function closed(name, face) {
  return new Proxy(face, {
    get(target, property) {
      if (typeof property === 'symbol' || property in target || property === 'then') return target[property]
      note('services_missing', `${name}.${property}`)
      throw new Error(`ctx.${name}.${property} is not available in this plugin host`)
    },
  })
}

function face(name, methods) {
  const built = {}
  for (const [method, kind] of Object.entries(methods)) {
    built[method] = kind === 'store' ? store({}) : () => {
      if (kind === 'dispose') return disposer
      if (kind === 'empty') return []
      if (kind === 'unavailable') { note('services_missing', `${name}.${method}`); throw new Error(`ctx.${name}.${method} is not available in this plugin host`) }
      if (kind === 'reject') return Promise.reject(new Error(`ctx.${name}.${method} is not available in this plugin host`))
      return undefined
    }
  }
  return closed(name, built)
}

const registrations = []
const slots = {
  register(entry, component) { registrations.push({ entry, component }); return disposer },
  inject(key, callback) { if (key === dshSlot || key === seat) { const dispose = callback(); return typeof dispose === 'function' ? dispose : disposer } return disposer },
  entriesOfSlot: () => [], subscribe: () => disposer, getVersion: () => 0,
}
const locale = Object.assign((key) => String(key), { bind: (namespace) => (key) => `${namespace}.${key}`, register: () => disposer, resolveText: (value) => (typeof value === 'string' ? value : value?.en ?? ''), get: () => 'en' })
const base = {
  slots, locale, effect(callback) { const dispose = callback(); return typeof dispose === 'function' ? dispose : disposer }, on: () => disposer, emit: disposer,
  get: (name) => (Object.hasOwn(base, name) ? base[name] : undefined), provide: () => disposer,
  inject(names, callback) {
    const wanted = Array.isArray(names) ? names : [names]
    const absent = wanted.filter((name) => base.get(name) === undefined)
    absent.forEach((name) => note('services_missing', name))
    if (absent.length > 0) return disposer
    const dispose = callback(ctx)
    return typeof dispose === 'function' ? dispose : disposer
  },
}
for (const [name, methods] of Object.entries(contract.services)) base[name] ??= face(name, methods)
const ctx = new Proxy(base, {
  get(target, property) {
    if (typeof property === 'symbol' || property in target) return target[property]
    note('services_missing', String(property))
    throw new Error(`ctx.${String(property)} is not available in this plugin host`)
  },
})

const useStore = (source, selector) => { const value = source?.getSnapshot?.(); return selector ? selector(value) : value }
const box = (tag) => React.forwardRef((props, ref) => { const { children, ...rest } = props; void rest; return React.createElement(tag, { ref }, typeof children === 'function' ? null : children) })
const primitives = new Proxy({ __esModule: true }, { get(target, property) { if (typeof property === 'symbol' || property in target) return target[property]; if (/^[A-Z]/.test(property)) return (target[property] = box('span')); if (/^use[A-Z]/.test(property)) return () => undefined; return undefined } })
const anyModule = (extra) => new Proxy({ __esModule: true, ...extra }, { get(target, property) { return typeof property === 'symbol' || property in target ? target[property] : undefined } })
const provided = {
  react: React, 'react-dom': frameRequire('react-dom'), 'react-dom/client': { createRoot: () => ({ render: disposer, unmount: disposer }), hydrateRoot: () => ({ unmount: disposer }) }, 'react/jsx-runtime': frameRequire('react/jsx-runtime'),
  '@deepseek-ai/dsh-client-store': { __esModule: true, createStore: store, atom: store, useStore, useStoreValue: useStore },
  '@deepseek-ai/dsh-client-ui-primitives': primitives,
}
function hostRequire(id) {
  if (!contract.modules.includes(id)) { note('modules_missing', id); throw new Error(`the plugin requested the unavailable module ${id}`) }
  return provided[id] ?? (provided[id] = anyModule({}))
}
hostRequire.async = async (id) => hostRequire(id)

function finish() {
  process.stdout.write(JSON.stringify(report))
  process.exit(0)
}
process.on('uncaughtException', (error) => note('problems', text(error)))
process.on('unhandledRejection', (error) => note('problems', text(error)))
setTimeout(() => { note('problems', 'the client half did not settle in 10 s'); finish() }, 10_000).unref()

try {
  vm.runInContext(readFileSync(scriptPath, 'utf8'), world, { filename: 'plugin-client.js', timeout: 10_000 })
  if (!loader.outer) throw new Error('the plugin entry did not register a module')
  loader.running = true
  let exported = loader.outer.factory(hostRequire)
  loader.running = false
  if (loader.inner) exported = loader.inner.factory(hostRequire)
  const plugin = typeof exported?.apply === 'function' ? exported : exported?.default
  const apply = typeof plugin === 'function' ? plugin : plugin?.apply
  if (typeof apply !== 'function') throw new Error('the plugin entry has no apply function')
  await apply.call(plugin, ctx, {})
  report.registered = registrations.length
  if (registrations.length === 0) note('problems', `registered nothing for ${dshSlot}`)
  for (const { entry, component } of registrations) {
    try {
      const markup = renderToStaticMarkup(React.createElement(component, { ...(typeof entry?.inject === 'function' ? entry.inject() : {}), sessionId: 'survey', t: locale }))
      report.rendered = true
      report.markup += markup.length
    } catch (error) {
      note('problems', `did not draw: ${text(error)}`)
    }
  }
} catch (error) {
  note('problems', text(error))
}
finish()
