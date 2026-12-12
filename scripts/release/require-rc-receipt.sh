#!/usr/bin/env bash
# Refuse a release unless the latest completed release-candidate run for the
# exact commit succeeded across Parity, web verification, and all artifact
# build, bundle, windows-installer, assemble, and smoke jobs.
#
# Usage: require-rc-receipt.sh <owner/repo> <40-char sha>
#
# Requires `gh` authenticated with actions:read.
# RC_RECEIPT_GH overrides the gh executable (tests only).
set -euo pipefail

repo="${1:-}"
sha="${2:-}"
gh_bin="${RC_RECEIPT_GH:-gh}"

if [[ -z "${repo}" || -z "${sha}" ]]; then
  echo "usage: $0 <owner/repo> <sha>" >&2
  exit 2
fi
if ! [[ "${repo}" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]]; then
  echo "::error::Repository '${repo}' must be owner/name." >&2
  exit 2
fi
if [[ "${#sha}" -ne 40 || "${sha}" =~ [^0-9a-f] ]]; then
  echo "::error::Release SHA must be a full 40-character lowercase commit SHA, got '${sha}'." >&2
  exit 2
fi

repo_lower="$(printf '%s' "${repo}" | tr '[:upper:]' '[:lower:]')"
if ! runs="$("${gh_bin}" api \
  "repos/${repo}/actions/workflows/release-candidate.yml/runs?head_sha=${sha}&event=workflow_dispatch&per_page=100" \
  --jq "[.workflow_runs[] | select(.head_sha == \"${sha}\" and .event == \"workflow_dispatch\" and .status == \"completed\" and .path == \".github/workflows/release-candidate.yml\" and ((.head_repository.full_name // \"\") | ascii_downcase) == \"${repo_lower}\")] | sort_by([(.updated_at // .created_at // \"\"), .id]) | reverse | .[] | [.id, (.conclusion // \"unknown\"), .html_url] | @tsv")"; then
  echo "::error::No release-candidate receipt for ${sha}: the Actions API call failed." >&2
  exit 1
fi

latest_run="${runs%%$'\n'*}"
if [[ -z "${latest_run}" ]]; then
  echo "::error::No completed release-candidate run for ${sha}. Validate that exact commit first: gh workflow run release-candidate.yml --ref main -f expected_sha=${sha} (use the release tag as --ref if main has moved past it), wait for it to go green, then re-run this Release. Never move a tag to a different SHA to get past this." >&2
  exit 1
fi

IFS=$'\t' read -r run_id conclusion run_url <<< "${latest_run}"
if ! [[ "${run_id}" =~ ^[0-9]+$ ]]; then
  echo "::error::Unexpected run id '${run_id}' from the Actions API." >&2
  exit 1
fi
if [[ "${conclusion}" != "success" ]]; then
  echo "::error::Latest completed release-candidate run ${run_url} for ${sha} concluded ${conclusion}; refusing to substitute an earlier green run." >&2
  exit 1
fi

jobs_verdict='. as $run
  | def ok($name): any($run.jobs[]; .name == $name and .conclusion == "success");
  if (.jobs | length) != .total_count then "incomplete job list"
  elif any(.jobs[]; .conclusion != "success" and .conclusion != "skipped") then "a job did not succeed"
  elif (any(.jobs[]; (.name == "Parity" or (.name | startswith("Parity / "))) and .conclusion == "success") | not) then "Parity job did not succeed"
  elif ([
      "Resolve exact candidate source",
      "Verify exact candidate web surface",
      "artifacts / Pin caller SHA to this run",
      "artifacts / Build linux-x64",
      "artifacts / Build linux-arm64",
      "artifacts / Build android-arm64",
      "artifacts / Build macos-x64",
      "artifacts / Build macos-arm64",
      "artifacts / Build windows-x64",
      "artifacts / Build windows-arm64",
      "artifacts / Build ohos-arm64",
      "artifacts / bundle",
      "artifacts / windows-installer",
      "artifacts / assemble",
      "artifacts / smoke"
    ] | all(.[]; ok(.))) | not then "a required RC web or artifact job did not succeed"
  else "complete"
  end'

if ! verdict="$("${gh_bin}" api \
  "repos/${repo}/actions/runs/${run_id}/jobs?filter=latest&per_page=100" \
  --jq "${jobs_verdict}")"; then
  echo "::error::Release-candidate run ${run_url} for ${sha} could not be verified: its job list could not be read." >&2
  exit 1
fi

if [[ "${verdict}" == "complete" ]]; then
  echo "Release-candidate receipt for ${sha}: ${run_url} (Parity, web, and all artifact jobs green)"
  exit 0
fi

echo "::error::Latest completed release-candidate run ${run_url} for ${sha} is not a complete receipt (${verdict}); refusing to substitute an earlier run." >&2
exit 1
