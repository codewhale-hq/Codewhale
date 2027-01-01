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

- [ ] Full CI on the exact candidate commit.
- [ ] #8099: remote pairing, trust step, saved history fork, operator source,
      engine notice and Windows job folder tests failed on its own branch.
- [ ] #8078: Windows shard 4/4 failed
      `mcp_tool_search_failed_connection_is_bounded_without_guessed_tools`.
      It checks for a connection error when a five second wait ends.
- [ ] Review the prompt and tool goldens in `crates/tui/tests/fixtures/conformance`.
- [ ] Remaining milestone issues, version bump and release candidate run.

## Needs a person

- `main` requires `Lint`, `Test (windows-latest)` and `zh-hans-review`.
- Chinese review by @SparkofSpike: #8072, #7996, #8078, #8087, #8089, #8092,
  #8094, #8098, #8099, #8100. #7743 has an approval on its current commit but
  its `zh-hans-review` status still reads pending.
- #8097 passed full CI and GitHub still reports it blocked. Auto-merge is on.
- #8025 gained commits after its approval at `9f34e4187`.
- Live provider, terminal and Windows sign-in checks listed in #8009.
- Publishing, tagging and deployment need separate authority.

## Not approved, not included

#8003, #7936, #7262, #6393. Drafts held back: #8074, #8080.
