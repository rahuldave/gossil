"""Print one Markdown table of the capacity records of one run, and say whether a case failed.

    python3 scripts/capacity-summary.py RUN_FOLDER [CASE ...]

RUN_FOLDER holds the JSON records that tests/capacity.rs writes, one for each case. Each CASE names a
case that must have a record, such as many-files, or the test of the case, such as full_many_files,
and a missing record counts as a failure. The script
prints a row for each record. The row gives its result, and for gos, Fossil and Git the status, the time
of all steps, the highest peak memory and the size of the main repository. A list of the conditions
follows.

The script exits with 1 when a record gives the result fail, when a record cannot be read, when a named
case has no record, or when the folder holds no record. Otherwise it exits with 0. An expected failure,
fail-expected, and a case with a condition that did not run, incomplete, do not fail the run.
"""

import json
import sys
from pathlib import Path

# The tools of each record, in the order of the table.
TOOLS = ("gos", "fossil", "git")

# The case that each ignored test of tests/capacity.rs writes, so that a run of named tests needs a
# record of each.
TEST_CASES = {
    "full_own_source": "own-source",
    "full_many_files": "many-files",
    "full_large_file": "large-file",
    "full_long_history": "long-history",
    "full_long_history_shared": "long-history-shared",
    "full_shared_commit": "shared-commit",
    "full_publication": "publication",
    "full_deltas": "deltas",
    "full_many_issues": "many-issues",
    "full_large_issue": "large-issue",
    "full_busy_writer": "busy-writer",
    "full_file_over_the_ceiling": "file-over-ceiling",
    "full_file_at_the_ceiling": "file-at-ceiling",
    "full_many_branches": "many-branches",
    "full_branch_of_a_large_tree": "branch-large-tree",
    "by_hand_random_file_of_999_mb": "large-file-999mb",
}


def tool_cell(part):
    """The cell of one tool: its status, then the time of its steps, its peak memory and its repository."""
    status = part.get("status", "missing")
    if status not in ("pass", "fail"):
        return status
    seconds = sum(step.get("wall_s", 0) for step in part.get("steps", []))
    seconds += sum(series.get("total_s", 0) for series in part.get("series", []))
    peaks = [step.get("peak_rss_bytes", 0) for step in part.get("steps", [])]
    peaks += [series.get("peak_rss_bytes", 0) for series in part.get("series", [])]
    cell = f"{status}, {seconds:.2f} s, peak {max(peaks, default=0) / 1e6:.0f} MB"
    size = part.get("sizes", {}).get("repository")
    if size:
        cell += f", repository {size['bytes'] / 1e6:.2f} MB"
    return cell


def summary(folder, cases):
    """The lines of the table and of the conditions, and whether the run failed."""
    lines = ["| Case | Result | gos | Fossil | Git |", "|---|---|---|---|---|"]
    conditions = ["", "| Case | Condition | Status | Missing feature or reason |", "|---|---|---|---|"]
    failed = False
    seen = set()
    cases = [TEST_CASES.get(case, case) for case in cases]
    for path in sorted(Path(folder).glob("*.json")):
        try:
            record = json.loads(path.read_text())
            case = record["case"]
            result = record["result"]
            tools = record["tools"]
        except (OSError, ValueError, KeyError, TypeError) as error:
            lines.append(f"| {path.name} | unreadable: {error} | | | |")
            failed = True
            continue
        seen.add(case)
        failed |= result == "fail"
        cells = " | ".join(tool_cell(tools.get(tool, {})) for tool in TOOLS)
        lines.append(f"| {case} | {result} | {cells} |")
        for condition in record.get("conditions", []):
            why = condition.get("missing_feature") or condition.get("reason") or ""
            conditions.append(f"| {case} | {condition.get('id')} | {condition.get('status')} | {why} |")
    if not seen:
        lines.append("| none | missing: the folder holds no record | | | |")
        failed = True
    for case in cases:
        if case not in seen:
            lines.append(f"| {case} | missing: no record | | | |")
            failed = True
    verdict = "an unexpected failure happened" if failed else "no unexpected failure"
    return lines + conditions + ["", f"capacity: {verdict}"], failed


def main(argv):
    """Print the summary of the folder in ARGV and give the exit status."""
    if len(argv) < 2:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    lines, failed = summary(argv[1], argv[2:])
    print("\n".join(lines))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
