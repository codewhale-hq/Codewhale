import contextlib
import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("links", Path(__file__).with_name("check-links.py"))
links = importlib.util.module_from_spec(spec)
spec.loader.exec_module(links)


class LinkCheckTest(unittest.TestCase):
    def test_retiring_and_replacing_a_page(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "笔记.md").write_text("# 目录\n", encoding="utf-8")
            readme = root / "README.md"
            listing = "README.md\0old.md\0笔记.md\0"
            with (
                patch.object(links, "REPO_ROOT", root),
                patch.object(links.subprocess, "run") as git,
                patch.object(sys, "argv", ["check-links.py", "--strict"]),
                contextlib.redirect_stdout(io.StringIO()) as log,
            ):
                git.return_value.stdout = listing
                readme.write_text("[old](old.md) [new](笔记.md#missing)", encoding="utf-8")
                self.assertEqual(links.main(), 1)
                self.assertIn("broken link old.md", log.getvalue())
                self.assertIn("missing anchor 笔记.md#missing", log.getvalue())
                readme.write_text("[new](%E7%AC%94%E8%AE%B0.md#%E7%9B%AE%E5%BD%95)", encoding="utf-8")
                self.assertEqual(links.main(), 0)


if __name__ == "__main__":
    unittest.main()
