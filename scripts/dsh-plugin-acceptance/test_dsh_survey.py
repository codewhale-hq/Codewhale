"""Offline fixtures for the scheduled DSH activation suite."""
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import dsh_survey as survey
import survey_isolation


class HeadSurvey(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.commit = "a" * 40
        self.inputs = self.root / "cache"
        self.out = self.root / "result.json"
        self.version = "0.4.0-rc.1"
        self.bundles = [("@team/first", "optional")]
        self.guides = ["docs/upgrade-guide/v0.4.0-alpha.2/tooling/guide.md"]
        self.marketplace = self.root / "marketplace.json"
        self.catalog = {"repository": "fixture", "revision": "b" * 40, "catalog": {"plugins": []}}
        survey.write_json(self.marketplace, self.catalog)
        self.tar = self.inputs / "packages" / f"@team+first@{self.version}.tgz"
        self.tar.parent.mkdir(parents=True)
        self.tar.write_bytes(b"package")
        self.row = {"set": "upstream", "kind": "optional", "package": "@team/first", "version": self.version,
                    "tarball": self.tar.name, "sha256": survey.acceptance.sha256_file(self.tar)}
        self.cache = {"schema": survey.INPUTS_SCHEMA, "rows": [self.row], "frame_modules": {},
                      "upstream": {"repository": survey.UPSTREAM, "version": self.version, "commit": self.commit},
                      "marketplace": {key: self.catalog[key] for key in ("repository", "revision")}}
        survey.write_json(self.inputs / "inputs.json", self.cache)
        self.enterContext(patch.object(survey, "MARKETPLACE", self.marketplace))

    def run_head(self, tag):
        self.enterContext(patch.object(survey, "upstream_head", return_value=(self.commit, self.version, self.bundles, self.guides)))
        self.enterContext(patch.object(survey, "git_data", return_value=tag))
        self.enterContext(patch.object(survey, "http", side_effect=AssertionError("offline replay fetched from npm")))
        self.enterContext(patch.object(survey, "survey", return_value=survey.made_up("@team/first", True)))
        self.enterContext(patch.object(sys, "argv", ["dsh_survey.py", "head", "--upstream", str(self.root),
                                                    "--engine", sys.executable, "--inputs", str(self.inputs), "--out", str(self.out)]))
        return survey.main(), json.loads(self.out.read_text())

    def test_records_engine_and_guides_without_touching_cached_inputs(self):
        before = (self.inputs / "inputs.json").read_bytes()
        code, result = self.run_head(self.commit)
        self.assertEqual(code, 0)
        self.assertTrue(result["passed"])
        self.assertEqual(result["revision"]["commit"], self.commit)
        self.assertEqual(result["measured_with"]["engine_sha256"], survey.acceptance.sha256_file(Path(sys.executable)))
        self.assertEqual(result["upgrade_guides"], self.guides)
        self.assertEqual(before, (self.inputs / "inputs.json").read_bytes())

    def test_stale_tag_writes_new_failure(self):
        survey.write_json(self.out, {"passed": True})
        code, result = self.run_head("b" * 40)
        self.assertEqual(code, 1)
        self.assertFalse(result["passed"])
        self.assertIn("release tag", result["error"])

    def test_corrupt_tarball_is_not_activated(self):
        self.tar.write_bytes(b"changed")
        code, result = self.run_head(self.commit)
        self.assertEqual(code, 1)
        self.assertIn("digest mismatch", result["error"])
        survey.survey.assert_not_called()

    def test_missing_row_is_not_a_pass(self):
        self.cache["rows"] = []
        survey.write_json(self.inputs / "inputs.json", self.cache)
        code, result = self.run_head(self.commit)
        self.assertEqual(code, 1)
        self.assertFalse(result["passed"])
        survey.survey.assert_not_called()

    def test_source_commit_and_upgrade_guide_are_data(self):
        source = "\n".join(f"export const {variable} = ['@team/{kind}']" for variable, kind in survey.BUNDLE_LISTS)
        paths = [*self.guides, "docs/upgrade-guide/v0.3.0/different/guide.md", "elsewhere"]
        with patch.object(survey, "git_data", side_effect=[self.commit, json.dumps({"version": self.version}), source, "\n".join(paths)]):
            commit, version, bundles, guides = survey.upstream_head(self.root)
            self.assertEqual((commit, version, len(bundles), guides), (self.commit, self.version, 3, self.guides))

    def test_client_and_service_requirements_gate_support(self):
        sample = {"set": "upstream", "installed": True, "activated": True, "client": {
            "seats_offered": ["main", "thread"], "seats_rendered": ["main"],
        }}
        self.assertFalse(survey.verdict([sample])["passed"])
        sample["client"]["seats_rendered"].append("thread")
        self.assertTrue(survey.verdict([sample])["passed"])
        self.assertFalse(survey.verdict([{**sample, "refused_services": ["example"]}])["passed"])
        sample["client"]["problems"] = ["incomplete"]
        self.assertFalse(survey.verdict([sample])["passed"])

    def test_failure_text_keeps_the_package_without_local_paths(self):
        raw = {"client": {"problems": [str(Path(tempfile.gettempdir()) / "dsh-survey-random" / "file.js")]},
               "reason": str(Path.home() / "case"), "activated": False}
        clean = survey.portable_result(raw)
        self.assertEqual(clean["client"]["problems"], ["<local>/dsh-survey/file.js"])
        self.assertEqual(clean["reason"], "<local>/case")
        self.assertIs(clean["activated"], False)

    def test_no_unsandboxed_client_fallback(self):
        with patch.object(sys, "platform", "other"), self.assertRaises(OSError):
            survey_isolation.client_command([sys.executable], self.tar, self.root, self.root)

    def test_non_registry_download_refused(self):
        for source in ("http://registry.npmjs.org/a", "https://registry.npmjs.org.invalid/a", "file:///tmp/input"):
            with self.assertRaises(SystemExit):
                survey.require_registry(source)


if __name__ == "__main__":
    unittest.main()
