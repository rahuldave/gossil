# Keep versions of your files

Gossil keeps the versions of the files in one folder, so that you can go back to any version you
recorded. This page is for a person who has never used Gossil. It starts with an empty folder. Then it
records two versions of a small file, goes back to the first version and returns to the newest one.
Last, it drops an edit that you do not want, and brings the edit back.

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
project-id: e8b4c870426709bfcf660d9509d0777507466518
server-id:  153786beffc00b9f10687ae1d56b05afec322b1b
admin-user: me (initial remote-access password is "AUPwHiyS4h")
$ cd ~/demo/work
$ gos v open --repository ~/demo/demo.gossil --checkout work --root ~/demo/work
Opened checkout work at ~/demo/work (repository e8b4c870426709bfcf660d9509d0777507466518, head 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753)
```

`gos v init` records an empty check-in, which every later check-in follows. `admin-user` is your
user name. The repository also has a password for remote access, which Gossil does not use yet.

Each later command names the repository with `--repository` and the checkout with `--checkout`.

## Record the first version

Write two files. Then add them, choose their scope and commit them. In `gos v add`, `--path .` adds
every file below the checkout folder. Each tracked file needs a scope. A private file stays in this
repository, and Gossil does not share it. In `gos v scope`, `--path .` gives every tracked file the
private scope:

```text
$ printf 'Buy milk\n' > notes.txt
$ mkdir plans
$ printf 'Paint the fence\n' > plans/summer.txt
$ gos v add --repository ~/demo/demo.gossil --checkout work --path .
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"notes.txt"
A	unselected	"plans/summer.txt"
$ gos v scope --repository ~/demo/demo.gossil --checkout work --scope private --path .
Selected scopes: 2
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope private --all-tracked --user me --comment "Start the notes" --date-override 2026-12-01T09:01:00
Recorded private check-in: d4f1aa7986bbec0fe6d2f8ed37a24d5752c9bcce0029f4ae999b3640a617c7b0
```

`gos v commit` records every tracked file, and needs `--all-tracked` to say so. `--user` gives your
user name, and `--comment` says what the check-in changes.

`--date-override` gives the date of the check-in, in UTC. Each check-in must have a later date than
every check-in of the repository, private or shared, on any branch. This page gives fixed dates, so
that its output stays the same in each run. In your own work, give the time of the commit, as `--date-override "$(date -u +%Y-%m-%dT%H:%M:%S)"`
does. Then leave out `--date-override` from `gos v init`, which takes the time of the command.

## Edit a file and record the second version

Add a line to `notes.txt`. `gos v status` lists each tracked file with its state and its scope. `E`
marks the edited file, and `R` marks a file that is the same as in the last check-in:

```text
$ printf 'Buy bread\n' >> notes.txt
$ gos v status --repository ~/demo/demo.gossil --checkout work
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"notes.txt"
R	private	"plans/summer.txt"
```

`gos v diff` shows the change as `fossil diff` does. A line that starts with `+` is new, and a line
that starts with `-` is gone:

```text
$ gos v diff --repository ~/demo/demo.gossil --checkout work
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
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope private --all-tracked --user me --comment "Add bread" --date-override 2026-12-01T09:02:00
Recorded private check-in: 518aab8ce0f6796a66e8019a97fa9f8971f9d6e2cd2b8ee59cfb16892a1bd819
```

`gos v log` prints one line of JSON for each check-in, the newest first:

```text
$ gos v log --repository ~/demo/demo.gossil --checkout work
{"hash":"518aab8ce0f6796a66e8019a97fa9f8971f9d6e2cd2b8ee59cfb16892a1bd819","date":"2026-12-01T09:02:00","actor":"me","comment":"Add bread","private":true,"branch":"gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b","tags":["gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b"]}
{"hash":"d4f1aa7986bbec0fe6d2f8ed37a24d5752c9bcce0029f4ae999b3640a617c7b0","date":"2026-12-01T09:01:00","actor":"me","comment":"Start the notes","private":true,"branch":"gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b","tags":["gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b"]}
{"hash":"71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753","date":"2026-12-01T09:00:00.000","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"]}
```

## Go back to the first version

`gos v update VERSION` writes the files of a check-in into the checkout. `prev` names the check-in
before the one that the checkout is at. A hash, or its first digits, names any check-in, for example
`d4f1aa79`. `UPDATE` marks each file that the update wrote:

```text
$ gos v update --repository ~/demo/demo.gossil --checkout work prev
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: 518aab8ce0f6796a66e8019a97fa9f8971f9d6e2 2026-12-01 09:02:00 UTC
updated-to:   d4f1aa7986bbec0fe6d2f8ed37a24d5752c9bcce 2026-12-01 09:01:00 UTC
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
$ gos v update --repository ~/demo/demo.gossil --checkout work
UPDATE notes.txt
-------------------------------------------------------------------------------
updated-from: d4f1aa7986bbec0fe6d2f8ed37a24d5752c9bcce 2026-12-01 09:01:00 UTC
updated-to:   518aab8ce0f6796a66e8019a97fa9f8971f9d6e2 2026-12-01 09:02:00 UTC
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
$ gos v cat --repository ~/demo/demo.gossil --checkout work --path notes.txt -r prev
Buy milk
$ gos v cat --repository ~/demo/demo.gossil --checkout work --path notes.txt
Buy milk
Buy bread
$ gos v cat --repository ~/demo/demo.gossil --checkout work --path todo.txt  # exit status 1
no such file: todo.txt
```

`gos v cat` prints the bytes of the file as they are, and adds no newline. Give `--path` more than once
to print several files one after the other.

`gos v diff -r prev --to current` shows the changes between two check-ins, and `--brief` names each
changed file and shows none of its lines:

```text
$ gos v diff --repository ~/demo/demo.gossil --checkout work -r prev --to current --brief
CHANGED notes.txt
```

## Drop an edit that you do not want

Replace the text of `notes.txt` by mistake. An update does not write over an edit. While the
checkout has an edit, `gos v update` refuses to run. It names each edit and exits with status 1:

```text
$ printf 'Sell the car\n' > notes.txt
$ gos v status --repository ~/demo/demo.gossil --checkout work
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"notes.txt"
R	private	"plans/summer.txt"
$ gos v update --repository ~/demo/demo.gossil --checkout work prev  # exit status 1
there are unsaved changes in the current check-out:
  EDITED   notes.txt
Commit the edits with gos v commit, or drop each one with gos v revert --path PATH, which gos v undo can take back, then run the command again.
```

`gos v revert` drops every edit, and writes the files of the check-in that the checkout is at. With
`--path PATH`, it drops the edits of that file or folder only. `REVERT` marks each file that it wrote:

```text
$ gos v revert --repository ~/demo/demo.gossil --checkout work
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
$ gos v undo --repository ~/demo/demo.gossil --checkout work
UNDO   notes.txt
$ cat notes.txt
Sell the car
$ gos v redo --repository ~/demo/demo.gossil --checkout work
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

## Record public check-ins beside private files

A checkout can hold shared files beside private ones. Gossil publishes each shared file, and keeps each
private file in this repository. Give a new file the shared scope with `gos v scope --scope shared`, and commit
with `--scope shared`. A commit without `--scope` records the private files.

Run a shared commit with `--dry-run` first, because a public check-in cannot be taken back. The dry run
lists each file and the comment that the check-in would make public, and records nothing:

```text
$ printf '# Demo\n' > README.md
$ gos v add --repository ~/demo/demo.gossil --checkout work --path README.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"README.md"
R	private	"notes.txt"
R	private	"plans/summer.txt"
$ gos v scope --repository ~/demo/demo.gossil --checkout work --scope shared --path README.md
Selected scopes: 1
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Publish the readme" --date-override 2026-12-01T09:03:00.000 --dry-run
PUBLISH README.md
Public comment: "Publish the readme"
Dry run, nothing recorded: the commit would record the shared check-in af72012eeec8644c3bd5c985da7674990aaaaaa3651c9156a63b32fd90c751f4 and the private check-in c28ab35aca85d8b2b08a9dcf39cb81daff2f0048719469a593e3b66631983c66
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Publish the readme" --date-override 2026-12-01T09:03:00.000
Recorded shared check-in: af72012eeec8644c3bd5c985da7674990aaaaaa3651c9156a63b32fd90c751f4
Recorded private check-in: c28ab35aca85d8b2b08a9dcf39cb81daff2f0048719469a593e3b66631983c66
```

The shared commit records two check-ins:

- The shared check-in is on `trunk`, the same as one that `fossil commit` makes. It holds the shared
  files only, and a stock Fossil clone gets it.
- The private check-in follows the last private check-in. It holds the shared files and the private
  files, and stays in this repository.

The private files of the private check-in are those of the last private check-in. An edit of a private
file stays pending through a shared commit, and the next private commit records it. In the same way, an
edit of a shared file stays pending through a private commit.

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
$ gos v scope --repository ~/demo/demo.gossil --checkout work --scope shared --path plans/summer.txt
Selected scopes: 1
$ gos v status --repository ~/demo/demo.gossil --checkout work
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	private	"notes.txt"
R	private>shared	"plans/summer.txt"
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Publish the summer plan" --date-override 2026-12-01T09:04:00.000 --dry-run
PUBLISH plans/summer.txt
Public comment: "Publish the summer plan"
Dry run, nothing recorded: the commit would record the shared check-in 444464dfcac45c9c0ed19726307a52979cba4a41cf0f381a0f17b21bf8c52c9b and the private check-in d822bf3864c511871a50c5687fa2a855d8b8b1f8d3b0d4b1cc5b875e33d0e4a4
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Publish the summer plan" --date-override 2026-12-01T09:04:00.000
Recorded shared check-in: 444464dfcac45c9c0ed19726307a52979cba4a41cf0f381a0f17b21bf8c52c9b
Recorded private check-in: d822bf3864c511871a50c5687fa2a855d8b8b1f8d3b0d4b1cc5b875e33d0e4a4
```

The shared check-in publishes the bytes of `plans/summer.txt` on disk. Its older versions stay private.

A move to the private scope works the same way. The next shared commit leaves the file out of `trunk`,
and the private check-in keeps it. Each earlier shared check-in, and each clone of it, still holds the
file. Until the shared commit, `gos v update` refuses the change as unsaved. To drop the change, run
`gos v scope` again with the old scope.

## List the branches

The shared check-ins are on the branch `trunk`, and the private check-ins are on the private line of
this repository. `gos v branch list` lists both, as `fossil branch list` does. A `#` marks a private
branch, and a `*` marks the branch of the checkout. `gos v branch current` prints the branch of the
shared check-in of the checkout:

```text
$ gos v branch list --repository ~/demo/demo.gossil --checkout work
#  gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b
 * trunk
$ gos v branch current --repository ~/demo/demo.gossil --checkout work
trunk
```

Each command that takes a version also takes a branch or tag name, such as `trunk` or the name of the
private line. When a private check-in and a shared check-in have the same name, give `private:NAME` or
`shared:NAME`. Gossil makes private branches, as the section
[keep work on a private branch](#keep-work-on-a-private-branch) shows, and shared branches, as the
section [share a branch](#share-a-branch) shows. It also makes tags, as the section
[tag a version](#tag-a-version) shows.

## Keep work on a private branch

A private branch keeps a line of work apart from the private line and from `trunk`. Each of its
check-ins holds every tracked file of both scopes as private content, so no clone and no push gets
any of it. Its first check-in names the check-in that it follows. When that check-in is private, it also
names the shared check-in that its shared files came from.

Go back one version. The files of that version are the same, because the last commit only changed a
scope. Edit the notes there. A commit would fork the private line, so Gossil refuses it and changes
nothing. `--branch NAME` starts a private branch from the check-in of the checkout:

```text
$ gos v update --repository ~/demo/demo.gossil --checkout work prev
-------------------------------------------------------------------------------
checkout:     c28ab35aca85d8b2b08a9dcf39cb81daff2f0048 2026-12-01 09:03:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Pack for the trip\n' >> notes.txt
$ gos v commit --repository ~/demo/demo.gossil --checkout work --all-tracked --user me --comment "Plan a trip" --date-override 2026-12-01T09:04:10  # exit status 1
would fork: the checkout is at c28ab35aca85d8b2b08a9dcf39cb81daff2f0048719469a593e3b66631983c66, and the tip of its private line is d822bf3864c511871a50c5687fa2a855d8b8b1f8d3b0d4b1cc5b875e33d0e4a4. Each line of work needs a name: commit with --branch NAME to start a new branch here. Or run gos v update to move to the tip, then commit. To keep an edit made here, copy the file aside, drop the edit with gos v revert --path PATH, update, copy the file back and commit.
$ gos v commit --repository ~/demo/demo.gossil --checkout work --all-tracked --user me --comment "Plan a trip" --date-override 2026-12-01T09:04:10 --branch trip
Recorded private check-in: a1ceb709e775e9584dca7ea4bd3776b3daf2be8f2ff0b6ad50f481f023ad83c8
$ gos v branch list --repository ~/demo/demo.gossil --checkout work
#  gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b
#* trip
   trunk
```

A check-in on the branch also records an edit of a shared file, and keeps it private. `gos v branch
current` prints the branch of the checkout. A later commit needs no `--branch`:

```text
$ printf 'Swim in the sea\n' >> plans/summer.txt
$ gos v commit --repository ~/demo/demo.gossil --checkout work --all-tracked --user me --comment "Swim on the trip" --date-override 2026-12-01T09:04:20
Recorded private check-in: 980c1409f99adcc544c25ddf740315663cb2414294306590bf4fe32e15707bbb
$ gos v branch current --repository ~/demo/demo.gossil --checkout work
trip
```

`gos v branch close` marks the branch closed, with a private record, and Gossil refuses a commit on a
closed branch. `gos v branch reopen` takes the mark back. `gos v update` with no version stays on the
branch, and `tip` goes back to the private line:

```text
$ gos v update --repository ~/demo/demo.gossil --checkout work tip
UPDATE notes.txt
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 980c1409f99adcc544c25ddf740315663cb24142 2026-12-01 09:04:20 UTC
updated-to:   d822bf3864c511871a50c5687fa2a855d8b8b1f8 2026-12-01 09:04:00 UTC
changes:      2 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v branch close --repository ~/demo/demo.gossil --checkout work --user me --date-override 2026-12-01T09:04:30 trip
Saved new control artifact 497cfd024e00cca586164d5d090da9faa2fb9637fdabb107ee7d30d667cc7389 (RID 16).
$ gos v branch list --repository ~/demo/demo.gossil --checkout work --all
#  gossil-private/153786beffc00b9f10687ae1d56b05afec322b1b
#  trip
 * trunk
```

`gos v branch new NAME BASIS` starts a branch at the check-in BASIS without a commit, and leaves the
checkout where it is. The [command reference](cli.md#make-a-private-branch) gives every flag and
refusal.

## Share files with a team

Gossil cannot sync yet, so stock Fossil 2.29 carries the shared check-ins to your team. The commands
below need `fossil` on your `PATH`.

Do not run stock `fossil server` or `fossil ui` on the Gossil repository file. A stock Fossil server
gives each private check-in, file and issue to any reader who asks for it by its hash. A
`fossil clone --private` copies them too. So never serve the Gossil repository file. Share a separate
stock clone instead:

1. Make a stock clone of the repository. A stock clone gets only the shared check-ins.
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
project-id: e8b4c870426709bfcf660d9509d0777507466518
server-id:  153786beffc00b9f10687ae1d56b05afec322b1b
admin-user: me (password is "FSw2Jxb8z5")
$ fossil remote off -R ~/demo/team.fossil
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:04:00 [444464dfca] Publish the summer plan (user: me tags: trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (3) +++
$ fossil ls -R ~/demo/team.fossil -r trunk
plans/summer.txt
README.md
```

The clone holds the two shared check-ins and the empty check-in of `gos v init`, and no private
check-in. Its files are the shared files, and not `notes.txt`.

Do not skip step 2. A clone keeps the file that it came from as its remote, and Fossil has autosync on
by default. So a `fossil commit` in a checkout of the clone pushes its check-in back into the Gossil
repository file. Gossil cannot read a check-in that it did not record. `gos v commit` and
`gos v verify` then refuse the repository, and you must restore it from a backup. Before you make the
clone, keep a backup copy of the Gossil repository file.

`fossil settings autosync off -R ~/demo/team.fossil` also stops the push of each commit. But the clone
still names the Gossil repository file, so a later `fossil sync` still pushes to it. A teammate who
clones from the server of your team gets that server as the remote. So the commits of the teammate never
reach your Gossil repository file.

After each later shared commit, push the new shared check-ins from the Gossil repository file to the
clone. With `--once`, the Gossil repository file does not store the clone as its remote:

```text
$ printf 'Swim in the lake\n' >> plans/summer.txt
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Add a swim" --date-override 2026-12-01T09:05:00.000
Recorded shared check-in: 750fdabae79af85a6b722111cf463b1f068017c2c2c727cb2ede0507ff46a046
Recorded private check-in: fa8b0f365bf46979be2a539313243b185d4d33426a6cf83b4df98ba03b62db42
$ fossil push ~/demo/team.fossil -R ~/demo/demo.gossil --once
Round-trips: 1   Artifacts sent: 6  received: 0
Push done, wire bytes sent: 878  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:05:00 [750fdabae7] Add a swim (user: me tags: trunk)
09:04:00 [444464dfca] Publish the summer plan (user: me tags: trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (4) +++
```

## Share a branch

A shared branch is a public line of work beside `trunk`. `gos v branch new NAME BASIS --scope shared`
starts one from a shared check-in, as `fossil branch new` does, and `commit --scope shared --branch
NAME` starts one with a commit. Its check-ins hold the shared files only.

An update to the branch keeps your private files, and the private line follows you there. A shared
commit on the branch records the shared check-in, and then a private check-in beside it, as on
`trunk`. `gos v branch close` writes a public record of the close, as Fossil does. `gos v update trunk`
then goes back to `trunk`, and keeps the private files too:

```text
$ gos v branch new --repository ~/demo/demo.gossil --checkout work --user me --date-override 2026-12-01T09:06:00.000 --scope shared lake trunk
New branch: eb10a54c5c9de810952de0f983d9964edbab0db615782bc131815c2b1d5cfeee
$ gos v update --repository ~/demo/demo.gossil --checkout work lake
-------------------------------------------------------------------------------
checkout:     eb10a54c5c9de810952de0f983d9964edbab0db6 2026-12-01 09:06:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'Row on the lake\n' >> plans/summer.txt
$ gos v commit --repository ~/demo/demo.gossil --checkout work --scope shared --all-tracked --user me --comment "Add a row" --date-override 2026-12-01T09:07:00.000
Recorded shared check-in: 61f6c501fb2cb95f35f81eb673b6e9b476eb642a77999a4be979a2d0e75022fa
Recorded private check-in: 8b6ea4c65032d15a62feee987bc6bed59a16f8a2b9afb1138d9f537ca063beac
$ gos v branch close --repository ~/demo/demo.gossil --checkout work --user me --date-override 2026-12-01T09:08:00 lake
Saved new control artifact 7bdd5d6b382733d1509a3cf6e37b16875c11b206e418205d95948a6b79587775 (RID 24).
$ gos v update --repository ~/demo/demo.gossil --checkout work trunk
UPDATE plans/summer.txt
-------------------------------------------------------------------------------
updated-from: 8b6ea4c65032d15a62feee987bc6bed59a16f8a2 2026-12-01 09:07:00 UTC
updated-to:   750fdabae79af85a6b722111cf463b1f068017c2 2026-12-01 09:05:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
```

The update to the branch changes no file, because the branch starts at the tip of `trunk`. The private
file `notes.txt` stays. The update to `trunk` takes the row out of the plan and keeps `notes.txt`. The next
private commit records a private check-in on `trunk` again. The push sends 4 artifacts, which are the
two shared check-ins, the new version of the plan and the record of the close:

```text
$ fossil push ~/demo/team.fossil -R ~/demo/demo.gossil --once
Round-trips: 1   Artifacts sent: 4  received: 0
Push done, wire bytes sent: 1033  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:08:00 [7bdd5d6b38] Edit [61f6c501fb2cb95f|61f6c501fb]: Mark "Closed". (user: me)
09:07:00 [61f6c501fb] Add a row (user: me tags: lake)
09:06:00 [eb10a54c5c] Create new branch named "lake" (user: me tags: lake)
09:05:00 [750fdabae7] Add a swim (user: me tags: trunk)
09:04:00 [444464dfca] Publish the summer plan (user: me tags: trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (7) +++
```

The [command reference](cli.md#make-a-shared-branch) gives every flag and refusal.

## Tag a version

A tag gives a check-in a name, such as `summer-1`, and may hold a note. `gos v tag add` writes a
private tag, and `--scope shared` writes a public one, as `fossil tag add` does. A private tag never
leaves the repository. `gos v tag list` with a version lists the tags of that check-in, with the
note after `=`:

```text
$ gos v tag add --repository ~/demo/demo.gossil --checkout work --user me --date-override 2026-12-01T09:09:00.000 --scope shared summer-1 trunk "first plan"
$ gos v tag add --repository ~/demo/demo.gossil --checkout work --user me --date-override 2026-12-01T09:10:00.000 my-pick trunk
$ gos v tag list --repository ~/demo/demo.gossil --checkout work trunk
branch=trunk
my-pick
summer-1=first plan
trunk
```

The name `summer-1` now selects that check-in in every command, such as `gos v update summer-1`.
`commit --tag NAME` tags the new check-in as it records it. The push sends one artifact, the public
record of `summer-1`. The timeline of the clone shows no `my-pick`:

```text
$ fossil push ~/demo/team.fossil -R ~/demo/demo.gossil --once
Round-trips: 1   Artifacts sent: 1  received: 0
Push done, wire bytes sent: 856  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:09:00 [4712b52a26] Edit [750fdabae79af85a|750fdabae7]: Add tag "summer-1" with note "first plan". (user: me)
09:08:00 [7bdd5d6b38] Edit [61f6c501fb2cb95f|61f6c501fb]: Mark "Closed". (user: me)
09:07:00 [61f6c501fb] Add a row (user: me tags: lake)
09:06:00 [eb10a54c5c] Create new branch named "lake" (user: me tags: lake)
09:05:00 [750fdabae7] Add a swim (user: me tags: summer-1, trunk)
09:04:00 [444464dfca] Publish the summer plan (user: me tags: trunk)
09:03:00 [af72012eee] Publish the readme (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (8) +++
```

The [command reference](cli.md#tag-a-check-in) gives every flag and refusal.

## Features that Gossil lacks

Gossil makes private and shared branches and tags. It has no renames
or merges. It cannot sync, so it cannot send check-ins to another repository. A stock `fossil push` or `fossil clone` sends the shared check-ins, as the section
[share files with a team](#share-files-with-a-team) shows.

An update cannot keep an edit. To keep an edit and still move to another version, commit it first. The
[command reference](cli.md) gives every flag of each command, and [issues](issues.md) shows how to
track the tasks of a project in the same repository.
