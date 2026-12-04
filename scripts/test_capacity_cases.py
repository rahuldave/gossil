"""Tests of scripts/capacity-cases.py: which tests a run of just capacity with names selects."""

import contextlib
import importlib.util
import io
import subprocess
import unittest
from pathlib import Path

SPEC = importlib.util.spec_from_file_location("capacity_cases", Path(__file__).with_name("capacity-cases.py"))
CASES = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CASES)


def runner(returncode, stdout):
    """A stand-in for subprocess.run that records its command and gives RETURNCODE and STDOUT."""
    calls = []

    def run(command, **_options):
        calls.append(command)
        return subprocess.CompletedProcess(command, returncode, stdout=stdout)

    return run, calls


def outcome(names, run):
    """Run main with NAMES and RUN. Return its status, stdout and stderr."""
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        status = CASES.main(names, run)
    return status, out.getvalue(), err.getvalue()


class CapacityCases(unittest.TestCase):
    """The listing, its failures and the by-hand tests."""

    def test_the_tests_that_the_names_select_are_printed_in_order(self):
        run, calls = runner(0, "full_large_file: test\nfull_many_files: test\n")
        self.assertEqual(outcome(["file"], run), (0, "full_large_file\nfull_many_files\n", ""))
        self.assertEqual(calls, [CASES.listing_command(["file"])])
        self.assertEqual(calls[0][-3:], ["--skip", "by_hand_", "file"])

    def test_a_by_hand_test_is_never_selected(self):
        listing = "by_hand_random_file_of_999_mb: test\nfull_large_file: test\n"
        self.assertEqual(CASES.cases(listing), ["full_large_file"])
        run, _ = runner(0, "by_hand_random_file_of_999_mb: test\n")
        status, out, err = outcome(["by_hand"], run)
        self.assertEqual((status, out), (1, ""))
        self.assertIn("no ignored test matches by_hand", err)

    def test_a_failed_listing_is_not_taken_for_no_match(self):
        run, _ = runner(101, "")
        status, out, err = outcome(["deltas"], run)
        self.assertEqual((status, out), (1, ""))
        self.assertEqual(err, "capacity: the listing of the tests failed with status 101\n")

    def test_no_match_fails(self):
        run, _ = runner(0, "\n0 tests, 0 benchmarks\n")
        self.assertEqual(outcome(["nothing"], run), (1, "", "capacity: no ignored test matches nothing\n"))

    def test_no_name_fails_without_a_listing(self):
        run, calls = runner(0, "")
        self.assertEqual(outcome([], run)[0], 1)
        self.assertEqual(calls, [])


if __name__ == "__main__":
    unittest.main()
