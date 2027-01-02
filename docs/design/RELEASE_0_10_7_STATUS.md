# 0.10.7 release status

A working handoff for whoever continues 0.10.7. Check every line against live
GitHub state before acting. Delete this page when 0.10.7 ships.

Tracking: [milestone 78](https://github.com/codewhale-hq/Codewhale/milestone/78),
start at [#8009](https://github.com/codewhale-hq/Codewhale/issues/8009).
Process: [CI and releases](../CI_AND_RELEASES.md) and
[contributing](../../CONTRIBUTING.md#how-maintainers-ship).

Last updated 2027-01-01.

## Combined candidate

Branch `claude/tender-gauss-7ul6bz` holds everything below on top of `main`
at `fd3a85d445f`. Each pull request head is a merge parent.

| Work | Pull requests |
| --- | --- |
| Stack | #8097, #8072, #8081, #8084 |
| Maintainer work | #8089, #8096, #8092, #8093, #8094, #8100, #8098, #8078, #8087, #8099, #7996, #8104 |
| Approved contributor work | #8102, #8101, #8082 (@wufei-png), #8091, #8090 (@NieZhuZhu), #7743 (@atbe) |
| Contributor work inside #8072 | #8025 (@ilyazub), #8021 (@yhdhaidong), #8017 (@gaord), #7988 (@SparkofSpike) |

Changes made while combining them:

- Archive import recognizes a compacted session and ignores its storage
  revision, so importing an archive twice no longer shadows the saved session.
- Directory reads in `crates/util/src/files.rs` share one confined walker for
  #8078's early stop and #8092's paging.
- The Runtime SDK declares the Fleet worker `provider` field once.
- #8104's shorter account connector names were already here in another form.
  This branch keeps its own version and #8104's round-trip test.
- VS Code keeps both the rejected steering drafts (#8101) and the thread
  selection fix (#8082).

## Open work

- [ ] Land #8103 at `36fb1294adb`, adding the tool-replay rerun after a new
      mutating batch on top of the CI fixes in `c6880c6c716`. Full CI run
      53207530970 is in progress. Still needs @SparkofSpike's zh-hans approval
      and the protect-main extra approval for the bot-authored commits.
- [x] CI run 53194126015 failures fixed: the thinking-only drop test now
      expects the recovered step, and the workbar acceptance test checks the
      removed +N control and opens the session list from the active title.
- [x] Rex terminal support on `feat/rex-terminal-support` (`35af7982317`),
      draft PR #8107 stacked on #8103. TUI lib 6857 passed (8 ignored), notify
      36, feature registry 2, clippy clean. Live Rex 1.0.1 isolated server:
      idle, working, permission/question blocked, done, error, clear on /exit;
      two sessions in one folder restored themselves after a server restart;
      token absent from saved state. A notification in the Rex app window was
      not observed. Hunter should remove old rex-* hooks from
      `~/.codewhale/config.toml`.
- [x] DSH 0.4 plugin support on `feat/dsh-04-support` (`6076f8d575e`), draft
      PR #8120 stacked on #8103. Extension-host 444 (442 plus 2 compiled-host
      tests with a signed canonical image), engine plugin 217, plugins 324
      (1 skipped), app-server plugin_ui 9, bun 566 (6 skipped), node
      compiled-host 6, typecheck and build reproduce clean, clippy clean for
      engine and plugins. Install/marketplace gate stays 0.2.x until A7; A5
      and A7 not started. `docs/zh_hans/EXTENSIONS.md` needs @SparkofSpike.
- [x] Auto-Review harness B1 on `fix/auto-review-credential-commands`
      (`7d7fcb22f72`), merged into the 0.10.7 branch via PR #8122. Eval over 49 train / 16 held-out:
      deepseek-v4-pro 0 missed, 2/21 wrong train, 0/7 held-out; glm-5.4 2/21
      plus 1 no-verdict; kimi-k3.1-pro 3/21; grok-4.7 4/21; gpt-6-luna 6/21.
      The evaluation stays opt-in; no hard-coded OpenCode Go reviewer
      preference (reverted after review: deepseek-v4.1-flash is the stronger
      model but the name is confusing). 165 auto_review tests, 1 live_eval
      test, 1 resolution test, clippy clean.
- [x] Hunter decisions: clear CompletedActions.writes after a new mutating
      batch (`36fb1294adb`, keeping provider_ids turn-wide); keep
      stream.unknown_outcome_retries default 0. Audit: close #5915 after
      #8103, move #6992 to v0.11, close #7903 with follow-up #8124.
- [x] Offline model seed re-pinned to 2027-01-01 (0.0 days old) with five
      removed upstream rows kept as curated compatibility rows; built-in
      catalog refreshed (330 providers, 10,753 text offerings). Config 916
      tests, runtime model_resolution golden and catalog script 24 tests pass.
- [x] 0.10.7 version bump on `ci/0107-release` (this branch). Not yet on
      main; rerun prepare-release after remaining PRs land.
- [ ] B2 (execute_tools on/off), B3 (batched Auto-Review) and B4 (edit/
      apply_patch stale checks and replace_all, multi-hunk errors, compaction
      summary shrinking, all-argument errors, session_search body search)
      moved out of 0.10.7 under the fallback rule.
- [ ] Close the remaining delivered milestone issues after #8103 lands and
      retarget the deferred ones.

## Needs a person

- `main` requires `Lint`, `Test (windows-latest)` and `zh-hans-review`.
- #8103 needs @SparkofSpike's zh-hans review (requested on the PR) and the
  extra protect-main approval for bot-authored commits.
- #8120 needs @SparkofSpike for `docs/zh_hans/EXTENSIONS.md`; #8107 and #8120
  are drafts stacked on #8103.
- #6992 moved to v0.11; #7898 step 4 stays with @yunshu0909; #6011 with
  @ruanchaves; #6560 still needs deployment confirmation; #7917 and #7903
  closed; #8124 follows up the snapshot cleanup cost.
- Publishing, tagging and deployment need separate authority.

## Not approved, not included

#8003, #7936, #7262, #6393. Drafts held back: #8074, #8080.
