# Capacity against Fossil and Git

The capacity suite runs the same work in `gos`, in the pinned stock Fossil and in Git. It records the
time and the peak memory of each step, and the size of each repository. The work is a large
tree, a large file, a long history and many tasks. On the large tree it also measures an update and a
revert, and on the large file an update.

Three cases measure commits on trunk, which are public check-ins. They are a commit of a large tree,
the publication of a large working file from a private branch, and a long history. Each case checks the pass conditions of package
9 of the limits plan. A condition that today's Gossil cannot meet stays in the record as an expected failure,
with the name of the feature that it lacks.

The cases many-branches and branch-large-tree measure branches and tags. The first makes 1,000 branches
and 1,000 tags on one history, and the second makes a branch of a large tree.

## Run the suite

Run every case in a release build:

```sh
just capacity
```

The run takes about 32 minutes. It needs about 3 GB of free memory and about 1 GB of free disk in the
scratch folder. The publication case makes a repository of about 200 MB in each tool, one tool at a
time. The file of 100 MB and the copy of that file for the tool stay on the disk beside it. To run
only some cases, name their tests:

```sh
just capacity full_deltas full_busy_writer
```

A name selects each test whose name holds it, as in `cargo test`. The script
`scripts/capacity-cases.py` lists the selected tests before the run makes its folder of records. When no
test matches, or when the tests do not build, the recipe exits with 1 and makes no folder.

The recipe works on Linux and on macOS. It uses these variables:

| Variable | Meaning | Default |
|---|---|---|
| `GOSSIL_CAPACITY_SCRATCH` | The folder where the cases build their trees and repositories | `gossil-capacity` in `XDG_CACHE_HOME`, else `~/.cache/gossil-capacity` |
| `GOSSIL_CAPACITY_EVIDENCE` | The folder of the records; the recipe always sets it to a new folder, and a direct `cargo test` reads it | A new folder `evidence/capacity/DATE-OS-COMMIT` |
| `GOSSIL_FOSSIL_REFERENCE` | The Fossil binary | `.jlog/bin/fossil` |

Do not put the scratch folder on a memory disk, such as `/tmp` on many Linux systems. The full cases
refuse one, because the sizes and times on it differ from those on a disk. A direct `cargo test` of a
full case uses the same default as the recipe. The small tier uses the temporary folder. If the pinned
Fossil is absent, the recipe says so, and each record gives Fossil as `not-run`.

The suite calls the Fossil binary itself, and not through `jlog run`, so that each measurement covers
Fossil alone. The recipe runs `jlog run fossil version` once, to record the binary in the run log.

## The cases

Each case is one test in `tests/capacity.rs`:

| Case | Work | Pass condition |
|---|---|---|
| own-source | The tree of Gossil at `0d6e897`, then 5 commits of one changed line each | The median of those commits takes at most 2 times the median of Fossil. `status` lists each file as recorded, and `verify` counts 6 check-ins |
| many-files | 20,000 files of 1 KB, then 5 commits of one changed line each. Then a commit with no change after a touch of each file, an update to the version before and back, a diff from the version before, and a revert of 1,000 edited files | As in own-source. Each of the commit with no change, the update and the revert takes at most 2 times as long as in Fossil, and the diff at most 5 times. The update writes only the changed file, the update back restores the tip, the diff shows only the changed file, and the revert restores each edited file |
| large-file | A random file of 100,000,000 bytes and a text file of 10,000,000 bytes on trunk, a `gos v cat` of the random file, a `gos v diff` of each file after a line is added to its end, then an update to the shared root and back | The peak memory of each `gos` step is under 4 times the largest file, and so is the peak of each update. `gos v cat` prints the bytes of the file. `gos v diff` prints the binary text for the random file and the added line for the text file. The update back restores each file |
| long-history | 5,000 check-ins on a private branch of a tree of 100 files | The median of the last 10 commits takes at most 2 times the median of the first 10, the repository is at most 1.5 times the size of Fossil's, the page of the shared root takes at most 64 MB more memory than the first page, and so does `verify`. In the full tier, `verify` takes at most 64 MB more than the larger peak of `fossil test-integrity` and `git fsck` |
| long-history-shared | 4,000 check-ins on trunk of a tree of 100 files of 2,000 bytes, each a public check-in. Fossil and Git make the same edits, one commit each | Each condition of long-history. Also each commit prints one shared check-in, and a stock `fossil clone` of the `gos` repository passes `fossil test-integrity`, with the 4,000 check-ins and the root and no `private` row |
| shared-commit | 20,000 files of 1 KB: a commit on trunk of every file, then 5 commits on trunk of one changed line each. Fossil and Git track the same 20,000 files and commit the same change | The median `gos` commit takes at most 3 times the median Fossil commit. Each commit prints one shared check-in, `status` lists each file as recorded, and `verify` counts 6 check-ins |
| publication | A random working file of 100,000,000 bytes committed on a private branch, then with one more line, so the first version is stored as a delta. Then the working copy moves to `trunk`, and the first version is written back, added and published by a commit on `trunk` | The peak memory of the commit on `trunk` is under 4 times the file. The published version is public and stored in full, and `verify` and `fossil test-integrity --parse` pass |
| deltas | A file of 200,000 bytes, then one added line | `gos` stores the old version as a delta under 100 bytes, and Fossil reads every version |
| many-issues | 10,000 tasks of 2 KB | `task list` and `verify` count every task, and Fossil checks the repository |
| large-issue | One task of 1 MiB | `task create` without `-d` reads the description from stdin, as Gest does, and `task show` gives it back whole |
| busy-writer | Another connection holds the write lock for 20 s during `commit`, and until `task list` ends | `commit` waits, then succeeds and records a check-in, and `task list` succeeds while the lock is still held |
| file-over-ceiling | A file one byte over 2,147,418,109 bytes | `add` refuses the file, and changes no byte of the repository, its write-ahead log or its journal |
| file-at-ceiling | A file of exactly 2,147,418,109 bytes | `gos` stores the file, and Fossil checks the repository |
| many-branches | 1,000 rounds on a tree of 100 files of 2,000 bytes. Each round makes a commit of one changed file on `trunk`, a `branch new` from its tip, private in an odd round and shared in an even one, and a shared tag on that tip. Then `branch list -a`, `tag list`, an update to a shared branch from the middle, five commits on it, an update to `prev`, a plain update and `verify`. A second `gos` repository holds one line of 2,000 check-ins, then five commits | `branch list -a`, `tag list`, the update to the branch and the plain update each take at most 2 times as long as in Fossil. The median commit on the branch takes at most 1.2 times the median commit on the one line, and `verify` at most 2 times the `verify` of the one line. Both lists name every branch and tag, the plain update returns to the leaf of the branch, and each `verify` counts every check-in |
| branch-large-tree | 20,000 shared files of 1 KB in one shared commit, then `branch new` from it, an update to the branch, a commit of one changed line on it, and an update to `trunk` and back | `branch new` and the two updates each take at most 2 times as long as in Fossil. `branch new` adds one artifact, the manifest, public and stored in full, and each update writes the file of its branch |

Git has no part in the two branch cases, so their records give Git as `not-applicable`.

Each case also checks that every `gos` command succeeds, and that every Fossil and Git command gives its
expected status. Seven cases give the `gos` repository to Fossil with `fossil test-integrity --parse`,
which must report no error. They are own-source, shared-commit, publication, deltas, many-issues,
large-issue and file-at-ceiling.

In publication, Fossil makes the first two commits on its private branch, then commits the first
version on trunk. That commit makes the stored version public, as `content_make_public` does, and
leaves it a delta of the private second version. So Fossil's own `fossil test-integrity` refuses its
repository, with status 1, and the case expects that status. Gossil stores the published version in
full.

A by-hand test, `by_hand_random_file_of_999_mb`, stores a random file of 999,000,000 bytes. It needs
several gigabytes of memory, so `just capacity` never runs it, even when a name such as `file` matches
it. Run it with
`cargo test --release --test capacity -- --ignored by_hand`.

## Read a record

Each case writes one JSON file, with the schema `gossil.capacity.v1`. The record holds these parts:

- **`machine`** gives the operating system, the CPU, the count of CPUs, the memory, the file system of
  the scratch folder and the load before and after the case.
- **`gossil`** gives the commit, the build profile and whether the product source differs from the
  commit.
- **`tools`** gives, for `gos`, `fossil` and `git`, the version, the status and each step. A step holds
  its command, its exit status, its wall time and its peak resident memory. A series of steps, such as
  5,000 commits, holds the time of each run. The sizes of each repository on disk follow.
- **`conditions`** gives each pass condition, its status and the values that decided it.
- **`result`** gives the result of the whole case.

The command of a step is a list of words. In the words, the record writes the scratch folder as
`$SCRATCH` and the source folder as `$GOSSIL`. A word of more than 200 bytes keeps its first 60
characters and its size. A command of more than 40 words keeps its first 30 words, and a last word
gives the count of the others.

A tool has one of these statuses:

- **`pass`** means that every step met its expected exit status.
- **`fail`** means that a step did not.
- **`blocked`** means that a first step failed, so the case ran no more steps of that tool.
- **`not-run`** means that the tool is absent, or that the tier does not run it.
- **`not-applicable`** means that the case has no work for the tool, such as tasks for Git.

A condition has one of these statuses:

- **`pass`** and **`fail`** mean that the condition was checked, and that it held or did not hold.
- **`fail-expected`** means that the condition failed, and a line of `EXPECTED_FAILURES` names the
  feature that it needs.
- **`unexpected-pass`** means that a condition listed as an expected failure now passes. The test then
  fails, so that someone removes the line.
- **`not-run`** means that the condition was not checked, for example because Fossil is absent.
- **`not-in-tier`** means that the small tier does not check the condition.

The result of a case is the first of these that applies:

1. **`fail`** when a condition or a `gos` command failed, an expected failure passed, or the case
   stopped before its end.
2. **`incomplete`** when a condition did not run, for example because Fossil is absent or blocked.
   It ranks above `fail-expected`, because a condition that did not run may hide a failure.
3. **`fail-expected`** when an expected failure failed.
4. **`pass`** otherwise.

At the end, `scripts/capacity-summary.py` prints one table of the run. The recipe exits with a status other than 0 in each of
these cases:

- A case failed.
- A record cannot be read.
- A case has no record. A run of named tests needs the record of each test that the names select.
- The run wrote no record.

An expected failure and an incomplete case do not change the exit status.

## Change an expected failure

`EXPECTED_FAILURES` at the top of `tests/capacity.rs` lists each condition that today's Gossil cannot
meet, as `CASE/CONDITION` and the missing feature. When the feature is added, the condition passes, and
the test fails with `unexpected-pass`. Then remove its line. Do not add a line to hide a new failure.

Today the list holds seven lines. Three are for the case many-files:

- **A commit with no change after a touch of 20,000 files.** It takes 2.9 to 3.3
  times as long as in Fossil, 1.04 s against 0.32 s to 0.36 s. Up to 0.31.0 it
  took 3.9 times as long. The first pass now walks to each directory once. The
  final recheck still walks from the root for each file, so that it finds a
  replaced directory. About a quarter of the time goes to the parse of the parent
  manifest. About an eighth goes to the check of each tracked row against it, and
  about 0.2 s to the walk of the final recheck.
- **An update to the version before, across 20,000 files.** It takes 2.2 to 2.3
  times as long as in Fossil, because it parses the manifests of the current and
  the target version in full.
- **A revert of 1,000 edited files.** It takes 5 to 10 times as long as in
  Fossil, because it syncs each file that it writes to disk, as an update does.
  Fossil syncs nothing.

The fourth is for the case long-history-shared:

- **The repository after 4,000 check-ins on trunk.** Before a working copy held one branch, the case
  made 2,000 shared and 2,000 private check-ins. Its repository was 2.2 times the size of the Fossil
  repository with the same 2,000 edits, over the limit of 1.5. In 0.55.0 it was 4.3 times.
  In 0.57.0 a commit on trunk wrote one check-in, as Fossil does, and a row of `g_public_receipt`.
  Catalog 12 drops that table. A run
  of this case alone on 2026-12-09 used a release build of the change on top of `10f1ccb`. After the
  same 4,000 commits, the SQLite file of `gos` was 7.75 MB and that of Fossil 5.42 MB, 1.43 times.
  So the condition `repository-within-1.5x-fossil` is no longer an expected failure. Its record is in
  `evidence/capacity/2026-12-09T020539Z-linux-10f1ccb/`.

Two are for the case many-branches, with 1,000 branches and 1,000 tags:

- **`tag list`.** In 0.55.0 it took about 14 times as long as in Fossil, 0.042 s against 0.003 s.
  It now reads no tip of a branch, and takes about 0.011 s. The rest of that time is the open of the
  repository and the checks of a read.
- **An update to a branch by its name.** It took about 12 times as long as in Fossil, 0.57 s against
  0.048 s. In 0.56.1 it takes 0.7 s to 2.4 s on a loaded machine. The sync of each file that it
  writes, as in a revert, takes 0.4 s to 1.2 s of that time. Each of the two checks of the public
  rule takes about 0.05 s.

One is for the case branch-large-tree, with 20,000 files:

- **The update from the branch to `trunk` and back.** It takes 4.6 times as long as in Fossil, 3.2 s
  against 0.70 s, for the same reason as the update of the case many-files.

Every other condition must pass. The test of the statuses gives its case a list of
its own, so it does not depend on a line of `EXPECTED_FAILURES`.

## The small tier in `just check`

The small tier runs the same code at a smaller size, as eleven ordinary tests whose names start with
`small_`. They run in `just check`, in the debug build with coverage, and write their records under
`target/capacity/small/`:

| Case | Small work |
|---|---|
| many-files | 2,000 files of 1 KB, and a revert of 100 edited files |
| large-file | A random file of 10,000,000 bytes on trunk, a `gos v cat` of it, a `gos v diff` of it after an edit, and an update to the shared root and back |
| long-history | 200 check-ins on a private branch |
| long-history-shared | 200 check-ins on trunk, and the stock clone |
| shared-commit | 2,000 files on trunk |
| publication | A random working file of 10,000,000 bytes |
| deltas | A file of 200,000 bytes, then one added line |
| many-issues | 1,000 tasks |
| busy-writer | A lock held for 3 s during `commit`, and until `task list` ends |
| many-branches | 25 rounds, and one line of 50 check-ins |
| branch-large-tree | 2,000 files of 1 KB |

The small tier runs only `gos`, with two exceptions. Fossil reads the `gos` repositories of the cases
deltas, many-issues and publication, and it clones the one of long-history-shared. To keep the tier
short, the tier writes most check-ins and tasks through the library and not the CLI. It runs the last
one of each series through the CLI.

The small tier sets no upper limit of time that a loaded machine can reach, because load makes every
time longer. The lock during `task list` ends after 60 s at most, and that cap is there only to stop a
hang. A commit behind the lock must start while the lock is held and end after it goes. The test takes
both times from the commit and from the thread that holds the lock. So load fails the condition only
when it stalls the test for longer than the lock.

The memory condition of large-file in the small tier subtracts the peak of `gos v open` from the peak of
each step. That peak is about 11 MB in the debug build. The full tier compares the whole peak.

On Linux the peak of a command is about the memory of the test process that starts it, or more. The
test reads that memory a moment before the command starts, so a peak can be a little below it. That
memory grows when other tests run in the same process. A peak within 1 MiB of it may belong to the test
process. If the peak of `open` may belong to it, the condition is `not-run`, because the subtraction
would hide memory of the step. A step whose peak may belong to the test process can pass the condition,
but not fail it.

Plain `cargo test` runs the tests in one process, so there the condition is often `not-run`. Other
tests can also raise the peak of that process before a step starts. So trust the condition only when
each test runs in a process of its own. With `JNPROFILE_RUST_NEXTEST=1`, `just check` runs each test so.

In the debug build, the commit of the file of 10,000,000 bytes takes about 33 MB more than `open`, 3.3
times the file. In the release build of the full tier, the commit took 3.1 times the largest file. So
`gos` itself, and not the test, brings the commit close to the limit of 4.

In the debug build, the peak memory of the update is about 4.3 times the file. In the release build of
the full tier, it is 3.1 times the file. So the small tier records the memory condition of the update as `not-in-tier`,
and only the full tier judges it.

In the debug build, the commit on `trunk` of publication took about 5.4 times its file of 10,000,000
bytes more memory than `open`. In the release build of the full tier, it took 3.1 times the file of
100,000,000 bytes. Both results are of the shared commit that the case made before a working copy held one branch. So
the small tier records that memory condition as `not-in-tier` too.

`tests/publication_memory.rs` checks the same commit in `just check` another way. It counts the bytes
that Rust allocates during the commit on `trunk`, and requires a peak under 4.8 times the file. The peak
was 4.5 times the file, and 5.1 times without the step that frees the file before the publication. The
count leaves out the memory of SQLite.

A memory condition of long-history compares the peak of a step with the peak of another step, the
baseline, and lets the peak exceed the baseline by a limit. The peak of the baseline may belong to the
test process when it is no more than 1 MiB above the memory of that process. The true peak of the baseline can then be
anything from 0 to the measured value. So the condition holds only when the peak is within the limit
above 0. It fails only when the peak is over the limit above the measured baseline. Between the two, the
condition is `not-run`.

In the small tier, the two memory conditions of long-history do not tell the walk of `verify` before
version 0.28.2 from the walk after it. At 200 check-ins in the debug build, the first page of the
timeline took 13 MB. `verify` took 17 MB with the old walk and 14 MB with the new one. Both are far
under the limit, 64 MB more than the first page. In the small tier these conditions only catch a large
growth of memory. Only the full tier tests the walk.

## Results of version 0.22.1 on 2 December 2026

One run on Linux took 16 minutes, on a machine with 16 CPUs, 29 GB of memory and a btrfs scratch
folder. Other jobs ran on the machine, with load averages from 4 to 19. The run used a release build of
the product source at `91b03af`, Fossil 2.29 at `7e8ecf0ce4` and Git 2.56.0. The records are in
`evidence/capacity/2026-12-02T234755Z-linux-91b03af/`. No case failed unexpectedly, and three conditions
were expected failures. All three pass from version 0.26.0 on, as the end of this section says.

| Case | Measure | gos | Fossil | Git |
|---|---|---|---|---|
| own-source | Median of the 5 commits after one changed line | 0.22 s | 0.68 s | 0.01 s |
| own-source | Repository | 20.8 MB | 19.3 MB | 24.8 MB |
| many-files | Median of the 5 commits after one changed line | 1.38 s | 0.79 s | 0.01 s |
| many-files | Repository | 17.8 MB | 10.6 MB | 5.8 MB |
| large-file | Peak memory of the commit | 311 MB | 340 MB | 106 MB for `git add` |
| long-history | Median of the first 10 one-file commits, then of the last 10 | 0.081 s, then 0.027 s | 0.068 s, then 0.071 s | 0.004 s, then 0.004 s |
| long-history | Repository after 5,000 check-ins | 29.6 MB | 6.8 MB | 17.5 MB, and 3.7 MB after `git gc` |
| many-issues | `task create`, median of the first 10, then of the last 10 | 0.016 s, then 0.017 s | blocked | not applicable |
| many-issues | `task list --json` of 10,000 tasks | 0.32 s | blocked | not applicable |
| many-issues | `verify` of 10,000 tasks | 8.6 s | not applicable | not applicable |
| busy-writer | `commit` behind a lock of 20 s | waits, then succeeds in 20.1 s | refuses at once, status 1 | refuses at once, status 128 |

The expected failures of that run were these:

- **deltas.** `gos` stored the old version whole, in 16,473 bytes, and Fossil stored it as a delta
  of 29 bytes. The missing feature was delta storage at commit, package 5b of the limits plan.
- **long-history.** The `gos` repository was 4.4 times the size of Fossil's, over the limit of 1.5, for
  the same reason.
- **large-issue.** `gos i task create -d -` stored the description "-", and did not read stdin. The
  case then wrote the task through the library, and `task show`, `task list`, `verify` and Fossil read
  it. The missing feature was a description read from stdin. An argument cannot carry it, because Linux
  refuses one argument of more than 131,071 bytes.

Fossil is blocked in both issue cases, so the record compares no ticket time. In many-issues,
`fossil ticket add` stops with a segmentation fault in Fossil 2.29 at `7e8ecf0ce4`. In `ticket_cmd` of
`tkt.c`, the loop over the fields reads `aField[i]` where it should read `aField[iF]`. In large-issue,
Linux refuses the comment of 1 MiB as one argument, before Fossil starts.

`gos v verify` needs the most memory of the steps in the long cases. It took 328 MB and 7.1 s for 5,000 check-ins,
and 1.6 s for 20,000 files. `gos v timeline -n 0` took 230 MB and 2.4 s for 5,000 check-ins. In the tree
of 20,000 files, a commit of one changed line takes 1.7 times as long as in Fossil, close to the limit of 2.

Since version 0.28.2, `verify` compares each check-in as it reads it, and keeps only the newest one. The
folder `evidence/capacity/2026-12-04T015104Z-linux-36c9630/` holds the records of a run of the two long
cases on the tree of commit `ff51091`, before the release. The run came before the commit of that tree,
so its records name the parent commit `36c9630` and the version `gossil 0.28.1`. In that run, `verify` of
5,000 check-ins took 50 MB and 5.2 s, where `fossil test-integrity` and `git fsck` took at most 19 MB.
`verify` of 10,001 tasks took 31 MB and 6.6 s. Both cases passed every condition, and Fossil was still
blocked in many-issues.

The peak of each command is at least about the memory of the test process that starts it. The reason
is that `wait4` counts the pages that the new process shares with the test process before it starts the
command. A record gives that memory as `spawner_rss_bytes`, beside the peak. The test reads it a moment
before the command starts, so a peak can be a little below it.

That memory depends on the run. When `verify` started, it was 22 MB in long-history and 44 MB in
many-issues in the run at `91b03af`. In the run of 4 December, it was 6 MB and 32 MB. So in that run,
the 31 MB of `verify` of 10,001 tasks is the memory of the test process, which read 32 MB a moment
before. `verify` itself took no more.

At `91b03af`, `task list` still took the write lock. So the busy-writer record of this run holds the old
condition `task-list-waits-and-succeeds`. In that record, `task list` waited 20.1 s, then succeeded. Since `3eea605`, read
commands take no write lock, and the case checks `task-list-reads-without-waiting` instead.

On 4 December 2026, a later run of the full busy-writer case alone passed that condition. It ran in a
release build of the source on top of `3246d66`. `task list` answered in 0.006 s while the lock was held,
and `commit` waited, then succeeded in 20.1 s. Its record is in `evidence/capacity/2026-12-04T141454Z-linux-3246d66/`.

At `91b03af`, `gos` wrote no delta at commit. So the deltas and long-history records of this run give
`old-version-is-a-small-delta` and `repository-within-1.5x-fossil` as expected failures. Since version
0.24.0, `commit` stores the old version of each changed file as a delta, as `fossil commit` does. Both
are now ordinary conditions that must pass. The small tier checks the first, and the full tier checks
both.

At `91b03af`, `task create` read no stdin. So the large-issue record of this run gives
`cli-creates-the-task` as an expected failure, and the case wrote the task through the library. Since
version 0.26.0, `task create` without `-d` reads the description from stdin, as Gest 0.6.0 does. The
case now gives the description on stdin with no `-d`, and the condition must pass.

On 4 December 2026, a full run of `just capacity` on commit `63f6b08` exited with 0. Its records are
in `evidence/capacity/2026-12-04T184822Z-linux-63f6b08/`. Every case passed except many-issues and
large-issue. Those two cases are incomplete because Fossil is still blocked in them. In that run,
`verify` of 5,000 check-ins took 50 MB and 10.7 s, and `verify` of 10,001 tasks took 6.7 s. The
peak of the second `verify`, 43 MB, is the memory of the test process, which read 44 MB a moment before.

## Results of version 0.32.0 on 5 December 2026

One full run of `just capacity` on Linux took about 18 minutes, on the machine of the run of 0.22.1.
The load average over one minute went from 1.2 to 7.1. The run used a release build of the source of version 0.32.0, on top of
`1d79efd`. The records are in `evidence/capacity/2026-12-05T094500Z-linux-1d79efd/`.

The run exited with 0, and no case failed unexpectedly. The result of many-files is `fail-expected`, with the three
lines of `EXPECTED_FAILURES`. The results of many-issues and large-issue are `incomplete`, because
Fossil is still blocked in them. Every other case passed.

The table gives the steps of the four measures that version 0.32.0 adds. A Git step is the nearest Git command. An update is
`git checkout`, and a revert is `git checkout -- .`:

| Case | Step | gos | Fossil | Git |
|---|---|---|---|---|
| many-files | Commit with no change after a touch of 20,000 files | 0.85 s | 0.35 s | 0.28 s |
| many-files | Update to the version before, then back to the tip | 0.75 s, then 0.79 s | 0.34 s, then 0.34 s | 0.013 s, then 0.015 s |
| many-files | Revert of 1,000 edited files | 9.96 s | 1.08 s | 0.077 s |
| large-file | Update to the shared root, then back to the tip | 1.55 s, then 0.48 s | 0.19 s, then 0.22 s | 0.004 s, then 0.22 s |
| large-file | Peak memory of the update to the root, then of the update back | 311 MB, then 211 MB | 208 MB, then 208 MB | 9 MB, then 111 MB |

In that run, the final recheck of the commit with no change kept the directory of each file. When the
next file was in the same directory, the recheck used that directory again and did not walk. So it did not find a
directory that another directory replaced between the two rechecks. A fix before the release made the
recheck walk again for each file.

After the fix, two runs of many-files alone gave 1.04 s for that commit, against 0.32 s and 0.36 s
for Fossil. Their records are in `evidence/capacity/2026-12-05T101652Z-linux-a777d69/` and
`evidence/capacity/2026-12-05T101743Z-linux-a777d69/`.

The walk for each file also slowed the other steps that recheck files. The median of the five
commits after one changed line went from 0.96 s to 1.14 s. Fossil took 0.79 s to 0.85 s, so the
commits stay under the limit of 2. The add went from 0.62 s to 0.79 s. The updates kept their times.

The update to the root takes 3.1 times the largest file, under the limit of 4. The revert took 9.2
times as long as in Fossil in the full run. In the two runs of many-files alone, it took 5.5 and 7.4
times as long. Each file that it writes waits for its own sync to the disk, so the time depends on
the disk.

## Results of version 0.36.0 on 5 December 2026

One full run of `just capacity` on Linux took about 24 minutes, on the machine of the run of 0.22.1.
The load average over one minute was 1.56 before the first case, at most 3.16 between two cases, and 1.67 at
the end. The run used a release build of the source of version 0.36.0, before its commit, on top of
`8b7a08e`. The records are in `evidence/capacity/2026-12-05T222034Z-linux-8b7a08e/`.

The run exited with 0, and no case failed unexpectedly. The result of many-files is `fail-expected`,
with its three lines of `EXPECTED_FAILURES`. The result of long-history-shared is `fail-expected`,
with its one line. The results of many-issues and large-issue are `incomplete`, because Fossil is
still blocked in them. Every other case passed.

The table gives the steps of the three cases that version 0.36.0 adds. In shared-commit, the median
gos commit after one changed line is 1.73 times the median Fossil commit, under the limit of 3. The
first commit of Fossil and Git holds every file, and gos needs two commits for the two scopes:

| Case | Step | gos | Fossil | Git |
|---|---|---|---|---|
| shared-commit | First commit of the 21,000 files; gos makes one shared commit, then one private commit | 3.26 s, then 0.65 s | 19.2 s | 0.06 s |
| shared-commit | Median of five commits after one changed line | 1.58 s, 74 MB | 0.91 s, 26 MB | 0.014 s |
| shared-commit | Size of the repository | 20.8 MB | 11.4 MB | 6.1 MB |
| publication | Commit that publishes version 1 of the file of 100 MB | 5.46 s, 311 MB | 1.20 s, 240 MB | 0.17 s, 105 MB |
| publication | Size of the repository | 201 MB | 200 MB | 211 MB |
| long-history-shared | Median of the first ten, then of the last ten shared commits | 0.032 s, then 0.035 s | 0.125 s, then 0.070 s | 0.004 s, then 0.003 s |
| long-history-shared | `verify` of 4,000 check-ins | 4.86 s, 28 MB | none | none |
| long-history-shared | Size of the repository | 12.2 MB | 2.8 MB | 1.7 MB after `gc` |

The peak of the publication is 3.1 times the file, under the limit of 4. A stock clone of the
long-history-shared repository holds 2,001 check-ins and no private row, and `test-integrity` passes on
it. The gos repository of that case is 4.3 times as large as the Fossil one, over the limit of 1.5.

## Results of the diff steps of version 0.38.0

Version 0.38.0 adds the two diff steps to large-file. The full tier of that case alone ran on Linux on
5 December 2026, from a release build of the source before the commit of the diff steps.

The diff of the random file of 100,000,000 bytes peaked at 209 MB, 2.1 times the file, as the cat of
the same file did. The diff holds both the recorded version and the working bytes of the file. The diff
of the text file of 10,000,000 bytes peaked at 109 MB, about 11 times that file. The ratio is higher
because the line diff keeps a record for each line of both versions. That peak is still under 4 times
the largest file of the case.

## Results of the diff step of version 0.38.1

Version 0.38.1 adds a diff step to many-files. After the update back to the tip, `gos v diff -r prev`
compares the version before with the 20,000 working files. Fossil runs `fossil diff -i --from prev`,
and Git runs `git diff HEAD~1`. The full tier of that case alone ran on Linux on 6 December 2026, from a
release build of the source before the commit. The records are in
`evidence/capacity/2026-12-06T053527Z-linux-7c2a449/`.

| Case | Step | gos | Fossil | Git |
|---|---|---|---|---|
| many-files | Diff from the version before, of 20,000 files | 0.49 s, 33 MB | 0.13 s, 17 MB | 0.006 s, 12 MB |

The gos diff took 3.75 times as long as the Fossil diff, under the limit of 5. It checks each file as
`status` does, and `status` took 0.29 s against 0.10 s in Fossil. In version 0.38.0 the diff joined
the files of the two versions with the working files, in a time that grows with the square of the
count. On the same 20,000 files it took 1.6 s, 12 times as long as Fossil. If that slowdown comes back,
the diff step fails its limit of 5.

## Results of the branch cases of version 0.44.0

Version 0.44.0 adds the cases many-branches and branch-large-tree. Their full tier ran three times on
Linux on 7 December 2026, from release builds. The first run used the source before its commit, on top
of `2ce45ec`. The second ran the whole suite on the commit, and the third ran the two cases alone on
it. Where a cell of the table gives two values, the first is from the first run and the second is from
the third run.

| Case | Step | gos | Fossil |
|---|---|---|---|
| many-branches | `branch list -a` of 1,001 branches | 0.009 s, then 0.010 s | 0.005 s |
| many-branches | `tag list` of 2,001 names | 0.042 s | 0.003 s |
| many-branches | Update to a shared branch from the middle | 0.57 s, then 0.58 s | 0.048 s |
| many-branches | Plain update back to the leaf of the branch | 0.068 s, then 0.065 s | 0.038 s |
| many-branches | `branch new`, median of the first 10, then of the last 10 | 0.026 s, then 0.051 s | 0.012 s, then 0.021 s |
| many-branches | `tag add`, median of the first 10, then of the last 10 | 0.026 s, then 0.050 s | 0.011 s, then 0.019 s |
| many-branches | Median commit on the branch, against the one line | 1.18 times, then 0.98 times | none |
| many-branches | `verify` of 2,005 check-ins, against the one line | 1.64 times, then 1.77 times | none |
| branch-large-tree | `branch new` from 20,000 files | 0.43 s, then 0.26 s | 0.14 s |
| branch-large-tree | Update to `trunk` and back to the branch | 3.18 s, then 2.35 s | 0.70 s |

The medians of `branch new` and `tag add` come from the first run. Both take about twice as long after
1,000 rounds as after 10, because each reads the tip of every branch. `branch new` stores one manifest
in full, as the condition requires.

`branch new` from 20,000 files took 3 times as long as in Fossil in the first run. In the second and
third runs it took 1.6 and 1.9 times as long. So its condition is not an expected failure, but it is
close to the limit of 2.

The second run shared the machine with other test suites. In it, three conditions of many-branches
failed:

- The plain update took 2.25 times as long as in Fossil.
- The commit on the branch took 1.57 times the commit on the one line.
- `verify` took 2.20 times the `verify` of the one line.

The third run ran alone, and all three passed in it. Run the suite on a machine with no other load.

## Results of `gos v backup` of version 0.48.0 on 7 December 2026

The suite has no case for a backup yet. These times come from one run by hand on 7 December 2026, on
Linux with 16 cores and a btrfs disk, with the release build. The repository held one private
check-in of 300,000 files of 1 KB, so it held 300,000 file blobs. The file was 166 MB. The operating
system held the file in its cache, so the times leave out the reads from the disk.

| Step | gos | Fossil 2.29 |
|---|---|---|
| Backup to a new file, three runs | 0.49 s, 0.66 s and 0.50 s | 0.44 s in each run, with `fossil backup` |
| Size of the backup | 156 MB | 156 MB |
| Peak memory of the backup | 12 MB | 70 MB |
| Restore of the backup over the repository, two runs | 0.76 s in each run | No command |
| `gos v verify` of the backup | 10.2 s | Not run |

A backup reads the whole file and writes a copy of about the same size, less the free pages, so its time and its disk space grow
with the file. At these rates, a repository of 1 GB takes about 3 seconds when the operating system holds the file in its cache.
A backup with `--overwrite` runs the full proof of `gos v verify` before the copy, so it also takes the time of the proof. On
the backup of this file, the proof took 10.2 s.

## Results of the lock steps of version 0.55.0

The suite has no case for the write lock yet. These times come from runs by hand on 8 December 2026,
with release builds of 0.53.0 and 0.55.0. The machine ran Linux, with 16 cores and a btrfs disk, and
other work ran on it at the same time. Every 0.2 ms, a probe asked the kernel which process held the
write lock of the repository. The probe summed the time that the commit held the lock.

| Step | Lock held by 0.53.0 | Lock held by 0.55.0 | Wall time of 0.55.0 |
|---|---|---|---|
| First commit of 10,000 files of 1 KB | 1.15 s and 1.17 s | 0.66 s and 0.64 s | 1.38 s and 1.33 s |
| Commit of an edit of all 10,000 files | 2.98 s and 2.89 s | 1.70 s and 1.67 s | 3.05 s and 3.07 s |
| Commit of an edit of one of the 10,000 files | 0.55 s and 0.54 s | 0.44 s and 0.44 s | 0.61 s in each run |
| First commit of one file of 500 MB | 14.6 s | 1.5 s and 1.9 s | 16.4 s and 22.0 s |
| Commit of an edit of the file of 500 MB | 38.4 s | 5.4 s and 6.5 s | 39.6 s and 39.2 s |
| 50 `tag add` started 1 s into a commit of the file of 500 MB | 0 of 50 pass | 50 of 50 pass, in 2.6 s and 2.3 s | |

Version 0.55.0 reads, hashes and compresses the files before it takes the lock, and makes the delta of
each old version too. So the commit of a large file holds the lock for the proof of its deltas and for
the checks of the recorded state. The proof of the deltas reads each changed artifact back. With 0.53.0, each of the 50
writers waited 15 seconds twice, and then refused with `database is locked`.

The wall time stays about the same, because the commit does the same work. A commit of the large tree
reads each file in a read transaction first, and the write transaction then observes each file once
more. So the commit of all 10,000 files takes about as long as before.

A commit of one changed file in a tree of 10,000 files still holds the lock for about 0.44 s. The steps
that run under the lock grow with the tree. They are the walk of the rows, the manifest, the proof of the
deltas and the two checks of the recorded state. The Gest task `xkltrzoq` follows up this time.

### Tags under the lock

Each write checks the public rule of `refuse_exposed` twice under the lock, and the rule reads every
control artifact, such as a tag. So the time of `tag add` grows with the count of tags:

| Tags on the check-in | `tag add` with 0.53.0 | `tag add` with 0.55.0 |
|---|---|---|
| 1 | 26 ms | 28 ms |
| 100 | 111 ms | 34 ms |
| 500 | 427 ms | 48 ms |
| 1,000 | 815 ms | 135 ms |

Each value is one run of the release build, so the values of 0.55.0 are rough.

In 0.53.0, each read of a control artifact also checked the owner again, which took about 0.4 ms. In
0.55.0 the rule checks the owner once. The cost still grows with the count of tags, by about 0.1 ms
for each tag in these runs. At that rate a write in a repository of 50,000 tags would hold the lock for about 5 s.
Catalog 12 keeps the parse of each control artifact in the tag-check table, as the section
[Results of the tag-check table of catalog 12](#results-of-the-tag-check-table-of-catalog-12) gives.

## Results of the size and branch fixes of version 0.56.1 on 8 December 2026

These values come from runs by hand on 8 December 2026, on Linux with 16 cores and a btrfs disk, from
release builds. Other work ran on the machine, at a load of 13 to 18, so the times are rough. The runs
of the old and the new build took turns. The old build is 0.55.0. These runs built their own
repositories, with a shared commit on `trunk` before each new branch. So the times of 0.55.0
differ from those of the case many-branches on 7 December.

| Step | 0.55.0 | 0.56.1 | Fossil 2.29 |
|---|---|---|---|
| Repository after 400 shared commits beside a private line | 3.14 MB | 1.90 MB | 0.79 MB |
| Repository after 2,000 shared commits beside a private line | 12.17 MB on 5 December | 6.03 MB | 2.77 MB |
| 2,000 shared commits, the whole run | not run | 199 s | 265 s |
| One shared commit after 2,000 | 9.6 s to 9.9 s | 0.12 s to 0.14 s | |
| `tag list`, 1,000 branches and 1,000 tags | 0.066 s to 0.136 s | 0.011 s to 0.038 s | 0.003 s on 7 December |
| Update to a branch by its name, 1,000 branches | 10.1 s to 11.2 s | 0.7 s to 2.4 s | 0.048 s on 7 December |
| Plain update on the branch, 1,000 branches | 2.3 s to 3.7 s | 0.12 s to 0.22 s | 0.038 s on 7 December |
| `tag add`, 200 branches and 200 tags | 0.20 s to 0.21 s | 0.06 s to 0.07 s | |

Three changes give these values:

- A delta replaces the row of its blob, so SQLite merges the mostly empty page of the old full version.
  The table `blob` of the 400 commits took 108 pages with 0.56.1, and 410 with 0.55.0.
- A second check of the public rule in one write ran only after a write to a watched table. The
  watched tables were all the tables of the file except eight tables of the checkouts. An update ran
  the rule twice in place of four times. Catalog 12 drops this skip, as the section
  [Results of the tag-check table of catalog 12](#results-of-the-tag-check-table-of-catalog-12) gives.
- The rule read the public check-ins of stock Fossil with a query that read every row of `tagxref`
  of a `sym-` tag for each check-in. A shared commit after 2,000 others spent 3 s in that query,
  twice. The query then took first the public check-ins with no receipt, which stock Fossil wrote. A
  build with only the first change took 4,647 s for the 2,000 commits. Catalog 12 has no receipts,
  so the query now takes first every public check-in. No run has measured that cost yet.

The update by name at 1,000 branches spent 0.4 s to 1.2 s in the sync of the 100 files that it wrote.
Each of the two checks of the rule took about 0.05 s. Gest task `tunsqyup` follows up the sync.

### The pages that keep the case over the limit of 1.5

After 2,000 shared commits, the repository holds these pages beyond those of Fossil:

| Table and its indexes | Pages over Fossil | Cause |
|---|---|---|
| `blob` | 208 | The manifest of L |
| `g_public_receipt` | 189 | Two receipts for each commit |
| `tagxref` | 120 | The tag of the private branch on each L |
| `plink` | 68 | The parents of L |
| `mlink` | 60 | The files of L |
| `event` | 32 | The event of L |
| Other tables and indexes | about 120 | Most of them the tables of Gossil, one page each |

A page holds 4,096 bytes. A receipt keyed by the row of its blob would take about 35 pages, and bring
the case to about 1.95 times Fossil. A shared commit that writes no L would bring it to about 1.45
times, and both changes together to about 1.2 times. Both changes need a new catalog, and the second
changes the model of a shared commit.

### A file that grows

A private file of 50 MB grew by 1 MB in each of 200 commits, with the 0.55.0 build:

| Step | gos | Fossil 2.29 |
|---|---|---|
| Repository after 200 commits | 229.9 MB | 230.9 MB |
| Last commit | 14.7 s | 11.2 s |
| All 200 commits | 2,078 s | 1,459 s |

In both repositories, free pages make up about half the file. The old full version is freed only after the
new full version is stored, so the file holds both. Gest task `wnrxrwvz` follows up a commit that
stores the delta of the old version first.

## Results of the tag-check table of catalog 12 on 9 December 2026

These values come from runs by hand on 9 December 2026, on Linux with 16 cores and a btrfs disk, from
release builds. Other work ran on the machine, at a load of 4 to 17, so the times are rough. The old
build is slice 1 of catalog 12, which parses each control artifact in each check. The new build reads
the tag-check table `g_control_card`. Each build ran each step twice, once with the triggers that let a
second check skip the rule, and once with no trigger. For a step that ran in more than one round,
the table gives the value of each round.

| Step | Old, triggers | Old, no trigger | New, triggers | New, no trigger |
|---|---|---|---|---|
| Shared first commit of 10,000 working files | 1.65 s, 1.68 s | 1.16 s, 1.16 s | 2.13 s, 1.67 s | 1.17 s, 1.17 s |
| Next commit of the 10,000 edited working files | 2.45 s, 2.51 s | 1.96 s, 1.97 s | 2.67 s, 2.55 s | 2.05 s, 2.01 s |
| Private first commit of 20,000 working files | 3.36 s, 3.36 s | 2.31 s, 2.34 s | 3.52 s, 3.46 s | 2.35 s, 2.31 s |
| Commit of one changed line, 1,000 tags | 82 ms to 85 ms | 79 ms | 37 ms to 39 ms | 33 ms to 35 ms |
| `tag add`, 1,000 tags | 71 ms | 67 ms | 35 ms | 33 ms |
| Shared first commit of 150,000 working files | 25.5 s | 18.0 s | 26.6 s | 18.9 s |
| Private commit of the 150,000 edited working files | 44.3 s | 30.9 s | 54.8 s | 35.7 s |
| `revert` of one working file, 300,000 blobs | 10.8 s | 4.8 s | 4.5 s | 4.8 s |

The triggers cost about 50 µs for each working file of a bulk commit, and up to 130 µs on the
commit of 150,000 private working files. The first check of each write takes about 4.5 ms to make
them.

Each check of the rule took these times:

| Repository | Old | New |
|---|---|---|
| Fresh, 1,000 tags | 17 ms to 23 ms | 4.5 ms to 5.6 ms |
| After the shared first commit of 10,000 working files | 2.6 ms | 2.6 ms |
| After the private first commit of 20,000 working files | 11.3 ms to 11.7 ms | 11.3 ms to 11.9 ms |
| 300,000 blobs, half of them private | 105 ms to 270 ms | 105 ms to 210 ms |

The last row measures the rule of catalog 12 on the SQLite file where the old rule, which read the
receipts, took 315 ms. That SQLite file held 150,000 public and 150,000 private working files. The
cost of the rule there comes from the rows of the private ledger and of `mlink`, and not from the
control artifacts.

The skip saved one or two checks in an update, a revert, an undo or a redo. With 300,000 blobs a
revert ran four checks of about 105 ms with no trigger, and two with the triggers. So the skip
saved about 0.2 s, and the new build gave 4.5 s with the triggers and 4.8 s without. The old build
took 10.8 s with the triggers in a run at a load of 17, and other work on the machine explains that
value. The triggers cost more on each bulk commit than the skip saved, so catalog 12 drops them. The
Gest task `nwlrmmnt` asked for this cut.
