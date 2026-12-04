"""Print the ignored tests of tests/capacity.rs that names select, one on each line, for just capacity.

    python3 scripts/capacity-cases.py NAME ...

The script lists the ignored tests with `cargo test --list`, as cargo selects them by a part of their
name, and leaves out each by-hand test, whose name begins with `by_hand_`. just capacity never runs a
by-hand test, even when a name such as `file` matches it.

The script exits with 1 when the listing fails, as when the test does not build, and when no test
matches. Otherwise it prints the tests and exits with 0.
"""

import subprocess
import sys

# The prefix of each test that only a person runs, with cargo test, as docs/capacity.md says.
BY_HAND = "by_hand_"


def listing_command(names):
    """The cargo command that lists the ignored capacity tests that NAMES select, without the by-hand tests."""
    return ["cargo", "test", "--locked", "--release", "--test", "capacity", "-q", "--",
            "--ignored", "--list", "--format", "terse", "--skip", BY_HAND, *names]


def cases(listing):
    """The tests in the terse LISTING of cargo, in its order, without the by-hand tests."""
    found = []
    for line in listing.splitlines():
        if line.endswith(": test"):
            name = line[: -len(": test")]
            if not name.startswith(BY_HAND):
                found.append(name)
    return found


def main(names, run=subprocess.run):
    """List the tests that NAMES select, with RUN for the cargo command. Return the exit status."""
    if not names:
        print("capacity: name at least one test", file=sys.stderr)
        return 1
    result = run(listing_command(names), stdout=subprocess.PIPE, text=True, check=False)
    if result.returncode != 0:
        print(f"capacity: the listing of the tests failed with status {result.returncode}", file=sys.stderr)
        return 1
    found = cases(result.stdout)
    if not found:
        print(f"capacity: no ignored test matches {' '.join(names)}", file=sys.stderr)
        return 1
    print("\n".join(found))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
