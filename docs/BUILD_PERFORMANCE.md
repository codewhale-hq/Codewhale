# Build and test performance

> 阅读简体中文版：[zh_hans/BUILD_PERFORMANCE.md](zh_hans/BUILD_PERFORMANCE.md)。

Measured facts about how long Codewhale takes to build and test, what was
changed to make the contributor loop faster, and what is deferred. Numbers
are from one machine (Apple Silicon, 14 cores, rustc 1.97.0, Xcode 26.2
`ld-1230`) taken while four other cargo jobs were running (1-minute load
average 10–27, recorded next to each number), so treat them as relative
before/after evidence, not benchmarks.

> Split plan: [TUI deconstruction](design/TUI_DECONSTRUCTION.md) contains the
> current source audit, target crate map and extraction order. Measurements
> below are historical; the B3/deferred candidate lists are not an execution queue.

## October 22, 2026: shared Engine future boundary

The 0.10.2 candidate's `crates/tui/src` has 1,040 Rust files and 1,279,727
physical lines including tests. Filtering test names still compiles the one
large library-test target. The older measurements below describe an earlier
source tree and compiler.

Two successive local builds on the 14-core Apple Silicon machine, with Rust
1.99.0, the same incremental cache, features and development profile:

| Candidate build | Wall time |
| --- | ---: |
| Shared Engine loop returned its full concrete future | 29m 31s |
| `Engine::run_owned` returned a boxed `Send` future | 2m 24s |

A native sample of the first build found recursive trait-obligation work during
monomorphization and MIR validation on one compiler thread. The existing shared
loop now erases its future type at that boundary; root and child engines retain
the same event loop. It adds one allocation per Engine invocation. The second
build also corrected three existing test assertions and collected Cargo
`--timings`. These are warm local observations, not an isolated benchmark or a
cold-build, release-build or cross-platform speedup promise. The 2,172 captured
inputs stayed unchanged during each build and its focused checks; 58 relevant
existing checks passed after the boundary change. Final release validation is
separate.

Keep incremental compilation and the existing line-table debug setting for the
local edit loop. Finish a coherent batch before compiling, then reuse its test
binary for relevant filters while inputs stay unchanged. Capture timings on a
build already needed for validation. The structural follow-up remains the
[TUI deconstruction](design/TUI_DECONSTRUCTION.md): move implementation and its
existing tests together so each subsystem can build independently.

## Measuring a local build

Use `scripts/dev-test.sh --status` to record the active cache settings. Compare
the same crate, profile and filters on the same machine. Record compile time
separately from test execution and distinguish cold builds from warm reruns.

- Dependencies are already trimmed (`reqwest` rustls-no-provider, `image`
  png only, `syntect` default-fancy, `rmcp` no default features, `mimalloc`
  no default features). `cargo tree -d` shows only routine duplicates
  (`toml` 0.8/1.1, `thiserror` 1/2, `strum` 0.27/0.28, `syn` 2/3,
  `sha2` 0.10/0.11) that come from third-party crates, not from workspace
  choices. The global allocator is mimalloc by default; the off-by-default
  `rusty-alloc` cargo feature on `codewhale-cli` swaps it for
  the pure-Rust `rusty_alloc` remake (#5872). Use
  `cargo build -p codewhale-cli --no-default-features --features rusty-alloc`
  to exclude mimalloc and its C build dependency.
  Cargo features are additive: `--features rusty-alloc` alone retains the
  default mimalloc dependency even though the Rust allocator handles allocations.
  This removes the allocator's C build path; other native dependencies may still
  require a C toolchain. With neither allocator feature, the standard library
  system allocator is used.
- `[profile.dev] debug = "line-tables-only"` is already set (#5246) and
  Cargo already uses `split-debuginfo = unpacked` on macOS.

### A1 cache topology (desk-local, not committed)

New-worktree cold `cargo test -p codewhale-tui --lib --locked --no-run`,
same machine, back to back:

| Topology | Wall | CPU (user) | Notes |
| --- | --- | --- | --- |
| Per-worktree fresh target (control) | 127 s | 329 s | A0 |
| One shared `CARGO_TARGET_DIR` (warm from another worktree) | 121 s | 188 s | deps reused; every workspace crate recompiles (path-keyed); no lock waits observed; target 14 GB |
| `build.build-dir = ".../{workspace-path-hash}"` per workspace + warm shared `sccache` (`CARGO_INCREMENTAL=0`) | 107 s | 161 s | 73.6 % sccache hit rate (all 337 Rust dep units hit; the 125 misses are workspace crates); 2.7 GB build dir per workspace + 483 MB cache; the same command that *populated* the cache took 108 s / 157 s CPU |

Wall time is the tui crate in every topology; the topologies buy CPU
(~50 %), which is what matters when several checkouts build at once.
Recommended user-level `~/.cargo/config.toml` (adjust the two roots):

```toml
[build]
# One build root for every checkout; each workspace gets its own subdir,
# so worktrees never wait on each other's target lock.
build-dir = "/path/to/cache/codewhale/build/{workspace-path-hash}"
# Optional: reuse dependency compilation across checkouts.
# rustc-wrapper = "sccache"
```

`sccache` was installed with `brew install sccache` on this machine for the
measurement.

### Public helper (A1/A5) — what `dev-test.sh` actually does now

`scripts/dev-test.sh` previously only mapped an area to `cargo test -p`.
It did **not** activate the measured build-dir + sccache topology, so a
new worktree still paid a cold compile into `./target`.

`scripts/dev-cache.sh` is the portable opt-in helper.
`scripts/dev-cargo.sh` and `scripts/dev-test.sh` source it.

| Class | What changed | What it is not |
| --- | --- | --- |
| **Compile-time** | `scripts/dev-test.sh` / `scripts/dev-cargo.sh` set `CARGO_BUILD_BUILD_DIR=$CODEWHALE_CACHE_ROOT/build/{workspace-path-hash}` so concurrent worktrees do not contend on one Cargo lock (`CODEWHALE_DEV_CACHE=local` keeps `./target`; Cargo < 1.91 falls back to a workspace-scoped `CARGO_TARGET_DIR`). | Not a smaller rustc compilation unit; workspace crates still recompile. |
| **Compile-time (sccache)** | Sets `RUSTC_WRAPPER=sccache` and `SCCACHE_DIR=$CODEWHALE_CACHE_ROOT/sccache/<rustc-commit>` only when incremental compilation is already off (`CARGO_INCREMENTAL=0` or `CODEWHALE_SCCACHE=1`) and `sccache` is on `PATH`. | Not enabled for everyday incremental loops (sccache cannot cache incremental units); a missing binary prints a fallback notice instead of failing. |
| **Test runtime** | Uses `cargo nextest run` when `cargo-nextest` is on `PATH` (`CODEWHALE_DEV_NEXTEST=0` forces libtest), exports `RUST_MIN_STACK=16777216` when unset, and isolates test `HOME` via `scripts/with-hermetic-test-home.sh`. | Not a compile-time optimization; nextest skips doctests (`cargo test --doc` remains a separate gate). |
| **Ergonomics** | `scripts/dev-test.sh --list` and path prefixes map workspace crates (for example `app-server`, `engine`, `workflow-py`, `tui`), and `scripts/dev-cache.sh --status` / `--self-check` print the active topology. | Does not change product behavior. |

### A2 nextest in CI

`cargo test --workspace --all-features --locked --doc` inventoried
**3 passing / 8 ignored doctests across 21 crates**. All 8 ignored fences
were in codewhale-tui, which has no runnable doc example and now sets
`doctest = false`, so its doc pass is skipped (the new inventory is not
re-measured yet). CI keeps the doc run as a separate step next to
`cargo nextest run --workspace --all-features --locked --profile ci`.

### A3/A4 (not adopted, measured)

Frontend and codegen split the tui unit roughly evenly (14 s / 14 s
incremental); the linker is a small part of that and dependencies are
already warm after the first build, so `[profile.dev.package."*"]
opt-level = 1` (paired result above), `-Wl,-dead_strip`, and other
`RUSTFLAGS` stay out of the repo (they would apply to shipped profiles);
`split-debuginfo` is already `unpacked` on macOS.

## Peak memory (why OHOS/Windows builds see two ~4 GB rustc processes)

Sampled `ps -o rss` once a second for every rustc under this lane's target
dir (`backups/compile-speed-evidence-20260815/rss-sample.sh`,
`mem-incremental.log`, `mem-cold-cgu.log`); one rustc per row.

| Unit | Mode | Peak RSS | Wall | Load |
| --- | --- | --- | --- | --- |
| `codewhale-tui` lib (dev) | incremental, cgu 256 | 3.3 GB | 12–14 s | 6.3 |
| `codewhale-tui` lib test | incremental, cgu 256 | 6.0 GB | 21–28 s | 6.3 |
| `codewhale-tui` lib (dev) | non-incremental (`CARGO_INCREMENTAL=0`), cgu 16 | **6.0 GB** | 78 s | 5.5 |
| `codewhale-tui` lib test | non-incremental, cgu 16 | **8.0 GB** | 105 s | 5.5 |
| `codewhale-tui` lib test | non-incremental, `codegen-units = 4` | 6.1 GB (−24 %) | 145 s (+38 %) | 5.5 |
| `codewhale-tui` lib test | non-incremental, `codegen-units = 1` | 7.8 GB (−3 %) | 161 s (+53 %) | 5.5 |
| next-largest units (codewhale-config, rmcp, tokio, schemaui, codewhale-workflow) | either | 0.4–0.7 GB | — | — |

So a plain `cargo build -p codewhale-tui` needs ~6 GB for one rustc, the
unit-test build ~8 GB, and `cargo test --workspace` (or `--all-targets`)
schedules the lib and lib-test units of the tui crate concurrently with
the CLI, which is exactly the "two rustc processes at ~4 GB each" a
community member reported while cross-compiling for OHOS on Windows (RSS
accounting differs by OS; the shape is the same). The inline test modules
add ~2 GB (+33 %) to the crate's peak; generic bloat is the driver on both
axes (8.1 M LLVM lines, `rust_i18n` closure 312 k, serde `Deserialize`
expansions for the config structs). Fewer codegen units trade a little
peak for a lot of wall time and are not adopted by default.

### Low-memory build recipe (machines with < 16 GB, cross-builds)

```bash
# One rustc at a time: the tui lib and its unit-test build never overlap.
export CARGO_BUILD_JOBS=1            # or: cargo build -j1 ...
# Only the crate you are working on, only its library:
cargo build -p codewhale-tui
cargo test  -p codewhale-tui --lib -- <filter>
# Do NOT use --workspace/--all-targets on a small machine; run crates one
# at a time (scripts/dev-test.sh <area> picks the narrowest command).
# Optional, if 8 GB for the unit-test build is still too much (slower):
export CARGO_PROFILE_DEV_CODEGEN_UNITS=4   # ~6 GB peak, ~+40 % wall
# Cross-builds (e.g. OHOS) inherit the same numbers: add -j1 to the
# cargo/ohrs invocation and build the release profile, which peaks lower
# than the unit-test build because it carries no test modules.
```

### B1 (megatest peel) — audited, not landable under the constraints

The six largest inline test files (tui/ui/tests.rs 22.1 k lines / 643
tests, tools/subagent/tests.rs 18.7 k / 448, core/engine/tests.rs 17.8 k /
358, config/tests.rs 12.7 k / 393, runtime_threads/tests.rs 9.3 k / 141,
runtime_api/tests.rs 9.1 k / 151) reference crate internals 826 / 226 /
627 / 85 / 152 / 217 times respectively (`crate::llm_client::mock`,
`crate::test_support::{EnvVarGuard, lock_test_env}`,
`core::engine::mock_engine_handle`, `crate::tui::app::App`, …), and the
codewhale-tui library exposes four `pub` items in total. Every one of them
is white-box; none can move to `crates/tui/tests/` without making the
module tree public, which this lane was told not to do. The lever this
would have bought — the ~2 GB / ~35 s that the test modules add to the
lib-test unit — needs a decision first: either a `#[doc(hidden)] pub mod
test_api` (a deliberately public, unstable surface for the ~30 symbols the
black-box subsets use) or accepting that the unit suite stays inside the
crate. Recorded here rather than done.

### B2 landed (leaf types out of codewhale-tui)

| Move | Lines out of tui | Consumers changed |
| --- | --- | --- |
| `core/tool_parser.rs` → `codewhale_core::tool_parser` | 662 | 0 (re-export; integration harness imports instead of `#[path]`) |
| `tls.rs` → `codewhale_release::tls` | 21 | 0 (`use codewhale_release::tls;` at the crate root) |
| `AppMode` (+ pure impl) → `codewhale_config::AppMode`; localized picker strings stay as `AppModeUi` | ~150 | 3 files import the trait |
| `ApprovalMode` (+ pure impl) → `codewhale_execpolicy::ApprovalMode` | ~60 | 0 (re-export) |

Together ~0.9 k of the crate's 746 k lines: correct dependency direction
established, no measurable change to the tui unit's time or RAM yet (the
lib-test peak above, 8.0 GB, was sampled after these moves). Not moved,
with the reason: `ReasoningEffort` — its impl takes the TUI-defined
`ApiProvider` (`crates/tui/src/config.rs`) and calls
`crate::config::is_exact_*_k3_route` / `crate::provider_lake`, so
`ApiProvider` has to move first (B3, below); `approval/policy.rs` (risk
classify) depends on `command_safety` and `auto_review`; `hashing.rs` is
15 lines of sha2 wrappers with 53 call sites and no compile-time value on
its own; the uncompiled `core/runtime_contract/{budget,context,ledger,
manifest,profile,progress,retry,terminal,work}.rs` have zero consumers and
zero build cost (`core/mod.rs` documents them as staged scaffolding,
TUI-DOG-017) — left as they are.

### B3 order

This list predates the Engine extraction, and its paths are as they were then.
`client`, `core`, `fleet` and `tools` now live in `crates/engine/src`, the
runtime `config` in `crates/runtime/src/config.rs`, and the `ApiProvider` enum
is gone.

1. `ApiProvider` + the exact-route helpers (`is_exact_*_route`) out of
   `crates/tui/src/config.rs` into codewhale-config, unblocking
   `ReasoningEffort`. **Not started, and now the critical path** — see
   item 4.
2. **Landed.** `localization` + `locales/*.json` →
   `codewhale-localization` (the 312 k-line `rust_i18n` closure left the
   tui unit; locale-only edits no longer rebuild the TUI).
3. **Landed.** `palette` → `codewhale-palette`; `command_safety` →
   `codewhale-execpolicy` (it already owned `ApprovalMode`, so that move
   removes a dependency edge rather than adding one).
4. `client/` (provider wire adapters) → `codewhale-client`: **blocked on
   item 1, not merely ordered after it.** With doc comments and
   `#[cfg(test)]` blocks excluded, `client` still has 20 production
   `crate::` edges. Three of them are hard:
   - `crate::config` — `Config`, `ProvidersConfig`, `ProviderConfig`,
     `TuiConfig`, `ApiProvider`, `RetryPolicy`, `validate_route`,
     `wire_model_for_provider_route` and ~130 provider base-URL / model-id
     constants. `crates/tui/src/config` is 29.7 k lines and itself reaches
     `config_persistence`, `oauth`, `credentials`, `tui`, `fleet`,
     `goal_loop`, `sandbox`, `lsp` … in production, so it cannot follow
     `client` out.
   - `crate::tools` ⇄ `client` is a genuine cycle: `client` uses
     `tools::schema_sanitize`, `tools::large_output_router` and
     `tools::truncate`, while `tools/{spec,review,registry,rlm,verify,
     speech,fim,web_search,web/backend,subagent/advisor}.rs` use
     `client::{CodewhaleClient, ProviderNativeSearchClient,
     ProviderNativeSearchRequest, SpeechSynthesisRequest,
     RemoteControlInferencePermit}`.
   - `crate::core` ⇄ `client` is the same shape: `client` uses
     `core::events::bounded_tool_projection_warning_names`, while
     `core/{engine,engine/preview,engine/dispatch,engine/turn_loop,
     engine/reviewer,protocol_parity}.rs` use `client::{CodewhaleClient,
     PreparedOutboundRequest, canonical_json, parse_usage,
     is_reasoning_replay_placeholder, redact_url_for_display}`.
   Item 1 is therefore the whole precondition: move `ApiProvider`, the
   exact-route helpers and the provider constants into codewhale-config
   first, then re-measure the `tools` and `core` cycles.
5. **Landed as the tractable part of item 4.** `models` +
   `model_catalog` → `codewhale-models` (1,835 lines, 140 consumer files).
   These sit directly under `client` on its dependency spine, had exactly
   one production edge between them and none to the rest of the TUI, and
   `models` was already half a re-export facade over
   `codewhale_core::{request, role}`.
6. Then `fleet/`, `tools/`, `core/engine` — each behind the crate boundary
   its tests already respect, measured with the A0 table.

## Two builds per machine

`scripts/dev-cargo.sh` and `scripts/dev-test.sh` hold one of
`CODEWHALE_BUILD_SLOTS` (default 2) machine-wide build slots
(`<cache root>/build.lock`, then `build.lock.1`, ..., via
`scripts/build-lock.py`) while Cargo compiles. A `cargo test` or
`cargo nextest run` compiles with `--no-run` under the slot, then runs its test
binaries without it; a doctest run (`--doc`) holds it throughout, because
rustdoc compiles each doctest as it runs. Cargo's own lock is
per target directory, so agents building into different target dirs once ran
unbounded and exhausted memory. Two slots is the founder's 2026-10-25 setting
for a 36 GB M4 Max: the tui unit-test rustc peaks near 8 GB, and one huge
crate keeps most cores idle during its front end, so a second build roughly
doubles throughput. A build beyond the slot count waits and prints every
holder. Set `CODEWHALE_BUILD_SLOTS=1` on a smaller machine,
`CODEWHALE_BUILD_LOCK=0` to skip the lock, or `CODEWHALE_BUILD_LOCK_FILE` to
name the slot-0 lock file. A self-hosted CI runner on the same machine joins the lock when its
`.env` sets `CODEWHALE_BUILD_LOCK_FILE` to the same path: the macOS suite's
Build job (`ci-test-suite.yml`) then holds it from the first test build through
the doctests, with `CARGO_BUILD_JOBS=6`. That job and its single shard run on
the `codewhale-mac` runner only for a `ci.yml` dispatch in this repository with
the `macos_runner` input `self-hosted`, or `default` while the
`CW_SELF_HOSTED_MAC` repository variable is `true`.
`gh variable set CW_SELF_HOSTED_MAC -R codewhale-hq/Codewhale --body false`
sends every run back to hosted macOS (three shards, one Cargo job). There the
job keeps its target, `CARGO_HOME` and `RUSTUP_HOME` under the runner's work
directory (`ci-state/`), starts an empty target when `rustc -V` changes or the
disk has under 100 GiB free, and uses a per-job `TMPDIR` it removes at the end.
The lock is advisory: Cargo started
directly, outside these scripts, does not take it, and on platforms without
`fcntl` (Windows) the build runs unlocked after a warning.

## What changed (this lane)

1. **`scripts/dev-cache.sh` / `scripts/dev-cargo.sh` activate the measured
   isolated build-dir topology** from `scripts/dev-test.sh`. New worktrees
   no longer compile into a private cold `./target` unless the helper is
   disabled. sccache is opt-in and incremental-gated. Script self-checks
   live in `scripts/dev-cache.test.sh` and `scripts/dev-test.sh --self-check`
   (`scripts/dev-test.test.sh` was removed in `d64b9429b7`).
2. **`cargo nextest` is supported and documented** (`.config/nextest.toml`).
   Same test binaries, one process per test, so the tui unit suite runs in
   ~100 s instead of ~270 s here and slow or hanging tests are named instead
   of stalling the binary. The PTY binary is pinned to one test at a time
   (it drives pseudo-terminals and shared mock servers; today it serializes
   on an in-process mutex, which nextest's process-per-test model would
   otherwise bypass), and the integration binary that spawns the real
   `codewhale` executable is capped at four concurrent tests so its 30 s
   start-up budgets survive a fully loaded machine.
   `cargo test --workspace --all-features --locked` remains the
   authoritative gate; nextest is the local loop.
3. **Three tests depended on test order** and only passed because another
   test in the same process had installed the rustls crypto provider first:
   `codewhale-tui mcp::sse::endpoint_tests::message_before_endpoint_is_rejected_instead_of_buffered`,
   `codewhale-app-server tests::failed_config_set_keeps_the_stdio_bridge`,
   and `tests::successful_config_set_still_invalidates_the_stdio_bridge`.
   Each now installs the provider itself, exactly as production does at
   startup. No runtime code changed.
4. **CONTRIBUTING.md has a "Fast local loop" section**: `scripts/dev-cargo.sh`
   / `scripts/dev-test.sh` first, targeted `-p` filters, nextest, isolated
   per-worktree build dirs, and the optional accelerators below. A shared
   `CARGO_TARGET_DIR` is documented only for serialized trunk work.

## Turn future measurements (#7925)

The 0.10.7 candidate at `a30ab7d88bb` binds the pinned `Engine::run_turn`
future to `BoxFuture`. The runtime thread manager still uses its concrete
pinned future. Both paths keep the original heap allocation for Windows
stack headroom. The type annotation changes dispatch without adding a
second allocation.

On 2026-12-31, a 14-core Apple M4 Max with 36 GB RAM and rustc 1.100.0
ran `cargo check --timings --locked -p codewhale-engine --lib` with four
jobs, incremental compilation off and dev debug info disabled. After
warming the cache, each check touched `core/engine.rs` to recheck the
Engine. The baseline removed the Engine type annotation. The manager
variant applied the annotation only to the turn-start future.

| Variant | Round 1 (s) | Round 2 (s) | Round 3 (s) | Median (s) | Earlier cloud median (s) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Concrete pinned futures | 208.705 | 195.750 | 225.374 | 208.705 | 43.044 |
| Engine only | 183.706 | 193.071 | 199.505 | 193.071 | 40.202 |
| Manager only | 188.761 | 199.174 | 189.120 | 189.120 | 50.729 |

The starting variant rotated each round. The Engine check was faster
than baseline in all three local rounds and in the earlier cloud median.
The manager result changed direction between machines. The candidate
keeps the Engine annotation alone. These are warm compile checks on a
shared machine. They do not measure runtime speed or Windows stack use.

## Measured and deliberately not adopted

- `[profile.dev.package."*"] opt-level = 1` (dependencies optimized once,
  workspace crates untouched). Paired measurement, back to back, same
  target layout: cold `cargo test -p codewhale-tui --lib --no-run` from an
  empty target went 148 s → 193 s (user 347 s → 778 s); the tui unit suite
  under nextest went 96 s → 81 s; incremental rebuilds are unchanged. A
  ~15 % faster test run is not worth a 2.2× more expensive cold build for
  people trying to build Codewhale for the first time. Contributors who
  mostly re-run tests can opt in locally by adding that table to a
  user-level `~/.cargo/config.toml` `[profile.dev.package."*"]` section.
- Extra `RUSTFLAGS`/linker flags in a repo `.cargo/config.toml`
  (`-no_deduplicate`, alternative linkers). Rustflags apply to every
  profile and would change shipped binaries; the macOS system linker is
  already `ld-prime`, and the measured incremental link cost is inside the
  12–19 s incremental numbers above. Documented as optional local
  accelerators instead.

## Deferred: split `codewhale-tui`

The single lever left that changes the shape of the numbers is splitting
the crate so a change to a leaf module does not re-typecheck 600k lines
and re-link a 357 MB test binary. Mechanical candidates, in dependency
order (each already only depends on `codewhale-config`/`codewhale-paths`
plus third-party crates, and each is consumed through a single module
path today):

| Candidate crate | From | Why it is a clean cut | Consumers to re-export from |
| --- | --- | --- | --- |
| `codewhale-glyphs` | `crates/tui/src/tui/glyphs.rs` | Constant tables + pure fns; no crate-internal deps. | `crate::tui::glyphs` |
| `codewhale-i18n` | `crates/localization/src/lib.rs` + `crates/localization/locales/*.json` | The `rust_i18n::i18n!` macro compiles all 15 packs into whichever crate hosts it; moving it out means locale-only edits no longer rebuild the TUI. `MessageId` is a plain enum. | `crate::localization` |
| `codewhale-mcp-transport` | `crates/engine/src/mcp/{sse,stdio,external_import}.rs` | Already talks to `codewhale-mcp`; the reviewed-launch binding is the only tui coupling. | `crate::mcp` |

The first two have landed: the glyphs in `crates/tui-kit/src/glyphs.rs` and the
localization in `crates/localization`. The MCP transport files moved with the
rest of `mcp` into `crates/engine` and are not a separate crate.

Rules for the split: pure moves plus `pub use` re-exports at the old
paths, no behavior change, one crate per PR, each PR measured with the
table above (cold build, incremental build, incremental test build,
`cargo test -p codewhale-tui --lib --no-run`). Expected win: the tui
frontend time drops with lines removed; the test-binary link is unchanged
until the tests that live with those modules move with them.

## Provider-module links removed for a future provider crate (#7920)

Four internal cuts reduce the links between the provider-facing modules
(`client`, `client/chat`, `client/system_one`, `cost_status`, `compaction`,
`runtime_handoff`, `model_routing`, `image_attach`) and the rest of the engine:

- Request token estimators and their private helpers moved to
  `codewhale_core::token_estimate`. `engine::compaction` re-exports the same
  items, so existing callers keep their paths, and `client.rs` calls the core
  module directly. `codewhale-core`'s unrelated `fragments::estimate_tokens`
  is untouched.
- `is_agent_topology_checkpoint`, `is_restored_agent_topology_checkpoint` and
  their envelope constants moved to `codewhale_models::turn_classify`, beside
  the existing restored-topology header and display parser. `runtime_handoff`
  re-exports the checks for its own projection code.
- `AutoRouterFailure`, `ValidChoice`, `validated_choice` and `probability_bp`
  moved to `engine::client::system_one`, next to the decision transport and
  answer types they validate.
- `cost_status` publishes runtime usage, missing-usage and decision receipts
  through `SessionUsagePersistence`; `session_usage_store` is the single
  `SessionManager`-backed adapter and preserves the existing write order.

Source scan of `crates/engine/src`, production edges outside `#[cfg(test)]`
modules, at base `edd913cb9bc` versus the four commits:

| Link | Before | After |
| --- | ---: | ---: |
| `client.rs` -> `compaction` estimators | 4 | 0 |
| topology checks via `runtime_handoff` (production / test) | 2 / 17 | 0 / 0 |
| routing validation via `model_routing` or `model_inventory::probability_bp` | 7 | 0 |
| `cost_status.rs` -> `session_manager` (production / test) | 3 / 9 | 0 / 9 |

The `cost_status.rs` test module still opens `SessionManager` directly to check
persistence; that is a test-only link.

Remaining production links from these modules, still to cut before a separate
provider crate exists:

- `client.rs` -> `compaction::progress::mark` (2 sites).
- `client/system_one.rs` -> `model_routing::decision_usage_batch` (2 sites), so
  decision receipts keep sharing the routed-usage ledger.
- `model_routing.rs` -> `client::CodewhaleClient` and `client::system_one`.
- `compaction.rs` -> `runtime_handoff` (topology relocation on restore, 1 site),
  `session_manager` (2 sites) and `engine::core`.
- `runtime_handoff.rs` -> `tools::subagent`, `tools::shell`, `compaction`, `mcp`
  and `client` (14 production references).
- `image_attach.rs` -> `tools::read_media` and `tools::codemode` (7 sites).
- `client/chat.rs` tests -> `compaction`, `runtime_handoff` and `session_manager`
  (24 test-only references).

No build-time saving was measured for these cuts; the engine still rebuilds as
one crate. Creating and naming the provider crate remains a later maintainer
decision.

## Hosted CI: keep the rust-cache when a test fails (2026-11-16)

`Swatinem/rust-cache@v2` saves in a post step guarded by
`post-if: success() || env.CACHE_ON_FAILURE == 'true'`
([action.yml](https://raw.githubusercontent.com/Swatinem/rust-cache/master/action.yml)).
A Test leg that compiles everything and then fails one test therefore
throws away a complete dependency build. `ci.yml` now sets
`cache-on-failure: true` on the Safety gate, Lint and Test rust-cache steps;
`save-if` stays main-only and `cache-workspace-crates` stays at its default
`false`, so entries remain dependencies-only.

Before the change, measured from `gh api actions/runs/<id>/jobs` and the Test
job logs of main `workflow_dispatch` runs 43879207835, 43879706605,
43896698899, 43932443327 and 43935781907 (hosted runners; raw data and
`extract.py` in `CW/artifacts/rust-20261116/b2/`):

| | Failed Test legs (n=10) | Linux leg, cache restored (n=2) | Linux leg, no cache (n=3) |
| --- | --- | --- | --- |
| Post rust-cache step | skipped 10/10 | ran, "Cache up-to-date" | skipped 3/3 |
| Dependency `Compiling` lines | 649-732 | 26 | 732 |
| Binary build step (min) | | 7.2, 12.3 | 14.1-15.7 |
| `Run tests` step (min) | | 40.2, 52.5 | 57.2-64.2 |

`gh api actions/caches?key=v0-rust` at 21:35Z listed Test entries for Linux
(0.90 GB) and Windows (0.82 GB) only; no macOS Test entry existed, and both
green macOS legs logged `Unable to reserve cache ... another job may be
creating this cache`. Repo cache usage was 10.57 GB across 1679 entries.

After: not yet measured. `save-if` is main-only, so the effect appears only
on main runs after this lands. Check the same three things there: a Test
entry per OS after a red main run, `Restored from cache key` on the next leg,
and the median binary-build and `Run tests` minutes.

## Optional accelerators (not required)

- `cargo install cargo-nextest` — see above.
- `scripts/dev-cargo.sh` / `scripts/dev-test.sh` — isolated `build-dir`
  per worktree plus optional sccache. Override the root with
  `CODEWHALE_CACHE_ROOT`; do not commit a machine path.
- One shared `CARGO_TARGET_DIR` only for serialized trunk work (two
  cargos on the same target flock). Prefer the helper above.
- `sccache` as `RUSTC_WRAPPER` caches dependency compilation across clean
  checkouts when `CARGO_INCREMENTAL=0`, and matches what CI does
  (`.github/workflows/ci.yml` uses `mozilla-actions/sccache-action` plus
  `Swatinem/rust-cache`).
