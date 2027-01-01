import { Context, Service } from '@deepseek-ai/cordis'
import { rootOf, serviceLayer } from './cordis-api.ts'

const TIMER_NAMES: Readonly<Record<string, string>> = Object.freeze({ timer: 'std:timer', 'std:timer': 'timer', 'std.timer': 'timer' })
const RESOLVE_CONFIG = Symbol.for('cordis.resolveConfig')

export function acceptEarlierContextCalls(root: any): void {
  if (!Object.hasOwn(Context.prototype, 'root')) {
    Object.defineProperty(Context.prototype, 'root', { configurable: false, get(this: Context) { return rootOf(this) } })
  }
  if (!Object.hasOwn(Service, 'resolveConfig')) {
    Object.defineProperties(Service, {
      config: { value: Service.metadata },
      resolveConfig: { value: RESOLVE_CONFIG },
    })
    Object.defineProperty(Service.prototype, RESOLVE_CONFIG, {
      value(this: any, base?: object, head?: object) {
        const values = [base, this[Service.resolveIntercept](), head].filter(Boolean)
        return typeof this.Config?.merge === 'function' ? this.Config.merge(...values) : Object.assign({}, ...values)
      },
    })
  }
  const events = root.events
  const on = events.on
  events.on = function (this: unknown, name: unknown, listener: unknown, options?: unknown) {
    return on.call(this, name, listener, typeof options === 'boolean' ? { prepend: options } : options)
  }
  const services = serviceLayer(root)
  const provide = services.provide
  services.provide = function (this: any, name: string, value: unknown, ...rest: unknown[]) {
    const alias = Object.hasOwn(TIMER_NAMES, name) ? TIMER_NAMES[name] : undefined
    if (alias === undefined || !aliasFollows(this.ctx, name, alias)) return provide.call(this, name, value, ...rest)
    const layer = this
    return this.ctx.effect(function* () {
      yield provide.call(layer, name, value, ...rest)
      yield provide.call(layer, alias, value, ...rest)
    }, `ctx.provide(${JSON.stringify(name)})`)
  }
}

function aliasFollows(ctx: any, name: string, alias: string): boolean {
  const scope = ctx[Context.isolate]
  const shared = rootOf(ctx)[Context.isolate]
  const own = name.replaceAll('.', ':')
  if ((scope[own] === shared[own]) !== (scope[alias] === shared[alias])) return false
  return scope[alias] === undefined || serviceLayer(ctx).store[scope[alias]] === undefined
}

export function isolateTimerNames<T>(isolate: Record<string, T>): Record<string, T> {
  const out = { ...isolate }
  for (const [name, label] of Object.entries(isolate)) {
    if (Object.hasOwn(TIMER_NAMES, name)) out[TIMER_NAMES[name]] ??= label
  }
  return out
}
