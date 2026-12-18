#!/usr/bin/env python3
"""Tests for scripts/check-docs-drift.py."""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECKER = Path(__file__).resolve().with_name("check-docs-drift.py")

REGISTRY = """\
[[feature]]
id = "skills"
name = "Skill plugins"
summary = "Trusted instruction packages."
status = "stable"
flag = "skills"
docs = "docs/SKILLS.md"
owner = "crates/skills/src"
"""

CARGO_TOML = """\
[workspace]
members = []

[workspace.package]
version = "0.10.5"
"""


class DocsDriftTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = Path(self.tmp.name)
        self.git("init", "-q")
        self.git("config", "user.name", "Docs Drift Test")
        self.git("config", "user.email", "docs-drift@example.com")
        self.write("Cargo.toml", CARGO_TOML)
        self.write("docs/features.toml", REGISTRY)
        self.write("docs/SKILLS.md", "# Skills\n\nThe `skills` flag enables skill plugins.\n")
        self.write("crates/skills/src/lib.rs", "pub fn skills() {}\n")
        self.commit("chore: seed")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def git(self, *args: str) -> str:
        return subprocess.run(
            ["git", *args], cwd=self.repo, check=True, capture_output=True, text=True
        ).stdout

    def write(self, rel: str, text: str) -> None:
        path = self.repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit(self, message: str, body: str | None = None) -> None:
        self.git("add", "-A")
        args = ["commit", "-qm", message]
        if body:
            args.extend(["-m", body])
        self.git(*args)

    def head(self) -> str:
        return self.git("rev-parse", "HEAD").strip()

    def run_checker(self, base: str, *flags: str) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env["CODEWHALE_REPO_ROOT"] = str(self.repo)
        return subprocess.run(
            [sys.executable, str(CHECKER), *flags, base, "HEAD"],
            cwd=self.repo,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_owner_change_without_summary_fails(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.commit("feat(skills): tighten the loader")
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("changed but the summary did not", result.stderr)

    def test_summary_update_passes(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.write(
            "docs/features.toml",
            REGISTRY.replace(
                "Trusted instruction packages.",
                "Trusted instruction packages, with a tighter loader.",
            ),
        )
        self.commit("feat(skills): tighten the loader")
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_no_behaviour_change_escape_passes(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.commit(
            "refactor(skills): move the loader",
            "No-behaviour-change: file move only",
        )
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_docs_page_missing_the_flag_fails(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.write(
            "docs/features.toml",
            REGISTRY.replace(
                "Trusted instruction packages.",
                "Trusted instruction packages, with a tighter loader.",
            ),
        )
        self.write("docs/SKILLS.md", "# Skills\n\nNo flag named here.\n")
        self.commit("feat(skills): tighten the loader")
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("does not mention skills", result.stderr)

    def test_no_behaviour_change_elsewhere_does_not_excuse_the_owner(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.commit("feat(skills): tighten the loader")
        self.write("README.md", "readme\n")
        self.commit("docs: readme", "No-behaviour-change: docs only")
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("changed but the summary did not", result.stderr)

    def test_row_without_flag_skips_the_mention_check(self) -> None:
        self.write("docs/features.toml", REGISTRY.replace('flag = "skills"\n', ""))
        self.write("docs/SKILLS.md", "# Skills\n\nNo registry slug named here.\n")
        self.commit("chore: drop the flag")
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.commit("refactor(skills): move the loader", "No-behaviour-change: file move only")
        result = self.run_checker(base)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def run_version_check(self, *flags: str) -> subprocess.CompletedProcess[str]:
        env = os.environ.copy()
        env["CODEWHALE_REPO_ROOT"] = str(self.repo)
        return subprocess.run(
            [sys.executable, str(CHECKER), "--version-drift-only", *flags],
            cwd=self.repo,
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_warn_only_reports_and_exits_zero(self) -> None:
        base = self.head()
        self.write("crates/skills/src/lib.rs", "pub fn skills() { let _ = 1; }\n")
        self.commit("feat(skills): tighten the loader")
        result = self.run_checker(base, "--warn-only")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("changed but the summary did not", result.stderr)

    def test_stale_pinned_github_urls_fail_and_exclusions_pass(self) -> None:
        self.write(
            "docs/MCP.md",
            "See https://github.com/codewhale-hq/CodeWhale/blob/v0.10.2/docs/MCP.md\n",
        )
        self.write(
            "README.md",
            "See https://github.com/codewhale-hq/CodeWhale/tree/v0.10.4/docs/\n",
        )
        self.write(
            "web/gt-catalog/en.json",
            '{"link":"https://github.com/codewhale-hq/CodeWhale/blob/v0.10.2/docs/MCP.md"}\n',
        )
        self.write(
            "CHANGELOG.md",
            "https://github.com/codewhale-hq/CodeWhale/blob/v0.9.1/docs/MCP.md\n",
        )
        self.write(
            "docs/design/OLD.md",
            "https://github.com/codewhale-hq/CodeWhale/blob/v0.9.1/docs/MCP.md\n",
        )
        self.write(
            "docs/releases/v0.10.2.md",
            "https://github.com/codewhale-hq/CodeWhale/tree/v0.10.2/docs/\n",
        )
        self.write(
            "docs/OTHER.md",
            "https://github.com/example-org/tool/blob/v0.8.0/README.md\n"
            "https://github.com/codewhale-hq/CodeWhale/blob/v0.10.5/docs/MCP.md\n",
        )
        result = self.run_version_check()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("docs/MCP.md:1: stale pinned GitHub URL", result.stderr)
        self.assertIn("README.md:1: stale pinned GitHub URL", result.stderr)
        self.assertIn("web/gt-catalog/en.json:1: stale pinned GitHub URL", result.stderr)
        self.assertNotIn("CHANGELOG.md", result.stderr)
        self.assertNotIn("docs/design/OLD.md", result.stderr)
        self.assertNotIn("docs/releases/v0.10.2.md", result.stderr)
        self.assertNotIn("docs/OTHER.md", result.stderr)

    def test_stale_docker_image_tags_fail_and_current_passes(self) -> None:
        self.write("docs/DOCKER.md", "docker run ghcr.io/hmbown/codewhale:v0.10.0\n")
        self.write(
            "web/gt-catalog/zh.json",
            '{"code":"ghcr.io/hmbown/codewhale:v0.10.4"}\n',
        )
        self.write("docs/CURRENT.md", "docker run ghcr.io/hmbown/codewhale:v0.10.5\n")
        result = self.run_version_check()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("docs/DOCKER.md:1: stale Docker image tag", result.stderr)
        self.assertIn("web/gt-catalog/zh.json:1: stale Docker image tag", result.stderr)
        self.assertNotIn("docs/CURRENT.md", result.stderr)

    def test_stale_version_framing_fails_and_current_or_captures_pass(self) -> None:
        self.write(
            "docs/GUIDE.md",
            "\n".join(
                [
                    "This command was introduced in 0.9.",
                    "As of v0.10.2, plugins load automatically.",
                    "New in 0.10.4: faster startup.",
                    "The new v0.9.4 strings are ready.",
                    "From 0.10.3 on, PATH is updated.",
                    "Starting with v0.10.5, releases are signed.",
                    "Temperature ranges from 0.0 to 1.0.",
                    "Captured on 2026-11-24 from v0.10.4 in a live terminal.",
                ]
            )
            + "\n",
        )
        result = self.run_version_check()
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("docs/GUIDE.md:1: stale version framing 'introduced in 0.9'", result.stderr)
        self.assertIn("docs/GUIDE.md:2: stale version framing 'As of v0.10.2'", result.stderr)
        self.assertIn("docs/GUIDE.md:3: stale version framing 'New in 0.10.4'", result.stderr)
        self.assertIn("docs/GUIDE.md:4: stale version framing 'new v0.9.4'", result.stderr)
        self.assertIn("docs/GUIDE.md:5: stale version framing 'From 0.10.3'", result.stderr)
        self.assertNotIn("docs/GUIDE.md:6:", result.stderr)
        self.assertNotIn("docs/GUIDE.md:7:", result.stderr)
        self.assertNotIn("docs/GUIDE.md:8:", result.stderr)

    def test_version_reads_dynamically_from_cargo_toml(self) -> None:
        self.write("docs/DOCKER.md", "docker run ghcr.io/hmbown/codewhale:v0.10.5\n")
        ok = self.run_version_check()
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)
        self.write("Cargo.toml", CARGO_TOML.replace("0.10.5", "0.10.6"))
        stale = self.run_version_check()
        self.assertEqual(stale.returncode, 1, stale.stdout + stale.stderr)
        self.assertIn("current 0.10.6", stale.stderr)
        warn = self.run_version_check("--warn-only")
        self.assertEqual(warn.returncode, 0, warn.stdout + warn.stderr)
        self.assertIn("current 0.10.6", warn.stderr)


if __name__ == "__main__":
    unittest.main()
