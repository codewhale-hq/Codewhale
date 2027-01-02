#!/usr/bin/env bash
# Choose the commit nightly.yml should build, if any.
#
# Usage: nightly-decide.sh <owner/repo> <40-char head sha>
#
# Prints key=value lines for GITHUB_OUTPUT: decision (build or skip), sha (the
# commit to build; the head when skipping), reason, and qualification (the
# green full CI run, empty without one).
#   NIGHTLY_SEARCH=N          walk the newest N first-parent commits ending at
#                             the head and take the first with a green full CI
#                             run (default 1, the head alone; needs a full clone)
#   NIGHTLY_CHANNEL=publish   a commit is done once it has a published nightly
#                             release; otherwise once its set can be downloaded
#   NIGHTLY_REBUILD=true      build although the commit is done
#   NIGHTLY_UNQUALIFIED=true  build the head without a full CI run; the manifest
#                             says so and the set can never be published
# NIGHTLY_GH overrides the gh executable (tests only).
set -euo pipefail

repo="${1:-}"
head_sha="${2:-}"
gh_bin="${NIGHTLY_GH:-gh}"
search="${NIGHTLY_SEARCH:-1}"
if ! [[ "${repo}" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ && "${#head_sha}" -eq 40 && ! "${head_sha}" =~ [^0-9a-f] && "${search}" =~ ^[1-9][0-9]*$ ]]; then
  echo "usage: $0 <owner/repo> <40-char lowercase sha>" >&2
  exit 2
fi
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
tooling=(
  .github/workflows/nightly.yml
  scripts/check-contributor-credit.py
  scripts/release/compile-changelog.py
  scripts/release/install-nightly.ps1
  scripts/release/install-nightly.sh
  scripts/release/nightly-acceptance.sh
  scripts/release/nightly-decide.sh
  scripts/release/nightly.py
  scripts/release/require-full-ci-receipt.sh
)

decide() {
  printf 'decision=%s\nsha=%s\nreason=%s\nqualification=%s\n' "$1" "$2" "$3" "${4:-}"
  exit 0
}

list_done() {
  if [[ "${NIGHTLY_CHANNEL:-}" == "publish" ]]; then
    "${gh_bin}" api "repos/${repo}/releases?per_page=100" \
      --jq '.[] | select(.draft == false and (.tag_name | test("^nightly-[0-9]{8}-[0-9a-f]{12}$"))) | [.tag_name[-12:], .html_url] | @tsv'
    return
  fi
  local runs run_id run_url names name
  runs="$("${gh_bin}" api "repos/${repo}/actions/workflows/nightly.yml/runs?status=success&per_page=30" \
    --jq '.workflow_runs[] | [.id, .html_url] | @tsv')" || return 1
  while IFS=$'\t' read -r run_id run_url; do
    [[ "${run_id}" =~ ^[0-9]+$ ]] || continue
    names="$("${gh_bin}" api "repos/${repo}/actions/runs/${run_id}/artifacts?per_page=100" \
      --jq '.artifacts[] | select((.name | startswith("codewhale-nightly-")) and .expired == false) | .name')" || return 1
    while IFS= read -r name; do
      [[ -z "${name}" ]] || printf '%s\t%s\n' "${name: -12}" "${run_url}"
    done <<< "${names}"
  done <<< "${runs}"
}

finished=""
if [[ "${NIGHTLY_REBUILD:-}" != "true" ]]; then
  if ! finished="$(list_done)"; then
    echo "::error::Could not list earlier nightlies of ${repo}." >&2
    exit 1
  fi
fi

candidates="${head_sha}"
if [[ "${search}" -gt 1 ]]; then
  candidates="$(git rev-list --first-parent -n "${search}" "${head_sha}")"
fi

looked=0
receipt=""
for sha in ${candidates}; do
  if [[ "${sha}" != "${head_sha}" ]] && ! git diff --quiet "${sha}" "${head_sha}" -- "${tooling[@]}"; then
    break
  fi
  looked=$((looked + 1))
  url="$(awk -F'\t' -v short="${sha:0:12}" '$1 == short {print $2; exit}' <<< "${finished}")"
  if [[ -n "${url}" ]]; then
    if [[ "${sha}" == "${head_sha}" ]]; then
      decide skip "${head_sha}" "${sha} was already built: ${url}"
    fi
    decide skip "${head_sha}" "nothing newer than ${sha} has a green full CI run, and that commit was already built: ${url}"
  fi
  if [[ "${NIGHTLY_CHANNEL:-}" == "publish" && "${sha}" != "${head_sha}" ]] &&
    ! git diff --quiet "${sha}^" "${sha}" -- .github/workflows; then
    continue
  fi
  if receipt="$(FULL_CI_RECEIPT_GH="${gh_bin}" bash "${here}/require-full-ci-receipt.sh" "${repo}" "${sha}" 2>&1)"; then
    qualification="$(printf '%s\n' "${receipt}" | sed -n 's/^Full CI receipt for [0-9a-f]*: \(https:[^ ]*\)$/\1/p' | tail -n1)"
    decide build "${sha}" "${qualification}" "${qualification}"
  fi
  if [[ "${NIGHTLY_UNQUALIFIED:-}" == "true" ]]; then
    decide build "${sha}" "unqualified build requested"
  fi
done

decide skip "${head_sha}" "no green full CI run among the ${looked} newest eligible commits ending at ${head_sha}, so there is no nightly to build. ${receipt//$'\n'/ }"
