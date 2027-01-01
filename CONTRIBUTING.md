# Contributing to Codewhale

Codewhale is what it is because of the people who used it, reported what broke,
translated it, added their providers and sent fixes. Thank you for being here.
Everyone is welcome, in English or 中文, with or without code.

All feedback is a gift to this project, including "this looked wrong" or "I got
lost here" with no fix attached. The [roadmap](docs/ROADMAP.md) says where
Codewhale is going and where help counts most.

## Where things go

| You have | Best place |
| --- | --- |
| A bug, a crash, or behavior that surprised you | [Bug report](https://github.com/codewhale-hq/Codewhale/issues/new?template=bug_report.yml) |
| An idea or a feature you want | [Feature request](https://github.com/codewhale-hq/Codewhale/issues/new?template=feature_request.yml), or [Ideas](https://github.com/codewhale-hq/Codewhale/discussions/categories/ideas) to talk it through first |
| Feedback on how something looks, reads or feels | [Feedback](https://github.com/codewhale-hq/Codewhale/issues/new?template=feedback.yml) |
| A question | [Q&A](https://github.com/codewhale-hq/Codewhale/discussions/categories/q-a) or [Discord](https://discord.gg/37gfS3ksug) |
| A security problem | A [private advisory](https://github.com/codewhale-hq/Codewhale/security/advisories/new), never a public issue ([policy](.github/SECURITY.md)) |
| A fix, a branch, a patch, a translation, a provider or model, a docs or website change | [Contribution](https://github.com/codewhale-hq/Codewhale/issues/new?template=contribution.yml) ([how it lands](#how-your-contribution-lands)) |
| A design, a failing test, or an audit of a platform or provider | [Contribution](https://github.com/codewhale-hq/Codewhale/issues/new?template=contribution.yml) |
| A plugin catalog entry | [codewhale-plugin-marketplace](https://github.com/codewhale-hq/codewhale-plugin-marketplace) |

If you are not sure, open an issue. Nothing is filed in the wrong place for
long: a maintainer moves it.

## New features start as an issue

The questions that decide a feature are about the product, not the diff: does it
belong in the engine or in a plugin, what does it do in each permission mode, how
does it show up in receipts, what is it called in 19 languages. Answering those
after the code is written means rewriting code you already finished. Answering
them in an issue costs you a few sentences.

So for a new feature:

1. Open a [feature request](https://github.com/codewhale-hq/Codewhale/issues/new?template=feature_request.yml).
   Say what you are trying to do and what gets in the way. A proposed design is
   welcome and optional.
2. Tick "I would like to work on this" if you want to build it.
3. A maintainer answers with the shape that fits, or with what is still
   undecided. Then share a branch on the same issue.

If you already have a working branch or patch, share it through the
[Contribution form](https://github.com/codewhale-hq/Codewhale/issues/new?template=contribution.yml) and we will have the same conversation there.

## Standing projects

These are always open. Send work through the [Contribution form](https://github.com/codewhale-hq/Codewhale/issues/new?template=contribution.yml);
no earlier issue is needed:

- **Translations.** You can improve the terminal language packs, the translated
  READMEs in `docs/i18n/`, the website, and the translated docs in
  `docs/zh_hans/` and `docs/id/`. The [localization matrix](docs/LOCALIZATION.md)
  shows what each language has and how to add one, and the
  [Chinese localization group](https://github.com/codewhale-hq/Codewhale/issues/6804)
  is recruiting.
- **Providers and models.** You can add a missing provider or a new model, or
  correct a price, a context size or a provider quirk.
  [Providers](docs/PROVIDERS.md) lists what ships, and
  `python3 scripts/check-provider-registry.py` checks your change.
  Bundled descriptor rows are reserved for established operators with reliable
  APIs, public documentation, and clear community demand; any other
  OpenAI-compatible or Anthropic-compatible endpoint works immediately via
  `[providers.<name>]` in `config.toml` without a bundled row.
- **Documentation.** You can fix a typo, an unclear step, a missing example or
  an instruction that no longer matches the product.
- **Bug fixes.** If there is no issue yet, describe the bug in the form by saying
  what you ran, what happened and what you expected.
- **Planned work.** You can take anything in a
  [milestone](docs/ROADMAP.md#releases) or anything labelled
  [help wanted](https://github.com/codewhale-hq/Codewhale/issues?q=is%3Aissue+is%3Aopen+label%3A%22help+wanted%22).
  Comment on the issue to claim it so two people do not build the same thing.

Large changes to planned work are easier in layers; see
[Large work](#large-work).

### What a planned-work issue gives you

Every issue a maintainer opens for planned work, and every release tracking issue, has the same parts, so you can pick one up without asking first:

- **Status:** what is on `main` already, with commit links, and what is still missing.
- **Ways to help:** each piece open to contributors, with the files to read, the command to test it locally (usually `scripts/dev-test.sh <crate> <filter>`) and what "done" means. Pieces that need no Rust, such as trying a feature and reporting exactly what happened, are listed first. A precise report is credited like code.
- **Being built by maintainers right now:** the parts someone already holds, so you don't build the same thing twice.
- **How to take a piece:** comment to claim it, then link your branch or patch on the issue.

If an issue for planned work is missing one of these, say so on it. That is a bug in the issue.

## How we work with you

- We reply by naming what you reported, diagnosed or fixed.
- A maintainer brings accepted work up to date with `main`, runs the platform
  checks and writes the changelog entry. You do not rebase around our changes.
- Your name is on the commit, as its author or co-author
  ([details](#how-your-contribution-lands)).
- You hear what was kept, adapted or left out, and why.
- We credit you in the changelog and in
  [the contributors list](docs/CONTRIBUTORS.md).
- If something is not ready or not a fit, we say what is blocked and what would
  change the answer.

## Getting Started

### Prerequisites

- Rust 1.89 or later (edition 2024)
- Cargo package manager
- Git

### Setting Up Development Environment

1. Fork and clone the repository:
   ```bash
   git clone https://github.com/YOUR_USERNAME/Codewhale.git
   cd Codewhale
   ```

2. Build the current engine and terminal:
   ```bash
   CODEWHALE_BUILD_SHA="$(git rev-parse HEAD)" cargo build --locked -p codewhale-cli
   ```

3. Run the tests near your change (see [Fast local loop](#fast-local-loop)):
   ```bash
   scripts/dev-test.sh tui your_test_filter
   ```

4. Run with development settings:
   ```bash
   ./target/debug/codewhale --version
   ./target/debug/codewhale
   ```

### Testing the latest source

The canonical source is [`codewhale-hq/Codewhale`'s `main` branch](https://github.com/codewhale-hq/Codewhale/tree/main).
Release candidates land there after their CI gates pass, so contributors can
test and build on the same source. Tagged downloads remain the latest published
release; their version can lag the development version on `main`.

For a fresh checkout of the current source:

```bash
git clone --branch main https://github.com/codewhale-hq/Codewhale.git
cd Codewhale
CODEWHALE_BUILD_SHA="$(git rev-parse HEAD)" cargo build --release --locked -p codewhale-cli
./target/release/codewhale --version
./target/release/codewhale
```

Include the commit shown by `--version` when reporting a problem. If you work
from a fork, add the canonical repository as `upstream` and fetch `upstream/main`
before starting a change; preserve any local work when updating your branch.

## Development Workflow

### Code Style

- Run `cargo fmt` before committing to ensure consistent formatting
- Run `cargo clippy` and address all warnings
- Follow Rust naming conventions (snake_case for functions/variables, CamelCase for types)
- Do not add new code comments; put the reasoning in the commit message

### Testing

- A bug fix may add the one regression test that would have caught it; no coverage for its own sake
- Run the tests near your change (see [Fast local loop](#fast-local-loop)).
  A maintainer runs the full test suite on Linux, macOS and Windows before your
  work lands (see [How Your Contribution Lands](#how-your-contribution-lands))
- Colocate unit tests beside the code they cover (standard Rust `#[cfg(test)]`
  modules), and add integration tests under the owning crate's `tests/`
  directory (for example `crates/tui/tests/` or `crates/state/tests/`). The
  repository root `tests/` directory is not used

### Pre-push verification

These are the commands CI runs on Linux (the `Fast gates` and `Lint` checks and the Linux
shards of `Sharded tests (ubuntu-latest)`). You do not need all of them before
sharing a branch: run `cargo fmt`, then check and test the crates you touched
(see [Fast local loop](#fast-local-loop)). Run the full set locally when a change
spans many crates:

```bash
python3 scripts/ci/fast-gates.py   # formatting, changelog, budgets, locales; compiles nothing
cargo clippy --workspace --all-targets --all-features --locked -- \
  -D warnings \
  -A clippy::uninlined_format_args \
  -A clippy::too_many_arguments \
  -A clippy::unnecessary_map_or
cargo test --workspace --all-features --locked
```

Clippy lints test, bench and example targets too (`--all-targets`), and the
three allowances above are the only ones CI and the release lane accept.

#### Fast local loop

The full gate above is what CI enforces, but you do not need it for every
edit. `crates/tui` is a ~500k-line crate, so the loop that stays fast is
the one that avoids rebuilding it more than necessary (numbers and the
reasoning are in [`docs/BUILD_PERFORMANCE.md`](docs/BUILD_PERFORMANCE.md)):

```bash
# 1. Type-check first (seconds after the first build; no codegen, no link).
scripts/dev-cargo.sh check -p codewhale-tui

# 2. Run only the tests near your change (one crate, one filter).
scripts/dev-test.sh tui fleet_setup
# or: scripts/dev-test.sh crates/command-contract/src/elapsed.rs

# 3. Run a whole crate's unit suite. scripts/dev-test.sh uses nextest when
#    it is installed (one process per test, all cores busy, slow tests
#    named; ~100 s here vs ~270 s with libtest).
cargo install cargo-nextest --locked      # once
scripts/dev-test.sh tui
scripts/dev-cargo.sh nextest run --workspace --all-features --locked

# 4. The suite CI runs on Linux (hosted CI runs it as parallel shards):
cargo test --workspace --all-features --locked
```

`.config/nextest.toml` already serializes the PTY suite and bounds the
integration tests that spawn the real binary, so `cargo nextest run` is
safe to use on the whole workspace (nextest does not run doctests; the
authoritative `cargo test` gate does). Tests must not depend on running in
the same process as another test (nextest gives every test its own
process); if a test needs the rustls crypto provider, install it in that
test as production does at startup.

On a machine with less than 16 GB of RAM (or when cross-compiling, e.g.
for OHOS), build one rustc at a time: `CARGO_BUILD_JOBS=1` (or `-j1`), one
crate at a time, `--lib` for tests, never `--workspace`/`--all-targets`.
The tui library needs ~6 GB for its own rustc and its unit-test build ~8 GB;
`cargo test --workspace` runs both at once. Numbers and the full recipe:
[`docs/BUILD_PERFORMANCE.md`](docs/BUILD_PERFORMANCE.md#low-memory-build-recipe-machines-with--16-gb-cross-builds).

If you work in several worktrees, do **not** share one `CARGO_TARGET_DIR`
by default: two cargos on the same target flock and serialize. Use
`scripts/dev-cargo.sh` / `scripts/dev-test.sh`, which give each workspace
its own Cargo `build-dir` (`{workspace-path-hash}` under
`${CODEWHALE_CACHE_ROOT:-${XDG_CACHE_HOME:-$HOME/.cache}/codewhale}`).
`CODEWHALE_DEV_CACHE=local` keeps `./target` if you want that.
`sccache` wraps rustc only when incremental compilation is already off
(`CARGO_INCREMENTAL=0` or `CODEWHALE_SCCACHE=1`) and `sccache` is on
`PATH`; a missing binary is a printed fallback, not an error. Override
the cache root with `CODEWHALE_CACHE_ROOT` — there is no machine-specific
default. A single shared `CARGO_TARGET_DIR` remains valid only for
serialized trunk work. See
[`docs/BUILD_PERFORMANCE.md`](docs/BUILD_PERFORMANCE.md).

Some checks are platform-bound or intentionally excluded from an ordinary
change. Choose them for the risk they answer rather than treating every
available suite as ritual. Visible TUI behavior is accepted in the actual
terminal at the sizes and interaction path affected by the change; the former
full-screen PTY assertion suite was removed because it froze layout and copy
while missing product quality.

- **Long-running process acceptance** should use a sealed local home, local
  fixtures, and the real binary. Record the terminal size, inputs, visible
  result, and any filesystem side effect instead of adding a full-screen
  golden.
- **OCR** (`image_ocr`) uses the macOS Vision framework or a locally
  installed `tesseract`; its platform-specific paths are
  `cfg(target_os = "macos")`-gated and depend on host tooling.
- **Seatbelt sandbox** tests are macOS-only (`cfg(target_os =
  "macos")` at the module level) and do not run elsewhere.

#### Local git hooks are optional

This repository does not install git hooks, and no hook installer
exists; CI is the enforced gate. If you want a local `pre-push` hook
that runs the commands above, add it yourself (`.git/hooks/pre-push` or
`git config core.hooksPath`). Constraints for any local hook:

- A hook must never push, tag, publish, deploy, mutate credentials, or
  rewrite the working tree (no auto-fix commits or silent file
  modification). It may only verify and report.
- To bypass your own hook for a knowingly documented reason (for
  example, pushing work-in-progress to your own fork branch), use
  `git push --no-verify` and say so when you share the branch. Bypassing a
  local hook does not make the gates pass — CI still runs them, and a
  bypassed gate must never be reported as a passing one.
- Release publication (tags, GitHub Releases, crates/npm artifacts) is a
  separate, owner-approved gate. Neither local hooks nor a green local
  run authorize any publication step.

### Commit Messages

Use clear, descriptive commit messages following conventional commits:

- `feat:` New feature
- `fix:` Bug fix
- `docs:` Documentation changes
- `refactor:` Code refactoring
- `test:` Adding or updating tests
- `chore:` Maintenance tasks

Example: `feat: add doctor subcommand for system diagnostics`

**Contributors do not edit the changelog.** A maintainer or agent landing a
user-visible change adds one changelog fragment in the same commit (see
[Changelog fragments](#changelog-fragments)); nobody edits `CHANGELOG.md` or
`crates/tui/CHANGELOG.md` between releases.

One check is enforced by CI: a `feat:` commit whose message mentions an
issue (`#N`) must leave `#N` in a fragment (or `CHANGELOG.md`) in the same
change (`scripts/release/check-feature-release-notes.sh`). As a contributor, put
issue numbers in the Contribution issue instead of in `feat:` commit messages;
the maintainer who lands the work writes the fragment.

#### Changelog fragments

Every commit used to edit the top of the 14k-line `CHANGELOG.md`, so parallel
worktrees conflicted on every rebase. A user-visible change now adds one new
file, `changes/<unique-slug>.md`:

```markdown
---
section: Fixed
issues: #1234
prs: #1240
credit: @handle
---
One entry, written for users. It may wrap across lines.
```

- `section` is required: `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`
  or `Security`.
- `issues` and `prs` are optional comma-separated `#N` lists; `credit` is an
  optional comma-separated `@handle` list. The compiler renders them as the
  usual linked "Thanks @handle (#N)." suffix, and the credit and
  feature-receipt gates read them before release.
- The body is one entry. Use a slug unique to the change so two worktrees never
  touch the same file. Entries land in each section in file-name order.
- `python3 scripts/release/compile-changelog.py --check` validates every
  fragment (an unknown section, empty body, bare issue number or second entry
  fails). The fast gates run it in CI and on every landing.
- An optional `highlight: One short line` lists the change in the nightly
  highlights; `highlight.<locale>: ...` translates that line.

At release time `scripts/release/prepare-release.sh X.Y.Z` (stable versions
only; a prerelease leaves fragments pending) runs
`scripts/release/compile-changelog.py X.Y.Z`, which folds the fragments (and
anything still under `## [Unreleased]`) into `## [X.Y.Z]` in Keep a Changelog
section order, adds the compare link, deletes the fragments and regenerates
`crates/tui/CHANGELOG.md`. Preview with `--dry-run`. Publication
(`check-versions.sh --require-dated-release`) fails while a fragment is still
pending, so a late note cannot be skipped.

**AI-assistant co-author trailers are fine.** Using an assistant is welcome and
needs no disclosure, and CI no longer rejects an auto-appended
`Co-authored-by: <some tool>` line. What we do care about is that the humans who
did the work are named — `Co-authored-by` feeds the GitHub contribution graph.
Remove an auto-appended line only if you want to:

```bash
git rebase -i origin/main   # reword each commit, delete the Co-authored-by line
```

Co-author a *person* freely; the address must be their GitHub-linked one
(`id+login@users.noreply.github.com`) or the credit does not register.

## How Your Contribution Lands

Open a [Contribution](https://github.com/codewhale-hq/Codewhale/issues/new?template=contribution.yml) and describe the change. A branch on your fork, a
commit, a gist or a pasted patch is optional, and so is finishing it. Name anyone
else whose commits are in the branch.

1. **A maintainer, or an agent working for one, reads it**, asks questions on the
   issue, and reviews the whole diff if there is one.
2. **They list what your work does**, including the edge cases it handles, and
   decide for each one whether it is kept, adapted or left out. If something would
   be adapted or left out, they post that list on the issue before landing it, so
   you can correct a misreading.
3. **They bring it up to date with `main`**, resolve conflicts and add the
   changelog fragment. A second person or agent reviews the integrated change.
   Maintainers resolve the findings and run the full suite on Linux, macOS and
   Windows on the exact commit.
4. **It lands on `main`, and the issue gets a note** with the commit, what was
   kept, adapted and left out, and a reminder that a landing is not a release.
   An issue that was fully delivered closes as completed. One that still has work
   in it stays open.

If you want hosted CI on your branch before that, ask on the issue: a maintainer
reviews the branch, pushes it to a `ci/*` branch here, runs the checks and links
the run. You can also test `main` or a release candidate before it ships and tell
us what differs on your setup.

### Your credit

- When your diff lands, you are the commit's **author**. When it is adapted or
  rebuilt from your design, reproduction or prototype, you are a
  **`Co-authored-by`**. Both use your GitHub-linked address, so the commit counts
  on your profile.
- The commit says `Integrated from #N by @your-handle`, with the number of your
  issue.
- A maintainer adds your line to `.github/AUTHOR_MAP` and credits you in
  `CHANGELOG.md`, [`docs/CONTRIBUTORS.md`](docs/CONTRIBUTORS.md) and the website's
  release credits. You do not edit those files.

### If you open a pull request

It is welcome, and nothing closes it automatically. A maintainer reads it the same
way, runs the platform checks, adds the changelog and credit entries, and merges
accepted pull requests onto `main` with a thank-you note linking the merge commit
so GitHub marks the pull request merged and preserves your native contribution
credit. Manual closure is reserved for declined or already-superseded pull
requests. Pull requests here do not run the test suite, so the Contribution form
is also available if you prefer starting from an issue.

### What helps it land

1. **Keep it to one change.** One bug fix or one feature; do not mix a refactor
   with a feature.
2. **Start from current `main`.** If `main` moves, you do not need to rebase.
3. **Include the regression test** for a bug fix, or for a new contract between
   components.
4. **Say which layer it replaces** if you add a layer, module or abstraction, and
   update the docs your change makes wrong.
5. **Ask before touching the trust boundary.** That includes auth and credential
   flows, sandbox policy, publishing and release plumbing, and `prompts/` content.

## Large work

Start with one issue that names the intended slices and what each one leaves out.
Share each slice as its own Contribution that links the issue, keep it to one
behavior boundary, and say which earlier slice it builds on and which commands you
ran. Everything targets `main`. Config and schema changes need round-trip or
migration-preservation tests.

## Labels

Issues and pull requests are labelled by `.github/workflows/triage.yml`, which
only ever adds labels that already exist. Pull requests get their labels from
the paths they change and their conventional-commit title prefix; issues get
them from the title and form answers.

| Family | Meaning |
| --- | --- |
| `area:*` | The subsystem or client: `tui`, `core`, `tools`, `mcp`, `state`, `sandbox`, `plugins`, `providers`, `runtime-api`, `install`, `localization`, `ci`, `desktop`, `web`, `mobile`, `remote-control`, `subagents` |
| `os:*` | Platform-specific behaviour: `windows`, `macos`, `linux`, `freebsd`, `ohos` |
| `priority:p0` / `p1` / `p2` | Set by a maintainer; `release-blocker` still marks work that must land before a release |
| `bug`, `enhancement`, `documentation`, `question`, `cleanup`, `performance`, `security` | What kind of change it is |
| `accessibility` | Screen readers, keyboard use, contrast, motion |
| `contribution` | Opened with the Contribution form |
| `contributor:external` | Opened by someone outside the maintainer team |
| `lang:zh` | Written in Chinese |
| `needs-triage`, `needs-info`, `agent-in-progress`, `needs-human`, `keep-open`, `pinned`, `stale` | Workflow state; other workflows read these names |
| `agent-ready` | Maintainer grant: the issue is ready for an autonomous agent. Absent means not startable; the Agent task form does not apply it |

Release targeting uses milestones, not version labels.

## Working with an agent

Using an AI assistant is welcome and needs no disclosure. Codewhale is used to
work on Codewhale, and many fixes here began as a person pointing an agent at
an issue.

What makes agent-assisted work easy to land is the same as for any other: a
specific reproduction, a small diff, the checks you ran, and a description of
the trade-off. Keep each contribution to one friction point, and put a list of
ideas for improvement in an issue.

Do not point an agent at auth, credentials, sandbox policy, publishing and
release plumbing, provider policy, telemetry, sponsorship, branding or global
prompts without a maintainer's agreement on the issue first.

Maintainers write some issues with the
[Agent task](.github/ISSUE_TEMPLATE/agent-task.yml) form so that an agent with
no other context can finish them. The form does not apply `agent-ready`: a
maintainer grants that label during triage, and its absence means an agent must
not start the issue. Agents and maintainers follow
[docs/AGENT_ETHOS.md](docs/AGENT_ETHOS.md).

## How maintainers ship

Maintainers and their agents work in short-lived worktrees from `origin/main`.
After independent review and verification, maintainers fast-forward `main`
with the checks they ran in each commit message. Every push
to `main` runs a fast preflight. The landing workflow reuses a successful full
Linux, macOS and Windows CI run for the pushed commit, or dispatches a full run
if it cannot verify one. A release also needs a green `release-candidate.yml`
run on the exact commit being released. Follow the sequence in
[docs/RELEASE_RUNBOOK.md](docs/RELEASE_RUNBOOK.md).

Contributed work lands the same way, as described in
[How Your Contribution Lands](#how-your-contribution-lands).

## Project Structure

Codewhale is a Cargo workspace with one Engine implementation in
`crates/engine/src/core/engine/`. The public `codewhale` executable links the
TUI/runtime library; interactive sessions, noninteractive runs and the Runtime
API share that Engine.

| Path | Purpose |
| --- | --- |
| `crates/cli/` | Public command entrypoint, configuration commands and runtime dispatch |
| `crates/engine/` | Agent Engine, turn loop, tools, sub-agents, hooks, MCP and extension host |
| `crates/tui/` | Interactive terminal UI, keybindings, views and presentation |
| `crates/app-server/` | Runtime API HTTP/SSE server and embedded local web client |
| `crates/core/`, `crates/protocol/`, `crates/state/` | Request construction, session/turn types, protocol framing and persistence |
| Other `crates/` | Shared configuration, credentials, localization, telemetry, workflow and packaging support; see each Cargo manifest |
| `web/` | Public Next.js website and documentation; separate from the embedded Runtime web client |
| `telemetry-ingest/`, `telemetry-stats/` | Telemetry ingestion/stats Cloudflare Workers, schemas and service tests |
| `extensions/`, `integrations/` | Editor integration and external-service bridges |
| `npm/`, `packaging/` | npm wrappers/SDK and platform installation definitions (AUR, Docker, FreeBSD, Nix, WinGet) |
| `deploy/` | Deployment templates consumed by setup scripts, including Tencent Lighthouse services |
| `.codewhale/` | Repository authority policy, project hooks, Fleet definitions and checked-in workflow examples |
| `brand/`, `pet/` | Source artwork, brand variants and whale companion sources used by the README, website and terminal |
| `docs/` | User/developer documentation, schemas, fixtures and referenced release material |
| `scripts/`, `.github/`, `.cnb.yml` | Development, validation, CI and release tooling |
| `patches/`, `vendor/` | Vendored dependency fixes and workspace-owned forks, including their licensing files |

### Desktop, shared web UI, and hosted service

This repository accepts code contributions to the Engine, CLI/TUI, Runtime API,
the embedded `codewhale web` client, and the public `web/` website and docs.
The Desktop app and shared React web UI are developed in the separate
`codewhale-app` repository, and the hosted platform is developed in
`codewhale-platform`. Those repositories and their workflow artifacts may
require access that external contributors do not have.

For Desktop or shared-web integration work that belongs in this repository,
contribute to the Runtime API, web host/bootstrap code in `crates/app-server`,
or the embedded client. Bug reports and UX feedback for the other surfaces are
still welcome here. See [the browser client guide](docs/WEB.md#serving-the-shared-app-build)
for the access requirements around a shared `apps/web` build.

Generated files that the product embeds or validates, such as model catalogs,
website facts and schemas, remain tracked with their generators. Keep local
critique output, temporary verification reports and personal operator
instructions outside the tracked product tree; describe the change and its
validation in the Contribution issue. Do not copy workspace-level operator
`AGENTS.md` or `CLAUDE.md` files into this repository.

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for the runtime data flow and
[the build guide](docs/BUILD_PERFORMANCE.md) for crate dependencies and local
verification.

## Security

Please do **not** open a public issue for a vulnerability. See
[SECURITY.md](.github/SECURITY.md) for private reporting.

## Code of Conduct

Be respectful and inclusive. We welcome contributors of all backgrounds and
experience levels. See [CODE_OF_CONDUCT.md](.github/CODE_OF_CONDUCT.md).

## License

By contributing to Codewhale, you agree that your contributions will be
licensed under the MIT License.

## Questions?

Ask in [Discussions](https://github.com/codewhale-hq/Codewhale/discussions) or
on [Discord](https://discord.gg/37gfS3ksug), or add the maintainer, Hunter, on
WeChat (`hunterbown`) and ask to join the Whale Brothers group. Everyone is
welcome.
