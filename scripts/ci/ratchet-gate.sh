#!/usr/bin/env bash
# Run one whole-repo ratchet. A failure blocks and prints the receipt command.
#
# Usage:
#   scripts/ci/ratchet-gate.sh --name NAME --update "CMD" -- CHECK...
#
#   --name    label used in annotations (e.g. blocking-calls)
#   --update  the exact receipt command that lands the fix; printed
#             on failure so the author can regenerate and commit the budget
#   CHECK...  the checker command, run from the repository root
set -euo pipefail

name=""
update_cmd=""
while [[ "$#" -gt 0 ]]; do
  case "$1" in
    --name) name="${2:?--name needs a value}"; shift 2 ;;
    --update) update_cmd="${2:?--update needs a value}"; shift 2 ;;
    --) shift; break ;;
    *)
      echo "usage: $0 --name NAME --update CMD -- CHECK..." >&2
      exit 2
      ;;
  esac
done
if [[ -z "${name}" || -z "${update_cmd}" || "$#" -eq 0 ]]; then
  echo "usage: $0 --name NAME --update CMD -- CHECK..." >&2
  exit 2
fi

cd "$(dirname "${BASH_SOURCE[0]}")/../.."

status=0
"$@" || status=$?
if [[ "${status}" -eq 0 ]]; then
  exit 0
fi

echo "::error title=${name} ratchet::${name} budget check failed (exit ${status}). Fix: ${update_cmd}" >&2
echo "" >&2
echo "To land the fix: remove the new sites, or if the growth is intended run" >&2
echo "  ${update_cmd}" >&2
echo "and commit the regenerated budget with the reason in the commit message." >&2
exit 1
