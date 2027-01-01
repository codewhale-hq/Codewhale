#!/usr/bin/env python3
"""Run every inexpensive repository check in parallel, before anything compiles.

  python3 scripts/ci/fast-gates.py                 run them all
  python3 scripts/ci/fast-gates.py --only format   run some (comma separated)
  python3 scripts/ci/fast-gates.py --list          print the gates as JSON

ci.yml runs this before its long jobs, main-landing.yml runs it on every push
to main, and a contributor can run it before pushing. All gates run even when
one fails, and each failure names the command that fixes it. Needs rustfmt,
Python 3.11+ and Node; compiles nothing.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TIMEOUT_SECONDS = 600


def ratchet(name: str) -> dict:
    script = f"scripts/check-{name}-budget.py"
    return {
        "name": f"{name}-budget",
        "commands": [["python3", script]],
        "fix": f"remove the new sites, or run python3 {script} --update and commit the budget with the reason",
    }


GATES = [
    {"name": "format", "commands": [["cargo", "fmt", "--all", "--", "--check"]], "fix": "cargo fmt --all"},
    {
        "name": "changelog-slice",
        "commands": [["bash", "scripts/sync-changelog.sh", "--check"]],
        "fix": "sh scripts/sync-changelog.sh",
    },
    {
        "name": "changelog-fragments",
        "commands": [
            ["python3", "scripts/release/compile-changelog.test.py"],
            ["python3", "scripts/release/compile-changelog.py", "--check"],
        ],
        "fix": "correct the named changes/<slug>.md (format: changes/README.md)",
    },
    {
        "name": "command-boundary",
        "commands": [
            ["python3", "scripts/test_check_command_crate_boundaries.py"],
            ["python3", "scripts/check-command-crate-boundaries.py"],
        ],
        "fix": "move the dependency behind the command contract named in the output",
    },
    {
        "name": "command-migration",
        "commands": [
            ["python3", "scripts/test_check_command_migration_manifest.py"],
            ["python3", "scripts/check-command-migration-manifest.py"],
        ],
        "fix": "update the command migration manifest for the command named in the output",
    },
    {
        "name": "provider-registry",
        "commands": [
            ["python3", "scripts/check-provider-registry.py"],
            ["python3", "scripts/check-config-example.py"],
        ],
        "fix": "update docs/PROVIDERS.md or config.example.toml as named in the output",
    },
    {
        "name": "model-seed",
        "commands": [
            ["python3", "scripts/catalog/catalog_models_dev.py", "seed", "render", "--check"],
            ["python3", "scripts/catalog/catalog_models_dev.py", "seed", "age", "--max-days", "30"],
            ["python3", "-m", "unittest", "scripts/catalog/catalog_models_dev_test.py"],
        ],
        "fix": "regenerate the offline model seed (docs/CATALOG_REFRESH.md)",
    },
    {
        "name": "reqwest-builders",
        "commands": [
            ["python3", "scripts/test_check_reqwest_builders.py"],
            ["python3", "scripts/check-reqwest-builders.py"],
        ],
        "fix": "build the client through the shared platform constructor",
    },
    {
        "name": "bare-git",
        "commands": [["python3", "scripts/test_check_bare_git.py"], ["python3", "scripts/check-bare-git.py"]],
        "fix": "spawn git through the shared helper named in the output",
    },
    {
        "name": "budget-scripts",
        "commands": [
            ["python3", "scripts/test_check_dead_code_budget.py"],
            ["python3", "scripts/test_check_blocking_calls_budget.py"],
            ["python3", "scripts/test_check_file_size_budget.py"],
            ["python3", "scripts/check-swallowed-errors-budget.test.py"],
        ],
        "fix": "repair the budget checker under scripts/",
    },
    ratchet("dead-code"),
    ratchet("blocking-calls"),
    ratchet("swallowed-errors"),
    {**ratchet("file-size"), "fix": "split the file along a real seam; budgets may shrink but never grow"},
    {
        "name": "readme",
        "commands": [
            ["python3", "scripts/check-readme-translations.py"],
            ["bash", "scripts/check-readme-locales.sh"],
        ],
        "fix": "update the translated README named in the output",
    },
    {
        "name": "locales",
        "commands": [
            ["python3", "scripts/check-tui-locale-parity.py"],
            ["sh", "scripts/check-tui-product-vocabulary.sh"],
            ["node", "web/scripts/check-locales.mjs"],
        ],
        "fix": "translate the missing keys in every complete locale pack",
    },
]


def run_gate(gate: dict) -> dict:
    started = time.monotonic()
    output: list[str] = []
    ok = True
    for command in gate["commands"]:
        output.append(f"$ {' '.join(command)}")
        try:
            result = subprocess.run(
                command,
                cwd=ROOT,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                text=True,
                errors="replace",
                timeout=TIMEOUT_SECONDS,
            )
        except subprocess.TimeoutExpired:
            output.append(f"timed out after {TIMEOUT_SECONDS} seconds")
            ok = False
            break
        except OSError as error:
            output.append(f"could not start: {error}")
            ok = False
            break
        output.append(result.stdout.rstrip())
        if result.returncode != 0:
            output.append(f"exit {result.returncode}")
            ok = False
            break
    return {**gate, "ok": ok, "seconds": time.monotonic() - started, "output": "\n".join(output)}


def report(results: list[dict], wall: float) -> int:
    on_actions = os.environ.get("GITHUB_ACTIONS") == "true"
    failed = [result for result in results if not result["ok"]]
    for result in sorted(results, key=lambda r: r["ok"]):
        state = "ok" if result["ok"] else "FAILED"
        print(f"{state:<7}{result['seconds']:6.1f}s  {result['name']}")
    for result in failed:
        print(f"{'::group::' if on_actions else ''}{result['name']} output")
        print(result["output"])
        if on_actions:
            print("::endgroup::")
            print(f"::error title=Fast gate {result['name']}::Fix: {result['fix']}")
        else:
            print(f"Fix: {result['fix']}")
    print(f"{len(results) - len(failed)} of {len(results)} fast gates passed in {wall:.0f}s")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as out:
            out.write("### Fast gates\n\n| Gate | Result | Seconds | Fix |\n| --- | --- | ---: | --- |\n")
            for result in results:
                state = "pass" if result["ok"] else "**fail**"
                fix = "" if result["ok"] else result["fix"]
                out.write(f"| {result['name']} | {state} | {result['seconds']:.0f} | {fix} |\n")
    return 1 if failed else 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    parser.add_argument("--list", action="store_true", help="print the gates as JSON")
    parser.add_argument("--only", help="comma separated gate names")
    parser.add_argument("--jobs", type=int, default=max(2, os.cpu_count() or 2))
    args = parser.parse_args(argv)
    gates = GATES
    if args.only is not None:
        names = [name.strip() for name in args.only.split(",") if name.strip()]
        known = {gate["name"] for gate in GATES}
        unknown = [name for name in names if name not in known]
        if unknown or not names:
            parser.error(f"unknown gate {', '.join(unknown) or '(none given)'}; choose from {', '.join(sorted(known))}")
        gates = [gate for gate in GATES if gate["name"] in names]
    if args.list:
        print(json.dumps(gates, indent=2))
        return 0
    started = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = list(pool.map(run_gate, gates))
    return report(results, time.monotonic() - started)


if __name__ == "__main__":
    raise SystemExit(main())
