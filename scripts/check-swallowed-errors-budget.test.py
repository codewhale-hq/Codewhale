#!/usr/bin/env python3
import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "swallowed", Path(__file__).with_name("check-swallowed-errors-budget.py")
)
swallowed = importlib.util.module_from_spec(spec)
spec.loader.exec_module(swallowed)


class SwallowedErrorsTest(unittest.TestCase):
    def test_counts_each_target(self):
        src = """
fn a() {
    let _ = file.sync_all();
    let _ = write_atomic(&p, b"x");
    let _ = store.save_session(&s);
    let _ = tracker.record_failure(1);
    let _ = Command::new("x").spawn();
    let _unused = file.sync_all();
    file.sync_all().ok();
}
"""
        self.assertEqual(
            swallowed.count_text(src),
            {"sync_all": 1, "write_atomic": 1, "save_session": 1, "record_failure": 1, "spawn": 1},
        )

    def test_ignores_tests_comments_and_strings(self):
        src = """
// let _ = file.sync_all();
fn a() { let _ = other(); let s = "let _ = x.sync_all();"; }
#[cfg(test)]
mod tests { fn t() { let _ = file.sync_all(); } }
"""
        self.assertEqual(swallowed.count_text(src), {})

    def test_compare_flags_growth_and_reports_savings(self):
        failures, savings = swallowed.compare(
            {"a.rs": {"spawn": 2}}, {"a.rs": {"spawn": 1}, "b.rs": {"sync_all": 1}}
        )
        self.assertEqual(len(failures), 1)
        self.assertEqual(len(savings), 1)
        self.assertEqual(swallowed.compare({"a.rs": {"spawn": 1}}, {"a.rs": {"spawn": 1}}), ([], []))


if __name__ == "__main__":
    unittest.main()
