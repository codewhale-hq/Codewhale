import runpy
import unittest
from pathlib import Path


sync = runpy.run_path(str(Path(__file__).with_name("sync-marketplace.py")))
archives = sync["admitted_dsh_archives"]()
check_remote = sync["check_remote"]


def candidate(key):
    source, version, digest = key
    return {"name": "fixture", "source": source, "version": version, "sha256": digest}


class SnapshotPins(unittest.TestCase):
    def test_admitted_archive_without_a_declared_os_filter(self):
        entry = candidate(next(key for key in archives if "dsh-code-review/" in key[0]))
        check_remote(entry, archives)
        self.assertNotIn("platforms", entry)

    def test_os_declaration_round_trips(self):
        entry = candidate(next(key for key in archives if "/dsh-cost-meter/" in key[0]))
        check_remote(entry, archives)
        self.assertEqual(entry["platforms"], ["macos", "linux", "windows"])

    def test_omission_is_bound_to_the_entire_reviewed_pin(self):
        key = next(key for key in archives if "dsh-code-review/" in key[0])
        original = candidate(key)
        for changes in (
            {"source": original["source"] + "?mirror=1"},
            {"version": "2.0.0"},
            {"sha256": "0" * 64},
            {"source": "https://example.org/plugin.tgz"},
        ):
            with self.subTest(changes=changes), self.assertRaises(SystemExit):
                check_remote({**original, **changes}, archives)
        for declarations in ({"os": ["darwin"]}, {"dsh.bundle.platforms": ["wsl"]}):
            with self.subTest(declarations=declarations), self.assertRaises(SystemExit):
                check_remote(original.copy(), {key: declarations})

    def test_generic_remote_requires_a_version_digest_and_explicit_valid_platforms(self):
        valid = {"name": "binary", "source": "https://example.org/v1/plugin.tgz",
                 "version": "1.0.0", "sha256": "a" * 64, "platforms": ["macos"]}
        check_remote(valid, archives)
        for changes in ({"source": "https://example.org/latest/plugin.tgz"}, {"version": ""},
                        {"sha256": "short"}, {"platforms": None}, {"platforms": []},
                        {"platforms": ["macos", "macos"]}, {"platforms": ["unknown"]}):
            with self.subTest(changes=changes), self.assertRaises(SystemExit):
                check_remote({**valid, **changes}, archives)


if __name__ == "__main__":
    unittest.main()
