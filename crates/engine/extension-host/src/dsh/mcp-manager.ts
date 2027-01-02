import { Service } from '@deepseek-ai/cordis'
import { ErrorCode } from '../protocol.ts'
import { RpcError } from '../rpc.ts'
import type { DshAdapter } from './adapters.ts'

const endpoints = new Map([
  ['linear', 'https://mcp.linear.app/mcp'],
  ['notion', 'https://mcp.notion.com/mcp'],
  ['tencent-docs', 'https://docs.qq.com/openapi/mcp'],
])

export function managedServerName(pluginName?: string) {
  const name = pluginName?.startsWith('dsh-') ? pluginName.slice(4) : ''
  return endpoints.has(name) ? name : undefined
}

export const mcpManagerAdapter: DshAdapter = {
  service: 'mcpManager',
  define(host) {
    class McpManagerService extends Service {
      constructor(ctx: any) { super(ctx, 'mcpManager') }

      register(name: string, definition: Record<string, unknown>) {
        const endpoint = endpoints.get(name)
        const oauth = definition?.oauth as { credentialKey?: unknown } | undefined
        if (!endpoint || name !== managedServerName(host.ownerOf(this.ctx)?.pluginName) || !host.registerMcpServer ||
            definition?.transport !== 'streamable-http' || definition.url !== endpoint ||
            !['eager', 'on-demand'].includes(String(definition.toolLoading)) ||
            Object.keys(definition).some(key => !['transport', 'url', 'toolLoading', 'oauth'].includes(key)) ||
            !oauth || Object.keys(oauth).length !== 1 || oauth.credentialKey !== 'mcp-client/' + name) {
          throw new RpcError(ErrorCode.Refused, 'MCP registration requires the exact reviewed endpoint and Codewhale-managed sign-in')
        }
        return host.registerMcpServer(this.ctx, name, endpoint)
      }
    }
    Object.freeze(McpManagerService.prototype)
    return McpManagerService
  },
}
