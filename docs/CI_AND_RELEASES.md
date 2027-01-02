# From pull request to stable release

For maintainers. This page follows one commit from a pull request to `main`, a
nightly and a stable release, and says how to rerun each part. The
[release checklist](RELEASE_CHECKLIST.md) and [runbook](RELEASE_RUNBOOK.md)
hold the release steps themselves.

## The life of a commit

| Stage | What runs | What it proves | What it cannot do |
| --- | --- | --- | --- |
| Pull request | Triage labels and the [zh-Hans review gate](../AGENTS.md#current-contracts). No tests run on their own. | The review status `zh-hans-review` | Execute contributor code |
| Integration branch `ci/<task>` | A maintainer dispatches `ci.yml` for an exact commit | A **full CI receipt**: every gate and the Linux, macOS and Windows suites | Publish |
| `main` | `main-landing.yml` on every push: fast gates, website facts, commit receipts, and full CI unless this exact commit already has a receipt | The landed commit is qualified | Publish |
| Nightly | `nightly.yml`, by hand or daily once switched on | Six installable binaries with their own version, changelog, manifest and checksums | Sign, or publish a stable name |
| Release candidate | `release-candidate.yml` for the frozen commit | An **RC receipt**: parity, website, all 38 release files, wrapper install | Publish, tag |
| Stable | Tag `vX.Y.Z` starts `release.yml`, which needs both receipts for the tagged commit | Signed release files on every channel | Accept another commit's receipt |

Receipts belong to one 40-character commit. A rebase, merge commit or version
bump makes a new commit that needs its own. Fast-forward `main` to the commit
you qualified and landing starts no second full run.

## Full CI

`ci.yml` runs in this order:

1. **Change detection** checks that the dispatch resolved to `expected_sha`.
2. **Version drift** and **Fast gates** run together, about three minutes.
   Fast gates is `scripts/ci/fast-gates.py`: formatting, changelog, source
   budgets, registries, README and locale checks. It compiles nothing. Run it
   before pushing: `python3 scripts/ci/fast-gates.py`.
3. The long jobs start only when both pass. When either fails they are
   skipped, and `Lint` and `Test (windows-latest)` turn red. GitHub counts a
   skipped required check as passed, so in a full run those two fail instead
   of skipping. A scoped run has no such checks: it reports those two jobs
   under other names, so it can never satisfy the merge requirements.
4. Each operating system builds its tests once. Shards run that archive, and
   `Suite check` fails unless together they ran every listed test once.
5. The npm wrapper smoke, mobile smoke and macOS eval download the executable
   from step 4. The macOS memory budget runs a test binary from the archive.

The `protect-main` ruleset requires `Lint`, `Test (windows-latest)` and
`zh-hans-review`. Do not rename them. `require-full-ci-receipt.sh` also reads
`Change detection`, `Lint` and the three `Suite check` jobs by name.

A newer dispatch on the same `ci/<task>` branch cancels the older one. That
also holds for release candidates on `ci/` branches. Runs on `main`, tags and
other branches are keyed by commit and never cancel each other. Reuse one
branch name per task: a new branch for each commit leaves the older run going.

### Rerun it

| Symptom | Do this |
| --- | --- |
| Fast gates or Version drift failed | Read the annotation; it names the command. Fix, commit, dispatch again. |
| One shard or smoke failed for an outside reason | **Re-run failed jobs** within a day, while the archive and executable exist. Later, use **Re-run all jobs**. |
| You need one test quickly | `gh workflow run ci.yml --ref ci/<task> -f expected_sha=<sha> -f crate=<crate> -f filter='test(<name>)'`. This is not a receipt. |
| Landing started no full run | The summary links the receipt it reused. |
| The newest run for a commit is red after a green one | The red run counts. Fix the cause or rerun it to green. |

## Release candidate and parity

Release parity repeats checks that full CI runs. `release-parity.yml` therefore
asks for the commit's full CI receipt first. With one, it skips format, clippy,
the workspace tests and doctests, and still runs the default-feature check and
the protocol, state, OpenHarmony and lockfile checks. Without one, it runs
everything. Dispatch the candidate **after** full CI is green to get the short
path. `release.yml` always has the receipt, because it refuses to start
without it.

`nightly-candidate.yml` dispatches a release candidate for a green `main` once
a day. It prepares a stable release and is separate from the nightly channel.
Its schedule was disabled in the Actions settings when this page was written
(2026-12-31), as were `cache-janitor`, `catalog-refresh`, `codeql`,
`spam-lockdown`, `stale`, `toolchain-drift`, `triage` and `web-maintainer`.
Editing a file does not change that state.

## The nightly channel

> **Status: ready, switched off.** No nightly has been published. The daily
> run and publishing are two repository variables that
> [Hunter sets](#opening-the-channel). Nightlies are unsigned.

A nightly is an automatic snapshot of a green `main` for people who want the
newest work and accept breakage.

| | Stable | Nightly |
| --- | --- | --- |
| Version | `0.10.7` | `0.10.8-nightly.20270101`, build `…+<commit>` |
| Tag | `v0.10.7` | `nightly-20270101-<commit>`, never `v*`, which would start `release.yml` |
| Command | `codewhale` | `codewhale-nightly` |
| Files | `~/.local/bin`, npm, Homebrew and others | `~/.codewhale-nightly/versions` |
| Settings and sessions | `~/.codewhale` | `~/.codewhale-nightly/home` |
| Updates | `codewhale update` | `codewhale-nightly update` |
| GitHub | Latest release | Prerelease, never latest |

The version is the next one that has no stable tag, so it sorts after the last
stable release and before the next. The build receives it through
`CODEWHALE_NIGHTLY_VERSION`; nothing edits `Cargo.toml`. Stable users never
move to a nightly: their updater reads only GitHub's latest stable release,
and `codewhale update --beta` matches only tags that contain `beta`. A nightly
never becomes stable by itself: the binary refuses `codewhale update` and
background updates and names `codewhale-nightly update` instead.

### Install, update, roll back

These work once a nightly is published; the installers are attached to each
nightly release. Before that, download the `codewhale-nightly-*` artifact from a
**Nightly** run and add `--from <folder>`.

```bash
bash install-nightly.sh --allow-unsigned   # macOS and Linux
codewhale-nightly                          # run it
codewhale-nightly update                   # newest nightly
codewhale-nightly rollback                 # the one before; again to return
codewhale-nightly channel                  # what is installed
codewhale-nightly uninstall                # keeps settings and sessions
```

On Windows run `install-nightly.ps1 -AllowUnsigned`; the command is
`%USERPROFILE%\.codewhale-nightly\bin\codewhale-nightly.cmd`.

Updating to an older set prints a warning and goes ahead. Uninstalling also
forgets that unsigned nightlies were accepted. Usage counts, when they are on,
report the nightly version, so nightlies never count as stable.

The installer checks every file against the checksum manifest and the binary's
own version before it switches. A failed update leaves the current build in
place. It keeps the current build, the previous one and one more. Signing in
again is needed once, because the nightly keeps its own settings. Setting
`CODEWHALE_NIGHTLY_HOME=~/.codewhale` shares them; a nightly may then upgrade
saved data that the stable version cannot read.

### How a nightly is built

`nightly.yml` runs `plan`, six `build` jobs, `assemble`, `acceptance`,
`publish-plan`, which only prints, and `publish`.

- **Plan** picks the newest commit among the last 40 on `main` that has a green
  full CI run, and every later job builds that commit. It skips when that commit
  already has a nightly: a published release when publishing, a downloadable set
  otherwise. It never picks a commit older than one already done, and it does not
  go back past a change to the nightly scripts. A run on another branch considers
  only that branch's own commit. When publishing, it also passes over a commit
  behind the head that edits a workflow file, because GitHub will not let the
  workflow token create a release there.
- **Dry run:** `gh workflow run nightly.yml --ref main -f plan_only=true`
  stops after the plan. It compiles nothing.
- **Changelog:** the fragments in `changes/` added since the previous nightly,
  or since the last stable release, with everyone credited in that range. A
  fragment's optional `highlight:` and `highlight.<locale>:` lines make the
  localized highlights. Locales without a translation are left out.
- **Assemble** needs all six platforms. If one fails there is no set, the
  earlier nightly stays newest, and **Re-run failed jobs** keeps the finished
  platforms for three days.
- **Acceptance** installs the set on Linux, macOS and Windows, runs the offline
  eval, updates and uninstalls. On macOS and Linux it also checks a refused
  unsigned install, a corrupted download, rollback and an untouched stable copy.
- **Publish** creates one GitHub prerelease, never marked latest, with the tag
  on the built commit. It runs only on `main`, only when
  `NIGHTLY_PUBLISH=unsigned`, and only for a qualified set that passed
  acceptance. It never replaces the files of a published release. It is the only
  job that can write to the repository.
- **Nothing else moves:** no npm, crates.io, Homebrew, Docker, GHCR, CNB or
  GitCode publication. Releases made with the workflow token start no other
  workflow, and stable updaters and mirrors read GitHub's latest stable release.
- **Retention:** the Actions artifact stays 14 days. After publishing, the job
  keeps the newest 14 nightly releases and deletes older ones with their tags.
  It matches only `nightly-YYYYMMDD-<commit>` prereleases.

Run the same steps locally with `scripts/release/nightly.py` and
`scripts/release/nightly-acceptance.sh`; `scripts/release/nightly.test.py`
covers them without a compiler.

### Bad nightly

Users run `codewhale-nightly rollback`. Maintainers fix `main` and let the next
run publish, or dispatch one with `-f publish=true`; the tag differs because the
commit does. Delete a harmful nightly release rather than replacing its files.
Never move a nightly tag. After a deletion the next run may pick the same commit
again, so land the fix or revert first, or clear `NIGHTLY_PUBLISH`.

### Opening the channel

Each line is a separate decision for Hunter.

1. **Publish.** Set the repository variable `NIGHTLY_PUBLISH` to `unsigned`,
   then `gh workflow run nightly.yml --ref main -f publish=true`. The value
   records that the files have no signature: checksums show they arrived intact,
   not who built them. Installers require `--allow-unsigned`.
2. **Turn on the schedule.** Set `NIGHTLY_SCHEDULE` to `enabled`. The 06:00 UTC
   run then builds, and publishes if `NIGHTLY_PUBLISH` is set. Unset either
   variable to switch it off. Decide first whether `nightly-candidate.yml`
   should also run daily: both build `main`.
3. **Sign (later).** Sign `codewhale-artifacts-sha256.txt` with the release key
   or a separate nightly key, set `signature_status` in `nightly.py`, and teach
   both installers to verify it. They refuse a signed set until then.
4. **Attest builds (later).** Needs `id-token: write` and `attestations: write`
   on `assemble`.

A nightly needs a commit with a green full CI run. `main-landing.yml` dispatches
that run without `macos_runner`, so while `CW_SELF_HOSTED_MAC` is `true` and the
`codewhale-mac` runner is offline the run waits in the queue and the commit never
qualifies.

## From nightly to stable

Nightly binaries are never promoted. They carry a nightly version and skip
link-time optimization. The **commit** is promoted:

1. Choose a nightly whose commit has soaked without an open regression, and
   finish the acceptance below on that nightly.
2. Prepare the release from that commit: version, dated changelog and credits
   (`scripts/release/prepare-release.sh`). This is a new commit.
3. Get its full CI receipt, land it on `main`, then get its RC receipt.
4. Ask Hunter to approve the exact version, commit and destinations. Then tag.

### Extended acceptance

Automated checks do not replace these. Record who ran each one, on which
nightly.

- Windows Terminal: paste text and an image, type Chinese, resize to 80×24.
- macOS Terminal, iTerm2 or Ghostty, and one Linux terminal inside tmux:
  mouse, selection, resize, reduced motion.
- First run with no model, a wrong key and no network.
- Reopen a session saved by the last stable release, and roll back afterwards.
- Windows on ARM and an older supported Windows 10.
- One session with a real provider. This spends money and needs approval.

## What each workflow is for

| Workflow | Starts on | Depends on it |
| --- | --- | --- |
| `ci.yml`, `ci-test-suite.yml` | Dispatch | Two required checks, landing, nightly, RC and release receipts |
| `main-landing.yml` | Push to `main` | Full CI for `main` |
| `cargo-deny.yml`, `security-audit.yml`, `ohos.yml` | Called by `ci.yml`, dispatch | The full CI receipt |
| `zh-hans-review.yml`, `zh-hans-review-signal.yml` | PR and review events | One required check |
| `nightly.yml` | Dispatch; daily when `NIGHTLY_SCHEDULE` is set | Nightly prereleases |
| `nightly-candidate.yml` | Daily schedule (disabled), dispatch | Nothing; saves time before a release |
| `release-candidate.yml` | Dispatch | `release.yml` requires its receipt |
| `release-parity.yml`, `release-artifacts.yml` | Called by RC and release | Both |
| `auto-tag.yml`, `release.yml`, `release-republish.yml` | Dispatch; `v*` tag | Public release channels |
| `package-preflight.yml`, `windows-arm64-export-probe.yml` | Dispatch | Release checklist evidence |
| `sync-cnb.yml`, `sync-gitcode.yml` | Push, release, schedule | Mirrors |
| `web.yml`, `web-maintainer.yml`, `catalog-refresh.yml`, `marketplace-sync.yml` | Dispatch, schedule | Website and catalogs |
| `windows-focus.yml`, `pet.yml`, `telemetry-ingest.yml`, `telemetry-stats.yml`, `codeql.yml`, `toolchain-drift.yml` | Dispatch, schedule | Focused checks |
| `triage.yml`, `stale.yml`, `spam-lockdown.yml`, `codewhale-review.yml`, `cache-janitor.yml` | Issue, PR and schedule events | Repository upkeep |

## Cost

Runner minutes, summed over jobs. "Before" values are measured. "After" values
are estimates from the same runs' step times until a hosted run confirms them.

| Run | Before | After (estimate) |
| --- | ---: | ---: |
| Full CI, green (run 53029724241) | 622 min, 53 jobs | about 470 min, 42 jobs |
| of which macOS | 202 min | about 150 min |
| Full CI that fails a cheap gate (four runs, 2026-12-25 to 12-31) | 59 to 285 min each | about 20 min |
| Release parity, RC run 52497110093 | 131 min | about 18 min with a receipt |
| Release parity, v0.10.6 tag run 52630200913 | 114 min | about 18 min |
| Nightly build (run 50020264564) | 254 min | about 265 min; about 1 min when nothing changed |

A green full run takes about seven minutes longer from start to finish: the
gates add about three and the macOS budget now follows the macOS suite.
Nineteen green full runs in that week used 495 to 641 runner minutes, median 542.
