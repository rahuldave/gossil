# gossil: every task is a recipe here. `just` lists them.
# Started by jnterfaces. A recipe below overrides a recipe of just install with the same name.
# just install adds the recipes of each tool: just install lint adds a tool, and just uninstall lint takes it out.
import? '.agents/install.just'

# Keep one package directory for the primary checkout and its worktrees.
export SKILL_PACKAGES_DIR := env("SKILL_PACKAGES_DIR", env("HOME") / "Projects")

# One run ID for this just call and each just call inside it, for the run log of jlog. Keep it in this file only
export JLOG_RUN := env("JLOG_RUN", uuid())

# Each word after a recipe's name reaches its commands whole, as "$1", "$2" and so on; "$@" is all of them
set positional-arguments

# A recipe of this file with the name of a recipe of just install, such as lint, takes its place. A step of just
# check, such as lint, ends with the line: jlog step lint
set allow-duplicate-recipes

[private]
default:
    @just --list --unsorted --list-submodules

# Supply pinned native test references, then fetch the Rust dependencies.
setup: _reference-tools rust::setup

[private]
_reference-tools:
    jlog run python3 scripts/setup-reference-tools.py

[private]
_reference-tools-tests:
    jlog run python3 tests/test_reference_tools.py -v

# Test the summary of the capacity records, which records fail a run of just capacity, and the list of the tests that names select.
[private]
_capacity-summary-tests:
    jlog run python3 -m unittest discover -s scripts -p 'test_capacity_*.py' -v

# Check the test isolation of nextest and the CI cache and pins, then test that checker.
[private]
_ci-config-check:
    jlog run python3 scripts/check-ci-config.py
    jlog run python3 -m unittest discover -s scripts -p 'test_ci_config.py' -v

# Keep native setup security controls and the CI config checks in the generic test contract.
test *args: _reference-tools-tests _ci-config-check _capacity-summary-tests
    just --justfile {{quote(justfile())}} rust test "$@"
    jlog step test

# Execute one explicit reference or candidate configuration; failed suites exit nonzero.
conformance CONFIG:
    cargo run --locked --bin gossil-conformance -- "$1"

# Verify runner controls, including deliberate failures, timeouts and isolated child cleanup.
conformance-self-test: integration

# Generate a complete delta1 invocation plan using the selected Tcl file ordering.
delta1-plan SOURCE OUTPUT:
    jlog run uv run --no-project --quiet python scripts/delta1-plan.py "$1" "$2" --tcl "$(pwd)/.jlog/bin/tclsh" --revision b3a1c8efb2731dffbd5cc38c58ac349746de6da6
# Resolve dependencies for the composed library.
blob-lock:
    jlog run cargo generate-lockfile

# Regenerate the finite pinned Fossil blob and digest reference corpus.
blob-reference:
    jlog run python3 tests/fixtures/blob/generate.py

# Check Rust-packed streams with the explicit locally installed Fossil reference.
blob-interop:
    GOSSIL_FOSSIL_REFERENCE="{{justfile_directory()}}/.jlog/bin/fossil" just test --test blob_primitives rust_packed_bytes_decode_with_native_fossil -- --ignored

# Load emitted Gest tickets into a scratch repository of the pinned Fossil reference; exit 5 means not-run.
gest-ticket-interop:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test gest_ticket stock_fossil_reads_emitted_gest_tickets -- --ignored --exact

# Check a new repository, and one with check-ins and an issue, with the pinned Fossil reference: test-integrity, rebuild of a copy, timeline and ticket show, and a stock Fossil repository that verify and open refuse without changing a byte; exit 5 means not-run.
catalog-interop:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test catalog_line stock_fossil_checks_a_new_catalog7_repository -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test issue_ticket stock_fossil_reads_check_ins_and_issues_together -- --ignored --exact

# Check stored private issue tickets, alone, beside check-ins, after gos i init and with `[` in their text and in a comment, with the pinned Fossil reference: test-integrity, ticket show, timeline, the rows of a ticket rebuild, and the backlink rows of a private clone, a rebuild and a ticket configuration import; exit 5 means not-run.
issue-ticket-interop:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test issue_ticket stock_fossil_reads -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test issue_init_cli stock_fossil_reads -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test bracket_text_cli stock_fossil_reads -- --ignored

# Run every command of docs/tutorial.md and docs/vcs.md, the stock Fossil steps of their sharing sections included, prove each verdict of docs/fossil.md, and sweep stock commands over a file that gos v lock locked, check that no clone of the SQLite file holds a private compartment, the compartment agent of gos i init included, check gos i task list --branch on stock check-ins, check that a land of a private branch gives a check-in that stock Fossil reads and that no clone or push holds the branch, and check that no clone or push holds anything because of a wikilink, with the pinned Fossil reference; exit 5 means not-run.
tutorial-fossil:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test tutorial the_tutorial_runs_with_stock_fossil -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_guide the_vcs_guide_runs_with_stock_fossil -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test fossil_guide -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test fossil_lock -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_compartment_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_change_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test compartment_read_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test compartment_write_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test compartment_branches_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test fork_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test land_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test task_branch_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test links_cli -- --ignored

# Run the demo of docs/issues.md, then read its repository with the pinned Fossil reference: test-integrity, timeline, ticket show, a refused rebuilt copy, and a push to a clone after which verify, commit and task create still pass; exit 5 means not-run.
issue-demo:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test issue_demo stock_fossil_reads_the_demo_repository -- --ignored --exact

# Run each case of tests/capacity.rs in gos, the pinned Fossil and git on the same generated trees, in a release build and one at a time, and write one JSON record of each case to a new folder of evidence/capacity; about 32 minutes. Name tests to run some only, such as just capacity full_deltas; each test that the names select must write its record, and the by-hand tests never run. The scratch folder is GOSSIL_CAPACITY_SCRATCH, by default gossil-capacity in XDG_CACHE_HOME or ~/.cache, and must not be a memory disk. Exit 1 means an unexpected failure; an expected failure is fail-expected, and a missing Fossil gives not-run.
capacity *tests:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ -n "${GOSSIL_FOSSIL_REFERENCE:-}" ] && [ -x "$fossil" ]; then
        jlog run "$fossil" version
    elif [ -x "$fossil" ]; then
        jlog run fossil version
    else
        echo "not-run: the pinned Fossil reference is absent at $fossil; each record gives Fossil as not-run" >&2
    fi
    cases=()
    if [ "$#" -eq 0 ]; then
        set -- full_
        cases=(own-source many-files large-file long-history long-history-shared shared-commit publication deltas many-issues large-issue busy-writer file-over-ceiling file-at-ceiling)
    else
        # Each test that the names select must write a record; the summary maps a test to its case.
        # The script exits 1 when the listing fails or nothing matches, before the run folder exists.
        listed="$(python3 scripts/capacity-cases.py "$@")"
        mapfile -t cases <<< "$listed"
    fi
    run="evidence/capacity/$(date -u +%Y-%m-%dT%H%M%SZ)-$(uname -s | tr '[:upper:]' '[:lower:]')-$(git rev-parse --short HEAD)"
    mkdir -p evidence/capacity
    mkdir "$run"
    export GOSSIL_CAPACITY_EVIDENCE="{{justfile_directory()}}/$run"
    export GOSSIL_CAPACITY_SCRATCH="${GOSSIL_CAPACITY_SCRATCH:-${XDG_CACHE_HOME:-$HOME/.cache}/gossil-capacity}"
    status=0
    jlog run cargo test --locked --release --test capacity -- --ignored --skip by_hand_ --test-threads 1 --nocapture "$@" || status=$?
    jlog run python3 scripts/capacity-summary.py "$run" ${cases[@]+"${cases[@]}"} || status=1
    exit "$status"

# Give a check-in of 1,000 files to the pinned Fossil reference: test-integrity and the file list of the check-in. Make the same edits in both and compare gos v status with fossil changes and fossil status, with and without --hash. Commit the same comments from a file and from stdin in gos and in Fossil, and compare the C cards; exit 5 means not-run.
commit-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test commit_capacity stock_fossil_reads_a_thousand_file_checkin -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test commit_capacity stock_fossil_finds_the_same_edits -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test message_file_cli stock_fossil_writes_the_same_comment_card -- --ignored --exact

# Run rm, a missing file, a re-add and an add of an alias of a removed path in gos and in the pinned Fossil reference, compare the file list of each check-in and the states of status, and read the gos repository with stock Fossil; exit 5 means not-run.
remove-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_remove_cli stock_fossil_matches_removals -- --ignored --exact

# Move a working copy forward, backward, to the root and back with gos v update and checkout and with the pinned Fossil reference, compare the chains of commits and the trees byte for byte and mode for mode, and read the gos repository with stock Fossil; exit 5 means not-run.
update-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_update_cli stock_fossil_matches_updates -- --ignored --exact

# Purge a path from a private branch with gos v purge, and check with the pinned Fossil reference that stock Fossil still reads the SQLite file with timeline, artifact and test-integrity, that a stock rebuild of a copy writes the same rows of mlink, blob and shun (PRG-T03), that a stock pull from a copy made before the purge brings no purged byte back (PRG-T10), and that gos v verify refuses a stock fossil purge artifacts of another blob (PRG-T11). Then purge a path of a compartment, and check a stock rebuild, a stock open at the tip of the compartment, both clone forms and a push; exit 5 means not-run.
purge-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test purge_cli -- --ignored
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test purge_compartment_cli -- --ignored

# Run two checkouts of one repository in gos and two fossil open of one repository in the pinned Fossil reference, and check that a new checkout gets the tree of the tip, that a commit behind the tip is refused as a fork in both, and that close refuses an edit in both and keeps the files with --force. Then check that stock Fossil opens a copy of the Gossil file at the version of each checkout with the same tree, and that fossil test-integrity passes; exit 5 means not-run.
checkout-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test multi_checkout stock_fossil_matches_two_checkouts -- --ignored --exact

# Run two bursts of 50 commands dated by the clock in 50 checkouts of one repository locked against stock Fossil, then check that the pinned Fossil reference rebuilds an unlocked copy and orders its check-ins and control artifacts as Gossil does, with the same dates, none of them equal; exit 5 means not-run.
clock-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test multi_checkout stock_fossil_orders_the_dates_of_the_clock_as_gossil_does -- --ignored --exact

# Back up a Gossil repository with shared and private check-ins through gos v backup, and check that the pinned Fossil reference reads the backup with fossil test-integrity and fossil ls, and that fossil backup of the same file gives a copy of the same size that gos v verify accepts; exit 5 means not-run.
backup-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test backup_cli stock_fossil_reads_a_backup -- --ignored --exact

# Record three check-ins on trunk with gos and with the pinned Fossil reference from one root, and check that the manifests are byte for byte the same, that the native rows equal those of the Fossil commits and of a fossil rebuild, that fossil open gives the tree of gos v checkout, that a stock clone holds the check-ins of trunk, and that verify admits the cluster that a stock pull of 120 shared files writes. just branch-oracle checks the check-ins of private branches. Last, let stock Fossil add public artifacts to a Gossil SQLite file, by a push, a pull, a commit in the SQLite file, a tag, a close, an amend, a wiki page, an unversioned file, a merge, a rename, a cherry-pick, a branch and a fork, and check that the reads work, that verify passes or names the true fault and its recovery, that the owner commits again, and that a push sends nothing private. A stock commit on trunk is also checked in two working copies, each of which must see the new tip and update to it; exit 5 means not-run.
shared-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_shared_cli stock_fossil_matches_shared_commits -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test stock_fossil_writes -- --ignored

# Add a Git repository with gos v source add, then check its record rows against a stock rebuild, both stock clone forms, a stock push back and fossil test-integrity in the pinned Fossil reference; exit 5 means not-run.
record-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_source_cli stock_fossil_reads_a_source_entry -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test source_publish_cli stock_fossil_clones_a_published_entry_and_nothing_private -- --ignored --exact

# Add the same tree with fossil add DIR and gos v add --path DIR in the pinned Fossil reference, compare the tracked paths, their row order and the file list of each check-in, and check the gos repository with stock Fossil; exit 5 means not-run.
add-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_add_directory_cli stock_fossil_adds_the_same_tree -- --ignored --exact

# Run one history in gos and in the pinned Fossil reference and compare how each stores every file version; read the gos repository with Fossil (test-integrity and every artifact), and run gos after fossil repack and rebuild --compress-only; exit 5 means not-run.
delta-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test delta_storage_cli stock_fossil -- --ignored

# Print each file of each version of each branch with gos v cat and with fossil cat -R on the same repository, by full hash and by prefix, then in a Fossil checkout of a copy at each version with no version and with prev, and compare the bytes, the exit status and the refusal; exit 5 means not-run.
cat-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_cat_cli stock_fossil_cats_every_version -- --ignored --exact

# Compare the paths of add, rm, revert, cat and status from a subfolder with the pinned Fossil reference; exit 5 means not-run.
path-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test infer_selection_cli stock_fossil_takes_the_same_paths_from_a_subfolder -- --ignored --exact

# Compare branch and tag names, gos v branch, the timeline fields, private branches, shared branches and a working copy that moves between them with the pinned Fossil reference, and check the config rows gossil-branch:NAME beside stock branches, a stock publish, a rebuild and both kinds of clone; exit 5 means not-run.
branch-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_branch_cli stock_fossil_reads_the_same_names -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_branch_cli stock_fossil_matches_private_branches -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_branch_cli stock_fossil_matches_shared_branches -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_branch_cli stock_fossil_matches_tags -- --ignored --exact
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_branch_cli stock_fossil_and_the_branch_rows -- --ignored --exact

# Compare gos v diff with the pinned Fossil reference on the same history and the same working edits; exit 5 means not-run.
diff-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test vcs_diff_cli stock_fossil_diffs_every_pair_and_the_working_files -- --ignored --exact

# Run every read command of gos, then check, list beside a held write lock and repack the repository with the pinned Fossil reference, and run the read commands of gos again; exit 5 means not-run.
read-lock-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    fossil="${GOSSIL_FOSSIL_REFERENCE:-{{justfile_directory()}}/.jlog/bin/fossil}"
    if [ ! -x "$fossil" ]; then
        echo "not-run: the pinned Fossil reference is absent at $fossil; run just setup" >&2
        exit 5
    fi
    GOSSIL_FOSSIL_REFERENCE="$fossil" just test --test read_snapshot_cli stock_fossil_reads_and_repacks_after_the_read_commands -- --ignored --exact

# Compare the JSON of task list and task show with a reference gest for the same two tasks, and the task that task create stores from the same command line and stdin; exit 5 means not-run.
# just test runs the same test with the gest on the path; this recipe picks another gest.
issue-read-oracle:
    #!/usr/bin/env bash
    set -euo pipefail
    gest="${GOSSIL_GEST_REFERENCE:-$(command -v gest || true)}"
    if [ -z "$gest" ] || [ ! -x "$gest" ]; then
        echo "not-run: no gest executable; set GOSSIL_GEST_REFERENCE or put gest on PATH" >&2
        exit 5
    fi
    status=0
    out=$(GOSSIL_GEST_REFERENCE="$gest" cargo test --lib --locked -- --exact product::issue_read::tests::gest_reference_json_matches) || status=$?
    printf '%s\n' "$out"
    [ "$status" -eq 0 ]
    # A filter that names no test passes with 0 tests, so require the one pass.
    grep -q '^test result: ok\. 1 passed' <<< "$out"
    # The same task create command line and stdin give the same task in gest and gos.
    status=0
    out=$(GOSSIL_GEST_REFERENCE="$gest" cargo test --locked --test issue_task_cli -- --exact gest_reference_stores_the_same_task_from_stdin < /dev/null) || status=$?
    printf '%s\n' "$out"
    [ "$status" -eq 0 ]
    grep -q '^test result: ok\. 1 passed' <<< "$out"

# Run each recipe that checks Gossil with the pinned Fossil reference or a reference gest, except tutorial-fossil, which the release workflow runs, after a failure too, and print the status and the time of each. Exit 1 if one failed, else 5 if one gave not-run; about 14 minutes.
oracles:
    #!/usr/bin/env bash
    set -uo pipefail
    failed=0
    skipped=0
    report=()
    for recipe in blob-interop gest-ticket-interop catalog-interop issue-ticket-interop issue-demo issue-read-oracle commit-oracle remove-oracle update-oracle purge-oracle checkout-oracle clock-oracle backup-oracle shared-oracle record-oracle add-oracle delta-oracle cat-oracle path-oracle branch-oracle diff-oracle read-lock-oracle; do
        start=$(date +%s)
        status=0
        just --justfile {{ quote(justfile()) }} "$recipe" || status=$?
        case "$status" in
            0) verdict=pass ;;
            5) verdict=not-run; skipped=1 ;;
            *) verdict="fail ($status)"; failed=1 ;;
        esac
        report+=("$recipe: $verdict in $(( $(date +%s) - start )) s")
    done
    printf '%s\n' "${report[@]}"
    if [ "$failed" -ne 0 ]; then exit 1; fi
    if [ "$skipped" -ne 0 ]; then exit 5; fi

# Respell the Gest ticket creation fixtures from their hand-written cards.
gest-ticket-reference:
    jlog run python3 tests/fixtures/gest-ticket/generate.py

# Inspect Rust dependers of the new byte primitive contracts.
blob-impact:
    jlog run ast-grep run --lang rust --pattern 'pack($$$)' --json=compact src tests
    jlog run ast-grep run --lang rust --pattern 'pack_two($$$)' --json=compact src tests
    jlog run ast-grep run --lang rust --pattern 'unpack($$$)' --json=compact src tests
    jlog run ast-grep run --lang rust --pattern 'sha1($$$)' --json=compact src tests || test "$?" -eq 1
    jlog run ast-grep run --lang rust --pattern 'sha3($$$)' --json=compact src tests || test "$?" -eq 1
    # Rust macro token trees also need literal searches for calls inside assertions.
    jlog run rg -n 'pack\(|pack_two\(|unpack\(|sha1\(|sha3\(' src tests/blob_primitives.rs

# Run stable Rust examples and compile-fail ownership contracts without coverage instrumentation.
doctests:
    jlog run cargo test --locked --doc

# Exercise real delta, packed bytes and hashes through private local transactions.
core-composition:
    just test --lib storage::composition_tests

# Verify the complete reviewed source tree and provenance before every required type check.
libsql-vendor-check:
    jlog run python3 scripts/verify-libsql-vendor.py

# Exercise vendor tampering, index consistency and maintenance regeneration controls.
libsql-vendor-test:
    jlog run python3 -m unittest discover -s tests -p 'test_libsql_vendor.py' -v

# Verify the immutable wrapper source and unchanged sys/provider composition.
libsql-wrapper-check:
    jlog run python3 scripts/verify-libsql-wrapper.py

# Reject wrapper revision, feature, sys checksum and provider-manifest drift.
libsql-wrapper-test:
    jlog run python3 -m unittest discover -s tests -p 'test_libsql_wrapper.py' -v

# Record the actual resolved provider graph for composition audits.
libsql-wrapper-metadata:
    mkdir -p target
    jlog run cargo metadata --locked --all-features --format-version 1 > target/libsql-wrapper-metadata.json

# Retain the Rust profile type check after the mandatory vendor identity checks, the rustdoc check with warnings denied
# and the doc examples. `just check` runs the doc examples here, not in `test`, because the oracles call `just test` many times.
typecheck *args: libsql-vendor-check libsql-vendor-test libsql-wrapper-check libsql-wrapper-test rustdoc-check doctests
    just --justfile {{quote(justfile())}} rust typecheck "$@"
    jlog step typecheck

# Run clippy on every target and fail on each warning; forbid the Git write paths of clippy.toml (GIT-03). Extra arguments go to cargo: just lint -p gossil
lint *args:
    jlog run cargo clippy --workspace --all-targets --all-features --locked "$@" -- -D warnings -F clippy::disallowed_methods -F clippy::disallowed_types
    jlog step lint

# Count the packages that the six gix crates of the Git reader add, from cargo tree on this host.
git-reader-packages:
    jlog run uv run --no-project --quiet python scripts/git-reader-packages.py

# Required CI verifies vendor bytes as well as the existing commit evidence gate.
ci: libsql-vendor-check libsql-vendor-test libsql-wrapper-check libsql-wrapper-test ci-gate

# Run the current product CLI without coverage instrumentation.
gossil *args:
    jlog run cargo run --locked --bin gossil -- "$@"

# Compile the complete adapted C provider without optional integer-header defines.
libsql-provider-compile:
    jlog run python3 -m unittest discover -s tests -p 'test_libsql_provider_compile.py' -v

# Run the finite date semantic controls through the actual bundled Rust provider.
libsql-provider-dates:
    jlog run cargo test --locked --lib storage::date_tests

# Build the rustdoc of the library and binaries, private items too, and fail on each warning, such as a broken intra-doc link.
# The step typecheck depends on it, so just check runs it without a project copy of the docs-check of the docs role.
rustdoc-check:
    RUSTDOCFLAGS="-D warnings" jlog run cargo doc --locked --all-features --no-deps --document-private-items
