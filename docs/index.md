---
title: Gossil
---

Gossil aims to keep agent work, issues and file history together alongside Git.
Fossil is a version-control system. This build exposes a Rust library for Fossil's delta bytes, artifact parsing and
local storage. The `gossil` command creates, applies and checks deltas between
files without a version-control checkout. It also initializes an empty
repository through [`vcs init`](cli.md#initialize-a-repository), without creating a checkout.
The source [`vcs open` command](cli.md#open-a-native-checkout) registers or reopens
one native checkout and publishes its lookup locator without selecting files.

The CLI and library also record the complete tracked tree on the branch of the
working copy. A commit on `trunk` or on a shared branch records a public check-in,
and a commit on a private branch records a private one.

Read the [tutorial](tutorial.md). It follows one working day with the commands of
this build, from an empty folder to a public check-in and a list of tasks.

Start with a [file round trip](getting-started.md), browse the
[CLI reference](cli.md), or use the [Rust API reference](api/index.qmd).
Use [working with repositories](working-with-repositories.md) to plan agent
files alongside Git. It explains checkouts, stored history and the intended
private and shared workflows.

An old development preview, older than `v0.6.0`, has its own
[walkthrough](working-with-repositories.md#try-the-installed-development-preview).
For the current commands, use the [CLI reference](cli.md).

Read [compare Gossil with Git](compare-with-git.md) for the planned coordination
of file history, exact issue state and versioned links to code.
The [examples](examples.md) show library calls for deltas, compressed bytes,
hashes and token escaping.

Gest is a task and artifact tracker. The converters in the module table use its record model for tasks, projects, authors, artifacts, iterations, tags, notes, relationships, entity tags and iteration tasks.

Use [`vcs info`](cli.md#inspect-current-recorded-checkout-identity) to show the
current recorded checkout, its shared and private heads, and whether the file is
locked against stock Fossil. It reads the repository and the checkout from the
complete locator of the current folder. The source
[`vcs timeline` and `vcs log` commands](cli.md#read-recorded-ancestry)
print recorded ancestry as compact NDJSON, or as text with `--format text`, one
page at a time, with Fossil's `--limit` and `--offset`. Historical revision selection
remains unsupported. The library can read
[complete recorded ancestry](native-storage.md#read-recorded-checkout-ancestry)
through `recorded_timeline`, with native metadata bytes and the shared root last.

## Choose a library module

| Task | Guide |
|---|---|
| Create a delta from two byte slices | [Delta encoder](delta-encoder.md) |
| Apply a delta with a size limit | [Delta decoder](delta-decoder.md) |
| Compress bytes or compute a content hash | [Byte primitives](blob-primitives.md) |
| Compute a legacy artifact checksum | [Artifact checksums](artifact-checksum.md) |
| Escape bytes in Fossil tokens | [Token codec](token-codec.md) |
| Match bounded Fossil pattern lists or construct SQL expressions | [Glob matching](glob.md) |
| Simplify filename bytes by Fossil's lexical rules | [Lexical file paths](file-path.md) |
| Find a shortest path or common ancestor in a check-in graph | [Check-in graph paths](history.md) |
| Read `HEAD`, a branch tip or the parents of a commit from a Git worktree, read-only | [Git reader](git-reader.md) |
| Find the wikilinks of a Markdown text and split each one into its parts | [Wikilinks](wikilink.md) |
| Parse structural artifact records | [Artifact parser](artifact-parser.md) |
| Compare normalized byte lines | [Line diff](diff.md) |
| Own a local database transaction | [Local storage](local-storage.md) |
| Initialize a root, register a directory, record private files or read recorded ancestry | [Native storage](native-storage.md) |
| Decode strict local JSON records and charge queries before their rows | [Strict local records](local-records.md) |
| Measure the time, memory and size of `gos` beside Fossil and Git | [Capacity against Fossil and Git](capacity.md) |
| Validate decoded task snapshots in memory | [Gest task values](gest-task-values.md) |
| Emit bounded task creation artifact bytes | [Task tickets](task-ticket.md) |
| Emit bounded artifact and project creation artifact bytes | [Gest tickets](gest-ticket.md) |
| Store and read a private task or project ticket | [Issue tickets](issue-ticket.md) |
| List the tasks of a project, or show one task, as text or Gest JSON | [Issue reads](issue-read.md) |
| Validate decoded project snapshots in memory | [Gest project values](gest-project-values.md) |
| Validate decoded author snapshots in memory | [Gest author values](gest-author-values.md) |
| Validate decoded artifact snapshots in memory | [Gest artifact values](gest-artifact-values.md) |
| Validate decoded iteration snapshots in memory | [Gest iteration values](gest-iteration-values.md) |
| Validate decoded tag snapshots in memory | [Gest tag values](gest-tag-values.md) |
| Validate decoded note snapshots in memory | [Gest note values](gest-note-values.md) |
| Validate decoded relationship snapshots in memory | [Gest relationship values](gest-relationship-values.md) |
| Validate decoded entity tag snapshots in memory | [Gest entity tag values](gest-entity-tag-values.md) |
| Validate decoded iteration task snapshots in memory | [Gest iteration task values](gest-iteration-task-values.md) |
| Build Gest model records from validated snapshots | [Gest model](gest-model.md) |

The [concepts guide](concepts.md) explains how these modules fit together.
Gossil is under development. [`update` and `checkout`](cli.md#update-or-check-out-a-version)
move a working copy to any version of any branch. [`revert`, `undo` and `redo`](cli.md#revert-undo-and-redo)
drop edits and take the last revert or update back. [`cat`](cli.md#print-a-recorded-file) prints a
recorded file of any version, and [`diff`](cli.md#show-the-changes-of-files) shows the changes of files
as `fossil diff` does. A working copy is on one branch, and a
[commit](cli.md#commit-the-working-files) records a check-in on that branch.

[`branch`](cli.md#list-the-branches) lists the branches, and each command that takes a version
also takes a branch or tag name. `branch new` and `commit --branch` start a
[private branch](cli.md#make-a-private-branch), or with `--scope shared` a
[shared branch](cli.md#make-a-shared-branch). `branch close` and `branch reopen` close and reopen a
branch. [`tag`](cli.md#tag-a-check-in) adds a private or shared tag to a check-in, cancels it, lists
the tags and finds the check-ins of a tag, and `commit --tag` tags the new check-in. Sync, merge, the
other Gest commands, a server and a user interface remain planned.

[Keep versions of your files](vcs.md) walks through the `vcs` commands from an empty folder.
[Use Gossil with stock Fossil](fossil.md) lists the stock Fossil command lines that were tested
and found safe on a Gossil repository file. It also says what a stock clone gets.
On a server or an agent host, [`gos v lock`](cli.md#lock-a-repository-against-stock-fossil) makes
stock Fossil refuse the file.
[`gos v purge`](cli.md#remove-a-path-from-the-private-commits) removes the bytes of a path from
the private commits, and keeps each commit and its hash.
See [development](development-plan.md) for current limits and contribution steps.

## Tracking and private recording

The source [add command](cli.md#add-explicit-paths-and-inspect-pending-additions)
enrolls named files, and each file under a named directory, as `fossil add DIR`
does. The [status command](cli.md#add-explicit-paths-and-inspect-pending-additions)
lists each tracked path with its state.
The state is a pending addition, a recorded path, an edited file, a pending
removal or a missing file. Status writes nothing, and it reads a file only with
`--hash` or when the size, time, inode and change time of the file do not show
that it is unchanged.

[`rm`](cli.md#stop-tracking-files) stops tracking a file at the next commit.
Add stores no file bytes, and gives no path a scope.
Add leaves out each new working file that a pattern of a
[compartment](cli.md#make-a-compartment) claims, such as the patterns of the compartment
`agent` that `gos i init` makes.

The [recording library](native-storage.md#private-recording-library)
captures the current bytes and executable modes of every tracked file, and records
them on the branch of the working copy. The source [commit command](cli.md#commit-the-working-files)
reads the repository and the checkout from the locator of the current folder, and needs
a comment. Try the
[private recording walkthrough](getting-started.md#record-private-files-from-source).
Commit was first released in `v0.6.0`.
[Development](development-plan.md#current-scope) lists what remains.

## Glob source checkpoint

The [glob module](glob.md) and [`vcs test-glob` diagnostic](cli.md#inspect-a-fossil-glob-list)
operate without storage. The [2026-11-21 focused checkpoint](glob.md#current-source-status)
passed with the selected libSQL 0.10.0 engine. It does not establish complete
frozen-tree gates or release qualification. Historical 0.9.30 results remain
separate. The walk of `add` uses the glob module for its ignore and clean
patterns.

## Recommendations

Try the file round trip first. Next, choose a module guide and use the generated
API reference for its exact types, methods and errors.
