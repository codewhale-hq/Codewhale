import assert from 'node:assert/strict'
import { mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { activate, startHost } from './harness.mjs'

const TEAMS_ENTRY = join(import.meta.dirname, '../../../plugins/assets/agent-teams/lib/index.js')

test('third-party agent-teams keeps DSH_COMPATIBILITY.md:117 subagents refusal', async () => {
  const host = await startHost({ cwd: tmpdir() })
  try {
    const { result } = await activate(host, 'user/000000000000/agent-teams', TEAMS_ENTRY, {
      data_dir: mkdtempSync(join(tmpdir(), 'tp-teams-')),
      config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
    })
    assert.equal(result.status, 'failed')
    assert.match(result.diagnostic, /cannot install complete retired-member guard/)
  } finally {
    await host.stop()
  }
})

test('third-party plugins keep agent/pre-step and root systemPrompt.section refusals', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'tp-refusal-'))
  const preStepPath = join(dir, 'prestep.mjs')
  const promptPath = join(dir, 'prompt.mjs')
  writeFileSync(preStepPath, `
export function apply(ctx) {
  ctx.on('agent/pre-step', async (_p, next) => next())
}
`)
  writeFileSync(promptPath, `
export const inject = ['systemPrompt']
export function apply(ctx) {
  ctx.systemPrompt.section({ name: 'test', order: 1, text: 'hi' })
}
`)
  const host = await startHost({ cwd: dir })
  try {
    const r1 = await activate(host, 'user/000000000000/prestep', preStepPath, {
      data_dir: mkdtempSync(join(tmpdir(), 'tp-ps-')),
    })
    assert.equal(r1.result.status, 'failed')
    assert.match(r1.result.diagnostic, /agent\/pre-step is not projected/)

    const r2 = await activate(host, 'user/000000000000/prompt', promptPath, {
      data_dir: mkdtempSync(join(tmpdir(), 'tp-sp-')),
    })
    assert.equal(r2.result.status, 'failed')
    assert.match(r2.result.diagnostic, /child agent's agent\/created context/)
  } finally {
    await host.stop()
  }
})

test('bundled @nanmicoder/dsh-agent-teams@0.1.29 cold-activates cleanly with all tools, command, prompt sections, and pre-step hooks', async () => {
  const host = await startHost({ cwd: tmpdir() })
  try {
    const { result } = await activate(host, 'builtin/000000000000/agent-teams', TEAMS_ENTRY, {
      data_dir: mkdtempSync(join(tmpdir(), 'bp-teams-')),
      config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
      bundled_first_party: true,
    })
    assert.equal(result.status, 'ok', result.diagnostic)
    assert.equal(result.tools.length, 14)
    assert.ok(result.tools.includes('agent_teams_create'))
    assert.deepEqual(result.commands, ['agent-teams'])
    const promptSections = host.registry.filter(r => r.op === 'register' && r.kind === 'prompt_section')
    assert.ok(promptSections.length >= 2)
    const preStepHooks = host.registry.filter(r => r.op === 'register' && r.kind === 'hook' && r.spec?.name === 'agent/pre-step')
    assert.equal(preStepHooks.length, 2)
  } finally {
    await host.stop()
  }
})

test('bundled first-party subagents view is owner-scoped and routes delivery to subagent/prompt', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'bp-subagents-'))
  const bundledPath = join(dir, 'bundled.mjs')
  const thirdPartyPath = join(dir, 'third-party.mjs')
  writeFileSync(bundledPath, `
export const inject = ['tools', 'subagents']
export function apply(ctx) {
  const queueSym = Symbol.for('dsh.subagent.queuePrompt')
  const deliverSym = Symbol.for('dsh.subagent.deliverPrompt')
  if (typeof ctx.subagents.followup !== 'function') throw new Error('missing followup')
  if (typeof ctx.subagents.sendMessage !== 'function') throw new Error('missing sendMessage')
  if (typeof ctx.subagents[queueSym] !== 'function') throw new Error('missing queuePrompt')
  if (typeof ctx.subagents[deliverSym] !== 'function') throw new Error('missing deliverPrompt')
  const orig = ctx.subagents.followup
  ctx.subagents.followup = async (...args) => orig.apply(ctx.subagents, args)
  ctx.tools.register({
    name: 'deliver_probe',
    description: 'probe subagent delivery',
    inputSchema: { type: 'object', properties: {} },
    async execute(_input, exec) {
      const m1 = await ctx.subagents.followup(exec.agent, 'child-1', [{ type: 'text', text: 'hi' }])
      const m2 = await ctx.subagents.sendMessage(exec.agent, 'child-1', [{ type: 'text', text: 'msg' }])
      const m3 = await ctx.subagents[queueSym](exec.agent, 'child-1', [{ type: 'text', text: 'q' }], { kind: 'agent-teams' })
      const m4 = await ctx.subagents[deliverSym](exec.agent, 'child-1', [{ type: 'text', text: 's' }], { kind: 'agent-teams' }, undefined, 'steer')
      return { content: [{ type: 'text', text: JSON.stringify([m1, m2, m3, m4]) }] }
    },
  })
}
`)
  writeFileSync(thirdPartyPath, `
export const inject = ['subagents']
export function apply(ctx) {
  if (ctx.subagents.followup !== undefined) throw new Error('third-party saw followup')
  if (ctx.subagents.sendMessage !== undefined) throw new Error('third-party saw sendMessage')
  if (ctx.subagents[Symbol.for('dsh.subagent.queuePrompt')] !== undefined) throw new Error('third-party saw queuePrompt')
  if (ctx.subagents[Symbol.for('dsh.subagent.deliverPrompt')] !== undefined) throw new Error('third-party saw deliverPrompt')
}
`)
  const prompts = []
  const host = await startHost({
    cwd: dir,
    subagent(params, _id, method) {
      if (method === 'subagent/prompt') {
        prompts.push({ child_id: params.child_id, prompt: params.prompt, mode: params.mode })
        return { child_id: params.child_id, message_id: `mid-${prompts.length}` }
      }
      return { error: { code: -32002, message: 'unexpected method ' + method } }
    },
  })
  try {
    const b = await activate(host, 'builtin/000000000000/agent-teams', bundledPath, {
      data_dir: mkdtempSync(join(tmpdir(), 'bp-d-')),
      bundled_first_party: true,
    })
    assert.equal(b.result.status, 'ok', b.result.diagnostic)
    const tp = await activate(host, 'user/000000000000/other', thirdPartyPath, {
      data_dir: mkdtempSync(join(tmpdir(), 'tp-d-')),
    })
    assert.equal(tp.result.status, 'ok', tp.result.diagnostic)
    const reg = host.registry.find(r => r.op === 'register' && r.spec?.name === 'deliver_probe')
    assert.ok(reg)
    const res = await host.call('tool/call', {
      handle: reg.handle,
      call_id: 'c1',
      input: {},
      deadline_ms: 5000,
      subagent_ticket: 'sub-tkt',
      session_id: 's1',
      workspace: dir,
    })
    assert.equal(res.is_error, false)
    assert.deepEqual(prompts, [
      { child_id: 'child-1', prompt: 'hi', mode: 'followup' },
      { child_id: 'child-1', prompt: 'msg', mode: 'message' },
      { child_id: 'child-1', prompt: 'q', mode: 'queue' },
      { child_id: 'child-1', prompt: 's', mode: 'steer' },
    ])
  } finally {
    await host.stop()
  }
})
