import test from 'node:test';
import assert from 'node:assert/strict';
import { classifyAudit } from './audit-dependencies.mjs';

function report(vulnerabilities = {}) {
  return { vulnerabilities, metadata: { vulnerabilities: { total: Object.keys(vulnerabilities).length } } };
}

test('a clean audit passes and every reported finding blocks', () => {
  assert.deepEqual(classifyAudit(report()), { upstreamFindings: 0, blocked: [] });
  const verdict = classifyAudit(report({ braces: { via: [{ name: 'braces', url: 'https://github.com/advisories/x' }] }, micromatch: { via: ['braces'] } }));
  assert.equal(verdict.upstreamFindings, 2);
  assert.deepEqual(verdict.blocked, ['braces', 'micromatch']);
});

test('missing or inconsistent audit data cannot pass', () => {
  assert.throws(() => classifyAudit({ error: { message: 'registry unavailable' } }), /Incomplete/);
  const mismatch = report(); mismatch.metadata.vulnerabilities.total++;
  assert.throws(() => classifyAudit(mismatch), /count mismatch/);
});
