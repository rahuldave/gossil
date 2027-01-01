# Tutorial

This tutorial takes you through one working day with Gossil, from an empty folder to a public check-in
and a list of tasks. It uses each command for files and tasks that this build runs. It is for a person who knows a
little Git and nothing of Fossil or Gossil. The order of the tasks follows the
[quick start guide of Fossil](https://fossil-scm.org/home/doc/trunk/www/quickstart.wiki).

If you come from Git, read the section [if you know Git or Fossil](#if-you-know-git-or-fossil) first. It
says which idea of Fossil and Gossil takes the place of each idea of Git.

Gossil keeps the history of your files and the tasks of your project in one SQLite file, the
repository. Stock Fossil 2.29 can read that file.

Each working copy is on one branch, and a commit goes to that branch. The branch `trunk` is shared, so
a stock Fossil clone gets its check-ins. A new branch is private unless you share it, and its check-ins
stay in your SQLite file. Keep the notes of a coding agent, such as its plans and its questions, on a
private branch. Commit the code on `trunk` when it is ready.

The detailed guides are [Keep versions of your files](vcs.md) and
[Track issues beside your files](issues.md). The [command reference](cli.md) gives every flag of each
command.

## Words on this page

- **Repository.** One SQLite file that holds every recorded version and every task.
- **Working copy.** The folder where you edit the working files. Fossil and the `gos` commands call it a
  checkout, and each one has a name, such as `work`.
- **Check-in.** One recorded version of the working files. A hash of 64 hexadecimal digits names it.
- **Branch.** A chain of commits with a name. Each working copy is on one branch, and a commit adds a
  check-in to it.
- **Trunk.** The shared branch that each repository starts with. A stock Fossil clone gets the check-ins
  of `trunk` and of each other shared branch.
- **Private branch.** A branch whose check-ins stay in your SQLite file, as `fossil commit --private`
  makes them. A new branch is private unless you share it.
- **Tip.** The newest check-in of the repository.

## Read the examples

Each example shows the commands after a `$`, and the output of each command under it. The output is real
output of this build, and the paths start with `~/demo`. A command that fails ends with
`# exit status 1`, and the shell does not run the words after `#`.

The test `tests/tutorial.rs` runs each command of this page on the real programs, and compares each
output with the output on this page. Only a few values can differ, because they change in each run. They
are the IDs, the hashes, the passwords, the times of the tasks, the version and the byte counts of
`fossil push`.

## Install gos and check it

Install Git, a C compiler and Rust with Cargo. Then build Gossil from its source, and install the
programs `gos` and `gossil` into `~/.cargo/bin`:

```sh
git clone https://github.com/rahuldave/gossil.git
cd gossil
cargo install --locked --path .
```

The folder `~/.cargo/bin` must be on your `PATH`. Check that the shell finds `gos`, and print its
version:

```text
$ gos --version
gossil 0.65.0
```

`gos` is a short name for `gossil`. The group `v`, short for `vcs`, holds the commands for files, and the
group `i`, short for `issue`, holds the commands for tasks. `gos help`, `gos v help` and `gos i help` list them.

## Make a repository and open a checkout

A Gossil repository is one file, and a checkout is a separate folder, as in Fossil. Git keeps both in
one folder. Make the folder of the checkout, and make the repository beside it. Then open the checkout
in its folder. `--root` names the folder, and only the first open needs it:

```text
$ mkdir -p ~/demo/hello
$ gos v init --date-override 2026-12-01T09:00:00 ~/demo/hello.gossil
project-id: caeb2e5696fe8fdf5fda9f369102245231429e9f
server-id:  9a2dd35b3089387bc0468b8715f1febf1a0fc77b
admin-user: me (initial remote-access password is "2kCM7TYxpN")
$ cd ~/demo/hello
$ gos v open --repository ~/demo/hello.gossil --checkout work --root ~/demo/hello
Opened checkout work at ~/demo/hello (repository caeb2e5696fe8fdf5fda9f369102245231429e9f, head 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753)
```

`gos v init` records an empty check-in, which every later check-in follows. `admin-user` is your user
name. `gos v open` writes the file `.gossil/checkout.json`, which names the repository and the checkout.

Each later `gos v` command that runs in the folder, or in a folder below it, reads that file to find
the repository, as Git and Fossil do. It takes each path relative to the current folder. Outside a checkout,
the command stops and names `gos v open`. `--repository` and `--checkout` also work, and each one
must name what the file names.

`--date-override` gives a fixed date, so that the output of this page stays the same in each run. In
your own work, leave it out of `gos v init`.

## Track files

Your agent starts with a plan and a list of questions, in the folder `agent-notes`. Write the two working
files. Then add the folder, so that Gossil tracks each working file in it:

```text
$ mkdir agent-notes
$ printf '# Plan\n\n- Write a greeting script\n' > agent-notes/plan.md
$ printf 'Ask which names to greet\n' > agent-notes/questions.md
$ gos v add --path agent-notes
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"agent-notes/plan.md"
A	"agent-notes/questions.md"
```

The notes of an agent often hold half-finished ideas, wrong turns and names of people. So record them
on a private branch, and they never leave your SQLite file. You can publish one of them later, as the
section [publish a private file](#publish-a-private-file) shows.

## Commit on a private branch

The new working copy is on `trunk`, the shared branch. `gos v commit --branch NAME` starts a private
branch with the new check-in, as `fossil commit --private --branch NAME` does. The working copy is then on
that branch, and each later `gos v commit` adds a check-in to it.

Like Fossil, Gossil has no staging area, so a commit records each changed tracked working file.
`--comment` says what the check-in changes. Without `--user`, the commit takes your user name from the
environment variable `USER`, as Fossil does, and prints it on the last line:

```text
$ gos v commit --branch plans --comment "Plan the greeting script" --date-override 2026-12-01T09:01:00
Recorded private check-in: c1ce36b8840a64d84b12488bb3348f67cda9bf3b22e60a729a2a7231a72c79f6
User: me (from USER)
```

To record another name, give `--user NAME`, or set the default of the checkout with
`gos v user default NAME`. `gos v user default -v` prints the name that the next commit takes, and
where it comes from:

```text
$ gos v user default -v
me (determined by USER)
```

Each check-in must have a later date than every check-in of the repository, on any branch. In your
own work, leave `--date-override` out, and the commit takes the time of the clock in UTC, to the
millisecond. When another command has already taken that millisecond, the commit takes the next
one, so agents that commit at once in several checkouts all pass.

`--date-override` also takes `now`, and a time with an offset from UTC, such as
`2026-12-01T10:01:00+01:00`. A date more than one day after the clock also needs `--allow-future`,
because each later check-in would then need a later date too.

## Look at status and the timeline

Add a line to the plan. `gos v status` lists each tracked working file with its state. `E` marks the
edited working file, and `R` marks one that equals its last check-in. An edited working file needs no
second `gos v add` before a commit:

```text
$ printf -- '- Take the name from the command line\n' >> agent-notes/plan.md
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	"agent-notes/plan.md"
R	"agent-notes/questions.md"
```

In a folder below the root, each path is relative to that folder, as in `fossil status`:

```text
$ cd agent-notes
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	"plan.md"
R	"questions.md"
$ cd ..
```

`gos v diff` shows what changed, as `fossil diff` does. A line that starts with `+` is new:

```text
$ gos v diff
Index: agent-notes/plan.md
==================================================================
--- agent-notes/plan.md
+++ agent-notes/plan.md
@@ -1,3 +1,4 @@
 # Plan

 - Write a greeting script
+- Take the name from the command line

```

Commit the edit. The working copy is on `plans`, so the commit adds a private check-in to `plans`:

```text
$ gos v commit --comment "Plan the argument" --date-override 2026-12-01T09:02:00
Recorded private check-in: 775d7f97045156cfb673c1aa2ca80e9053dc3cf78a56cad1485e63dd2365e801
User: me (from USER)
```

`gos v timeline`, or `gos v log`, prints one line of JSON for each check-in, the newest first, for a
program to read. `--format text` prints the same check-ins for a person, as `fossil timeline` does.
The field `private` of the JSON tells whether the check-in stays in your SQLite file, and the text marks
such a check-in `*PRIVATE*`. `gos v info` prints the check-in of the working copy:

```text
$ gos v timeline
{"hash":"775d7f97045156cfb673c1aa2ca80e9053dc3cf78a56cad1485e63dd2365e801","date":"2026-12-01T09:02:00","actor":"me","comment":"Plan the argument","private":true,"branch":"plans","tags":["plans"],"compartment":"main"}
{"hash":"c1ce36b8840a64d84b12488bb3348f67cda9bf3b22e60a729a2a7231a72c79f6","date":"2026-12-01T09:01:00","actor":"me","comment":"Plan the greeting script","private":true,"branch":"plans","tags":["plans"],"compartment":"main"}
{"hash":"71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753","date":"2026-12-01T09:00:00.000","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"],"compartment":"main"}
$ gos v timeline --format text
=== 2026-12-01 ===
09:02:00 [775d7f9704] *PRIVATE* Plan the argument (user: me tags: plans)
09:01:00 [c1ce36b884] *PRIVATE* Plan the greeting script (user: me tags: plans)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
$ gos v info
repository: "~/demo/hello.gossil"
local-root: "~/demo/hello"
checkout: 775d7f97045156cfb673c1aa2ca80e9053dc3cf78a56cad1485e63dd2365e801
fossil-lock: unlocked
```

## Go back to an older version and return

`gos v update VERSION` writes the files of a check-in into the checkout. `prev` names the check-in
before the current one, and a hash or its first digits names any check-in. `gos v checkout --latest`
returns to the tip. It lists each file of the tip:

```text
$ gos v update prev
UPDATE agent-notes/plan.md
-------------------------------------------------------------------------------
updated-from: 775d7f97045156cfb673c1aa2ca80e9053dc3cf7 2026-12-01 09:02:00 UTC
updated-to:   c1ce36b8840a64d84b12488bb3348f67cda9bf3b 2026-12-01 09:01:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ cat agent-notes/plan.md
# Plan

- Write a greeting script
$ gos v checkout --latest
agent-notes/plan.md
agent-notes/questions.md
$ cat agent-notes/plan.md
# Plan

- Write a greeting script
- Take the name from the command line
```

`gos v update` with no version goes to the newest check-in of the branch of the working copy. A commit
at an older version would fork the branch, so Gossil refuses it with `would fork`. To keep such work,
start a new private branch with `--branch NAME`, as the section
[try an idea on a private branch](#try-an-idea-on-a-private-branch) shows.

## Print an old version of a file

To read an old version of one file, you do not need to move the checkout. `gos v cat` prints a recorded
file of a check-in, and changes nothing. `-r` names the check-in, as in `gos v update`. With no `-r`,
it prints the file of the check-in that the checkout is at:

```text
$ gos v cat --path agent-notes/plan.md -r prev
# Plan

- Write a greeting script
```

The [VCS guide](vcs.md#print-a-file-of-an-older-version) shows more of `gos v cat`. To see the
changes between two check-ins, give `gos v diff` the old one with `-r` and the new one with `--to`.

## Drop an edit with revert, and bring it back with undo

Replace the plan by mistake. An update never writes over an edit, so `gos v update` refuses and names
the edit. `gos v revert` drops the edit and writes the file of the current check-in again:

```text
$ printf 'Delete everything\n' > agent-notes/plan.md
$ gos v update prev  # exit status 1
there are unsaved changes in the current check-out:
  EDITED   agent-notes/plan.md
Commit the edits with gos v commit, or drop each one with gos v revert --path PATH, which gos v undo can take back, then run the command again.
$ gos v revert --path agent-notes/plan.md
REVERT   agent-notes/plan.md
 "gos v undo" is available to undo changes to the working checkout.
$ cat agent-notes/plan.md
# Plan

- Write a greeting script
- Take the name from the command line
```

Before a revert or an update changes a file, Gossil saves the old bytes in the repository. `gos v undo`
writes them back, and `gos v redo` takes the undo back. Gossil keeps one level of undo, as Fossil does,
and a commit clears it:

```text
$ gos v undo
UNDO   agent-notes/plan.md
$ cat agent-notes/plan.md
Delete everything
$ gos v redo
REDO   agent-notes/plan.md
```

## Stop tracking a file

The questions have answers now. `gos v rm`, or `gos v forget`, marks a file `D`. The next commit leaves
the file out, and the file stays on disk:

```text
$ gos v rm --path agent-notes/questions.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"agent-notes/plan.md"
D	"agent-notes/questions.md"
$ gos v commit --comment "Answer the questions" --date-override 2026-12-01T09:03:00
Recorded private check-in: 51af2dbba18c8adbd163ea9f4c91ac62ee85284ead8849db9df8c25574ef5270
User: me (from USER)
$ ls agent-notes
plan.md
questions.md
```

## Make a public commit on trunk

The script is ready to publish. Its check-ins belong on `trunk`, and not on `plans`. `gos v update trunk`
moves the working copy to the tip of `trunk`, as `fossil update trunk` does. It writes the tree of that
check-in. So the tracked plan leaves the folder, and stays on `plans`. The questions stay, because Gossil
no longer tracks them:

```text
$ gos v update trunk
REMOVE agent-notes/plan.md
-------------------------------------------------------------------------------
updated-from: 51af2dbba18c8adbd163ea9f4c91ac62ee85284e 2026-12-01 09:03:00 UTC
updated-to:   71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ ls agent-notes
questions.md
```

Write the script and its readme, and add both working files. A commit on `trunk` writes the same bytes as
`fossil commit`. Run it with `--dry-run` first, because nobody can take a public check-in back. The dry
run lists each working file and the comment that the check-in would make public, and it records nothing:

```text
$ printf 'import sys\n\nprint("Hello, " + sys.argv[1])\n' > hello.py
$ printf '# Hello\n\nRun python3 hello.py NAME.\n' > README.md
$ gos v add --path hello.py --path README.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"README.md"
A	"hello.py"
$ gos v commit --comment "Add the greeting script" --date-override 2026-12-01T09:04:00.000 --dry-run
PUBLISH README.md
PUBLISH hello.py
Public comment: "Add the greeting script"
Dry run, nothing recorded: the commit would record the shared check-in c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45
User: me (from USER)
$ gos v commit --comment "Add the greeting script" --date-override 2026-12-01T09:04:00.000
Recorded shared check-in: c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45
User: me (from USER)
```

The timeline lists the check-ins of both branches, each one once. `--limit 3` keeps the three newest
lines:

```text
$ gos v log --limit 3
{"hash":"c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45","date":"2026-12-01T09:04:00.000","actor":"me","comment":"Add the greeting script","private":false,"branch":"trunk","tags":["trunk"],"compartment":"main"}
{"hash":"51af2dbba18c8adbd163ea9f4c91ac62ee85284ead8849db9df8c25574ef5270","date":"2026-12-01T09:03:00","actor":"me","comment":"Answer the questions","private":true,"branch":"plans","tags":["plans"],"compartment":"main"}
{"hash":"775d7f97045156cfb673c1aa2ca80e9053dc3cf78a56cad1485e63dd2365e801","date":"2026-12-01T09:02:00","actor":"me","comment":"Plan the argument","private":true,"branch":"plans","tags":["plans"],"compartment":"main"}
```

`gos v branch list` lists the branches, with `#` before a private branch and `*` before the branch of
the working copy. `gos v branch current` prints the branch of the working copy:

```text
$ gos v branch list
#  plans
 * trunk
$ gos v branch current
trunk
```

Each command that takes a version also takes a branch or tag name, such as `trunk`. The
[version names](cli.md#update-or-check-out-a-version) of the command reference give the rules.

## Share with a team through a stock Fossil clone

Gossil cannot sync yet, so stock Fossil 2.29 carries the public check-ins to your team.

Do not run stock `fossil server`, `fossil ui` or `fossil clone --private` on the Gossil repository file.
A stock Fossil server lists each private check-in and private tag in its timeline. It serves each
private file and task to any reader, even one who has not logged in. A private clone copies them too.

Instead, share a separate clone:

1. Make a stock clone of the repository. A stock clone gets only the public check-ins.
2. Run `fossil remote off` on the clone, so that the clone does not name the Gossil file as its remote.
3. Serve the clone with `fossil server ~/demo/team.fossil`, or push it to the server of your team.

```text
$ fossil clone ~/demo/hello.gossil ~/demo/team.fossil
Repository cloned into ~/demo/team.fossil
Rebuilding repository meta-data...
  100.0% complete...
Extra delta compression... none found
Vacuuming the database...
project-id: caeb2e5696fe8fdf5fda9f369102245231429e9f
server-id:  9a2dd35b3089387bc0468b8715f1febf1a0fc77b
admin-user: me (password is "x59dKXHuAt")
$ fossil remote off -R ~/demo/team.fossil
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:04:00 [c23a08f367] Add the greeting script (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (2) +++
$ fossil ls -R ~/demo/team.fossil -r trunk
hello.py
README.md
```

The clone holds the shared check-in and the empty first check-in, and no private check-in. Its files are
the script and the readme, and not the plan.

Do not skip step 2. A clone keeps the file that it came from as its remote, and Fossil has autosync on by
default. So a `fossil commit` in a checkout of the clone pushes its check-in back into the Gossil file.

Gossil reads such a check-in as a public check-in of your team. `gos v status` then says that stock
Fossil moved the branch, and `gos v update` moves the working copy there. But
Gossil refuses some stock artifacts, for example a stock close of a private branch. The section
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds) of the guide
lists them, with the recovery of each. The recovery needs a backup, so run `gos v backup` before you
make the clone, as the section [back up the repository](#back-up-the-repository) shows.

Do not run `fossil all` on a computer that opened the Gossil file with stock Fossil. A `fossil open` or
a `fossil info` of the file adds it to the list of `fossil all list`, and a later `fossil all rebuild`
drops the `g_` tables.

After each later commit on `trunk`, push the new public check-ins into the clone. With `--once`, the
Gossil file does not store the clone as its remote:

```text
$ printf '\nIt greets NAME.\n' >> README.md
$ gos v commit --comment "Say what the script does" --date-override 2026-12-01T09:05:00.000
Recorded shared check-in: d84369414a86f616206bed26ee3ef3e05151fce763d707352ad4922e411ff41e
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 5  received: 0
Push done, wire bytes sent: 827  received: 301  remote:
$ fossil timeline -R ~/demo/team.fossil
=== 2026-12-01 ===
09:05:00 [d84369414a] Say what the script does (user: me tags: trunk)
09:04:00 [c23a08f367] Add the greeting script (user: me tags: trunk)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
+++ no more data (3) +++
```

The section [share files with a team](vcs.md#share-files-with-a-team) of the guide gives the other
way to stop the push back, and why it is weaker.

## Publish a private file

The plan is now fit for your team to read, and it lives on `plans`. `gos v cat -r plans` prints the
plan of the tip of `plans`, without a move of the working copy. Write those bytes into the working copy on
`trunk`, add the working file, and commit. Only the newest bytes of the plan become public, and its older
versions stay on `plans`. The push sends 2 artifacts, the new check-in and the plan:

```text
$ gos v cat -r plans --path agent-notes/plan.md > agent-notes/plan.md
$ gos v add --path agent-notes/plan.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"README.md"
A	"agent-notes/plan.md"
R	"hello.py"
$ gos v commit --comment "Publish the plan" --date-override 2026-12-01T09:06:00.000 --dry-run
PUBLISH agent-notes/plan.md
Public comment: "Publish the plan"
Dry run, nothing recorded: the commit would record the shared check-in 5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4
User: me (from USER)
$ gos v commit --comment "Publish the plan" --date-override 2026-12-01T09:06:00.000
Recorded shared check-in: 5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 2  received: 0
Push done, wire bytes sent: 799  received: 301  remote:
$ fossil ls -R ~/demo/team.fossil -r trunk
agent-notes/plan.md
hello.py
README.md
```

Nobody can take a public check-in back. Each later check-in of `trunk` can remove the plan with
`gos v rm`, but each earlier check-in, and each clone of it, still holds it.

## Track work with issues

The `gos i` commands follow Gest, a task tracker. `gos i init` makes one Gest project and binds it to the
checkout. Run it in the checkout. Each later `gos i` command finds the repository through the checkout,
so it needs no `--repository`:

```text
$ gos i init
  ✓  initialized project  lzwvnynt

  root  ~/demo/hello
```

Do not run stock `gest` in the checkout too. It keeps its tasks in a `.gest` folder, which `gos i` does
not read. `gos i` keeps them in the repository, which `gest` does not read. So `gos i` refuses to run in
a checkout whose root holds a `.gest` folder.

`gos i task create TITLE` stores one private task. The short ID in the output is the first 8 letters of
the ID of the task. `gos i task list` lists the open tasks, the newest first, and `--all` adds the tasks
that are `done` or `cancelled`:

```text
$ gos i task create "Greet a list of names" --description "Read the names from a file, one on each line." --priority high
  ✓  created task  nsuztslk

  title  Greet a list of names
$ gos i task create "Plan the greeting script" --status done
  ✓  created task  kzyxwyor

  title  Plan the greeting script
$ gos i task list
nsuztslk  open         P1    Greet a list of names
$ gos i task list --all
kzyxwyor  done         --    Plan the greeting script
nsuztslk  open         P1    Greet a list of names
```

Without `--description`, `gos i task create` reads the description from standard input when the input
is not a terminal, as Gest does. So when an agent runs the command with an input that stays open, the
command waits until the agent closes the input. Give `--description`, or run the command with
`< /dev/null`.

`gos i task show ID` prints one task. Use the short ID of your own run. The `ticket` line names the
Fossil ticket that holds the task:

```text
$ gos i task show nsuztslk
id           nsuztslknqpqyrkmrtsswqkmuzwuvrzu
title        Greet a list of names
status       open
priority     1
project      lzwvnyntnrnnxryxkouussvmrmspvovl
assigned to  none
metadata     {}
created at   2026-12-09T01:41:27.334103618Z
updated at   2026-12-09T01:41:27.334103618Z
resolved at  none
ticket       d6d955b73e1da09b9eadd4176531021485cf341e
artifact     2b60b0aea793c4c17f27657b05a197e72ae62803f78c791f60180be1c2decc17
description
    Read the names from a file, one on each line.
```

`task create`, `task list` and `task show` take `--json`, which prints the JSON of Gest. The [issue guide](issues.md) gives
the JSON, the input from stdin and the limits of this build.

## Try an idea on a private branch

A private branch keeps a chain of commits apart from `trunk`. You started `plans` that way, and
`gos v commit --branch NAME` starts another one from any check-in. Nothing of a private branch reaches a
clone. Change the script to greet each name, and commit it on a new branch:

```text
$ printf 'import sys\n\nfor name in sys.argv[1:]:\n    print("Hello, " + name)\n' > hello.py
$ gos v commit --comment "Greet each name" --date-override 2026-12-01T09:07:00 --branch idea
Recorded private check-in: d5f5b53b780b23632b994d9abfbae7032a72222ea843facdc9ce7d8275c37bca
User: me (from USER)
$ gos v branch list
#* idea
#  plans
   trunk
```

`gos v update` with no version stays on the branch of the working copy. The name of a branch moves the
working copy to its tip:

```text
$ gos v update trunk
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: d5f5b53b780b23632b994d9abfbae7032a72222e 2026-12-01 09:07:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v update idea
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: 5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
updated-to:   d5f5b53b780b23632b994d9abfbae7032a72222e 2026-12-01 09:07:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v update
-------------------------------------------------------------------------------
checkout:     d5f5b53b780b23632b994d9abfbae7032a72222e 2026-12-01 09:07:00 UTC
changes:      None. Already up-to-date.
```

`gos v branch new NAME BASIS` starts a branch at any check-in, and leaves the working copy where it is.
`gos v branch close` marks the tip of a branch as closed, so that the plain list leaves it out.
`gos v branch reopen` takes the mark back. Fossil writes a public record of the close, which names the
private check-in. Gossil keeps the record private:

```text
$ gos v branch new --date-override 2026-12-01T09:08:00 later trunk
New branch: 1eaf494ebc6b29f073e3f33ab855a7d459457513cddc9aa938710f41b0588993
User: me (from USER)
$ gos v branch close --date-override 2026-12-01T09:09:00 idea
Saved new control artifact 38ad253e7b61c23b1025ddc0900b54de5799b28084d9edf9299e6be7d9d3aea3 (RID 23).
User: me (from USER)
$ gos v branch list
#  later
#  plans
   trunk
$ gos v update trunk
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: d5f5b53b780b23632b994d9abfbae7032a72222e 2026-12-01 09:07:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
```

The [VCS guide](vcs.md#keep-work-on-a-private-branch) gives the rules of private branches.

## Share a branch

A shared branch is a public chain of commits beside `trunk`, for work that your team should see before
it is done. `gos v branch new NAME BASIS --scope shared` starts one, and each clone and push carries it.
A commit on the branch is public, as on `trunk`. The push sends 3 artifacts, which are the two check-ins
of the branch and the new readme:

```text
$ gos v branch new --date-override 2026-12-01T09:10:00.000 --scope shared docs trunk
New branch: 63eb4421f20cb0ad4c81a4e2cfec77dbaf8812747b1921854496a5e637fcc78d
User: me (from USER)
$ gos v update docs
-------------------------------------------------------------------------------
checkout:     63eb4421f20cb0ad4c81a4e2cfec77dbaf881274 2026-12-01 09:10:00 UTC
changes:      None. Already up-to-date.
 "gos v undo" is available to undo changes to the working checkout.
$ printf '# Hello\n\nRun python3 hello.py NAME ...\n' > README.md
$ gos v commit --comment "Explain the arguments" --date-override 2026-12-01T09:11:00.000
Recorded shared check-in: 2c55cd4da22c42e1ccb6c5ab0282295bf208768df280d534dc0a4cf28350ee71
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 3  received: 0
Push done, wire bytes sent: 1012  received: 301  remote:
$ fossil branch list -R ~/demo/team.fossil
   docs
   trunk
```

`gos v branch close` of a shared branch writes a public record of the close, as Fossil does, so the next
push sends it too. `gos v update trunk` goes back to `trunk`:

```text
$ gos v branch close --date-override 2026-12-01T09:12:00 docs
Saved new control artifact 82e6977155a2675504584507f4f94837601b4f6392a12f922a1d1ef2501db264 (RID 27).
User: me (from USER)
$ gos v update trunk
UPDATE README.md
-------------------------------------------------------------------------------
updated-from: 2c55cd4da22c42e1ccb6c5ab0282295bf208768d 2026-12-01 09:11:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
```

The [VCS guide](vcs.md#share-a-branch) gives the rules of shared branches.

## Tag a version

A tag names one check-in, such as a release. `gos v tag add NAME VERSION` writes a private tag, which
stays in your file. With `--scope shared` the tag is public, and the next push sends it. A tag may hold
a note, which `gos v tag list VERSION` prints after `=`. `gos v tag find` prints the timeline row of
each check-in with the tag:

```text
$ gos v tag add --date-override 2026-12-01T09:13:00.000 --scope shared v0.1 trunk "first release"
User: me (from USER)
NOTE: the tag v0.1 names the open leaf 5112e4b075 of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update v0.1 gives; a point from gos v change link fixes the code and the notes together
$ gos v tag add --date-override 2026-12-01T09:14:00.000 try-next trunk
User: me (from USER)
NOTE: the tag try-next names the open leaf 5112e4b075 of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update try-next gives; a point from gos v change link fixes the code and the notes together
$ gos v tag list trunk
branch=trunk
trunk
try-next
v0.1=first release
$ gos v tag find v0.1
{"hash":"5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4","date":"2026-12-01T09:06:00.000","actor":"me","comment":"Publish the plan","private":false,"branch":"trunk","tags":["trunk","try-next","v0.1"],"compartment":"main"}
```

`v0.1` now works as a version name in every command, such as `gos v update v0.1`. A tag names a check-in
of the code, and the update brings the notes of the `agent` compartment that belong to that check-in. The tip
of `trunk` is an open leaf, so a later commit of the notes alone, or a capture, at that leaf gives it newer
notes. The `NOTE:` line says so. `gos v commit --tag NAME` and `gos v branch reopen` print the same `NOTE:`
for a tag of an open leaf. To fix code and notes together, link them in a point with `gos v change link`.

`gos v commit --tag NAME` tags the new check-in as it records it. `gos v tag cancel NAME VERSION` takes a tag off. The
[command reference](cli.md#tag-a-check-in) gives every rule of tags.

## Open a second checkout

One repository can have several working copies, as in Fossil. Each working copy has its own working
files, version, branch, pending changes and undo. So an agent can work on a private branch in one working
copy while you review `trunk` in another. Make a new folder and open a working copy there with a new ID.
Open then checks out the tip of `trunk`, as `fossil open` does, and prints the lines of `update`:

```text
$ mkdir ~/demo/review
$ cd ~/demo/review
$ gos v open --repository ~/demo/hello.gossil --checkout review --root ~/demo/review
Opened checkout review at ~/demo/review (repository caeb2e5696fe8fdf5fda9f369102245231429e9f, head 5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4)
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: 71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      3 files modified.
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
```

A commit in one working copy changes nothing in the other. When both commit on the same branch, the
second commit is refused as `would fork`. Run `gos v update` in that working copy first, to move it to
the new tip.

`gos v close` removes a checkout and keeps its files. Run it in the folder of the checkout:

```text
$ gos v close
Closed checkout review; its files stay in ~/demo/review
$ cd ~/demo/hello
```

Close refuses a checkout with an edit that no commit holds, as `fossil close` does. If you moved the
folder of a checkout, run `gos v open` in the new place to bind the checkout to it again. If the folder
is gone, run `gos v close` with `--force` from any folder. The
[command reference](cli.md#move-a-checkout-or-a-repository) gives the rules.

## Keep the traces of an agent private

An agent can keep its logs, plans and transcripts in the checkout, for example under `.agents/`. A
compartment is a named set of path patterns for such working files. `gos i init` above also made the
private compartment `agent`. `gos v compartment show agent --paths` prints its patterns:

```text
$ gos v compartment show agent --paths
.agents/*
.claude/*
.jlog/*
.agent/*
```

Add tracks a working file that a pattern matches for its compartment. `gos v commit` records it in a
private check-in of the compartment. That check-in names the check-in of the code that it belongs to. It
goes on a private branch named `gossil-compartment/`, the ID of the compartment, a slash and the branch of
the code, here `trunk`. The check-ins of a compartment are the notes of the agent. The code stays on
`trunk`, and a commit of the log alone leaves the working copy at its check-in of `trunk`:

```text
$ mkdir .agents
$ printf 'Asked for a greeting script\nWrote hello.py\n' > .agents/session.log
$ gos v add --path .agents/session.log
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ gos v commit --comment "Log the session" --date-override 2026-12-01T09:14:30
Recorded private check-in of the compartment agent: 4e1d0c9b7a2f3e5d6c8b9a0f1e2d3c4b5a6f7e8d9c0b1a2f3e4d5c6b7a8f9e0d
User: me (from USER)
```

`gos v status` lists the code first, then the working files of each compartment under a heading that
names the check-in of the compartment. `gos v log --compartment agent` lists the check-ins of that
compartment that belong to the code of the working copy, and `--compartment main` would list those of the
code. `code:` names the check-in of the code of each one:

```text
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
Compartment agent at check-in 4e1d0c9b7a2f3e5d6c8b9a0f1e2d3c4b5a6f7e8d9c0b1a2f3e4d5c6b7a8f9e0d:
R	".agents/session.log"
$ gos v log --compartment agent --format text
=== 2026-12-01 ===
09:14:30 [4e1d0c9b7a] *PRIVATE* Log the session (user: me tags: gossil-compartment/ywxsqxlmrnokvtmzklrvqtqnwspvnzsk/trunk compartment: agent code: 5112e4b075)
```

`gos v diff` and `gos v cat` read the compartments too. The
[command reference](cli.md#read-the-code-and-the-compartments) gives the rules.

`revert`, `undo`, `redo` and `commit` take `--compartment NAME` too, and then act on one part. Here
revert drops the line of text that `printf` added to the log, undo brings it back, and the commit records
the log alone. The code keeps any edit that it has:

```text
$ printf 'Ran hello.py\n' >> .agents/session.log
$ gos v revert --compartment agent
REVERT   .agents/session.log
 "gos v undo" is available to undo changes to the working checkout.
$ gos v undo --compartment agent
UNDO   .agents/session.log
$ gos v commit --compartment agent --comment "Log the run" --date-override 2026-12-01T09:14:45
Recorded private check-in of the compartment agent: 2b8e6f1d4c3a5978e0f2d1c4b6a8e9f0d3c5b7a9e1f2d4c6b8a0e3f5d7c9b1a2
User: me (from USER)
```

`gos v update` and `gos v checkout` move the code and each compartment together. A move to a version of
the code brings the notes that belong to it. A move to a version that has none removes the working
files of the compartment.
The [command reference](cli.md#write-one-part) gives the rules of each command.

A stock clone gets no working file of the agent, because each check-in of the compartment is private:

```text
$ fossil clone ~/demo/hello.gossil ~/demo/check.fossil
Repository cloned into ~/demo/check.fossil
Rebuilding repository meta-data...
  100.0% complete...
Extra delta compression... none found
Vacuuming the database...
project-id: caeb2e5696fe8fdf5fda9f369102245231429e9f
server-id:  9a2dd35b3089387bc0468b8715f1febf1a0fc77b
admin-user: me (password is "EVansvXQqu")
$ fossil ls -R ~/demo/check.fossil -r trunk
agent-notes/plan.md
hello.py
README.md
$ rm -f ~/demo/check.fossil
```

A working file that the working copy tracks stays tracked when a later pattern matches it, as with the
setting `ignore-glob` of Fossil. The compartment is private, so its patterns stay in your SQLite file,
and a clone does not get them. The [command reference](cli.md#make-a-compartment) gives the rules of
the patterns.

On `trunk`, `gos v add --path .` also holds back a new top-level folder or working file. It adds new
working files only below the folders that `trunk` already tracks. For each new name at the root, it
prints the command that shares it and the command that keeps it private, and then it exits 3:

```text
$ mkdir scratch
$ printf 'Try a French greeting\n' > scratch/idea.txt
$ gos v add --path .  # exit status 3
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
A	"agent-notes/questions.md"
R	"hello.py"
add held back the new top-level folder "scratch": on the shared branch trunk, the walk of the root folder adds new working files only below the top-level folders that the working copy tracks. To share it, run gos v add --path 'scratch'. To keep it private, give its pattern to a compartment: gos v compartment edit NAME --add-path 'scratch/*', or gos v compartment new NAME --path 'scratch/*'
$ rm -r scratch
$ gos v rm --path agent-notes/questions.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
```

The add took `agent-notes/questions.md`, because `trunk` tracks the folder `agent-notes`. It held back
`scratch`. `gos v add --path scratch` would share that folder. Here the idea stays out of the history,
so the folder goes. The questions have answers already, so `gos v rm` drops their pending add. The
[command reference](cli.md#rules-of-add-for-compartments) gives these rules of add.

## Fork two branches from one version

Say you want an agent to try two ideas side by side, from the version that you have now, each with
its own notes. `gos v fork` starts a new private branch at a version, the head of the working copy by
default. It opens a new working copy of that branch in a new folder, with the notes of the version.
The new working copy shares the Gest project, so `gos i task list` works there at once. The working
copy where you run it does not change:

```text
$ gos v fork --root ~/demo/roses --branch roses --date-override 2026-12-01T09:14:46
New branch: 9c4e2a7b1d3f5e6a8b0c2d4e6f8a1b3c5d7e9f0a2b4c6d8e1f3a5b7c9d0e2f4a
Opened checkout roses at ~/demo/roses (repository caeb2e5696fe8fdf5fda9f369102245231429e9f, head 9c4e2a7b1d3f5e6a8b0c2d4e6f8a1b3c5d7e9f0a2b4c6d8e1f3a5b7c9d0e2f4a)
The new working copy shares the Gest project lzwvnynt.
ADD .agents/session.log
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: 71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
updated-to:   9c4e2a7b1d3f5e6a8b0c2d4e6f8a1b3c5d7e9f0a 2026-12-01 09:14:46 UTC
changes:      4 files modified.
compartment:  agent at 2b8e6f1d4c3a5978e0f2d1c4b6a8e9f0d3c5b7a9
User: me (from USER)
$ gos v fork --root ~/demo/herbs --branch herbs --date-override 2026-12-01T09:14:47
New branch: 4d6f8a0b2c4e6a8d0f2b4d6e8a0c2e4f6b8d0a2c4e6f8b0d2a4c6e8f0b2d4a6c
Opened checkout herbs at ~/demo/herbs (repository caeb2e5696fe8fdf5fda9f369102245231429e9f, head 4d6f8a0b2c4e6a8d0f2b4d6e8a0c2e4f6b8d0a2c4e6f8b0d2a4c6e8f0b2d4a6c)
The new working copy shares the Gest project lzwvnynt.
ADD .agents/session.log
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: 71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
updated-to:   4d6f8a0b2c4e6a8d0f2b4d6e8a0c2e4f6b8d0a2c 2026-12-01 09:14:47 UTC
changes:      4 files modified.
compartment:  agent at 2b8e6f1d4c3a5978e0f2d1c4b6a8e9f0d3c5b7a9
User: me (from USER)
```

The agent in each new working copy writes its own plan. A commit there records the notes on the
compartment branch of `roses` or `herbs`, after the notes of the version:

```text
$ cd ~/demo/roses
$ printf 'Plant roses\n' > .agents/idea.md
$ gos v add --path .agents/idea.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	".agents/idea.md"
R	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ gos v commit --comment "Plan roses" --date-override 2026-12-01T09:14:48
Recorded private check-in of the compartment agent: 6a8c0e2f4b6d8a0c2e4b6f8d0a2c4e6b8f0d2a4c6e8b0f2d4a6c8e0b2f4d6a8c
User: me (from USER)
$ cd ~/demo/herbs
$ printf 'Plant herbs\n' > .agents/idea.md
$ gos v add --path .agents/idea.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	".agents/idea.md"
R	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ gos v commit --comment "Plan herbs" --date-override 2026-12-01T09:14:49
Recorded private check-in of the compartment agent: 8e0a2c4f6d8b0e2a4c6f8d0b2e4a6c8f0d2b4e6a8c0f2d4b6e8a0c2f4d6b8e0a
User: me (from USER)
```

Each working copy keeps its own notes, and `gos v cat -r` reads the notes of the other branch:

```text
$ cat .agents/idea.md
Plant herbs
$ gos v cat -r roses --compartment agent --path .agents/idea.md
Plant roses
$ cd ~/demo/hello
$ gos v branch list
#  herbs
#  later
#  plans
#  roses
 * trunk
```

When you are done with the two working copies, close them. Their branches and notes stay in the
SQLite file:

```text
$ cd ~/demo/roses
$ gos v close
Closed checkout roses; its files stay in ~/demo/roses
$ cd ~/demo/herbs
$ gos v close
Closed checkout herbs; its files stay in ~/demo/herbs
$ cd ~/demo/hello
```

The [command reference](cli.md#fork-a-new-working-copy-at-a-version) gives each option and refusal of
the fork.

## Capture a transcript from outside the working copy

Some agents write their transcripts outside the working copy, for example under `~/.claude/projects/`.
`gos v capture --from PATH --as NAME` records the file or the folder at PATH in a private check-in of
a compartment, at `.gossil/capture/NAME/`. It writes no working file, and `gos v status` does not
list a captured path. Like a commit of notes, the new check-in names the check-in of the code of the
working copy. That check-in must be the newest of its branch. Here a folder `~/demo/session` stands in
for the folder of the agent:

```text
$ mkdir ~/demo/session
$ printf '{"role":"user","text":"Write a greeting script"}\n' > ~/demo/session/chat.jsonl
$ gos v capture --from ~/demo/session --as claude --date-override 2026-12-01T09:14:50
Captured claude in the compartment agent: 7c1e3a5b9d2f4e6a8c0b1d3f5a7e9c2b4d6f8a0e1c3b5d7f9a2e4c6b8d0f1a3c
  STORED .gossil/capture/claude/chat.jsonl
User: me (from USER)
```

Only the compartment `agent` can take a capture, so the capture needs no `--compartment`. Capture again with the
same NAME after the transcript grows. The new check-in stores the change on top of the last one, and
a file that did not change stores nothing:

```text
$ printf '{"role":"agent","text":"Wrote hello.py"}\n' >> ~/demo/session/chat.jsonl
$ gos v capture --from ~/demo/session --as claude --date-override 2026-12-01T09:14:55
Captured claude in the compartment agent: 0d2f4b6e8a1c3e5d7f9b2a4c6e8d0f1b3a5c7e9d2f4b6a8c0e1d3f5b7a9c2e4d
  STORED .gossil/capture/claude/chat.jsonl
User: me (from USER)
$ gos v cat --path .gossil/capture/claude/chat.jsonl
{"role":"user","text":"Write a greeting script"}
{"role":"agent","text":"Wrote hello.py"}
```

`gos v capture list` names each capture of each compartment, with the hash of the newest check-in
that holds it. `gos v capture export` writes every file of a capture into a new folder that only you
can read, and any tool can then open the files:

```text
$ gos v capture list
claude in agent: 1 file, at 0d2f4b6e8a1c3e5d7f9b2a4c6e8d0f1b3a5c7e9d2f4b6a8c0e1d3f5b7a9c2e4d
$ gos v capture export --as claude --to ~/demo/read-back
EXPORTED chat.jsonl
Exported 1 file of the capture claude of the compartment agent at 0d2f4b6e8a1c3e5d7f9b2a4c6e8d0f1b3a5c7e9d2f4b6a8c0e1d3f5b7a9c2e4d into ~/demo/read-back
```

Export makes a new folder outside each working copy, and refuses a path where anything exists. The
folder holds private bytes that no `gos` command tracks or purges, so delete it when you are done.

A capture refuses a path inside a working copy and the SQLite file. Inside the folder, it
skips each symbolic link. A stock clone gets no captured file, because each check-in of a compartment
is private. The [command reference](cli.md#capture-a-file-from-outside-the-working-copy) gives the
rules.

## Remove a secret with purge

Your agent pasted an API token into a working file, and a commit recorded it. `gos v purge files PATH`
removes the bytes of each version of PATH from the private commits. Each commit keeps its hash, its
comment and its date. Git has no such command. A rewrite of the history, such as `git filter-repo`,
gives each later commit a new hash.

A purge refuses a path that a public check-in names, so it works only on private branches. A private
branch that starts at the empty first check-in holds no public working file. Go to that check-in,
commit the token on a new private branch, then remove the working file and commit again. The tip of
the branch must not hold the path:

```text
$ gos v update 71da2f1854
REMOVE .agents/session.log
REMOVE README.md
REMOVE agent-notes/plan.md
REMOVE hello.py
-------------------------------------------------------------------------------
updated-from: 5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
updated-to:   71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
changes:      4 files modified.
compartment:  agent at no check-in
 "gos v undo" is available to undo changes to the working checkout.
$ printf 'API_TOKEN=sk-live-1234\n' > token.txt
$ gos v add --path token.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"token.txt"
$ gos v commit --branch agent --comment "Save the token" --date-override 2026-12-01T09:15:00
Recorded private check-in: f8ec399493a25c508b25b98353683c1fce51f6110a79a91a837d7ca6acd29c9e
User: me (from USER)
$ gos v rm --path token.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
D	"token.txt"
$ rm token.txt
$ gos v commit --comment "Drop the token" --date-override 2026-12-01T09:16:00
Recorded private check-in: e49f2d6b2fd9bc9dfbf737ce4ee5587c803741144a3216480d4cce6e04899619
User: me (from USER)
```

A purge has no undo, so without `--yes` it only prints its plan and exits with status 1. Read the plan,
then purge with `--yes`, and look at the old version:

```text
$ gos v purge files token.txt  # exit status 1
purge token.txt: would remove 1 versions from 1 private commits, which keep their hashes
  version e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646
  commit  f8ec399493a25c508b25b98353683c1fce51f6110a79a91a837d7ca6acd29c9e
Each backup made before the purge still holds these bytes; gos v purge does not reach it.
purge changed nothing: run it again with --yes to purge, or with --dry-run to only print the plan
$ gos v purge files token.txt --yes
purge token.txt: removed 1 versions from 1 private commits, which keep their hashes
  version e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646
  commit  f8ec399493a25c508b25b98353683c1fce51f6110a79a91a837d7ca6acd29c9e
Each backup made before the purge still holds these bytes; gos v purge does not reach it.
$ gos v cat -r prev --path token.txt  # exit status 1
token.txt: purged on 2026-12-09 14:06:04
$ gos v purge list
e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646 2026-12-09 14:06:04 token.txt
```

`gos v cat` says when the purge removed the bytes. `gos v purge list` prints the hash of each removed
version, the time of the purge and the path. A backup made before the purge still holds the token, so
change the token in any case. The [command reference](cli.md#remove-a-path-from-the-private-commits)
gives the refusals and the limits of a purge.

Purge a secret in the notes of an agent, such as `.agents/plan.md`, the same way.
`gos v purge files .agents/plan.md --yes` takes the path from each check-in of the compartment, on
every branch of it. First remove the working file from each working copy that tracks it. Run
`gos v rm --path .agents/plan.md` there, commit, and delete the working file. After the purge,
`gos v update` to old code still works. The working copy shows the old notes without the plan, and `gos v status` prints
`.agents/plan.md: purged on DATE`.

## Keep the code in Git

Your code can stay in Git while Gossil holds the traces of your agents and your tasks. In a working copy
with no Git, each check-in of a compartment names a check-in of the code. In a working copy over Git, it
names a Git commit. So make a folder a Git worktree only while its working copy shows no check-in of a
compartment. Otherwise each write there refuses, and names `gos v close` and `gos v open`.

The working copy is still at the end of the branch `agent` of the purge, which shows no check-in of a
compartment. Make the folder a Git worktree, go back to `trunk`, and commit the code to Git:

```text
$ git init -q -b main
$ gos v update trunk
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: e49f2d6b2fd9bc9dfbf737ce4ee5587c80374114 2026-12-01 09:16:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      3 files modified.
 "gos v undo" is available to undo changes to the working checkout.
$ git add README.md hello.py
$ git -c user.name=me -c user.email=me@example.com commit -q -m "Add the greeting script"
```

The update wrote no working file of `agent`. Over Git, the check-ins of a compartment form one chain of
commits of their own, and that chain is still empty. The agent logs the move, and the commit starts the
chain:

```text
$ mkdir -p .agents
$ printf 'Moved the code to Git\n' > .agents/session.log
$ gos v add --path .agents/session.log
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ gos v commit --comment "Log the move to Git"
Recorded private check-in of the compartment agent: 9a4c6e8b0d2f1a3c5e7b9d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c
User: me (from USER)
```

Then register the Git repository in the source registry of the Gossil repository. `gos v source add`
reads the Git repository, writes nothing into it, and prints the registry ID of the new entry. It then
prints the lines that keep the files of Gossil out of Git:

```text
$ gos v source add --backend git --path .
wvokslxqkzqtkoxpmnlotklqmskxwxlk
Add these lines to .git/info/exclude. The first keeps the files of Gossil out of Git, and the others are the patterns of the compartments. Git reads a pattern by its own rules, which differ from those of Gossil in letter case and in a * that spans a /, so check with git status that Git does not see a working file of a compartment. Do not add them to .gitignore, which Git commits:
.gossil/
.agents/*
.claude/*
.jlog/*
.agent/*
$ printf '.gossil/\n.agents/*\n.claude/*\n.jlog/*\n.agent/*\n' >> .git/info/exclude
$ git status --short
?? agent-notes/
$ gos v source list
wvokslxqkzqtkoxpmnlotklqmskxwxlk	hello	git	sha1	private
  qnmzkrtuwolxpvsyqmnktzrolwpuvxsk	~/demo/hello	default	-
```

Git no longer sees the files of Gossil and of the agents. It still sees `agent-notes/`, a plain folder of
the checkout, until you commit it to Git or ignore it. The entry is private, so a stock clone does not get it. The section
[Bind a Git commit to the change](#bind-a-git-commit-to-the-change) binds a Git commit to the check-in
of the traces and to the task of the work. The [command reference](cli.md#register-a-git-repository) gives the refusals.

Git holds the code here. So from now on, `gos v add` takes only the working files of the compartments in
this working copy, and `gos v commit` records only them.

A second worktree of the same Git repository, from `git worktree add`, gets its own location in the
entry. `gos v source locate` adds it after it checks that the worktree holds the first commit of the
entry, and `gos v source forget` removes it again. The entry and its records stay:

```text
$ git worktree add -q ../hello-two
$ gos v source locate wvokslxqkzqtkoxpmnlotklqmskxwxlk --path ../hello-two
added the location vtlqmoznyrkswuxpnlmqtzorkvywulsp at ~/demo/hello-two to the registry entry wvokslxqkzqtkoxpmnlotklqmskxwxlk (hello)
$ gos v source list
wvokslxqkzqtkoxpmnlotklqmskxwxlk	hello	git	sha1	private
  qnmzkrtuwolxpvsyqmnktzrolwpuvxsk	~/demo/hello	default	-
  vtlqmoznyrkswuxpnlmqtzorkvywulsp	~/demo/hello-two	-	-
$ gos v source forget wvokslxqkzqtkoxpmnlotklqmskxwxlk --path ../hello-two
forgot the location vtlqmoznyrkswuxpnlmqtzorkvywulsp at ~/demo/hello-two of the registry entry wvokslxqkzqtkoxpmnlotklqmskxwxlk (hello); the entry and its records stay
$ git worktree remove ../hello-two
```

Each location has its own current change, and a `gos v change` command takes the location of the current
folder. The [command reference](cli.md#add-or-forget-a-location-of-an-entry) gives the rules.

A team that shares the SQLite file can know the Git repository by one registry ID. `gos v source
publish` makes the entry public, so a stock clone, pull or push carries it. With `--dry-run` it lists
each artifact and field that would become public, and writes nothing. Each location, change, point and
task stays private:

```text
$ gos v source publish wvokslxqkzqtkoxpmnlotklqmskxwxlk --dry-run
source publish would make these public, for the registry entry wvokslxqkzqtkoxpmnlotklqmskxwxlk (hello):
  the creation of the ticket 5b1e0c9d7a3f4e2b8c6d1a0f9e8d7c6b5a4f3e2d, the artifact 3f9a1c7e5b2d8f4a6c0e9b1d7f3a5c2e8b4d6f0a1c3e5b7d9f2a4c6e8b0d1f3a:
    D 2026-12-15T09:30:12.412305118
    J archived_at null
    J body ""
    J created_at "2026-12-15T09:30:12.412305118+00:00"
    J gest_id "wvokslxqkzqtkoxpmnlotklqmskxwxlk"
    J gossil_declaration "8e2c4a6f0b1d3e5a7c9f2b4d6e8a0c1f3b5d7e9a2c4f6b8d0e1a3c5f7b9d2e4a"
    J gossil_deleted false
    J gossil_kind artifact
    J gossil_schema 1
    J metadata {}
    J project_id "lzwvnyntnrnnxryxkouussvmrmspvovl"
    J title "hello"
    J updated_at "2026-12-15T09:30:12.412305118+00:00"
    K 5b1e0c9d7a3f4e2b8c6d1a0f9e8d7c6b5a4f3e2d
    U me
  the payload of the declaration, the artifact 8e2c4a6f0b1d3e5a7c9f2b4d6e8a0c1f3b5d7e9a2c4f6b8d0e1a3c5f7b9d2e4a:
    {"anchor_commits":["3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a"],"backend":"git","object_format":"sha1","record_kind":"compartment","registry":{"key":"wvokslxqkzqtkoxpmnlotklqmskxwxlk","kind":"artifact","repository_id":"caeb2e5696fe8fdf5fda9f369102245231429e9f","ticket_uuid":"5b1e0c9d7a3f4e2b8c6d1a0f9e8d7c6b5a4f3e2d"},"role":"code","schema_version":1}
  the carrier of the declaration, an attachment on the ticket 5b1e0c9d7a3f4e2b8c6d1a0f9e8d7c6b5a4f3e2d, the artifact 1a7d3e9c5f2b8a4e6d0c3f9b1e7a5d2c8f4b6e0a3d9c7f1b5e2a8d4c6f0b3e9a:
    A gossil-compartment-8e2c4a6f0b1d3e5a7c9f2b4d6e8a0c1f3b5d7e9a2c4f6b8d0e1a3c5f7b9d2e4a.json 5b1e0c9d7a3f4e2b8c6d1a0f9e8d7c6b5a4f3e2d 8e2c4a6f0b1d3e5a7c9f2b4d6e8a0c1f3b5d7e9a2c4f6b8d0e1a3c5f7b9d2e4a
    D 2026-12-15T09:30:12.412305119
    U me
  the config row gossil-compartment:hello, with the value {"id":"wvokslxqkzqtkoxpmnlotklqmskxwxlk","privacy":"shared","role":"code","store":"git"}
These stay private: each location and its root, the current change of each location, each change with its versions, points, done marks and links, each task and project, and each check-in of a compartment.
Dry run: nothing was written.
```

Without `--dry-run`, the publish cannot be undone, because each clone that gets the entry keeps it.
This tutorial keeps the entry private. The [command reference](cli.md#publish-an-entry) gives the
table of what becomes public and the refusals.

## Make another compartment

The compartment `agent` holds the four patterns of the agents. `gos v compartment new` makes another
private compartment, for example for the drafts of an agent:

```text
$ gos v compartment new drafts --path 'drafts/*'
made the compartment drafts: id ponqzkrsmwyxlnvoxqtzlnkutyowqmrs, role agentic, store native, private
path patterns: 1
  drafts/*
$ gos v compartment list
main	code	native	shared	caeb2e5696fe8fdf5fda9f369102245231429e9f
issues	issues	gest	private	lzwvnyntnrnnxryxkouussvmrmspvovl
agent	agentic	native	private	ywxsqxlmrnokvtmzklrvqtqnwspvnzsk
drafts	agentic	native	private	ponqzkrsmwyxlnvoxqtzlnkutyowqmrs
hello	code	git	private	wvokslxqkzqtkoxpmnlotklqmskxwxlk
```

`main` holds the code and is shared. `issues` holds the tasks, and `hello` is the Git repository of the
section above. Two compartments may not claim one path, so `new` refuses a pattern that another
compartment holds. `gos v add` now tracks each path below `drafts` for the compartment `drafts`, and
`gos v commit` records it on a private branch of that compartment. The
[command reference](cli.md#make-a-compartment) gives the options and the refusals.

`gos v compartment edit` changes the patterns of a compartment later. Give the drafts of the agent a
second folder:

```text
$ gos v compartment edit drafts --add-path 'sketches/*'
changed the path patterns of the compartment drafts
added: sketches/*
path patterns: 2
  drafts/*
  sketches/*
```

`--remove-path PATTERN` removes a pattern, and `--paths-from FILE` replaces the whole list. The edit is
a private change of the ticket of the compartment, so a clone holds none of it. An edit never takes a
tracked working file from its compartment, so that its bytes cannot reach the code. It also keeps each
path that a check-in of the compartment holds on any branch. The
[command reference](cli.md#change-the-patterns-of-a-compartment) gives the rules.

## Name the change of a task

A change is the work that closes a task. `gos v change start task:ID` names the change of a task. The
first run makes a private change of the task, and makes it the current change of the folder. A later
run finds the same change. Git holds the code of this folder, so the source of the change is the Git
repository `hello`.

`gos v change show` prints the change. The change takes the title of the task. The line `done: no` says that
the work goes on, and the last line, `points: none yet`, says that no Git commit is bound to the change
yet:

```text
$ gos v change start task:nsuztslk
made the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx for the task nsuztslknqpqyrkmrtsswqkmuzwuvrzu, source git hello (wvokslxqkzqtkoxpmnlotklqmskxwxlk), private
current change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
$ gos v change show task:nsuztslk
change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
title: Greet a list of names
task: nsuztslknqpqyrkmrtsswqkmuzwuvrzu
source: git hello (wvokslxqkzqtkoxpmnlotklqmskxwxlk)
privacy: private
done: no
points: none yet
```

The change is a private Gest artifact, so no clone holds it. In a working copy with no Git repository,
the source is the working copy itself. The [command reference](cli.md#start-the-change-of-a-task)
gives the rules of `--path` and the refusals.

## Bind a Git commit to the change

When the agent has committed its work to Git, bind the commit to the change. `gos v change bind`
reads the commit from the Git repository of the folder, and writes nothing into Git. With no change
named, it binds the current change of the folder. In one transaction it records the commit as a
version of the change, and writes a point. The point names the version, the check-in of each
compartment that this working copy shows, and the state of each task of the change. So the point ties
the commit to the traces of the agent, and to the task as it is at the time of the bind:

```text
$ git rev-parse HEAD
3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
$ gos v change bind --commit 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
bound the Git commit 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a to the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private
point:5d2b8e4f1a
  version git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
  checkin agent 9a4c6e8b0d2f1a3c5e7b9d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
$ gos v change show task:nsuztslk
change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
title: Greet a list of names
task: nsuztslknqpqyrkmrtsswqkmuzwuvrzu
source: git hello (wvokslxqkzqtkoxpmnlotklqmskxwxlk)
privacy: private
done: no
versions:
  git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
points:
  point:5d2b8e4f1a
    version git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
    checkin agent 9a4c6e8b0d2f1a3c5e7b9d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c
    task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

The point and the version are private, so no clone holds them or the hash of the check-in of
`agent`. A second bind of the same commit with the same members writes nothing and prints the point
that it already has. The output shows the point as `point:` and the first 10 digits of its hash. The
[command reference](cli.md#bind-a-git-commit-to-a-change) gives the rules and the refusals.

## Bind each commit with a Git hook

A Git hook is a script that Git runs at a fixed point. `gos v change hooks install --hook post-commit`
writes the post-commit hook of Gossil into the Git repository, and Git runs it after each `git commit`. It
writes no other file into Git, and refuses a hook that you wrote. Then it prints again the lines for
`.git/info/exclude`:

```text
$ gos v change hooks install --hook post-commit
installed the post-commit hook at ~/demo/hello/.git/hooks/post-commit; each git commit in this repository now runs gos v change bind --head
Add these lines to .git/info/exclude. The first keeps the files of Gossil out of Git, and the others are the patterns of the compartments. Git reads a pattern by its own rules, which differ from those of Gossil in letter case and in a * that spans a /, so check with git status that Git does not see a working file of a compartment. Do not add them to .gitignore, which Git commits:
.gossil/
.agents/*
.claude/*
.jlog/*
.agent/*
drafts/*
sketches/*
```

The hook runs `gos v change bind --head`. That command first commits the working files of the
compartments, new ones included, with the comment `Snapshot at Git commit OID`. Then it binds the commit
that `HEAD` names to the current change. So the point shows the traces of the agent as they were when
Git recorded the code. The agent writes a new trace and commits a fix, and the hook prints what the bind
did:

```text
$ printf 'Fixed the greeting\n' > .agents/fix.log
$ printf 'print("Hello, world!")\n' > hello.py
$ git -c user.name=me -c user.email=me@example.com commit -q -a -m "Fix the greeting"
Recorded private check-in of the compartment agent: 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
User: me (from USER)
bound the Git commit 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a to the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private
point:e4a7c2f9b1
  version git 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
  checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

The hook never makes `git commit` fail. When bind refuses, the hook prints the refusal and the command
that binds the commit later. `gos v change hooks show` prints the hook, and writes nothing. The
[command reference](cli.md#install-the-post-commit-hook) gives the rules of the install and of the
snapshot.

## Read the work at a commit

A point leads from one Git commit to the traces and the task of that commit. `gos v change show --at`
takes a Git commit, a check-in or a task, and prints each point that names it, with every other
member. Give the commit as `git:` and a prefix of its ID:

```text
$ gos v change show --at git:9f2d4b6a8c
at: git:9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
point:e4a7c2f9b1 change pwqmxorlkzsnuvtyqrklmnopqrstuvwx
  version git 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
  checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

The address of the point is a version name that `cat`, `diff`, `update` and `checkout` take. Each reads the
compartments of the point at the check-ins of the point. So `cat` prints a trace as it was when Git
recorded the commit:

```text
$ gos v cat -r point:e4a7c2f9b1 --path .agents/fix.log
Fixed the greeting
```

A task can have several points, so `task:ID` is no version name. `cat` exits with status 1, and its
message names the command that lists the points of the task:

```text
$ gos v cat -r task:nsuztslk --path .agents/fix.log  # exit status 1
"task:nsuztslk" names the changes of a task, and no one version; gos v change show --at task:nsuztslk lists the points of the task, and point:PREFIX names one of them
```

The [command reference](cli.md#read-the-work-at-a-point) gives the forms of the names, and the rules
of `update` and `checkout` at a point.

## Link a point by hand and withdraw it

`gos v change link` writes a point by hand. Its members can be check-ins of the code or of a
compartment, versions of the change and the state of a task. Give each check-in as the name of its
compartment, a colon and a prefix of its hash:

```text
$ gos v change link task:nsuztslk --checkin agent:7b3e91c0d5 --task nsuztslk
linked a point to the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private
point:a91c3e5d7f
  checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

`gos v change unlink` withdraws a point. It writes a private record that marks the point withdrawn, so
the history keeps the point. `change show` then lists it under `withdrawn points:`. `show --at` and
the version name `point:a91c3e5d7f` leave it out:

```text
$ gos v change unlink point:a91c3e5d7f
withdrew point:a91c3e5d7f of the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private; the history keeps it
$ gos v cat -r point:a91c3e5d7f --path .agents/fix.log  # exit status 1
point:a91c3e5d7f is withdrawn, so it names no version; gos v change show --at REF lists the live points
```

The [command reference](cli.md#link-a-point-by-hand) gives the rules of `link` and `unlink`.

## Describe a change and mark it done

`gos v change describe` sets the title and the description of a change. `--title TEXT` sets the title,
and `-m TEXT` or `-M FILE` sets the description. The change keeps its key, its versions and its points.
`describe` writes them as a private ticket change, so no clone holds it:

```text
$ gos v change describe task:nsuztslk -m 'Read the names from names.txt in [[hello.py]], and log each fix.'
described the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx
```

When the work is finished, `gos v change done` marks the change done. The done mark names each version
of the change, the two Git commits here. The command also writes an `implements` link to the task, which says
that these versions implement the task. The folder then has no current change:

```text
$ gos v change done task:nsuztslk
marked the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx done, with 2 versions, private
implements: task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
current change: none where it was the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, so gos v change start or new names the next one
a done mark closes no task
$ gos v change show pwqmxorl
change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
title: Greet a list of names
task: nsuztslknqpqyrkmrtsswqkmuzwuvrzu
source: git hello (wvokslxqkzqtkoxpmnlotklqmskxwxlk)
privacy: private
done: yes, with the versions
  git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
  git 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
description:
  Read the names from names.txt in [[hello.py]], and log each fix.
versions:
  git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
  git 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
points:
  point:5d2b8e4f1a
    version git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
    checkin agent 9a4c6e8b0d2f1a3c5e7b9d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c
    task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
  point:e4a7c2f9b1
    version git 9f2d4b6a8c0e1f3a5b7d9c2e4f6a8b0c1d3e5f7a
    checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
    task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
withdrawn points:
  point:a91c3e5d7f
    checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
    task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

A done mark is final, so a second `done` writes nothing. A done mark closes no task, so the task stays open.
`task:nsuztslk` now names no change, so a later `gos v change start task:nsuztslk` makes a new one.

`gos v change new` makes a change that belongs to no task, for work that no task tracks yet. It
becomes the current change of the folder, as `start` does:

```text
$ gos v change new --title 'Tidy the README'
made the change ylmrnkqzwopsuvtxkmlnoqrspuvwxyzk, with no task, source git hello (wvokslxqkzqtkoxpmnlotklqmskxwxlk), private
current change: ylmrnkqzwopsuvtxkmlnoqrspuvwxyzk
```

The [command reference](cli.md#describe-a-change) gives the rules of `new`, `describe` and `done`.

## Commit the code with its change

In a working copy with no Git repository, Gossil holds the code, and the commit ties the code to the
change. Open another working copy in a new folder, and start the change of the task there. The source
of the change is that working copy:

```text
$ mkdir ~/demo/native
$ cd ~/demo/native
$ gos v open --repository ~/demo/hello.gossil --checkout native --root ~/demo/native
Opened checkout native at ~/demo/native (repository caeb2e5696fe8fdf5fda9f369102245231429e9f, head 5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4)
ADD .agents/session.log
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: 71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
updated-to:   5112e4b07521d3b624b936b420afa0be92fd3215 2026-12-01 09:06:00 UTC
changes:      4 files modified.
compartment:  agent at 0d2f4b6e8a1c3e5d7f9b2a4c6e8d0f1b3a5c7e9d
$ gos v change start task:nsuztslk
made the change kkxkqkmqmpllzwksnoolmwzqkvmvnqms for the task nsuztslknqpqyrkmrtsswqkmuzwuvrzu, source native, private
current change: kkxkqkmqmpllzwksnoolmwzqkvmvnqms
```

Each `gos v commit` of a working copy with a current change records its check-ins, and in the same
transaction a version of the change and a point. The version names the check-in of the code. The point
names the version, that check-in, the check-in of each compartment that the working copy shows, and the
state of each task of the change:

```text
$ printf 'print("Hello, names!")\n' > hello.py
$ gos v commit --branch names --comment "Greet the names"
Recorded private check-in: ae39c0c06cf3e8d6c1fbf5096596c63e84881a7909b7c8339461fb0a15f2249b
Wrote point:4b6aa9d669 of the change kkxkqkmqmpllzwksnoolmwzqkvmvnqms, private:
  version native ae39c0c06cf3e8d6c1fbf5096596c63e84881a7909b7c8339461fb0a15f2249b
  checkin agent 0d2f4b6e8a1c3e5d7f9b2a4c6e8d0f1b3a5c7e9d2f4b6a8c0e1d3f5b7a9c2e4d
  checkin main ae39c0c06cf3e8d6c1fbf5096596c63e84881a7909b7c8339461fb0a15f2249b
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
User: me (from USER)
```

The version and the point are private, even when the check-in is public. `--change CHANGE` or
`--change task:ID` names another change of the native history. The address of the point is a version
name, so `gos v cat` reads the code of the point:

```text
$ gos v cat -r point:4b6aa9d669 --path hello.py
print("Hello, names!")
```

The [command reference](cli.md#commit-the-code-with-its-change) gives the rules.

## Land a private branch on trunk

A private branch stays in your SQLite file. When its work is done, `gos v land BRANCH` copies the tree of
the tip of the branch into one new public check-in on `trunk`. The tip of `trunk` is the one parent of
the new check-in. So a clone gets the code of the branch, and not its check-ins, their comments or its
name.

The branch `names` starts at the tip of `trunk`, so it can land. A dry run names each path whose
bytes differ from the bytes of that path at the tip of `trunk`. It also prints the comment, and records
nothing:

```text
$ gos v land names --comment "Greet the names" --dry-run
PUBLISH hello.py
Public comment: "Greet the names"
Dry run, nothing recorded: the land would record the shared check-in 9a1c3e5b7d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c2e4b6d8f1a3c
User: me (from USER)
$ gos v land names --comment "Greet the names"
Recorded shared check-in: 4e6a8c0b2d4f1a3c5e7b9d0f2a4c6e8b1d3f5a7c9e0b2d4f6a8c1e3b5d7f9a0c
Landed the tree of the private branch names at ae39c0c06cf3e8d6c1fbf5096596c63e84881a7909b7c8339461fb0a15f2249b on trunk, after 5112e4b07521d3b624b936b420afa0be92fd32152060e3e7334a72f9f91c65b4; the check-ins of names stay private
No working copy moved; gos v update trunk takes a working copy to the new check-in
User: me (from USER)
```

The land moves no working copy, and the branch `names` stays as it was. The land refuses a branch that
does not start at the tip of `trunk`, because this build has no merge. Its refusal names
`gos v update trunk`. The land also refuses a new top-level folder or working file, which `gos v add`
of `.` on `trunk` would hold back. It also refuses a new path that the walk would leave out, such
as `src/.env`. Each refusal gives the steps to share the name or the path, when an add can take it.

The land also brings the notes of the branch. Here the notes of `agent` are the same at both tips, so the
land wrote no check-in of the notes. The new check-in takes the notes of the tip of `trunk`. When the
notes of a compartment differ, the land writes one private check-in of them, which names the new check-in
on `trunk`. It then prints `Recorded private check-in of the compartment agent: HASH`.

Sometimes the notes of `trunk` changed after the branch started, and the branch lacks that change. The
land then refuses with status 1. Its refusal names each path and the command that copies the change to
the branch. The [command reference](cli.md#the-notes-of-a-land) gives each rule.

## Check the links of your notes

A note can name a working file, a task or a check-in with a wikilink, such as `[[hello.py]]` or
`[[task:ID]]`. A prefix such as `agent:` names the compartment of a path. `gos v links` lists each
wikilink of the Markdown working files, and what each one names in the SQLite file. It writes nothing,
and it exits with status 1 when a link names nothing or a working file cannot be read. Over a Git worktree it reads no working file
yet, so run it in the working copy `native`:

```text
$ printf 'See [[hello.py]], [[task:nsuztslk]] and [[agent:.agents/session.log]].\nNot [[hello.rs]].\n' > agent-notes/links.md
$ gos v add --path agent-notes/links.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	".agents/session.log"
R	"README.md"
A	"agent-notes/links.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ gos v links --path agent-notes/links.md  # exit status 1
agent-notes/links.md:1:5 [[hello.py]] -> main hello.py at ae39c0c06c (private)
agent-notes/links.md:1:19 [[task:nsuztslk]] -> task "Greet a list of names" open (private)
agent-notes/links.md:1:41 [[agent:.agents/session.log]] -> agent .agents/session.log at 0d2f4b6e8a (private)
agent-notes/links.md:2:5 [[hello.rs]] -> refused: no part holds path hello.rs in the working copy
$ gos v links --private  # exit status 1
agent-notes/links.md:1:19 [[task:nsuztslk]] -> task "Greet a list of names" open (private), a prefix of 8 letters
agent-notes/links.md:1:41 [[agent:.agents/session.log]] -> agent .agents/session.log at 0d2f4b6e8a (private)
agent-notes/links.md:2:5 [[hello.rs]] -> refused: no part holds path hello.rs in the working copy
$ gos v links change:pwqmxorl
change:pwqmxorlkzsnuvtyqrklmnopqrstuvwx:2:34 [[hello.py]] -> main hello.py at ae39c0c06c (private)
$ gos v rm --path agent-notes/links.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	".agents/session.log"
R	"README.md"
R	"agent-notes/plan.md"
R	"hello.py"
$ rm agent-notes/links.md
$ gos v close
Closed checkout native; its files stay in ~/demo/native
$ cd ~/demo/hello
```

Each row of the output names the working file, and the line number and the column of the link in
it. Then it gives the link as written, and what the link names. The row of a path names the check-in
that holds the path, by the first 10 digits of its hash. `(private)` means that this check-in or task is private. Here
the command reads `hello.py` at the tip of the private branch `names`, though the land put the same bytes
on `trunk`. Write the full ID in a note that you keep, because a short prefix such as `nsuztslk` can
name two tasks later.

`gos v links --private` is the check to run before a commit on `trunk`. Before a land, run `gos v links
--private -r BRANCH`, because a land publishes the tip of the branch and not the working files on disk.
The check reads the Markdown working files of the code. It lists only the links that a clone would show
to name a private thing. They are a link to a private target, a refused link, and a link by a short
prefix of an ID or a hash.

The check does not list `[[hello.py]]`, because the same commit or land makes `hello.py` public with the
note. The check exits 1 when it lists a link. It is a help, and no guard. It sees no link in a code
span, and no plain text that names the same things.

`gos v links change:ID` reads the description of a change, and `task:ID` the title and the description
of a task. A path link in that text resolves in the working copy where the command runs. Each row of the text
output escapes each control character of a working file or a task, so an escape prints as `\u{1b}`.

The `rm` commands at the end drop the note again. `-r VERSION` reads the working files of that version,
and `--json` prints one JSON object for each link. The [command
reference](cli.md#list-the-wikilinks-of-the-working-files) gives each rule.

## List the tasks of a branch

`gos i task list --branch NAME` lists only the tasks that have a commit on the branch NAME of the code. A
task has one when a live point of its change names the task and a check-in of the code on NAME. The task of the point above has a commit on
`names`, and no task has one on `plans`:

```text
$ gos i task list --branch names
nsuztslk  open         P1    Greet a list of names
$ gos i task list --branch plans
$ gos i task list --branch nosuch  # exit status 1
gossil: no branch of the code is named nosuch; gos v branch list -a lists the branches
```

The [command reference](cli.md#list-the-tasks-of-the-project) gives the rules of `--branch`.

## Verify the repository

Each command above checks only what it reads and writes. `gos v verify` checks the whole repository. It
replays every check-in and every task, compares each table with that replay, and changes nothing. With
`--issue ID`, it checks one task:

```text
$ gos v verify --repository ~/demo/hello.gossil
verified: 27 check-ins, 3 issues, 15 tables compared
$ gos v verify --repository ~/demo/hello.gossil --issue nsuztslk
verified issue nsuztslknqpqyrkmrtsswqkmuzwuvrzu: ticket d6d955b73e1da09b9eadd4176531021485cf341e
```

Of the 23 check-ins, three are on `plans`, one each on `idea`, `later` and `names`, and two on the
branch `agent`. Four are on `trunk`, the land of `names` among them, and two on the shared branch `docs`. The other
nine are check-ins of the compartment `agent`. Four of them hold the notes of `trunk`, which are the two logs and the two
captures. The working copy over Git wrote two, which are the log of the move and the snapshot of the
hook.

The last three hold no working file. The first commit of notes at the tip of `trunk` wrote them, one for
each of `idea`, `later` and `docs`, which start at that check-in. So each of these branches keeps the
notes that it started with, and no notes of `trunk` that came after.

The two check-ins of the branch `agent` keep their hashes after the purge, and the proof accepts the
purged token. The count leaves out the empty check-in of `gos v init`. It also leaves out the records of
the closes and the tags, which are not check-ins. The 3 issues are the project and the two tasks.

## Back up the repository

The repository file holds all your work, so back it up. `gos v backup` makes the same copy as
`fossil backup`. The copy is safe while another `gos` command, such as a commit of your agent,
writes to the file. A plain `cp` at that moment can give a torn copy, which mixes two states of the
file. With a folder as the target, the backup gets the name of the repository file:

```text
$ mkdir ~/demo/backups
$ gos v backup --repository ~/demo/hello.gossil ~/demo/backups
Backed up repository caeb2e5696fe8fdf5fda9f369102245231429e9f to ~/demo/backups/hello.gossil (892928 bytes)
The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.
The backup holds a restore guard: a repository restored or copied from it writes nothing public until gos v backup --restore-done --yes clears the guard.
```

Keep the backup private. It holds every private file, check-in and task, as the repository does. So do
not push it, serve it or put it in a shared folder.

Before each stock Fossil command that writes to the file, such as a push back from a clone, make a
backup. Gossil refuses some stock artifacts, and the recovery of each starts from the backup. A second
backup to the same file needs `--overwrite`. A backup with `--overwrite` first runs the proof of
`gos v verify`, and refuses the repository when the proof refuses it. So it never replaces your last
good backup with a file that `gos v verify` refuses.

To go back to the backup, restore it. Before it writes, the restore keeps the current repository in a
file beside it:

```text
$ gos v backup --repository ~/demo/hello.gossil --restore ~/demo/backups/hello.gossil
Restored repository caeb2e5696fe8fdf5fda9f369102245231429e9f at ~/demo/hello.gossil from ~/demo/backups/hello.gossil
The repository from before the restore is in ~/demo/hello.gossil.before-restore-20261209T014137Z; it holds all private data, so remove it once the restore is right
Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !
The restore went back to the path patterns of the backup, which can be older than the ones you had. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository '~/demo/hello.gossil' --restore-done to list the working files that no pattern claims now, keep each private one private, then run it again with --yes to clear the guard
Run gos v verify --repository ~/demo/hello.gossil to prove the history
$ rm ~/demo/hello.gossil.before-restore-*
```

The restore wrote a restore guard. Until you clear it, Gossil writes no public check-in, branch or tag.
List the working files that no path pattern claims now, then clear the guard:

```text
$ gos v backup --repository ~/demo/hello.gossil --restore-done
This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.
Working copy work at '~/demo/hello': Git holds its code, so gos v add there takes only the paths of the compartments, and gos v commit records no code
Working files to check: 0. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first
The guard stands. When each working file above is right, run gos v backup --repository '~/demo/hello.gossil' --restore-done --yes to clear it
$ gos v backup --repository ~/demo/hello.gossil --restore-done --yes
This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.
Working copy work at '~/demo/hello': Git holds its code, so gos v add there takes only the paths of the compartments, and gos v commit records no code
Working files to check: 0. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first
Cleared the restore guard. Gossil writes public check-ins, branches and tags again
```

The restore writes through SQLite, so it is safe while another process has the repository open. Do not
copy a backup over the repository with `cp`. The write-ahead log of the old repository, a file beside
it, would then corrupt the new file. The [command reference](cli.md#back-up-and-restore-a-repository)
says what a restore does to each checkout.

## Lock the repository against stock Fossil

On a server or a computer where agents work, lock the repository file. Stock Fossil then refuses the
file. No stock command that opens it as a repository can show your private data, serve it or destroy
the Gossil tables. On your own computer, leave the file unlocked. A new repository is unlocked.

```text
$ gos v lock --repository ~/demo/hello.gossil
locked ~/demo/hello.gossil against stock Fossil
Stock Fossil now refuses to open this file as a repository, with "not a valid repository".
These stop working on this file:
  - every fossil command that opens it as a repository, such as timeline, info, ui,
    server, http, sql, rebuild, export and scrub, and fossil all rebuild skips it
  - fossil clone, pull, push and sync with this file, so a teammate cannot clone it
    or sync a clone with it; each clone keeps its own copy
  - a stock checkout of this file: its files stay, but status, commit and update refuse
The lock does not stop these:
  - sqlite3, or any other program that reads SQLite, reads every row
  - a copy of the file, made by cp or left by a failed fossil clone, holds every row;
    the copy stays locked
  - stock commands that take the file as a plain path, such as fossil uv add FILE,
    which stores the bytes of the file in another repository, and
    fossil test-without-rowid FILE, which rewrites tables so that gos refuses the file
  - fossil login-group join FILE in another repository, which writes rows into the
    config and user tables of this file, and the setting email-send-db set to this file
  - fossil server or fossil http on a folder that holds the file, which lists its name,
    its project name and the age of its newest check-in, private ones included
gos reads and writes the file as before. Run gos v unlock to let stock Fossil open it again.
$ fossil timeline -R ~/demo/hello.gossil  # exit status 1
not a valid repository: ~/demo/hello.gossil
$ gos v lock --status --repository ~/demo/hello.gossil
repository: "~/demo/hello.gossil"
fossil-lock: locked
$ gos v verify --repository ~/demo/hello.gossil
verified: 27 check-ins, 3 issues, 15 tables compared
$ gos v unlock --repository ~/demo/hello.gossil
unlocked ~/demo/hello.gossil
Stock Fossil can open this file again. Its reads show the private history, and some of
its commands drop the Gossil tables; docs/fossil.md says which commands are safe.
```

Lock and unlock need only the repository, and no checkout. `gos v lock --status` prints the state and
changes nothing, so you can run it on a server too. `gos v info` prints the state in its line
`fossil-lock`. A backup keeps the lock state of the repository, and a restore keeps the lock state that
the repository has. The page [Use Gossil with stock Fossil](fossil.md#lock-the-gossil-file-on-a-server-or-an-agent-host)
says what the lock does not stop. For example, `sqlite3` still reads every row of the file.

## If you know Git or Fossil

Most ideas of Gossil come from Fossil. One idea is new in Gossil. A new branch is private unless you
share it. Each part below says what Git does, what Fossil does and what Gossil does. The facts of Fossil come from its
[Git to Fossil translation guide](https://fossil-scm.org/home/doc/trunk/www/gitusers.md) and from
[Fossil versus Git](https://fossil-scm.org/home/doc/trunk/www/fossil-v-git.wiki). A table of the
commands follows the parts.

### The repository and the checkout

- **Git** keeps the repository in the folder `.git` inside the working tree. One clone gives one
  working tree, and `git worktree add` makes more of them.
- **Fossil** keeps the whole repository in one file, apart from the working folder. Fossil calls the
  working folder a checkout. `fossil open FILE` makes a checkout, and one repository file can serve
  several checkouts. Fossil keeps the state of each checkout in the file `.fslckout` in the checkout.
- **Gossil** also keeps one repository file apart from the checkout, and one repository can serve
  several checkouts too. `gos v open` with a new `--checkout ID` and `--root` makes another one, and
  `gos v close` removes one. Gossil keeps the state of each checkout in the repository file. It writes
  only `.gossil/checkout.json` into the checkout, which names the repository.

Git, Fossil and Gossil find the repository from the current folder, and take each path relative to
it. Each `gos v` command that needs a checkout reads `.gossil/checkout.json` in the current folder or
the nearest folder above it. `init`, `open`, `verify`, `backup`, `lock` and `unlock` name the
repository with `--repository` or a file name instead. Git reads your name from its settings. Fossil
and Gossil take the default user of the checkout, then the default of the repository, then the
environment variable `USER`. All three take the date from the clock.

### A commit with no staging area

- **Git** copies the bytes of a file into the index, which is the staging area, at `git add`.
  `git commit` records the index, so you can stage part of your edits. `git commit -a` first stages
  each changed tracked file.
- **Fossil** has no index. `fossil add` marks a path as tracked, and `fossil commit` records each changed
  tracked file. A file name after `fossil commit` limits the commit to that file.
- **Gossil** has no index either. `gos v add` marks a path, and reads no byte of the working file. A
  commit records each changed tracked working file, as `fossil commit` with no file name does. It
  refuses a file name with status 69.

`git status` also lists the files that nobody tracks. `fossil status` and `gos v status` list only the
tracked files. Fossil lists the others with `fossil extras`, and Gossil has no such command.

### Shared and private branches

- **Git** keeps each commit local until `git push` copies it to a remote. You choose the branches
  that you push. The file `.gitignore` names the working files that Git does not offer to track.
- **Fossil** turns on autosync by default. Then `fossil commit` pushes the new check-in to the remote
  at once, and `fossil update` pulls first. A sync carries every branch, ticket and wiki page. It
  carries no private branch unless the command has `--private`. `fossil commit --private` starts a
  private branch.
- **Gossil** records each check-in on the branch of the working copy. `trunk` is shared, and a stock
  Fossil clone gets its check-ins. A new branch is private unless `--scope shared` shares it, and a
  clone or push carries a private branch only with `--private`. A commit on `trunk` writes the same
  bytes as `fossil commit`, and a commit on a private branch the same bytes as
  `fossil commit --private`.

So keep each working file that must stay yours on a private branch, as the section
[commit on a private branch](#commit-on-a-private-branch) shows. This build cannot keep a private
working file beside the shared working files of one check-in. Nobody can take a public check-in back,
so run a commit on `trunk` with `--dry-run` first.

Gossil does not read `.gitignore`. When `gos v add` walks a folder, it skips the paths that the
setting `ignore-glob` of the repository names. `gos v init` sets it to the Git folder `.git`. To change
the setting, run `fossil settings ignore-glob LIST -R FILE`. A reader of `.gitignore` is planned, as
an option that you turn on.

### Branches

- **Git** keeps a branch as a name that points to one commit, and the name moves at each commit. A
  commit does not record its branch. `git branch -d` deletes the name, and `git rebase` or
  `git push --force` can change the commits of a branch.
- **Fossil** records the branch as a tag that each check-in of the branch carries, and each clone sees
  the same names. Fossil deletes a branch only with a command that removes check-ins from one
  repository, such as `fossil purge`, `fossil scrub` or `fossil shun`. In normal work,
  `fossil branch close` marks the newest check-in of the branch closed, and the branch stays in the
  history. Fossil has no rebase. `fossil amend` adds a record that changes how Fossil shows a
  check-in, and the old check-in stays.
- **Gossil** records the branch as Fossil does. It has no rebase, no amend and no command that
  removes a check-in. `gos v purge files` removes the bytes of a path and keeps each check-in.
  `gos v branch close` and `gos v branch reopen` mark a branch.

A branch of Gossil is private by default. `gos v commit --branch NAME` or `gos v branch new NAME BASIS`
starts one, and its check-ins stay in your repository. `gos v branch new` with `--scope shared` starts
a shared branch, which a clone and a push carry. When a private branch and a shared branch have one
name, write `private:NAME` or `shared:NAME`.

### Tags

- **Git** has `git tag NAME`, which names one commit. A plain `git push` does not send tags. `git push
  --tags` sends them, and `git tag -d` deletes one.
- **Fossil** writes a tag as a record that names a check-in, with `fossil tag add NAME VERSION`.
  `fossil tag cancel` writes a second record that takes the tag off. Several check-ins can hold one
  tag name, and the name then selects the newest of them. A sync carries each tag of a public
  check-in.
- **Gossil** has `gos v tag add NAME VERSION`, `gos v tag cancel`, `gos v tag list` and
  `gos v tag find`, and `gos v commit --tag NAME` tags the new check-in. A tag is private unless
  `--scope shared` makes it public, and a clone or push gets a private tag only with `--private`.

The section [tag a version](#tag-a-version) shows the commands.

### Forks

A fork is a branch with two newest check-ins.

- **Git** cannot hold two tips of one branch in one repository, because the name points to one
  commit. Two clones can each commit on one branch. Then `git push` refuses until you merge or rebase.
- **Fossil** calls the two newest check-ins of a branch a fork. `fossil commit` refuses a commit that
  would fork, unless the command has `--branch NAME`, `--allow-fork` or `--force`, or the check-in is
  private. A sync between two clones can still make a fork.
- **Gossil** refuses such a commit with `would fork`, and it has no `--allow-fork`. Commit with
  `--branch NAME` to keep the work on a new private branch.

### No detached HEAD

- **Git** has a detached HEAD after `git checkout HASH`. HEAD then names a commit and no branch. A
  commit there belongs to no branch, and after a switch away only `git reflog` may still name it.
- **Fossil** has no detached state. Each check-in belongs to a branch, and the timeline lists it.
- **Gossil** has no detached state either. `gos v update VERSION` can move to any check-in. A commit
  at a check-in that is not the newest of its branch would fork the branch. Gossil refuses it, and asks
  for `--branch NAME`.

### Update, checkout, switch and pull

- **Git** moves to a branch with `git switch NAME` or `git checkout NAME`. It carries your edits along,
  and refuses when the move would write over one. `git pull` fetches commits and merges them.
- **Fossil** does both with `fossil update`. With no version it goes to the newest check-in of the
  branch of the checkout, and with autosync it pulls first. Given a version, it goes there. It merges
  your edits into the new files.
- **Gossil** has `gos v update`. With no version, it goes to the newest check-in of the branch of
  the working copy. Given a version, it writes the tree of that check-in, as `fossil update` does, and
  the notes of each compartment that belong to it. It does not pull, because Gossil cannot sync.

`gos v update` and `gos v checkout` refuse to run while the working copy has an edit, and name each
edit.

### Revert, undo and redo

- **Git** drops an edit with `git restore FILE`. `git stash` puts edits aside. `git reflog` lists where
  HEAD and each branch pointed, so you can find a commit again after `git reset`.
- **Fossil** drops an edit with `fossil revert FILE`, and `fossil stash` puts edits aside.
  `fossil undo` takes back the last update, merge, revert or stash command. `fossil redo` takes back
  the undo.
- **Gossil** has `gos v revert`, `gos v undo` and `gos v redo`. Undo takes back the last revert or
  update. Gossil keeps one level of undo, and a commit clears it.

Gossil has no stash. Commit the edit, or copy the file aside. Gossil needs no reflog, because no
command removes a check-in, and `gos v timeline` lists each one.

### Hashes and version names

- **Git** names a commit by a SHA-1 hash of 40 hexadecimal digits, or SHA-256 in a repository made
  for it. Other names are `HEAD`, `HEAD~1` and a branch name such as `main`.
- **Fossil** names a check-in by a SHA3-256 hash of 64 hexadecimal digits, or by a unique prefix of at
  least 4 digits. Other names are `current`, `prev`, `next`, `tip`, `trunk` and a branch or tag name.
- **Gossil** writes the same hashes, so stock Fossil gives a check-in the same name. It reads most names
  of Fossil, and adds `latest`. `tip` and `latest` name the newest check-in of the repository, as
  `tip` does in Fossil.

`current` takes the place of `HEAD`, `prev` of `HEAD~1` and `trunk` of `main`. `trunk` names the
newest check-in of `trunk`. Gossil does not yet read a date as a version, or a prefix such
as `date:` or `root:`. The [version names](cli.md#update-or-check-out-a-version) of the command
reference give every rule.

### Sync

- **Git** names each remote, and copies commits with `git fetch`, `git pull` and `git push`.
- **Fossil** copies the whole repository with `fossil clone`. Then `fossil sync`, `fossil push` and
  `fossil pull` carry every public artifact of the repository, and autosync runs them for you.
- **Gossil** has no sync, clone, pull or push yet. Push the public check-ins to a stock Fossil clone,
  as the section [share with a team](#share-with-a-team-through-a-stock-fossil-clone) shows.

### Issues

- **Git** keeps no issues. A service such as GitHub keeps them outside the repository.
- **Fossil** keeps tickets in the repository, and a sync carries them.
- **Gossil** keeps the tasks of Gest in the repository file, each as a private Fossil ticket. So a
  clone or push carries them only with `--private`.

### What Gossil lacks

Gossil lacks some features of Git and Fossil, such as merge and renames. The section
[not yet in Gossil](#not-yet-in-gossil) lists them.

### Commands of Git, Fossil and Gossil

The table maps each task of this page to its command in Git, in Fossil and in Gossil. Each `gos v`
command of a checkout finds its repository and its checkout from the current folder. `init` takes a
file name, and `verify`, `backup`, `lock` and `unlock` take only `--repository`.

| Task | Git | Fossil | Gossil |
|---|---|---|---|
| Make a repository | `git init` | `fossil init FILE` | `gos v init FILE` |
| Open a checkout | Part of `git init` and `git clone` | `fossil open FILE` | `gos v open --repository FILE --checkout ID --root DIR` |
| Track files | `git add` | `fossil add` | `gos v add --path PATH` |
| Keep work from the public history | No command; a commit is pushed or not | `fossil commit --private --branch NAME` | `gos v commit --branch NAME` |
| Publish one private working file | No command | `fossil publish`, for whole check-ins or a branch | `gos v cat -r BRANCH --path FILE > FILE` on `trunk`, then `gos v commit` |
| Stop tracking a file | `git rm --cached` | `fossil rm` | `gos v rm --path PATH` |
| List the changed files | `git status` | `fossil status` | `gos v status` |
| Record the edits | `git commit -a` | `fossil commit` | `gos v commit` |
| Start a branch | `git switch -c NAME`, then `git commit` | `fossil commit --branch NAME` | `gos v commit --branch NAME`, private, or with `--scope shared` |
| Start a branch in a new working copy | `git worktree add -b NAME DIR REV` | `fossil branch new NAME REV`, then `fossil open FILE NAME --workdir DIR` | `gos v fork REV --root DIR --branch NAME` |
| Close a branch | `git branch -d NAME` | `fossil branch close NAME` | `gos v branch close NAME` |
| Tag a version | `git tag NAME REV` | `fossil tag add NAME REV` | `gos v tag add NAME REV`, private, or with `--scope shared` |
| Make public check-ins | `git push` | `fossil commit` with autosync, or `fossil push` | `gos v commit` on `trunk`, then `fossil push` from the Gossil file to a clone |
| Read the history | `git log` | `fossil timeline` | `gos v timeline` or `gos v log` |
| Show the current version | `git log -1` | `fossil info` | `gos v info` |
| List the branches | `git branch` | `fossil branch list` | `gos v branch list` |
| Print a file of an old version | `git show REV:FILE` | `fossil cat -r REV FILE` | `gos v cat -r REV --path FILE` |
| Show the changes | `git diff` | `fossil diff` | `gos v diff` |
| Move to another version | `git checkout REV` | `fossil update REV` or `fossil checkout REV` | `gos v update REV` or `gos v checkout REV` |
| Drop an edit | `git restore FILE` | `fossil revert FILE` | `gos v revert --path FILE` |
| Take back the last revert or update | No command | `fossil undo`, `fossil redo` | `gos v undo`, `gos v redo` |
| Check the repository | `git fsck` | `fossil test-integrity` | `gos v verify` |
| Back up the repository | Copy the `.git` folder, or `git bundle create FILE --all` | `fossil backup FILE` | `gos v backup FILE` |
| Remove a secret from the history | `git filter-repo`, which gives each later commit a new hash | `fossil purge files PATH`, then a shun on the page `/shun` | `gos v purge files PATH --yes`, on a private branch |
| Record a file from outside the working copy, such as an agent transcript | No command | No command | `gos v capture --from PATH --as NAME` |
| Track tasks | No command | `fossil ticket` | `gos i task create`, `list`, `show` |
| Make stock Fossil refuse the repository file | No command | No command | `gos v lock`, `gos v unlock` |

## Gossil and Fossil

Gossil writes a Fossil repository file, and keeps a new branch private unless you share it. Stock
Fossil means the `fossil` program of the Fossil project, at version 2.29.

### What stays compatible

- **The file.** A Gossil repository is a Fossil repository file. Stock Fossil reads it, for example
  with `fossil timeline -R FILE`, `fossil cat -R FILE` and `fossil clone`. `fossil push` copies its
  public check-ins from the Gossil file to a stock clone.
- **The check-ins.** A commit on `trunk` writes the same bytes as `fossil commit` writes for the same
  files, comment, user and date. Gossil uses the hashes, manifests and deltas of Fossil, so a check-in
  has the same hash in both programs. A manifest is the record of one check-in, and a delta stores a
  file version as its changes from another version. A commit on a private branch writes the bytes of
  `fossil commit --private`.
- **The proof.** Recipes of the source tree, such as `just shared-oracle`, `just branch-oracle` and
  `just delta-oracle`, run the same work in Gossil and in stock Fossil 2.29, and compare the results.

### What Gossil adds

- **Private branches by default.** `fossil commit --branch NAME` starts a public branch. `gos v commit
  --branch NAME` starts a private one, and `--scope shared` starts a public one.
- **Its own tables.** Gossil keeps the state of each working copy and a list of the private
  artifacts that it wrote in tables whose names start with `g_`. Stock Fossil does not read them.
- **Private records of a close.** `fossil branch close` of a private branch writes a public record,
  which names the private check-in. `gos v branch close` of a private branch keeps the record private.
- **Stricter branch names.** Fossil takes any branch name. Gossil refuses a name with a space or a
  colon, a keyword such as `tip`, the name `trunk`, and a name that starts with `gossil-private/`. So
  a branch name never reads as another kind of version name.
- **Private tags.** A tag of Gossil is private unless `--scope shared` makes it public. A tag of a
  private check-in is always private.
- **No forks.** Gossil refuses a commit that would fork, and has no `--allow-fork`. A fork that a stock
  clone pushes back stays readable, and `gos v status` warns of it. Merge the fork in a stock clone.
- **Tasks.** Gossil keeps the tasks of Gest as private Fossil tickets.
- **A lock against stock Fossil.** `gos v lock` makes stock Fossil refuse the Gossil file, for a server
  or an agent host, and `gos v unlock` lets it open the file again.
- **Explicit names.** Each `gos v` command, except `init`, `verify`, `backup`, `lock` and `unlock`, names the
  repository and the checkout with `--repository` and `--checkout`.

### Use stock Fossil on the Gossil file

Stock Fossil can read, clone and write the Gossil repository file, but not every stock command is safe
on it. Run stock Fossil on a stock clone. On the Gossil file, run only the exact command lines that
[Use Gossil with stock Fossil](fossil.md) lists as safe or tolerated, and treat each other form as
unsafe. The page also says what a stock clone gets after each Gossil action. It gives these cases, among others:

- **Safe.** The tested lines of a stock clone, push and pull without `--private` carry only the public
  check-ins. The tested stock commit, branch, plain tag and merge pushed back from a clone are public
  history for Gossil.
- **Shows private data.** `fossil server`, `fossil ui`, `fossil export`, a `--private` clone or push,
  and the stock reads of the file, such as `fossil timeline -R FILE`, show the private files and
  check-ins. A stock checkout of the Gossil file prints the names of private tags.
- **Destroys the Gossil tables.** `fossil rebuild`, `fossil all rebuild` after a `fossil open` or a
  `fossil info` of the file, `fossil scrub --private`, `fossil scrub --verily` and
  `fossil import --incremental`.

Give your team a stock clone, and keep the Gossil file to yourself. Before each stock command that
writes to the Gossil file, such as a pull, make a backup with `gos v backup`.

On a server or a computer where agents work, lock the Gossil file with `gos v lock`, as the section
[lock the repository against stock Fossil](#lock-the-repository-against-stock-fossil) shows. Each
stock command that opens the file as a repository then refuses the file.

### What Fossil has and Gossil lacks

This build of Gossil lacks some features of Fossil, such as merge, sync, renames, the stash, the web
interface, the wiki and the forum. Gossil reads a stock merge of a shared branch that renames no file.
It accepts the wiki pages that the tested lines of the stock wiki write to the file, and does not show
them. It writes no merge, rename or wiki page.

Use merge, sync, the wiki and the web interface in a
stock clone, as the section
[use stock Fossil for what Gossil lacks](fossil.md#use-stock-fossil-for-what-gossil-lacks) says. That
section also lists what to keep out of a clone that you pull from, such as forum posts. The section
[not yet in Gossil](#not-yet-in-gossil) lists the planned features.

## Not yet in Gossil

The features below are planned, and this build does not have them. Look for them in a later release:

- **Merge.** Gossil makes, closes and reopens private and shared branches, and adds and cancels tags.
  It cannot merge a branch.
- **Renames.** Remove the old path with `gos v rm`, and add the new one.
- **Two edits of one working file of a compartment.** Each working copy takes in the check-ins of a
  compartment that another one recorded, which means that it writes their working files. When both
  working copies changed one working file, Gossil cannot merge the two edits. The commit or the update
  then refuses and names the working file.
- **Sync, clone, pull and push.** Use a stock Fossil clone, as the section on sharing shows.
- **More forms of purge.** `gos v purge files` removes a path only from private check-ins. Gossil
  cannot yet purge a path of `trunk` or of another shared branch, before or after a push. It cannot
  yet remove every commit of a branch, as `fossil purge checkins` does, or carry a purge to your
  other computers.
- **The other issue commands.** Gossil runs `init`, `task create`, `task list` and `task show`. It
  refuses each other `gos i` command, such as `task update` or `task complete`, with status 69.
- **More of the binding of a commit to a trace and a task.** Gossil binds a Git commit to a change,
  by its ID or from the post-commit hook. It has no post-rewrite hook. So after a rebase or an amend in
  Git, the change has the new commits, but no record links each old commit to its new one. It
  shares or publishes no change.
- **More of the wikilinks.** `gos v links` reads no working file over a Git worktree, and no link to a
  Git commit. A commit and a land read no link, so only `gos v links --private` warns of a link to a
  private thing. Gossil keeps no table of backlinks.
- **A web interface and a server.** The groups `ui` and `serve` are planned.
- **More commands for files.** Gossil has no command `ls`, `annotate`, `blame`, `finfo`, `extras` or `clean`.
  `gos v status` lists the tracked files, and `gos v cat` prints a file of any version.
