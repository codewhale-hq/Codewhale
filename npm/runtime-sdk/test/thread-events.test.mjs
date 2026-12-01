import assert from 'node:assert/strict';
import test from 'node:test';
import { CodeWhaleRuntimeClient, isThreadStreamEnd } from '../index.js';

function clientFor(chunks, inspect = () => {}, headers = {}) {
  return new CodeWhaleRuntimeClient({ token: 'fixture-token', fetch: async (url, init) => {
    inspect(url, init);
    return new Response(new ReadableStream({ start(controller) {
      for (const chunk of chunks) controller.enqueue(new TextEncoder().encode(chunk));
      controller.close();
    } }), { headers: { 'content-type': 'text/event-stream; charset=utf-8', ...headers } });
  } });
}
const collect = async stream => { const out = []; for await (const value of stream) out.push(value); return out; };

test('thread journal reads preserve the Runtime cursor, GET, cancellation and redirect boundary', async () => {
  const signal = new AbortController().signal;
  const record = { seq: 17, previous_seq: 9, event: 'item.completed', thread_id: 't/a', timestamp: '2026-09-12T00:00:00Z', payload: {} };
  const raw = `: keepalive\r\n\r\ndata: ${JSON.stringify(record)}\r\n\r\n`;
  const client = clientFor([...raw], (url, init) => {
    assert.equal(url.pathname, '/v1/threads/t%2Fa/events');
    assert.equal(url.searchParams.get('since_seq'), '9'); assert.equal(url.searchParams.get('replay_limit'), '100');
    assert.equal(init.method, 'GET'); assert.equal(init.redirect, 'error'); assert.equal(init.signal, signal);
    assert.equal(init.headers.get('authorization'), 'Bearer fixture-token');
  });
  assert.deepEqual(await collect(client.threadEvents('t/a', { sinceSeq: 9, replayLimit: 100, signal })), [record]);
});

test('thread stream reads CR and mixed line endings across chunk boundaries', async () => {
  const records = [
    { seq: 17, event: 'item.started', thread_id: 't' },
    { seq: 18, event: 'item.completed', thread_id: 't' },
  ];
  for (const [lineEnd, blankEnd] of [['\r', '\r'], ['\n', '\r\n'], ['\r\n', '\r\n']]) {
    const raw = records.map(record =>
      `id: ${record.seq}${lineEnd}data: ${JSON.stringify(record)}${lineEnd}${blankEnd}`,
    ).join('');
    const expected = records.map(record => ({ ...record, cursor: String(record.seq) }));
    assert.deepEqual(await collect(clientFor([...raw]).threadEvents('t')), expected);
  }
});

test('thread stream accepts an exact-limit frame with a split separator', async () => {
  const limit = 2 * 1024 * 1024;
  const record = { seq: 17, event: 'item.completed', text: '' };
  const encode = (event) => `data: ${JSON.stringify(event)}`;
  record.text = 'x'.repeat(limit - encode(record).length);
  const frame = encode(record);
  for (const lineEnding of ['\n', '\r', '\r\n']) {
    assert.deepEqual(await collect(clientFor([`${frame}${lineEnding}`, lineEnding]).threadEvents('t')), [record]);
  }
  assert.deepEqual(
    await collect(clientFor([frame, '\r', '\n', '\r', '\n'], () => {}, { 'content-type': 'text/event-stream ; charset=utf-8' }).threadEvents('t')),
    [record],
  );
  await assert.rejects(collect(clientFor([`${frame} \r\n`, '\r\n']).threadEvents('t')), /size limit/);
});

test('thread stream refuses incomplete, oversized and invalid frames without emitting a partial event', async () => {
  await assert.rejects(collect(clientFor(['data: {"seq":1}']).threadEvents('t')), /inside a frame/);
  await assert.rejects(collect(clientFor(['data: ' + 'x'.repeat(2 * 1024 * 1024)]).threadEvents('t')), /size limit/);
  await assert.rejects(collect(clientFor(['data: not-json\n\n']).threadEvents('t')), SyntaxError);
});
test('thread stream rejects invalid cursor arguments and a JSON response', async () => {
  for (const sinceSeq of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1])
    await assert.rejects(collect(clientFor([]).threadEvents('t', { sinceSeq })), /safe integer/);
  const client = new CodeWhaleRuntimeClient({ fetch: async () => new Response('{}', { headers: { 'content-type': 'application/json' } }) });
  await assert.rejects(collect(client.threadEvents('t')), /not an event stream/);
});


test('thread progress is explicitly requested and remains separate from journal records at the same cursor', async () => {
  const progress = { event: 'stream.progress', state: 'live', thread_id: 't', seq: 9 };
  const client = clientFor([`data: ${JSON.stringify(progress)}\n\n`], (url) => {
    assert.equal(url.searchParams.get('progress'), 'true');
  }, { 'x-codewhale-event-progress': '1' });
  assert.deepEqual(await collect(client.threadEvents('t', { sinceSeq: 9, includeProgress: true })), [progress]);
  await assert.rejects(collect(client.threadEvents('t', { includeProgress: 'yes' })), /boolean/);
});

test('thread progress fails explicitly and closes the stream when an older Runtime does not advertise it', async () => {
  let canceled = false;
  const client = new CodeWhaleRuntimeClient({ fetch: async () => new Response(new ReadableStream({ cancel() { canceled = true; } }), { headers: { 'content-type': 'text/event-stream' } }) });
  await assert.rejects(collect(client.threadEvents('t', { includeProgress: true })), error => error.capability === 'thread_event_progress' && error.status === 501);
  assert.equal(canceled, true);
});

test('a server-ended thread stream yields its typed stream.end frame last', async () => {
  const record = { seq: 17, previous_seq: 9, event: 'item.completed', thread_id: 't', timestamp: '2026-09-12T00:00:00Z', payload: {} };
  const end = { schema_version: 1, event: 'stream.end', kind: 'stream.end', thread_id: 't', reason: 'replay_failed', last_seq: 17, retryable: true };
  const raw = `event: item.completed\nid: 17\ndata: ${JSON.stringify(record)}\n\nevent: stream.end\ndata: ${JSON.stringify(end)}\n\n`;
  const client = clientFor([raw], () => {}, { 'x-codewhale-stream-end': '1' });
  // The journal frame's SSE id becomes its cursor; stream.end carries none.
  assert.deepEqual(await collect(client.threadEvents('t', { sinceSeq: 9 })), [{ ...record, cursor: '17' }, end]);
});

test('isThreadStreamEnd distinguishes end frames from journal and progress events', async () => {
  const record = { seq: 17, event: 'future.journal.event', thread_id: 't', timestamp: '2026-09-12T00:00:00Z', payload: {} };
  const progress = { event: 'stream.progress', thread_id: 't', seq: 17, state: 'live' };
  const end = { schema_version: 1, event: 'stream.end', kind: 'stream.end', thread_id: 't', reason: 'runtime_shutdown', last_seq: 17, retryable: true };
  const raw = [record, progress, end].map(value => `data: ${JSON.stringify(value)}\n\n`).join('');
  const client = clientFor([raw], () => {}, { 'x-codewhale-event-progress': '1' });
  const events = await collect(client.threadEvents('t', { includeProgress: true }));
  assert.deepEqual(events.map(isThreadStreamEnd), [false, false, true]);
  assert.deepEqual(events.filter(isThreadStreamEnd), [end]);
});
