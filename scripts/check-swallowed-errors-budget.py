#!/usr/bin/env python3
"""Ratchet for `let _ =` swallowing durability-critical results.

Dropping the result of `sync_all`, `write_atomic`, `save_session`,
`record_failure` or a `.spawn(` in production code turns an I/O failure into
silent data loss or a missing task. This check counts those statements per file
(test code excluded) and fails if any file exceeds its audited count in
`swallowed-errors-budget.json`. Handle the error, or log it and keep the
`let _ =` only with an audited reason by raising the budget.

Run `python3 scripts/check-swallowed-errors-budget.py --update` after removing
sites or after an intentional addition.
"""

from __future__ import annotations

import importlib.util
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CRATES = ROOT / "crates"
BUDGET_PATH = Path(__file__).with_name("swallowed-errors-budget.json")

_spec = importlib.util.spec_from_file_location(
    "_blocking_budget", Path(__file__).with_name("check-blocking-calls-budget.py")
)
_blocking = importlib.util.module_from_spec(_spec)
sys.modules[_spec.name] = _blocking
_spec.loader.exec_module(_blocking)

LET_RE = re.compile(r"\blet\s+_\s*(?::[^=;]+)?=\s*([^;]*);", re.DOTALL)
CFG_TEST_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
TARGETS = {
    "sync_all": re.compile(r"\bsync_all\b"),
    "write_atomic": re.compile(r"\bwrite_atomic\w*"),
    "save_session": re.compile(r"\bsave_session\w*"),
    "record_failure": re.compile(r"\brecord_failure\w*"),
    "spawn": re.compile(r"\.spawn\s*\("),
}


def blank_cfg_test_items(text: str) -> str:
    out = list(text)
    for match in CFG_TEST_RE.finditer(text):
        brace = text.find("{", match.end())
        semi = text.find(";", match.end())
        if brace == -1 or (semi != -1 and semi < brace):
            continue
        depth = 0
        end = len(text)
        for i in range(brace, len(text)):
            if text[i] == "{":
                depth += 1
            elif text[i] == "}":
                depth -= 1
                if depth == 0:
                    end = i + 1
                    break
        for i in range(match.start(), end):
            if out[i] != "\n":
                out[i] = " "
    return "".join(out)


def count_text(text: str) -> dict[str, int]:
    cleaned = blank_cfg_test_items(_blocking.strip_comments_and_strings(text))
    counts: dict[str, int] = {}
    for stmt in LET_RE.finditer(cleaned):
        for name, pattern in TARGETS.items():
            if pattern.search(stmt.group(1)):
                counts[name] = counts.get(name, 0) + 1
    return counts


def collect_current() -> dict[str, dict[str, int]]:
    current: dict[str, dict[str, int]] = {}
    test_only = _blocking.cfg_test_module_files()
    for path in sorted(CRATES.rglob("*.rs")):
        if path.resolve() in test_only or "tests" in path.relative_to(CRATES).parts:
            continue
        try:
            counts = count_text(path.read_text(encoding="utf-8", errors="ignore"))
        except OSError:
            continue
        if counts:
            current[str(path.relative_to(ROOT))] = counts
    return current


def compare(current: dict, budget: dict) -> tuple[list[str], list[str]]:
    failures: list[str] = []
    savings: list[str] = []
    for path, counts in sorted(current.items()):
        allowed = budget.get(path, {})
        for name, count in counts.items():
            limit = allowed.get(name, 0)
            if count > limit:
                failures.append(f"{path}: {name} swallowed {count} > budget {limit}")
            elif count < limit:
                savings.append(f"{path}: {name} swallowed {count} < budget {limit} — tighten with --update")
    for path, counts in sorted(budget.items()):
        for name, limit in counts.items():
            if name not in current.get(path, {}):
                savings.append(f"{path}: {name} swallowed 0 < budget {limit} — tighten with --update")
    return failures, savings


def main() -> int:
    current = collect_current()
    if "--update" in sys.argv:
        BUDGET_PATH.write_text(json.dumps(current, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        total = sum(sum(v.values()) for v in current.values())
        print(f"wrote {BUDGET_PATH.name}: {total} sites across {len(current)} files")
        return 0
    if not BUDGET_PATH.exists():
        print(f"missing {BUDGET_PATH.name}; run with --update to create it", file=sys.stderr)
        return 2
    failures, savings = compare(current, json.loads(BUDGET_PATH.read_text(encoding="utf-8")))
    for line in savings:
        print(line)
    if failures:
        print("\nSwallowed-error budget exceeded — new `let _ =` drops a durability result:", file=sys.stderr)
        for line in failures:
            print(f"  {line}", file=sys.stderr)
        print(
            "Propagate or log the error. If dropping it is audited and intended, run:\n"
            "  python3 scripts/check-swallowed-errors-budget.py --update",
            file=sys.stderr,
        )
        return 1
    total = sum(sum(v.values()) for v in current.values())
    print(f"swallowed-errors budget ok: {total} audited sites across {len(current)} files")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
