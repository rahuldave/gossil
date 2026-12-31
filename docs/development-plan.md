# Development and contributing

Gossil implements byte primitives, structural artifact parsing and bounded local
storage. The `gos` executable, also named `gossil`, initializes and opens
repositories. It adds files and directories, removes them, and commits on the
branch of the working copy. A commit on `trunk` is public, and one on a private
branch is private. It prints the timeline, proves a repository with
`verify`, and runs four Gest issue commands.

The executable also has three delta diagnostics and a glob diagnostic. The
[glob module](glob.md) gives bounded Fossil list matching.
The generated [Rust API](api/index.qmd) describes the public library surface.

The standalone [Gest task values converter](gest-task-values.md) validates eleven decoded fields.
The [Gest project values converter](gest-project-values.md) validates four canonical project fields.
The [Gest author values converter](gest-author-values.md) validates six canonical author fields.
The [Gest artifact values converter](gest-artifact-values.md) validates eight canonical artifact fields.
The [Gest iteration values converter](gest-iteration-values.md) validates nine canonical iteration fields.
The [Gest tag values converter](gest-tag-values.md) validates four canonical tag fields.

The [Gest note values converter](gest-note-values.md) validates seven canonical note fields.
The [Gest relationship values converter](gest-relationship-values.md) validates eight canonical relationship fields.
The [Gest entity tag values converter](gest-entity-tag-values.md) validates four canonical entity tag fields.
The [Gest iteration task values converter](gest-iteration-task-values.md) validates four canonical iteration task fields.

All ten converters operate in memory. The task and project converters feed the
[issue ticket writer](issue-ticket.md). The other eight have no storage yet, and
raw field admission and the full Gest API remain future work.

The [Gest model](gest-model.md) is a copy of the Gest record types and their primitive values.
A record that a converter has validated converts into its model record through the `From` trait.

The [task ticket emitter](task-ticket.md) serializes validated task snapshots with
caller-supplied native identity, actor and date. The [Gest ticket emitter](gest-ticket.md)
serializes validated artifact and project snapshots in the same way, and the three kinds share one emitter.

The internal modules for [strict local records](local-records.md) decode local
JSON records and charge queries against fixed limits. The metered content methods
read and write content through the metered queries, and they admit only the newest
catalog. The [issue ticket writer](issue-ticket.md) is the first production caller
of the metered queries and of those methods.

## Current scope

Done in 0.65.0:

- **Compartments.** `gos v compartment new NAME` makes a private compartment with its path patterns,
  and `list` and `show` read them. Add tracks a working file that a pattern claims for its
  compartment, and a commit records it in a private check-in C of the compartment. In a working copy
  with no Git, each C names one check-in of the code and goes on `gossil-compartment/ID/BRANCH`. So
  the check-ins of a compartment, the notes of an agent, follow the branches of the code. `open`, `update` and `checkout` move each compartment to the
  notes of the version. Over a Git worktree, each compartment keeps one branch `gossil-compartment/ID`,
  and `open` and a plain `update` take each compartment to the newest check-in of that branch. A commit
  first takes in each check-in that another working copy recorded for the notes of its head, which
  means that it writes the working files of that check-in. A new repository is
  at catalog 25, and its table `ticket` holds the column `gossil_paths`. The
  [command reference](cli.md#commit-the-working-files-of-a-compartment) gives the rules.
- **Repositories.** `vcs init` writes a new repository, with the Fossil
  settings `ignore-glob`, `ticket-table` and `hash-policy`. `vcs open` registers
  any number of checkouts, as Fossil does, checks out the tip of `trunk` or a
  named version, and publishes its locator. `vcs close` removes one, and `vcs
  open` binds a moved checkout folder or repository file again. A new
  repository is at catalog 25, which keeps one head for each working copy, no
  scope for a path and a ledger of its private artifacts. Each command refuses a
  repository at catalog 24 or older with
  exit 78, and there is no migration.
- **Private ledger and faster checks.** Catalog 12 drops the receipts of
  `g_public_receipt`. In their place it keeps the
  [private ledger](native-storage.md#the-private-ledger) `g_private_ledger`, the
  list of the private artifacts that Gossil wrote. `verify` and each write refuse
  a row of the ledger whose artifact left Fossil's table `private`. So they still
  catch a stock `fossil publish` of private work. The
  [tag-check table](native-storage.md#the-tag-check-table) `g_control_card` keeps
  the parsed cards of each control artifact, so a check reads them and does not
  parse the artifact again. In a repository with 1,000 tags, a check fell from
  about 20 ms to about 5 ms. Catalog 12 also drops the temporary triggers that
  counted writes, so a bulk commit is about 30% faster. The
  [capacity page](capacity.md) gives the measurements.
- **Tracking.** `add` of files and directories reads `ignore-glob`,
  `clean-glob` and `dotfiles`, as `fossil add DIR` does. `rm`, or `forget`, marks
  a path for removal. `status` prints each tracked path and its state. It finds
  an edited file by its size, time, inode and change time, as Git does, or by its
  hash with `--hash`. Two more rules of add for compartments
  limit `add`. On a shared branch, `add .`
  adds new working files only below the tracked top-level folders. It prints each
  other new top-level name and exits 3. In a working copy
  whose root holds `.git`, `add` refuses every path with exit 1.
- **Path patterns of the compartments.** `gos i init` makes the private
  compartment `agent`, with `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`.
  `add` refuses a named path that a pattern of a compartment claims, in any
  letter case. A walk leaves such a path out. A commit refuses a pending add
  that a pattern claims. `add` gives no path a scope. `roles show`, `roles set`
  and the row `gossil-agentic-glob` are gone, and each command refuses that row.
- **One branch per working copy.** A working copy is on one branch, the branch
  of its head. `commit` takes `--comment` or `--message-file` and records every
  tracked file on that branch, with the head as its one parent. On `trunk` or a
  shared branch it records a public check-in with the same bytes and native rows
  as `fossil commit`. On a private branch it records a private check-in, as
  `fossil commit` on a private branch does. `-n`/`--dry-run` prints what a public
  commit would publish and records nothing. A commit stores the old version of each
  changed file and the parent manifest as deltas, as `fossil commit` does. A
  commit with no change stores the new time of each touched file, so the next
  status or commit does not read it again. `just shared-oracle` checks the
  check-ins against the pinned Fossil, a `fossil rebuild`, both forms of a stock
  clone and a push.
- **Update and checkout.** `update` and `checkout`, or `co`, move the working copy
  to any version of any branch, and write its tree, as Fossil does. The working
  copy is then on the branch of that version. `update` with no version goes to the
  leaf of the branch of the working copy. The name `trunk` selects the tip of `trunk`.
  Each refuses an edit or an untracked file in the way before any write. A
  journal lets the next write command finish an update that stopped.
- **Private branches.** `commit --branch NAME` and `branch new NAME BASIS`
  start a private branch from any check-in, as `fossil commit --private --branch`
  does. Each of its check-ins has one parent and holds every tracked file as
  private content. A commit from a version that is not a leaf needs `--branch`.
  `update` with no version stays on the branch. `branch close` and `reopen`
  write private control artifacts, where stock Fossil writes public ones.
  `just branch-oracle` checks the history against the pinned Fossil, a rebuild,
  both forms of a stock clone and a push.
- **Shared branches.** `branch new NAME BASIS --scope shared` and
  `commit --branch NAME --scope shared` start a public branch beside `trunk`, and
  `commit --close` closes the new check-in. A plain commit on a shared branch
  records the next public check-in of the branch.
  `branch close` and `reopen` of a shared branch write a public control
  artifact, as Fossil does. `just branch-oracle` checks that Gossil writes the
  same bytes as the pinned Fossil.
- **Rows of shared branches.** `branch new --scope shared` and
  `commit --branch NAME --scope shared` write the row `gossil-branch:NAME` of
  Fossil's table `config`, with the value `shared`. They write it in the same
  transaction as the first check-in of the branch. `verify` and each write refuse
  a row with another value, or a row whose name is not a valid branch name. They
  also refuse a row whose branch holds a private check-in. So Gossil refuses a
  shared branch with the name of a closed private branch. It also refuses a
  private branch with the name of a closed shared branch that keeps its row. A
  public branch with no row counts as shared, and blocks no write. So a
  pull, a stock `fossil branch new` and a SQLite file of 0.59.0 block no write.
  A rebuild and `fossil clone FILE` keep the rows, and a clone over HTTP gets
  none. The section [the privacy of a
  branch](cli.md#the-privacy-of-a-branch) gives the rules.
- **Tags.** `tag add`, `tag cancel`, `tag list` and `tag find` add, cancel and
  read tags, and `commit --tag` tags the new check-in. A tag is private unless
  `--scope shared` makes it public, and no clone gets a private tag. `just
  branch-oracle` checks the shared tags against the pinned Fossil.
- **Stock artifacts.** Gossil reads the public check-ins, tags, closes, amends,
  wiki pages and unversioned files that stock Fossil adds to the file. They arrive
  by a push back, a pull or a stock command. `status` names a stock tip, and `update`
  moves to it. `verify` refuses a stock artifact that shows private data, and
  names the recovery. `just shared-oracle` runs each case with the pinned Fossil.
  `verify` also accepts the rows that a stock ticket rebuild or `fossil
  test-crosslink` writes again in place, as the section [public artifacts that
  stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds) says.
- **Revert, undo and redo.** `revert` drops edits, and `undo` and `redo` take
  the last revert or update back, with one saved state, as in Fossil. They
  write through the journal of update.
- **Dates.** `commit`, `branch` and `tag` take the time of the clock in UTC when
  `--date-override` is absent or `now`, and convert a date with an offset to UTC.
  A date more than one day after the clock needs `--allow-future`. Each refusal of
  a date that does not follow the newest date names that date. A command with no
  date takes the time of the clock, or one millisecond after the newest date, in its
  write transaction. So when several commands run at once, none of them fails on its date.
  A commit with nothing to record exits with status 1, as `fossil commit` does.
- **User guide.** [Keep versions of your files](vcs.md) walks from an empty
  folder through a commit, an update to an older version and back, a revert and
  an undo. It then works on private and shared branches and tags, and shares them with a team through a stock
  Fossil clone and a push.
  `tests/vcs_guide.rs` runs each of its commands on the real programs, and
  `just tutorial-fossil` also runs its stock Fossil steps.
  `tests/fossil_update_revert_cases.rs` ports the cases of Fossil's
  `update.test` and `revert.test`.
- **Tutorial.** The [tutorial](tutorial.md) takes a new user through each
  command for files and tasks of this build, and through a share with a stock
  Fossil clone. `tests/tutorial.rs` runs each of its commands, and
  `just tutorial-fossil` also runs its stock Fossil steps. One of its sections
  maps each idea of Git to Gossil. Another says what Gossil keeps, adds and
  lacks beside stock Fossil.
- **Stock Fossil guide.** [Use Gossil with stock Fossil](fossil.md) names each
  command of `fossil help -a`, and gives a verdict for each tested command line
  on a Gossil repository file. It also says what a stock clone gets after each
  Gossil action. `tests/fossil_guide.rs`
  checks that the page names each command, and `just tutorial-fossil` proves each
  verdict with the pinned Fossil.
- **Capacity.** `just capacity` measures an update across 20,000 files, an
  update to the shared root and back with a file of 100,000,000 bytes, and a
  revert of 1,000 edited files, beside Fossil and Git. It also measures long
  histories, 1,000 branches and 1,000 tags, and a branch of 20,000 files. The
  [capacity page](capacity.md) gives the cases and the results.
- **Reads and proof.** `info`, `timeline` and `log` read the checkout and its
  history. `cat` prints recorded files of any version of any branch, by the
  names of `update`, and `just cat-oracle` compares it with `fossil cat`.
  `diff` shows the changes of the working files, or between two versions, in
  the unified text of `fossil diff`, and `just diff-oracle` compares it with
  `fossil diff`. Each command that takes a version also takes a branch or tag
  name, with the prefix `private:` or `shared:` when the name is in both scopes.
  `branch list`, `branch current` and `branch info` read the branches as
  `fossil branch` does, and the `timeline` gives the branch and the tags of each
  check-in.
  `verify` replays every check-in and issue and compares each table, after
  `PRAGMA integrity_check`. With `--issue ID` it proves one issue. The read
  commands read one snapshot and write nothing, and each command that opens a
  repository runs once more after a `database is locked` refusal. The read
  commands also read a repository file that the user may not write, and make no
  file beside it. `timeline --format text` prints the check-ins in the form of
  `fossil timeline`.
- **Checkout from the current folder.** Each command that needs a checkout reads the
  repository and the checkout from the locator of the current folder, and takes each
  path relative to that folder, as Fossil and Git do. A write without `--user` takes the
  default user in the order of Fossil, and `gos v user default` sets it. A commit no
  longer needs `--all-tracked`. `just path-oracle` compares the paths of a subfolder
  with `fossil add`, `fossil rm`, `fossil revert`, `fossil cat` and `fossil changes`.
- **Short hold of the write lock.** A commit reads, hashes and compresses its
  files, and makes the deltas of their old versions, before it takes the write
  lock. A commit of one file of 500 MB then holds the lock for about 6 seconds and
  not 38. When a command gives up on the lock, its message names the process that
  holds the lock. On Linux, the message also gives the command and the start time
  of that process. The section [work before the
  write lock](native-storage.md#work-before-the-write-lock) gives the rule.
- **Backup.** `backup` copies the repository with `VACUUM INTO`, as
  `fossil backup` does, so a commit of another process can run at the same time.
  `backup --restore` keeps a copy of the repository beside it, then writes the backup
  over it through SQLite. Each message that asks for a restore names this
  command. A restore removes the copies that a killed restore left, and `add`
  never tracks a copy of the repository. `just backup-oracle` reads a backup with
  the pinned Fossil.
- **Purge.** `purge files PATH --yes` removes the bytes of each version of a
  path from the private commits, and keeps each commit and its hash. It writes a
  `shun` row and a `g_purged` row for each removed version, then wipes the free
  pages and the write-ahead log. `purge list` prints the record, and `purge
  --finish` ends a wipe that a reader blocked. Until the wipe ends, each write
  tries the wipe again, and each other command that opens the SQLite file prints a
  note.
  `just purge-oracle` checks a purged SQLite file with the pinned Fossil.
- **Lock against stock Fossil.** For a server or an agent host, `lock` adds a
  trigger that makes each stock command that opens the file as a repository
  refuse it. `unlock` drops the trigger, and `info` and `lock --status` print the
  state. A backup keeps the lock,
  and a restore keeps the lock state of the repository.
- **Issues.** `gos i init`, `task create`, `task list` and `task show` store and
  read private Gest tasks beside the check-ins, as Fossil tickets. `task list
  --branch NAME` keeps the tasks that have a commit on the branch NAME of the code.
- **Source registry.** `source add` registers a Git repository in a private
  entry of the SQLite file. It reads the Git repository through the read-only
  [Git reader](git-reader.md), and writes nothing into it. `source locate` adds
  another worktree of that Git repository as a location of the entry, and
  `source forget` removes a location. `source list` proves and prints each entry
  with its locations, and `just record-oracle` checks an entry with stock Fossil.
  `source publish` makes an entry public, so a stock clone gets it. Each
  location, change and task stays private.
- **Library only.** The check-in graph paths and common ancestors have no
  command yet.

Remains:

- **Speed of update, revert and the commit with no change.** Across 20,000 files,
  an update and a commit with no change after a touch take more than 2 times as
  long as in Fossil, because each parses the manifests in full. A revert of
  1,000 files syncs each file, and takes more than 5 times as long.
- **Diff options.** `diff` refuses Fossil's side-by-side, HTML, Tk, JSON,
  whitespace, line-number and external-command options with status 69. It also
  refuses `-R` and the diff of a directory with `--from DIRECTORY`.
- **Branches and tags.** No command hides a branch, and no tag propagates.
  With 1,000 branches, `tag list` and an update to a branch by its name take
  more than 2 times as long as in Fossil. With 20,000 files, so does an
  update from one branch to another.
- **Merge.** No command.
- **More forms of purge.** `purge` refuses a path of `trunk` or of another
  shared branch. No command removes the commits of a branch, as `fossil purge
  checkins` does, or carries a purge to another copy of the repository.
- **Sync.** No Gossil command pushes, pulls or clones. A stock `fossil push` of
  a Gossil repository to a stock clone works, and `just issue-demo` checks it.
- **The other Gest commands.** Each other `gos i` command, such as `task update`,
  `task complete`, `note`, `iteration` or `search`, exits 69.
- **Issue-to-code binding.** The table `g_code_link` must stay empty, and Gossil
  writes no `backlink` row.

Git remains the source-code authority for this project. Historical results
qualify only their recorded source, inputs and environment. The archived `delta1`
suite tests delta operations with explicit bounds, not storage or the full
Fossil engine.

## Contributor setup

Install Rust with Cargo through rustup, and install Git, Just, uv and the
`jlog` command recorder. `rust-toolchain.toml` pins Rust 1.100.0 with
clippy, rustfmt and llvm-tools-preview. CI uses the same compiler, so a local
`just lint` gives the same lints as CI. Run `rustup toolchain install` in the
checkout to install that toolchain. Do not set `RUSTUP_TOOLCHAIN`, because the
variable takes the place of the file.

The repository has installed workflow copies under `.agents/`.
Their owning packages are `jnterfaces`, `jnprofile-rust`,
`agent_gest_git_skills` and `nossaifd` under `~/Projects`.
Use `SKILL_PACKAGES_DIR` to select another package location.

```sh
just setup
just install --check
```

`just setup` supplies the pinned Linux Tcl and Fossil references, or checks the
existing tools on other hosts, then fetches Cargo dependencies.
`just install` refreshes the saved tool selection from those companion packages.
The [runner guide](conformance.md#local-prerequisites) describes those prerequisites.

Read `AGENTS.md` before changing the repository. Follow the installed Gest
workflow for task ownership, tag classification, dependency impact and review.
Keep reusable tool changes in their owning packages.

## Check a change

Use the repository's Just entry points:

```sh
just fmt-check
just lint
just typecheck
just test
just integration
just doctests
just docstring-check
just docs-check
just docs-build
```

`just docs-check` checks the site and the API pages. `just typecheck` runs
`just rustdoc-check` before its own type check. `just rustdoc-check` builds the
rustdoc with private items and fails on each warning. So `just typecheck`, and
`just check` with it, fails on a broken intra-doc link. A broken intra-doc link is
a link in a doc comment that rustdoc cannot resolve to an item.

`just typecheck` also runs `just doctests`. A doctest is an example in a doc
comment, and the recipe runs each one with `cargo test --doc`. So `just check`
runs the doctests, and `just quick` skips them.

`just test` first runs nine focused Python installer controls. Next it runs
`scripts/check-ci-config.py` and the 64 tests of that checker in
`scripts/test_ci_config.py`, and the 11 tests of the capacity summary in
`scripts/test_capacity_summary.py`. Then it runs the Rust unit tests through the
installed coverage workflow. `just integration` uses that Rust coverage
workflow. Its reports do not measure Python installer coverage.

The checker reads `.config/nextest.toml` and the workflows, and does not run
cargo. It accepts only the plain forms that Gossil uses, so a form that it
cannot judge fails. `.config/nextest.toml` must have exactly one override, of
the profile `default`. That override may hold only `filter`, `test-group` and
`threads-required = "num-test-threads"`. Another override placed before it would
win, because nextest takes each setting from the first override that matches.

Each term of the filter must be a plain `test(NAME)` or `binary(NAME)`, with no
`=`, regex or glob. The filter joins its terms with `|` or `or` only. It must
name `test(plan_cli_and_evidence)` and `binary(conformance)`, the tests that
must run alone.

The checker does not check that each name is a test. nextest stops with an
error on a `binary(NAME)` that names no test target. A renamed test would leave a
`test(NAME)` that matches no test. With `JNPROFILE_RUST_NEXTEST=1`, the
`integration` step of jnprofile-rust then fails.

The checker reads each workflow, `*.yml` or `*.yaml`. Each install script that
a workflow fetches from `raw.githubusercontent.com`, in any letter case, must
come over `https` at a full commit hash. Each time the host appears, the
workflow must write out the whole URL, as
`https://raw.githubusercontent.com/OWNER/REPO/HASH/`. So a URL that takes its
ref from a variable or an expression fails. A `..` or a `%2e` after the hash,
in any letter case, fails too, because a path such as `HASH/../main/` leads to
a branch.

Each step must be under a job line that is a plain name at an indent of two
spaces, below the line `jobs:`. Each item of a list must be `- KEY:` or
`- VALUE`, with one space after the dash, so a step in another form fails. Each
line that names `actions/cache`, in any letter case, must be a bare
`uses: actions/cache@HASH`, `uses: actions/cache/restore@HASH` or
`uses: actions/cache/save@HASH`, where HASH is the full commit hash. The line
may have no quotes and no comment.

In each job with a cache step, the step with the id `rust` must come before the
cache steps. It must have no `if:` condition and no `continue-on-error:`, and it
must write the runner image to its outputs. The line that writes the image must
come right after the line that fails the step when the runner gives no
`ImageOS`. Each cache step needs a line that holds only `with:`, and exactly one
line `key:`. No line of the step may hold a comment.

Each `key:` and each line of a `restore-keys: |` block must hold
`${{ steps.rust.outputs.image }}`. The checker finds the lines of that block by
their indent. A save step may instead reuse the primary key of an earlier
restore step of its job, as `key: ${{ steps.ID.outputs.cache-primary-key }}`.

The release and oracles workflows build the reference `gest` from source, so the
checker checks each build. Each line that names the repository `rahuldave/gest` must be
a `git fetch` of `https://github.com/rahuldave/gest` at `"$GEST_COMMIT"`. So a
download of a release of `gest`, or a build at a tag or a branch, fails. Each
such workflow must set `GEST_COMMIT` once, as `GEST_COMMIT:` and a full commit hash,
and set it nowhere else. It must check that the fetched `HEAD` is that commit.
Each workflow that sets `GEST_COMMIT` must set the same commit.

The key of the cache step of `gest` must hold `${{ env.GEST_COMMIT }}` and
`${{ steps.rust.outputs.toolchain }}`, and the step may have no `restore-keys`.
So a run never takes a build of another commit or another compiler. Each
`cargo build` or `cargo install` in a workflow must have `--locked`.

Last, the checker checks that the release workflow, `release.yml`, exists.
That workflow no longer removes the coverage stamp
`target/llvm-cov-target/jnprofile-rust-build.txt` after the restore. The stamp
names the commit of its build, and the checkout has the whole history. So the
coverage build cleans only the packages that changed since that commit.

With `JNPROFILE_RUST_NEXTEST=1` set, `just integration` runs its tests through
`cargo llvm-cov nextest`, which runs several test binaries at once. The
job `ci` of the check workflow and the job `check` of the release workflow set
the variable. That mode needs nextest, which
`cargo install cargo-nextest --locked` installs.
`.config/nextest.toml` names the tests that must run alone, with no other test
beside them.

In a fix round, run `just quick` and `just integration-changed`. `just quick`
runs the format check, clippy, `cargo check` and the unit tests, with no
coverage. `just integration-changed` runs only the test targets that the
change may break, with no coverage. Run the full `just check` once, on the final
staged tree. After a release, `just install-bin` builds the release binaries
into `~/.cargo/bin`.

`just capacity` compares `gos` with the pinned Fossil and with Git on large
trees, long histories, shared commits, many tasks and many branches and tags, in about 32 minutes.
It writes one record of
each case under `evidence/capacity/`. Its small tier runs in `just integration`.
See [the capacity suite](capacity.md).

`just oracles` runs each recipe that checks Gossil with the pinned Fossil or a
reference `gest`, except `just tutorial-fossil`, in about 14 minutes. It exits 1
when a recipe fails, and 5 when a recipe does not run. The workflow `oracles` runs
it each night on `main`, and on a run by hand. Either exit fails the job. No
pull request or push starts the workflow. So run `just oracles` before a release,
and after each change to what `gos i init` or `gos v` writes.

Keep failed, blocked, skipped and disabled-feature observations distinct from
passes. Installed tool copies and hook files do not prove actual executions.
Complete the required checks and independent review before delivery to `main`.

## Documentation build

Documentation uses smalldocs 0.5.13 and the installed Atelier extension.
The theme comes from [smalldocs-atelier](https://github.com/rahuldave/smalldocs-atelier)
at commit `b285e162eed9521114745e34ce3b3d3af5474177`.
Its source receipt, licenses and local fonts ship under `docs/_extensions/atelier/`.

The API reference comes from Rust source comments through rustdoc JSON.
Install the required toolchain before a first documentation build:

```sh
rustup toolchain install nightly-2026-11-12 --profile minimal
just docs-check
just docs-build
just docs
```

The [tutorial](tutorial.md) takes a new user through each command for files and
tasks that this build runs. `tests/tutorial.rs` runs each of its commands on the
real programs, and `just tutorial-fossil` also runs its stock Fossil steps. Each
pull request that adds or changes a user-visible command updates the tutorial and
its test. It also moves the feature out of the section "Not yet in Gossil" of the
tutorial.

Generated `docs/api/` pages and `docs/_site/` output are ignored by Git.
Edit source comments to change API content. The site has generated API navigation
and search, with source links to the published `main` branch.

The main-only Pages workflow retains `just docs-publish` and deploys the rendered
artifact through GitHub Pages. It installs the pinned nightly toolchain before
generation, because smalldocs builds the API pages with that toolchain and not
with the one in `rust-toolchain.toml`. Local rendering does not establish a
successful deployment.

## Maintain the bundled provider

The root Cargo patch selects the complete `libsql-ffi` 0.10.0 archive under
`vendor/libsql-ffi`. The root dependency and lockfile also pin `libsql` and
`libsql-sys` to 0.10.0. The Rust wrapper uses the full Git revision in the
[TEXT retrieval guide](libsql-wrapper.md); `libsql-sys` retains its registry identity.
The [wrapper correction](libsql-wrapper.md) preserves complete valid TEXT
without changing the bundled provider. Its adapted date conversion includes `<stdint.h>` itself
because it uses `UINT64_C`. The upstream build script does not define
`HAVE_STDINT_H` or `HAVE_INTTYPES_H` for the core build.

Use these checks when changing the provider:

```sh
just libsql-vendor-check
just libsql-vendor-test
just libsql-provider-compile
just libsql-provider-dates
cargo test --locked --test libsql_connection_lifecycle
```

The compile controls build the complete adapted C source and check version 2 of
the write-ahead log (WAL) interface, including `xSavepointForget`. The core build
keeps both optional integer-header defines unset. Linux controls retain the
historical 0.9.30 missing-header failure and test the current integer-header requirement.
macOS skips those two negative controls because its headers supply the macro.
A separate negative control removes `<math.h>` before the date conversion code.

The lifecycle tests check connection destruction, retained handles and database isolation.
They do not establish memory safety through allocator or sanitizer diagnostics.
The date recipe runs the retained finite date tests through the bundled Rust provider
without coverage instrumentation.

The existing required PR job `check / ci` runs these compile and semantic checks
on Ubuntu 26.04, then builds the site and Rust API with `just docs-build`.
A successful local macOS run does not establish a Linux pass or a Pages deployment.

For regeneration, supply the pinned original registry source and native Fossil
source to `scripts/regenerate-libsql.py ORIGINAL NATIVE NEW_OUTPUT`.
The script verifies both input hashes, all seven patch hunks and the output hash.
Keep canonical baselines unchanged. Review the source diff before updating the
adapted patch, source identity and affected manifest receipts together.
The provenance record is `evidence/libsql-provider/provenance.json`.

The seven hunks do not count semantic adaptations. The mapping in
`evidence/libsql-provider/upgrade-0.10/adaptation-map.json` accounts for all eight
old hunks. SQLite 3.47.0 already includes the negative Gregorian century fix.
The signed-year change retains the official floor and timezone control flow.
Earlier provider reports describe 0.9.30 and do not qualify the upgraded provider.

## Evidence archive

The repository keeps exact experiments in
[the evidence directory](https://github.com/rahuldave/gossil/tree/main/evidence).
The complete earlier guide narratives remain in
[the documentation history](https://github.com/rahuldave/gossil/tree/main/docs/_history),
which is excluded from rendering, navigation and search.
These archives preserve source identities, failures and qualifications.
The local companion specification is `~/Projects/AIProjectInfra/docs/gossil/README.md`.
It is not required to use the current CLI or library.

## Shared value validation

All ten converters of Gest values share the private field validators of
`gest_value_validation`. The validators parse identifiers and entity types with the
primitives of the Gest model, and the converters parse each status and type the
same way. Changes must preserve public conversion behavior and the original
parser errors returned through the public error accessor. Before the converters
plan the size of the output, they allocate only the short identifier, status and
timestamp strings. The title, description and metadata of a task remain borrowed.

The `gest_value_validation` module also defines the borrowed canonical values
that the task, artifact and project ticket emitters serialize. The task emitter
writes the status form that `gest_task_values` defines. It writes the identifiers
and the UTC timestamps in the forms that `canonical_id` and `canonical_timestamp`
define in `gest_value_validation`.

Historical task-value source mappings and run accounting are preserved in
[the task value evidence archive](https://github.com/rahuldave/gossil/blob/main/docs/_history/task-value-evidence.md).

## Native repository CLI

The source routes `gossil` and `gos`, `vcs` and `v`, and `init` and `new`
to the checkout-free native initializer. It accepts administrator, date and SHA1
options and uses SQLite randomness in a private memory database. Login fallback
uses environment values without a preference database. Existing delta diagnostics
retain their dispatcher and argument contracts.

Before dispatch, the product entry answers help requests with the text of the
private `product::help` module, and rejects unknown groups and commands with
status 2. The
[help section](cli.md#get-help) gives the forms, and `tests/cli_help.rs` holds
the CLI controls.

The `issue` group, or `i`, routes each Gest command by the issue table of
`product::help`. The parser in `product::issue` checks the command names
and their aliases. It runs `init`, `task create`, `task list` and `task show`, and
refuses each other recognised command with status 69. The
[issue section](cli.md#issue-commands) gives the forms and errors, and
`tests/issue_cli.rs` holds the controls.

`product::issue_init` runs [`issue init`](cli.md#create-the-gest-project-of-a-checkout), and
`tests/issue_init_cli.rs` holds its controls. `product::issue_task` runs
[`issue task create`](cli.md#create-a-task), and `tests/issue_task_cli.rs` holds
its controls. The handlers of `task list` and `task show` are in
`product::issue_read`, and `tests/issue_read_cli.rs` holds the controls of the
two commands. `tests/task_branch_cli.rs` holds the controls of `task list
--branch`. The [issue read guide](issue-read.md) gives their output.

`tests/issue_demo.rs` runs the walk-through of the [issue guide](issues.md) on the
real `gos` binary. Its ignored test reads the demo repository with stock Fossil
and checks that Gossil refuses a copy after `fossil rebuild`. It then makes a clone with
stock Fossil, pushes the demo repository to it, and checks that `verify`, a commit and
`task create` still pass. `just issue-demo` runs that part with the pinned Fossil 2.29.

The module `vcs_verify` runs [`vcs verify`](cli.md#verify-a-repository). It runs the full proof of a
repository, or the proof of one issue, and changes nothing. The proofs are
`LocalOwnerRepository::verify` and `verify_issue` in `storage::repository::verification`.
`tests/vcs_verify_cli.rs` holds the controls of the command.

The module `vcs_backup` runs [`vcs backup`](cli.md#back-up-and-restore-a-repository). It parses
the options, and `storage::backup` makes the copy and the restore. `tests/backup_cli.rs` holds the
controls of the command.
The module `vcs_lock` runs [`vcs lock` and `vcs unlock`](cli.md#lock-a-repository-against-stock-fossil).
They add and drop the trigger that makes stock Fossil refuse the file, through
`LocalOwnerRepository::set_fossil_lock` in `storage::repository::fossil_lock`. `tests/fossil_lock.rs`
holds the controls of both commands, and its ignored test runs stock commands of the pinned Fossil on a
locked file.

The module `storage::repository::path_roles` reads the path patterns of the compartments for
[`vcs add`](cli.md#rules-of-add-for-compartments) and for the check of a commit.
`tests/compartment_add_cli.rs` holds the controls of these rules.

The focused CLI controls are in `tests/vcs_init_cli.rs`; parser, environment,
password and receipt controls are in the private `vcs_init` module. Source edits
and authored tests do not establish a passing qualification run. Versioned
executable and matching documentation delivery have their own qualification checks.

The source `vcs open` adapter adds first registration, reopen and bounded locator
recovery without project initialization. Its configuration comes from the
invocation directory, independently of an explicit root. The
[CLI contract](cli.md#open-a-native-checkout) covers selection, conflicts and
publication phases. Scope selection and private recording are available through
the library and the separate CLI checkpoint described below.

Locator/parser/publication controls are in `src/checkout_locator.rs`, configuration
controls in `src/checkout_config.rs`, and executable controls in
`tests/vcs_open_cli.rs`. Generic lifecycle commit-failure composition remains
distinct from an injected native-registration COMMIT failure. Source controls
and focused passes do not establish full coverage, Linux qualification or delivery.

## Delivered tracking baseline

The accepted baseline is [PR 38](https://github.com/rahuldave/gossil/pull/38),
merged at `fa841b1a914c17dfbd8378bae4ef9ab7e26fb5cc` and tagged `v0.5.0`.
It includes the accepted [libsql wrapper correction](libsql-wrapper.md).
That tracking release passed its final source checks, independent review,
Linux CI and source-release workflow. Its isolated installation passed both
`gos v` and `gossil vcs` smoke tests. All 41 live HTML files matched the
merged-source documentation build. The default preview executables stayed unchanged.

Version 0.5.0 enrolls explicit pending additions without choosing their scope.
It does not include this checkpoint's private recording API or new status format.
A source tag, installed checkpoint and default command are separate delivery facts.

## Private recording qualification

The current branch adds explicit immutable path scopes, complete private file
recording, and status that reports each tracked path's state and actual scope.
Its first checkpoint exposes recording through the library. The second adds
`scope` and `commit` to both executables and both command-group aliases. A later
release removed `scope`, when a working copy came to hold one branch.

The committed library checkpoint is
`fca8c89f8c3d42a0a1fa7c7589042a4c1cc324d4`. Its normal full qualification passed
207 unit tests, 232 integration tests and 100 percent changed-line coverage over
5880 lines. Its API check documented all 533 items. These results qualify that
library checkpoint, not the later CLI tree.

The focused CLI run passed three parser unit tests and two fresh-process
integration tests under guard `bbc05d10-b495-4d2e-ae33-dfbc255ccffd`.
Its unit selection filtered out 207 other tests. Both executable aliases recorded
first and repeated private commits, including an edit without re-add. A later
noon commit with closed stdout returned failure after durable native rows changed;
reopen and an unchanged retry preserved that history.
The same run checked explicit grammar, scopes and locator refusals.

The API/site check documented all 538 API items before the guide updates and
version change. That result is not the final documentation gate. Full CLI checks,
coverage and fresh independent gate records still remain. Draft PR 39 is on hold
for this second coherent commit, final version and gates. This checkpoint was
later released as `v0.6.0`.

An earlier prepared library tree passed 203 library tests and 228 integration
tests, but failed its coverage check. Those results remain historical and are
superseded for library qualification by the committed checkpoint above.

The source is based on the [accepted tracking merge](#delivered-tracking-baseline).
The recorder retains the original parent-directory descriptors to check that
captured paths still have the same ancestry, charging the same operation budget.
Native controls are in `tests/native_recording.rs`
and the private storage modules. CLI controls are in `src/vcs_recording.rs`
and `tests/vcs_recording_cli.rs`.

The native controls cover the complete expected view,
exact all-tracked requests, current bytes and modes, no-change behavior, rollback,
strict history projections and shared work limits. Source controls alone do not
establish execution. The qualification results above identify the checks that ran.

## Recorded ancestry API qualification

The current source adds `LocalOwnerRepository::recorded_timeline` and
`RecordedCheckin` for complete supported catalog7 checkout ancestry. The checkpoint
covers the library, and it ran on catalog4, before catalog6 and then catalog7 replaced it.

A separate source CLI checkpoint adds `timeline` and `log`.
The timeline delivery baseline is accepted at `4250b873` and released as
`v0.8.0`. The checkpoint results below retain their original, narrower scope.
They do not qualify subsequent source changes.

The guarded focused run passed eight public API tests, 116 repository unit tests
and 69 existing native integration tests. Strict lint also passed. The unit
selection filtered out 102 tests. These results do not establish a final full
gate pass, changed-line coverage, release, installation or publication.

The native comparison has 34 owned assertions and zero inherited assertions.
It is a bounded native ancestor and manifest comparison, not execution of the
full Fossil suite. The independent source review found no source blocker and
confirmed unchanged old admission checks and accounting by exact body comparison.
That review is not the final independent gate review.

The reader preserves native bytes and full hashes, shares one content budget
and parser ledger through admission and projection, and withholds rows until
checked completion. Existing admission behavior remains unchanged. Its
[storage contract](native-storage.md#read-recorded-checkout-ancestry) describes
complete results, refusals and the absence of working-file content reads.
The committed API checkpoint is `9a6da5aa7efe9246a46f30ff2e736113725a3107`.
Its full qualification passed 220 unit tests and 246 integration tests, and the
API check documented all 551 items. Those results qualify the API checkpoint
and do not establish a full pass for the later CLI tree.

## Recorded ancestry CLI qualification

The source `src/vcs_timeline.rs` adapter exposes complete recorded ancestry
through both executable names, both group names and `timeline` or `log`.
[The CLI reference](cli.md#read-recorded-ancestry) defines explicit
selectors, existing-locator admission, exact NDJSON and separate opening, API
and serialization allowances. This checkpoint implements no filters, truncation,
working-file content reads or locator publication.

The guarded focused run passed seven process tests, five adapter unit tests,
three product unit tests and 19 existing CLI tests. Strict lint passed under
Rust 1.100. These focused results do not establish a full CLI gate pass. Complete documentation, prose,
coverage and fresh independent gate review remain necessary before delivery.

Controls cover literal root and private ancestry, all eight aliases, strict
selectors and help, original metadata escaping, cumulative serialization bounds,
invalid UTF-8, corruption and locator refusals. Stdout failure retains its
original cause and can leave partial output. Logical database and working-tree
inventories are compared; no physical database byte identity is claimed.

The native comparison remains 34 owned assertions and zero inherited assertions.
No broader Fossil parity is claimed. `cat`, the work of issue 18, came later, in
0.37.0. Issue 17 remains open. Neither issue is completed by these ancestry commands.

The later accepted timeline delivery at `4250b873` completed the `v0.8.0`
release. That delivery is separate from the prepared glob source below.

A later source change makes the commands print one page, 20 entries by default,
with `-n`/`--limit` and `--offset` as in Fossil. It adds
`LocalOwnerRepository::recorded_timeline_page`, which gives each manifest the
ceilings of one artifact and sets no ceiling on the whole chain. Before it, one
parser ledger covered the whole chain, and the commands refused a history of
about 455 one-file check-ins. A later change limits one page to 1 GiB of older
manifests and their parses, and does not count the newest check-in toward that
ceiling. A change after 0.25.0 makes the walk of the chain keep only the facts
of each check-in, and removes that ceiling.

The [capacity suite](capacity.md) makes 5,000 check-ins in `gos`, in Fossil and in
Git, and compares the times of the last 10 commits with those of the first 10. The checkpoint
results above do not qualify this change.

## Glob source checkpoint and pending qualification

The prepared `glob` API and shared `test-glob` adapter port Fossil list parsing,
matching and SQL construction. See the [module guide](glob.md) and
[CLI grammar](cli.md#inspect-a-fossil-glob-list). The adaptation uses the existing
selected libSQL 0.10.0 engine, with an exact direct `libsql-ffi` dependency and
default features disabled. The 2026-11-21 focused graph comparison retained all
126 nonroot packages and complete edges/features, with one `libsql-ffi` 0.10.0
provider.

The 37 files under `evidence/glob/` and `evidence/glob-provider-integration/`
retain the donor's exact historical bytes. The earlier execution used 0.9.30.
Its 20 unchanged `glob.test` families, 100 through 119, and coverage results
remain historical observations. They do not qualify the present source.

The focused checkpoint built both product binaries and passed 3 CLI tests,
9 glob integration tests, 5 filtered library units (4 glob plus one existing
global-state control) and all 20 unchanged Tcl assertions. Controls cover all
four aliases, exact output and errors, raw arguments, first-match and NUL
boundaries, budgets and generated SQL through the selected engine. Non-Unix
argument conversion has source review only, with no cross-compilation or runtime
qualification.

At the checkpoint, `Cargo.toml` set the version of the Gossil crate to 0.9.0,
which was later released as `v0.9.0`. The current version of the crate is
0.52.0, and version 0.28.9 was released as `v0.28.9`. The `libsql-ffi`
provider is at 0.10.0, and its version is separate
from the version of the crate.

The focused tree
`a5583c3c6a73dda1a75ad1dd4c168efc06655c40` used a prospective checked-commit
prerequisite while actual parent remained `4250b873`.
[PR 47](https://github.com/rahuldave/gossil/pull/47) supplies typed commit and
cleanup causes. Strict Rust 1.100 lint
stopped at the prerequisite's `commit_checked` large-error lint. The owner's
local fix is synchronized, without a fresh qualification claim for that source
successor.

Confirm PR 47's accepted revision before final gates.
Then qualify the complete resulting tree, including the regression suite,
independent prose and review, API/site checks and the frozen-tree Just gates.
The focused checkpoint does not establish those complete gates.

Release, isolated installation of the exact merged binaries and complete
published HTML parity checks remain later delivery work. Preserve the default
installed previews until their separate replacement is authorized. Glob adds
no settings lookup, traversal, persistent selection or wildcard add/status.

## Recommendations

Use module guides and the generated API for library work. Next, run the relevant
Just checks and get independent review before a pull request to `main`.
