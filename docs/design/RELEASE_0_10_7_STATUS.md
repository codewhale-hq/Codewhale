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
| Maintainer work | #8089, #8096, #8092, #8093, #8094, #8100, #8098, #8078, #8087, #8099, #7996 |
| Approved contributor work | #8102, #8101, #8082 (@wufei-png), #8091, #8090 (@NieZhuZhu), #7743 (@atbe) |
| Contributor work inside #8072 | #8025 (@ilyazub), #8021 (@yhdhaidong), #8017 (@gaord), #7988 (@SparkofSpike) |

Changes made while combining them:

- Archive import recognizes a compacted session and ignores its storage
  revision, so importing an archive twice no longer shadows the saved session.
- Directory reads in `crates/util/src/files.rs` share one confined walker for
  #8078's early stop and #8092's paging.
- The Runtime SDK declares the Fleet worker `provider` field once.
- VS Code keeps both the rejected steering drafts (#8101) and the thread
  selection fix (#8082).

## Open work

- [ ] Full CI on the exact candidate commit. Run 53170347093 on `b8ae458f2`
      passed lint. Every test failure it had reported on Windows and Linux by
      17:55 UTC was an outdated expectation, updated by `5583b8352`. The updated
      tests still need a passing run. Linux part 1 and macOS were unfinished.
- [x] Prompt and event goldens re-recorded in `e33222a48` and compared field by
      field. #8100 removes the per-turn context estimate the model used to
      see, on purpose. Tool definitions shrink by 319 bytes (#8094, #8078).
      That commit's message mentions only the tool definitions.
- [ ] Independent review of the combined changes.
- [ ] Remaining milestone issues, version bump and release candidate run.

## Needs a person

- `main` requires `Lint`, `Test (windows-latest)` and `zh-hans-review`.
- Chinese review by @SparkofSpike, requested on #8103 for all 32 files. Earlier
  change requests on #8072 and #7996 are addressed there, except the workbar
  naming they plan to unify separately. #7743 is approved. The gate workflow
  fails to start on pull request events, so dispatch `zh-hans-review.yml` with
  `pull_number`.
- #8097 passed full CI and GitHub still reports it blocked. Auto-merge is on.
- #8025 gained commits after its approval at `9f34e4187`.
- Live provider, terminal and Windows sign-in checks listed in #8009.
- Publishing, tagging and deployment need separate authority.

## Not approved, not included

#8003, #7936, #7262, #6393. Drafts held back: #8074, #8080.
