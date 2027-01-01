# Keep versions of your files

Gossil keeps the versions of the files in one folder, so that you can go back to any version you
recorded. This page is for a person who has never used Gossil. It starts with an empty folder. Then it
records two versions of a small file, goes back to the first version and returns to the newest one.
After that, it drops an edit that you do not want, and brings the edit back. Last, it records public
check-ins on `trunk`, works on branches and tags, removes a secret from a private branch, and shares
the public check-ins with a team.

The command is `gos`. Every command on this page is in its group `v`, short for `vcs`, as in
`gos v status`. Gossil follows Fossil, a version control program, and a Gossil repository is a file
that stock Fossil 2.29 can read.

## Words on this page

- **Repository.** One SQLite file that holds every recorded version.
- **Working copy.** The folder where you edit the working files. Fossil and the `gos` commands call it a
  checkout, and each one has a name, such as `work`.
- **Check-in.** One recorded version of the working files. A hash of 64 hexadecimal digits names it.
- **Branch.** A chain of commits with a name. Each working copy is on one branch. `trunk` is shared, and
  a new branch is private unless you share it.
- **Tip.** The newest check-in of the repository.
- **Edit.** A change that is not recorded yet, such as a changed working file.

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
project-id: ab042706da8aa5bfb662a523ba8eb25ca3b49fc4
server-id:  a08965d75a4a20fe792808de43beb6f687891be8
admin-user: me (initial remote-access password is "8jU2H3dKEv")
$ cd ~/demo/work
$ gos v open --repository ~/demo/demo.gossil --checkout work --root ~/demo/work
Opened checkout work at ~/demo/work (repository ab042706da8aa5bfb662a523ba8eb25ca3b49fc4, head 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753)
```

`gos v init` records an empty check-in, which every later check-in follows. `admin-user` is your
user name. The repository also has a password for remote access, which Gossil does not use yet.

`gos v open` writes the file `.gossil/checkout.json`, which names the repository and the checkout. Each
later command that runs in the checkout folder, or in a folder below it, reads that file, as Fossil reads
its file `.fslckout`. Each path is relative to the current folder, and `gos v status` prints each path
from the current folder, as `fossil status` does. `--repository` and `--checkout` also work, and each
one must name what the file names. Outside a checkout, a command stops and names `gos v open`.

## Record the first version

Write two working files. Then add them and commit them. In `gos v add`, `--path .` adds every working
file below the folder of the working copy. It does so as long as the head check-in holds no working file
and `rm` marks no path. Later, on a shared branch, it adds new working files only below the folders that the
working copy tracks, as the section [keep the files of agents private](#keep-the-files-of-agents-private) says.

A new working copy is on `trunk`, the shared branch, and a stock Fossil clone gets each check-in of
`trunk`. These notes are yours, so start a private branch with them. `gos v commit --branch NAME` records
the first check-in of a new private branch, as `fossil commit --private --branch NAME` does. The working
copy is then on that branch, and each later commit adds a check-in to it:

```text
$ printf 'Buy milk\n' > notes.txt
$ mkdir plans
$ printf 'Paint the fence\n' > plans/summer.txt
$ gos v add --path .
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"notes.txt"
A	"plans/summer.txt"
$ gos v commit --branch notes --comment "Start the notes" --date-override 2026-12-01T09:01:00
Recorded private check-in: 8aedc452c0b7b0072e8db643253eb368f71d555ef5100a458109278a119f6313
User: me (from USER)
```

`gos v commit` records every changed tracked working file, as `fossil commit` with no file name does,
and `--comment` says what the check-in changes.

Without `--user`, the commit takes the default user, in the order of Fossil:

1. The default of the checkout, which `gos v user default NAME` sets.
2. The default of the repository, which `fossil user default -R REPO NAME` sets.
3. The first of the environment variables `GOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME` that names
   a user of the repository. `GOSSIL_USER` takes the place of `FOSSIL_USER`.

The commit then prints the user and where it came from
on its last line, so that you see the name that the history keeps.

`--date-override` gives the date of the check-in, in UTC. Each check-in must have a later date than
every check-in of the repository, on any branch. This page gives fixed dates, so
that its output stays the same in each run. In your own work, leave out `--date-override`, and each
command takes the time of the clock in UTC, to the millisecond. When another command has already
taken that millisecond, the command takes the next one, so commands that run at once in several
checkouts all pass.

`--date-override` also takes `now`, or a time with an offset from UTC that Gossil converts to UTC, such
as a time that ends in `+05:30`. A date more than one day after the clock also needs `--allow-future`.

## Edit a file and record the second version

Add a line to `notes.txt`. `gos v status` lists each tracked working file with its state. `E` marks
the edited working file, and `R` marks one that is the same as in the last check-in:

```text
$ printf 'Buy bread\n' >> notes.txt
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	"notes.txt"
R	"plans/summer.txt"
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
$ gos v commit --comment "Add bread" --date-override 2026-12-01T09:02:00
Recorded private check-in: aa137a9eab8813ffaace59f8db64c0d28b80f8f8c521e1ae6c9e049047ea381b
User: me (from USER)
```

`gos v log` prints one line of JSON for each check-in, the newest first:

```text
$ gos v log
{"hash":"aa137a9eab8813ffaace59f8db64c0d28b80f8f8c521e1ae6c9e049047ea381b","date":"2026-12-01T09:02:00","actor":"me","comment":"Add bread","private":true,"branch":"notes","tags":["notes"],"compartment":"main"}
{"hash":"8aedc452c0b7b0072e8db643253eb368f71d555ef5100a458109278a119f6313","date":"2026-12-01T09:01:00","actor":"me","comment":"Start the notes","private":true,"branch":"notes","tags":["notes"],"compartment":"main"}
{"hash":"71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753","date":"2026-12-01T09:00:00.000","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"],"compartment":"main"}
```

## Go back to the first version

`gos v update VERSION` writes the files of a check-in into the checkout. `prev` names the check-in
before the one that the checkout is at. A hash, or its first digits, names any check-in, for example
`d4f1aa79`. `UPDATE` marks each file that the update wrote:

```text
$ gos v update prev
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: aa137a9eab8813ffaace59f8db64c0d28b80f8f8 2026-12-01 09:02:00 UTC
updated-to:   8aedc452c0b7b0072e8db643253eb368f71d555e 2026-12-01 09:01:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ cat notes.txt
Buy milk
```

A commit at an older version would fork the branch, so Gossil refuses it with `would fork`. The
message says how to keep the edit. Start a private branch with `--branch NAME`, as the section
[keep work on a private branch](#keep-work-on-a-private-branch) shows, or move the edit to the tip.

## Return to the newest version

`gos v update` with no version goes to the newest check-in of the branch of the working copy:

```text
$ gos v update
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: 8aedc452c0b7b0072e8db643253eb368f71d555e 2026-12-01 09:01:00 UTC
updated-to:   aa137a9eab8813ffaace59f8db64c0d28b80f8f8 2026-12-01 09:02:00 UTC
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
E	"notes.txt"
R	"plans/summer.txt"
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
verified: 2 check-ins, 0 issues, 15 tables compared
```

## Back up the repository

The repository file holds every version and every task, so back it up. `gos v backup` makes the copy
that `fossil backup` makes. SQLite copies one snapshot of the file, so a commit of another process can
run at the same time. A plain `cp` of the file while another process writes can give a torn copy,
which mixes two states of the file. Back up the demo repository:

```text
$ gos v backup --repository ~/demo/demo.gossil ~/demo/demo-backup.gossil
Backed up repository ab042706da8aa5bfb662a523ba8eb25ca3b49fc4 to ~/demo/demo-backup.gossil (880640 bytes)
The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.
The backup holds a restore guard: a repository restored or copied from it writes nothing public until gos v backup --restore-done --yes clears the guard.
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
Restored repository ab042706da8aa5bfb662a523ba8eb25ca3b49fc4 at ~/demo/demo.gossil from ~/demo/demo-backup.gossil
The repository from before the restore is in ~/demo/demo.gossil.before-restore-20261209T014433Z; it holds all private data, so remove it once the restore is right
Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !
The restore went back to the path patterns of the backup, which can be older than the ones you had. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository '~/demo/demo.gossil' --restore-done to list the working files that no pattern claims now, keep each private one private, then run it again with --yes to clear the guard
Run gos v verify --repository ~/demo/demo.gossil to prove the history
$ rm ~/demo/demo.gossil.before-restore-*
```

The restore wrote a restore guard. Until you clear it, Gossil writes no public check-in, branch or tag.
List the working files that no path pattern claims now, then clear the guard:

```text
$ gos v backup --repository ~/demo/demo.gossil --restore-done
This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.
Working copy work at '~/demo/work': each working file is claimed by a pattern or recorded as code
Working files to check: 0. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first
The guard stands. When each working file above is right, run gos v backup --repository '~/demo/demo.gossil' --restore-done --yes to clear it
$ gos v backup --repository ~/demo/demo.gossil --restore-done --yes
This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.
Working copy work at '~/demo/work': each working file is claimed by a pattern or recorded as code
Working files to check: 0. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first
Cleared the restore guard. Gossil writes public check-ins, branches and tags again
```

The restore takes the write lock of the repository before it keeps the old file, and holds the lock
to its end. So a commit of another process is in the kept file, or comes after the restore. The
restore writes through SQLite, so the write-ahead log beside the repository stays valid. Do not copy a
backup over the repository with `cp` while that log is there. SQLite would then apply the old
log to the new file. The [command reference](cli.md#back-up-and-restore-a-repository) says what a
restore does to each checkout, and how a checkout binds to a backup at another path.

## Record public check-ins on trunk

The check-ins of `notes` stay in this repository. To publish working files, record them on `trunk`.
`gos v update trunk` moves the working copy to the tip of `trunk`, as `fossil update trunk` does. It
writes the tree of that check-in, so the working files of `notes` leave the folder, and `notes` keeps
them.

Write a readme. To publish the summer plan too, take its bytes from `notes` with `gos v cat`, which
prints a working file of any check-in. Only those bytes become public, and the older versions stay on
`notes`.

A commit on `trunk` writes the same bytes as `fossil commit`. Run it with `--dry-run` first, because a
public check-in cannot be taken back. The dry run lists each working file and the comment that the
check-in would make public, and records nothing:

```text
$ gos v update trunk
REMOVE notes.txt
REMOVE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: aa137a9eab8813ffaace59f8db64c0d28b80f8f8 2026-12-01 09:02:00 UTC
updated-to:   71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ printf '# Demo\n' > README.md
$ mkdir -p plans
$ gos v cat -r notes --path plans/summer.txt > plans/summer.txt
$ gos v add --path README.md --path plans/summer.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"README.md"
A	"plans/summer.txt"
$ gos v commit --comment "Publish the readme and the plan" --date-override 2026-12-01T09:03:00.000 --dry-run
PUBLISH README.md
PUBLISH plans/summer.txt
Public comment: "Publish the readme and the plan"
Dry run, nothing recorded: the commit would record the shared check-in a483ba80f162aeca47b6db9d869f1906ae5bb4ffd388ebe23ba3092ccc2cb745
User: me (from USER)
$ gos v commit --comment "Publish the readme and the plan" --date-override 2026-12-01T09:03:00.000
Recorded shared check-in: a483ba80f162aeca47b6db9d869f1906ae5bb4ffd388ebe23ba3092ccc2cb745
User: me (from USER)
```

If a commit has nothing to record, it records nothing and exits with status 1, as `fossil commit` does.
The section [record a check-in](cli.md#record-a-check-in) of the command reference gives the rules.

## Keep the files of agents private

An agent writes logs, plans and transcripts beside your code. A compartment is a named set of path
patterns for such working files. `gos i init` makes the private compartment `agent`, with the patterns
`.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`. `gos v add` tracks such a working file for its
compartment, and `gos v commit` records it on a private branch of the compartment, beside the code:

```sh
gos v add --path .agents/session.log
gos v commit -m "Log the session"
```

The commit writes a private check-in of the compartment, which names one check-in of the code. When the
code changed too, it first writes the check-in of the code, in the same transaction, and the check-in of
the compartment names it. Otherwise it names the check-in of the code of the working copy, which must be
the newest of its branch. The branch of the check-in is `gossil-compartment/ID/BRANCH`, where `ID` is the
registry ID of the compartment and `BRANCH` the branch of the code. These check-ins are the notes of the
agent, and their branches follow the branches of the code.

`gos v update`, `gos v checkout` and `gos v open` move the code to a version, and each compartment to the
notes of that version. The notes of a version are the newest check-in of the compartment that names the
version, or else the notes of its first parent. A move to a version with no notes removes the working files of the
compartment. Two working copies at one check-in of the code share its notes. So a commit first takes in
each check-in of notes that the other one recorded, and writes its working files.

Over a Git worktree, each compartment keeps one branch `gossil-compartment/ID` for every working copy.
Each check-in there names the Git commit of `HEAD`. When the root of a working copy gained or lost `.git`
after the commit of its notes, each write there refuses and names `gos v close` and `gos v open`. The
[command reference](cli.md#commit-the-working-files-of-a-compartment) gives the rules.

`gos v status`, `diff`, `cat`, `timeline` and `log` read the code and each compartment. Status lists
the working files of each compartment in a group of its own. It says when another working copy
recorded a later check-in of the compartment. `--compartment NAME` reads one compartment, and
`--compartment main` reads the code only:

```sh
gos v status --compartment agent
gos v diff --compartment main
gos v log --compartment agent --format text
```

A version of `diff -r` or `cat -r` may be the hash of a check-in of a compartment. The command then
reads the code at the check-in that it names, and each other compartment at the notes of that check-in.
`timeline --compartment NAME` lists the notes along the code of the working copy, or of `-r VERSION`.
The [command reference](cli.md#read-the-code-and-the-compartments) gives the rules.

`commit`, `revert`, `undo` and `redo` take `--compartment NAME` too, and then act on that part only.
Each other part keeps its working files and their edits:

```sh
gos v commit -m "Log the session" --compartment agent
gos v revert --compartment main
gos v revert -r VERSION --compartment agent
```

`revert -r VERSION --compartment agent` writes the notes of `VERSION` into the working files of `agent`,
and keeps the code and its check-in. The next commit records them on the current branch. In a working
copy with no Git, `update --compartment` and `checkout --compartment` exit with status 69. They name
`cat -r` to look at other notes, and `revert -r` to bring them in. `undo --compartment NAME` takes back
a revert or an update only when it changed that part alone. The [command reference](cli.md#write-one-part) gives the
rules.

Three rules of `gos v add` come from the patterns:

- **The patterns guard add.** A pattern also claims a path when the match differs only in letter case.
  A working file that the working copy already tracks stays tracked, as with the setting `ignore-glob`
  of Fossil, and a commit records its edits on the branch that records it. A commit refuses a pending
  add of the code that a pattern claims. The four patterns of `agent` claim their paths even before
  `gos i init`. Until a compartment holds them, a walk skips such a path, and add refuses a named one.
- **`add .` on a shared branch.** On `trunk` or another shared branch, `gos v add --path .` adds new
  working files only below the top-level folders that the working copy tracks. For each new top-level
  folder or working file, it prints `gos v add --path NAME`, which shares it, and the command
  `gos v compartment edit NAME --add-path PATTERN` or `gos v compartment new NAME --path PATTERN`,
  each of which keeps it private. The line writes NAME from the
  current folder, and the pattern from the root. Add then exits 3. On a private branch, it adds every
  new working file. It does the same when the head check-in holds no working file and `gos v rm` marks
  no path, even after an add of a named working file. That case includes a `trunk` after a commit that
  removed every working file.
- **Over a Git worktree.** When the root of the working copy holds `.git`, add tracks only the paths
  of the private compartments. Git holds the code there, so add refuses each other path, and a commit
  refuses a change of the code.

The patterns of a private compartment stay in your SQLite file, and a clone does not get them. The
[command reference](cli.md#rules-of-add-for-compartments) gives the rules of add.

## Make a compartment

A compartment is a named set of path patterns for the working files of an agent. Make one in a
checkout with a project from `gos i init`, then list the compartments and show the patterns:

```sh
gos v compartment new notes --path 'notes/*' --path '*.plan'
gos v compartment edit notes --add-path 'ideas/*'
gos v compartment list
gos v compartment show notes --paths
```

With no `--path`, `new` takes `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`, less each pattern that
another compartment holds, such as `agent`. `--paths-from FILE` reads the patterns from a working file in
the form of `.gitignore`. Each compartment of `new` is private, so a stock clone holds none of it. Two
compartments may not claim one path, and two names may not differ only in letter case. From then on,
`gos v add` tracks each path that the new patterns claim for the new compartment. The
[command reference](cli.md#make-a-compartment) gives the refusals.

`compartment edit NAME` adds patterns with `--add-path`, removes them with `--remove-path`, or
replaces the list with `--paths-from FILE`. It writes a private change of the ticket of the
compartment, and keeps each rule of `new`. It refuses to take a path from the compartment that tracks
it, because the path would then belong to the code. For the same reason, it refuses to take a path
that a check-in of the compartment holds on any branch. The
[command reference](cli.md#change-the-patterns-of-a-compartment) gives the rules.

## Capture a transcript from outside the working copy

Some agents write their transcripts outside the working copy, for example under `~/.claude/projects/`.
`gos v capture` records such a file or folder in a private check-in of a compartment, at
`.gossil/capture/NAME/`:

```sh
gos v capture --from ~/.claude/projects/hello/session.jsonl --as claude-session
gos v capture --from ~/.claude/projects/hello --as claude --compartment agent
gos v cat --path .gossil/capture/claude-session/session.jsonl
gos v capture list
gos v capture export --as claude --to ~/claude-read-back
```

When only one compartment can take a capture, such as `agent`, `--compartment` may be left out. A
second capture of the same NAME records the new bytes on top of the last capture. So a transcript that
grows stores a small delta.

As a commit of notes does, a capture names the check-in of the code of the working copy. That check-in
must be the newest of its branch. A capture writes no working file, and status, diff, update and revert
never show a captured path as a working file. `cat` reads it, and `gos v purge files` removes it. The
[command reference](cli.md#capture-a-file-from-outside-the-working-copy) gives the rules.

`gos v capture list` names each capture, and `gos v capture export` writes every file of one capture
into a new folder outside each working copy. That folder holds private bytes, and no `gos`
command tracks or purges it. The [command reference](cli.md#read-a-capture-back) gives the rules of
export.

## Register the Git repository of your code

Your code can stay in Git while Gossil holds the traces of your agents and your tasks. Gossil then
keeps a source registry, with one entry for each Git repository of the project. Register the Git
worktree from a checkout with a project from `gos i init`:

```sh
gos v source add --backend git --path .
gos v source list
```

`source add` reads the Git repository and writes nothing into it. It prints the registry ID of the
entry. Then it prints the lines to add to `.git/info/exclude`, so that Git does not see the files of
Gossil and the working files that the compartments claim. Do not add them to `.gitignore`, which Git
commits. A new entry is private, so a stock clone does not get it. The
[command reference](cli.md#register-a-git-repository) gives the refusals.

A location of an entry is a folder of this machine that holds a worktree of its Git
repository. `source add` writes the first location, and a linked worktree from `git worktree add` gets a
location of its own:

```sh
gos v source locate REG_ID --path ../hello-two
gos v source forget REG_ID --path ../hello-two
```

`locate` refuses a worktree of another Git repository before any write. Each location has its own
current change, and each `gos v change` command takes the location of the current folder. `forget`
keeps the entry and every record. Locations are local to this machine, so no clone gets them. The
[command reference](cli.md#add-or-forget-a-location-of-an-entry) gives the options and the refusals.

To let a stock clone know the Git repository by its registry ID, publish the entry:

```sh
gos v source publish REG_ID --dry-run
gos v source publish REG_ID
```

The dry run lists each artifact and field that would become public, and writes nothing. The publish
makes public the ticket of the entry, the payload of its declaration and the attachment that carries
it, so a clone, a pull or a push carries them. Each location, change, point and task stays private. No
command makes the entry private again. The [command reference](cli.md#publish-an-entry) gives the
table of what becomes public and the refusals.

`gos v change start` then names the change of a task with the repository as its source, as the
[command reference](cli.md#start-the-change-of-a-task) says. When the work is committed to Git,
`gos v change bind --commit OID` binds the commit to the change, as the
[command reference](cli.md#bind-a-git-commit-to-a-change) says. It writes a private point. The point names
the commit, the check-in of each compartment that the working copy shows, and the state of each task of
the change. In a working copy whose root holds `.git`, `gos v add` takes only the paths of the private
compartments, because Git holds the code there.

To bind each commit as you make it, run `gos v change hooks install --hook post-commit`. Git then runs
`gos v change bind --head` after each `git commit`. That command first commits the working files of the
compartments, new ones included, with the comment `Snapshot at Git commit OID`. Then it binds the commit
that `HEAD` names, so the point shows those working files as they were at the commit. The hook never
makes `git commit` fail. The [command reference](cli.md#install-the-post-commit-hook) gives the rules
of the install, and [the section on `--head`](cli.md#bind-head-after-a-snapshot-of-the-compartments)
gives the rules of the snapshot.

`gos v change show --at git:OID` leads back from a commit to each point that names it. `--at` also
takes `checkin:HASH` and `task:ID`. The address of a point, such as `point:06cbbd6dd4`, is a version name.

`gos v cat -r point:06cbbd6dd4 --path .agents/plan.md` prints a trace as it was at the commit, and
`update` moves one compartment to the check-in of the point. `revert` takes no point. In a working
copy with no Git, give the hash of a check-in C of `agent` that the point names, as in
`gos v revert -r HASH --compartment agent`. That revert writes each tracked working file of `agent`
that the C holds, as it is in that C. The [command reference](cli.md#read-the-work-at-a-point) gives
the rules.

`gos v change link CHANGE --checkin NAME:HASH` writes a point by hand. Its members are check-ins of the
code or of a compartment, versions of the change and the state of a task. `gos v change unlink
point:PREFIX` withdraws a point. The history keeps a withdrawn point, and `change show` lists it
separately. `show --at` and `point:PREFIX` leave it out. The
[command reference](cli.md#link-a-point-by-hand) gives the rules.

`gos v change describe CHANGE --title TEXT -m TEXT` sets the title and the description of a change, as
a private ticket change. `gos v change new` makes a change with no task, and makes it the
current change. The [command reference](cli.md#describe-a-change) gives the rules.

When the work is finished, `gos v change done CHANGE` writes the final done mark of the change. With a version, it also
writes an `implements` link to each task of the change. It closes no task. It clears the current
change, and `task:ID` then names no change. The [command reference](cli.md#mark-a-change-done) gives
the rules.

## Tie a commit to its change

In a working copy without Git, Gossil holds the code. There `gos v change start task:ID` names a change
whose source is the working copy itself, and makes it the current change. Each `gos v commit` of that
working copy then writes a private version and a private point of the change, in the transaction of its
check-ins:

```sh
gos v change start task:ID
gos v commit -m "Greet the names"
gos v change show task:ID
```

The version names the check-in of the code that the commit wrote. The point names the version, that
check-in, the check-in of each compartment that the working copy shows, and the state of each task of
the change. `--change CHANGE` or `--change task:ID` names another change. A clone gets the check-in, and
nothing of the change. `gos v change show --at checkin:HASH` leads back from the check-in to the point,
and `point:PREFIX` reads the code of the point. The
[command reference](cli.md#commit-the-code-with-its-change) gives the rules.

## Work on a branch

A branch is a chain of commits with a name. Gossil has two kinds. A private branch keeps work in
progress, and no clone gets it. A shared branch is a public chain of commits beside `trunk`, the same as
a branch of `fossil branch new`. A tag names one check-in. A new branch or tag is private unless you give
`--scope shared`.

### List the branches

`gos v branch list` lists the branches, as `fossil branch list` does. A `#` marks a private branch,
and a branch with no `#` is shared. A `*` marks the branch of the working copy. `gos v branch current`
prints the branch of the working copy:

```text
$ gos v branch list
#  notes
 * trunk
$ gos v branch current
trunk
```

Each command that takes a version also takes a branch or tag name, such as `trunk` or `notes`. A name
selects the newest check-in that has it.

### Keep work on a private branch

A private branch keeps a chain of commits apart from `trunk`, so no clone and no push gets any of it,
except the `shun` rows of a purge, as [Remove a secret](#remove-a-secret-from-a-private-branch) says.
Each of its check-ins has one parent, as in `fossil commit --private`. Its first check-in names the
check-in that it starts from, which may be on any branch.

Go to the first check-in of `notes`, and edit the notes there. A commit would fork `notes`, so Gossil
refuses it and changes nothing. `--branch NAME` starts a new private branch from the check-in of the
working copy:

```text
$ gos v update notes
REMOVE README.md
ADD notes.txt
-------------------------------------------------------------------------------
updated-from: a483ba80f162aeca47b6db9d869f1906ae5bb4ff 2026-12-01 09:03:00 UTC
updated-to:   aa137a9eab8813ffaace59f8db64c0d28b80f8f8 2026-12-01 09:02:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v update prev
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: aa137a9eab8813ffaace59f8db64c0d28b80f8f8 2026-12-01 09:02:00 UTC
updated-to:   8aedc452c0b7b0072e8db643253eb368f71d555e 2026-12-01 09:01:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Pack for the trip\n' >> notes.txt
$ gos v commit --comment "Plan a trip" --date-override 2026-12-01T09:04:10  # exit status 1
would fork: the working copy is at 8aedc452c0b7b0072e8db643253eb368f71d555ef5100a458109278a119f6313, and the tip of its private branch "notes" is aa137a9eab8813ffaace59f8db64c0d28b80f8f8c521e1ae6c9e049047ea381b. Each chain of commits needs a name: commit with --branch NAME to start a new branch here. Or run gos v update to move to the tip, then commit. To keep an edit made here, copy the working file aside, drop the edit with gos v revert --path PATH, update, and make the edit again in the new version of the working file, instead of copying your copy back, which would undo each change of the new tip. Then commit.
$ gos v commit --comment "Plan a trip" --date-override 2026-12-01T09:04:10 --branch trip
Recorded private check-in: 6b2b03f97618a9788719093603fbefa65b01468e2176329af0322ff382ecd3f8
User: me (from USER)
$ gos v branch list
#  notes
#* trip
   trunk
```

A later commit needs no `--branch`, because the working copy is on `trip`:

```text
$ printf 'Swim in the sea\n' >> plans/summer.txt
$ gos v commit --comment "Swim on the trip" --date-override 2026-12-01T09:04:20
Recorded private check-in: 52046d7902d2c65abd72aa9e96410bba9a49192ac7d8eb72305f6989654fb0a5
User: me (from USER)
$ gos v branch current
trip
```

`gos v branch close` marks the branch closed, with a private record, and Gossil refuses a commit on a
closed branch. `gos v branch reopen` takes the mark back. `gos v update` with no version stays on the
branch, and the name of another branch moves the working copy there:

```text
$ gos v update trunk
ADD README.md
REMOVE notes.txt
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 52046d7902d2c65abd72aa9e96410bba9a49192a 2026-12-01 09:04:20 UTC
updated-to:   a483ba80f162aeca47b6db9d869f1906ae5bb4ff 2026-12-01 09:03:00 UTC
changes:      3 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v branch close --date-override 2026-12-01T09:04:30 trip
Saved new control artifact 6ed5ac155809b1884cd80f7bef59081f05bd4a64c86ba7b60b90bd5aa3e0aa53 (RID 13).
User: me (from USER)
$ gos v branch list --all
#  notes
#  trip
 * trunk
```

`gos v branch new NAME BASIS` starts a branch at the check-in BASIS without a commit, and leaves the
working copy where it is. The [command reference](cli.md#make-a-private-branch) gives every flag and
refusal.

### Share a branch

A shared branch is a public chain of commits beside `trunk`. `gos v branch new NAME BASIS --scope shared`
starts one from a public check-in, as `fossil branch new` does, and `commit --branch NAME --scope shared`
starts one with a commit. Run `gos v branch new` with `--dry-run` first, because you cannot take back a
public name. The dry run prints `PUBLISH branch NAME` and records nothing.

A commit on the branch is public, as on `trunk`. `gos v branch close` writes a public record of the
close, as Fossil does. `gos v update trunk` then goes back to `trunk`:

```text
$ gos v branch new --date-override 2026-12-01T09:06:00.000 --scope shared --dry-run lake trunk
PUBLISH branch lake
New branch: 1361b32453f7f93b117b9a28deaa6162530a2ad996fa8c17f044588cbea64cfa
Dry-run mode: rolling back the new branch.
User: me (from USER)
$ gos v branch new --date-override 2026-12-01T09:06:00.000 --scope shared lake trunk
New branch: 1361b32453f7f93b117b9a28deaa6162530a2ad996fa8c17f044588cbea64cfa
User: me (from USER)
$ gos v update lake
-------------------------------------------------------------------------------
checkout:     1361b32453f7f93b117b9a28deaa6162530a2ad9 2026-12-01 09:06:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Row on the lake\n' >> plans/summer.txt
$ gos v commit --comment "Add a row" --date-override 2026-12-01T09:07:00.000
Recorded shared check-in: dc6c72786c4b30c64b8fb6a32c740ad69094eb5c94f04446f48652c9098f5609
User: me (from USER)
$ gos v branch close --date-override 2026-12-01T09:08:00 lake
Saved new control artifact f19aadf80a98a48fcbb0124135c4ee0b7718bcc62c7cb8cee2e3aa42f52ce598 (RID 17).
User: me (from USER)
$ gos v update trunk
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: dc6c72786c4b30c64b8fb6a32c740ad69094eb5c 2026-12-01 09:07:00 UTC
updated-to:   a483ba80f162aeca47b6db9d869f1906ae5bb4ff 2026-12-01 09:03:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"README.md"
R	"plans/summer.txt"
```

The update to the branch changes no working file, because the branch starts at the tip of `trunk`. The
update to `trunk` takes the row out of the plan.

Gossil records that `lake` is shared in the SQLite file. `branch new --scope shared` and
`commit --branch NAME --scope shared` write the row `gossil-branch:NAME` of Fossil's table `config`,
with the value `shared`, in the same write as the check-in. A dry run writes no row. `trunk` is shared
with no row. Each other branch that Gossil makes is private unless it has the row.

`gos v verify` and each write refuse a row whose branch holds a private check-in, and name the branch.
So a shared branch cannot take the name of a closed private branch, and a private branch cannot take
the name of a closed shared branch that has the row. Such a command writes nothing.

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
{"hash":"a483ba80f162aeca47b6db9d869f1906ae5bb4ffd388ebe23ba3092ccc2cb745","date":"2026-12-01T09:03:00.000","actor":"me","comment":"Publish the readme and the plan","private":false,"branch":"trunk","tags":["my-pick","summer-1","trunk"],"compartment":"main"}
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
Pack for the trip
$ gos v cat -r shared:summer-1 --path notes.txt  # exit status 1
file notes.txt does not exist in check-in shared:summer-1
```

The public check-in `shared:summer-1` holds no `notes.txt`, because only private branches hold it. Gossil
refuses to create a name with a colon, so the start of a name never reads as a prefix such as `private:`.

### Land a private branch on trunk

When the work of a private branch is done, `gos v land BRANCH` copies the tree of the tip of the branch
into one new public check-in on `trunk`, whose one parent is the tip of `trunk`. So a clone gets the
code of the branch, and not its check-ins, their comments or its name. The land moves no working copy, and
`gos v update trunk` then takes a working copy to the new check-in. `--dry-run` prints a `PUBLISH PATH`
line for each path whose hash differs from the hash of that path at the tip of `trunk`. A branch lands once,
because it then no longer starts at the tip of `trunk`.

The branch must start at the tip of `trunk`, because this build cannot merge. The land also brings the
notes. When the notes of a compartment differ between the two tips, the land writes one private check-in
of them. That check-in names the new check-in on `trunk`, and holds the notes of the tip of the branch.

Sometimes the notes of `trunk` changed after the branch started, and the branch does not hold that
change. The land then refuses with status 1. The refusal names each path of that change, and the command
that copies the change to the branch.

The land also refuses each top-level folder or working file that the tip of `trunk` does not hold. The rule
follows `gos v add` of `.` on `trunk`, which holds such a name back. The refusal gives the steps to land
the branch without the name and then add the name on `trunk`.

The land also refuses each new path that `gos v add` of `.` on `trunk` leaves out, for example a name
that begins with a dot or a path that `ignore-glob` or `clean-glob` matches. Its refusal gives the steps
to add such a path by name on `trunk`. The land refuses a name that Fossil reserves, the name of a
copy of `gos v backup` and a folder `.gossil` too. A named add refuses those as well, so the refusal
gives no add for them. The
[command reference](cli.md#land-a-private-branch-on-trunk) gives every refusal.

## Remove a secret from a private branch

Sometimes a secret, such as an API token, gets into a commit. `gos v purge files PATH` removes the
bytes of every version of PATH from the private commits. Each commit keeps its hash, its comment and its
date, so each chain of commits stays as it was. The bytes leave the SQLite file and its write-ahead log.

A purge refuses a path that a public check-in names, so it works only on private branches. A private
branch that starts at the empty first commit, the check-in of `gos v init`, holds no public working
file. Go to that check-in, and commit the token on a new private branch `agent`:

```text
$ gos v update 71da2f1854
REMOVE README.md
REMOVE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: a483ba80f162aeca47b6db9d869f1906ae5bb4ff 2026-12-01 09:03:00 UTC
updated-to:   71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'API_TOKEN=sk-live-1234\n' > token.txt
$ gos v add --path token.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"token.txt"
$ gos v commit --branch agent --comment "Save the token" --date-override 2026-12-01T09:11:30
Recorded private check-in: 9b7c388675ee6119f3ba2f517bf8da805006b90461032e59b442afa3829b282b
User: me (from USER)
```

The tip of the branch must not hold the path. Remove the working file, and commit:

```text
$ gos v rm --path token.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
D	"token.txt"
$ rm token.txt
$ gos v commit --comment "Drop the token" --date-override 2026-12-01T09:11:40
Recorded private check-in: 4ac22a9e895e5083d1a4327bacb491a359f3612db63901b2cf06c8846be089a7
User: me (from USER)
```

Without `--yes`, a purge prints its plan, changes nothing and exits with status 1. Read the plan, then
purge with `--yes`:

```text
$ gos v purge files token.txt  # exit status 1
purge token.txt: would remove 1 versions from 1 private commits, which keep their hashes
  version e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646
  commit  9b7c388675ee6119f3ba2f517bf8da805006b90461032e59b442afa3829b282b
Each backup made before the purge still holds these bytes; gos v purge does not reach it.
purge changed nothing: run it again with --yes to purge, or with --dry-run to only print the plan
$ gos v purge files token.txt --yes
purge token.txt: removed 1 versions from 1 private commits, which keep their hashes
  version e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646
  commit  9b7c388675ee6119f3ba2f517bf8da805006b90461032e59b442afa3829b282b
Each backup made before the purge still holds these bytes; gos v purge does not reach it.
```

The commit "Save the token" still names `token.txt`, but its bytes are gone. `gos v cat` prints when
the purge removed them, and exits with status 1. `gos v purge list` prints the hash of each removed
version, the time of the purge and the path. `gos v verify` admits the purged history:

```text
$ gos v cat -r prev --path token.txt  # exit status 1
token.txt: purged on 2026-12-09 14:04:39
$ gos v purge list
e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646 2026-12-09 14:04:39 token.txt
$ gos v verify --repository ~/demo/demo.gossil
verified: 9 check-ins, 0 issues, 15 tables compared
$ gos v update trunk
ADD README.md
ADD plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 4ac22a9e895e5083d1a4327bacb491a359f3612d 2026-12-01 09:11:40 UTC
updated-to:   a483ba80f162aeca47b6db9d869f1906ae5bb4ff 2026-12-01 09:03:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
```

The purge cannot reach a backup made before it, another computer or a `fossil clone --private`, and
each of them still holds the token. Each commit also keeps the hash of each version of `token.txt`. A
person who guesses the whole content of the working file can check the guess against that hash. So
change the token in any case.

A purge also writes one row of Fossil's table `shun` for each removed version. The row holds the hash
of the version and the fixed comment `gossil purge`. A `fossil clone`, a `fossil configuration push
all` and a `fossil configuration pull shun` copy these rows, so a public clone gets the hash, but not
the path. The path stays only in the Gossil table `g_purged`, which no stock command sends.

Purge a working file of a compartment, such as the notes of `agent`, the same way. The purge takes
it from each check-in of the compartment, on every branch of the compartment, and all of them are
private. A working copy that tracks the path, or has a pending add of it, blocks the purge. First
remove the path there with `gos v rm --path PATH` and a commit, or move that working copy to a version
whose notes lack the path. Then delete the working file, because a pattern of the compartment still
matches it.

After the purge, a move to old code still works. The working copy shows the notes of that code without
the purged working file, and `gos v status` prints `PATH: purged on DATE` under the compartment. The
next commit of the notes leaves the path out.

When private commits of the code and of a compartment both name a path, the purge refuses and names
both parts. Then give `--compartment NAME` for each part to purge, with `main` for the code. With
`--branch NAME` or `--compartment main`, the purge takes only the versions of the code and keeps each
check-in of the compartment.

The [command reference](cli.md#remove-a-path-from-the-private-commits) gives the refusals and
the rest of the rules.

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
project-id: ab042706da8aa5bfb662a523ba8eb25ca3b49fc4
server-id:  a08965d75a4a20fe792808de43beb6f687891be8
admin-user: me (password is "nvd6g7iq3y")
$ fossil remote off -R ~/demo/team.fossil
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:09:00 [f9f9aad4e1] Edit [a483ba80f162aeca|a483ba80f1]: Add tag "summer-1" with note "first plan". (user: me)
09:08:00 [f19aadf80a] Edit [dc6c72786c4b30c6|dc6c72786c]: Mark "Closed". (user: me)
09:07:00 [dc6c72786c] Add a row (user: me tags: lake)
09:06:00 [1361b32453] Create new branch named "lake" (user: me tags: lake)
09:03:00 [a483ba80f1] Publish the readme and the plan (user: me tags: summer-1, trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (6) +++
$ fossil ls -R ~/demo/team.fossil -r trunk
plans/summer.txt
README.md
$ fossil branch list -a -R ~/demo/team.fossil
   lake
   trunk
```

The clone holds the shared check-ins of `trunk` and `lake`, the empty check-in of `gos v init`, the
public tag `summer-1` and the record of the close of `lake`. It holds no private check-in, no private
branch and no private tag. Its working files are those of `trunk`, and not `notes.txt`. A clone of the
SQLite file also keeps the rows of Fossil's table `config`, such as `gossil-branch:lake`. Such a row names
only a shared branch, which the clone holds anyway. A clone over HTTP gets no such row.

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

After each later commit on `trunk`, push the new public check-ins from the Gossil repository file to the
clone. With `--once`, the Gossil repository file does not store the clone as its remote:

```text
$ printf 'Swim in the lake\n' >> plans/summer.txt
$ gos v commit --comment "Add a swim" --date-override 2026-12-01T09:12:00.000
Recorded shared check-in: 248b4748a38310398b37c06d2c42017c456259f0222bf273e2b59bef1756bdd0
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/demo.gossil --once
Round-trips: 1   Artifacts sent: 10  received: 0
Push done, wire bytes sent: 1245  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:12:00 [248b4748a3] Add a swim (user: me tags: trunk)
09:09:00 [f9f9aad4e1] Edit [a483ba80f162aeca|a483ba80f1]: Add tag "summer-1" with note "first plan". (user: me)
09:08:00 [f19aadf80a] Edit [dc6c72786c4b30c6|dc6c72786c]: Mark "Closed". (user: me)
09:07:00 [dc6c72786c] Add a row (user: me tags: lake)
09:06:00 [1361b32453] Create new branch named "lake" (user: me tags: lake)
09:03:00 [a483ba80f1] *BRANCH* Publish the readme and the plan (user: me tags: summer-1, trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (7) +++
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

One repository can have several working copies, as in Fossil. Run `gos v open` with a new
`--checkout ID` and `--root` in an empty folder. The new working copy gets the working files of the tip
of `trunk`, or of the version that you name after the options. It is then on the branch of that
check-in. Each working copy has its own working files, version, branch, pending changes and undo, so a
command in one working copy changes nothing in another. An agent can then commit on a private branch in
one working copy while you work on `trunk` in another.

`gos v fork VERSION --root DIR --branch NAME` does both steps at once. It starts the private branch
NAME at VERSION, the head of the working copy by default, and opens a new working copy of it in DIR.
DIR must be missing or an empty folder, and the fork creates it when it is missing. The new working
copy shows the notes of each compartment at VERSION, and its first commit of notes starts the
compartment branch of NAME. The working copy where the fork runs does not change.

When the SQLite file holds one live Gest project, the new working copy shares it, so the issue
commands work there at once. The [command reference](cli.md#fork-a-new-working-copy-at-a-version)
gives the options, the refusals and what to run when a fork stops.

When two working copies commit on the same branch, the second commit is refused as `would fork`, as in
two Fossil checkouts. Run `gos v update` in the checkout that is behind, then commit again.
`gos v close` removes a checkout and keeps its files. The [command reference](cli.md#close-a-checkout) gives the rules of close, and of a
checkout folder or a repository file that has moved.

## Public artifacts that stock Fossil adds

Stock Fossil can add public artifacts to the Gossil repository file. A stock artifact is an artifact that
stock Fossil wrote and Gossil did not. It arrives in a push back from a stock clone, or in a pull from a
stock clone with `fossil pull -R`. A stock command on the file, such as `fossil commit` or
`fossil tag add`, also adds one. Gossil accepts each of these stock artifacts as public history:

- a check-in on `trunk` or on a shared branch, also a merge, a rename or a cherry-pick, except a
  merge that renames a file or uses `--integrate`
- a new branch from `fossil branch new` or `fossil commit --branch`. Stock Fossil writes no row
  `gossil-branch:NAME`. A public branch with no row counts as shared, so such a branch blocks no
  write, even when a private branch has the same name.
- a tag of a public check-in, the first check-in of the repository too
- a close or a reopen of a public check-in other than the tip of `trunk`
- `fossil amend` of the comment or the user of a public check-in other than the first check-in of
  the repository. Gossil refuses such an amend of the first check-in, and `gos v verify` then says
  `root event differs from canonical bytes`.
- a wiki page and an unversioned file
- a link such as `[1234abcd]` in the comment of a stock check-in or in a wiki page

The read commands show a stock check-in on its branch, the same as a public check-in of Gossil.
Gossil keeps no record of which public check-ins it wrote. So `gos v verify` checks each public
check-in and each public control artifact by the rules of Fossil, whoever wrote it.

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

When another check-in moves the tip of the branch of your checkout, `gos v status` says so. The
check-in may come from stock Fossil or from another working copy of Gossil:

```
NOTE: trunk moved to 3f0c... (by ann, 2026-12-02 09:00:00). Run gos v update to move the working copy there.
```

Run `gos v update` to move the working copy to the new tip. When the repository has several
checkouts, `gos v status` gives this note in each of them, so run `gos v update` in each. Before the
update, `gos v commit` refuses a commit with `would fork`, because the commit would start a second tip
of the branch beside the new tip. The message names the tip.

If you have an edit in a file that the stock check-in changed, the update refuses it. Copy the file
aside. Then run `gos v revert`, run `gos v update`, and make the edit again in the new version of the file.

Gossil has no merge yet. When a stock clone pushes a check-in whose parent is not the tip, the branch
gets a second open leaf, and `gos v status` prints a warning. As in Fossil, the tip is then the newest
open leaf by date, and each other open leaf is a fork. A commit at the leaf of a fork is accepted,
because it starts no new fork. On a fork, `gos v update` moves the working copy to the leaf of that
fork, as `fossil update` does.

Stock commits can both move the tip on
and fork it. Then status prints a note for the first leaf that follows your version, and a warning for
each other leaf. Merge the two leaves in a stock clone with `fossil merge` and `fossil commit`, and push the merge back. Gossil then reads the merge, and
`gos v update` moves to it.

Gossil refuses six kinds of stock artifact, because each one shows private data or breaks a private
branch:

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
- a private artifact that Gossil wrote and stock Fossil made public. `fossil publish` of a private tag,
  task or file does this, and so does a stock check-in that holds the bytes of a private working file.
  Gossil keeps a row in the private ledger for each private artifact that it writes, and
  refuses each row whose artifact is no longer private.

A stock check-in can hold a file whose bytes equal those of a private file, such as an empty
`__init__.py`. Gossil accepts an empty file in any stock check-in, because empty bytes show no private
data. It refuses other equal bytes, whether they came by a push, a pull or a stock commit in the
repository file. Fossil makes public each file that a public check-in names, even when the sender held
only the hash of the file. So the repository file cannot show that the bytes came from outside.

To share such bytes, commit them on `trunk` with `gos v commit` first. Gossil then accepts a stock
check-in of the same bytes.

A read command still shows the rest of the history. The exception is a stock check-in whose Q card, the
card of a cherry-pick, names a private check-in. A read such as `gos v timeline` refuses it with status 1.
After `fossil publish` of the private check-in that a working copy is at, a read goes on, and prints a
note on standard error. The note names that check-in and `gos v verify`, which gives the recovery.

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
   private branch, or a commit on `trunk` to publish a working file. Change a task only with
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

Each check-in is public or private as a whole, by its branch. A private working file beside the shared
ones goes in a compartment. A commit records it on a private branch of the compartment, beside the
check-in of the code, as the section [keep the files of agents private](#keep-the-files-of-agents-private) says. Each working copy
takes in the check-ins of a compartment that another working copy recorded. This build cannot merge two
edits of one working file of a compartment, so it refuses to take in a check-in that would need such a
merge.

An update cannot keep an edit. To keep an edit and still move to another version, commit it first. The
[command reference](cli.md) gives every flag of each command, and [issues](issues.md) shows how to
track the tasks of a project in the same repository.
