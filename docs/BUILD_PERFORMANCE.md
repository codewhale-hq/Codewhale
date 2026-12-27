# Build and test performance

> 阅读简体中文版：[zh_hans/BUILD_PERFORMANCE.md](zh_hans/BUILD_PERFORMANCE.md)。

## Choose a check

Run these commands from the repository root. The last command is an example
of a focused test. Replace the package or path and filter with your own.

```sh
scripts/dev-test.sh --status
scripts/dev-test.sh --list
scripts/dev-test.sh crates/command-contract/src/elapsed.rs
```

[dev-test.sh](../scripts/dev-test.sh) selects a package and runs tests under
a temporary home. It uses nextest when available. Set `CODEWHALE_DEV_NEXTEST=0`
to use Cargo's test runner. Check the selected test names and count.
See [pre-push verification](../CONTRIBUTING.md#pre-push-verification) for
the full checks, including doctests.

## Keep builds independent

[dev-cargo.sh](../scripts/dev-cargo.sh) and [dev-test.sh](../scripts/dev-test.sh)
share the [cache settings](../scripts/dev-cache.sh). By default, worktrees
have isolated intermediate directories under `CODEWHALE_CACHE_ROOT`. Explicit
Cargo target and build directory settings take precedence. Pointing concurrent
builds at one target directory can leave one waiting for the other's lock.
Use `scripts/dev-cache.sh --status` to check the effective paths and wrapper.
Automatic sccache use requires incremental compilation to be off.

### Low-memory build recipe (machines with < 16 GB, cross-builds)

Serializing compiler jobs avoids building the TUI library and its test binary
at the same time. Scope the setting to the command.

```sh
CARGO_BUILD_JOBS=1 scripts/dev-test.sh tui
```

A filter narrows execution but the test binary still has to compile. If one
compiler process still exceeds memory, try `CARGO_PROFILE_DEV_CODEGEN_UNITS=4`
with the same job limit. This can increase build time. For cross-builds,
pass `-j1` to Cargo.

## Measuring a local build

Use the same machine, toolchain, profile, features and test selection. Record
cache state and competing jobs. Compare clean builds separately from repeat
edits. Capture `--timings` on a build you already need and distinguish compile,
link and test time. For dependency changes, check the [runtime and terminal
boundaries](design/TUI_DECONSTRUCTION.md) and the relevant Cargo dependency tree.

The [CI workflow](../.github/workflows/ci.yml) owns hosted cache keys, save
conditions and test shards. Check the failing job's restore and save logs when
a rerun unexpectedly recompiles dependencies.
