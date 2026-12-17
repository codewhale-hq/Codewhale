'use strict';

const REVIEWER = 'SparkofSpike';
const BYPASS_LABEL = 'zh-review:bypass';
const STATUS_CONTEXT = 'zh-hans-review';
const PR_COMMENT_MARKER = '<!-- codewhale:zh-hans-review-request -->';
const ISSUE_COMMENT_MARKER = '<!-- codewhale:zh-hans-issue-ping -->';
const REQUIRED_PR_LABELS = ['area:localization', 'lang:zh'];

const ZH_HANS_PATH_PATTERNS = [
  /^docs\/zh_hans\//,
  /^crates\/localization\/locales\/zh-Hans\.json$/,
  /^docs\/i18n\/README\.zh-CN\.md$/,
];

const ZH_HANS_EXPLICIT_ISSUE_RE =
  /(?:docs\/zh_hans\/?|readme\.zh-cn\.md|zh-hans\.json|中文文档|中文术语表|汉化|简体中文(?:文档|翻译|译法|术语|本地化|界面|词条)|zh[_-]hans\s+(?:doc|docs|translation|glossary|terminology|wording|locale)|zh[_-]cn\s+(?:doc|docs|readme|translation|glossary|terminology|wording))/i;

const ZH_HANS_TRANSLATION_ISSUE_RE =
  /(?:术语|翻译|译法|校对|本地化|\bglossary\b|\bterminology\b|\btranslation\b)/i;

const ZH_HANS_SIMPLIFIED_CONTEXT_RE =
  /(?:\bzh[_-]hans\b|\bzh[_-]cn\b|简体|中文)/i;

const ZH_HANS_SURFACE_CONTEXT_RE =
  /(?:文档|\bdocs?\b|\blocale\b|\btui\b|界面|词条|\breadme\b|术语)/i;

const TRADITIONAL_ONLY_ISSUE_RE =
  /(?:\bzh[_-]hant\b|\bzh[_-]tw\b|繁体|繁體|正體)/i;

function isZhHansPath(filename) {
  if (typeof filename !== 'string') return false;
  return ZH_HANS_PATH_PATTERNS.some((pattern) => pattern.test(filename));
}

function filterZhHansFiles(files) {
  if (!Array.isArray(files)) return [];
  const matched = new Set();
  for (const entry of files) {
    if (typeof entry === 'string') {
      if (isZhHansPath(entry)) matched.add(entry);
      continue;
    }
    if (!entry || typeof entry !== 'object') continue;
    if (isZhHansPath(entry.filename)) matched.add(entry.filename);
    if (isZhHansPath(entry.previous_filename)) matched.add(entry.previous_filename);
  }
  return [...matched];
}

function isZhHansTranslationIssue(title, body) {
  const combined = `${title || ''}\n${body || ''}`;
  if (ZH_HANS_EXPLICIT_ISSUE_RE.test(combined)) return true;
  if (TRADITIONAL_ONLY_ISSUE_RE.test(combined) && !ZH_HANS_SIMPLIFIED_CONTEXT_RE.test(combined)) {
    return false;
  }
  const hasSimplifiedMarker = ZH_HANS_SIMPLIFIED_CONTEXT_RE.test(combined);
  if (TRADITIONAL_ONLY_ISSUE_RE.test(combined) && !/(?:简体|\bzh[_-]hans\b|\bzh[_-]cn\b)/i.test(combined)) {
    return false;
  }
  if (!hasSimplifiedMarker) return false;
  return (
    ZH_HANS_TRANSLATION_ISSUE_RE.test(combined) &&
    ZH_HANS_SURFACE_CONTEXT_RE.test(combined)
  );
}

function hasReviewerApproval(reviews, reviewer = REVIEWER) {
  if (!Array.isArray(reviews)) return false;
  const target = reviewer.toLowerCase();
  const decisive = reviews
    .filter((review) => {
      const login = review && review.user && review.user.login;
      const state = review && review.state;
      return (
        typeof login === 'string' &&
        login.toLowerCase() === target &&
        (state === 'APPROVED' || state === 'CHANGES_REQUESTED' || state === 'DISMISSED')
      );
    })
    .sort((a, b) => {
      const timeA = Date.parse(a.submitted_at || '') || 0;
      const timeB = Date.parse(b.submitted_at || '') || 0;
      if (timeA !== timeB) return timeA - timeB;
      return (a.id || 0) - (b.id || 0);
    });
  if (decisive.length === 0) return false;
  return decisive[decisive.length - 1].state === 'APPROVED';
}

function hasReviewedCommit(reviews, headSha, reviewer = REVIEWER) {
  if (!headSha || !Array.isArray(reviews)) return false;
  const target = reviewer.toLowerCase();
  return reviews.some((review) => {
    const login = review && review.user && review.user.login;
    const state = review && review.state;
    return (
      typeof login === 'string' &&
      login.toLowerCase() === target &&
      review.commit_id === headSha &&
      (state === 'CHANGES_REQUESTED' || state === 'COMMENTED')
    );
  });
}

function evaluatePrGate({
  author,
  files,
  labels = [],
  reviews = [],
  reviewer = REVIEWER,
  bypassLabel = BYPASS_LABEL,
}) {
  const matchedFiles = filterZhHansFiles(files);
  if (matchedFiles.length === 0) {
    return {
      state: 'success',
      description: 'No Simplified Chinese doc or locale changes',
      needsReview: false,
      matchedFiles,
    };
  }
  if (typeof author === 'string' && author.toLowerCase() === reviewer.toLowerCase()) {
    return {
      state: 'success',
      description: `Authored by @${reviewer}`,
      needsReview: false,
      matchedFiles,
    };
  }
  const labelNames = new Set(
    labels
      .map((label) => (typeof label === 'string' ? label : label && label.name))
      .filter((name) => typeof name === 'string')
      .map((name) => name.toLowerCase()),
  );
  if (labelNames.has(bypassLabel.toLowerCase())) {
    return {
      state: 'success',
      description: `Bypassed via ${bypassLabel} label`,
      needsReview: false,
      matchedFiles,
    };
  }
  if (hasReviewerApproval(reviews, reviewer)) {
    return {
      state: 'success',
      description: `Approved by @${reviewer}`,
      needsReview: false,
      matchedFiles,
    };
  }
  return {
    state: 'pending',
    description: `Waiting for @${reviewer} review on zh-Hans docs/locale`,
    needsReview: true,
    matchedFiles,
  };
}

function glossaryUrl(owner = 'codewhale-hq', repo = 'Codewhale') {
  return `https://github.com/${owner}/${repo}/blob/main/docs/zh_hans/GLOSSARY.md`;
}

function buildReviewRequestComment(matchedFiles, { owner, repo, reviewer = REVIEWER } = {}) {
  const preview = matchedFiles.slice(0, 5).map((file) => `- \`${file}\``);
  if (matchedFiles.length > 5) {
    preview.push(`- ...and ${matchedFiles.length - 5} more`);
  }
  const glossary = glossaryUrl(owner, repo);
  return [
    PR_COMMENT_MARKER,
    `@${reviewer} This PR updates Simplified Chinese documentation or locale strings and is waiting for your terminology review (see [\`docs/zh_hans/GLOSSARY.md\`](${glossary})):`,
    '',
    ...preview,
    '',
    `Once you submit an **Approve** review, the \`${STATUS_CONTEXT}\` check will turn green automatically. Maintainers can add \`${BYPASS_LABEL}\` if an urgent override is needed.`,
  ].join('\n');
}

function buildIssuePingComment({ owner, repo, reviewer = REVIEWER } = {}) {
  const glossary = glossaryUrl(owner, repo);
  return [
    ISSUE_COMMENT_MARKER,
    `@${reviewer} Flagging this Simplified Chinese documentation/localization issue for your review and terminology input (see [\`docs/zh_hans/GLOSSARY.md\`](${glossary})).`,
  ].join('\n');
}

async function ensureLabels({ github, owner, repo, issueNumber, currentLabels, wantedLabels }) {
  const existingOnItem = new Set(
    (currentLabels || [])
      .map((label) => (typeof label === 'string' ? label : label && label.name))
      .filter(Boolean),
  );
  const missing = wantedLabels.filter((name) => !existingOnItem.has(name));
  if (missing.length === 0) return [];
  const repoLabels = await github.paginate(github.rest.issues.listLabelsForRepo, {
    owner,
    repo,
    per_page: 100,
  });
  const repoLabelNames = new Set(repoLabels.map((label) => label.name));
  const toAdd = missing.filter((name) => repoLabelNames.has(name));
  if (toAdd.length === 0) return [];
  await github.rest.issues.addLabels({
    owner,
    repo,
    issue_number: issueNumber,
    labels: toAdd,
  });
  return toAdd;
}

async function ensureMarkerComment({ github, owner, repo, issueNumber, marker, body }) {
  const comments = await github.paginate(github.rest.issues.listComments, {
    owner,
    repo,
    issue_number: issueNumber,
    per_page: 100,
  });
  if (comments.some((comment) => typeof comment.body === 'string' && comment.body.includes(marker))) {
    return false;
  }
  await github.rest.issues.createComment({
    owner,
    repo,
    issue_number: issueNumber,
    body,
  });
  return true;
}

async function shouldSkipSignalRun({ github, owner, repo, runId }) {
  if (!runId || !github.rest.actions || typeof github.rest.actions.listJobsForWorkflowRun !== 'function') {
    return false;
  }
  const { data } = await github.rest.actions.listJobsForWorkflowRun({
    owner,
    repo,
    run_id: runId,
    per_page: 20,
  });
  const jobs = (data && data.jobs) || [];
  return !jobs.some((job) => job.conclusion === 'success');
}

async function resolveTargetPrs({ github, context }) {
  const { owner, repo } = context.repo;
  if (context.payload && context.payload.pull_request && context.payload.pull_request.number) {
    if (github.rest.pulls && typeof github.rest.pulls.get === 'function') {
      const { data } = await github.rest.pulls.get({
        owner,
        repo,
        pull_number: context.payload.pull_request.number,
      });
      return [data];
    }
    return [context.payload.pull_request];
  }
  const inputNumber =
    context.payload &&
    context.payload.inputs &&
    Number.parseInt(String(context.payload.inputs.pull_number || ''), 10);
  if (Number.isInteger(inputNumber) && inputNumber > 0) {
    const { data } = await github.rest.pulls.get({
      owner,
      repo,
      pull_number: inputNumber,
    });
    return [data];
  }
  const workflowRun = context.payload && context.payload.workflow_run;
  if (!workflowRun) return [];
  if (await shouldSkipSignalRun({ github, owner, repo, runId: workflowRun.id })) {
    return [];
  }
  if (Array.isArray(workflowRun.pull_requests) && workflowRun.pull_requests.length > 0) {
    const prs = [];
    for (const stub of workflowRun.pull_requests) {
      if (!stub || !stub.number) continue;
      const { data } = await github.rest.pulls.get({
        owner,
        repo,
        pull_number: stub.number,
      });
      prs.push(data);
    }
    if (prs.length > 0) return prs;
  }
  const openPrs = await github.paginate(github.rest.pulls.list, {
    owner,
    repo,
    state: 'open',
    per_page: 100,
  });
  if (workflowRun.head_sha) {
    const bySha = openPrs.filter((pr) => pr.head && pr.head.sha === workflowRun.head_sha);
    if (bySha.length > 0) return bySha;
  }
  return openPrs.filter((pr) =>
    (pr.labels || []).some((label) => {
      const name = typeof label === 'string' ? label : label && label.name;
      return name === 'lang:zh' || name === 'area:localization';
    }),
  );
}

async function processPullRequest({ github, context, pr, core }) {
  if (!pr || pr.state !== 'open' || !pr.head || !pr.head.sha) {
    return null;
  }
  const { owner, repo } = context.repo;
  const files = await github.paginate(github.rest.pulls.listFiles, {
    owner,
    repo,
    pull_number: pr.number,
    per_page: 100,
  });
  const reviews = await github.paginate(github.rest.pulls.listReviews, {
    owner,
    repo,
    pull_number: pr.number,
    per_page: 100,
  });
  const decision = evaluatePrGate({
    author: pr.user && pr.user.login,
    files,
    labels: pr.labels || [],
    reviews,
  });

  if (decision.matchedFiles.length > 0) {
    await ensureLabels({
      github,
      owner,
      repo,
      issueNumber: pr.number,
      currentLabels: pr.labels || [],
      wantedLabels: REQUIRED_PR_LABELS,
    });
  }

  if (decision.needsReview && !pr.draft) {
    const alreadyRequested = (pr.requested_reviewers || []).some(
      (user) => user && typeof user.login === 'string' && user.login.toLowerCase() === REVIEWER.toLowerCase(),
    );
    const alreadyReviewedHead = hasReviewedCommit(reviews, pr.head.sha, REVIEWER);
    if (!alreadyRequested && !alreadyReviewedHead) {
      try {
        await github.rest.pulls.requestReviewers({
          owner,
          repo,
          pull_number: pr.number,
          reviewers: [REVIEWER],
        });
      } catch (error) {
        if (core && typeof core.info === 'function') {
          core.info(`Could not request @${REVIEWER} natively yet: ${error.message}`);
        }
      }
    }
    await ensureMarkerComment({
      github,
      owner,
      repo,
      issueNumber: pr.number,
      marker: PR_COMMENT_MARKER,
      body: buildReviewRequestComment(decision.matchedFiles, { owner, repo }),
    });
  }

  await github.rest.repos.createCommitStatus({
    owner,
    repo,
    sha: pr.head.sha,
    state: decision.state,
    context: STATUS_CONTEXT,
    description: decision.description,
    target_url: pr.html_url,
  });

  return { pullNumber: pr.number, ...decision };
}

async function run({ github, context, core }) {
  const prs = await resolveTargetPrs({ github, context });
  const results = [];
  for (const pr of prs) {
    const outcome = await processPullRequest({ github, context, pr, core });
    if (outcome) results.push(outcome);
  }
  return results;
}

module.exports = {
  REVIEWER,
  BYPASS_LABEL,
  STATUS_CONTEXT,
  PR_COMMENT_MARKER,
  ISSUE_COMMENT_MARKER,
  REQUIRED_PR_LABELS,
  ZH_HANS_PATH_PATTERNS,
  isZhHansPath,
  filterZhHansFiles,
  isZhHansTranslationIssue,
  hasReviewerApproval,
  hasReviewedCommit,
  evaluatePrGate,
  glossaryUrl,
  buildReviewRequestComment,
  buildIssuePingComment,
  ensureLabels,
  ensureMarkerComment,
  shouldSkipSignalRun,
  resolveTargetPrs,
  processPullRequest,
  run,
};
