"""Check the build and CI settings that keep Gossil's cached and parallel test runs correct.

    python3 scripts/check-ci-config.py [ROOT]

It prints each problem. It exits with 1 when it finds a problem, and with 0 when it finds none. A file that it
cannot read is a problem too. It only reads files, and it uses neither cargo nor the network. The checks accept only
the plain forms that Gossil uses, so that a form they cannot judge is a problem and not a pass:

- .config/nextest.toml has exactly one override, of the profile default, which is the profile that the integration
  step runs. The override holds only filter, test-group and threads-required = "num-test-threads". nextest takes
  each setting from the first override that matches, so an override placed before it would win. The filter is plain
  names, test(NAME) or binary(NAME), joined by | or the word or, and it names each term of ALONE, the tests that
  must run alone.
- The integration step of jnprofile-rust fails when a test(NAME) of the filter matches no test, and nextest
  refuses a binary(NAME) that matches no test binary, so this script does not check the names.
- Each install script that a workflow (*.yml or *.yaml) fetches from raw.githubusercontent.com, in any letter case,
  is fetched over https at a full commit hash. Each time the host appears, the workflow writes out the whole URL, as
  https://raw.githubusercontent.com/OWNER/REPO/HASH/. So a URL that takes its ref from a variable or an expression
  is a problem. So is a .. or a %2e after the hash, in any letter case, since a path such as HASH/../main/ leads
  to a branch.
- Each step is under a job line that is a plain name at an indent of two spaces, below the line jobs:. Each item
  of a list is - KEY: or - VALUE, with one space after the dash, so a step in another form is a problem.
- Each line that names actions/cache, in any letter case, is uses: actions/cache, actions/cache/restore or
  actions/cache/save at the full commit hash, with no quotes and no comment. In each job with a cache step, the step with the id rust
  comes before the cache steps, has no if: and no continue-on-error:, and writes the image of the runner to its
  outputs. The line that writes it comes right after the line that fails the step when the runner gives no ImageOS.
- Each cache step has a line that holds only with:, and exactly one line key:. No line of it has a comment. Each key
  holds the image output of the step rust, and so does each line of a restore-keys block. A save step may reuse
  the primary key of an earlier restore step of its job instead, as key: ${{ steps.ID.outputs.cache-primary-key }}.
- Each line that names the repository rahuldave/gest, in any letter case, is a git fetch of
  https://github.com/rahuldave/gest at "$GEST_COMMIT", so a download of a release of gest or a build at a tag or a
  branch is a problem. A workflow with such a fetch sets GEST_COMMIT once, as GEST_COMMIT: and a full commit hash,
  checks that the fetched HEAD is that commit, and sets GEST_COMMIT nowhere else. Each workflow that sets
  GEST_COMMIT sets the same commit.
- Each cache step whose key names gest holds ${{ env.GEST_COMMIT }} and the toolchain output of the step rust in its
  key, and has no restore-keys, so a run never takes a build of another commit or compiler.
- Each cargo build or cargo install in a workflow has --locked.
- release.yml is there.
"""

import re
import sys
import tomllib
from pathlib import Path

# A plain name in a filter: test(NAME) or binary(NAME). The match must cover the whole term.
TERM = re.compile(r"\b(test|binary)\(\s*([A-Za-z0-9_]+)\s*\)")
# The start of each term of the kinds that the script checks, so that the script finds a term that TERM does not cover.
TERM_START = re.compile(r"\b(test|binary)\(")
# A raw GitHub URL, in any case and over http or https, and the ref in it, the third segment of the path.
RAW = re.compile(r"raw\.githubusercontent\.com", re.IGNORECASE)
# The only form of such a URL that the check accepts: https, an owner, a repository and a full commit hash.
PINNED = re.compile(r"https://raw\.githubusercontent\.com/[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+/[0-9a-f]{40}/", re.IGNORECASE)
# The terms that must run alone. The tests of the binary conformance start programs with short timeouts, and
# a_retry_after_a_held_lock_keeps_the_comment_from_stdin holds a lock for a time that has a margin of about 7 s.
ALONE = {("test", "plan_cli_and_evidence"), ("binary", "conformance"),
         ("test", "a_retry_after_a_held_lock_keeps_the_comment_from_stdin")}
# The keys that the one override may hold.
OVERRIDE_KEYS = {"filter", "test-group", "threads-required"}
# The line of the step with the id rust that writes the image of the runner to its outputs.
IMAGE_OUTPUT = 'echo "image=$ImageOS" >> "$GITHUB_OUTPUT"'
# The line right before it, which fails the step when the runner gives no ImageOS.
IMAGE_GUARD = ('[[ "${ImageOS:-}" =~ ^[a-z]+[0-9]+$ ]] || { echo "::error::The runner gives no ImageOS, so the cache has '
               'no key."; exit 1; }')
# A line that starts an item of a list: a step is "- KEY:" with one space, and a plain value is "- VALUE".
ITEM = re.compile(r"\s*-(\s|$)")
PLAIN_ITEM = re.compile(r"\s*- ([A-Za-z][A-Za-z0-9_-]*:(\s.*)?|[^\s{\[:#&*!|>'\"][^:]*)")
# The output of the image in a key, as a whole expression.
IMAGE = re.compile(r"\$\{\{\s*steps\.rust\.outputs\.image\s*\}\}")
# A save step that reuses the primary key of an earlier restore step, whose id is the group.
PRIMARY_KEY = re.compile(r"key: \$\{\{ steps\.([A-Za-z0-9_-]+)\.outputs\.cache-primary-key \}\}")
# A cache step, written as Gossil writes it: at the full commit hash, with no quotes and no comment.
CACHE = re.compile(r"uses: actions/cache(/restore|/save)?@[0-9a-f]{40}")
RESTORE = re.compile(r"uses: actions/cache(/restore)?@[0-9a-f]{40}")
# The repository of the reference gest, and the one form of a line that may name it: a git fetch at "$GEST_COMMIT".
GEST_REPO = re.compile(r"rahuldave/gest\b", re.IGNORECASE)
GEST_FETCH = re.compile(r"git (-C \S+ )?fetch( -q)? --depth 1 https://github\.com/rahuldave/gest \"\$GEST_COMMIT\"")
# The line that sets the commit, a full hash, and the line that checks the fetched HEAD against it.
GEST_PIN = re.compile(r"GEST_COMMIT: [0-9a-f]{40}")
GEST_VERIFY = re.compile(r'if \[ "\$\(git (-C \S+ )?rev-parse HEAD\)" != "\$GEST_COMMIT" \]; then')
# Each other way to set GEST_COMMIT: a key, an assignment, an export or a write to GITHUB_ENV.
GEST_SET = re.compile(r"GEST_COMMIT\s*[:=]|(export|declare|local|readonly)\s+(-\S+\s+)?GEST_COMMIT\b")
GEST_KEY_PARTS = ("${{ env.GEST_COMMIT }}", "${{ steps.rust.outputs.toolchain }}")
# A cargo command that builds or installs, and the flag that it needs.
# Any line with the word cargo and a later word build or install, so a toolchain such as "+$toolchain" between
# them changes nothing.
CARGO_BUILD = re.compile(r"\bcargo\b.*\b(build|install)\b")


def terms(text):
    """The (kind, name) of each plain term of a filter, and the text of each term that is not plain."""
    plain, other = [], []
    for start in TERM_START.finditer(text):
        match = TERM.match(text, start.start())
        if match:
            plain.append((match[1], match[2]))
        else:
            end = text.find(")", start.start())
            other.append(text[start.start():end + 1 if end >= 0 else len(text)])
    return plain, other


def joined_by_or(text):
    """Whether the filter TEXT is plain terms joined only by | or or, so that it names exactly those tests."""
    rest = TERM.sub("", text)
    return re.fullmatch(r"(\s*(\||\bor\b)\s*)*\s*", rest) is not None


def nextest_problems(root):
    """The problems of .config/nextest.toml: other overrides, other keys and terms that are not plain names."""
    config = tomllib.loads((root / ".config" / "nextest.toml").read_text())
    name = ".config/nextest.toml"
    found = [(profile, override) for profile, table in (config.get("profile") or {}).items()
             for override in table.get("overrides") or []]
    if len(found) != 1 or found[0][0] != "default":
        return [f"{name}: it needs exactly one override, of the profile default, and it has "
                f"{', '.join(profile for profile, _ in found) or 'none'}"]
    override = found[0][1]
    problems = []
    for key in sorted(set(override) - OVERRIDE_KEYS):
        problems.append(f"{name}: the override holds {key}, and it may hold only {', '.join(sorted(OVERRIDE_KEYS))}")
    if override.get("threads-required") != "num-test-threads":
        problems.append(f'{name}: the override needs threads-required = "num-test-threads"')
    text = override.get("filter")
    text = text if isinstance(text, str) else ""
    plain, other = terms(text)
    for term in other:
        problems.append(f"{name}: {term} is not a plain name, so its test cannot be checked")
    if not other and not joined_by_or(text):
        problems.append(f"{name}: {text!r} joins its terms with more than | or or")
    for kind, term in sorted(ALONE - set(plain)):
        problems.append(f"{name}: the override does not name {kind}({term}), which must run alone")
    return problems


# The job of a step whose job line is not a plain name at an indent of two spaces.
JOB_FORM = "(a job line in another form)"


def steps(text):
    """The steps of a workflow in their order, each as (job, lines), with the comment lines left out.

    Each line keeps its indent, and the dash that starts a step becomes a space, so that the keys of a step line up.
    """
    found, job, in_jobs = [], None, False
    for line in text.splitlines():
        if line.lstrip().startswith("#") or not line.strip():
            continue
        if not line.startswith(" "):
            in_jobs, job = line.rstrip() == "jobs:", None
            continue
        top = re.match(r"^  ([A-Za-z0-9_-]+):\s*$", line)
        if in_jobs and indent(line) == 2:
            job = top[1] if top else JOB_FORM
        elif re.match(r"\s*- [A-Za-z][A-Za-z0-9_-]*:", line):
            found.append((job, [line.replace("- ", "  ", 1).rstrip()]))
        elif found:
            found[-1][1].append(line.rstrip())
    return found


def stripped(lines):
    """The LINES of a step without their indent."""
    return [line.strip() for line in lines]


def indent(line):
    return len(line) - len(line.lstrip())


def key_problems(name, lines):
    """The problems of the keys of one cache step: another form, a key or a line of restore-keys with no image."""
    plain = stripped(lines)
    problems = []
    if "with:" not in plain:
        problems.append(f"{name}: a cache step needs a line with: alone, so that its keys are checked")
    if sum(line.startswith("key:") for line in plain) != 1:
        problems.append(f"{name}: a cache step needs exactly one line key:")
    block = None
    for line in lines:
        text = line.strip()
        if block is not None and indent(line) > block:
            if not IMAGE.search(text):
                problems.append(f"{name}: the restore key {text} holds no image of the runner")
            continue
        block = None
        if " #" in text:
            problems.append(f"{name}: the line {text} of a cache step has a comment, so its value cannot be checked")
        if text.startswith("restore-keys:"):
            if text.removeprefix("restore-keys:").strip() != "|":
                problems.append(f"{name}: restore-keys must be a block, restore-keys: |, so that each line is checked")
            block = indent(line)
        elif text.startswith("key:"):
            if not PRIMARY_KEY.fullmatch(text) and not IMAGE.search(text):
                problems.append(f"{name}: the cache key {text} holds no image of the runner")
    return problems


def gest_problems(name, code, order):
    """The problems of the reference gest in one workflow, and the commits that it sets.

    CODE is the lines of the workflow with the comment lines left out, and ORDER its steps.
    """
    problems = []
    fetches = 0
    for line in code:
        text = line.strip()
        if GEST_REPO.search(text):
            if GEST_FETCH.search(text):
                fetches += 1
            else:
                problems.append(f"{name}: {text} names rahuldave/gest in a form that is not a git fetch of "
                                f'https://github.com/rahuldave/gest at "$GEST_COMMIT"')
        if CARGO_BUILD.search(text) and "--locked" not in text.split():
            problems.append(f"{name}: {text} builds with cargo without --locked")
    pins = [line.strip() for line in code if GEST_PIN.fullmatch(line.strip())]
    others = [line.strip() for line in code if GEST_SET.search(line) and not GEST_PIN.fullmatch(line.strip())]
    for text in others:
        problems.append(f"{name}: {text} sets GEST_COMMIT in a form that is not GEST_COMMIT: and a full commit hash")
    if fetches and len(pins) != 1:
        problems.append(f"{name}: a workflow that fetches gest needs exactly one line GEST_COMMIT: and a full commit "
                        f"hash, and it has {len(pins)}")
    if fetches and not any(GEST_VERIFY.search(line) for line in code):
        problems.append(f'{name}: no line checks that the fetched HEAD of gest is "$GEST_COMMIT"')
    for _, lines in order:
        plain = stripped(lines)
        if not any(CACHE.fullmatch(line) for line in plain):
            continue
        key = next((line for line in plain if line.startswith("key:")), "")
        # A save step that reuses the primary key of its restore step has the key that the restore step holds.
        if "gest" not in key.lower() or PRIMARY_KEY.fullmatch(key):
            continue
        for part in GEST_KEY_PARTS:
            if part not in key:
                problems.append(f"{name}: the cache key {key} of gest does not hold {part}")
        if any(line.startswith("restore-keys:") for line in plain):
            problems.append(f"{name}: the cache step of gest has restore-keys, so it can take a build of another "
                            f"commit or compiler")
    return problems, {pin.split()[1] for pin in pins}


def guarded(lines):
    """Whether the stripped LINES of a step write the image right after the line that fails on no ImageOS."""
    return any(lines[i] == IMAGE_GUARD and lines[i + 1] == IMAGE_OUTPUT for i in range(len(lines) - 1))


def workflow_problems(root):
    """The problems of the workflows: unpinned scripts, cache steps in other forms and keys with no image."""
    problems, commits = [], {}
    folder = root / ".github" / "workflows"
    if not (folder / "release.yml").is_file():
        problems.append("release.yml is missing")
    for path in sorted([*folder.glob("*.yml"), *folder.glob("*.yaml")]):
        text = path.read_text()
        code = [line for line in text.splitlines() if not line.lstrip().startswith("#")]
        joined = "\n".join(code)
        for found in RAW.finditer(joined):
            start = max(joined.rfind(c, 0, found.start()) for c in " \t\n\"'=(") + 1
            url = joined[start:].split()[0] if joined[start:].split() else ""
            if not PINNED.match(joined, start) or start + len("https://") != found.start():
                problems.append(f"{path.name}: a script is fetched at {url}, not over https at a full commit hash")
            elif ".." in url or "%2e" in url.lower():
                problems.append(f"{path.name}: a script is fetched at {url}, which leaves the commit with .. or %2e")
        for line in code:
            if ITEM.match(line) and not PLAIN_ITEM.fullmatch(line.rstrip()):
                problems.append(f"{path.name}: {line.strip()} is a list item in a form that is not - KEY: or - VALUE")
            if "actions/cache" in line.lower() and not CACHE.fullmatch(line.strip().removeprefix("- ")):
                problems.append(f"{path.name}: {line.strip()} names actions/cache in a form that is not "
                                f"uses: actions/cache[/restore|/save]@HASH")
        order = steps(text)
        found, pinned = gest_problems(path.name, code, order)
        problems += found
        for commit in pinned:
            commits.setdefault(commit, []).append(path.name)
        for job, lines in order:
            if job in (None, JOB_FORM):
                problems.append(f"{path.name}: the step {stripped(lines)[0]} is not under a job line of a plain name "
                                f"at an indent of two spaces")
        for index, (job, lines) in enumerate(order):
            if not any(CACHE.fullmatch(line) for line in stripped(lines)):
                continue
            problems += key_problems(path.name, lines)
            for line in stripped(lines):
                reused = PRIMARY_KEY.fullmatch(line)
                if not reused:
                    continue
                source = [stripped(lines) for other, lines in order[:index] if other == job
                          and f"id: {reused[1]}" in stripped(lines)]
                if not any(any(RESTORE.fullmatch(line) for line in lines) for lines in source):
                    problems.append(f"{path.name}: the key {line} is not of an earlier restore step with the id "
                                    f"{reused[1]} in the job {job}")
            rust = [stripped(lines) for other, lines in order[:index] if other == job and "id: rust" in stripped(lines)]
            if not any(guarded(lines) and not any(re.match(r"(if|continue-on-error):", line) for line in lines)
                       for lines in rust):
                problems.append(f"{path.name}: no step rust with no if: and no continue-on-error: writes "
                                f"{IMAGE_OUTPUT} before the cache step of the job {job}")
    if len(commits) > 1:
        problems.append("the workflows set GEST_COMMIT to different commits: " + "; ".join(
            f"{commit} in {', '.join(names)}" for commit, names in sorted(commits.items())))
    return problems


def main(argv):
    root = Path(argv[1] if len(argv) > 1 else ".")
    try:
        problems = nextest_problems(root) + workflow_problems(root)
    except (OSError, tomllib.TOMLDecodeError) as error:
        print(f"check-ci-config: {error}", file=sys.stderr)
        return 1
    for problem in problems:
        print(f"check-ci-config: {problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
