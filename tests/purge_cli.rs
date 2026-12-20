//! Check `gos v purge` through fresh processes, by the acceptance cases PRG-T01 to
//! PRG-T11 of the purge amendment of the specification.
//!
//! Each case writes a marker of 32 random bytes into three versions of `notes.md` on
//! the private branch `agent`, which starts at the empty first commit. It then looks
//! for the marker in the SQLite file, its WAL and its shared-memory file, both as
//! written and as 32 bytes of each compressed blob that the SQLite file held before the
//! purge.
//!
//! PRG-T12 needs the points of the planned changes, which this build lacks, so no test
//! covers it. The ignored tests need the pinned Fossil reference; run them with
//! `just purge-oracle`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The message of a purge whose wipe a reader blocked.
const BLOCKED: &str = "purged, but the WAL still holds old pages; close the other gos processes and run gos v purge --finish";

/// A fixture home with a repository and the working copy `work` at `root`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The root of the working copy.
    root: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The marker of 32 random bytes.
    marker: Vec<u8>,
}

/// Require a successful exit.
fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Give the standard error of an output as text.
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Give the standard output of an output as text.
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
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

/// Run SQL on a SQLite file.
fn sql(repo: &Path, statements: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch(statements).await.unwrap();
        });
}

/// Read the rows of one query, each cell as text.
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

/// Give the windows of 32 bytes to look for: the marker, and 32 bytes from the middle
/// of each stored blob of `notes.md`.
fn needles(f: &Fixture) -> Vec<Vec<u8>> {
    needles_of(f, &["notes.md"])
}

/// Give the marker, and 32 bytes from the middle of each stored blob of the paths that
/// holds 32 bytes or more.
fn needles_of(f: &Fixture, paths: &[&str]) -> Vec<Vec<u8>> {
    let mut needles = vec![f.marker.clone()];
    let names = paths
        .iter()
        .map(|path| format!("'{path}'"))
        .collect::<Vec<_>>()
        .join(",");
    for row in rows(
        &f.repo,
        &format!(
            "SELECT b.content FROM blob b WHERE b.rid IN (SELECT fid FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name IN ({names}))"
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

/// Count the needles in the SQLite file, its WAL and its shared-memory file.
fn found(repo: &Path, needles: &[Vec<u8>]) -> usize {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| found_in(&beside(repo, suffix), needles))
        .sum()
}

/// Give the path of the SQLite file with a suffix, such as `-wal`.
fn beside(repo: &Path, suffix: &str) -> PathBuf {
    let mut name = repo.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Count the needles in one file, or 0 when the file is missing.
///
/// A child process reads the file. When this process closed a descriptor of the file,
/// POSIX would drop each fcntl lock that it holds there, such as the read lock of an
/// open test connection.
fn found_in(path: &Path, needles: &[Vec<u8>]) -> usize {
    if !path.exists() {
        return 0;
    }
    let bytes = ok(Command::new("cat").arg(path).output().unwrap()).stdout;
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

/// Open a connection to the SQLite file and end one read on it, so that the WAL
/// outlives each `gos` process while the connection stays open.
fn open_reader(
    runtime: &tokio::runtime::Runtime,
    repo: &Path,
    begin: bool,
) -> (libsql::Database, libsql::Connection) {
    runtime.block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        if begin {
            connection.execute("BEGIN", ()).await.unwrap();
        }
        let mut rows = connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        rows.next().await.unwrap();
        drop(rows);
        (database, connection)
    })
}

impl Fixture {
    /// Make a repository and open the working copy `work` at an empty root.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo.fossil");
        let fixture = Self {
            _temp: temp,
            home,
            root,
            repo,
            marker: random_marker(),
        };
        let repo = fixture.repo.to_str().unwrap().to_owned();
        let root = fixture.root.to_str().unwrap().to_owned();
        ok(fixture.gos(&["init", "--date-override", "2026-11-20 00:00:00", &repo]));
        ok(fixture.gos(&[
            "open",
            "--repository",
            &repo,
            "--checkout",
            "work",
            "--root",
            &root,
        ]));
        fixture
    }

    /// Run `gos v` with arguments in a folder.
    fn gos_in(&self, dir: &Path, args: &[&str]) -> Output {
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
            .arg("v")
            .args(args)
            .output()
            .unwrap()
    }

    /// Run `gos v` with arguments in the root of `work`.
    fn gos(&self, args: &[&str]) -> Output {
        self.gos_in(&self.root, args)
    }

    /// Give the bytes of version `n` of `notes.md`.
    fn notes(&self, n: u8) -> Vec<u8> {
        let mut bytes = format!("notes version {n}\n").into_bytes();
        bytes.extend_from_slice(&self.marker);
        bytes.extend_from_slice(b"\nend\n");
        bytes
    }

    /// Write a working file.
    fn write(&self, path: &str, bytes: &[u8]) {
        std::fs::write(self.root.join(path), bytes).unwrap();
    }

    /// Commit three versions of `notes.md` beside `keep.txt` on the private branch
    /// `agent`, which starts at the empty first commit.
    fn three_versions(&self) {
        self.write("keep.txt", b"keep\n");
        ok(self.gos(&["add", "--path", "keep.txt"]));
        for n in 1..=3 {
            self.write("notes.md", &self.notes(n));
            if n == 1 {
                ok(self.gos(&["add", "--path", "notes.md"]));
                ok(self.gos(&["commit", "--branch", "agent", "-m", "v1"]));
            } else {
                ok(self.gos(&["commit", "-m", &format!("v{n}")]));
            }
        }
    }

    /// Remove `notes.md` from the tip with `rm` and a commit.
    fn remove_from_tip(&self) {
        ok(self.gos(&["rm", "--path", "notes.md"]));
        std::fs::remove_file(self.root.join("notes.md")).unwrap();
        ok(self.gos(&["commit", "-m", "gone"]));
    }

    /// Give the hash of each check-in, in RID order.
    fn checkins(&self) -> Vec<String> {
        rows(
            &self.repo,
            "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' ORDER BY b.rid",
        )
        .into_iter()
        .map(|row| row[0].clone())
        .collect()
    }

    /// Give the hash of the check-in with a comment.
    fn checkin(&self, comment: &str) -> String {
        rows(
            &self.repo,
            &format!(
                "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='{comment}'"
            ),
        )[0][0]
            .clone()
    }

    /// Require that `gos v verify` passes.
    fn verify(&self) {
        let repo = self.repo.to_str().unwrap().to_owned();
        ok(self.gos(&["verify", "--repository", &repo]));
    }

    /// Run `gos v verify` on a SQLite file.
    fn verify_file(&self, repo: &Path) -> Output {
        self.gos(&["verify", "--repository", repo.to_str().unwrap()])
    }

    /// Copy the SQLite file, which no process holds open.
    fn copy(&self, name: &str) -> PathBuf {
        let target = self.home.join(name);
        std::fs::copy(&self.repo, &target).unwrap();
        target
    }
}

/// Make the history of PRG-T01, purge `notes.md`, and give the needles of the marker
/// taken before the purge, with the check-ins before it.
fn purged() -> (Fixture, Vec<Vec<u8>>, Vec<String>) {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let needles = needles(&f);
    assert!(needles.len() >= 2, "{needles:?}");
    let before = f.checkins();
    let purge = ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert!(
        stdout(&purge).starts_with("purge notes.md: removed 3 versions from 3 private commits"),
        "{}",
        stdout(&purge)
    );
    (f, needles, before)
}

#[test]
/// PRG-T01: the purge leaves no marker in the SQLite file or its WAL, `verify` passes,
/// and each commit keeps its hash.
fn a_purge_removes_every_version_and_keeps_each_hash() {
    let (f, needles, before) = purged();
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
    assert_eq!(f.checkins(), before);
    // No free page and no WAL frame is left.
    assert_eq!(
        rows(&f.repo, "PRAGMA freelist_count"),
        vec![vec!["0".to_owned()]]
    );
    // The record holds one row of `shun` and one of `g_purged` for each version, and no
    // unfinished wipe.
    assert_eq!(
        rows(&f.repo, "SELECT count(*),count(DISTINCT scom) FROM shun"),
        vec![vec!["3".to_owned(), "1".to_owned()]]
    );
    assert_eq!(
        rows(&f.repo, "SELECT scom FROM shun LIMIT 1")[0][0],
        "gossil purge"
    );
    assert!(
        rows(
            &f.repo,
            "SELECT 1 FROM config WHERE name='gossil-purge-unwiped'"
        )
        .is_empty()
    );
    // Later commits work.
    f.write("keep.txt", b"keep 2\n");
    ok(f.gos(&["commit", "-m", "after"]));
    f.verify();
}

#[test]
/// PRG-T02: `cat` of the path at each old commit prints `purged on DATE`, `cat` of
/// the other path works as before, and `purge list` prints the three hashes, the path
/// and the time. `diff` between two of the commits prints the tombstone too.
fn cat_prints_the_tombstone_and_list_prints_the_record() {
    let (f, _, _) = purged();
    for comment in ["v1", "v2", "v3"] {
        let commit = f.checkin(comment);
        let cat = f.gos(&["cat", "-r", &commit, "--path", "notes.md"]);
        assert_eq!(cat.status.code(), Some(1));
        assert!(
            stderr(&cat).starts_with("notes.md: purged on 20"),
            "{}",
            stderr(&cat)
        );
        assert!(cat.stdout.is_empty());
        let keep = ok(f.gos(&["cat", "-r", &commit, "--path", "keep.txt"]));
        assert_eq!(keep.stdout, b"keep\n");
    }
    let diff = ok(f.gos(&["diff", "--from", &f.checkin("v1"), "--to", &f.checkin("v2")]));
    assert!(stdout(&diff).starts_with("notes.md: purged on 20"));
    let list = ok(f.gos(&["purge", "list"]));
    let lines: Vec<String> = stdout(&list).lines().map(str::to_owned).collect();
    assert_eq!(lines.len(), 3);
    let hashes = rows(&f.repo, "SELECT artifact_hash FROM g_purged ORDER BY 1");
    for (line, hash) in lines.iter().zip(&hashes) {
        assert!(line.starts_with(&hash[0]), "{line}");
        assert!(line.ends_with(" notes.md"), "{line}");
    }
}

#[test]
/// `diff -r V` and `diff --from V --to W` name a working file of the code that a purge
/// removed from a version as `PATH: purged on DATE` on standard output, in the place of
/// each other line of the path, and exit with 0. Two purged versions of the path give one
/// line. A path that the working copy tracks with new bytes gets the line in the place of
/// its changes, and a pending add of the path prints `ADDED`.
fn diff_names_a_purged_working_file_of_the_code() {
    let (f, _, _) = purged();
    let (v1, v2) = (f.checkin("v1"), f.checkin("v2"));
    let line = |out: &Output| {
        let text = stdout(out);
        assert_eq!(text.matches("notes.md: purged on 20").count(), 1, "{text}");
        assert_eq!(text.matches("notes.md").count(), 1, "{text}");
        text
    };
    for extra in [&[][..], &["--brief"], &["-v"]] {
        let mut args = vec!["diff", "--from", &v1, "--to", &v2];
        args.extend_from_slice(extra);
        line(&ok(f.gos(&args)));
        let mut args = vec!["diff", "-r", &v1];
        args.extend_from_slice(extra);
        line(&ok(f.gos(&args)));
    }
    let last = f.checkin("v3");
    let gone = line(&ok(f.gos(&["diff", "--from", &last, "--to", "trunk"])));
    assert!(gone.contains("\nnotes.md: purged on 20"), "{gone}");
    // A pending add of new bytes prints `ADDED` for the path.
    f.write("notes.md", b"new notes\n");
    ok(f.gos(&["add", "--path", "notes.md"]));
    let added = stdout(&ok(f.gos(&["diff", "-r", &v1])));
    assert!(
        added.contains("ADDED    notes.md") && !added.contains("purged on"),
        "{added}"
    );
    // A tracked path names the purge in the place of its changes, and in the place of
    // MISSING when its working file is gone.
    ok(f.gos(&["commit", "-m", "new notes"]));
    line(&ok(f.gos(&["diff", "-r", &v1])));
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    let missing = line(&ok(f.gos(&["diff", "-r", &v1])));
    assert!(!missing.contains("MISSING"), "{missing}");
    f.write("notes.md", b"new notes\n");
    f.verify();
}

#[test]
/// `diff --from V --to W` prints nothing for a path that V and W hold with the same
/// purged bytes, as for each path with the same bytes in both versions.
fn diff_prints_nothing_for_the_same_purged_bytes_in_both_versions() {
    let f = Fixture::new();
    f.write("keep.txt", b"keep\n");
    f.write("notes.md", &f.notes(1));
    ok(f.gos(&["add", "--path", "keep.txt", "--path", "notes.md"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    f.write("keep.txt", b"keep 2\n");
    ok(f.gos(&["commit", "-m", "v2"]));
    f.remove_from_tip();
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    let diff = stdout(&ok(f.gos(&[
        "diff",
        "--from",
        &f.checkin("v1"),
        "--to",
        &f.checkin("v2"),
    ])));
    assert!(
        diff.contains("keep.txt") && !diff.contains("notes.md"),
        "{diff}"
    );
    f.verify();
}

#[test]
/// PRG-T03, without stock Fossil: each `mlink` row of the path has `fid` 0.
fn each_link_of_the_path_names_no_artifact() {
    let (f, _, _) = purged();
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*),sum(fid),sum(pid) FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='notes.md'"
        ),
        vec![vec!["4".to_owned(), "0".to_owned(), "0".to_owned()]]
    );
}

#[test]
/// PRG-T04: `--dry-run` and a purge with neither flag print the hashes and commits,
/// and leave every byte of the SQLite file as it was. The first exits 0, the second 1.
fn a_plan_changes_no_byte() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let before = std::fs::read(&f.repo).unwrap();
    let hashes = rows(
        &f.repo,
        "SELECT DISTINCT b.uuid FROM mlink m JOIN filename n ON n.fnid=m.fnid JOIN blob b ON b.rid=m.fid WHERE n.name='notes.md'",
    );
    for (flags, status) in [(&["--dry-run"][..], 0), (&[][..], 1)] {
        let mut args = vec!["purge", "files", "notes.md"];
        args.extend_from_slice(flags);
        let plan = f.gos(&args);
        assert_eq!(plan.status.code(), Some(status), "{}", stderr(&plan));
        let text = stdout(&plan);
        assert!(text.starts_with("purge notes.md: would remove 3 versions from 3 private commits"));
        for hash in &hashes {
            assert!(text.contains(&format!("  version {}\n", hash[0])), "{text}");
        }
        for comment in ["v1", "v2", "v3"] {
            assert!(text.contains(&format!("  commit  {}\n", f.checkin(comment))));
        }
        assert!(text.contains("Each backup made before the purge still holds these bytes"));
        assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    }
    f.verify();
}

#[test]
/// PRG-T05: a tip that still holds the path, a public path, bytes that another path
/// holds, and an open update journal each refuse before any effect, and name the cause.
fn each_refusal_names_its_cause_and_changes_nothing() {
    // The tip still holds the path.
    let f = Fixture::new();
    f.three_versions();
    let before = std::fs::read(&f.repo).unwrap();
    let refused = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains(&format!(
            "the tip {} of the branch agent still holds notes.md",
            f.checkin("v3")
        )),
        "{}",
        stderr(&refused)
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // Another path holds the same bytes, in a commit that the purge keeps.
    f.write("copy.md", &f.notes(3));
    ok(f.gos(&["add", "--path", "copy.md"]));
    ok(f.gos(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    ok(f.gos(&["commit", "-m", "copied"]));
    let before = std::fs::read(&f.repo).unwrap();
    let refused = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains(&format!(
            "are also the file copy.md of the commit {}",
            f.checkin("copied")
        )),
        "{}",
        stderr(&refused)
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // An open update journal.
    sql(
        &f.repo,
        &format!(
            "UPDATE g_checkout SET availability='recovering';\
             INSERT INTO g_journal SELECT checkout_id,'test',generation-1,pending_version-1,pending_version,generation,'{}',head,'pending' FROM g_checkout",
            f.checkin("v3")
        ),
    );
    let refused = f.gos(&["purge", "files", "notes.md", "--dry-run"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains("an update journal is open in the working copy work"),
        "{}",
        stderr(&refused)
    );
    // A public path: a commit on trunk names it.
    let p = Fixture::new();
    p.write("pub.txt", b"public\n");
    ok(p.gos(&["add", "--path", "pub.txt"]));
    ok(p.gos(&["commit", "-m", "shared"]));
    p.write("pub.txt", b"public 2\n");
    ok(p.gos(&["commit", "--branch", "agent", "-m", "private"]));
    let before = std::fs::read(&p.repo).unwrap();
    let refused = p.gos(&["purge", "files", "pub.txt", "--yes"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains(&format!(
            "the bytes are public, because the public commit {} names pub.txt",
            p.checkin("shared")
        )),
        "{}",
        stderr(&refused)
    );
    assert_eq!(std::fs::read(&p.repo).unwrap(), before);
    // A path that no private commit names.
    let refused = p.gos(&["purge", "files", "none.txt", "--dry-run"]);
    assert!(stderr(&refused).contains("no private commit names none.txt"));
}

#[test]
/// PRG-T06: a second working copy that shows a commit with the path blocks the purge,
/// which names it. After `gos v update` there, the purge runs, and the working file is
/// gone from the second folder.
fn a_second_working_copy_blocks_the_purge_until_it_moves() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let second = f.home.join("second");
    std::fs::create_dir(&second).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    let v2 = f.checkin("v2");
    ok(f.gos(&[
        "open",
        "--repository",
        &repo,
        "--checkout",
        "second",
        "--root",
        second.to_str().unwrap(),
        &v2,
    ]));
    assert!(second.join("notes.md").exists());
    let refused = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(refused.status.code(), Some(1));
    let text = stderr(&refused);
    assert!(
        text.contains("a working copy still shows notes.md"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "the working copy second: run gos v update in {}",
            second.canonicalize().unwrap().display()
        )),
        "{text}"
    );
    assert!(!text.contains("the working copy work:"), "{text}");
    ok(f.gos_in(&second, &["update"]));
    assert!(!second.join("notes.md").exists());
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    f.verify();
    ok(f.gos_in(&second, &["status"]));
}

#[test]
/// PRG-T07: saved undo state that holds the path goes with the purge, and `undo`
/// reports that no undo is available. A move from v3 back to the tip saves the bytes
/// of `notes.md` that it deletes.
fn the_purge_clears_the_saved_undo_state() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    ok(f.gos(&["update", &f.checkin("v3")]));
    ok(f.gos(&["update"]));
    assert!(!f.root.join("notes.md").exists());
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*) FROM g_file_undo WHERE pathname='notes.md' AND content IS NOT NULL"
        ),
        vec![vec!["1".to_owned()]]
    );
    let needles = needles(&f);
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(found(&f.repo, &needles), 0);
    let undo = f.gos(&["undo"]);
    assert_eq!(undo.status.code(), Some(1));
    assert!(
        stderr(&undo).contains("nothing to undo"),
        "{}",
        stderr(&undo)
    );
    f.verify();
}

#[test]
/// PRG-T08: a reader of another process blocks the wipe. The purge exits 1 and names
/// `gos v purge --finish`, each later command and `verify` report the unfinished
/// wipe, and after the reader closes, `--finish` empties the WAL, deletes the row, and
/// leaves no marker.
fn a_blocked_wipe_is_reported_until_purge_finish() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let needles = needles(&f);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (database, connection) = open_reader(&runtime, &f.repo, true);
    let purge = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(purge.status.code(), Some(1), "{}", stderr(&purge));
    assert!(stderr(&purge).contains(BLOCKED), "{}", stderr(&purge));
    // The reader keeps the old pages in the SQLite file, but secure_delete wrote zeros
    // over each freed page in the WAL.
    let wal = beside(&f.repo, "-wal");
    assert!(wal.exists());
    assert_eq!(found_in(&wal, &needles), 0);
    assert!(found_in(&f.repo, &needles) > 0);
    let note = "the wipe of a purge is unfinished";
    let status = ok(f.gos(&["status"]));
    assert!(stderr(&status).contains(note), "{}", stderr(&status));
    let repo = f.repo.to_str().unwrap().to_owned();
    let verify = f.gos(&["verify", "--repository", &repo]);
    assert_eq!(verify.status.code(), Some(1));
    assert!(stderr(&verify).contains(note), "{}", stderr(&verify));
    // A write tries the wipe again without waiting, and goes on with the note.
    f.write("keep.txt", b"keep 2\n");
    let commit = ok(f.gos(&["commit", "-m", "during"]));
    assert!(stderr(&commit).contains(note), "{}", stderr(&commit));
    let blocked = f.gos(&["purge", "--finish"]);
    assert_eq!(blocked.status.code(), Some(1));
    // The reader ends its read and stays open, so the WAL outlives `--finish`.
    runtime.block_on(async { connection.execute("COMMIT", ()).await.unwrap() });
    let finish = ok(f.gos(&["purge", "--finish"]));
    assert!(stdout(&finish).contains("the wipe of the purge is finished"));
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    assert_eq!(found(&f.repo, &needles), 0);
    drop(connection);
    drop(database);
    f.verify();
    assert_eq!(
        stdout(&ok(f.gos(&["purge", "--finish"]))),
        "no wipe of a purge is unfinished\n"
    );
}

#[test]
/// While another connection stays open, the WAL outlives each `gos` process and holds
/// the purged bytes. The purge then leaves the WAL in place, empty, and no marker.
fn a_purge_empties_a_wal_that_outlives_it() {
    let f = Fixture::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (database, connection) = open_reader(&runtime, &f.repo, false);
    f.three_versions();
    f.remove_from_tip();
    let needles = needles(&f);
    let wal = beside(&f.repo, "-wal");
    assert!(wal.exists());
    assert!(found_in(&wal, &needles) > 0);
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    assert_eq!(found(&f.repo, &needles), 0);
    drop(connection);
    drop(database);
    f.verify();
}

#[test]
/// PRG-T09: a commit of the same bytes after the purge is refused and names the purge.
fn the_purged_bytes_are_not_stored_again() {
    let (f, needles, _) = purged();
    f.write("notes.md", &f.notes(2));
    ok(f.gos(&["add", "--path", "notes.md"]));
    let refused = f.gos(&["commit", "-m", "again"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains("of notes.md, which gos v purge removed on 20"),
        "{}",
        stderr(&refused)
    );
    // An update to a commit that held the path refuses before any write.
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    ok(f.gos(&["rm", "--path", "notes.md"]));
    let update = f.gos(&["update", &f.checkin("v2")]);
    assert_eq!(update.status.code(), Some(1));
    assert!(
        stderr(&update).contains("holds notes.md, which gos v purge removed on 20"),
        "{}",
        stderr(&update)
    );
    assert!(!f.root.join("notes.md").exists());
    assert_eq!(found(&f.repo, &needles[..1]), 0);
    f.verify();
}

#[test]
/// PRG-T11, without stock Fossil: `verify` refuses a shun row with no purge and a
/// deleted `g_purged` row, and names the hash.
fn verify_refuses_a_stray_shun_and_a_lost_record() {
    let (f, _, _) = purged();
    let keep = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename n ON n.fnid=m.fnid WHERE n.name='keep.txt'",
    )[0][0]
        .clone();
    let stray = f.copy("stray.fossil");
    sql(
        &stray,
        &format!("INSERT INTO shun(uuid,mtime,scom) VALUES('{keep}',1,'stock')"),
    );
    let refused = f.verify_file(&stray);
    assert_eq!(refused.status.code(), Some(74));
    assert!(
        stderr(&refused).contains(&format!("the shun row of {keep} has no row in g_purged")),
        "{}",
        stderr(&refused)
    );
    let lost = f.copy("lost.fossil");
    let hash = rows(&lost, "SELECT artifact_hash FROM g_purged LIMIT 1")[0][0].clone();
    sql(
        &lost,
        &format!("DELETE FROM g_purged WHERE artifact_hash='{hash}'"),
    );
    let refused = f.verify_file(&lost);
    assert_eq!(refused.status.code(), Some(74));
    assert!(stderr(&refused).contains(&hash), "{}", stderr(&refused));
}

/// The pinned Fossil reference.
fn reference() -> PathBuf {
    PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    )
}

/// Run the pinned Fossil reference through jlog in a folder.
fn fossil(f: &Fixture, args: &[&str]) -> Output {
    Command::new("jlog")
        .arg("run")
        .arg(reference())
        .args(args)
        .current_dir(&f.home)
        .env("HOME", &f.home)
        .env("FOSSIL_HOME", &f.home)
        .env("USER", "tester")
        .output()
        .unwrap()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
/// PRG-T03 and the stock reads: stock Fossil reads the purged SQLite file with
/// timeline, artifact and test-integrity. A stock rebuild of a copy writes the same
/// rows of `mlink`, `blob` and `shun`, and Gossil then refuses the copy with exit 78.
fn stock_fossil_reads_and_rebuilds_a_purged_file() {
    let (f, _, _) = purged();
    let repo = f.repo.to_str().unwrap().to_owned();
    let timeline = ok(fossil(&f, &["timeline", "-R", &repo]));
    assert!(stdout(&timeline).contains("gone"), "{}", stdout(&timeline));
    let artifact = ok(fossil(&f, &["artifact", &f.checkin("v2"), "-R", &repo]));
    assert!(stdout(&artifact).contains("F notes.md "));
    ok(fossil(&f, &["test-integrity", "-R", &repo]));
    let copy = f.copy("rebuilt.fossil");
    let copy_name = copy.to_str().unwrap().to_owned();
    ok(fossil(&f, &["rebuild", "-R", &copy_name]));
    for query in [
        // A rebuild numbers the filenames in the order of its crosslink, which follows an
        // unordered scan of `blob`, so the rows name each file by its name.
        "SELECT m.mid,m.fid,m.pmid,m.pid,n.name,m.pfnid,m.mperm,m.isaux FROM mlink m \
         JOIN filename n ON n.fnid=m.fnid ORDER BY 1,2,3,4,5",
        "SELECT rid,uuid,size FROM blob ORDER BY rid",
        "SELECT uuid,scom FROM shun ORDER BY uuid",
    ] {
        assert_eq!(rows(&f.repo, query), rows(&copy, query), "{query}");
    }
    assert_eq!(f.verify_file(&copy).status.code(), Some(78));
    f.verify();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
/// PRG-T10: a stock pull, private artifacts included, from a copy made before the
/// purge does not bring the purged bytes back, and `verify` passes.
fn a_stock_pull_from_an_old_copy_brings_nothing_back() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let needles = needles(&f);
    let old = f.copy("old.fossil");
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    let repo = f.repo.to_str().unwrap().to_owned();
    let url = format!("file://{}", old.display());
    let pull = fossil(&f, &["pull", &url, "--private", "-R", &repo]);
    assert!(pull.status.success(), "{}{}", stdout(&pull), stderr(&pull));
    assert_eq!(found(&f.repo, &needles), 0);
    assert!(
        rows(
            &f.repo,
            "SELECT 1 FROM blob WHERE uuid IN (SELECT artifact_hash FROM g_purged)"
        )
        .is_empty()
    );
    f.verify();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
/// PRG-T11: a stock `fossil purge artifacts` of another blob is refused by `verify`.
/// The catalog refuses the graveyard of the stock purge first; without it, the proof
/// refuses the ledger row of the purged blob.
fn verify_refuses_a_stock_purge_of_another_blob() {
    let (f, _, _) = purged();
    // The working copy then tracks another version of keep.txt, so the old one is a
    // file of the history only.
    f.write("keep.txt", b"keep 2\n");
    ok(f.gos(&["commit", "-m", "keep 2"]));
    let keep = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename n ON n.fnid=m.fnid WHERE n.name='keep.txt' AND b.size=5",
    )[0][0]
        .clone();
    let rid = rows(
        &f.repo,
        &format!("SELECT rid FROM blob WHERE uuid='{keep}'"),
    )[0][0]
        .clone();
    let copy = f.copy("stock-purge.fossil");
    let name = copy.to_str().unwrap().to_owned();
    let purge = fossil(&f, &["purge", "artifacts", &keep, "-R", &name]);
    assert!(
        purge.status.success(),
        "{}{}",
        stdout(&purge),
        stderr(&purge)
    );
    assert!(rows(&copy, &format!("SELECT 1 FROM blob WHERE uuid='{keep}'")).is_empty());
    // Stock purge adds its graveyard, the tables `purgeevent` and `purgeitem`, which the
    // catalog refuses first.
    let refused = f.verify_file(&copy);
    assert_eq!(refused.status.code(), Some(74));
    assert!(
        stderr(&refused).contains("unregistered persistent schema object: purgeevent"),
        "{}",
        stderr(&refused)
    );
    // Without the graveyard, the private ledger still names the RID of the purged blob,
    // and rule 7 of the public artifacts refuses it.
    sql(&copy, "DROP TABLE purgeitem; DROP TABLE purgeevent;");
    let refused = f.verify_file(&copy);
    assert_eq!(refused.status.code(), Some(74));
    assert!(
        stderr(&refused).contains(&format!(
            "the private ledger names the RID {rid}, which no artifact holds"
        )),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A path name can itself be the secret, and a stock clone copies the table `shun`. So
/// after a purge of a path whose name holds a marker, no `shun` row holds the name, and
/// only `g_purged` keeps it.
fn no_shun_row_names_the_purged_path() {
    let f = Fixture::new();
    let name = format!(
        "key-{}.txt",
        f.marker
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    f.write("keep.txt", b"keep\n");
    f.write(&name, &f.notes(1));
    ok(f.gos(&["add", "--path", "keep.txt", "--path", &name]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    ok(f.gos(&["rm", "--path", &name]));
    std::fs::remove_file(f.root.join(&name)).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    ok(f.gos(&["purge", "files", &name, "--yes"]));
    let shun = rows(&f.repo, "SELECT uuid,scom FROM shun");
    assert_eq!(shun.len(), 1);
    assert_eq!(shun[0][1], "gossil purge");
    assert!(!shun.iter().flatten().any(|cell| cell.contains(&name)));
    assert_eq!(
        rows(&f.repo, "SELECT path FROM g_purged"),
        vec![vec![name.clone()]]
    );
    f.verify();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
/// A stock `fossil clone FILE` copies the table `shun`. So the clone holds exactly the
/// `shun` rows that `g_purged` names, each with the fixed comment `gossil purge` and no
/// path, as the user guides say.
fn a_stock_clone_gets_the_shun_rows_of_a_purge() {
    let (f, _, _) = purged();
    let clone = f.home.join("clone.fossil");
    let url = format!("file://{}", f.repo.display());
    ok(fossil(&f, &["clone", &url, clone.to_str().unwrap()]));
    let expected: Vec<Vec<String>> = rows(
        &f.repo,
        "SELECT DISTINCT artifact_hash FROM g_purged ORDER BY 1",
    )
    .into_iter()
    .map(|row| vec![row[0].clone(), "gossil purge".to_owned()])
    .collect();
    assert_eq!(expected.len(), 3);
    assert_eq!(
        rows(&clone, "SELECT uuid,scom FROM shun ORDER BY uuid"),
        expected
    );
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just purge-oracle"]
/// A stock `fossil uv add` of the same bytes keeps a copy in the table `unversioned`,
/// which a sync sends. The purge refuses, names the unversioned file, and changes no
/// byte of the SQLite file.
fn a_purge_refuses_bytes_that_an_unversioned_file_holds() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    std::fs::write(f.home.join("uv.txt"), f.notes(1)).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    ok(fossil(&f, &["uv", "add", "uv.txt", "-R", &repo]));
    let before = std::fs::read(&f.repo).unwrap();
    let refused = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(refused.status.code(), Some(1), "{}", stdout(&refused));
    assert!(
        stderr(&refused).starts_with(
            "purge refuses: the bytes are public, because the unversioned file uv.txt holds the version"
        ),
        "{}",
        stderr(&refused)
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    assert!(rows(&f.repo, "SELECT 1 FROM g_purged").is_empty());
}

#[test]
/// PATH is from the root of the working copy, also from a subfolder: a purge run in
/// `sub/` of `notes.md` removes `notes.md` and keeps `sub/notes.md`.
fn a_purge_from_a_subfolder_names_the_path_from_the_root() {
    let f = Fixture::new();
    std::fs::create_dir(f.root.join("sub")).unwrap();
    f.write("notes.md", &f.notes(1));
    f.write("sub/notes.md", b"sub notes\n");
    ok(f.gos(&["add", "--path", "notes.md", "--path", "sub/notes.md"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    ok(f.gos(&["rm", "--path", "notes.md", "--path", "sub/notes.md"]));
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    std::fs::remove_file(f.root.join("sub/notes.md")).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    ok(f.gos_in(
        &f.root.join("sub"),
        &["purge", "files", "notes.md", "--yes"],
    ));
    assert_eq!(
        rows(&f.repo, "SELECT DISTINCT path FROM g_purged"),
        vec![vec!["notes.md".to_owned()]]
    );
    let kept = ok(f.gos(&["cat", "-r", &f.checkin("v1"), "--path", "sub/notes.md"]));
    assert_eq!(kept.stdout, b"sub notes\n");
    f.verify();
}

#[test]
/// `--branch NAME` limits the purge to the commits of one private branch, and the
/// versions of another branch stay.
fn a_branch_limits_the_purge() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    ok(f.gos(&["update", "trunk"]));
    f.write("notes.md", b"other notes\n");
    ok(f.gos(&["add", "--path", "notes.md"]));
    ok(f.gos(&["commit", "--branch", "agent2", "-m", "other"]));
    ok(f.gos(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    ok(f.gos(&["commit", "-m", "other gone"]));
    let purge = ok(f.gos(&["purge", "files", "notes.md", "--branch", "agent", "--yes"]));
    assert!(
        stdout(&purge).starts_with("purge notes.md: removed 3 versions from 3 private commits")
    );
    let other = ok(f.gos(&["cat", "-r", &f.checkin("other"), "--path", "notes.md"]));
    assert_eq!(other.stdout, b"other notes\n");
    let refused = f.gos(&[
        "purge",
        "files",
        "notes.md",
        "--branch",
        "agent",
        "--dry-run",
    ]);
    assert!(
        stderr(&refused).starts_with(
            "purge refuses: no version of notes.md in the selected commits holds bytes to purge; each one is empty or already purged, as gos v purge list shows"
        ),
        "{}",
        stderr(&refused)
    );
    f.verify();
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM g_purged"),
        vec![vec!["4".to_owned()]]
    );
    f.verify();
}

#[test]
/// A revert would save the working bytes that it replaces for undo. When they are bytes
/// that a purge removed, the revert refuses before any effect and names the purge, and
/// the next commit and `verify` pass.
fn a_revert_of_purged_bytes_is_refused() {
    let (f, needles, _) = purged();
    f.write("notes.md", b"clean notes\n");
    ok(f.gos(&["add", "--path", "notes.md"]));
    ok(f.gos(&["commit", "-m", "clean"]));
    f.write("notes.md", &f.notes(2));
    let before = std::fs::read(&f.repo).unwrap();
    let revert = f.gos(&["revert"]);
    assert_eq!(revert.status.code(), Some(1), "{}", stderr(&revert));
    let text = stderr(&revert);
    assert!(
        text.contains("revert refuses: the working file notes.md"),
        "{text}"
    );
    assert!(text.contains("which gos v purge removed on 20"), "{text}");
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    assert_eq!(std::fs::read(f.root.join("notes.md")).unwrap(), f.notes(2));
    assert_eq!(found(&f.repo, &needles[..1]), 0);
    f.write("notes.md", b"clean notes 2\n");
    ok(f.gos(&["commit", "-m", "after"]));
    f.verify();
}

#[test]
/// One purge of two paths that hold the same bytes removes both: the blob goes once,
/// with one row of `shun` and one row of `g_purged` for each path, and `cat` of either
/// path prints that it was purged.
fn one_purge_removes_two_paths_with_the_same_bytes() {
    let f = Fixture::new();
    f.write("keep.txt", b"keep\n");
    f.write("a.md", &f.notes(1));
    f.write("b.md", &f.notes(1));
    ok(f.gos(&[
        "add", "--path", "keep.txt", "--path", "a.md", "--path", "b.md",
    ]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "both"]));
    ok(f.gos(&["rm", "--path", "a.md"]));
    ok(f.gos(&["rm", "--path", "b.md"]));
    std::fs::remove_file(f.root.join("a.md")).unwrap();
    std::fs::remove_file(f.root.join("b.md")).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    let needles = needles_of(&f, &["a.md", "b.md"]);
    // Each path alone is refused, because the other path keeps the bytes.
    let alone = f.gos(&["purge", "files", "a.md", "--dry-run"]);
    assert!(
        stderr(&alone).contains("are also the file b.md"),
        "{}",
        stderr(&alone)
    );
    ok(f.gos(&["purge", "files", "a.md", "b.md", "--yes"]));
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM shun"),
        vec![vec!["1".to_owned()]]
    );
    assert_eq!(
        rows(&f.repo, "SELECT path FROM g_purged ORDER BY path"),
        vec![vec!["a.md".to_owned()], vec!["b.md".to_owned()]]
    );
    let both = f.checkin("both");
    for path in ["a.md", "b.md"] {
        let cat = f.gos(&["cat", "-r", &both, "--path", path]);
        assert_eq!(cat.status.code(), Some(1));
        assert!(
            stderr(&cat).starts_with(&format!("{path}: purged on 20")),
            "{}",
            stderr(&cat)
        );
    }
    assert_eq!(
        ok(f.gos(&["cat", "-r", &both, "--path", "keep.txt"])).stdout,
        b"keep\n"
    );
}

#[test]
/// The empty version is never purged or shunned: the plan says that it stays, and an
/// empty working file at another path commits afterwards.
fn the_empty_version_is_kept() {
    let f = Fixture::new();
    f.write("keep.txt", b"keep\n");
    f.write("e.md", b"");
    ok(f.gos(&["add", "--path", "keep.txt", "--path", "e.md"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "empty"]));
    f.write("e.md", &f.notes(1));
    ok(f.gos(&["commit", "-m", "secret"]));
    ok(f.gos(&["rm", "--path", "e.md"]));
    std::fs::remove_file(f.root.join("e.md")).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    let needles = needles_of(&f, &["e.md"]);
    let purge = ok(f.gos(&["purge", "files", "e.md", "--yes"]));
    let text = stdout(&purge);
    assert!(
        text.starts_with("purge e.md: removed 1 versions from 2 private commits"),
        "{text}"
    );
    assert!(text.contains("  keeps the empty version "), "{text}");
    assert_eq!(found(&f.repo, &needles), 0);
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM shun"),
        vec![vec!["1".to_owned()]]
    );
    let empty = ok(f.gos(&["cat", "-r", &f.checkin("empty"), "--path", "e.md"]));
    assert!(empty.stdout.is_empty());
    f.write("other.md", b"");
    ok(f.gos(&["add", "--path", "other.md"]));
    ok(f.gos(&["commit", "-m", "another empty file"]));
    f.verify();
}

/// Revert `keep.txt` after writing the bytes of version 3 of `notes.md` into it, so
/// that the saved undo row of `keep.txt` holds them.
fn save_notes_under_keep(f: &Fixture) {
    f.write("keep.txt", &f.notes(3));
    ok(f.gos(&["revert", "--path", "keep.txt"]));
    assert_eq!(std::fs::read(f.root.join("keep.txt")).unwrap(), b"keep\n");
}

#[test]
/// A saved undo row of another path that holds the purged bytes goes with the purge,
/// so the marker is gone and `undo` does not bring the bytes back.
fn the_purge_clears_purged_bytes_saved_at_another_path() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    save_notes_under_keep(&f);
    let needles = needles(&f);
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(found(&f.repo, &needles), 0);
    let undo = f.gos(&["undo"]);
    assert_eq!(undo.status.code(), Some(1));
    assert!(
        stderr(&undo).contains("nothing to undo"),
        "{}",
        stderr(&undo)
    );
    assert_eq!(std::fs::read(f.root.join("keep.txt")).unwrap(), b"keep\n");
    f.verify();
}

#[test]
/// A redo would save the working bytes that it replaces. When they are purged bytes,
/// the redo refuses before any effect and names the purge.
fn a_redo_of_purged_bytes_is_refused() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    save_notes_under_keep(&f);
    ok(f.gos(&["undo"]));
    assert_eq!(std::fs::read(f.root.join("keep.txt")).unwrap(), f.notes(3));
    let needles = needles(&f);
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(found(&f.repo, &needles), 0);
    let before = std::fs::read(&f.repo).unwrap();
    let redo = f.gos(&["redo"]);
    assert_eq!(redo.status.code(), Some(1), "{}", stderr(&redo));
    let text = stderr(&redo);
    assert!(
        text.contains("redo refuses: the working file keep.txt"),
        "{text}"
    );
    assert!(text.contains("which gos v purge removed on 20"), "{text}");
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    assert_eq!(std::fs::read(f.root.join("keep.txt")).unwrap(), f.notes(3));
    assert_eq!(found(&f.repo, &needles), 0);
    f.write("keep.txt", b"keep\n");
    f.verify();
}

#[test]
/// `verify` refuses a saved undo row of any path that holds purged bytes, and names
/// the hash.
fn verify_refuses_purged_bytes_saved_at_another_path() {
    let (f, _, _) = purged();
    // A revert of keep.txt saves a row of keep.txt, whose bytes the copy then changes.
    f.write("keep.txt", b"edited\n");
    ok(f.gos(&["revert", "--path", "keep.txt"]));
    let copy = f.copy("saved.fossil");
    let hash = rows(&copy, "SELECT artifact_hash FROM g_purged LIMIT 1")[0][0].clone();
    let bytes = (1..=3)
        .map(|n| f.notes(n))
        .find(|bytes| sha3_hex(bytes) == hash)
        .expect("a version with the purged hash");
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    sql(
        &copy,
        &format!(
            "UPDATE g_file_undo SET content=x'{hex}' WHERE checkout_id='work' AND pathname='keep.txt'"
        ),
    );
    let refused = f.verify_file(&copy);
    assert_eq!(refused.status.code(), Some(74));
    let text = stderr(&refused);
    assert!(
        text.contains(&format!(
            "the saved undo state of the working copy work holds, at keep.txt, the bytes of the purged artifact {hash}"
        )),
        "{text}"
    );
}

/// Give the SHA3-256 hash of bytes in lowercase hexadecimal.
fn sha3_hex(bytes: &[u8]) -> String {
    gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap())
}

#[test]
/// A kept version stored as a delta of a removed one is stored in full first: v1 of
/// `notes.md` on `agent` is a delta of v2 on `agent2`, and a purge of `agent2` keeps
/// v1 readable.
fn a_kept_delta_of_a_removed_version_is_stored_in_full() {
    let f = Fixture::new();
    f.write("keep.txt", b"keep\n");
    f.write("notes.md", &f.notes(1));
    ok(f.gos(&["add", "--path", "keep.txt", "--path", "notes.md"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    f.write("notes.md", &f.notes(2));
    ok(f.gos(&["commit", "--branch", "agent2", "-m", "v2"]));
    ok(f.gos(&["rm", "--path", "notes.md"]));
    std::fs::remove_file(f.root.join("notes.md")).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    let v1 = sha3_hex(&f.notes(1));
    let v2 = sha3_hex(&f.notes(2));
    assert_eq!(
        rows(
            &f.repo,
            &format!(
                "SELECT count(*) FROM delta d JOIN blob a ON a.rid=d.rid JOIN blob b ON b.rid=d.srcid WHERE a.uuid='{v1}' AND b.uuid='{v2}'"
            )
        ),
        vec![vec!["1".to_owned()]],
        "v1 must be a delta of v2 before the purge"
    );
    let purge = ok(f.gos(&["purge", "files", "notes.md", "--branch", "agent2", "--yes"]));
    assert!(stdout(&purge).contains(&format!("  version {v2}\n")));
    assert!(!stdout(&purge).contains(&v1));
    assert_eq!(
        rows(
            &f.repo,
            &format!("SELECT count(*) FROM delta d JOIN blob a ON a.rid=d.rid WHERE a.uuid='{v1}'")
        ),
        vec![vec!["0".to_owned()]]
    );
    let cat = ok(f.gos(&["cat", "-r", &f.checkin("v1"), "--path", "notes.md"]));
    assert_eq!(cat.stdout, f.notes(1));
    f.verify();
}

#[test]
/// `--help` after the form prints the usage, and `list` and `--finish` give the
/// refusal of a repository that cannot open. The help table answers a plain
/// `purge --help`.
fn help_and_a_missing_repository() {
    let f = Fixture::new();
    let help = ok(f.gos(&["purge", "files", "notes.md", "--help"]));
    assert!(
        stdout(&help).starts_with("Usage: gossil vcs purge files"),
        "{}",
        stdout(&help)
    );
    let missing = f.home.join("missing.fossil");
    let missing = missing.to_str().unwrap();
    for args in [
        &["purge", "list", "--repository", missing][..],
        &["purge", "--finish", "--repository", missing],
    ] {
        let refused = f.gos(args);
        assert!(!refused.status.success(), "{args:?}");
        assert!(!stderr(&refused).is_empty(), "{args:?}");
    }
}

#[test]
/// `--branch NAME` of a branch with no private commit that names the path is refused.
fn a_branch_without_the_path_is_refused() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let refused = f.gos(&[
        "purge",
        "files",
        "notes.md",
        "--branch",
        "other",
        "--dry-run",
    ]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused)
            .starts_with("purge refuses: no private commit of the branch other names notes.md"),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A private version whose bytes are a public artifact, because a public commit holds
/// them at another path, is refused.
fn a_version_that_is_a_public_artifact_is_refused() {
    let f = Fixture::new();
    f.write("pub.txt", &f.notes(1));
    ok(f.gos(&["add", "--path", "pub.txt"]));
    ok(f.gos(&["commit", "-m", "shared"]));
    f.write("notes.md", &f.notes(1));
    ok(f.gos(&["add", "--path", "notes.md"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    f.remove_from_tip();
    let before = std::fs::read(&f.repo).unwrap();
    let refused = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains("of notes.md is a public artifact"),
        "{}",
        stderr(&refused)
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
}

#[test]
/// A row of `unversioned` with the same hash, as `fossil uv add` writes, is refused.
/// The stock test `a_purge_refuses_bytes_that_an_unversioned_file_holds` checks the
/// row that stock Fossil writes.
fn a_version_that_an_unversioned_row_holds_is_refused() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let hash = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename n ON n.fnid=m.fnid WHERE n.name='notes.md' LIMIT 1",
    )[0][0]
        .clone();
    sql(
        &f.repo,
        &format!(
            "INSERT INTO unversioned(name,rcvid,mtime,hash,sz,encoding,content) VALUES('uv.txt',NULL,1,'{hash}',1,0,NULL)"
        ),
    );
    let refused = f.gos(&["purge", "files", "notes.md", "--dry-run"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).starts_with(
            "purge refuses: the bytes are public, because the unversioned file uv.txt holds the version"
        ),
        "{}",
        stderr(&refused)
    );
}

/// Give the bytes of a stored artifact that is not a delta.
fn artifact(repo: &Path, hash: &str) -> Vec<u8> {
    use std::io::Read;
    let hex = rows(
        repo,
        &format!("SELECT content FROM blob WHERE uuid='{hash}'"),
    )[0][0]
        .clone();
    let packed: Vec<u8> = (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[4..])
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[test]
/// A file whose bytes are the manifest of a check-in is the same artifact as the
/// check-in, so the purge refuses it.
fn a_version_that_is_also_a_check_in_is_refused() {
    let f = Fixture::new();
    f.write("keep.txt", b"keep\n");
    ok(f.gos(&["add", "--path", "keep.txt"]));
    ok(f.gos(&["commit", "--branch", "agent", "-m", "v1"]));
    let manifest = artifact(&f.repo, &f.checkin("v1"));
    f.write("m.txt", &manifest);
    ok(f.gos(&["add", "--path", "m.txt"]));
    ok(f.gos(&["commit", "-m", "copy"]));
    ok(f.gos(&["rm", "--path", "m.txt"]));
    std::fs::remove_file(f.root.join("m.txt")).unwrap();
    ok(f.gos(&["commit", "-m", "gone"]));
    let refused = f.gos(&["purge", "files", "m.txt", "--dry-run"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains(&format!(
            "the bytes of m.txt at {} are also another artifact",
            f.checkin("v1")
        )),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A working copy whose folder is gone and that shows the path blocks the purge, and
/// the refusal names `gos v close --force`.
fn a_working_copy_with_a_gone_folder_names_close() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let second = f.home.join("second");
    std::fs::create_dir(&second).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    let v2 = f.checkin("v2");
    ok(f.gos(&[
        "open",
        "--repository",
        &repo,
        "--checkout",
        "second",
        "--root",
        second.to_str().unwrap(),
        &v2,
    ]));
    let root = second.canonicalize().unwrap();
    std::fs::remove_dir_all(&second).unwrap();
    let refused = f.gos(&["purge", "files", "notes.md", "--dry-run"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused).contains(&format!(
            "the working copy second: its folder {} is gone, so run gos v close --force for it",
            root.display()
        )),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A manifest that names a hash with no blob and no purge of that path is refused by
/// `verify`, as after a stock purge.
fn verify_refuses_a_missing_artifact_that_no_purge_names() {
    let (f, _, _) = purged();
    let copy = f.copy("lost.fossil");
    sql(&copy, "DELETE FROM g_purged; DELETE FROM shun;");
    let refused = f.verify_file(&copy);
    assert_eq!(refused.status.code(), Some(74), "{}", stderr(&refused));
    assert!(
        stderr(&refused)
            .contains("of notes.md is missing, and no gos v purge of notes.md removed it"),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A public check-in that names a purged hash is refused by `verify` (rule 6).
fn verify_refuses_a_public_check_in_that_names_a_purged_hash() {
    let f = Fixture::new();
    f.write("pub.txt", b"public bytes\n");
    ok(f.gos(&["add", "--path", "pub.txt"]));
    ok(f.gos(&["commit", "-m", "shared"]));
    ok(f.gos(&["rm", "--path", "pub.txt"]));
    std::fs::remove_file(f.root.join("pub.txt")).unwrap();
    ok(f.gos(&["commit", "-m", "shared gone"]));
    let copy = f.copy("public.fossil");
    let row = rows(
        &copy,
        "SELECT b.uuid,b.rid FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename n ON n.fnid=m.fnid WHERE n.name='pub.txt'",
    )[0]
    .clone();
    let (hash, rid) = (&row[0], &row[1]);
    sql(
        &copy,
        &format!(
            "INSERT INTO g_purged(artifact_hash,path,purged_at) VALUES('{hash}','pub.txt','2026-12-09 00:00:00');
             INSERT INTO shun(uuid,mtime,scom) VALUES('{hash}',1,'gossil purge');
             DELETE FROM delta WHERE rid={rid} OR srcid={rid};
             DELETE FROM unclustered WHERE rid={rid};
             DELETE FROM unsent WHERE rid={rid};
             DELETE FROM blob WHERE rid={rid};
             UPDATE mlink SET fid=0 WHERE fid={rid};
             UPDATE mlink SET pid=0 WHERE pid={rid};"
        ),
    );
    let refused = f.verify_file(&copy);
    assert_eq!(refused.status.code(), Some(74), "{}", stderr(&refused));
    assert!(
        stderr(&refused).contains(&format!(
            "the public check-in {} names pub.txt at {hash}, which gos v purge removed",
            f.checkin("shared")
        )),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// A working copy whose head holds a purged file is refused (rule 5).
fn a_working_copy_that_shows_a_purged_file_is_refused() {
    let (f, _, _) = purged();
    let copy = f.copy("shown.fossil");
    sql(
        &copy,
        &format!(
            "UPDATE g_checkout SET head='{v2}';
             UPDATE g_vvar SET value=(SELECT rid FROM blob WHERE uuid='{v2}') WHERE name='checkout';
             UPDATE g_vvar SET value='{v2}' WHERE name='checkout-hash';",
            v2 = f.checkin("v2")
        ),
    );
    let refused = f.verify_file(&copy);
    assert_ne!(refused.status.code(), Some(0));
    assert!(
        stderr(&refused).contains(&format!(
            "the working copy work shows the version {}, whose file notes.md gos v purge removed",
            f.checkin("v2")
        )),
        "{}",
        stderr(&refused)
    );
}

#[test]
/// After a blocked purge, `purge list` notes the unfinished wipe. Once the reader is
/// gone, the next write finishes the wipe and prints no note.
fn a_write_finishes_a_blocked_wipe() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let needles = needles(&f);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (database, connection) = open_reader(&runtime, &f.repo, true);
    let purge = f.gos(&["purge", "files", "notes.md", "--yes"]);
    assert_eq!(purge.status.code(), Some(1), "{}", stderr(&purge));
    let list = ok(f.gos(&["purge", "list"]));
    assert!(
        stderr(&list).contains("the wipe of a purge is unfinished"),
        "{}",
        stderr(&list)
    );
    drop(connection);
    drop(database);
    f.write("keep.txt", b"keep 2\n");
    let commit = ok(f.gos(&["commit", "-m", "after"]));
    assert!(stderr(&commit).is_empty(), "{}", stderr(&commit));
    assert_eq!(
        stdout(&ok(f.gos(&["purge", "--finish"]))),
        "no wipe of a purge is unfinished\n"
    );
    assert_eq!(found(&f.repo, &needles), 0);
    f.verify();
}

#[test]
/// The purge deletes the row of the private ledger of each version that it removes, in
/// its transaction, and keeps the row of each private artifact that stays, such as the
/// manifests of the purged commits. `verify` then passes.
fn the_purge_deletes_the_ledger_row_of_each_removed_version() {
    let f = Fixture::new();
    f.three_versions();
    f.remove_from_tip();
    let removed = "SELECT DISTINCT m.fid FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='notes.md' AND m.fid>0";
    let count = |sql: &str| rows(&f.repo, sql)[0][0].clone();
    assert_eq!(
        count(&format!(
            "SELECT count(*) FROM g_private_ledger WHERE rid IN ({removed})"
        )),
        "3"
    );
    let kept = rows(
        &f.repo,
        &format!("SELECT rid FROM g_private_ledger WHERE rid NOT IN ({removed}) ORDER BY rid"),
    );
    ok(f.gos(&["purge", "files", "notes.md", "--yes"]));
    assert_eq!(
        count(
            "SELECT count(*) FROM g_private_ledger g WHERE NOT EXISTS(SELECT 1 FROM blob b WHERE b.rid=g.rid)"
        ),
        "0"
    );
    assert_eq!(
        rows(&f.repo, "SELECT rid FROM g_private_ledger ORDER BY rid"),
        kept
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM private p WHERE NOT EXISTS(SELECT 1 FROM g_private_ledger g WHERE g.rid=p.rid)"
        ),
        "0"
    );
    f.verify();
}
