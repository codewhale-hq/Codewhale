#!/usr/bin/env bash
set -euo pipefail

check=false
case "${1:-}" in
  "") ;;
  --check) check=true ;;
  *) echo "usage: scripts/release/sync-package-notices.sh [--check]" >&2; exit 2 ;;
esac

cd "$(dirname "$0")/../.."
source scripts/release/crates.sh
metadata="$(cargo metadata --offline --locked --format-version 1 --no-deps)"
packages=(npm/codewhale npm/runtime-sdk)
for name in "${release_crates[@]}"; do
  manifest="$(jq -er --arg name "$name" '.packages[] | select(.name == $name) | .manifest_path' <<< "$metadata")"
  packages+=("$(dirname "$manifest")")
done

stale=()
for package in "${packages[@]}"; do
  for document in LICENSE THIRD_PARTY_NOTICES.md docs/THIRD_PARTY_NOTICES.md; do
    copy="$package/codewhale-notices/$document"
    if cmp -s "$document" "$copy"; then
      continue
    fi
    if "$check"; then
      stale+=("${copy#"$PWD/"}")
      continue
    fi
    mkdir -p "$(dirname "$copy")"
    cp "$document" "$copy"
  done
done

if ((${#stale[@]})); then
  printf 'Missing or out of date: %s\n' "${stale[@]}" >&2
  echo "Run scripts/release/sync-package-notices.sh and commit the result." >&2
  exit 1
fi
"$check" && echo "Package notices OK: ${#packages[@]} packages match the repository's license and notices."
exit 0
