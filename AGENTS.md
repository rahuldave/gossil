<!-- begin lines of tasker, the tasker role, from agent_gest_git_skills at 9225e7b. -->
<!-- Last written to AGENTS.md by `just install --defaults tasker=git --clone agent_gest_git_skills=/Users/rahul/Projects/agent_gest_git_skills.worktrees/codex-release-bootstrap-fix --clean`. The record is parts."AGENTS.md" in .agents/stack.json. -->
Read and follow @.agents/instructions/tasker.md
<!-- end lines of tasker. `just uninstall tasker` removes them. -->
<!-- begin lines of prose, the prose role, from nossaifd at 7ab9e94. -->
<!-- Last written to AGENTS.md by `install_stack.py --target /Users/rahul/Projects/gossil --profile rust --defaults --clean`. The record is parts."AGENTS.md" in .agents/stack.json. -->
Read and follow @.agents/instructions/prose.md
<!-- end lines of prose. `just uninstall prose` removes them. -->

# Agent instructions

## Project context

- Project name: Gossil.
- Source directories: `src/` contains the inherited-test runner, delta and byte
  primitives, token codec, structural artifact parser, local storage boundary,
  Fossil glob matching (`src/glob.rs`), lexical filename simplification
  (`src/file_path.rs`) and check-in graph paths (`src/history.rs`). It also
  holds the Gest domain value converters (`src/gest_*_values.rs`), the Gest
  model port (`src/gest_model.rs`, `src/gest_model/`) and the read-only Git
  reader (`src/git_reader.rs`). The Git reader is the only module that uses gix,
  and its guide is `docs/git-reader.md`. `src/storage/` also holds
  the internal strict record codec, operation limits and metered queries
  (`command_codec.rs`, `operation_limits.rs`, `metered_query.rs`), and the
  metered content, policy and catalog routes in `content.rs`, `policy.rs` and
  `schema.rs`, which admit only the newest catalog. `tests/` contains controls,
  portable fixtures and the private storage composition test.
- Wikilinks: `src/wikilink.rs` is slice 1 of `wikilinks-amendment.md` of the
  specification, a public library API with no command. `parse` finds each
  `[[TARGET|LABEL]]` and `![[TARGET]]` of a Markdown text through pulldown-cmark
  `=0.13.6` with `Options::all()`, the parser of the terminal of Gest. It gives the
  row, the column, the byte offset, the target, the label, the anchor and the
  prefix of each link. A refusal that no SQLite file can change, such as a line
  break or a leading `/`, comes in `Wikilink::parsed`. It reads no SQLite file and
  does no I/O. `KindWord::of` tells a kind word from a prefix. The cases are in
  `tests/support/wikilink.rs`, and its guide is `docs/wikilink.md`.
- Links: `gos v links`, in `src/vcs_links.rs` and `src/storage/repository/links.rs`, builds
  slice 2 of the wikilinks amendment. `resolve_links` reads, in one snapshot of
  `open_read_only`, the Markdown working files of the code and of each native compartment that the
  working copy shows, or of `-r VERSION`. It resolves each link to a path, a folder, a task, an
  artifact, a change, a check-in or a point. With `-r`, each compartment resolves at the paired C
  of the version through `AtHead::Paired` of `part_at`, also at the head (WKL-05). With no `-r`, a
  pending add counts, an rm-marked path does not, and each compartment resolves at the C that the
  working copy shows. `point_candidates` of `change_at.rs` lists the points of a prefix.
  `LinksRequest.entities` reads the title and the description of a task, or the title and the body
  of an artifact or a change (`entity_sources`), as `gos v links task:ID|artifact:ID|change:ID`.
  Their path links resolve in the working copy where the command runs, and are refused by name
  with `--repository` and no working copy and over a Git worktree (WKL-08, WKL-13).
  `LinksRequest.private` is the check `gos v links --private` (WKL-12). Its `listed` keeps a refused
  link, a private target and a short body (`ResolvedLink.short`), and no path of the code that the
  tree of the check holds. `visible` of `vcs_links.rs` escapes the control characters and the
  bidirectional controls of each row of text. The command exits 0, 1, 64, 69 or 78. It exits 69
  for a path form at a root that holds `.git`, and with `--repository` and no working copy. It exits
  64 for `--private` with `--compartment`, a source of the second form or a `--path` of a working
  file of a compartment (`StorageError::usage`).
  `check_name` of `vcs_compartment.rs` refuses each kind word, and each name with the syntax of a
  link, as the name of a new compartment. The refusal of an unknown prefix lists only the names that
  a link can spell (`prefixes` in `links.rs`).
  `tests/links_cli.rs` holds WKL-T02 to WKL-T29, and its ignored oracle of WKL-T18 and WKL-T19,
  which `just tutorial-fossil` runs, checks the clones and the backlinks with stock Fossil.
- Gest tickets: `src/gest_ticket.rs` holds the shared emitter of creation
  tickets and the artifact and project kinds. `src/task_ticket.rs` holds the
  task kind. `src/storage/issue_ticket.rs` stores one private task or project
  creation in a catalog 25 repository and reads it again; its guide is
  `docs/issue-ticket.md`, and `just issue-ticket-interop` checks it with stock
  Fossil. `LocalOwnerRepository::open` admits these tickets beside private check-ins.
  Its `init_private_project` also binds one project to the registered checkout
  in `g_project_binding` and `g_checkout_project`, and `bound_project` reads that
  binding. `bind_live_project` binds the one live project to another checkout, so
  `issue init` in a second checkout shares the project of the first, and `gos v fork`
  binds the new working copy the same way. Admission
  accepts both tables empty, or one binding row in each for each bound checkout,
  all naming one project.
  `g_identity` and `g_contributor` stay required-empty.
- Source registry: `src/change_record.rs` and `src/change_record/` encode and read
  the records of planned changes, with their carriers (`record-encoding.md` of the
  specification). `src/storage/change_store.rs` writes a record as a private payload
  and a private attachment carrier on a private Gest artifact, in one transaction, and
  `admit_records` and `admit_locations` replay them in the full proof.
  `gos v source add` and `gos v source list`, in `src/vcs_source.rs`, register a Git
  worktree and list the entries. `init` writes the `g_compartment` row `main`, and
  `issue init` the row `issues`. This build writes the kinds `compartment`,
  `logical_change`, `planned_for`, `change_version`, `change_point`, `change_done` and the
  `implements` role of `issue_change_link`, with the withdrawal of a point in
  `g_change_supersedes`. Each table of catalog 25
  that they do not fill stays
  required-empty. `just record-oracle` checks an
  entry with stock Fossil.
- Source locations: `gos v source locate REG_ID --path PATH [--default] [--replace LOC]` and
  `gos v source forget REG_ID --path PATH`, in `src/vcs_source.rs` and
  `src/storage/source_location.rs`, add, move and remove a location of a Git entry. A location
  is a row of `g_source_location`, and all rows of one entry hold one common Git directory.
  `locate_checks` refuses a worktree with no anchor commit of the entry, a root of another
  entry and another clone, before any write. `forget` removes the row, its current change and
  a default that names its root, and keeps the entry, the records and the post-commit hook.
  `SOURCE_LOCATION_RULE` and `GIT_CHECKOUT_RULE` of `change_store.rs` are fixed-cost guards of
  each write, and `admit_locations` replays the rows in the full proof. `find_source` of
  `src/vcs_change.rs` takes the deepest location that holds the current folder, so each
  location has its own current change. `tests/source_locate_cli.rs` holds the cases.
- Source publish: `gos v source publish REG_ID [--dry-run]`, in `src/vcs_source.rs` and
  `src/storage/source_publish.rs`, builds slice 5 of step 9. `publish_source` makes public, in one
  transaction, the creation of the ticket of a Git entry, the payload of its declaration and its
  carrier, as `fossil publish` does. It removes their `private` rows and ledger rows and adds them to
  `unclustered`. It adds no `unsent` row, because Fossil 2.29 fails a whole push that sends an
  attachment to a clone that already holds it. It writes the config row `gossil-compartment:LABEL`
  with the privacy `shared`, and runs the full proof before it commits. It refuses `main`, `issues`
  and each native compartment (CMP-T23), and refuses while the restore guard stands. Each location, change, point and
  task stays private. `published_ticket_refusal` and `attachment_privacy_refusal` there are the rule
  of a published entry.
  `refuse_exposed` runs both, and the guard of the tables that stay empty runs the second.
  `prove_ticket` takes `PUBLIC_ISSUE_ROWS` for a public creation, and `admit_records` and
  `expect_shared_tables` admit the three artifacts as public. `tests/source_publish_cli.rs` holds the
  cases, and its ignored oracle, which `just record-oracle` runs, checks both clone forms and a push.
- Compartments: `gos v compartment new NAME`, `edit NAME`, `list` and `show NAME [--paths]`,
  in `src/vcs_compartment.rs`, build slices 1 and 2 of step 6 of the compartment addressing
  amendment. `new` writes a native registry entry with the role `agentic`, through
  `write_private_records`. Its ticket holds the path patterns in the J field and ticket
  column `gossil_paths`, a JSON array. `src/compartment_paths.rs` checks a list, reads
  `--paths-from`, and finds two compartments that claim one pattern or one known path.
  With no `--path`, `new` takes the four `DEFAULT_PATTERNS`, less each
  pattern that another compartment holds. A name may not be blank, have white space at
  the ends, pass 255 bytes, be `main`, `issues` or a kind word of a wikilink in any case,
  or equal another name ignoring case. It may not hold the syntax of a wikilink, by
  `prefix_syntax` of `src/wikilink.rs`. A pattern whose first part can match `.gossil` in any case is refused. Only a shared compartment, `main` or a published Git entry,
  has a config row `gossil-compartment:NAME` (D3, as changed on 2026-12-09), because a
  stock clone of the SQLite file keeps every config row. `check_compartment_config` in
  `change_store.rs` refuses each other row, and `refuse_equal_patterns` refuses two
  compartments with one pattern, in the full proof. Each write of a new native compartment runs
  `refuse_overlaps` against the tracked paths. `issue init` makes the compartment `agent`
  with the four patterns, through `ensure_agent` in `src/product/issue_init.rs`, in a
  second transaction after the project. It leaves out each pattern that a compartment
  holds in any case, and skips when a compartment is named `agent` in any case. `tests/vcs_compartment_cli.rs` holds the cases, and its
  ignored oracle, which `just tutorial-fossil` runs, checks that no clone of the SQLite
  file holds a private compartment.
- Ticket changes: `edit` adds or removes patterns, or replaces the list with `--paths-from`,
  through `edit_compartment_paths` in `src/storage/paths_edit.rs`. It writes one private ticket
  change, a J patch of `gossil_paths` and `updated_at`, which
  `compartment_paths_change_bytes` in `src/gest_ticket.rs` emits. Its D card is the clock, or 1 ms
  after the newest D card of the ticket. `store_change` in `src/storage/issue_ticket.rs` writes its rows from
  the replay of the proof. `derive_change` and `replay_changes` replay each change of a ticket in
  `admit_issues` and `prove_ticket`, so `verify` and each write admit only such a change. An edit
  keeps each rule of `new`. It refuses a list that would take a path from a compartment in three
  cases. A working copy tracks the path for it, or keeps it for an undo, or a check-in C of any branch
  of the compartment holds it (point p, slice 2 of the compartment branches amendment). `branch_paths` in
  `compartment_branch.rs` gives the newest C of each path, and the refusal names it.
- Changes: `gos v change start task:ID [--path PATH]` and `gos v change show CHANGE|task:ID`, in
  `src/vcs_change.rs`, build slice 1 of step 8 of the compartment addressing amendment.
  `find_source` there finds the source of PATH. It is the deepest registered Git worktree that holds
  PATH, which `check_location` checks first, or else the working copy, unless its root holds `.git`.
  `start_change` in `src/storage/change_start.rs` finds the live changes of the task for that source in
  one write transaction. With none it writes the implicit change, a private artifact with the title of
  the task, its `logical_change` declaration and its `planned_for` link, through
  `store_private_records` of `change_store.rs`. With one, it takes that change. It then writes the
  `g_current_change` row of the location, `checkout:ID` for a working copy, which `close_checkout`
  deletes. With two or more it writes nothing. `check_change` and `check_link` in `change_store.rs` hold
  the rules of the two kinds, for the writer and for `admit_records`, which compares `g_change` and
  `g_change_issue` with the replay. `admit_current_changes` checks each row of `g_current_change`.
  The three tables are not on the required-empty list. Rules in `require_recording_empty_tables`
  check that each of their rows names a change, a task, a location or a checkout that exists. `tests/vcs_change_cli.rs` holds the cases, and its ignored oracle, which
  `just tutorial-fossil` runs, checks that no clone holds a change.
- Change bind: `gos v change bind --commit OID [--path PATH] [CHANGE|task:ID]`, in
  `src/vcs_change.rs`, builds slice 2 of step 8. `read_commit` reads the commit through
  `src/git_reader.rs`, and `bind_target` finds the change, the current change by default, which must
  have the Git source of PATH. `working_copy` finds the working copy of PATH through
  `admitted_working_copy` in `src/vcs_open.rs`, the admission of each command run there. No
  `.gossil` folder at or above PATH gives a point with no C and a warning. Each `.gossil` folder
  that the admission refuses gives exit 78, before any write. `write_bind` in `src/storage/change_bind.rs` writes, in one transaction, the
  `change_version` record and one `change_point`. The point names the version, the shown C of each
  native compartment of that working copy, and the state of each task with an active link. A second
  bind of the same commit to the same change writes nothing when a live point has exactly its members. `check_version` and `check_point` in
  `change_store.rs` hold the rules for the writer and for `admit_records`, which compares
  `g_change_commit` and `g_change_point` with the replay. `change show` lists the versions and the
  points, each as `point:` and at least 10 hex digits.
- Change text and done marks. Slice 1 of step 9 builds `gos v change new`, `describe` and `done`, in
  `src/vcs_change.rs`. `new_change`, `describe_change` and `done_change` are in
  `src/storage/change_done.rs`. `new` writes a change with no task, through `write_change_entity` of
  `change_start.rs`, and makes it current. `describe` writes one private ticket change on the K of the
  change. It is a J patch of `title`, `body` or both, and of `updated_at`, which `change_description_bytes`
  in `src/gest_ticket.rs` emits. `derive_change` of `issue_ticket.rs` replays it for an artifact with
  no declaration and no paths. `done` writes the final `change_done`, which names each stored
  version, and with a version an `implements` link to each task of the change. It deletes each
  `g_current_change` row of the change, and closes no task. `check_done`, `check_implements` and
  `check_complete` in `change_store.rs` hold the rules for the writer and for `admit_records`, which
  compares `g_change_done` and the `implements` rows of `g_change_issue` with the replay.
  `LIVE_CHANGES` leaves out a done change, so `task:ID` then names none. `tests/change_done_cli.rs` holds
  the cases, and the ignored oracle of `tests/vcs_change_cli.rs` checks a description and a done mark.
- Points by hand: slice 2 of step 9 builds `gos v change link` and `gos v change unlink point:PREFIX`,
  in `src/vcs_change.rs` and `src/storage/change_link.rs`. `link` resolves each `--checkin [NAME:]HASH`,
  `--version OID` and `--task ID`. It refuses a check-in that no working copy can show, by `unavailable_in`
  and the rule of a purged working file, and writes
  one private `change_point`, or nothing when a live point has the same members. `unlink` writes a
  successor with `active: false` that names each head of the relation ID. `check_point` and
  `check_successor` in `change_store.rs` hold the rules for the writer and for `admit_records`, which
  compares `g_change_supersedes` with the replay. Reads leave out a withdrawal. `show` lists a
  withdrawn point separately, and `show --at` and `point:PREFIX` leave it out. `PointVersion::one_of`
  refuses a point with two check-ins C of one compartment. `tests/change_link_cli.rs` holds the cases, and the ignored oracle
  of `tests/vcs_change_cli.rs` checks a point by hand and two withdrawals with stock Fossil.
- Commit points: slice 3 of step 9 builds `gos v commit --change CHANGE|task:ID`. A commit with a
  current change, or with the option, writes a native `change_version` of its code check-in and one
  private `change_point`, in the transaction of the commit, through `write_commit_point` in
  `src/storage/change_commit.rs`, after `RecordingPhase::Fingerprint` of `record_tracked_files`.
  `commit_change` there chooses the change in the transaction and refuses a change of a Git source.
  `CommitOptions.change` carries the request, and `None` writes no point. `commit_change` in
  `src/vcs_change.rs` resolves `--change` before the commit. `check_version` and
  `check_native_version` in `change_store.rs` admit a native version only of a check-in of the code
  with at most one parent, stored before the version. `tests/commit_change_cli.rs` and
  `tests/support/storage_change_commit.rs` hold the cases, and the ignored oracle of
  `tests/vcs_change_cli.rs` checks a commit point with stock Fossil.
- Change hooks: `gos v change bind --head`, `change hooks show` and `change hooks install
  --hook post-commit` build slice 3 of step 8. `head_commit` in `src/vcs_change.rs` reads `HEAD`; an
  unborn `HEAD` exits 78, and a detached one binds. `snapshot` first runs `add_paths` with
  `AddOptions.compartments_only`, which walks only the start folders of the native patterns
  (`snapshot_starts` in `tracking.rs`), never `.git`. Then it runs `commit_with_options` with
  `CommitOptions.compartments_only`, which leaves the code out of the commit and turns the
  preparation off. The add, the commit and the bind are three transactions. A commit that the
  change already has gets no snapshot, so a second `bind --head` records no check-in and finishes a
  bind that stopped after its commit. The working copy at PATH must be that of the current folder.
  While `undo_saved` finds a saved state of undo, the snapshot records nothing, because a commit
  clears that state.
  `src/vcs_change/hooks.rs` holds the hook text and the install. The install writes only
  `post-commit` in the hooks folder of the common Git directory, by descriptor, with `O_NOFOLLOW`,
  mode 0755 and a `linkat` that never replaces an entry. It refuses `core.hooksPath` at any level,
  a hooks folder that is a symbolic link and an existing hook with other bytes, and keeps a hook with
  the same bytes. `source add` and `hooks install` print the lines of `.git/info/exclude` through
  `exclude_lines` in `src/vcs_source.rs`, and Gossil never writes them. `tests/change_head_cli.rs`
  holds the cases. The ignored oracle of `tests/vcs_change_cli.rs` checks a snapshot with stock Fossil.
- Read-back: `gos v change show --at git:OID|checkin:HASH|task:ID|PREFIX` and the version name
  `point:PREFIX` build slice 4 of step 8. `points_at` in `src/storage/change_at.rs` reads, in one read
  snapshot, each point that names REF from `g_change_point` and `g_change_commit`. A prefix must
  name one Git commit or one check-in that a point names, and the refusal of two lists each prefixed
  form. `unavailable_in` names a check-in that the SQLite file no longer holds, and each working file
  of it that `gos v purge` removed. With `--repository`, `show --at` opens the SQLite file with no
  working copy. `point_version` there resolves `point:PREFIX`, of 10 to 64 hex digits, which
  `version_name::point_prefix` checks. `read_version` in `compartment_read.rs` gives `cat` and `diff`
  the C of each compartment of the point, and the one check-in of the code that it names
  (`PointRead::code_member`), and `point_parts` limits them to those parts. It refuses
  `--compartment main` for a point with no check-in of the code. `point_member` in `update.rs` gives
  `update` and `checkout` the one check-in that the move takes, as `--compartment NAME HASH` does,
  `main` included. `version_name::not_a_task` refuses
  `task:ID` as a version name in every command. `version_name::no_point` holds the words that refuse
  `point:PREFIX`. `revert` gives them through `takes_no_point`, before its transaction, and `select` of
  `update.rs` for a command that reaches it with a point.
  `point_note` in `update.rs` gives the note of `update` and `fork` when a C of the point differs from
  the C that the working copy shows after the move, a held compartment included. It names `revert -r` with the hash of that C, and
  no revert when the working copy shows no check-in of the compartment. `tests/change_at_cli.rs` holds the cases.
  The macro `code_of` in `change_at.rs` is the one rule of the code of a point. It gives each check-in member
  of the code, or, when the point has none, the check-in of each native version. `point:PREFIX`,
  `checkin:HASH`, a bare prefix and `task list --branch` read it, and `git:OID` finds only a Git commit.
- Issue reads: `src/product/issue_read.rs` parses, selects and prints the tasks of
  `task list` and `task show`. `task list` reads them through `list_private_issues`,
  and `task show` through `find_task` and `verify_issue`. The text output is
  provisional, and the JSON output is Gest's. Its guide is
  `docs/issue-read.md`, and `just issue-read-oracle` compares the JSON with a reference `gest`.
  `task list --branch NAME` (slice 4 of the compartment branches amendment, CBR-T27) keeps the tasks
  that a live point names beside a check-in of the code on the branch NAME, as a member or as a native
  version. `tasks_on_branch` in `src/storage/change_at.rs` does it, and reads the list and the points in
  one snapshot. `check_branch_tasks_name` checks NAME before the open. A NAME that no branch of the code
  holds exits 1. `tests/task_branch_cli.rs` holds the cases.
- Issue demo: `tests/issue_demo.rs` runs the walk-through of the user guide
  `docs/issues.md` on the real binaries. `just issue-demo` runs its ignored part,
  which reads the demo repository with stock Fossil and checks that Gossil refuses
  a copy after `fossil rebuild`. It then pushes the demo repository to a stock
  clone, and checks that `verify`, a commit and `task create` still pass.
- Git reader guard: `clippy.toml` bans the gix write paths, and `just lint`
  forbids them with `-F clippy::disallowed_methods -F clippy::disallowed_types`.
  `tests/git_write_lint.rs` proves each ban. Add a probe line for each new entry.
- Local guides: `docs/conformance.md`, `docs/delta-encoder.md`,
  `docs/delta-decoder.md`, `docs/blob-primitives.md`, `docs/token-codec.md`,
  `docs/local-storage.md`, `docs/native-storage.md`, `docs/artifact-parser.md`,
  `docs/glob.md`, `docs/file-path.md`, `docs/history.md`, `docs/git-reader.md`, `docs/wikilink.md`,
  `docs/task-ticket.md`, `docs/gest-ticket.md`, `docs/issue-ticket.md`, `docs/issue-read.md`, `docs/issues.md`, `docs/vcs.md`, `docs/fossil.md`, `docs/tutorial.md`, the ten Gest value guides
  `docs/gest-*-values.md`, `docs/gest-model.md`, `docs/local-records.md` and
  `docs/development-plan.md`.
- Product specification: `~/Projects/AIProjectInfra/docs/gossil/README.md` and its linked pages.
- Workflow playbook: `.agents/skills/gtw/references/gest_codex_workflow.md`.

The executable `gossil-conformance` is development infrastructure. It runs
explicit reference or candidate configurations, preserves evidence and rejects
failed or incomplete suites. It implements no Gossil engine behavior.

The library also implements bounded delta application, exposed by
`gossil vcs test-delta-apply ORIGIN DELTA TARGET`. It creates deltas through `gossil vcs test-delta-create` and checks
both directions through `gossil vcs test-delta`. The local libSQL boundary owns database lifecycle and exclusive transactions.
The CLI also exposes `vcs init` and `vcs new` through `gossil` or `gos`, with
`v` as the group alias. These create an empty repository without a checkout. See
`docs/cli.md` for the separate native `vcs open` contract.

Every other `gos v` command that needs a checkout finds it as Fossil does.
`infer_selection` in `src/vcs_open.rs` reads the repository and the checkout from
the nearest `.gossil/checkout.json` at or above the current folder. Admission
refuses a given `--repository` or `--checkout` that disagrees with it. `tree_paths`
there turns each `--path` relative to the current folder into a path from the root,
and `status` prints each path from the current folder. `init`, `open`, `verify`,
`backup`, `lock` and `unlock` keep their explicit repository.

A write without `--user` takes the default user in the order of Fossil's
`user_select`, through `src/vcs_user.rs` and `src/storage/repository/default_user.rs`.
The order is the `g_vvar` row `default-user` that `gos v user default NAME` sets, the
`config` row `default-user`, then `GOSSIL_USER`, `USER`, `LOGNAME` and `USERNAME` that
name a login of the table `user`. It prints `User: NAME (from SOURCE)`. A commit no
longer needs `--all-tracked`. `tests/infer_selection_cli.rs` checks each command, and
`just path-oracle` compares the paths from a subfolder with the pinned Fossil.

The private `src/product/help.rs` table gives product, group and command help.
It must list every command that `src/product.rs` dispatches. Unknown names exit 2.

Its issue table holds the Gest command tree of the `issue` group, or `i`. The
parser in `src/product/issue.rs` walks that table. It runs `init`, in
`src/product/issue_init.rs`, `task create`, in `src/product/issue_task.rs`,
and `task list` and `task show`, in `src/product/issue_read.rs`. It refuses
each other recognised command with status 69.

`issue init` needs a checkout from `vcs init` and `vcs open --root`, and
writes a private project ticket and its binding in one transaction. The shared
helper `open_issue_repository` in `src/product/issue.rs` opens the repository of
an issue command through the published locator, and `IssueFailure` maps errors
to the CLI-05 statuses 78 and 74.

`retry_locked` in `src/vcs_open.rs` runs
each command that opens an existing repository, except `vcs open` and `vcs fork`,
a second time after a `database is locked` refusal, which comes after the busy timeout
of 15,000 ms, or after a `locking protocol` refusal of the WAL. `is_locked`
tells these refusals apart by the SQLite result codes 5 and 15, not by their
text.

The read commands `info`, `status`, `timeline`, `log`, `cat`, `diff`, `verify`,
`capture list`, `capture export`, `links`, `task list` and `task show` open through `LocalOwnerRepository::open_read_only`.
It holds one deferred read snapshot under `PRAGMA query_only`, so in WAL mode a
read takes no write lock and writes no row. Only a read that closes the last
connection moves the WAL into the file, as SQLite does. `just read-lock-oracle` reads such
a repository with stock Fossil. A read of a file that the user may not write goes
through `read_mode` in `src/storage/repository/read_only.rs`, which makes no file
beside the repository, and a write command refuses such a file by name.

`issue task create` writes one private task in the bound project. It refuses
the Gest options that this build lacks with status 69. It refuses a task artifact over the artifact
ceiling of 2,147,418,109 bytes, or with a ticket row over 999,998,976 bytes, with
status 64. Like Gest, it reads a missing description, or a missing title from the
first `# ` heading, from stdin that is not a terminal. Task text and check-in comments
may hold `[`, stored as written. Backlinks are not built yet, so Gossil writes no
`backlink` row, and `just issue-ticket-interop` records what stock Fossil does
with such text.

Native local storage supports checkout-free initialization, then any number of
checkout registrations, as Fossil does. Each checkout owns its rows of the
per-checkout tables, keyed by `checkout_id`. Open checks only the facts whose cost
does not grow with the history. They are the catalog, the owner, the
configuration, the policy and the database facts of each registration, and it
refuses a row of a checkout that is not registered. Open reads no folder, so a
moved or deleted folder of one checkout blocks no other checkout and no `verify`.
Each command checks what it reads and writes, and `gos v verify` gives the full
proof of the history.

ID and exact-root views authenticate the folder of one registration;
the library methods publish no locator. The source `vcs open` adapter registers
or reopens a checkout and publishes or reconstructs its owner-local locator.
It requires `--repository` and `--checkout`, with `--root` for first
registration. A first registration refuses an ID or a root that overlaps
another checkout, then updates to the tip of trunk or to `VERSION`, as
`fossil open` does, through `MaterializeKind::Open` in `update.rs`. A `VERSION` of a
private branch puts the new working copy on that branch. Open without `--root` binds a moved folder or a moved
repository file again, through `rebind_checkout` in
`src/storage/repository/checkout_close.rs`, and refuses a copy.

`gos v close`, in `src/vcs_close.rs`, removes a registration through
`close_checkout`. It refuses unsaved changes as `fossil close` does, unless
`--force`, and closes a checkout whose folder is gone only with `--force`. It
refuses the last checkout of a repository with a check-in other than its
shared root; a task or a tag does not count. The walk of the
history is bounded by the sum of the generations of all checkouts and
`closed_generation` of `g_storage`. `tests/multi_checkout.rs` runs each command
with three checkouts, and `just checkout-oracle` compares two checkouts with two
`fossil open` of the pinned Fossil. The design is
`multi-checkout-amendment.md` of the specification.

New repositories start at catalog 25, the newest catalog. Every command refuses a
repository at catalog 2, or at catalog 4 to 24, with exit 78 and a message to create a
new repository; there is no migration. Initialization writes the `ticket-table`
config row, so a stock `fossil rebuild` keeps the Gest ticket columns. It also
writes the `hash-policy` row as `fossil init` does, so a Fossil read writes nothing. That
rebuild drops every `g_` table, and then every command exits 78 with a message
to restore a backup with `gos v backup --restore`.

Bound catalog1 creation and bounded private content operations remain supported.
Generic private content writes refuse catalog 25. The metered private put admits
only catalog 25, and the issue ticket writer and the record store are its two
callers. A fresh open admits the private ticket rows and the project binding that
the issue ticket writer writes.

One branch per working copy. A working copy has one head, the check-in that it is
at, public or private, and its branch is the branch of that head. The head lives in
`g_checkout.head`.

No working file has a scope, and catalog 25 has no table that holds one. The design
is the section "Owner decisions of 2026-12-08 (one branch per working copy)" of
`compartment-addressing-amendment.md` of the specification.

Compartment branches: slice 1 of `compartment-branches-amendment.md` of the specification.
`add` tracks a path that a pattern of a private compartment claims for that compartment, in the
column `compartment` of `g_vfile`. A commit records the code on the branch of the head, and the
working files of each changed compartment in a private check-in C, in one transaction, in
`record_tracked_files` of `recording.rs`.

In Gossil alone (no `.git` at the root) each C holds the
code card `T +gossil-code * HASH`, which names the new code check-in or else the head, and goes on
`gossil-compartment/ID/CODEBRANCH` (`code_branch_name`). The paired C of a code check-in X is the
newest C that names X, else the paired C of the first parent of X (`paired_c` in
`compartment_branch.rs`). A C follows the paired C of the head, or the shared root.

A commit of the
notes alone names the head, so the head must be the open leaf of its branch (`would fork`).
`commit --branch NAME` with notes alone writes a private code check-in with the tree of its parent.
`--scope shared` there exits 69 (`NOTES_SHARED`). Before a C that names X, `write_pins` writes a pin C
for each child of X on another branch that no C of the compartment names (CBR-05a). Each writer of a C
leaves out the purged paths.

Beside Git each C goes on `gossil-compartment/ID`, follows its tip, and
holds `T +gossil-git * OID` of `HEAD` (`git_head_oid`; an unborn `HEAD` exits 78).

`require_ready_checkout` refuses each write when the root gained or lost `.git` against the card of a
shown C (`refuse_card_change`). The table `g_code_card` derives the card of each C; `store_code_card`
writes it, `c_facts` in `recorded_history.rs` proves rules P1 to P5 for each C, and `CARD_ROWS` in
`verification.rs` refuses a row of no C.

`line_tips` admits several open leaves of
`gossil-compartment/ID/NAME` (`fork_of_notes`), and `walk_lines` ends such a line where it joins
another. `compartment_rows` gives the target of each compartment, the paired C of the head or the Git
tip, by `checkout_targets`; `validate_compartment_rows`, which the proof runs, finds none.
`tests/compartment_branches_cli.rs` holds the cases, and `just tutorial-fossil` runs its ignored
oracles with the pinned Fossil.

Fork: `gos v fork [VERSION] --root DIR --branch NAME [--scope shared] [--checkout ID]`, in
`src/vcs_fork.rs` and `src/storage/repository/fork.rs`, builds slice 6 of the compartment branches
amendment. It refuses `.git` at the root of DIR or of the working copy where it runs with exit 78. It
creates a missing DIR, only the last part of the path, and removes it again when it fails before its
transaction commits (`Made::remove`, which takes only that empty folder). It takes only a new or empty
folder, and the transaction checks again by descriptor (`first_entry` of `tracking/capture.rs`), so a
fork never writes the restore guard and its update meets nothing in DIR.

`fork_checkout` registers the
new working copy at the shared root through `insert_registration` of `checkout.rs`, the rows of
`register_checkout`, with the binding rule of the restore guard. In the same transaction it writes the
first check-in of NAME through `write_branch_first` of `private_branch.rs`, the one writer of `branch
new`, and counts it in the generation of the new working copy. It writes no C. When the SQLite file
holds exactly one live Gest project, it binds the new working copy to it through
`bind_one_live_project` of `issue_ticket.rs`, the rule of `bind_live_project` that `issue init` runs,
and the CLI prints `The new working copy shares the Gest project ID.`

The CLI then publishes
the locator and runs the update of `open` to that check-in, which takes each compartment to its paired
C. The ID defaults to NAME, and a taken or invalid ID names `--checkout`. `point:PREFIX` starts at the
code member of the point. `refuse_unshowable` of `update.rs`, the rule of `update`, refuses a version
that no working copy can show before any write.
A shared fork refuses while the guard stands.

When the update fails after the transaction, `noted` in
`src/vcs_fork.rs` gives a `Stopped` error, whose source keeps the exit status of the update. Its text
is the refusal of the update, then a line that names `gos v update NAME`, then `New branch: HASH` and
the line of the Gest project, if any. `qualified` changes the words of the refusal that are false after
a fork, by the tables `FALSE_AFTER_FORK`, `BEFORE_PLAN` and `AFTER_PLAN`. The table and the line that
names the update depend on whether the plan transaction of the update committed, which `first_update`
reads from its planned version. `tests/fork_cli.rs` holds CBR-T35 to CBR-T43 and the
binding of the Gest project, and `just tutorial-fossil` runs its ignored oracle.

Take-in: `src/storage/repository/take_in.rs` brings a working copy to the target of a
compartment. In Gossil alone the target is the paired C of the head, and over a Git worktree the tip.
In Gossil alone `update`, `checkout` and `open` move the code and every compartment to the paired C
of the version in one plan (`update_checkout` of `update.rs`). A version with no paired C removes the
working files of the compartment (`no_check_in`), and `point:PREFIX` moves the code to its code
member, with a note when a member C differs. `update --compartment` and `checkout --compartment` exit
69 there. Over a Git worktree `update VERSION` moves the code only.

A version whose code holds a working file of a compartment takes it as code and moves that
compartment to no C, and a commit refuses an edit of it while the paired C holds it, also with
`--compartment main` (CBR-T26). A move can leave a compartment at no C, by a version with no paired
C or into that held state. It then refuses a pending add of a working file of the compartment by name,
before any write, as it refuses a pending add of the code.

A commit takes in each behind compartment in the transaction of the commit, writes its C on the tip,
and writes the working files through the update journal after the commit, so the next write finishes
a take-in that stopped. `plan_take_in` runs `build_plan` of the update engine, which refuses two edits
of one working file (`two_edits`) and an untracked working file in the way. `held_back` keeps a
compartment at its C when its tip holds a path of the code, or a path below or above one; the command
goes on with a note. The key `undo_compartments` of `g_vvar` names the C that each compartment showed
before an update, for `undo` and `redo`, and `check_undo_state` in `undo.rs` proves it.

Over a Git worktree add takes only the paths of the compartments, and commit refuses a
change of the code (`GIT_CODE`). `tests/compartment_add_cli.rs` and `tests/compartment_take_in_cli.rs` hold the cases, and
the ignored `stock_fossil_reads_compartment_check_ins_and_no_clone_holds_one` and
`stock_fossil_reads_a_take_in_and_no_clone_holds_one` of `tests/vcs_compartment_cli.rs`,
which `just tutorial-fossil` runs, check a rebuild, an open at a C, both clone forms and a
push with the pinned Fossil.

Capture: `gos v capture --from PATH --as NAME [--compartment NAME]`, in `src/vcs_capture.rs`,
builds slice 1 of step 7. `capture_from` in `src/storage/repository/capture_from.rs` records each
regular file of PATH at `.gossil/capture/NAME/REL` in a new C, and keeps every other path of the C
that it follows, less each path that a purge removed. In Gossil alone the new C names the head and
follows its paired C, after the pin C of `write_pins`. As a commit does, the capture adds the new C
and each pin C to the generation (CBR-05a). Over a Git worktree it follows the tip of
`gossil-compartment/ID`.

`tracking/capture/outside.rs` walks PATH by
descriptor, skips symbolic links and special files, and refuses a working copy by path and by device
and inode, the SQLite file, a Fossil repository by its header, and `.gossil`. `Fence::add_root` in
`outside.rs` counts a stored device and inode while the root still has it. For a moved root it counts
them only in a folder that holds `.gossil`, so a folder that reuses the inode of a deleted working copy
is read.

A captured path is no working file. `working_part` and `captured` in `compartment_branch.rs` leave it
out of each map of a C to a working copy, such as the rows, the take-in, update, status and the diff with
the working files. `working_part` also leaves out each working file that a purge removed. `with_captured` makes each commit keep the captured paths of the
parent C, and the commit then leaves out each path that a purge removed.

`checked_name` in `tracking/capture.rs` admits a captured path in `cat`, `diff` and `purge`, and in
the manifest of a check-in C. `may_hold_captures` in `recorded_history.rs` is the one rule of which
check-in may hold a captured path. Only a private check-in on a branch `gossil-compartment/ID` may hold
one. `manifest_files` refuses it in each other manifest as an invalid tracking path, as Gossil 0.69.0
did. So `verify` and each write refuse a stock commit of such a path, and name the arrivals.

Capture writes no working file. It moves the working copy to the new C only when the working part
of the tip is the part that the working copy shows. It then also moves the `vid` of its saved undo
rows, unless the `undo_compartments` row of `g_vvar` names the compartment.
`tests/capture_cli.rs` holds the cases, and the ignored
`stock_fossil_reads_a_capture_and_no_clone_holds_one` of `tests/vcs_compartment_cli.rs` checks a
rebuild, an open at a C, both clone forms and a push.

Capture export: `gos v capture export [-r VERSION] --as NAME --to DIR [--compartment NAME]` and
`gos v capture list [--compartment NAME]`, in `src/vcs_capture/export.rs`, build slice 2 of step 7.
`capture_export` and `capture_list` in `src/storage/repository/capture_export.rs` run in one read
snapshot, take no write lock and write no row. Export selects one C, the tip with no `-r`. Before any
change on disk, it refuses artifacts that stock Fossil added and no proof admitted (`ARRIVED`), an
unknown NAME and a version that is no C. It also refuses a purged file, paths that one folder cannot
hold, a reserved name, and a path with a part `.git`, `.gossil` or `.fos`.

Export refuses a DIR at the path of the SQLite file or a sidecar, and a DIR with a part `.git`.
`resolve_dir` refuses a DIR at which anything exists, and a DIR in a working copy or `.gossil` by
`inside_working_copy` of `tracking/capture/outside.rs`, the one rule of `capture --from`. `Staging` in
`tracking/capture.rs` makes a folder of the export beside DIR, mode 0700. The writes go into it through
`Pass::private` and the writer of `tracking/capture/write.rs`, which make each file 0600, or 0700 when
executable, and each folder 0700. `Staging::move_to` then moves it to DIR by `native_rename_new`, which
never replaces an entry, and a stop removes it by descriptor.

`c_named` in `compartment_read.rs` lets the refusal of `update` and `checkout` to a C name
`gos v capture export`. The cases are in `tests/capture_cli.rs`.

Compartment reads: `status`, `diff`, `cat`, `timeline` and `log` read the code and each
compartment that the working copy shows (D1). Each takes `--compartment NAME`, where `main`
names the code. `src/storage/repository/compartment_read.rs` holds `ReadScope`,
`checkout_status`, `read_version` and `part_at`. A version names a check-in of one part. In Gossil
alone each other part goes by the code card, from a C to its code check-in and from a code
check-in to its paired C. Over a Git worktree each other part takes the C that the same commit
wrote, found by its receipt, or else its newest check-in up to that date.

In Gossil alone `timeline --compartment K [-r VERSION]` lists the first-parent chain of K from the
paired C (`chain_start` and `c_chain` in `reading.rs`), and each C of a timeline carries the key
`code`. `branch list` leaves out the compartment branches.

`revert -r V` writes the code of V and the paired C of V into each part. With `--compartment K` and
no path it writes every working file of K (`KEPT` for a path that V lacks or whose bytes a purge
removed from V).
`--branch B` and `--compartment main` of `purge files` purge the versions of the code and keep each C.

`walk_recorded_lines` of `recorded_history.rs` walks the code
or one branch of a compartment for `recorded_timeline_part` of `reading.rs`. The reads stay
in one read transaction. `tests/compartment_read_cli.rs` holds the cases, and its ignored
oracle, which `just tutorial-fossil` runs, compares cat, diff and timeline with the pinned Fossil.

Compartment writes: `commit`, `revert`, `undo`, `redo`, `update` and `checkout` take
`--compartment NAME` too. `compartment_option` in `src/vcs_open.rs` parses the option and
`--compartment=NAME` for every command, and the write resolves the name through `read_scope`.
`CommitOptions.compartment` limits `record_tracked_files` to one part, and a partial commit
runs `forget_racy_times` first. `outside_scope` in `compartment_read.rs` refuses a path of
another part in revert. Undo and redo with the option take back the saved state only when
`saved_parts` in `undo.rs` finds that part alone, and `swap_part` swaps its rows. `update` and
`checkout` move one compartment through `plan_move` in `take_in.rs` and `part_version` in
`compartment_read.rs`, and keep the code rows.

`tests/compartment_write_cli.rs` holds the
cases. Its ignored oracle, which `just tutorial-fossil` runs, checks that a commit of one
compartment writes no public artifact.

The recording library requires the complete tracked set and all six fields of the
expected `CheckoutView`. Like Git, it does not read a
file whose size, time, inode and change time match its checkout record, unless the record is
racy or `--hash` is given. It reads, hashes and stores each other file one at a
time, under ceilings for each file, artifact and row, and admits exact
history projections. Working files remain unchanged. CLI status
prints A, R, E (edited), D (pending removal) or ! (missing), with no scope column.

A commit reads, hashes and compresses its files, and makes the deltas of their old
versions, before it takes the write lock. `prepare_commit` in
`src/storage/repository/recording/prepare.rs` does this work in a read transaction,
and keeps the compressed bytes in a spool file with no name. The write transaction
makes every decision from its own rows, and takes a prepared result in place of a
read. Its final recheck proves that each prepared file kept the facts of its read.
When one did not, the commit rolls back and runs once more without the preparation.
A test that controls the reads inside the transaction turns the preparation off with
`Unprepared`.

When a write gives up on the write lock, `describe` in `src/storage/lock_holder.rs`
names the process that holds it, with its command and start time. It asks the kernel
with `fcntl(F_GETLK)` on byte 120 of `REPO-shm`. The kernel drops the lock of a
process that ends, so a crashed holder is never named.

`checkout_changes` in `src/storage/repository/edits.rs` is the one check for
edits, and it writes nothing. It reads a file only when its size, time, inode and
change time do not show whether it changed, when the record is racy, or with
`--hash`.

`g_vfile` and `g_undo_vfile` keep the inode and the change time, as Git's index
does, and `src/storage/repository/signature.rs` holds the rule. A file that a
command cannot open is judged by size and time alone, as in Fossil. Status takes
`--hash`. A commit with no change stores the new time of each file that it read.
It also stores the racy stamp in the row `racy-stamp` of `g_vvar`, which
admission accepts beside the three native keys. Each command that writes
`g_vfile.mtime` must store the stamp.

Both executable and group aliases accept `rm`, with the alias `forget`, and
`commit`. `gos v scope` is gone. `rm`
marks a recorded path `deleted=1` in `g_vfile`, as `fossil rm` does, and drops
a pending addition at once; it never deletes a working file.

Commit requires a comment.
Without `--date-override`, or with `now`, a commit, a branch or a tag takes its
date in its write transaction, through `clock_date` in `recording.rs` and
`after_newest` in `src/date_option.rs`. The date is the clock in UTC, or one
millisecond after the newest check-in or control artifact when the clock does not
pass it, so such a command never fails the order of the dates. When that newest date
is more than one day after the clock, the command needs `--allow-future`. A given
date more than one day after the clock needs `--allow-future` too. A given date must
follow every check-in of the repository, private branches included (`latest_checkin`
in `recording.rs`), and the refusal names the newest date.

`fifty_commands_dated_by_the_clock_all_pass` in `tests/multi_checkout.rs` runs 50
such commands at once in 50 checkouts of a repository locked by `gos v lock`.
`just clock-oracle` unlocks a copy, and checks with the pinned Fossil that a rebuild
of the copy keeps their dates and their order.

A commit records every tracked file on the branch of the head, with the head as its
one parent, in `record_tracked_files` of `recording.rs`. From the root or a public
head it writes a public check-in S, byte for byte `fossil commit`. From a check-in W
of a private branch it writes the next W, as `fossil commit` on a private branch does.
A commit with nothing to record exits with status 1, as `fossil commit` does.

It reads the comment from `-m`/`--comment`, or from a file or standard input with
`-M`/`--message-file`, as `fossil commit -M` does, up to 999,994,880 bytes, so that
the comment and the actor fit one row of `event`.
It leaves each marked path out of the manifest, drops its row, and
refuses a missing tracked file by name. `just remove-oracle` compares rm and
commit with the pinned Fossil.

`commit --branch NAME` starts a private branch from any head, as `fossil commit
--private --branch NAME` does. `commit --branch NAME --scope shared` starts a shared
branch from a public head. `--scope` in any other form exits 69 with `SCOPE_REFUSED`
of `src/vcs_recording.rs`, before any write. `CommitOptions` carries `branch`,
`shared`, `close`, `tags` and `dry_run`.

Private ledger: each private artifact that Gossil writes gets a row of
`g_private_ledger`, keyed by its RID, in the transaction that writes it. The
ledger holds file content, manifests, control artifacts, tickets, and the payloads and
carriers of the record store. They are written through `recording_put_payload` in `recording.rs` and the metered
put in `src/storage/content.rs`. `make_public` in
`src/storage/content/deltify.rs` publishes an existing private file version whose
bytes a public commit records, and deletes its ledger row in the same transaction.
A commit moves the head to the new check-in. Catalog 22 has no receipts of
publication.

`walk_recorded_history` in `src/storage/repository/recorded_history.rs` walks
`trunk`, each shared branch, each private branch and the side lines. A commit
must start from an open leaf of the branch of the head, as in Fossil, so a commit at
the leaf of a fork is accepted. Any other start is refused
as `would fork`, unless `--branch NAME` starts a branch there. A fossil commit flag
that this build lacks and a positional FILE are refused.

`-n`/`--dry-run` rolls the commit back, and for a public commit prints the `PUBLISH`
line of each path whose bytes it would make public. `just shared-oracle` compares
public check-ins with the pinned Fossil, its rebuild, its open and a stock clone.
It checks a private branch beside them with a rebuild, an open at each check-in,
both clone forms, `FILE` and `file://`, and a push. None of them may hold a private
hash, path, branch or comment. `verify` admits the cluster
artifact that a stock Fossil server writes into the Gossil file when a clone
pulls and `unclustered` holds 100 rows or more, in `admit_clusters` of
`src/storage/repository/history_proof.rs`. It also admits a checkout fingerprint
that holds the receive record of such a cluster, which an update after the pull
stores.

Public artifacts: Gossil does not tell the public check-ins that it wrote from those
that stock Fossil wrote, by a push back, a pull or a stock command on the file.
Fossil's rules check each public check-in and each public control artifact
(`WalkedCommit.fossil_rules`). The walk in `recorded_history.rs` reads each public
check-in on its branch, and a fork as a side line from `side_lines`.

`line_tips` takes the newest open leaf of a branch by date as its tip, as `fossil
update trunk` does. Each other open leaf is a fork. `Line::read` in `update.rs` joins
each fork through `join_side`, so plain `update` moves a working copy on a fork to
the leaf of that fork. `join_side` also joins, through first parents, a branch that
starts from a check-in of a fork, a branch that starts from a public check-in that a
read leaves out on a reserved name, and a working copy on no branch. It refuses a
private check-in on the way. Only the private check-ins count against the bound of
the generations.

Reads set `WriteTransaction.lenient`, so they show what the proof refuses, except a
delta manifest and a public Q card that names a private check-in. The proof
replays stock renames, merges, cherry-picks, `fossil branch new`, tags, closes,
`fossil amend`, wiki pages (`admit_wiki` in `stock_artifacts.rs`) and
unversioned files. It refuses a public leaf of a `gossil-private/` name, with a
recovery. It also refuses a wiki P card that names another page.

`refuse_exposed` in `recorded_history.rs` is the one rule of the public
artifacts. `verify` runs it in both proofs, and each write runs it in
`check_recording_state` of `recording_admission.rs`. Open and reads run it only
when the check of a checkout registration refuses, through
`registration_or_exposed`, so that a `fossil publish` of the private tip names
the artifact. A read whose working copy is at a private check-in that a stock
`fossil publish` made public goes on, and prints the note of `published_head` in
`src/vcs_open.rs`, from `published_private_head` in `update.rs`.

Tag-check table: the rule and `admit_controls` read the T cards of each control
artifact from `g_control_card(rid, uuid, cards)`, through `control_cards` in
`src/storage/repository/control_cards.rs`. They parse only a control artifact whose
row is missing, names another hash or holds bytes that do not decode, and a write stores that row in its own
transaction. A stock command that adds a control artifact adds no row, so the next
write parses it. The full proof runs `prove_control_cards` first. It refuses, by its
artifact, a row that differs from a full parse, a row that names no control artifact,
and a missing row of a control artifact at or below the mark of `g_admitted`.

Each check of `check_recording_state` in a write runs the rule and
`admit_arrivals`, and so does a second check in the same transaction. This build has
no temporary triggers that let a second check skip them. On bulk commits such triggers
cost about 50 µs for each working file, more than the second check costs. `docs/capacity.md` has the
measurements.

The rule refuses a public artifact that names a private one, in `plink`,
`cherrypick`, `mlink` or a T card of a public control artifact. It refuses a
public row of `tagxref` for the `tkt-` tag of a private task or project, which
stock `fossil ticket change` writes. It refuses a public stock cancel, a `-sym-`
card, of a tag name that only private artifacts name. Stock `fossil tag cancel`
of a private tag writes one in a control artifact, and stock `fossil branch new`
from a check-in with a private tag writes one in the new check-in. A name that
the manifest of a public check-in adds (`public_checkin_adds`), or that another
public control artifact adds, is public, and a public stock add of a private
name is accepted, because it publishes the name.

It refuses a row of `g_private_ledger` whose artifact is no longer in Fossil's table
`private`, and names the artifact. A stock `fossil publish` leaves that state. So
does a public check-in that names the bytes, by a push, a pull or a stock commit.
It also refuses a ledger row that names no artifact. It also
refuses a T card that this build does not read, through `refuse_unread_card` in
`private_branch.rs`, and an event of a kind that it does not read, such as a
technote, through `refuse_unread_events` in `stock_artifacts.rs`.

Keep no second copy of these conditions in another check. Its recoveries are
`EXPOSED_RECOVERY`, `CHECKIN_RECOVERY`, `FOREIGN_RECOVERY` and `PUBLISHED_RECOVERY` in
`recorded_history.rs`. The check of the tables that stay empty refuses a public attachment on a private
task or project, which holds the ticket ID, through `attachment_refusal` in
`stock_artifacts.rs`, with `Do not push this file`.

The ledger part of the rule admits only the empty file and a phantom. It refuses
other equal bytes by a push, a pull or a stock commit, because Fossil makes public
each file that a public check-in names, even when the sender held only its hash.
`g_receive` and `g_admitted` stay, for the check of the receive records and for
admission at arrival.

Admission at arrival: `admit_arrivals` in `recording_admission.rs` runs in each
write after `refuse_exposed`. When stock Fossil added a blob or a receive record
above the mark of `g_admitted`, it runs `full_proof` of `verification.rs`, the
function that `verify` runs, and then moves the mark. So a write admits exactly
what `verify` admits of the artifacts that arrived since the mark.

A stock command that rewrites rows in place adds no artifact and no receive record,
so a write does not see it and `verify` does. Fossil's `ticket_rebuild` runs in
`fossil configuration pull ticket`, the ticket setup page and `fossil
test-ticket-rebuild`. With the ticket settings that Gossil wrote, the proof admits its
rows and those of `fossil test-crosslink`.

The proof admits any `tkt_id`, through `issue_tables` of
`issue_ticket.rs`, and an `event` date within 1e-8 of a day of the D card, through
`event_matches` of `issue_ticket.rs` and `history_proof.rs`. The `mtime` of a check-in
event, the root included, may also be lower than the D card by up to 30 steps of Fossil's
`time_fudge`. A push or a pull of a stock child dated less than two seconds after its
parent, or before it, writes them. `fudged_date` in `recorded_history.rs` holds that rule, and `omtime` must
still match the D card.

`fossil
test-content-erase` of the newest artifact leaves the mark past the file, and every
command refuses it with `MARK_PAST`. Only `verify` sees the erase of an older
artifact, or a rebuild after a change of `ticket-title-expr` or `ticket-status-column`,
which writes other ticket event comments. A write goes on, because no fact of fixed
cost shows either.

`name_arrivals` names the new artifacts in a refusal of the
proof. A read prints a note through `unadmitted_arrivals`, in `admit` of
`src/vcs_open.rs`. Keep one proof: never give a write its own copy of a check.

Admission in `recording_admission.rs` accepts a `backlink` row whose source is a
public check-in or a wiki tag, and refuses any other row.

`other_leaves` in `stock_artifacts.rs` gives the `NOTE:` and `WARNING:` lines of
`status`. When the head of the working copy is no longer a leaf, the first
other open leaf of its branch in RID order that follows it gets the `NOTE:`, and each
other leaf a `WARNING:` of a fork. `just shared-oracle` runs `tests/stock_fossil_writes.rs`, and the
guide is the section "Public artifacts that stock Fossil adds" of `docs/vcs.md`.

`add` of a directory, or of `.` for the root, walks it as `fossil add DIR` does,
in `Pass::walk` of `src/storage/repository/tracking/capture.rs`. It reads the
settings `ignore-glob`, `clean-glob` and `dotfiles`, and takes `--dotfiles`,
`--ignore` and `--clean`. Add reads no byte of a file, and gives no path a scope.
`just add-oracle` compares the walk with `fossil add DIR`.

Three rules of `add_paths` come from the path patterns of the compartments (slices 2 and
3 of step 6). `tests/vcs_add_directory_cli.rs` and
`tests/compartment_add_cli.rs` hold the cases.

- The patterns guard add. `Claims` in `src/compartment_paths.rs` holds the patterns of
  each native compartment, from `path_claims` in `path_roles.rs`, then each
  `DEFAULT_PATTERNS` entry that no compartment holds. A pattern claims a path that it
  matches exactly or with ASCII case folded. A claim of a native compartment carries its
  ID, and add tracks the path for it. `Pass::walk` skips each new path that only a default
  pattern claims as `Found::Claimed`, into `AddOutcome::claimed`, and add refuses such a
  named path unless it is a tracked working file. A tracked path stays tracked
  (decision 4). `refuse_claimed_adds`, which `record_tracked_files` runs, refuses a
  commit of a pending add of the code that a pattern claims. The config row `gossil-agentic-glob`
  and `gos v roles` are gone, and each command refuses that row.
- On a shared branch the walk of `.` adds new working files only below the top-level
  folders that the working copy tracks. It gives each other new top-level name in
  `AddOutcome::held`, and the CLI prints each one and exits 3 (`HELD_STATUS` in
  `src/vcs_tracking.rs`). The tracked folders are those of the head check-in and of
  every `g_vfile` row. A head with no file and no rm-marked row, even with pending adds,
  and a private branch, take every new working file.
- When the root holds `.git` (decision 9), add refuses each path that no private
  compartment claims, with exit 1, and commit refuses a change of the code. `Pass::git_worktree` looks it up
  relative to the held root, with no gix. `source add` prints the lines for
  `.git/info/exclude`, never `.gitignore` (R2).

Every command reads content that Fossil stores as a delta, through the one chain
reader in `src/storage/content.rs`, with no ceiling on the chain length. `verify`
proves every chain first, as the "Delta storage" section of
`docs/native-storage.md` says. `gos v commit` stores the old version of each
changed file, and the parent manifest, as deltas, as `fossil commit` does, in
`src/storage/content/deltify.rs` and `src/storage/repository/recording_deltas.rs`.
`just delta-oracle` runs one history in `gos` and in the pinned Fossil, and
checks that both store the same deltas. A delta replaces its row by a `DELETE`
and an `INSERT` with the same values, in `shrink_content`, so that SQLite merges
the mostly empty page of an old manifest.

`update` and `checkout`, or `co`, in `src/vcs_update.rs`, move the working copy to
any version of any branch and write the tree of that version, as `fossil update`
does. The version becomes the head, so the working copy is then on its branch.
Plain `update` goes to the open leaf of the branch of the head, through
`plain_target`. `trunk` names the tip of `trunk`, and `tip` the newest check-in.
`prev` and `next` stay on the chain of commits of the version. The journal keeps one
old and one new head, in `old_head` and `new_head` of `g_journal`.

The engine is `src/storage/repository/update.rs`, and its descriptor-relative writer is `tracking/capture/write.rs`. The plan
transaction writes `g_journal` and `g_journal_file`, and the next write command
finishes an update that stopped, through `finish_update`. A commit from a
version that is not the leaf of its branch is refused. `just update-oracle` compares
the chains of commits and the trees with the pinned Fossil.

`revert`, `undo` and `redo` live in `src/storage/repository/undo.rs` and
`src/vcs_revert.rs`. Revert and update save the state that they replace in
`g_file_undo` and `g_undo_vfile`, with the keys `undo_available`,
`undo_checkout` and `undo_cmdline` of `g_vvar`, as Fossil does. Each writes
through the update journal, which reads bytes that the repository lacks from
the saved row. A commit and a checkout clear the saved state. Admission checks
the saved state in `check_undo_state`, with the three undo keys of Fossil. `just update-oracle` also compares revert,
undo and redo with the pinned Fossil.

`cat` in `src/vcs_cat.rs` prints recorded files of a version through
`cat_files` in `src/storage/repository/file_read.rs`. It reads the tree of one
version. It selects the version by the names of `update`, with the version of the
checkout when `-r` is absent, as `fossil cat` does, and reads each `--path` through
the one chain reader. It refuses a missing file in Fossil's words, and `-o`,
`--out` and `-R` with status 69. `just cat-oracle` compares it with
`fossil cat -R` at every version of each branch, and in a stock Fossil checkout
of a copy.

`diff` in `src/vcs_diff.rs` shows the changes of tracked files through
`diff_files` in `src/storage/repository/file_diff.rs`, as `fossil diff` does. It
compares the working files with the version of the checkout or of `-r`/`--from`,
or two versions with `--to`, and finds the changed files as `status` does. The
unified text of Fossil's `text_diff`, with its byte order mark and binary rules,
is in `src/diff/unified.rs`. It refuses each other `fossil diff` option with
status 69, also in the form `--name=value`, through `refused_flag` in
`src/vcs_open.rs`, as cat does. `just diff-oracle` compares it with
`fossil diff` between each pair of versions and on the same working edits.

`tests/fossil_update_revert_cases.rs` maps each case of Fossil's `update.test` and `revert.test` to a test or a deviation.

VCS guide: `tests/vcs_guide.rs` runs each command of the user guide
`docs/vcs.md` on the real binaries and compares the output, with each hash named
in the order of its first use. Its default test leaves out the stock Fossil steps
of the section "Share files with a team", and `just tutorial-fossil` runs them.
Change the guide and the test together.

Tutorial: `docs/tutorial.md` takes a new user through each command for files and
tasks that this build runs. `tests/tutorial.rs` runs each of its commands on the
real binaries and compares the output. It shares the helpers of
`tests/support/guide_transcript.rs` with `tests/vcs_guide.rs`. `just tutorial-fossil`
also runs the stock Fossil steps of its sharing section. The job `check` of the
release workflow runs `just tutorial-fossil` after `just check`.

Stock Fossil guide: `docs/fossil.md` names each command of `fossil help -a` of
the pinned Fossil, and gives a verdict for each tested command line on a Gossil
repository file. It says what a stock clone gets after each Gossil action.
`tests/fossil_guide.rs` builds a fresh repository for each case, runs the stock
commands, works out each verdict and compares it with the page. Its ignored
tests need the pinned Fossil, and `just tutorial-fossil` runs them in about one
minute. Change a row of the page and of the test together.

Each PR that adds or
changes a user-visible command updates the tutorial and its test in the same PR.
It also moves the feature out of the section "Not yet in Gossil".

Keep the detail in `docs/vcs.md`, `docs/issues.md` and `docs/cli.md`, and link to
them from the tutorial.

Version names: `src/storage/repository/version_name.rs` reads each name of a
version, for update, checkout, cat, diff, revert and fork. It takes the keywords, a hash
prefix, a branch or tag name, and the prefixes `private:`, `shared:` and `tag:`. A
plain name that both scopes hold is refused. A plain name that starts like a date
selects a branch or tag of that name first. `point:PREFIX` names a point, which only
update, checkout, cat, diff and fork take, and `task:ID` exits 1. Dates and every other
prefix exit 69.

`branch list`, `branch current` and `branch info`, in `src/vcs_branch.rs` and
`src/storage/repository/branches.rs`, read the branches as `fossil branch` does.

The timeline gives the `branch` and `tags` of each check-in. `line_tips` in
`recorded_history.rs` finds one tip for each branch and scope. A public leaf of
a name other than `trunk` is a shared branch, and it refuses a public leaf of a
`gossil-private/` name and a leaf with no branch.

Private branches: `src/storage/repository/private_branch.rs` holds `branch new`,
`branch close` and `branch reopen`, and the admission of their control
artifacts in `admit_controls`. `commit --branch NAME` writes the first check-in
W of a branch in `record_tracked_files` of `recording.rs`, from any head. W holds
every tracked file as private content, and has exactly one parent. The first W has
the T cards of `fossil commit --private --branch`, and cancels the branch of its
parent. Each later W has no T card.

Close and reopen write private control
artifacts, where stock Fossil writes public ones. `just branch-oracle` checks
the names, and a history of private branches against the pinned Fossil, a
rebuild, an open at each W, both clone forms and a push. The design is the
branch and tag amendment of the specification, as the one-branch decisions of
`compartment-addressing-amendment.md` amend it.

Shared branches: `branch new --scope shared`, in `new_shared_branch` of
`private_branch.rs`, and `commit --branch NAME --scope shared` write a public
check-in with the T cards of `fossil branch new` and `fossil commit --branch`.
`commit_with_options` in `recording.rs` takes `--branch` and `--close`, which
adds `T +closed *` and is refused on `trunk`. A plain commit on a shared branch must
be at the open leaf of its branch, and writes the next S there.

Branch rows: `trunk` is shared. Each other branch that Gossil makes is private unless
Fossil's table `config` holds the row `gossil-branch:NAME` with the value `shared`.
`write_check_in` in `recording.rs` writes it, through `record_shared_branch` in
`branches.rs`, in the transaction of the first public check-in of a branch. So
`branch new --scope shared` and `commit --branch NAME --scope shared` write it, and a
dry run writes none.

`refuse_branch_rows` in `branches.rs` runs last in `refuse_exposed`, so `verify`
and each write run it. It refuses a row with a value other than `shared`, and a row
whose name `new_branch_name` refuses. It refuses a row whose branch holds a private
check-in. A public branch with no row is never refused here, even beside a private
branch of the same name, as after a pull, a stock `fossil branch new` or a SQLite file
of 0.59.0. A stock `fossil publish` is refused earlier, by the ledger part of
`refuse_exposed`.

`branch list` keeps Fossil's lines, where a `#` marks a private branch. The cases
are in `tests/vcs_branch_cli.rs`. `stock_fossil_and_the_branch_rows` there, which
`just branch-oracle` runs, checks them with the pinned Fossil.

`branch close` and `branch reopen`
write one public control artifact for the shared leaves, and a private one, with
its ledger row, for the private leaves. `shared_branch_facts` in
`recorded_history.rs` proves each S of a shared branch. `just branch-oracle`
also checks a history of shared branches, and a working copy that moves from
`release-1` to a private branch, against the pinned Fossil.

Tags: `src/vcs_tag.rs` parses `tag add`, `cancel`, `list` and `find`, and
`src/storage/repository/tags.rs` plans and reads them. `save_control` in
`private_branch.rs` writes each control artifact, private unless `--scope shared`
on a public check-in, and `admit_controls` proves them, each public one by Fossil's
rules. `commit --tag NAME` puts `T +sym-NAME *` in the new check-in, public or
private. `validate_recorded_history` compares each
`tagxref` row of a tag with its newest card. A new branch cancels only the branch
of its basis. `just branch-oracle` also checks a history of tags against the
pinned Fossil, a rebuild, both clone forms and a push.

`tag add` on an open leaf prints a `NOTE:` while a native compartment exists and any working copy of
the SQLite file is in Gossil alone. It says that a later commit of notes alone or a capture there
changes what the tag gives. `unfixed_notes` in `compartment_branch.rs` is the one rule, and
`unfixed_note` in `src/vcs_tag.rs` the one text. `commit --tag` prints it for each tag of its new
check-in, and `branch reopen` for each tag of a leaf that it reopens (slice 2 of the compartment
branches amendment and its follow-ups, CBR-T07).

Catalog 8 adds `closed_generation` to `g_storage`, and lets the `g_journal` row
of a first update lift the pending version to two above the new generation, in
`next_pending` of `src/storage/repository/update.rs`. Catalog 9 adds `g_receive`,
the receive records that Gossil wrote, with the time of each, and `g_admitted`,
the mark of what the file admitted. Catalog 10 adds the tables of all five slices
of the compartment addressing amendment of the specification, the column
`compartment` of `g_path_scope`, and the ticket column `gossil_declaration`.

Catalog 11 drops `g_path_scope`, `g_checkin_scope`, `g_pending_path`, the
`g_selector` tables, `combined_head`, the pair columns of `g_journal`, the column
`scope` of `g_undo_vfile` and `undo_head` of `g_checkout_compartment`. It renames
`shared_head` to `head`, and the journal keeps `old_head` and `new_head`. Catalog 11
keeps the lift of `next_pending` and the `CHECK` of `g_journal` that requires it. The
lift served the scope step of an add, which is gone, so a later catalog can lower it.
Catalog 12 drops `g_public_receipt` and adds `g_private_ledger(rid INTEGER PRIMARY
KEY)` and the tag-check table `g_control_card`.

Catalog 13 changes only `g_purged` of
catalog 12. It adds a `CHECK` on `g_purged.artifact_hash`, so each hash there must be a
full SHA1 or SHA3-256 hash in lowercase hex. Its key is the hash and the path, where
catalog 12 keyed it by the hash alone, so one hash can name several paths. Catalog 14
adds only the ticket column `gossil_paths` to `ticket` and `ticketchng`, and the
`ticket-table` row names it.

Catalog 15 changes only the check of the marker of
`g_storage`, which names catalog 15. Gossil 0.62.0 took the agentic paths from the config
row `gossil-agentic-glob`. So it must not write a SQLite file of 0.63.0, and its open
refuses marker 15. Each command refuses that config row by its name, through
`refuse_roles_row` in `recording_admission.rs`.

Catalog 16 adds the column `compartment` to `g_vfile` and `g_undo_vfile`, the registry
ID of the compartment of a tracked row, or NULL for the code, and names catalog 16 in the
check of the marker. Gossil 0.63.0 refuses marker 16, so it never commits a working file of
a compartment on the code branch.

Catalog 17 changes only the check of the marker of `g_storage`, which names catalog 17.
Gossil 0.68.0 writes private ticket changes of the path patterns of a compartment, and
0.67.0 does not read them. It would claim a path by the old patterns, and could add the
path as code and make its bytes public. So 0.67.0 refuses marker 17, and each command of
0.68.0 refuses catalog 16. The call is the orchestrator's of 2026-12-11.

Catalog 18 changes only the check of the marker of `g_storage`, which names catalog 18.
Gossil 0.72.0 writes a change, its `planned_for` link and the current change of a location.
Gossil 0.71.0 holds those tables empty, yet its `open`, `close` and `user default` write such a
SQLite file, and its `close` leaves the current change of the working copy that it closes. So
0.71.0 refuses marker 18, and each command of 0.72.0 refuses catalog 17. The call is the
developer's of step 8, slice 1, after review.

Catalog 19 changes only the check of the marker of `g_storage`, which names catalog 19.
Gossil 0.73.0 writes the versions and the points of a change. Gossil 0.72.0 and 0.72.1 hold
`g_change_commit` and `g_change_point` empty, so its `change show` would print `points: none
yet` for a change with points. So 0.72 refuses marker 19, and each command of 0.73.0 refuses
catalog 18. The developer made the call in step 8, slice 2, and it is still to be confirmed.

Catalog 20 changes only the check of the marker of `g_storage`, which names catalog 20.
Gossil 0.76.0 writes descriptions, done marks and `implements` links. Gossil 0.75.0 holds
`g_change_done` empty, refuses an `implements` row only as a row of a table that must stay empty,
and its proof refuses the ticket change of a description. Its `change show` prints neither the
description nor the done mark. So 0.75 refuses marker 20, and each command of 0.76.0 refuses catalog 19. The developer made the
call in step 9, slice 1, and it is still to be confirmed.

Catalog 21 changes the check of the marker of `g_storage`, which names catalog 21, and adds the
index `g_change_done_change` on `g_change_done(scope_key, change_key)`. Gossil 0.77.0 writes points
by hand and withdrawals. The reads of 0.76.0 would show a withdrawn point as live and read its
`point:PREFIX`, and its proof refuses a point by hand. So 0.76 refuses marker 21, and each command
of 0.77.0 refuses catalog 20. The developer made the call in step 9, slice 2, and it is still to be
confirmed.

Catalog 22 changes only the check of the marker of `g_storage`, which names catalog 22. Gossil
0.78.0 writes the restore guard. Gossil 0.77.0 does not read it, and would commit a private working
file in public after a restore. So 0.77 refuses marker 22, and each command of 0.78.0 refuses
catalog 21. The developer made the call with the guard, and it is still to be confirmed.

Catalog 23 changes the check of the marker of `g_storage`, which names catalog 23, and adds the
indexes `g_change_point_relation` and `g_change_point_change` on `g_change_point`. Gossil 0.79.0
writes a version of the native history. Gossil 0.78 reads each version as a Git commit, so its
`change show` would print one as a Git commit, and its `git:PREFIX` would find one. So 0.78 refuses
marker 23, and each command of 0.79.0 refuses catalog 22. The developer made the call in step 9,
slice 3, and it is still to be confirmed.

Catalog 24 changes only the check of the marker of `g_storage`, which names catalog 24. Gossil
0.81.0 publishes the entry of a Git repository. Gossil 0.80.0 reads the published attachment as a
public attachment on a private task, and refuses the SQLite file with a recovery that restores a
backup and loses the work since then. So 0.80 refuses marker 24, and each command of 0.81.0 refuses
catalog 23. The developer made the call in step 9, slice 5, and it is still to be confirmed.

Catalog 25 changes the check of the marker of `g_storage`, which names catalog 25, and adds the
table `g_code_card(rid, compartment_id, kind, code)` and its index `g_code_card_code`. Gossil 0.82.0
writes the code card on each C and pairs the notes with the code. Gossil 0.81.0 would read a C on
`gossil-compartment/ID/NAME` as no compartment branch and take its notes into the wrong working copy.
So 0.81 refuses marker 25, and each command of 0.82.0 refuses catalog 24 with exit 78 (CBR-08).
`the_catalog_24_of_0_81_is_refused_with_exit_78` builds catalog 24 from
`tests/fixtures/catalog24-from-25.sql`, and
`gossil_0_81_refuses_a_catalog_25_file_by_its_marker_and_fingerprint` checks the other direction.

Each command refuses every SQLite file at catalog 7 to 24, by its marker or its schema
fingerprint, with exit 78 and a message to create a new repository.

`the_catalog_23_of_0_80_is_refused_with_exit_78` in `tests/catalog_line.rs`
applies `tests/fixtures/catalog23-from-24.sql` after it, and
`gossil_0_80_refuses_a_catalog_24_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.80 refuses. `the_catalog_22_of_0_78_is_refused_with_exit_78`
applies `tests/fixtures/catalog22-from-23.sql` after it, and
`gossil_0_78_refuses_a_catalog_23_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.78 refuses.

`the_catalog_21_of_0_77_is_refused_with_exit_78` applies `tests/fixtures/catalog21-from-22.sql` after it, and
`gossil_0_77_refuses_a_catalog_22_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.77 refuses. `the_catalog_20_of_0_76_is_refused_with_exit_78`
applies `tests/fixtures/catalog20-from-21.sql` after it, and
`gossil_0_76_refuses_a_catalog_21_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.76 refuses. `the_catalog_19_of_0_75_is_refused_with_exit_78`
applies `tests/fixtures/catalog19-from-20.sql` after it, and
`gossil_0_75_refuses_a_catalog_20_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.75 refuses. `the_catalog_18_of_0_72_is_refused_with_exit_78`
applies `tests/fixtures/catalog18-from-19.sql` after it, and
`gossil_0_72_refuses_a_catalog_20_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.72 refuses. `the_catalog_17_of_0_71_is_refused_with_exit_78`
applies `tests/fixtures/catalog17-from-18.sql` after it, and
`gossil_0_71_refuses_a_catalog_18_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.71.0 refuses.

`the_catalog_16_of_0_67_is_refused_with_exit_78`
applies `tests/fixtures/catalog16-from-17.sql` after it, and
`gossil_0_67_refuses_a_catalog_18_file_by_its_marker_and_fingerprint` checks the marker
and the fingerprint that 0.67.0 refuses. `the_catalog_15_of_0_63_is_refused_with_exit_78`
applies `tests/fixtures/catalog15-from-16.sql` after it, and
`the_catalog_14_of_0_62_is_refused_with_exit_78` applies
`tests/fixtures/catalog14-from-15.sql` after it.
`the_catalog_14_fixture_has_the_fingerprints_of_catalog_14` checks both catalog 14
fingerprints. `gossil_0_62_refuses_a_catalog_17_file_by_its_marker_and_fingerprint`
checks the marker and the fingerprint that 0.62.0 refuses.

`the_catalog_13_of_0_61_is_refused_with_exit_78` applies
`tests/fixtures/catalog13-from-14.sql` after it,
and `the_catalog_13_fixture_has_the_fingerprints_of_catalog_13` checks both catalog 13
fingerprints. `the_catalog_12_of_0_58_is_refused_with_exit_78` applies
`tests/fixtures/catalog12-from-13.sql` after it,
and `the_catalog_12_fixture_has_the_fingerprints_of_catalog_12` checks that the fixture
gives both catalog 12 fingerprints. `the_catalog_11_of_0_57_is_refused_with_exit_78`
applies `tests/fixtures/catalog11-from-12.sql` after it, and
`the_catalog_11_fixture_has_the_fingerprints_of_catalog_11` checks both catalog 11
fingerprints. `purged_hash_check_admits_only_lowercase_hex_text_of_40_or_64_bytes`
checks the `CHECK` of catalog 13, and `purged_rows_are_keyed_by_the_hash_and_the_path`
checks its key. `the_catalog_10_of_0_56_is_refused_with_exit_78`
applies `tests/fixtures/catalog10-from-11.sql` after it.

Land: `gos v land BRANCH [-m TEXT | -M FILE] [--dry-run]`, in `src/vcs_land.rs` and
`src/storage/repository/land.rs`, builds slice 5 of the compartment branches amendment, the land of
the code and of the notes. `land_branch` writes, in one transaction, one public check-in L on `trunk` with the
tree of the tip of the private branch BRANCH, through `write_check_in` and `recording_put`, the
writers of a public commit. L has the tip of `trunk` as its one parent, so the check-ins of BRANCH
stay private, and each file that L adds or changes leaves the ledger. No working copy moves.

It refuses `.git` at the root, the restore guard, `trunk`, a compartment branch, an unknown or closed
branch and a purged file with exit 1, and a shared branch with 69. It refuses a branch whose first
check-in does not follow the tip of `trunk` (`refuse_moved_trunk`), a new path that a compartment
claims, and an empty land, with 1.

`plan_land_notes` plans one private C for each native compartment whose paired C at the tip of BRANCH
holds another tree than the paired C at the tip of `trunk`. The land writes it after L, in the same
transaction, through `write_c` of `recording.rs`, the one writer of a C of a commit, a pin and a land.
The C names L by its code card, holds the tree of the paired C of the tip of BRANCH, purged paths left
out, follows the paired C of the tip of `trunk`, and goes on `gossil-compartment/ID/trunk`. L and each
C count in the generation (`advance_branch_counters`). The land refuses with 1, in a dry run too, each
path that the notes of `trunk` changed after the last C that both paired C follow (`base_c`) and that
BRANCH does not hold (CBR-T31). The refusal names the command that copies each change.

`refuse_new_tops` refuses with 1 each top-level name of the tree of BRANCH that the tip of `trunk`
does not hold, in a dry run too. It runs `held_top` of `tracking.rs`, the one rule of the walk of
`add .` on a shared branch, over the folders of the tip of `trunk`. A tip of `trunk` with no
working file takes every name, as the first import of add does. The refusal lists each name and the
walk that shares it. The walk is `gos v rm` of its working files on BRANCH and a commit, the land, then
`gos v update trunk`, `gos v add --path NAME` and a commit.

`refuse_skipped_land` refuses with 1 each new path that the walk of `add .` on `trunk` leaves out,
in a dry run too, between the refusal of a claimed path and `refuse_new_tops`. It runs `skips` of
`WalkRules` in `tracking/capture.rs`, the dot-file rule and the patterns of `Pass::walk`, with the
settings `dotfiles`, `ignore-glob` and `clean-glob` of the SQLite file, on each folder of the path
and the path. It also runs `folder_left_out` on each folder, for a folder `.gossil`, and
`file_left_out` on the path, for a working file whose name Fossil reserves or that is a copy of
`gos v backup`. It does not refuse a path that the tip of `trunk` holds, and it refuses also when
`trunk` has no working file. The refusal lists each path, and the walk that shares it by a named
add on `trunk`. It gives no add for a path of `never_added`, whichever rule meets it first.

`tests/land_cli.rs` holds the cases
and CBR-T20, and its ignored oracle, which `just tutorial-fossil` runs, checks a rebuild, an open at
L, both clone forms and a push.

Purge: `gos v purge files PATH... [--branch NAME | --compartment NAME...] [--dry-run | --yes]`,
`purge list` and `purge --finish`, in `src/vcs_purge.rs`, build slice 1 of `purge-amendment.md` of
the specification, and its purge of a path of a compartment. A part is the code or one native
compartment, by the branch `gossil-compartment/ID` or `gossil-compartment/ID/NAME` of a check-in
(`part_of` in `purge.rs`). With no option, the commits of one part must name each path, else the
purge refuses and names the parts.

`--compartment NAME`, `main` for the code, may be repeated, and `--branch` refuses a compartment
branch. A purge of a compartment takes the path from each of its branches.

Slice 3 of the compartment branches amendment changes two rules there. The tip of a branch of a compartment may hold the path; only
the tip of a branch of the code refuses. And `refuse_shown` names, for each working copy whose code is
at a selected commit, that tracks a removed version or has a pending add in a selected part, the command
to run there. A working copy that only shows a selected C is no reason. For a compartment that the
take-in holds back, it gives the reason of `held_back` in `take_in.rs`.

Rule 5 of the proof refuses a working copy whose head of the code holds a purged file, in
`validate_recorded_tracking`. A working copy may show a C with a purged working file. `working_part`
leaves it out, so the working copy holds no row of it, and `ShownCompartment.purged` keeps it. `status`
prints `PATH: purged on DATE`, and `whole` gives it back as the parent of the next C, which leaves the
path out.

The rule of a purged working file is `purge_time` in `purge.rs`. `status`, `cat`, `diff`, `revert -r`,
`branch_paths`, `unavailable_in`, `capture export` and `refuse_unshowable` call it. The version still
holds the path, so point p counts it, and its refusal names the purge. `cat`, `diff` and `revert -r
--path` name the purge with `purged_line`, and `revert -r` of the whole working copy keeps such a
working file, of the code or of a compartment, on a line `KEPT     PATH: purged on DATE`.

`diff -r V` and `diff --from V --to W` print the line on standard output in the place of each other line of the
path, through `purged_lines` of `file_diff.rs`, and a pending add of the path prints `ADDED`.
`status` names it only while it prints no row of the working copy for the path. `change link` admits a
C with one and refuses such a version of the code. `tests/purge_compartment_cli.rs` and `tests/compartment_branches_cli.rs` hold CBR-T18, CBR-T24
and the purge of a captured path in Gossil alone.

`purge_files` in `src/storage/repository/purge.rs` removes the bytes of each
version of a path from the private commits, and keeps each commit and its hash. It sets `fid`
and `pid` of the `mlink` rows of the path to 0. It writes one `shun` row and one `g_purged` row
for each hash, under `secure_delete`. `finish_purge` then runs `VACUUM` and a WAL checkpoint, and
deletes the config row `gossil-purge-unwiped` when the checkpoint passes.

Each write of that row (`MARK_UNWIPED`) gives it a new value. A wipe deletes the row only when
the row still holds the value that the wipe read before it started, so a purge that commits during
a wipe keeps its row.

While that row exists, each command that opens the SQLite file calls `unwiped` in
`src/vcs_open.rs`, through `open_owner`, through `admit` or, in `verify --issue`, at once. The
exceptions are plain `verify`, which exits 1, and `purge --finish`, which is the wipe. A read and a
dry run print a note, and a write tries the wipe again. The checkpoint and the `VACUUM` of that
retry do not wait. A retry that fails with `SQLITE_IOERR` or `SQLITE_FULL` (`disk_failure`) prints
its cause, and the write goes on while the store stays usable. Each other failure stops the write.

A restore keeps the row of the SQLite file that it replaces, or of the backup, and then tries the
wipe with `open_owner`. `tests/purge_unwiped_sweep.rs` runs each command of the help table with the
row. It checks only the first name of each line of `gos v --help`, so a new command or a new
sub-form needs a case there by hand.

`prove_purges` holds the rules on `g_purged`,
`shun` and the state of each working copy, and each write and the full proof run it. Admission
accepts a `shun` row only when `g_purged` names its hash. The walk of `recorded_history.rs` and
`expected_links` of `history_proof.rs` admit a missing blob of an F card only when `g_purged`
names it with that path.

`tests/purge_cli.rs` holds PRG-T01 to PRG-T11, and `tests/purge_compartment_cli.rs` the purge of a
path of a compartment. `just purge-oracle` runs the ignored tests of both with the pinned Fossil. The guide is the section "Remove a path from the private commits" of
`docs/cli.md`, with a walk in `docs/vcs.md` and `docs/tutorial.md`. The masker of
`tests/support/guide_transcript.rs` hides the time of a purge.

`just capacity` measures many branches and tags, and a branch of a large tree,
against the pinned Fossil, in the cases many-branches and branch-large-tree of
`docs/capacity.md`.

Broader crosslinks, merge, propagating tags, hidden branches,
sync, the other Gest commands and the rest of issue-to-code binding remain planned work.

The library also exposes `recorded_timeline` and `RecordedCheckin` for complete
native ancestry of every branch, each check-in once, newest first, with the immutable shared root last. It preserves
full hashes and exact native metadata bytes, and checks each event user and
comment against the U and C cards of its manifest, within one transaction. It
reads no working-file contents and
makes no durable mutation.

The source CLI exposes `timeline` and `log` through
both executable and group aliases. It reads the repository and the checkout from
the locator of the current folder, then prints one page of ordered
NDJSON, or of the text of `fossil timeline` with `--format text`. The page holds 20 entries, or the entries that `-n`/`--limit` and
`--offset` choose, as in Fossil. `recorded_timeline_page` reads only the
manifests up to the end of the page, each under the ceilings of one artifact,
with no ceiling on the whole chain.

Opening admission, the API operation and serialization have separate finite
allowances. See
`docs/native-storage.md` and `docs/development-plan.md` for the contract and
focused qualification limits. The timeline delivery baseline is accepted
`4250b873` and released as `v0.8.0`. Those results do not qualify later glob source.

Backup: `gos v backup` in `src/vcs_backup.rs` and `src/storage/backup.rs` copies the
repository with `VACUUM INTO`, as `fossil backup` does, into a new file of mode 0600 that a
hard link or, with `--overwrite`, a rename publishes. `--overwrite` first runs the full proof of
`gos v verify`, because a stock change can break the proof and add no artifact. It refuses a
repository that the proof refuses, with exit 1 and a message that starts with `gos v verify
refuses the repository`. So it never replaces the last good backup with a refused file. A backup to a new
file still works.

`--restore BACKUP` keeps the repository
beside itself as `REPO.before-restore-TIME`, then writes the backup into it through the online
backup API of SQLite, so a WAL file beside it stays valid. It turns on the WAL of the
repository first. It takes the write lock before it copies `REPO.before-restore-TIME`, and holds
it to the end of the restore, so no commit of another process falls between the copy and the restore.

A second restore in the same second adds a counter, such as `-2`, to that name. A restore removes
each `.restore-PID-NANOS` copy that a stopped restore left, when its process is gone and the file is
a 0600 file of the user, and it warns when the repository file lies in a checkout folder. `gos v add`
skips the copies of `gos v backup` by name, through `backup_copy` in
`src/storage/repository/tracking/capture.rs`, and refuses an add of one by its path.

Restore guard: its cause is a folder that already holds working files meeting a SQLite file
whose path patterns were not written with those working files in view. These writes store the config
row `gossil-restore-guard`, in `src/storage/repository/restore_guard.rs`:

- each restore, and each backup copy (`snapshot` in `src/storage/backup.rs`);
- a `gos v open` that binds a moved SQLite file or builds a lost locator again;
- each registration of a folder that holds an entry other than `.gossil`, with a SQLite file that is
  not fresh.

A SQLite file is fresh when it holds no check-in other than the shared root, no native compartment
and no ticket. `insert_registration` of `checkout.rs`, which `register_checkout` and `fork_checkout` run, and
`rebind_checkout` call `guard_new_binding` in their transactions, and the test `each_registration_calls_the_binding_rule` fails for a registration that
does not. The restore writes it into its copy of the backup, so it holds in the one write. A backup
holds it, so a backup put back by hand is guarded too.

While it stands, `refuse_restore_guard` refuses
each public artifact in `recording_put_payload` of `recording.rs` and in `make_public`. So a commit
on `trunk` or a shared branch, its dry run, a shared branch and a shared tag refuse before any write,
and each private write goes on. `guarded` in `src/vcs_open.rs` prints the note.

`gos v backup --restore-done` lists, through `unclaimed_working_files` in `tracking.rs`, each
working file to check in each working copy. With `--yes` it clears the row only when the row still
holds the value that it read. `tests/restore_guard_cli.rs` holds the cases. The design is the section
"The restore guard" of `backup-amendment.md` of the specification.

Every message that asks for a restore
names `gos v backup --repository REPO --restore BACKUP`. `tests/backup_cli.rs` checks a backup
beside a writer and restores with several checkouts, and `just backup-oracle` reads a backup
with stock Fossil. A backup holds all private data.

Fossil lock: `gos v lock` and `gos v unlock`, in `src/vcs_lock.rs` and
`src/storage/repository/fossil_lock.rs`, add and drop one trigger named `user`
on `g_storage` (`FOSSIL_LOCK` in `src/storage/schema.rs`). Stock Fossil counts
it as its table `user`, so each stock command that opens the file as a
repository exits with `not a valid repository`. Both take only `--repository`,
and `lock` also takes `--status`, which prints the state and changes nothing.
A new repository is unlocked, and `gos v info` prints `fossil-lock`. The
catalog admits catalog 25 with and without that exact trigger, by two
fingerprints, and refuses every other trigger.

The section "Decision" of `fossil-boundary-amendment.md` of the specification
holds the owner decision of 2026-12-08. It builds no public Fossil file,
`docs/fossil.md` is the boundary, and the lock is an option for servers.
`tests/fossil_lock.rs` sweeps stock commands over a locked file in
`just tutorial-fossil`.

A backup keeps the trigger. A restore keeps the lock state of the repository. It
writes the pages from a copy of the backup of mode 0600, `Scratch` in
`src/storage/backup.rs`. That copy gets the state read under the write lock, so
the state holds in the one write. A
restore to a missing file takes the state of the backup. `restored` in
`src/vcs_backup.rs` prints the state when it differs from the backup or the
file was missing.

The source CLI also exposes `verify` through both executable and group aliases.
It runs the full proof of an explicit repository, or with `--issue` the proof of
one issue, and changes nothing. See the "Verify a repository" section of `docs/cli.md`.

## Commands and evidence

Use `just capacity` to compare `gos` with the pinned Fossil and with Git on large
trees, long histories, shared commits, many tasks and many branches and tags. It takes about 32
minutes, and writes one
JSON record of each case to a new folder under `evidence/capacity/`. Exit 1 means
an unexpected failure. Its small tier runs in `just check`. See `docs/capacity.md`.

Use `just oracles` to run each recipe that checks Gossil with the pinned Fossil or a
reference `gest`, such as `just issue-demo` and `just shared-oracle`, except
`just tutorial-fossil`, which the release workflow runs. It runs them all, after a
failure too, and prints the status and time of each. It takes about 14 minutes.
Exit 1 means a failure, and exit 5 a not-run.

The workflow `oracles`, in `.github/workflows/oracles.yml`, runs `just oracles` each
night on `main`, and on a run by hand. It builds the pinned Fossil and the reference
`gest` as the job `check` of the release workflow does. Exit 1 or 5 fails the job, so a
pass of the job means that every recipe ran and passed. No pull request or push starts
the workflow, and no merge waits for it. So still run `just oracles` before a release, and after each change to what
`gos i init` or `gos v` writes. Add each new oracle recipe to its list.

Use `just conformance CONFIG` for one suite and `just conformance-self-test`
for runner controls. Use generic `just setup` for native reference setup and
Cargo acquisition. On Linux it builds the pinned real references; on other
hosts it checks the existing tools without replacing them.

Use the installed Rust checks through Just, including
`lint`, `typecheck`, `test`, `integration`, `coverage-check`, `docstring-check`
and `api-check`. `just docs-check` checks the site and API docs.
`just typecheck` runs `just rustdoc-check` before its own type check. That recipe builds the
rustdoc with private items and fails on each warning, such as a broken
intra-doc link.
`just docs-build` renders the site. Do not weaken checks to get a pass.

`just typecheck` then runs `just doctests`, which runs each example of the doc
comments with `cargo test --doc`. So `just check` runs the doctests, in its step
`typecheck`. They are not in the step `test`, because the oracles call `just test`
many times. The doctests add about 25 s to a cold `just check` and 4 s to a warm one.

In a fix round, run `just quick`. It runs `cargo fmt --check`, `cargo clippy`,
`cargo check` and the unit tests, with plain `cargo test` and no coverage
build. It stops at the first failure. It skips the libSQL vendor and wrapper
checks, `just rustdoc-check` and `just doctests`, which run in `just typecheck` only.

In a fix round, also run `just integration-changed`. It runs only the test
targets that the change to the tree may break, with no coverage. It prints each
target that it runs or skips. Run the full `just check` once, on the final
staged tree.

Set `JNPROFILE_RUST_NEXTEST=1` in the shell, as the job `ci` of the check
workflow and the job `check` of the release workflow do. The `integration` step then runs through
`cargo llvm-cov nextest`, which runs several test binaries at once. On
the owner's Mac on 2026-11-25 the step took 142 s to 153 s. With `cargo test`
it took 323 s to 394 s, for the same 600 tests and the same coverage. The step
needs nextest, which `cargo install cargo-nextest --locked` installs.

`.config/nextest.toml` names the tests that run alone, with no other test
beside them. `scripts/check-ci-config.py`, a step of `just test`, checks the
file. The file must have exactly one override, of the profile `default`, and
that override holds only `filter`, `test-group` and
`threads-required = "num-test-threads"`. Each term of the filter must be a
plain `test(NAME)` or `binary(NAME)`, with no `=`, regex or glob. The filter
joins its terms with `|` or `or` only, and it must name each test that must run
alone.

The checker does not check that each name is a test. nextest refuses a
`binary(NAME)` that names no test target. With `JNPROFILE_RUST_NEXTEST=1`, the
`integration` step of jnprofile-rust fails on a `test(NAME)` that matches no
test. The checker also refuses `..` or `%2e` after the hash of a pinned
`raw.githubusercontent.com` URL. `scripts/test_ci_config.py` holds the 64 tests
of the checker.

`rust-toolchain.toml` pins Rust 1.100.0 with clippy, rustfmt and
llvm-tools-preview. CI uses the same compiler, so a local `just lint` gives
the same lints as CI.

The earlier misses of `just coverage-check` under 1.100.0
came from stale test binaries of 1.95.0 in the old cargo layout, and
jnprofile-rust 0.8 now cleans both layouts. Rust 1.100.0 does count an error
closure, such as `.map_err(|e| ...)`, as a line that never ran when no test
takes that path, though the call on the same line ran. Rust 1.95.0 counted
that line as run.

Do not set `RUSTUP_TOOLCHAIN`, because the variable takes the place of the
file. The API pages build with `nightly-2026-11-12`, and not with the pinned
toolchain.

After a release, run `just install-bin`. It builds the release binaries of the
current commit into `~/.cargo/bin`, and keeps the binary that it replaces as
`NAME-VERSION`.

`just worktree-new` copies `target/` from the primary checkout into the new
worktree by copy-on-write, so the first build there reuses the compiled
dependencies. The copy is never a link, because a shared build folder gives
false passes. The copy helps only when the primary checkout has a current
`target/`.

The copy also holds the coverage stamp of the primary checkout. The coverage
stamp is the file `target/llvm-cov-target/jnprofile-rust-build.txt`, which a
passed coverage run writes. With a stamp, the coverage build cleans only the
packages that differ from HEAD. With the stamp of the primary checkout, it can
then reuse test binaries of the commit of the primary checkout. So after
`just worktree-new`, delete the stamp in the new worktree:

```bash
rm -f target/llvm-cov-target/jnprofile-rust-build.txt
```

The next coverage build then cleans the whole workspace once.

The runner checkpoint is `evidence/runner-checkpoint-2026-11-17.json`.
It records executed macOS checks, not a final gate pass or Linux qualification.
The baseline archive is `evidence/baselines/`. Keep failed, blocked, skipped
and disabled-feature results distinct from passes. Generic skips mean
`not-run`; a capability observation must support `feature-disabled`.

Use `jlog run tclsh` for local Tcl 8.6.18 and `jlog run fossil` for the
Fossil 2.29 reference binary at `7e8ecf0ce4`. Tcl uses shared Homebrew storage
under the user's temporary exception. The Fossil build omits TLS and FUSE.
Ignored `.jlog` tools are explicit setup outputs on Linux. Existing tools remain
local prerequisites on other hosts. Worktrees may share them through `.worktreelink`.

## Ownership and delivery

The composed core topic is `gest/ruxnuror-core-integration`, based on accepted
encoder `6ea4c22aea10b49a759f26645166193597b165de`. It imports accepted blob,
token and database changes without claiming their source commits as ancestors.
The coordinator owns Gest commands, final staging, gates and the commit.
Independent workers preserve each other's files and immutable native evidence.
The database exposes lifecycle and admitted native content operations; arbitrary
SQL stays private.

`just install` uses package clones in `~/Projects`, including from worktrees.
`SKILL_PACKAGES_DIR` can override that location. Distinguish package sources,
installed skills, hook files and actual executions when reporting results.
Keep reusable workflow changes in their owning packages.

The public remote is `https://github.com/rahuldave/gossil`. Create reviewed
pull requests to `main` for subsequent delivery. The coordinator owns pushes,
GitHub changes and publication checks. The source-only release workflow checks
pull requests and tags successful pushes to `main`; it publishes no package.

The release job can commit a version bump as github-actions[bot] and tag that
commit. The protection of `main` requires a pull request and the checks, with
admins included, so GitHub refuses that push. Until the owner lets GitHub
Actions bypass it, a pull request whose commits ask for a bump raises the
version in `Cargo.toml` and `Cargo.lock` itself. The release job then pushes
only the tag.

A run of the release workflow by hand, with the input `tag`, runs `just check`
on the selected branch, checks that the tag exists and gives it as the output
of the job `release`. It makes no new tag. Gossil has no publish job, so the
run builds nothing from the tag.

The workflows follow the CI starters of agent_gest_git_skills. Each action is
pinned by the full hash of its commit. Each tool download, such as just, uv,
jlog 0.5.0, cargo-llvm-cov and cargo-nextest, must have the SHA-256 that the
workflow pins. The release workflow also installs jagt 0.6.4 that way. Each
job runs on `ubuntu-26.04`.

The job `check` of the release workflow builds `gest` from source. The source
is `https://github.com/rahuldave/gest` at `GEST_COMMIT`, the full hash of the
commit of tag v0.6.0. The build uses glibc and the compiler of
`rust-toolchain.toml`. The musl release binary of v0.6.0 is not used, because
it dies at random on SIGSEGV when it closes its database. The check workflow
runs no test that needs `gest`, so it does not build it.

The job caches the binary under a key of the runner image, the commit and the
compiler. A missed cache makes the job build `gest` again, in about 3 minutes.
The job checks that the binary prints `gest 0.6.0 (rahuldave)` and links glibc.
It then sets `GOSSIL_GEST_REFERENCE` to the binary.

The two tests that compare Gossil with `gest` run each case once. A reference
that dies on a signal fails the test. The version line does not tell builds
apart. The local `~/.local/bin/gest`, a later build of the fork, also prints
`gest 0.6.0 (rahuldave)`.

The check, release and oracles workflows restore a cache of the cargo registry and of
`target/`. Only a passed `just check` on a push to `main` saves it. The cache
key holds the runner image, such as `ubuntu26`, the compiler and a hash of
the files of `vendor/libsql-ffi`. With `JN_CI_PATH_DEP_TIMES=1`, the
workflows give those files a fixed old time, so cargo reuses their build.

The coverage stamp `target/llvm-cov-target/jnprofile-rust-build.txt` names
the commit of its build. The checkout has the whole history, so the coverage
build cleans only the packages that changed since that commit. So the release
workflow no longer removes the stamp after the restore.

The pre-push hook runs `pre_push.py` of the gate package. It runs `just ci`,
less each recipe that the pass of `just check` for the pushed tree ran.

The saved answer `docs-publish=yes` enables `just docs-publish` through
smalldocs 0.5.13. The main-only workflow also uploads the built site and deploys
it through GitHub Pages. Configure Pages to use GitHub Actions. A workflow
file and a successful build do not prove that the public site is live.

## Prepared glob boundary

`src/glob.rs` ports bounded Fossil list parsing, matching and SQL construction.
The source `test-glob` diagnostic uses the shared product entry for all four
executable/group combinations. Keep the single selected libSQL engine, the
`libsql` and `libsql-ffi` crates at version 0.10.0, and the vendored provider
patch. Only patterns are SQL-escaped; `glob_expr` requires a
trusted SQL expression, with untrusted candidate values bound separately.

The 37 retained glob evidence files describe historical source and 0.9.30
execution. Preserve their bytes.
The integration target of `tests/glob.rs` is now `glob_port`, so run it with
`just integration --test glob_port`. The evidence files keep the old command
`just integration --test glob`. A target named `glob` made each coverage run
rebuild the registry crate `glob` and libSQL.

The 2026-11-21 focused checkpoint built both binaries and passed
3 CLI tests, 9 glob integration tests, 5 filtered library units (4 glob and one
existing global-state control), and all 20 unchanged Tcl assertions. Its graph
comparison retained all 126 nonroot packages and edges/features with one
`libsql-ffi` 0.10.0 provider. At that checkpoint the Gossil crate version in
`Cargo.toml` was 0.9.0, since released as `v0.9.0`. The current Gossil crate
version is 0.91.2. The libSQL provider version 0.10.0 and the Gossil crate
version are separate numbers. Each version of the crate from 0.10.0 to 0.28.9
was released with its own tag, from `v0.10.0` to `v0.28.9`.

The checkpoint
used a prospective checked-commit prerequisite, with actual parent `4250b873`;
it did not establish accepted prerequisite ancestry or full frozen-tree gates.
Strict Rust 1.100 lint stopped at the prerequisite
`commit_checked` large-error lint. The owner's local fix is synchronized;
fresh qualification must cover that successor and the final accepted parent.
Do not infer
settings, traversal or wildcard tracking support from this module.

## Recommendations

Use the module guides for explicit bounds and lifecycle contracts.
Next, review the composed core and preserve the unchanged `delta1` evidence
and its qualifications. The library checkpoint has passed its recorded gates.
Next, qualify the prepared glob source on the accepted base before integration
and delivery; historical passes do not establish a current full-feature pass.
