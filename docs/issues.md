# Track issues beside your files

Gossil keeps the history of your files and the issues of your project in one
repository file. This page is for a reader who has built `gos` from source and
wants to see the issue commands work. It walks through one session from an
empty directory to tasks and check-ins in the same repository. Then it reads
that repository with stock Fossil, the Fossil 2.29 program that Gossil follows.

The issue commands follow Gest, a task tracker. A Gest project holds tasks,
and each task has a title, a status, a priority and a description. Gossil
stores each task as a Fossil ticket, a record that stock Fossil can read.

The output below is real output of this build. The only edit shortens the paths
to start with `~/demo`. The IDs, hashes and times differ in each run. The test
`tests/issue_demo.rs` runs the same steps and checks each output.

## Make a repository and record a file

Make the repository, then open a checkout in an empty directory. A checkout is
a directory whose files the repository tracks:

```text
$ mkdir -p ~/demo/work
$ gos v init ~/demo/demo.gossil
project-id: e11a10948be0b79e1159f51d7b89693bab4186fb
server-id:  1f07f5bb7fcdd26f943fb75ffea4c227d9518a34
admin-user: me (initial remote-access password is "LXaR3stVbQ")
$ cd ~/demo/work
$ gos v open --repository ~/demo/demo.gossil --checkout work --root ~/demo/work
Opened checkout work at ~/demo/work (repository e11a10948be0b79e1159f51d7b89693bab4186fb, head ea969fa75ea66defa9a7f57d31cec800b18c45437af074fc4789d169343b2e30)
```

Add a working file and record it on a private branch. A working copy is on one branch,
and each commit goes to that branch. The working copy starts on `trunk`, the shared branch.
`--branch demo` starts the private branch `demo`, as `fossil commit --private --branch demo`
does. The working copy is then on `demo`, and each later commit goes there. Private history
stays in this repository, and a push or a clone does not send it.

The date of a check-in must come after the date of the empty check-in that
`gos v init` made. Otherwise `gos v commit` exits with status 1 and prints
a message that starts `branch manifest date must follow all parents`. The dates are in UTC, and each
check-in must also come after the one before it. So in your own run leave `--date-override` out, and
each commit takes the time of the clock.

`me` is
the user name that `gos v init` prints as `admin-user`, so give `--user` your
own user name. Without `--user`, the commit takes the default user, as the
[CLI reference](cli.md#find-the-checkout-the-paths-and-the-user) says. In a checkout,
`--repository` and `--checkout` may be left out too:

```text
$ echo hello > README.txt
$ gos v add --repository ~/demo/demo.gossil --checkout work --path README.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"README.txt"
$ gos v commit --repository ~/demo/demo.gossil --checkout work --branch demo --user me --comment "Add the readme" --date-override 2026-11-25T14:00:00
Recorded private check-in: f6383cb72b0b72b11441bd80cd8ea9d15e7d2e1e3059ea4e976f99b5cb4736d4
```

## Make the Gest project

Run `gos i init` in the checkout. It makes one Gest project and binds it to the
checkout. The later issue commands then use the project of the checkout:

```text
$ gos i init
  ✓  initialized project  szxwzssq

  root  ~/demo/work
```

The short ID `szxwzssq` is the first 8 letters of the project ID. `gos i init` also
makes the private compartment `agent`, which holds the working files of agents. The
section [Keep the files of agents private](vcs.md#keep-the-files-of-agents-private) of
the VCS guide explains it.

Each working copy that `gos v fork` makes from then on shares the project, so the issue
commands work there without `gos i init`.

## Create tasks

`gos i task create TITLE` stores one private task. The second task below has a
description, a priority and the status `done`. With `--json`, the command
prints the task as Gest prints it:

```text
$ gos i task create "Write the guide"
  ✓  created task  lpswtmum

  title  Write the guide
$ gos i task create "Fix the parser" --description "The parser drops the last line." --priority high --status done
  ✓  created task  zsoopoor

  title  Fix the parser
$ gos i task create "Check stock Fossil" --json
{
  "assigned_to": null,
  "created_at": "2026-11-25T12:21:52.339358Z",
  "description": "",
  "id": "uwllrqzlnvkwuxlxworwvnqmvryzlmyt",
  "metadata": {},
  "priority": null,
  "project_id": "szxwzssqvlryqrtrztyotnrwspvtwurz",
  "resolved_at": null,
  "status": "open",
  "title": "Check stock Fossil",
  "updated_at": "2026-11-25T12:21:52.339358Z",
  "notes": [],
  "relationships": [],
  "tags": []
}
```

Gossil stores the priority `high` as the number 1. The [task create
section](cli.md#create-a-task) of the CLI reference gives every option.

Without `--description`, the command reads the description from stdin when stdin
is a pipe or a file, as Gest does. Without a title, the first `# ` heading of
stdin gives the title. So `gos i task create < plan.md` makes a task from a
Markdown file. Use stdin for a long description, because Linux refuses one
argument of more than 131,071 bytes. The section [Text from
stdin](cli.md#text-from-stdin) gives the rules.

## List the tasks

`gos i task list` prints the tasks of the project, the newest first. It leaves
out each task that is `done` or `cancelled`. With `--all`, it shows them too:

```text
$ gos i task list
uwllrqzl  open         --    Check stock Fossil
lpswtmum  open         --    Write the guide
$ gos i task list --all
uwllrqzl  open         --    Check stock Fossil
zsoopoor  done         P1    Fix the parser
lpswtmum  open         --    Write the guide
```

Each line gives the short ID, the status, the priority and the title. `--`
means that the task has no priority. With `--json`, the command prints a list
of the tasks:

```text
$ gos i task list --json
[
  {
    "assigned_to": null,
    "created_at": "2026-11-25T12:21:52.339358Z",
    "description": "",
    "id": "uwllrqzlnvkwuxlxworwvnqmvryzlmyt",
    "metadata": {},
    "priority": null,
    "project_id": "szxwzssqvlryqrtrztyotnrwspvtwurz",
    "resolved_at": null,
    "status": "open",
    "title": "Check stock Fossil",
    "updated_at": "2026-11-25T12:21:52.339358Z",
    "relationships": [],
    "tags": []
  },
  {
    "assigned_to": null,
    "created_at": "2026-11-25T12:21:50.901739Z",
    "description": "",
    "id": "lpswtmumnntmtkmlzwwklsulwswylvqz",
    "metadata": {},
    "priority": null,
    "project_id": "szxwzssqvlryqrtrztyotnrwspvtwurz",
    "resolved_at": null,
    "status": "open",
    "title": "Write the guide",
    "updated_at": "2026-11-25T12:21:50.901739Z",
    "relationships": [],
    "tags": []
  }
]
```

The JSON of a task is the same in `create`, `list` and `show`. Only the list
leaves out the empty `notes` field, as Gest does.

With `--branch NAME`, the list keeps only the tasks that have a commit on the
branch NAME of the code. A task has one when a live point of its change names
the task and a check-in of the code on NAME. A commit with a current change
writes such a point. The text output and the JSON output keep their form. The
command exits with status 1 when no branch of the code holds NAME. The
[issue read guide](issue-read.md#tasks-by-branch) gives the rule.

## Show one task

`gos i task show ID` prints one task. The ID can be a prefix of the task ID,
when no other task starts with it. Here `zs` names the done task. Use a prefix
of an ID from your own run:

```text
$ gos i task show zs
id           zsoopoorkotyulsvmpsmzwkyurrvnlzz
title        Fix the parser
status       done
priority     1
project      szxwzssqvlryqrtrztyotnrwspvtwurz
assigned to  none
metadata     {}
created at   2026-11-25T12:21:51.577902Z
updated at   2026-11-25T12:21:51.577902Z
resolved at  2026-11-25T12:21:51.577902Z
ticket       e3faa7a638bcd39e3b0cb02489be6026b357236b
artifact     675b687bb4d07b122f8c037e617747ae515579f7474357f63524c1c7a4f98d41
description
    The parser drops the last line.
```

The `ticket` line gives the ID of the Fossil ticket that holds the task. The
`--json` form prints the same fields as `create`. The [issue read
guide](issue-read.md) explains each field and the search by prefix.

## Record more files after the tasks

The file commands work as before after you create tasks. Record a second working file,
then read the history and the tracked working files. The working copy is on the branch
`demo`, so the commit goes there with no `--branch`:

```text
$ echo notes > NOTES.txt
$ gos v add --repository ~/demo/demo.gossil --checkout work --path NOTES.txt
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"NOTES.txt"
R	"README.txt"
$ gos v commit --repository ~/demo/demo.gossil --checkout work --user me --comment "Add the notes" --date-override 2026-11-25T14:05:00
Recorded private check-in: e3367192c76f6106257c3d2f59dcd62e6ea6aca56f514234a458597b17682eb3
$ gos v timeline --repository ~/demo/demo.gossil --checkout work
{"hash":"e3367192c76f6106257c3d2f59dcd62e6ea6aca56f514234a458597b17682eb3","date":"2026-11-25T14:05:00","actor":"me","comment":"Add the notes","private":true,"branch":"demo","tags":["demo"],"compartment":"main"}
{"hash":"f6383cb72b0b72b11441bd80cd8ea9d15e7d2e1e3059ea4e976f99b5cb4736d4","date":"2026-11-25T14:00:00","actor":"me","comment":"Add the readme","private":true,"branch":"demo","tags":["demo"],"compartment":"main"}
{"hash":"ea969fa75ea66defa9a7f57d31cec800b18c45437af074fc4789d169343b2e30","date":"2026-11-25T12:21:48.289","actor":"me","comment":"initial empty check-in","private":false,"branch":"trunk","tags":["trunk"],"compartment":"main"}
$ gos v status --repository ~/demo/demo.gossil --checkout work
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"NOTES.txt"
R	"README.txt"
```

`gos v timeline` lists the check-ins only, and not the tasks.

## Check the repository

Each command of the sections above checks only what it reads and writes.
`gos v verify` checks the whole repository. It replays every check-in and every
issue, compares each table with that replay and changes nothing. With
`--issue ID`, it checks only the rows of one task or project. The
[verify section](cli.md#verify-a-repository) of the CLI reference gives both
forms and their exit statuses:

```text
$ gos v verify --repository ~/demo/demo.gossil
verified: 2 check-ins, 4 issues, 15 tables compared
$ gos v verify --repository ~/demo/demo.gossil --issue zs
verified issue zsoopoorkotyulsvmpsmzwkyurrvnlzz: ticket e3faa7a638bcd39e3b0cb02489be6026b357236b
```

The 2 check-ins are the two private check-ins. The count leaves out the empty
check-in of `gos v init`. The 4 issues are the project and the three tasks.

## Read the repository with stock Fossil

Stock Fossil reads the same repository file. [Use Gossil with stock Fossil](fossil.md)
says which stock commands are safe on it. `fossil test-integrity` checks
every stored artifact. It finds the 3 check-ins, 5 tickets and 1 attachment. The
tickets are the project, the three tasks and the private record of the compartment
`agent`. The attachment belongs to that record:

```text
$ fossil test-integrity --parse -R ~/demo/demo.gossil
all 12 blobs checked: 0 errors
0 control artifacts failed to parse
9 total control artifacts
  3 manifests
  5 tickets
  1 attachments
low-level database integrity-check: ok
```

`fossil timeline` shows the check-ins and the tickets in one list:

```text
$ fossil timeline -R ~/demo/demo.gossil
=== 2026-11-25 ===
14:05:00 [e3367192c7] *UNPUBLISHED* Add the notes (user: me tags: demo)
14:00:00 [f6383cb72b] *UNPUBLISHED* Add the readme (user: me tags: demo)
12:21:52 [72f1dbc799] *UNPUBLISHED* New ticket [9dfb5cf383] "Check stock Fossil". (user: me)
12:21:51 [675b687bb4] *UNPUBLISHED* New ticket [e3faa7a638] "Fix the parser". (user: me)
12:21:50 [55d2174fdd] *UNPUBLISHED* New ticket [09303112e3] "Write the guide". (user: me)
12:21:50 [fcb1a5df44] *UNPUBLISHED* Add attachment gossil-compartment-4e04f6cbd7b4f05cc691067c961b1a1e366adf8880872623a12b5c90bcd7508c.json to ticket [63b8931dd9] (user: me)
12:21:50 [0536cde9c6] *UNPUBLISHED* New ticket [63b8931dd9] "agent". (user: me)
12:21:50 [e2239de3dd] *UNPUBLISHED* New ticket [12f8ca15f2] . (user: me)
12:21:48 [ea969fa75e] initial empty check-in (user: me tags: trunk)
+++ no more data (9) +++
```

`*UNPUBLISHED*` marks private content. Both check-ins are on the private branch
`demo`, and each has one parent. The ticket without a title is the project. The
ticket `agent` and its attachment are the record of the compartment `agent`.

`fossil ticket show` prints the ticket fields of each task, one row for each
task and one column for each field. The command below keeps four of the
columns. The `--user` value must be a user of the repository, such as the
`admin-user`, or Fossil prints `No such user` and the name. Do not add a ticket with
`fossil ticket add`. It crashes in the pinned Fossil:

```text
$ fossil ticket show 0 "gossil_kind='task'" --user me -R ~/demo/demo.gossil | cut -f 2,6,8,13
tkt_uuid	status	priority	title
09303112e37e88bb29792eeda4767a6b961b0b3d	"open"	null	"Write the guide"
e3faa7a638bcd39e3b0cb02489be6026b357236b	"done"	1	"Fix the parser"
9dfb5cf38352b84a4d505c81f4b41b05da412200	"open"	null	"Check stock Fossil"
```

Each value is the JSON value that Gest stores, so a text value is in quotes.

A stock `fossil push` to a clone sends no private check-in, no task and no record
of the compartment `agent`, because all of them are private. The push also
empties the list of artifacts to send. Every `gos` command and `gos v verify`
still pass after that push, and after a `fossil sync` or `fossil pull` that
receives nothing. A pull or sync that receives a public artifact
from the clone is not supported, and `gos v verify` then refuses the repository.
By default, a commit in a checkout of the clone has the same effect, because Fossil
autosync pushes the commit back into the Gossil file. Turn off `autosync` in the
clone, or point the clone at another remote, before you commit there.

## Rebuild a copy with stock Fossil

Run `fossil rebuild` on a copy only, and never on the repository that you use.
`fossil rebuild` makes the tables of Fossil again from the stored artifacts.
It drops each table whose name starts with `g_`, and Gossil keeps its own state
in those tables:

```text
$ cp ~/demo/demo.gossil ~/demo/copy.gossil
$ fossil rebuild ~/demo/copy.gossil
  100.0% complete...
$ fossil sql -R ~/demo/demo.gossil "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'g_*'"
121
$ fossil sql -R ~/demo/copy.gossil "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'g_*'"
0
```

Stock Fossil still reads the copy. `fossil test-integrity` reports 0 errors,
and `fossil timeline` and `fossil ticket show` list the same check-ins and
tasks. Only the row numbers of the tickets can change. `gos v open` and
`gos v verify` refuse the copy and leave it unchanged:

```text
$ mkdir ~/demo/other
$ cd ~/demo/other
$ gos v open --repository ~/demo/copy.gossil --checkout work --root ~/demo/other
this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP
$ gos v verify --repository ~/demo/copy.gossil
this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP
```

Both commands exit with status 78, and `gos v open` writes no file in
`~/demo/other`.

Run `just issue-demo` in the source checkout to repeat these checks with the
pinned Fossil 2.29. It runs the ignored test of `tests/issue_demo.rs`.

## Limits of this build

This build is the first part of the issue commands, and it has these limits:

- **Four commands run.** They are `init`, `task create`, `task list` and
  `task show`. Each other issue command exits with status 69.
- **Tasks are private.** No command shares a task or syncs it.
- **No command changes a task.** There is no edit, undo or delete, and a task
  has no tags, links, notes, iteration or assignment.
- **Backlinks are not built yet.** A title, a description, the metadata and a
  check-in comment may hold `[`, and Gossil stores the text as written. Fossil
  reads a link such as `[abcdef1234]` in that text as a backlink, and Gossil
  writes no `backlink` row for it. See [Link forms in the text](issue-ticket.md#link-forms-in-the-text).
- **The text output is provisional.** Its bytes can change. Use `--json` in a
  script.
- **Run `fossil rebuild` on a copy only.** Gossil refuses a rebuilt repository,
  as the section above shows.
- **Keep stock `gest` out of the checkout.** Stock `gest` keeps its tasks in a
  `.gest` folder, and `gos i` keeps them in the repository. Neither reads the
  other. So each issue command exits with status 78 in a checkout whose root
  holds a `.gest` folder. Move `.gest` out of the checkout, or run `gest` outside
  it.
