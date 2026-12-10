#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
script="${repo_root}/scripts/release/require-rc-receipt.sh"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "${tmp_dir}"' EXIT

sha="0123456789abcdef0123456789abcdef01234567"

# Fake gh: answers the two API calls from fixture files and applies the
# caller's --jq filter with the real jq, so the filters themselves are tested.
fake_gh="${tmp_dir}/gh"
cat > "${fake_gh}" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
[[ "$1" == "api" ]] || { echo "unexpected: $*" >&2; exit 9; }
path="$2"
filter="$4"
case "${path}" in
  */workflows/release-candidate.yml/runs\?*) fixture="${FIXTURE_DIR}/runs.json" ;;
  */actions/runs/*/jobs\?*)
    run_id="${path#*/actions/runs/}"
    run_id="${run_id%%/*}"
    fixture="${FIXTURE_DIR}/jobs-${run_id}.json"
    ;;
  *) echo "unexpected path: ${path}" >&2; exit 9 ;;
esac
jq -r "${filter}" "${fixture}"
EOF
chmod +x "${fake_gh}"
export RC_RECEIPT_GH="${fake_gh}"
export FIXTURE_DIR="${tmp_dir}"

expect_pass() {
  local label="$1"
  if ! "${script}" owner/repo "${sha}" >"${tmp_dir}/out" 2>&1; then
    echo "FAIL (${label}): expected a receipt" >&2
    cat "${tmp_dir}/out" >&2
    exit 1
  fi
}
expect_fail() {
  local label="$1"
  if "${script}" owner/repo "${2:-${sha}}" >"${tmp_dir}/out" 2>&1; then
    echo "FAIL (${label}): expected refusal" >&2
    cat "${tmp_dir}/out" >&2
    exit 1
  fi
}

run() {
  local id="$1" conclusion="${2:-success}" event="${3:-workflow_dispatch}" head="${4:-${sha}}" owner="${5:-owner/repo}"
  printf '{"id":%s,"head_sha":"%s","event":"%s","status":"completed","conclusion":"%s","path":".github/workflows/release-candidate.yml","head_repository":{"full_name":"%s"},"html_url":"https://example.invalid/%s"}' \
    "${id}" "${head}" "${event}" "${conclusion}" "${owner}" "${id}"
}
runs() {
  local IFS=,
  echo "{\"workflow_runs\":[$*]}" > "${tmp_dir}/runs.json"
}
complete_jobs='{"name":"Resolve exact candidate source","conclusion":"success"},
  {"name":"Verify exact candidate web surface","conclusion":"success"},
  {"name":"Regression report","conclusion":"success"},
  {"name":"Parity / Workspace parity","conclusion":"success"},
  {"name":"artifacts / Pin caller SHA to this run","conclusion":"success"},
  {"name":"artifacts / Build linux-x64","conclusion":"success"},
  {"name":"artifacts / Build linux-arm64","conclusion":"success"},
  {"name":"artifacts / Build android-arm64","conclusion":"success"},
  {"name":"artifacts / Build macos-x64","conclusion":"success"},
  {"name":"artifacts / Build macos-arm64","conclusion":"success"},
  {"name":"artifacts / Build windows-x64","conclusion":"success"},
  {"name":"artifacts / Build windows-arm64","conclusion":"success"},
  {"name":"artifacts / Build ohos-arm64","conclusion":"success"},
  {"name":"artifacts / bundle","conclusion":"success"},
  {"name":"artifacts / windows-installer","conclusion":"success"},
  {"name":"artifacts / assemble","conclusion":"success"},
  {"name":"artifacts / smoke","conclusion":"success"}'
jobs() {
  local id="$1" body="$2" total="${3:-}"
  local count
  count="$(echo "[${body}]" | jq length)"
  echo "{\"total_count\":${total:-${count}},\"jobs\":[${body}]}" > "${tmp_dir}/jobs-${id}.json"
}

runs
expect_fail "no runs"
grep -q "No completed release-candidate run" "${tmp_dir}/out"

runs "$(run 11)"
jobs 11 "$(echo "${complete_jobs}" | sed 's/"Parity \/ Workspace parity","conclusion":"success"/"Parity \/ Workspace parity","conclusion":"skipped"/')"
expect_fail "parity skipped"
grep -q "Parity job did not succeed" "${tmp_dir}/out"

runs "$(run 12 success workflow_dispatch ffffffffffffffffffffffffffffffffffffffff)"
jobs 12 "${complete_jobs}"
expect_fail "other sha"

runs "$(run 13)" "$(run 11 cancelled)"
jobs 13 "${complete_jobs}"
expect_pass "latest green complete rc after older cancelled run"
grep -q "https://example.invalid/13 (Parity, web, and all artifact jobs green)" "${tmp_dir}/out"

runs "$(run 14 failure)" "$(run 13 success)"
jobs 13 "${complete_jobs}"
expect_fail "later red run supersedes earlier green run"
grep -q "refusing to substitute an earlier green run" "${tmp_dir}/out"

runs "$(run 15)"
jobs 15 "$(echo "${complete_jobs}" | grep -v 'Verify exact candidate web surface')"
expect_fail "missing web job"
grep -q "required RC web or artifact job did not succeed" "${tmp_dir}/out"

for required_job in \
  "artifacts / Build windows-arm64" \
  "artifacts / bundle" \
  "artifacts / windows-installer" \
  "artifacts / assemble" \
  "artifacts / smoke"; do
  runs "$(run 16)"
  jobs 16 "$(echo "${complete_jobs}" | grep -Fv "${required_job}" | sed '$ s/,$//')"
  expect_fail "missing ${required_job}"
  grep -q "required RC web or artifact job did not succeed" "${tmp_dir}/out"
done

runs "$(run 17)"
jobs 17 "${complete_jobs},{\"name\":\"Extra check\",\"conclusion\":\"failure\"}"
expect_fail "failed extra job"
grep -q "a job did not succeed" "${tmp_dir}/out"

runs "$(run 18)"
jobs 18 "${complete_jobs}" 99
expect_fail "truncated jobs"
grep -q "incomplete job list" "${tmp_dir}/out"

runs "$(run 19 success workflow_dispatch "${sha}" fork/repo)"
jobs 19 "${complete_jobs}"
expect_fail "fork repo"

expect_fail "short sha" "abc123"
expect_fail "uppercase sha" "0123456789ABCDEF0123456789ABCDEF01234567"

echo "require-rc-receipt tests passed"
