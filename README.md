# Gossil

Gossil aims to keep agent work, issues and file history together alongside Git.
Fossil is a version-control system. This build exposes a Rust library for Fossil's delta bytes, artifact records
and local storage. Its `gossil` CLI creates, applies and checks deltas between files.
It also initializes empty repositories, opens and closes native checkouts,
adds files and directories, lists the tracked files, records history on the branch of a working copy
and reads recorded ancestry one page at a time.

A working copy is on one branch, as in Fossil and Git. A commit goes to that branch. `trunk` is
shared, and a new branch is private unless `--scope shared` makes it shared. A commit on `trunk` writes
what `fossil commit` writes, and a commit on a private branch writes what `fossil commit --private
--branch` writes.

The library includes bounded compression, content hashes, token escaping,
artifact checksums, [lexical filename simplification](docs/file-path.md),
[check-in graph paths](docs/history.md), a read-only [Git reader](docs/git-reader.md),
a parser of [wikilinks](docs/wikilink.md) and owned local database transactions. The
[glob module](docs/glob.md) parses and matches bounded Fossil pattern lists and
constructs SQL expressions with the same selected libSQL 0.10.0 engine. Its
repository-free `vcs test-glob` diagnostic passed the
[focused 2026-11-21 checkpoint](docs/glob.md#current-source-status). That checkpoint
qualifies only its recorded composition; complete delivery gates and installation
proof are separate.

Read the [tutorial](docs/tutorial.md). It follows one working day with the commands of
this build, from an empty folder to a public check-in and a list of tasks.
[Use Gossil with stock Fossil](docs/fossil.md) lists the stock Fossil command lines that were tested
and found safe on a Gossil repository file. On a server or an agent host,
[`gos v lock`](docs/cli.md#lock-a-repository-against-stock-fossil) makes stock Fossil refuse the file.

Read the [product documentation](https://rahuldave.com/gossil/), start with
[a file round trip](docs/getting-started.md), or browse the
[CLI reference](docs/cli.md). The site generates the complete Rust API reference
from source comments.

## Try the CLI

Use a source checkout with Rust, Cargo, Just, uv and `jlog` installed.
Linux setup also needs a C compiler, Make, zlib development headers and CA
certificates. Other hosts need the existing pinned Tcl and Fossil references
described in the [setup guide](docs/conformance.md#local-prerequisites).

```sh
just setup
just gossil vcs test-delta FILE1 FILE2
```

Replace `FILE1` and `FILE2` with two existing paths. Success prints `ok` after
creating and applying deltas in both directions. The
[getting started guide](docs/getting-started.md) includes a complete example.
The `gos` executable and the `v` group name run the same diagnostics as
`gossil` and `vcs`. See [short names](docs/cli.md#short-names) to run `gos` from this source checkout.

Run `just gossil --help` to list the commands, or `just gossil vcs help COMMAND`
for the usage of one command. The [help section](docs/cli.md#get-help) gives
every form.

## Initialize an empty repository

From this source checkout, run `just gossil vcs init NEW_REPOSITORY`.
The destination must be new. `vcs new` is an alias. Initialization creates the
native empty root and prints project and server identifiers, the administrator
name and an initial remote-access password. It creates no checkout.
See [initialization options](docs/cli.md#initialize-a-repository) for dates and SHA1.

To register an existing directory and publish its lookup locator, use the source
[`vcs open` command](docs/cli.md#open-a-native-checkout). One repository can have
several checkouts, as in Fossil. When the repository has a check-in, open checks out
the tip of `trunk` or a named version. Open can also recover a missing locator, and
[`vcs close`](docs/cli.md#close-a-checkout) removes a checkout and keeps its files. Build the commands from this source
checkout, or install the release binaries with `just install-bin`.

## Use the library

```rust
use gossil::delta::{Limits, apply, create};
let delta = create(b"before", b"after").unwrap();
let restored = apply(b"before", &delta, Limits { max_output_bytes: 1024 }).unwrap();
assert_eq!(restored, b"after");
```

See [application setup and examples](docs/examples.md) for the required Cargo
provider patch, and [library concepts](docs/concepts.md) for module choices.

Gest is a task and artifact tracker. The converters below use its record model for tasks, projects, authors, artifacts, iterations, tags, notes, relationships, entity tags and iteration tasks.
The converters validate complete decoded snapshots in memory. They cover
[task values](docs/gest-task-values.md), all four canonical
[project fields](docs/gest-project-values.md), all six canonical
[author fields](docs/gest-author-values.md) and all eight canonical
[artifact fields](docs/gest-artifact-values.md). They also cover all nine canonical
[iteration fields](docs/gest-iteration-values.md), all four canonical
[tag fields](docs/gest-tag-values.md), all seven canonical
[note fields](docs/gest-note-values.md), and all eight canonical
[relationship fields](docs/gest-relationship-values.md).

A join record links two other records. For the two join records, the converters cover all four canonical
[entity tag fields](docs/gest-entity-tag-values.md) and all four canonical
[iteration task fields](docs/gest-iteration-task-values.md).

The [Gest model](docs/gest-model.md) is a copy of the Gest record types and their
primitive values. A record that a converter has validated converts into its model
record through the `From` trait.

The [task ticket emitter](docs/task-ticket.md) turns validated task snapshots into bounded
task creation artifacts in Fossil's ticket format. The [Gest ticket emitter](docs/gest-ticket.md)
does the same for artifact and project records, and the three kinds share one emitter.
Callers supply the identity, actor and date.

The [issue ticket writer](docs/issue-ticket.md) stores a task or project creation
privately in a native repository. The command
[`gos i init`](docs/cli.md#create-the-gest-project-of-a-checkout) stores a project this way and binds
it to the open checkout. [`gos i task create`](docs/cli.md#create-a-task) stores a private task in
that project. The commands
[`gos i task list` and `gos i task show`](docs/cli.md#list-the-tasks-of-the-project) read the tasks that
the writer stores. The [issue guide](docs/issues.md) walks through these commands beside check-ins.

The command [`gos v verify`](docs/cli.md#verify-a-repository) replays every check-in and every issue
artifact and compares each table with that replay. With `--issue ID`, it proves one task or project
from its own rows. It changes nothing.

The command [`gos v backup`](docs/cli.md#back-up-and-restore-a-repository) copies the repository
into a backup file, as `fossil backup` does. The copy is safe while another process writes to the
repository. With
`--restore BACKUP`, it writes the backup back over the repository through SQLite. A backup holds
every private file, check-in and task, so keep it private.

The command [`gos v purge files PATH --yes`](docs/cli.md#remove-a-path-from-the-private-commits)
removes the bytes of each version of a path from the private commits, such as a secret that an agent
committed. Each commit keeps its hash. A backup made before the purge still holds the bytes.

Native storage initializes an empty public root without a checkout through the
library API. It can then register any number of existing directories that do not
overlap, and authenticate each registration by ID or exact root. Registration changes the database only; it
selects no files and publishes no checkout locator. See the
[native storage guide](docs/native-storage.md#register-one-existing-directory).

Catalog names identify storage formats. Catalog1 creation binds a checkout and
supports bounded private content operations. Catalog 15 starts at an empty shared
check-in and accepts the private history described below.

[`update` and `checkout`](docs/cli.md#update-or-check-out-a-version) move a working copy
to any version of any branch, as `fossil update` does. [`revert`, `undo` and `redo`](docs/cli.md#revert-undo-and-redo) drop edits and
take the last revert or update back. [`cat`](docs/cli.md#print-a-recorded-file) prints a recorded
file of any version, and [`diff`](docs/cli.md#show-the-changes-of-files) shows the changes of files as
`fossil diff` does. A [commit](docs/cli.md#commit-the-working-files) records every changed working file
on the branch of the working copy, with public
[check-ins on `trunk` and on shared branches](docs/cli.md#check-ins-on-trunk-and-on-shared-branches).

[`branch`](docs/cli.md#list-the-branches) lists the branches, and each command that takes a
version also takes a branch or tag name. `branch new` and `commit --branch` start a
[private branch](docs/cli.md#make-a-private-branch), or with `--scope shared` a
[shared branch](docs/cli.md#make-a-shared-branch). `branch close` and `branch reopen` close
and reopen a branch. [`tag`](docs/cli.md#tag-a-check-in) adds a private or shared tag to a
check-in, cancels it, lists the tags and finds the check-ins of a tag, and `commit --tag` tags
the new check-in.

Sync, merge, the other Gest
commands, a server and a user interface remain planned.
[Development](docs/development-plan.md#current-scope) lists what is done and what remains.

## Contribute

Read [development and contributing](docs/development-plan.md) for setup,
verification, documentation generation and the evidence archive.
`gossil-conformance` is separate development infrastructure for explicit
inherited-test configurations. See its [runner guide](docs/conformance.md).

## Track and record working files

Add enrolls paths, and it does not stage their bytes. The path patterns of the compartments, such as
`.agents/*`, claim working files. Add keeps each claimed path out of every branch, as
[the rules of add for compartments](docs/cli.md#rules-of-add-for-compartments) say.

The library's `commit_private_tracked_files` records every tracked working file on the branch of the
working copy. It reads each working file whose size or time differs from its record, as Fossil does,
so it finds edits made without re-adding.

Use [`vcs info`](docs/cli.md#inspect-current-recorded-checkout-identity) in a checkout
to inspect the current recorded checkout.
It prints the complete hash of the check-in that the working copy is at, and whether the SQLite file is locked against
stock Fossil. It prints the repository path as the locator or `--repository` spells it, as a JSON
string, and requires a complete existing locator.
This bounded current-checkout command does not offer timeline or revision selection.

The source CLI offers [add and status](docs/cli.md#add-explicit-paths-and-inspect-pending-additions).
Status marks each path as a pending addition, a recorded path, an edited file, a
pending removal or a missing file. [`rm`](docs/cli.md#stop-tracking-files),
or `forget`, stops tracking a file at the next commit and leaves it on disk.
Status, `diff`, `cat`, `timeline` and `log` read the code and each compartment. Each of
them takes `--compartment NAME` to read only the code or one compartment, as
[the section on reads of the compartments](docs/cli.md#read-the-code-and-the-compartments) says.
`commit`, `revert`, `undo`, `redo`, `update` and `checkout` take `--compartment NAME` too, and then
act on one part, as [the section on writes of one part](docs/cli.md#write-one-part) says.

Use [`vcs commit`](docs/cli.md#commit-the-working-files) in a working copy. It
records the tracked working files on the branch of the working copy. On `trunk` or a
shared branch it records a public check-in, and on a private branch a private one. It reads the
repository and the working copy from the locator `.gossil/checkout.json` of the current
folder, and takes each path relative to that folder. Commit needs `--comment` or
`--message-file`.

Without `--user`, a commit takes the default user in the order of Fossil, which
[`vcs user default`](docs/cli.md#find-the-checkout-the-paths-and-the-user) sets. Without
`--date-override`, the commit takes the time of the clock in UTC. When the
clock does not pass the date of the newest check-in or control artifact, the
commit takes one millisecond after that date.

The [source walkthrough](docs/getting-started.md#record-private-files-from-source)
records an edit without adding the file again.
See [native storage](docs/native-storage.md#private-recording-library) for the
request, limits and no-change result. Commit was first released in `v0.6.0`.

The library can read [complete recorded checkout ancestry](docs/native-storage.md#read-recorded-checkout-ancestry)
through `LocalOwnerRepository::recorded_timeline` and `RecordedCheckin`.
It returns full native identities and exact metadata bytes of every branch, newest
first from their tips and shared root last, within explicit operation limits. The source
[`vcs timeline` and `vcs log` commands](docs/cli.md#read-recorded-ancestry)
print that ancestry as compact NDJSON, for the checkout that holds the current folder,
20 check-ins at a time unless `--limit` and `--offset` choose another page. With
`--format text`, they print the same page in the form of `fossil timeline`, for a person to read.
Timeline and log were first released in `v0.8.0`.

## Recommendations

Try the file round trip before integrating the library. Next, choose a module
guide and use the generated API for exact signatures and errors.
