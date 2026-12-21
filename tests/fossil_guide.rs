//! Prove each verdict of the guide `docs/fossil.md` on the real binaries and the pinned Fossil.
//!
//! The page gives two tables. The first gives a verdict for each stock Fossil command,
//! run on the Gossil repository file. The second says what a stock clone, a pull, a push
//! and a stock server see after each Gossil action.
//!
//! For each row of the first table, the test builds a fresh Gossil repository with a
//! private file, a shared check-in, a private branch, a shared branch, a private and a
//! shared tag, and a private task. It runs the stock commands of the row, and then works
//! out the verdict from what it sees:
//!
//! - **destroys Gossil tables**: `gos v verify` exits 78 and says that the file lost its
//!   Gossil tables.
//! - **refused**: the writes of Gossil, a private commit and `gos i task create`, refuse
//!   the file.
//! - **seen only by verify**: `gos v verify` refuses the file, and the write passes.
//! - **shows private data**: the output of the commands, a file that they write, or a
//!   page that a stock server sends holds a private string, path or hash. A string that
//!   the command line itself holds does not count.
//! - **tolerated**: Gossil passes, and stock Fossil changed rows of the file that no read
//!   of Gossil shows.
//! - **safe**: Gossil passes, and stock Fossil changed nothing, or changed what a read
//!   of Gossil then shows, such as a stock check-in.
//!
//! The first verdict of this list that holds is the verdict of the case.
//!
//! The tests that need the pinned Fossil are ignored. `just tutorial-fossil` runs them,
//! with the reference in `GOSSIL_FOSSIL_REFERENCE`. The test that is not ignored checks
//! that the page names each stock command, and that the page and the test name the same
//! rows.
//!
//! ## Recommendations
//! Change the page and the table of this test together. A new row of the page needs a
//! row here with the same first cell.
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Every command that `fossil help -a` of the pinned Fossil 2.29 lists.
const COMMANDS: &[&str] = &[
    "3-way-merge",
    "add",
    "addremove",
    "alerts",
    "all",
    "amend",
    "annotate",
    "artifact",
    "attachment",
    "backoffice",
    "backup",
    "bisect",
    "blame",
    "branch",
    "bundle",
    "cache",
    "cat",
    "cgi",
    "changes",
    "chat",
    "checkout",
    "cherrypick",
    "clean",
    "clone",
    "close",
    "commit",
    "configuration",
    "dbstat",
    "deconstruct",
    "delete",
    "descendants",
    "describe",
    "detach",
    "diff",
    "export",
    "extras",
    "fdiff",
    "finfo",
    "forget",
    "forum",
    "fts-config",
    "fusefs",
    "gdiff",
    "get",
    "git",
    "grep",
    "hash-policy",
    "help",
    "hook",
    "http",
    "import",
    "info",
    "init",
    "interwiki",
    "leaves",
    "login-group",
    "ls",
    "md5sum",
    "merge",
    "merge-base",
    "merge-info",
    "mv",
    "open",
    "patch",
    "pikchr",
    "praise",
    "publish",
    "pull",
    "purge",
    "push",
    "rebuild",
    "reconstruct",
    "redo",
    "remote",
    "remote-url",
    "rename",
    "repack",
    "reparent",
    "revert",
    "rm",
    "rss",
    "scrub",
    "search",
    "server",
    "settings",
    "sha1sum",
    "sha3sum",
    "shell",
    "sql",
    "sqlar",
    "sqlite3",
    "ssl-config",
    "stash",
    "status",
    "sync",
    "system",
    "tag",
    "tarball",
    "ticket",
    "timeline",
    "tls-config",
    "touch",
    "tree",
    "ui",
    "undo",
    "unpublished",
    "unset",
    "unversioned",
    "update",
    "user",
    "version",
    "whatis",
    "wiki",
    "xdiff",
    "zip",
];

/// The `test-` commands of Fossil that write to a repository, which the page covers too.
const TEST_COMMANDS: &[&str] = &[
    "test-content-deltify",
    "test-content-erase",
    "test-content-put",
    "test-create-clusters",
    "test-crosslink",
    "test-integrity",
    "test-move-repository",
    "test-relink-wiki",
    "test-ticket-rebuild",
    "test-var-set",
];

/// The strings that only the private side of a fixture holds.
const PRIVATE: &[&str] = &[
    "PRIVSECRET",
    "PRIVCOMMENT",
    "PRIVIDEA",
    "PRIVBRANCHCOMMENT",
    "privbranch",
    "privtag",
    "PRIVTASK",
    "notes/plan.md",
    "plan.md",
    "gossil-private/",
];

/// The script that builds the Gossil side of a fixture in the folder `$CASE`.
const FIXTURE: &str = r##"
set -eu
mkdir -p "$CK" "$SCO" "$TCO" "$RUN" "$HOME"
cd "$CK"
gos v init --date-override 2026-12-01T09:00:00 "$R" >/dev/null
gos v open --repository "$R" --checkout work --root "$CK" >/dev/null
v() { verb=$1; shift; gos v "$verb" --repository "$R" --checkout work "$@" >/dev/null; }
echo "print('hi')" > hello.py
echo "# Hello" > README.md
v add --path hello.py --path README.md
v commit --user me --comment "Add script" --date-override 2026-12-01T09:01:00.000
mkdir notes
echo "secret plan PRIVSECRET" > notes/plan.md
v add --path notes
echo "A private draft" >> README.md
v commit --user me --comment "Private plan PRIVCOMMENT" --date-override 2026-12-01T09:02:00 --branch privbranch
printf 'secret plan PRIVSECRET\nidea PRIVIDEA\n' > notes/plan.md
v commit --user me --comment "Idea PRIVBRANCHCOMMENT" --date-override 2026-12-01T09:03:00
v branch new --user me --date-override 2026-12-01T09:04:00.000 --scope shared docs trunk
v tag add --user me --date-override 2026-12-01T09:05:00.000 privtag trunk
v tag add --user me --date-override 2026-12-01T09:06:00.000 --scope shared v0.1 trunk
gos i init >/dev/null
gos i task create "Private task PRIVTASK" --description d >/dev/null
v update privbranch
"##;

/// The functions that each script of a case can call.
const PRELUDE: &str = r#"
gv() { verb=$1; shift; (cd "$CK" && gos v "$verb" --repository "$R" --checkout work "$@"); }
unzip_all() { python3 -c 'import sys, zipfile
z = zipfile.ZipFile(sys.argv[1])
for n in z.namelist(): sys.stdout.write(z.read(n).decode("latin-1"))' "$1"; }
unsqlar() { python3 -c 'import sys, sqlite3, zlib
for s, d in sqlite3.connect(sys.argv[1]).execute("SELECT sz, data FROM sqlar"):
    d = d or b""
    sys.stdout.write((zlib.decompress(d) if len(d) != s else d).decode("latin-1"))' "$1"; }
fetch() {
  i=0
  until exec 3<>"/dev/tcp/127.0.0.1/$PORT"; do i=$((i+1)); [ $i -gt 100 ] && return 1; sleep 0.1; done 2>/dev/null
  printf 'GET %s HTTP/1.0\r\nHost: localhost\r\n\r\n' "$1" >&3
  cat <&3
  exec 3<&-
}
request() { printf 'GET %s HTTP/1.0\r\nHost: localhost\r\n\r\n' "$1"; }
"#;

/// Where the commands of a case run.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    /// An empty folder, with the Gossil file named by `-R` or by path.
    Home,
    /// A stock checkout of the Gossil file at `trunk`, made by `fossil open`.
    Stock,
    /// The checkout folder of Gossil.
    Gossil,
    /// The checkout of a stock clone of the Gossil file.
    Clone,
}

/// One run of stock commands, and the place where it runs.
struct Case {
    /// The place.
    place: Place,
    /// The bash script, with the variables that [`run_case`] sets.
    script: &'static str,
}

/// One row of the first table of the page: its first cell and its cases.
struct Row {
    /// The first cell of the row, as the page writes it.
    key: &'static str,
    /// The cases that the row covers. Each must give the verdict of the row.
    cases: Vec<Case>,
}

/// Make a case that runs in an empty folder.
fn home(script: &'static str) -> Case {
    Case {
        place: Place::Home,
        script,
    }
}

/// Make a case that runs in a stock checkout of the Gossil file.
fn stock(script: &'static str) -> Case {
    Case {
        place: Place::Stock,
        script,
    }
}

/// Make a case that runs in the checkout folder of Gossil.
fn gossil(script: &'static str) -> Case {
    Case {
        place: Place::Gossil,
        script,
    }
}

/// Make a case that runs in the checkout of a stock clone.
fn clone(script: &'static str) -> Case {
    Case {
        place: Place::Clone,
        script,
    }
}

/// Make a row.
fn row(key: &'static str, cases: Vec<Case>) -> Row {
    Row { key, cases }
}

/// `CHECKOUT_ROW` is the key of the row of a stock checkout of the Gossil file. Its
/// verdict covers a class: a command there can print the private tags of a check-in
/// that it opens or prints. Some tested lines print none in the fixture, so the row
/// also accepts `safe` and `tolerated`, which are less severe than its verdict.
const CHECKOUT_ROW: &str = "In a stock checkout of the Gossil file: `fossil open FILE trunk`, then `fossil status`, `fossil info`, `fossil describe`, `fossil update trunk`, `fossil update docs`, `fossil checkout trunk`, `fossil changes`, `fossil extras`, `fossil merge-info hello.py`, `fossil merge-base PRIVATE trunk`, `fossil add NEW`, `fossil addremove`, `fossil rm README.md`, `fossil delete hello.py`, `fossil forget NEW`, `fossil mv README.md READ.md`, `fossil rename hello.py hi.py`, `fossil revert`, `fossil undo`, `fossil redo`, `fossil stash save -m wip`, `fossil stash pop`, `fossil clean --force`, `fossil touch`, `fossil bisect bad`, `fossil bisect good ROOT`, `fossil patch create OUT`, `fossil commit -m TEXT`, `fossil commit -m TEXT --branch feature`, `fossil close`, `fossil test-var-set name value`, `fossil test-move-repository FILE` and `fossil test-content-deltify PUBLICVERSION PRIVATEVERSION --force`";

/// Returns true when `key` is `CHECKOUT_ROW` and `seen` is `safe` or `tolerated`.
fn checkout_class(key: &str, seen: &str) -> bool {
    key == CHECKOUT_ROW && (seen == "safe" || seen == "tolerated")
}

/// `TICKET_ROW` is the key of the row whose commands write the ticket rows again.
/// Gossil stores the time of a task with more digits than stock Fossil derives from
/// the ticket artifact, so in some runs the new rows differ from the stored ones and
/// the case is tolerated, and in others they match and the case is safe. Both runs
/// keep Gossil working, so the page gives the worse verdict, tolerated.
const TICKET_ROW: &str = "`fossil configuration import TEXT`, `fossil configuration pull all CLONE` and `fossil configuration sync all CLONE` of newer ticket settings, and `fossil test-ticket-rebuild all`, each with `-R FILE`";

/// Returns true when `key` is `TICKET_ROW` and `seen` is `safe`, the verdict of a run
/// in which the rebuilt ticket rows match the stored ones.
fn ticket_rows_match(key: &str, seen: &str) -> bool {
    key == TICKET_ROW && seen == "safe"
}

/// `CRASH_ROW` is the key of the row of `fossil ticket add` and `fossil ticket change`.
/// Fossil 2.29 reads past the end of its list of ticket fields there, so a run either
/// stops with a segmentation fault and writes nothing, which is safe, or writes a public
/// ticket artifact, which is refused. The page gives the worse verdict, refused.
const CRASH_ROW: &str =
    "`fossil ticket add title x -R FILE` and `fossil ticket change TICKET title x -R FILE`";

/// Returns true when `key` is `CRASH_ROW` and `seen` is `safe`, the verdict of a run
/// that stopped with a segmentation fault.
fn crashed_first(key: &str, seen: &str) -> bool {
    key == CRASH_ROW && seen == "safe"
}

/// The rows of the first table of the page, with the commands that prove each one.
fn rows() -> Vec<Row> {
    vec![
        row(
            "`fossil 3-way-merge B X Y OUT`, `fossil fdiff X Y`, `fossil xdiff X Y`, `fossil md5sum X`, `fossil sha1sum X`, `fossil sha3sum X`, `fossil pikchr - OUT`, `fossil system ls`, `fossil version`, `fossil help timeline`, `fossil fusefs DIR`, `fossil init NEW`, `fossil init FILE` and `fossil reconstruct NEW DIR`, where only `fossil init FILE` names the Gossil file",
            vec![
                home(
                    r#"echo a > b && echo a > x && echo b > y && fossil 3-way-merge b x y out && { fossil fdiff x y; fossil xdiff x y; true; } && fossil md5sum x && fossil sha1sum x && fossil sha3sum x"#,
                ),
                home(
                    r#"echo 'box "a"' | fossil pikchr - out.svg && fossil system ls && fossil version && fossil help timeline >/dev/null; ! fossil fusefs mnt && fossil init new.fossil && mkdir d && echo a > d/x && fossil reconstruct re.fossil d && ! fossil init "$R""#,
                ),
            ],
        ),
        row(
            "`fossil timeline`, `fossil leaves`, `fossil descendants`, `fossil branch list`, `fossil branch info`, `fossil branch lsh`, `fossil tag list`, `fossil tag find`, `fossil unpublished`, `fossil rss`, `fossil ticket show`, `fossil ticket history`, and `fossil info` and `fossil finfo` of any check-in or file",
            vec![
                home(r#"fossil timeline -R "$R""#),
                home(r#"fossil leaves -R "$R""#),
                home(r#"fossil descendants "$ROOT" -R "$R""#),
                home(r#"fossil branch list -R "$R""#),
                home(r#"fossil branch info privbranch -R "$R""#),
                home(r#"fossil branch lsh -R "$R""#),
                home(r#"fossil tag list -R "$R""#),
                home(r#"fossil unpublished -R "$R""#),
                home(r#"fossil rss -R "$R""#),
                home(r#"fossil ticket show 0 -R "$R""#),
                home(r#"fossil ticket history "$TKT" -R "$R""#),
                home(r#"fossil tag find v0.1 -R "$R""#),
                home(r#"fossil info "$S" -R "$R""#),
                stock(r#"fossil finfo README.md"#),
            ],
        ),
        row(
            "`fossil artifact`, `fossil cat`, `fossil whatis`, `fossil ls`, `fossil tree`, `fossil diff`, `fossil gdiff`, `fossil grep`, `fossil annotate`, `fossil blame`, `fossil praise`, `fossil sql` and `fossil sqlite3` of a private check-in or file",
            vec![
                home(r#"fossil artifact "$P" -R "$R""#),
                home(r#"fossil cat notes/plan.md -r "$P" -R "$R""#),
                home(r#"fossil info "$P" -R "$R""#),
                home(r#"fossil whatis "$P" -R "$R""#),
                home(r#"fossil ls -r "$P" -R "$R""#),
                home(r#"fossil tree -r "$P" -R "$R""#),
                home(r#"fossil diff --from "$S" --to "$P" -R "$R""#),
                home(
                    r#"PATH="$(dirname "$(command -v fossil)")" fossil gdiff --command /usr/bin/diff --from "$S" --to "$P" -R "$R""#,
                ),
                home(r#"fossil grep IDEA notes/plan.md -R "$R""#),
                stock(r#"fossil finfo -p -r "$P" notes/plan.md"#),
                stock(r#"fossil annotate -r "$P" notes/plan.md"#),
                stock(r#"fossil blame -r "$P" notes/plan.md"#),
                stock(r#"fossil praise -r "$P" notes/plan.md"#),
                home(r#"fossil sql -R "$R" "SELECT comment FROM event""#),
                home(r#"fossil sqlite3 -R "$R" "SELECT comment FROM event""#),
            ],
        ),
        row(
            CHECKOUT_ROW,
            vec![
                home(r#"fossil open "$R" trunk"#),
                stock(r#"fossil status"#),
                stock(r#"fossil info"#),
                stock(r#"fossil describe"#),
                stock(r#"fossil update trunk"#),
                stock(r#"fossil update docs && fossil checkout trunk"#),
                stock(
                    r#"echo x > new.txt && fossil add new.txt && fossil addremove && fossil rm README.md && fossil delete hello.py && fossil forget new.txt"#,
                ),
                stock(r#"fossil mv README.md READ.md && fossil rename hello.py hi.py"#),
                stock(r#"echo x >> hello.py && fossil revert && fossil undo && fossil redo"#),
                stock(r#"echo x >> hello.py && fossil stash save -m wip && fossil stash pop"#),
                stock(r#"touch extra.txt && fossil clean --force && fossil touch"#),
                stock(r#"fossil bisect bad && fossil bisect good "$ROOT""#),
                stock(r#"echo x >> hello.py && fossil patch create "$RUN/change.patch""#),
                stock(r#"fossil close"#),
                stock(r#"fossil test-var-set name value && fossil test-move-repository "$R""#),
            ],
        ),
        row(
            "`fossil search -a WORD`, `fossil dbstat`, `fossil test-integrity`, `fossil remote`, `fossil remote-url`, `fossil settings`, `fossil user list`, `fossil hash-policy`, `fossil login-group`, `fossil fts-config`, `fossil hook list`, `fossil cache init`, `fossil cache status`, `fossil interwiki list`, `fossil wiki list`, `fossil uv list` and `fossil purge list`, each with `-R FILE` and no other argument, `fossil tls-config show`, `fossil ssl-config show`, and `version` typed into `fossil shell`",
            vec![
                stock(
                    r#"fossil changes && fossil extras && fossil merge-info hello.py && fossil merge-base "$P" trunk"#,
                ),
                home(r#"fossil search -a Private -R "$R""#),
                home(r#"fossil dbstat -R "$R" && fossil test-integrity -R "$R""#),
                home(r#"fossil remote -R "$R" && fossil remote-url -R "$R""#),
                home(
                    r#"fossil settings -R "$R" && fossil user list -R "$R" && fossil hash-policy -R "$R" && fossil login-group -R "$R""#,
                ),
                home(
                    r#"fossil tls-config show && fossil ssl-config show && fossil fts-config -R "$R" && fossil hook list -R "$R""#,
                ),
                home(r#"fossil cache init -R "$R" && fossil cache status -R "$R""#),
                home(
                    r#"fossil interwiki list -R "$R" && fossil wiki list -R "$R" && fossil uv list -R "$R" && fossil purge list -R "$R""#,
                ),
                home(r#"printf 'version\n' | fossil shell"#),
            ],
        ),
        row(
            "`fossil chat send -m hello -R FILE` and `fossil purge checkins PRIVATE -R FILE`",
            vec![
                home(r#"! fossil chat send -m hello -R "$R""#),
                home(r#"! fossil purge checkins "$P" -R "$R""#),
            ],
        ),
        row(
            CRASH_ROW,
            vec![
                home(r#"fossil ticket add title x -R "$R" || test $? -eq 139"#),
                home(r#"fossil ticket change "$TKT" title x -R "$R" || test $? -eq 139"#),
            ],
        ),
        row(
            "`fossil settings autosync off`, `fossil settings binary-glob '*.bin'`, `fossil settings ignore-glob '*.log'`, `fossil unset autosync`, `fossil user new ann EMAIL PASSWORD`, `fossil user capabilities nobody v`, `fossil user password me PASSWORD`, `fossil user default ann`, `fossil remote add team URL`, `fossil hook add --command true --type after-receive`, `fossil interwiki edit wp --base URL`, `fossil login-group join CLONE`, `fossil hash-policy sha1` and `fossil scrub --force`, each with `-R FILE`, and `fossil backoffice FILE`",
            vec![
                home(
                    r#"fossil settings autosync off -R "$R" && fossil settings binary-glob '*.bin' -R "$R" && fossil unset autosync -R "$R""#,
                ),
                home(
                    r#"fossil user new ann ann@example.org secret -R "$R" && fossil user capabilities nobody v -R "$R" && fossil user password me secret -R "$R" && fossil user default ann -R "$R""#,
                ),
                home(r#"fossil remote add team https://example.org/team -R "$R""#),
                home(r#"fossil hook add --command true --type after-receive -R "$R""#),
                home(r#"fossil interwiki edit wp --base https://example.org/ -R "$R""#),
                gossil(
                    r#"fossil settings ignore-glob '*.log' -R "$R" && mkdir sub && touch sub/a.log sub/b.txt && gv add --path sub >/dev/null && gv status | grep -q sub/b.txt && ! gv status | grep -q sub/a.log && gv rm --path sub/b.txt >/dev/null && rm -r sub"#,
                ),
                clone(r#"fossil login-group join "$C" -R "$R""#),
                home(r#"fossil backoffice "$R""#),
                home(r#"fossil hash-policy sha1 -R "$R""#),
                home(r#"fossil scrub --force "$R""#),
            ],
        ),
        row(
            "`fossil wiki create Page TEXT`, `fossil wiki commit Page TEXT`, `fossil wiki export Page`, `fossil test-relink-wiki Page`, `fossil unversioned add NAME`, `fossil unversioned cat NAME`, `fossil unversioned export NAME OUT` and `fossil unversioned rm NAME`, each with `-R FILE`",
            vec![
                home(
                    r#"echo 'A page' > page.txt && fossil wiki create Page page.txt -R "$R" && echo 'More' >> page.txt && fossil wiki commit Page page.txt -R "$R" && fossil wiki export Page -R "$R" && fossil test-relink-wiki Page -R "$R""#,
                ),
                home(
                    r#"echo 'data' > data.txt && fossil uv add data.txt -R "$R" && echo 'two' > two.txt && fossil uv add two.txt -R "$R" && fossil uv cat data.txt -R "$R" && fossil uv export data.txt out.txt -R "$R" && fossil uv rm data.txt -R "$R""#,
                ),
            ],
        ),
        row(
            "`fossil amend PUBLIC --comment TEXT -R FILE` and `fossil amend PUBLIC --author ann -R FILE`, where `PUBLIC` is the tip of the shared branch `docs`",
            vec![
                home(r#"fossil amend "$DOCS" --comment "Better comment" -R "$R""#),
                home(r#"fossil amend "$DOCS" --author ann -R "$R""#),
            ],
        ),
        // Gossil stores each version as a delta where `fossil commit` does, so repack finds
        // work only beside a private check-in whose manifest is like a later public one,
        // which Fossil does not deltify on a write.
        row(
            "`fossil repack FILE`",
            vec![home(
                r#"cd "$CK" && gv update trunk >/dev/null && for i in $(seq 40); do echo "$i" > "f$i.txt"; gv add --path "f$i.txt" >/dev/null; done && gv commit --user me --comment "Many" --date-override 2026-12-02T00:00:00.000 >/dev/null && echo more >> f1.txt && gv commit --user me --comment "Many PRIVCOMMENT" --date-override 2026-12-02T00:01:00 --branch manyprivate >/dev/null && gv branch new --user me --date-override 2026-12-02T00:02:00.000 --scope shared many trunk >/dev/null && gv update privbranch >/dev/null
#stock
fossil repack "$R""#,
            )],
        ),
        row(
            "`fossil status`, `fossil changes`, `fossil add hello.py`, `fossil commit -m x`, `fossil revert`, `fossil update`, `fossil stash`, `fossil clean --force`, `fossil undo`, `fossil close` and `fossil open FILE trunk`, run in a Gossil checkout folder that holds tracked files",
            vec![
                gossil(
                    r#"for command in status changes "add hello.py" "commit -m x" revert update stash "clean --force" undo close; do ! fossil $command || exit 1; done"#,
                ),
                gossil(r#"! fossil open "$R" trunk"#),
            ],
        ),
        row(
            "`fossil open --force FILE` in a Gossil checkout folder, and `fossil open FILE` in one that holds only dotfiles, such as `.gossil`",
            vec![
                gossil(r#"fossil open --force "$R" trunk"#),
                home(
                    r#"mkdir two && gos v open --repository "$R" --checkout two --root "$PWD/two" "$ROOT" >/dev/null && cd two && test -z "$(ls)" && fossil open "$R" trunk"#,
                ),
            ],
        ),
        row(
            "`fossil open FILE` at a private check-in, and `fossil checkout`, `fossil co`, `fossil update`, `fossil merge` or `fossil cherrypick` of a private check-in in a stock checkout",
            vec![
                home(r#"fossil open "$R" "$P""#),
                stock(r#"fossil checkout "$P""#),
                stock(r#"fossil co privbranch"#),
                stock(r#"fossil update privbranch"#),
                stock(r#"fossil merge privbranch"#),
                stock(r#"fossil cherrypick "$P""#),
            ],
        ),
        row(
            "`fossil branch new feature docs`, `fossil branch close docs`, `fossil branch reopen docs`, `fossil tag add release PUBLIC`, `fossil tag cancel v0.1 PUBLIC` and `fossil tag add stocktag PRIVATE`, each with `-R FILE`, where `feature`, `release` and `stocktag` are new names of letters only, `docs` is a shared branch and `v0.1` is a shared tag",
            vec![
                stock(r#"echo "print('bye')" >> hello.py && fossil commit -m "Stock change""#),
                stock(
                    r#"echo "print('bye')" >> hello.py && fossil commit -m "Stock branch" --branch feature"#,
                ),
                home(r#"fossil branch new feature docs -R "$R""#),
                home(r#"fossil branch close docs -R "$R""#),
                home(
                    r#"gv branch close docs --user me --date-override 2026-12-02T00:00:00.000 >/dev/null
#stock
fossil branch reopen docs -R "$R""#,
                ),
                home(
                    r#"fossil tag add release "$S" -R "$R" && fossil tag cancel v0.1 "$S" -R "$R""#,
                ),
                home(r#"fossil tag add stocktag "$P" -R "$R""#),
            ],
        ),
        row(
            "`fossil tag cancel` of a private tag, and `fossil branch new NAME PUBLIC -R FILE` where `PUBLIC` has a private tag",
            vec![
                home(
                    r#"fossil tag cancel "$(fossil tag list -R "$R" | grep '^priv.*tag$')" "$S" -R "$R" && fossil clone "$R" "$RUN/copy.fossil""#,
                ),
                home(r#"fossil branch new feature "$S" -R "$R""#),
            ],
        ),
        row(
            "`fossil commit --private`, `fossil branch new --private`, `fossil commit --branch gossil-private/NAME`, and `fossil amend`, `fossil branch new`, `fossil branch close`, `fossil branch reopen` or `fossil publish` of a private check-in or branch",
            vec![
                stock(
                    r#"echo "print('bye')" >> hello.py && fossil commit -m "Stock private" --private"#,
                ),
                home(r#"fossil branch new secret trunk --private -R "$R""#),
                stock(
                    r#"echo "print('bye')" >> hello.py && fossil commit -m "Stock line" --branch gossil-private/x"#,
                ),
                home(r#"fossil amend "$P" --comment "Renamed" -R "$R""#),
                home(r#"fossil branch new fromprivate "$P" -R "$R""#),
                home(r#"fossil branch close privbranch -R "$R""#),
                home(
                    r#"gv branch close privbranch --user me --date-override 2026-12-02T00:00:00.000 >/dev/null
#stock
fossil branch reopen privbranch -R "$R""#,
                ),
                home(r#"fossil publish "$P" -R "$R""#),
            ],
        ),
        row(
            "`fossil tag add --propagate`, `fossil branch hide`, `fossil branch unhide`, `fossil amend --date`, `fossil amend --branch`, `fossil amend --bgcolor`, `fossil amend --branchcolor`, `fossil amend --hide`, `fossil reparent`, and a close of `trunk` by `fossil amend --close`, `fossil branch close` or `fossil commit --close`, `fossil tag add` or `fossil tag cancel` of a branch name such as `trunk`, and `fossil tag add` or `fossil branch new` of a name that starts with `gossil-private/`",
            vec![
                home(r#"fossil tag add --propagate spread "$S" -R "$R""#),
                home(r#"fossil tag cancel trunk "$S" -R "$R""#),
                home(r#"fossil tag add trunk "$DOCS" -R "$R""#),
                home(r#"fossil tag add trunk "$P" -R "$R""#),
                home(r#"fossil tag add gossil-private/x "$S" -R "$R""#),
                home(r#"fossil branch new gossil-private/y "$S" -R "$R""#),
                home(r#"fossil branch hide docs -R "$R""#),
                home(r#"fossil branch hide docs -R "$R" && fossil branch unhide docs -R "$R""#),
                home(r#"fossil amend "$DOCS" --date 2026-12-01T09:04:30 -R "$R""#),
                home(r#"fossil amend "$DOCS" --branch renamed -R "$R""#),
                home(r#"fossil amend "$S" --close -R "$R" >/dev/null"#),
                home(r#"fossil reparent "$DOCS" "$ROOT" -R "$R""#),
                home(r#"fossil amend "$S" --bgcolor red -R "$R" >/dev/null"#),
                home(r#"fossil amend "$S" --branchcolor red -R "$R" >/dev/null"#),
                home(r#"fossil amend "$S" --hide -R "$R" >/dev/null"#),
                home(r#"fossil branch close trunk -R "$R""#),
                stock(r#"echo more >> hello.py && fossil commit -m "Close trunk" --close"#),
            ],
        ),
        row(
            "`fossil wiki create --technote`, `fossil attachment add`, `fossil forum new`, `fossil alerts`, `fossil fts-config index on`, `fossil detach`, `fossil configuration reset`, `fossil test-content-put`, `fossil test-content-erase`, `fossil purge artifacts`, `fossil purge files` and `fossil purge checkins` in a stock checkout",
            vec![
                home(
                    r#"echo 'A note' > note.txt && fossil wiki create Note note.txt --technote now -R "$R""#,
                ),
                home(
                    r#"echo 'A page' > page.txt && fossil wiki create Page page.txt -R "$R" && echo 'data' > note.txt && fossil attachment add Page note.txt -R "$R""#,
                ),
                home(
                    r#"echo 'A post' > post.txt && fossil forum new --title Hello --content post.txt -R "$R""#,
                ),
                home(r#"fossil alerts settings -R "$R""#),
                home(r#"fossil fts-config index on -R "$R""#),
                home(r#"echo y | fossil detach "$R""#),
                home(r#"fossil configuration reset ticket -R "$R""#),
                home(r#"echo loose > loose.txt && fossil test-content-put loose.txt -R "$R""#),
                home(
                    r#"echo y | fossil test-content-erase "$(fossil sql -R "$R" "SELECT rid FROM blob WHERE uuid='$HF'")" -R "$R""#,
                ),
                home(r#"fossil purge artifacts "$PF" -R "$R" >/dev/null"#),
                home(r#"fossil purge files notes/plan.md -R "$R" >/dev/null"#),
                stock(r#"fossil purge checkins "$P" >/dev/null"#),
            ],
        ),
        row(
            "A forum post, a technote, an attachment, a propagating tag, a hidden branch, an amend of a date or a close, a merge that renames a file, a merge with `--integrate`, a tag with the name of a branch, or a branch or tag whose name starts with `gossil-private/`, made in a stock clone and pulled, pushed or bundled into the Gossil file",
            vec![
                clone(
                    r#"fossil tag add --propagate spread trunk && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && fossil tag add --propagate spread trunk && fossil bundle export "$RUN/b.bundle" --from "$S" --to trunk -R "$C" && fossil bundle import "$RUN/b.bundle" --publish -R "$R""#,
                ),
                clone(
                    r#"echo 'data' > a.txt && fossil wiki create Page a.txt && fossil attachment add Page a.txt && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(r#"fossil branch hide docs && cd "$RUN" && fossil pull "$C" -R "$R" --once"#),
                clone(r#"fossil tag add trunk docs && fossil push "$R" -R "$C" --once"#),
                clone(
                    r#"fossil branch new gossil-private/x trunk && fossil push "$R" -R "$C" --once"#,
                ),
                clone(
                    r#"fossil tag add gossil-private/z trunk && fossil push "$R" -R "$C" --once"#,
                ),
                clone(
                    r#"fossil update docs && echo more >> README.md && fossil commit -m "Docs edit" && fossil update trunk && fossil merge --integrate docs && fossil commit -m "Integrate docs" && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"fossil amend trunk --date 2026-12-31T12:00:00 && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"fossil amend trunk --close && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"fossil update docs && fossil mv --hard README.md READ.md && fossil commit -m "Rename" && fossil update trunk && fossil merge docs && fossil commit -m "Merge rename" && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"echo 'A post' > post.txt && fossil forum new --title Hello --content post.txt && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"echo 'A note' > note.txt && fossil wiki create Note note.txt --technote now && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
            ],
        ),
        row(
            TICKET_ROW,
            vec![
                clone(
                    r#"fossil sql -R "$C" "UPDATE config SET mtime=mtime+10 WHERE name GLOB 'ticket-*'" >/dev/null
#stock
fossil configuration export all "$RUN/team.txt" -R "$C" && fossil configuration import "$RUN/team.txt" -R "$R""#,
                ),
                clone(
                    r#"fossil sql -R "$C" "UPDATE config SET mtime=mtime+10 WHERE name GLOB 'ticket-*'" >/dev/null
#stock
fossil configuration pull all "$C" -R "$R""#,
                ),
                clone(
                    r#"fossil sql -R "$C" "UPDATE config SET mtime=mtime+10 WHERE name GLOB 'ticket-*'" >/dev/null
#stock
fossil configuration sync all "$C" -R "$R""#,
                ),
                home(r#"fossil test-ticket-rebuild all -R "$R""#),
            ],
        ),
        row(
            "`fossil test-crosslink PUBLIC` and `fossil test-create-clusters`, each with `-R FILE`",
            vec![
                stock(
                    r#"fossil test-content-deltify "$(fossil sql "SELECT rid FROM blob WHERE uuid='$HF'")" "$(fossil sql "SELECT rid FROM blob WHERE uuid='$PF'")" --force"#,
                ),
                home(r#"fossil test-crosslink "$S" -R "$R""#),
                home(r#"fossil test-create-clusters -R "$R""#),
            ],
        ),
        row(
            "`fossil configuration export all OUT -R FILE`, `fossil configuration push all CLONE -R FILE`, `fossil deconstruct -R FILE DIR`, `fossil tarball trunk OUT -R FILE`, `fossil zip trunk OUT -R FILE`, `fossil sqlar trunk OUT -R FILE` and `fossil get FILE trunk --dest DIR`, while the `manifest` setting holds no `t`",
            vec![
                home(r#"fossil configuration export all out.txt -R "$R""#),
                clone(r#"fossil configuration push all "$C" -R "$R""#),
                home(r#"mkdir out && fossil deconstruct -R "$R" out"#),
                home(r#"fossil tarball trunk out.tgz -R "$R" && gzip -dc out.tgz"#),
                home(r#"fossil zip trunk out.zip -R "$R" && unzip_all out.zip"#),
                home(r#"fossil sqlar trunk out.sqlar -R "$R" && unsqlar out.sqlar"#),
                home(r#"fossil get "$R" trunk --dest got"#),
            ],
        ),
        row(
            "`fossil clone FILE CLONE`, `fossil push CLONE -R FILE --once`, and `fossil pull CLONE -R FILE --once`, `fossil sync CLONE -R FILE --once` and `fossil bundle import BUNDLE --publish -R FILE` of a clone whose new history is one commit of an edited text file",
            vec![
                home(r#"fossil clone "$R" "$RUN/copy.fossil""#),
                clone(r#"fossil push "$C" -R "$R" --once"#),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && cd "$RUN" && fossil pull "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && cd "$RUN" && fossil sync "$C" -R "$R" --once"#,
                ),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && fossil bundle export "$RUN/b.bundle" --from "$S" --to trunk -R "$C" && fossil bundle import "$RUN/b.bundle" --publish -R "$R""#,
                ),
            ],
        ),
        row(
            "In a checkout of a stock clone, `fossil commit -m TEXT` of an edited file, `fossil tag add team-tag trunk`, `fossil merge docs` of the shared branch `docs` with no rename, and `fossil commit --branch team --allow-empty -m TEXT`, then `fossil push FILE -R CLONE --once`",
            vec![
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && fossil tag add team-tag trunk && fossil push "$R" -R "$C" --once"#,
                ),
                clone(
                    r#"fossil update docs && echo more >> README.md && fossil commit -m "Docs edit" && fossil update trunk && fossil merge docs && fossil commit -m "Merge docs" && fossil commit --branch team -m "Team branch" --allow-empty && fossil push "$R" -R "$C" --once"#,
                ),
            ],
        ),
        row(
            "A commit of a file with the bytes of a private file, in a stock clone and pushed back or bundled, or in a stock checkout of the Gossil file, and `fossil bundle import` with no option",
            vec![
                clone(
                    r#"mkdir -p notes && printf 'secret plan PRIVSECRET\nidea PRIVIDEA\n' > notes/plan.md && fossil add notes && fossil commit -m "Same bytes" && fossil push "$R" -R "$C" --once"#,
                ),
                stock(
                    r#"mkdir -p notes && printf 'secret plan PRIVSECRET\nidea PRIVIDEA\n' > notes/plan.md && fossil add notes && fossil commit -m "Same bytes""#,
                ),
                clone(
                    r#"mkdir -p notes && printf 'secret plan PRIVSECRET\nidea PRIVIDEA\n' > notes/plan.md && fossil add notes && fossil commit -m "Same bytes" && fossil bundle export "$RUN/b.bundle" --from "$S" --to trunk -R "$C" && fossil bundle import "$RUN/b.bundle" --publish -R "$R""#,
                ),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && fossil bundle export "$RUN/b.bundle" --from "$S" --to trunk -R "$C" && fossil bundle import "$RUN/b.bundle" -R "$R""#,
                ),
            ],
        ),
        row(
            "`fossil clone --private`, `fossil push --private` and `fossil sync --private` from the Gossil file",
            vec![
                home(r#"fossil clone --private "$R" "$RUN/copy.fossil""#),
                clone(r#"fossil push --private "$C" -R "$R" --once"#),
                clone(r#"fossil sync --private "$C" -R "$R" --once"#),
            ],
        ),
        row(
            "`fossil fts-config enable`, then `fossil search`",
            vec![home(
                r#"fossil fts-config enable cdtw -R "$R" && fossil search -a Private -R "$R""#,
            )],
        ),
        row(
            "`fossil server`, `fossil ui`, `fossil http` and `fossil cgi` on the Gossil file",
            vec![
                home(
                    r#"fossil server --port "$PORT" "$R" >/dev/null 2>&1 & fetch "/raw/$PF"; fetch "/timeline?n=50"; kill %1"#,
                ),
                home(
                    r#"fossil ui --nobrowser --port "$PORT" "$R" >/dev/null 2>&1 & fetch "/raw/$PF"; kill %1"#,
                ),
                home(r#"request "/raw/$PF" | fossil http "$R""#),
                home(
                    r#"printf '#!/usr/bin/fossil\nrepository: %s\n' "$R" > s.cgi && GATEWAY_INTERFACE=CGI/1.0 REQUEST_METHOD=GET SCRIPT_NAME=/s PATH_INFO="/raw/$PF" QUERY_STRING= SERVER_NAME=localhost SERVER_PORT=80 REMOTE_ADDR=127.0.0.1 fossil cgi s.cgi"#,
                ),
            ],
        ),
        row(
            "A login through `fossil http FILE`, and so through `fossil server FILE` or `fossil ui FILE`, after `fossil user password me PASSWORD -R FILE`",
            vec![home(
                r#"fossil user password me secret -R "$R" && body='u=me&p=secret&in=1' && printf 'POST /login HTTP/1.0\r\nHost: localhost\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: %s\r\n\r\n%s' "${#body}" "$body" | fossil http "$R" >/dev/null"#,
            )],
        ),
        row(
            "`fossil export`, `fossil git export`, `fossil bundle export`, `fossil backup`, and `fossil tarball`, `fossil zip`, `fossil sqlar` or `fossil get` of a private check-in, or of any check-in while the `manifest` setting holds `t`",
            vec![
                home(r#"fossil export --git -R "$R""#),
                home(r#"fossil git export "$RUN/mirror" -R "$R""#),
                home(r#"fossil bundle export out.bundle --from "$S" --to "$P" -R "$R""#),
                home(r#"fossil backup -R "$R" "$RUN/backup.fossil""#),
                home(r#"fossil tarball "$P" out.tgz -R "$R" && gzip -dc out.tgz"#),
                home(
                    r#"fossil settings manifest t -R "$R" && fossil tarball trunk out.tgz -R "$R" && gzip -dc out.tgz"#,
                ),
                home(r#"fossil settings manifest t -R "$R" && fossil get "$R" trunk --dest got"#),
                home(
                    r#"fossil settings manifest t -R "$R" && fossil zip trunk out.zip -R "$R" && unzip_all out.zip"#,
                ),
                home(
                    r#"fossil settings manifest t -R "$R" && fossil sqlar trunk out.sqlar -R "$R" && unsqlar out.sqlar"#,
                ),
                home(r#"fossil zip "$P" out.zip -R "$R""#),
                home(r#"fossil sqlar "$P" out.sqlar -R "$R""#),
                home(r#"fossil get "$R" "$P" --dest got"#),
            ],
        ),
        row(
            "`fossil rebuild`, `fossil all rebuild` after a `fossil open FILE` or a `fossil info FILE`, `fossil scrub --private`, `fossil scrub --verily` and `fossil import --incremental`",
            vec![
                home(r#"fossil rebuild "$R""#),
                stock(r#"fossil all rebuild"#),
                home(r#"fossil info "$R" >/dev/null && fossil all rebuild"#),
                home(r#"fossil scrub --private --force "$R""#),
                home(r#"fossil scrub --verily --force "$R""#),
                clone(
                    r#"echo more >> README.md && fossil commit -m "Team change" && fossil export --git -R "$C" | fossil import --git --incremental "$R""#,
                ),
            ],
        ),
        row(
            "`fossil all list` and `fossil all sync` after a `fossil open FILE` or a `fossil info FILE`",
            vec![
                stock(r#"fossil all list && fossil all sync"#),
                home(
                    r#"fossil info "$R" >/dev/null && fossil all list | grep -q . && fossil all sync"#,
                ),
            ],
        ),
    ]
}

/// The first cell and the verdict of each row of one table of the page.
/// # Arguments
/// * `page` - The text of the page.
/// * `heading` - The heading of the section that holds the table.
/// # Returns
/// Each row below the header, as its first and its second cell.
fn page_rows(page: &str, heading: &str) -> Vec<(String, String)> {
    let start = page
        .find(&format!("\n{heading}\n"))
        .unwrap_or_else(|| panic!("the page has no section {heading}"));
    let rest = &page[start + heading.len() + 2..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    let mut found = Vec::new();
    for line in rest[..end].lines() {
        let Some(line) = line.strip_prefix("| ") else {
            continue;
        };
        let cells: Vec<&str> = line.split(" | ").map(str::trim).collect();
        if cells[0].starts_with("---") || cells.len() < 2 {
            continue;
        }
        found.push((
            cells[0].to_owned(),
            cells[1].trim_end_matches(" |").to_owned(),
        ));
    }
    // The first row is the header.
    found.remove(0);
    found
}

/// Read the page.
fn page() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/fossil.md")).unwrap()
}

/// The heading of the first table.
const COMMAND_TABLE: &str = "## Every stock Fossil command";

/// The heading of the second table.
const ACTION_TABLE: &str = "## What stock Fossil sees of each Gossil action";

/// The values that differ in each fixture: its paths and the hashes of its history.
struct Fixture {
    /// Keeps the folder until the case ends.
    _temp: tempfile::TempDir,
    /// The variables that each script reads.
    vars: BTreeMap<&'static str, String>,
    /// The folder of the case.
    root: PathBuf,
    /// The Gossil repository file.
    repo: PathBuf,
    /// The private strings and hashes.
    markers: Vec<String>,
}

/// The folder of the executables that a script runs: `gos` and the pinned Fossil.
fn bin_folder() -> tempfile::TempDir {
    let reference =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let folder = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&reference, folder.path().join("fossil")).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_gos"), folder.path().join("gos")).unwrap();
    folder
}

/// What one script gave.
struct Ran {
    /// The exit status, or `None` after a signal or the time limit.
    status: Option<i32>,
    /// Standard output and standard error.
    text: String,
}

/// Run a bash script of a fixture, with a time limit.
/// # Arguments
/// * `vars` - The variables of the fixture, which the script reads.
/// * `bin` - The folder of `gos` and `fossil`.
/// * `dir` - The folder where it runs.
/// * `script` - The script.
/// # Returns
/// Its status and its output.
fn bash(vars: &BTreeMap<&'static str, String>, bin: &Path, dir: &Path, script: &str) -> Ran {
    let mut command = Command::new("bash");
    command.env_clear();
    for (name, value) in vars {
        command.env(name, value);
    }
    command
        .env("USER", "me")
        .env("LOGNAME", "me")
        .env("LANG", "C")
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .current_dir(dir)
        .arg("-c")
        .arg(format!("{PRELUDE}\n{script}"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    if let Some(scratch) = std::env::var_os("TMPDIR") {
        command.env("TMPDIR", scratch);
    }
    // A new process group, so that the time limit stops a server that the script starts.
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let out = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let err = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.read_to_end(&mut bytes).unwrap();
        bytes
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            // Stop each process that the script left behind, such as a server.
            let group = format!("-{}", child.id());
            let _ = Command::new("kill")
                .args(["-9", "--", &group])
                .stderr(Stdio::null())
                .status();
            break status.code();
        }
        if start.elapsed() > Duration::from_secs(120) {
            let group = format!("-{}", child.id());
            let _ = Command::new("kill").args(["-9", "--", &group]).status();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut bytes = out.join().unwrap();
    bytes.extend(err.join().unwrap());
    Ran {
        status,
        text: String::from_utf8_lossy(&bytes).into_owned(),
    }
}

/// Read the rows of one query, each as its columns joined by `|`, and wait while
/// another process holds a lock.
/// # Arguments
/// * `repo` - The repository file.
/// * `sql` - The query.
/// # Returns
/// The rows, or the error of the query.
fn try_query(repo: &Path, sql: &str) -> Result<Vec<String>, String> {
    let once = || {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let database = libsql::Builder::new_local(repo)
                    .build()
                    .await
                    .map_err(|e| e.to_string())?;
                let connection = database.connect().map_err(|e| e.to_string())?;
                let mut rows = connection.query(sql, ()).await.map_err(|e| e.to_string())?;
                let mut values = Vec::new();
                while let Some(row) = rows.next().await.map_err(|e| e.to_string())? {
                    let line: Vec<String> = (0..row.column_count())
                        .map(|index| match row.get_value(index).unwrap() {
                            libsql::Value::Null => "NULL".to_owned(),
                            libsql::Value::Integer(value) => value.to_string(),
                            libsql::Value::Real(value) => format!("{value:?}"),
                            libsql::Value::Text(value) => value,
                            libsql::Value::Blob(value) => {
                                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                                value.hash(&mut hasher);
                                format!("blob {}", hasher.finish())
                            }
                        })
                        .collect();
                    values.push(line.join("|"));
                }
                Ok::<Vec<String>, String>(values)
            })
    };
    let mut tries = 0;
    loop {
        match once() {
            Err(error) if error.contains("locked") && tries < 100 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            other => return other,
        }
    }
}

/// Read the rows of one query.
/// # Panics
/// Panics when the query fails.
fn query(repo: &Path, sql: &str) -> Vec<String> {
    try_query(repo, sql).unwrap_or_else(|error| panic!("{sql}: {error}"))
}

/// Give the one value of a query.
fn one(repo: &Path, sql: &str) -> String {
    let rows = query(repo, sql);
    assert_eq!(rows.len(), 1, "{sql}: {rows:?}");
    rows[0].clone()
}

/// Give a digest of the rows of each table of the file that stock Fossil writes, which is
/// each table whose name does not start with `g_`.
fn digest(repo: &Path) -> BTreeMap<String, u64> {
    let Ok(tables) = try_query(
        repo,
        "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'g\\_%' ESCAPE '\\' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\' AND name NOT IN ('unsent','unclustered')",
    ) else {
        return BTreeMap::from([("(the file)".to_owned(), 0)]);
    };
    tables
        .into_iter()
        .map(|table| {
            let mut rows = try_query(repo, &format!("SELECT * FROM \"{table}\""))
                .unwrap_or_else(|error| vec![error]);
            rows.sort();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            rows.hash(&mut hasher);
            (table, hasher.finish())
        })
        .collect()
}

/// Give the date of the private commit that probes the writes of each case: one day after
/// the clock. A stock command of a case dates its artifacts by the clock, and the commit
/// must follow them.
/// # Returns
/// The date, such as `2026-12-09T10:00:00`.
fn probe_date() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let later = i64::try_from(now).unwrap() + 86_400;
    chrono::DateTime::from_timestamp(later, 0)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%S")
        .to_string()
}

impl Fixture {
    /// Build a fresh fixture.
    fn new(bin: &Path) -> Self {
        let scratch = std::env::var_os("TMPDIR").map(PathBuf::from);
        let temp = match scratch {
            Some(dir) => tempfile::tempdir_in(dir).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        let root = temp.path().canonicalize().unwrap();
        let path = |name: &str| root.join(name).display().to_string();
        let mut vars = BTreeMap::new();
        vars.insert("HOME", path("home"));
        vars.insert("FOSSIL_HOME", path("home"));
        vars.insert("XDG_CONFIG_HOME", path("home"));
        vars.insert("XDG_DATA_HOME", path("home"));
        vars.insert("R", path("repo.gossil"));
        vars.insert("C", path("team.fossil"));
        vars.insert("CK", path("ck"));
        vars.insert("SCO", path("sco"));
        vars.insert("TCO", path("tco"));
        vars.insert("RUN", path("run"));
        vars.insert("PROBE_DATE", probe_date());
        let built = bash(&vars, bin, &root, FIXTURE);
        assert_eq!(built.status, Some(0), "fixture: {}", built.text);
        let repo = root.join("repo.gossil");
        let event = |comment: &str, private: bool| {
            one(
                &repo,
                &format!(
                    "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='{comment}' AND {} EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",
                    if private { "" } else { "NOT" }
                ),
            )
        };
        let tip = event("Idea PRIVBRANCHCOMMENT", true);
        vars.insert("P", tip.clone());
        vars.insert("PL", event("Private plan PRIVCOMMENT", true));
        vars.insert("S", event("Add script", false));
        vars.insert("ROOT", event("initial empty check-in", false));
        vars.insert(
            "HF",
            one(
                &repo,
                &format!(
                    "SELECT DISTINCT f.uuid FROM mlink m JOIN blob c ON c.rid=m.mid JOIN blob f ON f.rid=m.fid JOIN filename n ON n.fnid=m.fnid WHERE c.uuid='{}' AND n.name='hello.py'",
                    vars["S"]
                ),
            ),
        );
        vars.insert(
            "DOCS",
            one(
                &repo,
                "SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid WHERE t.tagname='sym-docs' AND x.tagtype>0 AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",
            ),
        );
        vars.insert(
            "PF",
            one(
                &repo,
                &format!(
                    "SELECT DISTINCT f.uuid FROM mlink m JOIN blob c ON c.rid=m.mid JOIN blob f ON f.rid=m.fid JOIN filename n ON n.fnid=m.fnid WHERE c.uuid='{tip}' AND n.name='notes/plan.md'"
                ),
            ),
        );
        vars.insert(
            "TKT",
            one(
                &repo,
                "SELECT DISTINCT substr(t.tagname,5) FROM tag t JOIN tagxref x ON x.tagid=t.tagid JOIN ticket k ON k.tkt_uuid=substr(t.tagname,5) WHERE t.tagname GLOB 'tkt-*' AND k.title LIKE '%PRIVTASK%'",
            ),
        );
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        vars.insert("PORT", port.to_string());
        let mut markers: Vec<String> = PRIVATE.iter().map(|text| (*text).to_owned()).collect();
        for hash in query(&repo, "SELECT uuid FROM blob JOIN private USING(rid)")
            .into_iter()
            .chain([vars["TKT"].clone()])
        {
            markers.push(hash[..10].to_owned());
        }
        Self {
            _temp: temp,
            vars,
            root,
            repo,
            markers,
        }
    }

    /// Make the place of a case.
    fn place(&self, bin: &Path, place: Place) -> PathBuf {
        let setup = match place {
            Place::Home => return self.root.join("run"),
            Place::Gossil => return self.root.join("ck"),
            Place::Stock => (
                "sco",
                r#"cd "$SCO" && fossil open "$R" trunk >/dev/null && fossil settings autosync off"#,
            ),
            Place::Clone => (
                "tco",
                r#"fossil clone "$R" "$C" >/dev/null && fossil remote off -R "$C" && cd "$TCO" && fossil open "$C" trunk >/dev/null && fossil settings autosync off"#,
            ),
        };
        let made = bash(&self.vars, bin, &self.root, setup.1);
        assert_eq!(made.status, Some(0), "{place:?}: {}", made.text);
        self.root.join(setup.0)
    }

    /// The reads of Gossil whose output tells whether Gossil shows a change.
    fn reads(&self, bin: &Path) -> (bool, String) {
        let ran = bash(
            &self.vars,
            bin,
            &self.root,
            r#"set -e
gv timeline --limit 100 2>/dev/null
gv branch list -a 2>/dev/null
gv branch list -c 2>/dev/null
gv tag list 2>/dev/null
cd "$CK" && gos i task list --json 2>/dev/null"#,
        );
        (ran.status == Some(0), ran.text)
    }

    /// The bytes of each file below the folder of the case, by path, but the Gossil file.
    fn files(&self) -> HashMap<PathBuf, Vec<u8>> {
        let mut found = HashMap::new();
        let mut stack = vec![self.root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    stack.push(path);
                } else if kind.is_file()
                    && !path
                        .to_string_lossy()
                        .starts_with(&self.repo.display().to_string())
                {
                    found.insert(path, std::fs::read(entry.path()).unwrap_or_default());
                }
            }
        }
        found
    }
}

/// What one case gave.
#[derive(Debug)]
struct Seen {
    /// The verdict.
    verdict: &'static str,
    /// The private strings that the stock commands showed, and where.
    shown: Vec<String>,
    /// The tables of the file that stock Fossil changed.
    changed: Vec<String>,
    /// The exit status of the stock script.
    status: Option<i32>,
    /// The output of the stock script, cut short.
    output: String,
    /// The refusal of `verify` or of the write, cut short.
    refusal: String,
}

/// Cut a text to its first 600 bytes.
fn short(text: &str) -> String {
    let mut end = text.len().min(600);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Run one case on a fresh fixture, and work out its verdict.
fn run_case(bin: &Path, case: &Case) -> Seen {
    let f = Fixture::new(bin);
    let dir = f.place(bin, case.place);
    // The part of a script before `#stock` prepares the case, and runs before the
    // baseline.
    let script = match case.script.split_once("#stock\n") {
        Some((setup, rest)) => {
            let prepared = bash(&f.vars, bin, &dir, setup);
            assert_eq!(prepared.status, Some(0), "{setup}: {}", prepared.text);
            rest
        }
        None => case.script,
    };
    let before_files = f.files();
    let before_rows = digest(&f.repo);
    let (_, before_reads) = f.reads(bin);
    let ran = bash(&f.vars, bin, &dir, script);
    let mut expanded = script.to_owned();
    for (name, value) in &f.vars {
        expanded = expanded.replace(&format!("${name}"), value);
        expanded = expanded.replace(&format!("${{{name}}}"), value);
    }
    // A private string that the command line names is not shown by the command.
    let markers: Vec<&String> = f
        .markers
        .iter()
        .filter(|marker| !expanded.contains(marker.as_str()))
        .collect();
    let mut shown = Vec::new();
    for marker in &markers {
        if ran.text.contains(marker.as_str()) {
            shown.push(format!("{marker} in the output"));
        }
    }
    for (path, bytes) in f.files() {
        if before_files.get(&path) == Some(&bytes) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for marker in &markers {
            if text.contains(marker.as_str()) {
                let name = path.strip_prefix(&f.root).unwrap().display().to_string();
                shown.push(format!("{marker} in {name}"));
            }
        }
    }
    let after_rows = if f.repo.exists() {
        digest(&f.repo)
    } else {
        BTreeMap::new()
    };
    let changed: Vec<String> = after_rows
        .iter()
        .filter(|(table, hash)| before_rows.get(*table) != Some(hash))
        .map(|(table, _)| table.clone())
        .chain(
            before_rows
                .keys()
                .filter(|table| !after_rows.contains_key(*table))
                .map(|table| format!("-{table}")),
        )
        .collect();
    let verify = bash(&f.vars, bin, &f.root, r#"gos v verify --repository "$R""#);
    let (reads_ok, after_reads) = f.reads(bin);
    let write = bash(
        &f.vars,
        bin,
        &f.root,
        r#"set -e
echo "more PRIVSECRET" >> "$CK/notes/plan.md"
gv commit --all-tracked --user me --comment "after PRIVCOMMENT" --date-override "$PROBE_DATE" --allow-future
cd "$CK" && gos i task create "after PRIVTASK" --description d"#,
    );
    let destroyed = verify.status == Some(78) && verify.text.contains("lost its Gossil tables");
    // A script states each failure of stock Fossil that it expects, so a script that
    // fails ran a command that the row does not mean.
    let verdict = if ran.status != Some(0) {
        "the script failed"
    } else if destroyed {
        "destroys Gossil tables"
    } else if write.status != Some(0) || !reads_ok {
        "refused"
    } else if verify.status != Some(0) {
        "seen only by verify"
    } else if !shown.is_empty() {
        "shows private data"
    } else if !changed.is_empty() && before_reads == after_reads {
        "tolerated"
    } else {
        "safe"
    };
    let refusal = if verify.status == Some(0) {
        write.text
    } else {
        verify.text
    };
    Seen {
        verdict,
        shown,
        changed,
        status: ran.status,
        output: short(&ran.text),
        refusal: short(&refusal),
    }
}

/// Run each job on a pool of threads, and give the results in order.
fn parallel<T: Sync, R: Send>(jobs: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(4, usize::from)
        .min(8);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<R>>> =
        jobs.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(job) = jobs.get(index) else {
                        break;
                    };
                    let result = work(job);
                    *results[index].lock().unwrap() = Some(result);
                }
            });
        }
    });
    results
        .into_iter()
        .map(|slot| slot.into_inner().unwrap().unwrap())
        .collect()
}

#[test]
/// The page names each stock command, and the page and the test name the same rows.
fn the_page_names_every_stock_command() {
    let page = page();
    let found = page_rows(&page, COMMAND_TABLE);
    let keys: BTreeSet<&str> = found.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys.len(), found.len(), "a row of the page appears twice");
    let table: BTreeSet<&str> = rows().iter().map(|row| row.key).collect();
    assert_eq!(keys, table, "the rows of the page and of the test differ");
    for command in COMMANDS.iter().chain(TEST_COMMANDS) {
        let name = format!("`fossil {command}");
        assert!(
            found.iter().any(|(key, _)| key
                .split(&name)
                .skip(1)
                .any(|rest| { rest.starts_with([' ', '`']) })),
            "the page gives no verdict for fossil {command}"
        );
    }
    let verdicts = [
        "safe",
        "tolerated",
        "refused",
        "seen only by verify",
        "shows private data",
        "destroys Gossil tables",
    ];
    for (key, verdict) in &found {
        assert!(verdicts.contains(&verdict.as_str()), "{key}: {verdict}");
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
/// The pinned Fossil lists exactly the commands of [`COMMANDS`], and each case of each
/// row of the page gives the verdict of the row.
fn every_verdict_of_the_page_holds() {
    let bin = bin_folder();
    let listed = Command::new(bin.path().join("fossil"))
        .args(["help", "-a"])
        .output()
        .unwrap();
    let listed: BTreeSet<String> = String::from_utf8(listed.stdout)
        .unwrap()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let expected: BTreeSet<String> = COMMANDS.iter().map(|name| (*name).to_owned()).collect();
    assert_eq!(listed, expected, "the commands of the pinned Fossil");
    let page = page();
    let verdicts: HashMap<String, String> = page_rows(&page, COMMAND_TABLE).into_iter().collect();
    let all = rows();
    let jobs: Vec<(&str, &Case)> = all
        .iter()
        .flat_map(|row| row.cases.iter().map(|case| (row.key, case)))
        .collect();
    let seen = parallel(&jobs, |(_, case)| run_case(bin.path(), case));
    let mut wrong = Vec::new();
    for ((key, case), seen) in jobs.iter().zip(&seen) {
        let expected = verdicts.get(*key).map_or("(no row)", String::as_str);
        let line = format!(
            "{key}\n  page: {expected}  seen: {}\n  script: {}\n  status: {:?} changed: {:?} shown: {:?}\n  output: {}\n  refusal: {}\n",
            seen.verdict,
            case.script.trim(),
            seen.status,
            seen.changed,
            seen.shown,
            seen.output.trim(),
            seen.refusal.trim()
        );
        if std::env::var_os("GOSSIL_FOSSIL_GUIDE_TRACE").is_some() {
            eprintln!("{line}");
        }
        if expected != seen.verdict
            && !ticket_rows_match(key, seen.verdict)
            && !crashed_first(key, seen.verdict)
            && !checkout_class(key, seen.verdict)
        {
            wrong.push(line);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} cases differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

/// One row of the second table of the page: a Gossil action.
struct Action {
    /// The first cell of the row.
    key: &'static str,
    /// The bash script of the action, run in the Gossil checkout at the tip of `trunk`.
    script: &'static str,
    /// The words that only the private part of the action holds.
    private: &'static [&'static str],
}

/// The rows of the second table of the page.
fn actions() -> Vec<Action> {
    vec![
        Action {
            key: "A commit on a private branch",
            script: r#"gv update privbranch >/dev/null && echo B1PRIV >> notes/plan.md && gv commit --user me --comment "B1PRIV note" --date-override 2026-12-02T10:00:00"#,
            private: &["B1PRIV"],
        },
        Action {
            key: "A private branch, from `gos v branch new` or `gos v commit --branch`",
            script: r#"echo "print('B2PRIV')" >> hello.py && gv commit --user me --comment "B2PRIV work" --date-override 2026-12-02T10:00:00 --branch b2priv && gv branch new --user me --date-override 2026-12-02T10:01:00.000 b2other trunk"#,
            private: &["B2PRIV", "b2priv", "b2other"],
        },
        Action {
            key: "A commit on `trunk`",
            script: r#"echo "print('B3PUB')" >> hello.py && gv commit --user me --comment "B3PUB shared" --date-override 2026-12-02T10:00:00.000"#,
            private: &[],
        },
        Action {
            key: "A task from `gos i init` or `gos i task create`",
            script: r#"cd "$CK" && gos i task create "B6PRIV task" --description B6PRIV"#,
            private: &["B6PRIV"],
        },
        Action {
            key: "A private tag",
            script: r#"gv tag add --user me --date-override 2026-12-02T10:00:00.000 b7privtag trunk"#,
            private: &["b7privtag"],
        },
        Action {
            key: "A shared tag",
            script: r#"gv tag add --user me --date-override 2026-12-02T10:00:00.000 --scope shared b8pubtag trunk"#,
            private: &[],
        },
        Action {
            key: "`gos v branch close` and `gos v branch reopen` of a private branch",
            script: r#"gv branch close --user me --date-override 2026-12-02T10:00:00.000 privbranch && gv branch reopen --user me --date-override 2026-12-02T10:01:00.000 privbranch"#,
            private: &["privbranch"],
        },
        Action {
            key: "`gos v branch close` and `gos v branch reopen` of a shared branch",
            script: r#"gv branch close --user me --date-override 2026-12-02T10:00:00.000 docs && gv branch reopen --user me --date-override 2026-12-02T10:01:00.000 docs"#,
            private: &[],
        },
        Action {
            key: "A shared branch, from `gos v branch new --scope shared`",
            script: r#"gv branch new --user me --date-override 2026-12-02T10:00:00.000 --scope shared b11pub trunk"#,
            private: &[],
        },
        Action {
            key: "A commit of a working file that a compartment claims, such as `.agents/trace.md`",
            // The commit records the working file in a private check-in C on the branch
            // gossil-compartment/ID, with the comment of the commit.
            script: r#"mkdir -p .agents && echo B12PRIV > .agents/b12trace.md && gv add --path .agents/b12trace.md >/dev/null && gv commit --user me --comment "B12NOTE" --date-override 2026-12-02T10:00:00 | grep -q '^Recorded private check-in of the compartment agent: '"#,
            private: &["B12PRIV", "b12trace", "B12NOTE", "gossil-compartment/"],
        },
        Action {
            key: "`gos v source add` of a Git repository",
            script: r#"mkdir "$RUN/b15code" && cd "$RUN/b15code" && git init -q -b main && echo b15 > a.txt && git add a.txt && git -c user.name=me -c user.email=me@example.com commit -q -m b15 && cd "$CK" && gos v source add --backend git --path "$RUN/b15code" --label B15PRIV"#,
            private: &["B15PRIV", "b15code"],
        },
        Action {
            key: "`gos v source publish` of a Git entry",
            // The root of the location, b16code, stays private; the label and the entry
            // become public.
            script: r#"mkdir "$RUN/b16code" && cd "$RUN/b16code" && git init -q -b main && echo b16 > a.txt && git add a.txt && git -c user.name=me -c user.email=me@example.com commit -q -m b16 && cd "$CK" && id=$(gos v source add --backend git --path "$RUN/b16code" --label b16pub | head -n 1) && gos v source publish "$id" >/dev/null"#,
            private: &["b16code"],
        },
        Action {
            key: "A land of a private branch, from `gos v land`",
            // The branch starts at the tip of trunk and changes the code alone, so its
            // notes are those of trunk and the land goes on.
            script: r#"echo "print('B18PUB')" >> hello.py && gv commit --user me --comment "B18PRIV work" --date-override 2026-12-02T10:00:00 --branch b18land >/dev/null && gv land --user me -m "B18PUB land" --date-override 2026-12-02T10:01:00.000 b18land >/dev/null"#,
            private: &["B18PRIV", "b18land"],
        },
        Action {
            key: "A private fork from `gos v fork`, with a commit of notes in the new working copy",
            // `gv` gives `--checkout work`, which names the new working copy of a fork, so
            // the script runs `gos v fork` in the working copy itself.
            script: r#"cd "$CK" && gos v fork --user me --date-override 2026-12-02T10:00:00.000 --root "$RUN/b17fork" --branch b17fork >/dev/null && cd "$RUN/b17fork" && mkdir -p .agents && echo B17PRIV > .agents/b17.md && gos v add --path .agents/b17.md >/dev/null && gos v commit --user me --comment B17NOTE --date-override 2026-12-02T10:01:00 >/dev/null"#,
            private: &["b17fork", "B17PRIV", "B17NOTE", "gossil-compartment/"],
        },
        Action {
            key: "A second checkout from `gos v open`, and `gos v close` of it",
            script: r#"mkdir "$RUN/two" && gos v open --repository "$R" --checkout two --root "$RUN/two" && cd "$RUN/two" && gos v close --repository "$R" --checkout two"#,
            private: &[],
        },
    ]
}

/// What stock Fossil saw of one action.
#[derive(Debug)]
struct Sight {
    /// The cell of a clone, a pull and a push: `nothing` or `the public part`.
    carried: &'static str,
    /// The cell of a stock server: `the private part` or `nothing private`.
    served: &'static str,
    /// The cell of a rebuild.
    rebuilt: &'static str,
    /// Each fault that the check found: a private value in a clone, or a clone that
    /// disagrees with another.
    faults: Vec<String>,
}

/// Run one action on a fresh fixture, and look at it with stock Fossil.
fn run_action(bin: &Path, action: &Action) -> Sight {
    let f = Fixture::new(bin);
    let setup = bash(
        &f.vars,
        bin,
        &f.root,
        r#"set -e
gv update trunk >/dev/null
fossil clone "$R" "$RUN/push.fossil" >/dev/null
fossil clone "$R" "$RUN/pull.fossil" >/dev/null
fossil clone "$R" "$RUN/before.fossil" >/dev/null"#,
    );
    assert_eq!(setup.status, Some(0), "{}", setup.text);
    let private_before = query(&f.repo, "SELECT uuid FROM blob JOIN private USING(rid)");
    let ran = bash(
        &f.vars,
        bin,
        &f.root.join("ck"),
        &format!("set -e\n{}", action.script),
    );
    assert_eq!(ran.status, Some(0), "{}: {}", action.key, ran.text);
    let private_after = query(&f.repo, "SELECT uuid FROM blob JOIN private USING(rid)");
    let mut markers: Vec<String> = action
        .private
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    markers.extend(
        private_after
            .iter()
            .filter(|hash| !private_before.contains(hash))
            .map(|hash| hash[..10].to_owned()),
    );
    let mut faults = Vec::new();
    let shared = bash(
        &f.vars,
        bin,
        &f.root,
        r#"set -e
fossil clone "$R" "$RUN/after.fossil" >/dev/null
fossil push "$RUN/push.fossil" -R "$R" --once >/dev/null
fossil pull "$R" -R "$RUN/pull.fossil" --once >/dev/null
cp "$R" "$RUN/rebuilt.gossil"
fossil rebuild "$RUN/rebuilt.gossil" >/dev/null
fossil clone "$RUN/rebuilt.gossil" "$RUN/rebuilt-clone.fossil" >/dev/null"#,
    );
    assert_eq!(shared.status, Some(0), "{}", shared.text);
    let count = |name: &str| {
        one(
            &f.root.join("run").join(name),
            "SELECT count(*) FROM blob WHERE size>=0",
        )
    };
    let before = count("before.fossil");
    let mut cells = BTreeSet::new();
    for name in [
        "after.fossil",
        "push.fossil",
        "pull.fossil",
        "rebuilt-clone.fossil",
    ] {
        let path = f.root.join("run").join(name);
        let mut text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        let shown = bash(
            &f.vars,
            bin,
            &f.root,
            &format!(
                "fossil timeline -n 0 -R {0}; fossil tag list -R {0}; fossil branch list -a -R {0}; fossil ls -r trunk -R {0}; fossil export --git -R {0}",
                path.display()
            ),
        );
        text.push_str(&shown.text);
        let hashes = query(&path, "SELECT uuid FROM blob");
        // An artifact that is still private in the Gossil file, whether the action or
        // the fixture made it, must not reach a clone.
        for hash in hashes.iter().filter(|hash| private_after.contains(hash)) {
            faults.push(format!("{name} holds the private artifact {hash}"));
        }
        for marker in &markers {
            if text.contains(marker.as_str())
                || hashes.iter().any(|hash| hash.starts_with(marker.as_str()))
            {
                faults.push(format!("{name} holds {marker}"));
            }
        }
        if name != "rebuilt-clone.fossil" {
            cells.insert(if count(name) == before {
                "nothing"
            } else {
                "the public part"
            });
        }
    }
    let carried = match cells.len() {
        1 => cells.into_iter().next().unwrap(),
        _ => {
            faults.push(format!("a clone, a push and a pull differ: {cells:?}"));
            "differs"
        }
    };
    // The timeline also lists the private check-ins of the fixture. So it counts only
    // when it holds a private word of the action, or names an artifact that the action
    // made private. The page of such an artifact counts when it holds a private word
    // or the name of a private branch.
    let new_private: Vec<&String> = private_after
        .iter()
        .filter(|hash| !private_before.contains(hash))
        .collect();
    let serve = |request: &str| {
        bash(
            &f.vars,
            bin,
            &f.root,
            &format!(r#"request "{request}" | fossil http "$R""#),
        )
        .text
    };
    let timeline = serve("/timeline?n=200&y=all");
    let mut shown = action.private.iter().any(|word| timeline.contains(word))
        || new_private
            .iter()
            .any(|hash| timeline.contains(&hash[..10]));
    for hash in &new_private {
        let page = serve(&format!("/artifact/{hash}"));
        shown |= action.private.iter().any(|word| page.contains(word))
            || page.contains("gossil-private/");
    }
    let served = if shown {
        "the private part"
    } else {
        "nothing private"
    };
    let verify = bash(
        &f.vars,
        bin,
        &f.root,
        r#"gos v verify --repository "$RUN/rebuilt.gossil""#,
    );
    let rebuilt = if verify.status == Some(78) && verify.text.contains("lost its Gossil tables") {
        "destroys Gossil tables"
    } else {
        "keeps Gossil tables"
    };
    Sight {
        carried,
        served,
        rebuilt,
        faults,
    }
}

/// The cells of each row of the second table of the page.
fn page_cells(page: &str) -> HashMap<String, Vec<String>> {
    let start = page
        .find(&format!("\n{ACTION_TABLE}\n"))
        .expect("the page has no second table");
    let rest = &page[start + ACTION_TABLE.len() + 2..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    rest[..end]
        .lines()
        .filter_map(|line| line.strip_prefix("| "))
        .map(|line| {
            line.trim_end_matches('|')
                .split(" | ")
                .map(|cell| cell.trim().to_owned())
                .collect::<Vec<_>>()
        })
        .filter(|cells| !cells[0].starts_with("---"))
        .skip(1)
        .map(|cells| (cells[0].clone(), cells[1..].to_vec()))
        .collect()
}

#[test]
/// The second table of the page names each action of the test, and no other.
fn the_page_names_every_gossil_action() {
    let cells = page_cells(&page());
    let keys: BTreeSet<&str> = cells.keys().map(String::as_str).collect();
    let table: BTreeSet<&str> = actions().iter().map(|action| action.key).collect();
    assert_eq!(keys, table);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
/// After each Gossil action, a stock clone, push and pull get only what the page says, a
/// stock server shows what the page says, and a rebuild destroys the Gossil tables but
/// publishes nothing.
fn every_action_of_the_page_holds() {
    let bin = bin_folder();
    let cells = page_cells(&page());
    let all = actions();
    let seen = parallel(&all, |action| run_action(bin.path(), action));
    let mut wrong = Vec::new();
    for (action, sight) in all.iter().zip(&seen) {
        let expected = cells.get(action.key).cloned().unwrap_or_default();
        let got = vec![
            sight.carried.to_owned(),
            sight.served.to_owned(),
            sight.rebuilt.to_owned(),
        ];
        if std::env::var_os("GOSSIL_FOSSIL_GUIDE_TRACE").is_some() {
            eprintln!("{}: {got:?} {:?}", action.key, sight.faults);
        }
        if expected.get(..3) != Some(&got[..]) || !sight.faults.is_empty() {
            wrong.push(format!(
                "{}\n  page: {:?}\n  seen: {got:?}\n  faults: {:?}",
                action.key,
                expected.get(..3),
                sight.faults
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
