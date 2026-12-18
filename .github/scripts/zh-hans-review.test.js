'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const gate = require('./zh-hans-review.js');

const REPO_ROOT = path.resolve(__dirname, '..', '..');

test('isZhHansPath and filterZhHansFiles match only Simplified Chinese targets including renames', () => {
  assert.equal(gate.isZhHansPath('docs/zh_hans/GLOSSARY.md'), true);
  assert.equal(gate.isZhHansPath('docs/zh_hans/nested/GUIDE.md'), true);
  assert.equal(gate.isZhHansPath('crates/localization/locales/zh-Hans.json'), true);
  assert.equal(gate.isZhHansPath('docs/i18n/README.zh-CN.md'), true);

  assert.equal(gate.isZhHansPath('docs/GUIDE.md'), false);
  assert.equal(gate.isZhHansPath('crates/localization/locales/zh-Hant.json'), false);
  assert.equal(gate.isZhHansPath('crates/localization/locales/ja.json'), false);
  assert.equal(gate.isZhHansPath('docs/i18n/README.zh-TW.md'), false);
  assert.equal(gate.isZhHansPath('crates/tui/src/lib.rs'), false);
  assert.equal(gate.isZhHansPath(null), false);

  assert.deepEqual(
    gate.filterZhHansFiles([
      { filename: 'docs/OLD_GUIDE.md', previous_filename: 'docs/zh_hans/OLD_GUIDE.md' },
      { filename: 'crates/tui/src/lib.rs' },
    ]),
    ['docs/zh_hans/OLD_GUIDE.md'],
  );
});

test('isZhHansTranslationIssue matches zh-Hans doc/locale issues without false positives', () => {
  assert.equal(
    gate.isZhHansTranslationIssue('Fix composer wording in docs/zh_hans/GUIDE.md', ''),
    true,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Update zh-Hans.json glossary terms', ''),
    true,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('中文文档术语不统一', 'composer 被译为编辑器和输入框'),
    true,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('TUI 简体中文界面翻译建议', 'locale 词条校对'),
    true,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('zh_hans terminology mismatch', 'docs wording for account'),
    true,
  );

  assert.equal(
    gate.isZhHansTranslationIssue('启动时崩溃', 'macOS 15 打开终端闪退'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Crash on startup', 'LANG=zh_CN.UTF-8 on Ubuntu 24.04'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('TUI flicker bug', 'settings.toml has locale = "zh-Hans"'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Terminal input frozen', 'OS: Windows 11 简体中文版'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Add English glossary for Fleet', 'Document Fleet terms in English docs'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Japanese glossary', 'Add ja locale glossary doc'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('更新繁体中文翻译 zh-Hant.json', '修正繁體詞彙'),
    false,
  );
  assert.equal(
    gate.isZhHansTranslationIssue('Fix zh-TW README typo', 'docs/i18n/README.zh-TW.md'),
    false,
  );
});

test('evaluatePrGate covers non-zh PRs, reviewer-authored PRs, bypass label, and review state transitions', () => {
  const nonZh = gate.evaluatePrGate({
    author: 'contributor',
    files: [{ filename: 'docs/GUIDE.md' }],
  });
  assert.equal(nonZh.state, 'success');
  assert.equal(nonZh.needsReview, false);

  const byReviewer = gate.evaluatePrGate({
    author: 'sparkofspike',
    files: [{ filename: 'docs/zh_hans/ARCHITECTURE.md' }],
  });
  assert.equal(byReviewer.state, 'success');
  assert.equal(byReviewer.needsReview, false);
  assert.match(byReviewer.description, /SparkofSpike/);

  const bypassed = gate.evaluatePrGate({
    author: 'Hmbown',
    files: [{ filename: 'docs/zh_hans/MODES.md' }],
    labels: [{ name: 'zh-review:bypass' }],
  });
  assert.equal(bypassed.state, 'success');
  assert.equal(bypassed.needsReview, false);

  const unreviewed = gate.evaluatePrGate({
    author: 'luochen211',
    files: [{ filename: 'docs/zh_hans/INSTALL.md' }],
    reviews: [
      { id: 1, user: { login: 'someone-else' }, state: 'APPROVED', submitted_at: '2026-12-09T01:00:00Z' },
      { id: 2, user: { login: 'SparkofSpike' }, state: 'COMMENTED', submitted_at: '2026-12-09T02:00:00Z' },
    ],
  });
  assert.equal(unreviewed.state, 'pending');
  assert.equal(unreviewed.needsReview, true);

  const approvedThenCommented = gate.evaluatePrGate({
    author: 'luochen211',
    files: [{ filename: 'crates/localization/locales/zh-Hans.json' }],
    reviews: [
      { id: 10, user: { login: 'SparkofSpike' }, state: 'APPROVED', submitted_at: '2026-12-09T03:00:00Z' },
      { id: 11, user: { login: 'SparkofSpike' }, state: 'COMMENTED', submitted_at: '2026-12-09T04:00:00Z' },
    ],
  });
  assert.equal(approvedThenCommented.state, 'success');
  assert.equal(approvedThenCommented.needsReview, false);

  const approvedThenChangesRequested = gate.evaluatePrGate({
    author: 'luochen211',
    files: [{ filename: 'docs/zh_hans/MODES.md' }],
    reviews: [
      { id: 20, user: { login: 'SparkofSpike' }, state: 'APPROVED', submitted_at: '2026-12-09T03:00:00Z' },
      { id: 21, user: { login: 'SparkofSpike' }, state: 'CHANGES_REQUESTED', submitted_at: '2026-12-09T04:00:00Z' },
    ],
  });
  assert.equal(approvedThenChangesRequested.state, 'pending');
  assert.equal(approvedThenChangesRequested.needsReview, true);

  const inPlaceDismissed = gate.evaluatePrGate({
    author: 'luochen211',
    files: [{ filename: 'docs/i18n/README.zh-CN.md' }],
    reviews: [
      { id: 30, user: { login: 'SparkofSpike' }, state: 'DISMISSED', submitted_at: '2026-12-09T03:00:00Z' },
    ],
  });
  assert.equal(inPlaceDismissed.state, 'pending');

  const changesRequestedThenApproved = gate.evaluatePrGate({
    author: 'luochen211',
    files: [{ filename: 'docs/zh_hans/MODES.md' }],
    reviews: [
      { id: 40, user: { login: 'SparkofSpike' }, state: 'CHANGES_REQUESTED', submitted_at: '2026-12-09T03:00:00Z' },
      { id: 41, user: { login: 'SparkofSpike' }, state: 'APPROVED', submitted_at: '2026-12-09T05:00:00Z' },
    ],
  });
  assert.equal(changesRequestedThenApproved.state, 'success');
});

test('processPullRequest handles drafts, avoids duplicate comments and same-commit re-requests, and writes commit status', async () => {
  const calls = {
    addedLabels: [],
    requestedReviewers: [],
    comments: [],
    statuses: [],
    infos: [],
  };
  const existingComments = [];
  let currentReviews = [];
  const github = {
    paginate: async (fn) => fn(),
    rest: {
      pulls: {
        listFiles: async () => [{ filename: 'docs/zh_hans/GUIDE.md' }],
        listReviews: async () => currentReviews,
        requestReviewers: async (args) => {
          calls.requestedReviewers.push(args);
          throw new Error('Reviews may only be requested from collaborators.');
        },
      },
      issues: {
        listLabelsForRepo: async () => [
          { name: 'area:localization' },
          { name: 'lang:zh' },
        ],
        addLabels: async (args) => {
          calls.addedLabels.push(args);
        },
        listComments: async () => existingComments,
        createComment: async (args) => {
          calls.comments.push(args);
          existingComments.push({ body: args.body });
        },
      },
      repos: {
        createCommitStatus: async (args) => {
          calls.statuses.push(args);
        },
      },
    },
  };
  const context = {
    repo: { owner: 'codewhale-hq', repo: 'Codewhale' },
    payload: {},
  };
  const pr = {
    number: 8001,
    state: 'open',
    draft: true,
    html_url: 'https://github.com/codewhale-hq/Codewhale/pull/8001',
    user: { login: 'external-contributor' },
    head: { sha: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' },
    labels: [],
    requested_reviewers: [],
  };
  const core = { info: (msg) => calls.infos.push(msg) };

  const draftRun = await gate.processPullRequest({ github, context, pr, core });
  assert.equal(draftRun.state, 'pending');
  assert.equal(calls.addedLabels.length, 1);
  assert.equal(calls.requestedReviewers.length, 0);
  assert.equal(calls.comments.length, 0);
  assert.equal(calls.statuses.length, 1);

  pr.draft = false;
  pr.labels = [{ name: 'area:localization' }, { name: 'lang:zh' }];
  const readyRun = await gate.processPullRequest({ github, context, pr, core });
  assert.equal(readyRun.state, 'pending');
  assert.equal(calls.requestedReviewers.length, 1);
  assert.equal(calls.infos.length, 1);
  assert.equal(calls.comments.length, 1);
  assert.match(calls.comments[0].body, /https:\/\/github\.com\/codewhale-hq\/Codewhale\/blob\/main\/docs\/zh_hans\/GLOSSARY\.md/);

  currentReviews = [
    {
      id: 50,
      user: { login: 'SparkofSpike' },
      state: 'CHANGES_REQUESTED',
      commit_id: pr.head.sha,
      submitted_at: '2026-12-09T06:00:00Z',
    },
  ];
  await gate.processPullRequest({ github, context, pr, core });
  assert.equal(calls.requestedReviewers.length, 1);
  assert.equal(calls.comments.length, 1);

  pr.head.sha = 'dddddddddddddddddddddddddddddddddddddddd';
  await gate.processPullRequest({ github, context, pr, core });
  assert.equal(calls.requestedReviewers.length, 2);
  assert.equal(calls.comments.length, 1);
});

test('resolveTargetPrs refreshes live PR state and ignores non-succeeded signal runs', async () => {
  let fetchedNumber = null;
  const livePr = {
    number: 8010,
    state: 'open',
    head: { sha: 'eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee' },
    labels: [{ name: 'zh-review:bypass' }],
  };
  const refreshed = await gate.resolveTargetPrs({
    github: {
      rest: {
        pulls: {
          get: async ({ pull_number }) => {
            fetchedNumber = pull_number;
            return { data: livePr };
          },
        },
      },
    },
    context: {
      repo: { owner: 'codewhale-hq', repo: 'Codewhale' },
      payload: {
        pull_request: {
          number: 8010,
          state: 'open',
          head: { sha: 'stale-sha' },
          labels: [],
        },
      },
    },
  });
  assert.equal(fetchedNumber, 8010);
  assert.equal(refreshed[0].head.sha, livePr.head.sha);

  for (const jobs of [
    [{ name: 'signal', conclusion: 'skipped' }],
    [{ name: 'signal', conclusion: 'cancelled' }],
    [{ name: 'signal', conclusion: 'failure' }],
    [],
  ]) {
    const skippedGithub = {
      paginate: async () => {
        throw new Error('should not list PRs when signal job did not succeed');
      },
      rest: {
        actions: {
          listJobsForWorkflowRun: async () => ({ data: { jobs } }),
        },
        pulls: {},
      },
    };
    const result = await gate.resolveTargetPrs({
      github: skippedGithub,
      context: {
        repo: { owner: 'codewhale-hq', repo: 'Codewhale' },
        payload: { workflow_run: { id: 99, pull_requests: [], head_sha: 'deadbeef' } },
      },
    });
    assert.deepEqual(result, []);
  }

  const forkPr = {
    number: 8002,
    state: 'open',
    head: { sha: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb' },
    labels: [{ name: 'lang:zh' }],
  };
  const unrelatedPr = {
    number: 8003,
    state: 'open',
    head: { sha: 'cccccccccccccccccccccccccccccccccccccccc' },
    labels: [{ name: 'bug' }],
  };
  const activeGithub = {
    paginate: async () => [forkPr, unrelatedPr],
    rest: {
      actions: {
        listJobsForWorkflowRun: async () => ({
          data: { jobs: [{ name: 'signal', conclusion: 'success' }] },
        }),
      },
      pulls: { list: async () => [forkPr, unrelatedPr] },
    },
  };
  const bySha = await gate.resolveTargetPrs({
    github: activeGithub,
    context: {
      repo: { owner: 'codewhale-hq', repo: 'Codewhale' },
      payload: {
        workflow_run: {
          id: 100,
          pull_requests: [],
          head_sha: forkPr.head.sha,
        },
      },
    },
  });
  assert.deepEqual(
    bySha.map((pr) => pr.number),
    [8002],
  );

  const byLabelFallback = await gate.resolveTargetPrs({
    github: activeGithub,
    context: {
      repo: { owner: 'codewhale-hq', repo: 'Codewhale' },
      payload: {
        workflow_run: {
          id: 101,
          pull_requests: [],
          head_sha: '9999999999999999999999999999999999999999',
        },
      },
    },
  });
  assert.deepEqual(
    byLabelFallback.map((pr) => pr.number),
    [8002],
  );
});

test('workflow security and naming invariants hold for zh-hans-review, signal, and triage workflows', () => {
  const gateWorkflow = fs.readFileSync(
    path.join(REPO_ROOT, '.github/workflows/zh-hans-review.yml'),
    'utf8',
  );
  const signalWorkflow = fs.readFileSync(
    path.join(REPO_ROOT, '.github/workflows/zh-hans-review-signal.yml'),
    'utf8',
  );
  const triageWorkflow = fs.readFileSync(
    path.join(REPO_ROOT, '.github/workflows/triage.yml'),
    'utf8',
  );

  for (const [name, source] of [
    ['zh-hans-review.yml', gateWorkflow],
    ['triage.yml', triageWorkflow],
  ]) {
    assert.doesNotMatch(
      source,
      /ref:\s*\$\{\{[^}]*pull_request\.head/,
      `${name} must never check out untrusted PR head ref under pull_request_target`,
    );
    assert.match(source, /sparse-checkout:\s*\.github\/scripts/, `${name} must sparse-checkout only trusted base scripts`);
    assert.match(source, /persist-credentials:\s*false/, `${name} must disable persisted checkout credentials`);
    assert.doesNotMatch(source, /\$\{\{\s*secrets\./, `${name} must not read repository secrets`);
    assert.doesNotMatch(source, /REQUEST_CHANGES|state:\s*['"]closed['"]/, `${name} must never reject or close PRs`);
  }

  assert.doesNotMatch(gateWorkflow, /^\s+name:\s*zh-hans-review\s*$/m);
  assert.doesNotMatch(gateWorkflow, /^  zh-hans-review:\s*$/m);
  assert.match(gateWorkflow, /workflow_run\.conclusion == 'success'/);
  assert.match(gateWorkflow, /github\.event\.label\.name == 'zh-review:bypass'/);

  assert.match(signalWorkflow, /^permissions:\s*\{\}\s*$/m);
  assert.doesNotMatch(signalWorkflow, /actions\/checkout/);
  assert.doesNotMatch(signalWorkflow, /run:.*\$\{\{/);
  assert.match(signalWorkflow, /^\s+run:\s*\|\s*$/m);
  assert.match(signalWorkflow, /PR_NUMBER:\s*\$\{\{\s*github\.event\.pull_request\.number\s*\}\}/);
  assert.match(signalWorkflow, /github\.event\.review\.user\.login == 'SparkofSpike'/);
});
