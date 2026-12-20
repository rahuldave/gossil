//! Check `gos v purge files` on a path of a compartment, through fresh processes.
//!
//! Each case writes a marker of 32 random bytes into versions of `.claude/notes.md`,
//! which the compartment `agent` of `gos i init` claims, so each commit records them in a
//! check-in C of `agent`. Most working copies lie over Git worktrees, where a compartment
//! keeps the one branch `gossil-compartment/ID`. The cases in Gossil alone, slice 3 of the
//! compartment branches amendment, purge a path from every branch
//! `gossil-compartment/ID/NAME`. The purge removes the bytes from each C and keeps each C
//! and its hash. A working copy may then show a C whose working file the purge removed.
//! The cases cover the selection of the part, each state of a working copy that tracks
//! the path, the saved state of undo, the wipe, and, in the ignored tests, stock Fossil.
//! Run those with `just purge-oracle`.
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

/// Give the hash of the check-in of the code that the output of a commit names.
fn code_of(out: &str) -> String {
    out.lines()
        .find(|line| {
            line.starts_with("Recorded shared check-in: ")
                || line.starts_with("Recorded private check-in: ")
        })
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned()
}

/// In Gossil alone, commit A1 with `a.txt`, `.claude/keep.md` and version 1 of the notes,
/// and A2 with version 2 on `trunk`. Then start `B` from A1 with version 3, and leave the
/// notes out of the next C of `B` with `rm`, so no working copy tracks them. Each of the
/// branches `gossil-compartment/ID/trunk` and `gossil-compartment/ID/B` holds the path.
/// Give the fixture, A1, A2 and B1, and the C that each commit wrote.
fn notes_on_two_branches() -> (Fixture, [String; 3], [String; 4]) {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"a1\n");
    write(&f.one, ".claude/keep.md", b"keep\n");
    write(&f.one, NOTES, &f.notes(1));
    ok(f.one(&["add", "--path", "a.txt", "--path", ".claude"]));
    let out = ok(f.one(&["commit", "-m", "A1"]));
    let (a1, n1) = (code_of(&out), c_of(&out));
    write(&f.one, "a.txt", b"a2\n");
    write(&f.one, NOTES, &f.notes(2));
    let out = ok(f.one(&["commit", "-m", "A2"]));
    let (a2, n2) = (code_of(&out), c_of(&out));
    ok(f.one(&["update", &a1]));
    assert_eq!(std::fs::read(f.one.join(NOTES)).unwrap(), f.notes(1));
    write(&f.one, "a.txt", b"b1\n");
    write(&f.one, NOTES, &f.notes(3));
    let out = ok(f.one(&["commit", "--branch", "B", "-m", "B1"]));
    let (b1, n3) = (code_of(&out), c_of(&out));
    let left = f.remove_from_tip();
    (f, [a1, a2, b1], [n1, n2, n3, left])
}

/// CBR-T18, with a path that two compartment branches hold. In Gossil alone the purge
/// takes every version of the path from each branch of the compartment, though the tip of
/// `gossil-compartment/ID/trunk` holds it, and keeps each C and its hash. A move to old
/// code goes on: it writes no notes, `status` names the purge, and `verify` passes after
/// each move. `open`, a take-in, a commit at A2, `revert -r`, `undo` and `close` work
/// there, the next C leaves the path out, and `verify` passes after the undo and the close.
#[test]
fn a_purge_of_old_notes_keeps_old_code_open_in_gossil_alone() {
    let (f, [a1, a2, b1], [n1, n2, n3, _]) = notes_on_two_branches();
    let needles = f.needles();
    let before = f.checkins();
    let done = ok(f.purge(&[]));
    assert!(
        done.starts_with(&format!(
            "purge {NOTES}: removed 3 versions from 3 private commits of the compartment agent"
        )),
        "{done}"
    );
    for commit in [&n1, &n2, &n3] {
        assert!(done.contains(&format!("  commit  {commit}\n")), "{done}");
    }
    assert_eq!(f.checkins(), before);
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
    for version in [&a2, &a1] {
        let moved = ok(f.one(&["update", version]));
        assert!(!f.one.join(NOTES).exists(), "{moved}");
        assert_eq!(
            std::fs::read_to_string(f.one.join(".claude/keep.md")).unwrap(),
            "keep\n"
        );
        let status = ok(f.one(&["status"]));
        assert!(status.contains(&format!("{NOTES}: purged on ")), "{status}");
        f.verify();
    }
    ok(f.one(&["update", &b1]));
    assert!(!f.one.join(NOTES).exists());
    ok(f.one(&["update", "trunk"]));
    // A new working copy opens at A2 and shows N2, and a take-in moves it to the next C.
    let two = f.open("two");
    assert!(!two.join(NOTES).exists());
    write(&f.one, ".claude/keep.md", b"keep at A2\n");
    let next = c_of(&ok(f.one(&["commit", "-m", "notes at A2"])));
    let cat = refused(f.one(&["cat", "-r", &next, "--path", NOTES]));
    assert!(!cat.contains("purged on"), "{cat}");
    assert_eq!(
        rows(
            &f.repo,
            &format!(
                "SELECT k.code FROM g_code_card k JOIN blob b ON b.rid=k.rid WHERE b.uuid='{next}'"
            )
        ),
        vec![vec![a2.clone()]]
    );
    ok(f.at(&two, &["update"]));
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/keep.md")).unwrap(),
        "keep at A2\n"
    );
    let tombstone = refused(f.one(&["cat", "-r", &a1, "--compartment", "agent", "--path", NOTES]));
    assert!(
        tombstone.starts_with(&format!("{NOTES}: purged on ")),
        "{tombstone}"
    );
    ok(f.one(&["revert", "-r", &a1]));
    assert!(!f.one.join(NOTES).exists());
    ok(f.one(&["undo"]));
    f.verify();
    ok(f.at(&two, &["close"]));
    f.verify();
}

/// In Gossil alone a working copy that tracks a removed version of the path blocks the
/// purge, also when it is behind the paired C. The refusal names `gos v update` there, which
/// takes in the paired C that lacks the path and deletes the working file. The purge then
/// runs.
#[test]
fn a_working_copy_that_tracks_the_path_blocks_in_gossil_alone() {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"a1\n");
    write(&f.one, ".claude/keep.md", b"keep\n");
    write(&f.one, NOTES, &f.notes(1));
    ok(f.one(&["add", "--path", "a.txt", "--path", ".claude"]));
    ok(f.one(&["commit", "-m", "A1"]));
    let two = f.open("two");
    assert!(two.join(NOTES).exists());
    f.remove_from_tip();
    let state = f.state();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy two: it tracks {NOTES} at a version that the purge removes. Run gos v update in {} when the check-in of the compartment agent that it takes in lacks {NOTES}",
            two.display()
        )) && !refusal.contains("the working copy one"),
        "{refusal}"
    );
    assert_eq!(f.state(), state);
    ok(f.at(&two, &["update"]));
    assert!(!two.join(NOTES).exists());
    ok(f.purge(&[]));
    assert_eq!(found(&f.repo, std::slice::from_ref(&f.marker)), 0);
    f.verify();
    ok(f.at(&two, &["status"]));
}

/// In Gossil alone a captured path is purged from every C of each branch of the
/// compartment that holds it, and the next C leaves it out. `verify` passes.
#[test]
fn a_captured_path_is_purged_from_every_branch_in_gossil_alone() {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"a1\n");
    write(&f.one, ".claude/keep.md", b"keep\n");
    ok(f.one(&["add", "--path", "a.txt", "--path", ".claude"]));
    let a1 = code_of(&ok(f.one(&["commit", "-m", "A1"])));
    let source = f.home.join("source");
    let mut secret = b"session ".to_vec();
    secret.extend_from_slice(&f.marker);
    write(&source, "s.txt", &secret);
    ok(f.one(&["capture", "--from", source.to_str().unwrap(), "--as", "cap"]));
    write(&f.one, ".claude/keep.md", b"keep on B\n");
    write(&f.one, "a.txt", b"b1\n");
    let on_b = c_of(&ok(f.one(&["commit", "--branch", "B", "-m", "B1"])));
    let path = ".gossil/capture/cap/s.txt";
    assert_eq!(f.one(&["cat", "-r", &on_b, "--path", path]).stdout, secret);
    let done = ok(f.one(&["purge", "files", path, "--yes"]));
    assert!(
        done.starts_with(&format!(
            "purge {path}: removed 1 versions from 2 private commits of the compartment agent"
        )),
        "{done}"
    );
    assert_eq!(found(&f.repo, std::slice::from_ref(&f.marker)), 0);
    f.verify();
    ok(f.one(&["update", &a1]));
    write(&f.one, ".claude/keep.md", b"keep at A1\n");
    let next = c_of(&ok(f.one(&["commit", "-m", "after"])));
    let read = refused(f.one(&["cat", "-r", &next, "--path", path]));
    assert!(!read.contains("purged on"), "{read}");
    f.verify();
}

/// In Gossil alone a capture moves a working copy that shows a C with a purged working file to
/// the new C, since the capture writes no working file there either.
#[test]
fn a_capture_moves_a_working_copy_that_shows_a_purged_c() {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"a1\n");
    write(&f.one, ".claude/keep.md", b"keep\n");
    write(&f.one, NOTES, &f.notes(1));
    ok(f.one(&["add", "--path", "a.txt", "--path", ".claude"]));
    ok(f.one(&["commit", "-m", "A1"]));
    ok(f.one(&["rm", "--path", NOTES]));
    std::fs::remove_file(f.one.join(NOTES)).unwrap();
    ok(f.one(&["commit", "--branch", "B", "-m", "B1"]));
    ok(f.purge(&[]));
    ok(f.one(&["update", "trunk"]));
    assert!(ok(f.one(&["status"])).contains(&format!("{NOTES}: purged on ")));
    let source = f.home.join("source");
    write(&source, "s.txt", b"session\n");
    let out = ok(f.one(&["capture", "--from", source.to_str().unwrap(), "--as", "cap"]));
    assert!(!out.contains("older check-in"), "{out}");
    let status = ok(f.one(&["status"]));
    // The new C leaves the purged path out, so the working copy no longer names it.
    assert!(
        !status.contains("behind") && !status.contains("purged on"),
        "{status}"
    );
    f.verify();
}

/// In Gossil alone a purge of a path of a compartment never removes bytes that a public
/// check-in of the code holds: it refuses before any write and names them.
#[test]
fn a_purge_in_gossil_alone_keeps_bytes_that_the_code_holds() {
    let f = Fixture::alone();
    write(&f.one, "copy.md", &f.notes(1));
    write(&f.one, NOTES, &f.notes(1));
    ok(f.one(&["add", "--path", "copy.md", "--path", ".claude"]));
    ok(f.one(&["commit", "-m", "A1"]));
    f.remove_from_tip();
    let state = f.state();
    let refusal = refused(f.purge(&[]));
    assert!(refusal.contains("the bytes are public"), "{refusal}");
    assert_eq!(f.state(), state);
    assert_eq!(std::fs::read(f.one.join("copy.md")).unwrap(), f.notes(1));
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
/// holds the same path. The plain form, whose path two parts name, refuses before any
/// write and names both parts.
#[test]
fn a_purge_of_the_code_keeps_the_c_of_a_compartment_that_names_the_path() {
    for option in [&["--branch", "B"][..], &["--compartment", "main"][..]] {
        let (f, c) = code_and_notes_share_a_path();
        let state = f.state();
        let error = refused(f.one(&["purge", "files", "n/p.md", "--yes"]));
        assert!(
            error.contains(
                "commits of more than one part name n/p.md: the code and the compartment notes"
            ),
            "{error}"
        );
        assert_eq!(f.state(), state);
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
    // A working copy may show a C whose working file the purge removed: the move writes
    // no working file of it, and status names the purge.
    ok(f.at(&two, &["update", "--compartment", "agent", &commits[0]]));
    assert!(!two.join(NOTES).exists());
    let status = ok(f.at(&two, &["status"]));
    assert!(status.contains(&format!("{NOTES}: purged on ")), "{status}");
    f.verify();
    // The same bytes are refused again.
    write(&f.one, NOTES, &f.notes(2));
    ok(f.one(&["add", "--path", NOTES]));
    let again = refused(f.one(&["commit", "-m", "again"]));
    assert!(again.contains("gos v purge"), "{again}");
    f.verify();
}

/// A purge refuses, and changes nothing, while a working copy at the tip of the
/// compartment tracks the path, because that working file holds the bytes. The refusal
/// names `gos v rm --path` and a commit. After them the purge runs, though the tip of the
/// branch held the path before.
#[test]
fn a_working_copy_that_tracks_the_path_at_the_tip_refuses() {
    let f = Fixture::new();
    f.versions(2);
    let state = f.state();
    let refusal = refused(f.purge(&[]));
    assert!(
        refusal.contains(&format!(
            "the working copy one: it tracks {NOTES} at a version that the purge removes."
        )) && refusal.contains(&format!(
            "Otherwise run gos v rm --path {NOTES} and gos v commit there, then delete the working file, since gos v add would track it again"
        )),
        "{refusal}"
    );
    assert_eq!(f.state(), state);
    f.remove_from_tip();
    ok(f.purge(&[]));
    f.verify();
}

/// Over a Git worktree, a purge runs while the tip of the compartment still holds the path,
/// once no working copy tracks it. A take-in of that tip then writes `.claude/keep.md` and
/// not `.claude/notes.md`. `status` names the purge, the next C leaves the path out, and
/// `verify` passes.
#[test]
fn a_purge_over_git_runs_while_the_tip_holds_the_path() {
    let f = Fixture::new();
    let two = f.open("two");
    let commits = f.versions(2);
    ok(f.one(&["close"]));
    let done = ok(f.at(&two, &["purge", "files", NOTES, "--yes"]));
    for commit in &commits {
        assert!(done.contains(&format!("  commit  {commit}\n")), "{done}");
    }
    assert_eq!(found(&f.repo, std::slice::from_ref(&f.marker)), 0);
    f.verify();
    ok(f.at(&two, &["update"]));
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/keep.md")).unwrap(),
        "keep\n"
    );
    assert!(!two.join(NOTES).exists());
    let status = ok(f.at(&two, &["status"]));
    assert!(status.contains(&format!("{NOTES}: purged on ")), "{status}");
    write(&two, ".claude/keep.md", b"keep in two\n");
    let next = c_of(&ok(f.at(&two, &["commit", "-m", "after"])));
    let read = refused(f.at(&two, &["cat", "-r", &next, "--path", NOTES]));
    assert!(!read.contains("purged on"), "{read}");
    f.verify();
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
                "the working copy two: it tracks {NOTES} at a version that the purge removes. Run gos v update in {} when",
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
            "the working copy two: it tracks {NOTES} at a version that the purge removes. Run gos v update in {} when the check-in of the compartment agent that it takes in lacks {NOTES}; when the update refuses an edit of a working file that it changes too, copy each such edit out of the working copy before you revert it with gos v revert --path PATH, because that update replaces the saved state of the revert.",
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
            "the working copy two: it tracks {NOTES} at a version that the purge removes. Run gos v update in {} when",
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

/// Rule 5 of the proof of a purged history, as the compartment branches amendment changes
/// it: a working copy may show a C whose working file a purge removed, and holds no row
/// of that working file. `verify` admits it, and `status` names the purge. A row of
/// `g_vfile` whose `mhash` names a purged version is still refused by `verify`.
#[test]
fn verify_admits_a_shown_purged_c_and_refuses_a_row_of_a_purged_version() {
    let f = Fixture::new();
    let commits = f.versions(1);
    f.remove_from_tip();
    ok(f.purge(&[]));
    let first = commits[0].clone();
    // The rows of the compartment then name the older C, as a working copy that shows it
    // would.
    execute(
        &f.repo,
        &format!(
            "UPDATE g_checkout_compartment SET head='{first}' WHERE checkout_id='one'; UPDATE g_vfile SET vid=(SELECT rid FROM blob WHERE uuid='{first}') WHERE checkout_id='one' AND compartment IS NOT NULL;"
        ),
    );
    f.verify();
    let status = ok(f.one(&["status"]));
    assert!(status.contains(&format!("{NOTES}: purged on ")), "{status}");
    execute(
        &f.repo,
        "UPDATE g_vfile SET mhash=(SELECT artifact_hash FROM g_purged LIMIT 1) WHERE checkout_id='one' AND pathname='.claude/keep.md';",
    );
    let output = f.run(
        &f.home,
        &["v", "verify", "--repository", f.repo.to_str().unwrap()],
    );
    let refusal = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        refusal.contains("the state of a working copy names the purged artifact"),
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

/// CBR-T24 and the purge of a path of a compartment in Gossil alone, against stock Fossil.
/// After the purge of the notes of N1, stock `fossil branch new S A1` and `gos v branch new
/// F A1` start two branches, and a commit of new notes at A1 writes a pin C for each. The
/// pins name no purged artifact, so a stock open of a copy at each pin passes. The
/// integrity check passes, a rebuild of a copy writes the same rows of `mlink`, `blob` and
/// `shun`, and neither clone form nor a push holds the marker, the path or a C.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
fn stock_fossil_reads_a_purge_of_notes_on_compartment_branches() {
    let f = Fixture::alone();
    write(&f.one, "a.txt", b"a1\n");
    write(&f.one, ".claude/keep.md", b"keep\n");
    write(&f.one, NOTES, &f.notes(1));
    ok(f.one(&["add", "--path", "a.txt", "--path", ".claude"]));
    let out = ok(f.one(&["commit", "-m", "A1"]));
    let (a1, n1) = (code_of(&out), c_of(&out));
    let pushed = f.home.join("pushed.fossil");
    let repo = f.repo.to_str().unwrap().to_owned();
    fossil(&f, &f.home, &["clone", &repo, pushed.to_str().unwrap()]);
    ok(f.one(&["rm", "--path", NOTES]));
    std::fs::remove_file(f.one.join(NOTES)).unwrap();
    let on_b = c_of(&ok(f.one(&["commit", "--branch", "B", "-m", "B1"])));
    ok(f.purge(&[]));
    fossil(&f, &f.home, &["branch", "new", "S", &a1, "-R", &repo]);
    ok(f.one(&["branch", "new", "F", &a1]));
    ok(f.one(&["update", "trunk"]));
    write(&f.one, NOTES, b"fresh notes\n");
    ok(f.one(&["add", "--path", NOTES]));
    let fresh = c_of(&ok(f.one(&["commit", "-m", "fresh"])));
    f.verify();
    let mut pins = Vec::new();
    for branch in ["S", "F"] {
        let pin = rows(
            &f.repo,
            &format!(
                "SELECT p.uuid FROM g_code_card k JOIN blob p ON p.rid=k.rid JOIN blob c ON c.uuid=k.code JOIN tagxref x ON x.rid=c.rid AND x.tagid=8 AND x.tagtype>0 WHERE x.value='{branch}'"
            ),
        );
        assert_eq!(pin.len(), 1, "{branch}");
        pins.push(pin[0][0].clone());
    }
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
    for (index, pin) in pins.iter().enumerate() {
        let opened = f.home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        let open_copy = f.home.join(format!("open-{index}.fossil"));
        std::fs::copy(&f.repo, &open_copy).unwrap();
        fossil(
            &f,
            &opened,
            &["open", open_copy.to_str().unwrap(), pin, "--force"],
        );
        assert_eq!(
            std::fs::read_to_string(opened.join(".claude/keep.md")).unwrap(),
            "keep\n"
        );
        assert!(!opened.join(NOTES).exists());
    }
    let url = format!("file://{}", f.repo.display());
    let mut secrets: Vec<Vec<u8>> = vec![f.marker.clone(), NOTES.as_bytes().to_vec()];
    secrets.extend(
        [&n1, &on_b, &fresh]
            .into_iter()
            .chain(&pins)
            .map(|c| c.as_bytes().to_vec()),
    );
    for (source, name) in [(repo.as_str(), "clone-file"), (url.as_str(), "clone-url")] {
        let clone = f.home.join(name);
        fossil(&f, &f.home, &["clone", source, clone.to_str().unwrap()]);
        for secret in &secrets {
            assert!(!holds(&f, &clone, secret), "{name} holds a secret");
        }
        assert!(holds(&f, &clone, b"a1"), "{name}");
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

/// Require that a command exits with a status, and give its standard error.
fn failed(output: Output, status: i32) -> String {
    assert_eq!(
        output.status.code(),
        Some(status),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The rule of a purged working file in `status`: the line `PATH: purged on DATE` names a
/// purged working file of the shown C, also with `--compartment` and from a subfolder,
/// where it names the path from there. A pending add of new bytes at the path then
/// speaks for the path alone, so the purged line goes.
#[test]
fn status_names_a_purged_working_file_only_while_no_row_tracks_the_path() {
    let (f, [a1, ..], _) = notes_on_two_branches();
    ok(f.purge(&[]));
    ok(f.one(&["update", &a1]));
    let status = ok(f.one(&["status", "--compartment", "agent"]));
    assert!(
        status.contains(&format!("\n{NOTES}: purged on 20")),
        "{status}"
    );
    let below = ok(f.run(&f.one.join(".claude"), &["v", "status"]));
    assert!(
        below.contains("\nnotes.md: purged on 20") && !below.contains(NOTES),
        "{below}"
    );
    write(&f.one, NOTES, b"new notes\n");
    ok(f.one(&["add", "--path", NOTES]));
    let status = ok(f.one(&["status"]));
    assert!(
        status.contains(&format!("A\t\"{NOTES}\"")) && !status.contains("purged on"),
        "{status}"
    );
    f.verify();
}

/// Over a Git worktree the code may track a path whose working file a purge removed from
/// the C that the working copy shows of a compartment. `status` then gives the line of
/// the code alone, and no purged line for the same path. `status --compartment k`, which
/// prints no row of the code, names the purge.
#[test]
fn status_leaves_out_a_purged_working_file_that_the_code_tracks() {
    let f = Fixture::alone();
    write(&f.one, "notes.md", b"code notes\n");
    ok(f.one(&["add", "--path", "notes.md"]));
    let w1 = code_of(&ok(f.one(&["commit", "--branch", "w", "-m", "w1"])));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "w2"]));
    git_worktree(&f.one);
    ok(f.one(&["compartment", "new", "k", "--path", "notes.md"]));
    write(&f.one, "notes.md", &f.notes(1));
    ok(f.one(&["add", "--path", "notes.md"]));
    let k1 = c_of(&ok(f.one(&["commit", "-m", "k1"])));
    ok(f.one(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.one.join("notes.md")).unwrap();
    ok(f.one(&["commit", "-m", "k2"]));
    ok(f.one(&["purge", "files", "notes.md", "--compartment", "k", "--yes"]));
    ok(f.one(&["update", &w1]));
    ok(f.one(&["update", "--compartment", "k", &k1]));
    assert_eq!(
        std::fs::read(f.one.join("notes.md")).unwrap(),
        b"code notes\n"
    );
    let status = ok(f.one(&["status"]));
    assert!(
        status.contains("Compartment k at check-in") && !status.contains("purged on"),
        "{status}"
    );
    // With `--compartment k` status prints no row of the code, so the purged line names
    // the path.
    let alone = ok(f.one(&["status", "--compartment", "k"]));
    assert!(alone.contains("\nnotes.md: purged on 20"), "{alone}");
    f.verify();
}

/// The reads of a shown C with a purged working file follow one rule: a read of its bytes
/// names the purge. `cat` with no `-r` names it, plain `diff` says nothing of the path,
/// which the working copy does not track. `diff -r A1`, `diff --from A1 --to A2` and `diff
/// --from A1 --to B1` name it as `PATH: purged on DATE` under the line of the compartment,
/// with no `DELETED` line, and exit with 0. `revert -r A1 --path PATH` of a path that the
/// working copy tracks with new bytes names the purge, as `cat` does, and changes nothing.
/// A revert of the whole working copy keeps the working file and names the purge on its
/// `KEPT` line. `checkout` to the old code, `undo` and `redo` go on, and write no notes.
#[test]
fn the_reads_and_revert_name_a_purged_working_file() {
    let (f, [a1, a2, b1], _) = notes_on_two_branches();
    ok(f.purge(&[]));
    ok(f.one(&["checkout", &a1]));
    assert!(!f.one.join(NOTES).exists());
    let cat = refused(f.one(&["cat", "--path", NOTES]));
    assert!(cat.starts_with(&format!("{NOTES}: purged on 20")), "{cat}");
    let diff = ok(f.one(&["diff"]));
    assert!(!diff.contains(NOTES), "{diff}");
    let named = |args: &[&str]| {
        let text = ok(f.one(args));
        assert_eq!(
            text.matches(&format!("\n{NOTES}: purged on 20")).count(),
            1,
            "{text}"
        );
        assert!(
            text.contains("COMPARTMENT agent: from check-in ") && !text.contains("DELETED"),
            "{text}"
        );
    };
    named(&["diff", "-r", &a1]);
    named(&["diff", "-r", &a1, "--brief"]);
    named(&["diff", "--from", &a1, "--to", &a2]);
    named(&["diff", "--from", &a1, "--to", &b1]);
    ok(f.one(&["update", &a2]));
    write(&f.one, NOTES, b"new notes\n");
    ok(f.one(&["add", "--path", NOTES]));
    ok(f.one(&["commit", "-m", "notes at A2"]));
    let revert = refused(f.one(&["revert", "-r", &a1, "--path", NOTES]));
    assert!(
        revert.starts_with(&format!("{NOTES}: purged on 20"))
            && revert.contains("nothing was changed"),
        "{revert}"
    );
    assert_eq!(std::fs::read(f.one.join(NOTES)).unwrap(), b"new notes\n");
    let whole = ok(f.one(&["revert", "-r", &a1]));
    assert!(
        whole.contains(&format!("KEPT     {NOTES}: purged on 20")),
        "{whole}"
    );
    assert_eq!(std::fs::read(f.one.join(NOTES)).unwrap(), b"new notes\n");
    ok(f.one(&["undo"]));
    ok(f.one(&["update", &a1]));
    assert!(!f.one.join(NOTES).exists());
    ok(f.one(&["undo"]));
    assert_eq!(std::fs::read(f.one.join(NOTES)).unwrap(), b"new notes\n");
    ok(f.one(&["redo"]));
    assert!(!f.one.join(NOTES).exists());
    f.verify();
}

/// Point p of `compartment edit` still counts a purged working file of a C as a path that
/// the C holds, and gives the true reason: the C still names the path after the purge.
/// It does not say that an update could write the path again.
#[test]
fn an_edit_keeps_a_purged_path_with_a_true_reason() {
    let (f, ..) = notes_on_two_branches();
    ok(f.purge(&[]));
    let tickets = rows(&f.repo, "SELECT count(*) FROM ticketchng");
    let edit = failed(
        f.one(&[
            "compartment",
            "edit",
            "agent",
            "--remove-path",
            ".claude/*",
            "--add-path",
            ".claude/keep.md",
        ]),
        78,
    );
    assert!(
        edit.contains(&format!("no pattern of the new list claims \"{NOTES}\""))
            && edit.contains("also after gos v purge removed its bytes there on 20")
            && !edit.contains("could write it again"),
        "{edit}"
    );
    assert_eq!(rows(&f.repo, "SELECT count(*) FROM ticketchng"), tickets);
    f.verify();
}

/// Point p of `compartment edit` also names the purge when the new list would give another
/// compartment a path whose bytes a purge removed from a C of the compartment.
#[test]
fn an_edit_that_gives_a_purged_path_away_names_the_purge() {
    let (f, ..) = notes_on_two_branches();
    ok(f.purge(&[]));
    let id = |name: &str| {
        ok(f.one(&["compartment", "show", name]))
            .lines()
            .find_map(|line| line.strip_prefix("id: ").map(str::to_owned))
            .unwrap()
    };
    let agent = id("agent");
    // The compartment of the lower registry ID claims a path that two compartments
    // match, so take one whose ID sorts after that of agent.
    let bee = (0..64)
        .map(|at| format!("bee{at}"))
        .find(|name| {
            ok(f.one(&["compartment", "new", name, "--path", &format!("{name}/*")]));
            id(name) > agent
        })
        .unwrap();
    ok(f.one(&["compartment", "edit", &bee, "--add-path", NOTES]));
    let edit = failed(
        f.one(&[
            "compartment",
            "edit",
            "agent",
            "--remove-path",
            ".claude/*",
            "--add-path",
            ".claude/keep.md",
        ]),
        78,
    );
    assert!(
        edit.contains(&format!(
            "the new list would give \"{NOTES}\" to the compartment {bee}, but the check-in "
        )) && edit.contains(
            "it for the compartment agent, also after gos v purge removed its bytes there on 20"
        ),
        "{edit}"
    );
    f.verify();
}

/// `change link` admits a C with a purged working file as a member of a point, as a
/// commit point and a bind name the C that a working copy shows. It still refuses a
/// version of the code whose working file a purge removed, which no working copy can
/// show.
#[test]
fn a_point_may_name_a_c_with_a_purged_working_file_and_no_such_code() {
    let (f, [a1, ..], [n1, ..]) = notes_on_two_branches();
    ok(f.purge(&[]));
    let made = ok(f.one(&["change", "new", "-m", "x"]));
    let key = made
        .split(|c: char| !c.is_ascii_lowercase())
        .find(|word| word.len() == 32)
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    let linked = ok(f.one(&["change", "link", &key, "--checkin", &n1[..12]]));
    assert!(linked.contains(&format!("checkin agent {n1}")), "{linked}");
    let shown = ok(f.one(&["change", "show", &key]));
    assert!(shown.contains(&format!("checkin agent {n1}")), "{shown}");
    ok(f.one(&["update", &a1]));
    f.verify();
    let (f, _) = code_and_notes_share_a_path();
    let private = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.comment='priv'",
    )[0][0]
        .clone();
    ok(f.one(&["purge", "files", "n/p.md", "--branch", "B", "--yes"]));
    let made = ok(f.one(&["change", "new", "-m", "y"]));
    let key = made
        .split(|c: char| !c.is_ascii_lowercase())
        .find(|word| word.len() == 32)
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    let refusal = failed(
        f.one(&["change", "link", &key, "--checkin", &private[..12]]),
        74,
    );
    assert!(
        refusal.contains(&format!(
            "the check-in {private} cannot be a member of a point, because a point names only a check-in that a working copy can show: unavailable: n/p.md, purged on 20"
        )),
        "{refusal}"
    );
    f.verify();
}

/// `revert -r V` writes no byte of a working file of the code that a purge removed from
/// V. With `--path` it names the purge and changes nothing; a revert of the whole working
/// copy keeps the working file as it is and reverts the rest. `verify` passes, and later
/// writes go on.
#[test]
fn revert_writes_no_purged_byte_of_the_code() {
    let f = Fixture::alone();
    write(&f.one, "p.md", b"base\n");
    write(&f.one, "a.txt", b"a\n");
    ok(f.one(&["add", "--path", "p.md", "--path", "a.txt"]));
    ok(f.one(&["commit", "--branch", "W", "-m", "W1"]));
    write(&f.one, "p.md", &f.notes(1));
    write(&f.one, "a.txt", b"b\n");
    let b1 = code_of(&ok(f.one(&["commit", "--branch", "B", "-m", "B1"])));
    ok(f.one(&["rm", "--path", "p.md"]));
    ok(f.one(&["commit", "-m", "B2"]));
    ok(f.one(&["purge", "files", "p.md", "--branch", "B", "--yes"]));
    std::fs::remove_file(f.one.join("p.md")).unwrap();
    ok(f.one(&["update", "W"]));
    let revert = refused(f.one(&["revert", "-r", &b1, "--path", "p.md"]));
    assert!(
        revert.starts_with("p.md: purged on 20") && revert.contains("nothing was changed"),
        "{revert}"
    );
    assert_eq!(std::fs::read(f.one.join("p.md")).unwrap(), b"base\n");
    let whole = ok(f.one(&["revert", "-r", &b1]));
    assert!(whole.contains("KEPT     p.md: purged on 20"), "{whole}");
    assert_eq!(std::fs::read(f.one.join("p.md")).unwrap(), b"base\n");
    assert_eq!(std::fs::read(f.one.join("a.txt")).unwrap(), b"b\n");
    assert_eq!(found(&f.repo, std::slice::from_ref(&f.marker)), 0);
    f.verify();
    ok(f.one(&["undo"]));
    assert_eq!(std::fs::read(f.one.join("a.txt")).unwrap(), b"a\n");
    f.verify();
}

/// Over a Git worktree `revert -r V --path PATH` of a working file of the code that a
/// purge removed from V names the purge and changes nothing, and `verify` passes.
#[test]
fn revert_over_git_writes_no_purged_byte_of_the_code() {
    let f = Fixture::alone();
    write(&f.one, "p.md", b"base\n");
    write(&f.one, "a.txt", b"a\n");
    ok(f.one(&["add", "--path", "p.md", "--path", "a.txt"]));
    ok(f.one(&["commit", "--branch", "W", "-m", "W1"]));
    write(&f.one, "p.md", &f.notes(1));
    let b1 = code_of(&ok(f.one(&["commit", "--branch", "B", "-m", "B1"])));
    ok(f.one(&["rm", "--path", "p.md"]));
    ok(f.one(&["commit", "-m", "B2"]));
    ok(f.one(&["purge", "files", "p.md", "--branch", "B", "--yes"]));
    std::fs::remove_file(f.one.join("p.md")).unwrap();
    ok(f.one(&["update", "W"]));
    git_worktree(&f.one);
    let revert = refused(f.one(&["revert", "-r", &b1, "--path", "p.md"]));
    assert!(
        revert.starts_with("p.md: purged on 20") && revert.contains("nothing was changed"),
        "{revert}"
    );
    assert_eq!(std::fs::read(f.one.join("p.md")).unwrap(), b"base\n");
    let status = ok(f.one(&["status"]));
    assert!(!status.contains("interrupted"), "{status}");
    f.verify();
}
