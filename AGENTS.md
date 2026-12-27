# Working on the Codewhale Engine

The Engine owns agent turns, model requests and sessions. Start with the
[architecture](docs/ARCHITECTURE.md) and the nearest scoped `AGENTS.md` for
the files you are changing. [CONTRIBUTING.md](CONTRIBUTING.md) covers local
setup, issue and patch submission, and maintainer responsibilities.

[Project invariants](.codewhale/constitution.json) cover the tool catalog,
replay and verification. Scoped guides supplement these rules within their
directories. Where a directory has no guide, follow its nearest ancestor.

## Working rules

- Trace the user-facing behavior to its owner and check existing callers before
  choosing an implementation. Reuse an existing path when it fits. Preserve
  trust-boundary checks, accessibility, data integrity and external compatibility.
- Maintainers work in a short-lived worktree from current `origin/main`. Check
  `git status` and `git worktree list` for overlapping work. Coordinate with
  active writers, preserve local changes and stage only your paths or hunks.
  Keep credentials, private infrastructure details and build output out of Git.
- For a local-only task keep source, diffs and checks offline. Report any
  verification that requires external access. Follow the repository's
  [security reporting route](.github/SECURITY.md) for confidential findings.
- Implement first, then run existing checks. Add a regression test for a bug or
  component contract when existing coverage misses it. Put rationale in the
  commit message. Add no new code comments and correct any made stale by the change.
- Keep hand-written source files under 4000 lines; oversized files listed in
  `scripts/check-file-size-budget.json` may shrink but never grow. Split along a
  real seam instead of raising a budget (`scripts/check-file-size-budget.py`).
- Public naming is **Codewhale**. Migrate compatibility identifiers, storage keys
  and protocols explicitly. Providers and models remain first-class choices.

## Current contracts

| When changing | Contract and owner |
| --- | --- |
| Agent turns and delegation | `Engine::run_turn` owns execution. The model-facing delegation tool is `agent`. Changes to turn ownership must update the [single-loop guard](crates/core/tests/single_turn_loop.rs). |
| Prompts and session context | [BASE_PROMPT](crates/engine/src/prompts/text.rs) is the sole base prompt. Keep the session-pinned system prompt and tool catalog stable. Append changing context as user-role history. See [prompt caching](docs/CACHE.md). |
| Logging and replay | Record every model-visible input as a session event so the request can be reconstructed. Live presentation must agree with the persisted record. |
| Configuration and async work | Report invalid configuration as soon as it can be resolved. Use async I/O on Tokio, or move blocking work to a blocking worker or dedicated thread. |
| Commands, providers and feature flags | Update the [feature registry](docs/features.toml) in the same change. Maintainers add a `changes/<slug>.md` [changelog fragment](CONTRIBUTING.md#changelog-fragments) for user-visible changes instead of editing `CHANGELOG.md`. |
| Existing behavior | Review the [behavioral guards](crates/engine/tests/behavioural_guards.rs). Change a guard with the promise it represents. The [triage guide](docs/ISSUE_TRIAGE.md) defines regressions. |
| Simplified Chinese docs and locale | Follow [docs/zh_hans/GLOSSARY.md](docs/zh_hans/GLOSSARY.md) when editing `docs/zh_hans/`, `crates/localization/locales/zh-Hans.json`, or `docs/i18n/README.zh-CN.md`. PRs touching these paths request `@SparkofSpike` via the `zh-hans-review` commit status and wait for his approval before merging unless a maintainer explicitly adds `zh-review:bypass` (for first-time fork PRs where GitHub holds `zh-hans-review-signal.yml`, approve that signal run or dispatch `zh-hans-review.yml` with `pull_number`). |

## Before starting an issue

Read its comments, assignees and linked pull requests. If a contributor has
claimed it, leave the work to them and offer a review instead, unless a
maintainer says otherwise after seeing the claim.

## Claiming a test passed

Use `scripts/dev-test.sh <area-or-path> [filter]` to select a focused Rust
check. Confirm it ran the intended tests and report the actual counts, failures
and source revision. A filter can match zero tests and exit successfully.
Check the normal product entry point when the claim concerns visible behavior.
Record installed, provider and release results only when observed.
See [build performance](docs/BUILD_PERFORMANCE.md) and [pre-push verification](CONTRIBUTING.md#pre-push-verification).

## Landing a change

Follow [how maintainers ship](CONTRIBUTING.md#how-maintainers-ship). Check the
current branch, CI and release state directly. Run the [landing checks](.github/workflows/main-landing.yml),
resolve review findings and verify required CI and acceptance records for the
exact commit before advancing `main`. A changed base needs fresh verification.
Preserve shared history. Signing, tags, publishing, deployments and destructive
cleanup require separate authority.

## Landing other people's work

Follow the [contribution process](CONTRIBUTING.md#how-your-contribution-lands)
and [triage guide](docs/ISSUE_TRIAGE.md#startability). Review the full diff
before pushing or dispatching it. Use `macos_runner=hosted` for the first run
of external code. Never run untrusted code with `pull_request_target`.
Maintainers decide what to accept. Automation must never reject, block, mark
unapproved or close a contribution.

Keep an accepted PR's head as a merge parent. For issues and adapted patches,
record `Integrated from #N by @handle` per person and use the GitHub-linked
address from [.github/AUTHOR_MAP](.github/AUTHOR_MAP) for authorship or a
final-block `Co-authored-by` trailer. Reserve `Closes #N` for fully delivered
issues. Report adaptations and omissions before landing, then thank the
contributor with the commit and release status.
