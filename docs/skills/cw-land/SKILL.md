---
name: cw-land
description: "Use when turning verified Codewhale work into commits on main and pushing them, or landing contributed work: staging only your paths, the pre-push drift checks, preserving contributor credit, and honoring the gate artifact before merging."
---

# cw-land

Verified work still has to land without stepping on other writers, losing
contributor credit, or merging past a gate that has not actually passed. This
stage is about the boundary between "it works" and "it is in `main`" — and about
which of those steps you are allowed to take.

Stage 5 of the loop: [cw-orient](../cw-orient/SKILL.md) →
[cw-slice](../cw-slice/SKILL.md) → [cw-gates](../cw-gates/SKILL.md) →
[cw-dogfood](../cw-dogfood/SKILL.md) → **land** →
[cw-handoff](../cw-handoff/SKILL.md).

## When to use

- The change is verified and needs to become a commit on `main`.
- You are landing a Contribution issue, a contributor's branch or patch, or a
  pull request someone opened.
- You are about to land something behind a required gate.

## Workflow

1. **Land on `main`.** `AGENTS.md` owns this: work in your own short-lived
   worktree, rebase onto `origin/main`, push `HEAD:main`, then remove the
   worktree. No maintainer PR branches, nested clones or integration lanes.
   In a shared checkout, partition by file, check
   `git status` before staging, stage only your paths (never `git add -A`),
   and retry a commit that fails on `index.lock`. Push verified `main`
   directly. Every push to `main` starts full hosted CI on that commit through
   the landing gate (`main-landing.yml`) unless that exact commit already has
   a green full `ci.yml` run, usually from its `ci/*` branch: never add
   `[skip ci]`, watch the run and repair what it finds.

2. **Commit narrow and build-green.** One coherent change per commit; the tree
   builds at every commit. Put the real verification in the message — actual
   pass/fail counts, not "tests pass". Every commit that changes a default,
   limit, or rendered block states the previous value (`Behaviour: <old> ->
   <new>`); a commit that does not change behaviour says
   `No-behaviour-change: <why>`. `scripts/check-behaviour-line.py` reads the
   push range in preflight and warns; it does not block the push.

   Before every push, run the cheap drift checks that have turned a green
   `main` red most often. They take seconds:
   ```bash
   cargo fmt --all -- --check
   bash scripts/release/check-versions.sh
   ```
   The runtime-contract budget checker starts a native Cargo build by default;
   it is not a cheap drift check. Use an applicable existing measurement with
   `--receipt`, or run a new measurement through the required build-lock and
   SSD cache workflow when the changed contract or final validation needs it.
   Add the one that matches what you touched: `check-tui-locale-parity.py`
   and `check-tui-product-vocabulary.sh` (locale strings),
   `check-dead-code-budget.py` (`#[allow(dead_code)]`),
   `check-blocking-calls-budget.py` (async code),
   `check-readme-translations.py` and `check-readme-locales.sh` (READMEs),
   `node web/scripts/derive-facts.mjs && node web/scripts/check-facts.mjs`
   (public facts and agent docs, which embed the docs), and
   `node web/scripts/check-runtime-routes.mjs --write` (a Runtime API route
   added or removed). Regenerate those two files after every rebase or
   cherry-pick, even a clean one: git can merge `docs/RUNTIME_ROUTES.md`
   wrongly with no conflict marker.

   **Record it in the same commit.** A user-visible change, usually a `feat`
   or `fix` but also user docs, help text, defaults or security behavior,
   carries its line at the top of the matching `[Unreleased]` section (Added,
   Changed or Fixed): what changed for the user, what is still unproved,
   `(#N)` for a public issue or PR (never an internal tracker id), and for
   reported or contributed work `Thanks [@handle](https://github.com/handle)`.
   Tests, CI, refactors and internal docs need no line. Work by someone outside the maintainers also goes on the
   three credit surfaces in that commit: the CHANGELOG `### Contributors`
   block, `docs/CONTRIBUTORS.md`, and `UNRELEASED_CONTRIBUTORS` in
   `web/lib/release-credits.ts`. Before the push:
   ```bash
   sh scripts/sync-changelog.sh                 # regenerates crates/tui/CHANGELOG.md
   python3 scripts/check-contributor-credit.py  # since the last tag
   git log --format='%h %s' "$(git log -1 --format=%H -- CHANGELOG.md)"..HEAD | grep -E '^[0-9a-f]+ (feat|fix)'
   ```
   The last command must print nothing for commits you are landing.
   `check-feature-release-notes.sh` covers only issue-linked `feat` commits;
   fixes slip past it. A catch-up "changelog: record landed work" commit is
   the failure this step prevents, not the routine.

3. **Preserve credit mechanically, not just politely.** GitHub's contributor
   count takes commit authors and the `Co-authored-by` trailers in a commit's
   final trailer block, and only addresses linked to the account. It reads
   neither `.github/AUTHOR_MAP` nor `.mailmap`. This step is the single owner of
   credit mechanics; other skills link here.

   The contributor's diff lands, so they are the author:
   ```text
   git commit --author="Name <ID+handle@users.noreply.github.com>" ...

   Integrated from #N by @handle
   Closes #N

   Co-authored-by: <maintainer or agent identity>
   ```
   Their design, reproduction or prototype is adapted or rebuilt, so they are a
   co-author:
   ```text
   Integrated from #N by @handle
   Refs #N

   Co-authored-by: Name <ID+handle@users.noreply.github.com>
   Co-authored-by: <maintainer or agent identity>
   ```
   - Default to authorship when their diff lands. A clean cherry-pick keeps the
     author by itself.
   - Keep the shape: the `Integrated from` and `Closes`/`Refs` lines in a body
     paragraph, one blank line, then the trailers together with nothing after
     them. Trailers that share a paragraph with other lines are not parsed.
   - One `Integrated from` line per person, at the start of its line, with
     nothing after the handle. For a pull request write
     `Integrated from PR #N by @handle`.
   - Resolve the address from `.github/AUTHOR_MAP`, else
     `gh api users/<handle> --jq '"\(.id)+\(.login)@users.noreply.github.com"'`,
     and add the missing `AUTHOR_MAP` row in the same commit: the check credits a
     noreply address only when its id matches that file.
   - `Closes #N` only when the issue is fully delivered; `Refs #N` when anything
     was left out, and always for a pull request. A push to `ci/*` closes
     nothing; the keyword acts when the commit reaches `main`.
   - `check-contributor-credit.py` flags an `Integrated from` handle who is
     neither author nor co-author, a line outside that grammar, a trailer GitHub
     cannot parse, and a noreply id that belongs to someone else. A later commit
     with the right trailer restores credit when history cannot change.

   Give humans their credit; don't spend time scrubbing tool trailers.

4. **Landing someone else's work: their time is more expensive than ours.**
   Work arrives as a Contribution issue (`label:contribution`), sometimes as a
   pull request. Never ask for a rebase around our churn.

   1. **Read the whole diff before anything reaches this repository**, against
      its merge base:
      ```bash
      git diff $(git merge-base origin/main <ref>)..<ref>
      ```
      Never push a contributor ref unreviewed to this repository: a default
      full `ci.yml` dispatch can run on the founder's Mac. Include `build.rs`,
      proc macros, `Cargo.toml` and `Cargo.lock`, `package.json` scripts,
      `.github/**`, `scripts/**` and tests. Never carry over contributor workflow
      files without a separate review. Confidential security reports stay local.
      Keep the repository's approval requirement for outside contributors' fork
      workflow runs.
   2. **Account for intent.** Map every behavior and edge case to Kept, Adapted
      or Not included. When something would be adapted or left out, post the map
      on the issue before landing and invite correction; do not wait for approval
      indefinitely. Public posts follow the current communication authority.
   3. **Integrate onto current `main`.** Re-apply what they added instead of
      hand-merging two large sides. Conflicts that split mid-function do not
      resolve by keeping both sides: take one side whole, then re-insert the other
      side's additions at their original anchor. Reuse what exists, carry their
      regression test, and add the CHANGELOG line and credit surfaces.
   4. **Verify on the exact SHA.** Push your reviewed commit to a `ci/*` branch.
      The first dispatch that contains external code uses hosted runners:
      ```bash
      gh workflow run ci.yml --ref ci/<task> \
        -f expected_sha="$(git rev-parse HEAD)" -f macos_runner=hosted
      ```
      Bot pull requests (Dependabot, the catalog refresh, the release record) are
      dispatched the same way on their own branch, or batched into a `ci/*`
      branch. Do not merge one on a SHA that has not run.
   5. **Fast-forward `main`, then close by hand where the keyword did not.** Draft
      one specific note:
      ```text
      Landed in <sha>. Thank you @<handle> for <one specific thing they got right>.

      <One or two sentences on what landed.>
      - Kept: <behaviors and tests taken directly>
      - Adapted: <what changed and why, or None>
      - Not included: <what was left out and its tracking issue, or None>

      Credited as <author or co-author> on the commit, in CHANGELOG.md and in
      docs/CONTRIBUTORS.md. It is on main and not yet released; please tell us if
      anything behaves differently on your setup.
      ```
      A pull request is never closed by a keyword or a bot.

5. **Merging under a gate.** `AGENTS.md` ("Merging under a gate") owns this:
   the artifact must literally say PASS, the review thread outranks the check
   rollup, and ambiguity blocks the landing — never the reverse.

## Red flags / don't

- Don't tag, create a release, publish, or deploy without explicit
  authorization. Pushing verified `main` is allowed; it is none of those.
- Don't rewrite published history, retag a release, or force-push a shared ref.
- Don't commit `AGENTS.md` / `CLAUDE.md` operator controls that live outside the
  product repository into a public repo.
- Don't stage another writer's dirty files to get a clean commit.
- Don't merge on a green rollup alone when a review thread has open findings.
- Don't land or close from a title or label — review the code, tests, comments,
  and checks.
- Don't add another legacy call site for convenience once a replacement
  architecture is adopted. Declared migrations are one-way.
- Don't leave new enforcement live: keep it dry-run/advisory unless approved.

## Output

- Commit SHAs, the paths committed, the drift checks run, and the resulting
  `origin/main` SHA.
- The credit trailers applied and to whom.
- The CHANGELOG line and credit-surface entries added, or why none was owed.
- The Linear/GitHub status written after the push, or why none was owed.
- The gate artifact's literal verdict at merge time, if a gate applies.
- Exactly which public actions you took, and which you deliberately did not.
