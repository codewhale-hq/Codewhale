#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
checker="${repo_root}/scripts/check-behaviour-line.py"
python_bin="${PYTHON:-python3}"
fixture="$(mktemp -d)"
trap 'rm -rf "${fixture}"' EXIT

git -C "${fixture}" init -q
git -C "${fixture}" config user.name "Behaviour Test"
git -C "${fixture}" config user.email "behaviour-test@example.com"

printf 'seed\n' >"${fixture}/seed.txt"
git -C "${fixture}" add seed.txt
git -C "${fixture}" commit -qm "chore: seed"
base="$(git -C "${fixture}" rev-parse HEAD)"

# A fix without a statement fails.
printf 'a\n' >"${fixture}/a.txt"
git -C "${fixture}" add a.txt
git -C "${fixture}" commit -qm "fix(engine): drop a default"

if (cd "${fixture}" && "${python_bin}" "${checker}" "${base}" HEAD >missing.out 2>&1); then
  echo "missing behaviour statement unexpectedly passed" >&2
  exit 1
fi
grep -Fq '1 of 1 behaviour-changing commit(s)' "${fixture}/missing.out"
grep -Fq 'fix(engine): drop a default' "${fixture}/missing.out"

# --warn-only reports the same finding and exits 0.
(cd "${fixture}" && "${python_bin}" "${checker}" --warn-only "${base}" HEAD >warn.out 2>&1)
grep -Fq '1 of 1 behaviour-changing commit(s)' "${fixture}/warn.out"

# A Behaviour: line passes.
printf 'b\n' >"${fixture}/b.txt"
git -C "${fixture}" add b.txt
git -C "${fixture}" commit -qm "fix(engine): restore the default" \
  -m "Behaviour: retry budget 2 -> 4 attempts"

# A No-behaviour-change: line passes.
printf 'c\n' >"${fixture}/c.txt"
git -C "${fixture}" add c.txt
git -C "${fixture}" commit -qm "feat(engine): reorganise the queue" \
  -m "No-behaviour-change: no default, limit or rendered block changed"

# A docs commit needs neither.
printf 'd\n' >"${fixture}/d.txt"
git -C "${fixture}" add d.txt
git -C "${fixture}" commit -qm "docs: explain the queue"

# The range with one missing commit still fails...
if (cd "${fixture}" && "${python_bin}" "${checker}" "${base}" HEAD >all.out 2>&1); then
  echo "range with a missing statement unexpectedly passed" >&2
  exit 1
fi
grep -Fq '1 of 3 behaviour-changing commit(s)' "${fixture}/all.out"

# ...and the clean range passes.
base2="$(git -C "${fixture}" rev-parse HEAD~3)"
(cd "${fixture}" && "${python_bin}" "${checker}" "${base2}" HEAD >clean.out 2>&1)
grep -Fq '2 behaviour-changing commit(s) carry a statement' "${fixture}/clean.out"

guards_base="$(git -C "${fixture}" rev-parse HEAD)"
mkdir -p "${fixture}/crates/engine/tests"
printf 'g\n' >"${fixture}/crates/engine/tests/behavioural_guards.rs"
git -C "${fixture}" add crates
git -C "${fixture}" commit -qm "test: add a guard" -m "No-behaviour-change: guard only"

(cd "${fixture}" && "${python_bin}" "${checker}" "${guards_base}" HEAD >plain.out 2>&1)

if (cd "${fixture}" && "${python_bin}" "${checker}" --strict-guards "${guards_base}" HEAD >strict.out 2>&1); then
  echo "unstated guard change unexpectedly passed --strict-guards" >&2
  exit 1
fi
grep -Fq 'behavioural_guards.rs' "${fixture}/strict.out"

if (cd "${fixture}" && "${python_bin}" "${checker}" --guards-only "${guards_base}" HEAD >only.out 2>&1); then
  echo "unstated guard change unexpectedly passed --guards-only" >&2
  exit 1
fi

printf 'h\n' >>"${fixture}/crates/engine/tests/behavioural_guards.rs"
git -C "${fixture}" add crates
git -C "${fixture}" commit -qm "test: tighten a guard" -m "Behaviour: guard now rejects empty output"
stated_base="$(git -C "${fixture}" rev-parse HEAD~0)"
printf 'i\n' >"${fixture}/i.txt"
git -C "${fixture}" add i.txt
git -C "${fixture}" commit -qm "fix(engine): unrelated" -m "No-behaviour-change: none"
(cd "${fixture}" && "${python_bin}" "${checker}" --strict-guards "${stated_base}" HEAD >ok.out 2>&1)
(cd "${fixture}" && "${python_bin}" "${checker}" --guards-only "${stated_base}" HEAD >ok2.out 2>&1)

echo "check-behaviour-line tests passed"
