"""Tests of scripts/capacity-summary.py: which records make a run fail, and what the table shows."""

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("capacity_summary", Path(__file__).with_name("capacity-summary.py"))
SUMMARY = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SUMMARY)


def record(case, result, gos_status="pass"):
    """A small record of CASE with RESULT, a gos part with one step and a size, and Fossil not run."""
    return {
        "case": case,
        "result": result,
        "tools": {
            "gos": {
                "status": gos_status,
                "steps": [{"wall_s": 1.5, "peak_rss_bytes": 20_000_000}],
                "series": [{"total_s": 2.0, "peak_rss_bytes": 30_000_000}],
                "sizes": {"repository": {"bytes": 1_000_000}},
            },
            "fossil": {"status": "not-run"},
            "git": {"status": "not-applicable"},
        },
        "conditions": [{"id": "c", "status": result, "missing_feature": "deltas"}],
    }


class Summary(unittest.TestCase):
    """The exit status follows the results, and the table names each tool and condition."""

    def run_folder(self, records, cases=(), extra=None):
        """Write RECORDS, and the text EXTRA as bad.json, then run the script on the folder."""
        with tempfile.TemporaryDirectory() as folder:
            for item in records:
                Path(folder, f"{item['case']}.json").write_text(json.dumps(item))
            if extra is not None:
                Path(folder, "bad.json").write_text(extra)
            return SUMMARY.summary(folder, list(cases))

    def test_pass_and_expected_failure_do_not_fail_the_run(self):
        lines, failed = self.run_folder([record("a", "pass"), record("b", "fail-expected")], ["a", "b"])
        self.assertFalse(failed)
        self.assertIn("capacity: no unexpected failure", lines)
        self.assertIn("| b | c | fail-expected | deltas |", lines)

    def test_a_failed_case_fails_the_run(self):
        lines, failed = self.run_folder([record("a", "pass"), record("b", "fail", "fail")])
        self.assertTrue(failed)
        self.assertIn("capacity: an unexpected failure happened", lines)

    def test_a_missing_case_fails_the_run(self):
        lines, failed = self.run_folder([record("a", "pass")], ["a", "b"])
        self.assertTrue(failed)
        self.assertIn("| b | missing: no record | | | |", lines)

    def test_an_unreadable_record_fails_the_run(self):
        _, failed = self.run_folder([record("a", "pass")], extra="{not json")
        self.assertTrue(failed)

    def test_the_cells_give_status_time_peak_and_size(self):
        lines, _ = self.run_folder([record("a", "incomplete")])
        row = next(line for line in lines if line.startswith("| a |"))
        self.assertEqual(
            row, "| a | incomplete | pass, 3.50 s, peak 30 MB, repository 1.00 MB | not-run | not-applicable |"
        )

    def test_an_empty_folder_fails_the_run(self):
        lines, failed = self.run_folder([])
        self.assertTrue(failed)
        self.assertIn("| none | missing: the folder holds no record | | | |", lines)

    def test_no_folder_is_a_usage_error(self):
        self.assertEqual(SUMMARY.main(["capacity-summary.py"]), 2)


if __name__ == "__main__":
    unittest.main()
