//! Check `gos v capture --from PATH --as NAME`, through fresh processes (step 7, slice 1
//! of the compartment addressing amendment).
//!
//! A capture records a file or a folder from outside the working copy at
//! `.gossil/capture/NAME/` in a check-in C of a compartment. It writes no working file,
//! and no command shows a captured path as a working file. A commit keeps each captured
//! path, `cat` and a diff of two versions read it, and `purge files` removes it.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// A fixture home with a SQLite file, the working copy `one` at `one/`, the compartment
/// `agent` of `gos i init`, and a source folder `src/` outside each working copy.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no working copy holds.
    home: PathBuf,
    /// The root of the working copy `one`.
    one: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The source folder of the captures.
    src: PathBuf,
}

impl Fixture {
    /// Make the SQLite file, open `one` and run `gos i init` there.
    fn new() -> Self {
        let fixture = Self::bare();
        ok(fixture.run(&fixture.one, &["i", "init"]));
        fixture
    }

    /// Make the SQLite file and open `one`, with no compartment.
    fn bare() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let fixture = Self {
            _temp: temp,
            one: home.join("one"),
            repo: home.join("repo.gossil"),
            src: home.join("src"),
            home,
        };
        std::fs::create_dir_all(&fixture.src).unwrap();
        ok(fixture.run(&fixture.home, &["v", "init", &fixture.repo_text()]));
        fixture.open("one");
        fixture
    }

    /// The SQLite file as text.
    fn repo_text(&self) -> String {
        self.repo.to_str().unwrap().to_owned()
    }

    /// The source folder as text.
    fn src_text(&self) -> String {
        self.src.to_str().unwrap().to_owned()
    }

    /// Open a new working copy at `home/NAME`, and give its root.
    fn open(&self, name: &str) -> PathBuf {
        let root = self.home.join(name);
        std::fs::create_dir_all(&root).unwrap();
        ok(self.run(
            &self.home,
            &[
                "v",
                "open",
                "--repository",
                &self.repo_text(),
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
        Command::new(GOS)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    }

    /// Run `gos v capture` in the working copy `one`.
    fn capture(&self, from: &str, name: &str, more: &[&str]) -> Output {
        let mut args = vec!["v", "capture", "--from", from, "--as", name];
        args.extend_from_slice(more);
        self.run(&self.one, &args)
    }

    /// Run `gos v verify` on the SQLite file.
    fn verify(&self) {
        ok(self.run(
            &self.home,
            &["v", "verify", "--repository", &self.repo_text()],
        ));
    }

    /// The count of check-ins of the SQLite file.
    fn checkins(&self) -> String {
        rows(
            &self.repo,
            "SELECT CAST(count(*) AS TEXT) FROM event WHERE type='ci'",
        )[0]
        .clone()
    }

    /// The C of the compartment that a working copy shows.
    fn shown(&self, checkout: &str) -> Vec<String> {
        rows(
            &self.repo,
            &format!("SELECT head FROM g_checkout_compartment WHERE checkout_id='{checkout}'"),
        )
    }

    /// The status lines of a working copy after the legend.
    fn status(&self, root: &Path) -> Vec<String> {
        ok(self.run(root, &["v", "status"]))
            .lines()
            .skip(1)
            .map(str::to_owned)
            .collect()
    }
}

/// Write a file, with its folders.
fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Read the first column of each row of a query, as text.
fn rows(repo: &Path, sql: &str) -> Vec<String> {
    let repo = repo.to_owned();
    let sql = sql.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(&sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                values.push(row.get::<String>(0).unwrap());
            }
            values
        })
}

/// Check that a command passed, and give its standard output.
fn ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "status {:?}\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Check that a command failed with status 1, and give its standard error.
fn refused(out: Output) -> String {
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stderr).unwrap()
}

/// The full hash of the new C in the output of a capture.
fn captured_c(out: &str) -> String {
    let line = out
        .lines()
        .find(|line| line.starts_with("Captured "))
        .unwrap_or_else(|| panic!("no capture: {out}"));
    line.rsplit(' ').next().unwrap().to_owned()
}

/// The hash of the C of the compartment `agent` in the output of a commit.
fn c_of(out: &str) -> String {
    out.lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment agent: "))
        .unwrap_or_else(|| panic!("no C: {out}"))
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned()
}

/// A folder is recorded with each regular file below it, a symbolic link and a FIFO are
/// skipped and listed, the mode `x` is kept, and `cat` prints a captured path from any
/// folder. A second capture with no change records nothing and exits 1 (P1, P2, P3, P5,
/// P6, P17, R4).
#[test]
fn a_folder_is_recorded_and_read_back() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "t.jsonl", "line 1\n");
    write(&f.src, "sub/a.txt", "a\n");
    write(&f.src, "run.sh", "#!/bin/sh\n");
    std::fs::set_permissions(f.src.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("t.jsonl", f.src.join("link")).unwrap();
    let fifo = std::ffi::CString::new(f.src.join("pipe").to_str().unwrap()).unwrap();
    // SAFETY: the name is a live NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    let before = f.checkins();
    let out = ok(f.capture(&f.src_text(), "s1", &[]));
    let c = captured_c(&out);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines,
        [
            format!("Captured s1 in the compartment agent: {c}").as_str(),
            "  STORED .gossil/capture/s1/run.sh",
            "  STORED .gossil/capture/s1/sub/a.txt",
            "  STORED .gossil/capture/s1/t.jsonl",
            "SKIPPED link (symbolic link; capture reads regular files only)",
            "SKIPPED pipe (special file; capture reads regular files only)",
            "User: tester (from GOSSIL_USER)",
        ]
    );
    assert_eq!(
        f.checkins().parse::<u32>().unwrap(),
        before.parse::<u32>().unwrap() + 1
    );
    // The C is private, on the branch of the compartment, with the comment of the capture.
    let timeline = ok(f.run(&f.one, &["v", "timeline", "--format", "text"]));
    assert!(
        timeline.contains("*PRIVATE* Capture s1 (user: tester tags: gossil-compartment/"),
        "{timeline}"
    );
    assert_eq!(
        rows(
            &f.repo,
            &format!(
                "SELECT CAST(count(*) AS TEXT) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{c}'"
            )
        ),
        ["1"]
    );
    let manifest = ok(f.run(&f.one, &["v", "cat", "--path", ".gossil/capture/s1/run.sh"]));
    assert_eq!(manifest, "#!/bin/sh\n");
    let mode = rows(
        &f.repo,
        "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='.gossil/capture/s1/run.sh' AND m.isaux=0",
    );
    assert_eq!(mode, ["1"]);
    let sub = f.one.join("deep/er");
    std::fs::create_dir_all(&sub).unwrap();
    assert_eq!(
        ok(f.run(
            &sub,
            &["v", "cat", "--path", ".gossil/capture/s1/sub/a.txt"]
        )),
        "a\n"
    );
    // The working copy shows the new C, and no captured path is a working file.
    assert_eq!(f.shown("one"), std::slice::from_ref(&c));
    assert!(!f.one.join(".gossil/capture").exists());
    assert_eq!(f.status(&f.one), Vec::<String>::new());
    let error = refused(f.capture(&f.src_text(), "s1", &[]));
    assert!(
        error.contains("No changes: each file of --from equals its captured version"),
        "{error}"
    );
    f.verify();
}

/// A file as PATH is recorded by its name. A capture of the same NAME again stores the
/// new bytes on top, and the old version becomes a delta of the new one (N4).
#[test]
fn a_growing_file_stores_a_delta() {
    let f = Fixture::new();
    let text: String = (0..400)
        .map(|n| format!("{{\"turn\":{n},\"text\":\"hello\"}}\n"))
        .collect();
    write(&f.src, "session.jsonl", &text);
    let file = f.src.join("session.jsonl");
    let file = file.to_str().unwrap();
    let c1 = captured_c(&ok(f.capture(file, "claude", &[])));
    let old = rows(&f.repo, "SELECT CAST(rid AS TEXT) FROM blob WHERE size=(SELECT max(size) FROM blob WHERE rid IN (SELECT fid FROM mlink))")[0].clone();
    write(
        &f.src,
        "session.jsonl",
        &format!("{text}{{\"turn\":400}}\n"),
    );
    let out = ok(f.capture(file, "claude", &["-m", "grew"]));
    let c2 = captured_c(&out);
    assert!(
        out.contains("  STORED .gossil/capture/claude/session.jsonl"),
        "{out}"
    );
    assert_ne!(c1, c2);
    // The old version is stored as a delta of the new one.
    assert_eq!(
        rows(
            &f.repo,
            &format!("SELECT CAST(count(*) AS TEXT) FROM delta WHERE rid={old}")
        ),
        ["1"]
    );
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "--path", ".gossil/capture/claude/session.jsonl"]
        ))
        .lines()
        .count(),
        401
    );
    // The earlier version reads back at its C.
    assert_eq!(
        ok(f.run(
            &f.one,
            &[
                "v",
                "cat",
                "-r",
                &c1,
                "--path",
                ".gossil/capture/claude/session.jsonl"
            ]
        ))
        .lines()
        .count(),
        400
    );
    // A diff of two versions shows the captured path; a diff with the working files
    // does not.
    let diff = ok(f.run(&f.one, &["v", "diff", "--from", &c1, "--to", &c2]));
    assert!(diff.contains("+{\"turn\":400}"), "{diff}");
    assert_eq!(ok(f.run(&f.one, &["v", "diff"])), "");
    assert_eq!(ok(f.run(&f.one, &["v", "diff", "--from", &c1])), "");
    // A file that PATH no longer holds keeps its last version.
    write(&f.src, "dir/other.txt", "o\n");
    let dir = f.src.join("dir");
    ok(f.capture(dir.to_str().unwrap(), "claude", &[]));
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "--path", ".gossil/capture/claude/session.jsonl"]
        ))
        .lines()
        .count(),
        401
    );
    f.verify();
}

/// Each refusal of PATH names it and records nothing (P4, P7, P8, P13, P14, P15, P16).
#[test]
fn each_refused_path_records_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    std::os::unix::fs::symlink(f.src.join("t.txt"), f.home.join("link")).unwrap();
    write(&f.home, "gos-dir/.GOSSIL/x", "x\n");
    write(&f.home, "fos/_FOSSIL_", &"x".repeat(2048));
    write(&f.one, "inside.txt", "i\n");
    write(&f.home, "locked/secret.txt", "s\n");
    std::fs::set_permissions(
        f.home.join("locked/secret.txt"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    // A backup of the SQLite file is a Fossil repository.
    let backup = f.home.join("backups/repo.bak");
    std::fs::create_dir_all(backup.parent().unwrap()).unwrap();
    ok(f.run(
        &f.home,
        &[
            "v",
            "backup",
            "--repository",
            &f.repo_text(),
            backup.to_str().unwrap(),
        ],
    ));
    let before = f.checkins();
    let path = |rel: &str| f.home.join(rel).to_str().unwrap().to_owned();
    let mut cases = vec![
        (path("link"), "is a symbolic link"),
        (path("missing"), "cannot read"),
        (path("gos-dir"), "is a folder .gossil"),
        (path("fos"), "holds a working copy of a repository"),
        (path("one/inside.txt"), "lies in the working copy"),
        (path("one"), "lies in the working copy"),
        (
            f.home.to_str().unwrap().to_owned(),
            "holds the working copy",
        ),
        (path("repo.gossil"), "is the SQLite file of this repository"),
        (path("backups"), "is a Fossil repository"),
        (path("one/.gossil"), "lies in a folder .gossil"),
    ];
    // Root reads each file whatever its mode.
    // SAFETY: geteuid has no precondition.
    if unsafe { libc::geteuid() } != 0 {
        cases.push((path("locked"), "cannot read secret.txt"));
    }
    for (from, words) in cases {
        let error = refused(f.capture(&from, "s", &[]));
        assert!(error.contains(words), "{from}: {error}");
        assert!(error.contains("nothing was recorded"), "{from}: {error}");
    }
    // A relative PATH counts from the folder where the command runs.
    let error = refused(f.run(
        &f.one,
        &["v", "capture", "--from", "inside.txt", "--as", "s"],
    ));
    assert!(error.contains("lies in the working copy"), "{error}");
    std::fs::set_permissions(
        f.home.join("locked/secret.txt"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    assert_eq!(f.checkins(), before);
    f.verify();
}

/// NAME is one part of a path; a name that differs from a captured name only in letter
/// case is refused; a positional argument is refused (N1, N2, N6).
#[test]
fn each_refused_name_records_nothing() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    for (name, words) in [
        ("", "the name is empty"),
        ("..", "may not be . or .."),
        ("a/b", "may not hold"),
        (".gossil", "may not be .gossil"),
    ] {
        let out = f.capture(&f.src_text(), name, &[]);
        assert_ne!(out.status.code(), Some(0), "{name}");
        let error = String::from_utf8(out.stderr).unwrap();
        assert!(error.contains(words), "{name}: {error}");
    }
    ok(f.capture(&f.src_text(), "Session", &[]));
    let error = refused(f.capture(&f.src_text(), "session", &[]));
    assert!(
        error.contains("holds the capture \"Session\", which differs only in letter case"),
        "{error}"
    );
    let out = f.run(&f.one, &["v", "capture", "export", "Session"]);
    assert_ne!(out.status.code(), Some(0));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("capture takes no positional argument, and export is one"),
        "{error}"
    );
    // Other names in another compartment are independent (N5).
    ok(f.run(
        &f.one,
        &["v", "compartment", "new", "beta", "--path", "beta/*"],
    ));
    ok(f.capture(&f.src_text(), "session", &["--compartment", "beta"]));
    f.verify();
}

/// `--compartment` names a private compartment, may be left out with one, and is needed
/// with two (S1 to S5).
#[test]
fn the_compartment_is_chosen_or_refused() {
    let f = Fixture::bare();
    write(&f.src, "t.txt", "t\n");
    let error = refused(f.capture(&f.src_text(), "s", &[]));
    assert!(
        error.contains(
            "no compartment that can take a capture; make one with gos v compartment new NAME"
        ),
        "{error}"
    );
    ok(f.run(&f.one, &["i", "init"]));
    // A compartment with no pattern takes a capture too (CMP-T44).
    ok(f.run(
        &f.one,
        &[
            "v",
            "compartment",
            "new",
            "empty",
            "--paths-from",
            "/dev/null",
        ],
    ));
    let error = refused(f.capture(&f.src_text(), "s", &[]));
    assert!(
        error.contains("the compartments agent, empty can each take the capture"),
        "{error}"
    );
    for (name, words) in [
        ("main", "the code takes no capture"),
        ("issues", "holds the tasks of gos i"),
        ("nobody", "no compartment is named"),
    ] {
        let error = refused(f.capture(&f.src_text(), "s", &["--compartment", name]));
        assert!(error.contains(words), "{name}: {error}");
    }
    let out = ok(f.capture(&f.src_text(), "s", &["--compartment", "empty"]));
    assert!(
        out.starts_with("Captured s in the compartment empty: "),
        "{out}"
    );
    f.verify();
}

/// A commit after a capture keeps each captured path in its C, and a capture keeps each
/// working file and its pending edit (W5, R7).
#[test]
fn a_commit_keeps_the_captured_paths_and_a_capture_keeps_the_edits() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    write(&f.one, "code.txt", "code\n");
    ok(f.run(
        &f.one,
        &[
            "v",
            "add",
            "--path",
            ".claude/notes.md",
            "--path",
            "code.txt",
        ],
    ));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.src, "t.txt", "t\n");
    write(&f.one, ".claude/notes.md", "edited\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    // The edit stays a pending edit, and the working file keeps it.
    assert_eq!(
        std::fs::read_to_string(f.one.join(".claude/notes.md")).unwrap(),
        "edited\n"
    );
    assert!(
        f.status(&f.one)
            .contains(&"E\t\".claude/notes.md\"".to_owned())
    );
    let c = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "-r", &c, "--path", ".gossil/capture/s/t.txt"]
        )),
        "t\n"
    );
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "-r", &c, "--path", ".claude/notes.md"]
        )),
        "edited\n"
    );
    f.verify();
}

/// A capture from a working copy that is behind the tip records on the tip and leaves the
/// working copy behind; the next update takes the tip in, and writes no captured path. A
/// second working copy and `open` of a new one write no captured path (W2, W7, R6).
#[test]
fn a_working_copy_behind_the_tip_stays_and_update_takes_it_in() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    let two = f.open("two");
    write(&two, ".claude/notes.md", "two\n");
    let c2 = c_of(&ok(f.run(&two, &["v", "commit", "-m", "from two"])));
    write(&f.src, "t.txt", "t\n");
    let out = ok(f.capture(&f.src_text(), "s", &[]));
    let c3 = captured_c(&out);
    assert!(
        out.contains("NOTE: this working copy stays at an older check-in of the compartment agent"),
        "{out}"
    );
    // The working file of one is not written.
    assert_eq!(
        std::fs::read_to_string(f.one.join(".claude/notes.md")).unwrap(),
        "one\n"
    );
    // The new C is on the tip, and keeps the working file of two.
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "-r", &c3, "--path", ".claude/notes.md"]
        )),
        "two\n"
    );
    assert_ne!(c2, c3);
    ok(f.run(&f.one, &["v", "update"]));
    assert_eq!(f.shown("one"), std::slice::from_ref(&c3));
    assert_eq!(
        std::fs::read_to_string(f.one.join(".claude/notes.md")).unwrap(),
        "two\n"
    );
    assert!(!f.one.join(".gossil/capture").exists());
    ok(f.run(&two, &["v", "update"]));
    assert_eq!(f.shown("two"), std::slice::from_ref(&c3));
    let three = f.open("three");
    assert!(!three.join(".gossil/capture").exists());
    assert_eq!(
        f.status(&three),
        [
            "Compartment agent at check-in ".to_owned() + &c3 + ":",
            "R\t\".claude/notes.md\"".to_owned()
        ]
    );
    // Revert, undo and redo write no captured path, and call none missing.
    write(&three, ".claude/notes.md", "three\n");
    ok(f.run(&three, &["v", "revert"]));
    ok(f.run(&three, &["v", "undo"]));
    ok(f.run(&three, &["v", "redo"]));
    assert!(!three.join(".gossil/capture").exists());
    assert!(!f.status(&three).iter().any(|line| line.contains("capture")));
    f.verify();
}

/// A compartment that the working copy holds back stays held: the capture records on the
/// tip and the working copy keeps its C (W4).
#[test]
fn a_held_compartment_stays_held() {
    let f = Fixture::new();
    write(&f.one, "notes/x.md", "code\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/x.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "code notes"]));
    ok(f.run(
        &f.one,
        &["v", "compartment", "new", "beta", "--path", "notes/*"],
    ));
    let root = rows(&f.repo, "SELECT uuid FROM blob WHERE rid=1")[0].clone();
    let three = f.open("three");
    ok(f.run(&three, &["v", "update", &root]));
    write(&three, "notes/x.md", "private\n");
    ok(f.run(&three, &["v", "add", "--path", "notes/x.md"]));
    ok(f.run(&three, &["v", "commit", "-m", "beta"]));
    write(&f.src, "t.txt", "t\n");
    let shown = rows(
        &f.repo,
        "SELECT CAST(count(*) AS TEXT) FROM g_checkout_compartment WHERE checkout_id='one'",
    );
    let out = ok(f.capture(&f.src_text(), "s", &["--compartment", "beta"]));
    assert!(
        out.contains("NOTE: this working copy stays at an older check-in of the compartment beta"),
        "{out}"
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM g_checkout_compartment WHERE checkout_id='one'"
        ),
        shown
    );
    assert_eq!(
        std::fs::read_to_string(f.one.join("notes/x.md")).unwrap(),
        "code\n"
    );
    f.verify();
}

/// Undo after a capture takes back the state that it saved before, and never the
/// capture; redo then restores it (U1, U2).
#[test]
fn undo_after_a_capture_keeps_the_capture() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.one, ".claude/notes.md", "edit\n");
    ok(f.run(&f.one, &["v", "revert"]));
    write(&f.src, "t.txt", "t\n");
    let c = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    ok(f.run(&f.one, &["v", "undo"]));
    assert_eq!(
        std::fs::read_to_string(f.one.join(".claude/notes.md")).unwrap(),
        "edit\n"
    );
    assert_eq!(f.shown("one"), std::slice::from_ref(&c));
    ok(f.run(&f.one, &["v", "redo"]));
    assert_eq!(
        std::fs::read_to_string(f.one.join(".claude/notes.md")).unwrap(),
        "one\n"
    );
    assert_eq!(f.shown("one"), [c]);
    f.verify();
}

/// `purge files` removes a captured path that the tip holds; a capture of the same bytes
/// then records nothing, new bytes record a new version, and a commit keeps the purged
/// version as it is (G1 to G4, P18).
#[test]
fn purge_removes_a_captured_path() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.src, "secret.txt", "secret\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let two = f.open("two");
    ok(f.run(&f.one, &["v", "revert"]));
    let out = ok(f.run(
        &f.one,
        &[
            "v",
            "purge",
            "files",
            ".gossil/capture/s/secret.txt",
            "--yes",
        ],
    ));
    assert!(out.contains("removed 1 versions"), "{out}");
    assert!(
        rows(
            &f.repo,
            "SELECT uuid FROM blob WHERE content LIKE '%secret%'"
        )
        .is_empty()
    );
    f.verify();
    // The same bytes again are the purged version: nothing to record.
    let error = refused(f.capture(&f.src_text(), "s", &[]));
    assert!(error.contains("No changes"), "{error}");
    // A change of the mode alone keeps the purged version removed, and records nothing.
    {
        use std::os::unix::fs::PermissionsExt;
        let secret = f.src.join("secret.txt");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = refused(f.capture(&f.src_text(), "s", &[]));
        assert!(error.contains("No changes"), "{error}");
        std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    // The same bytes at another path are refused.
    let error = refused(f.capture(f.src.join("secret.txt").to_str().unwrap(), "other", &[]));
    assert!(error.contains("which gos v purge removed"), "{error}");
    // A commit carries the purged version.
    write(&f.one, ".claude/notes.md", "two\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "second"]));
    ok(f.run(&two, &["v", "update"]));
    f.verify();
    write(&f.src, "secret.txt", "new\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    assert_eq!(
        ok(f.run(
            &f.one,
            &["v", "cat", "--path", ".gossil/capture/s/secret.txt"]
        )),
        "new\n"
    );
    f.verify();
}

/// `compartment edit` is not blocked by a captured path (R8).
#[test]
fn compartment_edit_ignores_the_captured_paths() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    ok(f.run(
        &f.one,
        &["v", "compartment", "edit", "agent", "--add-path", "docs/*"],
    ));
    f.verify();
}

/// A captured path cannot be both a file and a folder: a later capture of NAME that makes
/// a file of an earlier file into a folder, or the reverse, is refused, because no folder
/// can hold both and an open or an export would drop one of them.
#[test]
fn a_captured_path_is_never_both_a_file_and_a_folder() {
    let f = Fixture::new();
    write(&f.src, "f", "a\n");
    let file = f.src.join("f");
    ok(f.capture(file.to_str().unwrap(), "x", &[]));
    let before = f.checkins();
    let folder = f.home.join("src2");
    write(&folder, "f/g", "g\n");
    let error = refused(f.capture(folder.to_str().unwrap(), "x", &[]));
    assert!(
        error.contains("f/g would be both a file and a folder, because the compartment agent holds .gossil/capture/x/f"),
        "{error}"
    );
    // The reverse: a folder first, then a file at its path.
    write(&f.src, "d/e", "e\n");
    ok(f.capture(&f.src_text(), "y", &[]));
    let other = f.home.join("src3");
    write(&other, "d", "d\n");
    let error = refused(f.capture(other.to_str().unwrap(), "y", &[]));
    assert!(
        error.contains("d would be both a file and a folder, because the compartment agent holds .gossil/capture/y/d/e"),
        "{error}"
    );
    assert_eq!(
        f.checkins().parse::<u32>().unwrap(),
        before.parse::<u32>().unwrap() + 1
    );
    f.verify();
}

/// A symbolic link as PATH is refused also when PATH ends in `/`.
#[test]
fn a_link_with_a_trailing_slash_is_refused() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    let link = f.home.join("lnk");
    std::os::unix::fs::symlink(&f.src, &link).unwrap();
    let before = f.checkins();
    for from in [format!("{}/", link.display()), link.display().to_string()] {
        let error = refused(f.capture(&from, "l", &[]));
        assert!(
            error.contains("is a symbolic link, and capture follows none"),
            "{error}"
        );
    }
    assert_eq!(f.checkins(), before);
}

/// A diff with the working files leaves a captured path out, also when `--path` names
/// it. A diff of two versions shows it, and says when it names nothing.
#[test]
fn a_diff_with_the_working_files_leaves_a_captured_path_out() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "one\n");
    let c1 = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    write(&f.src, "t.txt", "two\n");
    let c2 = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    for path in [
        ".gossil/capture",
        ".gossil/capture/s/t.txt",
        ".gossil/capture/none",
    ] {
        assert_eq!(
            ok(f.run(&f.one, &["v", "diff", "--path", path])),
            "",
            "{path}"
        );
    }
    let two = ok(f.run(
        &f.one,
        &[
            "v",
            "diff",
            "--from",
            &c1,
            "--to",
            &c2,
            "--path",
            ".gossil/capture",
        ],
    ));
    assert!(two.contains("+two"), "{two}");
    let error = refused(f.run(
        &f.one,
        &[
            "v",
            "diff",
            "--from",
            &c1,
            "--to",
            &c2,
            "--path",
            ".gossil/capture/none",
        ],
    ));
    assert!(
        error.contains("not found: '.gossil/capture/none'"),
        "{error}"
    );
}

/// A file whose name Fossil keeps for the database of a checkout is refused, as PATH and
/// below it, at any size, because Fossil drops its F card and the C would not be
/// canonical.
#[test]
fn a_name_that_fossil_reserves_is_refused() {
    let f = Fixture::new();
    write(&f.src, "ok.txt", "ok\n");
    let before = f.checkins();
    for (rel, shown) in [
        ("_FOSSIL_", "_FOSSIL_"),
        ("sub/.fslckout-wal", "sub/.fslckout-wal"),
        ("x/_fossil_-journal", "x/_fossil_-journal"),
    ] {
        let folder = f.home.join(format!("r{}", rel.len()));
        write(&folder, "ok.txt", "ok\n");
        write(&folder, rel, "small\n");
        let error = refused(f.capture(folder.to_str().unwrap(), "r", &[]));
        assert!(
            error.contains(&format!(
                "{} has a name that Fossil keeps for the database of a checkout",
                folder.join(shown).display()
            )),
            "{error}"
        );
        let error = refused(f.capture(folder.join(rel).to_str().unwrap(), "r", &[]));
        assert!(error.contains("has a name that Fossil keeps"), "{error}");
    }
    assert_eq!(f.checkins(), before);
    ok(f.capture(&f.src_text(), "r", &[]));
    f.verify();
}

/// A sidecar of a Fossil repository that lies beside it is refused as a file PATH, as a
/// walk of a folder refuses it, because it holds the pages of that repository (P16).
#[test]
fn a_sidecar_of_a_fossil_repository_is_refused() {
    let f = Fixture::new();
    let other = f.home.join("other");
    std::fs::create_dir_all(&other).unwrap();
    let backup = other.join("o.gossil");
    ok(f.run(
        &f.home,
        &[
            "v",
            "backup",
            "--repository",
            &f.repo_text(),
            backup.to_str().unwrap(),
        ],
    ));
    write(&other, "o.gossil-wal", "pages\n");
    let wal = other.join("o.gossil-wal");
    let before = f.checkins();
    let error = refused(f.capture(wal.to_str().unwrap(), "o", &[]));
    assert!(
        error.contains(&format!(
            "{} is a sidecar of the Fossil repository beside it",
            wal.display()
        )),
        "{error}"
    );
    // A sidecar name with nothing beside it, or a folder beside it, is an ordinary file.
    write(&other, "lone-wal", "lone\n");
    write(&other, "d/e.txt", "e\n");
    write(&other, "d-shm", "shm\n");
    for name in ["lone-wal", "d-shm"] {
        ok(f.capture(other.join(name).to_str().unwrap(), name, &[]));
    }
    // Beside a file that is no Fossil repository, the same name is an ordinary file.
    std::fs::write(&backup, "not a repository\n").unwrap();
    ok(f.capture(wal.to_str().unwrap(), "o", &[]));
    assert_eq!(
        f.checkins().parse::<u32>().unwrap(),
        before.parse::<u32>().unwrap() + 3
    );
    f.verify();
}

/// Each system call that fails names its path, and records nothing: a file as a folder of
/// PATH, a folder that cannot be opened as PATH, below PATH, or named through `..`, a
/// FIFO as PATH, and a file that is shorter than its size. A PATH through `..` reads the
/// folder that it names (P7, P9).
#[test]
fn each_failed_read_names_its_path_and_records_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    let before = f.checkins();
    let file = f.src.join("t.txt");
    let error = refused(f.capture(file.join("x").to_str().unwrap(), "e", &[]));
    assert!(
        error.contains(&format!("cannot open the folder {}", file.display())),
        "{error}"
    );
    let fifo = f.home.join("pipe");
    let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: the name is a live NUL-terminated path.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    let error = refused(f.capture(fifo.to_str().unwrap(), "e", &[]));
    assert!(
        error.contains("is neither a regular file nor a folder"),
        "{error}"
    );
    let shut = f.home.join("shut");
    write(&shut, "inner/a.txt", "a\n");
    let mode = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    mode(&shut, 0o000);
    let error = refused(f.capture(shut.to_str().unwrap(), "e", &[]));
    assert!(
        error.contains(&format!("cannot open the folder {}", shut.display())),
        "{error}"
    );
    mode(&shut, 0o300);
    let error = refused(f.capture(&format!("{}/inner/..", shut.display()), "e", &[]));
    assert!(
        error.contains(&format!("cannot open the folder {}", shut.display())),
        "{error}"
    );
    mode(&shut, 0o700);
    mode(&shut.join("inner"), 0o000);
    let error = refused(f.capture(shut.to_str().unwrap(), "e", &[]));
    assert!(
        error.contains(&format!(
            "cannot open the folder {}",
            shut.join("inner").display()
        )),
        "{error}"
    );
    mode(&shut.join("inner"), 0o700);
    // A file of the kernel that reads fewer bytes than its size.
    let short = Path::new("/sys/kernel/uevent_seqnum");
    if short.metadata().is_ok_and(|meta| meta.len() > 64) {
        let error = refused(f.capture(short.to_str().unwrap(), "e", &[]));
        assert!(
            error.contains("bytes when the read began and fewer when it ended"),
            "{error}"
        );
    }
    assert_eq!(f.checkins(), before);
    let out = ok(f.capture(&format!("{}/inner/..", shut.display()), "e", &[]));
    assert!(
        out.contains("  STORED .gossil/capture/e/inner/a.txt"),
        "{out}"
    );
    f.verify();
}

/// A capture of NAME again prints the count of the files that it kept, and stores a
/// change of the mode alone with no new version. A file whose captured path would pass
/// the ceiling of the parts of one path is refused (P11, P17).
#[test]
fn a_second_capture_counts_its_kept_files_and_a_mode_change() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "a.txt", "a\n");
    write(&f.src, "run.sh", "#!/bin/sh\n");
    ok(f.capture(&f.src_text(), "m", &[]));
    let blobs = rows(&f.repo, "SELECT CAST(count(*) AS TEXT) FROM blob")[0].clone();
    std::fs::set_permissions(f.src.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = ok(f.capture(&f.src_text(), "m", &[]));
    let lines: Vec<&str> = out.lines().skip(1).collect();
    assert_eq!(
        lines,
        [
            "  STORED .gossil/capture/m/run.sh",
            "  1 unchanged",
            "User: tester (from GOSSIL_USER)"
        ]
    );
    // One new blob: the manifest of the C, and no new version of the file.
    assert_eq!(
        rows(&f.repo, "SELECT CAST(count(*) AS TEXT) FROM blob")[0]
            .parse::<u32>()
            .unwrap(),
        blobs.parse::<u32>().unwrap() + 1
    );
    let deep = f.home.join("deep");
    let rel = vec!["d"; 127].join("/");
    write(&deep, &format!("{rel}/f.txt"), "f\n");
    let before = f.checkins();
    let error = refused(f.capture(deep.to_str().unwrap(), "m", &[]));
    assert!(error.contains("cannot be a path of a check-in"), "{error}");
    assert_eq!(f.checkins(), before);
    f.verify();
}

/// The options of the CLI: each limit is refused before the repository opens, and
/// `--user`, `--date-override` and `--allow-future` reach the check-in.
#[test]
fn the_options_are_checked_and_reach_the_check_in() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    write(&f.src, "a.txt", "a\n");
    let src = f.src_text();
    let usage = |args: &[&str]| {
        let mut all = vec!["v", "capture", "--from", &src, "--as", "o"];
        all.extend_from_slice(args);
        let out = f.run(&f.one, &all);
        assert_ne!(out.status.code(), Some(0), "{args:?}");
        String::from_utf8(out.stderr).unwrap()
    };
    let many = vec!["--allow-future"; 40];
    assert!(usage(&many).contains("capture takes at most 32 arguments"));
    assert!(usage(&["--checkout", ""]).contains("checkout identity limit or spelling"));
    let long = "u".repeat(5000);
    assert!(usage(&["--user", &long]).contains("recording actor limit"));
    let date = "2".repeat(65);
    assert!(usage(&["--date-override", &date]).contains("recording date limit"));
    let out = Command::new(GOS)
        .env("HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.one)
        .args(["v", "capture", "--from", &src, "--as"])
        .arg(std::ffi::OsStr::from_bytes(b"n\xff"))
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(error.contains("--as must be UTF-8"), "{error}");
    let out = ok(f.capture(
        &src,
        "o",
        &[
            "--user",
            "agent-7",
            "--date-override",
            "2099-01-01T00:00:00",
            "--allow-future",
        ],
    ));
    assert!(!out.contains("from GOSSIL_USER"), "{out}");
    let timeline = ok(f.run(&f.one, &["v", "timeline", "--format", "text"]));
    assert!(timeline.contains("Capture o (user: agent-7"), "{timeline}");
    assert!(timeline.contains("2099-01-01"), "{timeline}");
}

/// A working copy whose folder above it became a symbolic link, and whose root was then
/// replaced by a copy, is still refused by the canonical spelling of its root.
#[test]
fn a_working_copy_behind_a_new_symbolic_link_is_refused() {
    let f = Fixture::new();
    let real = f.home.join("real");
    let root = real.join("w2");
    std::fs::create_dir_all(&root).unwrap();
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "w2",
            "--root",
            root.to_str().unwrap(),
        ],
    ));
    write(&root, "sub/secret", "secret\n");
    let moved = f.home.join("real2");
    std::fs::rename(&real, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &real).unwrap();
    // A copy of the root has another inode, so only the spelling finds it.
    let copy = moved.join("w2.new");
    std::fs::create_dir_all(copy.join("sub")).unwrap();
    for entry in std::fs::read_dir(moved.join("w2")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() && entry.file_name() != "sub" {
            std::fs::create_dir_all(copy.join(entry.file_name())).unwrap();
            for inner in std::fs::read_dir(entry.path()).unwrap() {
                let inner = inner.unwrap();
                std::fs::copy(
                    inner.path(),
                    copy.join(entry.file_name()).join(inner.file_name()),
                )
                .unwrap();
            }
        }
    }
    std::fs::copy(moved.join("w2/sub/secret"), copy.join("sub/secret")).unwrap();
    std::fs::remove_dir_all(moved.join("w2")).unwrap();
    std::fs::rename(&copy, moved.join("w2")).unwrap();
    let before = f.checkins();
    for from in [moved.join("w2/sub"), real.join("w2/sub")] {
        let error = refused(f.capture(from.to_str().unwrap(), "leak", &[]));
        assert!(
            error.contains(&format!(
                "lies in the working copy {}",
                moved.join("w2").display()
            )),
            "{error}"
        );
    }
    assert_eq!(f.checkins(), before);
}

/// A working copy behind a capture C takes the tip in at its next commit, and the new C
/// keeps each captured path of the tip. The commit writes no captured path.
#[test]
fn a_commit_behind_a_capture_keeps_the_captured_paths() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    let two = f.open("two");
    write(&f.src, "t.txt", "captured\n");
    let c = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    assert_eq!(f.shown("two").len(), 1);
    assert_ne!(f.shown("two"), std::slice::from_ref(&c));
    write(&two, ".claude/notes.md", "two\n");
    let next = c_of(&ok(f.run(&two, &["v", "commit", "-m", "from two"])));
    assert_eq!(
        ok(f.run(
            &two,
            &["v", "cat", "-r", &next, "--path", ".gossil/capture/s/t.txt"]
        )),
        "captured\n"
    );
    assert_eq!(
        ok(f.run(&two, &["v", "cat", "--path", ".gossil/capture/s/t.txt"])),
        "captured\n"
    );
    assert!(!two.join(".gossil/capture").exists());
    f.verify();
}

/// `update --compartment NAME tip` moves a working copy to a capture C of another working
/// copy, and writes no captured path.
#[test]
fn update_of_one_compartment_to_a_capture_writes_no_captured_path() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    let two = f.open("two");
    write(&f.src, "t.txt", "captured\n");
    let c = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    ok(f.run(&two, &["v", "update", "--compartment", "agent", &c]));
    assert_eq!(f.shown("two"), std::slice::from_ref(&c));
    assert!(!two.join(".gossil/capture").exists());
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/notes.md")).unwrap(),
        "one\n"
    );
    assert!(!f.status(&two).iter().any(|line| line.contains("capture")));
    f.verify();
}

/// Status of a working copy behind a tip that holds a purged captured path names no
/// captured path and no hold, and update moves the working copy to the tip.
#[test]
fn status_behind_a_purged_captured_path_shows_no_hold() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.src, "secret.txt", "secret\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let two = f.open("two");
    ok(f.run(
        &f.one,
        &[
            "v",
            "purge",
            "files",
            ".gossil/capture/s/secret.txt",
            "--yes",
        ],
    ));
    write(&f.one, ".claude/notes.md", "two\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "second"]));
    let status = ok(f.run(&two, &["v", "status"]));
    assert!(!status.contains("purge"), "{status}");
    assert!(!status.contains(".gossil"), "{status}");
    let before = f.shown("two");
    ok(f.run(&two, &["v", "update"]));
    assert_ne!(f.shown("two"), before);
    assert_eq!(
        std::fs::read_to_string(two.join(".claude/notes.md")).unwrap(),
        "two\n"
    );
    f.verify();
}
