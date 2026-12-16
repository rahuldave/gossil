//! Check `gos v purge files` on a path of a compartment, through fresh processes.
//!
//! Each case writes a marker of 32 random bytes into versions of `.claude/notes.md`,
//! which the compartment `agent` of `gos i init` claims, so each commit records them in a
//! check-in C on the private branch `gossil-compartment/ID`. The working copies lie over
//! Git worktrees, since only there a compartment keeps that one branch. In Gossil alone
//! this build refuses the purge of a path of a compartment with exit 69. The purge removes
//! the bytes from each C and keeps each C and its hash. The cases cover the selection of
//! the part, each state of a working copy that shows the path, the saved state of undo,
//! the wipe, and, in the ignored tests, stock Fossil. Run those with `just purge-oracle`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The working file of the compartment `agent` that holds the marker.
const NOTES: &str = ".claude/notes.md";

/// A fixture home with a repository, the working copy `one` and the compartment `agent`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no working copy holds.
    home: PathBuf,
    /// The root of the working copy `one`.
    one: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The marker of 32 random bytes.
    marker: Vec<u8>,
}

/// Require a successful exit, and give the standard output.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Require exit status 1, and give the standard error.
fn refused(output: Output) -> String {
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Read 32 random bytes.
fn random_marker() -> Vec<u8> {
    use std::io::Read;
    let mut marker = vec![0; 32];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut marker)
        .unwrap();
    marker
}

/// Run SQL statements on the SQLite file, as a stock edit would.
fn execute(repo: &Path, sql: &str) {
    let (repo, sql) = (repo.to_path_buf(), sql.to_owned());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch(&sql).await.unwrap();
        });
}

/// Read the rows of one query, each cell as text, and blobs in hex.
fn rows(repo: &Path, query: &str) -> Vec<Vec<String>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(query, ()).await.unwrap();
            let mut all = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                let mut cells = Vec::new();
                for index in 0..row.column_count() {
                    cells.push(match row.get_value(index).unwrap() {
                        libsql::Value::Null => "NULL".to_owned(),
                        libsql::Value::Integer(value) => value.to_string(),
                        libsql::Value::Real(value) => value.to_string(),
                        libsql::Value::Text(value) => value,
                        libsql::Value::Blob(value) => {
                            value.iter().map(|b| format!("{b:02x}")).collect()
                        }
                    });
                }
                all.push(cells);
            }
            all
        })
}

/// Give the path of the SQLite file with a suffix, such as `-wal`.
fn beside(repo: &Path, suffix: &str) -> PathBuf {
    let mut name = repo.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Count the needles in one file, or 0 when the file is missing. A child process reads
/// the file, so this process closes no descriptor of it and drops no lock.
fn found_in(path: &Path, needles: &[Vec<u8>]) -> usize {
    if !path.exists() {
        return 0;
    }
    let bytes = Command::new("cat").arg(path).output().unwrap().stdout;
    needles
        .iter()
        .map(|needle| {
            bytes
                .windows(needle.len())
                .filter(|window| window == needle)
                .count()
        })
        .sum()
}

/// Count the needles in the SQLite file, its WAL and its shared-memory file.
fn found(repo: &Path, needles: &[Vec<u8>]) -> usize {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| found_in(&beside(repo, suffix), needles))
        .sum()
}

/// Write a working file, with its folders.
fn write(root: &Path, path: &str, bytes: &[u8]) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Run `git` in a folder, with a fixed author and no configuration of the user.
fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env("HOME", dir)
        .output()
        .expect("not-run: no git executable on PATH");
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// Make a folder a Git worktree with one commit of the file `README`, unless it is one.
fn git_worktree(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    if dir.join(".git").exists() {
        return;
    }
    git(dir, &["init", "-q"]);
    std::fs::write(dir.join(".git/info/exclude"), ".gossil/\n.claude/\n").unwrap();
    std::fs::write(dir.join("README"), "r\n").unwrap();
    git(dir, &["add", "README"]);
    git(dir, &["commit", "-q", "-m", "one"]);
}

/// Give the hash at the end of the first line of a commit that names a C.
fn c_of(out: &str) -> String {
    out.lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment"))
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned()
}

impl Fixture {
    /// Make the SQLite file, open `one` over a Git worktree and run `gos i init` there.
    /// Beside Git a compartment keeps its one branch, whose paths a purge removes.
    fn new() -> Self {
        let fixture = Self::bare();
        git_worktree(&fixture.one);
        fixture.open("one");
        ok(fixture.run(&fixture.one, &["i", "init"]));
        fixture
    }

    /// Make the SQLite file, open `one` in Gossil alone and run `gos i init` there.
    fn alone() -> Self {
        let fixture = Self::bare();
        fixture.open("one");
        ok(fixture.run(&fixture.one, &["i", "init"]));
        fixture
    }

    /// Make the SQLite file, with no working copy.
    fn bare() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let fixture = Self {
            _temp: temp,
            one: home.join("one"),
            repo: home.join("repo.gossil"),
            home,
            marker: random_marker(),
        };
        let repo = fixture.repo.to_str().unwrap().to_owned();
        ok(fixture.run(&fixture.home, &["v", "init", &repo]));
        fixture
    }

    /// Open a new working copy at `home/NAME`, over a Git worktree when `one` lies over
    /// one, and give its root.
    fn open(&self, name: &str) -> PathBuf {
        let root = self.home.join(name);
        std::fs::create_dir_all(&root).unwrap();
        if self.one.join(".git").exists() {
            git_worktree(&root);
        }
        ok(self.run(
            &self.home,
            &[
                "v",
                "open",
                "--repository",
                self.repo.to_str().unwrap(),
                "--checkout",
                name,
                "--root",
                root.to_str().unwrap(),
            ],
        ));
        root
    }

    /// Run `gos` in a folder, with a clean environment and the user `tester`.
    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
        for (key, _) in std::env::vars_os() {
            if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    }

    /// Run `gos v ARGS` in the root of `one`.
    fn one(&self, args: &[&str]) -> Output {
        let mut all = vec!["v"];
        all.extend_from_slice(args);
        self.run(&self.one, &all)
    }

    /// Run `gos v ARGS` in a root.
    fn at(&self, root: &Path, args: &[&str]) -> Output {
        let mut all = vec!["v"];
        all.extend_from_slice(args);
        self.run(root, &all)
    }

    /// Give the bytes of version `n` of the notes.
    fn notes(&self, n: u8) -> Vec<u8> {
        let mut bytes = format!("notes version {n}\n").into_bytes();
        bytes.extend_from_slice(&self.marker);
        bytes.extend_from_slice(b"\nend\n");
        bytes
    }

    /// Commit `n` versions of the notes beside `.claude/keep.md` in `agent`, and give the
    /// hash of each C.
    fn versions(&self, n: u8) -> Vec<String> {
        write(&self.one, ".claude/keep.md", b"keep\n");
        let mut commits = Vec::new();
        for version in 1..=n {
            write(&self.one, NOTES, &self.notes(version));
            if version == 1 {
                ok(self.one(&["add", "--path", ".claude"]));
            }
            commits.push(c_of(&ok(self.one(&[
                "commit",
                "-m",
                &format!("v{version}"),
            ]))));
        }
        commits
    }

    /// Remove the notes from the tip of `agent` with `rm`, a delete and a commit.
    fn remove_from_tip(&self) -> String {
        ok(self.one(&["rm", "--path", NOTES]));
        std::fs::remove_file(self.one.join(NOTES)).unwrap();
        c_of(&ok(self.one(&["commit", "-m", "gone"])))
    }

    /// Give the marker and 32 bytes from the middle of each stored blob of the notes.
    fn needles(&self) -> Vec<Vec<u8>> {
        let mut needles = vec![self.marker.clone()];
        for row in rows(
            &self.repo,
            &format!(
                "SELECT b.content FROM blob b WHERE b.rid IN (SELECT fid FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='{NOTES}')"
            ),
        ) {
            let bytes: Vec<u8> = (0..row[0].len() / 2)
                .map(|i| u8::from_str_radix(&row[0][2 * i..2 * i + 2], 16).unwrap())
                .collect();
            if bytes.len() >= 32 {
                let start = (bytes.len() - 32) / 2;
                needles.push(bytes[start..start + 32].to_vec());
            }
        }
        needles
    }

    /// Give the hash of each check-in, in RID order.
    fn checkins(&self) -> Vec<Vec<String>> {
        rows(
            &self.repo,
            "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' ORDER BY b.rid",
        )
    }

    /// Give the rows that a refused purge must leave as they were.
    fn state(&self) -> Vec<Vec<String>> {
        rows(
            &self.repo,
            "SELECT 'blob',count(*) FROM blob UNION ALL SELECT 'shun',count(*) FROM shun UNION ALL SELECT 'purged',count(*) FROM g_purged UNION ALL SELECT 'config',count(*) FROM config WHERE name='gossil-purge-unwiped'",
        )
    }

    /// Require that `gos v verify` passes.
    fn verify(&self) {
        ok(self.run(
            &self.home,
            &["v", "verify", "--repository", self.repo.to_str().unwrap()],
        ));
    }

    /// Purge the notes with `--yes` from `one`.
    fn purge(&self, extra: &[&str]) -> Output {
        let mut args = vec!["purge", "files", NOTES, "--yes"];
        args.extend_from_slice(extra);
        self.one(&args)
    }
}

/// In Gossil alone a compartment follows the branches of the code, and this build refuses
/// the purge of its path with exit 69, before any write.
#[test]
fn a_purge_of_a_path_of_a_compartment_is_refused_in_gossil_alone() {
    let f = Fixture::alone();
    f.versions(1);
    f.remove_from_tip();
    let state = f.state();
    let out = f.purge(&[]);
    assert_eq!(out.status.code(), Some(69), "{out:?}");
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains(
            "does not purge a path of a compartment that follows the branches of the code"
        ) && error.contains("nothing was removed"),
        "{error}"
    );
    assert_eq!(f.state(), state);
    assert!(found(&f.repo, std::slice::from_ref(&f.marker)) > 0);
    f.verify();
}

/// In Gossil alone, make a private branch `B` of the code whose first commit holds `n/p.md`
/// with the marker, then a compartment `notes` of `n/*` whose C on `B` holds `n/p.md` with
/// other bytes. Give the fixture and the hash of that C.
fn code_and_notes_share_a_path() -> (Fixture, String) {
    let f = Fixture::bare();
    f.open("one");
    let mut secret = b"secret ".to_vec();
    secret.extend_from_slice(&f.marker);
    write(&f.one, "n/p.md", &secret);
    write(&f.one, "a.txt", b"a\n");
    ok(f.one(&["add", "--path", "n/p.md", "--path", "a.txt"]));
    ok(f.one(&["commit", "-m", "priv", "--branch", "B"]));
    ok(f.run(&f.one, &["i", "init"]));
    ok(f.one(&["compartment", "new", "notes", "--path", "n/*"]));
    ok(f.one(&["rm", "--path", "n/p.md"]));
    write(&f.one, "a.txt", b"b\n");
    ok(f.one(&["commit", "-m", "drop"]));
    write(&f.one, "n/p.md", b"harmless\n");
    ok(f.one(&["add", "--path", "n/p.md"]));
    let c = c_of(&ok(f.one(&["commit", "-m", "notes"])));
    (f, c)
}

/// In Gossil alone, `purge files --branch B` and `--compartment main` take the code alone:
/// they remove the code versions of a path and keep the C of a compartment on `B` that
/// holds the same path. A selection that covers the compartment, and the plain form, whose
/// path two parts name, still refuse with exit 69 before any write.
#[test]
fn a_purge_of_the_code_keeps_the_c_of_a_compartment_that_names_the_path() {
    for option in [&["--branch", "B"][..], &["--compartment", "main"][..]] {
        let (f, c) = code_and_notes_share_a_path();
        let state = f.state();
        for covered in [&[][..], &["--compartment", "notes"][..]] {
            let mut args = vec!["purge", "files", "n/p.md", "--yes"];
            args.extend_from_slice(covered);
            let out = f.one(&args);
            assert_eq!(out.status.code(), Some(69), "{covered:?} {out:?}");
            let error = String::from_utf8_lossy(&out.stderr);
            assert!(
                error.contains(
                    "does not purge a path of a compartment that follows the branches of the code"
                ),
                "{error}"
            );
            assert_eq!(f.state(), state);
        }
        assert!(found(&f.repo, std::slice::from_ref(&f.marker)) > 0);
        let mut args = vec!["purge", "files", "n/p.md", "--yes"];
        args.extend_from_slice(option);
        let out = ok(f.one(&args));
        assert!(out.contains("removed 1 versions"), "{option:?} {out}");
        assert_eq!(
            found(&f.repo, std::slice::from_ref(&f.marker)),
            0,
            "{option:?}"
        );
        assert_eq!(
            ok(f.one(&[
                "cat",
                "-r",
                &c,
                "--compartment",
                "notes",
                "--path",
                "n/p.md"
            ])),
            "harmless\n"
        );
        f.verify();
    }
}

/// The purge removes every version of a path of a compartment from each C that holds it.
/// Each C keeps its hash, no marker is left in the SQLite file, its WAL or its
/// shared-memory file after the wipe, and `verify` passes. The plan names the
/// compartment, a plan changes nothing, `cat` names the purge, `purge list` lists each
/// version, and each `mlink` row of the path names no artifact. A new working copy shows
/// the tip, and an update to an older C refuses.
#[test]
fn a_purge_removes_every_version_from_the_check_ins_of_a_compartment() {
    let f = Fixture::new();
    let commits = f.versions(3);
    f.remove_from_tip();
    let needles = f.needles();
    assert!(needles.len() >= 2);
    let before = f.checkins();
    let state = f.state();
    let plan = refused(f.one(&["purge", "files", NOTES]));
    assert!(plan.contains("run it again with --yes"), "{plan}");
    let dry = ok(f.one(&["purge", "files", NOTES, "--dry-run"]));
    assert!(
        dry.starts_with(&format!(
            "purge {NOTES}: would remove 3 versions from 3 private commits of the compartment agent, which keep their hashes\n"
        )),
        "{dry}"
    );
    for commit in &commits {
        assert!(dry.contains(&format!("  commit  {commit}\n")), "{dry}");
    }
    assert_eq!(f.state(), state);
    let done = ok(f.purge(&[]));
    assert!(
        done.starts_with(&format!(
            "purge {NOTES}: removed 3 versions from 3 private commits of the compartment agent"
        )),
        "{done}"
    );
    assert_eq!(f.checkins(), before);
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
    let tombstone = refused(f.one(&["cat", "-r", &commits[0], "--path", NOTES]));
    assert!(
        tombstone.starts_with(&format!("{NOTES}: purged on ")),
        "{tombstone}"
    );
    assert_eq!(
        ok(f.one(&["cat", "-r", &commits[0], "--path", ".claude/keep.md"])),
        "keep\n"
    );
    let listed = ok(f.one(&["purge", "list"]));
    assert_eq!(listed.lines().count(), 3, "{listed}");
    assert!(listed.lines().all(|line| line.ends_with(NOTES)), "{listed}");
    assert!(
        rows(
            &f.repo,
            &format!(
                "SELECT 1 FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='{NOTES}' AND m.fid<>0"
            )
        )
        .is_empty()
    );
    let two = f.open("two");
    assert!(!two.join(NOTES).exists());
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/keep.md")).unwrap(),
        "keep\n"
    );
    let moved = refused(f.at(&two, &["update", "--compartment", "agent", &commits[0]]));
    assert!(moved.contains("which gos v purge removed"), "{moved}");
    // The same bytes are refused again.
    write(&f.one, NOTES, &f.notes(2));
    ok(f.one(&["add", "--path", NOTES]));
    let again = refused(f.one(&["commit", "-m", "again"]));
    assert!(again.contains("gos v purge"), "{again}");
    f.verify();
}

/// A purge refuses, and changes nothing, while the tip of the compartment holds the path.
/// The refusal names the compartment and the commit of that compartment.
#[test]
fn the_tip_of_the_compartment_that_holds_the_path_refuses() {
    let f = Fixture::new();
    f.versions(2);
    let state = f.state();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains("of the compartment agent still holds .claude/notes.md")
            && refusal.contains("gos v commit --compartment agent"),
        "{refusal}"
    );
    assert_eq!(f.state(), state);
}

/// A second working copy behind the tip blocks the purge, clean, with an edit or with a
/// removal of the path. `gos v update` there takes the tip in and deletes the working
/// file, and the purge then runs. An edit or a removal makes the update refuse until a
/// revert.
#[test]
fn a_working_copy_behind_the_tip_blocks_until_it_updates() {
    for case in ["clean", "edited", "removed"] {
        let f = Fixture::new();
        f.versions(2);
        let two = f.open("two");
        assert!(two.join(NOTES).exists());
        f.remove_from_tip();
        match case {
            "edited" => write(&two, NOTES, b"edited\n"),
            "removed" => {
                ok(f.at(&two, &["rm", "--path", NOTES]));
            }
            _ => (),
        }
        let state = f.state();
        let refusal = refused(f.purge(&[]));
        assert!(
            refusal.contains(&format!(
                "the working copy two: run gos v update --compartment agent in {}",
                two.display()
            )),
            "{case}: {refusal}"
        );
        assert_eq!(f.state(), state, "{case}");
        // The take-in refuses an edit or a removal of a working file that the tip
        // changed too, until a revert of it.
        if case != "clean" {
            refused(f.at(&two, &["update", "--compartment", "agent"]));
            ok(f.at(&two, &["revert", "--path", NOTES]));
        }
        ok(f.at(&two, &["update", "--compartment", "agent"]));
        assert!(!two.join(NOTES).exists(), "{case}");
        ok(f.purge(&[]));
        f.verify();
        ok(f.at(&two, &["status"]));
    }
}

/// A working copy behind the tip with an edit of a working file that the tip changed too:
/// the advice says to copy the edit out before the revert, because the update replaces the
/// saved state of the revert. Following it keeps the edit.
#[test]
fn the_advice_keeps_an_edit_that_the_tip_changed_too() {
    let f = Fixture::new();
    f.versions(1);
    let two = f.open("two");
    write(&f.one, ".claude/keep.md", b"keep v2\n");
    ok(f.one(&["commit", "-m", "keep v2"]));
    f.remove_from_tip();
    write(&two, ".claude/keep.md", b"my edit of keep\n");
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy two: run gos v update --compartment agent in {}; when it refuses an edit of a working file that the tip changed too, copy each such edit out of the working copy before you revert it, because that update replaces the saved state of the revert",
            two.display()
        )),
        "{refusal}"
    );
    refused(f.at(&two, &["update", "--compartment", "agent"]));
    let edit = std::fs::read(two.join(".claude/keep.md")).unwrap();
    ok(f.at(&two, &["revert", "--path", ".claude/keep.md"]));
    ok(f.at(&two, &["update", "--compartment", "agent"]));
    ok(f.purge(&[]));
    write(&two, ".claude/keep.md", &edit);
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/keep.md")).unwrap(),
        "my edit of keep\n"
    );
    f.verify();
}

/// A working copy behind the tip with a saved undo state, from a revert, names that state:
/// the update that the refusal asks for replaces it. An undo first brings the edit back.
#[test]
fn the_advice_names_a_saved_undo_state_that_the_update_replaces() {
    let f = Fixture::new();
    f.versions(2);
    let two = f.open("two");
    write(&two, ".claude/draft.md", b"two hours of work\n");
    ok(f.at(&two, &["add", "--path", ".claude/draft.md"]));
    ok(f.at(&two, &["revert", "--path", ".claude/draft.md"]));
    f.remove_from_tip();
    let state = f.state();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy two: run gos v update --compartment agent in {}",
            two.display()
        )) && refusal.contains(&format!(
            "; that working copy has a saved undo state, which the update replaces, so first run gos v undo in {} if you want that state back",
            two.display()
        )),
        "{refusal}"
    );
    assert_eq!(f.state(), state);
    ok(f.at(&two, &["undo"]));
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/draft.md")).unwrap(),
        "two hours of work\n"
    );
}

/// A working copy that keeps the compartment at an older C, because the tip holds a path
/// that it tracks as code, blocks the purge. The refusal gives that reason, since an
/// update would not move the compartment there. After a close of that working copy, the
/// purge runs.
#[test]
fn a_held_working_copy_names_the_reason() {
    let f = Fixture::alone();
    write(&f.one, "notes/x.md", b"code\n");
    ok(f.one(&["add", "--path", "notes/x.md"]));
    ok(f.one(&["commit", "-m", "code"]));
    // The root of one becomes a Git worktree only now, since Git holds the code there.
    git_worktree(&f.one);
    ok(f.one(&["compartment", "new", "beta", "--path", "notes/*"]));
    write(&f.one, "notes/y.md", &f.notes(1));
    ok(f.one(&["add", "--path", "notes/y.md"]));
    ok(f.one(&["commit", "-m", "beta one"]));
    let two = f.open("two");
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0][0]
        .clone();
    ok(f.at(&two, &["update", &root]));
    ok(f.at(&two, &["rm", "--path", "notes/y.md"]));
    std::fs::remove_file(two.join("notes/y.md")).unwrap();
    write(&two, "notes/x.md", b"private\n");
    ok(f.at(&two, &["add", "--path", "notes/x.md"]));
    ok(f.at(&two, &["commit", "-m", "beta two"]));
    let state = f.state();
    let refusal = refused(f.at(&two, &["purge", "files", "notes/y.md", "--yes"]));
    assert!(
        refusal.contains(&format!(
            "the working copy one: gos v update in {} keeps the compartment beta at an older check-in, because its check-in ",
            f.one.display()
        )) && refusal.contains("holds \"notes/x.md\", which this working copy tracks as code; close that working copy with gos v close")
            && !refusal.contains("stop tracking"),
        "{refusal}"
    );
    assert_eq!(f.state(), state);
    ok(f.one(&["close"]));
    ok(f.at(&two, &["purge", "files", "notes/y.md", "--yes"]));
    f.verify();
}

/// A pending add of the path in a working copy at the tip blocks the purge, and the
/// refusal names `gos v rm --path`, which keeps the working file. A folder that is gone
/// names `gos v close --force`.
#[test]
fn a_pending_add_and_a_gone_folder_name_their_commands() {
    let f = Fixture::new();
    f.versions(1);
    f.remove_from_tip();
    let two = f.open("two");
    write(&two, NOTES, b"new notes\n");
    ok(f.at(&two, &["add", "--path", NOTES]));
    let three = f.open("three");
    let gone = f.home.join("three-gone");
    write(&three, ".claude/other.md", b"x\n");
    ok(f.at(&three, &["add", "--path", ".claude/other.md"]));
    std::fs::rename(&three, &gone).unwrap();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy two: it has a pending add of {NOTES}, so run gos v rm --path {NOTES} in {}, which keeps the working file",
            two.display()
        )),
        "{refusal}"
    );
    // The working copy three tracks no row of the path and shows no selected C.
    assert!(!refusal.contains("the working copy three"), "{refusal}");
    ok(f.at(&two, &["rm", "--path", NOTES]));
    assert!(two.join(NOTES).exists());
    std::fs::rename(&gone, &three).unwrap();
    ok(f.purge(&[]));
    f.verify();
}

/// A working copy whose folder is gone and that shows a selected C names
/// `gos v close --force`.
#[test]
fn a_gone_folder_that_shows_the_path_names_close_force() {
    let f = Fixture::new();
    f.versions(1);
    let two = f.open("two");
    f.remove_from_tip();
    std::fs::remove_dir_all(&two).unwrap();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy two: its folder {} is gone, so run gos v close --force for it",
            two.display()
        )),
        "{refusal}"
    );
    ok(f.run(
        &f.home,
        &[
            "v",
            "close",
            "--repository",
            f.repo.to_str().unwrap(),
            "--checkout",
            "two",
            "--force",
        ],
    ));
    ok(f.purge(&[]));
    f.verify();
}

/// The purge clears the saved state of an update that took a compartment from a C that
/// held the path to the tip, so `undo` there then has nothing to undo.
#[test]
fn the_purge_clears_an_undo_that_would_show_a_purged_check_in() {
    let f = Fixture::new();
    f.versions(1);
    let two = f.open("two");
    f.remove_from_tip();
    ok(f.at(&two, &["update"]));
    assert!(!two.join(NOTES).exists());
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*) FROM g_vvar WHERE checkout_id='two' AND name='undo_compartments'"
        ),
        vec![vec!["1".to_owned()]]
    );
    let needles = f.needles();
    ok(f.purge(&[]));
    assert!(
        rows(
            &f.repo,
            "SELECT 1 FROM g_vvar WHERE checkout_id='two' AND name LIKE 'undo_%'"
        )
        .is_empty()
    );
    assert_eq!(found(&f.repo, &needles), 0);
    let undo = refused(f.at(&two, &["undo"]));
    assert!(undo.contains("nothing to undo"), "{undo}");
    f.verify();
}

/// A path that private commits of the code and of a compartment name needs a part. The
/// path alone refuses and names both parts. `--compartment NAME` takes one part, and
/// refuses bytes that the other part holds too, naming the other part. Both parts
/// together purge both.
#[test]
fn a_path_of_two_parts_needs_the_part() {
    for same in [false, true] {
        let f = Fixture::alone();
        write(&f.one, "keep.txt", b"keep\n");
        let code = if same {
            f.notes(1)
        } else {
            b"code notes\n".to_vec()
        };
        write(&f.one, "notes.md", &code);
        ok(f.one(&["add", "--path", "notes.md", "--path", "keep.txt"]));
        ok(f.one(&["commit", "--branch", "w", "-m", "w1"]));
        ok(f.one(&["rm", "--path", "notes.md"]));
        std::fs::remove_file(f.one.join("notes.md")).unwrap();
        ok(f.one(&["commit", "-m", "w2"]));
        git_worktree(&f.one);
        ok(f.one(&["compartment", "new", "k", "--path", "notes.md"]));
        write(&f.one, "notes.md", &f.notes(1));
        ok(f.one(&["add", "--path", "notes.md"]));
        ok(f.one(&["commit", "-m", "k1"]));
        ok(f.one(&["rm", "--path", "notes.md"]));
        std::fs::remove_file(f.one.join("notes.md")).unwrap();
        ok(f.one(&["commit", "-m", "k2"]));
        let state = f.state();
        let alone = refused(f.one(&["purge", "files", "notes.md", "--yes"]));
        assert!(
            alone.contains("commits of more than one part name notes.md: the code and the compartment k. Give --compartment for each part to purge, with main for the code, such as --compartment main --compartment k"),
            "{alone}"
        );
        let one_part = f.one(&["purge", "files", "notes.md", "--compartment", "k", "--yes"]);
        if same {
            let refusal = refused(one_part);
            assert!(
                refusal.contains("of the code, which the purge keeps; give --compartment for each part, --compartment main included, to remove both"),
                "{refusal}"
            );
            assert_eq!(f.state(), state);
            let both = ok(f.one(&[
                "purge",
                "files",
                "notes.md",
                "--compartment=main",
                "--compartment",
                "k",
                "--yes",
            ]));
            assert!(
                both.contains("from 2 private commits of the code and the compartment k"),
                "{both}"
            );
        } else {
            let done = ok(one_part);
            assert!(
                done.starts_with(
                    "purge notes.md: removed 1 versions from 1 private commits of the compartment k"
                ),
                "{done}"
            );
            let w1 = rows(
                &f.repo,
                "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='w1'",
            )[0][0]
                .clone();
            assert_eq!(
                ok(f.one(&["cat", "-r", &w1, "--path", "notes.md"])),
                "code notes\n"
            );
        }
        // The code part is then purged alone, or has nothing left.
        let main = f.one(&[
            "purge",
            "files",
            "notes.md",
            "--compartment",
            "main",
            "--yes",
        ]);
        if same {
            assert!(refused(main).contains("holds bytes to purge"));
        } else {
            assert!(ok(main).contains("from 1 private commits, which keep"));
        }
        f.verify();
    }
}

/// A path that a public commit of the code names, and later a C of a compartment with
/// other bytes, is purged from the compartment with `--compartment`. The public bytes
/// stay, and the path alone refuses as two parts.
#[test]
fn a_public_path_of_the_code_and_a_compartment() {
    let f = Fixture::alone();
    write(&f.one, "notes.md", b"public notes\n");
    ok(f.one(&["add", "--path", "notes.md"]));
    ok(f.one(&["commit", "-m", "public"]));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "public gone"]));
    // The root of one becomes a Git worktree only now, since Git holds the code there.
    git_worktree(&f.one);
    ok(f.one(&["compartment", "new", "k", "--path", "notes.md"]));
    write(&f.one, "notes.md", &f.notes(1));
    ok(f.one(&["add", "--path", "notes.md"]));
    ok(f.one(&["commit", "-m", "k1"]));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "k2"]));
    let alone = refused(f.one(&["purge", "files", "notes.md", "--yes"]));
    assert!(alone.contains("the code and the compartment k"), "{alone}");
    let main = refused(f.one(&[
        "purge",
        "files",
        "notes.md",
        "--compartment",
        "main",
        "--yes",
    ]));
    assert!(
        main.contains("no private commit of the code names notes.md"),
        "{main}"
    );
    let needles = vec![f.marker.clone()];
    ok(f.one(&["purge", "files", "notes.md", "--compartment", "k", "--yes"]));
    assert_eq!(found(&f.repo, &needles), 0);
    assert_eq!(
        ok(f.one(&["cat", "-r", "prev", "--path", "notes.md"])),
        "public notes\n"
    );
    f.verify();
}

/// `--compartment` refuses `issues`, an unknown name and a name given twice, `--branch`
/// refuses the branch of a compartment, and the two options together are refused. Each
/// refusal changes nothing.
#[test]
fn the_selection_refuses_each_wrong_part() {
    let f = Fixture::new();
    f.versions(1);
    f.remove_from_tip();
    let state = f.state();
    let agent = rows(
        &f.repo,
        "SELECT compartment_id FROM g_compartment WHERE name='agent'",
    )[0][0]
        .clone();
    let branch = format!("gossil-compartment/{agent}");
    for (args, says) in [
        (
            vec!["--compartment", "issues"],
            "the compartment issues holds the tasks",
        ),
        (
            vec!["--compartment", "nope"],
            "no compartment is named \"nope\"",
        ),
        (
            vec!["--compartment", "agent", "--compartment", "agent"],
            "\"agent\" is given twice",
        ),
        (
            vec!["--branch", branch.as_str()],
            "it is the branch of a compartment; give --compartment NAME",
        ),
        (
            vec!["--branch", "x", "--compartment", "agent"],
            "purge takes --branch or --compartment, not both",
        ),
        (
            vec!["--compartment", "main"],
            "no private commit of the code names",
        ),
    ] {
        let refusal = refused(f.purge(&args));
        assert!(refusal.contains(says), "{args:?}: {refusal}");
        assert_eq!(f.state(), state, "{args:?}");
    }
    ok(f.purge(&["--compartment", "agent"]));
    f.verify();
}

/// A reader of another process blocks the wipe of a purge of a compartment path. The
/// purge exits 1, `verify` exits 1, a read prints the note, and after the reader closes
/// `purge --finish` empties the WAL and no marker is left.
#[test]
fn a_blocked_wipe_of_a_compartment_purge_ends_with_finish() {
    let f = Fixture::new();
    f.versions(2);
    f.remove_from_tip();
    let needles = f.needles();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let reader = runtime.block_on(async {
        let database = libsql::Builder::new_local(&f.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute("BEGIN", ()).await.unwrap();
        let mut rows = connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        rows.next().await.unwrap();
        drop(rows);
        (database, connection)
    });
    let blocked = refused(f.purge(&[]));
    assert!(blocked.contains("gos v purge --finish"), "{blocked}");
    let status = f.one(&["status"]);
    assert!(
        String::from_utf8_lossy(&status.stderr).contains("the wipe of a purge is unfinished"),
        "{status:?}"
    );
    refused(f.run(
        &f.home,
        &["v", "verify", "--repository", f.repo.to_str().unwrap()],
    ));
    drop(reader);
    ok(f.one(&["purge", "--finish"]));
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
}

/// The pinned Fossil reference.
fn reference() -> PathBuf {
    PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    )
}

/// Run the pinned Fossil reference through jlog in a folder, and require success.
fn fossil(f: &Fixture, dir: &Path, args: &[&str]) -> String {
    let output = Command::new("jlog")
        .arg("run")
        .arg(reference())
        .args(args)
        .current_dir(dir)
        .env("HOME", &f.home)
        .env("FOSSIL_HOME", &f.home)
        .env("USER", "tester")
        .output()
        .unwrap();
    ok(output)
}

/// Say whether a SQLite file holds a needle, in its raw bytes or in the content of a
/// blob that stock Fossil reads.
fn holds(f: &Fixture, repo: &Path, needle: &[u8]) -> bool {
    let raw = found_in(repo, &[needle.to_vec()]) > 0;
    let hex: String = needle.iter().map(|b| format!("{b:02X}")).collect();
    let stored = fossil(
        f,
        &f.home,
        &[
            "sql",
            "-R",
            repo.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM blob WHERE size>=0 AND instr(CAST(content(uuid) AS BLOB),x'{hex}')>0"
            ),
        ],
    );
    raw || stored != "0\n"
}

/// Stock Fossil reads a SQLite file after the purge of a path of a compartment. Its
/// integrity check passes, and a rebuild of a copy writes the same rows of `mlink`,
/// `blob` and `shun`. A stock open of a copy at the tip of the compartment writes its
/// working files. Neither clone form, `FILE` or `file://`, nor a push to a stock clone,
/// holds the marker, a C or the path.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
fn stock_fossil_reads_a_purged_compartment_and_no_clone_holds_it() {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"code\n");
    ok(f.one(&["add", "--path", "a.txt"]));
    ok(f.one(&["commit", "-m", "code"]));
    // The root of one becomes a Git worktree only now, since Git holds the code there.
    git_worktree(&f.one);
    let pushed = f.home.join("pushed.fossil");
    fossil(
        &f,
        &f.home,
        &["clone", f.repo.to_str().unwrap(), pushed.to_str().unwrap()],
    );
    let commits = f.versions(2);
    let tip = f.remove_from_tip();
    ok(f.purge(&[]));
    f.verify();
    let repo = f.repo.to_str().unwrap().to_owned();
    let integrity = fossil(&f, &f.home, &["test-integrity", "-R", &repo]);
    assert!(integrity.contains("0 errors"), "{integrity}");
    let copy = f.home.join("rebuilt.fossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    fossil(&f, &f.home, &["rebuild", "-R", copy.to_str().unwrap()]);
    for query in [
        "SELECT m.mid,m.fid,m.pmid,m.pid,n.name,m.mperm,m.isaux FROM mlink m \
         JOIN filename n ON n.fnid=m.fnid ORDER BY 1,2,3,4,5",
        "SELECT rid,uuid,size FROM blob ORDER BY rid",
        "SELECT uuid,scom FROM shun ORDER BY uuid",
    ] {
        assert_eq!(rows(&f.repo, query), rows(&copy, query), "{query}");
    }
    let opened = f.home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    let open_copy = f.home.join("open.fossil");
    std::fs::copy(&f.repo, &open_copy).unwrap();
    fossil(
        &f,
        &opened,
        &["open", open_copy.to_str().unwrap(), &tip, "--force"],
    );
    assert_eq!(
        std::fs::read_to_string(opened.join(".claude/keep.md")).unwrap(),
        "keep\n"
    );
    assert!(!opened.join(NOTES).exists());
    let url = format!("file://{}", f.repo.display());
    let mut secrets: Vec<Vec<u8>> = vec![f.marker.clone(), NOTES.as_bytes().to_vec()];
    secrets.extend(commits.iter().map(|c| c.as_bytes().to_vec()));
    secrets.push(tip.as_bytes().to_vec());
    for (source, name) in [(repo.as_str(), "clone-file"), (url.as_str(), "clone-url")] {
        let clone = f.home.join(name);
        fossil(&f, &f.home, &["clone", source, clone.to_str().unwrap()]);
        for secret in &secrets {
            assert!(!holds(&f, &clone, secret), "{name} holds a secret");
        }
        assert!(holds(&f, &clone, b"code"), "{name}");
    }
    fossil(
        &f,
        &f.home,
        &["push", pushed.to_str().unwrap(), "-R", &repo],
    );
    for secret in &secrets {
        assert!(
            !holds(&f, &pushed, secret),
            "the pushed clone holds a secret"
        );
    }
    f.verify();
}

/// Rule 5 of the proof of a purged history holds for a compartment: `verify` and a read
/// refuse a working copy that shows a C whose file a purge removed, which only an edit
/// of the SQLite file by hand can make.
#[test]
fn verify_refuses_a_working_copy_that_shows_a_purged_check_in() {
    let f = Fixture::new();
    let commits = f.versions(1);
    f.remove_from_tip();
    ok(f.purge(&[]));
    let database = f.repo.clone();
    let first = commits[0].clone();
    // The rows of the compartment then name the version of the older C, as a working
    // copy that shows it would.
    let sql = format!(
        "UPDATE g_checkout_compartment SET head='{first}' WHERE checkout_id='one'; UPDATE g_vfile SET vid=(SELECT rid FROM blob WHERE uuid='{first}') WHERE checkout_id='one' AND compartment IS NOT NULL;"
    );
    execute(&database, &sql);
    let output = f.run(
        &f.home,
        &["v", "verify", "--repository", f.repo.to_str().unwrap()],
    );
    let refusal = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        refusal.contains(&format!(
            "the working copy one shows the version {first}, whose file {NOTES} gos v purge removed"
        )),
        "{refusal}"
    );
}

/// The purge keeps the saved undo state of a working copy that tracks the path in another
/// part, with other bytes. A revert of an edit there stays for an undo.
#[test]
fn the_purge_keeps_an_undo_that_holds_no_purged_byte() {
    let f = Fixture::alone();
    write(&f.one, "keep.txt", b"keep\n");
    write(&f.one, "notes.md", b"code notes\n");
    ok(f.one(&["add", "--path", "notes.md", "--path", "keep.txt"]));
    ok(f.one(&["commit", "--branch", "w", "-m", "w1"]));
    let w1 = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='w1'",
    )[0][0]
        .clone();
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "w2"]));
    // The root of one becomes a Git worktree only now, since Git holds the code there.
    git_worktree(&f.one);
    ok(f.one(&["compartment", "new", "k", "--path", "notes.md"]));
    write(&f.one, "notes.md", &f.notes(1));
    ok(f.one(&["add", "--path", "notes.md"]));
    ok(f.one(&["commit", "-m", "k1"]));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "k2"]));
    let two = f.open("two");
    ok(f.at(&two, &["update", &w1]));
    write(&two, "keep.txt", b"two hours of work\n");
    ok(f.at(&two, &["revert", "--path", "keep.txt"]));
    ok(f.one(&["purge", "files", "notes.md", "--compartment", "k", "--yes"]));
    ok(f.at(&two, &["undo"]));
    assert_eq!(
        std::fs::read_to_string(two.join("keep.txt")).unwrap(),
        "two hours of work\n"
    );
    f.verify();
}

/// A saved undo state whose rows hold no removed version, but whose list of shown
/// compartments names a check-in C that the purge takes, goes too, because an undo would
/// show that C again.
#[test]
fn the_purge_clears_an_undo_that_names_a_purged_check_in_without_its_row() {
    let f = Fixture::new();
    f.versions(1);
    let two = f.open("two");
    f.remove_from_tip();
    ok(f.at(&two, &["update"]));
    execute(
        &f.repo,
        &format!(
            "DELETE FROM g_undo_vfile WHERE checkout_id='two' AND pathname='{NOTES}'; DELETE FROM g_file_undo WHERE checkout_id='two' AND pathname='{NOTES}';"
        ),
    );
    ok(f.at(&two, &["status"]));
    ok(f.purge(&[]));
    assert!(
        rows(
            &f.repo,
            "SELECT 1 FROM g_vvar WHERE checkout_id='two' AND name LIKE 'undo_%'"
        )
        .is_empty()
    );
    let undo = refused(f.at(&two, &["undo"]));
    assert!(undo.contains("nothing to undo"), "{undo}");
    f.verify();
}

/// A saved undo state whose rows hold no removed version, but whose version of the code
/// is a commit that the purge takes, goes too.
#[test]
fn the_purge_clears_an_undo_that_names_a_purged_commit_of_the_code_without_its_row() {
    let f = Fixture::alone();
    write(&f.one, "notes.md", &f.notes(1));
    ok(f.one(&["add", "--path", "notes.md"]));
    ok(f.one(&["commit", "--branch", "w", "-m", "w1"]));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "w2"]));
    let w1 = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='w1'",
    )[0][0]
        .clone();
    let two = f.open("two");
    ok(f.at(&two, &["update", &w1]));
    ok(f.at(&two, &["update"]));
    assert!(!two.join("notes.md").exists());
    execute(
        &f.repo,
        "DELETE FROM g_undo_vfile WHERE checkout_id='two' AND pathname='notes.md'; DELETE FROM g_file_undo WHERE checkout_id='two' AND pathname='notes.md';",
    );
    ok(f.at(&two, &["status"]));
    ok(f.one(&["purge", "files", "notes.md", "--yes"]));
    assert!(
        rows(
            &f.repo,
            "SELECT 1 FROM g_vvar WHERE checkout_id='two' AND name LIKE 'undo_%'"
        )
        .is_empty()
    );
    f.verify();
}
