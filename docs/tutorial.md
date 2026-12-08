# Tutorial

This tutorial takes you through one working day with Gossil, from an empty folder to a public check-in
and a list of tasks. It uses each command for files and tasks that this build runs. It is for a person who knows a
little Git and nothing of Fossil or Gossil. The order of the tasks follows the
[quick start guide of Fossil](https://fossil-scm.org/home/doc/trunk/www/quickstart.wiki).

If you come from Git, read the section [if you know Git or Fossil](#if-you-know-git-or-fossil) first. It
says which idea of Fossil and Gossil takes the place of each idea of Git.

Gossil keeps the history of your files and the tasks of your project in one repository file. Stock
Fossil 2.29 can read that file. Gossil adds a private scope. A file of the private scope stays in your
repository, and Gossil does not publish it. Use it for the notes of a coding agent, such as its plans and
its questions. Publish the code with a shared commit when it is ready.

The detailed guides are [Keep versions of your files](vcs.md) and
[Track issues beside your files](issues.md). The [command reference](cli.md) gives every flag of each
command.

## Words on this page

- **Repository.** One file that holds every recorded version and every task.
- **Checkout.** The folder where you edit the files. Each checkout has a name, such as `work`.
- **Check-in.** One recorded version of the files. A hash of 64 hexadecimal digits names it.
- **Scope.** The setting of each tracked file that tells whether public check-ins hold it. A **private**
  file stays in your repository. A **shared** file goes into public check-ins.
- **Trunk.** The line of public check-ins. A stock Fossil clone gets only these check-ins.
- **Tip.** The newest check-in.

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
gossil 0.36.2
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
project-id: 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b
server-id:  c735e2dc19bab4d37c0177aa190381455aa8c249
admin-user: me (initial remote-access password is "CLmnhtiBz2")
$ cd ~/demo/hello
$ gos v open --repository ~/demo/hello.gossil --checkout work --root ~/demo/hello
Opened checkout work at ~/demo/hello (repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b, head 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753)
```

`gos v init` records an empty check-in, which every later check-in follows. `admin-user` is your user
name. `gos v open` writes the file `.gossil/checkout.json`, which names the repository and the checkout.

Each later `gos v` command that runs in the folder, or in a folder below it, reads that file to find
the repository, as Git and Fossil do. It takes each path relative to the current folder. Outside a checkout,
the command stops and names `gos v open`. `--repository` and `--checkout` also work, and each one
must name what the file names.

`--date-override` gives a fixed date, so that the output of this page stays the same in each run. In
your own work, leave it out of `gos v init`.

## Track files and choose their scope

Your agent starts with a plan and a list of questions, in the folder `agent-notes`. Write the two files.
Then add the folder, so that Gossil tracks each file in it. A new file has no scope yet, so status shows it as
`unselected`:

```text
$ mkdir agent-notes
$ printf '# Plan\n\n- Write a greeting script\n' > agent-notes/plan.md
$ printf 'Ask which names to greet\n' > agent-notes/questions.md
$ gos v add --path agent-notes
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"agent-notes/plan.md"
A	unselected	"agent-notes/questions.md"
$ gos v scope --scope private --path agent-notes
Selected scopes: 2
```

The notes of an agent often hold half-finished ideas, wrong turns and names of people. Give them the
private scope, so that they never leave your repository. You can publish one of them later, by its exact
path, as the section [publish a private file](#publish-a-private-file) shows.

## Commit privately

`gos v commit` records the tracked files of one scope, and without `--scope` it records the private files.
Like Fossil, Gossil has no staging area, so a commit records each tracked file of its scope.
`--comment` says what the check-in changes. Without `--user`, the commit takes your user name from the
environment variable `USER`, as Fossil does, and prints it on the last line:

```text
$ gos v commit --comment "Plan the greeting script" --date-override 2026-12-01T09:01:00
Recorded private check-in: e2cc9466121f0e6d7ce78fc00f4512b08ff356fd36ff6619e6771dd2a1e25297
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

Add a line to the plan. `gos v status` lists each tracked file with its state and its scope. `E` marks
the edited file, and `R` marks a file that equals its last check-in. An edited file needs no second
`gos v add` before a commit:

```text
$ printf -- '- Take the name from the command line\n' >> agent-notes/plan.md
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"agent-notes/plan.md"
R	private	"agent-notes/questions.md"
```

In a folder below the root, each path is relative to that folder, as in `fossil status`:

```text
$ cd agent-notes
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
E	private	"plan.md"
R	private	"questions.md"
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

Commit the edit:

```text
$ gos v commit --comment "Plan the argument" --date-override 2026-12-01T09:02:00
Recorded private check-in: dc798bd792a575f058278c9081e1d275e48ae3ee58bb3405d46d7f602a551cd6
User: me (from USER)
```

`gos v timeline`, or `gos v log`, prints one line of JSON for each check-in, the newest first, for a
program to read. `--format text` prints the same check-ins for a person, as `fossil timeline` does.
The field `private` of the JSON tells whether the check-in stays in your repository, and the text marks
such a check-in `*PRIVATE*`. `gos v info` prints the check-in of the checkout and the heads of both
lines:

```text
$ gos v timeline
{"hash":"dc798bd792a575f058278c9081e1d275e48ae3ee58bb3405d46d7f602a551cd6","date":"2026-12-01T09:02:00","actor":"me","comment":"Plan the argument","private":true,"branch":"gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249","tags":["gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249"]}
{"hash":"e2cc9466121f0e6d7ce78fc00f4512b08ff356fd36ff6619e6771dd2a1e25297","date":"2026-12-01T09:01:00","actor":"me","comment":"Plan the greeting script","private":true,"branch":"gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249","tags":["gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249"]}
{"hash":"71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753","date":"2026-12-01T09:00:00.000","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"]}
$ gos v timeline --format text
=== 2026-12-01 ===
09:02:00 [dc798bd792] *PRIVATE* Plan the argument (user: me tags: gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249)
09:01:00 [e2cc946612] *PRIVATE* Plan the greeting script (user: me tags: gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
$ gos v info
repository: "~/demo/hello.gossil"
local-root: "~/demo/hello"
checkout: dc798bd792a575f058278c9081e1d275e48ae3ee58bb3405d46d7f602a551cd6
shared-head: 71da2f18545131285fd6ce9a8fa2c36b4b879fa52092ca689b3ee09db0020753
private-head: dc798bd792a575f058278c9081e1d275e48ae3ee58bb3405d46d7f602a551cd6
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
updated-from: dc798bd792a575f058278c9081e1d275e48ae3ee 2026-12-01 09:02:00 UTC
updated-to:   e2cc9466121f0e6d7ce78fc00f4512b08ff356fd 2026-12-01 09:01:00 UTC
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

`gos v update` with no version also goes to the tip. A commit at an older version would fork the line,
so Gossil refuses it with `would fork`. To keep such work, start a private branch with `--branch NAME`,
as the section [try an idea on a private branch](#try-an-idea-on-a-private-branch) shows.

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
R	private	"agent-notes/plan.md"
D	private	"agent-notes/questions.md"
$ gos v commit --comment "Answer the questions" --date-override 2026-12-01T09:03:00
Recorded private check-in: 1ab69d79e13281c07ff07716142154f9e1d0e3155ca2d19ac7461b573c0521ba
User: me (from USER)
$ ls agent-notes
plan.md
questions.md
```

## Make a shared commit and see what is public

The script is ready to publish. Write it and its readme, add both files and give them the shared scope.
Name each file that you share. Here `gos v scope --scope shared --path .` fails as a whole, because `.`
also selects the private plan. In a checkout with no private file, the same command would not fail. It
would give the shared scope to each file that has no scope yet, such as a new agent note.

Run a shared commit with `--dry-run` first, because nobody can take a public check-in back. The dry run
lists each file and the comment that the check-in would make public, and it records nothing:

```text
$ printf 'import sys\n\nprint("Hello, " + sys.argv[1])\n' > hello.py
$ printf '# Hello\n\nRun python3 hello.py NAME.\n' > README.md
$ gos v add --path hello.py --path README.md
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	unselected	"README.md"
R	private	"agent-notes/plan.md"
A	unselected	"hello.py"
$ gos v scope --scope shared --path hello.py --path README.md
Selected scopes: 2
$ gos v commit --scope shared --comment "Add the greeting script" --date-override 2026-12-01T09:04:00.000 --dry-run
PUBLISH README.md
PUBLISH hello.py
Public comment: "Add the greeting script"
Dry run, nothing recorded: the commit would record the shared check-in c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45 and the private check-in 4cea98a6733a0306a2b53d9788df57d8bcc2056e1fc200ac7a9a22faf7a29eb5
User: me (from USER)
$ gos v commit --scope shared --comment "Add the greeting script" --date-override 2026-12-01T09:04:00.000
Recorded shared check-in: c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45
Recorded private check-in: 4cea98a6733a0306a2b53d9788df57d8bcc2056e1fc200ac7a9a22faf7a29eb5
User: me (from USER)
```

The shared commit records two check-ins. The shared check-in is on trunk and holds the shared files only.
The private check-in follows your last private check-in, and holds the shared files and the private files.
`--limit 3` keeps the three newest lines of the timeline:

```text
$ gos v log --limit 3
{"hash":"4cea98a6733a0306a2b53d9788df57d8bcc2056e1fc200ac7a9a22faf7a29eb5","date":"2026-12-01T09:04:00.000","actor":"me","comment":"Add the greeting script","private":true,"branch":"gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249","tags":["gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249"]}
{"hash":"c23a08f36737f616e2511477bf4343e6cd6c0e97b5fac8fefebc0c6181c2fe45","date":"2026-12-01T09:04:00.000","actor":"me","comment":"Add the greeting script","private":false,"branch":"trunk","tags":["trunk"]}
{"hash":"1ab69d79e13281c07ff07716142154f9e1d0e3155ca2d19ac7461b573c0521ba","date":"2026-12-01T09:03:00","actor":"me","comment":"Answer the questions","private":true,"branch":"gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249","tags":["gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249"]}
```

Status shows the scope of each file, so you can see what is public. An update to `trunk` keeps your
private files, and no command shows the shared files alone yet. A stock Fossil clone holds only the
shared files, as the section on sharing shows:

```text
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	private	"agent-notes/plan.md"
R	shared	"hello.py"
```

The public line is the branch `trunk`, and the private line is a private branch of this repository.
`gos v branch list` lists both, with `#` before a private branch and `*` before the branch of the
checkout. `gos v branch current` prints the branch of the shared check-in of the checkout:

```text
$ gos v branch list
#  gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249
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
project-id: 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b
server-id:  c735e2dc19bab4d37c0177aa190381455aa8c249
admin-user: me (password is "BEaCDeif4g")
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
Fossil moved the branch, and `gos v update` moves the checkout there and keeps your private files. But
Gossil refuses some stock artifacts, for example a stock close of a private branch. The section
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds) of the guide
lists them, with the recovery of each. The recovery needs a backup, so run `gos v backup` before you
make the clone, as the section [back up the repository](#back-up-the-repository) shows.

Do not run `fossil all` on a computer that opened the Gossil file with stock Fossil. A `fossil open` or
a `fossil info` of the file adds it to the list of `fossil all list`, and a later `fossil all rebuild`
drops the `g_` tables.

After each later shared commit, push the new public check-ins into the clone. With `--once`, the Gossil
file does not store the clone as its remote:

```text
$ printf '\nIt greets NAME.\n' >> README.md
$ gos v commit --scope shared --comment "Say what the script does" --date-override 2026-12-01T09:05:00.000
Recorded shared check-in: d84369414a86f616206bed26ee3ef3e05151fce763d707352ad4922e411ff41e
Recorded private check-in: 945484c6db6f5b364a41f2ed351ed738669735370b3ebb962631cededc25a154
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 5  received: 0
Push done, wire bytes sent: 831  received: 301  remote:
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

The plan is now fit for your team to read. To publish a recorded file, give its exact path to
`gos v scope`. A folder never changes a stored scope, so `--path agent-notes` fails and changes nothing.

After the scope command with the exact path, status shows the scope of the version and the new scope.
The next shared commit publishes the bytes of the file on disk. The older versions of the plan stay
private. The push sends 2 artifacts, the shared check-in and the plan:

```text
$ gos v scope --scope shared --path agent-notes  # exit status 1
scope selection is immutable: "agent-notes/plan.md" already has the private scope. A directory or . never changes a stored scope; to move this file to the shared scope, name it: gos v scope --scope shared --path agent-notes/plan.md
$ gos v scope --scope shared --path agent-notes/plan.md
Selected scopes: 1
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	private>shared	"agent-notes/plan.md"
R	shared	"hello.py"
$ gos v commit --scope shared --comment "Publish the plan" --date-override 2026-12-01T09:06:00.000 --dry-run
PUBLISH agent-notes/plan.md
Public comment: "Publish the plan"
Dry run, nothing recorded: the commit would record the shared check-in 5d27006855a1c117694c10b767234d7328429a878978bcfa41588f31d8a247c0 and the private check-in beab238ce26d583c552dfbe3223a4ee3b2b9a076dbdeb0d09d8b600174c547f5
User: me (from USER)
$ gos v commit --scope shared --comment "Publish the plan" --date-override 2026-12-01T09:06:00.000
Recorded shared check-in: 5d27006855a1c117694c10b767234d7328429a878978bcfa41588f31d8a247c0
Recorded private check-in: beab238ce26d583c552dfbe3223a4ee3b2b9a076dbdeb0d09d8b600174c547f5
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 2  received: 0
Push done, wire bytes sent: 412  received: 301  remote:
$ fossil ls -R ~/demo/team.fossil -r trunk
agent-notes/plan.md
hello.py
README.md
```

A move the other way works the same. To make a shared file private, give it the private scope by its
exact path. The next shared commit then leaves it out of `trunk`, and the private line keeps it. Each earlier shared check-in, and
each clone of it, still holds the file. The section
[change the scope of a recorded file](cli.md#change-the-scope-of-a-recorded-file) of the command reference
gives the rules.

## Track work with issues

The `gos i` commands follow Gest, a task tracker. `gos i init` makes one Gest project and binds it to the
checkout. Run it in the checkout. Each later `gos i` command finds the repository through the checkout,
so it needs no `--repository`:

```text
$ gos i init
  ✓  initialized project  qykszkwv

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
  ✓  created task  tnmyvmzx

  title  Greet a list of names
$ gos i task create "Plan the greeting script" --status done
  ✓  created task  klyunnqw

  title  Plan the greeting script
$ gos i task list
tnmyvmzx  open         P1    Greet a list of names
$ gos i task list --all
klyunnqw  done         --    Plan the greeting script
tnmyvmzx  open         P1    Greet a list of names
```

Without `--description`, `gos i task create` reads the description from standard input when the input
is not a terminal, as Gest does. So when an agent runs the command with an input that stays open, the
command waits until the agent closes the input. Give `--description`, or run the command with
`< /dev/null`.

`gos i task show ID` prints one task. Use the short ID of your own run. The `ticket` line names the
Fossil ticket that holds the task:

```text
$ gos i task show tnmyvmzx
id           tnmyvmzxoknqypwtkkpzytlumoxkqvqs
title        Greet a list of names
status       open
priority     1
project      qykszkwvxzssmswuttllxvpqlwmktzpt
assigned to  none
metadata     {}
created at   2026-12-05T20:08:46.324062908Z
updated at   2026-12-05T20:08:46.324062908Z
resolved at  none
ticket       b3fae3567d24e007ef2d97fd92e451f8e1200545
artifact     66e6a15bd7f9862b70d03811068c4e37c5e9e14a7c22a1d8082e2b72dee907dc
description
    Read the names from a file, one on each line.
```

`task create`, `task list` and `task show` take `--json`, which prints the JSON of Gest. The [issue guide](issues.md) gives
the JSON, the input from stdin and the limits of this build.

## Try an idea on a private branch

A private branch keeps a line of work apart from the private line and from `trunk`. `gos v commit
--branch NAME` starts one. Its check-ins hold the files of both scopes as private content, so nothing of
the branch reaches a clone. Change the script to greet each name, and commit it on a new branch:

```text
$ printf 'import sys\n\nfor name in sys.argv[1:]:\n    print("Hello, " + name)\n' > hello.py
$ gos v commit --comment "Greet each name" --date-override 2026-12-01T09:07:00 --branch idea
Recorded private check-in: 5cba225da36cd6d4afad5c817f53aeed26a16d4e06177bfed9102eecfe7cd215
User: me (from USER)
$ gos v branch list
#  gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249
#* idea
   trunk
```

`gos v update` with no version stays on the branch of the checkout. `tip` names the tip of the private
line, and the name of the branch returns to it:

```text
$ gos v update tip
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: 5cba225da36cd6d4afad5c817f53aeed26a16d4e 2026-12-01 09:07:00 UTC
updated-to:   beab238ce26d583c552dfbe3223a4ee3b2b9a076 2026-12-01 09:06:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v update idea
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: beab238ce26d583c552dfbe3223a4ee3b2b9a076 2026-12-01 09:06:00 UTC
updated-to:   5cba225da36cd6d4afad5c817f53aeed26a16d4e 2026-12-01 09:07:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
$ gos v update
-------------------------------------------------------------------------------
checkout:     5cba225da36cd6d4afad5c817f53aeed26a16d4e 2026-12-01 09:07:00 UTC
changes:      None. Already up-to-date.
```

`gos v branch new NAME BASIS` starts a branch at any check-in, and leaves the checkout where it is.
`gos v branch close` marks the tip of a branch as closed, so that the plain list leaves it out.
`gos v branch reopen` takes the mark back. Fossil writes a public record of the close, which names the
private check-in. Gossil keeps the record private:

```text
$ gos v branch new --date-override 2026-12-01T09:08:00 later trunk
New branch: 1eaf494ebc6b29f073e3f33ab855a7d459457513cddc9aa938710f41b0588993
User: me (from USER)
$ gos v branch close --date-override 2026-12-01T09:09:00 idea
Saved new control artifact ca824eb1b37575112ad99ee71dfbc4edea77973b58568e91bab67e067ba5873f (RID 23).
User: me (from USER)
$ gos v branch list
#  gossil-private/c735e2dc19bab4d37c0177aa190381455aa8c249
#  later
   trunk
$ gos v update tip
UPDATE hello.py
-------------------------------------------------------------------------------
updated-from: 5cba225da36cd6d4afad5c817f53aeed26a16d4e 2026-12-01 09:07:00 UTC
updated-to:   beab238ce26d583c552dfbe3223a4ee3b2b9a076 2026-12-01 09:06:00 UTC
changes:      1 file modified.
 "gos v undo" is available to undo changes to the working checkout.
```

The [VCS guide](vcs.md#keep-work-on-a-private-branch) gives the rules of private branches.

## Share a branch

A shared branch is a public line of work beside `trunk`, for work that your team should see before it is
done. `gos v branch new NAME BASIS --scope shared` starts one, and each clone and push carries it. Its
check-ins hold the shared files only, as the check-ins of `trunk` do.

An update to the branch keeps your private files, and the private line follows you there. A shared
commit on the branch records the shared check-in and a private check-in beside it, as on `trunk`. A
private commit there records a private check-in. The push sends 3 artifacts, which are the two shared
check-ins and the new readme:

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
$ gos v commit --scope shared --comment "Explain the arguments" --date-override 2026-12-01T09:11:00.000
Recorded shared check-in: 2c55cd4da22c42e1ccb6c5ab0282295bf208768df280d534dc0a4cf28350ee71
Recorded private check-in: 34f856bf98986433654ced5d4695870d1eb1d6e423b64d6c7d4685794784e793
User: me (from USER)
$ fossil push ~/demo/team.fossil -R ~/demo/hello.gossil --once
Round-trips: 1   Artifacts sent: 3  received: 0
Push done, wire bytes sent: 1009  received: 301  remote:
$ fossil branch list -R ~/demo/team.fossil
   docs
   trunk
```

`gos v branch close` of a shared branch writes a public record of the close, as Fossil does, so the next
push sends it too. `gos v update trunk` goes back to `trunk`, and keeps the private plan:

```text
$ gos v branch close --date-override 2026-12-01T09:12:00 docs
Saved new control artifact 82e6977155a2675504584507f4f94837601b4f6392a12f922a1d1ef2501db264 (RID 28).
User: me (from USER)
$ gos v update trunk
UPDATE README.md
-------------------------------------------------------------------------------
updated-from: 34f856bf98986433654ced5d4695870d1eb1d6e4 2026-12-01 09:11:00 UTC
updated-to:   5d27006855a1c117694c10b767234d7328429a87 2026-12-01 09:06:00 UTC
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
$ gos v tag add --date-override 2026-12-01T09:14:00.000 try-next trunk
User: me (from USER)
$ gos v tag list trunk
branch=trunk
trunk
try-next
v0.1=first release
$ gos v tag find v0.1
{"hash":"5d27006855a1c117694c10b767234d7328429a878978bcfa41588f31d8a247c0","date":"2026-12-01T09:06:00.000","actor":"me","comment":"Publish the plan","private":false,"branch":"trunk","tags":["trunk","try-next","v0.1"]}
```

`v0.1` now works as a version name in every command, such as `gos v update v0.1`. `gos v commit --tag
NAME` tags the new check-in as it records it. `gos v tag cancel NAME VERSION` takes a tag off. The
[command reference](cli.md#tag-a-check-in) gives every rule of tags.

## Open a second checkout

One repository can have several checkouts, as in Fossil. Each checkout has its own files, version,
pending changes and undo. A second checkout suits a review of the shared files while your own work stays
as it is. Make a new folder and open a checkout there with a new ID. Open then checks out the tip of
`trunk`, as `fossil open` does, and prints the lines of `update`:

```text
$ mkdir ~/demo/review
$ cd ~/demo/review
$ gos v open --repository ~/demo/hello.gossil --checkout review --root ~/demo/review
Opened checkout review at ~/demo/review (repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b, head 5d27006855a1c117694c10b767234d7328429a878978bcfa41588f31d8a247c0)
ADD README.md
ADD agent-notes/plan.md
ADD hello.py
-------------------------------------------------------------------------------
updated-from: 71da2f18545131285fd6ce9a8fa2c36b4b879fa5 2026-12-01 09:00:00 UTC
updated-to:   5d27006855a1c117694c10b767234d7328429a87 2026-12-01 09:06:00 UTC
changes:      3 files modified.
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	shared	"README.md"
R	shared	"agent-notes/plan.md"
R	shared	"hello.py"
```

The private files stay in `~/demo/hello`, and the new checkout holds only the shared files of `trunk`.
So a second checkout shows the shared files alone.
A commit in one checkout changes nothing in the other. When both commit on the same branch, the second
commit is refused as `would fork`. Run `gos v update` in that checkout first, to move it to the new tip.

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

An agent can keep its logs, plans and transcripts in the checkout, for example under `.agents/`. Gossil
calls such a file an agentic file. The path roles of the repository are a list of patterns that
match the agentic files, and `gos v init` wrote the default list. `gos v roles show` prints it:

```text
$ gos v roles show
.agents/*
.claude/*
.jlog/*
.agent/*
```

When `gos v add` first tracks a file that a pattern matches, it gives the file the private scope. So the
log of the session needs no `gos v scope`. A private commit records it:

```text
$ mkdir .agents
$ printf 'Asked for a greeting script\nWrote hello.py\n' > .agents/session.log
$ gos v add --path .agents/session.log
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	private	".agents/session.log"
R	shared	"README.md"
R	shared	"agent-notes/plan.md"
R	shared	"hello.py"
$ gos v commit --comment "Keep the session log" --date-override 2026-12-01T09:15:00
Recorded private check-in: 237948bfe2026b443860a63eaa9e5515f5a72c63ce0ef4ec4b7505512eb1b208
User: me (from USER)
```

A stock clone gets no agentic file, because no shared check-in holds one:

```text
$ fossil clone ~/demo/hello.gossil ~/demo/check.fossil
Repository cloned into ~/demo/check.fossil
Rebuilding repository meta-data...
  100.0% complete...
Extra delta compression... none found
Vacuuming the database...
project-id: 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b
server-id:  c735e2dc19bab4d37c0177aa190381455aa8c249
admin-user: me (password is "Hq3SKdXmLe")
$ fossil ls -R ~/demo/check.fossil -r trunk
agent-notes/plan.md
hello.py
README.md
$ rm -f ~/demo/check.fossil
```

`gos v roles set PATTERN ...` replaces the list. A new list changes no stored scope, and gives the scope
only to a path that an add tracks for the first time. To publish one agentic file, name it in
`gos v scope --scope shared`. The list stays in your repository file, so each person keeps a list of
their own. The [command reference](cli.md#choose-the-agentic-paths) gives the rules of the patterns.

## Keep the code in Git

Your code can stay in Git while Gossil holds the traces of your agents and your tasks. Make the folder
of the checkout a Git worktree, and commit the code there:

```text
$ git init -q -b main
$ git add README.md hello.py
$ git -c user.name=me -c user.email=me@example.com commit -q -m "Add the greeting script"
```

Then register the Git repository in the source registry of the Gossil repository. `gos v source add`
reads the Git repository, writes nothing into it, and prints the registry ID of the new entry. It then
prints the lines that keep the files of Gossil out of Git:

```text
$ gos v source add --backend git --path .
qmvsznrwtyoxlpkukouxsvptyzqrlmkn
Add these lines to .gitignore or .git/info/exclude, so that Git does not see the files of Gossil:
.gossil/
.agents/*
.claude/*
.jlog/*
.agent/*
$ printf '.gossil/\n.agents/*\n.claude/*\n.jlog/*\n.agent/*\n' >> .git/info/exclude
$ git status --short
?? agent-notes/
$ gos v source list
qmvsznrwtyoxlpkukouxsvptyzqrlmkn	hello	git	sha1	~/demo/hello
```

Git no longer sees the files of Gossil and of the agents. It still sees `agent-notes/`, a plain folder of
the checkout, until you commit it to Git or ignore it. The entry is private, so a stock clone does not get it. This release only
registers the repository. A later release binds a Git commit to the trace check-in and the task of the
work. The [command reference](cli.md#register-a-git-repository) gives the refusals.

## Verify the repository

Each command above checks only what it reads and writes. `gos v verify` checks the whole repository. It
replays every check-in and every task, compares each table with that replay, and changes nothing. With
`--issue ID`, it checks one task:

```text
$ gos v verify --repository ~/demo/hello.gossil
verified: 15 check-ins, 3 issues, 16 tables compared
$ gos v verify --repository ~/demo/hello.gossil --issue tnmyvmzx
verified issue tnmyvmzxoknqypwtkkpzytlumoxkqvqs: ticket b3fae3567d24e007ef2d97fd92e451f8e1200545
```

The 15 check-ins are the eight check-ins of the private line, the two of the private branches, the three
shared check-ins of `trunk` and the two of the shared branch. The count leaves out the empty check-in of
`gos v init`. It also leaves out the records of the closes and the tags, which are not check-ins. The 3 issues are
the project and the two tasks.

## Back up the repository

The repository file holds all your work, so back it up. `gos v backup` makes the same copy as
`fossil backup`. The copy is safe while another `gos` command, such as a commit of your agent,
writes to the file. A plain `cp` at that moment can give a torn copy, which mixes two states of the
file. With a folder as the target, the backup gets the name of the repository file:

```text
$ mkdir ~/demo/backups
$ gos v backup --repository ~/demo/hello.gossil ~/demo/backups
Backed up repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b to ~/demo/backups/hello.gossil (790528 bytes)
The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.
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
Restored repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b at ~/demo/hello.gossil from ~/demo/backups/hello.gossil
The repository from before the restore is in ~/demo/hello.gossil.before-restore-20261207T101500Z; it holds all private data, so remove it once the restore is right
Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !. Run gos v rm again for each file removed after the backup, and gos v add for each file added after it. Run gos v verify --repository ~/demo/hello.gossil to prove the history
$ rm ~/demo/hello.gossil.before-restore-*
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
verified: 15 check-ins, 3 issues, 16 tables compared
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

Most ideas of Gossil come from Fossil, and the scope of a file is new in Gossil. Each part below says
what Git does, what Fossil does and what Gossil does. The facts of Fossil come from its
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
- **Gossil** has no index either. `gos v add` marks a path, and reads no byte of the file. A commit
  records each tracked file of one scope, as `fossil commit` with no file name does. It refuses a file
  name with status 69. An edit of a file of the other scope stays for a later commit.

`git status` also lists the files that nobody tracks. `fossil status` and `gos v status` list only the
tracked files. Fossil lists the others with `fossil extras`, and Gossil has no such command.

### Shared and private files

A scope is new in Gossil. It is a setting of each tracked file.

- **Git** tracks a file, and each clone gets it, or Git does not track it. The file `.gitignore` names
  the files that Git does not offer to track. A file that Git never tracked has no history.
- **Fossil** has no setting for one file. `fossil commit --private` makes a whole check-in private. Its
  branch then stays in your repository. A clone, sync, push or pull carries it only with `--private`.
- **Gossil** gives each tracked file the `shared` or the `private` scope. A shared file goes into public
  check-ins. A private file has a full history in your repository, and no later public check-in holds
  it. So a private file is like a file that `.gitignore` names, but with a history. A file that was
  shared before stays in each earlier public check-in, and in each clone of it.

A new file has no scope until `gos v scope` gives it one, and a commit refuses a tracked file with no
scope. An agentic file is the exception, because `gos v add` gives it the private scope.

Gossil does not read `.gitignore`. When `gos v add` walks a folder, it skips the paths that the
setting `ignore-glob` of the repository names. `gos v init` sets it to the Git folder `.git`. To change
the setting, run `fossil settings ignore-glob LIST -R FILE`. A reader of `.gitignore` is planned, as
an option that you turn on.

### The shared line and the private line

- **Git** keeps each commit local until `git push` copies it to a remote. You choose the branches
  that you push.
- **Fossil** turns on autosync by default. Then `fossil commit` pushes the new check-in to the remote
  at once, and `fossil update` pulls first. A sync carries every branch, ticket and wiki page. It
  carries no private branch unless the command has `--private`.
- **Gossil** records two lines. The shared line, on `trunk`, holds the public check-ins, and they hold
  only the shared files. A stock Fossil clone gets this line. The private line is a private branch,
  named `gossil-private/` and the server ID. Its check-ins hold the files of both scopes, and a
  clone or push carries them only with `--private`.

A private commit adds a check-in to the private line only. A shared commit records a public check-in.
When the private line has a check-in, the commit also records a private check-in that includes the
public one, as the section [make a shared commit](#make-a-shared-commit-and-see-what-is-public) shows.
`gos v info` prints the head of each line. Nobody can take a public check-in back, so run a shared
commit with `--dry-run` first.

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
  removes a check-in. `gos v branch close` and `gos v branch reopen` mark a branch.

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
  at a check-in that is not the newest of its line would fork the line. Gossil refuses it, and asks for
  `--branch NAME`.

### Update, checkout, switch and pull

- **Git** moves to a branch with `git switch NAME` or `git checkout NAME`. It carries your edits along,
  and refuses when the move would write over one. `git pull` fetches commits and merges them.
- **Fossil** does both with `fossil update`. With no version it goes to the newest check-in of the
  branch of the checkout, and with autosync it pulls first. Given a version, it goes there. It merges
  your edits into the new files.
- **Gossil** has `gos v update`. With no version, it goes to the newest check-in of the branch of
  the checkout. It never goes back to an older private check-in. It does not pull, because Gossil cannot sync.

`gos v update` and `gos v checkout` refuse to run while the checkout has an edit, and name each edit.
An update to a shared check-in, such as `trunk`, keeps your private files.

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
  of Fossil, and adds `latest`. `tip` and `latest` name the newest check-in of the private line, or
  of the shared line when the private line has no check-in. In Fossil, `tip` names the newest
  check-in of the repository.

`current` takes the place of `HEAD`, `prev` of `HEAD~1` and `trunk` of `main`. `trunk` names the
newest check-in of the shared line. Gossil does not yet read a date as a version, or a prefix such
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
| Keep a file from the public history | No command; a file is shared or not tracked | `fossil commit --private`, for a whole branch | `gos v scope --scope private --path PATH` |
| Publish a private file | No command | `fossil publish`, for whole check-ins or a branch | `gos v scope --scope shared --path FILE`, then `gos v commit --scope shared` |
| Stop tracking a file | `git rm --cached` | `fossil rm` | `gos v rm --path PATH` |
| List the changed files | `git status` | `fossil status` | `gos v status` |
| Record the edits | `git commit -a` | `fossil commit` | `gos v commit` |
| Start a branch | `git switch -c NAME`, then `git commit` | `fossil commit --branch NAME` | `gos v commit --branch NAME`, private, or with `--scope shared` |
| Close a branch | `git branch -d NAME` | `fossil branch close NAME` | `gos v branch close NAME` |
| Tag a version | `git tag NAME REV` | `fossil tag add NAME REV` | `gos v tag add NAME REV`, private, or with `--scope shared` |
| Make public check-ins | `git push` | `fossil commit` with autosync, or `fossil push` | `gos v commit --scope shared`, then `fossil push` from the Gossil file to a clone |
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
| Track tasks | No command | `fossil ticket` | `gos i task create`, `list`, `show` |
| Make stock Fossil refuse the repository file | No command | No command | `gos v lock`, `gos v unlock` |

## Gossil and Fossil

Gossil writes a Fossil repository file, and adds the private scope to it. Stock Fossil means the
`fossil` program of the Fossil project, at version 2.29.

### What stays compatible

- **The file.** A Gossil repository is a Fossil repository file. Stock Fossil reads it, for example
  with `fossil timeline -R FILE`, `fossil cat -R FILE` and `fossil clone`. `fossil push` copies its
  public check-ins from the Gossil file to a stock clone.
- **The public check-ins.** A shared commit writes the same bytes as `fossil commit` writes for the same
  files, comment, user and date. Gossil uses the hashes, manifests and deltas of Fossil, so a check-in
  has the same hash in both programs. A manifest is the record of one check-in, and a delta stores a
  file version as its changes from another version.
- **The proof.** Recipes of the source tree, such as `just shared-oracle`, `just branch-oracle` and
  `just delta-oracle`, run the same work in Gossil and in stock Fossil 2.29, and compare the results.

### What Gossil adds

- **A scope for each file.** Fossil makes only a whole check-in private, on a private branch. Gossil
  gives each file the shared or the private scope.
- **The private line.** A private line follows `trunk` and each shared branch. Its check-ins hold the
  private files beside the shared ones.
- **Its own tables.** Gossil keeps the state of the checkout, the scopes and the receipts of public
  check-ins in tables whose names start with `g_`. Stock Fossil does not read them.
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
- **Sync, clone, pull and push.** Use a stock Fossil clone, as the section on sharing shows.
- **The other issue commands.** Gossil runs `init`, `task create`, `task list` and `task show`. It
  refuses each other `gos i` command, such as `task update` or `task complete`, with status 69.
- **The binding of a Git commit to a trace and a task.** `gos v source add` registers a Git repository.
  The commands that bind a commit, `gos v change`, come in a later release.
- **A web interface and a server.** The groups `ui` and `serve` are planned.
- **More commands for files.** Gossil has no command `ls`, `annotate`, `blame`, `finfo`, `extras` or `clean`.
  `gos v status` lists the tracked files, and `gos v cat` prints a file of any version.
