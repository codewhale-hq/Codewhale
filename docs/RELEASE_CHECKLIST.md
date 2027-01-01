# Release Checklist

Follow this sequence from the canonical checkout on `main`. Agent-owned
preparation is built in a short-lived agent worktree and lands as verified
slices on `main`; it
needs no release branch, nested clone or preparation PR. Freezing, tagging and
publication run from the clean canonical `main`. Treat any unchecked required gate as a release blocker.

For deeper context on the underlying tools (preflight scripts, npm smoke,
publish-crates), see [`RELEASE_RUNBOOK.md`](RELEASE_RUNBOOK.md).
For larger milestone releases, add any version-specific acceptance matrix to
the existing release packet before tagging; use it for provider routes, feature
gates, GUI/runtime smoke, remote-workbench decisions, and credit hygiene that the
generic checklist does not enumerate. Record its candidate SHA, owners, local
check results, hosted run URLs, artifact inventory, install/provider receipts,
known limitations and publication approval. These proofs are separate.

## 0. Reconcile the canonical checkout

- [ ] Inspect the branch, status, upstream and alternate checkouts before editing:
      ```bash
      git branch --show-current
      git status --short --branch
      git log -5 --oneline
      git worktree list
      git fetch origin main
      git log --left-right --oneline main...origin/main
      ```
- [ ] The canonical checkout is on `main`. Recover stranded work only after
      preserving dirty/untracked files and comparing commits with current
      `origin/main`. Keep a recoverable backup and unresolved inventory; do not
      reset away work, stash it indefinitely or create another development lane.
- [ ] Uncommitted work found in the checkout is yours (founder, 2026-10-22):
      read it, prove it, and commit it by explicit path. A file changed in the
      last 15 minutes or held by a live session is mid-edit: ask that writer
      to commit first. Check status before staging; never `git add -A`.
      Historical branches/checkouts are inventoried;
      deleting them requires explicit Hunter approval even if a helper calls
      their tips safe to delete.

## 1. CHANGELOG entry exists for the version

- [ ] Fold the pending `changes/*.md` fragments: `prepare-release.sh X.Y.Z`
      (section 2) runs `scripts/release/compile-changelog.py X.Y.Z`, which
      merges them and any `## [Unreleased]` lines into `## [X.Y.Z]` in Keep a
      Changelog order, adds the compare link, deletes the fragments and
      regenerates `crates/tui/CHANGELOG.md`. Preview first with
      `python3 scripts/release/compile-changelog.py X.Y.Z --dry-run`, or run it
      on its own (`--date YYYY-MM-DD` to set the heading date). Then write the
      summary paragraph under the heading by hand.
- [ ] `CHANGELOG.md` has a `## [X.Y.Z] - YYYY-MM-DD` heading at the top
- [ ] The entry credits every external contributor, integrated contributor,
      linked issue reporter, reproduction/log provider, reviewer, and
      verification helper whose work materially shaped this version. Get the
      commit list with:
      ```
      git log vPREV..HEAD --no-merges --format="%h %an <%ae> %s" \
        | grep -v '<your-email@…>'
      ```
      For each contributor, link both their display name and (when known)
      `@github-handle`. Then inspect linked issues and Contribution issues so
      reporters/helpers are not lost just because they did not author commits.
      Keep `docs/CONTRIBUTORS.md` and `web/lib/release-credits.ts` consistent.
- [ ] The entry uses the Keep a Changelog headers — `Added`, `Changed`,
      `Fixed`, `Security`, `Removed`, `Deprecated`. Add `Known issues` only
      if there is something material the user must work around.
- [ ] The entry mentions all referenced issue/PR numbers as `#NNNN` so the
      auto-linker on GitHub picks them up.
- [ ] Run `scripts/sync-changelog.sh` to regenerate `crates/tui/CHANGELOG.md`
      (the recent-releases slice embedded in the binary for `/change`). Do
      not edit that file by hand, and do not copy the full root changelog
      into it — older entries live in `docs/CHANGELOG_ARCHIVE.md`.
- [ ] Run `scripts/release/check-feature-release-notes.sh vPREV HEAD`. Every
      issue-linked `feat` commit must leave a receipt in `CHANGELOG.md`, the
      archive or a pending fragment; the Version drift CI gate runs the same check with full history.
- [ ] Stamp `docs/features.toml`: every row with `since = "unreleased"` whose
      feature is in this release's binary or tagged tree gets
      `since = "X.Y.Z"`, decided row by row against the code and this
      CHANGELOG entry. Leave `unreleased` only for rows the release does not
      ship (for example website-only or Desktop-only surfaces). Then run
      `node web/scripts/derive-facts.mjs` and
      `cargo test -p codewhale-tui --test feature_registry`. The website labels
      every `unreleased` row "In source, not yet released" even after the tag
      is published; the tagged baseline does not override it.
      `prepare-release.sh` lists the rows still unstamped.
- [ ] Drop X.Y.Z from the milestone lists: `PROJECT_RELEASES` in
      `web/lib/content/project.ts` (the `/contribute` page) and the Releases
      table in `docs/ROADMAP.md`. Mark the next release in progress. The tag
      redeploys the website from `main`, so a release left there is published
      as unfinished.

## 2. Version pins are in sync

- [ ] Use `./scripts/release/prepare-release.sh X.Y.Z` when version pins or
      generated sources need preparation. Reuse a valid preparation receipt
      when those sources are already current. The helper bumps the
      workspace version, every per-crate dependency pin, the npm wrapper
      (`version` + `codewhaleBinaryVersion`), Runtime SDK, VS Code extension
      and lock, public source-candidate facts, and README
      install-tag examples; it refreshes the Cargo/npm locks, regenerates
      `crates/tui/CHANGELOG.md` and `web/lib/facts.generated.ts`, and ends
      by running the version and OHOS gates. It folds pending changelog
      fragments into the `## [X.Y.Z]` section first; write the summary
      paragraph after it runs. The helper is safe to rerun at the requested
      workspace version; it skips replacements but refreshes both generated
      files and reruns the gates.
- [ ] Legacy `npm/deepseek-tui/` is retired from the repository; npmjs
      `deepseek-tui` stays deprecated and is **not** republished.
- [ ] `./scripts/release/check-versions.sh` reports
      `Version state OK: workspace=X.Y.Z, npm=X.Y.Z, npm-binary=X.Y.Z, lockfile in sync.`
- [ ] `./scripts/release/check-ohos-deps.sh` reports that the OpenHarmony
      Windows linker keeps the target/sysroot flags, the target enables the
      `rquickjs-sys` bindgen edge, and its graph does not pull the unsupported
      `nix` 0.28/0.29, `portable-pty`, `starlark`, `arboard`, or `keyring`
      crates.

## 3. Verify and land preparation slices

- [ ] Run the existing checks appropriate to each changed surface once; batch
      coherent Rust edits before compiling. During implementation, use the
      smallest local check or running-product observation that proves the
      change. After implementation and product review, freeze the candidate
      commit and run final validation once, including
      `npm ci --ignore-scripts && npm --prefix web ci && npm --prefix crates/engine/extension-host ci --ignore-scripts && npm test && npm run check:web`
      from the repository root (root `npm test` also installs
      `crates/engine/extension-host` with `npm ci --ignore-scripts` when
      missing or stale). Hosted CI owns
      exhaustive workspace and platform coverage at that final step. Rerun
      only checks invalidated by a fix. Record actual results and failures in
      commit messages.
- [ ] Commit verified owned paths directly to `main` and push normally. Resolve
      push rejection with the other writer while preserving dirty work; never
      force-push. Reuse valid receipts instead of rebuilding merely to commit
      or push.
- [ ] The live milestone, Contribution issues and PR queue no longer contain work intended for this
      version:
      ```
      gh issue list --repo codewhale-hq/Codewhale --milestone "vX.Y.Z" --state open
      gh issue list --repo codewhale-hq/Codewhale --label contribution --state open
      gh pr list --repo codewhale-hq/Codewhale --state open --limit 100
      ```
- [ ] Any remaining same-theme work is explicitly retargeted to a later
      version or called out as a known issue. Do not freeze/tag while still
      planning to merge more same-version fixes.
- [ ] The release tag does not already point at an older source SHA, or the
      maintainer has deliberately chosen to publish exactly that older SHA:
      ```
      git ls-remote origin refs/heads/main refs/tags/vX.Y.Z
      gh release view vX.Y.Z --repo codewhale-hq/Codewhale
      ./scripts/release/check-published.sh X.Y.Z
      ```
- [ ] If `vX.Y.Z` exists with no GitHub Release/packages and `main` has moved
      on, stop. Choose one of: publish the existing tag as-is, bump the later
      work to the next patch version, or explicitly approve deleting/recreating
      the unpublished tag. Publishing older source after canonical `main` has
      advanced needs a separately authorized recovery plan; do not silently
      move tags or switch the shared checkout. An absent release/unpublished
      packages are expected at this stage, not permission to alter a tag.
- [ ] Freeze the final source: all intended work is committed and pushed;
      clean local `HEAD`, `main` and freshly fetched `origin/main` agree.
      Record the full 40-character SHA/version and coordinate with shared
      writers to preserve that source through packaging and publication.
- [ ] `./scripts/release/check-versions.sh --require-dated-release` and
      `python3 scripts/check-contributor-credit.py` pass for the candidate.
- [ ] `./scripts/release/publish-crates.sh dry-run` passes for the frozen
      candidate. Cargo 1.90+ verifies every release tarball and its real size
      without uploading. CI/RC does not replace this check. Retain the receipt;
      do not repeat it for unchanged source just to commit or push. Publish mode
      necessarily verifies the packages again before uploading.

## 4. Exact-SHA full CI and release candidate

### Regression pass before freezing

- [ ] Read the **Regression report** job summary of the latest release
      candidate run on `main` (the nightly one is enough): the
      provider-free list of fix/feat/perf/refactor commits since the last
      release with no `Behaviour:` or `No-behaviour-change:` line, and of
      feature rows whose owner changed without their summary or docs. It never
      fails the candidate; use it to choose the slices below.
- [ ] Optional: run a review pass per slice, not as one release-wide diff
      (a local `--base` run is capped by `--max-chars`, and `--max-passes` is
      refused outside `--pr`). A release does not require a review receipt.
      ```bash
      last_release="$(git describe --tags --abbrev=0)"
      codewhale review --base "${last_release}" --path crates/skills --write-receipt
      codewhale review --base "${last_release}" --path crates/engine --write-receipt
      codewhale review --check-receipt --receipt-path <receipt>
      ```
      One receipt per crate or path. The pass answers one question: *which
      documented behaviours did this slice change, and which of those changes
      are unstated?*
- [ ] If you wrote receipts, a maintainer reads any non-empty
      `unresolved_risk` before freezing and records the decision on the issue.
      `--check-receipt` reads a receipt without a provider; `--write-receipt`
      costs a model call and stays a maintainer action, not a bot.
- [ ] Per-path receipts do not prove that separately reviewed changes work
      together; the full-suite run below is the gate.

- [ ] If the frozen SHA already has a green `Nightly release candidate` run
      of `release-candidate.yml`, that run is its RC receipt; do not dispatch
      another.
- [ ] Dispatch full CI and the build-only release candidate against frozen
      `main` with the same independent SHA guard. Wait for full CI first when
      time allows; parity then reuses its receipt and takes minutes:
      ```bash
      candidate_sha="$(git rev-parse HEAD)"
      gh workflow run ci.yml --ref main -f expected_sha="${candidate_sha}"
      gh workflow run release-candidate.yml --ref main -f expected_sha="${candidate_sha}"
      ```
- [ ] The two macOS shipping builds run on the self-hosted `codewhale-mac`
      runner only for a `v*` tag push or a dispatch in this repository, and
      only with `-f macos_runner=self-hosted` (release candidate) or the
      `CW_SELF_HOSTED_MAC` repository variable set to `true`; anything else
      builds on hosted `macos-latest`. There each
      build installs a fresh rustup, toolchain and Cargo home under the job's
      temp directory, starts from an empty `target/`, skips rust-cache, holds
      the machine build lock and builds with six Cargo jobs. Set the variable
      to `false` (or dispatch with `macos_runner=hosted`) to build on hosted
      Macs again.
- [ ] Both runs resolve to that SHA and all required jobs execute and succeed.
      A green workflow badge alone is insufficient: confirm that the required
      jobs ran for the exact candidate SHA. `main-landing.yml` dispatches full
      exact-SHA CI on every push to `main` unless that SHA already has a green
      full `ci.yml` dispatch (for example from its `ci/*` branch), which is
      then its full-CI receipt; a landing CI receipt does not
      replace release-candidate acceptance.
- [ ] The candidate's Parity job succeeds, and its artifact jobs report all eight
      targets and the complete 38-file asset inventory, including Android
      arm64, Windows arm64, native HarmonyOS arm64, `codew`, the NSIS installer,
      archives, checksum manifests, and eight compatibility-only
      `codewhale-tui-*` release filenames that are not installed commands. The
      packed npm wrapper installs against those assets and runs its delegated
      entrypoints. Keep run URLs and
      required evidence before the Actions artifacts expire; these are not a
      public release.
- [ ] Windows static import receipts cover x64/ARM64 CLI, shim and compatibility
      assets, any optional host, and the NSIS setup plus its actual embedded PE
      plugins. Verify the selected architecture profile and its conservative
      limits in [ENVIRONMENTS.md](ENVIRONMENTS.md#windows-support-and-release-qualification).
      Preserve the generated candidate Uninstall.exe import/SHA receipt. Static
      import/profile PASS does not replace final release startup/install on the
      promised oldest x64 OS, native ARM64 package acceptance, or packaged/native
      app owner-crash recovery. Record or explicitly resolve these remaining
      runtime gates before tagging.
- [ ] Complete the version-specific acceptance packet. Cross-building Android
      does not prove a real Termux/device session. Local install, actual provider
      calls and customer acceptance need separate receipts; provider spend still
      requires authorization. Required unproven acceptance blocks release;
      disclose an explicitly accepted limitation as such.
- [ ] A `ci/*` release-candidate run counts only when its SHA equals the tag SHA.
- [ ] The `ci.yml` npm wrapper smoke on Windows ran against the executable the
      same run's Windows suite built.
- [ ] The first-run suite (`first_run_pty`) passed for this exact commit, in the
      Parity job or in the full CI run that Parity reused: no model, Ollama running, a wrong key, no network and a small
      window.
- [ ] A real Windows Terminal check on the candidate build is recorded with who
      ran it: Ctrl+V pastes text once each into the composer and the `/provider`
      API key field, Ctrl+V pastes an image as one attachment, and Chinese
      input works.
- [ ] `codewhale update` upgrades the previous release installed in the
      installer's default directory.
- [ ] Count the release crate names new to crates.io (the sparse index answers
      404); each one beyond the first five costs about ten minutes of rate limit.
- [ ] The telemetry publication gate holds: the served ingest accepts the tagged
      build's schema before publication.
- [ ] Every security fix scheduled for this release has landed with two
      independent reviews. Record confidential counts only in the private
      release record; keep detail confidential until publication is approved.
- [ ] If source changes or `main` moves before tagging, deliberately choose the
      new candidate and replace affected proofs. Tag only a SHA with its exact
      CI/RC evidence. Do not duplicate hosted exhaustive gates locally.

## 5. Publication approval

- [ ] Hunter explicitly approves the exact version/SHA and publication targets:
      tag, GitHub Release, npm, website (`codewhale.net`), GHCR, CNB release
      tag and legacy Homebrew automation, plus Cargo or other downstream
      publication where intended. Source readiness and build-only CI/RC do not
      authorize a tag, registry write, deployment or public launch.

## 5a. Prerelease checkpoints (`X.Y.Z-prerelease`)

A semver prerelease such as `0.11.0-beta.1` is prepared and tagged like a stable
version, but it publishes only a GitHub prerelease and the npm `next` dist-tag.
The support stays in the tree for an optional checkpoint that the founder
requests. Routine engine releases do not use it; each ships as the
full `X.Y.Z`. The plain `X.Y.Z` path is unchanged and remains the
authority.

- [ ] `prepare-release.sh` does not fold changelog fragments for a prerelease;
      they stay pending for the stable `X.Y.Z`. Preview the notes with
      `python3 scripts/release/compile-changelog.py X.Y.Z --dry-run` and copy
      what the checkpoint ships into the prerelease section by hand.
- [ ] Write the CHANGELOG section as `## [X.Y.Z-prerelease] - YYYY-MM-DD` with a
      compare link from the last published tag, for example
      `[0.11.0-beta.1]: https://github.com/codewhale-hq/Codewhale/compare/v0.10.3...v0.11.0-beta.1`.
- [ ] Prepare the workspace with
      `./scripts/release/prepare-release.sh X.Y.Z-prerelease`, commit the bump
      on `main`, and check `./scripts/release/check-versions.sh --require-dated-release`
      says `Version state OK`. The tagged SHA itself must carry the prerelease
      version, and the work after the tag restores `X.Y.Z` (last item below).
- [ ] Exact-SHA full CI and `release-candidate.yml` must be green as in §4; the
      same RC receipt gates the tag, and §5 approval still applies.
- [ ] Tag `vX.Y.Z-prerelease` from that `main` SHA as in §6. The Release
      workflow publishes a GitHub prerelease and the npm `next` tag, and skips
      GHCR, CNB, GitCode, Homebrew, the web release record, the website deploy
      and Cargo. It does not publish crates: publish crates only for the stable
      `X.Y.Z`.
- [ ] Verify `npm view codewhale@X.Y.Z-prerelease version codewhaleBinaryVersion`
      and `npm view codewhale dist-tags.next`; `latest` must still name the last
      stable release.
- [ ] Restore the workspace with `./scripts/release/prepare-release.sh X.Y.Z`,
      drop the prerelease CHANGELOG entry once it should no longer be current,
      and re-run `./scripts/release/check-versions.sh --require-dated-release`
      before further work. Deferred checkpoint items stay tracked separately.

## 6. Tag and publish the approved source

- [ ] Fetch `origin/main` again and verify that clean canonical `main`,
      `origin/main` and the approved SHA still agree.
- [ ] The release source is reachable from `main`:
      `./scripts/release/ensure-release-on-main.sh HEAD`
- [ ] Create `vX.Y.Z` from the final `main` SHA using the **Create release tag**
      workflow, or create and push a signed local tag:
      `git tag -s vX.Y.Z -m "vX.Y.Z" && git push origin vX.Y.Z`
      Tagging can start public automation immediately. If no run appears,
      first exclude a queued/active tag-triggered run, then dispatch only the
      existing tag: `gh workflow run release.yml --ref vX.Y.Z -f version=X.Y.Z`.
      Do not dispatch `release.yml` from `main` or start duplicate runs.
- [ ] The Release workflow succeeds: it repeats parity/build gates, verifies
      the draft asset inventory before GitHub publication, then runs dependent
      npm, GHCR, CNB and Homebrew publication. It requires an exact-SHA green
      RC receipt. Its `crates` job waits for Hunter's `release` environment
      approval before it publishes Cargo crates.
- [ ] The public GitHub Release assets are proven to match the tag commit
      before publishing Cargo or npm:
      ```
      git fetch origin tag vX.Y.Z
      ./scripts/release/verify-release-assets.sh X.Y.Z
      ./scripts/release/require-release-tag-checkout.sh X.Y.Z
      ```
      This checks the local tag, remote tag, successful Release workflow SHA,
      full binary/archive/installer asset set, and both checksum manifests. If
      it fails, stop publication and follow the runbook's recovery gates.
      Publish from the same clean canonical checkout on `main` when `HEAD`
      matches the immutable remote tag. Do not create a detached worktree,
      switch release lanes or force-fetch a conflicting tag. If `main` advanced,
      coordinate with Hunter for a new candidate or separately authorized
      recovery plan.
- [ ] Approve the `release` environment for the Release run's `crates` job
      (**Review deployments**), within the approved scope. It runs after the
      GitHub Release and npm jobs, verifies every package, skips
      already-published versions, waits out crates.io rate limits and ends with
      `check-published.sh`. If it fails or times out, re-run the failed job; it
      resumes. If the `release` environment has no `CARGO_REGISTRY_TOKEN`
      secret, the job fails naming it. Fallback: publish by hand with the
      [runbook's step 5 block](RELEASE_RUNBOOK.md#rust-crates-release), never
      while the job runs for the same tag. npm normally uses Trusted
      Publishing; crates.io trusted publishing is the intended replacement for
      the stored token (see the runbook) and is not set up. Manual recovery
      keeps the same clean-source and public-asset guards.

## 7. Verify public results

- [ ] The live GitHub Release body has its own `## Contributors` or
      `## Credits` section; do not rely on "see CHANGELOG" alone. Verify with:
      ```
      gh release view vX.Y.Z --repo codewhale-hq/Codewhale --json body \
        --jq '.body | test("## (Contributors|Credits)")'
      ```
- [ ] Verify that the signed release assets include
      `codewhale-artifacts-sha256.txt.sig`. The tag release fails when the
      signing key secret is absent; a candidate run may still be unsigned. A
      missing `.sig` on a published release is a release blocker.
- [ ] `npm view codewhale@X.Y.Z version codewhaleBinaryVersion --json`
      reports the new version on the npm registry.
- [ ] `npm view deepseek-tui deprecated` is non-empty. The legacy npm package
      is deprecated and must not receive an `X.Y.Z` publish.
- [ ] Distribution channels are canonical-first: the website install page
      (codewhale.net/install) shows Codewhale-native commands first (`npm install -g
      codewhale`, `curl .../install.sh | sh`); Homebrew is labeled as legacy
      compatibility; the shell installer uses codewhale-native names as documented
      in `docs/REBRAND.md#homebrew`.
- [ ] Every release crate has the new version on crates.io (`codewhale-ratatui`
      has its own version); the `crates` job's final step checks this. Partial publication is incomplete.
- [ ] `ghcr.io/codewhale-hq/codewhale:vX.Y.Z` and `:latest` are updated.
- [ ] The CNB release tag and approved downstream results are verified
      separately; a successful GitHub Release does not prove them.
- [ ] The final registry verification passes:
      ```
      ./scripts/release/check-published.sh X.Y.Z
      ```
- [ ] Record every registry's verified result in the release packet: npm,
      crates.io, GHCR, CNB and Homebrew, including any still missing.
- [ ] Confirm `release.yml`'s `Deploy website` (`web_deploy`) job succeeded and
      `https://codewhale.net/en` names the released version (`curl -fsSL https://codewhale.net/en | grep -F "Version X.Y.Z is released"`).
      Manual fallback if `web_deploy` did not run or needs recovery after a fix
      on `main`: `gh workflow run web.yml --repo codewhale-hq/Codewhale --ref main -f expected_sha="$(git rev-parse origin/main)"`,
      then re-verify `https://codewhale.net/en`.
- [ ] Re-record the site's terminal captures (`web/lib/terminal-captures/released`)
      from the published binary; the live provider key step is Hunter's.
- [ ] Published install/upgrade smoke has its own receipt; candidate installs
      do not prove public delivery. Deployment/customer acceptance remain
      separate gates where required.

## 8. Handoff and tracking

- [ ] Edit the GitHub release notes to expand any CVE-style or attack
      details within the approved publication scope.
- [ ] Re-run the GitHub Release body check after any release-workflow rerun;
      workflows can overwrite notes and accidentally remove contributor credit.
- [ ] Note any deferred items in the next release's tracking issue.
- [ ] Close any issues that this release fixed.
- [ ] Update existing tracking with evidence and follow the current contributor
      communication rules in [AGENTS.md](../AGENTS.md). Handle the existing
      `sync-release-record` workflow's
      metadata proposal after publication: it currently opens a bot PR, not a
      required preparation branch. Pull requests do not run the test suite, so
      dispatch `ci.yml` on that branch's head, then fast-forward the same commit
      to `main` within 24 hours of publication; after that
      `check:latest-release` fails. Other bot PRs in this repository land the
      same way. A source record does not prove deployment.
- [ ] Report canonical path, branch, SHA, upstream state and dirty/stranded
      work. Historical branch/checkout removal needs explicit cleanup approval
      and does not block a release whose source is already reconciled.

---

If a step fails, **fix the underlying cause** rather than skipping it. Pre-commit
hooks, signing, and CI are all here to catch real problems. Do not skip hooks or
signing, force-push shared refs, replace public assets or move release tags to
make the checklist look green.
