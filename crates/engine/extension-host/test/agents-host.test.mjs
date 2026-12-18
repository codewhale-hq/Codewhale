import { test } from 'node:test'
import assert from 'node:assert/strict'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { activate, sha256File, startHost } from './harness.mjs'
import { ErrorCode } from '../dist/protocol.mjs'

const PLUGIN = `
export const inject = ['tools', 'subagents', 'agents']
export function apply(ctx) {
  ctx.on('agent/created', ({ agent }) => {
    agent.ctx.systemPrompt.section({ name: 'deployment:persona-prefix', order: agent.ctx.systemPrompt.getSectionOrder('DEPLOYMENT_PERSONA_PREFIX'), text: 'Reviewer persona' })
    agent.ctx.tools.restrict({ deny: ['exec_shell'] })
  })
  ctx.tools.register({ name: 'team_start', description: 'Start one child agent.', parameters: { type: 'object' },
    async execute(input, exec) {
      try {
        const parent = input.forged ? { id: exec.agent?.id } : exec.agent
        const handle = await ctx.subagents.startActivation({
          provider: 'spawn', childId: input.childId ?? 'reviewer-1', delivery: 'caller',
          request: { parent, prompt: [{ type: 'text', text: 'Review the diff' }] },
        })
        const result = await handle.result
        await handle.dispose()
        return { messageId: handle.messageId, stopReason: result.stopReason, text: result.output.map(block => block.text).join('') }
      } catch (error) {
        return { refused: error.code ?? String(error) }
      }
    },
  })
}
`

test('the agents adapters serve subagents and agents through the reviewed adapter table', async (t) => {
  const host = await startHost({
    subagent: (params, _id, method) => method === 'subagent/start'
      ? { child_id: params.child_id, message_id: 'message-1' }
      : method === 'subagent/result'
        ? { stop_reason: 'end_turn', output: [{ type: 'text', text: 'looks good' }], omitted_blocks: 0 }
        : {},
  })
  t.after(() => host.stop())
  const dir = mkdtempSync(join(tmpdir(), 'cw-agents-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  const entry = join(dir, 'index.mjs')
  writeFileSync(entry, PLUGIN)
  const { ref, result } = await activate(host, 'agent-team', entry)
  assert.deepEqual(result, { status: 'ok', tools: ['team_start'], commands: [] })
  const handle = host.registry.find(row => row.op === 'register' && row.spec.name === 'team_start').handle
  const call = (input, identity) => host.call('tool/call', { handle, call_id: 'team', input, deadline_ms: 5000, ...identity })
  const root = { session_id: 'session-root', workspace: '/workspace/team', subagent_ticket: 'subagent-ticket-1' }

  assert.deepEqual((await call({}, root)).structured, { messageId: 'message-1', stopReason: 'end_turn', text: 'looks good' })
  assert.deepEqual(host.subagents.map(row => row.method), ['subagent/start', 'subagent/result', 'subagent/dispose'])
  const [start] = host.subagents
  assert.deepEqual(start.owner, ref)
  assert.equal(start.ticket, 'subagent-ticket-1')
  assert.equal(start.child_id, 'reviewer-1')
  assert.equal(start.prompt, 'Review the diff')
  assert.equal(start.persona, 'Reviewer persona')
  assert.deepEqual(start.denied_tools, ['exec_shell'])
  assert.equal(start.delivery, 'caller')
  assert.ok(host.subagents.every(row => row.ticket === 'subagent-ticket-1' && row.child_id === 'reviewer-1'))

  const before = host.subagents.length
  assert.deepEqual((await call({}, { ...root, agent_id: 'agent-child' })).structured, { refused: ErrorCode.NotAvailable }, 'a delegated caller cannot nest child agents')
  assert.deepEqual((await call({}, { session_id: 'session-root', workspace: '/workspace/team' })).structured, { refused: ErrorCode.NotAvailable }, 'no subagent ticket, no child')
  assert.deepEqual((await call({ forged: true }, root)).structured, { refused: ErrorCode.NotAvailable }, 'a forged parent is not the live caller')
  assert.deepEqual((await call({ childId: 'bad id' }, root)).structured, { refused: ErrorCode.InvalidParams })
  assert.equal(host.subagents.length, before, 'refused activations never reach the core')
})

test('bundled team keeps a single assignment across captain calls, member reports, followup and removal', async (t) => {
  const workspace = mkdtempSync(join(tmpdir(), 'cw-team-members-'))
  const host = await startHost({
    cwd: workspace,
    subagent(params, _id, method) {
      if (method === 'subagent/start' || method === 'subagent/prompt') {
        return { child_id: params.child_id, message_id: method + '-accepted' }
      }
      if (method === 'subagent/result') return new Promise(() => {})
      if (method === 'subagent/dispose') return { retained: params.ticket === 'ticket-reassign' }
      throw new Error('unexpected method ' + method)
    },
  })
  t.after(async () => {
    await host.stop()
    rmSync(workspace, { recursive: true, force: true })
  })
  const entry = join(import.meta.dirname, '../../../plugins/assets/agent-teams/lib/index.js')
  const { ref, result } = await activate(host, 'builtin/000000000000/agent-teams', entry, {
    data_dir: workspace,
    scope: { path: entry, sha256: sha256File(entry) },
    config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
    bundled_first_party: true,
  })
  assert.equal(result.status, 'ok', result.diagnostic)
  const model = 'captain-route'
  let sequence = 0
  const call = async (name, input, identity = {}) => {
    const { handle } = host.registry.find(r => r.spec?.name === 'agent_teams_' + name)
    const call_id = 'call-' + (++sequence)
    const value = await host.call('tool/call', {
      handle, workspace, session_id: 'captain', model, input, call_id, deadline_ms: 5000,
      caller_tools: result.tools,
      ...(!identity.agent_id && { subagent_ticket: 'ticket-' + call_id }),
      ...identity,
    })
    assert.equal(value.is_error, false, JSON.stringify(value.content))
    return value.structured
  }
  await call('create', { name: 'verify', goal: 'Check the docs', approval: 'required' })
  await call('add_member', { name: 'Alice', role: 'review' })
  await call('create_task', { subject: 'Check examples', assignee: 'Alice' })
  assert.equal(host.subagents.length, 0)
  await call('approve', { confirmation: 'Approve this test plan' })
  const [start] = host.subagents
  assert.equal(start.method, 'subagent/start')
  assert.deepEqual(start.owner, ref)
  assert.equal(start.delivery, 'parent')
  assert.equal(start.model, undefined)
  assert.match(start.persona, /Alice/)
  assert.ok(start.denied_tools.includes('agent_teams_approve'))
  assert.ok(start.denied_tools.includes('agent_teams_delete'))
  assert.ok(start.denied_tools.includes('agent'))
  const member = { agent_id: start.child_id }
  const busy = { team_active_members: [start.child_id] }
  const snapshot = async (...active) => {
    const response = await host.call('plugin_route/dispatch', {
      owner: ref, method: 'GET', path: '/plugins/dsh-agent-teams/state', query: 'session=captain&summary=1',
      session_id: 'captain', workspace, headers: [], deadline_ms: 5000, team_active_members: active,
    })
    assert.equal(response.status, 200)
    return JSON.parse(Buffer.from(response.body_base64, 'base64').toString()).teams[0].members[0]
  }
  assert.equal((await snapshot(start.child_id)).activity, 'working')
  assert.equal((await snapshot('other')).activity, 'idle')
  await call('status', {}, busy)
  assert.equal(host.subagents.filter(r => r.method === 'subagent/prompt').length, 0)
  const hooks = host.registry.filter(r => r.kind === 'hook' && r.spec.name === 'agent/pre-step')
  assert.equal(hooks.length, 2)
  const evaluate = (hook, cwd = workspace) => host.call('hook/evaluate', {
    handle: hook.handle, event: hook.spec.name, deadline_ms: 5000,
    payload: { workspace: cwd, name: start.child_id, model, call_id: 'step', mode: 'agent', input: { delegated: true, messages: [] } },
  })
  for (const hook of hooks) assert.equal((await evaluate(hook)).kind, 'abstain')
  await assert.rejects(evaluate(hooks[0], join(workspace, 'foreign')), /not attached/)
  const first = await call('claim_task', { task_id: 't1' }, member)
  assert.equal(first.attempt, 1)
  assert.ok(start.prompt.includes(first.attempt_id))
  await call('status', {})
  await call('status', {})
  assert.equal(host.subagents.filter(r => r.method === 'subagent/prompt').length, 0)
  const unchanged = await call('claim_task', { task_id: 't1' }, member)
  assert.equal(unchanged.attempt_id, first.attempt_id)
  const reassigned = await call('reassign_task', { task_id: 't1', assignee: 'Alice' }, {
    ...busy, subagent_ticket: 'ticket-reassign',
  })
  assert.equal(reassigned.attempt, 2)
  assert.notEqual(reassigned.attempt_id, first.attempt_id)
  assert.deepEqual(host.subagents.slice(-2).map(row => row.method), ['subagent/dispose', 'subagent/prompt'])
  const { attempt_id } = await call('claim_task', { task_id: 't1' }, member)
  assert.equal(attempt_id, reassigned.attempt_id)
  await assert.rejects(call('update_task', {
    task_id: 't1', attempt_id: first.attempt_id, status: 'in_progress',
  }, member), /stale attempt/)
  await call('update_task', { task_id: 't1', attempt_id, status: 'in_progress' }, member)
  await call('update_task', { task_id: 't1', attempt_id, status: 'completed', output: 'Checked examples' }, member)
  const mail = await call('send_message', {
    to: 'captain', content: 'Checked examples', source_task_id: 't1', source_attempt_id: attempt_id,
  }, member)
  assert.equal(mail.from, 'Alice')
  assert.equal(mail.delivered, 'mailbox')
  assert.equal((await call('status', {})).loop_state, 'deliverable')
  const reply = await call('send_message', { to: 'Alice', content: 'Double-check links' })
  assert.equal(reply.delivered, 'wake')
  const followup = host.subagents.at(-1)
  assert.equal(followup.method, 'subagent/prompt')
  assert.equal(followup.child_id, start.child_id)
  assert.notEqual(followup.ticket, start.ticket)
  assert.match(followup.prompt, /Double-check links/)
  assert.equal((await snapshot()).unread, 1)
  for (const hook of hooks) assert.equal((await evaluate(hook)).kind, 'abstain')
  assert.equal((await snapshot()).unread, 0)
  for (const hook of hooks) assert.equal((await evaluate(hook)).kind, 'abstain')
  await call('send_message', { to: 'Alice', content: 'One more note' }, busy)
  const status = await call('status', {}, member)
  assert.equal(status.member_inbox[0].content, 'One more note')
  for (let step = 0; step < 2; step++) {
    for (const hook of hooks) assert.equal((await evaluate(hook)).kind, 'abstain')
  }
  await call('create_task', { subject: 'Check the index' }, busy)
  const selfClaim = await call('claim_task', { task_id: 't2' }, member)
  const count = host.subagents.length
  await call('status', {})
  await call('status', {})
  assert.equal(host.subagents.length, count)
  await call('update_task', { task_id: 't2', attempt_id: selfClaim.attempt_id, status: 'in_progress' }, member)
  await call('update_task', { task_id: 't2', attempt_id: selfClaim.attempt_id, status: 'completed', output: 'Checked index' }, member)
  await call('create_task', { subject: 'Check links', assignee: 'Alice' })
  const second = host.subagents.at(-1)
  assert.equal(second.method, 'subagent/prompt')
  assert.match(second.prompt, /Task: t3/)
  assert.equal(second.child_id, start.child_id)
  await call('status', {})
  assert.equal(host.subagents.at(-1), second)
  await assert.rejects(call('remove_member', { name: 'Alice' }, busy), /roster change/)
  await call('remove_member', { name: 'Alice' }, { ...busy, team_roster_approved: true })
  assert.equal(host.subagents.at(-1).method, 'subagent/dispose')
  assert.equal(host.subagents.at(-1).child_id, start.child_id)
  await assert.rejects(evaluate(hooks[0]), /not attached/)
})
