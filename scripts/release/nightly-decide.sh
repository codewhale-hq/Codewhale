#!/usr/bin/env bash
# Decide whether nightly.yml should build an exact commit.
#
# Usage: nightly-decide.sh <owner/repo> <40-char sha>
#
# Prints key=value lines for GITHUB_OUTPUT: decision (build or skip), reason,
# and qualification (the green full CI run, empty without one). A commit
# without that run, or whose nightly set is still downloadable, is skipped.
#   NIGHTLY_REBUILD=true      build although a finished set exists
#   NIGHTLY_UNQUALIFIED=true  build without a full CI run; the manifest says so
#                             and the set can never be published
# NIGHTLY_GH overrides the gh executable (tests only).
set -euo pipefail

repo="${1:-}"
sha="${2:-}"
gh_bin="${NIGHTLY_GH:-gh}"
if ! [[ "${repo}" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ && "${#sha}" -eq 40 && ! "${sha}" =~ [^0-9a-f] ]]; then
  echo "usage: $0 <owner/repo> <40-char lowercase sha>" >&2
  exit 2
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

decide() {
  printf 'decision=%s\nreason=%s\nqualification=%s\n' "$1" "$2" "${qualification}"
  exit 0
}

qualification=""
if receipt="$(FULL_CI_RECEIPT_GH="${gh_bin}" bash "${here}/require-full-ci-receipt.sh" "${repo}" "${sha}" 2>&1)"; then
  qualification="$(printf '%s\n' "${receipt}" | sed -n 's/^Full CI receipt for [0-9a-f]*: \(https:[^ ]*\)$/\1/p' | tail -n1)"
elif [[ "${NIGHTLY_UNQUALIFIED:-}" != "true" ]]; then
  decide skip "${sha} has no green full CI run, so there is no nightly to build. ${receipt//$'\n'/ }"
fi

if [[ "${NIGHTLY_REBUILD:-}" != "true" ]]; then
  if ! runs="$("${gh_bin}" api "repos/${repo}/actions/workflows/nightly.yml/runs?head_sha=${sha}&status=success&per_page=50" \
    --jq ".workflow_runs[] | select(.head_sha == \"${sha}\") | [.id, .html_url] | @tsv")"; then
    echo "::error::Could not list earlier nightly runs for ${sha}." >&2
    exit 1
  fi
  while IFS=$'\t' read -r run_id run_url; do
    [[ "${run_id}" =~ ^[0-9]+$ ]] || continue
    if ! finished="$("${gh_bin}" api "repos/${repo}/actions/runs/${run_id}/artifacts?per_page=100" \
      --jq '[.artifacts[] | select((.name | startswith("codewhale-nightly-")) and .expired == false)] | length')"; then
      echo "::error::Could not read the artifacts of ${run_url}." >&2
      exit 1
    fi
    if [[ "${finished}" != "0" ]]; then
      decide skip "${sha} was already built: ${run_url}"
    fi
  done <<< "${runs}"
fi
decide build "${qualification:-unqualified build requested}"
