# Keep versions of your files

Gossil keeps the versions of the files in one folder, so that you can go back to any version you
recorded. This page is for a person who has never used Gossil. It starts with an empty folder. Then it
records two versions of a small file, goes back to the first version and returns to the newest one.
After that, it drops an edit that you do not want, and brings the edit back. Last, it records shared files
beside private ones, works on branches and tags, and shares the shared files with a team.

The command is `gos`. Every command on this page is in its group `v`, short for `vcs`, as in
`gos v status`. Gossil follows Fossil, a version control program, and a Gossil repository is a file
that stock Fossil 2.29 can read.

## Words on this page

- **Repository.** One file that holds every recorded version.
- **Checkout.** The folder where you edit the files. Each checkout has a name, such as `work`.
- **Check-in.** One recorded version of the files. A hash of 64 hexadecimal digits names it.
- **Tip.** The newest check-in.
- **Edit.** A change that is not recorded yet, such as a changed file.

## Install gos

Install Git, a C compiler and Rust with Cargo. Then build Gossil from its source, and install the
programs `gos` and `gossil` into `~/.cargo/bin`:

```sh
git clone https://github.com/rahuldave/gossil.git
cd gossil
cargo install --locked --path .
```

The folder `~/.cargo/bin` must be on your `PATH`. The command `gos --help` then lists the groups of
commands, and `gos --version` prints the version.

## Read the examples

Each example below shows the commands after a `$`, and the output of each command under it. The
output is real output of this build, and the paths start with `~/demo`. The IDs of the repository,
the password and the hashes of the check-ins differ in each run. The test `tests/vcs_guide.rs` runs
each command of the examples on the real programs, with the user name `me`. It compares each output
with the output on this page, and it lets only those values differ.

In the examples, a command that `gos` refuses ends with `# exit status 1`. The shell does not run the
words after `#`.

## Make a repository and a checkout

Make the folder of the checkout, and make the repository beside it. Then open the checkout. `--root`
names the folder that the checkout uses, and only the first open needs it:

```text
$ mkdir -p ~/demo/work
$ gos v init --date-override 2026-12-01T09:00:00 ~/demo/demo.gossil
project-id: 03cbe52b7d11651dee784450129e73bcd9a2637a
server-id:  44982d64ce1fde56cb29c8e8255f4e244da6f06e
admin-user: me (initial remote-access password is "AXFNZoLzbt")
$ cd ~/demo/work
$ gos v open --repository ~/demo/demo.gossil --checkout work --root ~/demo/work
Opened checkout work at ~/demo/work (repository 03cbe52b7d11651dee784450129e73bcd9a2637a, head 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753)
```

`gos v init` records an empty check-in, which every later check-in follows. `admin-user` is your
user name. The repository also has a password for remote access, which Gossil does not use yet.

`gos v open` writes the file `.gossil/checkout.json`, which names the repository and the checkout. Each
later command that runs in the checkout folder, or in a folder below it, reads that file, as Fossil reads
its file `.fslckout`. Each path is relative to the current folder, and `gos v status` prints each path
from the current folder, as `fossil status` does. `--repository` and `--checkout` also work, and each
one must name what the file names. Outside a checkout, a command stops and names `gos v open`.

## Record the first version

Write two files. Then add them, choose their scope and commit them. In `gos v add`, `--path .` adds
every file below the checkout folder. Each tracked file needs a scope. A private file stays in this
repository, and Gossil does not share it. In `gos v scope`, `--path .` gives every tracked file the
private scope:

```text
$ printf 'Buy milk\n' > notes.txt
$ mkdir plans
$ printf 'Paint the fence\n' > plans/summer.txt
$ gos v add --path .
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"notes.txt"
A	unselected	"plans/summer.txt"
$ gos v scope --scope private --path .
Selected scopes: 2
$ gos v commit --scope private --comment "Start the notes" --date-override 2026-12-01T09:01:00
Recorded private check-in: dee394f1a8c28357daf887fafa6955bde8b8182395a81d551b2691c46daae6e5
User: me (from USER)
```

`gos v commit` records every tracked file of its scope, as `fossil commit` with no file name does, and
`--comment` says what the check-in changes.

Without `--user`, the commit takes the default user, in the order of Fossil:

1. The default of the checkout, which `gos v user default NAME` sets.
2. The default of the repository, which `fossil user default -R REPO NAME` sets.
3. The first of the environment variables `GOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME` that names
   a user of the repository. `GOSSIL_USER` takes the place of `FOSSIL_USER`.

The commit then prints the user and where it came from
on its last line, so that you see the name that the history keeps.

`--date-override` gives the date of the check-in, in UTC. Each check-in must have a later date than
every check-in of the repository, private or shared, on any branch. This page gives fixed dates, so
that its output stays the same in each run. In your own work, leave out `--date-override`, and each
command takes the time of the clock in UTC, to the millisecond. When another command has already
taken that millisecond, the command takes the next one, so commands that run at once in several
checkouts all pass.

`--date-override` also takes `now`, or a time with an offset from UTC that Gossil converts to UTC, such
as a time that ends in `+05:30`. A date more than one day after the clock also needs `--allow-future`.

## Edit a file and record the second version

Add a line to `notes.txt`. `gos v status` lists each tracked file with its state and its scope. `E`
marks the edited file, and `R` marks a file that is the same as in the last check-in:

```text
$ printf 'Buy bread\n' >> notes.txt
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"notes.txt"
R	private	"plans/summer.txt"
```

`gos v diff` shows the change as `fossil diff` does. A line that starts with `+` is new, and a line
that starts with `-` is gone:

```text
$ gos v diff
Index: notes.txt
==================================================================
--- notes.txt
+++ notes.txt
@@ -1,1 +1,2 @@
 Buy milk
+Buy bread

```

`status`, `commit` and `diff` do not read a file whose size, modified time, inode and change time
match the last check-in. They read only the other files. The inode is the number of the file in its
file system, and the change time is the time of the last change to the file or to its attributes.

So when `mv` puts another file of the same size and the same modified time in place, the inode and the
change time differ, and the commands read the file and see the edit. Fossil checks only the size and
the modified time, and misses that edit. Git checks all four, as Gossil does. `gos v status --hash` and
`gos v commit --hash` read every file.

Record the edit:

```text
$ gos v commit --scope private --comment "Add bread" --date-override 2026-12-01T09:02:00
Recorded private check-in: 5ec0ba28471db8f5338a9c34a3db4e7de3e0d90367c512541d2e0100cb07b038
User: me (from USER)
```

`gos v log` prints one line of JSON for each check-in, the newest first:

```text
$ gos v log
{"hash":"5ec0ba28471db8f5338a9c34a3db4e7de3e0d90367c512541d2e0100cb07b038","date":"2026-12-01T09:02:00","actor":"me","comment":"Add bread","private":true,"branch":"gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e","tags":["gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e"]}
{"hash":"dee394f1a8c28357daf887fafa6955bde8b8182395a81d551b2691c46daae6e5","date":"2026-12-01T09:01:00","actor":"me","comment":"Start the notes","private":true,"branch":"gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e","tags":["gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e"]}
{"hash":"71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753","date":"2026-12-01T09:00:00.000","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"]}
```

## Go back to the first version

`gos v update VERSION` writes the files of a check-in into the checkout. `prev` names the check-in
before the one that the checkout is at. A hash, or its first digits, names any check-in, for example
`d4f1aa79`. `UPDATE` marks each file that the update wrote:

```text
$ gos v update prev
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: 5ec0ba28471db8f5338a9c34a3db4e7de3e0d903 2026-12-01 09:02:00 UTC
updated-to:   dee394f1a8c28357daf887fafa6955bde8b81823 2026-12-01 09:01:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ cat notes.txt
Buy milk
```

A commit at an older version would fork the line, so Gossil refuses it with `would fork`. The message
says how to keep the edit. Start a private branch with `--branch NAME`, as the section
[keep work on a private branch](#keep-work-on-a-private-branch) shows, or move the edit to the tip.

## Return to the newest version

`gos v update` with no version goes to the tip:

```text
$ gos v update
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: dee394f1a8c28357daf887fafa6955bde8b81823 2026-12-01 09:01:00 UTC
updated-to:   5ec0ba28471db8f5338a9c34a3db4e7de3e0d903 2026-12-01 09:02:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ cat notes.txt
Buy milk
Buy bread
```

## Print a file of an older version

`gos v cat` prints a recorded file and does not change the checkout. `--path` names the file, relative
to the checkout folder. With no `-r`, it prints the file of the check-in that the checkout is at. `-r`
names another check-in, as `gos v update` does. A file that the check-in does not hold gives
status 1:

```text
$ gos v cat --path notes.txt -r prev
Buy milk
$ gos v cat --path notes.txt
Buy milk
Buy bread
$ gos v cat --path todo.txt  # exit status 1
no such file: todo.txt
```

`gos v cat` prints the bytes of the file as they are, and adds no newline. Give `--path` more than once
to print several files one after the other.

`gos v diff -r prev --to current` shows the changes between two check-ins, and `--brief` names each
changed file and shows none of its lines:

```text
$ gos v diff -r prev --to current --brief
CHANGED notes.txt
```

## Drop an edit that you do not want

Replace the text of `notes.txt` by mistake. An update does not write over an edit. While the
checkout has an edit, `gos v update` refuses to run. It names each edit and exits with status 1:

```text
$ printf 'Sell the car\n' > notes.txt
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"notes.txt"
R	private	"plans/summer.txt"
$ gos v update prev  # exit status 1
there are unsaved changes in the current check-out:
  EDITED   notes.txt
Commit the edits with gos v commit, or drop each one with gos v revert --path PATH, which gos v undo can take back, then run the command again.
```

`gos v revert` drops every edit, and writes the files of the check-in that the checkout is at. With
`--path PATH`, it drops the edits of that file or folder only. `REVERT` marks each file that it wrote:

```text
$ gos v revert
REVERT   notes.txt
 "gos v undo" is available to undo changes to the working checkout.
$ cat notes.txt
Buy milk
Buy bread
```

## Bring the edit back with undo

Before `gos v revert` or `gos v update` changes a file, it saves the old bytes in the repository.
`gos v undo` writes them back, and `gos v redo` takes the undo back. Gossil keeps one level of undo,
so `gos v undo` takes back only the last revert or update. A commit clears the saved bytes:

```text
$ gos v undo
UNDO   notes.txt
$ cat notes.txt
Sell the car
$ gos v redo
REDO   notes.txt
$ cat notes.txt
Buy milk
Buy bread
```

A file too large to save gets no undo. A revert then refuses to drop its edit. An update goes on, and
says that `gos v undo` cannot take it back.

## Check the repository

`gos v verify` reads every check-in of the repository and checks it. It changes nothing:

```text
$ gos v verify --repository ~/demo/demo.gossil
verified: 2 check-ins, 0 issues, 16 tables compared
```

## Back up the repository

The repository file holds every version and every task, so back it up. `gos v backup` makes the copy
that `fossil backup` makes. SQLite copies one snapshot of the file, so a commit of another process can
run at the same time. A plain `cp` of the file while another process writes can give a torn copy,
which mixes two states of the file. Back up the demo repository:

```text
$ gos v backup --repository ~/demo/demo.gossil ~/demo/demo-backup.gossil
Backed up repository 03cbe52b7d11651dee784450129e73bcd9a2637a to ~/demo/demo-backup.gossil (782336 bytes)
The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.
```

Do not share the backup. It holds every private file, check-in and task of the repository. The command
writes it so that only you can read it.

A backup to a file that exists needs `--overwrite`. `--overwrite` first runs the proof of
`gos v verify`, and refuses the repository when the proof refuses it. So it never replaces your last
good backup with a file that `gos v verify` refuses. A backup to a new file still works.

`--restore` writes a backup back over the repository. It first keeps the current repository in a file
beside it, so a restore of the wrong backup loses nothing:

```text
$ gos v backup --repository ~/demo/demo.gossil --restore ~/demo/demo-backup.gossil
Restored repository 03cbe52b7d11651dee784450129e73bcd9a2637a at ~/demo/demo.gossil from ~/demo/demo-backup.gossil
The repository from before the restore is in ~/demo/demo.gossil.before-restore-20261207T101500Z; it holds all private data, so remove it once the restore is right
Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !. Run gos v rm again for each file removed after the backup, and gos v add for each file added after it. Run gos v verify --repository ~/demo/demo.gossil to prove the history
$ rm ~/demo/demo.gossil.before-restore-*
```

The restore takes the write lock of the repository before it keeps the old file, and holds the lock
to its end. So a commit of another process is in the kept file, or comes after the restore. The
restore writes through SQLite, so the write-ahead log beside the repository stays valid. Do not copy a
backup over the repository with `cp` while that log is there. SQLite would then apply the old
log to the new file. The [command reference](cli.md#back-up-and-restore-a-repository) says what a
restore does to each checkout, and how a checkout binds to a backup at another path.

## Record public check-ins beside private files

A checkout can hold shared files beside private ones. Gossil publishes each shared file, and keeps each
private file in this repository. Give a new file the shared scope with `gos v scope --scope shared`, and commit
with `--scope shared`. A commit without `--scope` records the private files.

Run a shared commit with `--dry-run` first, because a public check-in cannot be taken back. The dry run
lists each file and the comment that the check-in would make public, and records nothing:

```text
$ printf '# Demo\n' > README.md
$ gos v add --path README.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"README.md"
R	private	"notes.txt"
R	private	"plans/summer.txt"
$ gos v scope --scope shared --path README.md
Selected scopes: 1
$ gos v commit --scope shared --comment "Publish the readme" --date-override 2026-12-01T09:03:00.000 --dry-run
PUBLISH README.md
Public comment: "Publish the readme"
Dry run, nothing recorded: the commit would record the shared check-in af72012eeec8644c3bd5c985da7674990aaaaaa3651c9156a63b32fd90c751f4 and the private check-in fc22d93e3a1f20927c62cfcecd432d91474541ba090c8197a16597e28d9e9731
User: me (from USER)
$ gos v commit --scope shared --comment "Publish the readme" --date-override 2026-12-01T09:03:00.000
Recorded shared check-in: af72012eeec8644c3bd5c985da7674990aaaaaa3651c9156a63b32fd90c751f4
Recorded private check-in: fc22d93e3a1f20927c62cfcecd432d91474541ba090c8197a16597e28d9e9731
User: me (from USER)
```

The shared commit records two check-ins:

- The shared check-in is on `trunk`, the same as one that `fossil commit` makes. It holds the shared
  files only, and a stock Fossil clone gets it.
- The private check-in follows the last private check-in. It holds the shared files and the private
  files, and stays in this repository.

The private files of the private check-in are those of the last private check-in. An edit of a private
file stays pending through a shared commit, and the next private commit records it. In the same way, an
edit of a shared file stays pending through a private commit. If a commit has nothing of its scope to
record, it records nothing and exits with status 1, as `fossil commit` does. Its message counts the edited
files of the other scope, and names the commit that records them, such as `gos v commit --scope shared`.

`gos v update trunk` goes to the newest shared check-in, and keeps the private files. `gos v update`
with no version stays on the branch of the checkout. It goes to the newest private check-in when that
check-in includes the newest shared check-in of the branch. Otherwise it goes to that shared check-in,
and keeps the private files. The section
[record shared check-ins beside private files](cli.md#record-shared-check-ins-beside-private-files) of
the command reference gives the rules.

## Move a file between the scopes

A recorded file keeps its scope until you name it in `gos v scope`. Give the exact path of the file. A
directory or `.` never changes a stored scope, so a directory cannot publish a private file by mistake.
`gos v status` then shows the scope of the version and the new scope, and the next shared commit records
the change:

```text
$ gos v scope --scope shared --path plans/summer.txt
Selected scopes: 1
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	private	"notes.txt"
R	private>shared	"plans/summer.txt"
$ gos v commit --scope shared --comment "Publish the summer plan" --date-override 2026-12-01T09:04:00.000 --dry-run
PUBLISH plans/summer.txt
Public comment: "Publish the summer plan"
Dry run, nothing recorded: the commit would record the shared check-in eda185d3bd014f095defee857f97ce63b04895ccc37b3bd5e2b1fe25d98aff2c and the private check-in 116dcf0cb7a27fef639738ee85e64382206cb8e12bebcb57ca9602dbd98af201
User: me (from USER)
$ gos v commit --scope shared --comment "Publish the summer plan" --date-override 2026-12-01T09:04:00.000
Recorded shared check-in: eda185d3bd014f095defee857f97ce63b04895ccc37b3bd5e2b1fe25d98aff2c
Recorded private check-in: 116dcf0cb7a27fef639738ee85e64382206cb8e12bebcb57ca9602dbd98af201
User: me (from USER)
```

The shared check-in publishes the bytes of `plans/summer.txt` on disk. Its older versions stay private.

A move to the private scope works the same way. The next shared commit leaves the file out of `trunk`,
and the private check-in keeps it. Each earlier shared check-in, and each clone of it, still holds the
file. Until the shared commit, `gos v update` refuses the change as unsaved. To drop the change, run
`gos v scope` again with the old scope.

## Keep the files of agents private

An agent writes logs, plans and transcripts beside your code. Gossil calls such a file an agentic
file. The path roles of the repository are a list of patterns, and a path that a pattern matches is
agentic. When `gos v add` first tracks an agentic file, it gives the file the private scope, so you
need no `gos v scope` for it. A private commit records it, and no shared check-in holds it. Each other
new file still needs a scope.

`gos v init` writes the patterns `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`. Show them, or
replace them with your own list:

```sh
gos v roles show
gos v roles set '.agents/*' '.claude/*' 'traces/*'
```

A new list changes no stored scope. It gives the scope only to a path that an add tracks for the
first time.

To publish one agentic file, name it in `gos v scope --scope shared`, as for any other
file. A directory never changes a stored scope, so `gos v scope --scope shared --path .` refuses
while `.` holds an agentic file. Name the files and directories to share instead.

The list stays in your repository file. A clone over the network does not get it, so each person
keeps a list of their own. The [command reference](cli.md#choose-the-agentic-paths) gives the rules of the
patterns.

## Register the Git repository of your code

Your code can stay in Git while Gossil holds the traces of your agents and your tasks. Gossil then
keeps a source registry, with one entry for each Git repository of the project. Register the Git
worktree from a checkout with a project from `gos i init`:

```sh
gos v source add --backend git --path .
gos v source list
```

`source add` reads the Git repository and writes nothing into it. It prints the registry ID of the
entry. Then it prints the lines to add to `.gitignore` or `.git/info/exclude`, so that Git does not
see the files of Gossil. The entry is private, so a stock clone does not get it. The
[command reference](cli.md#register-a-git-repository) gives the refusals.

Gossil 0.56.0 only registers the repository. Later releases bind a Git commit to a trace check-in and
a task.

## Work on a branch

A branch is a named line of check-ins. Gossil has two kinds. A private branch keeps work in progress on
files of both scopes, and no clone gets it. A shared branch is a public line beside `trunk`, the same as
a branch of `fossil branch new`. A tag names one check-in. Each branch and each tag has a scope, as a
file does, and it is private unless you give `--scope shared`.

### List the branches

The shared check-ins are on the branch `trunk`, and the private check-ins are on the private line of
this repository. The private line is a private branch, whose name is `gossil-private/` followed by the server ID
of the repository. `gos v branch list` lists both, as `fossil branch list` does. A `#` marks a private
branch, and a `*` marks the branch of the checkout. `gos v branch current` prints the branch of the
shared check-in of the checkout:

```text
$ gos v branch list
#  gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e
 * trunk
$ gos v branch current
trunk
```

Each command that takes a version also takes a branch or tag name, such as `trunk` or the name of the
private line. A name selects the newest check-in that has it.

### Keep work on a private branch

A private branch keeps a line of work apart from the private line and from `trunk`. Each of its
check-ins holds every tracked file of both scopes as private content, so no clone and no push gets
any of it. Its first check-in names the check-in that it follows. When that check-in is private, it also
names the shared check-in that its shared files came from.

Go back one version. The files of that version are the same, because the last commit only changed a
scope. Edit the notes there. A commit would fork the private line, so Gossil refuses it and changes
nothing. `--branch NAME` starts a private branch from the check-in of the checkout:

```text
$ gos v update prev
-------------------------------------------------------------------------------
checkout:     fc22d93e3a1f20927c62cfcecd432d91474541ba 2026-12-01 09:03:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Pack for the trip\n' >> notes.txt
$ gos v commit --comment "Plan a trip" --date-override 2026-12-01T09:04:10  # exit status 1
would fork: the checkout is at fc22d93e3a1f20927c62cfcecd432d91474541ba090c8197a16597e28d9e9731, and the tip of its private line is 116dcf0cb7a27fef639738ee85e64382206cb8e12bebcb57ca9602dbd98af201. Each line of work needs a name: commit with --branch NAME to start a new branch here. Or run gos v update to move to the tip, then commit. To keep an edit made here, copy the file aside, drop the edit with gos v revert --path PATH, update, copy the file back and commit.
$ gos v commit --comment "Plan a trip" --date-override 2026-12-01T09:04:10 --branch trip
Recorded private check-in: 55c39cc4242ab3159e4684490955c8ce8b92b24a340c7e5f09d0b06a411bfcb3
User: me (from USER)
$ gos v branch list
#  gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e
#* trip
   trunk
```

A check-in on the branch also records an edit of a shared file, and keeps it private. `gos v branch
current` prints the branch of the checkout. A later commit needs no `--branch`:

```text
$ printf 'Swim in the sea\n' >> plans/summer.txt
$ gos v commit --comment "Swim on the trip" --date-override 2026-12-01T09:04:20
Recorded private check-in: 93bca739397f0cc57a9fd7c43c6cfe6e4cec3ff40f199d97c80e594ab5f11dfc
User: me (from USER)
$ gos v branch current
trip
```

`gos v branch close` marks the branch closed, with a private record, and Gossil refuses a commit on a
closed branch. `gos v branch reopen` takes the mark back. `gos v update` with no version stays on the
branch, and `tip` goes back to the private line:

```text
$ gos v update tip
UPDATE notes.txt
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 93bca739397f0cc57a9fd7c43c6cfe6e4cec3ff4 2026-12-01 09:04:20 UTC
updated-to:   116dcf0cb7a27fef639738ee85e64382206cb8e1 2026-12-01 09:04:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v branch close --date-override 2026-12-01T09:04:30 trip
Saved new control artifact 9726c6ba740825b3e55528413e74da95e2f38f1ed535c0fff90e5730c53b250c (RID 16).
User: me (from USER)
$ gos v branch list --all
#  gossil-private/44982d64ce1fde56cb29c8e8255f4e244da6f06e
#  trip
 * trunk
```

`gos v branch new NAME BASIS` starts a branch at the check-in BASIS without a commit, and leaves the
checkout where it is. The [command reference](cli.md#make-a-private-branch) gives every flag and
refusal.

### Share a branch

A shared branch is a public line of work beside `trunk`. `gos v branch new NAME BASIS --scope shared`
starts one from a shared check-in, as `fossil branch new` does, and `commit --scope shared --branch
NAME` starts one with a commit. Its check-ins hold the shared files only. Run `gos v branch new` with
`--dry-run` first, because you cannot take back a public name. The dry run prints `PUBLISH branch NAME`
and records nothing.

The private line follows the checkout to each shared branch. An update to the branch keeps your private
files. A shared commit on the branch records the shared check-in, and then a private check-in beside
it, as on `trunk`. `gos v branch close` writes a public record of the close, as Fossil does.
`gos v update trunk` then goes back to `trunk`, and keeps the private files too:

```text
$ gos v branch new --date-override 2026-12-01T09:06:00.000 --scope shared --dry-run lake trunk
PUBLISH branch lake
New branch: 0061453170b565910657083aea3c0d179eedbdb76a1c05c780c69edecad668d4
Dry-run mode: rolling back the new branch.
User: me (from USER)
$ gos v branch new --date-override 2026-12-01T09:06:00.000 --scope shared lake trunk
New branch: 0061453170b565910657083aea3c0d179eedbdb76a1c05c780c69edecad668d4
User: me (from USER)
$ gos v update lake
-------------------------------------------------------------------------------
checkout:     0061453170b565910657083aea3c0d179eedbdb7 2026-12-01 09:06:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Row on the lake\n' >> plans/summer.txt
$ gos v commit --scope shared --comment "Add a row" --date-override 2026-12-01T09:07:00.000
Recorded shared check-in: 145a0ca51e77b9db371e6ec30cd44f43022262e3652594e445f37bf8e26c4b0a
Recorded private check-in: 567666f4158e58cab23a5bdf77a0e78a21276d07f4cc8fd6a2d4a0c695421d5a
User: me (from USER)
$ gos v branch close --date-override 2026-12-01T09:08:00 lake
Saved new control artifact b09fce36ac90035c11fab1bc266c630c26e5979b25f7f8900b9f06161d628b4a (RID 21).
User: me (from USER)
$ gos v update trunk
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 567666f4158e58cab23a5bdf77a0e78a21276d07 2026-12-01 09:07:00 UTC
updated-to:   eda185d3bd014f095defee857f97ce63b04895cc 2026-12-01 09:04:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	private	"notes.txt"
R	shared	"plans/summer.txt"
```

The update to the branch changes no file, because the branch starts at the tip of `trunk`. The private
file `notes.txt` stays. The shared commit on `lake` records two check-ins. The private one follows the
last private check-in and includes the shared one, so the private line is then on `lake`. The update to
`trunk` takes the row out of the plan and keeps `notes.txt`. The next private commit records a private
check-in on `trunk` again.

The [command reference](cli.md#make-a-shared-branch) gives every flag and refusal.

### Tag a version

A tag gives a check-in a name, such as `summer-1`, and may hold a note. `gos v tag add` writes a
private tag, and `--scope shared` writes a public one, as `fossil tag add` does. A private tag never
leaves the repository. `gos v tag list` with a version lists the tags of that check-in, with the
note after `=`. `gos v tag find` lists the check-ins that have a tag, in the format of `gos v log`:

```text
$ gos v tag add --date-override 2026-12-01T09:09:00.000 --scope shared summer-1 trunk "first plan"
User: me (from USER)
$ gos v tag add --date-override 2026-12-01T09:10:00.000 my-pick trunk
User: me (from USER)
$ gos v tag list trunk
branch=trunk
my-pick
summer-1=first plan
trunk
$ gos v tag find my-pick
{"hash":"eda185d3bd014f095defee857f97ce63b04895ccc37b3bd5e2b1fe25d98aff2c","date":"2026-12-01T09:04:00.000","actor":"me","comment":"Publish the summer plan","private":false,"branch":"trunk","tags":["my-pick","summer-1","trunk"]}
```

The name `summer-1` now selects that check-in in every command, such as `gos v update summer-1`.
`commit --tag NAME` tags the new check-in as it records it. `gos v tag cancel NAME VERSION` takes a tag
off a check-in, and writes its record in the scope of the tag. The [command reference](cli.md#tag-a-check-in)
gives every flag and refusal.

### Give one name in both scopes

A private name may be the same as a public one, so a name that a teammate publishes never clashes with
your private work. A plain name then selects nothing, and the refusal shows the two names that work.
`private:NAME` names the private check-in, and `shared:NAME` the public one. Tag the tip of `trip` with
a private `summer-1`, and read the notes of each:

```text
$ gos v tag add --date-override 2026-12-01T09:11:00.000 summer-1 trip
User: me (from USER)
$ gos v cat -r summer-1 --path notes.txt  # exit status 1
the name "summer-1" is a private name and a shared name; give private:summer-1 or shared:summer-1
$ gos v cat -r private:summer-1 --path notes.txt
Buy milk
Buy bread
Pack for the trip
$ gos v cat -r shared:summer-1 --path notes.txt  # exit status 1
file notes.txt does not exist in check-in shared:summer-1
```

The shared check-in `shared:summer-1` holds no `notes.txt`, because that file is private. Gossil
refuses to create a name with a colon, so the start of a name never reads as a prefix such as `private:`.

## Share files with a team

Gossil cannot sync yet, so stock Fossil 2.29 carries the shared check-ins to your team. The commands
below need `fossil` on your `PATH`.
[Use Gossil with stock Fossil](fossil.md) lists the stock Fossil command lines that were tested on the
Gossil repository file.

Do not run stock `fossil server` or `fossil ui` on the Gossil repository file. A stock Fossil server
gives each private check-in, file and issue to any reader who asks for it by its hash. A
`fossil clone --private` copies them too. So never serve the Gossil repository file. Share a separate
stock clone instead:

1. Make a stock clone of the repository. A stock clone gets only the shared check-ins, the public tags
   and the public records of a close.
2. Run `fossil remote off` on the clone, so that the clone does not name the Gossil repository file as
   its remote.
3. Serve the clone with `fossil server ~/demo/team.fossil`, or push it to the server of your team.

```text
$ fossil clone ~/demo/demo.gossil ~/demo/team.fossil
Repository cloned into ~/demo/team.fossil
Rebuilding repository meta-data...
  100.0% complete...
Extra delta compression... none found
Vacuuming the database...
project-id: 03cbe52b7d11651dee784450129e73bcd9a2637a
server-id:  44982d64ce1fde56cb29c8e8255f4e244da6f06e
admin-user: me (password is "BxLeUQp3bd")
$ fossil remote off -R ~/demo/team.fossil
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:09:00 [c3b97d4228] Edit [eda185d3bd014f09|eda185d3bd]: Add tag "summer-1" with note "first plan". (user: me)
09:08:00 [b09fce36ac] Edit [145a0ca51e77b9db|145a0ca51e]: Mark "Closed". (user: me)
09:07:00 [145a0ca51e] Add a row (user: me tags: lake)
09:06:00 [0061453170] Create new branch named "lake" (user: me tags: lake)
09:04:00 [eda185d3bd] Publish the summer plan (user: me tags: summer-1, trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (7) +++
$ fossil ls -R ~/demo/team.fossil -r trunk
plans/summer.txt
README.md
$ fossil branch list -a -R ~/demo/team.fossil
   lake
   trunk
```

The clone holds the shared check-ins of `trunk` and `lake`, the empty check-in of `gos v init`, the
public tag `summer-1` and the record of the close of `lake`. It holds no private check-in, no private
branch and no private tag. Its files are the shared files, and not `notes.txt`.

Do not skip step 2. A clone keeps the file that it came from as its remote, and Fossil has autosync on
by default. So a `fossil commit` in a checkout of the clone pushes its check-in back into the Gossil
repository file. Gossil reads such a check-in as a public check-in of your team, and the section
[public artifacts that stock Fossil adds](#public-artifacts-that-stock-fossil-adds) says what it
accepts. But a push back can by mistake send a check-in that Gossil refuses. Before you make
the clone, run `gos v backup`, as the section [back up the repository](#back-up-the-repository) shows.

Do not run `fossil all` on a computer that opened the Gossil repository file with stock Fossil. A
`fossil open` or a `fossil info` of the file adds it to the list of `fossil all list`. A later
`fossil all rebuild` rebuilds the file and drops the tables of Gossil. Each `gos` command then refuses
the file.

`fossil settings autosync off -R ~/demo/team.fossil` also stops the push of each commit. But the clone
still names the Gossil repository file, so a later `fossil sync` still pushes to it. A teammate who
clones from the server of your team gets that server as the remote. So the commits of the teammate never
reach your Gossil repository file.

After each later shared commit, push the new shared check-ins from the Gossil repository file to the
clone. With `--once`, the Gossil repository file does not store the clone as its remote:

```text
$ printf 'Swim in the lake\n' >> plans/summer.txt
$ gos v commit --scope shared --comment "Add a swim" --date-override 2026-12-01T09:12:00.000
Recorded shared check-in: 9d7b4797fda11a4bc0a0b86730ff4acc2d46c040ac33ea3baee1b97692d83d11
Recorded private check-in: f1724e8c576487c2cc6f6d3f136943433ff62dd5f310ed7d32b029eec7e089bc
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/demo.gossil --once
Round-trips: 1   Artifacts sent: 11  received: 0
Push done, wire bytes sent: 1353  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:12:00 [9d7b4797fd] Add a swim (user: me tags: trunk)
09:09:00 [c3b97d4228] Edit [eda185d3bd014f09|eda185d3bd]: Add tag "summer-1" with note "first plan". (user: me)
09:08:00 [b09fce36ac] Edit [145a0ca51e77b9db|145a0ca51e]: Mark "Closed". (user: me)
09:07:00 [145a0ca51e] Add a row (user: me tags: lake)
09:06:00 [0061453170] Create new branch named "lake" (user: me tags: lake)
09:04:00 [eda185d3bd] *BRANCH* Publish the summer plan (user: me tags: summer-1, trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (8) +++
```

## Lock the repository on a server

On a server or an agent host, lock the Gossil repository file, so that stock Fossil refuses it. Each
stock command that opens the file as a repository then exits with `not a valid repository` and changes
nothing. Stock Fossil cannot serve, read, clone, sync or rebuild the file. These commands lock the file
and unlock it again:

```sh
gos v lock --repository ~/demo/demo.gossil
gos v unlock --repository ~/demo/demo.gossil
```

Both commands need only the repository, and no checkout. A new repository is unlocked, and `gos v info`
prints the state in its line `fossil-lock`.

A backup keeps the lock state of the repository, and a restore keeps the lock state that the
repository has, so a locked server stays locked. If you share files through a stock clone, as the
section above shows, leave the file unlocked on your own computer. Stock Fossil cannot clone a locked
file, push to it or pull from it. The lock does not stop `sqlite3`, a copy of the file, or a stock
command that takes the file as a plain path, such as `fossil uv add FILE`.
[Use Gossil with stock Fossil](fossil.md#lock-the-gossil-file-on-a-server-or-an-agent-host) gives
the details.

## Work in several checkouts

One repository can have several checkouts, as in Fossil. Run `gos v open` with a new
`--checkout ID` and `--root` in an empty folder. The new checkout gets the files of the tip of `trunk`,
or of the version that you name after the options. It gets no private file, unless that version is a
private check-in. Each checkout has its own files, version, pending
changes, undo and update journal, so a command in one checkout changes nothing in another.

When two checkouts commit on the same line, the second commit is refused as `would fork`, as in two
Fossil checkouts. Run `gos v update` in the checkout that is behind, then commit again. `gos v close` removes a checkout
and keeps its files. The [command reference](cli.md#close-a-checkout) gives the rules of close, and of a
checkout folder or a repository file that has moved.

## Public artifacts that stock Fossil adds

Stock Fossil can add public artifacts to the Gossil repository file. A stock artifact is an artifact that
stock Fossil wrote and Gossil did not. It arrives in a push back from a stock clone, or in a pull from a
stock clone with `fossil pull -R`. A stock command on the file, such as `fossil commit` or
`fossil tag add`, also adds one. Gossil accepts each of these stock artifacts as public history:

- a check-in on `trunk` or on a shared branch, also a merge, a rename or a cherry-pick, except a
  merge that renames a file or uses `--integrate`
- a new branch from `fossil branch new` or `fossil commit --branch`
- a tag of a public check-in, the first check-in of the repository too
- a close or a reopen of a public check-in other than the tip of `trunk`
- `fossil amend` of the comment or the user of a public check-in other than the first check-in of
  the repository. Gossil refuses such an amend of the first check-in, and `gos v verify` then says
  `root event differs from canonical bytes`.
- a wiki page and an unversioned file
- a link such as `[1234abcd]` in the comment of a stock check-in or in a wiki page

The read commands show a stock check-in on its branch, the same as a public check-in of Gossil.
`gos v verify` proves the stock artifacts with the rest of the history.

The first `gos` command that writes after stock artifacts arrive runs the same proof as `gos v verify`
on every artifact that arrived. So a write accepts exactly what `gos v verify` accepts of them. When the proof refuses the file, the write
refuses to run, and no `gos` commit is made beside the stock artifacts. Until a write accepts them, each
read prints this note on standard error, and goes on:

```
NOTE: stock Fossil added artifacts since the last write of Gossil. The next gos write admits them as gos v verify does, or refuses them; run gos v verify to check them now.
```

Some stock commands rewrite rows of the repository file in place, and add no artifact and no receive
record. A write checks only what arrived after the mark that the last write stored, so it does not
see such a rewrite. `gos v verify` sees each one. Gossil accepts the rows of these commands:

- `fossil configuration pull ticket`, `fossil configuration import` of the ticket settings, the
  ticket setup page and `fossil test-ticket-rebuild` rebuild the tickets. Gossil accepts the rebuild
  with the ticket settings that Gossil wrote. The rebuild numbers the tickets again and writes the
  date of each ticket event again.
- `fossil test-crosslink` writes the date of each event again.

Fossil prints a date into its SQL with 17 digits, and SQLite keeps 16 of them. So the stored date can
change in its last digit. `gos v verify` and each write treat a date within a millisecond of the date
of its artifact as the same date.

`gos v verify` refuses the rows of two rewrites, but a write does not see them and goes on:

- A rebuild after a change of the ticket setting `ticket-title-expr` or `ticket-status-column`, by
  `fossil configuration pull ticket` or the setup page. The rebuild then writes another comment for
  each ticket event.
- An erase of an older artifact by the debug command `fossil test-content-erase`. When it erases the
  newest artifact, each command refuses the file and names that command.

A write finds such a change only when stock artifacts next arrive, because only then does it run the
full proof of `verify`. That proof took 5.2 s on a file of 4,160 check-ins in a release build, so a
write does not run it each time.

Do not change the ticket settings of the Gossil repository file, and do not run
`fossil test-content-erase` on it. If `verify` refuses the file, restore a backup that `verify`
accepts with `gos v backup --restore`. The restore loses each `gos` change that you made after that
backup, so make each of them again.

Later writes compare one stored mark, and do not run the proof again until more stock artifacts arrive.

When a stock check-in moves the tip of the branch of your checkout, `gos v status` says so:

```
NOTE: stock Fossil moved trunk to 3f0c... (by ann, 2026-12-02 09:00:00). Run gos v update to move the checkout there.
```

Run `gos v update`. It moves the checkout to the new tip and keeps your private files, as an update to
any shared check-in does. When the repository has several checkouts, `gos v status` gives this note in
each of them, so run `gos v update` in each. `gos v commit` refuses a commit before the update with `would fork`, because
the commit would start a second line beside the stock tip. The message names the stock check-in, its user and its
date.

If you have an edit in a file that the stock check-in changed, the update refuses it. Copy the file
aside. Then run `gos v revert`, run `gos v update`, and make the edit again in the new version of the file.

The update refuses a path that the new tip holds as a shared file while your checkout keeps it as a
private file. The message names each path, and the update writes nothing. Remove the private file from the private
line with `gos v rm` and a commit, and move the file aside. Then run `gos v update` again.

Gossil has no merge yet. When a stock clone pushes a check-in whose parent is not the tip, the branch
gets a second open leaf, and `gos v status` prints a warning. Stock commits can both move the tip on
and fork it. Then status prints a note for the first leaf that follows your version, and a warning for each
other leaf. Merge the two leaves in a stock clone with
`fossil merge` and `fossil commit`, and push the merge back. Gossil then reads the merge, and
`gos v update` moves to it.

Gossil refuses six kinds of stock artifact, because each one shows private data or breaks the line of
private work:

- a public artifact that names a private check-in or a private file, which stock `fossil branch close`
  and `fossil branch reopen` of a private branch write
- a public ticket change that names the ticket ID of a private task or project, which stock
  `fossil ticket change` writes
- a public cancel of a private tag, which stock `fossil tag cancel` of a private tag writes. Stock
  `fossil branch new` from a check-in with a private tag writes one too, because its new check-in
  cancels each tag of its basis. Start a branch from such a check-in with `gos v branch new`. A clone
  would get the name of the tag. Gossil accepts the cancel of a tag name that a public check-in or
  another public control artifact adds, because that name is not private. It also accepts a public
  `fossil tag add` of a name that a private tag also has, because you chose to publish that name.
- a public attachment on a private task or project, which the web pages of stock Fossil write, and
  whose A card holds the ticket ID
- a public check-in on a branch whose name starts with `gossil-private/`
- a stock check-in that makes public the bytes of a private file that Gossil did not publish, or a
  private artifact, such as a private tag, task or file, that `fossil publish` made public

A stock check-in can hold a file whose bytes equal those of a private file, such as an empty
`__init__.py`. Gossil accepts an empty file in any stock check-in, because empty bytes show no private
data. It refuses other equal bytes, whether they came by a push, a pull or a stock commit in the
repository file. Fossil makes public each file that a public check-in names, even when the sender held
only the hash of the file. So the repository file cannot show that the bytes came from outside.

To share such bytes, publish the file with `gos v scope` and a shared commit first. Gossil then
accepts a stock check-in of the same bytes.

A read command still shows the rest of the history. The exception is a stock check-in whose Q card, the
card of a cherry-pick, names a private check-in. A read such as `gos v timeline` refuses it with status 1.
A read also refuses after `fossil publish` of the private tip of a checkout, because the head of that
checkout is then no longer private. Its message names an artifact that the publish made public.

`gos v verify` refuses a file that holds such an artifact. Each command that writes, such as a commit, an
update, a revert, an add or `gos i task create`, refuses the file too, wherever the artifact is in the
history. Both use the same rule, so a write
never goes on beside an artifact that `verify` refuses for showing private data.

The message names the artifact by its hash, and gives the recovery. For a check-in, it also names the
user and the date. For an artifact that shows private data, the message starts the recovery with
`Do not push this file`, because a push would send that data to the clone. The recovery has these steps:

1. Restore the backup of the Gossil repository file with
   `gos v backup --repository REPO --restore BACKUP`. This build has no command that removes a stock
   artifact from the file, so the backup is the only way back.
2. A stock clone that holds the artifact sends it again on its next push. So in that clone, run
   `fossil purge checkins HASH` for a check-in, or `fossil purge artifacts HASH` for another artifact.
3. Make the change again with a `gos` command. Use `gos v branch close` or `gos v branch reopen` for a
   private branch, or `gos v scope` and a shared commit to publish a file. Change a task only with
   `gos i`.

Gossil also refuses a stock artifact that it does not read yet. `gos v verify` and each command that
writes refuse it alike. The message names the artifacts that stock Fossil added since the last `gos`
write. No `gos` write ran beside them, so a restore of the backup from before they arrived loses no
`gos` work.

Follow the recovery that the message gives. Some messages name the backup from before the push or the
stock command. Others ask for a backup that `gos v verify` accepts. In both cases, restore the
backup with `gos v backup --restore`.

If `verify` refuses that backup too, a stock command such as `fossil test-content-erase` changed the
file in place before they arrived. Then
take an older backup, and make again each `gos` change that you made after it. In the stock clone that
sent them, purge them with `fossil purge`, or keep them there.

Examples of such artifacts are a technote, a forum post, a merge that renames a file, a merge with
`--integrate`, a check-in from `fossil commit --delta` and a branch color. Other examples are a propagating tag from `fossil tag add
--propagate` or `fossil amend --branch`, and a control artifact that sets another tag, such as one of
`fossil amend --date`. Gossil also refuses a cancel of `trunk`, a raw `closed` tag and a private
check-in that stock Fossil writes. It refuses a close of the tip of `trunk`, which Gossil never writes, and a stock
check-in with the same date as its parent. Gossil cannot read the files of a check-in from `fossil commit --delta`, so a read such as
`gos v timeline` refuses it too, with status 1.

`gos v verify` also refuses a version of a wiki page whose P card names a version of another page.
Stock `fossil wiki commit` never writes such a card. The message names the version and gives the same
recovery.

Each command admits a `backlink` row from a link in a stock check-in or a wiki page. Each command
refuses any other `backlink` row, such as the rows that a stock `fossil configuration import` of the
ticket settings writes from the text of a ticket. The message is
`unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes`.
Restore the backup of the Gossil repository file with `gos v backup --restore`.

## Features that Gossil lacks

Gossil has no renames or merges, and no propagating tags. It has no command `ls`, `annotate`, `blame`,
`finfo`, `extras` or `clean`. It reads the renames and merges that stock
Fossil writes. It cannot sync, so it cannot send check-ins to another repository. A stock `fossil push` or
`fossil clone` sends the shared check-ins, as the section
[share files with a team](#share-files-with-a-team) shows.

An update cannot keep an edit. To keep an edit and still move to another version, commit it first. The
[command reference](cli.md) gives every flag of each command, and [issues](issues.md) shows how to
track the tasks of a project in the same repository.
