import { Service } from '@deepseek-ai/cordis'
import { relative, resolve, isAbsolute, sep } from 'node:path'
import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'
import type { AdapterHost, DshAdapter } from './adapters.ts'
import { argv, path } from './workspace.ts'

function refuse(message: string): never {
  throw new RpcError(ErrorCode.Refused, message)
}

function directory(host: AdapterHost, ctx: unknown, session: unknown): string {
  const invocation = host.liveInvocation(ctx)
  const cwd = (invocation?.session as { header?: { cwd?: string } } | undefined)?.header?.cwd
  if (!cwd || invocation?.session !== session) {
    throw new RpcError(ErrorCode.NotAvailable, 'workingDirectory requires the current tool session')
  }
  return cwd
}

const workingDirectory: DshAdapter = {
  service: 'workingDirectory',
  define(host) {
    class WorkingDirectoryService extends Service {
      constructor(ctx: any) { super(ctx, 'workingDirectory') }

      get(session: unknown) {
        return directory(host, this.ctx, session)
      }

      async ensure(agent: unknown, signal?: AbortSignal) {
        signal?.throwIfAborted()
        const invocation = host.liveInvocation(this.ctx)
        if (!agent || agent !== invocation?.agent) refuse('workingDirectory.ensure requires the current agent')
        return this.get(invocation.session)
      }

      host(session: unknown) {
        this.get(session)
        return undefined
      }

      async set(): Promise<never> { refuse('change the workspace in Codewhale') }
      async setHost(): Promise<never> { refuse('change the execution host in Codewhale') }
    }
    Object.freeze(WorkingDirectoryService.prototype)
    return WorkingDirectoryService
  },
}

const sandboxPolicy: DshAdapter = {
  service: 'sandboxPolicy',
  define() {
    class SandboxPolicyService extends Service {
      constructor(ctx: any) { super(ctx, 'sandboxPolicy') }

      resolve() { return Object.freeze({ mode: 'read-only' as const }) }
    }
    Object.freeze(SandboxPolicyService.prototype)
    return SandboxPolicyService
  },
}

const fs: DshAdapter = {
  service: 'fs',
  define(host) {
    const targets = new WeakMap<object, { ticket: string, name: string }>()
    class FsService extends Service {
      constructor(ctx: any) { super(ctx, 'fs') }

      async resolve(file: unknown, options?: { cwd?: string, signal?: AbortSignal }) {
        options?.signal?.throwIfAborted()
        const { invocation, ticket } = host.brokerTicket(this.ctx, 'fs')
        const root = directory(host, this.ctx, invocation.session)
        const cwd = options?.cwd === undefined ? root : path(options.cwd)
        const name = relative(root, resolve(root, cwd, path(file)))
        if (!name || name === '..' || name.startsWith('..' + sep) || isAbsolute(name)) refuse('fs requires a workspace file')
        const target = Object.freeze({ targetKey: name, displayPath: name })
        targets.set(target, { ticket, name })
        return target
      }

      async readText(target: object, signal?: AbortSignal) {
        signal?.throwIfAborted()
        const bound = targets.get(target)
        if (!bound || bound.ticket !== host.brokerTicket(this.ctx, 'fs').ticket) refuse('fs target is not from this invocation')
        const result = await host.broker(this.ctx, 'fs', 'read', { path: bound.name }, signal) as
          { ok: boolean, output: string, truncated: boolean }
        if (!result.ok || result.truncated || !/^content_hash="sha256:[a-f0-9]{64}"\n/.test(result.output)) {
          refuse('fs.readText requires a complete small text file that Codewhale can read')
        }
        return result.output.slice(result.output.indexOf('\n') + 1)
      }

      async writeText(): Promise<never> { refuse('the fs grant is read-only') }
      async writeBytes(): Promise<never> { refuse('the fs grant is read-only') }
      async watch(): Promise<never> { refuse('the fs grant does not permit watching files') }
    }
    Object.freeze(FsService.prototype)
    return FsService
  },
}

type Output = { maxBytes: number }
type Spawn = {
  argv: unknown
  cwd: string
  stdio: { stdin: string, stdout: Output, stderr: Output, control?: unknown }
  signal?: AbortSignal
  env?: unknown
}

function collection(output: Output) {
  const limit = output?.maxBytes
  if (!Number.isInteger(limit) || limit < 1 || limit > 1024 * 1024 || 'spill' in output) {
    refuse('subprocess output must be collected in memory, at most 1 MiB per stream')
  }
  let bytes = Buffer.alloc(0)
  let truncated = false
  return {
    put(text: string) {
      const value = Buffer.from(text, 'utf8')
      bytes = value.subarray(0, limit)
      truncated = value.length > limit
    },
    reader: Object.freeze({
      readFrom(offset: number) {
        if (!Number.isSafeInteger(offset) || offset < 0 || offset > bytes.length) {
          throw new RpcError(ErrorCode.InvalidParams, 'invalid subprocess output offset')
        }
        return { text: bytes.subarray(offset).toString('utf8'), nextOffset: bytes.length, lossy: truncated }
      },
    }),
  }
}

const subprocess: DshAdapter = {
  service: 'subprocess',
  define(host) {
    class SubprocessService extends Service {
      constructor(ctx: any) { super(ctx, 'subprocess') }

      spawn(spec: Spawn) {
        host.brokerTicket(this.ctx, 'subprocess')
        const command = argv(spec?.argv)
        if (command[0] !== 'git' || spec.env !== undefined || spec.stdio?.stdin !== 'ignore' || spec.stdio.control !== undefined) {
          refuse('subprocess supports only read-only Git queries without input, environment overrides or control channels')
        }
        const stdout = collection(spec.stdio.stdout)
        const stderr = collection(spec.stdio.stderr)
        const controller = new AbortController()
        const signal = spec.signal ? AbortSignal.any([spec.signal, controller.signal]) : controller.signal
        signal.throwIfAborted()
        const done = host.broker(this.ctx, 'subprocess', 'exec', { argv: command, cwd: path(spec.cwd) }, signal)
          .then((value) => {
            const result = value as { stdout: string, stderr: string, exit_code: number | null }
            stdout.put(result.stdout)
            stderr.put(result.stderr)
            return Object.freeze({ exitCode: result.exit_code, signal: null })
          })
        const waitForExit = async (cancel?: AbortSignal) => {
          if (!cancel) return done.then(() => true)
          if (cancel.aborted) return false
          let stop = () => {}
          const aborted = new Promise<boolean>((resolve) => {
            stop = () => resolve(false)
            cancel.addEventListener('abort', stop, { once: true })
          })
          return Promise.race([done.then(() => true), aborted]).finally(() => cancel.removeEventListener('abort', stop))
        }
        return Object.freeze({
          stdin: undefined, stdout: undefined, stderr: undefined, control: undefined, done, waitForExit,
          collected: Object.freeze({ stdout: stdout.reader, stderr: stderr.reader }),
          terminate: () => controller.abort(),
        })
      }

      async spawnTerminal(): Promise<never> { refuse('interactive terminals require the separate terminal grant') }
    }
    Object.freeze(SubprocessService.prototype)
    return SubprocessService
  },
}

export const EXECUTION_ADAPTERS: readonly DshAdapter[] = [workingDirectory, sandboxPolicy, fs, subprocess]
