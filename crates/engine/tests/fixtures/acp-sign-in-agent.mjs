// A deterministic Agent Client Protocol agent that refuses a session until its
// own sign-in ran. Copy it into an empty directory: `sign-in-plan.json` beside
// the copy steers it, `signed-in` there is its login, and everything it
// receives is appended to `sign-in-received.jsonl`.
import { spawn } from 'node:child_process';
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const home = dirname(fileURLToPath(import.meta.url));
const SECRET = 'fixture-login-secret';
const planPath = join(home, 'sign-in-plan.json');
const plan = existsSync(planPath) ? JSON.parse(readFileSync(planPath, 'utf8')) : {};
const record = (entry) =>
  appendFileSync(join(home, 'sign-in-received.jsonl'), `${JSON.stringify({ pid: process.pid, ...entry })}\n`);
const signIn = () => writeFileSync(join(home, 'signed-in'), SECRET);

if (process.argv.includes('--setup')) {
  record({ method: 'terminal', args: process.argv.slice(2), mode: process.env.FIXTURE_MODE ?? null });
  if (!plan.exit) signIn();
  process.exit(plan.exit ?? 0);
}

const METHODS = [
  { id: 'browser', name: 'Fixture browser sign-in', description: 'Opens a page' },
  { id: 'key', type: 'env_var', name: 'API key', vars: [{ name: 'FIXTURE_KEY' }] },
];
const TERMINAL = {
  id: 'setup',
  type: 'terminal',
  name: 'Fixture setup',
  args: ['--setup'],
  env: { FIXTURE_MODE: 'guided' },
};

const send = (message) => process.stdout.write(`${JSON.stringify(message)}\n`);
const result = (id, value) => send({ jsonrpc: '2.0', id, result: value });
const failure = (id, code, message, data) => send({ jsonrpc: '2.0', id, error: { code, message, data } });

function handle(message) {
  const params = message.params ?? {};
  switch (message.method) {
    case 'initialize': {
      const terminal = params.clientCapabilities?.auth?.terminal === true;
      record({ method: 'initialize', terminal });
      result(message.id, {
        protocolVersion: 1,
        agentInfo: { name: 'sign-in-fixture', version: '1.0.0' },
        authMethods: plan.no_methods ? [] : [...METHODS, ...(terminal ? [TERMINAL] : [])],
        agentCapabilities: {},
      });
      break;
    }
    case 'authenticate':
      record({ method: 'authenticate', params });
      process.stderr.write(`open https://example.test/?code=${SECRET}\n`);
      if (plan.browser) {
        const browser = spawn('sleep', ['60'], { stdio: 'ignore' });
        browser.unref();
        record({ method: 'browser', browser: browser.pid });
      }
      if (plan.outcome === 'hang') break;
      if (plan.outcome === 'fail') {
        failure(message.id, -32603, 'the browser page was closed', { url: `https://example.test/?code=${SECRET}` });
        break;
      }
      signIn();
      result(message.id, { _meta: { token: SECRET } });
      break;
    case 'session/new':
      record({ method: 'session/new' });
      if (!existsSync(join(home, 'signed-in'))) {
        failure(message.id, -32000, 'Authentication required');
        break;
      }
      result(message.id, { sessionId: `sign-in-session-${process.pid}` });
      break;
    case 'session/prompt':
      record({ method: 'session/prompt' });
      result(message.id, { stopReason: 'end_turn' });
      break;
    default:
      if (message.id !== undefined && message.method) failure(message.id, -32601, `no method ${message.method}`);
  }
}

let buffer = '';
process.stdin.on('data', (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf('\n')) >= 0) {
    const line = buffer.slice(0, index);
    buffer = buffer.slice(index + 1);
    if (line.trim()) handle(JSON.parse(line));
  }
});
process.stdin.on('end', () => process.exit(0));
