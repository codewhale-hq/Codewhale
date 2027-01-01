#!/usr/bin/env python3
"""Tests for scripts/ci/npm-audit-all.sh with a stand-in npm."""
from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("npm-audit-all.sh")
CLEAN = '{"metadata":{"vulnerabilities":{"total":0}}}'


class NpmAuditTests(unittest.TestCase):
    def audit(self, npm: str, locks=("package-lock.json", "a/package-lock.json"), repo=True):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "repo"
            (root / "scripts/ci").mkdir(parents=True)
            shutil.copyfile(SCRIPT, root / "scripts/ci/npm-audit-all.sh")
            for lock in locks:
                (root / lock).parent.mkdir(exist_ok=True)
                (root / lock).write_text("{}")
            tools = Path(temp) / "bin"
            tools.mkdir()
            (tools / "npm").write_text(f"#!/usr/bin/env bash\n{npm}\n")
            (tools / "npm").chmod(0o755)
            env = {**os.environ, "PATH": f"{tools}{os.pathsep}{os.environ['PATH']}", "GIT_CEILING_DIRECTORIES": temp}
            if repo:
                subprocess.run(["git", "init", "-q"], cwd=root, env=env, check=True)
                subprocess.run(["git", "add", "-A"], cwd=root, env=env, check=True)
            return subprocess.run(
                ["bash", "scripts/ci/npm-audit-all.sh", str(Path(temp) / "reports")],
                cwd=root, env=env, capture_output=True, text=True,
            )

    def test_every_lockfile_is_audited_even_when_npm_reads_stdin(self):
        done = self.audit(f"cat >/dev/null; echo '{CLEAN}'")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("Audited 2 of 2 lockfiles.", done.stdout)

    def test_no_repository_and_no_lockfile_are_failures(self):
        self.assertNotEqual(self.audit(f"echo '{CLEAN}'", repo=False).returncode, 0)
        done = self.audit(f"echo '{CLEAN}'", locks=())
        self.assertEqual(done.returncode, 1)
        self.assertIn("nothing was audited", done.stderr)

    def test_findings_and_missing_reports_fail_after_auditing_the_rest(self):
        for npm in (f"echo '{CLEAN}'; [[ $PWD != */a ]]", "exit 0", "echo '{}'"):
            done = self.audit(npm)
            self.assertEqual(done.returncode, 1, npm)
            self.assertIn("== a", done.stdout)
            self.assertIn("== .", done.stdout)


if __name__ == "__main__":
    unittest.main()
