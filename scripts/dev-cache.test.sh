#!/bin/sh
# Hermetic tests for scripts/dev-cache.sh. No cargo compile, no cache
# deletion. Exercises portable defaults, overrides, missing-sccache
# fallback, incremental gating, and new-vs-existing worktree policy.
set -eu

repo_root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
DEV_CACHE=$repo_root/scripts/dev-cache.sh
DEV_CARGO=$repo_root/scripts/dev-cargo.sh

fail=0
pass=0

ok() {
  pass=$((pass + 1))
  printf 'ok   - %s\n' "$1"
}

bad() {
  fail=$((fail + 1))
  printf 'FAIL - %s\n' "$1"
  if [ -n "${2:-}" ]; then
    printf '%s\n' "$2" | sed 's/^/       /'
  fi
}

work=$(mktemp -d "${TMPDIR:-/tmp}/codewhale-dev-cache.XXXXXX")
cleanup() { rm -rf "$work"; }
trap cleanup EXIT INT HUP TERM

HOME_DIR=$work/home
mkdir -p "$HOME_DIR"
FAKEBIN=$work/bin
mkdir -p "$FAKEBIN"
NEW_WT=$work/new-wt
OLD_WT=$work/old-wt
mkdir -p "$NEW_WT" "$OLD_WT/target"

# cargo/rustc/sccache are injected per case. Keep the base PATH hermetic.
BASE_PATH=$FAKEBIN:/usr/bin:/bin

run_apply() {
  # shellcheck disable=SC2016 # $DEV_CACHE expands in the child.
  env -i \
    PATH="$BASE_PATH" \
    HOME="$HOME_DIR" \
    CODEWHALE_DEV_CACHE_QUIET=1 \
    DEV_CACHE="$DEV_CACHE" \
    "$@" \
    /bin/sh -c '
      set -eu
      . "$DEV_CACHE"
      codewhale_dev_cache_apply
      codewhale_dev_cache_status
    '
}

contains() {
  printf '%s' "$1" | grep -qF -- "$2"
}

# 1. Portable default root is $HOME/.cache/codewhale, never a desk path.
out=$(run_apply CODEWHALE_DEV_CACHE=0 CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT")
if contains "$out" "cache_root=$HOME_DIR/.cache/codewhale"; then
  ok "default cache root is HOME/.cache/codewhale"
else
  bad "default cache root is HOME/.cache/codewhale" "$out"
fi
if printf '%s\n' "$out" | awk -v home="$HOME_DIR/" '
  /^repo_root=/ { next }
  {
    value = substr($0, index($0, "=") + 1)
    if (index(value, home) == 1) value = substr(value, length(home) + 1)
    print value
  }
' | grep -qE '/Volumes/[^/]+/'; then
  bad "default paths must not mention a host-specific /Volumes/ path" "$out"
else
  ok "default paths do not mention a host-specific /Volumes/ path"
fi
if grep -E '/Users/[^/]+/|/Volumes/[^/]+/' "$DEV_CACHE" "$DEV_CARGO" >/dev/null; then
  bad "helper source must not hard-code a desk path"
else
  ok "helper source has no desk-local absolute paths"
fi

# 2. XDG_CACHE_HOME and CODEWHALE_CACHE_ROOT win in that documented order.
out=$(run_apply CODEWHALE_DEV_CACHE=0 XDG_CACHE_HOME="$work/xdg")
if contains "$out" "cache_root=$work/xdg/codewhale"; then
  ok "XDG_CACHE_HOME/codewhale is the default when set"
else
  bad "XDG_CACHE_HOME/codewhale is the default when set" "$out"
fi
out=$(run_apply CODEWHALE_DEV_CACHE=0 \
  XDG_CACHE_HOME="$work/xdg" \
  CODEWHALE_CACHE_ROOT="$work/explicit-root")
if contains "$out" "cache_root=$work/explicit-root"; then
  ok "CODEWHALE_CACHE_ROOT overrides XDG and HOME"
else
  bad "CODEWHALE_CACHE_ROOT overrides XDG and HOME" "$out"
fi

# 3. Disabled mode leaves Cargo/sccache vars alone.
out=$(run_apply CODEWHALE_DEV_CACHE=0)
if contains "$out" "mode=disabled" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=<unset>" \
  && contains "$out" "RUSTC_WRAPPER=<unset>"; then
  ok "CODEWHALE_DEV_CACHE=0 does not set cargo or sccache vars"
else
  bad "CODEWHALE_DEV_CACHE=0 does not set cargo or sccache vars" "$out"
fi

# 4. New worktree (no ./target) gets isolated build-dir with the cargo template.
out=$(run_apply \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "mode=isolated-build-dir" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=$work/cache/build/{workspace-path-hash}"; then
  ok "new worktree uses isolated build-dir template"
else
  bad "new worktree uses isolated build-dir template" "$out"
fi
if contains "$out" "CARGO_INCREMENTAL=<unset>"; then
  ok "isolated default does not turn incremental off"
else
  bad "isolated default does not turn incremental off" "$out"
fi
if contains "$out" "sccache=skipped-incremental"; then
  ok "sccache stays off while incremental is on"
else
  bad "sccache stays off while incremental is on" "$out"
fi

# 5. A stub or leftover ./target does not abandon isolation (Cargo still
# writes CACHEDIR.TAG under ./target when build-dir is split).
out=$(run_apply \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$OLD_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "mode=isolated-build-dir" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=$work/cache/build/{workspace-path-hash}"; then
  ok "existing ./target does not abandon isolated build-dir"
else
  bad "existing ./target does not abandon isolated build-dir" "$out"
fi

# 6. CODEWHALE_DEV_CACHE=local keeps ./target.
out=$(run_apply \
  CODEWHALE_DEV_CACHE=local \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$OLD_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "mode=existing-target" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=<unset>"; then
  ok "CODEWHALE_DEV_CACHE=local keeps ./target"
else
  bad "CODEWHALE_DEV_CACHE=local keeps ./target" "$out"
fi

# 7. Already-set CARGO_TARGET_DIR / CARGO_BUILD_BUILD_DIR are respected.
out=$(run_apply \
  CODEWHALE_DEV_CACHE=1 \
  CARGO_TARGET_DIR="$work/user-target" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT")
if contains "$out" "mode=inherited-target-dir" \
  && contains "$out" "CARGO_TARGET_DIR=$work/user-target" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=<unset>"; then
  ok "existing CARGO_TARGET_DIR is not overwritten"
else
  bad "existing CARGO_TARGET_DIR is not overwritten" "$out"
fi
out=$(run_apply \
  CARGO_BUILD_BUILD_DIR="$work/user-build" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT")
if contains "$out" "mode=inherited-build-dir" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=$work/user-build"; then
  ok "existing CARGO_BUILD_BUILD_DIR is not overwritten"
else
  bad "existing CARGO_BUILD_BUILD_DIR is not overwritten" "$out"
fi

# 8. Missing sccache is a fallback, not a failure, even when requested.
out=$(run_apply \
  CODEWHALE_SCCACHE=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "sccache=not-found" \
  && contains "$out" "RUSTC_WRAPPER=<unset>" \
  && contains "$out" "CARGO_INCREMENTAL=0"; then
  ok "missing sccache falls back without setting RUSTC_WRAPPER"
else
  bad "missing sccache falls back without setting RUSTC_WRAPPER" "$out"
fi

# 9. sccache wraps only when incremental is off and the binary exists.
printf '%s\n' '#!/bin/sh' 'exit 0' >"$FAKEBIN/sccache"
chmod +x "$FAKEBIN/sccache"

out=$(run_apply \
  CARGO_INCREMENTAL=0 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_RUSTC_COMMIT=abc123deadbeef)
if contains "$out" "sccache=enabled" \
  && contains "$out" "RUSTC_WRAPPER=$FAKEBIN/sccache" \
  && contains "$out" "SCCACHE_DIR=$work/cache/sccache/abc123deadbeef"; then
  ok "sccache wraps rustc when incremental is off"
else
  bad "sccache wraps rustc when incremental is off" "$out"
fi

out=$(run_apply \
  CARGO_INCREMENTAL=1 \
  CODEWHALE_SCCACHE=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "sccache=skipped-incremental" \
  && contains "$out" "RUSTC_WRAPPER=<unset>" \
  && contains "$out" "CARGO_INCREMENTAL=1"; then
  ok "explicit incremental=1 wins over CODEWHALE_SCCACHE=1"
else
  bad "explicit incremental=1 wins over CODEWHALE_SCCACHE=1" "$out"
fi

out=$(run_apply \
  CODEWHALE_SCCACHE=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_RUSTC_COMMIT=abc123deadbeef)
if contains "$out" "sccache=enabled" \
  && contains "$out" "CARGO_INCREMENTAL=0"; then
  ok "CODEWHALE_SCCACHE=1 requests incremental=0 and wraps"
else
  bad "CODEWHALE_SCCACHE=1 requests incremental=0 and wraps" "$out"
fi

out=$(run_apply \
  RUSTC_WRAPPER=/usr/bin/true \
  CARGO_INCREMENTAL=0 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT")
if contains "$out" "sccache=external-wrapper" \
  && contains "$out" "RUSTC_WRAPPER=/usr/bin/true"; then
  ok "existing RUSTC_WRAPPER is left alone"
else
  bad "existing RUSTC_WRAPPER is left alone" "$out"
fi

# 10. Cargo older than 1.91 falls back to a per-workspace CARGO_TARGET_DIR.
printf '%s\n' '#!/bin/sh' 'echo "cargo 1.88.0 (test)"' >"$FAKEBIN/cargo"
chmod +x "$FAKEBIN/cargo"
out=$(run_apply \
  CODEWHALE_DEV_CACHE=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
  CODEWHALE_CACHE_ROOT="$work/cache")
if contains "$out" "legacy-target-dir" \
  && contains "$out" "CARGO_BUILD_BUILD_DIR=<unset>" \
  && contains "$out" "CARGO_TARGET_DIR=$work/cache/target/"; then
  ok "cargo 1.88 falls back to an isolated CARGO_TARGET_DIR"
else
  bad "cargo 1.88 falls back to an isolated CARGO_TARGET_DIR" "$out"
fi
rm -f "$FAKEBIN/cargo"

# 11. CLI self-check passes for a new worktree with portable HOME.
cli_out=$(
  env -i \
    PATH="$BASE_PATH" \
    HOME="$HOME_DIR" \
    PWD="$NEW_WT" \
    CODEWHALE_DEV_CACHE_QUIET=1 \
    CODEWHALE_DEV_CACHE_REPO_ROOT="$NEW_WT" \
    CODEWHALE_CACHE_ROOT="$work/cache" \
    /bin/sh "$DEV_CACHE" --self-check
) || cli_rc=$?
cli_rc=${cli_rc:-0}
if [ "$cli_rc" -eq 0 ] && contains "$cli_out" "dev-cache: self-check ok"; then
  ok "CLI --self-check passes on a new worktree"
else
  bad "CLI --self-check passes on a new worktree" "$cli_out"
fi

# 12. Two worktree paths produce different legacy fingerprints.
# shellcheck source=scripts/dev-cache.sh
. "$DEV_CACHE"
fp_a=$(codewhale_dev_cache_path_fingerprint "$NEW_WT")
fp_b=$(codewhale_dev_cache_path_fingerprint "$OLD_WT")
if [ -n "$fp_a" ] && [ -n "$fp_b" ] && [ "$fp_a" != "$fp_b" ]; then
  ok "path fingerprints differ across worktrees"
else
  bad "path fingerprints differ across worktrees" "a=$fp_a b=$fp_b"
fi

# 13. dev-cargo.sh --status is the same helper.
if /bin/sh "$DEV_CARGO" --help | grep -q 'dev-cache'; then
  ok "dev-cargo.sh --help delegates to the cache helper"
else
  bad "dev-cargo.sh --help delegates to the cache helper"
fi

# 14. The documented eval form preserves paths with spaces and apostrophes.
cache_target="$work/developer's target"
shared_cache="$work/shared cache"
exports=$(env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  CODEWHALE_DEV_CACHE_QUIET=1 CODEWHALE_SCCACHE=0 \
  CARGO_TARGET_DIR="$cache_target" SCCACHE_DIR="$shared_cache" \
  "$DEV_CACHE" --print-exports)
if out=$(env -i PATH="$BASE_PATH" HOME="$HOME_DIR" /bin/sh -euc '
  eval "$1"
  test "$CARGO_TARGET_DIR" = "$2"
  test "$SCCACHE_DIR" = "$3"
' sh "$exports" "$cache_target" "$shared_cache" 2>&1); then
  ok "--print-exports preserves cache paths through a fresh shell"
else
  bad "--print-exports preserves cache paths through a fresh shell" "$out"
fi

# 15. Test runs compile under the build lock and run their binaries without it.
cargo_log=$work/cargo-calls.log
cargo_fail=$work/cargo-fail-no-run
cat >"$FAKEBIN/cargo" <<'EOF'
#!/bin/sh
printf 'held=%s args=%s\n' "${CODEWHALE_BUILD_LOCK_HELD:-0}" "$*" >>"$CARGO_LOG"
case " $* " in *" --no-run "*) [ ! -e "$CARGO_FAIL" ] || exit 101 ;; esac
EOF
chmod +x "$FAKEBIN/cargo"
run_exec() {
  rm -f "$cargo_log"
  env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
    CARGO_LOG="$cargo_log" CARGO_FAIL="$cargo_fail" \
    CODEWHALE_BUILD_LOCK_FILE="$work/lock/build.lock" \
    repo_root="$repo_root" DEV_CACHE="$DEV_CACHE" \
    /bin/sh -c ". \"\$DEV_CACHE\"; codewhale_dev_cache_exec_cargo \"\$@\"" sh "$@"
}
expect_calls() {
  if [ "$(cat "$cargo_log" 2>/dev/null)" = "$2" ]; then
    ok "$1"
  else
    bad "$1" "$(cat "$cargo_log" 2>/dev/null)"
  fi
}
run_exec test -p codewhale-x --lib -- --nocapture
expect_calls "cargo test compiles locked, then runs unlocked" "$(printf '%s\n' \
  'held=1 args=test -p codewhale-x --lib --no-run -- --nocapture' \
  'held=0 args=test -p codewhale-x --lib -- --nocapture')"
run_exec nextest run -p codewhale-x -E 'test(a)'
norm_log=$(sed -E 's|[^ ]+/cw-nextest-[^/]+/|<TMP>/|g' "$cargo_log" 2>/dev/null || true)
expected_nx=$(printf '%s\n' \
  'held=1 args=metadata --format-version 1' \
  'held=1 args=nextest list --list-type binaries-only --message-format json --cargo-metadata <TMP>/cargo-metadata.json -p codewhale-x' \
  'held=0 args=nextest run --cargo-metadata <TMP>/cargo-metadata.json --binaries-metadata <TMP>/binaries-metadata.json -E test(a)')
if [ "$norm_log" = "$expected_nx" ]; then
  ok "nextest run compiles locked via binaries-metadata, then runs unlocked without cargo build"
else
  bad "nextest run compiles locked via binaries-metadata, then runs unlocked without cargo build" "$norm_log"
fi
run_exec check -p codewhale-x
expect_calls "cargo check stays one locked call" 'held=1 args=check -p codewhale-x'
run_exec test --doc -p codewhale-x
expect_calls "doctests stay one locked call" 'held=1 args=test --doc -p codewhale-x'
touch "$cargo_fail"
status=0
run_exec test -p codewhale-x || status=$?
rm -f "$cargo_fail"
if [ "$status" -eq 101 ]; then
  expect_calls "a failed test compile stops before the unlocked run" 'held=1 args=test -p codewhale-x --no-run'
else
  bad "a failed test compile stops before the unlocked run" "exit $status"
fi

# 16. Companion .cw-owner marker write on isolated build-dir.
resolved_dir="$work/cache/build/ab/1234567890abcdef"
cat >"$FAKEBIN/cargo" <<'EOF'
#!/bin/sh
if [ "${1:-}" = metadata ]; then
  printf '{"build_directory":"%s"}\n' "$MOCK_BUILD_DIR"
  exit 0
fi
printf 'args=%s\n' "$*" >>"$CARGO_LOG"
EOF
chmod +x "$FAKEBIN/cargo"

owner_wt="$work/owner-wt"
mkdir -p "$owner_wt"
owner_canon=$(CDPATH='' cd -- "$owner_wt" && pwd -P)

env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$resolved_dir" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CARGO_BUILD_BUILD_DIR="$work/cache/build/{workspace-path-hash}" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '. "$DEV_CACHE"; codewhale_dev_cache_write_owner'

if [ -f "$resolved_dir/.cw-owner" ] \
  && [ "$(sed -n '1p' "$resolved_dir/.cw-owner")" = "$owner_canon" ] \
  && [ -z "$(find "$resolved_dir" -name '.cw-owner.tmp.*' 2>/dev/null)" ]; then
  ok ".cw-owner writes canonical workspace root atomically"
else
  bad ".cw-owner writes canonical workspace root atomically" "$(cat "$resolved_dir/.cw-owner" 2>/dev/null || true)"
fi

printf '%s\nkeep-stamp\n' "$owner_canon" >"$resolved_dir/.cw-owner"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$resolved_dir" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CARGO_BUILD_BUILD_DIR="$work/cache/build/{workspace-path-hash}" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '. "$DEV_CACHE"; codewhale_dev_cache_write_owner'
if [ "$(sed -n '2p' "$resolved_dir/.cw-owner")" = "keep-stamp" ]; then
  ok ".cw-owner is not rewritten when already matching"
else
  bad ".cw-owner is not rewritten when already matching" "$(cat "$resolved_dir/.cw-owner" 2>/dev/null || true)"
fi

printf '/stale/old/worktree\nold-stamp\n' >"$resolved_dir/.cw-owner"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$resolved_dir" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CARGO_BUILD_BUILD_DIR="$work/cache/build/{workspace-path-hash}" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '. "$DEV_CACHE"; codewhale_dev_cache_write_owner'
if [ "$(sed -n '1p' "$resolved_dir/.cw-owner")" = "$owner_canon" ] \
  && [ "$(sed -n '2p' "$resolved_dir/.cw-owner")" != "old-stamp" ]; then
  ok "stale .cw-owner is atomically updated"
else
  bad "stale .cw-owner is atomically updated" "$(cat "$resolved_dir/.cw-owner" 2>/dev/null || true)"
fi

sym_dir="$work/cache/build/cd/0000000000000000"
sym_target="$work/do-not-touch"
mkdir -p "$sym_dir"
printf 'keep-me\n' >"$sym_target"
ln -s "$sym_target" "$sym_dir/.cw-owner"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$sym_dir" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CARGO_BUILD_BUILD_DIR="$work/cache/build/{workspace-path-hash}" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '. "$DEV_CACHE"; codewhale_dev_cache_write_owner'
if [ -L "$sym_dir/.cw-owner" ] && [ "$(cat "$sym_target")" = "keep-me" ]; then
  ok "symlink .cw-owner is never overwritten"
else
  bad "symlink .cw-owner is never overwritten" "$(cat "$sym_target" 2>/dev/null || true)"
fi

unexpanded_dir="$work/cache/build/{workspace-path-hash}"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$unexpanded_dir" \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CARGO_BUILD_BUILD_DIR="$unexpanded_dir" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '. "$DEV_CACHE"; codewhale_dev_cache_write_owner'
if [ ! -e "$unexpanded_dir/.cw-owner" ]; then
  ok "unexpanded {workspace-path-hash} does not write .cw-owner"
else
  bad "unexpanded {workspace-path-hash} does not write .cw-owner"
fi

rm -rf "$resolved_dir" "$cargo_log"
exec_dir="$work/cache/build/ef/fedcba0987654321"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  MOCK_BUILD_DIR="$exec_dir" \
  CARGO_LOG="$cargo_log" \
  CODEWHALE_DEV_CACHE_QUIET=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_BUILD_LOCK=0 \
  repo_root="$repo_root" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '
    set -eu
    . "$DEV_CACHE"
    codewhale_dev_cache_apply
    codewhale_dev_cache_exec_cargo check -p codewhale-x
  '
if [ -f "$exec_dir/.cw-owner" ] \
  && [ "$(sed -n '1p' "$exec_dir/.cw-owner")" = "$owner_canon" ] \
  && contains "$(cat "$cargo_log" 2>/dev/null || true)" "build.build-dir = \"$work/cache/build/{workspace-path-hash}\""; then
  ok "exec_cargo in isolated-build-dir writes .cw-owner and passes build-dir config"
else
  bad "exec_cargo in isolated-build-dir writes .cw-owner and passes build-dir config" "$(cat "$cargo_log" 2>/dev/null || true)"
fi

cat >"$FAKEBIN/cargo" <<'EOF'
#!/bin/sh
if [ "${1:-}" = --version ]; then
  echo "cargo 1.95.0 (test)"
  exit 0
fi
if [ "${1:-}" = metadata ] && [ "${2:-}" = --no-deps ]; then
  exit 0
fi
printf 'cw=%s held=%s args=%s\n' "${CARGOWHALE:-unset}" "${CODEWHALE_BUILD_LOCK_HELD:-0}" "$*" >>"$CARGO_LOG"
EOF
chmod +x "$FAKEBIN/cargo"

rm -f "$cargo_log"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  CARGO_LOG="$cargo_log" \
  CODEWHALE_DEV_CACHE_QUIET=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_BUILD_LOCK=0 \
  repo_root="$repo_root" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '
    set -eu
    . "$DEV_CACHE"
    codewhale_dev_cache_apply
    codewhale_dev_cache_exec_cargo nextest run -p codewhale-x --lib -E "test(a)"
  '
unlocked_nx=$(cat "$cargo_log" 2>/dev/null || true)
expected_unlocked="cw=off held=0 args=nextest run --config build.build-dir = \"$work/cache/build/{workspace-path-hash}\" -p codewhale-x --lib -E test(a)"
if [ "$unlocked_nx" = "$expected_unlocked" ]; then
  ok "unlocked fallback exports CARGOWHALE=off and puts --config after nextest run"
else
  bad "unlocked fallback exports CARGOWHALE=off and puts --config after nextest run" "$unlocked_nx"
fi

rm -f "$cargo_log"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  CARGO_LOG="$cargo_log" \
  CODEWHALE_DEV_CACHE_QUIET=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_BUILD_LOCK_FILE="$work/lock/build.lock" \
  repo_root="$repo_root" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '
    set -eu
    . "$DEV_CACHE"
    codewhale_dev_cache_apply
    codewhale_dev_cache_exec_cargo nextest run -p codewhale-x --lib --locked --retries 2 -E "test(a)" -- --nocapture
  '
split_nx=$(sed -E 's|[^ ]+/cw-nextest-[^/]+/|<TMP>/|g' "$cargo_log" 2>/dev/null || true)
cfg_arg="build.build-dir = \"$work/cache/build/{workspace-path-hash}\""
expected_split=$(printf '%s\n' \
  "cw=off held=1 args=metadata --format-version 1 --config $cfg_arg --locked" \
  "cw=off held=1 args=nextest list --list-type binaries-only --message-format json --cargo-metadata <TMP>/cargo-metadata.json --config $cfg_arg -p codewhale-x --lib --locked" \
  "cw=off held=0 args=nextest run --cargo-metadata <TMP>/cargo-metadata.json --binaries-metadata <TMP>/binaries-metadata.json --config $cfg_arg --retries 2 -E test(a) -- --nocapture")
if [ "$split_nx" = "$expected_split" ]; then
  ok "isolated nextest split passes --config and strips build flags from stage 2"
else
  bad "isolated nextest split passes --config and strips build flags from stage 2" "$split_nx"
fi

rm -f "$cargo_log"
env -i PATH="$BASE_PATH" HOME="$HOME_DIR" \
  CARGO_LOG="$cargo_log" \
  CODEWHALE_DEV_CACHE_QUIET=1 \
  CODEWHALE_DEV_CACHE_REPO_ROOT="$owner_wt" \
  CODEWHALE_CACHE_ROOT="$work/cache" \
  CODEWHALE_BUILD_LOCK_FILE="$work/lock/build.lock" \
  repo_root="$repo_root" \
  DEV_CACHE="$DEV_CACHE" \
  /bin/sh -c '
    set -eu
    . "$DEV_CACHE"
    codewhale_dev_cache_apply
    codewhale_dev_cache_exec_cargo nextest run -p codewhale-x --unknown-future-flag
  '
fallback_nx=$(cat "$cargo_log" 2>/dev/null || true)
expected_fallback=$(printf '%s\n' \
  "cw=off held=1 args=nextest run --config $cfg_arg -p codewhale-x --unknown-future-flag --no-run" \
  "cw=off held=0 args=nextest run --config $cfg_arg -p codewhale-x --unknown-future-flag")
if [ "$fallback_nx" = "$expected_fallback" ]; then
  ok "unrecognized nextest flag falls back cleanly with --config after nextest run"
else
  bad "unrecognized nextest flag falls back cleanly with --config after nextest run" "$fallback_nx"
fi

if python3 - "$repo_root/scripts/build-lock.py" "$work/lock/single.lock" <<'PYLOCK'
import fcntl, os, runpy, sys
from unittest.mock import patch

acquire = runpy.run_path(sys.argv[1])["acquire_lock"]
os.environ["CODEWHALE_BUILD_SLOTS"] = "1"
with patch("fcntl.flock", side_effect=[BlockingIOError(), None]) as lock, patch("time.sleep") as sleep:
    fd = acquire(sys.argv[2], ["test"])
    try:
        sleep.assert_not_called()
        lock.assert_called_with(fd, fcntl.LOCK_EX)
    finally:
        os.close(fd)
PYLOCK
then
  ok "a busy single build slot waits for release without polling"
else
  bad "a busy single build slot waits for release without polling"
fi

for sig in INT TERM; do
  grandchild_pid_file="$work/grandchild-${sig}.pid"
  rm -f "$grandchild_pid_file"
  python3 "$repo_root/scripts/build-lock.py" "$work/lock/sig-${sig}.lock" -- \
    python3 -c '
import signal, subprocess, sys, time
signal.signal(signal.SIGINT, signal.default_int_handler)
p = subprocess.Popen([sys.executable, "-c", "import signal, time; signal.signal(signal.SIGINT, signal.default_int_handler); time.sleep(30)"])
with open(sys.argv[1], "w") as f:
    f.write(str(p.pid))
p.wait()
' "$grandchild_pid_file" 2>/dev/null &
  locker_pid=$!
  i=0
  while [ ! -s "$grandchild_pid_file" ] && [ "$i" -lt 50 ]; do
    sleep 0.1
    i=$((i + 1))
  done
  grandchild_pid=$(cat "$grandchild_pid_file" 2>/dev/null || true)
  kill -"$sig" "$locker_pid" 2>/dev/null || true
  wait "$locker_pid" 2>/dev/null || true
  sleep 0.1
  if [ -n "$grandchild_pid" ] && ! kill -0 "$grandchild_pid" 2>/dev/null; then
    ok "build-lock.py forwards SIG${sig} to child process group"
  else
    kill -KILL "$grandchild_pid" 2>/dev/null || true
    bad "build-lock.py forwards SIG${sig} to child process group" "grandchild_pid=${grandchild_pid:-missing}"
  fi
done

if [ "$fail" -eq 0 ]; then
  printf 'dev-cache.test.sh: all %s checks passed\n' "$pass"
  exit 0
fi
printf 'dev-cache.test.sh: %s/%s checks failed\n' "$fail" "$((pass + fail))" >&2
exit 1
