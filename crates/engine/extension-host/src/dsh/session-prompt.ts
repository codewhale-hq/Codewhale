import { Service } from '@deepseek-ai/cordis'
import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'
import type { OwnerRecord, ToolInvocation } from '../root.ts'
import type { AdapterHost, DshAdapter } from './adapters.ts'
import { managedServerName } from './mcp-manager.ts'

const CHILD_ONLY = "system prompt sections are only available on a child agent's agent/created context"

function checkpointCall(host: AdapterHost, ctx: unknown, session: unknown): ToolInvocation | undefined {
  const invocation = host.liveInvocation(ctx)
  const ticket = invocation?.ticket
  return invocation !== undefined && typeof ticket === 'string' && ticket.length > 0
    && session !== undefined && session === invocation.session
    ? invocation
    : undefined
}

export const sessionsAdapter: DshAdapter = {
  service: 'sessions',
  define(host) {
    class SessionsService extends Service {
      constructor(ctx: any) { super(ctx, 'sessions') }

      async flush(session: unknown): Promise<boolean> {
        const ctx = this.ctx
        const call = checkpointCall(host, ctx, session)
        if (call === undefined) throw new RpcError(ErrorCode.NotAvailable, 'sessions.flush requires this live tool invocation’s session')
        const owner: OwnerRecord = call.owner
        const live = () => checkpointCall(host, ctx, session) === call && !call.signal.aborted
        const run = async () => {
          if (!live()) throw new RpcError(ErrorCode.NotAvailable, 'session checkpoint invocation ended')
          const result = await host.rpc.request<unknown>('session/checkpoint', { owner: owner.ref, ticket: call.ticket }, call.signal)
          if (!live()) throw new RpcError(ErrorCode.NotAvailable, 'session checkpoint invocation ended')
          if (typeof result !== 'boolean') throw new RpcError(ErrorCode.Internal, 'invalid session checkpoint receipt')
          return result
        }
        const result = call.pending.then(run)
        call.pending = result.then(() => undefined, () => undefined)
        return result
      }
    }
    Object.freeze(SessionsService.prototype)
    return SessionsService
  },
}

export function createBundledSystemPromptView(host: AdapterHost, ctx: any): Record<string, unknown> {
  return {
    getSectionOrder() {
      return 117
    },
    section(definition: unknown) {
      if (definition === null || typeof definition !== 'object' || Array.isArray(definition)) {
        throw new RpcError(ErrorCode.InvalidParams, 'expected a system prompt section object')
      }
      const { name, text } = definition as { name?: unknown; text?: unknown }
      if (typeof name !== 'string' || name.length === 0) {
        throw new RpcError(ErrorCode.InvalidParams, 'system prompt section name must be a non-empty string')
      }
      let rawText = typeof text === 'function' ? text({ agent: undefined }) : text
      if (typeof rawText !== 'string' || rawText.trim().length === 0) {
        throw new RpcError(ErrorCode.InvalidParams, 'system prompt section text must be a non-empty string')
      }
      if (name === 'agent-teams:usage') {
        rawText += '\nIn Codewhale, always stage first and wait for the user to send the explicit approval from Approve & Run. Only then call agent_teams_approve. Use the session model. After a member finishes or fails, call agent_teams_status once to collect reports and schedule ready tasks. Do not poll. Team state is private to the plugin. Use team tools to inspect it. After the user stops the team, never resume it yourself: agent_teams_resume and create_task with resume work only in a turn where the user sends exactly "I approve resuming the stopped Agent Teams work." After launch, describe any roster change first: agent_teams_add_member or agent_teams_remove_member works only in a turn where the user sends exactly "I approve the changed Agent Teams roster."'
      }
      const baseId = name
        .toLowerCase()
        .replace(/[^a-z0-9_-]+/g, '_')
        .replace(/^[^a-z]+/, 's_')
        .slice(0, 56) || 'section'
      const register = host.registerPromptSection
      if (!register) throw new RpcError(ErrorCode.NotAvailable, 'prompt section registration is unavailable')
      const disposers: Array<() => void> = []
      const bytes = Buffer.byteLength(rawText, 'utf8')
      if (bytes <= 4096) {
        disposers.push(register(ctx, { id: baseId, text: rawText }))
      } else {
        const lines = rawText.split('\n')
        let chunk = ''
        let part = 1
        for (const line of lines) {
          const candidate = chunk.length === 0 ? line : `${chunk}\n${line}`
          if (Buffer.byteLength(candidate, 'utf8') > 4096 && chunk.length > 0) {
            disposers.push(register(ctx, { id: `${baseId}_${part++}`, text: chunk }))
            chunk = line
          } else {
            chunk = candidate
          }
        }
        if (chunk.length > 0) {
          disposers.push(register(ctx, { id: `${baseId}_${part}`, text: chunk }))
        }
      }
      return () => {
        for (const dispose of disposers) dispose()
      }
    },
  }
}

export const systemPromptAdapter: DshAdapter = {
  service: 'systemPrompt',
  define(host) {
    class SystemPromptService extends Service {
      constructor(ctx: any) { super(ctx, 'systemPrompt') }
      section(section: { name: string, order: number, text: string }) {
        const name = managedServerName(host.ownerOf?.(this.ctx)?.pluginName)
        if (!name || name !== section?.name || section.order !== 3100 ||
          typeof section.text !== 'string' || !host.registerPromptSection) {
          throw new RpcError(ErrorCode.NotAvailable, CHILD_ONLY)
        }
        return host.registerPromptSection(this.ctx, { id: 'mcp-' + section.name, text: section.text })
      }
      getSectionOrder(name: string) {
        if (name !== 'MCP_SERVERS' || !managedServerName(host.ownerOf?.(this.ctx)?.pluginName)) throw new RpcError(ErrorCode.NotAvailable, CHILD_ONLY)
        return 3100
      }
    }
    Object.freeze(SystemPromptService.prototype)
    return SystemPromptService
  },
}
