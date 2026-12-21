# Use Gossil with stock Fossil

On a server, or on an agent host where agents work, lock the Gossil file with `gos v lock`, so that
stock Fossil refuses it. For your own use, leave the file unlocked, and run stock Fossil on a stock
clone, not on the Gossil file.

This page lists the exact command lines that were tested on the Gossil file itself and found safe or
tolerated. Treat each other command, option or argument as unsafe, because no one has tested it.

A Gossil repository is a Fossil repository file with a private scope added. So stock Fossil can read
it, clone it and write to it. Some stock commands show your private files to whoever runs them or reads
their output. Some make each `gos` command refuse the file, and a few destroy the tables of Gossil. This
page gives the tested command lines of each stock Fossil command, and says what a stock clone sees of
each Gossil action.

The test `tests/fossil_guide.rs` runs each command of this page on the real binaries and on the pinned
Fossil, and works out each verdict. `just tutorial-fossil` runs it. The test fails when a verdict on
this page differs from what the programs do.

## Words on this page

- **The Gossil file** is the repository file that `gos v init` makes, such as `~/demo/demo.gossil`.
- **Stock Fossil** is the `fossil` program of the Fossil project. The test uses version 2.29 at
  `7e8ecf0ce4`.
- **A stock clone** is a copy of the Gossil file that `fossil clone` makes. It holds only the public
  artifacts.
- **An artifact** is one record of the history, such as a file version, a check-in or a tag. Fossil
  names each artifact by its hash.
- **Private data** is a working file of a private branch, the comment or the hash of a private
  check-in, the name of a private branch or tag, or a task.
- **A Gossil table** is a table of the file whose name starts with `g_`. Gossil keeps the state of each
  working copy and the private ledger there, a list of the private artifacts that Gossil wrote. It also keeps
  the tag-check table there, the parse of each control artifact. Stock Fossil does not read these tables.

## Lock the Gossil file on a server or an agent host

`gos v lock` makes every stock Fossil command that opens the Gossil file as a repository exit with
`not a valid repository`, or `not a fossil repository` for a sync, and change nothing. `gos v unlock`
lets stock Fossil open the file again. Both take only the repository, so they work on a server that has
no checkout:

```console
$ gos v lock --repository ~/demo/demo.gossil
$ gos v unlock --repository ~/demo/demo.gossil
```

A new Gossil file is unlocked. Choose the state by where the file lives:

- **On a server or an agent host, lock the file.** Other people and agents work there. A stock
  command such as `fossil ui`, `fossil server` or `fossil rebuild` would show your private data or
  destroy the Gossil tables. The lock stops each of these commands on the file before it reads a row.
- **In your own user account, leave the file unlocked.** Then you can use stock Fossil as the rest of
  this page says, with its rules.

While the file is locked, these stop working on it:

- Each stock command that opens the file, such as `fossil timeline`, `fossil ui`, `fossil server`,
  `fossil sql`, `fossil rebuild` and `fossil export --git`. `fossil all rebuild` names the file and
  goes on with the other files of its list.
- `fossil clone`, `fossil pull`, `fossil push` and `fossil sync` with the file. A teammate cannot clone
  the file or sync a clone with it, but each clone keeps its own copy and its own history.
- A stock checkout of the file. Its files stay, but `fossil status`, `fossil commit` and `fossil update`
  print `not a valid repository`.

The lock does not stop these:

- `sqlite3`, or any other program that reads SQLite, reads every row of the file.
- A copy of the file holds every row, also the raw copy that a refused `fossil clone` leaves. The copy
  stays locked.
- A stock command that takes the file as a plain path reads its bytes. For example,
  `fossil uv add FILE` stores the whole file in another repository, and the next sync of that
  repository sends it. `fossil test-without-rowid FILE` rewrites three tables of the file, and Gossil
  then refuses the file until you restore a backup. In another repository,
  `fossil login-group join FILE` writes rows of the login group into the table `config` of the file.
  That repository then writes the changes of its users into the table `user` of the file. The setting `email-send-db`
  of another repository, set to the path of the file, adds a table to it.
- `fossil server` or `fossil http` on a folder that holds the file lists the file by name. The list
  shows the project name and the age of the newest check-in, also when that check-in is private. Keep
  a locked file out of a folder that a stock server lists.

Gossil reads and writes a locked file as it does an unlocked one. `gos v info` prints
`fossil-lock: locked`, and so does `gos v lock --status --repository FILE`, which needs no checkout.
A copy of a locked file is locked too, and so is a backup of `gos v backup`.

A restore with `gos v backup --restore` keeps the lock state of the file, so a locked server stays
locked after a restore of an unlocked backup. The restore prints the lock state when it differs from
the backup. A restore to a missing file takes the lock state of the backup, and prints it. Stock
Fossil refuses a backup of a locked file, as it refuses the file.

The lock is a trigger named `user` in the file. Stock Fossil counts its name beside the name of the
table `user`, so the file has one name too many for a repository. Gossil refuses a file with any other trigger, also one that a person adds by hand.

The test `stock_fossil_refuses_a_locked_file` of `tests/fossil_lock.rs` locks a file with private data
and runs 42 stock command lines and `fossil all rebuild` on it. Each one is refused, prints no private
data and leaves each byte of the file as it was. The test also checks three cases that the lock does
not stop. They are `fossil test-without-rowid`, `fossil login-group join` and the list of a folder. After
`gos v unlock`, the stock commands work again. `just tutorial-fossil` runs the test.

## The restore guard

A restore with `gos v backup --restore` writes a restore guard into the SQLite file, and each backup of
`gos v backup` holds one, as the [command reference](cli.md#the-restore-guard) says. While the guard
stands, `gos` writes no public artifact. The guard is the config row `gossil-restore-guard`. Stock
Fossil does not read it, so these stock actions are outside it:

- `fossil commit` in a stock checkout of the SQLite file still writes a public check-in. A stock
  checkout holds only what you put in its folder, and not the working files of a Gossil working copy.
- `fossil sql` can delete the row, and then `gos` writes public artifacts again with no check.
- `fossil rebuild` keeps the row. Each `gos` command then refuses the SQLite file for its lost Gossil
  tables.
- A stock clone of the SQLite file keeps the row, because it keeps each config row. The row holds no
  private data.
- A `fossil backup` of the SQLite file holds the row only when the SQLite file holds it. A
  `fossil backup` that you put back in place of the SQLite file by hand gives `gos` no guard. So make
  backups with `gos v backup`, whose copy always holds the row.

[Lock the SQLite file](#lock-the-gossil-file-on-a-server-or-an-agent-host) to keep stock Fossil out of
it.

## The safe pattern

Keep the Gossil file to yourself, and give your team a stock clone:

1. Before each pull, each push back and each other stock command that writes to the Gossil file, make
   a backup with `gos v backup --repository FILE BACKUP`. Gossil has no command that removes a stock
   artifact, so the backup is the way back from each refusal on this page. A restore loses the work that
   you recorded after the backup, so keep the backup recent. A backup with `--overwrite` first runs
   the proof of `gos v verify`, and refuses the file when the proof refuses it. So it never replaces
   your last good backup with a file that `gos v verify` refuses.
2. Make a stock clone with `fossil clone`, and run `fossil remote off` on it. The section
   [share files with a team](vcs.md#share-files-with-a-team) gives the commands.
3. Serve the clone, or push it to the server of your team. Teammates clone, pull and push there.
4. After each commit on `trunk` or on a shared branch, run `fossil push CLONE -R FILE --once` to send the new public check-ins
   to the clone.
5. Bring the work of your team back with `fossil pull CLONE -R FILE --once`. The table below lists
   the kinds of history that were tested and that Gossil reads after a pull. They are commits, a new
   branch, a plain tag and a merge with no rename. A pull brings every artifact of the clone, and some
   of them make Gossil refuse the file, as the refused rows of the table show. So keep each other kind of artifact out of the clone, and keep
   a backup.

Do not serve the Gossil file, and do not let others push to it. A stock server sends each private file
to any reader who asks for its hash. A teammate who can push, and who knows the hash of a private file,
can push a check-in that names it. Stock Fossil then marks that private file public. Gossil refuses the
file after such a push, and its message says `Do not push this file`.

Do not run `fossil open FILE` or `fossil info FILE` on the Gossil file. Each puts the file in the list of
`fossil all list`, and a later `fossil all rebuild` destroys the Gossil tables.

## Why a clone or a push carries no private data

Fossil keeps a list of private artifacts in its table `private`. A clone, a push, a pull and a sync send
no artifact of that list, unless the command has the option `--private`. Gossil writes each private
check-in, private file version, private tag, private close of a branch and task as a private artifact.
Gossil also writes no public artifact that names a private one.

So `fossil clone`, `fossil push`, `fossil pull` and `fossil sync` without `--private` carry only the
public part of the file. The test checks this after each Gossil action, and the second table below
gives the results. The state of each checkout is in the Gossil tables, and no stock command sends a
Gossil table.

`gos v purge` is the one exception. It writes one row of Fossil's table `shun` for each version that it
removes, with the hash of the version and the fixed comment `gossil purge`. `fossil clone`, `fossil
configuration push all` and `fossil configuration pull shun` copy these rows. So a public clone gets
each purged hash, but no path. The path stays only in the Gossil table `g_purged`.

## What is the same in both programs

A commit on `trunk` or on a shared branch writes the same bytes as `fossil commit` writes for the same
files, comment, user and date. So the check-in has the same hash in both programs. The same holds for a shared branch from
`gos v branch new --scope shared` and a shared tag from `gos v tag add --scope shared`. Gossil also
stores the old version of each changed file as a delta, as Fossil does.

Recipes of the source tree compare each of these with the pinned Fossil:

- `just shared-oracle` compares commits on `trunk`, a rebuild, an open, both forms of clone and a push.
- `just branch-oracle` compares private and shared branches, and tags.
- `just delta-oracle` compares the deltas of one history.

`just oracles` runs these recipes and each other recipe that checks Gossil with the pinned Fossil, except
`just tutorial-fossil`. It prints the status of each recipe and the seconds that it took.

## Every stock Fossil command

The test builds a fresh Gossil SQLite file for each case. The SQLite file has a check-in on `trunk`, a private branch
of two check-ins that adds a working file of its own, and a shared branch. It also has a private and a
shared tag, and a task. Its working copy is at the tip of the private branch.

The test runs the stock command
on the file with `-R FILE`, in a stock checkout that `fossil open FILE trunk` made, or in a checkout of a
stock clone, as the row says. Then it runs `gos v verify`, the reads of Gossil, a commit on the private
branch and `gos i task create`. The verdict is the first of these that holds:

- **destroys Gossil tables.** `gos v verify` exits with status 78 and says that the file lost its Gossil
  tables. Each `gos` command then refuses the file, and the backup is the only way back. Stock Fossil can
  still use the file.
- **refused.** Each `gos` command that writes refuses the file. Most messages name the stock artifact and
  give the recovery. Restore the backup with `gos v backup --restore`, as the section
  [recover after a refusal](#recover-after-a-refusal) says.
- **seen only by verify.** `gos v verify` refuses the file, but a `gos` command that writes still runs.
  Restore the backup with `gos v backup --restore`.
- **shows private data.** The output of the command, a file that it writes, or a page that it serves
  holds private data. A private name that you typed in the command does not count.
- **tolerated.** Gossil keeps working, and nothing private shows. Stock Fossil wrote rows that no read of
  Gossil shows, such as a setting or a wiki page.
- **safe.** Gossil keeps working, and nothing private shows. Stock Fossil wrote nothing, or wrote history
  that Gossil reads and shows, such as a stock check-in.

A row covers the forms of a command that it names, as tested with Fossil 2.29. A safe or tolerated row
names exact command lines. In them, `FILE` is the Gossil file, `CLONE` is a stock clone, `PUBLIC` is a
public check-in and `PRIVATE` is a private check-in. Another form, such as one with an option or an
argument that the row does not name, is untested. Treat it as unsafe. Try it first on a copy that
`gos v backup` makes, and not on the Gossil file.

The other four verdicts are refused, seen only by verify, shows private data and destroys Gossil
tables. Their rows give known examples, and are not complete.

| Commands | Verdict | What happens |
| --- | --- | --- |
| `fossil 3-way-merge B X Y OUT`, `fossil fdiff X Y`, `fossil xdiff X Y`, `fossil md5sum X`, `fossil sha1sum X`, `fossil sha3sum X`, `fossil pikchr - OUT`, `fossil system ls`, `fossil version`, `fossil help timeline`, `fossil fusefs DIR`, `fossil init NEW`, `fossil init FILE` and `fossil reconstruct NEW DIR`, where only `fossil init FILE` names the Gossil file | safe | They do not open the Gossil file. `fossil init FILE` refuses the Gossil file, because it exists. This build of Fossil has no FUSE. |
| `fossil timeline`, `fossil leaves`, `fossil descendants`, `fossil branch list`, `fossil branch info`, `fossil branch lsh`, `fossil tag list`, `fossil tag find`, `fossil unpublished`, `fossil rss`, `fossil ticket show`, `fossil ticket history`, and `fossil info` and `fossil finfo` of any check-in or file | shows private data | They print each private check-in, comment, branch, tag and task, to you on this computer. They change nothing. `fossil info` of a public check-in prints the hash of each private check-in that merges it. `fossil finfo` of a public file lists its private versions too. |
| `fossil artifact`, `fossil cat`, `fossil whatis`, `fossil ls`, `fossil tree`, `fossil diff`, `fossil gdiff`, `fossil grep`, `fossil annotate`, `fossil blame`, `fossil praise`, `fossil sql` and `fossil sqlite3` of a private check-in or file | shows private data | They print private files, paths, comments and hashes. They change nothing. |
| In a stock checkout of the Gossil file: `fossil open FILE trunk`, then `fossil status`, `fossil info`, `fossil describe`, `fossil update trunk`, `fossil update docs`, `fossil checkout trunk`, `fossil changes`, `fossil extras`, `fossil merge-info hello.py`, `fossil merge-base PRIVATE trunk`, `fossil add NEW`, `fossil addremove`, `fossil rm README.md`, `fossil delete hello.py`, `fossil forget NEW`, `fossil mv README.md READ.md`, `fossil rename hello.py hi.py`, `fossil revert`, `fossil undo`, `fossil redo`, `fossil stash save -m wip`, `fossil stash pop`, `fossil clean --force`, `fossil touch`, `fossil bisect bad`, `fossil bisect good ROOT`, `fossil patch create OUT`, `fossil commit -m TEXT`, `fossil commit -m TEXT --branch feature`, `fossil close`, `fossil test-var-set name value`, `fossil test-move-repository FILE` and `fossil test-content-deltify PUBLICVERSION PRIVATEVERSION --force` | shows private data | A command here shows private data when a private tag, branch or check-in is reachable from a check-in that the checkout opens or prints. Each command that opens, moves to or prints a check-in can print the private tags of that check-in, such as `tags: privtag, trunk`. `fossil info` also prints the hash of each private check-in that merges the check-in. These lines are tested examples. The commands that print no check-in change only the stock checkout and its file `.fslckout`, or the list of stock checkouts, and Gossil keeps working. The open also puts the file in the list of `fossil all list`. Use a checkout of a stock clone instead. |
| `fossil search -a WORD`, `fossil dbstat`, `fossil test-integrity`, `fossil remote`, `fossil remote-url`, `fossil settings`, `fossil user list`, `fossil hash-policy`, `fossil login-group`, `fossil fts-config`, `fossil hook list`, `fossil cache init`, `fossil cache status`, `fossil interwiki list`, `fossil wiki list`, `fossil uv list` and `fossil purge list`, each with `-R FILE` and no other argument, `fossil tls-config show`, `fossil ssl-config show`, and `version` typed into `fossil shell` | safe | They print nothing private and change no row. Search is off in a new Gossil file, so `fossil search` prints that it is disabled. `fossil cache init` writes a separate file next to the Gossil file. Known unsafe variants: `fossil fts-config enable` and `fossil fts-config index on`, in the rows below. |
| `fossil chat send -m hello -R FILE` and `fossil purge checkins PRIVATE -R FILE` | safe | Stock Fossil 2.29 fails and writes nothing. `fossil chat` needs a remote. `fossil purge checkins -R` stops at `no such table: vvar`. |
| `fossil ticket add title x -R FILE` and `fossil ticket change TICKET title x -R FILE` | refused | When it runs, each one writes a public ticket artifact, which Gossil refuses: a new ticket is not a task that Gossil wrote, and a change of a task or a compartment names its private ticket ID. Change tasks only with `gos i`, and compartments with `gos v compartment`. In Fossil 2.29 the command often stops with a segmentation fault, exit status 139, before it writes anything. The fault is in Fossil, and a stock Fossil file gives it too: `ticket_cmd` in `tkt.c` reads the name of field `i` where it means field `iF`, past the end of the list. So whether the command stops or writes depends on the bytes after that list. |
| `fossil settings autosync off`, `fossil settings binary-glob '*.bin'`, `fossil settings ignore-glob '*.log'`, `fossil unset autosync`, `fossil user new ann EMAIL PASSWORD`, `fossil user capabilities nobody v`, `fossil user password me PASSWORD`, `fossil user default ann`, `fossil remote add team URL`, `fossil hook add --command true --type after-receive`, `fossil interwiki edit wp --base URL`, `fossil login-group join CLONE`, `fossil hash-policy sha1` and `fossil scrub --force`, each with `-R FILE`, and `fossil backoffice FILE` | tolerated | They write settings or users. Gossil reads only the settings `ignore-glob`, `clean-glob` and `dotfiles`, and `gos v add` of a folder obeys them, as `fossil add` does. `fossil user capabilities nobody v` changes what a stock server shows to a reader who has not logged in. `fossil scrub --force` removes the passwords. Known unsafe variant: `fossil settings manifest t` makes each archive name the private tags, in the rows below. |
| `fossil wiki create Page TEXT`, `fossil wiki commit Page TEXT`, `fossil wiki export Page`, `fossil test-relink-wiki Page`, `fossil unversioned add NAME`, `fossil unversioned cat NAME`, `fossil unversioned export NAME OUT` and `fossil unversioned rm NAME`, each with `-R FILE` | tolerated | Gossil accepts the wiki pages and the unversioned files, and does not show them. A stock clone gets them. Known unsafe variants: `fossil wiki create --technote` and `fossil attachment add`, in the refused rows. |
| `fossil amend PUBLIC --comment TEXT -R FILE` and `fossil amend PUBLIC --author ann -R FILE`, where `PUBLIC` is the tip of the shared branch `docs` | tolerated | Gossil accepts the change, and keeps showing the first comment and user. Stock Fossil shows the new ones. Known unsafe variants: the other options of `fossil amend`, in the refused rows. |
| `fossil repack FILE` | tolerated | It stores the file versions as other deltas. `gos v verify` proves every version again, and passes. |
| `fossil status`, `fossil changes`, `fossil add hello.py`, `fossil commit -m x`, `fossil revert`, `fossil update`, `fossil stash`, `fossil clean --force`, `fossil undo`, `fossil close` and `fossil open FILE trunk`, run in a Gossil checkout folder that holds tracked files | safe | Stock Fossil finds no stock checkout there, and refuses. `fossil open` refuses a folder that holds a file whose name does not start with a dot. Known unsafe variants: `fossil open --force`, and an open in a folder that holds only dotfiles, in the row below. |
| `fossil open --force FILE` in a Gossil checkout folder, and `fossil open FILE` in one that holds only dotfiles, such as `.gossil` | shows private data | Stock Fossil does not count dotfiles when it checks that the folder is empty. The open prints the private tags and the private children of the check-in, and makes the folder a stock checkout too. Gossil keeps working. Do not do it, because each stock command in the folder then acts on the Gossil file. |
| `fossil open FILE` at a private check-in, and `fossil checkout`, `fossil co`, `fossil update`, `fossil merge` or `fossil cherrypick` of a private check-in in a stock checkout | shows private data | They write the private files into the stock checkout. A later `fossil commit` of those bytes is refused, as the row on private bytes says. |
| `fossil branch new feature docs`, `fossil branch close docs`, `fossil branch reopen docs`, `fossil tag add release PUBLIC`, `fossil tag cancel v0.1 PUBLIC` and `fossil tag add stocktag PRIVATE`, each with `-R FILE`, where `feature`, `release` and `stocktag` are new names of letters only, `docs` is a shared branch and `v0.1` is a shared tag | safe | Gossil reads each of them as public history. Stock Fossil keeps a tag of a private check-in private, and Gossil shows it. Known unsafe variants: a tag with the name of a branch, a name that starts with `gossil-private/`, a close of `trunk`, a cancel of a private tag, and a `fossil branch new` from a check-in with a private tag, in the rows below. |
| `fossil tag cancel` of a private tag, and `fossil branch new NAME PUBLIC -R FILE` where `PUBLIC` has a private tag | refused | The cancel, or the new check-in that cancels each tag of its basis, is a public artifact that names the private tag, so a push would send the name to a clone. Each `gos` command that writes refuses the file, and the message says `Do not push this file`. Cancel a private tag with `gos v tag cancel`, and start a branch from such a check-in with `gos v branch new`. |
| `fossil commit --private`, `fossil branch new --private`, `fossil commit --branch gossil-private/NAME`, and `fossil amend`, `fossil branch new`, `fossil branch close`, `fossil branch reopen` or `fossil publish` of a private check-in or branch | refused | A public artifact that names a private check-in would send its hash to a clone. Gossil also refuses a private check-in that stock Fossil wrote, and a private artifact that `fossil publish` made public. Use `gos v branch close` and `gos v branch reopen` for a private branch. |
| `fossil tag add --propagate`, `fossil branch hide`, `fossil branch unhide`, `fossil amend --date`, `fossil amend --branch`, `fossil amend --bgcolor`, `fossil amend --branchcolor`, `fossil amend --hide`, `fossil reparent`, and a close of `trunk` by `fossil amend --close`, `fossil branch close` or `fossil commit --close`, `fossil tag add` or `fossil tag cancel` of a branch name such as `trunk`, and `fossil tag add` or `fossil branch new` of a name that starts with `gossil-private/` | refused | They write tags that this build of Gossil does not read, such as `hidden`, `date`, `branch`, `parent`, `bgcolor` and `closed` on `trunk`, or a propagating tag. A tag with the name of a branch moves that branch. Gossil keeps each name that starts with `gossil-private/` to itself. |
| `fossil wiki create --technote`, `fossil attachment add`, `fossil forum new`, `fossil alerts`, `fossil fts-config index on`, `fossil detach`, `fossil configuration reset`, `fossil test-content-put`, `fossil test-content-erase`, `fossil purge artifacts`, `fossil purge files` and `fossil purge checkins` in a stock checkout | refused | They write artifacts, tables or rows that this build does not read. Each `gos` command refuses the file, even a read. Some messages name no cause and no recovery, such as `unsupported optional native schema family: subscriberUname` after any `fossil alerts` command, even `fossil alerts settings`. |
| A forum post, a technote, an attachment, a propagating tag, a hidden branch, an amend of a date or a close, a merge that renames a file, a merge with `--integrate`, a tag with the name of a branch, or a branch or tag whose name starts with `gossil-private/`, made in a stock clone and pulled, pushed or bundled into the Gossil file | refused | A pull brings each artifact of the clone, and this build reads none of these artifacts. Each `gos` command that writes refuses the file. The clone sends the artifact again on each later pull. |
| `fossil configuration import TEXT`, `fossil configuration pull all CLONE` and `fossil configuration sync all CLONE` of newer ticket settings, and `fossil test-ticket-rebuild all`, each with `-R FILE` | tolerated | They write the ticket settings and the ticket rows that Gossil derives from the task artifacts again, and add no artifact. `gos v verify` accepts the new rows. Gossil stores the time of a task with more digits than stock Fossil derives, so in some runs the rows do not change. |
| `fossil test-crosslink PUBLIC` and `fossil test-create-clusters`, each with `-R FILE` | safe | They change no row that Gossil checks. `fossil test-create-clusters` writes a cluster only when 100 or more artifacts are not in a cluster, and Gossil accepts such a cluster. |
| `fossil configuration export all OUT -R FILE`, `fossil configuration push all CLONE -R FILE`, `fossil deconstruct -R FILE DIR`, `fossil tarball trunk OUT -R FILE`, `fossil zip trunk OUT -R FILE`, `fossil sqlar trunk OUT -R FILE` and `fossil get FILE trunk --dest DIR`, while the `manifest` setting holds no `t` | safe | They write only public files and settings. `fossil deconstruct` writes only the public artifacts. Known unsafe variants: an archive of a private check-in, or one made while `manifest` holds `t`, in the row below. After `gos v purge`, `configuration export all` and `configuration push all` also send the `shun` row of each purged version, with its hash and the fixed comment `gossil purge`. |
| `fossil clone FILE CLONE`, `fossil push CLONE -R FILE --once`, and `fossil pull CLONE -R FILE --once`, `fossil sync CLONE -R FILE --once` and `fossil bundle import BUNDLE --publish -R FILE` of a clone whose new history is one commit of an edited text file | safe | They carry only public artifacts. Gossil reads each stock check-in that a pull brings. Known unsafe variants: `--private`, and a pull, push or bundle that brings an artifact of a refused row. After `gos v purge`, a clone also gets the `shun` row of each purged version, with its hash and the fixed comment `gossil purge`. |
| In a checkout of a stock clone, `fossil commit -m TEXT` of an edited file, `fossil tag add team-tag trunk`, `fossil merge docs` of the shared branch `docs` with no rename, and `fossil commit --branch team --allow-empty -m TEXT`, then `fossil push FILE -R CLONE --once` | safe | Gossil reads them as public history. Merge in a stock clone, because Gossil has no merge yet. Known unsafe variants are in the refused row of stock clones. |
| A commit of a file with the bytes of a private file, in a stock clone and pushed back or bundled, or in a stock checkout of the Gossil file, and `fossil bundle import` with no option | refused | Stock Fossil makes the private file public, because a public check-in names it. A bundle import with no option adds the check-ins as private check-ins of stock Fossil. |
| `fossil clone --private`, `fossil push --private` and `fossil sync --private` from the Gossil file | shows private data | They copy each private artifact to the clone. |
| `fossil fts-config enable`, then `fossil search` | shows private data | `fossil fts-config enable` turns search on. `fossil search` then prints the comments of private check-ins. |
| `fossil server`, `fossil ui`, `fossil http` and `fossil cgi` on the Gossil file | shows private data | They serve each private file, check-in and task to any reader, even one who has not logged in. |
| A login through `fossil http FILE`, and so through `fossil server FILE` or `fossil ui FILE`, after `fossil user password me PASSWORD -R FILE` | tolerated | The login writes a row of the table `accesslog`, which names no artifact. Gossil accepts the row and does not show it. The server still shows private data, as the row on `fossil server` says. |
| `fossil export`, `fossil git export`, `fossil bundle export`, `fossil backup`, and `fossil tarball`, `fossil zip`, `fossil sqlar` or `fossil get` of a private check-in, or of any check-in while the `manifest` setting holds `t` | shows private data | The file that they write holds private data. With `t` in the `manifest` setting, or in a versioned `.fossil-settings/manifest` file, an archive holds the file `manifest.tags`, which names each private tag of the check-in. `fossil export --git` writes every private check-in. `fossil git export` writes each private tag of a public check-in as a Git tag. `fossil backup` writes a full copy, which is a good backup if you keep it private. |
| `fossil rebuild`, `fossil all rebuild` after a `fossil open FILE` or a `fossil info FILE`, `fossil scrub --private`, `fossil scrub --verily` and `fossil import --incremental` | destroys Gossil tables | Each one rebuilds the file and drops the Gossil tables. `fossil import --incremental` runs a rebuild too. The scrubs also delete each private artifact. |
| `fossil all list` and `fossil all sync` after a `fossil open FILE` or a `fossil info FILE` | safe | They list the file, and sync nothing, because the file has no remote. Each other `fossil all` command runs its own command on the file, with the verdict of its row. |

## Why this list is not complete

Stock Fossil has more than 100 commands, and most of them take many options and arguments. Each review
of this page found more forms that change a verdict, such as a tag with the name of a branch. So the
table gives the tested lines, and not a verdict for every form. A later design of Gossil will name
the set of stock commands that it supports, and that set will replace this table.

## What stock Fossil sees of each Gossil action

The test runs each Gossil action on a fresh Gossil file, in a working copy at the tip of `trunk`. An
action on the private branch first runs `gos v update privbranch`. Then it makes a stock
clone, pushes to an older clone and pulls into a third clone. It checks each clone for each private
string and hash of the action. It also asks a stock server for the timeline and for each new private
artifact. Last, it rebuilds a copy of the file with `fossil rebuild`, and clones the copy.

In each row, no clone, push or pull held private data, and a clone of the rebuilt copy held none either.
A rebuild keeps the list of private artifacts, but Gossil refuses the rebuilt file.

| Gossil action | A stock clone, pull or push gets | A stock server on the Gossil file shows | After `fossil rebuild` | Notes |
| --- | --- | --- | --- | --- |
| A commit on a private branch | nothing | the private part | destroys Gossil tables | The private check-in and its files stay in the Gossil file. |
| A private branch, from `gos v branch new` or `gos v commit --branch` | nothing | the private part | destroys Gossil tables | The name of the branch stays private too. |
| A commit on `trunk` | the public part | nothing private | destroys Gossil tables | The clone gets the check-in. Gossil writes no private check-in beside it. |
| A task from `gos i init` or `gos i task create` | nothing | the private part | destroys Gossil tables | A task is a private Fossil ticket. |
| A private tag | nothing | the private part | destroys Gossil tables | A stock checkout of the tagged check-in prints the name, as the first table says. |
| A shared tag | the public part | nothing private | destroys Gossil tables | The clone gets the tag. |
| `gos v branch close` and `gos v branch reopen` of a private branch | nothing | the private part | destroys Gossil tables | Gossil writes these as private artifacts, where stock Fossil would write public ones. |
| `gos v branch close` and `gos v branch reopen` of a shared branch | the public part | nothing private | destroys Gossil tables | The clone gets the close and the reopen. |
| A shared branch, from `gos v branch new --scope shared` | the public part | nothing private | destroys Gossil tables | The clone gets the branch. Gossil also writes the row `gossil-branch:NAME` of the table `config`, which names only the shared branch. A clone over HTTP does not get the row. `fossil clone FILE` and a rebuild keep it. |
| A commit of a working file that a compartment claims, such as `.agents/trace.md` | nothing | the private part | destroys Gossil tables | The commit records the working file in a private check-in with the comment of the commit. The check-in goes on the branch `gossil-compartment/ID/BRANCH` of the compartment, where BRANCH is the branch of the code. Over a Git worktree, the branch is `gossil-compartment/ID`. A working file that the working copy tracked before the pattern stays on its branch, and a commit on `trunk` makes it public. |
| `gos v source add` of a Git repository | nothing | the private part | destroys Gossil tables | The entry is a private Gest artifact that holds the label, with a private attachment that carries the anchor commits. The root stays in the Gossil tables. Gossil writes nothing into Git. |
| `gos v source publish` of a Git entry | the public part | nothing private | destroys Gossil tables | The clone gets the ticket of the entry, the payload of its declaration and the attachment that carries it, so it holds the label, the registry ID and the anchor commits. Each location, change, point and task stays private. A clone has no Gossil tables, so `gos` does not open it. |
| A land of a private branch, from `gos v land` | the public part | the private part | destroys Gossil tables | The clone gets one check-in on `trunk` with the tree of the tip of the branch. The check-ins of the branch, their comments and the name of the branch stay private, and a stock server shows them as it shows each private branch. |
| A private fork from `gos v fork`, with a commit of notes in the new working copy | nothing | the private part | destroys Gossil tables | The first check-in of the branch and the check-in of the notes are private, and the new working copy lives in the Gossil tables. A shared fork gives the clone its first check-in, as a shared branch does. |
| A second checkout from `gos v open`, and `gos v close` of it | nothing | nothing private | destroys Gossil tables | A checkout lives in the Gossil tables. |

## Recover after a refusal

When Gossil refuses the file, the message names the stock artifact, its user and its date, when it can.
Recover in this order:

1. Restore the newest backup of the Gossil file that `gos v verify` accepts, with
   `gos v backup --repository FILE --restore BACKUP`. Do not copy the backup over the file with `cp`.
   The [CLI guide](cli.md#restore-a-backup) says why.
2. A stock clone that holds the refused artifact sends it again on its next push. So purge it from the
   clone. For a check-in, run `fossil purge checkins HASH` in a checkout of the clone. For another
   artifact, run `fossil purge artifacts HASH -R CLONE`.
3. Make the change again with a `gos` command. Use `gos v branch close` or `gos v branch reopen` for a
   private branch, a commit on `trunk` to publish a working file, and `gos i` for a task.

The section [public artifacts that stock Fossil adds](vcs.md#public-artifacts-that-stock-fossil-adds) of
the guide gives each refusal and its message.

## Use stock Fossil for what Gossil lacks

This build of Gossil has no merge, sync, wiki, forum, technotes, web interface, renames or propagating
tags. Some artifacts make Gossil refuse the file after a pull brings them. Known examples are forum
posts, technotes, attachments, propagating tags, hidden branches, amends of a date or a close, merges
that rename a file and merges with `--integrate`. Keep them out of a clone that you pull from. Use a
stock clone for the merge, the sync, the wiki and the web interface:

- **Merge.** Run `fossil merge` and `fossil commit` in a checkout of the clone, and push the merge back to
  the Gossil file. The tested case is a merge of a shared branch that renames no file, in the row of
  history pushed back from a stock clone.
- **Sync.** Run the tested lines of `fossil push`, `fossil pull` and `fossil sync` between the Gossil
  file and the clone, as the first table gives them.
- **Wiki and unversioned files.** Write them in the clone, and keep them there. No test pulls them into
  the Gossil file.
- **A web interface.** Run `fossil ui` or `fossil server` on the clone, never on the Gossil file.

The section [not yet in Gossil](tutorial.md#not-yet-in-gossil) of the tutorial lists the planned
features.
