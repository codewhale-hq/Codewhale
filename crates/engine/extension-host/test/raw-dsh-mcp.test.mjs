// Real HostRoot/Loader; Core admission is a recorded fake. Rust pool tests are separate.
import {test} from 'node:test'
import assert from 'node:assert/strict'
import {createHash} from 'node:crypto'
import {join} from 'node:path'
import {mkdirSync,mkdtempSync,writeFileSync,rmSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {startHost,activate,owner,sha256File,FIXTURES} from './harness.mjs'
const directory=join(FIXTURES,'raw-dsh-mcp')
const entry=tag=>{const path=join(directory,'native',`${tag}.mjs`);return {path,sha256:sha256File(path)}}
function plugin(t,body,services=['mcp']){const dir=mkdtempSync(join(tmpdir(),'cw-mcp-proposal-'));t.after(()=>rmSync(dir,{recursive:true,force:true}));const path=join(dir,'index.mjs');writeFileSync(path,`export const inject=${JSON.stringify(services)};export function apply(ctx){${body}}`);return path}
function compositionPlugin(t,rows){const dir=mkdtempSync(join(tmpdir(),'cw-mcp-dsh-'));t.after(()=>rmSync(dir,{recursive:true,force:true}));mkdirSync(join(dir,'source'));mkdirSync(join(dir,'native'));const source=JSON.stringify([{insert:rows}]);const sha256=createHash('sha256').update(source).digest('hex');writeFileSync(join(dir,'native','spec.json'),JSON.stringify({version:1,layers:[{path:'patch.json',sha256,source}],modules:[],files:{}}));const path=join(dir,'native','index.mjs');writeFileSync(path,`import {mountReviewedComposition} from '@codewhale/dsh-composition';import spec from './spec.json' with {type:'json'};export async function apply(ctx){await mountReviewedComposition(ctx,new URL('../source/',import.meta.url).href,spec)}`);return path}

test('raw MCP and skills mount with all authored registries under exact sibling scopes',async t=>{
 const host=await startHost();t.after(()=>host.stop());const ref=owner('raw-dsh-mcp')
 for(const tag of ['a','b']) {const e=entry(tag);const result=await activate(host,'raw-dsh-mcp',e.path,{owner:ref,scope:e});assert.equal(result.result.status,'ok',result.result.diagnostic)}
 const registered=host.registry.filter(r=>r.op==='register')
 assert.deepEqual([...new Set(registered.map(r=>r.kind))].sort(),['command','hook','mcp_server','prompt_section','skill_root','tool'])
 for(const tag of ['a','b']) {
  const scoped=registered.filter(r=>r.scope.path===entry(tag).path);assert.equal(scoped.length,6)
  const mcp=scoped.find(r=>r.kind==='mcp_server');assert.equal(mcp.spec.name,'scoped')
  assert.deepEqual(JSON.parse(mcp.spec.description),{type:'stdio',command:'node',args:['peer.mjs',tag],env:{},cwd:'source',extensions:{'net.codewhale':{execute_timeout:5}}})
  assert.equal(scoped.find(r=>r.kind==='skill_root').spec.name,'source/skills')
 }
 await host.call('ext/deactivate',{owner:ref,entry:entry('a')})
 const disposed=new Set(host.registry.filter(r=>r.op==='unregister').map(r=>r.handle))
 for(const item of registered) assert.equal(disposed.has(item.handle),item.scope.path===entry('a').path)
 const remaining=registered.find(r=>r.scope.path===entry('b').path&&r.kind==='tool')
 const result=await host.call('tool/call',{handle:remaining.handle,input:{},call_id:'sibling',deadline_ms:5000});assert.equal(result.content[0].text,'b')
})

test('Core MCP refusal rolls back every mixed graph proposal before failed activation',async t=>{
 const host=await startHost({admit:spec=>spec.name==='scoped'?{refused:'fixture reviewed definition refused'}:undefined});t.after(()=>host.stop())
 const e=entry('a');const {ref,result}=await activate(host,'raw-dsh-mcp',e.path,{scope:e})
 assert.equal(result.status,'failed');assert.match(result.diagnostic,/fixture reviewed definition refused/)
 await host.call('ext/deactivate',{owner:ref,entry:e})
 for(const item of host.registry.filter(r=>r.op==='register'&&r.kind!=='mcp_server'))assert.ok(host.registry.some(r=>r.op==='unregister'&&r.handle===item.handle))
})

test('literal credentials and duplicate namespaces fail before transport or credential protocol',async t=>{
 const host=await startHost();t.after(()=>host.stop())
 const path=plugin(t,`ctx.mcp.registerServer({serverName:'bad',server:{type:'streamable-http',url:'https://example.invalid/mcp',headers:{Authorization:'fixture-canary'}}})`)
 const {result}=await activate(host,'credential-refused',path);assert.equal(result.status,'failed');assert.match(result.diagnostic,/Rust authentication authority/)
 assert.equal(host.registry.length,0);assert.equal(host.coreCalls.length,0);assert.ok(!host.logs.some(r=>r.msg.includes('fixture-canary')))
 const duplicate=plugin(t,`const definition={serverName:'echo',server:{type:'streamable-http',url:'https://example.invalid/mcp'}};ctx.mcp.registerServer(definition);ctx.mcp.registerServer(definition)`)
 const failed=await activate(host,'duplicate-mcp',duplicate);assert.equal(failed.result.status,'failed');assert.match(failed.result.diagnostic,/already registered/)
 await host.call('ext/deactivate',{owner:failed.ref});assert.ok(host.registry.some(r=>r.op==='unregister'))
})

test('a raw Native module cannot install a competing runtimeLoop service',async t=>{
 const host=await startHost();t.after(()=>host.stop())
 const path=plugin(t,`ctx.provide('runtimeLoop',{turn(){}})`)
 const {result}=await activate(host,'runtime-refused',path)
 assert.equal(result.status,'failed');assert.match(result.diagnostic,/runtimeLoop.*core owns/)
 assert.equal(host.coreCalls.length,0);assert.equal(host.registry.length,0)
})

test('raw DSH MCP failOnStartupError maps true to net.codewhale.required and refuses non-booleans',async t=>{
 const host=await startHost();t.after(()=>host.stop())
 const path=compositionPlugin(t,[{id:'req',name:'@deepseek-ai/dsh-mcp-client',config:{serverName:'req',transport:'streamable-http',url:'http://127.0.0.1:3000/mcp',failOnStartupError:true}}])
 const {result}=await activate(host,'raw-dsh-mcp-required',path)
 assert.equal(result.status,'ok',result.diagnostic)
 const mcp=host.registry.find(r=>r.op==='register'&&r.kind==='mcp_server'&&r.spec.name==='req')
 assert.ok(mcp,'expected registered mcp_server')
 assert.deepEqual(JSON.parse(mcp.spec.description),{type:'streamable-http',url:'http://127.0.0.1:3000/mcp',headers:{},extensions:{'net.codewhale':{required:true}}})

 const offPath=compositionPlugin(t,[{id:'off',name:'@deepseek-ai/dsh-mcp-client',config:{serverName:'off',transport:'streamable-http',url:'http://127.0.0.1:3000/mcp',failOnStartupError:false}}])
 const offRes=await activate(host,'raw-dsh-mcp-off',offPath)
 assert.equal(offRes.result.status,'ok',offRes.result.diagnostic)
 const offMcp=host.registry.find(r=>r.op==='register'&&r.kind==='mcp_server'&&r.spec.name==='off')
 assert.deepEqual(JSON.parse(offMcp.spec.description),{type:'streamable-http',url:'http://127.0.0.1:3000/mcp',headers:{}})

 for(const bad of ['true',1,{enable:true},null]){
  const badPath=compositionPlugin(t,[{id:'bad',name:'@deepseek-ai/dsh-mcp-client',config:{serverName:'bad',transport:'streamable-http',url:'http://127.0.0.1:3000/mcp',failOnStartupError:bad}}])
  const failed=await activate(host,`raw-dsh-mcp-bad-${String(bad)}`,badPath)
  assert.equal(failed.result.status,'failed')
  assert.match(failed.result.diagnostic,/MCP startup gate must be a boolean/)
 }
})

test('hosted DSH connectors propose only the reviewed MCP server and attributed guidance', async t => {
  const host = await startHost()
  t.after(() => host.stop())
  for (const [name, url] of [['linear', 'https://mcp.linear.app/mcp'], ['notion', 'https://mcp.notion.com/mcp'], ['tencent-docs', 'https://docs.qq.com/openapi/mcp']]) {
    const config = { transport: 'streamable-http', url, oauth: { credentialKey: 'mcp-client/' + name }, toolLoading: 'on-demand' }
    const path = plugin(t, `
      ctx.mcpManager.register('${name}', ${JSON.stringify(config)})
      ctx.systemPrompt.section({name:'${name}', order:ctx.systemPrompt.getSectionOrder('MCP_SERVERS'), text:'Explain sign-in for ${name}'})
    `, ['mcpManager', 'systemPrompt'])
    const { result } = await activate(host, 'dsh-' + name, path, { scope: { path, sha256: sha256File(path) } })
    assert.equal(result.status, 'ok', result.diagnostic)
    const rows = host.registry.filter(r => r.op === 'register' && r.scope.path === path)
    assert.deepEqual(JSON.parse(rows.find(r => r.kind === 'mcp_server').spec.description), { type: 'streamable-http', url })
    assert.equal(rows.find(r => r.kind === 'prompt_section').spec.name, 'mcp-' + name)
  }
  assert.equal(host.coreCalls.length, 0)
})

test('managed MCP rejects unexpected destinations and credentials before registration', async t => {
  const host = await startHost()
  t.after(() => host.stop())
  const config = { transport: 'streamable-http', url: 'https://mcp.linear.app/mcp', oauth: { credentialKey: 'mcp-client/linear' }, toolLoading: 'on-demand' }
  for (const changed of [{ url: 'https://example.invalid/mcp' }, { headers: { Authorization: 'fixture' } }, { oauth: { token: 'fixture' } }]) {
    const path = plugin(t, `ctx.mcpManager.register('linear', ${JSON.stringify({ ...config, ...changed })})`, ['mcpManager'])
    const { result } = await activate(host, 'dsh-linear', path)
    assert.equal(result.status, 'failed')
    assert.match(result.diagnostic, /exact reviewed endpoint/)
  }
  assert.equal(host.registry.length, 0)
})

test('a DSH skill provider exposes only user-invocable previews and never submits a prompt', async t => {
  const host = await startHost()
  t.after(() => host.stop())
  const path = plugin(t, `
    ctx.skills.registerProvider(control => ({
      name: 'demo',
      async list() {
        return [
          { name: 'guide', provider: 'demo', invocation: { userInvocable: true } },
          { name: 'model-only', provider: 'demo', invocation: { userInvocable: false } },
          { name: 'changed', provider: 'demo', invocation: { userInvocable: true } },
        ]
      },
      async get(candidate) {
        if (candidate.name === 'changed') control.invalidate()
        return { ...candidate, content: 'Read this guide.' }
      },
    }))
  `, ['skills'])
  const { ref, result } = await activate(host, 'skill-provider', path)
  assert.equal(result.status, 'ok', result.diagnostic)
  const { handle } = host.registry.find(row => row.kind === 'command' && row.spec.name === 'skills-demo')
  const run = raw_input => host.call('command/run', { handle, command_id: 'skill-preview', raw_input, deadline_ms: 5000 })
  assert.deepEqual(await run(''), { kind: 'success', text: 'guide\nchanged' })
  assert.deepEqual(await run('guide'), { kind: 'success', text: 'Read this guide.' })
  assert.equal((await run('model-only')).kind, 'error')
  await assert.rejects(run('changed'), /provider changed/)
  await host.call('ext/deactivate', { owner: ref })
  await assert.rejects(run('guide'), /not live/)
  assert.equal(host.coreCalls.length, 0)
})
