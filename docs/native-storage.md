# Native local storage

[API: `LocalOwnerRepository`](api/storage.qmd#LocalOwnerRepository) gives the exact contract.

The storage API creates an empty native repository without a checkout. After
registration, its catalog 25 library can track paths and record the complete
tracked tree on the branch of the working copy, through one owned libSQL transaction.
A working copy is on one branch. A commit there records a public check-in on `trunk`
or on a shared branch, as the section [shared recording](#shared-recording) says, or a
private check-in on a private branch. General artifact
crosslinks, Gest projections and filesystem recovery remain planned.

Catalog names identify storage formats. Catalog1 binds a checkout at creation
and supports bounded private content bytes. Catalog 25 starts without a checkout
and supports any number of later registrations. Generic catalog1 content writes remain
separate from catalog 25 recording.

## Initialize without a checkout

`LocalOwnerRepository::initialize(path, InitializeOptions)` creates a native
repository without registering a checkout. Supply the project and local owner
identities, administrator, password, SQLite date expression, SHA1 selection and
finite content/parser limits. The API requires an explicit administrator.
It does not read environment variables or a preference database. The
[`vcs init` CLI adapter](cli.md#initialize-a-repository) supplies generated
identities and a password, and chooses the administrator from options or the
environment. It uses this strict catalog 25 contract; it does not bind a checkout.

Initialization normalizes the date for the root D card. It installs the native
default report, system users and administrator password digest. SHA1 selection
hashes the actual root with SHA1. Otherwise the root uses SHA3-256.
`initialization_identity()` returns the stored project-code and server-code
after checking admission.

Initialization also stores the setting `hash-policy`, as `fossil init` does. Its
value is `0` (sha1) with SHA1 selection, and `2` (sha3) otherwise. A stock Fossil
that opens the repository reads that setting and does not write it. Up to 0.28.8,
init stored the setting only with SHA1, so the first Fossil command on the
repository wrote it. No check of Gossil reads the setting, so a
repository without it still works.

This constructor installs catalog 25 with `checkout_count=0`. Its only nonempty
`g_*` tables are `g_storage`, `g_local_owner`, `g_receive`, `g_admitted` and
`g_compartment`, which holds the row `main`. The private ledger `g_private_ledger`
and the tag-check table `g_control_card` start empty.
[Check a repository](#check-a-repository) says what open, each command and
`gos v verify` check in a catalog 25 repository.

The full proof of `gos v verify` authenticates the single canonical empty root,
its native hash, date, event, branch tags and receive/index facts. The
remaining local tables must be empty, except for the exact registration,
tracking and recording inventories described below. The full
proof refuses extra native content or indexed history outside that family.

It accepts private issue tickets written before, between or after check-ins. It
checks each row of a ticket against the artifact of that ticket, as the
[issue ticket guide](issue-ticket.md) says. The tables `g_project_binding` and
`g_checkout_project` are empty, or each holds one binding row for each checkout
where `issue init` ran. Each row binds a registered checkout to the one project of
the repository.

No upgrade occurs on open. Open refuses a repository before any effect when its
catalog marker, the `storage_version` value of `g_storage`, names catalog2,
catalog4, catalog5, catalog6, catalog7, catalog8, catalog9, catalog10, catalog11, catalog12, catalog13, catalog14, catalog15, catalog16, catalog17, catalog18, catalog19, catalog20, catalog21, catalog22, catalog23 or catalog24. The message names the catalog found and catalog 25, and the CLI exits 78.
Gossil has no upgrade path before its first real release, so the fix is a new
repository. Open reads the marker before it switches the file to WAL, the write-ahead log
mode of SQLite. So a refused file keeps every byte.

Open refuses an unknown marker, such as 3 or 26, and a missing marker
with exit 1.
Generic private content writes through this handle refuse catalog 25.

The destination and its recovery neighbors must remain stable through engine
cleanup. Existing destinations and recovery entries are preserved.
Failures retain the first cause and report cleanup uncertainty separately.
A possibly opened engine or an attempted commit prevents automatic main-file
removal. Pathname observations do not certify engine disposal or atomic binding.
Templates, global preferences and project display fields are outside this API.

## Register one existing directory

After checkout-free initialization, call
`LocalOwnerRepository::register_checkout(checkout_id, root, limits)` to register
one existing directory against the shared root. A repository at catalog 25 holds
any number of checkouts. The API refuses catalog1, an ID that is already
registered, and a root that is, holds or lies inside the root of another
checkout, including an alias of the same root.

Supply a nonempty, NUL-free checkout ID of at most 1024 UTF-8 bytes. Supply an
existing directory with a nonempty, NUL-free UTF-8 path of at most 4096 bytes,
both before and after canonicalization. Both ceilings also use the smaller
`limits.parser.input_bytes`. Relative paths and caller aliases resolve to the
canonical directory.

Persisted roots must retain their exact canonical spelling,
device, inode and owner binding on every admission. Canonical components are
observed without following links. Callers must keep the namespace stable.
These pathname observations do not protect against hostile concurrent replacement.

Registration uses one exclusive database transaction. It runs the checks of
each command, and checks that the ID and the root are new, before
writing one checkout row, one owner row and adding 1 to `checkout_count`. It writes exactly the three native keys
`checkout`, `checkout-hash` and `fingerprint`. These keys retain the actual initial root RID,
its hash and the native fingerprint derived from the receive record. The API
runs the checks of each command again on the result before checked commit.

Earlier writes roll back on failure. The lifecycle rules still govern commit
and cleanup uncertainty.

The returned `CheckoutView` owns the repository ID, checkout ID, canonical root,
head, generation and pending version. The head is the one check-in that the
working copy is at, public or private. The branch of the head is the branch of the
working copy. At registration, the head is the public initial root, and both
counters are zero.

A recording moves the head to the new check-in. An [update](#update-journal) moves
it to the version that the update writes. The head lives in the column `head` of
`g_checkout`.

`checkout_view(checkout_id, limits)` authenticates
that exact persisted registration. `checkout_view_for_root(root, limits)`
authenticates the sole registration for the explicitly chosen canonical root.
Both methods run the checks of each command and refuse a changed owner,
invalid bindings or unsupported inventory. Root lookup refuses absence, another
root, unauthorized ownership and multiple registrations. It allocates no identity
and repairs no registration or native key.

Ordinary files and nested Git repositories in the directory remain unselected
and unchanged. Registration creates no file check-in, materializes no files and
publishes no `ROOT/.gossil/checkout.json` locator. These methods require no Gest
project, issue or author initialization. The source
[`vcs open` adapter](cli.md#open-a-native-checkout) composes these library methods
with locator publication and recovery. Its explicit flags still use the same
admission and publisher rules. Root lookup itself only gives authenticated
facts and does not recover a locator.

Reopen accepts any number of catalog 25 registrations. It checks the
checkout and owner rows against `checkout_count`, and the three native keys of
each checkout against its head. It reads no folder. The view of one checkout
then checks the canonical root, device and inode of that checkout only, so a
moved or deleted folder of one checkout blocks no other.

`close_checkout` deletes the rows of one checkout from each table that it owns,
subtracts 1 from `checkout_count`, and adds its generation to
`closed_generation` of `g_storage`. It refuses the last checkout of a repository
with a check-in other than its shared root. A task or a tag does not count.

`rebind_checkout` binds a checkout to a new folder. It writes
the new root, device and inode, and refuses when the old folder still
authenticates. The [CLI guide](cli.md#close-a-checkout) gives the commands. The full proof of `gos v verify` checks the
supported recording history. Generic private content writes still refuse
catalog 25.

## Track native pending additions

This source checkout exposes `LocalOwnerRepository::add_paths`, `LocalOwnerRepository::add_files`,
`LocalOwnerRepository::remove_files` and `LocalOwnerRepository::pending_adds`,
with `AddOptions`, `AddOutcome`, `SkippedPath`, `HeldPath`, `TrackingLimits` and `PendingAdd`.

Call `add_paths(checkout, paths, options, wanted, limits, tracking)` with the exact
`CheckoutView` from this owner as `wanted`, plus finite admission and tracking
limits. The `wanted` view states the complete checkout state that the caller
expects before mutation.

A path can name a regular file, a directory or the root
as `CHECKOUT_ROOT`, which is `.`. The method walks each directory as `gos v add`
does, by the rules of the [CLI guide](cli.md#add-every-file-under-a-directory).
`AddOptions` holds `--dotfiles`, `--ignore` and `--clean`.
`add_files` is `add_paths` with the default options, and returns only the view.

The method validates the whole batch and cumulative inventory. It reads the
metadata of each regular file, such as its size and times, and no byte of its content. It rechecks each file, then
returns an `AddOutcome`. The outcome holds the committed view, the paths that
the add tracked, and each entry that a walk skipped with its reason.

The method rejects the batch if the heads,
generation or pending version are stale, or if the owner changed. It also checks that each table that
must stay empty, such as the pending removes, is empty.
Use the returned view for the next mutation.

Three rules follow from the path patterns of the compartments:

- When the root of the checkout holds `.git`, the method refuses each path that no
  private compartment claims, before any write, because Git holds the code of that
  checkout.
- It tracks a path that a pattern of a private compartment claims for that compartment.
  It refuses a named path that only a default pattern claims, unless the checkout
  already tracks it. A walk gives each such new path as a `ClaimedPath` in
  `AddOutcome::claimed`, with its pattern.
- On a shared branch, the walk of `.` adds new working files only below the top-level
  folders that the checkout tracks. `AddOutcome::held` holds each other new top-level folder
  or working file, as a `HeldPath`, and `AddOutcome::branch` names the branch of the head.

A commit refuses a pending add that a pattern claims. The
[CLI guide](cli.md#rules-of-add-for-compartments) gives the details of these rules.

`remove_files(checkout, paths, wanted, limits, tracking)` stops tracking files,
as `fossil rm` does, and takes the same `wanted` view. It marks a recorded path
as removed, with `deleted=1` on its `g_vfile` row. For a pending addition, it
deletes the row at once. It then numbers the rows of the checkout again from 1 in their
old order, because admission requires IDs with no gap. If one path is not
tracked, it refuses the whole batch.

A batch that changes a row advances `pending_version` once. A batch that drops
the last row before the first commit sets it back to 0, the value of a fresh
registration. `add_paths` of a marked
path sets `deleted=0` again. A walk of a directory skips a
marked path, as `fossil add DIR` does.

`removed_paths` lists the marked paths. `missing_paths` lists each tracked path
that is not marked and has nothing at it in the working tree. It also lists such
a path when a file stands where a directory of the path should be. It walks the
directories without following symlinks and reads no file content. A symlink in
place of a directory of the path gives an error. The path does not count as
missing then, because the file can still be on disk.

`checkout_changes(checkout, hash_every_file, limits, tracking)` gives each tracked
path in pathname order, with one `TrackedState`. The states are `Unchanged`,
`Edited`, `Added`, `Removed` and `Missing`. A removal comes first, then a missing file, then an
addition, as in Fossil's `status_report`.

A file with a version is `Edited` when its executable bit or its size differs
from the record, or when the path holds no regular file. A file of the recorded size is `Unchanged` without a read when its
time equals the record, and the record is not racy by the guard of the recorder
below. The call reads any other file of the recorded size through one open. It
compares the SHA3-256 name of the file with `blob.uuid`, as commit does. So
status and commit both count a file whose version has a SHA1 name as edited.

With `hash_every_file`, every file of the recorded size is read. The call holds one
file at a time, runs in one read snapshot and writes nothing. Update, checkout and
revert call the same check before they write a file.

`checkout_status(checkout, hash_every_file, compartment, limits, tracking)` gives the
same states for `gos v status`, grouped by part, in a `CheckoutStatus`. Its `code` holds
the paths of the code, and each `CompartmentStatus` of `compartments` holds the paths of
one private compartment. Each such group also gives the check-in C that the working copy
shows and its target. The target is the paired C of the head in a working copy with no Git, and the
tip of the one branch of the compartment over a Git worktree. When the working copy keeps another C,
the group gives the reason.

The paired C of a check-in X of the code is the newest C that names X, or else the paired C of the first parent of X. The
[command reference](cli.md#commit-the-working-files-of-a-compartment) calls it the notes of X.

`compartment` holds the value of `--compartment`, which is `main` for the code only, the name
of one compartment, or `None` for every part. The call reads only the working files of the parts
that it covers, in one read snapshot, and writes nothing.

`pending_adds(checkout, limits, tracking)` returns the complete bounded pending
inventory in pathname order. `tracked_paths` lists both pending and recorded
paths, marked or not.
`PendingAdd::executable` records the mode at first enrollment. Later mode changes
do not alter that flag until recording captures the current file.

Only this producer's exact catalog 25 state is admitted. New `g_vfile` rows use
the head of the working copy as their `vid`. They use
`rid=mrid=0`, regular-file link flags, executable mode
and observed modification time. A RID is a native artifact row identifier.
New batches retain earlier rows and advance
`pending_version` once. Existing-only batches recheck files but change no state.

Add writes no scope for a path. Catalog1 rules remain unchanged.

No file bytes, canonical artifacts, receipts or file-containing check-ins are
stored by add. Working bytes remain unchanged.

`TrackingLimits` bounds the complete inventory and batch count, bytes per path,
path components, the bytes of one captured file and the size of the read buffer.
Add reads only the status of each file, and no bytes. Commit reads each changed
file whole, one file at a time, and only the status of each other file. Both keep
only the facts of each file.
The facts are the device, inode, mode, size and times of the leaf, and the
identity of each directory on its path.

The final recheck opens each path again
and compares those facts. It reads no byte a second time, and it holds no
descriptor between files. For a file that the system does not let it open, such
as a file with no read permission, it compares the facts of the directory entry.
If a file changes after a command reads it, the command refuses the file with
`the file "PATH" changed while gossil read it; nothing was stored; run the command again`.
A write changes the change time of a file. On a
filesystem with coarse times, such as HFS+ or FAT, a write of the same size in
the same tick as the capture keeps every fact, and the recheck does not find it.

The recheck checks the registered root path once before its first file and once
after its last file. Each file opens relative to the held root descriptor, whose
device and inode matched the registration. So the recheck reaches the files of
the registered directory. The recheck also compares each file with the identities
of the protected files, as the next paragraphs say.

The protected files are the database, its SQLite sidecars and the locator. A
sidecar is a file that SQLite keeps beside the database. The sidecars are the
journal, the write-ahead log (WAL) and the shared-memory file. The
locator is `.gossil/checkout.json` in the checkout.

Add and commit guard the protected files. The guard stops a command from taking
the repository's own files into a check-in by accident. Such an accident comes from a
hard link, a rename or a checkout inside the directory of the database. So add and
commit identify each protected file by its device and inode, and not by its path.
A hard link to the database is a second path to the same inode. So add and commit
refuse a hard link in the checkout to a protected file, and the walk of a directory
leaves it out.

A rename of the directory of the database, or a swap of the database, while the
command opens the database is outside the guard. A later paragraph of this section
gives the details. Three other cases are outside the guard too:

- A second mount of the directory of the database, such as an overlay, FUSE or NFS
  mount, shows the database on another device. Its files then have identities that
  the guard does not know.
- Suppose that SQLite holds the WAL open, and someone renames it out of the
  directory of the database before the command starts. That person then links it
  into the checkout. The guard looks the sidecars up by name, so it does not find
  that WAL.
- Someone links the WAL into the checkout while another program holds the database
  open. SQLite deletes the WAL when its last connection closes, and the link keeps
  the old file under a name in the checkout. That file is no longer a sidecar.

In each case, the person who sets the case up can already read the database. A
private check-in of these bytes damages nothing in the repository. A check of the
content of each file would need to open the database file. But when a process closes
any descriptor of that file, it drops every lock that SQLite holds on the file. So
commit does not open it.

For the same reason, add and commit refuse a file that the guard knows as
protected, and never open it. Before they open a file of the checkout, they read its
device and inode by its name, and follow no symlink. A second program could put
another file at the name between that read and the open. So the open file must have
the device and inode that the read gave.

If the open file has another device or inode, the command refuses the file. It keeps
the descriptor of that file open until the process exits, because a close could drop
the locks of SQLite. The command stops at that refusal, so it keeps at most one such
descriptor.

A command of add or commit holds two directories open, the directory of the
database and the `.gossil` directory of the checkout. It knows each one by its
device and inode. It knows the database and the locator by their device and inode
in those directories. A check takes every one of these identities again. The
command stops with a refusal in each of these cases:

- The path of the directory of the database names another directory.
- The held directory no longer holds the database at its name.
- The root holds another `.gossil` entry.
- The held `.gossil` directory holds another locator, or none.

The refusal says `the repository database, its directory or the checkout locator
changed during the command; nothing was stored; run the command again`. The
command stores nothing, and the working files keep each change. Once the paths are
back in place, the command can run again.

Each pass of add or commit over the files runs the check when it begins and when it
ends. It also runs the check before it opens a file that could be a protected file.
Such a file is on the device of a held directory, of the database or of the
locator, and it meets one of these conditions:

- It has more than one name, as a hard link has.
- Its name in the checkout is in a held directory, as in a checkout inside the
  directory of the database.
- Its device and inode are those of a protected file that the pass already knows.
  The pass knows the database and the locator from its first check, and each
  sidecar that a check found.

Any other file has its name in the checkout as its only name, so it is not a
protected file. The command opens it with no check first.

The rule includes the devices of the database and the locator because of overlay
mounts. An overlay mount shows its directories on the overlay device, and each file
on the device of the layer that holds it.

Versions 0.28.1 and 0.28.2 ran the check before each file, and add of 20,000 files
took 1.16 s, against 0.85 s in 0.28.0. With the rule, it takes 0.86 s.

The command opens the directory of the database and the `.gossil` directory for
lookups only. So each one needs search permission and no read permission, as in
0.28.0. If the `.gossil` directory has no search permission, the command stops with
`the .gossil directory of the checkout cannot be searched`.

The device and inode of the database come from the store, which kept them when it
opened the database. The store looks up the path of the directory of the database at
the same time, immediately before SQLite opens the database by its path. SQLite keeps its
sidecars in the directory that it opened. So the command also refuses a new
directory of the same name, even when that directory holds a hard link to the
database.

A second program could rename the directory, or replace the database, between that
lookup and the open by SQLite, and undo the change before the command builds its
guard. SQLite would then hold a database or sidecars that the
guard does not know, and that case is outside the guard. The command can open and
close a hard link in the checkout to one of those files. The close drops the locks
that SQLite holds on that file. Whoever sets up this case can already write to the
directory of the database.

SQLite can create a sidecar while a command runs. So each check also looks the
sidecars up by name in the held directory. A pass keeps each identity that it finds
until its last file, so a journal that goes away stays protected.

Commit reads each changed file in the same kind of pass. The pass checks the root
path once before the first file and once after the last. The check walks the root
path from `/` and compares the identity of each directory on it. Up to 0.27.0, each
file that commit read had two such walks.

Commit still makes each other check of a read for each file. The read follows no
symlink. The leaf must be a regular file, and its identity must differ from the
identity of each protected file. Commit compares the identities before it opens
the file.

Suppose that the directory of the database moves during the commit, and a tracked
file becomes a hard link to the database. The file has two names, so commit runs the
check before the read. The check refuses the changed directory. Up to 0.28.0, commit read
the bytes of the database. The check after the last file then refused the commit,
and commit stored nothing.

After the read, each directory of the path opens again from its parent. The leaf
opens again only when its name still gives the same facts, and the open file must
have them too.

A pass that reads facts, as `status` and the check of a commit with no change do,
keeps the descriptor of the last directory that it walked to, with its edges. The
next path in the same directory uses that descriptor. The paths come in path
order, so the pass walks to each directory about once.

A pass that writes forgets the directory before each write. The final recheck runs in a new pass. It walks
again from the root for each file, and keeps no directory from the file before. It
refuses a path whose directory is not the one that the first pass saw.
Up to 0.31.0, each path had its own walk from the root, with a `readlink` of
each directory for its spelling.

Suppose that the root path names another directory between two files, for
example a symlink to another tree. The next file still opens through the held
descriptor, so commit reads only files of the registered directory. The check
after the last file then refuses the commit, and the commit stores nothing.

The methods reject zero structural or buffer bounds. The content and parser
ceilings bound each file, each artifact and each SQL row. No ceiling applies to
the whole command. Captured bytes exist only for transaction validation.

Paths and descriptor identities
must satisfy the [CLI path contract](cli.md#add-explicit-paths-and-inspect-pending-additions).
The identity of the database comes from the private `FileIdentity` of the store.
A caller cannot give another identity.

A new addition has no scope. The next commit records it on the branch of the working
copy. Add alone authorizes no recording or sync.

## Private recording library

Call `initialize`, `register_checkout`, `add_files`, then
`commit_private_tracked_files`, or `commit_with_options` to start a branch.
Registration, add and changed recording return checkout views. Pass the most
recent returned view as the expected view.
The [storage API](api/storage.qmd#LocalOwnerRepository) gives the exact signatures.
Supply finite `AdmissionLimits` for content and parsing, plus `TrackingLimits`
for path counts, path sizes and the bytes of one working file.

`add_files` and `commit_private_tracked_files` read a file only when it has at
most the smaller of `retained_bytes` and `max_output_bytes`. So both refuse the
same file. They take its size from its status before any read, and refuse it
with `the file "PATH" has N bytes, more than the C bytes that one file may have`.
Commit refuses a compressed envelope over `max_stored_bytes` with `the content
HASH of N bytes does not compress into the C bytes that one stored artifact may
have`. The CLI ceilings are in [Size and count limits](cli.md#size-and-count-limits).

`add_files` refuses more than `paths` paths in one call with `add names N paths,
more than the C paths that one command may name`. It refuses an add that would
make the checkout track more than `paths` files with `the checkout would track N
files, more than the C files that one checkout may track`. Commit refuses a
request of more than `paths` paths with `the checkout tracks N files, more than
the C files that one checkout may track`.

Recording saves the current bytes and executable modes of every tracked
file that is not marked, so the check-in is a complete snapshot. It records the
check-in on the branch of the head of the working copy, with the head as its one
parent:

- From the root, or a check-in of `trunk` or of a shared branch, it records a public
  check-in S on that branch, which the section [shared recording](#shared-recording)
  describes.
- From a check-in of a private branch, it records a private check-in W on that branch.
- With `CommitOptions::branch`, it records the first W of a new private branch from
  any head. With `branch` and `shared`, it records the first S of a new shared branch
  from a public head.

A working file has no scope of its own. A private compartment keeps a private working
file beside shared ones, on a private branch of the compartment.

The library checkpoint has passed its recorded checks; the CLI checkpoint still
needs final qualification. The examples describe source contracts and establish
no release or installation.
See [development status](development-plan.md#private-recording-qualification) for
the accepted tracking baseline and remaining work.

`tracked_paths` returns the complete ordered tracked inventory.

`commit_private_tracked_files(checkout, request, limits, tracking)` requires
a duplicate-free set of all tracked paths that are not
marked removed. The set is empty when every row is marked. The commit rejects a
checkout with no tracked row at all. Before it reads any file, the commit refuses a
tracked path that is missing from disk, and names it.

The manifest leaves each marked path out, and the commit then deletes its row
and numbers the rows again. For each such path, the commit writes
the `mlink` row that Fossil writes for a file that a check-in drops. That row has
`fid=0` and `mperm=0`, and its `pid` is the RID of the file in the primary
parent. A commit whose only change is a removal records a check-in, and does not
return `NoChange`. A commit that removes every file stores a manifest with no F
card, which Fossil accepts.

`request.expected` supplies all six `CheckoutView` fields. They are repository ID, checkout ID, registered root,
head, generation and pending version. Stale expectations
or failed owner validation cause the transaction to reject the request.

Catalog1 stores loose private content bytes without a file tree. Catalog 25
recording stores a complete file tree and its admitted history.

The request supplies actor, comment and native date bytes. The actor is nonempty
UTF-8 without NUL. The comment is UTF-8 with no NUL, and it may hold `[`.
Fossil's comment format uses `[` to start a link, and Fossil fills the
`backlink` table from a link to a hash. Gossil builds no backlinks yet, so the
recorder writes no `backlink` row. Only a stock check-in or wiki page adds one.

The date must use the [native date grammar](task-ticket.md#date-domain) and
be strictly later than its parent, including under native SQL date conversion.
Each new check-in, of a commit or of `branch new`, must also be later than every
check-in of the repository, those of private branches included, so that the order
of the dates is the order of the receipts. A command with an earlier or equal
date exits 1, and the message gives the date of the newest check-in.

The recorder includes edits after add without a second add. It reads, hashes and
stores one file at a time. The ceilings bound each file, each manifest and each SQL row,
so the cost of a commit follows the count and size of the files that it reads.

The recorder refuses a manifest that cannot fit the parser input ceiling, before it
reads the first file. The tracked paths and the fixed cards give the size of the
manifest, except for two facts that only the read of a file gives. They are the
length of each hash and the executable flag. So the recorder counts the smallest
manifest that the reads can give. In that manifest, a path of the parent keeps the
hash of the parent, a new path has a 64-digit SHA3-256 name, and no file has the
flag. Its size is the exact size when no file changes and no file has the flag.

So the early check refuses only a manifest that cannot fit. The build of the
manifest after the reads refuses the rest, with the exact size.

The recorder decides which files to read by the rule of `vfile_check_signature`
in Fossil's `src/vfile.c`. It joins each `g_vfile` row to the `blob` row of its
recorded version for the size, as Fossil does. A path with `rid=0`, an addition,
is always read. A file whose size differs from `blob.size` is read.

A file whose size and whole-second `st_mtime` equal `blob.size` and
`g_vfile.mtime`, and whose inode and change time equal `g_vfile.inode` and
`g_vfile.ctime`, is not read, unless it is racy by the guard below. Its hash, RID and size come from
the parent check-in, and its mode comes from the status of the file. Any other
file is read and hashed. When the recorder does not read a file, it does not
check the file against the ceiling of one file again. The size of the file
equals that of its recorded version, which met the ceiling when it was stored.

The recorder adds Git's guard for a racy file. The recorder reads
`julianday('now')` after the check for missing files, and before it reads the
size and time of the first file. A check-in keeps that time in its receipt, and
not the time at which it writes the receipt row. When `julianday('now')` gives no
real day, the commit refuses with `recording clock invalid` and changes nothing.

Each commit that writes the checkout records also stores the whole Unix second
of that time as the racy stamp. It does so when it records a check-in and when it
finds no change. An update stores a stamp too, as the section
[update journal](#update-journal) says. The stamp is the row `racy-stamp` of
`g_vvar`, and its value is the decimal text of the second.

A checkout can also hold the row `default-user` of `g_vvar`, which
`LocalOwnerRepository::set_default_user` writes for `gos v user default NAME`. Admission
checks that its value is nonempty text of at most 4096 bytes with no NUL. It then
takes the row out, with the racy stamp and the undo keys, and compares the rows that are
left with the checkout keys that it expects. `LocalOwnerRepository::default_user` reads that row,
then the row `default-user` of `config`, then the first environment value that names a
login of the table `user`, in the order of Fossil's `user_select`. The
[CLI reference](cli.md#find-the-checkout-the-paths-and-the-user) gives the rules.

An update, a revert, an undo or a redo stores a new stamp, but it does not read
each racy file. So before it stores the stamp, it calls `forget_racy_times`,
which sets `g_vfile.mtime` to 0 on each record that is racy under the old stamp.
When the checkout has neither a stamp row nor a check-in, it sets 0 on every
record. Each status and commit reads a file whose record has the time 0, until a
commit stores its time again.

Let `S` be the racy stamp. For a checkout with no stamp row, let `S` be the whole
Unix second of `rcvfrom.mtime` of the receipt of its head. So `S` is no later than
any read of the commit that wrote the rows. The check for missing files comes
earlier, but it keeps no fact of a file.

Admission accepts the stamp row beside the three native keys. It refuses a value
that is not the decimal text of a whole second, as `i64` spells it.

The rule uses the stamp alone, and not the newer of the stamp and the receipt.
A commit that records a check-in writes both with the same second. A commit with
no change writes the stamp and no receipt, so its stamp is the later one. The
receipt is later only when the clock went back between two commits. Then a rule
that counted from the receipt would trust a file that the last commit did not
check. Each command that writes `g_vfile.mtime` must store the stamp too.

A file is trusted only when
`g_vfile.mtime + 2 <= S`. A file system clock may run up to one second behind the
system clock. So a write that the check-in missed, during or after its reads,
gets a time no earlier than `S - 1`, and a racy file is read again at each
status and commit.

Fossil writes the time of the insert into `rcvfrom.mtime`. In Gossil the time
can be earlier by the length of the commit. Gossil before 0.21.0 also wrote the
time of the insert, and read every file. So for the first commit after a
check-in of such a build, give `--hash`, which reads every file.

Before the first private check-in, every row has `rid=0`, and every file is
read.

`request.hash_every_file` reads and hashes every file, as `fossil commit --hash`
does. A file of the recorded size that the rule does not trust is read through the
open of its first look, and hashed. When the hash is that of its version, the file
keeps its version and the recorder stores nothing for it. Any other file is read
again whole, with every check of a file that the commit stores. In a commit that
records a check-in, every file takes part in the final recheck with the facts
that the recorder saw. So that commit refuses a file that changed between the
first look and the end of the transaction, read or not.

A commit with no change rechecks each file that it read, as the next paragraphs say.

Fossil checks only the size and the time. Git's `ie_match_stat` also checks the
inode and the change time, and so does Gossil. A file put in place by a rename,
or written and then given its old time, has a new inode or a new change time. So
the recorder reads it. When a row has no inode and no change time, the recorder reads the file.

The recorder judges a file that it cannot open by Fossil's rule of size and time
alone. The commit then keeps the inode and the change time of its row, so the
next command reads the file once it can.

A check-in sets `vid` on every row in one statement. It writes `rid`, `mrid`,
`isexe` and `mtime` only for the rows whose values change, and it selects each
such row by its key, with `inode` and `ctime` beside `mtime`. `g_vfile.mtime`
stays in whole seconds, as Fossil stores it. `verify` and a fresh open accept
every state that a commit writes.

A commit that returns `NoChange` builds and parses a manifest with no F card, to
check the actor, the comment and the date. It then writes `mtime` of each row
whose file it read and found unchanged, as Fossil's commit writes the new time of
a touched file. When it read a file, it also writes the racy stamp. So the next
status or commit does not read that file again.

A commit with no change rechecks each file that it read, before it ends. It refuses
the commit when the identity, size or times of such a file changed after the read,
and then it stores no time. So the commit never trusts an edit during the commit,
in place or by a rename into place. A file that the commit did not read keeps its
row, so it needs no recheck. The cost of the recheck follows the count of the
files read.

After the commit ends, a rename can put in place a file with the same size and the
same stored second. The new file matches both facts that Fossil compares, so
Fossil trusts it, and only `--hash` finds the edit. Gossil, like Git, also
compares the inode and the change time, so it reads that file and finds the edit.

A `chmod`, or a `touch` back to the recorded time, also moves the change time, so
the next status reads the file. It stays `R` when its bytes did not change, and
the next commit with no change stores its new inode and change time. Fossil also
writes the new time at `status`. Gossil's status writes nothing.

A request explicitly supplies all tracked paths and the current view:

```rust
use gossil::storage::{CheckoutView, PrivateRecordingRequest};

fn request<'a>(
    view: &'a CheckoutView,
    paths: &'a [&'a str], // Every tracked path, not a selected subset.
) -> PrivateRecordingRequest<'a> {
    PrivateRecordingRequest {
        expected: view,
        paths,
        actor: b"Owner",
        comment: b"Save notes",
        date: b"2026-11-20T12:00:01",
        clock: None, // `Some` dates the commit by the clock in its write transaction.
        hash_every_file: false, // `true` reads every file, as `--hash` does.
    }
}
```

Use a date later than every check-in of the
repository, private branches included. Pass the request to
`commit_private_tracked_files` with explicit limits.

The actor and the comment together have at most 999,998,976 bytes. The commit
stores both in one row of `event`, and SQLite holds a row of at most
1,000,000,000 bytes. The method refuses a larger request before it opens a
transaction. Without that check, the provider stored such a comment as NULL, and
the proof then refused the history.

The size of the comment sets the memory of a commit. The commit builds the manifest and
stores it. Then it parses the manifest, and the parse keeps those bytes without a
copy. The event row takes the decoded comment, and the manifest is freed before
SQLite writes the row. So the Rust code of the commit holds at most three copies of
the comment. They are the caller's comment, the manifest and the decoded comment.

SQLite copies the row that it writes. A check-in with a comment of 600,000,000 bytes of
base64 text took 2.52 GB of memory with `gos v commit --message-file`. `fossil commit -M`
of the same file took 5.32 GB. Up to 0.28.8 the commit took 5.28 GB. It parsed
the manifest twice, each parse copied it, and the event row copied the comment
once more.

Call the shared empty root R, a public check-in S and a private check-in W. Each
new check-in names the head of the working copy as its one parent. From R or an S,
a commit writes the next S on the branch of the head. From a W, it writes the next
W on its private branch. Every manifest contains the complete tree.

The sections
[shared recording](#shared-recording) and [private branches](#private-branches)
give the cards. A commit reads only its parent and the parent of that
parent, so its cost does not grow with the history. It checks every field of
the tracked rows and the tables that must stay empty.

A commit also checks its parent in full against the grandparent. That check
covers the canonical bytes, comment, receipt, date and unchanged files of the
parent manifest. So a commit never stores a check-in whose own facts the full
proof then refuses. The parent manifest may leave files out, and the check does
not read the `mlink` rows of the parent, such as its removal rows. Only the full
proof checks them.

A commit reads the row of each file of the parent, and not its content. A file
whose hash is unchanged keeps that row. So a commit trusts the stored content of
the files that it carries forward. If that content is corrupt, the commit still
passes, and the full proof refuses the repository. Later additions use the
RID of the head as their `vid`.

A projection is a derived database row. The full proof of `gos v verify`
validates the whole history and the exact native and local projections,
including private content, parent, event, leaf, file-link and checkout facts.
It rejects a file link whose content hash differs from the hash in its manifest.
Catalog 25 recording stores each new version in full. Then it stores the old
version of each changed file, and the parent manifest, as deltas. The section
[delta storage](#delta-storage) gives the rules.

Content that already
exists is verified and reused without rewriting its receipt or privacy class.
Rename remains unsupported.

`Recorded.native_name` is the new manifest/check-in hash. `Recorded` also
returns the refreshed view after checked commit. Its field `changed` lists the
tracked paths whose content differs from the same path in the parent, in
pathname order. A path that the commit removes is not in the list.
`NoChange` validates metadata, dates, bytes and modes but creates no receipt
and changes no head or counter. It writes only the times of the files that it read
and the racy stamp.

Changed recording writes one local receipt, payloads, manifest and projections
atomically. It advances both generation and pending version once for each
check-in that it writes. Working files remain unchanged.
The section [shared recording](#shared-recording) describes a public check-in.
Synchronization remains unsupported.

Catalog1 content
operations keep their separate contract. The source CLI exposes
[recording](cli.md#commit-the-working-files) and inspects recorded states through [status](cli.md#add-explicit-paths-and-inspect-pending-additions).
A failed write of the CLI receipt to standard output leaves the recorded history durable.

## Shared recording

`commit_private_tracked_files` from a public head records a public check-in S on
the branch of the head. That branch is `trunk`, unless the head is a check-in of
another shared branch, as the section [shared branches](#shared-branches) says. `dry_run_tracked_files` takes
the same arguments, runs the whole commit and rolls its transaction back. It returns the
outcome of the commit with the view from before it.

A shared check-in has the cards C, D, F, P, U and Z. Its P card names the previous
shared check-in, or the shared root. A check-in of `trunk` has no T card, so it
inherits the branch `trunk` from the root. Its tag rows are those of
`fossil commit`. They are `branch` with the value `trunk` and `sym-trunk`, each
with `srcid` 0, `origid` the root and the date of the root. It writes one `plink`
row, and `mlink` rows with no auxiliary row.

The section [shared branches](#shared-branches) gives the cards and tag rows of
a check-in of another shared branch.

The commit writes each new artifact in full, with a row in `unclustered` and in
`unsent`, and no row in `private`, as `content_put` of Fossil does. The new
check-in replaces its parent in `leaf`. A public artifact gets no row of the private
ledger. The commit then stores old versions as deltas, as
[deltas at a commit](#deltas-at-a-commit) says, with no merge parent.

A shared file may have the bytes of an existing private artifact. The commit
publishes such an artifact only when it is the version of a file. It deletes its
`private` row and its row of the private ledger, and adds it to `unclustered`, as
`content_make_public` and `fossil rebuild` of Fossil do. When the stored artifact is a delta of a private
source, the commit stores it in full first and reads it back. Fossil leaves such
a delta, and its own `test-integrity` then refuses the repository. The commit
refuses to publish any other private artifact, such as an issue.

Before it publishes, the commit frees the bytes of the file that it read and the
stored copy that it compared with them. The rewrite in full frees the full bytes
before SQLite copies the compressed envelope. The capacity case publication
measures a shared commit that publishes a private file of 100,000,000 bytes,
stored as a delta. The commit took 3.1 times the file, under the limit of 4.
[The capacity page](capacity.md) gives the case.

After the commit, the head of the working copy, the column `head` of
`g_checkout`, is the new check-in.

### One branch per working copy

A working copy is on one branch, the branch of its head. A commit must start from
the open leaf of that branch, which is the tip of `trunk` on `trunk`. A commit from
any other version would fork, and its message names the leaf. `--branch NAME`
starts a new branch there instead.

Each command finds the tips by branch. It reads the `branch` tag of each row of
`leaf` from `tagxref`. `trunk` has one leaf. Each other branch has at most one open
leaf in each scope. The scope of a leaf is private when the `private` table holds
it. A public leaf of a branch other than `trunk` is the leaf of a shared branch.

Each command that walks the history, such as `timeline`, `update` or `commit`,
refuses a public leaf of a `gossil-private/` name, and a leaf with no branch, by
name. `status`, the read commands of `branch` and `tag list` with no version walk no
history, so they do not refuse such a leaf. `branch list` lists such a branch, and
`branch info` prints its leaf.

Update, checkout, revert, undo and redo set the head to the version whose tree
they write. The journal of an update keeps one old and one new head.

Open finds the root as the one artifact with rid 1, no parent in `plink`, no
`private` row and the first receive record. So open checks no shared check-in, and its
cost does not grow with the history. The head must be the root or a check-in, public
or private, whoever wrote it.

`verify` replays the history of every branch. It also proves these rules:

- Fossil's rules check each public check-in, whoever wrote it, as the section
  [public artifacts](#stock-artifacts) says. Gossil does not tell its own public
  check-ins from those of stock Fossil.
- Each check-in W of a private branch names one parent. The first W of a branch
  has the T cards of a new branch, as the section [private branches](#private-branches)
  says. The parent of a first W is the root or a check-in that some branch reads.
- A private check-in has a later receive record and a later date than its parent.
- The head of each working copy is a check-in of the history.
- The `private` table holds exactly each private check-in, each private file
  version and each private ticket. The private ledger holds each private check-in
  and each private ticket.
- Each row of the private ledger names an artifact that is still in `private`, as
  the section [the private ledger](#the-private-ledger) says.
- `unclustered` holds each public artifact that no cluster names, and no private
  artifact.
- `leaf` holds exactly the tip of each branch, and the root when `trunk` has
  no check-in.

A public commit refuses a file whose bytes are a private artifact that is also, or
only, an issue, a tag or a check-in. It finds such an artifact in `event`, `plink`,
`ticketchng` or `tagxref`.

## Local owner and shared view

`LocalOwnerRepository::create` installs catalog1, exclusively creates the database file and binds
its repository, owner and checkout identities. The initial root contains native
C, D, R, T, U and Z records. The parser validates those bytes with date conversion
on the same owned SQL connection.

Creation installs all six accepted schema files, native markers, compressed
root content, native crosslinks, owner, checkout and public receipt together.
The final complete-policy marker follows those writes. A failed creation
rolls back the schema writes.

Root construction computes the encoded user length and complete canonical
length before allocating either output. The size calculation and encoder use
the same existing token escape rules.
Private decoding boundaries check fully stepped native date values and owned
catalog fields. A failure rolls back earlier writes in the transaction.
Metadata errors preserve the underlying operating-system cause.

`LocalOwnerRepository::open` requires an existing readable and writable regular
file. Its explicit `AdmissionLimits` bound root reconstruction and parsing.
For the bound catalog1 constructor, admission checks canonical bytes, native
branch tags and event, the public receipt, checkout bindings, complete policy
and native versions.
The receipt must identify the root itself with validation class
`local-explicit-publication`. The event fields and both branch tags must match
the canonical root, including absent event overrides.

Admission rejects native or valid typed projections that claim the empty root
produces another artifact type or requires a graph dependency. It also rejects
current file, merge, path-selection and journal rows outside the empty checkout.
A producer identifies the artifact that creates a fact. A target identifies
what a fact refers to. Admission distinguishes those roles rather than rejecting
every row that mentions the root.

In catalog1, operational and provenance rows, invalid diagnostic records and
historical selection records can remain. Unrelated private blobs and physical deltas can
remain, including a private delta whose baseline is the public root. These rows
do not extend the supported public graph or implement their corresponding
product operations.

`AdmissionLimits` bound content reconstruction and parser work. Catalog1 admission
validates its root. Catalog 25 open checks only the facts
whose cost does not grow with the history, and charges retained metadata to the
same operation budget.
Fixed scalar conflict queries bound the data they return. Neither mechanism
sets a ceiling on SQLite scan work across stored tables.

Operating-system access establishes the local owner boundary. A stored owner
ID is a binding, and callers cannot turn an ID string into permission.
`shared_view()` returns a restricted local view with no owner operations.
Network authentication and team principals remain unimplemented.

In catalog1, the shared view reads the initial public root only. A private
association with already public root bytes preserves their public
classification. A receipt for an unsupported general graph cannot grant shared
access.

In catalog 25, the shared view reads a public check-in or control artifact,
whoever wrote it. The artifact must be stored whole, not as a delta. The view
never reads an artifact that the [private ledger](#the-private-ledger) lists. So
when a stock `fossil publish` takes a private check-in out of the table `private`,
the view still refuses it.

In both catalogs, an absent name and the name of a private artifact return the
same unavailable error.

## Check a repository

Gossil checks a catalog 25 repository in three places, which are open, each
command and `gos v verify`.

1. **Open** checks only the facts whose cost does not grow with the history.
   SQLite and its foreign keys must be on. Open checks the catalog marker, the
   fingerprint, the `project-code` and `server-code` config rows, the schema and
   the policy. It checks `checkout_count` and each registration, with its
   `pending_version` bounded by the generation and the tracked rows. In each table
   that a checkout owns, it refuses a row whose `checkout_id` names no
   registered checkout, with `checkout rows name no registered checkout`. It checks
   the journal of an unfinished update against the checkout, as the
   section [update journal](#update-journal) says. It checks the project
   binding, whose IDs must all be text. Open replays no artifact, compares no
   table, checks no hash and runs no foreign key scan.
2. **Each command** checks what it reads and writes, in its own transaction. A
   write never stores an artifact that `verify` then refuses because of a fact
   that the write read. A read checks what it prints against what it parses.
   The [issue ticket guide](issue-ticket.md),
   [private recording](#private-recording-library) and
   [recorded ancestry](#read-recorded-checkout-ancestry) give the checks of each
   command. Each write also runs the rule of the public artifacts that `verify`
   runs, and the first write after stock Fossil adds artifacts runs the full
   proof, as the section [admission at arrival](#admission-at-arrival) says.
3. **`gos v verify`** gives the full proof. It first checks the repository as
   open does. It also checks the shared root, the tables that must stay empty and,
   when the repository has one, the registration. Then it runs `PRAGMA integrity_check`
   of SQLite, as [the memory of the proof](#the-memory-of-the-proof) says. Next
   it proves every stored artifact, as [delta storage](#delta-storage) says. Then
   it replays every check-in and every issue artifact and compares each table with that replay.
   That first proof decodes and hashes each stored artifact once, and the replay
   then reads only the name and row of each file. It keeps nothing between runs.
   [The memory of the proof](#the-memory-of-the-proof) says how it compares the
   tables.

Only a scan of the history or of a whole table can check some facts. Commands
trust these facts, and only `verify` checks them. This guide calls them the
trusted class.
Examples are rows that no index of a command reaches, link rows, the amended
user and comment columns `euser` and `ecomment` of `event`, and foreign key
integrity. An edit by the owner that keeps every fact consistent with every
other fact was never detectable by open, by a command or by `verify`.

A stock `fossil rebuild` drops every table that Fossil does not know, so it
drops each `g_` table. Open then refuses the repository, and the CLI exits 78
with this message:

```text
this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP
```

A stock `fossil push` or `fossil sync` sends no private artifact and empties
`unsent`. A push, sync or pull adds the config row `last-sync-url`, and
`hash-policy` in a repository made by 0.28.8 or earlier. The push is safe. `verify` admits an `unsent` table that holds any subset of the rows that
replay gives, and every command still works after the push. But `verify` still
refuses an `unsent` row that replay does not give.

A push leaves `unclustered` unchanged, and so does a sync or pull that receives
nothing. So `verify` still requires that `unclustered` hold exactly the rows that
replay gives. A pull or sync that receives a public artifact adds rows to `blob`,
`unclustered` and other tables. By default, a commit in a checkout of a clone has
the same effect, because autosync pushes the commit back into the Gossil file. The
section [stock artifacts](#stock-artifacts) says what `verify` admits. Run
`fossil remote off -R CLONE` on each clone of the Gossil file, and push to the
clone with `fossil push CLONE -R REPOSITORY --once`.

Do not run stock `fossil server`, `fossil ui` or `fossil clone --private` on the
Gossil file. Stock Fossil serves each private artifact through `/raw` to a reader
who names its hash, and a private clone copies each private artifact. Serve a
stock clone instead, as the user guide section
[share files with a team](vcs.md#share-files-with-a-team) says.

A stock clone pulls from the Gossil file when it opens, and with autosync before
each command. Fossil then serves the pull from the Gossil file. When `unclustered`
holds 100 rows or more, its `create_cluster` writes a cluster artifact into the
Gossil file. The cluster lists each artifact of `unclustered` in an M card. Fossil
takes those rows out of `unclustered` and puts the cluster in their place. It gives
the cluster a new receive record and a `tagxref` row of the tag `cluster`.

`verify` admits each such cluster. The cluster must be public, must have no row of
the private ledger, and must parse as a cluster. Its `tagxref` row must be as Fossil
writes it. Each name in it must be a public artifact of the repository. A shared
file whose bytes are those of a cluster reuses the cluster artifact as its version,
as `fossil commit` does. That file version keeps the receive record of the
cluster, so the proof admits a first use whose receipt is that of a cluster.

A working file whose bytes are those of a control artifact, such as the artifact of
a tag, reuses that artifact as its version in the same way. The proof then admits the
receive record of the control artifact. A commit of a public check-in refuses the bytes
of a private control artifact, so only a private check-in reuses one.

A public artifact may leave `unclustered` only when a cluster names it. The receive record of
a cluster need not be a local record. A later commit takes the next receive record,
and its new artifacts go into `unclustered` beside the cluster.

An update stores the newest receive record in the checkout fingerprint, as Fossil
does. After a pull that wrote a cluster, the newest receive record can be the
record of the cluster. `verify` admits such a fingerprint.

An owner from `LocalOwnerRepository::open` keeps no snapshot of the repository
between transactions. So it sees each commit that another process makes after
the open, and needs no second open. A write begins with `BEGIN IMMEDIATE`, and
each connection waits up to 15,000 ms for the write lock. Fossil sets the same
timeout, but a `fossil commit` behind a held lock fails at once. A method that
only reads, such as `checkout_view` or `verify`, runs in a deferred read
transaction under `PRAGMA query_only`, so it takes no write lock.

An owner from `LocalOwnerRepository::open_read_only` keeps one deferred read
transaction from its open until it is dropped. Every method of the owner reads
that one snapshot, and each write method refuses with
`a read command cannot write to the repository`. The open changes no journal
mode. In WAL mode the snapshot waits for no writer and no writer waits for it.
The read commands of the CLI use such an owner.

A read can open a repository file that the user may not write. SQLite would make
the log `-wal` and its index `-shm` beside such a file, and could not remove them.
So the open makes no file. It opens the file with `immutable=1` when the mode of the
file has no write bit and its log is missing or empty. Otherwise it opens the file
read-only when the log and its index both exist. In each other case it refuses, and
the message says why and what to do.

`read_mode` in `src/storage/repository/read_only.rs` holds the rule. For such a
file the open first resolves a symbolic link with `canonicalize`, because SQLite
keeps the log beside the file that the link names. It then looks for the log and
its index at the resolved path, and opens the file there.

A command that writes refuses such a file by name.

`gos v backup` opens its repository file by the same rule, through `read_open` in
`src/storage/repository.rs`. So a backup of a file that the user may not write makes
no log beside it. `gos v backup --restore` calls `write_open` in the same file, which refuses
such a file by name before SQLite opens it.

`read_open` opens and closes the file to test it. A close drops each POSIX lock that the
process holds on the file, those of SQLite included. So a backup calls `read_open` before
it opens the file with SQLite. A restore holds the write lock while it copies the
repository to `REPO.before-restore-TIME`. So that copy opens the file for reading and
writing, and never calls `read_open`.

A call of `read_open` in that copy would drop the locks of the restore. A commit of another
process could then go into a log that the restore discards. The test
`a_restore_keeps_its_locks_while_it_copies_the_repository` in `src/storage/backup.rs`
checks that the restore keeps its locks.

A `commit`, `branch` or `tag` command with no date takes its date after it holds the
write lock. The date is the time of the clock, or one millisecond after the newest
check-in or control artifact when the clock does not pass it. While the command holds
the lock, no other command can record a later date, so it needs no retry for its date.

The CLI retries a command once, after `database is locked` or the
`locking protocol` error of the WAL. The CLI does not
retry `vcs open` or `vcs fork`, because each makes the `.gossil` directory
before it waits. `update_checkout` writes the full hash of the target into the
`planned` field of `UpdateRequest` once the transaction of the plan commits. A retry of
`vcs update` or `vcs checkout` then names that version, so the name `prev` or
`next` never counts from the version that the journal reaches.

Catalog1 keeps its snapshot, because its operations do not check what they
read. A sealed admission proof records SQLite `data_version`, connection
`total_changes` and exact durable authority metadata. Each catalog1 content
operation checks that proof under its writer reservation before a private
lookup. The saved metadata includes the root-conflict predicates. Refreshing
only the connection counter cannot accept a newly contradictory projection.

An unrelated external commit conservatively requires explicit readmission.
Unexpected writes on the same connection also require readmission.

In catalog1, supported private file operations refresh only `total_changes` after checked
commit or rollback. They preserve the admitted root and policy, and they never
advance the saved `data_version`. Future root or policy mutation APIs must
invalidate or replace the proof after full validation.

Content operations do not decode the root through a hidden admission budget.
They check durable authority and charge requested content to caller limits.
Creation and open use their separate, explicit admission limits.

## Content bounds and rollback

For a bound catalog1 repository, use `put_private_file_content` to store private
bytes. Use `read_content` to retrieve content through `LocalOwnerRepository`.
Every content read or write receives finite `Limits`. Those limits bound each
stored envelope, decoded output and aggregate stored and decoded work. No limit
bounds the length of a delta chain. Reconstruction checks every intermediate
native size and full hash.

A RID is a native artifact row identifier. A visited-RID set rejects cycles.
A phantom is an artifact whose content is missing. Shunned artifacts are excluded
by repository policy. Missing, phantom and shunned baselines reject
successful reconstruction.

The four-byte big-endian envelope retains native codec behavior. Excess
capacity and bytes after the first complete zlib stream are accepted. Exact
repository size and hash still have to match. A short `NoPayload` result cannot
stand in for valid empty content.

`compression::pack_bounded` uses the existing encoder and checks the full
stored length before each output reservation. Its ceiling includes the header.
The encoder also uses a fixed 8192-byte working buffer and backend state.
The ceiling is not a bound on every allocation in the process.

A hash, policy, codec, schema or resource error makes the borrowed owner
rollback-only. Catching the error cannot permit later SQL or successful commit.
Earlier writes in that transaction also roll back.

Full bytes can replace a phantom or a delta target whose old baseline is
missing. Replacement removes the stale delta row and clears phantom state.
Typed dependents are records in the adapter projections that require the content.
Required orphan, delta or typed dependents cause an explicit refusal until
their native and typed crosslinks are implemented.

## The memory of the proof

`gos v verify` compares each native table with the replay of the history, as
[check a repository](#check-a-repository) says. Its memory follows the largest
artifact, and not the size of every artifact or every row of the history. It also
keeps a few bytes for each check-in and each issue, about 200 bytes for each
check-in.

The proof walks each branch from the newest check-in to the oldest. When
the walk has read the parent of a check-in, it checks the check-in against its
parent. Then it reads the `plink`, `mlink`, `event` and `tagxref` rows of the
check-in by their key and compares them with the replay. The proof then drops the
check-in, unless it is the newest check-in.

The parse of a manifest keeps the bytes of the manifest with no copy. The check of
a check-in builds the manifest that the replay gives, after the parse is dropped.
So the walk holds one manifest at a time, in its parse or in the check, and the
files of at most three check-ins. The content cache may keep one more copy of a
manifest under 32,000,000 bytes.

The proof keeps a few facts of each other check-in, which are its RID, its
receipt and its hash. The receipt is the ID of the receive record of the
check-in. The walk goes from the newest check-in to the oldest, so the proof also
keeps each file artifact whose first use waits for an older check-in.

After the walk, the proof counts each of those four tables with a scan that uses
no index. Each count must be the count of rows that the replay gives, so a row
that no key reaches still changes the count. The proof reads the tables `blob`, `private`, `unsent`,
`filename` and `rcvfrom` in pages of 256 rows. It admits the issues one at a
time, in pages of 256, and it counts the `ticket`, `ticketchng` and typed tables.

The proof keeps the content cache of the chain reader, which holds at most
256,000,000 bytes. For a check-in, it compares the length and the SHA3-256 digest
of the user and the comment in `event`. So it keeps no copy of the comment while
it reads the row.

A check-in with a long comment needs the most memory. The parse holds the manifest and the decoded
comment, and the check holds the comment and the manifest that it builds. So the
proof holds about two copies of the comment at a time. The proof keeps the comment
of a check-in until it checks the row of that check-in, after it parses the parent. So
two adjacent check-ins with long comments make it hold about three copies while it
parses the parent.

For a check-in with a comment of 600,000,000 bytes, `gos v verify` took 1.16 GB, and
`fossil test-integrity --parse` took 578 MB. Up to 0.28.5 the proof took 1.73 GB,
because the parse copied the manifest and the check copied the comment once more.

The earlier proof read each table whole and then compared the tables. The proof keeps a difference that the walk finds until that
same point. So each phase of the proof still reports in the order of the earlier
proof:

1. a defect of a manifest or of the chain, newest first
2. a history of more private check-ins than the bound of the walk, a generation above 0
   with no check-in, or a head that is on no branch that the walk reads
3. a defect of an issue or of the project binding
4. a first use of a file artifact under another receipt, or a user or comment
   that is not UTF-8, of the oldest check-in first
5. a table that differs from the replay
6. a receive record that no check-in, issue, cluster or stock artifact owns, then
   the checkout keys and the tracked files

In a repository with two defects in one phase, the proof can report a different
one of them than the earlier proof did. Most refusals of phase 5 have the same message,
`recording native projection differs`.

The proof first runs the checks of open, and checks the shared root, the tables that must stay
empty and the checkout registration.
Then, before these phases, it runs `PRAGMA integrity_check` of SQLite. The proof
reads rows through indexes that the earlier proof did not use, so an index that no
longer matches its table could hide a row or show a row that is gone. If the check
fails, the proof refuses the repository with `repository index integrity failure`, exit 74.

The check reads every page of the file. It also looks up each row in each index of
its table, and checks the `NOT NULL` constraints. So its time grows as the rows of
each table times the indexes of the table, times the depth of an index. The unit of
that time is a page read through the page cache. The check keeps one bit for each
page, besides the page cache.

## Delta storage

Fossil stores an old version of a file or a manifest as a delta against a newer
version. A row of the `delta` table names the target RID and its source RID, and
the `blob` row of the target holds the compressed delta. Each catalog 25 command
reads these deltas, and `gos v commit` writes them as `fossil commit` does.

Stock `fossil repack` and
`fossil rebuild --compress-only` both leave a repository that Gossil admits. Each
keeps the `g_` tables, and adds the config row `hash-policy` in a repository
made by 0.28.8 or earlier. No check of Gossil reads that row. A plain `fossil rebuild` drops the `g_` tables, as
[check a repository](#check-a-repository) says.

`just delta-oracle` checks these claims with the pinned Fossil. It runs one
history in `gos` and in Fossil and compares how each stores every file version.
The same versions must be deltas, each against the same source and with the
same bytes. Fossil `test-integrity` and `artifact` read every version of the `gos`
repository. Then it runs `fossil repack` and `fossil rebuild --compress-only` on
copies, and `gos` reads, commits to and verifies each copy.

### Deltas at a commit

A commit first stores each new version in full. Then it makes the same calls of
`content_deltify` as `fossil commit`, in the same order:

1. The old version of each changed file, in the order of the checkout rows.
2. The parent manifest.
3. The old version of each changed file again, in the order of the paths.
4. The public root, the merge parent of each check-in after the first.

One `gos v add` gives its new checkout rows the order of their paths, as
`fossil add` does. The files that a walk of a directory finds take that order too.
So the first calls also come in the order of Fossil.

Each call applies the rules of Fossil, in the order of Fossil:

- A target that is already a delta stays as it is.
- A target that is missing, a phantom or shunned stays as it is.
- A target or a source of fewer than 50 bytes stays full.
- A public target takes no private source. So the public root stays full.
- When the target is an ancestor of the source in the delta graph, the source
  is stored in full again and the call makes no delta. The second call for the
  same file then makes it. This happens when a file goes back to older content.
- The delta must hold less than 75 percent of the bytes of the target. Fossil
  compares the sizes before compression, and so does Gossil.

The delta bytes come from [the delta encoder](delta-encoder.md). Each change
happens inside the one transaction of the commit. Before the transaction
commits, the commit reads back each artifact whose storage it changed. It empties
the content cache first, so each read applies the stored deltas. The chain
reader checks the size and hash of every link. A failure rolls back the whole
commit, and the repository keeps every byte that it had.

The commit stays within the ceilings of each artifact. Both versions of a file are
under the output ceiling, because the commit refuses a larger file. A delta
whose envelope would be over the stored ceiling is not written, and the old
version stays full. When a source must be stored in full again but its full
envelope is over the stored ceiling, the source stays a delta.

Each call holds the old version, the new version, the two hash tables of the
encoder, the delta and its envelope. The two tables take half the size of the
new version. The call keeps the delta only when it is under 75 percent of the
old version. So one call holds at most about 4 times the larger version of the
pair, and the calls run one at a time.

The reads go through the content cache, which holds at most 256,000,000 bytes.
The cache can keep one more copy of each version under 32,000,000 bytes. The
time of a call is linear in the sizes of the two versions. The proof reads each
changed artifact once more, so a commit reads each changed file about three
times in all.

`gos issue task create` writes only new tickets, so it makes no delta. Fossil
deltifies a ticket only for a ticket column that names a "baseline" for
another, and the Gest schema has none.

### Pages of the blob table

SQLite stores the rows of the table `blob` in pages of 4,096 bytes. A full manifest of
100 files takes 2,000 to 4,500 bytes. A row of up to 4,061 bytes stays in one page. A
larger row keeps 489 bytes in the page and puts the rest in extra pages, which
SQLite frees and uses again when the row becomes smaller. The next commit makes the
manifest a delta of about 200 bytes.

An `UPDATE` that makes a row smaller leaves its page as it is. New rows go to the
last page, because each new RID is the largest. So the page of the old manifest
stays mostly empty. Up to 0.56.0, when a shared commit also wrote a private
check-in and so stored two manifests, the SQLite file grew by about one mostly empty page for each commit. In a run
of 400 shared commits, 82 percent of the pages of `blob` were unused.

So a commit stores a delta by a `DELETE` of the row and then an `INSERT` of the row,
in `shrink_content` of `src/storage/content/deltify.rs`. The new row has the same
RID, receive ID, size and name, and holds the delta. A `DELETE` lets SQLite merge a
page that is less than a third full with the pages beside it. The row holds the
same values as after an `UPDATE`, so Fossil reads it the same way.

`fossil test-integrity`, a stock clone and `just delta-oracle` pass on such a file, as
they did before the change. In the same run of 400 commits, the table `blob` took 108
pages and not 410, and the file took 1.90 MB and not 3.14 MB. The test `the_pages_of_the_blob_table_stay_dense` in
`tests/delta_storage_cli.rs` checks that the pages of `blob` stay at least half full.

### Work before the write lock

Only one process at a time holds the write lock of SQLite. A command that waits for
it gives up after 15 seconds, and tries once more. So a commit reads, hashes and
compresses its files before it takes the lock. Before the lock, it also makes the
delta of the old version of each changed file. A commit of one file of 500 MB then holds the lock
for about 6 seconds and not 38. The section "Results of the lock steps of version
0.55.0" of [the capacity guide](capacity.md) gives the times.

The work before the lock runs in a read transaction, which takes no lock. It keeps each result
with the facts of the read that gave it. These facts are the size, the times, the
inode and the mode of the file, and the identity of each folder on its path. The commit keeps a delta under the
names of its two versions, and a name fixes the bytes. The compressed bytes wait in a
spool file with no name, in the folder of the repository. So the memory that the
commit uses still grows with its largest file.

The write transaction then makes every decision of the commit from its own rows,
as a commit with no preparation does. It takes a prepared result in place of a read only where its own rule
needs that read. The final recheck of the commit proves that each prepared file
kept its facts to the end of the transaction. When a file did not, the commit rolls
back and runs once more, and reads each file inside the transaction. The stored
artifacts and deltas are the same bytes as those of a commit that reads inside the
transaction.

The proof of the deltas, the check of the recorded state and the admission of new
artifacts stay under the lock. In a tree of 10,000 files, a commit of one changed
file holds the lock for about 0.44 seconds. A commit of all 10,000 files holds it for
about 1.7 seconds.

### One chain reader

Every read of stored content goes through one chain reader. It serves file
content, manifests, tickets, the timeline, `cat`, the issue commands and the comparison
of a commit with its parent. The reader:

1. Walks from the target to the first full artifact through the `delta` rows.
   It reads only the size, name and source of each row, and loads no content.
2. Refuses a link whose recorded size is over the output ceiling, with
   `content output limit`, before it loads any content.
3. Refuses a RID that it meets twice with `content delta cycle or invalid RID`.
   So the walk stops after at most as many steps as the `blob` table has rows, as
   in Fossil.
4. Applies the deltas from the full artifact outward, and loads one stored
   envelope at a time.
5. Checks the size and the full hash of every version on the way.

The reader uses a loop and not recursion, so its stack does not grow with the
length of the chain.

### The cache and the cost of a long chain

Each operation keeps a cache of decoded versions in its content budget, as
`content_get` of Fossil does. The cache holds at most 2,000 versions and
256,000,000 bytes, and drops the version that was used least recently. It keeps
the full artifact at the end of a walk, every eighth version on the way back and
the version that the read returns. It keeps no version over 32,000,000 bytes.
A version from the cache must still match the name and the size of its row.

The cache makes the common walks linear. A walk from the newest version to the
oldest finds the next newer version in the cache at each step, so it applies one
delta per version. A walk from the oldest version to the newest finds a cached
version at most eight steps away. So a chain of N versions costs about N
applications of a delta in the first order, and about 8N in the second. A walk in an order that
defeats the cache costs at most N steps for each read. In the worst case, it costs
N squared steps over all the reads, as in Fossil.

The content limits still bound each read. The stored ceiling bounds each
envelope and the output ceiling bounds each version. The totals bound the stored
and decoded bytes of the whole operation. A copy that the cache gives counts
toward the total decoded bytes. When a read stores a copy in
the cache, that copy counts toward no total.

### The proof in verify

`gos v verify` proves every stored artifact before it replays the history. It
rebuilds each delta outward from the full artifacts, as `rebuild_step` of Fossil
does, so it applies each delta once. Its time is linear in the decoded bytes of
all the versions. It reads the full artifacts, and the deltas of each source, in
pages of 256 rows.

The proof keeps the bytes of a source until it has rebuilt each delta of that
source. In a tree where one source has several deltas, the sources of several
levels of the tree wait at once. The proof keeps at most 64,000,000 bytes of
these waiting sources, besides the source of the next delta. Over that ceiling,
it drops the sources that have waited longest. When the next delta of a dropped
source comes, the proof reads the source again through its chain.

So a hostile tree of copy deltas costs time, because the proof reads sources
again. It does not make the proof hold the depth of the tree times the size of a
version. Fossil keeps each level in the recursion of `rebuild_step`, with no
ceiling.

For each later delta of a dropped source, the proof reads the source again, once,
through the content cache. When the versions are over the 32,000,000 bytes that
the cache keeps, each such read applies each delta of the chain of the source. So
in the worst case, the time of the proof grows as the count of deltas times the
depth of the tree. The time of a read in an order that defeats the cache grows the
same way.

The proof reads the size and the stored length of an artifact before it loads
the artifact. It refuses a size over the output ceiling, and a stored length over
the stored ceiling, with no load.

It refuses:

- a `srcid` that is not an integer, with `corrupt delta baseline RID`
- a delta row whose target is missing or a phantom, with
  `content delta target unavailable`
- a delta row whose source is missing or a phantom, with
  `content delta source unavailable`
- a public artifact whose source is private, with
  `public content has a private delta source`
- a version whose size or hash is wrong, with `native content size mismatch` or
  `native content hash mismatch`
- a delta row that no walk from a full artifact reaches, which is a loop, with
  `content delta cycle`

Open makes none of these checks, so its cost does not grow with the history.

### Differences from Fossil

- A read in Fossil checks no hash, and `fossil test-integrity` checks each
  artifact. A read in Gossil checks the hash and size of every version in the
  chain, so a broken link fails at that link.
- The Fossil cache keeps only the versions inside a chain. The Gossil cache also
  keeps the version that a read returns, because the next read of a newer-first
  walk starts there. So it holds a second copy of that version. The cap of
  32,000,000 bytes for each version keeps the cache from holding a large file
  twice.
- Fossil stops with a panic on a loop. Gossil refuses the read, and `verify`
  refuses the repository.
- Fossil `test-integrity` does not check that a public artifact has no private
  source. `verify` does, because a sync would send the public artifact without
  its source.
- The public root of a Gossil repository must stay full. Every other artifact is
  private, and a public artifact takes no private source. So Fossil never makes
  the root a delta.
- Fossil reads back every artifact that a commit adds. A commit of Gossil hashes
  each new version before it stores it, and reads back only the artifacts whose
  storage the deltas changed.
- Fossil has no stored ceiling for one artifact, so it writes a delta of any
  size. Gossil keeps a version full when its delta or its full envelope is over
  the stored ceiling.
- Git limits the depth of a delta chain in a pack, 50 by default, when it writes
  the pack. Fossil sets no such limit, and neither does Gossil when it reads.

## Read recorded checkout ancestry

`LocalOwnerRepository::recorded_timeline_page(checkout, offset, limit, limits)`
returns one page of the ancestry of an explicit existing catalog 25 checkout, as a
`Vec<RecordedCheckin>`. The page skips the newest `offset` entries and then holds
at most `limit` entries. A `limit` of 0 holds every remaining entry, as in
`fossil timeline`. `LocalOwnerRepository::recorded_timeline(checkout, limits)`
returns the whole chain, as the page with offset 0 and limit 0. Each row has
`hash: String`, `date: Vec<u8>`, `actor: Vec<u8>`, `comment: Vec<u8>`,
`private: bool`, `branch: Option<String>`, `tags: Vec<String>` and
`compartment: Option<String>`. `compartment` names the compartment of a check-in C, and
is `None` for a check-in of the code.

The generated [Rust API](api/index.qmd) gives the exact signatures.

The ancestry holds each check-in of every branch once, newest first, and ends with the
immutable shared empty root S. It includes the branches of the compartments.

`LocalOwnerRepository::recorded_timeline_part(checkout, compartment, offset, limit, limits)`
reads one page of one part. `Some("main")` reads the code, which is every branch but the
branch of each compartment, with S last. The name of a private compartment reads the
branches of that compartment only, with no S. `None` reads every branch, as
`recorded_timeline_page` does. The method refuses an unknown name.

`LocalOwnerRepository::recorded_timeline_at(checkout, compartment, version, offset, limit, limits)`
takes `-r VERSION` too. In a working copy with no Git, the name of a compartment reads the chain of
commits of that compartment by first parents, which ends at the paired C of the head, or of
`version`. A version needs a compartment. Each row also has `code: Option<String>`, the check-in of
the code or the Git commit that the card of a C names, and `None` for a check-in of the code.

The tip is the newest check-in, and the
checkout can be at an older version after an [update](#update-journal). The root
is the last entry, with `private == false`. Every private row has
`private == true`, and every shared check-in has `private == false`. A page holds S only
when the page reaches it. Before any recording, S is the sole entry. An
offset past S gives an empty page.

The reader follows each branch from its tip by its parents, and merges the
branches by date. Each check-in has a later date than its parent. A commit checks
the date of its parent, and the full proof refuses an equal or backward date
anywhere in the history.

Hashes are full verified native identities. Dates preserve native D-card bytes;
actor and comment preserve the decoded native U-card and C-card bytes exactly.
The supported metadata is UTF-8 without NUL, but these public fields remain byte
vectors. The reader does not normalize dates, abbreviate hashes or use edited
display metadata.

The reader walks the manifests from the tip of each branch to the end of the page.
It reads the manifests of the skipped entries too, because each manifest names
its parent. It reads the event row of each entry of the page, and refuses an
event whose user or comment is not the U or C card of its manifest.

In a walk, the reader counts the check-ins that Gossil wrote, and refuses the walk when
the count passes the bound of the walk. The bound is the sum of the generations of all checkouts and
`closed_generation`. A stock check-in does not count. Each update adds 1 to
a generation. Each commit and each capture adds the number of check-ins that it writes, pin
check-ins included, so the history can be shorter than the bound. When the walk reaches S, the reader
also refuses a generation above 0 with no check-in, and a working copy whose head
is on no branch that the walk reads.

It reads no file content,
and nothing past the end of the page. The full proof of `gos v verify` checks
the rest of each event row, and every manifest.

One transaction runs the checks of each command, walks the manifests and reads
the event rows of the page. Each manifest has the parser ceilings of one artifact,
and each SQL row the ceilings of one row. The read has no parser or content
ceiling on the whole chain, as the full proof has none. The page bounds the
work. It reads at most `offset + limit` manifests and `limit` event rows. The
result capacity is charged before allocation.

The walk drops each manifest and its parse once it has the facts of the check-in.
For a check-in that the page skips, it keeps only the hash, about 100 bytes, to
find a loop. For each entry of the page, it keeps the hash, the date, the user and
the comment. It checks the user and the comment against the event row one entry
at a time. So the memory of a page follows the largest manifest, the entries of
the page and about 100 bytes for each check-in that it skips. The content cache
of the chain reader adds at most 256,000,000 bytes.

Versions up to 0.25.0 kept every manifest and parse of the page, and refused a
page whose older check-ins held more than 1 GiB.

Versions up to 0.17.0 parsed the whole chain under one parser
ledger, which refused about 455 one-file check-ins.

Success returns the page only after checked transaction completion. There is no
truncation inside a page. Missing checkout, changed authority, unsupported or
corrupt state, invalid limits, an artifact or row over its ceiling, allocation,
provider and transaction failures return `StorageError`. The first operation
cause and separate cleanup failure retain their existing precedence.

This operation reads no working-file contents, makes no durable mutation and
publishes no locator. Pending additions and dirty or deleted working files do
not change its recorded result.

The source [timeline and log commands](cli.md#read-recorded-ancestry)
expose this reader as compact NDJSON, 20 entries unless `--limit` says otherwise.
With `--format text`, they print the same page in the form of `fossil timeline`.

Existing-locator opening admission is separate from the API operation.
Serialization has a third allowance, for one row. That allowance is the total
decoded ceiling of the CLI, 2^60 bytes, which no row reaches. No
whole-invocation aggregate budget is claimed. The one filter is the part that
`recorded_timeline_part` reads. Revision selection and broader Fossil timeline behavior
remain deferred.

## Read recorded files of a version

`LocalOwnerRepository::cat_files(checkout, request, limits, tracking, out)` reads
the recorded bytes of files of one version, for `gos v cat`. A `CatRequest` holds
the version name, the paths and the value of `--compartment`. The method finds each
path in the code first, then in each private compartment. The method selects the version by the
names of `update`. With no name, it reads the version that the checkout is at, as `fossil cat` does.

In a working copy with no Git, the method reads a compartment at the paired C of the version, and the
code at the check-in that the card of a C names. Over a Git worktree, it reads a compartment at the
check-in that the compartment had at that version. The section
[Read the code and the compartments](cli.md#read-the-code-and-the-compartments) of the command
reference gives the rules.

The method reads each file through the [one chain reader](#one-chain-reader),
under the ceilings of one artifact. It gives the bytes of each file to `out`
before it reads the next file, so it holds one file at a time. It reads no
working file and writes nothing.

The method refuses a path that no part holds at the version, in the words of Fossil.
The message is `no such file: PATH` with no version name, and
`file PATH does not exist in check-in VERSION` with one. When a later file is
refused, `out` keeps the bytes of the files before it. A failure of `out` stops
the read, with that failure as its cause.

The source [cat command](cli.md#print-a-recorded-file) exposes this method.

## Show the changes of files

`LocalOwnerRepository::diff_files(checkout, request, limits, tracking, out)` gives
the text of `fossil diff` for `gos v diff`. A `DiffRequest` holds the names of the
two versions, the paths, the options `brief` and `verbose`, and the lines of
context, and the value of `--compartment`. The method shows the code first, then each
private compartment with a change, as the section
[Read the code and the compartments](cli.md#read-the-code-and-the-compartments) of the
command reference says. With no `to`, the method compares the version of `from`, or the version
that the checkout is at, with the working files. It finds the changed files as
`checkout_changes` does, and reads a working file through the checkout root only
to show it. With `to`, it compares the files of the two versions in path order.

The method reads each version of a file through the
[one chain reader](#one-chain-reader). It holds in memory only the two versions of one
file at a time, and gives the text of each file to `out` before it reads the next. It writes
nothing. When a named path matched no file to show, and nothing is at that path
under the root, the method refuses the path. Like Fossil, it gives the refusal
`not found: 'PATH'` after the text.

The source [diff command](cli.md#show-the-changes-of-files) exposes this method.

## Resolve the wikilinks of the working files

`LocalOwnerRepository::resolve_links(checkout, request, limits, tracking)` finds each wikilink of
the Markdown working files of a working copy, or of the text of a task, an artifact or a change. It
also finds the one target that each link names, for `gos v links`. `checkout` is `None` for a SQLite
file with no working copy.

A `LinksRequest` holds the version name, the paths, the value of `--compartment` and the flag
`markdown`. It also holds the sources `entities`, such as `task:ID`, and the flag `private` of the
check.

The method returns a `LinksReport`, which holds one `LinkSource` for each of these:

- a working file that the method read
- a source in `entities`
- a path of the request that names no working file

Each source holds its links as `ResolvedLink` values, or the reason that it cannot be read. Each link
holds a `LinkTarget` or a `LinkRefusal`.

With no version, the method reads the working files on disk. The code then resolves as the working
copy tracks it, and each compartment at the check-in C that the working copy shows. With a version,
the method reads the working files of that version. The code then resolves at the check-in of the code
of the version. Each compartment resolves at the paired C of the version, also when the version is the
head.

For a task in `entities`, the method reads its title and its description. For an artifact or a change,
it reads the title and the body. The path links of such a source resolve in the working copy. With
no working copy, or over a Git worktree, the method refuses each of them by name.

With `private`, the report keeps only the links of the check. They are each refused link, each link to
a private target, and each link whose body is shorter than the full ID or hash of its target.
`ResolvedLink.short` gives the length of such a body. The report does not keep a path of the code that
resolves, because the tree of the check holds it.

The method runs in one read snapshot, takes no write lock and writes nothing. A source that cannot be
read gives its reason, and the method goes on with the next source. The
[wikilink guide](wikilink.md) gives the parser, and the source
[links command](cli.md#list-the-wikilinks-of-the-working-files) exposes this method.

## Update journal

`LocalOwnerRepository::update_checkout` moves a working copy to another version of
any branch, and writes the tree of that version. The `head` of `g_checkout`
then names that version, public or private, which need not be the tip.

Each move
adds 1 to `generation` and to `pending_version`. The first move of a checkout
that never had a check-in lifts `pending_version` to two above the new
generation, as `branch new` does. So every checkout with a generation has the
least pending version of one whose first step was a commit. Each checkout has
its own journal row, so only the next write command of a checkout finishes an
update that stopped in that checkout. A commit adds the count of
check-ins that it writes. The tip of each branch is a leaf of the `leaf` table.

The update writes in two transactions:

1. The plan transaction writes one `g_journal` row and one `g_journal_file` row
   for each path that changes, with its kind, hash and mode before and after.
   In the same transaction it rewrites `g_vfile` for the new version, updates
   the `g_vvar` rows, and sets `availability` to `recovering`.
   It also stores the racy stamp, which is the second at which the update read
   `julianday('now')`. It reads that time before it checks the first file for an
   edit. An update saves the state that it replaces for undo, and a checkout
   clears the saved state, as the section [undo state](#undo-state) says.
2. The second transaction holds the write lock while update writes the files.
   Then it sets the time of each written row, deletes the journal and sets
   `availability` to `ready`. A written file can differ from its row in its
   bytes or its executable bit, as after `revert -r` or an undo of a revert.
   Such a file gets the time 0, so that each later status reads it and finds
   the edit.

The update finds each edit by the rule of `status`, so it reads only the files
that status reads. The update saves each file that it replaces for undo, so before
it writes, it refuses each tracked file that it cannot open, with
`cannot open FULLPATH for reading`. Status marks a pending addition whose file is missing as
missing, and not as added. The update still refuses such a path as an addition.

A file that the update writes gets a time no earlier than the racy stamp, so the
next status or commit reads it again. The recorded time of a file that the
update keeps does not change, unless the record is racy under the old stamp.
Then the update sets the time 0 before it stores the new stamp.

Open admits `ready` with no journal, `recovering` with a journal in state
`pending`, and `blocked` with a journal in state `blocked`. The journal must
name the heads and counters of the checkout. Each library write, such as
`add_files` or `commit_private_tracked_files`, refuses a checkout that is not
`ready`.

`finish_update` runs the journal again. It moves only forward, and it
skips a path that already holds its after state. The path of a removed file can
hold a directory when the journal writes a file below that path. An earlier run
made that directory, so the file counts as removed. At a path that holds neither
state, it sets `blocked` and stops, and changes nothing at that path.

The full proof walks from the tip, and reads the current version again when it
is not the tip. The witness of the fingerprint must be at least the receipt of the
current version. It must be the receipt of the root, a check-in, an issue or a
cluster.

`commit_private_tracked_files` refuses a checkout whose current version is not
the tip, because the check-in would fork the line.

## Undo state

`revert_checkout` and `update_checkout` save the state that they replace, and
`undo_checkout` swaps it back. The tables and keys are those of Fossil's
`undo.c`:

- `g_file_undo` holds one row for each saved path, with `existsflag`, `isExe`
  and the bytes in `content`. `redoflag` is 1 after an undo.
- `g_undo_vfile` holds the rows of `g_vfile` before the command. Each racy
  row is saved with the time 0, so a later stamp does not trust it.
- The `g_vvar` key `undo_available` is 1 when undo is available and 2 when
  redo is. `undo_checkout` names the version to go back to, and
  `undo_cmdline` holds the command line.
- The `g_vvar` key `undo_compartments` is Gossil's own. Only an update that moves a
  private compartment to another check-in writes it. For each such
  compartment, it names the check-in that the working copy showed before. Each entry
  is `ID:HASH`, in the order of the ID, with one space between entries. An empty HASH
  means that the working copy showed no check-in of the compartment.

A revert saves the bytes that it reads from each file in the plan
transaction. An update saves the bytes of the current version, which the
repository holds.

A row holds the path and the checkout ID beside the file, and
SQLite counts every column against the row ceiling. The room of a row is the
most bytes of a file that the row can save, and `undo_payload` gives it. The
room is `max_stored_bytes` less the bytes of the path, the bytes of the checkout
ID and a margin of 1,024 bytes.

A file larger than the room gets no row. A revert refuses such a file when its bytes
are an edit, and names it. An update that replaces or writes such a file clears the
saved state and goes on without undo. Undo and redo refuse a saved path that holds
such a file, so an undo could not take back the update that wrote it.

Revert, undo and redo store a plan in the [update journal](#update-journal),
with the operation `revert:N`, `undo:N` or `redo:N`. For each path, the journal
writer reads the bytes from the repository when the repository holds them.
Otherwise it reads them from the saved row and checks their hash. In an undo, a
saved row takes the replaced bytes in the plan transaction, unless the swap
writes bytes that the repository lacks. Then the row keeps those bytes until
they are on disk, and the journal fills the row from the repository when it
finishes.

A swap refuses a path that holds bytes missing from the repository, except in a
redo of a revert. There the written bytes are in the repository. So at each
point of a crash, the bytes of each state are in the repository, on disk or in
a saved row.

A revert that changes no file and no row keeps the saved state.
`commit_private_tracked_files` and a checkout clear it, as Fossil's
`undo_reset` does.

Admission accepts either no undo keys and empty tables, or the three keys of
Fossil with rows of the shape that undo writes, with or without `undo_compartments`.
`undo_checkout` must name a check-in, and each row of `g_undo_vfile` of the code must
name it. A row of a compartment that `undo_compartments` names must name the check-in
of that key, which must be a private check-in on the branch of that compartment. Each
other row of a compartment must name the check-in that the working copy shows.
`g_undo_vmerge` stays empty. Undo checks the saved version against the history before
it swaps.

## Private branches

A check-in W of a private branch is a private manifest, written as
`fossil commit --private --branch NAME` writes one. It holds every tracked file,
and each new file version is private content. It has exactly one parent. The parent is the
root, a public check-in, or another W, of its own branch or of another private branch.

The first W of a branch has the T cards `*branch * NAME`, `*sym-NAME *` and
`-sym-OLD *`, where OLD is the branch of the parent. A later W has no T card. Its
native rows are those of `fossil rebuild`, with one `plink` row and `mlink` rows with
no auxiliary row.

On the first W, its `tagxref` rows set `branch` and `sym-NAME` and cancel
`sym-OLD`. Each later W has copies of the first two.
`unsent` and `private` hold each artifact of W, and `unclustered` holds none.
The private ledger holds each artifact of W that the commit wrote. After a commit at W, the head of the working
copy is W.

A branch has at most one open leaf. So `branch reopen` refuses a closed leaf when
another open leaf holds its name. It also refuses two leaves of one name in one
call.

`branch close` and `branch reopen` write one control artifact for the leaves of
private branches. It holds a D card, a T card `+closed HASH` or `-closed HASH` for each tip, sorted by tag and then by
hash, a U card and a Z card. Its `event` row has the type `g` and the comment that
Fossil writes, such as `Edit [HASH16|HASH10]: Mark "Closed".` The tip gets a
`tagxref` row of the tag `closed`, with the control artifact as its source. The
artifact is private. It is in `unsent`, in the private ledger and not in
`unclustered`. Stock Fossil writes the same artifact public, so a clone holds a phantom
of the private tip.

`verify` admits each control artifact before the walk. It checks the canonical
bytes, the `event` row, and the newest `closed` row of each tip. It refuses a
control artifact that sets a tag other than `closed` and `sym-NAME`, and names
the tag. It refuses a public control artifact that names a private check-in,
because a clone would hold that hash. Fossil's rules check each public control
artifact, such as one of stock `fossil tag add` on a public check-in, as the section
[public artifacts](#stock-artifacts) describes.

## Shared branches

A check-in of a shared branch other than `trunk` is a public manifest, written as
`fossil commit --branch NAME` or `fossil branch new` writes one. It holds the
tracked files as public content. Its P card names one parent, a public check-in. Its native
rows and its `unclustered` and `unsent` rows are those of a shared check-in of trunk. Its tag rows are those of a check-in W of a private branch.
The first check-in sets `branch` and `sym-NAME` and cancels `sym-OLD`, and each
later one copies the first two.

A W may follow a check-in of a shared branch, and then names it as its one parent.

`commit --close` adds the card `T +closed *`, after the cards of the branch and
before the cancel. Its native row is a `closed` row of `tagxref` with the
check-in as its source, and the value NULL.

A shared branch has at most one open leaf, and so does each private branch. A new
branch takes no name of an open branch of either scope. The proof still admits one
open leaf of a name in each scope, which a stock write can make. A reopen refuses a
leaf whose name an open leaf of either scope holds.

`branch close` and `branch reopen` write one control artifact for the leaves of
each scope. The artifact of the shared leaves is public. It is in `unclustered` and
`unsent`. The artifact of the private leaves is private, as the previous section says.

`verify` admits a public control artifact only when each hash that it names is a
check-in of a shared branch other than `trunk`. It proves the `closed` row of
each check-in that a `+closed` card closes, unless a control artifact set a
newer row.

### The privacy of a branch

`trunk` is shared. Each other branch that Gossil makes is private unless the SQLite
file records it as shared. The record is one row of Fossil's table `config`, with the key
`gossil-branch:NAME` and the value `shared`. Gossil writes the time in Unix seconds
in its `mtime`, as Fossil's `db_set` writes a setting. The row needs no new catalog.

`write_check_in` of `recording.rs` writes the row in the transaction of the first
public check-in of a branch other than `trunk`. So `branch new --scope shared` and
`commit --branch NAME --scope shared` write it, and a dry run rolls it back with the
check-in. No other command of this build makes a branch shared or public. A later
commit on the branch, a private branch, a tag and a close write no row.

The rule of the public artifacts runs `refuse_branch_rows` last, so `verify` and
each write check the rows. It refuses these states, and each refusal names the
branch:

- a row with a value other than the text `shared`
- a row whose name the rules of a new branch name refuse, such as `trunk` or a name
  with a space
- a row whose branch holds a private check-in

A public branch with no row is shared too, and the check never refuses it. Stock
Fossil never writes the row, so a branch that a pull or a stock `fossil branch new`
brings has none. Such a branch blocks no write, even beside a private branch of the
same name. A SQLite file of Gossil 0.59.0 can hold a shared branch with no row beside
a closed private branch of its name, and such a branch blocks no write either. Gossil writes no
row for such a branch.

A stock `fossil publish` of a private check-in leaves a ledger row whose artifact is
no longer in `private`. The ledger part of the rule refuses that row by its artifact,
before it checks the branches.

A shared branch with the name of a closed private branch writes a row that the check
refuses. A private branch with the name of a closed shared branch that has a row
puts a private check-in on the branch of that row, which the check also refuses. So
the write that would make such a branch rolls back, and its message names the branch.

A commit of Gossil 0.59.0 on a closed shared branch with a row
leaves a private check-in beside the row. The refusal then names the repair,
which deletes the row with `sqlite3`. A public branch with no row stays shared.
The repair runs `sqlite3` and not `fossil sql`, because stock Fossil refuses a
SQLite file that `gos v lock` locked.

Fossil sends a row of `config` over the network only when `aConfig` of
`configure.c` names it. So a stock clone over HTTP, a pull and a push carry no row.
`fossil clone FILE` and `fossil clone file://FILE` copy the SQLite file, and keep
the rows. A stock `fossil rebuild` keeps the table `config` too.

## Tags

A tag is the tag `sym-NAME` on one check-in. `tag add` and `tag cancel` write one
control artifact with one card, `T +sym-NAME HASH ?VALUE?` or `T -sym-NAME HASH`,
between a D card, a U card and a Z card, as `fossil tag add` writes it. The value
is encoded as Fossil encodes a card value, so a space is `\s`. Its `event` row
has the type `g` and the comment of Fossil, such as `Edit [HASH16|HASH10]: Add
tag "v1" with note "first one".` The check-in gets one row of `tagxref`. The row
has the control artifact as its source, the type 1 for an add and 0 for a cancel,
the value, and the date of the control artifact. The D card of each control
artifact, of a tag or of `branch close` or `branch reopen`, must use the native
date grammar, as the date of a commit does, so that each rebuild reads one date.

A private tag has a private control artifact, which is in `unsent` and in the
private ledger, and not in `unclustered`. A public tag has a public control
artifact, in `unclustered` and `unsent`. A tag of a private check-in is always
private.

`commit --tag NAME` adds the card `T +sym-NAME *` to the new check-in, after
the cards of the branch and `+closed`, and before the cancel of a branch. The
check-in gets a row of `tagxref` of type 1 with itself as its source.

Within one commit, a new `tag` row of a tag
of S or W takes its ID after the name of a new branch. `verify` checks these IDs. A rebuild numbers the tags in its own order.

`verify` checks that each row of `tagxref` of a tag is the row that the newest
card gives. That card is the card of the check-in itself, or the newest control
artifact for that check-in and name. Two control artifacts with the same date for one tag
are refused, because a rebuild could take either. The scope of a version name
of a tag is the scope of the artifact that set its row.

`branch new` and `commit --branch` cancel only the branch of the basis.
`fossil commit --branch` also cancels only propagating tags, so its cards are the
same. `fossil branch new` writes a cancel card for each `sym-` tag of the basis,
including the plain tags, though a plain tag never reaches the new check-in.

## Stock artifacts

Stock Fossil can write public artifacts into the Gossil file, by a push back, a pull
or a stock command on the file. Catalog 25 keeps no receipt of publication, and
Gossil does not tell them from the public artifacts that it wrote. So the walk and the proof
read the rows of each public artifact as Fossil's crosslink writes them for a received
artifact, and check it by Fossil's rules. The
code is in `recorded_history.rs`, `history_proof.rs` and `stock_artifacts.rs` of
`src/storage/repository/`.

- **Check-ins.** The walk reads a stock check-in on `trunk` or a shared branch on
  its line. The proof replays its `mlink` rows with Fossil's rules for a merge, a
  cherry-pick and a rename. The rule for a rename gives the old name in `pfnid`.
  The proof also replays the rows of `cherrypick` from each Q card. The tip of a
  branch is its newest open leaf by date, which `fossil update trunk` selects. Each
  other open leaf is a fork, as in Fossil. The walk reads the check-ins of the fork as a side line that ends at the
  first check-in of a line.
- **Branch cards.** A first check-in of `fossil branch new` cancels each `sym-`
  tag of its basis, so the proof admits more than one cancel on a stock check-in.
  The rule of the public artifacts below refuses such a check-in when it cancels
  a private tag.
- **Control artifacts.** The proof admits a stock tag, close and reopen of a
  public check-in, and a stock `fossil amend` of its comment or its user. A stock
  tag may name the shared root, though `gos v tag add` refuses it. The proof checks `euser` and `ecomment` of the amended `event` row.
- **Wiki pages and unversioned files.** `admit_wiki` admits each version of a wiki
  page, with its `event` row of type `w` and its `wiki-` tag row. A later version
  also has one `plink` row for each P card, as Fossil's `manifest_add_fwt_plink`
  writes. Each P card must name a version of the same page. `verify` refuses any
  other P card, and its message names the version and the recovery. The tables
  `unversioned` and `cherrypick` may hold rows.
- **Links.** Stock Fossil writes a `backlink` row for a link such as
  `[1234abcd]` in the comment of a check-in or in a wiki page. Each command admits
  a row whose source is a public check-in, with `srctype` 0, or the tag of a wiki
  page, with `srctype` 2. A sync never sends the table. Each command refuses any
  other row, such as a ticket link from a stock `configuration import`, with
  `unsupported table: backlink holds a row whose source is not a public check-in or a wiki page, which neither Gossil nor stock Fossil writes`.
- **Order of new tags.** Fossil numbers the new tags of one push or pull in the
  order that it crosslinks the artifacts, and the rows do not record that order.
  So within one receive record, the new tags may hold their IDs in any order when
  they are tags of check-ins, wiki pages and control artifacts that stock Fossil may
  have written. The
  proof checks that they hold the IDs and the names that it expects.
- **Order of new file names.** A name of `filename` takes its ID at the first
  check-in that names it, in path order within that check-in. Fossil names the
  new files of one push or pull in the order that it crosslinks the check-ins.
  So within one receive record of stock check-ins, the new names may hold their
  IDs in any order. The IDs must still run from 1 with no gap.
- **Receive records.** Stock Fossil writes its own receive record for a push or
  for one of its commands. The proof admits such a record when it owns a stock
  check-in, a stock control artifact, a wiki page or an unversioned file. It also
  admits a record that owns only the files of stock check-ins. A push of several
  round trips writes one record for each round trip. So the files can arrive in a
  record before the record of their check-in.
- **Kinds that the proof does not read.** `refuse_exposed`, the rule below, refuses
  a technote, a forum post and each other kind of event by name. It also refuses a
  control artifact with a propagating tag or a tag other than a branch name,
  `closed`, or a stock `fossil amend` of the comment or the user. So `verify` and
  each write refuse them alike. The walk refuses a stock check-in with
  an N card, a merge that renames a file, and a delta manifest with a B card, in
  `check_foreign_manifest` of `recorded_history.rs`. A read that walks a line refuses
  a delta manifest too, because the files of its baseline are not in its cards.
  `tag list` with no version walks no line, so it lists the names.

Fossil sums the parts of a date in its own order when it computes the Julian day
that it stores. So a
date in a row of stock Fossil can differ from the value of Gossil in the last
bits. The proof takes a date of a stock row as equal when it is within `1e-8` of a
day. A date at noon UTC is a whole Julian day, which SQLite stores as an integer.
The proof compares that integer with the same tolerance.

A stock check-in dated less than two seconds after its parent, or at or before it,
makes Fossil write the `mtime` of the parent again. Fossil does this in
`time_fudge`, at the end of a crosslink, for example in a push or a pull. The new
value is Fossil's own sum of the date of the D card. When the child is dated at or
before the parent, Fossil moves the date of the parent down to 25 ms before the
child. A clock that runs behind can date a child so. Fossil repeats these steps in
at most 30 rounds, so that the parent comes first, and it leaves `omtime` as it was.

So the check of a check-in event, the root included, takes an `mtime` within
`1e-8` of a day of the D card. It also takes an `mtime` below the D card by no more
than those 30 rounds, through `fudged_date` in `recorded_history.rs`. The check of
the root still requires `omtime` to equal the D card exactly.

Three kinds of stock artifact would show private data, and one would take a
branch name that Gossil reserves. `refuse_exposed` in `recorded_history.rs` holds the one rule for the
first three, and `verify` and each write run that same function. The rule refuses:

- a public artifact that names a private artifact as the target of a T card of a
  public control artifact, as a parent in `plink`, in a Q card in `cherrypick`, or
  as a file in `mlink`
- a public artifact that names the ticket of a private task or project, through a
  row of `tagxref` for its `tkt-` tag, which stock `fossil ticket change` writes
- a public artifact of stock Fossil that cancels, by a `-sym-` card, a tag name
  that only private artifacts name. Stock `fossil tag cancel` of a private tag
  writes such a control artifact. Stock `fossil branch new` from a check-in with a
  private tag writes such a check-in, because it cancels each tag of its basis.
  The rule accepts the cancel of a name that the manifest of a public check-in
  adds, or that another public control artifact adds, because that name is public.
  It also accepts a public stock add of a private name, because the add publishes
  that name.
- a row of the private ledger whose artifact is no longer in `private`, or that
  names no artifact

Gossil writes a row of `attachment` only in `gos v source add` and in record writes. Each such row is
an attachment that carries a record on a [Gest artifact](gest-ticket.md). It is private, unless
`gos v source publish` made the entry of a Git repository public. Each write and `verify` refuse a file
that holds any other row of `attachment`.

The web pages of stock Fossil write a public attachment on a
private task or project, and its A card holds the ticket ID. For such an attachment, the refusal
from `attachment_privacy_refusal` in `source_publish.rs` names the attachment, and it starts the
recovery with `Do not push this file`, as the rule does for a ticket change. The same rule refuses a
half-published entry and a stock attachment on a published entry, and `published_ticket_refusal`
there refuses each public ticket of Gossil other than a published Git entry.

The walk refuses the third kind, a public check-in on a name that starts with
`gossil-private/`. A write refuses it when the walk reaches it, and `verify` refuses it too.

### The private ledger

The last part of the rule reads the table `g_private_ledger`, which catalog 12 adds.
Each private artifact that Gossil writes gets a row there, with its RID, in the
transaction that writes it. Such an artifact is file content, a manifest, a control
artifact, a ticket, or a payload or carrier of the record store. When Gossil makes a private artifact
public, in `make_public`, it deletes the row in the same transaction. Stock Fossil
writes no `g_` table.

So a row of the private ledger whose artifact is no longer in `private` is private
content that stock Fossil made public. `fossil publish` of a private tag, task or
file does this. A stock check-in of the bytes of a private file does it too, because
Fossil's crosslink of a public check-in removes the private mark of each of its
files. When a public check-in names such a file, the message names that check-in,
its user and its date.

The rule also refuses a row that names no artifact. `gos v purge` is the one command of
Gossil that removes a private artifact, and it deletes the ledger row of each artifact
that it removes in the same transaction. So only an edit of the file by hand or a stock
`fossil purge` leaves such a row.

The rule admits one such file, the empty file, by any route, because it has no
bytes, and a phantom, which holds none. It refuses each other file by any route. Fossil makes public each file
that a public check-in names, even when the sender held only its hash. So a
crafted check-in that names the hash of a private file or of a private task
makes it public on a push, and no fact of the file tells that apart from a
sender that held the bytes. The message says to restore the backup with `gos v backup --restore`, and to publish
the working file with a commit on `trunk` if the bytes are meant to be public. The crosslink leaves the empty file out of `unclustered`, and the walk
accepts it with no row there.

`tagxref` keeps only the newest card of each tag, so the rule reads the T cards
of each control artifact. It reads them up to the first artifact that the
SQL part of the rule finds, and the first refusal by RID wins. For one artifact, a refusal
that names a private hash comes before the refusal of its row of the private ledger.

The rule reads the T cards from the [tag-check table](#the-tag-check-table), and
parses only a control artifact that has no valid row there.

Last, the rule checks `g_receive` against `rcvfrom`. `g_receive`, which catalog 9
adds, holds the ID and the time of each receive record that Gossil writes, in the
same transaction. Each row of `g_receive` needs
a row of `rcvfrom` with the same ID and time and the user ID 0, which Gossil
writes, and each row of `rcvfrom` with the user ID 0 needs a row of `g_receive`.
Only an edit of the file by hand breaks this match. `g_receive` also serves
[admission at arrival](#admission-at-arrival).

After the check of `g_receive`, the rule checks the privacy of each branch, in
`refuse_branch_rows` of `branches.rs`. The section
[the privacy of a branch](#the-privacy-of-a-branch) gives the check.

A read command runs the rule only when the check of a checkout registration
refuses. Otherwise a read shows each check-in that the rule would refuse, or
leaves it out, as its lenient walk decides. A read refuses a public check-in whose Q card names a private check-in,
because the walk checks each Q card. `tag list` with no version walks no line, so
`refuse_private_cherrypick` looks for such a card in the table `cherrypick`, where
Fossil puts each Q card. Each refusal names the artifact and gives the recovery.

Each write runs the rule in `check_recording_state`, after the checks that open
also runs, so a commit, an update, a revert, an add, a tag and a task creation all
refuse such an artifact before they write. Open and the reads run it only when the
check of a checkout registration refuses, as the last paragraph of this section says.

The cost of the rule grows with the history. It reads each row of the private ledger and
looks up its artifact in `blob` and `private`. It reads the rows of `plink`,
`cherrypick` and `mlink` that name a private artifact through their indexes. Up to
catalog 11 the rule read each row of `blob` and the receipts of publication. On a
file of 300,000 blobs, half of them public, that rule took about 315 ms, and a revert
took about 330 ms where `status` took 10 ms.

On such a SQLite file the rule of catalog 12 takes about 105 ms to 210 ms. That SQLite
file has a row of the private ledger for each of its 150,000 private artifacts, as
[the capacity page](capacity.md) gives.

The rule reads the T cards from the tag-check table, and a check with 1,000 tags takes
about 5 ms, as [the capacity page](capacity.md) gives. Up to slice 1 of catalog 12 the
rule parsed each control artifact, at about 17 µs each in a release build, so the same
check took about 23 ms.

When the check of a checkout registration refuses, a command runs the rule
first, a read and open included, so the message names the artifact. `fossil publish` of the private
check-in that a working copy is at leaves no fault that the check of the registration sees. A read then
goes on, and prints a note that names that check-in and `gos v verify`. `gos v verify` and each write
refuse the SQLite file by name.

### The tag-check table

The table `g_control_card`, which catalog 12 adds, holds the parse of each control
artifact. The parse is the T cards, the U card, the D card and the kind of the artifact.
The key of the table is the RID, and
each row also holds the hash of the artifact. An artifact never changes its bytes, so
a row whose hash matches the blob of its RID holds the parse of those bytes.

`control_cards` in `src/storage/repository/control_cards.rs` gives the cards to the
rule of the public artifacts and to `admit_controls`. It parses a control artifact
only when it has no valid row. A row is not valid when it is missing, when it names
another hash, as after a reuse of the RID, or when its bytes do not decode. A
write stores the new row in its own transaction, and a read stores nothing. A stock
command that adds a control artifact adds no row, so the next write parses it.

`admit_controls` builds the canonical bytes of each control artifact from its row,
and requires their hash to be the hash of the artifact, so it reads no content.

The full proof runs `prove_control_cards` before the rule. It parses each control
artifact, and refuses, by the RID and the hash:

- a row that differs from the parse of its artifact
- a row that names no control artifact, or an artifact of another hash
- a control artifact at or below the mark of `g_admitted` with no row

Each write that moves the mark first runs the rule, which stores the row of each
control artifact up to the end of the SQLite file. So a control artifact above the mark
may lack a row, because stock Fossil added it, or because Gossil wrote it after the last
check of its write. Gossil writes each row from a parse, so only an edit of the SQLite
file by hand leaves a row that differs. A stock command that removes artifacts, such as
`fossil purge`, leaves a row that names no control artifact. In both cases, restore a
backup. A stock `fossil rebuild` drops every `g_` table, and every command already
refuses the SQLite file after it.

### Admission at arrival

Stock Fossil can add artifacts to the Gossil file at any time, by a push from a
clone or by a stock command on the file. The first write of Gossil after they
arrive admits them, or refuses to run. That write runs the full proof, the one that
`gos v verify` runs, on every artifact that arrived since the mark, in its own
transaction. So a write accepts exactly what `verify` accepts of those artifacts.

A stock command that rewrites rows of the file in place, and adds no artifact and
no receive record, adds nothing past the mark. A write does not see it, and
`gos v verify` does. The proof accepts the rows of the commands that write them
again from the artifacts:

- `fossil configuration pull ticket`, `fossil configuration import` of the
  ticket settings, the ticket setup page and `fossil test-ticket-rebuild` run
  Fossil's `ticket_rebuild`. It numbers the tickets again in the order of their
  names. The proof finds the `ticket` row of an issue by its ticket ID, and
  admits any `tkt_id`, which the artifact does not hold. The one `ticketchng` row
  of the issue must name that `tkt_id`, and the counts of both tables must be the
  count of the issues.
- `ticket_rebuild` and `fossil test-crosslink` print the date of an `event` row
  into SQL with 17 digits, and SQLite keeps 16. So the stored date can differ from
  Gossil's in its last digit. The proof admits the date of the event of a ticket,
  a control or a check-in that differs from the D card by up to 1e-8 of a day,
  which is under a millisecond. The `mtime` of a check-in may also be lower, by
  the rounds of `time_fudge` that the section "Stock artifacts" describes.
  Fossil binds the dates of `tagxref` as SQL values, so those dates stay exact.

The proof accepts a rebuild with the ticket settings that Gossil wrote.
`ticket_rebuild` writes the comment of each ticket event from the settings
`ticket-title-expr` and `ticket-status-column`. After a change of either, by
`fossil configuration pull ticket` or the setup page, the comments differ.
`gos v verify` then refuses the file, and a write goes on.

`fossil test-content-erase` deletes the row of an artifact from `blob` and
`delta`. When it deletes the newest artifact, the mark lies past the end of the
file, and each command refuses the file with a message that names that command.
When it deletes an older artifact, nothing that a write reads shows the change.
`gos v verify` refuses the file, and a write goes on.

No fact that costs the same to check on any size of history shows such a change.
The file is in WAL mode, in which SQLite does not count the changes in the header
of the file. Also, stock Fossil turns off the triggers of the schema.

The measures that follow come from a release build, on a file of 4,160 check-ins and
6,340 artifacts. A count of the
rows of 12 tables finds a deleted artifact in 0.4 ms. But its cost grows with the
history, and it misses a row that changes in place. The full proof finds each
change, but took 5.2 s on that file. So a write runs neither.

Do not change the ticket settings of the Gossil file, and do not run
`fossil test-content-erase` on it. If `verify` refuses
the file, restore a backup that `verify` accepts with `gos v backup --restore`. Then
make again each `gos` change that you made after that backup.

The table `g_admitted` of catalog 9 holds the mark of what the file admitted. It
has one row, with the largest RID of `blob` and the largest ID of `rcvfrom` at the
last write. Stock Fossil writes each artifact under a receive record of its own,
which is never in `g_receive`. So an artifact of stock Fossil is new when its blob
lies above the mark under such a record, or when such a record lies above the
mark. The receive record of an unversioned file counts too, though it has no blob.

Each write runs these steps in `check_recording_state`, before it writes:

1. It checks that the mark names no RID and no receive ID past the file. Each
   command, a read too, refuses a missing mark as an edit by hand. It refuses a
   mark past the file as a loss of the newest rows, which `fossil
   test-content-erase` of the newest artifact gives, or an edit by hand.
2. It runs `refuse_exposed`, the rule of the public artifacts, in full.
3. It runs `admit_arrivals`. With nothing new, that compares the mark alone. With
   something new, it runs `full_proof`, the function that `verify` runs. On a
   pass, the mark moves to the end of the file, in the transaction of the write.

Some writes run `check_recording_state` twice in one transaction, before and after
they write. An update that moves files runs two transactions, so it runs the check
four times. Each check runs steps 2 and 3.

From 0.56.1 to slice 1 of catalog 12, a second check skipped steps 2 and 3 when the
transaction had written none of the watched tables since they passed. Temporary
triggers on each watched table counted the writes. The skip saved one or two checks of
an update, a revert, an undo or a redo. But on bulk commits the triggers cost about
50 µs for each working file, and the first check of each write took about 4.5 ms to
make them.

With the tag-check table, a check costs about 3 ms to 12 ms after a bulk commit or with
1,000 tags. In a SQLite file of 300,000 blobs it costs about 105 ms. So the triggers cost
more than the skip saved, and this build drops them. [The capacity page](capacity.md)
gives the measurements.

The test `a_second_check_runs_the_public_rule_again` in `recording.rs` checks that a
second check refuses a row that exposes a private check-in, when the same transaction
wrote that row after the first check.

A refused write leaves the mark where it was. The mark moves only after a write
finds nothing new, or after the full proof admits the file. Each artifact that
Gossil itself writes comes under a record of `g_receive`, so it never counts as
new.

The proof is the same for every write, so a refusal names the same fault that
`verify` names. When new artifacts have arrived, a refusal of the proof also names
up to three of them, with the kind, the user and the date of each.

The message then says that no gos write has run since they arrived. It says to restore a
backup that `gos v verify` accepts with `gos v backup --restore`, such as the one from
before their arrival, which loses no gos work. If `verify` refuses that backup too, a stock command such as `fossil
test-content-erase` changed the file in place before they arrived. The message
then says to take an older backup, and to make again each gos change made after
it. A refusal for an artifact that shows
private data keeps its own recovery, which starts with `Do not push this file`.

The mark is checked only for its place, not for what lies under it. So an edit of
the file by hand under the mark is found by `gos v verify`, and by a write only
when stock artifacts next arrive and the write runs the full proof.

A read does not move the mark, and does not run the proof. When stock artifacts
lie above the mark, each read that names a checkout, such as `gos v status` or
`gos i task list`, prints a note on standard error, and goes on. `admit` in
`src/vcs_open.rs` prints it. `gos v verify` prints no note, because it runs the
proof. The lenient walk of a read takes a private check-in under a stock receive
record as one of stock Fossil, so that a read goes on beside it.

The cost was measured on 2026-12-07 on Linux, with release builds, on a file with
200 shared check-ins of `gos`. A private commit with nothing new took 0.030 s, and
0.031 s with Gossil 0.45.0. A stock clone then pushed 1,000 check-ins.
The first private commit after that took 0.639 s, and 0.037 s with 0.45.0.
`gos v verify` on the same file took 0.61 s, so the first write after an arrival
costs about one `verify`. The next commit took 0.037 s again.

## Schema and remaining work

Each catalog installs six SQL inputs under `src/storage/schema/`. Catalog 25
substitutes `adapter-catalog25.sql` for the catalog1 adapter. That file adds the
local audit tables `transactions`, `transaction_events` and `g_command_audit`,
which stay empty in this build.

Catalog 25 also substitutes `checkout-catalog16.sql`, the checkout tables of catalog 16, for
`checkout.sql`. That file adds the columns `inode` and `ctime` to `g_vfile` and `g_undo_vfile`, as catalog 12 did. They hold the inode
of each working file and its change time in nanoseconds, as the status of the working
file gives them, and a row holds both or neither. A repository at catalog 6 has neither
column, and each command refuses it with exit 78. It also adds the column `compartment` to both
tables, as the end of this section says.

From 0.43.0 to 0.56.3 the SQLite file also held the column `scope` of `g_undo_vfile`, added in
place with no new catalog number. A catalog 7 repository of 0.42.0 or earlier lacks
it, so its schema has another fingerprint, and each command refuses it with exit 78
too.

Catalog 8, of 0.45.0, was catalog 7 with several checkouts. `g_storage` gained
`closed_generation`, the sum of the generations of the closed checkouts, so the
walk of the history keeps a bound when a checkout is closed. The bound of a
walk is the sum of the generations of all checkouts and `closed_generation`.
The `g_journal` check lets the first update of a checkout lift its pending
version, as the section [update journal](#update-journal) says.

Catalog 9, of 0.46.0, was catalog 8 with the tables `g_receive` and `g_admitted`.
Its files were `adapter-catalog9.sql` and `checkout-catalog9.sql`, which catalog 10 replaced. `g_receive`
holds the ID and the time of each receive record that Gossil wrote, in the
transaction that writes the `rcvfrom` row. `g_admitted` holds the mark of what the
SQLite file admitted. The sections [stock artifacts](#stock-artifacts) and
[admission at arrival](#admission-at-arrival) give their use.

Catalog 10, of 0.56.0 to 0.56.3, was catalog 9 with the tables of the compartment
addressing amendment of the specification, for all five of its slices. It added the
local tables `g_source_location`, `g_current_change`, `g_checkout_compartment` and
`g_purged`, and the derived tables `g_compartment`, `g_change`, `g_change_record` and
the other `g_change_` tables. It also added the column `compartment` to
`g_path_scope`, and the ticket column `gossil_declaration`.

Catalog 11, the catalog of 0.57.0, is catalog 10 with one head for each working copy. It drops the tables
`g_path_scope`, `g_checkin_scope` and `g_pending_path`, which held a scope for a path,
and the selector tables `g_selector`, `g_selector_revision` and `g_selector_member`.
It drops the column `combined_head` of `g_checkout` and renames `shared_head` to
`head`. `g_journal` keeps one old and one new head, `old_head` and `new_head`, in place
of the four columns `old_shared`, `old_combined`, `new_shared` and `new_combined`. It drops the column `scope` of `g_undo_vfile` and
the column `undo_head` of `g_checkout_compartment`. It keeps every other table of
catalog 10.

Catalog 12, the catalog of 0.58.0, is catalog 11 with the private ledger and the
tag-check table. It drops the table `g_public_receipt`, the receipts of publication. It adds
`g_private_ledger(rid INTEGER PRIMARY KEY)`, as the section
[the private ledger](#the-private-ledger) says, and
`g_control_card(rid INTEGER PRIMARY KEY, uuid TEXT, cards BLOB)`, as the section
[the tag-check table](#the-tag-check-table) says. It keeps every other table of
catalog 11.

Catalog 13, the catalog of 0.59.0 to 0.61.1, is catalog 12 with a new definition of `g_purged`, the table of the
artifacts that `gos v purge` removed. A `CHECK` on `g_purged.artifact_hash` requires the
full SHA1 or SHA3-256 hash of an artifact in lowercase hex. Catalog 12 keyed the table by
the hash alone. Catalog 13 keys it by the hash and the path, so a purge of several paths
that share bytes writes a row for each path. Catalog 13 keeps every other table of
catalog 12.

Catalog 14, the catalog of 0.62.0, is catalog 13 with the ticket column `gossil_paths` in
`ticket` and `ticketchng`, and in the config row `ticket-table`. When `gos v compartment new`
makes a compartment, its ticket holds the path patterns of the compartment in that column, as a
JSON array.

Catalog 15, the catalog of 0.63.0, differs from catalog 14 only in the check of the marker of
`g_storage`, which names catalog 15. Gossil 0.62.0 took the agentic paths from the config row
`gossil-agentic-glob`, and 0.63.0 takes them from the compartments. So each version refuses the
SQLite file of the other. Gossil 0.62.0 refuses marker 15, and each command of 0.63.0 refuses a
SQLite file at catalog 14 with exit 78. Each command also refuses the config row
`gossil-agentic-glob`, which now only a stock command can write.

Catalog 16, the catalog of 0.64.0, adds the column `compartment` to `g_vfile` and `g_undo_vfile`.
It holds the registry ID of the private compartment of a tracked row, or NULL for a working file of the
code. A row of `g_checkout_compartment` names the private check-in C of a compartment that a working
copy shows, with `line_id` NULL and `agentic` 0. Gossil 0.63.0 refuses marker 16, so it never records a
working file of a compartment on the code branch. Each command of 0.64.0 refuses a SQLite file at
catalog 15 with exit 78.

Catalog 17, the catalog of 0.68.0, differs from catalog 16 only in the check of the marker of
`g_storage`, which names catalog 17. Gossil 0.68.0 writes private ticket changes of the path patterns
of a compartment, and 0.67.0 does not read them. Gossil 0.67.0 would claim a path by the old patterns, and could
add the path as code and make its bytes public. So 0.67.0 refuses marker 17, and each command of
0.68.0 refuses a SQLite file at catalog 16 with exit 78.

Catalog 18, the catalog of 0.72.0, differs from catalog 17 only in the check of the marker of
`g_storage`, which names catalog 18. Gossil 0.72.0 writes a change, its link to a task and the current
change of a location, in the tables `g_change`, `g_change_issue` and `g_current_change`. Gossil 0.71.0
holds those tables empty. But its `open`, `close` and `user default` would still write such a SQLite
file, and its `close` would leave the current change of the working copy that it closes. So 0.71.0 refuses marker
18, and each command of 0.72.0 refuses a SQLite file at catalog 17 with exit 78.

Catalog 19, the catalog of 0.73.0, differs from catalog 18 only in the check of the marker of
`g_storage`, which names catalog 19. Gossil 0.73.0 writes the versions and the points of a change, in
the tables `g_change_commit` and `g_change_point`. Gossil 0.72.1 holds those tables empty, and its
`change show` would print `points: none yet` for a change with points. So 0.72.1 refuses marker 19,
and each command of 0.73.0 refuses a SQLite file at catalog 18 with exit 78.

Catalog 20, the catalog of 0.76.0, differs from catalog 19 only in the check of the marker of
`g_storage`, which names catalog 20. Gossil 0.76.0 writes the description of a change as a private
ticket change. It writes the done mark of a change in the table `g_change_done`, with an `implements`
row of `g_change_issue` for each task. Gossil 0.75.0 holds `g_change_done` empty, and refuses an
`implements` row only as a row of a table that must stay empty. Its proof refuses the ticket change
of a description, and its `change show` prints neither the description nor the done mark. So 0.75.0
refuses marker 20, and each command of 0.76.0 refuses a SQLite file at catalog 19 with exit 78.

Catalog 21, the catalog of 0.77.0, differs from catalog 20 in the check of the marker of `g_storage`,
which names catalog 21, and in one index, `g_change_done_change` on `g_change_done(scope_key,
change_key)`. Gossil 0.77.0 writes points by hand, and withdraws a point with a row of
`g_change_supersedes`. Gossil 0.76.0 holds `g_change_supersedes` empty, and its proof refuses a point by
hand. Because its reads check neither a row of `g_change_supersedes` nor a point by hand, its `change show`
and `show --at` would show a withdrawn point as live.
So 0.76.0 refuses marker 21, and each command of 0.77.0 refuses a SQLite file at catalog 20 with exit 78.

Catalog 22, the catalog of 0.78.0, differs from catalog 21 only in the check of the marker of
`g_storage`, which names catalog 22. Gossil 0.78.0 writes the restore guard, the config row
`gossil-restore-guard`, at each restore, and refuses each public artifact while it stands. Gossil
0.77.0 does not read the row, and after a restore to an older list of path patterns it would commit a
private working file in public. So 0.77.0 refuses marker 22, and each command of 0.78.0 refuses a
SQLite file at catalog 21 with exit 78. The section
[the restore guard](cli.md#the-restore-guard) gives the guard.

Catalog 23, the catalog of 0.79.0, differs from catalog 22 in two ways. The check of the marker of
`g_storage` names catalog 23, and the catalog adds two indexes, `g_change_point_relation` on
`g_change_point(scope_key, relation_id)` and `g_change_point_change` on
`g_change_point(scope_key, change_key)`. At a commit with a change, Gossil 0.79.0 writes a version of
the native history, as a row of `g_change_commit` with the backend `native`. Gossil 0.78.0 reads each
version as a Git commit. Its `change show` would print such a version as a Git commit, and its
`show --at git:PREFIX` would find it. So 0.78.0 refuses marker 23, and each command of 0.79.0 refuses a
SQLite file at catalog 22 with exit 78.

Catalog 24, the catalog of 0.81.0, differs from catalog 23 only in the check of the marker of
`g_storage`, which names catalog 24. Gossil 0.81.0 makes the entry of a Git repository public with
`gos v source publish`. Gossil 0.80.0 reads the public carrier of that entry as a public attachment on
a private task, and its refusal tells the user to restore a backup, which would lose the work since
then. So 0.80.0 refuses marker 24, and each command of 0.81.0 refuses a SQLite file at catalog 23 with
exit 78. The section [publish an entry](cli.md#publish-an-entry) gives the publish.

Catalog 25, the catalog of 0.82.0, differs from catalog 24 in two ways. The check of the marker of
`g_storage` names catalog 25, and the catalog adds the table `g_code_card(rid, compartment_id, kind,
code)` and its index `g_code_card_code`. Each row holds the card of one check-in C of a compartment.
The kind `code` holds the hash of the check-in of the code that `T +gossil-code` names, and the kind
`git` holds the Git commit that `T +gossil-git` names.

Gossil 0.82.0 puts each C of a
working copy with no Git on the branch `gossil-compartment/ID/BRANCH`, beside the branch of the code.
Gossil 0.81.0 would read such a C as no check-in of a compartment, and would write its working files
into the wrong working copy. So 0.81.0 refuses marker 25, and each command of 0.82.0 refuses a SQLite
file at catalog 24 with exit 78. The section
[commit the working files of a compartment](cli.md#commit-the-working-files-of-a-compartment) gives
the rules.

`gos v purge files` writes one row of `g_purged` for each version and path that it
removes, with the hash, the path and the time, and one row of Fossil's table `shun` for
each hash. See
[remove a path from the private commits](cli.md#remove-a-path-from-the-private-commits).

Initialization writes the `g_compartment` row `main`, and `issue init` the row `issues`.
`gos v compartment new` writes the `g_compartment` row of each compartment that it makes.
`gos v source add` writes the rows of a Git entry, and `gos v purge files` the rows of
`g_purged`. `gos v change start` writes the rows of `g_change`, `g_change_issue` and
`g_current_change`, and `gos v change bind` and `gos v commit` with a change the rows of
`g_change_commit` and `g_change_point`.
`gos v change new` writes the rows of `g_change` and `g_current_change`, and `gos v change done` the
row of `g_change_done` and the `implements` rows of `g_change_issue`. `gos v change link` writes the
rows of `g_change_point`, and `gos v change unlink` the rows of `g_change_point` and `g_change_supersedes`.

Each write of a C writes its row of `g_code_card`, and `gos v verify` derives each row again from the
card of its C.

Each other new table stays empty in
this build, and each write and `verify` refuse a row there. Each command refuses a
repository at catalog 7, 8, 9, 10, 11, 12 or 13 with exit 78, by its marker or by the fingerprint
of its schema, and there is no migration. A later change can add another catalog.

`gos v source list` proves the ticket of each entry as `gos v verify --issue` does. It then
compares the `g_compartment` row of the entry with the row that the declaration and the title
of the ticket give. Before it prints a line, it also checks the rows of `g_source_location` and
`g_git_checkout` as `verify` does.

Initialization also stores the SQL of the installed ticket tables in the native `ticket-table` setting. A stock
`fossil rebuild` recreates the ticket tables from that setting, so they keep
their Gest columns.

`just catalog-interop` checks a new repository with the pinned Fossil reference.
It runs `fossil test-integrity`, then `fossil rebuild` on a copy, and compares the
ticket columns. It then checks a repository with private check-ins and an issue
between them, with `fossil test-integrity`, `fossil timeline` and `fossil ticket show`.
Last, it makes a stock Fossil repository and checks that `verify` and `open` refuse
it with exit 78 and change no byte of it.
When the reference is absent, it exits 5, the status for not-run.

The [issue ticket writer](issue-ticket.md) stores one private task or project
ticket in a catalog 25 repository. `open` admits a repository that holds such
tickets beside private check-ins, and the project binding that `issue init` writes.

`LocalOwnerRepository::verify` runs the full proof on demand, and
`verify_issue` proves one issue from its own rows. Both read in a transaction that
they roll back, so they change nothing. Each proof bounds each artifact and each row.
No proof sets a bound on the whole repository. The command
[`gos v verify`](cli.md#verify-a-repository) runs both proofs.

The timeline sets no parser or content bound on the whole chain, and no bound on
the memory of a page. The walk of a page, of a commit or of the full proof holds
the facts of each check-in that it keeps, and not its manifest. The full proof
checks each check-in against its parent as soon as the walk reads the parent. A
commit checks only the selected check-in against its parent.

The walk holds one manifest at a time, as
[the memory of the proof](#the-memory-of-the-proof) says.
The full proof also compares the rows of each check-in as it reads it, and then
keeps only the newest check-in. The same section gives what else the proof keeps.

The required object
inventory and complete stored definitions are
checked before mutation. Known optional schema families return an unsupported
configuration error. Unregistered persistent triggers receive a separate error.
The one trigger that the check admits is the lock against stock Fossil, which
`gos v lock` adds and `gos v unlock` drops. The catalog has one fingerprint
with it and one without it, so a trigger with another name, table or body
is refused.

The inventory leaves out only the objects of SQLite itself. They are the tables
`sqlite_sequence` and `sqlite_stat1` to `sqlite_stat4`, and the indexes of
`UNIQUE` and `PRIMARY KEY` constraints, which have no SQL. Each other object
counts, also one whose name starts with `sqlite_`.

Dynamic ticket templates, extension schemas and their registry transitions
remain unimplemented. A publication outside a shared commit, native and typed rebuild and retained-dependency administration remain
unimplemented. The
public APIs do not offer those operations.
The internal modules for [strict local records](local-records.md) are the base
for the record readers of catalog 25. The reader of [the source registry](cli.md#register-a-git-repository) is the first of them.

## Recommendations

Prefer `initialize`, then `register_checkout` when one native empty-root
registration is needed. Use `create` for catalog1 private content operations. For recording,
pass the latest complete view and every tracked path to the library recorder, and
start a private branch with `CommitOptions::branch` before a private check-in. Set finite admission limits, then consult the
[generated API](api/index.qmd) for repository creation, admission and content methods.
