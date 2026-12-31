#!/usr/bin/env python3
"""Hermetic tests for the changelog fragment compiler and validator."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("compile-changelog.py")
SPEC = importlib.util.spec_from_file_location("compile_changelog", SCRIPT)
assert SPEC and SPEC.loader
mod = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = mod
SPEC.loader.exec_module(mod)

CHANGELOG = """# Changelog

## [Unreleased]

### Fixed

- A legacy line written straight into Unreleased.

## [1.2.0] - 2026-01-01

### Added

- Older feature.

[Unreleased]: https://github.com/codewhale-hq/CodeWhale/compare/v1.2.0...HEAD
[1.2.0]: https://github.com/codewhale-hq/CodeWhale/compare/v1.1.0...v1.2.0
"""


def fragment(section: str = "Fixed", body: str = "Something works.", extra: str = "") -> str:
    return f"---\nsection: {section}\n{extra}---\n{body}\n"


class Repo:
    def __init__(self, changelog: str = CHANGELOG) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        (self.root / "changes").mkdir()
        (self.root / "changes" / "README.md").write_text("# not a fragment\n")
        (self.root / "CHANGELOG.md").write_text(changelog)

    def add(self, name: str, text: str) -> Path:
        path = self.root / "changes" / name
        path.write_text(text)
        return path

    def run(self, *args: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = mod.main([*args, "--root", str(self.root)])
        return code, out.getvalue(), err.getvalue()

    def close(self) -> None:
        self._tmp.cleanup()


class ValidatorTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = Repo()

    def tearDown(self) -> None:
        self.repo.close()

    def test_valid_fragments_pass_and_readme_is_ignored(self) -> None:
        self.repo.add("a.md", fragment(extra="issues: #12, #13\nprs: #14\ncredit: @some-one\n"))
        code, out, _ = self.repo.run("--check")
        self.assertEqual(code, 0)
        self.assertIn("1 pending, all valid", out)

    def test_no_fragment_directory_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "CHANGELOG.md").write_text(CHANGELOG)
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(mod.main(["--check", "--root", tmp]), 0)

    def assert_invalid(self, name: str, text: str, needle: str) -> None:
        self.repo.add(name, text)
        code, _, err = self.repo.run("--check")
        self.assertEqual(code, 1, err)
        self.assertIn(needle, err)

    def test_bad_section_fails(self) -> None:
        self.assert_invalid("a.md", fragment(section="Improved"), "section 'Improved' is not one of")

    def test_lowercase_section_fails(self) -> None:
        self.assert_invalid("a.md", fragment(section="fixed"), "is not one of")

    def test_missing_section_fails(self) -> None:
        self.assert_invalid("a.md", "---\nissues: #1\n---\nBody.\n", "section '' is not one of")

    def test_empty_body_fails(self) -> None:
        self.assert_invalid("a.md", fragment(body="  \n"), "body is empty")

    def test_missing_front_matter_fails(self) -> None:
        self.assert_invalid("a.md", "Just a line.\n", "must start with a `---`")

    def test_unclosed_front_matter_fails(self) -> None:
        self.assert_invalid("a.md", "---\nsection: Fixed\nBody.\n", "not closed")

    def test_unknown_key_fails(self) -> None:
        self.assert_invalid("a.md", fragment(extra="author: me\n"), "unknown front-matter line")

    def test_bare_issue_number_fails(self) -> None:
        self.assert_invalid("a.md", fragment(extra="issues: 7675\n"), "must be written as #N")

    def test_credit_needs_handle(self) -> None:
        self.assert_invalid("a.md", fragment(extra="credit: Some Person\n"), "must be a GitHub @handle")

    def test_multiple_entries_fail(self) -> None:
        self.assert_invalid("a.md", fragment(body="- One.\n- Two."), "more than one entry")

    def test_blank_line_paragraph_fails(self) -> None:
        self.assert_invalid("a.md", fragment(body="First paragraph.\n\nSecond paragraph."), "or paragraph")

    def test_numbered_item_fails(self) -> None:
        self.assert_invalid("a.md", fragment(body="Intro.\n1. Step."), "more than one entry")

    def test_heading_body_fails(self) -> None:
        self.assert_invalid("a.md", fragment(body="# Title"), "not a heading")

    def test_wrapped_line_starting_with_issue_passes(self) -> None:
        self.repo.add("a.md", fragment(body="Fixes the crash reported in\n#1234 when idle."))
        code, _, err = self.repo.run("--check")
        self.assertEqual(code, 0, err)

    def test_bad_file_name_fails(self) -> None:
        self.assert_invalid("Fix Thing.md", fragment(), "lowercase slug")

    def test_non_markdown_file_fails(self) -> None:
        self.assert_invalid("note.txt", "x", "only `<slug>.md` fragment files")


class RenderTests(unittest.TestCase):
    def test_render_credit_and_refs(self) -> None:
        frag = mod.Fragment(Path("x.md"), "Fixed", "It works", ["#1"], ["#2"], ["@a", "@b", "@c"])
        self.assertEqual(
            frag.render(),
            "- It works. Thanks [@a](https://github.com/a), [@b](https://github.com/b), and "
            "[@c](https://github.com/c) ([#1](https://github.com/codewhale-hq/Codewhale/issues/1), "
            "[#2](https://github.com/codewhale-hq/Codewhale/pull/2)).",
        )

    def test_render_refs_only_and_plain(self) -> None:
        self.assertEqual(
            mod.Fragment(Path("x.md"), "Fixed", "It works.", ["#9"]).render(),
            "- It works ([#9](https://github.com/codewhale-hq/Codewhale/issues/9)).",
        )
        self.assertEqual(mod.Fragment(Path("x.md"), "Fixed", "It works.").render(), "- It works.")
        self.assertEqual(
            mod.Fragment(Path("x.md"), "Fixed", "Wait...", ["#9"]).render(),
            "- Wait... ([#9](https://github.com/codewhale-hq/Codewhale/issues/9)).",
        )

    def test_wrapped_body_and_leading_bullet_join(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp, "wrap.md")
            path.write_text("---\nsection: Added\n---\n\n- First half\n  second half.\n")
            self.assertEqual(mod.parse_fragment(path).body, "First half second half.")


class CompileTests(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = Repo()

    def tearDown(self) -> None:
        self.repo.close()

    def test_creates_dated_section_in_keep_a_changelog_order(self) -> None:
        self.repo.add("b-security.md", fragment("Security", "Tokens stay out of logs."))
        self.repo.add("a-added.md", fragment("Added", "New thing.", "issues: #5\n"))
        self.repo.add("c-fixed.md", fragment("Fixed", "Second fix."))
        code, out, err = self.repo.run("1.3.0", "--date", "2026-02-02", "--no-sync")
        self.assertEqual(code, 0, err)
        self.assertIn("folded 3 fragment(s)", out)
        text = (self.repo.root / "CHANGELOG.md").read_text()
        expected = (
            "## [Unreleased]\n\n"
            "## [1.3.0] - 2026-02-02\n\n"
            "### Added\n\n"
            "- New thing ([#5](https://github.com/codewhale-hq/Codewhale/issues/5)).\n\n"
            "### Fixed\n\n"
            "- A legacy line written straight into Unreleased.\n"
            "- Second fix.\n\n"
            "### Security\n\n"
            "- Tokens stay out of logs.\n\n"
            "## [1.2.0] - 2026-01-01\n"
        )
        self.assertIn(expected, text)
        self.assertIn("[Unreleased]: https://github.com/codewhale-hq/CodeWhale/compare/v1.3.0...HEAD\n", text)
        self.assertIn("[1.3.0]: https://github.com/codewhale-hq/CodeWhale/compare/v1.2.0...v1.3.0\n", text)
        remaining = sorted(p.name for p in (self.repo.root / "changes").iterdir())
        self.assertEqual(remaining, ["README.md"])

    def test_merges_into_existing_section_keeping_order_and_summary(self) -> None:
        changelog = CHANGELOG.replace(
            "## [1.2.0] - 2026-01-01\n\n### Added\n\n- Older feature.\n",
            "## [1.2.0] - Unreleased candidate\n\nSummary paragraph.\n\n"
            "### Fixed\n\n- Existing fix.\n\n### Contributors\n\nThanks everyone.\n",
        ).replace("## [Unreleased]\n\n### Fixed\n\n- A legacy line written straight into Unreleased.\n\n", "## [Unreleased]\n\n")
        self.repo.close()
        self.repo = Repo(changelog)
        self.repo.add("x.md", fragment("Added", "Fresh feature."))
        self.repo.add("y.md", fragment("Fixed", "Fresh fix."))
        code, _, err = self.repo.run("1.2.0", "--no-sync")
        self.assertEqual(code, 0, err)
        text = (self.repo.root / "CHANGELOG.md").read_text()
        self.assertIn(
            "## [Unreleased]\n\n## [1.2.0] - Unreleased candidate\n\nSummary paragraph.\n\n"
            "### Added\n\n- Fresh feature.\n\n"
            "### Fixed\n\n- Existing fix.\n- Fresh fix.\n\n"
            "### Contributors\n\nThanks everyone.\n\n[Unreleased]:",
            text,
        )
        self.assertEqual(text.count("[1.2.0]: "), 1)

    def test_dry_run_changes_nothing(self) -> None:
        frag = self.repo.add("a.md", fragment())
        before = (self.repo.root / "CHANGELOG.md").read_text()
        code, out, _ = self.repo.run("1.3.0", "--dry-run")
        self.assertEqual(code, 0)
        self.assertIn("- Something works.", out)
        self.assertTrue(frag.exists())
        self.assertEqual((self.repo.root / "CHANGELOG.md").read_text(), before)

    def test_invalid_fragment_blocks_compile(self) -> None:
        good = self.repo.add("a.md", fragment())
        self.repo.add("b.md", fragment(section="Nope"))
        before = (self.repo.root / "CHANGELOG.md").read_text()
        code, _, err = self.repo.run("1.3.0", "--no-sync")
        self.assertEqual(code, 1)
        self.assertIn("Nope", err)
        self.assertTrue(good.exists())
        self.assertEqual((self.repo.root / "CHANGELOG.md").read_text(), before)

    def test_refuses_version_below_newest_release(self) -> None:
        changelog = self.repo.root / "CHANGELOG.md"
        changelog.write_text(
            CHANGELOG.replace("## [Unreleased]\n", "## [Unreleased]\n\n## [1.3.0] - 2026-02-01\n\n### Added\n\n- Newer.\n", 1)
        )
        before = changelog.read_text()
        frag = self.repo.add("a.md", fragment())
        code, _, err = self.repo.run("1.2.0", "--no-sync")
        self.assertEqual(code, 1)
        self.assertIn("already has `## [1.2.0]` below the newest release", err)
        self.assertTrue(frag.exists())
        self.assertEqual(changelog.read_text(), before)

    def test_requires_version(self) -> None:
        with self.assertRaises(SystemExit), contextlib.redirect_stderr(io.StringIO()):
            self.repo.run("not-a-version")


class HighlightTests(unittest.TestCase):
    def test_highlights_are_parsed_and_left_out_of_the_stable_section(self) -> None:
        repo = Repo()
        path = repo.add("a.md", fragment(extra="highlight: Faster start\nhighlight.zh-Hans: 启动更快\n"))
        self.assertEqual(mod.parse_fragment(path).highlights, {"en": "Faster start", "zh-Hans": "启动更快"})
        code, out, _ = repo.run("1.3.0", "--date", "2026-02-02", "--dry-run")
        self.assertEqual(code, 0)
        self.assertNotIn("Faster start", out)

    def test_bad_highlights_are_rejected(self) -> None:
        for extra, message in (
            ("highlight:\n", "is empty"),
            ("highlight.zh-Hans: 启动更快\n", "needs the English"),
            ("highlight.: x\n", "unknown front-matter"),
            ("highlight: Fast\nhighlight.xx: x\n", "names no locale pack"),
        ):
            repo = Repo()
            locales = repo.root / "crates/localization/locales"
            locales.mkdir(parents=True)
            for locale in ("en", "zh-Hans"):
                (locales / f"{locale}.json").write_text("{}")
            repo.add("a.md", fragment(extra=extra))
            code, _, err = repo.run("--check")
            self.assertEqual(code, 1, extra)
            self.assertIn(message, err)


if __name__ == "__main__":
    unittest.main()
