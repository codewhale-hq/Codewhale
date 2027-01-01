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

- [ ] Full CI on the exact candidate commit. Run 53182887542 covers the older
      `516fa339f`. Windows shards 2 and 3 and Ubuntu shard 3 fail there on the
      same two tests: a duplicate Inference.net pricing entry and a miscounted
      stop check in the retention test. Both are fixed in later commits, which
      need their own run.
- [x] Local macOS run of the full `codewhale-config`, `codewhale-app-server`
      and `codewhale-engine` suites at `45a9241b9`: exit code 0. Nextest hid the
      pass count, so none is recorded.
- [x] Horizontal workbars no longer show a `+N` count (`0eea43d38`). Clicking
      the active title opens the session list; the side column keeps its
      "N more" row. 273 `codewhale-ratatui` tests and 202 focused
      `codewhale-tui` tests pass.
- [x] "The draft was lost" in `active_composer_pointer_pty`. Delaying the
      onboarding marker write by 600 ms reproduces it with the old test (2 of 2
      runs) and passes with the updated one (2 of 2). That supports a slow
      write as the cause; the CI machine itself was not observed.
- [x] Prompt and event goldens re-recorded in `e33222a48` and compared field by
      field. #8100 removes the per-turn context estimate the model used to
      see, on purpose. Tool definitions shrink by 319 bytes (#8094, #8078).
      That commit's message mentions only the tool definitions.
- [x] Independent review of the combined changes, by reading. No blockers in
      the product code. Fixed: an accepted VS Code prompt stayed in the
      composer after a thread switch and could be sent twice, a terminal signal
      dropped an unsent draft, `setup --clean` removed the marker that protects
      compressed sessions, the Windows Git panel listed the current worktree
      twice, and two dictation pack cleanup cases.
- [ ] Decide whether recovery after a dropped stream should allow a repeated
      command. `tool_replay.rs` ends the turn when the model runs any earlier
      non-read-only command again, including a test rerun after an edit.
- [ ] Small known gaps: a hard crash loses a draft restored from disk, doctor
      calls a compressed session unmigrated when a legacy copy exists,
      set-aside duplicates survive delete and secret scrub, and the first
      dictation in each process loads the model twice.
- [x] `thread_job_sandbox_policy` can stay as it is. The sandbox policy never
      reads `trust_mode`, so honoring `workspace_file_access` there would
      change nothing. `runtime_api/jobs.rs` checks the working directory.
- [x] Full local `codewhale-tui` and `codewhale-cli` suites at `0eea43d38`:
      7,820 passed, 1 failed. `go_doctor_probe_reads_the_account_listing` hit
      its 60-second limit under load. Alone it passes in 52 to 54 seconds,
      because `doctor` searches the 745 MB debug binary byte by byte for a
      marker. The installed release build takes 2.6 seconds.
- [x] OpenCode Go hid 22 published models, such as `hy4-flash`, and listed 9
      retired ones, because rows from the codewhale.net list were filtered by a
      table compiled into the app. The published list now decides. 2,161
      focused tests pass, and the built app lists the same 32 models.
- [x] A chat ended when the provider's stream closed while the model was
      reasoning or writing a tool call. The unfinished step is now discarded
      unrun and asked for again. 934 focused tests pass.
- [ ] The offline model seed needs a new pin before 2027-01-13, when the 30-day
      check starts to fail. Five curated models have left Models.dev: three
      Kimi K2 and two Muse Spark contributor rows.
- [ ] Native Rex terminal support (#8105), on `feat/rex-terminal-support`.
- [ ] DSH 0.4 plugin support, on `feat/dsh-04-support`. The version gate stays
      at 0.2.x until the marketplace plugins pass on the new host.
- [ ] Harness work: the Auto-Review credential check and its labelled
      evaluation come first, then the `execute_tools` comparison, batched
      review and the editing and compaction gaps.
- [ ] Remaining milestone issues, version bump and release candidate run.

## Needs a person

- `main` requires `Lint`, `Test (windows-latest)` and `zh-hans-review`.
- Chinese review by @SparkofSpike, requested on #8103 for all 32 files. Earlier
  change requests on #8072 and #7996 are addressed there, except the workbar
  naming they plan to unify separately. #7743 is approved. The gate workflow
  fails to start on pull request events, so dispatch `zh-hans-review.yml` with
  `pull_number`.
- #8097 has every required check but stays blocked. The `protect-main` ruleset
  asks for an extra approval when commits have no linked GitHub account, and
  its 8 commits are by `CodeWhale Bot <bot@codewhale.net>`. Auto-merge cannot
  skip that. #8103 contains the same commits and needs the same approval.
- `catalog-refresh.yml` is disabled in Actions, and its website setup may be
  unfinished.
- #8025's commit after its approval only merges `main` and regenerates
  `web/data/features.generated.json`.
- Live provider, terminal and Windows sign-in checks listed in #8009.
- Publishing, tagging and deployment need separate authority.

## Not approved, not included

#8003, #7936, #7262, #6393. Drafts held back: #8074, #8080.
