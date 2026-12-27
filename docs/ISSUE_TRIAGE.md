# Issue Triage

Triage decides which issues are startable and how a behaviour change is
recorded. The [Agent task](../.github/ISSUE_TEMPLATE/agent-task.yml) form
describes the shape an executable issue should have, but it no longer marks
itself executable: `agent-ready` is a maintainer grant. This page covers that
gate, the regression standard, the closing standard, and the `needs-info`
lifecycle that runs alongside them.

The external forms apply `needs-triage`. The bug, feature and contribution
forms also apply `bug`, `enhancement` or `contribution`; feedback applies only
`needs-triage`. Clear `needs-triage` once the issue has a type, scope and
milestone decision.

## Label map

- Type: `bug`, `enhancement`, `documentation`, `security`, `performance`,
  `cleanup`, `question`, `duplicate`, `contribution`.
- Scope: `area:*` for the owning component, and `os:*` for platform-specific
  behaviour.
- Priority and quality: `priority:p0`, `priority:p1`, `priority:p2`,
  `release-blocker`, `accessibility`, `ux`, `reliability`, `simplification`,
  `tracking`.
- Triage state: `needs-triage`, `needs-info`, `stale`, `keep-open`, `pinned`,
  `agent-ready`, `agent-in-progress`, `needs-human`, `autonomous-ready`,
  `status:awaiting-release`.
- Use milestones for release targets. Only `release-blocker` marks a blocker.

## Startability

An issue is startable by an autonomous agent only when a maintainer has added
`agent-ready`. The Agent task form does not apply the label, so a reporter
cannot pre-authorise execution. Absence means the issue waits for triage: do
not implement it or dispatch a worker against it.

`agent-in-progress` and `needs-human` describe the state after work starts.
`autonomous-ready` remains the stronger autonomous-loop grant; whether to reuse
it, a milestone, or a maintainer comment is the maintainer's choice.

## Regressions

A behaviour change is a **regression** when all three hold:

1. the behaviour was documented — a `docs/features.toml` row, a `docs/*.md`
   statement, or a guard test;
2. it changed or disappeared; and
3. the commit did not say so.

Otherwise it is a normal change. Record a regression with the existing scale,
not a new label:

- `priority:p1` at minimum;
- `release-blocker` at a maintainer's decision;
- `priority:p0` only when data loss, security, or the release path is involved.

`release-blocker` is protected from stale cleanup, so marking one also keeps
the issue out of automated closure. Every regression should gain a positive
guard in `crates/engine/tests/behavioural_guards.rs` when the behaviour is
expressible there, so a later rename cannot invert it silently.

## Closing an issue

An issue whose body asks for a user-observable outcome may be closed when that
outcome is demonstrable — a measurement, a config showing the new value in
effect, or a transcript. "The implementation is in source" is not a closing
standard. If the requested outcome is not observable yet, leave the issue open
and say what remains.

## Stale `needs-info` cleanup

Ask for the missing reproduction details before adding `needs-info`. Check
the latest reply, release relevance and existing work before closing anything.
Keep active milestones, security reports, contributions and release blockers
out of stale cleanup. Use `keep-open` for intentionally long-lived work.

The [stale workflow](../.github/workflows/stale.yml) owns the waiting periods,
exempt labels and issue-only scope. It marks inactive `needs-info` issues
`stale` before closing them. A reply clears the warning. Review the
[current candidates](https://github.com/codewhale-hq/Codewhale/issues?q=is%3Aissue%20is%3Aopen%20label%3Aneeds-info)
against those exemptions.
