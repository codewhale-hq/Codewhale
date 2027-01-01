import { Context, type Fiber } from '@deepseek-ai/cordis'
import { FiberState } from './fiber-state.ts'

type HostFiber = Pick<Fiber, 'state' | 'await' | 'dispose'> & { then?: unknown }

export function rootOf(ctx: any): any {
  return ctx[Context.root]
}

export function mountPlugin(ctx: any, plugin: unknown, config?: unknown): any {
  return ctx.registry.plugin(plugin, config)
}

export function serviceLayer(ctx: any): any {
  return ctx.reflect
}

export function pluginRuntimes(ctx: any): Iterable<{ fibers?: Iterable<any> }> {
  return ctx?.registry?.values?.() ?? []
}

export async function settleFiber(fiber: HostFiber): Promise<void> {
  if (typeof fiber.then === 'function') await (fiber as unknown as PromiseLike<unknown>)
  else await fiber.await()
}

export function isDisposing(fiber: HostFiber): boolean {
  return fiber.state === FiberState.DISPOSED || fiber.state === FiberState.UNLOADING
}
