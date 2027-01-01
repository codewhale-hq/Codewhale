#!/usr/bin/env bash
# Audit every committed package-lock.json, build dependencies included.
#
# Usage: scripts/ci/npm-audit-all.sh REPORT_DIR
#
# Every lockfile is audited even when an earlier one fails; the raw reports go
# to REPORT_DIR/<name>.json. The website verifies its installed, reviewed build
# dependency mitigation (web/docs/DEPENDENCY_SECURITY.md) and the VS Code
# extension its packager override (docs/dependency-maintenance.md).
set -euo pipefail

reports="${1:?usage: $0 REPORT_DIR}"
mkdir -p "${reports}"
reports="$(cd "${reports}" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/../.."

audit_lock() {
  local report="$1" status=0
  npm audit --json > "${report}" || status=$?
  node -e '
    const r = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
    if (r.error || !r.metadata?.vulnerabilities) throw new Error("Incomplete dependency audit");
    console.log(JSON.stringify(r.metadata.vulnerabilities));
  ' "${report}" || return 1
  return "${status}"
}

locks="$(git ls-files 'package-lock.json' '**/package-lock.json')"
if [[ -z "${locks}" ]]; then
  echo "::error title=npm audit::No committed package-lock.json was found, so nothing was audited." >&2
  exit 1
fi
listed="$(wc -l <<< "${locks}" | tr -d ' ')"

audited=0
failed=()
while IFS= read -r lock; do
  directory="$(dirname "${lock}")"
  name="${directory//\//-}"
  [[ "${directory}" == . ]] && name=root
  echo "== ${directory}"
  status=0
  case "${directory}" in
    web)
      (cd web && npm ci --no-audit && npm run audit:dependencies -- --report "${reports}/${name}.json") </dev/null || status=$?
      ;;
    extensions/vscode)
      (cd extensions/vscode && npm run audit:dependencies -- --report "${reports}/${name}.json") </dev/null || status=$?
      ;;
    *)
      (cd "${directory}" && audit_lock "${reports}/${name}.json") </dev/null || status=$?
      ;;
  esac
  if [[ "${status}" -ne 0 ]]; then
    failed+=("${directory}")
    echo "::error title=npm audit::${directory}/package-lock.json failed; read ${name}.json in the npm-audit artifact."
  fi
  [[ -s "${reports}/${name}.json" ]] && audited=$((audited + 1))
done <<< "${locks}"

if [[ "${#failed[@]}" -gt 0 ]]; then
  echo "npm audit failed for: ${failed[*]}" >&2
  exit 1
fi
if [[ "${audited}" -ne "${listed}" ]]; then
  echo "::error title=npm audit::Only ${audited} of ${listed} lockfiles were audited." >&2
  exit 1
fi
echo "Audited ${audited} of ${listed} lockfiles."
