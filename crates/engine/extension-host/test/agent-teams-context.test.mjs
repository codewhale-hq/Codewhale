import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import test from 'node:test'
import { activate, sha256File, startHost } from './harness.mjs'

const entry = join(import.meta.dirname, '../../../plugins/assets/agent-teams/lib/index.js')

test('bundled Agent Teams binds command directives, staged members and web state to the calling thread', async () => {
  const workspace = mkdtempSync(join(tmpdir(), 'teams-context-'))
  const data = mkdtempSync(join(tmpdir(), 'teams-data-'))
  const host = await startHost({ cwd: workspace })
  try {
    const { ref, result } = await activate(host, 'builtin/000000000000/agent-teams', entry, {
      plugin_name: 'agent-teams',
      data_dir: data,
      config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
      bundled_first_party: true,
      scope: { path: entry, sha256: sha256File(entry) },
    })
    assert.equal(result.status, 'ok', result.diagnostic)
    const session = 'thr_primary'
    const model = 'approved-model'
    const command = host.registry.find(r => r.kind === 'command' && r.spec.name === 'agent-teams')
    const submit = await host.call('command/run', {
      handle: command.handle, command_id: 'start', raw_input: 'Verify these APIs', deadline_ms: 5000,
      workspace, session_id: session,
    })
    assert.equal(submit.kind, 'submit')
    assert.equal(submit.prompt, '/agent-teams Verify these APIs')
    const hooks = host.registry.filter(r => r.kind === 'hook' && r.spec.name === 'agent/pre-step')
    const step = text => Promise.all(hooks.map(({ handle }) => host.call('hook/evaluate', {
      handle, event: 'agent/pre-step', deadline_ms: 5000,
      payload: {
        workspace, model, name: session, call_id: 't1', mode: 'agent',
        input: { messages: [{ role: 'user', source: { kind: 'user' }, content: [{ type: 'text', text }] }] },
      },
    })))
    assert.ok((await step('Discuss /agent-teams')).every(answer => answer.kind === 'abstain'))
    const directives = (await step(submit.prompt)).filter(answer => answer.kind === 'annotate')
    assert.equal(directives.length, 1)
    assert.match(directives[0].text, /approval="required"/)
    assert.match(directives[0].text, /Goal: Verify these APIs/)
    const tool = (name, input) => host.call('tool/call', {
      handle: host.registry.find(r => r.kind === 'tool' && r.spec.name === name).handle,
      call_id: name, input, model, session_id: session, workspace, deadline_ms: 5000,
      caller_tools: result.tools,
    })
    const plan = await tool('agent_teams_create', { name: 'verify', approval: 'required' })
    assert.equal(plan.structured.captain_session_id, session)
    assert.equal(plan.structured.phase, 'staged')
    assert.equal(existsSync(join(workspace, '.agent-teams')), false)
    const roots = readdirSync(join(data, 'workspaces'))
    assert.equal(roots.length, 1)
    assert.ok(existsSync(join(data, 'workspaces', roots[0], '.agent-teams', 'verify', 'team.json')))
    const member = await tool('agent_teams_add_member', { name: 'reviewer', role: 'review' })
    assert.equal(member.structured.model, model)
    assert.equal(member.structured.provider, 'session')
    await assert.rejects(tool('agent_teams_add_member', { name: 'outside', role: 'review', model: 'unapproved-model' }), /approved session/)
    assert.equal(host.subagents.length, 0)
    const state = (id, params = {}) => host.call('plugin_route/dispatch', {
      owner: ref, method: 'GET', path: '/plugins/dsh-agent-teams/state', query: `session=${id}&summary=1`,
      session_id: id, workspace, headers: [], deadline_ms: 5000, ...params,
    })
    const teams = response => {
      assert.equal(response.status, 200)
      return JSON.parse(Buffer.from(response.body_base64, 'base64').toString()).teams
    }
    const [current, sibling] = await Promise.all([state(session), state('thr_other')])
    assert.deepEqual(teams(current).map(team => [team.teamId, team.captainSessionId]), [['verify', session]])
    assert.deepEqual(teams(sibling), [])
    const file = join(data, 'workspaces', roots[0], '.agent-teams', 'verify', 'team.json')
    const stored = JSON.parse(readFileSync(file, 'utf8'))
    stored.members[0].toolPolicy = 'review'
    stored.members[0].toolFilter = { deny: ['write_file'] }
    writeFileSync(file, JSON.stringify(stored))
    const [updated] = teams(await state(session))
    assert.equal(updated.members[0].toolPolicy, 'review')
    assert.deepEqual(updated.members[0].toolFilter, { deny: ['write_file'] })
    assert.deepEqual(teams(await state(session, { workspace: join(workspace, 'other') })), [])
    for (const params of [
      { query: '' },
      { query: 'session=thr_other' },
      { query: `session=${session}&session=thr_other` },
      { workspace: '' },
      { session_id: '' },
      { method: 'POST' },
    ]) {
      await assert.rejects(state(session, params), /active conversation/)
    }
    assert.equal((await state(session, { headers: [{ name: 'sec-fetch-site', value: 'cross-site' }] })).status, 403)
  } finally {
    await host.stop()
    rmSync(workspace, { recursive: true, force: true })
    rmSync(data, { recursive: true, force: true })
  }
})

test('bundled web controls edit, discard and halt the selected team without granting HTTP delegation', async t => {
  const workspace = mkdtempSync(join(tmpdir(), 'teams-control-'))
  const host = await startHost({
    cwd: workspace,
    subagent(params, _id, method) {
      if (method === 'subagent/start' || method === 'subagent/prompt') {
        return { child_id: params.child_id, message_id: method + '-accepted' }
      }
      if (method === 'subagent/result') return new Promise(() => {})
      throw new Error('unexpected delegated operation ' + method)
    },
  })
  t.after(async () => {
    await host.stop()
    rmSync(workspace, { recursive: true, force: true })
  })
  const { ref, result } = await activate(host, 'builtin/000000000000/agent-teams', entry, {
    plugin_name: 'agent-teams',
    data_dir: workspace,
    config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
    bundled_first_party: true,
    scope: { path: entry, sha256: sha256File(entry) },
  })
  assert.equal(result.status, 'ok', result.diagnostic)
  const session = 'thr_selected'
  const model = 'approved-model'
  const tool = (name, input) => host.call('tool/call', {
    handle: host.registry.find(r => r.kind === 'tool' && r.spec.name === name).handle,
    call_id: name, input, model, session_id: session, workspace, deadline_ms: 5000,
    caller_tools: result.tools, subagent_ticket: 'ticket-' + name,
  })
  const post = async (action, patch = {}, params = {}) => {
    const body = { sessionId: session, teamId: 'review', action, ...patch }
    const result = await host.call('plugin_route/dispatch', {
      owner: ref, method: 'POST', path: '/plugins/dsh-agent-teams/' + (action === 'halt' ? 'halt' : 'plan'),
      body_base64: Buffer.from(JSON.stringify(body)).toString('base64'),
      session_id: session, workspace, model, headers: [], deadline_ms: 5000, ...params,
    })
    return { status: result.status, ...JSON.parse(Buffer.from(result.body_base64, 'base64').toString()) }
  }
  await tool('agent_teams_create', { name: 'review', approval: 'required' })
  await tool('agent_teams_add_member', { name: 'editor', role: 'review' })
  assert.equal((await post('discard', { sessionId: 'thr_other' })).status, 403)
  assert.equal((await post('discard', { teamId: 'other' })).status, 404)
  assert.equal((await post('halt', {}, { workspace: '' })).status, 403)
  assert.equal((await post('halt', {}, { headers: [{ name: 'sec-fetch-site', value: 'cross-site' }] })).status, 403)
  for (const action of ['approve', 'continue']) {
    const result = await post(action)
    assert.equal(result.status, 409)
    assert.match(result.error, /chat/)
  }
  const edit = { memberName: 'editor', role: 'reviewer', provider: 'session', model }
  assert.equal((await post('update_member', { ...edit, model: 'other' })).status, 409)
  assert.equal((await post('update_member', edit)).status, 200)
  assert.equal((await post('add_task', { subject: 'Check links' })).tasks, 1)
  assert.equal((await post('update_task', { taskId: 't1', subject: 'Check examples' })).status, 200)
  assert.equal((await post('remove_task', { taskId: 't1' })).tasks, 0)
  assert.equal((await post('discard')).phase, 'archived')
  assert.equal(host.subagents.length, 0)
  await tool('agent_teams_create', { name: 'review', approval: 'required' })
  await tool('agent_teams_add_member', { name: 'editor', role: 'review' })
  await tool('agent_teams_create_task', { subject: 'Check examples', assignee: 'editor' })
  await tool('agent_teams_approve', { confirmation: 'Approve this test plan' })
  const starts = () => host.subagents.filter(call => call.method === 'subagent/start')
  const prompts = () => host.subagents.filter(call => call.method === 'subagent/prompt')
  assert.equal(starts().length, 1)
  await tool('agent_teams_send_message', { to: 'editor', content: 'Unread mail before halt' })
  assert.equal(prompts().length, 1)
  const halted = await post('halt')
  assert.equal(halted.status, 200)
  assert.equal(halted.cancelledTasks, 1)
  assert.equal(halted.captainSessionId, session)
  assert.equal((await post('halt')).alreadyHalted, true)
  assert.equal((await tool('agent_teams_status', {})).structured.halted, true)
  assert.equal(starts().length, 1)
  const childId = starts()[0].child_id
  const hooks = host.registry.filter(r => r.kind === 'hook' && r.spec.name === 'agent/pre-step')
  const preStep = callId => Promise.all(hooks.map(({ handle }) => host.call('hook/evaluate', {
    handle, event: 'agent/pre-step', deadline_ms: 5000,
    payload: { workspace, model, name: childId, call_id: callId, mode: 'agent', input: { delegated: true, messages: [] } },
  })))
  assert.ok((await preStep('while-halted')).some(answer => answer.kind === 'deny'))
  await tool('agent_teams_resume', { reason: 'Continue after halt' })
  assert.ok((await preStep('after-resume')).every(answer => answer.kind === 'abstain'))
  await tool('agent_teams_create_task', { subject: 'Follow-up after halt', assignee: 'editor' })
  assert.equal(prompts().length, 2)
})

test('a member lost with its host is started again under the same identity and saved policy', async t => {
  const workspace = mkdtempSync(join(tmpdir(), 'teams-restart-'))
  const session = 'thr_restart'
  const model = 'approved-model'
  const boot = async () => {
    const host = await startHost({
      cwd: workspace,
      subagent(params, _id, method) {
        if (method === 'subagent/start') return { child_id: params.child_id, message_id: 'start-accepted' }
        if (method === 'subagent/prompt') throw new Error('team member is unavailable in this session')
        if (method === 'subagent/result') return new Promise(() => {})
        throw new Error('unexpected delegated operation ' + method)
      },
    })
    const { result } = await activate(host, 'builtin/000000000000/agent-teams', entry, {
      plugin_name: 'agent-teams',
      data_dir: workspace,
      config: { stateDir: '.agent-teams', memberProvider: 'spawn' },
      bundled_first_party: true,
      scope: { path: entry, sha256: sha256File(entry) },
    })
    assert.equal(result.status, 'ok', result.diagnostic)
    const tool = (name, input, captain = session, rosterApproval = false) => host.call('tool/call', {
      team_roster_approved: rosterApproval,
      handle: host.registry.find(r => r.kind === 'tool' && r.spec.name === name).handle,
      call_id: name, input, model, session_id: captain, workspace, deadline_ms: 5000,
      caller_tools: result.tools, subagent_ticket: 'ticket-' + name,
    })
    const calls = method => host.subagents.filter(call => call.method === method)
    return { host, tool, calls }
  }
  const first = await boot()
  let live = first.host
  t.after(async () => {
    await live.stop()
    rmSync(workspace, { recursive: true, force: true })
  })
  await first.tool('agent_teams_create', { name: 'review', approval: 'required' })
  await first.tool('agent_teams_add_member', { name: 'editor', role: 'review' })
  await first.tool('agent_teams_create_task', { subject: 'Check examples', assignee: 'editor' })
  await first.tool('agent_teams_approve', { confirmation: 'Approve this test plan' })
  const [original] = first.calls('subagent/start')
  assert.equal(original.member_name, 'editor')
  assert.ok(original.persona)
  await first.host.stop()
  const record = join(workspace, 'members', readdirSync(join(workspace, 'members'))[0])
  const saved = JSON.parse(readFileSync(record, 'utf8'))
  assert.deepEqual(saved.denied.sort(), [...original.denied_tools].sort())
  saved.denied.push('extra-restriction')
  writeFileSync(record, JSON.stringify(saved))

  const second = await boot()
  live = second.host
  await second.tool('agent_teams_status', {}, 'thr_other').catch(() => undefined)
  assert.equal(second.calls('subagent/start').length, 0)
  const member = { name: 'reviewer' }
  await assert.rejects(second.tool('agent_teams_add_member', member), /roster change/)
  await assert.rejects(second.tool('agent_teams_add_member', { ...member, team_roster_approved: true }))
  await second.tool('agent_teams_add_member', member, session, true)
  await assert.rejects(second.tool('agent_teams_remove_member', member), /roster change/)
  await second.tool('agent_teams_remove_member', member, session, true)
  await second.tool('agent_teams_create_task', { subject: 'Follow-up after restart', assignee: 'editor' })
  const restarted = second.calls('subagent/start')
  assert.equal(restarted.length, 1)
  assert.equal(second.calls('subagent/prompt').length, 0)
  assert.equal(restarted[0].child_id, original.child_id)
  assert.equal(restarted[0].member_name, original.member_name)
  assert.equal(restarted[0].persona, original.persona)
  assert.deepEqual([...restarted[0].denied_tools].sort(), saved.denied.sort())
  assert.equal(restarted[0].delivery, 'parent')
  assert.equal(restarted[0].model, undefined)
  assert.match(restarted[0].prompt, /Attempt id: \S+/)
})
