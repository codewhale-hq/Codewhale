/** Raw DSH MCP rows submit definitions to the existing Rust MCP owner. */
import type { Context } from '@deepseek-ai/cordis'
import { normalizeMcp, type McpDefinition } from '../shims/mcp.ts'
export interface ReviewedMcpContext extends Context { mcp:{registerServer(definition:McpDefinition):()=>void} }
const RECONNECT: Record<string, unknown> = { enabled: true, initialDelayMs: 500, maxDelayMs: 30_000, maxAttempts: 10 }
const CORE_INSTRUCTION_BYTES = 4096

function refuse(field: string, reason: string): never {
  throw new Error(`MCP row uses unsupported ${field}; ${reason}`)
}

const CORE_OWNED: Record<string, (value: unknown) => void> = {
  startupTimeoutMs() {},
  closeTimeoutMs(value) { if (value !== 5000) refuse('closeTimeoutMs', 'Core owns the close deadline, so only the default 5000 is accepted') },
  expandTemplates(value) { if (value !== false) refuse('expandTemplates', 'Core owns credentials; give the server literal values and sign in through Codewhale') },
  maxInstructionBytes(value) {
    if (!Number.isSafeInteger(value) || (value as number) < CORE_INSTRUCTION_BYTES) refuse('maxInstructionBytes', `Core limits server instructions to ${CORE_INSTRUCTION_BYTES} bytes and cannot lower that for one server`)
  },
  reconnect(value) {
    if (value === null || typeof value !== 'object' || Array.isArray(value) || Object.entries(value).some(([key, entry]) => !Object.hasOwn(RECONNECT, key) || entry !== RECONNECT[key])) refuse('reconnect', 'Core owns reconnection, so only the default policy is accepted')
  },
  toolLoading(value) { if (value !== 'eager') refuse('toolLoading', "Core controls tool loading, so only 'eager' is accepted") },
  catalogDescriptionMaxLength(value) { if (!Number.isSafeInteger(value) || (value as number) < 4) refuse('catalogDescriptionMaxLength', 'it must be an integer of at least 4') },
  oauth() { refuse('oauth', 'sign in to the server through Codewhale') },
}

function seconds(timeout: unknown): number {
  if (typeof timeout !== 'number' || !Number.isInteger(timeout) || timeout < 1000 || timeout > 86_400_000 || timeout % 1000 !== 0) throw new Error('MCP timeout must be whole seconds within Core bounds')
  return timeout / 1000
}

export function reviewedMcpModule() {
  return { name:'codewhale-reviewed-mcp',inject:['mcp'],
    apply(ctx:ReviewedMcpContext,config:Record<string,unknown>) {
      if(!config||Array.isArray(config)||Object.keys(config).some(k=>!['transport','serverName','command','args','env','cwd','url','headers','toolCallTimeoutMs','failOnStartupError',...Object.keys(CORE_OWNED)].includes(k)))throw new Error('MCP row uses unsupported configuration; Core owns reconnect and instruction bounds')
      for(const [field,check] of Object.entries(CORE_OWNED))if(config[field]!==undefined)check(config[field])
      if(typeof config.serverName!=='string')throw new Error('MCP serverName must be literal')
      const options:Record<string,unknown>={}
      if(config.toolCallTimeoutMs!==undefined)options.execute_timeout=seconds(config.toolCallTimeoutMs)
      if(config.startupTimeoutMs!==undefined)options.connect_timeout=seconds(config.startupTimeoutMs)
      if(config.failOnStartupError!==undefined&&typeof config.failOnStartupError!=='boolean')throw new Error('MCP startup gate must be a boolean')
      if(config.failOnStartupError===true)options.required=true
      let server:Record<string,unknown>
      if(config.transport==='stdio') {
        const cwd=config.cwd??''
        if(typeof cwd!=='string'||(cwd!==''&&cwd!=='.'&&(!cwd||/[\\:\u0000-\u001f]/u.test(cwd)||cwd.split('/').some(p=>!p||p==='.'||p==='..'))))throw new Error('MCP cwd must be a reviewed bundle-relative directory')
        server={type:'stdio',command:config.command,args:config.args??[],env:config.env??{},cwd:cwd===''||cwd==='.'?'source':`source/${cwd}`}
      }else if(config.transport==='streamable-http'||config.transport==='sse')server={type:config.transport,url:config.url,headers:config.headers??{}}
      else throw new Error('MCP transport must be stdio, streamable-http or sse')
      if(Object.keys(options).length)server.extensions={'net.codewhale':options}
      ctx.mcp.registerServer(normalizeMcp({serverName:config.serverName,server}))
    },
  }
}
