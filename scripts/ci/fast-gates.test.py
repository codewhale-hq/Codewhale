#!/usr/bin/env python3
"""Tests for scripts/ci/fast-gates.py. Runs no repository gate."""
from __future__ import annotations

import importlib.util
import io
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location("fast_gates", ROOT / "scripts/ci/fast-gates.py")
mod = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(mod)

PASS = {"name": "good", "commands": [[sys.executable, "-c", "print('fine')"]], "fix": "nothing"}
FAIL = {
    "name": "bad",
    "commands": [
        [sys.executable, "-c", "print('why it broke'); raise SystemExit(3)"],
        [sys.executable, "-c", "print('never reached')"],
    ],
    "fix": "run the fixer",
}


def run(gates, env=None, argv=()):
    out = io.StringIO()
    with mock.patch.object(mod, "GATES", gates), mock.patch.dict(os.environ, env or {}), redirect_stdout(out):
        if env is None:
            os.environ.pop("GITHUB_ACTIONS", None)
            os.environ.pop("GITHUB_STEP_SUMMARY", None)
        code = mod.main(list(argv))
    return code, out.getvalue()


class FastGatesTests(unittest.TestCase):
    def test_every_named_script_exists_and_every_gate_says_how_to_fix_it(self):
        names = [gate["name"] for gate in mod.GATES]
        self.assertEqual(len(names), len(set(names)))
        for gate in mod.GATES:
            self.assertTrue(gate["fix"], gate["name"])
            for command in gate["commands"]:
                for part in command:
                    if part.startswith(("scripts/", "web/")):
                        self.assertTrue((ROOT / part).is_file(), part)

    def test_one_failure_reports_its_output_and_fix_and_still_runs_the_rest(self):
        code, out = run([FAIL, PASS])
        self.assertEqual(code, 1)
        self.assertIn("why it broke", out)
        self.assertIn("exit 3", out)
        self.assertNotIn("never reached", out)
        self.assertIn("Fix: run the fixer", out)
        self.assertNotIn("fine", out)
        self.assertIn("1 of 2 fast gates passed", out)

    def test_actions_output_annotates_and_summarizes(self):
        with tempfile.TemporaryDirectory() as temp:
            summary = Path(temp) / "summary.md"
            code, out = run([FAIL, PASS], {"GITHUB_ACTIONS": "true", "GITHUB_STEP_SUMMARY": str(summary)})
            self.assertEqual(code, 1)
            self.assertIn("::error title=Fast gate bad::Fix: run the fixer", out)
            self.assertIn("| bad | **fail** |", summary.read_text())
            self.assertIn("| good | pass |", summary.read_text())

    def test_a_missing_tool_is_a_failure(self):
        code, out = run([{"name": "gone", "commands": [["codewhale-no-such-tool"]], "fix": "install it"}])
        self.assertEqual(code, 1)
        self.assertIn("could not start", out)

    def test_only_selects_and_rejects_unknown_names(self):
        self.assertEqual(run([FAIL, PASS], argv=["--only", "good"])[0], 0)
        for value in ("typo", ""):
            with self.assertRaises(SystemExit), redirect_stderr(io.StringIO()):
                run([FAIL, PASS], argv=["--only", value])


if __name__ == "__main__":
    unittest.main()
