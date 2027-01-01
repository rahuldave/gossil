# CLI reference

The `gossil` executable initializes empty repositories, opens native checkouts
and has three delta file diagnostics and a
[glob diagnostic](#inspect-a-fossil-glob-list). It also has
[explicit add and tracked status](#add-explicit-paths-and-inspect-pending-additions),
[`rm` to stop tracking files](#stop-tracking-files), [commits](#commit-the-working-files)
and [recorded ancestry in pages](#read-recorded-ancestry).
`gos` is an alias for `gossil`, and `v` is an alias for `vcs`.
[Keep versions of your files](vcs.md) walks through the `vcs` commands from an
empty folder, and this page gives every flag of each command.
The [`issue` group](#issue-commands), or `i`, recognises each Gest command.
This build runs [`issue init`](#create-the-gest-project-of-a-checkout),
[`issue task create`](#create-a-task), [`issue task list`](#list-the-tasks-of-the-project)
and [`issue task show`](#show-one-task), and refuses the others.

Each diagnostic runs without a repository. Run it from this source checkout with `just gossil`, which builds
and runs the executable through Cargo. Cargo may print build messages on stderr.

| Command | Arguments | Successful output |
|---|---|---|
| `vcs test-delta-create` | `ORIGIN TARGET DELTA` | Writes `DELTA`; no stdout |
| `vcs test-delta-apply` | `ORIGIN DELTA TARGET` | Writes `TARGET`; no stdout |
| `vcs test-delta` | `FILE1 FILE2` | Prints `ok` and a newline |
| `vcs test-glob` | `PATTERN STRING ...` | Prints SQL, patterns and match indices |

```sh
just gossil vcs test-delta-create ORIGIN TARGET DELTA
just gossil vcs test-delta-apply ORIGIN DELTA TARGET
just gossil vcs test-delta FILE1 FILE2
```

Replace capitalized arguments with file paths. The commands accept exactly the
number of paths shown. Each diagnostic requires the `vcs` or `v` group.
The [help section](#get-help) says how to list the commands.
File data comes from paths and goes to paths. Stdin and stdout do not carry it.

## Find the checkout, the paths and the user

A `vcs` command that needs a checkout finds it as Fossil and Git do. It reads the
locator `.gossil/checkout.json` of the current folder, or of the nearest folder above
it, which `vcs open` wrote. The locator names the repository and the checkout, so
`--repository` and `--checkout` are optional. A flag that is given must name what the
locator names, and a conflict exits 1. Outside a checkout the command exits 1 with
`no checkout holds FOLDER`, and names `gos v open`.

A `.gossil` folder with no `checkout.json` exits 1 too, and names the `gos v open` that
writes the file again. The command first resolves each symbolic link in the path of the current folder.

| Commands | Repository and checkout |
|---|---|
| `info`, `add`, `rm`, `status`, `commit`, `update`, `checkout`, `revert`, `undo`, `redo`, `timeline`, `log`, `cat`, `diff`, `branch`, `tag`, `fork`, `close`, `user` | From the locator, or from `--repository` and `--checkout` that agree with it |
| `open` | `--repository` and `--checkout`, always |
| `init` | The file name of the new repository |
| `verify`, `backup`, `lock`, `unlock` | `--repository`; they need no checkout |
| `source add` | From the locator, or from a `--repository` that agrees with it; the checkout must have a project |
| `source locate`, `source forget`, `source publish` | From the locator, or from a `--repository` that agrees with it |
| `source list` | `--repository`, or the repository that the locator names; it needs no checkout |

Each `--path` of `add`, `rm`, `revert`, `cat` and `diff` is relative to the
current folder, as a file name of `fossil add` is. Below the root, the command joins the
path to the current folder and folds each `.` and `..` by name, as Fossil's
`file_tree_name` does. An absolute path must lie in the root of the checkout. A path
that leaves the checkout exits 1 with `file outside of the checkout: PATH`. In the
root, the command uses a relative path as written. When a folder name between the root
and the current folder is not UTF-8, a `--path` exits 1 with
`a folder name of the checkout is not UTF-8`, and the command changes nothing.

`status` prints each path from
the current folder, as `fossil status` does with its default setting
`relative-paths`. `add`, `rm`, `revert`, `cat` and `diff` name each path from the
root, as `fossil add`, `fossil rm`, `fossil revert` and `fossil diff` do.
`just path-oracle` compares these paths with the pinned Fossil.

A command that writes an artifact, `commit`, `branch new`, `branch close`,
`branch reopen`, `tag add`, `tag cancel` and `fork`, takes its user from `--user USER`. Without
it, the command takes the first of these, in the order of Fossil's `user_select`:

1. The default user of the checkout, which `gos v user default USER` sets. It is the
   row `default-user` of `g_vvar`, as Fossil keeps it in the table `vvar` of the
   checkout.
2. The default user of the repository, the row `default-user` of `config`, which
   `fossil user default -R REPO USER` sets.
3. The first of the environment variables `GOSSIL_USER`, `USER`, `LOGNAME` and
   `USERNAME` whose value is a login of the table `user`, as `gos v init` reads them.
   `GOSSIL_USER` takes the place of `FOSSIL_USER`. A name that the table lacks is
   skipped, as in Fossil.

With none, the command exits 1 with `cannot tell who you are`, and writes nothing. A
command that took the default prints `User: NAME (from SOURCE)` on standard output,
where `SOURCE` is `local check-out`, `repository` or the name of the variable. That
`User:` line comes last, except for the `NOTE:` of
[a tag and the notes of a compartment](#a-tag-and-the-notes-of-a-compartment), which
`tag add`, `commit --tag` and `branch reopen` print after it. A stored default, like
`--user`, need not be a login of the table `user`, because Gossil has no `user new`.
Fossil requires one.

`gos v user default [-v|--verbose] [USER]` works as `fossil user default` does in a
checkout. With `USER` it sets the default of the checkout, and an empty name or
`nobody` clears it. A `USER` over 4096 bytes exits 1 and stores no default. With no
`USER`, or with `-v`, it prints the user that a write would
take, and `-v` adds `(determined by SOURCE)`. Each other subcommand of `fossil user`
exits 69.

## Get help

Both executables print help. The help lists the groups and commands that this
build runs. It also names the planned groups, and marks them as not available.

| Command | Output |
|---|---|
| `gossil`, `gossil --help`, `gossil -h`, `gossil help` | Product help: the groups and the commands of `vcs` and `issue` |
| `gossil vcs`, `gossil vcs --help`, `gossil vcs -h`, `gossil vcs help` | Help of the `vcs` group |
| `gossil vcs COMMAND --help`, `gossil vcs COMMAND -h` | Usage of one command |
| `gossil vcs help COMMAND`, `gossil help vcs COMMAND` | The same usage of one command |
| `gossil issue`, `gossil issue --help`, `gossil issue -h`, `gossil issue help`, `gossil help issue` | Help of the `issue` group |
| `gossil issue task create --help`, `gossil issue help task create` | Usage of one issue command |

Each form works with `gos` in place of `gossil`, `v` in place of `vcs` and `i`
in place of `issue`. Help goes to stdout, and the executable exits with status 0.
A help request reads and writes no file.

The product help also names the planned groups `ui` (`u`) and `serve` (`s`).
This build does not run them.

`gossil --version` and `gossil -V` print `gossil` and the version, such as
`gossil 0.36.2`, and exit with status 0. The flag must be the only argument.

Before a group or a command name, `--help`, `-h` and `help` mean the same.
Several of them in a row count as one. So `gossil help help` prints the product help, and
`gossil vcs --help open` and `gossil vcs help help open` print the usage of `open`.

`init`, `new`, `info`, `branch`, `timeline`, `log`, `verify`, `backup`, `lock` and `unlock` print
their own help, which the sections below describe. So do `issue init`, `issue task create`, `issue task list`
and `issue task show`. Every other command prints its usage line and one
sentence about what it does. The help of `add` also gives its
[rules for compartments](#rules-of-add-for-compartments). When a group holds a command that runs, as `issue task`
does, its help names each command below it that runs. It also says that every other
command below it is not available.

After a `vcs` command, only a lone `--help` or `-h`
asks for help. The [issue section](#issue-commands) gives the rule after an issue command. With more arguments, the command parses `--help` by its own
grammar, so `vcs init -- --help` creates a file named `--help`. The word `help`
after a command is an ordinary argument, so `vcs init help` creates a repository
named `help`.

An unknown name fails with status 2 and two lines on stderr. The second line
points to the help:

```text
gossil: unknown command "frob"
Run "gossil --help" to list the commands.
```

An unknown command after `vcs` gives `gossil: unknown vcs command "NAME"`, then
`Run "gossil vcs --help" to list the vcs commands.` A planned group gives
`gossil: the group "NAME" is planned and not available in this build`. The
[issue section](#issue-commands) gives the errors of the `issue` group. A diagnostic
without its group, such as `gossil test-delta-apply`, is an unknown command too.
A help request with an argument after the command name, such as
`vcs help open extra` or `help vcs open status`, fails with status 2. The first
line on stderr is then `Usage: gossil vcs help COMMAND`.

## Issue commands

The `issue` group, or `i`, recognises every Gest command that the Gossil CLI
specification lists (CLI-02).
The top-level commands are `artifact`, `config`, `generate`, `init`, `iteration`, `migrate`, `project`,
`purge`, `search`, `self-update`, `tag`, `task`, `undo` and `version`, with
their subcommands. They keep the aliases of the Gest source:

- `a`, `i`, `p`, `t` and `u` stand for `artifact`, `iteration`, `project`, `task` and `undo`.
- `grep` stands for `search`.
- `new`, `rm`, `ls`, `view` and `edit` stand for `create`, `delete`, `list`, `show` and `update`.
  Under `iteration`, `rm` stands for `remove`.
- `delete` stands for `unset` under `meta`.

Help shows the aliases that Gest shows, and hides `a`, `i`, `t`, `u`, `grep`
and `delete` under `meta`, as Gest does.

This build runs `init`, `task create`, `task list` and `task show`, which the
[sections below](#create-the-gest-project-of-a-checkout) describe. The
[issue guide](issues.md) runs them in one session beside check-ins. The build recognises
each other command and refuses it:

```text
$ gos i task claim lkpunroy
gossil: issue task claim is not available in this build
```

The refused command then exits with status 69, the code of an invalid state. It reads and
writes no file, and it does not open or create a database. The parser checks
the command names only. Arguments after the last name, such as `lkpunroy`,
are not checked.

A `gos i` command refuses with status 78 in a checkout whose root holds a
`.gest` folder, the store of stock `gest`. `gos i` keeps its tasks in the
repository, and `gest` keeps its tasks in `.gest`. Neither reads the other.
To use `gos i` there, move `.gest` out of the checkout, or run `gest` outside it.
A `.gest` folder below the root does not count.

A `--help` or `-h` among the arguments prints the help of the command. So
does a cluster of short flags that reaches `h`, such as `-ah` after `task list`. Each letter
before `h` must be a flag of the command that takes no value, and no letter can come twice.
Only `v` can come twice, because Clap counts it. So `-vvh` asks for help, and `-aah` and
`-jjh` do not.

As in Clap, an option that takes a value
reads the rest of the cluster as its value, so `-sh` gives the status `h`.
Only `init`, `task create`, `task list` and `task show` read such clusters. After each
other command, only `--help` and `-h` print its help.
Clap also rejects a letter that repeats a flag of an earlier argument, but this build checks
each argument on its own. So Gest exits with 2 on `task list -a -ah`, and this build prints the help.
After `--`, `--help` and `-h` are ordinary arguments, so the build refuses
`gos i task claim -- -h` like any other claim.

| Input | Status | Message on stderr |
|---|---|---|
| A recognised command that this build does not run, such as `i undo` or `i t claim` | 69 | `gossil: issue PATH is not available in this build` |
| `artifact`, `config`, `generate`, `iteration`, `task` or a `note` group without a subcommand | 2 | `gossil: issue PATH needs a command` |
| An unknown name, such as `i frob` or `i task frob` | 2 | `gossil: unknown issue command "NAME"` |
| `i serve` or `i s` | 2 | The unknown-name message, because the root groups `ui` and `serve` replace Gest's server command |
| A help request with an argument after a command that has no subcommands, such as `i help task create x` | 2 | `Usage: gossil issue help COMMAND` |

`PATH` is the canonical command path, such as `task create`, even when the
user typed an alias. In the unknown-name message, `NAME` starts with the
canonical path of its group, so `i t frob` gives `"task frob"`. Each status 2
message has a second line that points to the help.

Gest runs `project`, `tag` and each `meta` without a subcommand, so each of
them gives status 69 when it stands alone. A name after one of them that is
not its subcommand is an argument, so `i p frob` also gives status 69. A help
request reads that name as a command name, not an argument, so `i help p frob`
and `i help t meta ID` give status 2 with the unknown-name message. A `--help`
or `-h` right after `project`, `tag` or `meta` also makes the next name a
command name. Then `i p --help frob` and `i t meta -h ID` give status 2 too. After
the argument, as in `i p frob --help`, the `--help` prints the help of the
command.

This build does not yet recognise the global options `-v`, `--no-color` and
`--no-pager`, or `--version` at the group root. Before a command name, they
fail as unknown names. `init` accepts the first three after its name, as the
next section says. `task list` and `task show` accept `--no-color` and
`--no-pager` after their names, and refuse `-v` with status 69.

### Create the Gest project of a checkout

`gos i init`, or `gossil issue init`, creates the Gest project of the open
checkout that holds the current directory. It stores the project as a private
project ticket, and it binds the checkout to that project. A project ticket is
the Fossil ticket that holds one Gest project, as the
[issue ticket guide](issue-ticket.md) says. All four forms of executable and group
run the same command.

First, make the checkout with `vcs init` and `vcs open --root`. Then run `init`
in the checkout root or in a folder below it:

```text
$ cd /home/alice/project
$ gos v init /home/alice/project.fossil
$ gos v open --repository /home/alice/project.fossil --checkout work --root /home/alice/project
Opened checkout work at /home/alice/project (repository fc0dd44fb5dcb4aaecff68e771149f0698cbec87, head 397b39fc09ae52025628af5f7fbddefae0bbf53301664e2965cc279e89141c4f)
$ gos i init
  ✓  initialized project  lkpunroy

  root  /home/alice/project
```

The short ID is the first 8 letters of the Gest ID of the project. The line
`root` names the checkout root. Gest prints the current directory there, and Gossil
prints the checkout root. The output has no color.

`init` takes no repository or checkout selection. It finds the nearest `.gossil`
marker at or above the current directory, and reads the locator that `vcs open`
published. The locator selects the repository and the checkout. The command then
admits them with the same rules as `vcs open`, configuration included. It never
creates a repository, a checkout registration or a locator.

In one transaction, `init` writes these rows:

- the rows of a private project ticket, as the
  [issue ticket guide](issue-ticket.md#bind-a-project-to-a-checkout) lists them
- one `g_project_binding` row, with the checkout ID, the Gest ID and the checkout root
- one `g_checkout_project` row, with the checkout ID and the Gest ID

The ticket ID is 40 random hexadecimal digits, and the Gest ID is random. The
date and both timestamps hold the current time. The user is the local login, the
first nonempty value of `GOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME`, or else
`root`. A failure before the commit leaves every byte of the repository unchanged.

In a second transaction, `init` makes the private compartment `agent`, with the four patterns
`.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`, as
[`gos v compartment new agent`](#make-a-compartment) does. It leaves out each pattern that a
compartment holds in any letter case. It skips this step when a compartment has the name `agent`
in any letter case, or when compartments already hold all four patterns.

When the write of `agent` fails, `init` reads the compartments again, because a `gos i init` in
another checkout may have made `agent` first. If that read finds a compartment `agent`, or finds
that compartments hold all four patterns, `init` passes. Otherwise `init` fails and keeps the
project, and its message says to run `gos i init` again. When the write lock stays busy, the
message is the one that every other command prints.

A second `init`, or an `init` in a folder below the root, prints the same message
for the bound project. When the compartment `agent` exists, it changes no byte. When `agent` is
missing, it makes the compartment.

Gest also keeps the project that it
finds. When the repository holds one live project, made in another checkout,
`init` binds that project and prints the same message, as Gest does. It writes only the two binding rows, and no ticket.
A working copy that `gos v fork` makes already shares that project, and `init` there binds nothing
new. After `init`, every `vcs` command still works, and `init` works
both before and after the first commit.

`init` accepts `--local`, `--no-color`, `--no-pager` and `-v`, `-vv` or
`--verbose`, and ignores each of them. The locator already selects the
repository, so `--local` changes nothing. Every other argument fails with
status 2:

```text
gossil: unexpected argument "--json" for issue init
Usage: gossil issue init [OPTIONS]
```

A lone `--help` or `-h` prints the help of `init`. The other exit statuses
follow CLI-05, the list of exit codes in the Gossil CLI specification:

| Case | Status | Message on stderr |
|---|---|---|
| Success, also for a checkout with a bound project, or a repository with one live project | 0 | None |
| An argument that `init` does not take | 2 | `gossil: unexpected argument "X" for issue init` |
| No marker, a marker without a locator, or a repository without `vcs open` | 78 | `gossil: no open checkout holds this directory; run gos v init and gos v open first` |
| A malformed locator | 78 | The locator error |
| A configured data directory that conflicts with the locator, or that holds no `gossil.db` | 78 | `configured storage conflicts with explicit repository` |
| A repository at an older catalog, or one that lost its Gossil tables | 78 | The message of the [exit section](#exit-status-and-errors) |
| A local login that is not UTF-8 | 78 | `gossil: the local login is not UTF-8; set GOSSIL_USER` |
| A failure of storage or admission, for example a changed binding row | 74 | The storage error, such as `unsupported project binding state` |
| A repository that holds a project ticket but not exactly one live project, while the checkout has no project | 74 | The refusal below |
| A missing repository file, or another I/O failure | 74 | The I/O error |
| A failed write of the success message to stdout, after the commit | 74 | `gossil: issue init kept the project, and stdout failed: ERROR` |

For a repository that holds a project ticket but not exactly one live project, the storage error
holds this text:

```text
issue init needs one project creation, a registered checkout with no bound project, and a repository with no project
```

This build has these limits:

- The project is private only.
- `init` writes no audit row and no undo history.
- `init` writes no selectors, tags or links.
- `init` binds the one live project that the repository already holds, as Gest
  does. Gest refuses several live projects as ambiguous. Gossil refuses them with
  status 74. It also refuses with status 74 a repository whose one project a user
  archived.
- Repositories of older Gossil versions are not supported.

### Create a task

`gos i task create TITLE`, or `gossil issue task create TITLE`, stores one private
task in the Gest project of the open checkout. Run `gos i init` first. All four
forms of executable and group run the same command. The aliases `new` and `t` work
as in Gest, so `gos i t new TITLE` is the same command too:

```text
$ gos i task create "Write the docs" -p high -m area=docs
  ✓  created task  nwlkpqzs

  title  Write the docs
```

The short ID is the first 8 letters of the Gest ID of the task. The output has no
color. The text form follows the success message of the pinned Gest source, and
its exact bytes are provisional. With `-q` or `--quiet`, the command prints the
short ID alone.

With `-j` or `--json`, the command prints the task as Gest's JSON envelope. The
envelope has the fields `assigned_to`, `created_at`, `description`, `id`, `metadata`,
`priority`, `project_id`, `resolved_at`, `status`, `title` and `updated_at`, and
then `notes`, `relationships` and `tags`. The last three are empty lists. The JSON
status of a task in progress is `inprogress`, as in Gest. With both `--json` and
`--quiet`, the command prints the JSON.

Like `init`, the command finds the repository and the checkout through the locator
of the nearest `.gossil` marker. It takes the project from the checkout binding
that `init` wrote. In one transaction, it writes the rows of one private task
ticket, as the [issue ticket guide](issue-ticket.md#rows-that-one-write-adds) lists
them.

The ticket ID is 40 random hexadecimal digits, and the Gest ID is random. The
date and both timestamps hold the current time. The user is the local login, as
for `init`. A failure before the commit leaves every byte of the repository
unchanged.

The command accepts these options of Gest:

| Option | Value |
|---|---|
| `-d`, `--description` | The description. Without it, the description comes from stdin, as the section [Text from stdin](#text-from-stdin) says. |
| `-p`, `--priority` | `0` to `4`, or `critical`, `high`, `medium`, `low` or `lowest` in any case |
| `-s`, `--status` | `open`, `in-progress`, `in_progress`, `inprogress`, `done` or `cancelled`, in any case. The default is `open`. `done` and `cancelled` also set `resolved_at` to the creation time. |
| `-m`, `--metadata` | `KEY=VALUE`, repeatable. A dotted key makes nested objects. `true`, `false` and numbers become JSON values, and other values become strings. |
| `--metadata-json` | A JSON object, repeatable, merged key by key after the `-m` pairs |
| `-j`, `--json` and `-q`, `--quiet` | The output forms above |
| `-r`, `--raw`, `--no-color`, `--no-pager`, `-v`, `--verbose` | Accepted, and they change nothing |

The parser follows the rules of Clap, the Rust parser of arguments that the Gest
source uses. A short option can take its value in the same word, as in `-p1`, and a long option after `=`, as in
`--priority=1`. Short flags can share one word, as in `-jq`. A word after `--` is
the title, even when it starts with `-`.

A `-h` inside a word of short flags, as in `-jh`, prints the help, by the rule of
the [issue section](#issue-commands). The help options differ from Clap in two cases.
Clap refuses `-d -h T`, because `-d` has no value. This build prints the help.
Clap also refuses `-j -jh T`, because `-j` comes twice. This build prints the help,
because it checks each word on its own.

The command refuses these inputs:

| Input | Status | Message on stderr |
|---|---|---|
| An unknown option, a second title, a repeated option other than `-m`, `--metadata-json`, `--tag`, `-l`, `--link` and `-v`, or a word that is not UTF-8 | 2 | `gossil: issue task create: PROBLEM`, then the usage line |
| A missing value, or a separate value that starts with `-`, such as `-p -1` | 2 | `gossil: issue task create: "--priority" needs a value` |
| A priority or status that Gest does not accept, such as `-p 5` or `-s closed` | 2 | `gossil: issue task create: invalid value for "--priority": ...` |
| `--phase` without `--iteration` | 2 | `gossil: issue task create: "--phase" needs "--iteration"` |
| `--assign`, `--batch`, `-i` or `--iteration`, `-l` or `--link`, `--phase` or `--tag` | 69 | `gossil: issue task create: --assign is not available in this build` |
| No title, and stdin is a terminal | 64 | `gossil: issue task create: task title is required` |
| No title, and stdin has no `# ` heading | 64 | `gossil: issue task create: no title provided and no # heading found in stdin` |
| Stdin that is not UTF-8 | 64 | `gossil: issue task create: stdin is not valid UTF-8` |
| Stdin of more than 999,998,976 bytes | 64 | `gossil: issue task create: stdin has more than 999998976 bytes, the most that one row of a task holds` |
| A failed read of stdin | 74 | `gossil: issue task create: reading stdin failed: ERROR` |
| A `-m` pair without `=`, a key of more than 32 parts, or `--metadata-json` that is not a JSON object | 64 | The Gest message, such as `gossil: issue task create: --metadata-json must be a JSON object` |
| A task artifact of more than 2,147,418,109 bytes, the ceiling of one artifact | 64 | `gossil: issue task create: the task has at least N bytes, more than the 2147418109 bytes of one artifact` |
| A task whose row in the table `ticketchng`, `event` or `g_gest_tasks` holds more than 999,998,976 bytes | 64 | `gossil: issue task create: the ticketchng row of N bytes is more than the 999998976 bytes of one row` |
| No open checkout | 78 | `gossil: no open checkout holds this directory; run gos v init and gos v open first` |
| A repository at an older catalog, or one that lost its Gossil tables | 78 | The message of the [exit section](#exit-status-and-errors) |
| A checkout with no project | 78 | `gossil: this checkout has no Gest project; run gos i init first` |
| A local login that is not UTF-8 | 78 | `gossil: the local login is not UTF-8; set GOSSIL_USER` |
| A failure of storage or admission, or another I/O failure | 74 | The storage or I/O error |
| A failure of the JSON output, after the commit | 65 | `gossil: issue task create kept the task, and JSON output failed: ERROR` |
| A failed write to stdout, after the commit | 74 | `gossil: issue task create kept the task, and stdout failed: ERROR` |

The command checks the usage errors first, and then the refused options. It then
opens the repository and checks the project. Then it reads stdin, when it needs
the text, and checks the title. The checks of the metadata and of the size of the task
come last. Gest checks the project, the title and the metadata in the same order.

#### Text from stdin

Like Gest 0.6.0, the command reads from stdin, the standard input, the text that
the arguments leave out. It reads stdin only when stdin is not a terminal, so a
pipe or a file gives the text:

```text
$ gos i task create "Write the docs" < notes.md
$ printf '# Fix the parser

The parser drops the last card.
' | gos i task create
```

These rules decide the title and the description:

| Arguments | Stdin is a pipe or a file | Stdin is a terminal |
|---|---|---|
| `TITLE` and `-d TEXT` | Title and description from the arguments; stdin is not read | The same |
| `TITLE` only | The whole of stdin is the description | The description is empty |
| No `TITLE` | The first line that starts with `# ` after its leading spaces gives the title, and the whole of stdin is the description, even with `-d` | Refused with 64 |

The title from a heading is the text after `# `, without the white space at both
ends. A line with `## ` or with only white space after `#` is not the title.
`-d -` gives the description `-`, as in Gest, and does not read stdin.

Use stdin for a description of more than 131,071 bytes. Linux refuses one
argument of more than that size, but it puts no such limit on stdin. The command
reads at most 999,998,976 bytes of stdin, the most that one row of a task holds.

In a script, stdin may be a pipe that no program writes to and that never ends.
Then `task create` without `-d` waits on it, as Gest does. When the task has no
description, give `-d ""`, or run the command with `< /dev/null`.

A loop that reads titles from a file gives the rest of that file to the first
task, as in Gest. In this loop, `task create` reads the stdin of the loop. So the
first task takes every line after its own title as its description, and the loop
then ends:

```sh
while read t; do gos i task create "$t"; done < list
```

Give each task its own stdin, such as `gos i task create "$t" < /dev/null`, or
give `-d`.

This build differs from Gest 0.6.0 in four cases:

- Gest opens `$EDITOR` for a missing description when stdin is a terminal.
  This build never opens an editor, so that description is empty.
- Gest stores an empty description for stdin that is not UTF-8. This build
  refuses that stdin with status 64 and stores nothing, so no text is lost.
- Gest stores a NUL byte of stdin, but `gest task show` prints the description
  only up to its first NUL byte. This build stores and prints the whole text.
- When the read of stdin fails, for example because stdin is a directory, Gest
  stores an empty description and exits 0. This build refuses with status 74
  and stores nothing.

`init` and `task create` check what they read and write in their own
transaction. So each of them sees each commit that another command made after
the open, and needs no second open for it. Each of them can wait for the write
lock longer than its timeout and refuse with `database is locked`.

A write waits up to 15 seconds for the lock. Fossil sets the same timeout, but
a `fossil commit` behind a held lock fails at once. The refusal
`database is locked` comes before the commit. After it, `init` and `task create`
open the repository again and try once more. So a write waits up to about 30
seconds in all. A second refusal gives 74, so many writes at once can still fail.

`task list` and `task show` take no write lock. They read one snapshot of the
repository from their open to their end, as the
[read commands](#read-commands-beside-a-writer) section says. So they answer at
once beside a writer, and many of them run at the same time.

This build has these limits:

- The command stores private tasks only.
- The command writes no audit row and no undo history, so a task that this build
  creates cannot be undone.
- A text field may hold `[`, and the command stores it as written. Gossil
  builds no backlinks yet, so the command writes no `backlink` row for a link
  in the text. See [Link forms in the text](issue-ticket.md#link-forms-in-the-text).
- The command writes no tags, links, iteration membership or assignment.
- Repositories of older Gossil versions are not supported.
- A task artifact holds at most 2,147,418,109 bytes, the ceiling of every
  artifact. One row of the tables `ticketchng`, `event` and `g_gest_tasks` holds
  at most 999,998,976 bytes, so the text of a task must also fit there. SQLite
  holds a row of at most 1,000,000,000 bytes, and 1,024 bytes are kept for the
  other values. The row of `ticketchng` holds the text as JSON, so a quote, a
  backslash or a control character takes more than one byte there. The row of
  `event` holds the title as HTML, so `<`, `>`, `&`, `"` and `'` take more than
  one byte there. The command refuses a larger row before it writes anything,
  because SQLite would store a value of more than 1,000,000,000 bytes as NULL
  with no error.
- A description of more than 131,071 bytes must come from stdin, because Linux
  refuses one argument of more than that size. The tests create a task of
  120,000 bytes through `-d` and a task of 1 MiB through stdin.
- A task needs a project that the repository holds and that is not archived.
- The cost of a write does not grow with the count of tasks. The
  [issue ticket guide](issue-ticket.md#how-many-issues-a-repository-holds)
  gives the measured times of each command at 100, 1,000 and 5,000 tasks.
- With many commands at the same time, a command can still refuse with 74 and
  `database is locked` after its one retry, and it stored nothing. When the
  write of the task waited too long, the message starts with
  `gossil: issue task create:`. When the opening of the repository waited too
  long, the message is the storage error alone, without that prefix.

### List the tasks of the project

`gos i task list`, or `gos i t ls`, prints the tasks of the project that `init`
bound to the open checkout. It finds the repository as `init` does, and it writes
nothing. The newest task comes first, and the list leaves out each task that is
`done` or `cancelled`:

```text
$ gos i task list
lqrooooo  in-progress  P1    Task o
lmommmmm  open         P1    Task m
```

The text output is provisional, as the [issue read guide](issue-read.md#text-output)
says. `--json` prints the JSON of Gest. The guide gives the order, the filters and
both forms of output. `task list` accepts these options:

- `-a` or `--all` adds the tasks that are `done` or `cancelled`.
- `-s STATUS` or `--status STATUS` keeps the tasks in that status. Without `--all`, a
  `done` or `cancelled` task stays out.
- `--branch NAME` keeps only the tasks with a commit on the branch NAME of the code.
  A task has such a commit when a live point of a change names the task and a
  check-in of the code on NAME. The point names the check-in as a member or as a
  version. Gest lacks the option. `private:NAME` and `shared:NAME` take the
  check-ins of one scope only, as in a version name. The
  [issue read guide](issue-read.md#tasks-by-branch) gives the rule.
- `-j` or `--json` prints JSON.
- `--no-color` and `--no-pager` change nothing.

The Gest pin is the Gest commit that this build follows. Its other options are
`--assigned-to`, `--limit`, `-t` or `--tag`, `-q` or `--quiet`, `-r` or `--raw`, and
`-v` or `--verbose`. The command exits with status 69 on each of them:

```text
gossil: issue task list option --limit is not available in this build
```

### Show one task

`gos i task show ID`, or `gos i t view ID`, prints one task. The ID can be the
full 32-letter Gest ID or a prefix of it that names one task. The command searches
the tasks of every project, as Gest does, but it still needs a bound project.
It accepts `-j` or `--json`, `--no-color` and `--no-pager`. It refuses `-q` or
`--quiet`, `-r` or `--raw`, and `-v` or `--verbose` with status 69. The
[issue read guide](issue-read.md#find-a-task-by-prefix) gives the search and the
output.

A read does not wait for a writer, as the
[read commands](#read-commands-beside-a-writer) section says. It meets
`database is locked` only while SQLite recovers or closes the log of another
process. It meets the error `locking protocol` only while another process
changes the log. Then `task list`
and `task show` open the repository again and read once more. They print the
output only after the read succeeds, so a second try does not print it twice. A
second refusal gives 74.

The two read commands exit with these statuses of CLI-05:

| Case | Status | Message on stderr |
|---|---|---|
| Success | 0 | None |
| A parser failure, such as an unknown option, an extra argument or no ID | 2 | `gossil: ` and the problem, then the usage line |
| A `--branch NAME` of `task list` that no branch of the code holds | 1 | `gossil: no branch of the code is named NAME; gos v branch list -a lists the branches` |
| An empty `--branch` NAME of `task list`, or one over 255 bytes | 1 | `gossil: a branch or tag name has 1 to 255 bytes, and this one is empty`, or `... and this one has SIZE` |
| A `--branch` prefix other than `private:` and `shared:` | 69 | `gossil: the prefix PREFIX: is not supported in this build; a branch name takes the prefix private: or shared:` |
| An option that this build does not support | 69 | `gossil: issue task COMMAND option --NAME is not available in this build`, where `COMMAND` is `list` or `show` |
| An invalid prefix, such as `L` | 64 | `gossil: Id prefix must contain only characters k-z, found 'L'` |
| A prefix that names no task | 66 | `gossil: not found: id prefix 'PREFIX'` |
| A prefix that names more than one task | 66 | `gossil: ambiguous id prefix 'PREFIX': matches N entities` |
| No open checkout holds the directory | 78 | `gossil: no open checkout holds this directory; run gos v init and gos v open first` |
| The checkout has no bound project | 78 | `gossil: this checkout has no Gest project; run gos i init first` |
| A failure of storage or admission, or an I/O failure such as a repository file that is gone | 74 | The storage or I/O error |
| A failed write to stdout | 74 | `gossil: cannot write the output: ERROR` |

The other failures of the locator and the configuration give the statuses that the
[`init` table](#create-the-gest-project-of-a-checkout) lists. The parser checks the
arguments before the command opens the repository. So a parser failure or an
unsupported option exits with 2 or 69 even outside a checkout. `task list` also checks
the NAME of `--branch` before the open. So an empty NAME, a NAME over 255 bytes or
another prefix exits with 1 or 69 outside a working copy too. Such a NAME exits with
1 or 69 also from a SQLite file that the checks of each command refuse.

## Initialize a repository

```sh
just gossil vcs init --admin-user alice --date-override '2026-11-18 12:34:56' NEW_REPOSITORY
just gossil vcs new --sha1 ANOTHER_NEW_REPOSITORY
```

Initialization accepts exactly one destination. Both executable names and both
group names support `init` and its `new` alias. The destination must be new.
The command refuses existing files, symlinks and SQLite recovery sidecars.

| Option | Behavior |
|---|---|
| `--admin-user USERNAME`, `-A USERNAME` | Set the initial administrator |
| `--date-override DATETIME` | Set the root date; default `now` |
| `--sha1` | Use SHA1 for the initial root, and store the hash policy `0` (sha1) in place of `2` (sha3) |
| `--help`, `-h` | Print initialization help and exit successfully |
| `--` | Treat following arguments as literal destination names |

Long value options also accept `--name=value`. Without an explicit administrator,
the command selects the first nonempty value from `GOSSIL_USER`, `USER`,
`LOGNAME` and `USERNAME`, in that order. If all are absent or empty, it uses `root`.
No preference file is read or created.

Administrator bytes reach native validation unchanged. The storage API requires valid UTF-8.
Repository filenames retain native bytes, including names beginning with `file:`.
Dates must be UTF-8 and accepted by the native date provider.

The receipt prints the committed project and server identifiers, administrator
and initial remote-access password. Keep that password private. A receipt write
failure returns status 1 after commit and leaves the repository initialized.
Other initialization failures also return status 1. Initialization help returns 0.

The command creates an empty native root without a checkout. Templates, project
display fields and global preference options are unsupported and rejected before
creation. Use the separate open command below to register or reopen one
empty-root checkout. The commit command below records a check-in on the branch of the working copy.
The bounded `timeline` and `log` commands below expose the
[`recorded_timeline` API](native-storage.md#read-recorded-checkout-ancestry).
Revision selection and broader history commands remain deferred.

An already installed mini-VCS preview has a separate
[command contract](working-with-repositories.md#try-the-installed-development-preview).
This guide does not record a new installation or publication.

## Open a native checkout

First registration binds one existing directory to a new checkout of the
repository. A repository holds any number of checkouts, as a Fossil repository
does. Each has its own working files, version, pending changes, undo state and
update journal. The locator is an owner-local lookup file at
`ROOT/.gossil/checkout.json`.

```sh
gos v open --repository PATH --checkout ID --root ROOT [VERSION]
```

| Option | Behavior |
|---|---|
| `--repository PATH` | Required existing local repository database |
| `--checkout ID` | Required exact checkout ID, with UTF-8 text, new for a first registration |
| `--root ROOT` | Existing directory for explicit first registration or same-root reopen |
| `VERSION` | The version that a first registration checks out, by any name that `update` takes, except `point:PREFIX` |

Options take separate values and each may appear once, in any order. Unknown
options, duplicate options, a second positional argument and missing values
fail. Open has no `--register`, `--name=value` or default repository selection.
The flags of `fossil open` that this build lacks, such as `--empty`, `--force`,
`--keep`, `--nested` and `--reopen`, exit 69. A lone `--help` or `-h` prints the
usage of `open`, as the [help section](#get-help) says. Use either `gossil` or
`gos`, with either `vcs` or `v`.

For first registration, create the repository separately with `vcs init`, then
supply `--root`. Open requires an existing database and never creates one. When
the repository has a check-in other than its shared root, or when `VERSION` is
given, open then checks out a version, as `fossil open` does. The version is
`VERSION`, or the tip of `trunk` without it. A `VERSION` of a private branch puts the
new working copy on that branch, and the working copy holds the tree of that check-in.

Open also writes the working files of each private compartment at the notes of that version. Over a
Git worktree, it writes them at the newest check-in of the one branch of the compartment. The section
[Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) gives the rules.

Open checks out the version through `update`, with all its rules, so the update refuses by name a file
in the folder that the version would overwrite. When the update is refused, the
checkout stays registered at the shared root, and the message says to run
`gos v update`.

The root can contain ordinary files and nested Git repositories. Their bytes
remain unselected and unchanged unless the version holds the same path. Native
VCS open requires no issue, project or author initialization.

A second checkout must not overlap the first, as `fossil open` refuses a nested
checkout with `there is already an open tree`:

- A checkout ID that is already registered is refused with
  `checkout ID is already registered, at ROOT`.
- A folder inside another checkout is refused, because discovery finds its
  marker first.
- A folder that holds another checkout is refused with
  `this folder holds the open tree of checkout ID, at ROOT`.

Open checks only the facts whose cost does not grow with the history. It checks
the database facts of every checkout, and reads the folder of the selected
checkout only. So a moved or deleted folder of one checkout never blocks a
command of another checkout, `verify` or a command that names only the
repository. `gos v verify` checks the whole history. The command refuses a
repository at an older Gossil catalog, 2, 4, 5, 6, 7, 8, 9 or 10, before any effect,
with exit 78. The [storage guide](native-storage.md) defines those catalog formats.

Native admission of the selected checkout checks the repository and owner
binding, canonical root, device/inode, registration and checkout keys. The
locator cannot replace those checks. See
[native storage](native-storage.md#register-one-existing-directory) for
identity, root and resource limits.

### Reopen and recover

For an existing registration, omit `--root` and invoke open from its root or a
nested directory:

```sh
cd ROOT
/path/to/gos v open --repository PATH --checkout ID
```

Use an absolute database path when changing directories. Open searches from the
canonical current directory toward the filesystem root and stops at the nearest
`.gossil` marker. It does not skip an incomplete, unsafe or conflicting marker
to select an ancestor. Explicit repository and checkout flags must agree with
both the locator and admitted database registration.

An explicit `--root` preserves that exact requested root. If discovery finds a
marker at an ancestor, first registration refuses rather than reusing the
ancestor checkout. Repeating open with the same root and an existing valid
locator reuses the admitted registration and syncs the locator directory.

If `checkout.json` is missing, rootless open can reconstruct it from the exact
existing registration. When no marker exists, run from the registered root
itself. Recovery authenticates exactly one matching registration and preserves
its identities, native keys and registration count. It allocates no checkout
and repairs no database state. It writes only the
[restore guard](#the-restore-guard), because the repository file that it names can
be an older copy.

An incomplete marker prevents a new registration
through `--root`. Malformed or conflicting locators remain conflicts and are
never replaced.

### Configuration before mutation

Open loads inherited Gest configuration from the invocation directory, even
when `--root` names another directory. Explicit repository flags do not bypass
configuration checks. Layers merge in this order, with later values taking
precedence:

1. The file named by `GEST_CONFIG`, or the platform configuration directory's
   `gest/config.toml` when that variable is absent.
2. Each ancestor from the filesystem root through the canonical invocation
   directory, reading `.config/gest.toml` then `.gest.toml` in each directory.
3. Environment values with the `GEST_` prefix. Double underscores separate
   nested keys, and key names become lowercase.

A usable absolute `storage.data_dir` explicitly selects `gossil.db` inside that
directory. Its canonical existing database must match `--repository`. A
directory that holds no `gossil.db` conflicts too. The exact
uppercase `GEST_STORAGE__DATA_DIR` accepts an absolute native-byte path without
UTF-8 loss. An effective relative path is not an explicit selection and does
not revive a value from an earlier configuration layer.

Malformed TOML, unreadable configuration files and invalid table or value types
fail before marker or database mutation. A configured `database.url` or
`database.host` is unsupported and also fails, including with explicit CLI
flags. These errors do not print the configured provider value. The refusal of
either setting names the file or the `GEST_` variable that sets it, and says to
remove the setting or to run `gos` outside the folder that it covers. Typed I/O, TOML
and JSON causes remain inspectable through the retained error chain. Configuration
supplies no implicit database creation or fallback through an incomplete marker.

The configuration adapter retains Gest's MIT attribution at pinned source
`eaf821b19c3cf75b99d22e1cc70e0eff4a3562a8` in `src/checkout_config.rs`.

### Locator bounds and permissions

The locator contains exactly `version`, `repository_path_hex`, `repository_id`
and `checkout_id`. Version is integer 1. The path is the actual absolute Unix
database filename, encoded as lowercase hexadecimal without losing native
bytes. The repository ID is the admitted 40-character lowercase identity.
The checkout ID names the real persisted registration.

Reading is bounded to 65536 bytes, including whitespace. Parsing rejects
unknown or duplicate fields, trailing data and malformed versions, identities
or path encodings. Decoded database paths are bounded to 16384 bytes and must
be absolute and NUL-free. Locator checkout IDs are bounded to 8192 UTF-8 bytes.
The native registration API separately requires its smaller 1024-byte ID limit.

The marker and locator must belong to the effective user and must not be
symlinks. A marker must be a directory without group or other write permission.
A locator must be a regular file without group or other permissions. New marker
directories use mode 0700, and new temporary files use mode 0600. Open refuses
unsafe objects and preserves their bytes and permissions.

### Publication failures

First registration prepares complete bounded locator bytes in an exclusively
created temporary file inside the marker directory. It flushes and syncs that
file before changing the database. After checked registration commit, it
publishes through a hard link that cannot overwrite `checkout.json`, then syncs
the marker directory. An identical existing locator also requires directory sync.
There is no replacement or copy fallback when linking fails.

| Failure phase | Preserved result and next action |
|---|---|
| `Preflight` | No new registration was committed by this locator attempt; resolve the input or namespace conflict |
| `CommittedUnpublished` | Registration remains committed; retry without `--root` from the registered root to reconstruct the missing locator |
| `DurabilityUnconfirmed` | Locator is present but directory durability is unconfirmed; preserve it and retry the same admitted open |
| `Published` | Locator is present and its directory was synced; owned temporary cleanup failed |

Cleanup targets only this attempt's temporary pathname with its recorded
identity. Unrelated crash leftovers and replacement objects are preserved.
Callers must keep the namespace stable. The contract does not promise atomic
filesystem/database commit or protection against hostile concurrent replacement.
After all durable locator pins are lost, recovery cannot prove historical
identity against malicious database substitution.

Success prints `Opened checkout ID at ROOT (repository REPOSITORY_ID, head HEAD)`
and returns status 0. `HEAD` is the head of the working copy. A first registration
that checks out a version then prints the lines of `update`, and `HEAD` is that version.

Failures return status 1 with a diagnostic on stderr.
Locator diagnostics name their publication phase. Internal error categories do
not change this process exit status. The one exception is a repository at an
older Gossil catalog, which returns status 78, as
[Exit status and errors](#exit-status-and-errors) says.

A receipt write failure can occur after
successful publication. It preserves the committed registration and locator,
so a failed command does not imply that nothing committed.

## Close a checkout

`close` removes the registration of one checkout, as `fossil close` does. It
keeps every working file, and removes only the locator and the `.gossil` folder.

```sh
gos v close --repository PATH --checkout ID [-f|--force]
```

When it runs in the folder of the checkout, close first finishes an update that
stopped. It then refuses an edit, an addition or a removal that
no commit holds, with `there are unsaved changes in the current check-out`, as
Fossil does. `gos v status` lists the paths. `--force`, or `-f`, closes the checkout with
those changes. The record of the changes is then lost, and the files stay as they are.

A checkout whose folder is gone or moved can be closed from any folder, with
`--force`. Close never reads the files of such a folder. A folder that still
holds the checkout but is not the current folder is refused, so that its pending
changes are never dropped unseen.

With `--force` in a moved folder, close first tries to close the checkout of
this folder. It then tries to close a checkout whose folder is gone. When both
fail, close prints the first refusal.

Close refuses the last checkout of a repository that holds a check-in other
than its shared root, with
`cannot close the last checkout of a repository with history; open another
checkout first`. Only check-ins count, so a task or a tag alone does not block
the close. Fossil lets a user close the last checkout. Gossil keeps at least one checkout, so that the
generations of the checkouts still bound the walk of the history.

Success prints `Closed checkout ID; its files stay in ROOT`, or
`Closed checkout ID, whose folder ROOT is gone or moved`.

## Move a checkout or a repository

Each checkout is bound to the device and inode of its folder. Gossil refuses a
command of a checkout whose folder moved, or was deleted and made again. Its
message names both ways out:

```text
checkout root ROOT unavailable; if the folder moved, run gos v open --repository REPO --checkout ID in its new place to bind it again; if it is gone, run gos v close --repository REPO --checkout ID --force to remove the checkout
```

Run `gos v open --repository REPO --checkout ID` without `--root`, in the new
folder that holds the moved `.gossil` folder. Open then binds the checkout to that
folder again, and prints `Bound the moved folder of checkout ID again, at ROOT`.
It refuses when the old folder still holds the checkout, because the new one is
then a copy:

```text
checkout ID is still at OLD, so this folder is a copy; remove its .gossil folder and run gos v open --root . --checkout NEW to open it as a new checkout
```

Open refuses a locator whose repository ID differs from the ID of the file that
`--repository` names. It changes nothing:

```text
the locator of this folder names another repository than PATH; nothing was changed
```

The same command binds a moved repository file. Only `open` accepts a locator whose
repository path is gone. Open checks the repository ID of the file
that `--repository` names against the locator, rewrites the locator, and prints
`Bound the moved repository of checkout ID again, at ROOT`. Every other command
refuses such a locator with the same advice. An issue command takes the path from
the locator. It prints this refusal, and so does a command that names the old path:

```text
the repository PATH is gone; if it moved, run gos v open --repository NEW --checkout ID in this checkout to bind it again
```

This refusal is an I/O error, so an issue command exits with status 74. Fossil does the same work with
`fossil open --reopen` and `fossil test-move-repository`.

## Add explicit paths and inspect pending additions

This source checkout gives `vcs add` and `vcs status` at any head of the
working copy, a public or a private check-in. Add records tracking metadata for files,
and for every file under a directory. Status lists
all tracked paths and their state. The state is a pending
addition, a recorded path, an edited file, a pending removal or a missing file.
Use the commit command below to record the files.

First, use `vcs open` to publish or recover the locator.
Then run these commands from the registered checkout root or one of its descendants:

```sh
/path/to/gos v add --repository /absolute/history.gossil --checkout work --path notes/plan.md --path notes/review.md
/path/to/gos v add --repository /absolute/history.gossil --checkout work --path src
/path/to/gos v status --repository /absolute/history.gossil --checkout work
```

`--repository` and `--checkout` may each be given at most once, and each one left out comes from
the locator, as the section [find the checkout, the paths and the user](#find-the-checkout-the-paths-and-the-user) says. Repeat `--path PATH` for each file
or directory. There are no positional path lists. Each path is UTF-8 and relative to the
current folder, as a file name of `fossil add` is, so `.` names the current folder, and
the registered root when the command runs there. Add and rm print each path from the
registered root, and status prints each path from the current folder.

Status accepts no paths. It takes `--hash` at most once, with no value, as `fossil status --hash` does.
It takes `--compartment NAME` at most once. Status lists the working files of each compartment in a
group of its own, as the section [Read the code and the compartments](#read-the-code-and-the-compartments)
says.

Add also takes `--dotfiles`, `--ignore CSG` and `--clean CSG`, each at most once.
They change only the walk of a directory, as
[Add every file under a directory](#add-every-file-under-a-directory) says.

Neither command accepts `--json`, `--root` or `--scope`.
A lone `--help` or `-h` prints the usage of the command.
Both executable names and both group aliases use this grammar.

A path that add names must be an existing regular file or directory. Add rejects absolute paths, empty
components, `..`, a `.` other than the whole path, backslashes, symlinks and special files. It rejects
duplicate paths within a batch, and a case or directory alias of another path that stays tracked.
It also rejects a named file whose last name is a name
of the Fossil checkout database, such as `d/_FOSSIL_`. It rejects the legacy name
`.fos` at the root too. But add walks a named directory with such a name, as
Fossil does.

Add also rejects a named directory `.gossil`, and a named path inside one, at
any depth and in any letter case, such as `d/.gossil` or `d/.Gossil/checkout.json`.
Such a directory holds the locator of a checkout. Add still tracks a file called
`.gossil` below the root when the command names it.

On macOS, paths must also be ASCII. This implementation rejects non-ASCII
paths because their filesystem name comparisons have not been qualified.

Add and commit guard the `.gossil` namespace, the selected database, its SQLite
sidecars and the locator `.gossil/checkout.json`. The guard stops them from taking
these files into a check-in by accident. Such an accident comes from a hard link, a
rename or a checkout inside the directory of the database. Add and commit identify the database,
the sidecars and the locator by device and inode, so they refuse a hard link in the
checkout to one of them. They refuse such a link before they open it, because the
close of a descriptor of the database would drop the locks that SQLite holds on it.

Four cases are outside the guard. One is a second mount of the directory of the
database, such as an overlay, FUSE or NFS mount. Another is a write-ahead log (WAL)
of SQLite that someone renamed out of that directory before the command started. The
third is a WAL that someone linked into the checkout, and that SQLite then deleted
when its last connection closed. The fourth is a rename of the directory of the
database, or a swap of the database, while the command opens the database.

The person who sets up any of these cases can already read the database, and a
private check-in of it damages nothing. In the fourth case, a hard link to the
database or a sidecar can also make the command drop the locks of SQLite on that
file. But that person can already write to the database. The section
"Track native pending additions" of `docs/native-storage.md` gives the details.

Parent directories and leaves are opened
without following symlinks, and their identities are rechecked before commit.
Add and commit check the path of the checkout root once before the first file
and once after the last. If the path names another directory after the last
file, the command refuses and changes nothing.
Keep the filesystem namespace stable during the command. These checks do not
promise protection against hostile concurrent replacement.

Each path has at most 4096 bytes and 128 components. The CLI bounds the tracked
set and each batch to 1,073,709,054 paths, the ceiling on the cards of one
manifest. So a commit reaches the ceiling on the size of the manifest first. A
check-in manifest has at most 2,147,418,109 bytes, the ceiling of every artifact.
A manifest of that size holds about 20,000,000 files with paths of 30 bytes.
The arguments of one command set the real ceiling of one batch, and `ARG_MAX`
is 1,048,576 bytes on macOS.

Commit counts the size of the manifest from the tracked paths before it reads a
file. If the manifest cannot fit, commit refuses at once, with
`the check-in manifest of N files needs at least M bytes, more than the 2147418109 bytes of one manifest`.
The count takes the smallest entry that each file can have in the manifest. So a
commit can pass the count and still refuse after its reads. The message then says `needs M bytes`, without
`at least`.

Add reads no byte of a file, as `fossil add` does. It reads the size, mode and
times of each file. Add and commit share one file ceiling, so add never
accepts a file that commit refuses for its size. But commit can still refuse a
file when its compressed envelope is over the ceiling of one stored envelope.
An incompressible file of more than about 999,700,000 bytes is an example.

For each file over 20,000,000 bytes, add prints a warning line on stderr. Commit
prints the same line for each such file whose content differs from the parent
check-in, and not for an unchanged file. See
[Size and count limits](#size-and-count-limits).

The final recheck compares the identity, size and times of each file and of each
directory on its path. It reads no file a second time. A file that commit did not
read gets the same recheck, against the facts that commit saw before. On a
filesystem with coarse times, the recheck does not find a write of the same size
in the same tick as the read. These bounds exclude other process allocations.

Native admission bounds each file, each artifact and each row. No ceiling
applies to the whole command, so its cost follows the count and size of the
files that it reads. If any bound is exceeded, the command returns an error.

Add persists tracking metadata only. Earlier additions remain tracked across
batches and reopen. A successful batch with new paths advances `pending_version`
once. An existing-only batch validates and rechecks its inputs without changing
rows or counters. A failed batch rolls back its metadata changes.

Add writes no working file. It creates no stored content snapshot, no check-in
and no recording receipt.

Both commands print the complete tracked inventory in pathname order:

```text
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
A	"notes/plan.md"
A	"notes/review.md"
```

Each row starts with one state letter:

| State | Meaning |
|---|---|
| `A` | A pending addition: the next commit records the path for the first time |
| `R` | A recorded path whose bytes and executable bit equal its version |
| `E` | An edited file: its bytes or its executable bit differ from its version, or the path no longer holds a regular file |
| `D` | A pending removal: `rm` marked the path, and the next commit leaves it out |
| `!` | A missing file: the path is tracked, but there is nothing at it, or a directory on its path is now a file |

When a path has more than one state, status shows `D` before `!`, `!` before
`A`, and `A` before `E`, as `fossil status` does. A tab
separates the state and the path. A working file has no scope. The next commit
records it on the branch of the working copy. The path uses Rust debug-string syntax with
quotes and escapes.
Empty status prints only the heading.

Status does not discover untracked files or report renamed files. It finds an
edited file by the rule of size and time that commit uses, which the section
[commit the working files](#commit-the-working-files) describes. A file
of another size is `E` without a read. A file whose size and time equal its
checkout record, with the same inode and change time, is `R` without a read,
unless the record is racy. Status reads
and hashes each other file of the recorded size, one at a time, and compares the
hash with its version.

So a `chmod`, a `touch` back to the recorded time, or a
rename that puts the same bytes in place makes status read the file, and the file stays
`R`. The next commit with no change stores its new inode and change time. With
`--hash`, status reads every file of the recorded size.

Fossil checks the size and the time only. Gossil judges a file that it cannot open
as Fossil does, by its size and time.

Fossil's status prints `EDITED` where Gossil prints `E`. For a change of
the executable bit alone, Fossil prints `EXECUTABLE` or `UNEXEC`, and Gossil
prints `E`. `just commit-oracle` compares the changed paths of `gos v status`
with those of `fossil changes` and `fossil status`, with and without `--hash`.

Status only reads. It takes no write lock and writes nothing. Fossil's status
stores the new time of a touched file, but Gossil's status does not, so it reads
a touched file each time until the next commit. A commit with no change stores
that time.

A symlink, a directory or a special file at a tracked path is `E`, and commit
refuses such a path. Fossil shows such a path as `NOT_A_FILE`.
An output failure returns status 1, and an add may already have committed.

Add writes no scope. The next commit records each new path on the branch of the
working copy. On a shared branch, such as `trunk`, the path becomes public. Add a
working file that must stay private only in a working copy on a private branch.
A commit records the working files of a private compartment on a private branch of the
compartment, beside shared ones.

The patterns of the compartments give a new path no scope. They guard add instead, as the section
[Rules of add for compartments](#rules-of-add-for-compartments) says.

Add grants no recording or sync authority.
The [library API](native-storage.md#private-recording-library) records all tracked files,
and the commit command below uses it, so commit finds files edited after add.

### Add every file under a directory

A path that names a directory makes add walk it, as `fossil add DIR` does. The
walk enters each directory below it, and tracks each regular file that it finds.
The new rows take the order of their paths, as in Fossil. Paths that the walk
finds are stored relative to the registered root, as every tracked path is.

The walk leaves out these entries without a line on stderr, as Fossil does:

- A name that begins with `.`, unless the command has `--dotfiles` or the setting
  `dotfiles` of the repository is on. Add still walks a dot directory that the command names.
- A path that a pattern of `--ignore` or `--clean` matches, or of the settings
  `ignore-glob` and `clean-glob` when the option is absent. A directory is matched
  with a final `/`, so the pattern `build/` leaves out the whole directory.
- A path that is already tracked. A path that `rm` marked stays `D`. Name the file
  itself to track it again, as with `fossil add FILE`.
- A file with a name of a Fossil checkout database, such as `_FOSSIL_` and
  `.fslckout`. Case does not matter, and the walk also leaves out such a name
  with a suffix, such as `-wal`. At the root, the walk also leaves out the legacy
  names `.fos`, `.fos-wal`, `.fos-shm` and `.fos-journal`.
- The selected repository, its SQLite sidecars and the locator, which the walk finds by device and inode.
- A directory below the walked one that holds an entry `_FOSSIL_`, `.fslckout`
  or `.fos` of at least 1,024 bytes. That directory is
  another checkout. As in Fossil, the size is the size that `stat` gives, and
  `stat` follows a symlink. The entry can be of any type, so a directory of that
  name counts when its size is 1,024 bytes or more. An entry that `stat` cannot
  look up does not count.
- A FIFO, a socket or a device.

`gos v init` writes the setting `ignore-glob` as `.git,*/.git,.git/*,*/.git/*`.
So a walk with `--dotfiles` leaves out a `.git` directory or file below the root,
such as that of a Git submodule. When the root itself holds `.git`, add takes only the paths of
the private compartments, as the section [Rules of add for compartments](#rules-of-add-for-compartments)
says. The patterns use the grammar of the
[glob module](glob.md). A pattern list has at most 1 MiB and 65,536 patterns.

Gossil reads the settings from the table `config` of the repository. Add reads
the settings, and parses the patterns, only when the command walks a directory.
It always refuses a list of `--ignore` or `--clean` that is not UTF-8 or that has
more than 1 MiB. To change a setting, run `fossil settings ignore-glob LIST -R REPO`.

Add skips some entries and prints one line on stderr for each, for example
`add skipped "src/link.c": it is a symlink`. It prints the line once, even when
two named directories overlap. Add prints no line for an entry that a pattern
matches, even when its name is not UTF-8. The cases with a line are these:

| Entry | Reason that add prints |
|---|---|
| A symlink, to a file or to a directory | `it is a symlink` |
| A name that is not UTF-8 | `its name is not UTF-8` |
| A path of more than 4096 bytes or 128 components, or with a backslash | `Gossil does not track its path` |
| A copy of the repository that `gos v backup` made, such as `REPO.before-restore-20261207T101500Z` | `it is a copy of the repository that gos v backup made, which holds all private data` |
| A new path that a pattern of a compartment claims, such as `.agents/trace.md` | `the compartment agent claims it with the pattern ".agents/*"`, then the reason |

`gos v backup` names its copies in these forms:

- `REPO.before-restore-TIME`, with `-N` after it for a second restore in the same second
- `.restore-PID-NANOS`
- `.NAME.backup-PID-NANOS`

Add also skips each of these names with `-wal`, `-shm` or `-journal` after it. Each copy holds all
private data, so add never tracks one, even with `--dotfiles`. When an add names such a file by its
own path, it refuses the whole add with `names a copy of the repository that gos v backup made`.

The walk refuses the whole add, and tracks nothing, in these cases:

- A file over the file ceiling. Add never tracks a file that commit refuses
  for its size.
- Two paths that differ only in ASCII case, or one of which is a directory of
  the other. One path is new, and the other is new or a tracked path that `rm`
  has not marked. The refusal names the new path, as in
  `aliased tracked path "e/x"`.
- A directory that is replaced or cannot be read during the walk. The refusal
  names the path, as in `checkout filesystem syscall failed at "d/secret"`.

Add tracks a file that it finds and cannot open, as `fossil add` does, because it
reads only the facts of the file. A commit of that file then refuses it with
`cannot open FULLPATH for reading`, as `fossil commit` does.

An empty directory adds nothing, and the command passes.

A walk opens each directory without following a symlink. It reads each entry with
one `lstat`, and looks up four names in each directory below the walked one to find
another checkout.

Add then looks up and opens each new file twice from the root.
The first time, it reads the size, time and mode of the file. The second time,
before the transaction commits, it checks them again. For a file that it cannot
open, add takes these facts from the directory entry. If the file is gone or replaced at that
check, add refuses the add, and the refusal names the path, as in the walk.
Add reads no byte of a file.

`gos v add` of a directory differs from `fossil add DIR` in these ways:

- Fossil follows a symlink. It adds a symlink to a file as a copy of its
  target, and skips each file under a symlink to a directory. Gossil skips
  every symlink and names it, so no path leads out of the checkout.
- Fossil adds two names that differ only in case on a filesystem that keeps
  case. Gossil refuses them, so that the checkout works on macOS and Windows too.
- Fossil adds a file of any size, and its commit then fails. Gossil refuses the
  add of a file over the file ceiling.
- Fossil adds a path of any length. Gossil skips a path over its path ceiling.
- Fossil does not know `.gossil`. Gossil leaves out a `.gossil` directory at any
  depth below the walked one, in any letter case, because it holds the locator of
  a checkout. Gossil also leaves out a directory below the walked one that holds a
  `.gossil` directory, because that directory is another Gossil checkout. Gossil
  still tracks a file named `.gossil` below the root.
- At the root, Fossil leaves out only the exact names of its checkout database,
  in their case. It adds `_fossil_` or `x_FOSSIL_-wal`, and its next commit then
  fails. Gossil leaves out these names at the root as it does below the root, in
  any case. On Linux, Fossil leaves out only the lower-case legacy names `.fos`,
  `.fos-wal`, `.fos-shm` and `.fos-journal` at the root. Gossil leaves them out in
  any case.
- Fossil also reads the versioned settings in `.fossil-settings` and the global
  settings. Gossil reads only the settings of the repository.
- Fossil refuses a name that Windows reserves, such as `aux.txt`, unless the
  command has `--allow-reserved`. Gossil adds it.
- Fossil warns about a named path that does not exist, and passes. Gossil
  refuses the whole command.
- Fossil skips a named file whose name is one of its checkout database names,
  such as `d/_FOSSIL_`, and passes. Gossil refuses the whole command, because a
  manifest drops such a name. Fossil's add also skips `.fos` at the root, and
  Gossil refuses it too. On Linux, Fossil skips only the lower-case `.fos`, and
  adds `.FOS`. Gossil refuses the name in any letter case.
- Fossil asks before it adds a named file that `ignore-glob` matches, unless the
  command has `--force`. Gossil adds a named file with no question, as with
  `--force`.
- Fossil prints `ADDED` for each new path. Gossil prints the status table.

`just add-oracle` adds the same tree with `fossil add DIR` and `gos v add --path DIR`.
It compares the tracked paths, their row order and the file list of each
check-in, with and without `--dotfiles`.

### Rules of add for compartments

A compartment is a named set of path patterns, as the section [Make a compartment](#make-a-compartment)
says. Three rules of `gos v add` follow from the patterns of the compartments. Add tracks a path that
a pattern of a private compartment claims for that compartment, and `gos v commit` records it on a
private branch of that compartment, as the section
[Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) says. So no
new path that a pattern of a private compartment matches reaches a public check-in.

**The guard of the compartments.** Each pattern of a private compartment claims the paths that it
matches. `gos i init` makes the compartment `agent` with the four default patterns `.agents/*`,
`.claude/*`, `.jlog/*` and `.agent/*`. Before a compartment holds a default pattern, that pattern
claims its paths too, so the guard holds before the first `gos i init`. Such a path goes on no
branch until a compartment holds its pattern.

A pattern claims a path when it matches the path exactly or with the ASCII letter case folded. So
`.claude/*` claims `.Claude/a.json` on every system, as on the file system of macOS, which ignores case.
The guard works in these ways:

- A walk tracks each new working file that a pattern of a private compartment claims, for that
  compartment. `gos v status` lists it with the other working files.
- A walk skips each new path that only a default pattern claims. The walk tries a folder as it is and
  with a final `/`, so the pattern `.claude` or `.claude/*` leaves out the folder `.claude`. The walk
  does not enter such a folder. It prints one line for each, for example:

  ```text
  add skipped ".claude": it matches the agent pattern ".claude/*", which no compartment holds yet. Gossil keeps such working files out of every branch until a compartment holds the pattern: gos i init makes the compartment agent with the four agent patterns, and gos v compartment new NAME --path PATTERN makes another
  ```

- Add tracks a named path that a pattern of a private compartment claims, or whose folder such a
  pattern claims, for that compartment. An add of a named folder tracks each new working file in it.
- Add refuses a named path that only a default pattern claims, before any write, unless the path is
  a tracked working file. Add exits 1, as for each other refused path.

- A tracked path stays tracked when a later pattern matches it, as a tracked working file stays
  tracked when Fossil's `ignore-glob` changes. Its add changes nothing, and a commit records its edits
  on the branch that records it. A walk tracks each new working file beside it for the compartment.

- A commit refuses a pending add that a pattern claims, or whose folder a pattern claims, by the rule
  of add, because the commit would record the path on the branch of the working copy. Such an add dates
  from before the pattern. The refusal names
  `gos v rm --path PATH`, which drops the add and keeps the working file.

The patterns of `--ignore`, `--clean`, `ignore-glob` and `clean-glob` come first, and a path that one
of them matches gets no line.

A working file of a compartment never counts as a held top-level name of the rule below.

**`add .` on a shared branch.** On a shared branch, such as `trunk`, the head of the working copy is a
public check-in. There a walk of the root `.` adds new working files only below the top-level folders
that the working copy tracks. The working copy tracks a folder `FOLDER` when a path that starts with
`FOLDER/` is in the head check-in, or the working copy tracks it or marks it with `rm`. The walk adds no
new top-level folder and no new top-level working file. It prints one line for each, once, with the
command that shares it and the command that keeps it private:

```text
add held back the new top-level folder "scratch": on the shared branch trunk, the walk of the root folder adds new working files only below the top-level folders that the working copy tracks. To share it, run gos v add --path 'scratch'. To keep it private, give its pattern to a compartment: gos v compartment edit NAME --add-path 'scratch/*', or gos v compartment new NAME --path 'scratch/*'
```

For a top-level working file, such as `notes.txt`, the line says `working file` and the pattern is the
name itself. The pattern puts each `*`, `?` and `[` of the name in a class of its own, such as `[*]`, so
it matches only that name. So the folder `x[1]` gets the pattern `x[[]1]/*`. The line quotes the path and
the pattern for a POSIX shell, in single quotes, with `'\''` for a single quote in the name.

The line writes the path of `gos v add --path` from the current folder, as `--path` reads it. So from the
folder `src` the path is `'../scratch'`. The pattern stays from the root, as `gos v compartment new`
reads it.

Add still tracks the other new working files, and prints the status table. It then exits 3, so a script
can tell that add held back a path. With nothing held back, add exits 0.

The walk holds back nothing in these cases:

- **The first import.** When the head check-in holds no working file and no path is marked by
  `gos v rm`, `add .` adds every new working file, as `fossil add .` does. A pending add, such as
  `gos v add --path README`, does not end the first import. A removal does, so when `gos v rm` marks
  every tracked working file, the walk holds back each new top-level name.
- **A private branch.** On a private branch, `add .` adds every new working file, as `fossil add .`
  does. A [land](#land-a-private-branch-on-trunk) of the branch then refuses each new top-level name
  that the tip of `trunk` does not hold, by the rule of this walk on `trunk`.
- **A named path.** `add --path scratch` adds every new working file below `scratch`, and
  `add --path notes.txt` adds that working file. The guard of the compartments still applies. The walk
  of `.` never holds back a path that a named path or a named folder of the same command takes.

**Over a Git worktree.** When the root of the working copy holds `.git`, add tracks only the paths
that a pattern of a private compartment claims. It refuses each other path before any write, and
exits 1. The entry `.git` can be a folder, or a file as in a linked Git worktree. Git holds the code of
such a working copy:

```text
add refuses "src/a.rs": the root of this working copy holds .git, so Git holds the code of this working copy; commit it with git. Gossil tracks only the paths of the private compartments here, and records them on the private branch of each compartment
```

When the command names more paths, the message names the first and counts the others, as in
`add refuses "src/a.rs" and 2 other paths`. A commit there records the working files of the
compartments. It refuses a change of a working file of the code that Gossil tracked before the root
held `.git`. Gossil looks up the entry `.git` at the root, through the root folder that add holds open, and
reads no Git data. A `.git` below the root changes nothing.

## Stop tracking files

`vcs rm`, or its alias `vcs forget`, stops tracking files at the next commit, as
`fossil rm` does. It leaves each file on disk.

```sh
/path/to/gos v rm --repository /absolute/history.gossil --checkout work --path notes/review.md
```

`rm` takes the grammar of `add`, with `--repository` and `--checkout` at most once
and `--path PATH`, relative to the current folder, once for each file. It prints the status table, as `add` does.
Both executable names and both group aliases accept `rm` and `forget`.

| Path | What `rm` does |
|---|---|
| A recorded path | Marks it `D`. The next commit leaves it out of the manifest, and drops its row |
| A pending addition | Drops its row at once, as `fossil rm` does |
| A path that is already `D` | Nothing; the command passes |
| A missing file | As for a recorded path, so `rm` clears a missing file before a commit |
| An untracked path | Refuses the whole command with `cannot remove "PATH": it is not tracked`, and changes nothing |

A command that changes a row advances `pending_version` once. If `rm` drops
the last row before the first commit, `pending_version` returns to 0, because
the checkout is then as it was at registration.

`add` of a path that is `D` tracks it again, as `fossil add`
does.

While a path is `D`, `add` also tracks a path that differs from it only in
letter case, such as `A` for `a`. It also tracks a path below it, such as `a/x`
after the file `a` becomes a directory. The next commit removes the old path and
records the new one. `add` refuses to track the `D` path again beside such a new
path, because the two would alias.

Fossil's `add` accepts both forms. After `fossil status` or `fossil changes`,
Fossil's commit refuses a path below a removed file, with `not an ordinary
file`. `gos v commit` records it in each case, and Fossil reads that check-in.
Before 0.28.9, `add` refused both forms until the commit of the removal.

A commit whose only change is a removal records a check-in, and does not print
`No changes`. A commit that removes every tracked file records a manifest with
no file, as Fossil does. The check-in is a normal Fossil manifest that leaves
the path out. Stock Fossil reads it, and `fossil rebuild` makes the same
`mlink` rows that Gossil writes. `just remove-oracle` runs the same steps in
the pinned Fossil and compares the file list of each check-in.

`gos v rm` differs from Fossil in these ways:

- `fossil rm` skips an untracked path in silence. `gos v rm` refuses it, as
  `git rm` does, so a mistyped path is not taken for a removal.
- `fossil rm` of a directory removes the tracked files below it. `gos v rm`
  names files only. It refuses a directory that is not itself a tracked path,
  so each removal names the file that it removes.
- `fossil rm` has `--hard` and `--soft`, and can delete the file. `gos v rm`
  never deletes a working file, so a removal cannot lose the content of a file
  that no check-in holds.
- `fossil rm` takes the paths as positional arguments, and prints a `DELETED`
  line for each path. `gos v rm` takes `--path PATH` and prints the status
  table, as `gos v add` does. So both commands share one grammar and one
  output, and the output shows the state that the next commit records.
- When a symlink stands in place of a directory of a tracked path, status
  fails. `add` and `rm` then commit their change and fail afterwards, when they
  print the status table. Gossil opens the checkout without following a
  symlink, so it cannot tell whether the path is missing.

## Update or check out a version

`vcs update` moves the checkout to another version and writes the working files
of that version, as `fossil update` does. A repository has the shared branch `trunk`,
and it may have private and shared branches. A working copy is on one branch, the branch
of its head. The working copy holds the tree of one version, and the version becomes its
head. With no VERSION, update moves to the leaf of the branch of the working copy, as a
later paragraph of this section says.

```sh
/path/to/gos v update 4f2a --repository /absolute/history.gossil --checkout work
```

`vcs checkout`, or `co`, moves a clean checkout to VERSION or to `--latest`, as
`fossil checkout` does. In both commands `--latest` names `tip`. Both commands
take `--repository` and `--checkout` at most once, and read each one left out from the
locator, as the section [find the checkout, the paths and the user](#find-the-checkout-the-paths-and-the-user) says.
The section [Write one part](#write-one-part) gives the rules for `--compartment NAME`, which only a
working copy over a Git worktree takes.

| Command | Options |
|---|---|
| `update [VERSION]` | `-n` or `--dry-run`, `-v` or `--verbose`, `--latest`, `--nosync`, `--compartment NAME` |
| `checkout VERSION` or `checkout --latest` | `--compartment NAME` |

A VERSION is one of these names:

- a full hash, or a unique prefix of at least 4 hexadecimal digits
- `tip` or `latest`, the newest check-in of the SQLite file, as in Fossil
- `trunk`, the tip of `trunk`, or the shared root when `trunk` has no check-in
- `current`, which `update` takes as no VERSION, as Fossil does
- `prev` or `previous`, the parent of the current version
- `next`, the child of the current version on its chain of commits
- `private:NAME` or `shared:NAME`, the newest check-in of that scope with the
  branch or tag NAME
- `tag:NAME`, which reads NAME as a branch or tag name, as in Fossil
- a full hash, or a unique prefix of at least 4 hexadecimal digits
- a branch or tag name, the newest check-in with that name
- `point:PREFIX`, a point of a change, which only `update`, `checkout`, `cat`, `diff` and `fork` take, as the
  section [read the work at a point](#read-the-work-at-a-point) says

Gossil reads the names in the order of the list. A branch or tag name is the tag `sym-NAME`
of Fossil, and the newest check-in is the one with the latest date, as Fossil
selects it. A name of 4 to 64 hexadecimal digits is a hash prefix first. When no
version matches it, Gossil reads it as a branch or tag name, as Fossil does. A
prefix ends at the first colon, so `shared:a:b` names the tag `a:b`.

When a private check-in and a shared check-in both have the name, Gossil refuses
the plain name, and the message gives `private:NAME` and `shared:NAME`. Fossil
selects the newer of the two instead. A hash must name the shared root, or a
check-in of a branch that the history reads.

A plain name that starts like a date, such as `2026-12-01-rc`, selects the
branch or tag of that name first, as in Fossil. This build does not read a date
yet, such as `2026-12-01`, nor a name and a date, such as `trunk:2026-12-01`.
A plain name that starts like a date exits 69 when no branch or tag has it.

A name that starts like a date and holds a colon, such as `2026-12-01T09:00`,
also exits 69. This build does not read the prefixes `date:`, `root:`, `start:`
and `merge-in:` either, nor any other prefix, such as `teammate2:`. Each of these
exits 69. So the tag `a:b`, which stock Fossil can write, needs the name
`tag:a:b`. An empty name, and a name over 255 bytes, exit 1.

`task:ID` names the changes of a task, not one version. Each command that reads a version name
refuses it with status 1. Its message names `gos v change show --at task:ID`, which lists the points
of the task.

A tag of `gos v tag add` or `commit --tag` works in each form of a version name
above, as the section [tag a check-in](#tag-a-check-in) says. A tag that stock
Fossil adds works too, and `gos v verify` admits it. Stock Fossil makes the tag
of a private check-in private, so it stays out of a push, as the section
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds)
says. Fossil copies a propagating tag, such as one from `fossil tag add --propagate`, to each new check-in that
follows on the branch. Gossil does not copy it, so a commit on a parent with such a
tag exits 69 and changes nothing.

A move writes the tree of the version, as `fossil update` does, and the version becomes
the head of the working copy. The working copy is then on the branch of that version,
a private branch or a shared branch such as `trunk`. So the next
commit goes to that branch. The working copy keeps no file of the version before.

`update` with no VERSION never changes the branch of the working copy. It goes to the
leaf that follows the head on its branch, closed or not. On `trunk` it goes to the tip of
`trunk`.

`--nosync` changes nothing, because Gossil does not sync. `update` refuses a
FILES argument after VERSION with status 69. Each other Fossil option of the
command, such as `update --setmtime` or `checkout --force`, also exits 69 and
names the option. An option that Fossil does not have exits 1.

### What update prints

`update` prints one line for each path that it changes, in path order. Each
line holds `ADD`, `UPDATE` or `REMOVE`, then the path. With `-v` it also prints
`UNCHANGED` for each other file of the version. A file whose only change is its
executable bit prints `UNCHANGED` with `-v`, and the update sets the bit.

A rule of 79 dashes follows, then the summary that Fossil prints:

```text
updated-from: HASH 2026-11-20 00:00:03 UTC
updated-to:   HASH 2026-11-20 00:00:01 UTC
changes:      4 files modified.
```

Each HASH holds the first 40 digits. When nothing changes, update prints one
`checkout:` line and `changes:      None. Already up-to-date.` Gossil leaves
out the tags and the comment that Fossil prints in the summary.

An update and a checkout also move each private compartment to the notes of the new version. After
the summary they print `compartment:  NAME at HASH` for each compartment that moved. A version with no
notes gives `compartment:  NAME at no check-in`, and the move removes the working files of that
compartment. They print `compartment:  NAME stays at HASH:` with the reason for each compartment that
they kept. Over a Git worktree, a plain `update` takes each compartment to the newest check-in of its
one branch, and `update VERSION` moves the code only. The section
[Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) gives the rules.

With `-n`, update prints the same lines and writes nothing. If an update was
interrupted, `-n` does not finish it, but prints the note of a read command and
refuses. Otherwise it then prints this line on stderr, as Fossil does:

```text
REMINDER: this was a dry run - no files were actually changed (checkout is still 4f2a9c01be).
```

`checkout` prints each path of the version, as Fossil does.
At the current version it prints nothing and writes nothing.

### Refusals before any write

Each refusal comes before the first write, names each path, and says how to go
on. It exits 1 unless the table says otherwise.

| Case | Refusal |
|---|---|
| An edited file, a changed executable bit, a pending addition or a pending removal | `there are unsaved changes in the current check-out:`, then one line for each path. Commit the edits, or drop each one with `gos v revert --path PATH` |
| An untracked file, directory or other entry, an empty directory included, where the version writes a file or needs a directory | `untracked entries are in the way of the version:`, then each path and what it is. Move it aside |
| An untracked file with the bytes and the executable bit of the version | No refusal. Update adopts the file and leaves it as it is |
| A directory of removed files that also holds an untracked entry, an empty directory included, where the version writes a file | A path in the way, `a directory with untracked entries` |
| A path that names the repository database, its sidecar files or `.gossil`, or a hard link to the database | Refused as reserved |
| Two paths of the version that differ only in letter case, on a system that folds case | Refused as aliased |
| A symlink in the version | Exit 69 |

Update finds each edit by the rule of `gos v status`, which the
[add section](#add-explicit-paths-and-inspect-pending-additions) describes. It
reads and hashes only the files that status reads. Like a commit, it stores the
racy stamp of the checkout, the second at which it began. So the next status,
commit or update reads each file that the update wrote. A file that the update
kept keeps its recorded time, unless the record is racy. A racy record gets the
time 0, as the section
[commit the working files](#commit-the-working-files) says.

A missing recorded file is not an edit, and a move to another version writes it
again. `update` to the current version also writes it again, and `checkout` to
the current version does not, as in Fossil.

A pending addition whose file is missing is still an addition. Status marks it
`!`, and update refuses it with the line `ADDED` and the path. Run `gos v rm` on
the path, or put the file back and commit it.

`gos v commit` refuses a commit from a version that is not the leaf of its branch, with a
message that starts `would fork`. The message names the leaf that the commit must
start from, and the branch.

A commit from a version that is not the leaf would start a second chain of commits on the branch. Fossil
lets `fossil commit --allow-fork` start such a chain of commits with no name, but Gossil
refuses `--allow-fork` with status 69.

To keep the work as a branch of its own, commit with `--branch NAME`, which
starts a private branch there. To add the work to the branch instead, run `gos v update` first. Update refuses while an edit is in place. To keep an
edit, copy the edited file aside and drop the edit with `gos v revert --path PATH`.
Then run `gos v update`, copy the file back and commit.

### How the files are written

Update writes a journal of each change into the repository, in the same
transaction that moves the checkout to the new version. It then writes the
files, in this order:

1. It removes the files that the version drops.
2. It removes each directory that must give way to a file.
3. It writes each new or changed file.
4. It removes each directory that the move leaves empty, deepest first.

Each write first checks that the path still holds what the plan saw. When
another process changed the path after the plan, update stops and exits 1 with
that path. It keeps the edit of the other process. The journal stays, and each
write command must finish it first, as the next paragraphs say.

Update writes each file to a temporary file `.gossil-tmp-HASH` beside it, syncs it and
renames it into place. A new file uses a rename that refuses an existing target,
so update never replaces a file that another process created during the update.
Update opens each directory without following a symlink, so it never writes
through a directory that was swapped for a symlink. It never writes the
repository database, its SQLite sidecar files or `.gossil`, so it leaves a
repository inside the checkout unchanged.

When it has written the last file, update deletes the journal and marks the
checkout ready. If the process stops before that, the journal stays. Each read
command then says on stderr that an update was interrupted. The next write
command, such as `update`, `add` or `commit`, finishes the journal first and
prints `gossil: finished an update that was interrupted`. A dry run of `update`,
`checkout`, `revert` or `commit` writes nothing, so it does not finish the journal.

The finish of an interrupted update only moves forward. It stops at a path that
holds neither its old nor its new content, or that has a changed executable
bit. It changes nothing at that path, and exits 1 with the path. Move the file
aside and run a write command again. Gossil refuses each other write command
until the update finishes.

A directory at the path of a removed file does not stop the finish when the new
version puts files below that path. An earlier run of the journal made that
directory, so the finish counts the file as removed.

Two cases remain open:

- A replace checks the target immediately before the rename. If a process
  changes the target in the microseconds between the check and the rename, it
  loses that change. A new file has no such window.
- The journal does not record which directories existed before the update. A
  finish after a crash may leave an empty directory behind, and recreates each
  parent that a new file needs.

`just update-oracle` runs the same history in `gos` and in the pinned Fossil.
It moves both checkouts back to the first version, to the tip and by checkout.
It compares the chains of commits and the trees, byte for byte and mode for mode. Stock
Fossil then opens a copy of the Gossil repository at each version, and its tree equals that of `gos v checkout`.

After an update that changes a file, update prints the line
` "gos v undo" is available to undo changes to the working checkout.`, as Fossil
does. The [next section](#revert-undo-and-redo) describes undo.

## Revert, undo and redo

`vcs revert` drops the edits of a checkout, as `fossil revert` does. `vcs undo`
takes the last revert or update back, and `vcs redo` takes the last undo back,
as `fossil undo` and `fossil redo` do. Each takes `--repository` and
`--checkout` at most once, and reads each one left out from the locator. Each `--path`
of revert is relative to the current folder. The section [Write one part](#write-one-part) gives
the rules for `--compartment NAME`.

```sh
/path/to/gos v revert --path src/a.c --repository /absolute/history.gossil --checkout work
/path/to/gos v undo --repository /absolute/history.gossil --checkout work
```

| Command | Options |
|---|---|
| `revert` | `--path PATH`, once for each path, `-r` or `--revision VERSION`, and `--compartment NAME` |
| `undo`, `redo` | `-n`, `--dry-run` or `--explain`, and `--compartment NAME` |

### What revert does

With no `--path`, revert drops every edit. A path names a tracked file, a
directory of tracked files, or `.` for the whole checkout. A directory names
each edit below it. Revert reads each named tracked file, and writes it again
when its bytes or its executable bit differ from the version.

Revert prints one line for each path, in path order, as Fossil does:

- `REVERT   PATH`: an edited, missing or removed file gets the bytes and the
  executable bit of the current version again. A pending removal is no longer
  marked.
- `UNMANAGE PATH`: a pending addition is no longer tracked. Its file stays on
  disk.

After a `REVERT` line, revert prints the line about `gos v undo`. A revert that
changes no file and no row prints its lines, as Fossil does, but saves nothing.
It keeps the saved state of the command before it, so a second revert never
loses an edit that the first one saved.

With `-r VERSION`, revert writes the file of that version at each named path.
The file then counts as an edit of the current version. `-r` needs at least one
`--path`, and each path must name a file of both versions.

### What undo and redo do

Before a revert or an update changes a file, it saves the bytes and the
executable bit that the file had. Undo writes the saved state back, saves the
state that it replaces, and moves the checkout back to the version of the saved
state. Redo does the same in the other direction. Gossil keeps one saved state,
as Fossil does. A commit and a checkout clear it.

An update can move a compartment to another check-in. Undo then takes the compartment back to the
check-in that it showed before. Redo takes it to the check-in of the update again.

Undo and redo print one line for each saved path, in path order:

- `UNDO   PATH` or `REDO   PATH`: the file gets its saved bytes.
- `NEW    PATH`: the file comes back.
- `DELETE PATH`: the file goes.

When the version moves, a line of 20 dashes and one `updated-to:` line follow.
Gossil leaves out the tags and the comment that Fossil prints there.

`undo -n` prints the command that the saved state takes back and the paths that
would change, and changes nothing. It names undo or redo, whichever is
available:

```text
An undo is available for the following command:

   gos v revert --repository /absolute/history.gossil --checkout work

The following file changes would occur if the command above is undone:

UPDATE a
DELETE g
```

With no saved state, it prints `No undo or redo is available`.

### Refusals of revert, undo and redo

Each refusal comes before the first write and changes nothing.

| Case | Status | Refusal |
|---|---|---|
| A path that is not tracked and holds no tracked file | 1 | `cannot revert "PATH": it is not tracked` |
| `-r` with `.` or a directory, or with no path over a Git worktree | 1 | `directories or the entire tree can only be reverted back to current version` |
| `-r` with a file that the version lacks, or a pending addition | 1 | Names the path |
| `-r point:PREFIX`, with or without `--path` or `--compartment`, as the section [Write one part](#write-one-part) says | 1 | `"point:PREFIX" names a point, which only update, checkout, cat, diff and fork take as a version` |
| An edited file larger than the room of a saved row at its path | 1 | Names the path, the size and the room. Move the file aside first |
| A directory, a symlink or another entry where revert or undo writes a file | 1 | Names the path. Move it aside |
| Undo with no saved revert or update, or redo with no saved undo | 1 | `nothing to undo` or `nothing to redo` |
| Undo or redo where a saved path holds bytes that are in no version, such as an edit or an untracked file made after the command | 1 | Names the path. Move it aside, then run undo again |
| Undo or redo where a saved path holds a file larger than the room of a saved row at that path | 1 | Names the path and the room. Move it aside |
| `revert --noundo`, or `undo` or `redo` with `--path` | 69 | Names `--noundo`, or Fossil's `FILES` for `--path` |

The room of a saved row is the most bytes of a file that one row of
`g_file_undo` can hold. It is the row ceiling of 999,998,976 bytes, less the
bytes of the path, the bytes of the checkout ID and 1,024 bytes for the other
columns. So a long path leaves less room for its file.

Fossil's revert prints `UNMANAGE` for a name that is not tracked, and removes
the file of a path that `-r VERSION` lacks. Gossil refuses both.

Fossil's undo saves such bytes for redo, and the next command clears them.
Gossil refuses an undo or redo over such bytes, so undo and redo never drop
an edit. The exception is a redo of a revert. It drops the edits at its paths
again, as the revert did, and saves them for undo.

An update saves the state that it replaces too. When a file that the update
replaces or writes is larger than the room of a saved row at its path, the
update goes on without a saved state. It then says on stderr that `gos v undo`
cannot take the update back. A file that the update writes counts too. An undo
saves that file before it writes the old one back, and it refuses a file that is
too large to save.

Fossil's update changes an executable bit without a saved row, so its undo
leaves the bit. Gossil saves the bit, and undo takes it back.

### How revert and undo write

Revert, undo and redo write their files through the journal of update, and the
[section on update writes](#how-the-files-are-written) applies to them. A crash
leaves the journal, and the next write command finishes the command. The
journal writes bytes that the repository lacks, such as a dropped edit, from
the saved row of the path. So an edit that revert drops stays in the repository
until undo writes it back or a later command clears the saved state.

`just update-oracle` also runs revert, undo and redo in `gos` and in the pinned
Fossil, and compares the chains of commits and the trees.

### Fossil's tests of update and revert

`tests/fossil_update_revert_cases.rs` ports the cases of `test/update.test` and
`test/revert.test` of the pinned Fossil source. A table at the top of the file
maps each Fossil case to its test, when it has one, and gives its result. Each
test runs `gos`. The table holds the cases of both files:

- **update.test.** Of its 14 cases, 3 merge an edit into the target and are not
  mapped. Six of the others are ported. Five are deviations, and each has a test
  of what Gossil does instead. In three of them, an update refuses an edit. In
  one, it refuses an untracked file in the way, where Fossil copies the file to
  `NAME-original`. In the last one, a tracked file is missing and the target
  removes it. Fossil reports a conflict, and Gossil removes the row, because a
  missing file is not an edit.
- **revert.test.** Of its 18 cases, 11 are ported. Two of them leave out the
  rename of a file. The other 7 rename a file or a folder, and Gossil has no
  rename. Each ported case runs `gos v undo` after the revert and checks that it
  brings back the files and the status, as the Fossil test does.

## Print a recorded file

`vcs cat` prints the recorded bytes of files of one version, as `fossil cat` does.
It takes `--repository` and `--checkout` at most once, and reads each one left out from
the locator. It takes `--path PATH` once for each file, and `-r` or
`--revision VERSION` at most once:

```sh
/path/to/gos v cat --repository /absolute/history.gossil --checkout work --path notes/plan.md -r prev
```

With no `-r`, cat reads the version that the checkout is at, as Fossil does. `-r`
takes the version names of [update](#update-or-check-out-a-version), so cat reads
any version of any branch, or the shared root. Cat also reads the working files of each
compartment, and takes `--compartment NAME`, as the section
[Read the code and the compartments](#read-the-code-and-the-compartments) says. `current` names the version of the
checkout, and `prev` and `next` count from it. As in `fossil cat`, `tip` names the
newest check-in.

Run cat from the registered root or a folder below it. A path is relative to the
current folder, as in `fossil cat`, and must name a recorded file. A directory is not
a file.

Cat prints the bytes of each file in the order of the `--path` options, with
nothing between them, and adds no newline. It reads no working file, so an edit on
disk does not change what it prints. It reads each file through the one reader of
stored content, which follows a delta chain of any length, under the ceiling of one
artifact. It holds one file at a time.

Cat is a [read command](#read-commands-beside-a-writer). It reads one snapshot,
takes no write lock and writes no row, as `status` does. When the last update of
the checkout did not finish, cat prints the note of a read command. It then reads
the version that the checkout row names.

Cat refuses these cases:

| Refusal | Status | Message |
|---|---|---|
| A path that the version does not hold, with no `-r` | 1 | `no such file: PATH`, as in Fossil |
| A path that the version does not hold, with `-r VERSION` | 1 | `file PATH does not exist in check-in VERSION`, as in Fossil |
| An unknown or ambiguous version name | 1 | The message of `update` |
| A `--compartment` name that no compartment of working files has | 1 | `no compartment is named "NAME"`, or names the compartment |
| A path that is not a tracking path, such as `../a` | 1 | `invalid tracking path` |
| No `--path`, or a file named without `--path` | 1 | The usage line |
| `-o`, `--out` or `-R` of `fossil cat`, also in the form `--out=FILE` | 69 | Names the option |

Cat prints each file as soon as it has read it. When cat refuses a later file, it
has already printed the files before it, as Fossil does. If a write to standard
output fails, for example on a closed pipe, cat exits 1 and names the cause.
`fossil cat` with no file prints nothing and exits 0, but `gos v cat` requires at
least one `--path`.

`just cat-oracle` reads one repository with `gos v cat` and with the pinned
`fossil cat -R`. It reads each file of each version of each branch and of the shared
root. It names each version once by its full hash and once by a prefix. It also reads a path
that no version holds. For each read, it compares the bytes, the exit status and
the message of a refusal.

Last, `just cat-oracle` opens a copy with stock Fossil at each version,
beside the Gossil working copy at the same version. There it compares `cat` with no
version and with `prev`.

## Show the changes of files

`vcs diff` shows the changes of tracked files, as `fossil diff` does. It takes
`--repository` and `--checkout` at most once, and reads each one left out from the
locator. It takes `--path PATH` once for each file or folder to show:

```sh
/path/to/gos v diff --repository /absolute/history.gossil --checkout work --path notes
```

`-r` or `--from VERSION` names the old version, and `--to VERSION` the new one in
place of the working files. With neither `-r` nor `--from`, diff compares the version
that the checkout is at with the working files. `--from` and `--to` take the version names of
[update](#update-or-check-out-a-version), as `cat` does. `--to` needs `--from`, as in
Fossil.

Diff shows the working files of each compartment after the code, and takes
`--compartment NAME`, as the section
[Read the code and the compartments](#read-the-code-and-the-compartments) says.

A path is relative to the current folder, as in `cat`. A folder shows the files
below it, and `.` shows every file. With no `--path`, diff shows every file. As in
Fossil, a path may end in `/` or start with `./`, so `d/` names the folder `d` and
`./a` names the file `a`. The options `--path`, `--from`, `--to` and `--context`
also take the form `--name=value` of Fossil, such as `--context=3` or
`--from=prev`. `--repository` and `--checkout` do not.

The output is the unified diff of `fossil diff`, byte for byte:

- Each changed file starts with a line `Index: PATH` and a line of 66 `=`. Then come
  a line `--- PATH` and a line `+++ PATH`, each with a tab after the name. Then come
  the hunks, which are the groups of changed lines, and an empty line. A hunk shows 5
  unchanged lines of context around a change, and `-c` or `--context N` sets another number. A negative number
  shows every line.
- For a binary file, one with a NUL byte or a line over 32,767 bytes, diff prints
  `cannot compute difference between binary files` in place of the hunks.
- Diff removes a UTF-8 byte order mark, and converts UTF-16 with a byte order mark
  to UTF-8, as Fossil does. A change of the final newline alone, or of the byte
  order mark alone, changes no line. Diff then prints the `Index:` line and no hunk.
- Against the working files, a pending addition prints `ADDED    PATH`, a pending
  removal `DELETED  PATH` and a missing file `MISSING  PATH`, with no hunk. Between
  two versions, these lines are `ADDED   PATH` and `DELETED PATH`, with Fossil's
  spacing.
- `-v`, `--verbose`, `-N` or `--new-file` shows the whole text of such a file too,
  with `/dev/null` as its other name.
- `--brief` prints `CHANGED  PATH`, or `CHANGED PATH` between two versions, for
  each changed file, and no hunk.
- For a file of a version whose bytes `gos v purge` removed, diff prints
  `PATH: purged on DATE` in place of each other line of the path. It exits with 0.
  The section [After a purge](#after-a-purge) gives the rules.

Diff shows nothing for a change of the executable bit alone, as Fossil does.

Diff finds the changed files as `status` does, and reads a working file only to
show it. It reads each version of a file through the one reader of stored content.
It holds in memory only the two versions of one file at a time. The line diff takes
two versions whose sizes add up to at most 2 GiB, and whose lines add up to at most
1,000,000. Past either limit, diff prints
`cannot compute difference between files this large`. Fossil sets no such limit.

For a tracked file that is now a symlink to a file, diff prints
`cannot compute difference between symlink and regular file`. Fossil
follows the symlink, but Gossil opens no symlink in the checkout. Under
`--brief`, diff prints `CHANGED  PATH` for that file, as Fossil does for a
symlink to other bytes.

A directory, a FIFO or a symlink to a directory in place of a tracked file stops
the diff before it prints anything, as in Fossil. Diff prints
`not an ordinary file: FULLPATH` for each such file, then
`abort due to prior errors`, and exits 1. `FULLPATH` is the path of the file under
the registered root.

Diff reads only the facts of a file that it cannot open, as Fossil does. In a diff
against the checkout, such a file shows nothing when it has the size and time of its
record. Diff must read a changed file of the recorded size to compare it. So diff
stops at that file with `cannot open FULLPATH for reading` and exit 1, and prints no
`Index:` line for it. A changed file of another size prints its `Index:` line first, then stops the same
way. With `--from`, a file that the checkout does not count as changed but whose
version differs from the `--from` version also prints its `Index:` line, then
stops.

`status` lists such a file as edited, or refuses it with the same message
when it must read the file. `update`, `checkout` and `revert` read each file that
they replace, so they refuse any tracked file that they cannot open, with the same
message, before they write. If a file changes while diff or status reads it, the
command stops with `the file "PATH" changed while gossil read it; nothing was
stored; run the command again`.

Diff is a [read command](#read-commands-beside-a-writer). It reads one snapshot,
takes no write lock and writes no row. It prints each file as soon as it has
compared it.

Diff refuses these cases:

| Refusal | Status | Message |
|---|---|---|
| A `--path` that matched no changed file, with nothing at the path | 1 | `not found: 'PATH'`, as in Fossil, after the output of the other files. A symlink that leads nowhere counts as nothing |
| A `--path` below a symlink to a folder | 1 | Names the symlink and the path, since Gossil follows no symlink to a folder |
| A directory, a FIFO or a symlink to a directory in place of a tracked file | 1 | `not an ordinary file: FULLPATH`, then `abort due to prior errors`, as in Fossil |
| A changed file that diff cannot open | 1 | `cannot open FULLPATH for reading`, as in Fossil |
| `--to` with no `--from` | 1 | `must use --from if --to is present`, as in Fossil |
| An unknown or ambiguous version name | 1 | The message of `update` |
| A `--compartment` name that no compartment of working files has | 1 | `no compartment is named "NAME"`, or names the compartment |
| A path that is not a tracking path, such as `../a` | 1 | `invalid tracking path` |
| A file named without `--path`, or an unknown or repeated option | 1 | The usage line |
| An option of `fossil diff` that this build lacks, also in the form `--name=value` | 69 | Names the option |
| `--from DIRECTORY`, a value with `/` that names a folder | 69 | `gossil: diff does not support --from DIRECTORY in this build` |

This build lacks these options of `fossil diff`:

- another repository: `-R REPO`. In Gossil, `--repository` names the
  repository of the checkout.
- other formats: `-b`/`--browser`, `--by`, `--html`, `--json`, `--tcl`, `--tk`,
  `--tclsh`, `--webpage`, `-y`/`--side-by-side`, `--yy`, `-W`/`--width`, `--dark`
  and `-n`/`--linenum`
- other comparisons: `-w`/`--ignore-all-space`, `-Z`/`--ignore-trailing-space`,
  `--strip-trailing-cr`, `--invert`, `-s`/`--numstat` and `-h`/`--versions`
- other versions: `--branch`, `-ci`/`--checkin` and `--undo`
- external programs: `--command`, `--binary`, `--diff-binary`,
  `--exec-abs-paths`, `--exec-rel-paths` and `--label`
- the debug options `--debug`, `--noopt`, `--raw` and `--bytoken`.

Diff takes `-i`/`--internal` and `--unified` and ignores them, because its own
unified diff is the only format that it prints.

`just diff-oracle` runs the pinned `fossil diff` on a copy of one repository. It
compares each pair of versions of each branch and of the shared root, with `-v`,
`--brief` and `-c`.

The recipe then opens the copy with stock Fossil at the tip. In both checkouts it
makes the same edits, a pending addition, a pending removal and a missing file.
In those checkouts it compares diff against the checkout and against each version, with a path
filter. It also compares the refusal of a path that matched nothing, the spellings
`--context=1`, `--from=prev`, `./a` and `u16/`, and a symlink that leads nowhere.

It then compares a file with no read permission, unchanged and changed, and UTF-16 text with
an odd final byte or a lone surrogate. Last, it compares a directory, a FIFO and a
symlink to a directory in place of tracked files. Each comparison of the recipe
covers standard output, standard error and the exit status, with each checkout root
written as `ROOT`. The recipe checks a symlink to a file in place of a tracked file
as a known difference.

## List the branches

`vcs branch` reads the branches of the repository, as `fossil branch` does, and
changes nothing. Each subcommand takes `--repository` and `--checkout` exactly
once.

```sh
/path/to/gos v branch list --repository /absolute/history.gossil --checkout work
```

| Subcommand | What it prints |
|---|---|
| `list` or `ls`, or no subcommand | One line for each open branch |
| `current` | The branch of the checkout |
| `info NAME ...` | One line for each NAME, with its open leaf |
| `new NAME BASIS` | Start a private branch at BASIS, or a shared one with `--scope shared`, as the next sections say |
| `close NAME ...` | Mark the tip of each branch closed |
| `reopen NAME ...` | Take the closed mark back |

`list` takes these options of `fossil branch list`:

| Option | Meaning |
|---|---|
| `-a` or `--all` | List open and closed branches |
| `-c` or `--closed` | List only closed branches, even with `-a` |
| `-p` | List only private branches |
| `-t` | List the most recently changed branch first |
| `-r` | Reverse the order |
| `GLOB` | List only the names that match the pattern |

Each line of `list` holds a mark, then the name. The mark is `#` for a private
branch, and `*` for the branch of the checkout, as in Fossil. A branch with no
`#` is shared, as the section [the privacy of a branch](#the-privacy-of-a-branch)
says:

```text
#* idea
   trunk
```

`list` leaves out the branches of the compartments, whose names start with `gossil-compartment/`.
`fossil branch list` still shows them, marked `#` as private.

With `-p`, Fossil prints no `#`, and neither does Gossil. When both scopes hold
a name, Gossil lists the name once for each scope, and Fossil lists it once.

`current` prints the branch of the working copy, the branch of its head, as Fossil does.

`info` prints `NAME: open as of DATE on HASH` for a branch with an open leaf,
with the first 16 digits of the hash and the date in UTC. It prints
`NAME: not an open branch` for any other name. A NAME can take the prefix
`private:` or `shared:`. A plain NAME that is open in both scopes exits 1, and
the message gives both prefixed forms.

The options of `branch` may come before the subcommand, as in Fossil, such as
`gos v branch --repository R --checkout W current`. `--help` or `-h` anywhere
prints the usage.

The subcommands `hide`, `unhide` and `lsh` exit 69, and so do the `list`
options `-m`, `--merged`, `-M`, `--unmerged`, `--self`, `--username` and
`--users`. Any other prefix of a NAME, such as `tag:`, also exits 69. An unknown
subcommand or option, and a second GLOB, exit 1.

`just branch-oracle` runs six tests with stock Fossil. The first adds tags to a
Gossil repository with stock Fossil. It then compares `fossil info NAME` with
the version that each name selects in Gossil, and compares `fossil branch` and
the timeline fields with Gossil. The second runs one history of private branches
in Gossil, and checks it with Fossil, as the next section says. The third and
fourth do the same for shared branches, and for one working copy that moves to a
private branch, as the section
[make a shared branch](#make-a-shared-branch) says. The fifth does the same for
tags, as the section [tag a check-in](#tag-a-check-in) says.

The sixth test checks the rows `gossil-branch:NAME` with stock Fossil, as the
section [the privacy of a branch](#the-privacy-of-a-branch) says. It makes
branches with stock Fossil, and runs a stock publish, a rebuild and both kinds of clone.

## Make a private branch

A private branch is a chain of private check-ins, as `fossil commit --private`
writes it. Each check-in holds every tracked file, so no clone and no push gets a
file, a name or a comment of the branch. The section
[make a shared branch](#make-a-shared-branch) gives the public form.

`commit --branch NAME`, `-b NAME` or `--branch=NAME` records the first check-in
of a new private branch, from the head of the working copy, as
`fossil commit --private --branch NAME` does. The head may be any check-in, a leaf or
not. It may be the shared root, a public check-in, or a check-in of another private branch. The working copy is then on the new
branch, and a later commit at the leaf of the branch needs no `--branch`.

`--scope shared` with `--branch` makes a shared branch instead. At a check-in of a
private branch it exits 1, because it would publish the private parent. Only a
merge can publish the branch, and this build has no merge.
`commit --branch NAME --scope private` exits 69, because a new branch is private
already. A commit at a check-in of the branch that is not its leaf exits 1 with
`would fork`, and names the leaf of the branch.

`land` can publish the tree of the tip of a private branch that starts at the tip
of `trunk`, as one new check-in on `trunk`. The check-ins of the branch stay
private, as [Land a private branch on trunk](#land-a-private-branch-on-trunk) says.

```sh
gos v commit --repository R --checkout W --user me -m "Try it" --date-override 2026-12-01T09:00:00 --branch idea
```

It prints `Recorded private check-in: HASH`. A commit with no change prints
`No changes`, records nothing and exits with status 1. A commit that starts a
branch has no change when each file matches the head.

In a working copy with no Git, a commit that starts a branch with a change of the notes alone still
records. It writes a private check-in of the code with the tree of its parent, as
`fossil commit --private --branch NAME --allow-empty` does. Then it writes a check-in of each changed
compartment that names it. With `--scope shared`, such a commit exits 69 before any write, because a
public check-in with no change would publish its comment.

`branch new NAME BASIS` records the first check-in of a branch at the check-in
BASIS, with the files of BASIS and the comment `Create new branch named "NAME"`,
as `fossil branch new` does. It does not move the checkout. It prints
`New branch: HASH`.

```sh
gos v branch new --repository R --checkout W --user me --date-override 2026-12-01T09:00:00 idea trunk
```

`branch close NAME ...` and `branch reopen NAME ...` write one control artifact
that marks or unmarks the tip of each named branch, as `fossil branch close`
does. When the names hold leaves of a shared branch and of a private branch,
they write two control artifacts, and the public one comes first. They print
`Saved new control artifact HASH (RID N).` With `-v`, they first print `Closing branch [NAME] HASH` or `Re-opening branch [NAME] HASH` for
each branch. The command skips a branch whose tip is closed or open already,
and a name that selects a check-in that is not a tip. For each one it prints a
line on stderr that starts `Skipping`, as Fossil does, and writes nothing for it. When no branch
is left to mark, the command prints `No tags added - nothing to do.` on stderr,
writes no artifact and exits 0.

Fossil makes the control artifact of a private leaf public, so a stock clone
holds a phantom of the private check-in that it names. Gossil writes it private.
A commit at the closed tip of a branch exits 1, and names `branch reopen`.
`branch reopen` can also print the `NOTE:` of
[a tag and the notes of a compartment](#a-tag-and-the-notes-of-a-compartment) for each
tag of a leaf that it reopens.

A new branch cancels only the branch of its basis, with the card `-sym-OLD *`.
`fossil branch new` writes a cancel card for each `sym-` tag of the basis, and
`fossil commit --branch` writes one for each propagating `sym-` tag only. A plain
tag names one check-in and never reaches the new one, so neither card changes the
tags of a check-in. The cards of `commit --branch` are those of Fossil, because
the only propagating tag that Gossil writes is a branch. The cards of `branch new` from a
tagged basis differ from Fossil, so that the first check-in of a shared branch
never names a private tag.

`new`, `close` and `reopen` take `--user USER`, or the default user, as the
section [find the checkout, the paths and the user](#find-the-checkout-the-paths-and-the-user)
says. `--date-override DATE` and
`--allow-future` work as for a commit. Without a date, or with `now`, the command
takes the time of the clock in UTC. When the clock does not pass the date of the newest
check-in or control artifact, it takes one millisecond after that date, as a commit does.

The date of the check-in of `new` must follow each check-in of the repository, as
for a commit. The command converts each date to the
[native date grammar](task-ticket.md#date-domain) before it writes the control
artifact, so the artifact never holds `now`. The date of a control artifact must
also follow each check-in and control artifact of the repository.

`-n` or `--dry-run` runs the command, prints its usual line and then a
line that starts `Dry-run mode: rolling back`, and records nothing. With `-v`,
a dry run of `close` or `reopen` also prints the control artifact. `new` also
takes `--private`, `--scope private` and `--nosync`, which change nothing.

### The check-in of a private branch

The first check-in of a branch has these cards, as `fossil commit --private
--branch NAME` writes them:

- The P card names the check-in that it follows, its one parent.
- The T cards `*branch * NAME` and `*sym-NAME *` start the branch, and
  `-sym-OLD *` ends the branch of the parent.

A later check-in of the branch names its parent alone, and has no T card, as
`fossil commit` on a private branch writes it.

### Refusals of private branches

| Case | Status |
|---|---|
| A name that is empty, over 255 bytes, holds a space, a control character or a colon, has 4 or more hexadecimal digits only, is a keyword (`tip`, `latest`, `current`, `prev`, `previous`, `next` or `ckout`), starts with `gossil-private/`, `wiki-`, `tkt-` or `event-`, or is `trunk` | 1 |
| A name of an open branch, or the name of the branch of BASIS | 1 |
| A reopen of a leaf whose name another open leaf holds, or of two leaves of one name in one call. It prints `an open branch named "NAME" already exists` | 1 |
| `--scope shared` with `commit --branch` or `branch new` at a private check-in | 1 |
| `branch new` with both `--scope shared` and `--private` | 1 |
| `commit --scope` without `--branch`, or `commit --branch NAME --scope private` | 69 |
| A commit at a check-in of a branch that is not its leaf | 1 |
| A close of `trunk` or of a check-in of `trunk` | 1 |
| A control date that Gossil does not read, such as `tomorrow`, a date more than one day after the clock without `--allow-future`, a date that does not follow each check-in and control artifact, or no date when the newest check-in or control artifact is more than one day after the clock, without `--allow-future` | 1 |
| A commit at a closed tip | 1 |
| `new`, `close` or `reopen` with no `--user` and no default user | 1 |
| `--bgcolor`, `--nosign` or `--user-override`, and `new -c` | 69 |
| `--allow-fork` of `commit` | 69 |

`gos v verify` proves each check-in of a branch, its one parent, its cards and
its control artifacts. It admits a public control artifact of stock Fossil for a
public check-in, such as one of `fossil branch close`, `fossil tag add` or
`fossil amend`. It also admits a private one of `fossil tag add` for a private
check-in. It refuses a public control artifact that names a private check-in, such as one that
stock `fossil branch close` writes for a private branch.

`just branch-oracle` runs the same history in Gossil and in the pinned Fossil.
Each check-in of a private branch has the same bytes in both.
A `fossil rebuild` of a copy gives the same native rows, and `fossil open` of a
copy at each check-in of a branch gives the files of `gos v checkout`. Both forms
of a stock clone, and a push, hold no private hash, branch name, tag or comment.
The oracle also shows that the clone of a Fossil repository holds a phantom after
`fossil branch close`, and that the clone of the Gossil repository holds none.

## Make a shared branch

A shared branch is a chain of public check-ins beside trunk, with a public name.
Each clone and push carries its check-ins.

`branch new NAME BASIS --scope shared` records the first check-in of a shared
branch at the shared check-in BASIS, as `fossil branch new` does. The check-in
has the comment `Create new branch named "NAME"`, the files of BASIS, and the T
cards `*branch * NAME`, `*sym-NAME *` and `-sym-OLD *`. It has the same bytes as
the check-in of `fossil branch new`. A dry run prints `PUBLISH branch NAME`
first.

```sh
gos v branch new --repository R --checkout W --user me --date-override 2026-12-01T09:00:00.000 --scope shared feat trunk
```

`commit --branch NAME --scope shared` records the first check-in of a shared
branch from the head of the working copy, with the changed working files, as
`fossil commit --branch NAME` does. The head must be a public check-in. It may be any
version, so the commit gives a name to a fork.
`--close` adds the card `+closed *`, which closes the new check-in, as
`fossil commit --close` does. A dry run prints `PUBLISH branch NAME` before its
`PUBLISH PATH` lines.

```sh
gos v commit --repository R --checkout W --user me -m "Try it" --date-override 2026-12-01T09:05:00.000 --branch feat --scope shared
```

`update feat` moves the working copy to the leaf of the shared branch `feat`, as
the section [update or check out a version](#update-or-check-out-a-version) says.
A plain `commit` there records the next public check-in of the branch. The head
must be the leaf of its branch. Otherwise the commit would fork, and its message
names that leaf. A commit with `--branch NAME` there starts a private branch from
the shared check-in.

`branch close` and `branch reopen` of a shared branch write a public control
artifact, with the bytes of `fossil branch close`. A stock clone holds it.

A branch is wholly shared or wholly private, so a new branch of either scope takes
no name of an open branch. Such a name exits 1. A command that makes a shared branch with the name
of a closed private branch exits 1 too. So does a command that makes a private branch
with the name of a closed shared branch that has the row of the next section.

| Case | Status |
|---|---|
| A shared branch from a check-in of a private branch, which would publish a private hash | 1 |
| A name of an open branch of either scope, or the name of the branch of the basis | 1 |
| A name that the name rules of a private branch refuse, such as `trunk` or `gossil-private/x` | 1 |
| A shared branch with the name of a closed private branch, or a private branch with the name of a closed shared branch that has a row | 1 |
| `--close` at `trunk`, without `--branch` | 1 |
| A commit at a closed leaf | 1 |
| A commit at a check-in of a shared branch that is not its leaf | 1 |

### The privacy of a branch

`trunk` is shared. Each other branch that Gossil makes is private unless Fossil's
table `config` holds the row `gossil-branch:NAME` with the value `shared`. `branch new --scope
shared` and `commit --branch NAME --scope shared` write that row when they write
the first check-in of the branch, in the same transaction. The row holds the time
in Unix seconds in `mtime`, as Fossil's `db_set` writes it. A dry run writes no row. No other command
writes it.

A public branch with no row is shared too. Stock Fossil never writes the row, so
a branch that a pull or a stock `fossil branch new` brings has none. Such a branch
blocks no write, even when a private branch has the same name, and Gossil writes no
row for it. `branch list` then lists the name once for each scope.

`gos v verify` and each write refuse these states, and name the branch:

| Case | Status of verify | Status of a write |
|---|---|---|
| A row with a value other than `shared` | 74 | 1 |
| A row whose NAME the rules of a new branch name refuse, such as `trunk` | 74 | 1 |
| A row whose branch holds a private check-in | 74 | 1 |

A gos command that would make such a state rolls back and writes nothing. But a commit
of Gossil 0.59.0 on a closed shared branch with a row leaves a
private check-in beside the row. In that state nothing private is public, and the message
of the refusal names the repair, which deletes the row with `sqlite3`:

```sh
sqlite3 REPO 'DELETE FROM config WHERE name='\''gossil-branch:NAME'\'''
```

The repair runs `sqlite3`, because stock Fossil refuses a SQLite file that `gos v lock`
locked. The SQL doubles each `'` of NAME. The shell takes the statement as one
single-quoted word, so it expands no `$` or backtick of NAME. The shared branch then has
no row, and stays shared.

The refusal of a row with a bad value or name names the recovery `gos v backup --repository REPO --restore BACKUP`. The
check of the private ledger refuses a stock `fossil publish` of a private check-in, as
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds)
says.

A stock clone over HTTP, a pull and a push carry no row. Fossil sends only the
rows of `config` that `aConfig` of `configure.c` names. `fossil clone FILE`
and a stock `fossil rebuild` keep the rows.

### Proof of a shared branch

`gos v verify` proves each check-in of a shared branch and its cards. It proves
each `+closed` card and each public control artifact, which may name only a
check-in of a shared branch other than trunk. It refuses two open leaves of one
shared branch.

`just branch-oracle` runs one history of shared branches in Gossil and in the
pinned Fossil. The history holds a `branch new`, a commit on the branch, a fork
with `--branch --close`, a reopen and a close. Each manifest and each control
artifact has the same bytes in both. The history then adds a private branch
beside them. A `fossil rebuild` of a copy gives the same
native rows, and `fossil open` at each check-in gives the files of
`gos v checkout`. Both forms of a stock clone, and a push, hold each shared
check-in and no private hash, path, branch name or comment.

A second history moves one working copy from the shared branch `release-1` to a
private branch and back, with a commit on each branch. A rebuild gives the same
native rows, and `fossil open` at each private check-in gives the files of
`gos v checkout`. Both forms of a stock clone, and a push, hold no private content.

## Land a private branch on trunk

`land BRANCH` copies the tree of the tip of the private branch BRANCH into one new
public check-in L on `trunk`, in one transaction. L has the tip of `trunk` as its one
parent, and names no private check-in. Its bytes are those of `fossil commit` at the
tip of `trunk` with the tree of BRANCH. The check-ins of BRANCH, their comments and the
name BRANCH stay private, so no clone and no push holds them. The bytes of each working
file that L adds or changes on `trunk` become public, as in a public commit, and leave the
private ledger.

```sh
gos v land --user me -m "Land feat" --date-override 2026-12-01T09:20:00.000 feat
```

The land finds the SQLite file and the working copy from the locator of the current
folder, as a commit does, and takes `--repository` and `--checkout`. It takes the
comment, the user and the date as a commit does. It needs `-m`/`--comment` or
`-M`/`--message-file`. It takes the default user without `--user`, and the clock in the
write transaction without `--date-override`.

`--allow-future` lets a date more than one day after the clock pass. `-n`/`--dry-run`
rolls the land back. As a commit does, it prints a `PUBLISH PATH` line for each path whose
hash at the tip of BRANCH differs from its hash at the tip of `trunk`. Then it prints the
comment that L would publish. A change of the mode alone gets no `PUBLISH` line.

The land moves no working copy, and reads no working file, so an unsaved edit stays as
it is. It adds L to the generation of the working copy where it runs, as `branch new` does.
It also adds each check-in C that it writes, as a commit adds a pin C. `update trunk`
takes a working copy to L and to the notes of L. It refuses unsaved changes, as each
update does.

BRANCH stays open, and a later commit on it stays private. BRANCH still starts at the
old tip of `trunk`, so a second land of it refuses. Start a new branch at L for more
work.

### The notes of a land

The land also brings the notes of BRANCH to `trunk`. It compares the notes of each
compartment at the tip of BRANCH and at the tip of `trunk`. When they differ, it writes one
private check-in C in the same transaction.

The C names L by its code card, and holds the working files and the captured paths of
the notes at the tip of BRANCH. It follows the C of the notes at the tip of `trunk`, or
the shared root when `trunk` has no notes, on the branch `gossil-compartment/ID/trunk`.
It leaves out each working file that `gos v purge` removed. No clone and no push holds a
C. The land prints one line of output for each C, as a commit does:

```text
Recorded private check-in of the compartment agent: HASH
```

A dry run prints `Dry run, nothing recorded: the land would record the private check-in
HASH of the compartment NAME` in place of that line.

When the notes are the same at both tips, the land writes no C. L then takes the notes
of the tip of `trunk` through its first parent.

A land must not drop a change of the notes of `trunk`. A commit of notes alone writes no
check-in of the code. So a user can commit notes at the tip of `trunk` after BRANCH started
there. The land then compares three sets of notes for each compartment:

- the notes at the tip of BRANCH
- the notes at the tip of `trunk`
- the base, the last C that both of them follow, or no notes when they share none

The notes of a path at the tip of `trunk` can differ both from the base and from the notes at
the tip of BRANCH. A land would then drop that change of `trunk`. So it refuses with status 1, and
names each such path with the command that copies the change to BRANCH. For example, the user
committed `.agents/plan.md` alone on `trunk` after `feat` started:

```text
land refuses "feat": the notes of trunk changed after the branch took its notes, and the branch does not hold the change, so a land would drop it. In the compartment agent: for .agents/plan.md run gos v revert -r trunk --compartment 'agent' --path '.agents/plan.md'. Copy each change to the branch at the root of a working copy at its tip (gos v update 'feat'), run gos v commit -m COMMENT, then land again. The land then needs the version of trunk of each path named, so a change of the branch to such a path waits: commit it again on trunk after the land; nothing was changed
```

Run each command at the root of the working copy, because each path starts there. The
command depends on the change:

| Change on `trunk` | Command on BRANCH |
|---|---|
| A path that both tips hold | `gos v revert -r trunk --compartment NAME --path PATH` |
| A path that only `trunk` holds | `test ! -e PATH && mkdir -p FOLDER && gos v cat -r trunk --compartment NAME --path PATH > PATH`, with `chmod +x PATH` for an executable working file, then `gos v add --path PATH`. The test keeps an untracked working file at PATH |
| A path that `trunk` removed | `gos v rm --path PATH` |
| A captured path | `mkdir DIR`, with DIR a new folder outside the working copy, then for each captured path of the capture `gos v cat -r trunk --compartment NAME --path PATH > DIR/REL`, with `mkdir -p DIR/FOLDER` first for a REL in a subfolder and `chmod +x DIR/REL` for an executable captured path, then `gos v capture --from DIR --as CAPTURE --compartment NAME`. A capture keeps each of its paths that DIR lacks, so the copy changes only the paths named |

After the copy and a commit on BRANCH, a second land passes. Its C follows the notes of
`trunk`, and holds the notes of BRANCH.

This build has no merge of notes. So when BRANCH changed a path that `trunk` changed
too, the refusal says that the copy replaces the change of the branch. The land then
needs the version of `trunk` of that path, and it still refuses after a merge by hand on
BRANCH. Land with the version of `trunk`, then run `gos v update trunk`, make the change
of the branch again, and commit it. The check-ins of BRANCH keep its own version.

Sometimes the code of BRANCH is the code of `trunk`, and only the notes differ. L would
then be a public check-in with no change of the code, so the land refuses with
`No changes`. The refusal first names `gos v update trunk`. Then, for each path that BRANCH
changed since the base, it names a command of the table above, with BRANCH in place of
`trunk`. Last it names `gos v commit`. Those commands bring the changes of the notes of
BRANCH to `trunk` without a land.

Those commands keep each change of `trunk` to a path that BRANCH did not change. When
`trunk` changed a path in the same way as BRANCH, the refusal does not name it, because
`trunk` holds that change already. For example, the refusal does not name a path that
both removed. When `trunk` changed the path in another way, the refusal says that the
copy replaces the change of `trunk`.

Each refusal comes before any write, and leaves the SQLite file as it was:

| Case | Status |
|---|---|
| The root of the working copy holds `.git` | 1 |
| The restore guard stands | 1 |
| BRANCH is `trunk`, a branch of a compartment, or no branch | 1 |
| BRANCH is a shared branch, whose check-ins are public already | 69 |
| BRANCH has no open leaf | 1 |
| The tree of the tip of BRANCH names a working file that `gos v purge` removed | 1 |
| BRANCH does not start at the tip of `trunk`: the first parent of its first check-in is another check-in | 1 |
| The land would drop a change of the notes of `trunk` | 1 |
| L would add a path to `trunk` that a pattern of a compartment claims | 1 |
| L would add a path to `trunk` that the walk of `add .` leaves out: a name that begins with a dot, a path that `ignore-glob` or `clean-glob` matches, a name that Fossil reserves, the name of a copy of `gos v backup`, or a folder `.gossil` | 1 |
| L would add a top-level folder or working file that the tip of `trunk` does not hold | 1 |
| The tree of the tip of BRANCH is the tree of the tip of `trunk` | 1 |

The start rule follows open question c of the compartment addressing amendment. When
`trunk` gained a check-in after BRANCH started, L would drop that change, and this build
has no merge. So the refusal names `gos v update trunk` and a new branch there. The tip
of `trunk` is the newest open leaf of `trunk`, as `update trunk` takes it, or the
shared root before the first check-in of `trunk`.

The rule of new top-level names follows `add .` on `trunk`, which holds back each new
top-level folder and working file. `add .` on a private branch takes such a name. Without
the rule, a land could make public a name that `add .` on `trunk` holds back. So the
land refuses each top-level name of the tree of BRANCH that the tip of `trunk` does not
hold, and lists each one.

Names compare byte for byte, so `SRC` is a new name beside `src`. A folder is new where
the tip of `trunk` holds a working file of the same name. A working file is new where the
tip holds a folder of the same name. When the tip of `trunk` holds no working file, the
land takes every name, as the first import of `add .` does.

To share such a name, land the branch without it, then add it on `trunk`. In the example
below, the new names are the folder `scratch` and the working file `notes.txt`. `gos v rm`
takes the path of each working file, not of a folder, and keeps the working files:

```sh
gos v rm --path scratch/x --path notes.txt
gos v commit -m "Leave scratch and notes.txt out of the land"
gos v land feat -m "Land feat"
gos v update trunk
gos v add --path scratch --path notes.txt
gos v commit -m "Share scratch and notes.txt"
```

When the new names are the only change of the branch, the land then records nothing and
refuses with `No changes`. Skip the land, and go on with `gos v update trunk`.

To keep a name private, stop after the land. The name then stays in the private
check-ins of the branch, and its working files stay in the working copy.

A land also refuses each new path that the walk of `add .` on `trunk` leaves out. On a private
branch, `add --path` takes such a path by name. The walk leaves out a name that begins with a
dot, unless the setting `dotfiles` is on. It also leaves out a path that a pattern of the setting
`ignore-glob` or `clean-glob` matches. The land reads these settings from the SQLite file, as add
does.

The land tries each folder of the path, from the root down, and then the path. So it refuses
`src/.cache/k` for its folder `src/.cache`. It does not refuse a path that the tip of `trunk`
already holds. A land onto a `trunk` with no working file refuses such a path too. This refusal comes after the
refusal of a claimed path and before the refusal of a new top-level name. It lists each path and
the rule that leaves it out:

```text
land refuses "feat": its tip holds "src/.env" (its name begins with a dot and the setting dotfiles is off), which the tip of trunk does not hold. The walk of gos v add . on trunk leaves such a path out, so a land may not make it public. [...]
```

To share such a path, land the branch without it, then add it by name on `trunk`. Add tracks
a path that it names whatever the settings say:

```sh
gos v rm --path src/.env
gos v commit -m "Leave src/.env out of the land"
gos v land feat -m "Land feat"
gos v update trunk
gos v add --path src/.env
gos v commit -m "Share src/.env"
```

To keep such a path private, stop after the land, as for a new top-level name.

The walk also leaves out these names, whatever the settings say:

- A working file whose name Fossil reserves for its checkout database, such as `_FOSSIL_` or, at
  the root, `.fos`.
- A working file with the name of a copy of `gos v backup`, such as
  `repo.fossil.before-restore-TIME`, which holds all private data.
- A folder `.gossil`, in any letter case.

A named add refuses each of them, so only a stock Fossil commit could put one on a private branch.
The land refuses each such new path too, with the same status and in the same list.

For such a path the refusal gives `gos v rm` and the land, and no add. It gives no add even when
the dot-file rule or a pattern leaves the path out first. So the path stays in the private
check-ins of the branch.

The walk also leaves out a symbolic link and a folder that holds another working copy. The land
does not try them yet.

## Fork a new working copy at a version

`fork` starts a new branch at a version and opens a new working copy of it in another
folder, in one command. Use it to try several ideas side by side, each with its own notes.

```sh
gos v fork A1 --root ../roses --branch roses
```

It does the work of `branch new NAME VERSION` and of `open --root DIR` at the new branch. The
working copy where the fork runs keeps its head, its notes, its rows and its working files. The fork
finds the SQLite file and that working copy from the folder where it runs, as each `gos v` command
does. It takes these arguments:

- **VERSION** is any name of a version of the code that `update` takes, `point:PREFIX` included.
  The fork reads `current` and `prev` in the working copy where it runs. Without VERSION the fork
  starts at the head of that working copy. With `point:PREFIX` the fork starts at the one check-in
  of the code of the point.
- **`--root DIR`** names the folder of the new working copy. When DIR is missing, the fork creates it,
  with the mode that the umask gives. It creates only the last part of the path, so the parent of DIR
  must exist. An existing DIR must be an empty folder. A fork makes a new tree, so it refuses a folder
  that holds any entry, even a `.gossil` folder, and names the first entry. To open a working copy in a
  folder with working files, use `gos v open --root DIR`.
- **`--branch NAME`** names the new branch, under the name rules of `branch new`.
- **`--scope shared`** makes the branch shared. Without it the branch is private.
- **`--checkout ID`** names the new working copy. Without it the ID is NAME.
- **`--user`, `--date-override` and `--allow-future`** work as for `branch new`. The fork has no
  `--dry-run`, because `open` has none.

The fork prints `New branch: HASH`, then the line `Opened checkout ...` of `open`. When the SQLite
file holds one live Gest project, the line `The new working copy shares the Gest project ID.` follows, where ID
is the short ID that `gos i init` prints. Then come the lines of its update, as `update` prints them.

With `point:PREFIX`, a line `NOTE:` follows for each compartment whose check-in in the point differs
from the notes that the new working copy shows. Each such line names the `gos v cat -r` that reads the
notes of the point. It also names `gos v revert -r HASH --compartment NAME`, with the hash of the C of
the point. That revert writes each working file of the compartment that the new working copy tracks and
the C holds, as it is in that C. When the new working copy shows no check-in of the compartment, the
note names no revert.

The first check-in of NAME holds the tree of VERSION, as `branch new` writes it, and the fork writes
no check-in of a compartment. The new working copy shows, for each compartment, the notes of the
version. The first commit of notes there starts the compartment branch of NAME, after those notes.
When VERSION is the open leaf of its branch, a later commit of notes at VERSION first pins the notes
of the new branch. So the fork keeps the notes that it started with.

The new working copy shares the Gest project of the SQLite file. When the SQLite file holds exactly one
live project, the transaction of the fork binds the new working copy to it, as `gos i init` there
would. So `gos i task list` and `gos i task create` work in the new working copy at once. With no
project, the fork binds nothing, and `gos i init` in either working copy makes the project.
`gos v close` of the new working copy removes its binding.

The fork does not carry unsaved changes. On standard error it names each changed path of the working
copy where it runs, and it leaves the changes there.

A private fork writes a private check-in, as `branch new` does. A shared fork writes a public check-in
with the bytes of `fossil branch new` and the config row `gossil-branch:NAME`. A shared fork refuses a
private VERSION, and refuses while the restore guard stands. A fork never writes the guard, because
it takes only a new or empty folder.

### When a fork stops

The fork works in three steps. One write transaction registers the new working copy at the shared
root and writes the first check-in of NAME. Then the fork writes the locator of DIR, and then the
update of `open` moves the new working copy to that check-in.

A refusal before the transaction commits writes nothing, and removes a DIR that the fork created.
The transaction reads DIR again by its descriptor, so an entry that appeared in DIR since the first
check refuses there too.

After the transaction commits, the branch and the working copy stay. DIR was empty, so the update can
then fail only in these cases:

- A failure of the disk.
- An entry that appeared in DIR after the transaction.
- A concurrent write. It is another writer that holds the lock past the busy timeout, or a
  `gos v purge files` of a path of the new branch.

In each case the fork exits with the status of the update. On standard error it prints the refusal
of the update, then a line that names `gos v update NAME`, then `New branch: HASH`. When the fork bound
the new working copy to the Gest project, the line `The new working copy shares the Gest project ID.`
comes last. The branch, the working copy and the binding of the working copy to the Gest project stay.

The update has two phases. Its plan transaction moves the working copy to the first check-in of NAME
and opens the update journal. Then the update writes the working files. The line that names `gos v
update NAME` says in which phase the update stopped:

- Before the plan committed, the line says that the working copy is at the shared root.
- After it, the line says that the update moved the working copy to the first check-in of NAME. It
  also says that the update stopped before it wrote all the working files. The next write in DIR
  finishes the update through the journal.

Some words of the refusal are false after a fork, and the fork changes them as the table shows. For
example, a second fork with the same NAME refuses the name, so the advice to run fork again would fail.
The words that nothing was changed or stored change with a small or a capital first letter, and the
new words keep that letter.

| The update says | Before the plan, the fork prints | After the plan, the fork prints |
|---|---|---|
| `run the command again` | `run gos v update NAME in that folder` | the same |
| `run fork again` | `run gos v update NAME in that folder` | the same |
| `such as gos v update,` | `such as gos v update NAME,` | the same |
| `nothing was changed` | `the update changed nothing in that folder` | `the update did not finish` |
| `nothing was stored` | `the update stored nothing` | `the update did not finish` |

Fix the cause, then run `gos v update NAME` in DIR. If the update stopped before its plan, the working
copy stays at the shared root until you run that update. There, `gos v status` may name the tip of
`trunk` and a plain `gos v update`. Do not run that plain update, because it goes to the tip of `trunk`
and not to NAME.

When the locator is missing, run `gos v open --repository REPO --checkout ID` in DIR, then `gos v
update NAME`. The open writes the restore guard, as each rebuild of a lost locator does. While the
guard stands, Gossil refuses each public write. Run `gos v backup --repository REPO --restore-done` to
list the working files to check, then `gos v backup --repository REPO --restore-done --yes` to clear the
guard. To
remove a fork that stopped, run `gos v close --force` in DIR and `gos v branch close NAME`.

### Refusals of a fork

| Case | Status |
|---|---|
| DIR exists and is no folder or holds an entry, its parent is missing, it overlaps a working copy, or the ID is registered | 1 |
| A name that `branch new` refuses, the name of an open branch, or the name of the branch of VERSION | 1 |
| `--scope shared` at a private VERSION, or while the restore guard stands | 1 |
| A check-in of a compartment or `task:ID` as VERSION, a point with no one check-in of the code, or a version that `update` refuses, such as one that holds a working file that `gos v purge` removed or a path in a folder `.gossil` | 1 |
| No `--user` and no default user | 1 |
| `--scope` in another form, `--dry-run`, and the other flags of `fossil open` that this build lacks | 69 |
| `.git` at the root of DIR or of the working copy where the fork runs | 78 |

When the ID is NAME and another working copy has that ID, the refusal names `--checkout ID`. Over a
Git worktree the code forks in Git, so the fork exits 78 and writes nothing.

## Tag a check-in

A tag is a name of one check-in, such as `v1.0`, with an optional value. `vcs
tag` adds, cancels, lists and finds tags, as `fossil tag` does. A tag is private
unless `--scope shared` makes it public. No clone and no push gets a private tag,
its value or the control artifact that holds it.

```sh
gos v tag add --repository R --checkout W --user me --date-override 2026-12-01T09:00:00.000 --scope shared v1.0 trunk "first release"
gos v tag list --repository R --checkout W trunk
```

| Subcommand | Result |
|---|---|
| `add NAME VERSION ?VALUE?` | Write one control artifact with the card `T +sym-NAME HASH ?VALUE?` |
| `cancel NAME VERSION` | Write one control artifact with the card `T -sym-NAME HASH` |
| `list ?VERSION?` or `ls ?VERSION?` | Print each tag name, or each tag of one check-in |
| `find NAME` | Print the timeline row of each check-in with the tag NAME |

The options of `tag` may come before the subcommand, as those of `branch` may.
Before the subcommand, `-n` and `-t` take the next argument as their value,
unless it names a subcommand. So `tag -n 1 find v1` reads `-n 1` as the limit of
`find`, and `tag -n add v1 trunk` reads `-n` as the dry run of `add`. Each
argument after `--` is a NAME, VERSION or VALUE, so a name or a value may start
with `-`, as in `tag add --user me --date-override DATE -- -rc trunk`. `--help`
or `-h` before `--` prints the usage.

### Add and cancel a tag

Like `branch close`, `add` and `cancel` take `--user USER` or the default user,
and they take `--date-override DATE` and `--allow-future`. The date must follow each check-in and
control artifact of the repository, as for `branch close`. They print nothing, as Fossil does, except the line of the default user when they took
it. `add` can also print the `NOTE:` of [a tag and the notes of a compartment](#a-tag-and-the-notes-of-a-compartment). With `-n` or `--dry-run`, they print
the control artifact and write nothing. A dry run of a public artifact prints the
line `PUBLISH tag NAME` first.

The scope of a tag follows these rules:

- `add` writes a private tag, unless `--scope shared` is given.
- A tag of a private check-in is private. `--scope shared` there exits 1.
- `cancel` takes the scope of the tag that it cancels. A check-in holds a tag in
  one scope only. A prefix, such as `private:v1`, checks that scope.
- A tag of a shared check-in that `--scope shared` adds is public, and so is its
  control artifact.

A name follows the rules of a branch name, as the section
[refusals of private branches](#refusals-of-private-branches) gives them. A value
has 1 to 4096 bytes. The event comment of the control artifact is the comment
of Fossil, such as `Edit [HASH16|HASH10]: Add tag "v1.0" with note "first
release".`

`commit --tag NAME` puts the card `T +sym-NAME *` in the new check-in, public or
private. A dry run of a public commit prints `PUBLISH tag NAME` for each tag. A commit
with `--tag` can also print the `NOTE:` of
[a tag and the notes of a compartment](#a-tag-and-the-notes-of-a-compartment).

### A tag and the notes of a compartment

A tag names a check-in of the code, and Gossil writes no tag on a check-in C of a
compartment. `tag add` on a C exits 1. `gos v update v1` and `gos v cat -r v1`
reach the notes of each compartment through the paired C of the check-in of `v1`.
The paired C is the newest C that names the check-in, or else the paired C of its
first parent.

A later commit of the notes alone, or a capture, at an open leaf gives that leaf
newer notes. Over a Git worktree a read takes the tip of the one branch of a
compartment, so a tag reaches no notes there. But another working copy of the same
SQLite file can be in Gossil alone, and its commit of notes alone changes what the
tag gives there. So `tag add` on an open leaf of its branch prints this `NOTE:` while
a native compartment exists and any working copy of the SQLite file is in Gossil
alone. It prints the `NOTE:` whichever working copy runs it, and a dry run prints it
too:

```text
NOTE: the tag v1 names the open leaf 5112e4b075 of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update v1 gives; a point from gos v change link fixes the code and the notes together
```

The same rule gives the `NOTE:` in two more commands:

- `commit --tag NAME` prints it for each tag, in the order given, when the new
  check-in is an open leaf. With `--close` the new check-in is a closed leaf, and
  the commit prints none.
- `branch reopen` prints it for each tag of each leaf that it reopens, a dry run
  included, because a reopen makes the leaf open again.

`cancel`, a tag on a check-in with a child on its branch, and a tag on the leaf
of a closed branch print no such `NOTE:`. A check-in whose only child is on another
branch is an open leaf, so a tag on it prints the `NOTE:`. When that child has a child
on its own branch, a tag on that child prints none. That tag also keeps its notes,
because a commit of the notes alone at the parent first writes a pin C for the child. Each
`NOTE:` goes to standard output, after the `User:` line of the default user.

The rule reads the working copies and the compartments at the time of the command.
A tag added while each working copy was over Git, or before the first compartment,
gets no `NOTE:`. Its notes can still move later, through a new working copy in Gossil
alone, a root that loses `.git` or a new compartment. To keep code and notes together,
link both in one point with `gos v change link`.

### Read tags

`list` with no VERSION prints each tag name that a check-in holds, one on each
line, as `fossil tag list` does. It includes the branch names, because each of
them is a tag. A name is left out when a
cancel took it off each check-in that had it, as in Fossil.

With VERSION it prints each tag of that check-in, with the prefix `sym-` taken
off, and as `NAME=VALUE` when the tag has a value. Both sort as Fossil sorts. Case is ignored, and a run of digits
compares as a number. A byte above 0x7F sorts before each ASCII byte, as in
Fossil.

`find NAME` prints one line of NDJSON for each check-in with the tag NAME, newest
first, as `gos v timeline` does. Fossil prints its own timeline format. `-n N` or
`--limit N` keeps the first N lines, which are the newest, and the default is 2000. `-t ci` or `--type
ci` changes nothing, because each tag names a check-in. A name with the prefix
`private:` or `shared:` keeps the tags of that scope.

The `tags` field of each line of `timeline` lists the tag names of the check-in.

### Refusals of tags

| Case | Status |
|---|---|
| A name that the branch rules refuse, such as `trunk`, `a:b` or `cafe` | 1 |
| A value that is empty or over 4096 bytes | 1 |
| `add --scope shared` at a private check-in | 1 |
| `add` of a name that the check-in holds in the other scope, or that is its branch | 1 |
| `add` at the empty root | 1 |
| `cancel` of a tag that the check-in does not hold | 1 |
| A prefix of the other scope, such as `private:v1` for a shared tag | 1 |
| `cancel` of a branch name, which would end the branch | 69 |
| A date that Gossil does not read, such as `tomorrow`, a date more than one day after the clock without `--allow-future`, a date that does not follow each check-in and control artifact, or no date when the newest check-in or control artifact is more than one day after the clock, without `--allow-future` | 1 |
| `commit --tag` of one name twice, or of the branch of the new check-in or of a branch that it ends | 1 |
| `add` or `cancel` with `--raw`, `--root` or `--user-override`, and `add --propagate` | 69 |
| `list --raw`, `--prefix`, `-t`/`--tagtype`, `--values`, `--sep`, `-v`/`--inverse` or `--root` | 69 |
| `find --raw`, or `-t`/`--type` with any type but `ci` | 69 |
| An unknown subcommand or option, a repeated option, or a wrong count of arguments | 1 |

`gos v verify` proves each tag. A control artifact must parse, name a check-in,
follow the name rules, and have the event row of Fossil. `gos v tag add` refuses
the empty root, but `verify` admits a tag of the root that stock Fossil wrote.

A public control artifact names only public check-ins. `verify` checks it by the rules of
Fossil, whoever wrote it. Each row of `tagxref`
of a tag must be the row of the newest card for that check-in and name. `verify`
refuses a propagating tag, such as one from `fossil tag add --propagate`.

`just branch-oracle` runs one history of tags in Gossil and in the pinned Fossil.
The history adds a shared tag with a value, cancels it, adds it again, and
commits with two `--tag` options. Each control artifact and the manifest have the
same bytes in both. Gossil then adds private tags beside them. `fossil tag list`
reads the same tags as `gos v tag list`, and a `fossil rebuild` of a copy gives
the same native rows. Both forms of a stock clone, and a push, hold the shared
tags and no private hash, tag name, value or comment.

## Commit the working files

Run `commit` from the registered root or a descendant. It takes
`--repository PATH` and `--checkout ID` at most once. It reads each one left out from
the complete locator of the current folder, as the section [find the checkout, the paths and the user](#find-the-checkout-the-paths-and-the-user) says. Use `vcs open`
first to publish or recover that locator. The configuration, marker and identity
checks described for open also apply.

A working copy is on one branch, the branch of its head. A commit records every changed
tracked working file on that branch, with the head as its one parent:

| Head of the working copy | The commit records | As Fossil writes |
|---|---|---|
| The shared root, or a check-in of `trunk` | A public check-in on `trunk` | `fossil commit` |
| A check-in of a shared branch | A public check-in on that branch | `fossil commit` |
| A check-in of a private branch | A private check-in on that branch | `fossil commit` on a private branch |
| Any check-in, with `--branch NAME` | The first private check-in of the branch NAME | `fossil commit --private --branch NAME` |
| A public check-in, with `--branch NAME --scope shared` | The first public check-in of the branch NAME | `fossil commit --branch NAME` |

A working file has no scope of its own. A commit records the working files of each private
compartment on a private branch of that compartment, beside the code. The section
[Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) gives the rules.
Work on other working files that must stay private in a working copy on a private branch.

### Record a check-in

```sh
/path/to/gos v commit --repository /absolute/history.gossil --checkout work --user alice --comment 'Save notes' --date-override '2026-11-21T12:00:00.000'
```

The date must be later than every check-in of the repository, private branches
included, and so later than the root date. These examples assume a repository made with
`--date-override '2026-11-18 12:34:56'`, as in
[initialize a repository](#initialize-a-repository).

| Required option | Meaning |
|---|---|
| `-m`/`--comment TEXT` or `-M`/`--message-file FILE` | Explicit nonempty comment, at most 999,994,880 UTF-8 bytes; give one of the two |

| Optional option | Meaning |
|---|---|
| `--repository REPO`, `--checkout ID` | Must agree with the locator of the current folder, as the section [find the checkout, the paths and the user](#find-the-checkout-the-paths-and-the-user) says |
| `--all-tracked` | Accepted and changes nothing. The commit records the complete tracked set, as `fossil commit` with no file name does; no path subset is accepted |
| `--user ACTOR` | Nonempty actor text, at most 4096 UTF-8 bytes. Without it, the default user, which the commit prints last, except for the `NOTE:` of a tag |
| `--date-override DATE` | The date of the check-in, at most 64 UTF-8 bytes. Without it, or with `now`, the date is the time of the clock in UTC, to the millisecond, or one millisecond after the newest check-in or control artifact when the clock does not pass it. A date with a space for the `T`, or with an offset such as `+05:30`, `-0800` or `+05`, is converted to UTC |
| `--allow-future` | Let a date pass that is more than one day after the clock. Without it, such a date exits 1, because each later check-in would need a later date too. With no `--date-override`, it lets the commit take the millisecond after the newest date of the repository when that date is more than one day after the clock |
| `-b`, `--branch NAME` | Start a new branch at the head of the working copy: a private branch, as the section [make a private branch](#make-a-private-branch) says, or a shared one with `--scope shared`, as the section [make a shared branch](#make-a-shared-branch) says |
| `--scope shared` | Only with `--branch NAME`: make the new branch shared. `--scope` in any other form exits 69, because a commit goes to the branch of the working copy |
| `--close` | Close the new check-in, as `fossil commit --close` does. It needs a branch other than trunk |
| `--tag NAME` | Add the tag NAME to the new check-in, as `fossil commit --tag` does. Give it once for each tag, up to 255 times. The section [tag a check-in](#tag-a-check-in) gives the rules |
| `--hash` | Read and hash every tracked file, as `fossil commit --hash` does |
| `-n` or `--dry-run` | Run the whole commit, print what it would record, and roll it back |
| `--nosync` | Changes nothing, because Gossil does not sync |
| `--compartment NAME` | Record one part only: `main` for the code, or the name of a private compartment. The section [Write one part](#write-one-part) gives the rules |
| `--change CHANGE` or `--change task:ID` | Write a version and a point of that change, in place of the current change of the working copy. The section [commit the code with its change](#commit-the-code-with-its-change) gives the rules |

`-m` and `-M` are the short names that Fossil uses. A dry run writes nothing, not even
the times of the files that it read. If an update was interrupted, a dry run does not
finish it. It prints the note of a read command and refuses with status 1, as
`update -n` does. Otherwise it prints one line, which names `shared` for a public
check-in:

```text
Dry run, nothing recorded: the commit would record the private check-in HASH
```

A dry run of a public commit first prints the lines that the section
[check-ins on trunk and on shared branches](#check-ins-on-trunk-and-on-shared-branches) shows.

`--message-file FILE` reads the comment from a file, as `fossil commit -M FILE`
and `git commit -F FILE` do. A relative name starts from the current
directory of the command. With the name `-`, commit reads the comment from
standard input:

```sh
printf 'Save notes\n\nThe long reason.\n' | gos v commit --repository /absolute/history.gossil --checkout work --user alice --message-file - --date-override '2026-11-21T12:00:00.000'
```

The command stores the comment as written, with its last newline, as Fossil
does. It drops a UTF-8 byte order mark at the start of the file, as Fossil does.
It refuses an empty file, a file with a NUL byte and a file that is not UTF-8.
Fossil reads a file that is not UTF-8 as Windows-1252 text, and Git keeps such
bytes. Commit refuses a command that gives both `--comment` and `--message-file`,
as Git refuses `-m` with `-F`. Fossil uses the `-m` comment and ignores `-M`.

A comment has at most 999,994,880 bytes. Commit stores the comment and the
actor in one row of the `event` table. SQLite holds a row of at most
1,000,000,000 bytes. The ceiling leaves 4,096 bytes for the actor and 1,024
bytes for the other values of the row. Fossil stores the same row, so its
`commit` fails at the same size. Git has no ceiling.

Commit refuses a larger comment before it opens the repository:

```text
the message file FILE has more than the 999994880 bytes that one comment may have
```

The manifest stores each space and each newline of the comment as two bytes.
So its C card, the line that holds the comment, can be twice as long as the
comment. A C card of that size still fits the manifest ceiling of
2,147,418,109 bytes. Like a file, the stored manifest must compress into
999,998,976 bytes. So commit refuses a comment near the ceiling that does not
compress, with the message for a file that does not compress.

A large comment does not fit in one argument. Linux refuses one argument of
more than 131,071 bytes, and `ARG_MAX` is 1,048,576 bytes on macOS. So give a
large comment with `--message-file`. Commit holds the whole comment in
memory, as Fossil does. Before 0.25.0, the comment had a ceiling of 1,048,576
bytes, and `--comment` was the only way to give it.

A commit with a comment of 600,000,000 bytes took 2.52 GB of memory, and
`fossil commit -M` took 5.32 GB. See the
[private recording library](native-storage.md#private-recording-library).

Commit requires at least one tracked path. It records each edit, addition and removal of a tracked path.

The command reads the complete tracked inventory and current checkout view. The library
checks all six view fields and reauthenticates owner, root and provider.
No caller-supplied replacement authority is accepted.

If a tracked file is missing from disk, the commit
stops before it reads any file, as in Fossil. The refusal names each missing path and the remedy:

```text
the tracked file "notes/review.md" is missing from the checkout; restore it, or run gos v rm to stop tracking it
```

Before 0.20.0, the same commit failed with `checkout filesystem syscall failed`.

Every commit checks the current bytes and executable mode of each tracked file.
An edit needs no second add. Saving a file alone creates no history. A change of
mode alone counts as a change, and a change of time alone does not count. Working
files remain unchanged.

Commit uses the rule of `vfile_check_signature` in Fossil's `src/vfile.c` to
decide which files it reads:

- A file that `add` added since the last check-in is always read.
- A file whose size differs from its recorded version is read, and recorded.
- A file whose size and modification time, in whole seconds, equal its checkout
  record is not read, when its inode and change time also equal the record, as
  in Git. Commit takes its hash from the parent check-in.
- Any other file is read and hashed. It is recorded only if its hash or mode
  differs, so a `touch` alone records nothing.

Commit adds Git's guard for a racy file to that rule. Each commit reads the time
of the system clock when it begins. It reads the clock after it checks for
missing files, and before it reads the size and time of any file. A check-in
stores that time in its receipt.

Each commit that writes the checkout records also stores the second of that time
as the racy stamp of the checkout. Each
[update](#update-or-check-out-a-version) also stores a racy stamp, the second at
which it began. A revert, an undo or a redo that writes a file stores one too.
The racy stamp is the row `racy-stamp` of `g_vvar`. A file is
racy when its recorded time is not at least two seconds before the racy stamp. A
checkout with no stamp row counts from the receipt of its head.

An update, a revert, an undo or a redo does not read each racy file that it
leaves alone. So before it stores its stamp, it sets the time 0 on each racy
record, and on the copy of each racy record that it saves for undo. When the
checkout has neither a stamp row nor a check-in, it sets the time 0 on every
record. Status then reads each of those files until a commit records it again.

A racy file is read and hashed at every status and commit until a later commit
stores its time again. So status and commit find an edit of the same
size that came while an earlier commit ran, even after that commit read the
file. They also find such an edit in the second after that commit ended.

The guard assumes that the clock of the checkout's file system runs within one
second of the system clock. It does not cover a network file system whose clock
runs further behind. A tool that sets the time of a file back after an edit of
the same size moves the change time of the file, as any write does. The checkout
record keeps the inode and the change time of each file, as Git's index does, so
the next status or commit reads that file and finds the edit. It also finds the
edit when a rename puts a file of the same size and the same second in place
after a commit, though Fossil misses that edit. Only a tool that can set the change time, such as
one that sets the system clock back, defeats the rule.

A check-in that
Gossil made before 0.21.0 stored the time at which it ended. So the guard is too
weak for the next commit after such a check-in. In each of these cases, run commit with
`--hash`, which reads and hashes every file.

A commit with no change stores the new time of each file that it read and found
unchanged, as Fossil's commit does. When it read a file, it also stores the racy
stamp. So the next status or commit does not read a touched file again. The
commit checks the actor, the comment and the date on a manifest with no file, and
builds no full manifest.
Before it ends, it rechecks each file that it read, and refuses the commit when
such a file changed during the commit.

Two differences from Fossil remain:

- Fossil has no racy guard.
- Fossil's `status` also writes the new time of a touched file. Gossil's status
  writes nothing, so only a commit stores that time.

The new check-in names the head of the working copy as its one parent. A check-in of
a private branch holds every tracked file as private content. A check-in of `trunk` or
of a shared branch holds every tracked file as public content.

Dates must satisfy the [native date grammar](task-ticket.md#date-domain). The
date of a commit must be strictly later than its parent, under native SQL date
conversion. It must also be later than every other check-in of the repository,
those of the private branches included, so that the order of the dates is the
order of the commits. A commit
with an earlier or equal date exits 1 before it reads a file. The message gives the
date of the parent or of the newest check-in, and says to give a later
`--date-override` or to leave the option out. Its message starts `shared manifest date must follow all parents` or `private manifest date must
follow all parents` and names the date of the parent.

A commit with no `--date-override`, or with `now`, takes its date after it holds the
write lock. The date is the clock, or one millisecond after the newest check-in or
control artifact of the repository when the clock does not pass it. So when
commits, branches and tags run at the same moment in several checkouts, none of them
fails on its date. Each takes its own millisecond, in the order in which it takes
the lock. Fossil and SQLite keep a date to the millisecond, so one millisecond is the
smallest step that keeps two dates apart, also after `fossil rebuild`.

`just clock-oracle` runs 50 such commands at once in 50 checkouts, twice. The
repository is [locked against stock Fossil](#lock-a-repository-against-stock-fossil),
as on a server. The recipe then unlocks a copy, and checks that the pinned Fossil
rebuilds the copy with the same dates in the same order.

A repository that holds a date in the future, from an earlier commit with
`--allow-future` or from a clock that was wrong, needs a later date for each later
check-in. When that date is at most one day after the clock, a commit with no date
takes the millisecond after it. When the date is more than one day after the clock,
the commit exits 1, names the date and the clock, and asks you to check the clock.
Until the clock passes that date, give `--allow-future` to take the next millisecond
anyway. Gossil does not take `fossil commit --allow-older`, because an
older date would break the order of the receipts that `verify` proves.

Actor, comment and date text must be UTF-8 without NUL. A comment may hold `[`, and the
command stores it as written, as Fossil does. Gossil builds no backlinks yet,
so the command writes no `backlink` row for a link in the comment.

On success the command prints one of these lines, followed by a newline:

```text
Recorded shared check-in: HASH
Recorded private check-in: HASH
```

`HASH` is the new native check-in hash. A commit with nothing to record prints
one line on standard error and exits with status 1, as `fossil commit` does:

```text
No changes: no tracked file of the commit has changed, so it records nothing
```

Such a commit writes no
receipt and changes no head, counter, content or classification. It changes only
the times of the files that it read and the racy stamp. Before 0.49.0 it printed
`No changes` on standard output and exited with status 0, so a script that read
that line as a success now sees status 1.

### Check-ins on trunk and on shared branches

A commit from a public head records a public check-in, as `fossil commit` makes it.
The check-in is on `trunk`, or on the shared branch of the working copy,
as the section [make a shared branch](#make-a-shared-branch) says. Stock Fossil
reads it, rebuilds it and sends it in a clone or a push.

Do not run stock `fossil server`, `fossil ui` or `fossil clone --private` on the
Gossil repository file. A stock Fossil server gives each private artifact to a
reader who asks for it by hash through `/raw`. A private clone copies each private
artifact too. Instead, make a stock clone, run `fossil remote off -R CLONE` on it,
and serve that clone. Push each later shared check-in to it with
`fossil push CLONE -R REPOSITORY --once`. The user guide section
[share files with a team](vcs.md#share-files-with-a-team)
gives the steps.

[Use Gossil with stock Fossil](fossil.md) lists the tested stock Fossil command lines
on the file, with a verdict for each.

Do not commit in a checkout of a clone that still names the Gossil repository file
as its remote. Fossil has autosync on by default, so `fossil commit` there pushes
the check-in back into the Gossil repository file. `fossil remote off -R CLONE`
prevents the push. `fossil settings autosync off -R CLONE` also prevents it, but
only until the next `fossil sync`.

Gossil reads a check-in that stock Fossil adds to the file as a public check-in.
The read commands show it on its branch, and `gos v verify` proves it. When the
stock check-in moves the tip of the branch of the working copy, `gos v status` prints a
`NOTE:` line with its hash, user and date. `gos v update` then moves the working copy
there. Each checkout of the repository prints the note
until its own update. Until then, `gos v commit` in that checkout refuses a commit
with `would fork`, and the message names the stock check-in.

As in Fossil, the tip of a branch is its newest open leaf by date. Each other open leaf
is a fork, whoever wrote it, and `gos v status` prints a `WARNING:` line for it. Gossil
accepts a commit at the leaf of a fork, and plain `gos v update` on a fork moves to the
leaf of that fork. Merge the fork in a stock clone.

Gossil refuses these stock artifacts:

- a stock check-in on a name that starts with `gossil-private/`
- a public artifact that names a private check-in or a private file
- a public ticket change or attachment that names the ticket ID of a private task or project
- a public cancel of a private tag. Stock `fossil tag cancel` writes one, and so does stock
  `fossil branch new` from a check-in with a private tag. Start a branch from such a check-in with
  `gos v branch new`. Gossil accepts a stock `fossil tag add` of a private tag name on a public
  check-in, and the add makes the name public.
- a stock check-in that makes the bytes of a private file public, by a push, a pull or a stock
  commit, unless the file is empty
- an artifact that stock `fossil publish` makes public, such as a private tag, task or file

The read commands still run, except on a stock check-in whose Q card, the card of a
cherry-pick, names a private check-in, or on one from `fossil commit --delta`. Then a
read such as `gos v timeline` exits with status 1. `gos v tag list` with no VERSION
does not read the check-ins, so it lists the tag names when the repository holds a
check-in from `fossil commit --delta`. It still refuses a check-in whose Q card names
a private check-in. After `fossil publish` of the private check-in that a working copy
is at, a read goes on and prints a note that names that check-in and `gos v verify`.

On each of these artifacts, `gos v verify` exits with status 74. Each command that writes, such as a
commit, an update or a revert, applies the same rule as `verify` and exits with status 1. Each message names
the artifact by its hash and gives the recovery. The message of a check-in also names its user and its date.

`gos v verify` also refuses a version of a wiki page whose P card names a version of another page.
Each command admits the `backlink` rows that a link in a stock check-in or a wiki page makes, and
refuses any other `backlink` row.

The section
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds)
lists each case.

```sh
/path/to/gos v commit --repository /absolute/history.gossil --checkout work --user alice -m 'Publish the guide' --date-override '2026-11-21T12:00:00.000' --dry-run
/path/to/gos v commit --repository /absolute/history.gossil --checkout work --user alice -m 'Publish the guide' --date-override '2026-11-21T12:00:00.000'
```

Run a public commit with `--dry-run` first, because a public check-in cannot be
taken back. For each file whose bytes the check-in would make public, the dry run prints one `PUBLISH PATH` line.
It then prints the comment as a JSON string, and the check-in:

```text
PUBLISH guide.md
Public comment: "Publish the guide"
Dry run, nothing recorded: the commit would record the shared check-in HASH
```

The commit prints `Recorded shared check-in: HASH`. The check-in names the
previous shared check-in, or the shared root, in its P card. It has the cards C,
D, F, P, U and Z, and no T card. It inherits the branch of its parent, such as
`trunk`. The section [make a shared branch](#make-a-shared-branch) gives the T
cards of a new shared branch.

The commit writes the native rows that `fossil commit` writes. Each new artifact
goes into `unclustered` and `unsent`, and none into `private`. The new check-in
replaces its parent in `leaf`. A private file version that the check-in makes public
leaves `private` and the private ledger.

After the commit, the head of the working copy is the new check-in.

Fossil writes the date of the D card with milliseconds. Gossil writes the date as
given. So give the date as `2026-11-21T12:00:00.000` to get the bytes, and the
hash, of the same check-in in Fossil.

`just shared-oracle` checks the shared commit against the pinned Fossil. Gossil
and Fossil record the same three check-ins from one root. The recipe checks that
the manifests are the same bytes. It checks that the native rows equal those of
Fossil and those of `fossil rebuild`. It checks that `fossil open` gives the tree
of `gos v checkout`, and that a stock clone holds the shared check-ins.

Last, the recipe opens a stock clone of 120 shared files. Its pull makes Fossil write a cluster
artifact into the Gossil file. The recipe checks that `verify` still passes. Then
it updates the working copy to `prev` and back to `trunk`, which stores the receive
record of the cluster in the checkout. `verify` passes after the update, and
again after one more commit.

A shared file whose bytes are those of a cluster reuses the cluster artifact as
its version, as `fossil commit` does. The file version then keeps the receive
record of the cluster, and `verify` admits it.

These commits are refused, and change nothing:

| Case | Status | Message starts |
|---|---|---|
| A commit from a version that is not the leaf of its branch | 1 | `would fork` |
| `--scope` without `--branch`, or `--branch NAME --scope private` | 69 | `gossil: commit takes --scope only as --branch NAME --scope shared` |

A public file version is public from the check-in that records it.
Its version goes into `unclustered` and `unsent`, as `fossil commit` writes it.
No public artifact is a delta of a private one. The check-ins of a private branch and
their files stay in `private`, so a stock clone or push carries none of them.

`timeline` lists each check-in once, newest first, those of each private branch
included.

`just shared-oracle` also records check-ins on `trunk` and on a private branch, and
checks them with the pinned Fossil:

- `fossil rebuild` of a copy gives the same native rows.
- `fossil open` gives the tree of `gos v checkout` at each check-in.
- A stock clone in each of the forms `fossil clone FILE` and
  `fossil clone file://FILE` holds each public check-in. It holds no private hash,
  path, branch name or comment, no `private` row and no `g_` table.
- A `fossil push --once` to such a clone after a later commit on `trunk` sends the new
  check-in, and still nothing private.
- `verify`, a commit and an update still pass after the push.

Each refusal of a manifest that a commit can meet says whether the manifest is
shared or private. For example, a public commit gives
a message that starts `shared manifest date must follow all parents`, and a private
one gives one that starts `private manifest date must follow all parents`.

A public commit never publishes a private issue. A public file can have the bytes
of a private artifact that is something other than a file version, such as an
issue, a tag or a private check-in. The commit refuses such a file with status 1,
even when the artifact is a file version as well. Change the file, then commit
again.

A file of a private check-in may hold the bytes of a private issue. A private commit then uses
the issue artifact as the version of the file, as `fossil commit` does. `verify`,
`verify --issue` and `task show` still pass.

These flags of `fossil commit` exit with status 69 and name the flag:

- a positional FILE, because each commit records every tracked path
- `--private`, with a hint to use `--branch NAME`. Fossil's `--private` starts
  a branch named `private`.
- `--integrate`, `--bgcolor` and `--branchcolor`, which need merges and
  colours that this build lacks
- `--allow-fork`, with a hint to give `--branch NAME`
- `--allow-older`, `--allow-empty`, `--allow-conflict`, `--baseline`, `--delta`,
  `--if-changes`, `--user-override`, `--editor`, `--no-prompt`,
  `--no-warnings`, `--no-verify`, `--no-verify-comment`, `--nosign`,
  `--override-lock`, `--ignore-clock-skew`, `--ignore-oversize`, `--proxy`,
  `--trace`, `-v`/`--verbose`, `-w`/`--wiki` and `--wm`/`--wiki-mimetype`

Fossil also takes a flag in the form `--name=value`, such as `--bgcolor=red`. Each
flag of the list above also exits with status 69 in that form, and names the
flag, also when the value is not UTF-8. A positional argument that is not UTF-8
is refused as `FILE`.

`timeline`, `log`, `info`, `cat`, `diff`, `verify`, `update`, `checkout`, `revert`, `undo` and
`redo` work across the check-ins of every branch. The `private` field of a timeline
entry is `false` for each public check-in.

### Commit the working files of a compartment

A check-in of a private compartment is called a C. In a working copy with no Git, each C names one
check-in of the code in the card `T +gossil-code * HASH`. It goes on the private branch
`gossil-compartment/ID/BRANCH`. `ID` is the registry ID of the compartment that
`gos v compartment list` prints, and `BRANCH` is the branch of the check-in of the code. This page calls
the check-ins of a compartment the notes of an agent. Each branch of the code has its own branch of
notes, so the notes follow the branches of the code.

A commit records the tracked working files of the code on
the branch of the head, as the table above says. It records the tracked working files of each
compartment that changed in one new C, in the same transaction:

```text
$ gos v commit -m "plan and code"
Recorded shared check-in: 7be1…
Recorded private check-in of the compartment agent: 3c0a…
```

- A commit writes the check-in of the code first, then one C for each changed compartment, in the
  order of the registry ID. Each C names the new check-in of the code, and has the comment and the user
  of the commit. The first check-in that a commit writes takes the date of the commit, and each later
  one a date one millisecond after the newest check-in.
- A commit of the code alone writes no C. A commit of notes alone writes a C that names the head, and
  keeps the head where it is. The head must be the open leaf of its branch, as for a commit of the code.
  At any other check-in the commit exits 1 with `would fork`, and names `gos v commit --branch NAME`.
- `commit --compartment NAME` refuses `--branch`, `--tag` and `--close`, which name the check-in of the
  code.
- The notes of a check-in X of the code are the newest C that names X. When no C names X, they are
  the notes of the first parent of X. The shared root has no notes until a C names it.
- Each new C follows the notes of the head. The first C of a branch of the compartment has the T cards
  of `fossil commit --private --branch gossil-compartment/ID/BRANCH`. Each later C on that branch has
  no branch card. Each C holds only the working files of its compartment.
- Before a C names X, the commit writes a pin C for each child of X on another branch that no C names
  yet. A pin C names that child, holds the notes of X as they were, and has the comment
  `Keep the notes of NAME at the start of BRANCH`. So each branch keeps the notes that it started with.
- A C is private content, as each check-in of a private branch is. No clone, push or public check-in
  takes its bytes, its paths or its branch name. A commit that also writes a public check-in gives
  that check-in the same comment, so the comment of such a commit is public.
- `--dry-run` prints `Dry run, nothing recorded: the commit would record the private check-in HASH of
  the compartment NAME` for each C, and records nothing.

`gos v timeline` and `gos v log` show each C as a private check-in with its branch, its compartment and
its check-in of the code. `update`, `checkout` and `tag` refuse a C as a version. The refusal of
`update` names `gos v cat -r`, `gos v revert -r` and `gos v capture export -r`. No command takes a name
that starts with `gossil-compartment/` for a branch or a tag, and `branch list` leaves such names out.
`status`, `diff`, `cat`, `timeline` and `log` read the code and each compartment, as the section
[Read the code and the compartments](#read-the-code-and-the-compartments) says.

**Moves.** `gos v open`, `gos v update` and `gos v checkout` move the code to a version, and each
compartment to the notes of that version, in one plan:

- A plain `update` moves the code to the open leaf of its branch, and each compartment to the notes of
  that leaf. `update VERSION` and `checkout VERSION` move to VERSION. `open` moves to the tip of `trunk`,
  or to `VERSION`.
- Each move prints one line `compartment:  NAME at HASH` for each compartment that it moved, after its
  summary. When the version has no notes, the line is `compartment:  NAME at no check-in`, and the move
  removes the working files of that compartment. A pending add of a working file of that compartment
  stops the move before any write, with `there are unsaved changes in the current check-out:` and one
  `ADDED` line for each path, as a pending add of the code does.
- An edited working file of a compartment follows the rule of an edit of the code. The move keeps it
  when the move does not change it, and refuses before any write when the move would change it.
- `update point:PREFIX` moves the code to the check-in of the code of the point, and each
  compartment to the notes of that check-in. When a C of the point differs from those notes, it says
  so and names `gos v cat -r point:PREFIX`. It also names `gos v revert -r HASH --compartment NAME`
  with the hash of that C. That revert writes each working file of the compartment that the working copy
  tracks and the C holds, as it is in that C. When the move leaves the compartment at no check-in, the
  note names no revert, because the working copy then tracks no working file of it. A
  point with no check-in of the code exits 1. When that point names a C, the message names `cat`. It
  also names the revert of each C whose compartment the working copy shows a check-in of.

**Several working copies.** Two working copies at one check-in of the code share its notes. When one
of them commits notes alone there, the notes of that check-in move, and the other working copy is
behind. A take-in writes the working files of the compartment at the notes of the head.

A plain `update` takes in each compartment that is behind. `gos v commit` first takes in each one, in
the same transaction. It records each change of the working copy in a new C that follows the notes,
and prints the take-in after the check-ins:

```text
$ gos v commit -m "plan and code"
Recorded shared check-in: 7be1…
Recorded private check-in of the compartment agent: 9d2f…
Took in the check-in 3c0a… of the compartment agent
  UPDATE .agents/notes.md
  ADD .agents/plan.md
```

- A commit also takes in the notes when only the code changed. A commit with nothing to record exits 1
  and takes nothing in, so run `gos v update` to take in the notes.
- `--dry-run` prints `Dry run: the commit would first take in the check-in HASH of the compartment
  NAME`, with the same lines, and changes nothing.

A take-in writes its rows first, and then writes the working files through the journal of an update.
When the take-in stops while it writes the working files, for example on a full disk, the next write
command finishes it, as it finishes an update. A commit that stops there is still recorded. It exits 0, and prints a
warning that names the stop.

A take-in never overwrites an unsaved edit. Until Gossil can merge two edits of one working file, a
take-in refuses each working file that both working copies changed, and writes nothing:

```text
commit refuses: another working copy recorded the check-in 3c0a… of the compartment agent, which changes these working files, and this working copy changed them too:
  EDITED   .agents/notes.md
Until Gossil can merge two edits of one working file, copy each of them out of the working copy, run gos v revert --path PATH for each one, delete each that revert leaves as an untracked working file, run gos v update, or gos v commit when the working copy has other changes, then make each edit again. Nothing was changed.
```

A take-in also refuses an untracked working file in the way of a working file of the notes, unless the
bytes are equal, as `update` does.

A path that a check-in of the code records stays code. The notes may hold a path that the working copy
tracks as code, or a path above or below such a path in its folders. Then the working copy keeps its C
of that compartment, and the command goes on. `update` prints `compartment:  NAME stays at HASH:` with
the reason, and a commit prints `Kept the compartment NAME at its check-in HASH:` with the reason. When
the working copy shows no C of the compartment, update prints `no check-in` in place of the hash, and a
commit prints `Kept the compartment NAME at no check-in:`. A commit refuses a change of such a
compartment, because its C must follow the notes of the head.

When the code of a version holds the path of a working file of the notes, as a pulled stock check-in
may, Gossil takes that working file as code. In a working copy with no Git, `update` and `checkout`
to such a version write the bytes of the code there, move the compartment to no C, and print a
`NOTE:` that names the path. An unsaved edit of the working file stops the move, and so does a
pending add of any working file of that compartment, by name. While the notes of the head hold the
path, a commit refuses an edit of it and names the path, because the edit would record notes on the
code branch, also with `--compartment main`.

To end the state, run `gos v rm --path PATH` and commit. rm keeps the working file, so delete or move
it before `gos v update` takes the notes in. A move to a version whose code lacks the path also ends
the state, and the next `gos v update` takes the notes in.

`gos v revert` takes a working file of a compartment back to the C that the working copy shows.
`gos v undo` after an update takes each compartment back to the C that it showed before.
`gos v redo` takes it to the C of the update again. A commit clears the saved state, as in Fossil, so
an undo never takes back the take-in of a commit.

`gos v close` does not refuse a working copy for showing the newest C of a compartment.

`gos v verify` proves each C. Each C holds exactly one card that names a check-in of the code, or a Git
commit over a Git worktree. Its branch must be a branch of its compartment. The first C of a branch
must follow the shared root or a C of another branch of the same compartment.

Each tracked row of a compartment must name a path that the patterns of the compartment claim, and must match the C that the
working copy shows. A saved undo state of an update names, in the key `undo_compartments` of `g_vvar`,
the C that each compartment showed before. `verify` proves that each such C is a C of that
compartment, and that the saved rows match it.

**Over a Git worktree.** When the root of the working copy holds `.git`, Git holds the code, and the
rules below apply. Each compartment has one private branch `gossil-compartment/ID`, and every working
copy over Git shares it. Each C there holds the card `T +gossil-git * OID`, where OID is the Git commit
that `HEAD` names at the commit. With an unborn `HEAD`, a commit of notes exits 78 and names
`git commit`.

`open` and a plain `update` take each compartment to the newest C of its branch, its tip,
and `update VERSION` moves the code only. A commit first takes in the tip.

Each write refuses when the root of a working copy gained or lost `.git` after the commit of the C that
it shows. The message names the steps. Move `.git` aside, or put it back, then commit or revert each
unsaved edit. Then undo that move, and run `gos v close` and `gos v open`. `close` refuses the last
working copy of a SQLite file with history, so open another working copy first. A working copy that
shows no C has nothing to compare, and `close` is never refused for this reason.

`tests/compartment_branches_cli.rs` holds the cases. Its ignored tests, which `just tutorial-fossil`
runs, check the compartment branches and a stock check-in of the notes as code with the pinned Fossil.

### Read the code and the compartments

A working copy has two kinds of parts. The code is the part on the branch of the head. Each private
compartment is a part at the C that the working copy shows. The read commands
`status`, `diff`, `cat`, `timeline` and `log` read every part, the code first. Each of them takes
`--compartment NAME` at most once, to read one part:

- `--compartment main` reads the code only.
- `--compartment NAME` reads the private compartment `NAME` only. The name must match the name that
  `gos v compartment list` prints, letter case included.
- A name that no compartment has makes the command exit 1 with `no compartment is named "NAME"`.
  The command also exits 1 for `issues`, because that compartment holds the tasks of `gos i` and no
  working file. It exits 1 for a compartment of a Git source, for an empty name and for a name of
  more than 255 bytes.

Each of these commands also takes the option in the form `--compartment=NAME`.

`status` lists the working files of the code first, then the leaf notes of the branch of the code.
Then it prints one group for each compartment that has a tracked working file, a purged working file
or a note, in the order of the registry ID. Each group starts with a heading:

```text
$ gos v status
Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):
R	"a.txt"
Compartment agent at check-in 3c0a…:
E	".agents/notes.md"
NOTE: the compartment agent is behind the tip of its branch, 9d2f…. Run gos v update, or commit, to take it in.
```

A compartment that the working copy shows at no C has the heading
`Compartment NAME, with no check-in yet:`. When another working copy recorded a later C, the group
ends with the note above. In a working copy with no Git, the tip in that note is the notes of the
head. The working copy may keep the compartment behind, as the section
[Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) says. Then
the note is `NOTE: the compartment NAME stays behind the tip of its branch, HASH:` with the reason.

A working file of the C that `gos v purge` removed has no row. The group names it in the line
`PATH: purged on DATE`, as
[Remove a path from the private commits](#remove-a-path-from-the-private-commits) says. The working
copy can track the same path in a part that status covers, as code or as a pending add. Then status
prints the row of that working file and no `PATH: purged on DATE` line. Status leaves out a group with no working file, no purged working file and no note, if
`--compartment` does not name it.

`diff` shows the code first, then each compartment with a change, after a line that names the two
check-ins of the compartment:

```text
COMPARTMENT agent: from check-in 3c0a… to the working files
```

The line says `no check-in` when the compartment had no C at that version. It says
`the working files` when diff compares with the working files. The code gets such a line,
`COMPARTMENT main: from …`, only when a version names a C. A `--path` names working files of any part.

`cat` finds each path in the code first, then in each compartment.

**Versions.** `cat -r`, and `diff -r`, `--from` and `--to`, take the names of
[update](#update-or-check-out-a-version). A full hash or a unique prefix may also name a C. A
prefix that matches a C and another check-in exits 1 and asks for more of the hash. A version names
a check-in of one part. The command reads each other part at the check-in that it had at that version:

- At the version that the working copy is at, such as `current`, each compartment is at the C that
  the working copy shows, as with no version.
- At another version of the code, each compartment is at the notes of that version. The section
  [Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) defines them.
  It is at no check-in when the version has no notes.
- At a C, the code is at the check-in of the code that the C names. Each other compartment is at the
  notes of that check-in.

Over a Git worktree, a version of the code takes each compartment at the C that the same
`gos v commit` wrote. When that commit wrote no C of the compartment, it takes the newest C of its
branch up to the date of the version. A C takes the code at the newest check-in up to its date, on the
chain of commits of the head.

So `gos v diff -r HASH`, with the hash of a commit, compares every part with its state after that
commit.

`timeline` and `log` list the check-ins of every part, newest first, with the shared root last. Each
JSON object has the key `compartment` after `tags`. It holds `main` for a check-in of the code, and the
name of the compartment for a C. In the text form, the parentheses of a C end with ` compartment: NAME`.
A C also ends with ` code: HASH`, and its JSON object has the key `code`, as the section
[Read recorded ancestry](#read-recorded-ancestry) says. `--compartment main` lists the check-ins of the
code.

In a working copy with no Git, `--compartment NAME` lists the chain of commits of `NAME` that ends at
the notes of the head, newest first. So the list holds the notes of the compartment along the code of
the working copy. `-r VERSION` starts the list at the notes of VERSION. Over a Git worktree,
`--compartment NAME` lists each C of the one branch of `NAME`. The list has no shared root. `--limit`
and `--offset` count the entries of the part.

Each of these commands stays a [read command](#read-commands-beside-a-writer). It reads one snapshot,
takes no write lock and writes no row and no artifact. `tests/compartment_read_cli.rs` holds the
cases.

### Write one part

The write commands `commit`, `revert`, `undo`, `redo`, `update` and `checkout` act on every part of
the working copy, as the sections above say. Each of them takes `--compartment NAME` at most once, and
then acts on one part. In a working copy with no Git, `update` and `checkout` refuse it, as the part
"Update and checkout" below says. `NAME` takes the same names as in the read commands, and `main` names the code.
The name `issues`, the name of a compartment of a Git source and an unknown name make the command
exit 1 before any write. Each of these commands also takes the form `--compartment=NAME`.

**Commit.** `commit --compartment NAME` records the working files of `NAME` only, in a new C. It takes
in no other compartment. `commit --compartment main` records the code only. Each other part keeps its
edits, pending adds and removals:

```text
$ gos v commit -m "notes" --compartment agent
Recorded private check-in of the compartment agent: 9d2f…
```

A commit with no change of its part exits 1. A commit of one compartment refuses `--branch`, `--tag`
and `--close`, because they name the check-in of the code.

**Revert.** `revert --compartment NAME` drops the edits of that part only. It refuses a `--path` of
another part, and the message names the part of that path:

```text
"a.txt" is a working file of main, and --compartment agent covers only the working files of agent; nothing was changed
```

Without `-r`, a working file of a compartment goes back to the C that the working copy shows.

In a working copy with no Git, `revert -r VERSION` writes the tree of VERSION into the working files of
the code. It writes the notes of VERSION into the working files of each compartment. It keeps the head
and the C that the working copy shows, so the next commit records the change on the current branch.

With `--compartment NAME` it writes the notes of `NAME` alone, and `--path` limits it to some paths. A
VERSION that names a C reads that C. `revert -r` writes no path that the working copy tracks in another
part. `undo` takes it back.

With no `--path`, `revert -r VERSION` takes every tracked working file of the parts that it covers. It
prints `KEPT` for a working file that the version of its part lacks, and leaves that working file as it
is. It does the same for a recorded working file whose bytes `gos v purge` removed from that version,
and its line reads `KEPT     PATH: purged on DATE`.

Over a Git worktree, `revert -r VERSION --compartment NAME` exits 1. `-r` with `--compartment main`
keeps its meaning.

Revert takes no point. `revert -r point:PREFIX` exits 1 before any write, with or without `--path` or
`--compartment`, in a working copy with Git or without:

```text
"point:06cbbd6dd4" names a point, which only update, checkout, cat, diff and fork take as a version
```

In a working copy with no Git, give the hash of a check-in C of the point, which `gos v change show`
lists. `gos v revert -r HASH --compartment NAME` then writes each working file of that compartment that
the working copy tracks and the C holds, as it is in that C. It keeps each other tracked working file.
It does not write a working file that the C holds and the working copy does not track. Over a Git
worktree, `gos v update --compartment NAME point:PREFIX` moves the compartment to its C.

**Undo and redo.** Gossil keeps one saved state, as Fossil does, and takes it back whole.
`undo --compartment NAME` and `redo --compartment NAME` take it back only when it differs from the
working copy in `NAME` alone. A pending add that a later `gos v add` made in another part does not
count, and the command keeps it. With any other saved state, the command exits 1 and changes nothing,
also with `-n`:

```text
undo --compartment main refuses: the saved state of gos v revert --compartment agent differs from the working copy in agent, which --compartment main leaves out, and undo takes a saved state back whole. Run gos v undo without --compartment to take all of it back; nothing was changed
```

**Update and checkout.** In a working copy with no Git, `update --compartment NAME` and
`checkout --compartment NAME` exit 69 before any write, for every NAME, `main` included. A move of one
part would leave the other parts off the notes of their version. The message names
`gos v cat -r VERSION --compartment NAME --path PATH` and `gos v diff -r VERSION --compartment NAME`,
which look at other notes. It also names `gos v revert -r VERSION --compartment NAME`, which brings them
onto the current branch.

Over a Git worktree, `update --compartment main` moves the code only, as `update VERSION` does, and
leaves each compartment at its C. `update --compartment NAME` moves `NAME` only, and leaves the code and
its edits as they are:

- With no version, `tip` or `--latest`, `NAME` goes to the tip of its branch.
- A full hash or a unique prefix of a C of its branch moves `NAME` to that C. `current` leaves `NAME`
  where it is.
- The command exits 1 for a version of the code, for a branch name and for a prefix that matches no
  C of the branch.
- When the move would change a working file that has an edit, the command stops, and its message
  starts with `update --compartment NAME refuses:`.

The summary of update ends with the line of output `compartment:  NAME at HASH`, and
`checkout --compartment NAME` prints only that line. `update --compartment NAME` saves a state that one
`undo` takes back. `checkout --compartment NAME` clears the saved state, as `checkout` does. `open`
takes no `--compartment`.

A commit of a private compartment writes no public artifact. `tests/compartment_write_cli.rs` holds
the cases. Its ignored test, which `just tutorial-fossil` runs, checks a rebuild, an open, both clone
forms and a push with the pinned Fossil.

### Grammar, limits and failures

Commit accepts separate option values only, except `--compartment=NAME`. It rejects positional
arguments, unknown or duplicate options, each other `--name=value`, `--root` and
`--json`. Commit refuses a positional FILE with status 69. Commit also refuses
with status 69 each flag of `fossil commit` in the list above that is written as
`--name=value`. A lone `--help` or `-h` prints the usage of the command. Both
executable names and both group names use the same grammar.

Commit accepts no `--path`, and `--hash` at most once. Only `--tag` may repeat.

Checkout IDs are nonempty UTF-8, bounded to 1024 bytes. Recording uses the
tracking limits above.

Commit reads, hashes and stores one file at a time, so its memory follows the
largest file and not the sum of the files. Commit frees the bytes of a file
before SQLite copies its compressed envelope. So at its peak, commit holds the
envelope, the copy that SQLite binds and the record that SQLite writes, about 3
times the largest file.

Commit then stores the old version of each changed file, and the parent
manifest, as a delta against the new one, as
[deltas at a commit](native-storage.md#deltas-at-a-commit) says. For each file
it holds both versions, the tables of the encoder and the delta. Together they
take at most about 4 times the larger version, and commit handles one file at a
time.

Commit can read stored content that is a delta. It keeps the content cache of
[delta storage](native-storage.md#delta-storage), which holds at most
256,000,000 bytes. The table of [Size and count limits](#size-and-count-limits)
gives each ceiling and its refusal. A refusal changes no byte of the repository.

If a file has the same hash as its path in the parent check-in, commit reuses
the stored row. It does not read the stored content of that file from the
repository. A later commit reads only the files that the rule of size and time
selects, and stores only the files that changed. On revenant, a Linux machine,
a second commit of 20,000 files of 1 KB with one changed file took 1.30 s with
its deltas. Fossil 2.29 took 0.77 s. Before 0.21.0, commit read every file,
and the same commit took about 19 s.

Versions up to 0.18.0 charged the whole command to one ledger. Under the CLI
ceilings, add and commit refused about 70 small files, or 6 files of 1 MB, with
`total decoded content limit`. Versions up to 0.18.1 refused a file over 1 MiB.
Those versions also refused an incompressible file of exactly 1 MiB, with
`recording compression`.

### Size and count limits

Each ceiling bounds one file, one artifact or one row. No ceiling bounds a whole
command or a timeline page. The facts of Fossil come
from its source at `7e8ecf0ce4` and runs of Fossil 2.29. The facts of Git come
from the documentation of Git 2.54.0. On Linux and macOS, `just capacity` runs
the same steps in `gos`, in the pinned Fossil and in Git, and records the time,
memory and disk size of each case. See [the capacity suite](capacity.md).

| Limit | Gossil | Fossil 2.29 | Git |
|---|---|---|---|
| Largest file in `add` and `commit` | 2,147,418,109 bytes; one more is refused with `the file "PATH" has N bytes, more than the 2147418109 bytes that one file may have` | No ceiling of its own; `fossil commit` of 2,147,000,000 bytes stops with `out of memory`, and `fossil test-integrity` reads a file of at most 2,147,418,109 bytes | No ceiling |
| Largest stored envelope of one file | 999,998,976 bytes, so an incompressible file fits up to about 999,700,000 bytes; more is refused with `the content HASH of N bytes does not compress into the 999998976 bytes that one stored artifact may have` | One SQLite value of 1,000,000,000 bytes | No ceiling; a file over 512 MiB is streamed |
| Warning for a large file | A line on stderr above 20,000,000 bytes, and no question; a commit warns only for a file whose content changed | A question above 20,000,000 bytes | None |
| Size of one manifest, task or other artifact | 2,147,418,109 bytes; a manifest that cannot fit is refused before commit reads a file, with `the check-in manifest of N files needs at least M bytes, more than the 2147418109 bytes of one manifest`, and one that only the reads make too large is refused after them, with `needs M bytes` | The ceiling of one stored value | No ceiling |
| Cards and entries of one artifact | 1,073,709,054, half the artifact ceiling, so they never bind first | No ceiling | Not applicable |
| Tracked files and paths in one `add` or `rm` | 1,073,709,054; a command that names more paths is refused with `add names more than the M paths that one command may name`, with `rm` in place of `add` for that command, and an add that makes the checkout track more is refused with `the checkout would track N files, more than the M files that one checkout may track` | No ceiling | No ceiling |
| Size of one task | The artifact ceiling | No ceiling of its own; `fossil ticket add` with a comment of 1 MB stopped with a segmentation fault | No issue tracker |
| `task list` | No ceiling on the count of tasks or on the whole list; each row has the artifact ceiling | No total | Not applicable |
| Memory of one `timeline` page | No ceiling; the page holds one manifest at a time and the entries that it prints, so `--offset` adds the content cache of at most 256,000,000 bytes and about 100 bytes for each check-in that it skips | No memory ceiling | No memory ceiling |
| Size of one check-in comment | 999,994,880 bytes, from `--comment` or `--message-file`, so that the comment and the actor fit one `event` row; a larger comment is refused before commit opens the repository | No ceiling of its own, but the `event` row has the same SQLite ceiling; `-M FILE` reads a file | No ceiling; `-F FILE` reads a file |
| Wait for a held write lock | A write waits 15,000 ms, then one retry, about 30 s in all; a read command does not wait | Sets 15,000 ms; `fossil timeline` answers at once, but `fossil commit` behind a held lock fails at once | `git commit` fails at once on `index.lock`; a read takes no lock |

A commit holds the whole file in memory, as Fossil does. Git streams a file of
more than 512 MiB, its `core.bigFileThreshold`.

The [library contract](native-storage.md#private-recording-library) defines those
ceilings, immutable history checks, protected files and rollback guarantees.

A capture, validation or transaction failure leaves no partial recording.
An output failure returns status 1 and can occur after a durable commit. A failed exit does not prove rollback. Reopen the
same explicit binding and retry with unchanged files, valid metadata and a date
later than every check-in of the repository. After a durable commit, that retry prints
`No changes` and exits with status 1.

## Short names

The `gos` executable runs the same implementation as `gossil`. Both accept `v`
as a short name for `vcs`. For example, this runs the same round-trip check:

```sh
cargo run --locked --bin gos -- v test-delta FILE1 FILE2
```

Use either executable with either group name for initialization, native open, close,
add/rm/forget/status, commit, update, checkout/co, revert, undo, redo,
cat, diff, info, timeline/log, verify, backup, lock, unlock, capture, land, the three delta diagnostics and the glob diagnostic.
Usage messages use fixed spellings regardless of the invocation alias.
Add, rm, status, revert, undo, redo, cat and diff use `gos v`, and the other command usage
messages use `gossil vcs`.
The usage lines of the help all use `gossil vcs`.

## Exit status and errors

Success and help return status 0. Usage, input, delta and output failures return status 1
with one diagnostic line on stderr. A recognised issue command that this build does not run returns status 69,
as the [issue section](#issue-commands) says. An option of `fossil update` or
`fossil checkout` that this build lacks also returns status 69. So does a
symlink in a version that `update` would write, as the
[update section](#update-or-check-out-a-version) says.

`issue init` returns the
[statuses of CLI-05](#create-the-gest-project-of-a-checkout), such as 78 and 74, and so do
[`issue task create`](#create-a-task), [`issue task list`](#list-the-tasks-of-the-project)
and [`issue task show`](#show-one-task). An unknown group or command returns status 2,
as the [help section](#get-help) says. A help request with an argument after
the command name also returns status 2, with two lines on stderr.

`gos v add` returns status 3 when the walk of `.` on a shared branch held back a new
top-level path, as the section [Rules of add for compartments](#rules-of-add-for-compartments)
says.

The older Gossil catalogs are 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15 and 16. When the
catalog marker of a repository names one of them, the command returns status 78 before any
effect. The three lines on stderr name the repository, the catalog found and catalog
17, and say to create a new repository with `gos v init`. A repository at catalog 7 of any release, including one of
Gossil 0.42.0 or earlier that lacks the column `scope` of `g_undo_vfile`, gives
the same message.

This table gives the catalog that each older release wrote:

| Gossil | Catalog |
| --- | --- |
| 0.56.0 to 0.56.3 | 10 |
| 0.57.0 | 11 |
| 0.58.0 | 12 |
| 0.59.0 to 0.61.1 | 13 |
| 0.62.0 | 14 |
| 0.63.0 | 15 |
| 0.64.0 to 0.67.0 | 16 |

A repository at one of these catalogs gives the same message,
with or without the lock of `gos v lock`. The check uses the fingerprint of its schema.

The CAT-07 message of the specification also names `gos i init`.
In this build `gos i init` makes no repository, so the message leaves it out.
The catalog marker is the `storage_version` value of the `g_storage` table, and
not the `.gossil` checkout marker.

Open, `verify` and every command that reads a repository check the catalog marker
before they set any SQLite pragma that writes to the file. So a plain SQLite file, a
stock Fossil repository or a file at an older catalog keeps every byte, and its header too.

Each command that writes waits up to 15 seconds for the write lock that another process
holds. When the wait ends with `database is locked`, the transaction that waited is
rolled back. Every command that opens an existing repository then opens it again and tries
once more, except `vcs open` and `vcs fork`. A second refusal returns the usual failure
status of the command. `vcs init` makes a new SQLite file, which no other process holds.

A first registration of `vcs open` makes the `.gossil` directory before it waits, so a
second attempt would find an incomplete marker. `vcs fork` makes that directory too. A
fork that gives up on the lock in its transaction removes the directory and writes nothing. If the
update of the fork gives up on the lock, see [When a fork stops](#when-a-fork-stops).

On Linux, the refusal names the process that holds the lock, with its command and
the time it started:

```text
SQLite failure: `database is locked`; process 4242 (gos v commit, started 2026-12-08 14:41:52 UTC) holds the write lock
```

When the wait ends, the command asks the kernel which process holds the lock. On a
local disk, the kernel drops the lock of a process that ends, also one that crashes.
So the message never names a process that is gone. SQLite does not support its
write-ahead log on a network file system, and there the ID can belong to another
computer.

A stock Fossil command takes the same lock, so the message can name `fossil` too.
On a system other than Linux, the message gives the process ID alone. When no other process holds the lock at that moment, the message is the
plain refusal.

A commit reads, hashes and compresses its files before it takes the write lock. So a
long commit holds the lock for a short time at its end. See the section "Work
before the write lock" of [the storage guide](native-storage.md).

`vcs add` and `vcs rm` change the tracked files in one transaction. Then each
reads the list that it prints in five more transactions. When one of those five
waits the full 15 seconds, the change is already stored. The second attempt then
skips the change and only reads the list. For example, the first attempt of `rm`
drops the row of a path that was added and never committed. The second attempt
then does not refuse that path as not tracked.

`vcs update` and `vcs checkout` store their plan in one transaction, then write
the files in a second one. When the second transaction waits the full 15 seconds,
the plan is already stored. The second attempt then names the full hash of the
planned version, and not the name that you gave. So `update prev` or
`update next` never moves twice. It first finishes the journal and prints
`gossil: finished an update that was interrupted`. `update` then prints
`Already up-to-date.` at the planned version, and `checkout` prints nothing.

### Read commands beside a writer

`info`, `status`, `timeline`, `log`, `cat`, `diff`, `verify`, `links`, `purge list`, a purge without
`--yes`, `task list` and `task show` write nothing. Each of them opens the repository in one read
transaction, which SQLite calls deferred, and keeps it until the command ends. So the command reads one snapshot of the
repository. A commit of another process after the open stays unseen, so a proof
or a page never mixes two states. Every repository of Gossil uses WAL, the
write-ahead log of SQLite. In WAL mode a read waits for no writer, no writer
waits for a read, and many reads run at the same time.

A read command writes no row. It sets no journal mode. SQLite refuses each write
of the command, because the command sets `PRAGMA query_only`. A read can still
change the file in one way. When its connection is the last one to close,
SQLite moves the log into the repository file, as it does for any connection.

When another tool has set the rollback journal on the repository, a read command
reads it in that mode, and the locks of that mode apply. The read holds a shared
lock until it ends, and a write of another process waits for that lock. A write
of Gossil waits 15 seconds, then tries once more, and refuses with
`database is locked` after about 30 seconds in all. A read that starts while
another process writes its changes into the file waits the same way, and refuses
after about 30 seconds too. The next command of Gossil that writes sets WAL again.

In WAL mode, a read meets `database is locked` in two cases only, each after a
wait of 15 seconds. In one, SQLite recovers the log of a process that crashed. In
the other, the last connection of another process closes the log. A read can
also meet the error `locking protocol` of SQLite while another process changes
the log. In each case the command reads once more from the start, as a write
does. It never prints a part of a result.

A command finds these refusals by the result code of SQLite, 5 for
`database is locked` and 15 for `locking protocol`, and not by their text. So
the command does not run again after another refusal whose message holds that
text, for example in a path.

A second refusal returns the usual failure status of the command. That status is
1 for `info`, `status`, `timeline`, `cat` and `diff`, and 74 for `verify`, `task list` and
`task show`.

A read keeps its snapshot until it ends. So while a long `verify` runs beside
commits, the log grows past its snapshot. When the last connection closes, SQLite
moves the log into the repository file and deletes the log.

Fossil also reads in a deferred transaction and writes after `BEGIN IMMEDIATE`.
But `fossil timeline` runs each query in its own transaction, so it can mix two
states. `gos v init` stores the setting `hash-policy`, as `fossil init` does,
so a Fossil read of the repository writes nothing and does not wait for a held
write lock. In a repository made by 0.28.8 or earlier, the first Fossil command
writes that setting, so it waits for a held write lock.
Git reads its objects and references with no lock.

### A read-only repository file

The read commands also read a repository file that the user cannot write, such as
a file with mode 444, or a file on a read-only mount. `gos v backup` reads its repository as a read
command does, so it backs up such a file. A command that writes refuses such a file with status 1, and
the message starts `the repository file X is read-only, and this command writes to it`.
`gos v backup --restore` writes, so it refuses such a file in the same words, and changes no byte of it.

A read of such a file makes no file beside it. In WAL mode SQLite keeps a log,
`-wal`, and an index of the log, `-shm`, beside the repository. A read-only open of SQLite
makes them when they are missing, and cannot remove them again. They would then
block the next writer. So a read opens the file in one of two ways:

- When the log is empty or missing, and the mode of the file has no write bit,
  the read opens the file as immutable. It then takes no lock, and reads neither the log nor its index. A
  read-only mount alone is not enough, because another mount may write the file.
- When the first case does not hold, and the log and its index both exist, the read opens
  the file read-only. It takes the locks of SQLite, so it reads one state beside a writer.

In each other case the command refuses, and the message says why. For example, a file
that another user may write needs a read by that user. A file on a read-only
mount whose mode has a write bit needs a read of a copy, or `chmod a-w` where the
file is writable. A log that holds changes
needs one command by a user who may write the file, such as `gos v verify`,
which moves the log into the file.

When `--repository` names a symbolic link, the read follows the link to the
file that it names. It looks for the log and its index beside that file, as
SQLite does. A refusal then names that file.

When another program, such as `sqlite3`, reads a file with no write bit, it leaves the log and its
index beside the file, with the mode of the file. After `chmod u+w` of the repository file alone, SQLite
still cannot write the repository. So a command that writes first checks each `-wal`, `-shm` and
`-journal` file that exists. It refuses each one that the user may only read, with status 1, and
changes nothing. The message names each such file and the fix:

```text
the repository file /home/me/demo/hello.gossil may be written, but its side files /home/me/demo/hello.gossil-wal and /home/me/demo/hello.gossil-shm are read-only, so SQLite cannot write the repository. A read of the file by another program, such as sqlite3, while the file was read-only leaves such files. Make them writable, as with chmod u+w /home/me/demo/hello.gossil-wal /home/me/demo/hello.gossil-shm, as the user who owns them, then run the command again
```

A stock `fossil rebuild` drops every table that Fossil does not know, so it
drops each `g_` table. A repository that holds Fossil tables but no Gossil
tables returns status 78 before any effect, with this message:

```text
this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP
```

Missing input reports `no such file: PATH`.
An output-open failure reports `unable to open file "PATH" for writing`.
Invalid delta application reports `Delta application failed.`.
A failed round trip reports `delta test failed`.

Create and apply read their inputs before opening the output. This permits an
output path to name an input file. Input or validation failures preserve an
existing output, but an output write failure can leave it truncated.
Parent folders must already exist.

The [encoder guide](delta-encoder.md) and [decoder guide](delta-decoder.md)
describe format bounds and the library errors behind these diagnostics.
The [getting started example](getting-started.md) uses distinct output files.

## Development runner

`gossil-conformance` is a separate development executable. It runs one explicit
inherited-test configuration through `just conformance CONFIG`.
It does not implement a Gossil engine. Its configuration, prerequisites and
acceptance rules are in the [runner guide](conformance.md).

## Inspect current recorded checkout identity

Run `info` from the registered root or a descendant with a complete checkout locator:

```sh
/path/to/gossil vcs info --repository /absolute/history.gossil --checkout work
/path/to/gos v info --repository /absolute/history.gossil --checkout work
```

Both executable names accept both `vcs` and `v`. Repository and checkout selections
are optional, at most once each, and each one left out comes from the locator. The command accepts no revision argument, hash prefix,
tag, `--root` or `--json`. Standalone `--help` or `-h` succeeds without reading a checkout.

Success prints exactly four lines in this order:

```text
repository: "/absolute/history.gossil"
local-root: "/absolute/work"
checkout: FULL_CURRENT_NATIVE_ID
fossil-lock: locked_OR_unlocked
```

Each line has one ASCII space after the colon and ends with LF, including the
last line. Both paths are standard JSON strings with escaping for special
characters. `repository` preserves the UTF-8 spelling of `--repository`, including relative
paths and symlink aliases, after successful admission. Without `--repository`, it is
the path that the locator names. Non-UTF-8 repository input
is rejected without lossy conversion. `local-root` is the authenticated canonical
registered root.

`checkout` is the complete native ID of the head of the working copy, public or
private. A commit moves it to the new check-in. Uncommitted edits do not change
this recorded identity.

`fossil-lock` is `locked` after [`lock`](#lock-a-repository-against-stock-fossil), and
`unlocked` for a new repository and after `unlock`.

After [`update`](#update-or-check-out-a-version), the head need not be the leaf of
its branch.

Info authenticates the existing checkout before producing stdout. Wrong selections,
missing or incomplete nearest locators, configuration conflicts and corrupted
native state fail through the existing admission checks. Errors retain their
underlying causes. Success and failure preserve repository logical state, locator
bytes and working files. Database file bytes can change during provider admission.
An output failure returns status 1 and can leave partial stdout.

This command adapts Fossil's current-tree checkout identity assertion from
`test/set-manifest.test:68-73` and the current-checkout branch of `src/info.c`.
Fossil prints a 40-character checkout prefix, and its `same_uuid` helper accepts matching prefixes.
The inherited test is copyright 2016 D. Richard Hipp under the Simplified BSD License.
Gossil controls compare complete output IDs against an independently authenticated checkout view.

This bounded subset does not implement Fossil's full info interface, general timeline filters,
parent traversal or historical revision selection. Unrelated inherited suites
are outside this qualification.

## Register a Git repository

```sh
gos v source add --backend git --path PATH [--label TEXT] [--repository REPO]
gos v source locate REG_ID --path PATH [--default] [--replace LOCATION_ID] [--repository REPO]
gos v source forget REG_ID --path PATH [--repository REPO]
gos v source list [--repository REPO]
gos v source publish REG_ID [-n|--dry-run] [--repository REPO]
```

When the code of a project lives in Git, Gossil can hold the traces of the agents and the tasks.
The source registry of the repository names each Git repository of the project. Each entry has a
registry ID, which is 32 letters from `k` to `z`, as a Gest ID is. A new entry is private, so no
public artifact and no stock clone holds it. [`source publish`](#publish-an-entry) makes an entry
public.

`source add` opens the Git worktree at `PATH` and reads it only. It writes nothing under the Git
directory. It reads the object format, `sha1` or `sha256`, and the anchor commits, which are the
root commits that `HEAD` reaches. In one transaction it then writes the entry and its first
location. The location holds the root of the worktree, its common Git directory, and the device and
inode of the root.

The label of the entry is `--label`, or else the name of the root folder. So a root folder whose name
is not UTF-8 needs `--label`.

The entry is a private Gest artifact of the project of the checkout, so `source add` runs in a
checkout that `gos i init` bound. `--repository` names the repository. Without it, the command
reads the repository from the locator of the current checkout.

`source add` prints the registry ID, then the lines to add to `.git/info/exclude`. The first line is
`.gossil/`, the folder that holds the locator of the checkout. Each other line is a pattern that claims
a path, as the section [Rules of add for compartments](#rules-of-add-for-compartments) says. Gossil
does not write these lines into `.git/info/exclude`, because it never writes into Git.

Git reads each pattern by its own rules. On Linux it matches letter case exactly, and its `*` does not
match a `/`. So Git can still see a working file that Gossil claims, such as `.CLAUDE/a.json`, and
`git status` shows it. Do not add the lines to `.gitignore`. Git commits `.gitignore`, so the patterns
of a private compartment would reach each clone of the Git repository. Here is the output of one run.

```text
$ gos v source add --backend git --path .
pmmuppwmrxkptkovqlpuzpmnonkntxuo
Add these lines to .git/info/exclude. The first keeps the files of Gossil out of Git, and the others are the patterns of the compartments. Git reads a pattern by its own rules, which differ from those of Gossil in letter case and in a * that spans a /, so check with git status that Git does not see a working file of a compartment. Do not add them to .gitignore, which Git commits:
.gossil/
.agents/*
.claude/*
.jlog/*
.agent/*
```

`source list` first checks each entry. It proves the ticket of the entry, as `gos v verify --issue`
does. It checks the `g_compartment` row of the entry against the ticket and the declaration of the
compartment. It checks the rows of `g_source_location` and `g_git_checkout` as `gos v verify`
does. It refuses a row that differs, with status 74. It does not check the attachment or the
`g_change_record` row of an entry, which only `gos v verify` checks.

`source list` then prints one line for each Git entry. A compartment of `gos v compartment new` is
also an entry of the registry, and [`gos v compartment list`](#make-a-compartment) lists it. The fields
are the registry ID, the label, the backend, the object format, and `private` or `shared`, with a tab
between each two. An entry is `shared` after `source publish`.

Below the line of the entry, `source list` prints one line for each location of the entry, in the order
of the bytes of the roots. Each line starts with two spaces. Its fields are the location ID, the root, `default` for the default location or
`-`, and the key of the current change of the location or `-`:

```text
$ gos v source list
pmmuppwmrxkptkovqlpuzpmnonkntxuo	hello	git	sha1	private
  wqlrmzmtpxnkxvwsnrnqyuoklyqpztlo	/home/me/demo/hello	default	-
```

`source add` refuses these, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as a missing `--path`. A root folder whose name is not UTF-8, with no `--label`. A label or a root that holds a control character, such as a tab or a newline, which would break the lines of `source list`. The label `main` or `issues`, in any letter case, which are the fixed names of the compartments of the repository and of its tasks, whether `--label` gives it or the root folder has that name. |
| 69 | A backend other than `git`. A Git repository that the reader does not support: a shallow clone, a bare repository, the reftable format, an extension or a format of an unknown kind, a worktree of another repository, or an object that a partial clone lacks. |
| 74 | A path that does not exist or is not a folder, or another failure to read or write. |
| 78 | A folder that is not a Git worktree, or a repository with no commit. A checkout with no project, with a message to run `gos i init`. A root that an entry already holds, or an anchor commit that an entry already holds, because the path is then a clone or a worktree of the same Git repository. The message names the entry and the `gos v source locate` that adds the path as a location of it. A label that an entry already has, because a label names one compartment. |

The reader follows the limits of the [Git reader](git-reader.md). It walks at most 1,000,000 commits
to find the anchor commits. A longer history, a file over a limit and a Git file that does not parse
also give status 78.

### Add or forget a location of an entry

A location is a folder on this machine that holds a worktree of the Git repository of an entry. One
entry can have several locations, for example the main worktree and a linked worktree from
`git worktree add`. All locations of one entry must share one common Git directory, so they are
worktrees of one clone. Each location has its own location ID, 32 letters from `k` to `z`, and its own
current change.

`source locate REG_ID --path PATH` adds the worktree at `PATH` as a location of the entry `REG_ID`.
It opens the worktree as `source add` does, and reads Git only. It writes the location only when the
worktree holds an anchor commit of the entry. So it refuses a worktree of another Git repository before
any write. `PATH` must be the root of the worktree, the folder that holds `.git`.

- **--default** also makes the location the default location of the entry, the row of
  `g_git_checkout`. Without it, `locate` keeps the default as it is. The root of a default location
  must be UTF-8.
- **--replace LOCATION_ID** writes the new root, common Git directory, device and inode into that
  location, after a move of the folder. The location keeps its ID and its current change. When the
  default named the old root, it names the new root.
- A second `locate` of the same root with the same facts writes nothing, and says so.

```text
$ gos v source locate pmmuppwmrxkptkovqlpuzpmnonkntxuo --path ../hello-two
added the location znslxmtuqrvkopwyuntkzqrmlxsvnowq at /home/me/demo/hello-two to the registry entry pmmuppwmrxkptkovqlpuzpmnonkntxuo (hello)
```

When the post-commit hook of Gossil is in the common Git directory and no working copy of the
repository holds the new root, `locate` prints a note. The hook then runs in the new worktree, and its
`gos v change bind --head` fails there until `gos v open` makes a working copy at that root.

`source forget REG_ID --path PATH` removes the location of the entry whose root is `PATH`. It matches
`PATH` by its absolute form with each `.` and `..` folded, and by its canonical form, so a folder that
is gone still matches. When the two forms name two locations, as a symbolic link can, `forget` refuses
and lists them. It reads no Git object or ref.

`forget` removes the current change of the location. It also removes the default when the default names
that root. It keeps the entry, every change and every record. A forget of the last location is allowed,
and the entry then has no location on this machine until a `locate`. Forget never makes another location the default.

`forget` prints what it removed. When the post-commit hook of Gossil is in the common Git directory,
`forget` says that the hook stays, because Gossil removes nothing from Git. A `git commit` in the
forgotten worktree still runs the hook, and its bind then fails with a message and leaves the commit
unbound.

`locate` and `forget` refuse these, and write nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as a missing `--path`, or a `REG_ID` that is not 32 letters from `k` to `z`. |
| 69 | A Git repository that the reader does not support, as for `source add`. A shallow clone is named as such. |
| 74 | A path that does not exist or is not a folder, or another failure to read or write. |
| 78 | A `REG_ID` that names no Git entry. A worktree with no anchor commit of the entry; the message names the entry of the worktree when there is one. A root that a location of another entry holds. A `--replace` of a location ID that the entry lacks, or onto a root that another location holds. The same root with other facts and no `--replace`. A common Git directory other than the one that the other locations hold, which means another clone. A root that is not UTF-8 with `--default`. For `forget`, a `PATH` that is no location of the entry; the message lists the locations. |

### Locations in clones and backups

A location holds paths of this machine, so it is private and local. No artifact holds it, so no clone,
push or pull carries it, and `just record-oracle` checks that neither clone form holds a root. A
backup holds the rows of the locations, and a restore brings back the rows of the backup. After a
restore, `gos v source list` shows the locations of the backup. Each command that uses a location refuses
it when its folder has moved since then. The message names the `gos v source locate --replace`
that fixes it.

`gos v verify` and each write admit a location only when it names a Git entry that holds the same common
Git directory in each of its locations. They admit a default only when a location holds its root. They
refuse a location of no entry, two locations of one root and a current change with no location, with
status 74.

Stock Fossil sees the entry as private artifacts. They are a ticket, the payload of the declaration
and an attachment that carries it. A clone and a push carry none of them. `fossil rebuild`
writes the same native rows again, and drops the Gossil tables, as for every repository.
`gos v verify` replays each entry and compares every row. `just record-oracle` checks these facts
with the pinned Fossil.

### Publish an entry

`source publish REG_ID` makes the entry of a Git repository public, under the same registry ID and the
same ticket ID. A stock clone, pull or push then carries it, so a team that shares the SQLite file
knows the Git repository by one ID. Each other part of the entry stays private. Here is what becomes
public and what does not:

| Part | After `source publish` |
| ---- | ---------------------- |
| The creation of the ticket of the entry: its ticket ID, the registry ID, the label, the ID of the project, the dates, the user and the hash of the payload | Public |
| The payload of the declaration: the backend, the object format, the anchor commits, the registry ID, the ticket ID and the ID of the SQLite file | Public |
| The attachment that carries the payload: its file name, the ticket ID, the date and the user | Public |
| The config row `gossil-compartment:LABEL` | Written, with the privacy `shared` |
| Each location: its ID, its root, its common Git directory, its device and inode | Private, in rows that no artifact holds |
| The default location and the current change of each location | Private, in rows that no artifact holds |
| Each change, version, point, done mark, link and description | Private |
| Each task and project, and each native compartment with its patterns and check-ins | Private |

The publish writes no new artifact and no receive record. It removes the rows of the three
artifacts in the table `private` and in the private ledger, and adds them to the table `unclustered`.
A stock push then names each of them to the remote, and sends it only when the remote lacks it. The
ID of the project becomes public, because the ticket holds it.

Stock `fossil publish` also adds the artifacts to the table `unsent`, so that a push sends them
unasked. The publish of Gossil adds no row to `unsent`. Fossil 2.29 fails the whole push when it sends
an attachment to a clone that already holds it, with `UNIQUE constraint failed: attachment.attachid`.
So with an `unsent` row, the first push to a clone made after the publish would fail. `gos v verify`
refuses an `unsent` row of a published artifact.

`-n` or `--dry-run` prints the list of what would become public, and writes nothing. The list gives
the payload, the config row, and each card of the ticket and of the attachment except the Z card. A
publish prints the same list, and then says that it cannot be undone. No `gos` command makes an
artifact private again, and each clone that holds it keeps it. For an entry that is public already,
the command writes nothing, says so and exits with status 0.

The publish runs in one transaction. It checks the repository as each write does, then makes the three
artifacts public. It runs the full proof of `gos v verify` before it commits, so a SQLite file that the
proof refuses gets no publish. A dry run runs the same proof and rolls back.

`source publish` refuses these, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as a missing `REG_ID`, an argument that is no registry ID and no name of a compartment, or the label of a Git entry in place of its ID. |
| 74 | The restore guard, which refuses each public write until `gos v backup --restore-done --yes` clears it. Another failure to read or write. |
| 78 | A `REG_ID` that names no entry. `main`, the code of the repository. `issues`, the compartment of the tasks. Each native compartment, `agent` included, by name or by ID, because its name and its patterns would enter a public ticket. |

The Fossil lock of `gos v lock` does not stop a publish, because it stops only stock Fossil.

`gos v verify` and each write admit a published entry only in one state. The ticket of the entry has
one artifact, and the ticket, the payload and the attachment are all public, or all private. A
published artifact has no row of the private ledger. A write of a record and `verify` also check that
the config row names the entry as shared, and other writes do not read that row.

`gos v verify` and each write refuse each of these, by the hash of the artifact:

- an entry that is half published, such as a public ticket with a private attachment, which a stock
  `fossil publish` of one artifact leaves;
- a public ticket of a task, a project, a native compartment or a change;
- a second artifact on the ticket of a published entry, such as a stock `fossil ticket change`;
- a public attachment that is not the carrier of the declaration, such as a stock
  `fossil attachment add`.

A stock clone of the SQLite file has none of the tables of Gossil, so `gos` does not open it. No command
yet lets a second SQLite file of Gossil use the published entry. With the pinned Fossil,
`just record-oracle` checks that both clone forms and a push hold the three artifacts. It also checks
that they hold no byte of a location, a change, a point, a task or a check-in of a compartment. It
checks clones made before the publish and clones made after it. The first push and the first pull to
each clone pass, and `gos v verify` passes after each.

Every version, point, change and link that this build writes stays private. A publish of a change, a
task or a point is in the section [Not yet in Gossil](tutorial.md#not-yet-in-gossil) of the tutorial.

## Make a compartment

```sh
gos v compartment new NAME [--role agentic] [--path PATTERN]... [--paths-from FILE] [--repository REPO]
gos v compartment edit NAME [--add-path PATTERN]... [--remove-path PATTERN]... [--paths-from FILE] [--repository REPO]
gos v compartment list [--repository REPO]
gos v compartment show NAME [--paths] [--repository REPO]
```

A compartment is a named set of path patterns, such as `.claude/*`, for the working files that an
agent writes. Each pattern is a Fossil glob, as in `ignore-glob`, so `*` also matches `/`. A pattern
matches the whole path from the root of the checkout. `gos i init` makes the compartment `agent`,
with the four patterns `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`. `gos v add` tracks each
path that a pattern claims for its compartment, as the section
[Rules of add for compartments](#rules-of-add-for-compartments) says, and `gos v commit` records it on
a private branch of the compartment.

`compartment new` writes a private Gest artifact of the project of the checkout, with the role
`agentic`. Its ticket holds the patterns. So the command needs a checkout that `gos i init`
bound. The artifact is private, so a clone holds none of it. The patterns come from these options:

- `--path PATTERN`, once for each pattern, in the order given.
- `--paths-from FILE`, or `-` for standard input. The working file holds one pattern on each line, as
  `.gitignore` does. A blank line and a line that starts with `#` are skipped. A line that starts with
  `!` is refused by its line number, because a compartment has no exceptions.
- With neither option, the patterns are `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`, less each
  pattern that another compartment holds. A `NOTE:` line names each pattern left out. After
  `gos i init`, the compartment `agent` holds all four, so `new` with neither option makes a
  compartment with no pattern.

Two compartments may not claim one path. So `new` refuses a pattern that another compartment holds,
also in another letter case.
It also refuses a pattern that matches a known path when a pattern of another compartment matches that
path too. The known paths are the tracked paths of each working copy and the working files of the
current working copy. A tracked working file that a new pattern matches stays on each branch that records it, and `new`
prints a `NOTE:` line for it. While such a working file is a pending add, a commit refuses it:

```text
$ gos v compartment new notes --path 'notes/*'
made the compartment notes: id vrkurmopwklxvykyqvpmsluktoounlku, role agentic, store native, private
path patterns: 1
  notes/*
NOTE: the tracked working file notes/plan.md matches a pattern of notes; it stays on each branch that records it, and while it is a pending add, a commit refuses it
$ gos v compartment new md --path '*.md'
gossil: the path notes/plan.md matches the pattern "notes/*" of the compartment notes and the pattern "*.md" of the compartment md; two compartments may not claim one path
```

`compartment list` prints one line for each compartment. The fields are the name, the role, the store,
the privacy and the ID, separated by tabs. `main` holds the code and is shared. `issues`
holds the tasks of the project, and each compartment of `new` is private:

```text
$ gos v compartment list
main	code	native	shared	52883d72613735005f160d675378f042cb9dc045
issues	issues	gest	private	pvqykxssznzmvovzoolpxvtwnlutmrut
agent	agentic	native	private	sxkxttuwvqoqpmwwsxzwvsqxvwmmsnnz
notes	agentic	native	private	vrkurmopwklxvykyqvpmsluktoounlku
```

`compartment show NAME` prints each field on its own line, then the patterns. With `--paths` it prints
only the patterns, one on each line, so `--paths-from` reads the output back:

```text
$ gos v compartment show agent --paths
.agents/*
.claude/*
.jlog/*
.agent/*
```

`list` and `show` first check the registry as `source list` does, and refuse a row that differs, with
status 74. Without `--repository`, each command reads the repository from the locator of the current
checkout.

`compartment new` refuses each case of this table with its status, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error. A name that is empty or blank, starts or ends with white space, starts with `-`, holds a control character, is longer than 255 bytes, or is `main` or `issues` in any letter case. A name that is a kind word of a [wikilink](wikilink.md), `task`, `artifact`, `change`, `checkin`, `point` or `git`, in any letter case, because `[[task:x]]` would then name two things. A name that holds `:`, `|`, `#`, `/`, `[[` or `]]`, or starts with `[`, because no wikilink could then use it as its prefix. A role other than `agentic`. A pattern that is empty, starts or ends with `/` or a space, starts with `#` or `!`, holds a control character or a `.` or `..` part, or is given twice. A pattern whose first part, before the first `/`, can match the name `.gossil` in any letter case, such as `.gossil/*`, `[.]gossil/*`, `?gossil/*`, `.g*` or `*`, because the folder `.gossil` holds the files of Gossil. A `--paths-from` text that is not UTF-8 or is longer than 4 MiB, or a line that starts with `!`. |
| 74 | A `--paths-from` working file that cannot be read, or another failure to read or write. |
| 78 | A checkout with no project, with a message to run `gos i init`. A name that a compartment or a Git entry already has, or that differs from such a name only in letter case. A pattern that another compartment holds, or a known path that two compartments would claim. |

`show --paths` of `main`, `issues` or a Git entry exits 69, because only a compartment of `new` has a
list of patterns. `show` of an unknown name exits 78.

### Change the patterns of a compartment

`compartment edit NAME` changes the list of patterns of a compartment that `new` made. It takes one of
two forms:

- `--add-path PATTERN` adds a pattern at the end of the list, and `--remove-path PATTERN` removes one.
  You may give each option more than once, and mix the two. A removal names the pattern as
  `show --paths` prints it.
- `--paths-from FILE`, or `-` for standard input, replaces the whole list. FILE has the form that
  `--paths-from` of `new` reads. To change a list by hand, save the output of `show --paths`, edit it,
  and give it to `edit --paths-from`.

The edit writes one private ticket change on the ticket of the compartment. The change sets the
ticket fields `gossil_paths` and `updated_at`. Its date is the clock, or one millisecond after the
newest date of the ticket when the clock is not later. `gos v verify` and each write replay the change
and check each row that it gives. A clone holds none of it, as for `new`. The command prints each
pattern added and removed, then the new list:

```text
$ gos v compartment edit agent --add-path 'notes/*' --remove-path '.jlog/*'
changed the path patterns of the compartment agent
added: notes/*
removed: .jlog/*
path patterns: 4
  .agents/*
  .claude/*
  .agent/*
  notes/*
```

An edit keeps each rule of `new`. A new pattern may not be a pattern of another compartment, in any
letter case. A new pattern may not match a known path that a pattern of another compartment also
matches. A new pattern can match a tracked working file of the code. That working file stays on each
branch that records it, and the edit prints a `NOTE:` line for it, as `new` does.

An edit never takes a working file from its compartment. It refuses a new list that would no longer
claim a path of the compartment, or would give it to another compartment. A path of the compartment
is one of these:

- a path that a working copy tracks for the compartment
- a path that a working copy keeps for `gos v undo`
- a path in any check-in C of any branch of the compartment, `gossil-compartment/ID/NAME` for each
  code branch NAME and `gossil-compartment/ID` beside Git

Without this rule, the path would become a path of the code, and a commit could make its bytes public.

So a pattern stays while a check-in of the compartment holds a path that only it claims.
`gos v update` to an older version would otherwise write the path again. The C may belong to a code
branch other than the branch of the working copy.

The refusal names the full hash of the newest C that holds the path, and
`gos v cat -r HASH --compartment NAME --path PATH` prints the path as that C holds it. A path whose bytes `gos v purge`
removed from that C still counts, because the C still names it. The new list may leave such a path
to no compartment, or give it to another compartment. Then the refusal says so, and gives the date of
the purge.

`gos v rm` drops a pending add, and a commit or `gos v checkout` clears the state that `gos v undo`
keeps. After that, edit the list.

An edit can leave an untracked working file of the current working copy with no pattern that claims it.
The edit then prints a `NOTE:` line for that working file, because `gos v add` can now add it to the
code. A default pattern, such as `.jlog/*`, claims its working files again when no compartment holds
it, so the edit prints no line for them. An edit whose new list equals the old one writes nothing,
prints a `NOTE:` line and the list, and exits 0.

`compartment edit` refuses each case of this table with its status, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error. No `--add-path`, `--remove-path` or `--paths-from`. `--paths-from` with `--add-path` or `--remove-path`. One pattern given to both `--add-path` and `--remove-path`, or given twice to one of them. A pattern that `new` refuses, or a `--paths-from` text that `new` refuses. |
| 69 | `main`, `issues` or a Git entry, because only a compartment of `new` has a list of patterns. |
| 74 | A `--paths-from` working file that cannot be read, or another failure to read or write. |
| 78 | An unknown name. The name must match in letter case. A removal of a pattern that the list does not hold, or an addition of one that it holds. A pattern that another compartment holds, or a known path that two compartments would claim. A new list that would take a path from its compartment, as said above. |

### Older SQLite files and the config rows

Each command refuses a SQLite file of Gossil 0.72.1 or older, which is at catalog 18 or older, with
status 78. Gossil 0.67.0 does not read a change of the path patterns of a compartment, 0.71.0
does not read a change of a task, and 0.72.1 does not read a point. So 0.72.1 and each older build
refuse a SQLite file of this build by its marker. Each command also refuses the config row
`gossil-agentic-glob`, where 0.62.0 kept the agentic paths. The message names the row and the
way to remove it.

Only a shared compartment has a row `gossil-compartment:NAME` in the table `config`. The shared
compartments are `main` and each Git entry that `gos v source publish` made public. Stock
`fossil clone` of the SQLite file, in both forms `FILE` and `file://`, keeps every row of `config`, so
a private compartment has no such row. `gos v verify` refuses a row of a private
compartment, a row that differs from the registry, and two compartments that hold one pattern.
`just tutorial-fossil` checks with the pinned Fossil that no clone of the SQLite file holds the name,
the ID, the ticket or a pattern of a private compartment.

## Capture a file from outside the working copy

```text
gos v capture --from PATH --as NAME [--compartment NAME] [-m|--comment TEXT] [--user ACTOR] [--date-override DATE] [--allow-future] [--repository REPO] [--checkout ID]
```

`capture` records the file or the folder at PATH in a private check-in C on the branch of a
compartment. PATH must lie outside every working copy, and a relative PATH counts from the current
folder. Each regular file goes to `.gossil/capture/NAME/REL`, where REL is its path below PATH, or its
name when PATH is a file. No pattern and no working file can have a path whose first part is
`.gossil`, so a captured path is never the path of a working file.

In a working copy with no Git, the new C names the head of the working copy. It follows the notes of
the head, as a commit of notes does. The head must be the open leaf of its branch. Otherwise capture
exits 1 and names `gos v branch new NAME current` and `gos v update NAME`. As a commit does, capture
first writes a pin C for each child of the head on another branch that no C names yet. Over a Git
worktree, the new C follows the tip of the one branch of the compartment.

In both cases, this page calls the tip the C that the new C follows, or the shared root before the
first C. The new C keeps each other path of the tip as it is, such as the working files of the
compartment and the other captures. It leaves out a path that `gos v purge` removed.

A file of an earlier capture of NAME that PATH no longer holds keeps its last version. A file whose
bytes and mode equal its version in the tip stores nothing. When nothing changed, capture records no
C and exits 1. As in a commit, the old version of a changed file becomes a delta of the new one, so a
transcript that grows stores a small delta.

`--compartment NAME` names a compartment of `gos v compartment new` or `gos i init`. It may be left
out when the repository has exactly one such compartment. `main`, `issues` and a Git source take no
capture. Without `-m`, the comment is `Capture NAME`. The date, the user, the unfinished wipe of a
purge and an interrupted update follow the rules of a commit.

The output first names the compartment and the new C. Then it gives one `STORED` line for each
captured path that the C changed. When files of PATH equal their version in the tip, a line such as
`  2 unchanged` counts them.

A `SKIPPED` line names each symbolic link and each special file below PATH, such as a FIFO or a
socket. Capture follows no symbolic link. A capture that records nothing prints its `SKIPPED` lines
on stderr. The `STORED` and `SKIPPED` lines each come in byte order of their paths, whatever order
a folder lists its entries in.

### The working copy after a capture

A capture writes no working file. When the working files of the tip are those of the C that the
working copy shows, the working copy moves to the new C. A saved undo state then stays.

Otherwise the working copy keeps its C, and capture prints a `NOTE:` line. Either another working copy
recorded a later C, or the working copy holds the compartment back at an older C. A working copy holds
a compartment back when the tip holds a path that the working copy tracks as code. After a later C of
another working copy, the next commit or `gos v update` takes the tip in. A compartment that the working copy holds back stays at its C, as after a commit.

Pending edits of the working files stay pending. `undo` never takes a capture back.

No command shows a captured path as a working file. `status`, `diff` with the working files, `open`,
`update`, `checkout`, `revert`, `undo` and `redo` leave it out, and never call it missing. A commit
keeps each captured path of the C that it follows, except a path that `gos v purge` removed, which
the new C leaves out. The older C still names the purged path, so `capture export -r` of that C
refuses and names it.

Only a private check-in C on a branch of a compartment may hold a captured path. A stock `fossil
commit` of a path below `.gossil/capture/`, for example on `trunk`, makes the SQLite file invalid.
`verify` then exits 74 with `invalid tracking path`, and each write command refuses the SQLite file
too. Both messages name the new artifacts, and tell you to restore a backup.

`cat --path .gossil/capture/NAME/REL` prints a captured path from any folder. Like each read, it reads
the C that the working copy shows. So after a `NOTE:` line, it prints the version before the capture.
To read the capture, give `cat -r HASH` with the hash of the new C. `diff --from V1 --to V2` shows a
captured path.

`gos v purge files .gossil/capture/NAME/REL` removes a captured path, also while the tip holds it,
because no working copy shows it. A later capture of the purged bytes records nothing for that path.
The same bytes at another path are refused.

### Read a capture back

```text
gos v capture list [--compartment NAME] [--repository REPO] [--checkout ID]
gos v capture export [-r VERSION] --as NAME --to DIR [--compartment NAME] [--repository REPO] [--checkout ID]
```

`capture list` prints one line for each capture at the tip of each compartment, or of the compartment
that `--compartment` names. In a working copy with no Git, the tip is the notes of the head. The line gives NAME, the compartment, the count of files, the count that
`gos v purge` removed when there are any, and the full hash of the tip:

```text
claude in agent: 3 files, 1 purged, at HASH
```

When there is no capture, `capture list` prints nothing and exits 0.

`capture export` writes each file of `.gossil/capture/NAME/` of one check-in C to `DIR/REL`, where DIR
is a new folder. It then prints `EXPORTED REL` for each file, in path order. Last, it prints one line
with the count, the compartment, the hash of the C and DIR with its folders resolved. DIR is relative
to the current folder.

- With no `-r`, and with `-r tip`, export reads the tip of the compartment, as for `capture list`. `-r current`
  reads the C that the working copy shows, which is older when the working copy is behind. A hash or a
  unique hash prefix reads that C.
- `--compartment` may be left out when exactly one compartment holds NAME at that version. A hash of
  `-r` names its own compartment.
- Nothing may exist at DIR, and the folder above it must exist. Export first makes a folder of its own
  beside DIR, named `.gossil-export-HEX`, with mode 0700, and writes each file into it. Then one rename
  that never replaces an entry moves that folder to DIR. So DIR shows up with every file or not at all.
- DIR and each folder below it get mode 0700. Each file gets mode 0600, or 0700 when the C records the
  executable bit. The umask can only take bits away. A file system without modes, such as vfat, ignores
  them.
- Export writes each file by descriptor and follows no symbolic link. It resolves a symbolic link
  above DIR.
- On Linux with glibc the rename is `renameat2` with `RENAME_NOREPLACE`, and on macOS
  `renameatx_np` with `RENAME_EXCL`. Each other system refuses an export, and so does a Linux build
  on musl. A file system that lacks the rename stops the export, because no other rename keeps an
  entry that appears at DIR.
- Export is a read of the SQLite file. It takes no write lock and writes no row. Like each read, it
  prints a note when the wipe of a purge is unfinished, and goes on.

The files in DIR are private bytes outside the SQLite file. No `gos` command tracks them, and `gos v
purge` does not reach them. Export refuses a DIR in a working copy. It does not refuse a DIR in a Git
worktree, where `git add` would take the files. Delete DIR when you no longer need it.

A failure part-way, such as a full disk or bytes that do not decode, stops the export. So does an
entry that appears at DIR before the rename, which export leaves as it is. Export then removes its own
folder through the descriptors that it holds, and DIR stays as it was. The message names the file
where the export stopped, or says that a folder moved. When the folder of its own cannot be removed,
the message names it. When another process moved that folder, export leaves it whole and says so.

An export that a signal kills can leave that folder, with private bytes, beside DIR.

An output that fails after the rename, such as a broken pipe, leaves every file in DIR, and the
message says so.

Export reads one snapshot of the SQLite file. A purge that commits while an export runs does not
reach the files of that export, as it does not reach a backup made before it. The wipe of the purge
waits until the export ends.

### Refusals of an export

Export refuses each of these with exit 1, before it makes or writes anything:

- A NAME that capture refuses, a positional argument, an option given twice, an empty `--to` or `-r`,
  and more than 32 arguments.
- A NAME that the C does not hold. The message lists the captures that it holds, and names one that
  differs only in letter case.
- A NAME that two compartments hold, with no `--compartment`. Also `--compartment main`, `issues`, a
  Git source or an unknown name.
- A `-r` that names no C, such as `trunk`, `prev`, a date or the hash of a check-in of the code. Also a
  C of another compartment than `--compartment`, and `-r current` when the working copy shows no C of
  the compartment.
- Artifacts that stock Fossil added since the last write of Gossil and that no proof admitted. The next
  write of Gossil, such as `gos v commit`, admits them or refuses them, and export reads them after it.
  A pass of `gos v verify` alone does not admit them.
- A file of the capture that `gos v purge` removed. The message names each such path and its date, and
  `cat` still reads each other file. Also a phantom, a file whose bytes the SQLite file never received.
  Other bytes that do not decode stop the export part-way, as the section above says.
- Two paths of the capture that differ only in letter case, such as `A.txt` and `a.txt`, or two
  folders, such as `a/B/c` and `a/b/d`. A folder of a system that folds case cannot hold both, so
  export refuses on every system. Also a file and a folder of one spelling. `cat` reads each.
- A path with a part `.git`, `.gossil` or `.fos`, in any letter case. Git would read such a
  `.git/config` as its own and run a command that it names. Fossil would open a `.fos` as a checkout.
- A DIR at which anything exists, such as a file, a folder, even an empty one, or a symbolic link, even
  one that names nothing. Also `/`, a DIR that ends in `.` or `..`, and a DIR whose folder above is missing
  or no folder. Also a DIR whose lookup fails, such as a last part longer than 255 bytes.
- A DIR that is, lies in or holds a working copy of the repository. Export finds the working copy by the rule
  of `capture --from`, by path and by the device and inode of DIR and each folder above it. Also a DIR
  below a folder that holds `.gossil`, `_FOSSIL_`, `.fslckout` or `.fos`, and a DIR with a part
  `.gossil` or `.git` in any letter case. Also a DIR named `_FOSSIL_`, `.fslckout` or `.fos` in any
  letter case. Also a DIR at the path of the SQLite file or of a sidecar of it, such as
  `REPO-journal`, in any letter case.

`gos v update` and `gos v checkout` of the hash of a C refuse it. In a working copy with no Git, the
refusal names `gos v cat -r` and `gos v revert -r` for its working files, and `gos v capture export -r`
for its captured files. Over a Git worktree, it names `gos v update --compartment NAME` and
`gos v capture export`.

### Refusals of a capture

Capture refuses each of these with exit 1, and records nothing:

- A NAME that is empty, `.` or `..`, holds `/`, `\` or NUL, has more than 255 bytes, or is `.gossil`
  in any letter case. Also a NAME that differs from a captured name of the compartment only in letter
  case.
- A positional argument, each option of the usage line above that is given twice, an empty `-m`
  text and more than 32 arguments.
- No compartment, or two or more with no `--compartment`. Also `--compartment main`, `issues`, a Git
  source or an unknown name.
- A PATH that is missing, a symbolic link, also when written with a trailing `/`, or neither a regular
  file nor a folder.
- A PATH that is a working copy of the repository, lies in one or holds one. Capture checks each
  registered root by its path and by its device and inode. So it also refuses a second name of a
  working copy, such as a bind mount. The device and inode that the registration stores count while
  the root still has them. A root may be missing, or have another device and inode. Then the stored
  device and inode count only for a folder that holds `.gossil`, as a working copy moved with `mv`
  does. The file system may give the inode of a deleted working copy to a new folder. Capture reads
  such a folder when it holds no `.gossil`.
- A part of PATH, or an entry below it, named `.gossil` in any letter case. Also a folder below PATH
  that holds a Fossil checkout.
- A file, as PATH or below it, whose name Fossil keeps for the database of a checkout, at any size.
  Such names are `_FOSSIL_` and `.fslckout`, and each name that ends in one of them followed by `-wal`,
  `-shm` or `-journal`, such as `x_FOSSIL_-wal`. Letter case does not matter. Fossil drops such a path
  from a check-in.
- The SQLite file of the repository and each sidecar of it, which capture finds by device and inode.
- Each Fossil repository, such as a backup, which capture finds by its header, and the `-wal`, `-shm`
  or `-journal` file beside it.
- An entry that cannot be read, and a name that is not UTF-8.
- A file that changed into another object during the capture, and a file that is shorter at the end of
  its read than at the start. A file that grows during the read gives the bytes of its size at the
  start.
- A file over the ceiling of one file, more files than one check-in may hold, and a path over the path
  ceilings.
- A file whose captured path would be a folder of another captured path, or the reverse, such as
  `.gossil/capture/x/f` beside `.gossil/capture/x/f/g`.
- The bytes of a version that `gos v purge` removed, at a path whose captured version is not that one.

## Start the change of a task

```sh
gos v change start task:ID [--path PATH] [--repository REPO]
gos v change show CHANGE|task:ID [--path PATH] [--repository REPO]
```

A change is the work that closes a task. Its key is a Gest ID, 32 letters from `k` to `z`. Each change
has one source, the history that holds its code. The source is a Git repository of the source registry,
or the native history of the repository. A change is live for a task while it has an active
`planned_for` link to the task and no done mark.

`change start task:ID` names the change of a task for the source of PATH. `ID` is the ID of the task, or
a prefix of it that names one task, as in `gos i task show`. PATH is the current folder by default. The
source of PATH is the registered Git worktree whose root holds PATH, the deepest one when several do.
Otherwise it is the working copy of the current folder, when its root holds PATH and no `.git`.

So in a working copy at a second worktree of one Git repository, the command takes the location of that
worktree. It needs `--path` only to name another location. No `change` command can run in a worktree that
no working copy holds, as for each other command that needs a working copy.

The command refuses a Git worktree of an entry that is no location, when it lies in the folder of a
location or of the working copy. The message names the `gos v source locate` that adds it. Each location
has its own current change. The change of a task is still one change for the entry, so two locations
that start one task share it.

The location of a Git source is the registered worktree, and the location of the native history is the
working copy. In one transaction, the command then does one of these:

- With no live change of the task for that source, the command makes one. It writes a private Gest
  artifact of the project of the task, with the title of the task, its `logical_change` declaration and
  its `planned_for` link to the task. Then it makes the change the current change of the location.
- With one live change, it makes that change the current change of the location, and writes no record.
- With two or more, it writes nothing, and lists their keys with status 78.

When `gos v close` removes a working copy, it also removes the current change of that working copy.
The output of `start` names the change and its source:

```text
$ gos v change start task:nsuztslk
made the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx for the task nsuztslknqpqyrkmrtsswqkmuzwuvrzu, source native, private
current change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
```

When the task already has its one live change, the first line is `the task TASK has the change KEY,
source SOURCE`.

`change show CHANGE` prints one change. CHANGE is one of these:

- a change key;
- a prefix of a change key that names one change;
- `task:ID`, which names the one live change of the task for the source of PATH.

The output names the change, its title when it has one, each task of an active `planned_for` link and
the source. The line `done:` says whether the change has a [done mark](#mark-a-change-done), and lists
the versions that the mark names. The description follows, each line indented by two spaces, when it
is not empty. Then the output lists the versions under `versions:` and the live points under `points:`,
which [`change bind`](#bind-a-git-commit-to-a-change) and [`change link`](#link-a-point-by-hand) write.

A change whose points are all withdrawn gets the line `points: none live`. Each withdrawn point follows
under `withdrawn points:`, with its members. A change with no version and no point ends with the line
`points: none yet`. The form of the output is provisional:

```text
$ gos v change show task:nsuztslk
change: pwqmxorlkzsnuvtyqrklmnopqrstuvwx
title: Greet a list of names
task: nsuztslknqpqyrkmrtsswqkmuzwuvrzu
source: native
privacy: private
done: no
points: none yet
```

`start` and `show task:ID` check the worktree of a Git source before they use it. Its root must
keep the device and inode that its location holds, as `source add` or `source locate` wrote them. It must open as a Git worktree, and keep its common Git directory and the object format
of the entry. It must also hold one anchor commit of the entry.

Stock Fossil sees a change as private artifacts. They are a ticket and two attachments with their
payloads, so a clone and a push carry none of them. `gos v verify` replays
each record and compares the tables `g_change`, `g_change_issue` and `g_current_change` with the
replay. `just tutorial-fossil` checks a change with the pinned Fossil.

`change` refuses these, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as a missing `task:ID`, or a task or a change that is not letters from `k` to `z`. |
| 74 | A PATH that does not exist, or another failure to read or write. |
| 78 | A task ID that names no task, or two or more. A PATH that no registered Git worktree and no working copy holds. A working copy whose root holds `.git` with no registered Git worktree, with a message to run `gos v source add`. A Git worktree that is no longer the folder that its location names. A Git worktree of an entry that is no location, between PATH and the root of its source. A change key that names no change, or two or more. A task with no live change for the source, or with two or more. |

## Describe a change

```sh
gos v change new [--title TEXT] [-m TEXT|-M FILE] [--path PATH] [--repository REPO]
gos v change describe CHANGE|task:ID [--title TEXT] [-m TEXT|-M FILE] [--path PATH] [--repository REPO]
```

`change new` makes a change with no task, for the source of PATH, as `start` finds it. It
writes a private Gest artifact of the project of the repository, with its `logical_change`
declaration and no link to a task, in one transaction. Then it makes the change the current change of
the location, as `start` does:

```text
$ gos v change new --title 'Tidy the README'
made the change ylmrnkqzwopsuvtxkmlnoqrspuvwxyzk, with no task, source native, private
current change: ylmrnkqzwopsuvtxkmlnoqrspuvwxyzk
```

`change new` refuses a working copy with no project with status 78. `gos i init` makes the project.

The title and the description of a change are the title and the body of its Gest artifact. `--title TEXT` gives the
title, and `-m TEXT` gives the body. `-M FILE`, or `--message-file FILE`, reads the body from FILE, or
from the standard input when FILE is `-`. Both may be empty. A body must be UTF-8, and may hold at most
as many bytes as one artifact may hold. A change of `start` takes the title of its task and an empty
body.

`change describe CHANGE` sets the title, the body or both, and needs at least one of them. CHANGE is a
change key, a prefix that names one change, or `task:ID`, as for `show`. The command writes one
private ticket change on the artifact of the change. The ticket change holds one J card for each
field whose value changes, and one for `updated_at`. It also repeats the J cards `gossil_kind` and
`gossil_schema` of the creation. Its D card follows the newest artifact of the ticket.

The key, the versions, the points and a done mark of the change stay as they are. When the title and the body
already hold the given values, the command writes nothing, prints `the change KEY already has that description;
nothing to write` and exits 0. A change with a done mark still takes a description.

`gos v verify` replays the ticket change, as it replays an edit of a compartment, and refuses one that
Gossil does not write.

`new` and `describe` refuse with the statuses of `start`, and with these:

| Status | Case |
| ------ | ---- |
| 64 | `describe` with no `--title`, `-m` or `-M`, an option given twice, `-m` with `-M`, a positional argument of `new`, or a body that is not UTF-8 or is too long. A body is too long when, with JSON escapes, a row of `ticket`, `ticketchng` or `event` would pass 999,998,976 bytes. |
| 69 | An option of `new` that this build does not have: `--issue`, `--source-repository`, `--base` or `--parent`. |
| 74 | A FILE of `-M` that cannot be read. |
| 78 | A working copy with no project, for `new`. |

## Mark a change done

```sh
gos v change done CHANGE|task:ID [--path PATH] [--repository REPO]
```

`change done` marks a change done. CHANGE names the change as for `describe`. In one transaction the command
writes a private `change_done` record that names each version of the change. When the change has a
version, it also writes an `implements` link to each task of an active `planned_for` link of the
change. Each link names those versions and the state of the task at the time of the mark. A change
with no version gets a done mark with no link.

Then the command clears the current change of each location whose current change was this one:

```text
$ gos v change done task:nsuztslk
marked the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx done, with 2 versions, private
implements: task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
current change: none where it was the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, so gos v change start or new names the next one
a done mark closes no task
```

A done mark is final. A second `done` of the change writes nothing, prints `the change KEY is done
already, and a done mark is final; nothing to write` and exits 0. A done mark changes no task, and
closes none.

After the mark the change is no longer live, so `task:ID` no longer names it. A later
`start task:ID` makes a new change. A key or a prefix still names the done change. `bind` and
`describe` still accept the done change. A later version is not one of the versions of the mark.

A `bind` with no CHANGE takes the current change of its location, and a `bind task:ID` takes the
live change of the task. When a `done` of that change ends between the read and the write of the
bind, the bind refuses with status 74 and binds nothing. Each
write and `gos v verify` refuse a current change that names a done change.

`gos v verify` replays the done mark and its links, and compares the table `g_change_done` and the
`implements` rows of `g_change_issue` with the replay. It refuses a second done mark of a change, and
a done mark that does not name exactly the versions stored before it. It also refuses a done mark with
a version whose `implements` links do not name exactly the tasks of the change. Each write runs the
same rules on what it writes.

`done` refuses with the statuses of `start`, and refuses `--version` with status 69.

## Bind a Git commit to a change

```sh
gos v change bind --commit OID [--path PATH] [CHANGE|task:ID] [--repository REPO]
```

`change bind` binds one Git commit to a change. OID is the full ID of the commit, 40 hex digits for a
SHA-1 repository or 64 for a SHA-256 one, in either letter case. `git rev-parse REV` gives it. PATH is
the current folder by default, and it must be in a registered Git worktree, as `change start` finds the
source. The command reads the commit through the Git reader of Gossil, and writes nothing into Git.

With no CHANGE, the command binds the current change of the worktree. `change start` or `change new`
sets the current change, and `change done` clears it. CHANGE names a change as in `change show`, and its
source must be the Git repository of PATH. A change of the native history gets its versions from
[`gos v commit`](#commit-the-code-with-its-change). So `bind` refuses a PATH of a working copy.

In one transaction the command writes two private records on the change:

- **A version** names the commit, its Git repository and the parents that Git gives.
- **A point** names that version, the check-in C of each compartment that the working copy at PATH
  shows, and the state of each task that the change is planned for.

The working copy at PATH is the one of the nearest `.gossil` folder at or above PATH. `bind` admits
it as each other command run in that folder does. The repository must register its root, and its
locator `.gossil/checkout.json` must name this SQLite file, its repository and that registration.

Before any write, `bind` refuses each other `.gossil` folder at PATH with status 78. Examples are a
folder with no locator, a locator of another SQLite file, a copy of a working copy, and a working copy
or a SQLite file that moved. The message gives the reason and names `gos v open` to bind the working
copy again, or `--path` of a folder of a working copy of this repository.

The point names no check-in for a compartment that has no check-in yet. When no `.gossil` folder holds
PATH, the point names no check-in, and the command prints a warning on standard error. The point is private, because a
C is private. The state of a task names its artifacts, so the point records the task as it was when the
commit was bound.

```text
$ gos v change bind --commit 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
bound the Git commit 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a to the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private
point:5d2b8e4f1a
  version git 3c1e9a7f5b2d4e6c8a0b1d3f5e7a9c2b4d6e8f0a
  checkin agent c8e2f4a6b0d1c3e5f7a9b2d4c6e8f0a1b3d5e7f9a2c4b6d8e0f1a3c5b7d9e2f4
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

The output shows a point as `point:` and the first 10 hex digits of the hash of its payload, or more
digits when 10 digits name two points. `change show` lists the versions and the points of a change in the same form.

A second bind of a commit to the same change writes nothing when a live point of the change has exactly
the members that the bind would write. It prints `the change KEY already has the Git commit OID; nothing
to write`, then that point, and exits 0. When the members differ, the bind writes a new point that
names the version that the change already has.

One commit may be bound to several changes. A change with a done mark still takes a version, because
the done mark does not close the change. The done mark keeps the versions that it names, and does not
name a later version.

`gos v verify` replays the version and the point. Each write checks only that each row of
`g_change_commit` and `g_change_point` names a change and a stored record. The proof refuses a version whose
commit does not match the object format of its Git entry. It refuses a point that names a version of
another change, or a check-in that is neither a check-in of the code nor a private C of a declared native
compartment. It compares the tables `g_change_commit` and `g_change_point` with the replay.

Stock Fossil sees the records as private attachments and payloads, so no clone and no push
holds the version, the point or the hash of a C. `just tutorial-fossil` checks it with the pinned
Fossil, after a rebuild, in both clone forms and after a push.

`change bind` refuses these, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error. Neither `--commit` nor `--head`, or both. An OID that is not 40 or 64 hex digits, or a prefix of an ID. An OID whose length differs from that of the IDs of the Git repository. A CHANGE that is not letters from `k` to `z`. |
| 74 | A PATH that does not exist, a Git repository that cannot be read, or another failure to read or write. |
| 78 | A PATH that no registered Git worktree holds, or that is in a working copy and no Git worktree. A Git worktree that is no longer the folder that its location names. A Git worktree of an entry that is no location, between PATH and the root of its source. An OID that names no object of the Git repository, or an object that is not a commit. No current change and no CHANGE. A CHANGE that names no change, or two or more. A change of another source. A `.gossil` folder at or above PATH that the admission of a command run there refuses. |

## Bind HEAD after a snapshot of the compartments

```sh
gos v change bind --head [--path PATH] [CHANGE|task:ID] [--repository REPO]
```

`change bind --head` binds the commit that `HEAD` of the Git worktree at PATH names. The post-commit
hook runs it after each `git commit`. A detached `HEAD` names its commit. Before the bind, the command
records a snapshot of the working copy at PATH. The point then shows the working files of the
compartments as they were at the commit. The snapshot has two steps:

1. It adds each new working file that a pattern of a native compartment claims. It walks the top folder
   that each pattern names, such as `.agents` for `.agents/*`, and takes the path of a pattern with no
   `/` and no wildcard, such as `.notes.md`. For each other pattern it walks the root. The walk follows
   the rules of `add`, such as `ignore-glob` and `dotfiles`, so the walk of the root skips each name
   that starts with a dot, as `gos v add --path .` does. It never enters the `.git` of the root. A
   folder `.git` below it follows `ignore-glob`, which skips it unless you change the setting. The
   walk of a top folder skips a folder whose name differs from the pattern only in letter case. The
   walk of the root, for another pattern, takes such a folder. Add with `gos v add` each working file
   that the walk skips.
2. It commits the working files of the compartments, and not those of the code. The commit has the
   default user and the comment `Snapshot at Git commit OID`. It writes one check-in C for each
   compartment with a change, and takes in first what another working copy recorded, as `commit`
   does.

When no working file of a compartment changed, the snapshot records no check-in. The point then names
the C that the working copy shows of each compartment. After the snapshot, the command writes the
version and the point, as `--commit` does:

```text
$ gos v change bind --head
Recorded private check-in of the compartment agent: c57821d77baddb1f1d0742fdeeeb229a0d2909c0963a57da46293b0baaee7223
User: tester (from GOSSIL_USER)
bound the Git commit 216a019891cbcc2ea2a27f346a7a82f4db697276 to the change yuvnuuzqrwkxmmtvvsxxzmsznpussmmp, private
point:06cbbd6dd4
  version git 216a019891cbcc2ea2a27f346a7a82f4db697276
  checkin agent c57821d77baddb1f1d0742fdeeeb229a0d2909c0963a57da46293b0baaee7223
  task mmnopsuuronuktytutqttttylmspwvkp
```

The add, the commit and the bind are three transactions. A stop after the add leaves the new working
files tracked, as `gos v add` does. A stop after the commit leaves the C and no point. Run `bind --head`
again for the same commit. It finds no change of a compartment, records no check-in, and writes the
point that names that C. A commit that the change already has gets no snapshot.

So a second bind of that commit records no check-in. It writes nothing while the working copy shows
the check-ins C of the first bind, even when a working file holds an edit that no commit recorded.

A commit clears the saved state of `gos v undo`, as `fossil commit` does. So while the working copy holds
such a state, after `revert` or `update`, the snapshot adds nothing and records no check-in. The point
then names the check-ins that the working copy shows, and `gos v undo` still works.

The snapshot also adds again a working file of a compartment that `gos v rm` removed, while the
working file stays in its folder. To stop tracking such a working file, delete it after `gos v rm`.

The snapshot writes through the working copy of the current folder, so the working copy at PATH must be
that one. PATH must also be in the registered Git worktree itself. A linked worktree that `git worktree
add` made inside it has its own `HEAD`, so `bind --head` refuses its PATH, and `--commit` binds its
commit. With no `.gossil` folder at PATH, the command records no snapshot, and the point names no
check-in, with a warning.

A take-in that finds two edits of one working file stops the snapshot with the refusal of `commit`
and status 74, and the command writes no point. The new working files that the
snapshot added before the refusal stay tracked. A tracked working file of a compartment that is
missing from its folder stops each snapshot in the same way, until `gos v rm` removes it.

`--head` refuses these too:

| Status | Case |
| ------ | ---- |
| 74 | A take-in of the snapshot that finds two edits of one working file, and each other refusal of `commit`. The snapshot keeps the new working files that it added, and writes no check-in and no point. |
| 78 | A `HEAD` that names a branch with no commit yet. A working copy at PATH that is not the working copy of the current folder. A PATH in another Git worktree inside the registered one. Each of these writes nothing. |

## Install the post-commit hook

```sh
gos v change hooks show [--path PATH] [--repository REPO]
gos v change hooks install --hook post-commit [--path PATH] [--repository REPO]
```

A Git hook is a script that Git runs at a fixed point. Git runs the post-commit hook after `git commit`,
`git commit --amend` and each commit that `git rebase` writes. The hook of Gossil runs `gos v change
bind --head`, so each of these commits is bound to the current change of its worktree. Git runs no
post-commit hook for a merge commit that `git merge` itself writes, so bind such a commit with
`--commit`. PATH must be in a registered Git worktree, and it is the current folder by default. Git runs
the hook in the root of the worktree, so a working copy of the repository must hold that root.

`hooks show` prints the hook and writes nothing:

```sh
#!/bin/sh
# The post-commit hook of Gossil, from gos v change hooks install.
# It binds the new commit to the current change of this worktree, after a
# snapshot of the working files of the compartments. It never makes git commit
# fail: it prints what Gossil says, and exits 0.
# To record files from outside the worktree at each commit, such as the transcripts
# of an agent, fill in PATH and NAME and remove the # at the start of the next line.
# gos v capture --from PATH --as NAME --repository '/home/me/.local/share/gossil/proj.gossil' </dev/null
gos v change bind --head --repository '/home/me/.local/share/gossil/proj.gossil' --path "$(git rev-parse --show-toplevel)" </dev/null \
  || echo "gossil: change bind --head failed; bind this commit later with gos v change bind --commit $(git rev-parse HEAD)" >&2
exit 0
```

The hook names the SQLite file by its absolute path, so print and place the hook again after the SQLite
file moves. It runs `gos` from the `PATH` that Git has. A refusal of bind, or a missing `gos`, leaves
the commit unbound, and the hook prints how to bind it later. The hook always exits 0, so it never makes
`git commit` fail. When another command holds the write lock of the SQLite file, each of the three
writes of bind waits up to 15 seconds for it, and bind then runs once more. So `git commit` can take a
minute or more longer while another command writes.

`hooks install --hook post-commit` writes the hook as `post-commit` in the hooks folder of the common
Git directory. Each worktree of the Git repository runs that hook. The hook is the one file that
Gossil writes below a Git directory. It writes no object, ref, index or configuration of Git. The
install has these rules:

- It makes a missing hooks folder with mode 0755 less the umask, as Git does, and refuses a hooks
  folder that is a symbolic link.
- It writes the hook with mode 0755 to a temporary name in the hooks folder. A link that never replaces
  an entry then gives it the name `post-commit`, and the temporary name is removed.
- It keeps a hook with the same bytes, and writes nothing.
- It refuses an existing `post-commit` with other bytes, a `post-commit` with the same bytes that no one
  may execute, which Git does not run, or a symbolic link of that name. It prints the lines to add to
  it. Remove the entry and run the install again to get the hook of Gossil.
- It refuses when `core.hooksPath` is set at any level of the configuration, or when a configuration
  file has an include that may set it. Git then runs the hooks of another folder, so the install prints
  the hook for you to place there.
- It prints a note for each other location of the entry that no working copy of the repository holds.
  The hook runs in that worktree too, and its bind fails there.

After the write, the install prints the lines that you add to `.git/info/exclude`, as `gos v source
add` does. Gossil never writes them.

`hooks` refuses these, and writes nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as no `--hook` for `install`, or a hook other than `post-commit`. |
| 69 | `--hook post-rewrite`, which this build does not have. |
| 74 | A Git directory or a hooks folder that cannot be read or written. |
| 78 | A PATH in no registered Git worktree. A root of the worktree that no working copy of the repository holds. A `core.hooksPath` that is or may be set. A hooks folder that is a symbolic link. A `post-commit` with other bytes, or with no mode to execute. |

## Link a point by hand

```sh
gos v change link CHANGE|task:ID [--checkin [NAME:]HASH]... [--version OID]... [--task ID]... [--path PATH] [--repository REPO]
gos v change unlink point:PREFIX [--repository REPO]
```

`change link` writes one private point of a change by hand. CHANGE names the change as in `change
show`. The command takes at least one member, and each option may be given more than once:

- `--checkin HASH` names a check-in by its hash or a prefix of 4 to 64 hex digits. A check-in on the
  branch of a native compartment is a check-in C of that compartment. Each other check-in is a check-in
  of the code, which the output names `main`. `NAME:HASH` also checks that the check-in belongs to the
  compartment NAME, in any letter case, where `main` names the code.
- `--version OID` names a version of the change, in full or a prefix of 4 to 64 hex digits. OID is the
  Git commit of the version, or the check-in of a version of the native history.
- `--task ID` names the state of a task, by its ID or a prefix of it. The state names each artifact of
  the task at the link.

In one transaction, the command checks each member and then writes the point as a private record. When
a live point of the change has exactly these members, it writes nothing and prints that point. A member
given twice counts once. A change that is done may get a point too:

```text
$ gos v change link task:nsuztslk --checkin agent:7b3e91c0d5 --task nsuztslk
linked a point to the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private
point:a91c3e5d7f
  checkin agent 7b3e91c0d5a2f8e4b6c1d9a3f7e5b2c8d0a4f6e1b9c3d7a5e2f8b0c6d4a1e9f3
  task nsuztslknqpqyrkmrtsswqkmuzwuvrzu
```

`change unlink point:PREFIX` withdraws a point. PREFIX is 10 to 64 hex digits of its address, as `change
show` prints it. The command writes one private record that names the point and marks it withdrawn, so
the history keeps the point. A point that `change bind` wrote may be withdrawn too. A second `unlink`
of the point writes nothing, and says so:

```text
$ gos v change unlink point:a91c3e5d7f
withdrew point:a91c3e5d7f of the change pwqmxorlkzsnuvtyqrklmnopqrstuvwx, private; the history keeps it
```

A withdrawn point stays in the output of `change show`, under `withdrawn points:`. `change show --at`
leaves it out, and exits 78 when only withdrawn points name REF. The version name `point:PREFIX` of a
withdrawn point is refused with status 1. A later `change bind` of the Git commit of a withdrawn point
writes a new point with the version that the change already has, and writes no second version.

`gos v verify` replays each point and each withdrawal. It refuses a withdrawal of a point that is
withdrawn already, two withdrawals of one point, and a withdrawal that changes the members. Stock
Fossil sees the artifacts of each record as private, so a clone and a push carry none of them.
`just tutorial-fossil` checks it with the pinned Fossil.

`link` and `unlink` refuse these, and write nothing:

| Status | Case |
| ------ | ---- |
| 64 | A usage error, such as no member, a HASH or OID that is not 4 to 64 hex digits, or a PREFIX that is not 10 to 64. |
| 74 | A check-in prefix of no check-in or of two. A check-in of another compartment than NAME, or a NAME of no native compartment. A check-in of the code whose working file `gos v purge` removed, or a check-in whose bytes the SQLite file lacks. A Git commit or a check-in of no version of the change, or of a version of another change, which the message names. A prefix of no point or of two. Another failure to read or write. |
| 78 | A CHANGE or a task that names nothing, or two or more. |

## Commit the code with its change

```sh
gos v commit -m TEXT [--change CHANGE|task:ID] [OPTIONS OF COMMIT]
```

A commit of a working copy that has a current change writes a version of the change and a point, in
the transaction of its check-ins. `gos v change start task:ID` and `gos v change new` set the current
change of a working copy, and `gos v change done` clears it. `--change CHANGE` names another change by
its key or a prefix of one, and `--change task:ID` names the live change of a task. The option also
takes the form `--change=VALUE`. With no current change and no option, the commit writes no version
and no point.

The change must have the native history of this repository as its source. A change of a Git
repository gets its versions from [`change bind`](#bind-a-git-commit-to-a-change).

The commit writes two private records on the change:

- **A version** names the check-in of the code that the commit wrote, with its one parent. A commit
  that writes no check-in of the code, such as `--compartment NAME` or a commit of the working files of
  compartments only, writes no version.
- **A point** names the version and the check-in of the code. It names each check-in C that the commit
  wrote or took in, and the C that the working copy shows of each other compartment. It names the state
  of each task that the change is planned for. With no version, the point names the check-in of the code that the
  working copy is at, unless it is the empty check-in of `gos v init`.

The version and the point are private, even when the check-in is public, so a clone gets the check-in
and nothing of the change. After the lines of the check-ins, the commit prints the point and its
members:

```text
$ gos v commit -m "Greet the names"
Recorded shared check-in: 8531472b17ab25d3d8100e37bf76dd478d45eec79ea62dce47b3cd79c92694c9
Wrote point:3ffa728e5b of the change omwwprtsqswxzsurnkrzqoxrwmmypmqp, private:
  version native 8531472b17ab25d3d8100e37bf76dd478d45eec79ea62dce47b3cd79c92694c9
  checkin main 8531472b17ab25d3d8100e37bf76dd478d45eec79ea62dce47b3cd79c92694c9
  task zwukmlqvqvxxktswnkzmwzuusslxspxl
```

`--branch`, `--scope shared`, `--tag` and `--close` apply to the check-in of the code only. When
`--change` names a change with a done mark by its key, the change takes a new point, as with
`change bind`. `task:ID` names no done change. `-n` or `--dry-run` writes nothing, and prints each
member that the point would hold. A commit with nothing to record exits 1 and writes no point.

`change show` prints a version of the native history as `native HASH`. `point:PREFIX` reads the code of the point, as the
section [read the work at a point](#read-the-work-at-a-point) says.

The commit refuses these with status 1, before any write:

- `--change` with no value, given twice, of no change, of two or more changes, or of a task with no
  live change in the native history
- a change of a Git repository
- `task:ID` of a change that `change done` marked in the meantime

## Read the work at a point

```sh
gos v change show --at git:OID|checkin:HASH|task:ID|PREFIX [--repository REPO]
gos v cat -r point:PREFIX [--compartment NAME] --path PATH
gos v diff --from point:PREFIX [--to VERSION] [--compartment NAME]
gos v update point:PREFIX [--compartment NAME]
gos v checkout point:PREFIX [--compartment NAME]
```

A point that [`change bind`](#bind-a-git-commit-to-a-change) writes names one Git commit, the check-in C
of each compartment that the working copy showed, and the state of each task. A point that
[`gos v commit`](#commit-the-code-with-its-change) writes names the check-in of the code that the commit
wrote, its version, and the check-in C of each compartment. A point that
[`change link`](#link-a-point-by-hand) writes may name any number of versions and check-ins, including
check-ins of the code. The commands of this section lead from one member of a point to the others. They
read the working files of the code and of the compartments at the check-ins of the point.

`change show --at REF` prints each point that names REF, with every member. REF is one of these:

- `git:OID`, a Git commit, by its full ID or a prefix of 4 to 64 hex digits
- `checkin:HASH`, a check-in, by its full hash or a prefix of 4 to 64 hex digits. It is a check-in C,
  or a check-in of the code of a point
- `task:ID`, a task, by its ID or a prefix of it that names one task
- a bare prefix of 4 to 64 hex digits, of a Git commit or of a check-in

The code of a point is each check-in of the code that it names as a member. A point may name no such
member, such as a point of `change link --version HASH`. Its code is then the check-in of each version
of the native history that it names. `checkin:HASH`, a bare prefix, `point:PREFIX` and `gos i task list
--branch NAME` read the code of a point by this one rule.

A prefix must name one Git commit or one check-in that a point names. `git:` finds only a version of a
Git repository, and not a version of the native history. `change show` refuses a bare prefix
that matches both a Git commit and a check-in, and its message gives both prefixed forms. The first
line of the output is `at:` and REF in full. The points follow, in the order of their writes, each with
its change:

```text
$ gos v change show --at 216a019
at: git:216a019891cbcc2ea2a27f346a7a82f4db697276
point:06cbbd6dd4 change yuvnuuzqrwkxmmtvvsxxzmsznpussmmp
  version git 216a019891cbcc2ea2a27f346a7a82f4db697276
  checkin agent c57821d77baddb1f1d0742fdeeeb229a0d2909c0963a57da46293b0baaee7223
  task mmnopsuuronuktytutqttttylmspwvkp
```

A check-in whose working file `gos v purge` removed gets the line `unavailable: PATH, purged on DATE`
below it. So does a version of the native history that is the code of its point. A check-in whose
bytes the SQLite file lacks gets the line `unavailable: the SQLite file no longer holds the check-in
HASH`. The command reads the points in one snapshot, and writes nothing. With `--repository`, it reads
that SQLite file with no working copy, so a copy of the SQLite file alone gives the same output. `--at`
takes no CHANGE and no `--path`.

The version name `point:PREFIX` names one point. PREFIX is 10 to 64 hex digits of its address, as
`change show` prints it. The digits may be in either letter case, and the word `point:` is in lower
case.

`cat` and `diff` with a point read each part that the point names. They read the code at the one
check-in of the code of the point, and each compartment at its check-in C. A point of `change bind`
names no check-in of the code, because its version is a Git commit. So with such a point they read only
its compartments:

```text
$ gos v cat -r point:06cbbd6dd4 --path .agents/plan.md
plan one
```

A point whose code holds two or more check-ins names no one version of the code. A point of two
versions of the native history is an example. To read one of them, give `-r HASH`. Without
`--compartment`, `cat` reads the code too, so it refuses such a point also for a path of a compartment.
With `--compartment NAME`, `cat` reads that path.

`--compartment NAME` selects one compartment of the point, and `--compartment main` the code. A diff of two versions covers the
compartments of each point. A compartment that one point does not name reads as no check-in on that
side. A captured path, below `.gossil/capture/`, reads as it was at the bind.

`update` and `checkout` with a point move one part to its check-in, as `--compartment NAME HASH` does.
With `--compartment main`, they move the code to the check-in of the code of the point. They leave the
other parts as they are. A point with one check-in, of the code or of a compartment, needs no option. A
point with two or more needs `--compartment NAME`, and `main` names the code. An edit of a working file that the move
changes stops the move, as the section [write one part](#write-one-part) says, and `gos v undo` takes an
`update` back.

`fork` starts at the one check-in of the code of a point. `revert`, `branch`, `tag` and `capture export` take no point. A new working copy shows a version of the
code, so `open` refuses a point and a task as its VERSION. It exits with status 1 before it registers
the working copy.

The commands with a point refuse these with status 1, and write nothing:

- a PREFIX of fewer than 10 or more than 64 hex digits, of no point, or of two points
- `--compartment main` when no point of the command names exactly one check-in of the code, or a
  compartment that no point of the command names. The message names each check-in of the code of the
  point, to give with `-r HASH`.
- a compartment of which the point names two or more check-ins. The message names each of them.
- a withdrawn point
- a point with no check-in, which a bind writes when no working copy held the bound path
- a point with two or more check-ins of the code, when the command reads the code
- for `update` and `checkout`, a point with two or more check-ins and no `--compartment`
- a check-in that the SQLite file no longer holds

`change show --at` exits 64 for a REF of another form. It exits 78 for a REF that no live point names,
or that matches two or more Git commits or check-ins. Each option of `change` also takes the form
`--NAME=VALUE`, such as `--commit=OID`.

## List the wikilinks of the working files

```sh
gos v links [--path PATH]... [-r|--revision VERSION] [--compartment NAME] [--markdown] [--json] [--repository REPO]
gos v links --private [--path PATH]... [-r|--revision VERSION] [--markdown] [--json]
gos v links task:ID|artifact:ID|change:ID ... [-r|--revision VERSION] [--json] [--repository REPO]
```

`gos v links` finds each wikilink of the Markdown working files of a working copy, or of the text of a
task, an artifact or a change. It says what each link names in the SQLite file. A wikilink is text such
as `[[agent:.agents/plan.md#Next steps|the plan]]`, as the [wikilink guide](wikilink.md) gives it. The command reads the working files of the code and of each
native compartment that the working copy shows. It reads them in one read snapshot. It takes no write
lock, and writes no row and no artifact.

Each row of the output names the working file, and the line number and the column of the link in
it. Then it gives the link as written, and what the link names:

```text
$ gos v links --path docs/design.md
docs/design.md:1:28 [[agent:.agents/plan.md|the agent's plan]] -> agent .agents/plan.md at 8d41c07e2b (private)
docs/design.md:2:13 [[task:lpswkmnopqrstuvwxyzklmnopqrstuvw]] -> task "Parser" open (private)
docs/design.md:2:73 [[checkin:3f9a01c2d4e5]] -> checkin 3f9a01c2d4 main trunk (public)
```

A row names a working file of a compartment with its compartment, as `agent:.agents/plan.md`. A row gives
the first 10 digits of a hash, and `--json` gives each hash in full.

Each row of the text output escapes each control character. So the text of a working file or a task
cannot send an escape sequence to the terminal. A line feed, a carriage return and a tab print as
`\n`, `\r` and `\t`. Each other control character, U+0000 to U+001F and U+007F to U+009F, prints as
`\u{HEX}`, such as `\u{1b}` for an escape. Each bidirectional control prints as `\u{HEX}` too, because
it would reorder the row on the screen. The bidirectional controls are U+061C, U+200E, U+200F, U+202A to
U+202E and U+2066 to U+2069.

The rule covers the whole row, which holds the link as written, the label, a path, a title and the words
of a refusal. `--json` gives the exact text. JSON escapes only U+0000 to U+001F. So read `--json`
with a JSON reader, and not on a terminal.

A path of the code takes the privacy of the check-in that the command read it at. A path of a
compartment is always private (WKL-11). So `private` means that the check-in, the task or the other
target is private, though a public check-in may hold the same bytes. `public` means that a clone can hold the target.

### The sources

- With no `--path`, the command reads each Markdown working file, whose name ends in `.md` or
  `.markdown` in any letter case.
- `--path PATH` names a working file or a folder, relative to the current folder. A folder names each
  Markdown working file below it, and `.` names the current folder.
- `--markdown` reads a named working file of any name as Markdown, and with a folder each working file
  below it.
- `--compartment NAME` reads only the working files of one part, the code or one native compartment.
  `main` names the code. The option limits only the sources, and a link still resolves in every
  part.

With no `-r`, the command reads each working file on disk, with its unsaved edits. With `-r VERSION`, it
reads the working files of that version. VERSION takes each name that `gos v cat` takes, `point:PREFIX`
and the hash of a check-in C included. With no `-r`, a captured path and a working file that
`gos v purge` removed are no source. At `-r VERSION`, each of them is a source. A purged working file then
gives the row of a source that cannot be read, so the command exits 1.

A source that the command cannot read gives one row, `PATH: cannot read: REASON`. Among the reasons are
these:

- a working file that is missing, is not a regular working file or cannot be opened
- a working file that is not UTF-8 text, or is larger than the ceiling of one artifact
- at `-r VERSION`, a working file that a purge removed from the version

A `--path` that names no Markdown working file of the parts gives such a row too. So does a named
working file that is not Markdown, with no `--markdown`. The command still reads each other source.

### The text of a task, an artifact or a change

`gos v links task:ID` reads the title and the description of a task. `artifact:ID` and `change:ID` read
the title and the body of an artifact, so `change:ID` reads the description that `gos v change describe`
wrote. ID is a full ID or a unique prefix of one, by the rules of the target of the same kind. The
command takes several such sources, and reads them in the order given. It takes no `--path`,
`--compartment`, `--markdown` or `--private` beside them, and exits 64 when one is given.

The row of a link names the source with its full ID, as `task:ID:LINE:COLUMN`. The title is line 1 of
the text, and the description or the body starts at line 2. Each is a Markdown text of its own, so a
block of the description never joins the title. The byte offset counts the title and one line feed
before the description. A source whose ID names no target, or two or more, gives the row
`task:ID: cannot read: REASON`, and the command reads the next source.

A path link of such a text resolves in the working copy where the command runs, at the version of the
working copy, or at `-r VERSION`. A task is on no branch, so one link can give other bytes in a working
copy on another branch. The command refuses a relative path, such as `[[./x.md]]`, because a task has
no folder.

With `--repository` and no working copy, the command refuses each path link by name, also with `-r`,
and resolves each other link. It then does not read `-r`. Over a Git worktree, the command also refuses
each path link by name and resolves each other link, because this build reads no path there (WKL-13 of
the wikilinks amendment).

```text
$ gos v links task:lpsw
task:lpswkmnopqrstuvwxyzklmnopqrstuvw:2:8 [[agent:.agents/plan.md]] -> agent .agents/plan.md at 8d41c07e2b (private)
```

### The check before a public commit

`gos v links --private` reads the Markdown working files of the code, in the working copy or at `-r
VERSION`. It lists these links, in the form of the rows above, and prints no other link:

- each link whose target is private
- each refused link
- each link whose body is shorter than the full ID or hash of its target

It also lists each source that it cannot read. It exits 1 when it lists a link or a source, and 0 when it
lists none. So a user or a hook runs it before a commit on `trunk`, with no `-r`, because the commit
records the working files on disk. Before a land, run `gos v links --private -r BRANCH`. A land publishes
the tree of the tip of BRANCH, and not the working files. So with no `-r`, an unsaved edit or a working
copy behind the tip can hide a link from the check.

For the working file `docs/design.md` above, the check gives these rows:

```text
$ gos v links --private
docs/design.md:1:28 [[agent:.agents/plan.md|the agent's plan]] -> agent .agents/plan.md at 8d41c07e2b (private)
docs/design.md:2:13 [[task:lpswkmnopqrstuvwxyzklmnopqrstuvw]] -> task "Parser" open (private)
docs/design.md:2:73 [[checkin:3f9a01c2d4e5]] -> checkin 3f9a01c2d4 main trunk (public), a prefix of 12 digits
```

A row of a short body ends in `, a prefix of N digits` for a check-in or a point, and `, a prefix of N
letters` for a task, an artifact or a change. `--json` gives the length in the field `short` of each row.

A path of the code counts as public when the tree that the check reads holds it. The same commit or land
publishes the path with the source. At `-r VERSION` that tree is the tree of the version. With no `-r`,
it is the tracked set of the working copy, with each pending add and without each path that `gos v rm`
marked. So on a private branch the check does not list `[[src/a.rs]]`, and `-r BRANCH` can exit 0 before
a land. The check lists a path of the code that the tree lacks as refused.

The check takes `--path`, `-r`, `--markdown` and `--json` as `gos v links` takes them. A folder names
only the working files of the code below it. No compartment and no task is public, so the check exits 64
for `--compartment` and for a source `task:ID`, `artifact:ID` or `change:ID`. It also exits 64 for a
`--path` of a working file of a compartment. It exits 69 over a Git worktree and with `--repository` and
no working copy, as the other path forms do.

The check is a help, and no guard. It sees only the links that `gos v links` sees. So it sees no link in
a code span, a code block or an HTML comment. It also sees no link in a working file that is not
Markdown, or in the comment of a commit.

A commit and a land read no link. Plain text such as `see the plan in .agents/plan.md of agent` names
the same things with no `[[`. The check writes nothing, and a link grants no access.

At `-r VERSION`, the SQLite file may no longer hold the bytes of a working file of the version. Then the
command stops with exit 1 and prints no row, as `gos v cat -r VERSION` stops. A stock `fossil
test-content-erase` leaves such a working file.

### The targets

A path with no prefix starts at the root of the working copy. A path that starts with `./` or `../` is
relative to the folder of the working file that holds the link. A path resolves when exactly one part
holds it, the code or one compartment. `main:` names the code, and the name of a native compartment
names that compartment. Two parts that hold one path give a refusal that lists both prefixed forms. A
path that no part holds, and that a pattern of a compartment claims, gives a refusal that names the
pattern.

With no `-r`, a path resolves in the working copy. A pending add counts, and a path that `gos v rm`
marked does not. Each compartment resolves at the check-in C that the working copy shows, so a working
copy that is behind gives the C that it shows. A pending add is private, because no check-in holds it.
A folder that holds only pending adds is private too.

With `-r VERSION`, each part resolves at the version. The code resolves at the check-in of the code of
the version. Each compartment resolves at the paired C of the version, also when the version is the
head. So two working copies give the same answer for one version that a hash names. `-r current` gives
the paired C of the head. But `gos v cat -r current` gives the C that the working copy shows.

A path that a purge removed from the version resolves, with `purged on DATE`. A folder resolves as a
folder. A captured path, below `.gossil/capture/`, resolves as captured.

The other targets are these:

- `task:ID`, a task by its ID or a prefix of it
- `artifact:ID`, a Gest artifact, such as a change or a compartment
- `change:KEY`, a change by its key or a prefix of it
- `checkin:HASH`, a check-in by 10 to 64 hex digits
- `point:PREFIX`, a live point by 10 to 64 hex digits of its address

A prefix that matches two or more targets is refused, and the refusal lists up to eight of them in full. A full ID
or hash in a stored text keeps its meaning when the SQLite file gains more targets later. A withdrawn
point is refused. A check-in whose working file a purge removed gets `unavailable: PATH, purged on DATE`.
A check-in whose bytes the SQLite file lacks is refused with `unavailable: the SQLite file no longer
holds the check-in HASH`. `git:OID` is refused, because a link to a Git commit is planned for a later
build.

A kind word is one of the prefixes `task`, `artifact`, `change`, `checkin`, `point` and `git`. The
command refuses each other prefix that is not `main` and names no native compartment. So
`[[https://example.org]]` is refused. The refusal lists each prefix that a link may take. The list leaves
out a name of a compartment that an older build took with the syntax of a link, such as `a:b`, because
no link can spell it. The command does not
check the anchor of a link, and a row of a link with an anchor ends in `, anchor "TEXT" unchecked`.

### JSON

`--json` prints one JSON object on each row of output, for each link. Its fields are `source`, `part`,
`line`, `column`, `offset`, `written`, `kind`, `target`, `label`, `anchor`, `anchor_checked`, `short`,
`resolved` and `refusal`. `part` names the part of the source, `main` for the code, and is `null` for a
`--path` that names no source. A pending add has no `checkin`.

`resolved` is `null` for a refused link, and `refusal` holds its `reason` and its `candidates`. `short`
is the length of a short body, or `null`. A source that the command cannot read gives one object with
its `refusal`, and no link. The source of a task, an artifact or a change has the `source` `task:ID`,
`artifact:ID` or `change:ID`, and the `part` `null`.

### Exit status

The command exits 0 when every link resolves. It exits 1 when a link is refused or a source cannot be
read, after it prints each row. With `--private` it exits 1 when it lists a link or a source. It exits 64
for a usage error and 78 for a SQLite file that admission refuses.

A path form exits 69 at a working copy whose root holds `.git`, because this build reads no path link
over a Git worktree. It also exits 69 with `--repository` and no working copy, and for a VERSION that is
a check-in C written over a Git worktree. Such a C names no check-in of the code. The command reads a
source `task:ID`, `artifact:ID` or `change:ID` in both places, and refuses its path links by name.

When `gos v verify` refuses the state of the compartments of the working copy, the command reads nothing
and exits 1, because it would answer for the code alone. It does the same with `-r VERSION`.

## Planned commands

Broader version-control commands are planned. Neither `gossil` nor `gos`
accepts them, and each fails with status 2, as the [help section](#get-help)
says. This build recognises the Gest commands other than `init`, `task create`, `task list` and
`task show`, and refuses them with status 69, as the
[issue section](#issue-commands) says. The short names above apply to each command of
this build. They are initialization, the three delta diagnostics, the glob diagnostic, native open and
close, add/rm/forget/status, commit, update, checkout/co, revert, undo, redo, cat, diff, branch, info,
timeline/log, verify, backup, lock, unlock, source, compartment, change, purge, capture and links. Rename, sync,
the post-rewrite hook and the other Gest record associations remain unsupported.

## Read recorded ancestry

Run from the registered checkout root or a descendant after `vcs open` has
published a complete matching locator:

```sh
just gossil vcs timeline --repository REPO --checkout ID
just gossil v log --checkout ID --repository REPO -n 50 --offset 20
```

Replace `REPO` and `ID` with the existing database and exact checkout identity.
Both selectors are optional, each at most once, with separate values in any order.
Each one left out comes from the locator of the current folder.

Repository text is bounded to 4096 UTF-8 bytes and checkout text to 1024 bytes.
Empty values, NUL, invalid UTF-8, duplicate or unknown options, positional
arguments and `--name=value` forms other than `--compartment=NAME` fail. The one filter is `--compartment NAME`.
In a working copy with no Git, `-r VERSION` goes with `--compartment NAME`, and the timeline exits 69
when `-r` comes without it. There are no other revision selectors and no `--json` option. By default the output is newline-delimited JSON (NDJSON), with
one object per line, for a program to read.

`--format text` prints the same page for a person, in the form of
`fossil timeline`. A line `=== YYYY-MM-DD ===` starts each day, and each check-in
gives its time, the first 10 letters of its hash, `*PRIVATE*` for a private
check-in, its comment, its user and its tags. A check-in of a compartment adds
` compartment: NAME code: HASH` after its tags. HASH is the first 10 letters of the check-in of the code
that it names. Here both check-ins are of the code:

```text
=== 2026-12-01 ===
09:01:00 [e2cc946612] *PRIVATE* Plan the greeting script (user: me tags: plans)
09:00:00 [71da2f1854] initial empty check-in (user: me tags: trunk)
```

`--format json` gives the default. The text form may change in a later release, so
read the JSON in a script.

The output is one page of the ancestry, newest first. These options choose the
page, as they do in `fossil timeline`:

| Option | Meaning |
|---|---|
| `-n N` or `--limit N` | Print at most N entries. A negative N prints at most -N lines, and each entry is one line, so it prints -N entries. 0 prints every entry. |
| `--offset P` | Skip the newest P entries. |

Without `--limit`, the command prints 20 entries. The Gossil specification
names no default, so Gossil uses the default of Fossil 2.29, which is 20 lines. Each value
is a decimal integer. `--limit` takes an optional `-`, and `--offset` takes no
sign. Each option can appear at most once. A bad value exits 1 with
`timeline --limit requires an integer` or
`timeline --offset requires a nonnegative integer`.

To get the next page, add the page size to `--offset`. For example,
`-n 20 --offset 20` prints entries 21 to 40. `--limit 0` prints the whole chain.
An offset past the shared root prints nothing and exits 0.

Versions up to 0.17.0 printed the whole chain by default. A script that needs
the whole chain now passes `--limit 0`.

The eight forms are `gossil vcs timeline`, `gossil vcs log`, `gossil v timeline`,
`gossil v log`, `gos vcs timeline`, `gos vcs log`, `gos v timeline` and `gos v log`.
They emit identical bytes for the same admitted history and options. Standalone
`--help` or `-h` after either command prints usage and exits 0 without opening
storage. Help combined with selectors fails.

Each compact JSON object has the keys `hash`, `date`, `actor`, `comment`,
`private`, `branch`, `tags` and `compartment`, in exactly that order. A C adds the key `code` last. The first four values are
strings, and `private` is a boolean. `branch` is the branch of the check-in, from
the `branch` tag of Fossil, or `null` when it has none.

`tags` is an array of the branch and tag names of the check-in, the `sym-` tags
of Fossil, sorted by their bytes. `compartment` is `main` for a check-in of the code, and the name
of the compartment for a C. `code` is the full hash of the check-in of the code that the C names. Over
a Git worktree, it is the Git commit. `--compartment NAME` lists one part, as the section
[Read the code and the compartments](#read-the-code-and-the-compartments) says. `fossil timeline -F '%b %t'` prints the same
branch and names, and `just branch-oracle` compares them.

Every object ends with one LF, with no optional whitespace. Hashes are full native
identities. Strict UTF-8 conversion and standard JSON escaping preserve the exact
native date and decoded actor and comment, without normalization or date
reformatting.

The output lists each check-in once, those of every branch, newest
first by date. The newest
check-in comes first, even when an update moved the working copy to an older version.

The immutable shared root is the last entry. It has `private: false`, as each shared check-in does. A page prints the root only
when the page reaches it. Before the first commit, the root is the sole entry.

Opening uses existing-locator admission and publishes or repairs no locator.
The API then walks the manifests from the tip of each branch to the end of the
page, in its own transaction. It reads the skipped manifests too, because each
manifest names its parent. It refuses an event of the page whose user or comment
is not the U or C card of its manifest.

In a walk, the API counts the check-ins that Gossil wrote. It refuses the walk
when the count passes the sum of the generations of all checkouts, closed ones
included. A check-in that stock
Fossil added does not count. Each update adds 1 to a generation, and each commit
adds the count of check-ins that it writes, so the history can be shorter than
that sum. When the walk reaches
the shared root, the API also refuses a generation above 0 with no check-in, and
a working copy whose head is on no branch that the walk reads.

A manifest or event row past the end of the page is not read, so only
[`gos v verify`](#verify-a-repository) refuses one that is bad. Neither operation
reads working-file contents. Pending additions and
dirty or deleted working files do not change the recorded output. Missing
checkout, corrupt or unsupported state and exhausted bounds fail without a
partial page.

Opening admission, the API operation and serialization each have a separate
finite allowance. They do not form one aggregate budget for the whole invocation.

The API operation gives each manifest the parser ceilings of one artifact and
each row the ceilings of one row. It has no parser or content ceiling on the
whole chain. Fossil stores each manifest full or as a delta of the next newer
one. When the manifests are stored that way, the cost of a page follows its offset and limit, and not the
length of the history. A manifest that is a delta at the end of a long chain
costs one step for each link, as in Fossil.

A page reads one manifest at a time. It takes the facts of the check-in from the
manifest, and then drops the manifest and its parse. For a check-in that the page
skips, it keeps only the hash, about 100 bytes, which it uses to find a loop in
the chain. For each entry of the page, it keeps the hash, the date, the user and
the comment. So the memory of a page follows the largest manifest that it reads,
the entries that it prints and the count of check-ins that it skips.

An offset of 1,000,000 adds about 100 MB. No page refuses because an older
check-in has a large comment or manifest.

The content cache of [delta storage](native-storage.md#delta-storage) keeps a
copy of each manifest that the page reads, up to 256,000,000 bytes in all. It
keeps no artifact over 32,000,000 bytes. So a large `--offset` adds at most
the memory of that cache, and the hashes of the skipped check-ins, to the memory
of the page.

Versions up to 0.25.0 kept each manifest that the page walked, and the parse of
each. A page refused when its check-ins older than the newest one held more than
1 GiB together, with `this page would hold more than 1 GiB of check-in records in
memory; use a smaller --offset or --limit`. So a page refused when it reached an
older check-in whose manifest had more than about 250 MB.

Versions up to 0.17.0 parsed the whole chain under one ledger of 4,096 cards,
and refused with `recording native artifact validation` at about 455 one-file
check-ins, or 75 check-ins of 50 files.

For serialization, N counts the UTF-8 source bytes of the strings of a row. They are the hash once,
the date, the user, the comment, the branch, each tag and the name of the compartment. The checked worst-case bound of a row
adds `6*N` to the exact syntax overhead. That overhead is 102 bytes per private row or 103 per public
row, plus 3 bytes for each tag. It includes keys, quotes, punctuation, the boolean and LF.

The bound of each row must fit the total decoded ceiling of the CLI, 2^60 bytes, which no row
reaches. The sum of the bounds must fit the platform allocation limit.

The adapter reserves
space once before serializing the complete response.

The API records its result and completes its checked transaction before the
adapter prepares output. Stdout receives no bytes until complete preflight and
serialization succeed. Success exits 0. Failures exit 1 with a diagnostic and
retain the original cause. A repository at an older Gossil catalog exits 78. A stdout write failure can leave partial stdout.

The read preserves logical database state and working files. This contract makes
no claim that physical database bytes remain identical.

The command was first released in `v0.8.0`. The section
[qualification](development-plan.md#recorded-ancestry-cli-qualification) gives the
record of that release. Fossil's other
timeline options, such as a starting check-in, remain separate work.

## Verify a repository

Run the full proof of a repository, or the proof of one issue:

```sh
gos v verify --repository REPO
gos v verify --repository REPO --issue ID
```

The command takes `--repository` once and `--issue` at most once, in either order.
Each value must be UTF-8 text of 1 to 4096 bytes, without NUL. Any other value gives the exit status 1.
The four forms `gossil vcs verify`, `gossil v verify`, `gos vcs verify` and
`gos v verify` all run it. A lone `--help` or `-h` prints the usage line
`Usage: gossil vcs verify --repository REPO [--issue ID]`. The command changes no byte
of the repository.

Without `--issue`, the command first checks the repository as `open` does. It also
checks the shared root, the tables that must stay empty and, when the repository
has one, the checkout registration. Then it runs `PRAGMA integrity_check` of SQLite,
to check that each index matches its table. If the check fails, the command refuses
the repository with `repository index integrity failure`, exit 74.

The command then proves every stored artifact. It rebuilds
each delta outward from the full artifacts, so it applies each delta once. It refuses a
loop, a missing source, a wrong hash or size and a public artifact with a private
source. [Delta storage](native-storage.md#delta-storage) gives each refusal.

Then the command replays every check-in and every issue artifact. It
compares each native and typed table with that replay. Open and the other commands
do not. They check only the facts that each one reads, as
[check a repository](native-storage.md#check-a-repository) says.

Before the replay, the proof checks the rows `gossil-branch:NAME` against the
privacy of each branch, as the section
[the privacy of a branch](#the-privacy-of-a-branch) says. Each write runs the
same check.

The replay finds the `ticket` row of an issue by its ticket ID, and admits any
`tkt_id`, because Fossil's `ticket_rebuild` numbers the tickets again. It admits the
date of an `event` row within a millisecond of the D card. Fossil prints a date
into SQL with 17 digits, and SQLite keeps 16. The section
[public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds)
lists the stock commands that rewrite rows in place, and the two changes that only
`verify` sees.

In one run, the first step of the proof decodes and hashes each stored artifact
once. The replay then reads only the name and row of each file. The proof keeps nothing
from one run to the next.

The proof compares the rows of each check-in by their key as it walks the
history, and then drops the check-in. It counts the rows of each table that it
reads by key, and reads most other tables in pages. So its memory follows the largest artifact, and not the size of
the whole history. It also keeps the content cache of the chain reader, and a few
facts of each check-in and issue, such as its hash.
[The memory of the proof](native-storage.md#the-memory-of-the-proof) gives the
details, and the order in which the proof reports a defect.

On success the command prints one line and exits 0:

```text
verified: 1 check-ins, 4 issues, 15 tables compared
```

The first count gives the check-ins of every branch. It
leaves out the empty check-in of `vcs init` and each control artifact of
`branch close` or `branch reopen`. The second count gives the task and project
creations. The third count gives the table comparisons that passed. Each
comparison covers a whole table, so the third count does not grow with each new issue
or check-in.

After a purge, the proof admits each version that `g_purged` names, by the rules of
[how the proof admits a purge](#how-the-proof-admits-a-purge). When the wipe of a purge is
unfinished, the command prints the note that names `gos v purge --finish` and exits with 1, after
the rest of the proof passed. With `--issue`, the command prints the note too, and the wipe does not
change its exit status.

`--issue ID` takes a Gest ID or a prefix of one. Unlike `issue task show`, it does not prefer open
tasks. The prefix must match exactly one task or project in the `combined` scope, whatever its status.

The command proves one task or project from its own rows. The command replays the one
artifact of the issue and compares its `event`, `tagxref`, `ticket`, `ticketchng` and
typed rows with that replay. It replays no other artifact. For a task, it checks only
that a typed project row with its project ID exists. On success it prints
`verified issue ID: ticket K` and exits 0, where `K` is the ticket ID.

`--issue` checks only a subset of the repository. It proves the rows that belong to
the issue and that an index reaches. The rows are its artifact, ticket, change row, event, tag, tag row, private
mark, typed row and, for a task, its project. It does not claim that no other row in the repository
names the issue. Only `gos v verify` without `--issue` makes that claim.

The proof of one issue reads its rows by an index or a primary key. The one exception is a
scan of the ticket table to find the ticket of the ID.

The proof also checks that each table that the full proof keeps empty in every repository has no row, with one fixed
query per table. A repository with no checkout must also keep `unsent`, `filename`, `mlink`, `plink`,
`g_project_binding` and `g_checkout_project` empty. Only the full proof
checks those six whole tables. The proof of one issue does not
see a row that no index of the issue reaches, or a typed row in another scope. The full proof
refuses those rows.

The proof of one issue refuses a task whose project the repository does not hold, which
the full proof admits. See [the proof of one issue](issue-ticket.md#the-proof-of-one-issue).

The statuses follow CLI-05. A failed proof prints on stderr the fixed refusal of the
first check that fails, such as `stored issue rows differ from the ticket artifact`.
The command then exits with 74, the status of a database value that is not valid. An invalid prefix
exits with 64. A prefix that names no issue, or more than one, exits with 66, with
the messages of `issue task show`.

A usage error, a failed write to stdout or, without `--issue`, an unfinished wipe of a purge exits
with 1. A repository at an older Gossil catalog exits with 78.

The proof bounds each artifact and each row by the limits of the CLI. No
command sets a bound on the whole history. The time of the full proof grows with the
count of issues and check-ins. A stock `fossil rebuild` drops the Gossil tables,
and then the command exits with 78, as every command does.

## Remove a path from the private commits

Remove every version of a path from the private commits, print the record of the purges, or finish a
wipe that another process blocked:

```sh
gos v purge files PATH... [--branch NAME | --compartment NAME...] [--dry-run | --yes] [--repository REPO]
gos v purge list [--repository REPO]
gos v purge --finish [--repository REPO]
```

The four forms `gossil vcs purge`, `gossil v purge`, `gos vcs purge` and `gos v purge` all run the
command. Without `--repository`, it takes the repository of the working copy of the current folder.
Each PATH is a path from the root of the working copy, as `purge list` prints it, and not from the
current folder. A purge may name several paths.

`-n` is a short name of `--dry-run`. Each option but `--compartment` may appear once. `--dry-run` with
`--yes`, `--branch` with `--compartment`, and `files` with no PATH exit with 1 and print the usage
lines.

The design is slice 1 of the purge amendment of the specification, as the section "Purge" of the
compartment branches amendment changes it. Those pages give the reasons for each rule below, and the
forms of later slices.

### The commits that a purge takes

The history has parts. The code is one part, with `trunk` and each other branch of the code. Each private
compartment is a part of its own. In a working copy with no Git, its check-ins are on the private
branches `gossil-compartment/ID/BRANCH`, one for each branch of the code. Over a Git worktree they are
on the one branch `gossil-compartment/ID`. A purge of a compartment takes the path from each of its
branches.

A purge takes the private commits of the part that the options select:

- With no option, the commits that name a path must all be of one part, and the purge takes each
  private commit of that part that names it. When commits of two parts name a path, the purge refuses
  and names both parts. For example, a private branch of the code and the compartment `agent` can both
  name a path. A public commit counts as a commit of the code.
- `--compartment NAME` takes the check-ins of the compartment NAME, and `--compartment main` takes the
  private commits of the code. Give the option once for each part, such as
  `--compartment main --compartment agent`. `--compartment=NAME` works too. The name must match the
  name that `gos v compartment list` prints, letter case included. `issues`, a Git source, an unknown
  name and a name given twice exit with 1.
- `--branch NAME` takes the private commits of one branch of the code. It refuses the branch of a
  compartment, `gossil-compartment/ID`, and names `--compartment`.

`--branch NAME` and `--compartment main` purge the versions of the code, and keep each check-in of a
compartment that holds the same path.

A purge of the code refuses a path that a public commit names, because the bytes are public. A purge
of a compartment alone does not check the public commits of the code by path. It still refuses each
version whose bytes a public artifact holds, so it removes only bytes that no public commit has.

### What a purge removes and keeps

A purge keeps each commit, its hash, its comment, its user and its date. Each manifest still names the
path and the hash of each version. Only the bytes of each version go.

In one write transaction with the SQLite setting `secure_delete` on, `gos v purge files PATH --yes`
does these things:

1. It stores in full each kept artifact that was a delta of a removed version.
2. It deletes the blob of each version, with its rows in `delta`, in `private` and in
   `g_private_ledger`, the [private ledger](native-storage.md#the-private-ledger).
3. It sets `fid` and `pid` to 0 in each `mlink` row that named a removed version. A stock
   `fossil rebuild` of a shunned hash writes the same value.
4. It writes one row of Fossil's table `shun` for each removed hash, with the fixed comment
   `gossil purge`, and one row of `g_purged` with the hash, the path and the time.
5. It clears the saved undo state of each working copy that holds a removed version, by its row or by
   its bytes. It also clears the saved undo state of each working copy that would show again a commit
   that the purge took. A later `gos v undo` there prints `nothing to undo`. A saved state that names
   the path only at other bytes stays.

It prints one block for each path. The block names each removed version and each private commit that
keeps its hash. After the count of the commits, the first line names each compartment that the purge
took the path from, such as `of the compartment agent` or `of the code and the compartment agent`. A
purge of the code alone names no part. The last line of the block says that each backup made before
the purge still holds the bytes:

```text
purge token.txt: removed 1 versions from 1 private commits, which keep their hashes
  version e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646
  commit  9b7c388675ee6119f3ba2f517bf8da805006b90461032e59b442afa3829b282b
Each backup made before the purge still holds these bytes; gos v purge does not reach it.
```

Without `--yes`, the command prints the same block with `would remove`, and changes no byte of the
SQLite file. `--dry-run` then exits with 0. A purge with neither flag exits with 1, and adds a line
on stderr that names `--yes` and `--dry-run`. So an agent must ask for the purge on purpose. A purge
has no undo. Only a backup brings the bytes back.

### After a purge

`gos v cat` of the path at a commit that the purge kept prints `PATH: purged on DATE` on stderr, and
exits with 1. Each other path of the commit reads as before. `gos v update` and `gos v checkout` to a
commit of the code that holds the path refuse before any write. The refusal names the path and the
date of the purge.

`gos v diff -r V` and `gos v diff --from V --to W` print `PATH: purged on DATE` on standard output, and
exit with 0. The line takes the place of each other line of the path, such as `DELETED` or the lines
of its changes. With `--to`, the diff prints the line for a purge of V or of W, and one line when both
are purged on one date. A path with the same bytes in V and W prints nothing. With `-r V`, a pending add
of the path prints `ADDED` and no line of the purge.

A check-in of a compartment whose working file the purge removed stays fit to show. So a move to old
code goes on, also when the notes of that code held the path. `gos v update`, `gos v checkout`,
`gos v open` and a take-in move each compartment as before, and write no working file of the purged
path. The working copy then shows that check-in, with no row of the path. `gos v status` names the path under the
compartment, with the date of the purge:

```text
Compartment agent at check-in HASH:
R	".claude/keep.md"
.claude/notes.md: purged on 2026-12-18 06:24:08
```

Each read of the bytes of the path names the purge with `PATH: purged on DATE`, as `cat` does. So
`gos v cat --path PATH` with no `-r` prints `PATH: purged on DATE`.
`gos v revert -r VERSION --path PATH` of a tracked working file refuses with `PATH: purged on DATE` when the purge removed PATH from
VERSION. In Gossil alone the same refusal holds for the notes of VERSION. A revert of the whole working copy
keeps such a working file as it is, and prints `KEPT     PATH: purged on DATE` for it.

A plain `gos v diff` says nothing of the path, which the working copy does not track.
`gos v change link` takes such a check-in as a member of a point, as a commit point and `gos v change bind` do.

The next commit of that compartment writes a check-in without the path. A new working file at the path
is a new file. `gos v add` tracks it, and a commit records it, unless it holds the purged bytes. Over a
Git worktree, `update --compartment NAME HASH` and `checkout --compartment NAME HASH` to such a check-in
go on in the same way.

A commit of the same bytes is refused. The message names the path and the date of the purge, and asks
to change the working file or remove it. A stock pull from a copy made before the purge does not bring
the bytes back, because Fossil does not receive a shunned hash.

`gos v purge list` is a read command, as `status` is. It prints one line of output for each removed version,
with its hash, the time of the purge in UTC and its path:

```text
e4dc5c634ead571b11cca5e1daa38b69b919788635426b640753958bc1de8646 2026-12-09 14:04:39 token.txt
```

### Refusals of a purge

The purge refuses each case below before any effect, exits with 1 and names the cause. A dry run
refuses the same cases:

| Case | Message starts with |
|---|---|
| No private commit names the path, or none of the branch of `--branch` or of the parts of `--compartment` | `purge refuses: no private commit` |
| Commits of two parts name the path, and no option names a part | `purge refuses: commits of more than one part name PATH` |
| `--compartment` names `issues`, a Git source, no compartment, or a name twice | `purge --compartment:` |
| `--branch` names the branch of a compartment | `purge refuses --branch NAME: it is the branch of a compartment` |
| Every version in the selected commits is empty or purged already | `purge refuses: no version of PATH in the selected commits holds bytes to purge; each one is empty or already purged, as gos v purge list shows` |
| The tip of a branch of the code still holds the path | `purge refuses: the tip HASH of the branch NAME still holds PATH` |
| A public commit names the path, or a version is a public artifact | `purge refuses: the bytes are public` |
| An unversioned file of `fossil uv add` holds a version | `purge refuses: the bytes are public, because the unversioned file NAME holds the version` |
| Another path of a kept commit has the same bytes | `purge refuses: the bytes of PATH at HASH are also the file` |
| The same bytes are another artifact, such as a check-in or a tag | `purge refuses: the bytes of PATH at HASH are also another artifact` |
| The code of a working copy is at a commit that the purge takes, a working copy tracks a removed version, or it has a pending add of the path in a part that the purge takes | `purge refuses: a working copy still shows PATH` |
| An update journal is open in a working copy | `purge refuses: an update journal is open in the working copy ID` |
| A kept artifact is a delta of a removed version, and is too large to store in full | `purge refuses: a kept artifact is too large to store in full` |

For the tip of a branch of the code, remove the path with `gos v rm --path PATH`, delete the working
file and commit. The tip of a branch of a compartment may still hold the path. A working copy that
tracks the path, or has a pending add of it, blocks the purge, as the table says.

For bytes that two paths share, name both paths in one purge. When the other path is in another
part, also give `--compartment` for each part. The message names the part.

A purge writes only in its own working copy, so it does not move another one. The message about a
working copy lists each one with the command to run there:

- `gos v update`, or `gos v rm --path PATH` with a commit, for a working copy that tracks a removed
  version of a working file of the compartment NAME:
  - When the working copy is behind, and the check-in of NAME that `gos v update` takes in lacks the
    path, run `gos v update` in its folder. The update deletes the working file of the path. When the
    update changes a working file that the working copy also changed or removed, it refuses. In that
    case, copy each such edit out of the working copy, then run `gos v revert --path PATH` there and the
    update again. The update replaces the saved state of the revert, so `gos v undo` cannot bring the
    edit back, and the message says so.
  - Otherwise remove the path there with `gos v rm --path PATH` and a commit, and delete the working
    file. `gos v rm` keeps the working file, and a pattern of the compartment still matches it, so a
    later `gos v add` would track it again. In a working copy with no Git, a commit of the notes alone
    needs the open leaf of its branch, or `gos v commit --branch NAME`.
- `gos v update` in its folder, for a working copy whose code is at a commit that the purge takes.
- `gos v rm --path PATH` in its folder, for a pending add of the path. The remove keeps the working
  file.
- `gos v close` of that working copy, with the reason, for a working copy that tracks a removed
  version and keeps its compartment at an older check-in. The check-in that it should show holds a path
  that this working copy tracks as code. So an update does not move the compartment there, as
  [Commit the working files of a compartment](#commit-the-working-files-of-a-compartment) says.
- `gos v close --force`, for a working copy whose folder is gone.

An update replaces the saved undo state of its working copy, such as the state of a revert. When a
working copy that must update has a saved state, the message says so. Run `gos v undo` there first
when you want that state back.

A purge goes on when a working copy tracks the path with other bytes, in a part that the purge does
not take. It also goes on when a working copy shows a check-in of a compartment that holds the path,
and tracks no row of it.

This slice purges only private commits. A path of `trunk` or of another shared branch is refused, before
and after a push. It removes a path from the check-ins of a compartment, and keeps each check-in. It
cannot remove every check-in of a compartment, as `fossil purge checkins` does.

### The wipe of free pages and the write-ahead log

`secure_delete` overwrites each page that the purge frees. After the commit, the purge runs `VACUUM`,
which writes each page of the SQLite file again, and then `PRAGMA wal_checkpoint(TRUNCATE)`, which
empties the write-ahead log. The `VACUUM` needs free disk space of about the size of the SQLite file.

A read of another process, such as `gos v timeline`, blocks the checkpoint. The purge then waits for the
busy timeout of 15,000 ms. When the write-ahead log still holds frames, the purge has removed the
bytes from the live rows, but it prints this line on stderr and exits with 1:

```text
purged, but the WAL still holds old pages; close the other gos processes and run gos v purge --finish
```

It also leaves the row `gossil-purge-unwiped` in Fossil's table `config`. While the row is there,
each command that opens the SQLite file follows these rules:

- Each write command, such as `commit`, `lock`, `close` or `issue task create`, first
  tries the wipe again. The checkpoint and the `VACUUM` of that retry do not wait for another
  process. When the wipe completes, the command deletes the row and prints nothing about it. The
  delete of the row waits for the write lock, as each write does.
- Each command that only reads changes nothing. It prints a note on stderr that names
  `gos v purge --finish`, and goes on. Such commands are `status`, `purge list`, `backup` and
  `verify --issue`, for example. Each dry run or plan, such as `commit -n` or a purge without `--yes`,
  does the same.
- `gos v user default` opens the SQLite file for writes, even without a name, so it counts as a
  write here.
- When another process still blocks the retry of a write, the write prints the same note, and goes on.
  A retry that fails on an error of the disk, such as a `VACUUM` on a full disk, prints its cause.
- `gos v verify`, without `--issue`, prints the note and exits with 1, after the rest of the proof
  passed.
- A restore with `gos v backup --restore` keeps the row of the SQLite file that it replaces,
  because the write-ahead log of that SQLite file can still hold purged bytes. A backup made during
  an unfinished wipe holds the row too, and the restore keeps it. When the restored SQLite file
  holds the row, the restore then tries the wipe, as each write does. A restore over an existing
  SQLite file gives the row a new value, so a wipe that read the row before the restore does not
  delete it.
- The row stays until a wipe completes. `gos v purge --finish` completes it, and so do the retry
  of a write command and the wipe of a later purge.
- Each purge gives the row a new value. A wipe reads the value before it starts, and deletes the
  row only when the row still holds that value. A purge that commits during the wipe can leave its
  bytes in the WAL, so the row stays. The command that ran the wipe then reports a blocked wipe.

`init` and the `test-` commands open no existing SQLite file, so these rules do not apply to them.

Close the other processes, then run `gos v purge --finish`. It prints
`the wipe of the purge is finished; the WAL is empty`, deletes the row and exits with 0. When a reader
still blocks the wipe, or a purge commits during the wipe, it says so and exits with 1. With no
unfinished wipe, it prints `no wipe of a purge is unfinished` and exits with 0.

### What a purge cannot reach

- A backup made before the purge, a `.before-restore-TIME` copy of a restore, another computer and a
  clone made with `--private` keep their copies. A restore of an older backup brings the bytes back,
  with no record of the purge.
- The hash of each version stays in the manifests and in `purge list`. A person who guesses the whole
  content of a short working file can check the guess against the hash. So change a secret in any case.
- A purge removes no text of a check-in comment, of a task or of a path name.
- A purge writes one row of Fossil's table `shun` for each removed version, with its hash and the
  fixed comment `gossil purge`. A `fossil clone`, a `fossil configuration push all` and a `fossil
  configuration pull shun` copy these rows, so a public clone gets each purged hash. The comment names
  no path, because a path name can itself be a secret. The path stays only in `g_purged`, which no
  stock command sends.
- The wipe stops at the SQLite file and its write-ahead log. A snapshot of the file system, an old
  block of a disk, the history of a shell and the transcript of an agent can still hold the bytes.

### How the proof admits a purge

The proof of `gos v verify` admits a purged history by the rules below. Each write also checks the
rows of `g_purged` and `shun`, and the state of each working copy, by the first two and the fifth rule:

- Each `g_purged` row names a hash with no row in `blob`, so no blob and no phantom, and with a row in
  `shun`.
- Each `shun` row has a `g_purged` row. A row that the stock page `/shun` adds is refused, and so is a
  lost `g_purged` row.
- A manifest may name a hash with no blob only when a `g_purged` row names that hash with the same
  path. A blob that `fossil purge` or `fossil test-content-erase` removed is still refused.
- Each `mlink` row of a purged version has `fid` 0, as a stock rebuild writes it.
- No state of a working copy, such as `g_vfile`, the update journal or the saved undo state, names a
  purged hash.
- No working copy has its code at a commit from which a purge removed a version. A working copy may
  show such a check-in of a compartment, with no row of the purged path.
- No public commit names a purged hash.

A stock `fossil rebuild` keeps the `shun` rows and drops the `g_` tables, and then each command exits
with 78, as after each stock rebuild. `just purge-oracle` checks the stock reads, a stock rebuild of a
copy, a stock pull from an old copy and a stock `fossil purge artifacts` of another blob, with the
pinned Fossil. It also purges a path of a compartment, and checks a stock rebuild of a copy, a stock
open at the tip of the compartment, both clone forms, `FILE` and `file://`, and a push to a stock
clone. None of them holds the bytes, the path or a check-in of the compartment.

### Exit statuses of purge

A purge, a dry run, `purge list` and a finished wipe exit with 0. A plan without `--yes` or
`--dry-run`, a refusal, a usage error and a wipe that a reader blocked exit with 1. A repository at an
older Gossil catalog, or one that lost its Gossil tables, exits with 78. After a lock that stays held
for 15 seconds, the command runs once more, as the section
[exit status and errors](#exit-status-and-errors) says.

## Back up and restore a repository

Copy the repository into a backup file, write a backup back over the repository, or check the working
files after a restore and clear its guard:

```sh
gos v backup --repository REPO [--overwrite] FILE|DIRECTORY
gos v backup --repository REPO --restore BACKUP
gos v backup --repository REPO --restore-done [--yes]
```

The four forms `gossil vcs backup`, `gossil v backup`, `gos vcs backup` and `gos v backup` all run
the command. A lone `--help` or `-h` prints the three usage lines. Each option may appear once, in any order.
`--restore` takes no `FILE` and no `--overwrite`. `--restore-done` takes no `FILE`, no `--restore` and
no `--overwrite`, and only `--restore-done` takes `--yes`. Any other form exits with 1 and prints the
usage lines.

Keep a backup where only you can read it. It holds all private data, which is every private file,
private check-in, private tag and task of the repository, as the repository does. Do not push it, serve
it, put it in a shared folder or attach it to a message. The command writes the file with the mode
`0600`, so that only its owner can read it. Each backup also prints a warning about the private data.

### Make a backup

The command makes the copy that `fossil backup` makes, with the SQL command `VACUUM INTO` of SQLite.
SQLite reads one snapshot of the repository for the copy. So a commit of another process can run at
the same time, and the copy holds each commit before the snapshot and none after it. A plain `cp` of
the file while another process writes can give a torn copy, which mixes two states of the file.

First the command checks the repository as each command that opens it does. It exits with 78 for a
file that lost its Gossil tables, and for a file of an older catalog. If you may only read the repository file,
the command reads it as a read command does, and makes no `-wal` or `-shm` file beside it. If `FILE` is a folder, the backup
gets the name of the repository file in that folder, as in Fossil.

The command writes the copy to a new file in the folder of the target, and syncs it to the disk. It
checks the copy as it checked the repository. Only then does it give the copy its name with a hard
link. With `--overwrite`, a rename replaces the old backup. So a failure leaves no part of a backup
under the target name, and keeps the old backup. On success the command prints three lines:

```text
Backed up repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b to /home/me/backups/hello.gossil (790528 bytes)
The backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.
The backup holds a restore guard: a repository restored or copied from it writes nothing public until gos v backup --restore-done --yes clears the guard.
```

The copy holds the [restore guard](#the-restore-guard). So when you put a backup back in place of the
repository, by a restore, by `gos v backup --overwrite` or by `cp`, Gossil writes nothing public until
you check the working files.

The command refuses these targets with exit 1, and writes no file:

- **A file that exists.** Without `--overwrite` the message is
  `backup "FILE" already exists; add --overwrite to replace it`, in the words of Fossil.
- **The repository file itself, or its `-wal`, `-shm` or `-journal` file.** A hard link to the
  repository is refused too.
- **A folder that cannot be written.** The message starts with `unable to write backup`.
- **A backup with `--overwrite` of a repository that `gos v verify` refuses.** `--overwrite` runs
  the full proof of `gos v verify` first, because a stock change can add no artifact and still break
  the proof. The message starts with `gos v verify refuses the repository`. So `--overwrite` never
  replaces your last good backup with a file that Gossil refuses. A backup to a new file still works.
- **A target with a `-wal` or `-journal` file beside it.** The target may be a backup that a
  checkout uses as its repository, or one whose process crashed. SQLite would apply that log to the new backup, and
  corrupt it. Name another file.

A backup has the same size as the file that `fossil backup` writes. Stock Fossil reads a backup of an
unlocked repository, and `just backup-oracle` checks the size and the read with the pinned Fossil. A backup of a
[locked](#lock-a-repository-against-stock-fossil) repository is locked too, so stock Fossil refuses it
until `gos v unlock`. The copy holds no free pages, so it can be
smaller than the repository. Its journal mode is the rollback journal. The first `gos` write to the
copy turns on the write-ahead log, the WAL, as for every repository.

On a repository of 300,000 files and 166 MB, a backup takes 0.5 seconds and 12 MB of memory. The
operating system held the file in its cache for that run. `fossil backup` of the same file takes 0.44 seconds. A
backup with `--overwrite` runs the full proof of `gos v verify` first, so it also takes the time of the proof.
On a copy of that file, the proof took 10.2 seconds. The [capacity page](capacity.md) gives the run.

### Restore a backup

`--restore BACKUP` writes the backup over the repository through SQLite:

1. It checks the backup as each command that opens it does.
2. It copies the backup to a new file of mode `0600` in the folder of the repository, and checks that
   copy too. It reads the project code, the ID of the repository, from the copy.
3. It reads the project code of the repository file. The repository needs no Gossil table, so a file
   that lost them to `fossil rebuild`, or that a command refuses, can be restored.
4. It copies the repository file, as a backup does, to `REPO.before-restore-TIME` beside it.
   `TIME` is the UTC time to the second, such as `20261207T101500Z`. So a restore of the wrong backup
   loses nothing. A second restore in the same second adds a counter, such as
   `REPO.before-restore-20261207T101500Z-2`.
5. It writes every page of the copy of the backup into the repository with the online backup API of
   SQLite, in one write transaction.
6. It checks the restored repository as each command that opens it does.

SQLite writes the pages through the WAL of the repository. So a `-wal` or `-shm` file beside the
repository stays valid, and another process sees the old repository or the restored one, never a mix.
The restore waits for the writer of another process, as each command that writes does. A `cp` of the
backup over the repository is not safe while a WAL file of the old repository is there. SQLite would
apply the pages of that WAL to the new file, and corrupt it.

The repository keeps its file, its device and its inode, so each checkout finds it again at the same
path. The restore prints the path of the copy from before the restore, each checkout that the backup
lacks, and the command of the proof to run:

```text
Restored repository 2970dbe50a97851ec0ffaa1b8a51b3fb70c7d11b at /home/me/demo/hello.gossil from /home/me/backups/hello.gossil
The repository from before the restore is in /home/me/demo/hello.gossil.before-restore-20261207T101500Z; it holds all private data, so remove it once the restore is right
Checkout review is not in the backup. To use its folder again, remove the .gossil folder in it, then run gos v open --repository /home/me/demo/hello.gossil --checkout review --root . there
Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !
The restore went back to the path patterns of the backup, which can be older than the ones you had. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository '/home/me/demo/hello.gossil' --restore-done to list the working files that no pattern claims now, keep each private one private, then run it again with --yes to clear the guard
Run gos v verify --repository /home/me/demo/hello.gossil to prove the history
```

The section [the restore guard](#the-restore-guard) says what the guard refuses and how to clear it.

The restore takes the project code, the checkouts and the pages from the copy of the backup, and
not from the backup file. So a backup file that another process replaces during the restore cannot
reach the repository.

The restore removes the copy of the backup on success and on every failure, because it holds all
private data. A restore that a signal kills, such as Ctrl-C, cannot remove it. The next restore of a
repository in that folder removes it, and prints
`Removed PATH, a copy of a backup that a restore which stopped left behind`.

The restore removes such a file only when it can prove that a stopped restore made it. The proof
needs each of these facts:

- The name is `.restore-PID-NANOS`, with or without `-wal`, `-shm` or `-journal` after it.
- The file is a regular file of your user, with mode `0600`.
- No process has the ID `PID`.

The restore leaves each other file, such as the copy of a restore that still runs.

When the repository file lies in the folder of a checkout of the restored repository, the copy from
before the restore lies there too. The restore then prints a warning:

```text
Warning: the repository file is in the folder of the checkout at /home/me/demo, so the copy /home/me/demo/hello.gossil.before-restore-20261207T101500Z is there too. gos v add skips such a copy by its name, but keep the repository and its copies out of every checkout folder
```

The section [add every file under a directory](#add-every-file-under-a-directory) gives the names that
add skips.

A restore keeps the [lock against stock Fossil](#lock-a-repository-against-stock-fossil) of the
repository, whatever the state of the backup. So a locked server stays locked after a restore of an
unlocked backup. The restore holds the write lock of the repository. Under that lock, it reads the
lock state of the repository from `REPO.before-restore-TIME`, and gives that state to the copy of the
backup. So the restored file has
its old lock state at once, in the one write of the restore. A restore to a missing repository file
takes the lock state of the backup.

The restore prints one more line before the last one when the repository keeps a state that differs
from the backup, or when the repository file was missing:

```text
The repository stays locked against stock Fossil, though the backup is not locked
The repository stays unlocked against stock Fossil, though the backup is locked. Run gos v lock --repository /home/me/demo/hello.gossil to lock it
The restored repository is locked against stock Fossil, as the backup is. Run gos v unlock --repository /home/me/demo/hello.gossil to unlock it
The restored repository is not locked against stock Fossil, as the backup is not. On a server, run gos v lock --repository /home/me/demo/hello.gossil to lock it
```

The repository then holds the history and the checkouts of the backup:

- **A commit after the backup** is gone, and each checkout keeps its files. `gos v status` shows a
  working file that the commit changed as `E`, and a working file that you deleted as `!`. The backup
  still tracks each working file that the commit removed, so remove it again with `gos v rm`. The
  backup does not track a working file that the commit added, so `gos v status` does not list it. Run
  `gos v backup --restore-done` first: a pattern of the backup may no longer claim that working file,
  and then `gos v add` would track it as code.
- **A checkout that you opened after the backup** has no registration. Each command in its folder
  refuses with `no checkout is registered at FOLDER`. Remove its `.gossil` folder, and open it again
  with `gos v open --root .`.
- **A checkout that you closed after the backup** is registered again. If its folder is still there,
  run `gos v open --repository REPO --checkout ID` in it, then `gos v close` there. If the folder is
  gone, run `gos v close --force` from any folder.

The restore refuses these files with exit 1, and changes no byte of the repository:

- **A backup of another repository.** The message names both project codes.
- **A repository file that you may only read**, such as a file with mode 444. The message starts
  `the repository file X is read-only, and this command writes to it`. The section
  [a read-only repository file](#a-read-only-repository-file) gives the rule.
- **A folder of the repository that you may not write to.** The restore cannot make its copy of the
  backup there. The message starts with `unable to write a copy of the backup in`.
- **The repository file itself as the backup.**
- **A repository file with no Gossil table and no private artifact**, such as a stock `fossil clone`
  of the repository. Such a file has the project code of the repository, and a restore would put all
  private data into it. If the file is the repository, move it aside with each of its `-wal`, `-shm`
  and `-journal` files, then restore again.
- **A repository file that SQLite cannot read**, such as a file of other bytes. Move it aside with each
  of its `-wal`, `-shm` and `-journal` files, then restore again.
- **A repository file that SQLite cannot copy**, such as a file with a damaged page. The message starts
  with `unable to keep a copy of the repository file`. Move it aside with each of its `-wal`, `-shm`
  and `-journal` files, then restore again.
- **A missing repository file beside a `-wal`, `-shm` or `-journal` file of the old file.** Move the
  old file aside, then restore again. A missing repository file with no such file is made again from
  the backup.

The restore takes the write lock of the repository before it copies the repository, and holds the
lock until the restore ends. A commit of another process waits for the lock, as for any write. So
each commit is in the copy from before the restore, or comes after the restore. The restore turns on
the WAL of the repository first, if it is off, so that the copy can read the repository while the
lock is held.

While it holds the lock, the restore opens the repository file only through SQLite. If the restore
opened the file in another way, the close of that file would drop the locks that SQLite holds on it.
A commit of another process could then go into a WAL that the restore discards.

When SQLite cannot write the pages, the message names its failure, such as `database is locked`. The
restore refuses a `-wal` or `-shm` file that you may only read before it copies, and the message names
the file, as the section [a read-only repository file](#a-read-only-repository-file) says. In each case
the repository keeps each of its bytes.

### The restore guard

A restore can go back to an older list of path patterns. Say that a pattern of the compartment
`agent` claimed `notes/*` after the backup, and a commit recorded `notes/plan.md` in a private
check-in of the compartment. The backup does not hold that pattern. After the restore, no pattern
claims `notes/plan.md`, so `gos v add` takes it as code, and a commit on `trunk` would make its bytes
public.

The problem starts when a folder that already holds working files meets a repository file whose path
patterns were not written for those working files. So Gossil writes a restore guard each time it binds
a folder to a repository file in a way that can lead to that. The guard is the config row
`gossil-restore-guard`. It holds the cause, the time and a random value, and no private data. These
commands write it:

- **Each restore,** over a repository file or to a missing one. The folders of the working copies of
  the old repository file can hold working files that are newer than the backup.
- **Each backup.** The copy holds the guard, so a backup that you put back in place of the
  repository by hand, such as with `cp` or `gos v backup --overwrite`, is guarded too.
- **A [bind to a moved repository file](#open-a-backup-at-another-path),** because Gossil cannot tell
  a moved repository file from an older copy.
- **A `gos v open` without `--root` that builds the lost `.gossil` folder of a working copy again,**
  because it can bind the folder to an older copy.
- **A registration of a folder that holds something, with a repository file that is not fresh.** This
  covers `gos v open --root`, an open again after `gos v close`, and the bind of a moved folder. The
  folder holds something when its top level has an entry other than `.gossil`, or cannot be read. The
  repository file is fresh when it holds no check-in other than the shared root, no native
  compartment and no ticket. A folder over a Git worktree is no exception, because its `.git` can
  leave the folder later.

So Gossil writes no guard at the first import, when a new repository file from `gos v init` meets a
full folder. It writes none for a second working copy in an empty folder either.

The guard does not cover these cases, so take care with them:

- **A copy of the repository file taken while it was still fresh,** such as a `cp` or a
  `fossil backup` right after `gos v init`, opened later with `--root` in a full folder. Gossil
  cannot tell it from a new repository file.
- **A copy of the repository file that `gos v backup` did not make, put back at the same path by
  hand.** Examples are a `cp` of the repository file, a `fossil backup` and a snapshot of the file
  system. Gossil cannot tell such a copy from the repository file. Put such a copy back only with
  `gos v backup --restore`, which writes the guard.
- **A backup that a signal killed.** The copy of `gos v backup` gets the guard just after SQLite writes
  it, before it gets its name. A kill between the two leaves a hidden copy `.NAME.backup-PID-NANOS`
  with no guard in the folder of the target. Remove such a copy.
- **Stock Fossil.** The [stock Fossil guide](fossil.md#the-restore-guard) gives its limits.

While the guard stands, Gossil writes nothing public. Each of these commands refuses with exit 1
before it writes:

- a commit on `trunk` or on a shared branch, also with `--dry-run`;
- `gos v commit --branch NAME --scope shared` and `gos v branch new --scope shared`;
- `gos v tag add --scope shared`, and a `gos v branch close` or `reopen` of a shared branch.

The refusal starts with
`this SQLite file holds a restore guard, so Gossil writes nothing public`, and names the command
that clears the guard. Each private write goes on, such as a commit on a private branch, a commit of
the working files of a compartment alone, a capture and a private tag. `gos v add` and `gos v rm` go
on too, because they read no byte of a working file. Each command that opens the repository prints a
note on standard error while the guard stands, except `--restore` and `--restore-done`, which say it
in their own text:

```text
NOTE: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code. Until you check, Gossil writes nothing public. Run gos v backup --repository '/home/me/demo/hello.gossil' --restore-done to list the working files to check.
```

`--restore-done` lists, for each working copy of the repository, each working file to check. A
working file is listed when it is on disk, when no pattern claims it, and when the working copy does
not track it as code. A pending add of the code is listed too. So is a row of the code that `gos v rm`
marked, claimed or not, because `gos v add` would clear the mark and keep it as code.

The list leaves out the names that `ignore-glob` and `clean-glob` match, as `gos v add .` does. Each
name that starts with a dot, such as `.env`, stays in the list. The list leaves out a recorded working
file of the code, even one whose bytes changed after the backup. `gos v status` shows such a working file as `E`.
Each listed working file comes with the commands that keep it private:

```text
This repository holds a restore guard: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. Until the guard is cleared, Gossil writes nothing public.
Working copy work at '/home/me/demo': these working files are claimed by no pattern, and the working copy does not record them as code. If one was private, keep it private:
  'notes/plan.md', not tracked: cd '/home/me/demo' && gos v compartment edit 'agent' --add-path 'notes/plan.md'
Working files to check: 1. A working file of the code that changed after the backup, or that came from a private branch after it, is not in the list: gos v status shows it as E, so check that it holds no private bytes before a public commit. A working copy that is not registered, such as one that the restore named as not in the backup, is not checked: open it again with gos v open first
The guard stands. When each working file above is right, run gos v backup --repository '/home/me/demo/hello.gossil' --restore-done --yes to clear it
```

The list also names a working copy whose folder Gossil cannot read, and a working copy over a Git
worktree. Check those folders by hand. When the repository has no compartment yet, the commands
name the compartment `agent`, and the list says to run `gos i init` first, which makes it. The list
reads only the registered working copies. Before you clear the guard, open again each working copy
that the restore named as not in the backup, so that the list reads it too.

Without `--yes`, the command only reads and clears nothing, so it also runs on a repository file
that you may only read. With `--yes` it prints the list again, clears the guard, and prints
`Cleared the restore guard. Gossil writes public check-ins, branches and tags again`. It clears the
guard even when the list names working files, because you decide what is private. It clears only the
guard that it read before the list. If a restore writes the guard again during the list, the command
keeps that guard and exits with 1. On a repository with no guard it prints
`This repository holds no restore guard, so there is nothing to clear`.

The guard does not cover the saved state of `gos v undo`, which can put back working files from
before the restore. Stock Fossil does not read the guard, as the
[stock Fossil guide](fossil.md#the-restore-guard) says.

### Open a backup at another path

A checkout names its repository by its path and its project code. So a checkout refuses a backup at
another path while its repository file is still there, with
`explicit repository conflicts with checkout locator`. When the repository file is gone, run
`gos v open --repository BACKUP --checkout ID` in the folder of the checkout, without `--root`. The
open binds the checkout to the backup, as it binds a moved repository file, and prints
`Bound the moved repository of checkout ID again`. Bind each checkout of the repository in its own
folder.

Gossil cannot tell a moved repository file from an older copy, such as a backup. So the bind writes
the [restore guard](#the-restore-guard). Its note and its list start with
`gos v open bound a folder that already held working files to this repository`.

### Exit statuses of backup

A usage error, a refused target, a refused restore and a failure of SQLite exit with 1. A repository
or a backup that lost its Gossil tables, or that is at an older Gossil catalog, exits with 78. After a
lock that stays held for 15 seconds, the command runs once more, as the section
[exit status and errors](#exit-status-and-errors) says.

## Lock a repository against stock Fossil

Make stock Fossil refuse the repository file, let it open the file again, or print the state of the
lock:

```sh
gos v lock --repository REPO
gos v unlock --repository REPO
gos v lock --status --repository REPO
```

Each command takes `--repository` exactly once. `lock` also takes `--status` once, and no command takes
another argument. No command needs a checkout, so each runs on a server that holds only the repository
file. The four forms `gossil vcs lock`, `gossil v lock`,
`gos vcs lock` and `gos v lock` all run `lock`, and the same four forms run `unlock`. A lone `--help`
or `-h` prints the usage line, such as `Usage: gossil vcs lock [--status] --repository REPO`.

`lock --status` reads the repository as a read command does, and changes nothing. It prints the path
of the repository as a JSON string, and then the state of the lock in the words of the line
`fossil-lock` of [`info`](#inspect-current-recorded-checkout-identity):

```text
repository: "/srv/hello.gossil"
fossil-lock: locked
```

`lock` adds one trigger named `user` to the file. The trigger has the condition `WHEN 0`, so it runs
on no write and changes no table. `unlock` drops the trigger.

Stock Fossil takes a file as a repository only when exactly seven names of its schema are among
`blob`, `delta`, `rcvfrom`, `user`, `config`, `mlink` and `plink`. SQLite keeps the names of triggers
apart from the names of tables, so the trigger `user` sits beside the table `user`, and the count is
eight. Each stock command that opens the file as a repository then exits with `not a valid repository`, or `not a fossil repository` for a sync,
and changes nothing. A few stock commands take the file as a plain path and do not check it, such as
`fossil login-group join FILE`. The
[guide to stock Fossil](fossil.md#lock-the-gossil-file-on-a-server-or-an-agent-host) lists them.

A new repository is unlocked. Each Gossil command accepts the file in both states. The catalog check
compares the trigger with its exact text. So every command refuses any other trigger, also one named
`USER` or one with another body. `verify`, `lock` and `unlock` then exit with 74, and the commands
that need a checkout, such as `status` and `commit`, exit with 1. `gos v info` prints the state in its line
`fossil-lock`.

`lock` and `unlock` are writes. Each first runs the checks of every write, then adds or drops the
trigger, and checks the catalog again in the same transaction. Neither writes an artifact or a receive
record, so a lock or an unlock leaves no record that looks as if stock Fossil added artifacts.

A backup of `gos v backup` keeps the lock state of the repository. A restore keeps the lock state of
the repository, and a restore to a missing file takes the state of the backup, as the section
[Restore a backup](#restore-a-backup) shows.

`lock` prints `locked REPO against stock Fossil`, then a list of what stops working and a list of what
the lock does not stop. `unlock` prints `unlocked REPO`, then a line that points to `docs/fossil.md`. A
command that finds the file already in its state changes nothing and says so:

```text
REPO is already locked against stock Fossil; nothing changed
REPO is not locked; nothing changed
```

The statuses are those of `verify`. A usage error or a failed write to stdout exits with 1. A refused
open or write exits with 74, and a repository at an older Gossil catalog, or with lost Gossil tables,
exits with 78. The [guide to stock Fossil](fossil.md#lock-the-gossil-file-on-a-server-or-an-agent-host)
says when to lock a file, and what the lock does not stop.

## Inspect a Fossil glob list

The source accepts all four forms:

```text
gossil vcs test-glob PATTERN STRING ...
gossil v test-glob PATTERN STRING ...
gos vcs test-glob PATTERN STRING ...
gos v test-glob PATTERN STRING ...
```

Supply one pattern-list argument and at least one candidate argument. Arguments
are positional. There are no switches, settings lookup or JSON mode. A token
such as `--help` is a literal pattern or candidate when arity is valid. A lone
`--help` or `-h` after `test-glob` prints its usage.

A pattern
list beginning with `@` fails with `test-glob setting lookup is not implemented`.
Missing arguments fail with `Usage: gossil vcs test-glob PATTERN STRING ...`
for every alias.

For `PATTERN` equal to `*.rs,src/*` and candidates `src/lib.rs` and `notes.md`,
the source-defined output is:

```text
SQL expression: (x GLOB '*.rs' OR x GLOB 'src/*')
pattern[0] = [*.rs]
pattern[1] = [src/*]
1 1 src/lib.rs
0 0 notes.md
```

Pattern labels start at zero. Match indices start at one, and zero means no match.
Each candidate row prints reusable then one-shot results, followed by the
original candidate bytes and LF. Pattern and candidate bytes are not escaped.
The diagnostic constructs SQL with trusted expression `x` but executes no SQL.

The adapter caps list and candidate inputs at 1 MiB each, pattern count at
65,536 and SQL output at 16 MiB. These bounds do not limit engine matching time
or stack use. Unix arguments preserve raw bytes. Other platforms accept Unicode
as UTF-8 and reject unrepresentable arguments with
`test-glob argument is not valid Unicode`.

Success exits 0. Usage, settings, encoding, budget, allocation and stdout errors
exit 1. Budget messages use `glob NAME limit exceeded`, and capacity overflow uses
`glob capacity overflow`. Allocation messages begin `glob allocation:`.
Stdout failures print `unable to open file "<stdout>" for writing`, preserve
the original I/O cause and may leave partial stdout.
The command reads no repository, settings or files and changes no tracking state.

The [glob guide](glob.md) defines quotes, first-NUL truncation and the SQL
parser's extra advance after closing quotes. Historical controls used 0.9.30.
The [2026-11-21 focused checkpoint](glob.md#current-source-status) exercised all
four forms with the libSQL 0.10.0 engine. Each release binary has the diagnostic.

## Recommendations

Use the three diagnostics for file deltas. For a native checkout, initialize a
new repository, then register one explicit existing root with open. Next, reopen
without `--root`, add explicit files and commit all tracked paths on the branch of
the working copy. Use `info` to inspect the recorded checkout identity. Follow the [source walkthrough](getting-started.md#record-private-files-from-source)
and preserve durable state when a command reports an output failure.
