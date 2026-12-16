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

    /// Make the SQLite file, open `one` over a Git worktree and run `gos i init` there.
    /// Beside Git a compartment keeps its one branch, which `update --compartment` and a
    /// purge of a captured path take.
    fn beside_git() -> Self {
        let fixture = Self::home();
        git_worktree(&fixture.one);
        fixture.open("one");
        ok(fixture.run(&fixture.one, &["i", "init"]));
        fixture
    }

    /// Make the SQLite file and open `one`, with no compartment.
    fn bare() -> Self {
        let fixture = Self::home();
        fixture.open("one");
        fixture
    }

    /// Make the SQLite file and the source folder, with no working copy.
    fn home() -> Self {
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
    std::fs::write(
        dir.join(".git/info/exclude"),
        ".gossil/\n.claude/\nnotes/\n",
    )
    .unwrap();
    std::fs::write(dir.join("README"), "r\n").unwrap();
    git(dir, &["add", "README"]);
    git(dir, &["commit", "-q", "-m", "one"]);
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
    let out = f.run(&f.one, &["v", "capture", "extract", "Session"]);
    assert_ne!(out.status.code(), Some(0));
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("capture takes no positional argument, and extract is one"),
        "{error}"
    );
    let out = f.run(&f.one, &["v", "capture", "export", "Session"]);
    let error = String::from_utf8(out.stderr).unwrap();
    assert!(
        error.contains("capture export takes no positional argument, and Session is one"),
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

/// Beside Git, a compartment that the working copy holds back stays held: the capture
/// records on the tip and the working copy keeps its C (W4). The working copy tracked the
/// path as code before its root held `.git`.
#[test]
fn a_held_compartment_stays_held() {
    let f = Fixture::new();
    write(&f.one, "notes/x.md", "code\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/x.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "code notes"]));
    git_worktree(&f.one);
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

/// Beside Git, `purge files` removes a captured path that the tip holds; a capture of the
/// same bytes then records nothing, new bytes record a new version, and a commit leaves the
/// purged path out of its C (G1 to G4, P18).
#[test]
fn purge_removes_a_captured_path() {
    let f = Fixture::beside_git();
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
    // A commit writes a C that leaves the purged path out; the older C still names it.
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

/// Beside Git, `update --compartment NAME VERSION` moves a working copy to a capture C of
/// another working copy, and writes no captured path.
#[test]
fn update_of_one_compartment_to_a_capture_writes_no_captured_path() {
    let f = Fixture::beside_git();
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

/// Beside Git, status of a working copy behind a tip that holds a purged captured path
/// names no captured path and no hold, and update moves the working copy to the tip.
#[test]
fn status_behind_a_purged_captured_path_shows_no_hold() {
    let f = Fixture::beside_git();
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

/// Run one SQL statement on the SQLite file, as a stock tool could.
fn exec(repo: &Path, sql: &str) {
    let repo = repo.to_owned();
    let sql = sql.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute(&sql, ()).await.unwrap();
        });
}

impl Fixture {
    /// Run `gos v capture export` in the working copy `one`.
    fn export(&self, args: &[&str]) -> Output {
        let mut all = vec!["v", "capture", "export"];
        all.extend_from_slice(args);
        self.run(&self.one, &all)
    }

    /// The rows that a write would change: the count of each kind of row, and what each
    /// working copy shows.
    fn rows_of_a_write(&self) -> Vec<String> {
        [
            "SELECT CAST(count(*) AS TEXT) FROM blob",
            "SELECT CAST(count(*) AS TEXT) FROM event",
            "SELECT CAST(count(*) AS TEXT) FROM config",
            "SELECT CAST(count(*) AS TEXT) FROM g_vvar",
            "SELECT group_concat(checkout_id||':'||generation||':'||pending_version) FROM g_checkout",
            "SELECT coalesce(group_concat(head),'') FROM g_checkout_compartment",
        ]
        .iter()
        .flat_map(|sql| rows(&self.repo, sql))
        .collect()
    }
}

/// The mode bits of a path, with no symbolic link followed.
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o777
}

/// Export writes each captured file of the tip into a new folder, files 0600 or 0700
/// with the executable bit, folders 0700, with one line for each file, and writes no
/// row. `-r` reads an older C, and `list` names the capture (D1, N1, V1, V3, B6, B7,
/// L1, CMP-T40).
#[test]
fn export_writes_each_captured_file_into_a_new_folder() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "t.jsonl", "one\n");
    let first = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    write(&f.src, "t.jsonl", "one\ntwo\n");
    write(&f.src, "sub/deep/a.txt", "a\n");
    write(&f.src, "empty", "");
    write(&f.src, "run.sh", "#!/bin/sh\n");
    std::fs::set_permissions(f.src.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let tip = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    let list = ok(f.run(&f.one, &["v", "capture", "list"]));
    assert_eq!(list, format!("s in agent: 4 files, at {tip}\n"));
    let before = f.rows_of_a_write();
    let out_dir = f.home.join("out");
    let out = ok(f.export(&["--as", "s", "--to", "../out"]));
    assert_eq!(
        out,
        format!(
            "EXPORTED empty\nEXPORTED run.sh\nEXPORTED sub/deep/a.txt\nEXPORTED t.jsonl\nExported 4 files of the capture s of the compartment agent at {tip} into {}\n",
            out_dir.display()
        )
    );
    assert_eq!(f.rows_of_a_write(), before);
    let read = |rel: &str| std::fs::read_to_string(out_dir.join(rel)).unwrap();
    assert_eq!(read("t.jsonl"), "one\ntwo\n");
    assert_eq!(read("sub/deep/a.txt"), "a\n");
    assert_eq!(read("empty"), "");
    assert_eq!(read("run.sh"), "#!/bin/sh\n");
    assert_eq!(mode(&out_dir), 0o700);
    assert_eq!(mode(&out_dir.join("sub")), 0o700);
    assert_eq!(mode(&out_dir.join("sub/deep")), 0o700);
    assert_eq!(mode(&out_dir.join("t.jsonl")), 0o600);
    assert_eq!(mode(&out_dir.join("run.sh")), 0o700);
    // An older C, by a prefix of its hash, holds the older bytes only.
    let old = f.home.join("old");
    let out = ok(f.export(&[
        "-r",
        &first[..12],
        "--as",
        "s",
        "--to",
        old.to_str().unwrap(),
    ]));
    assert!(
        out.starts_with("EXPORTED t.jsonl\nExported 1 file of the capture s"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(old.join("t.jsonl")).unwrap(),
        "one\n"
    );
    // tip and current name the tip here, which the working copy shows.
    for name in ["tip", "current"] {
        let dir = f.home.join(name);
        let out = ok(f.export(&["-r", name, "--as", "s", "--to", dir.to_str().unwrap()]));
        assert!(out.contains(&format!(" at {tip} into ")), "{name}: {out}");
    }
    f.verify();
}

/// A folder above DIR may be a symbolic link, which the output resolves (D5).
#[test]
fn export_takes_a_link_above_the_folder() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let real = f.home.join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, f.home.join("alias")).unwrap();
    let out = ok(f.export(&["--as", "s", "--to", "../alias/x"]));
    assert!(
        out.ends_with(&format!(" into {}\n", real.join("x").display())),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(real.join("x/t.txt")).unwrap(),
        "t\n"
    );
}

/// Export refuses each DIR that it does not take: any entry at DIR, an empty folder and a
/// symbolic link that names nothing too. It makes and writes nothing (D2, D3, D4, D6, D7,
/// D8, D22, D23, D24, CMP-T40).
#[test]
fn export_refuses_each_folder_that_it_does_not_take() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let home = &f.home;
    let full = |rel: &str| home.join(rel).to_str().unwrap().to_owned();
    write(home, "full/file", "x");
    write(home, "dotted/.hidden", "x");
    std::fs::create_dir_all(home.join("nested/empty")).unwrap();
    std::fs::create_dir_all(home.join("linked")).unwrap();
    std::os::unix::fs::symlink("/nowhere", home.join("linked/l")).unwrap();
    write(home, "plain", "x");
    std::fs::create_dir_all(home.join("target")).unwrap();
    std::os::unix::fs::symlink(home.join("target"), home.join("link")).unwrap();
    std::fs::create_dir_all(home.join("other/.gossil")).unwrap();
    std::fs::create_dir_all(home.join("other/sub")).unwrap();
    write(home, "fossil/_FOSSIL_", &"x".repeat(2048));
    write(home, "fsl/.fslckout", &"x".repeat(2048));
    write(home, "fsx/.fos", &"x".repeat(2048));
    std::fs::create_dir_all(home.join("dot/.GOSSIL")).unwrap();
    for (dir, words) in [
        (full("full"), "exists"),
        (full("dotted"), "exists"),
        (full("nested"), "exists"),
        (full("nested/empty"), "exists"),
        (full("linked"), "exists"),
        (full("linked/l"), "exists"),
        (full("plain"), "exists"),
        (full("link"), "exists"),
        (full("plain/below"), "is not a folder"),
        (format!("{}/..", full("nested")), "names no new folder"),
        (full("missing/below"), "above --to does not exist"),
        (full("one/out"), "lies in the working copy"),
        (full("one"), "lies in the working copy"),
        (home.to_str().unwrap().to_owned(), "holds the working copy"),
        (full("other/new"), "holds a working copy of a repository"),
        (
            full("other/sub/new"),
            "holds a working copy of a repository",
        ),
        (full("fossil/new"), "holds a working copy of a repository"),
        (full("dot/.GOSSIL/new"), "lies in a folder .gossil"),
        ("/".to_owned(), "names no new folder"),
        (full(&"x".repeat(300)), "cannot look up"),
        (format!("{}/.", full("fresh")), "names no new folder"),
        (format!("{}/./", full("fresh")), "names no new folder"),
        (full(".Git"), "has a part .git"),
        (full("repo.gossil-journal"), "sidecar"),
        (full("repo.gossil-wal"), "sidecar"),
        (full("repo.gossil-shm"), "sidecar"),
        (full("REPO.GOSSIL-journal"), "sidecar"),
        (format!("{}/.//", full("fresh")), "names no new folder"),
        (
            full("_fossil_"),
            "Fossil keeps for the database of a checkout",
        ),
        (full(".FOS"), "Fossil keeps for the database of a checkout"),
        (full("fsx/new"), "holds a working copy of a repository"),
        (full("repo.gossil"), "the path of the SQLite file"),
        (full("fsl/new"), "holds a working copy of a repository"),
    ] {
        let error = refused(f.export(&["--as", "s", "--to", &dir]));
        assert!(error.contains(words), "{dir}: {error}");
        assert!(error.contains("nothing was written"), "{dir}: {error}");
    }
    assert!(!home.join("missing").exists());
    assert!(!home.join("fresh").exists() && !home.join("repo.gossil-journal").exists());
    assert!(!home.join("one/out").exists());
    assert!(!home.join("other/new").exists());
    assert!(!home.join("target/t.txt").exists());
    assert_eq!(std::fs::read_dir(home.join("nested")).unwrap().count(), 1);
    assert_eq!(
        std::fs::read_dir(home.join("nested/empty"))
            .unwrap()
            .count(),
        0
    );
    assert!(no_staging(home));
    // A working copy reached by another name is refused by its device and inode.
    std::os::unix::fs::symlink(&f.one, home.join("again")).unwrap();
    let error = refused(f.export(&["--as", "s", "--to", &full("again/out")]));
    assert!(error.contains("lies in the working copy"), "{error}");
    assert!(!f.one.join("out").exists());
}

/// Export refuses an unknown NAME, a version that is no C, a C of another compartment,
/// and a NAME that two compartments hold, before any write (N2, N4, N5, V4, V5, V8, C2).
#[test]
fn export_refuses_each_name_and_version_that_it_does_not_take() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    let agent = captured_c(&ok(f.capture(&f.src_text(), "Tool", &[])));
    let to = f.home.join("out");
    let to = to.to_str().unwrap();
    let error = refused(f.export(&["--as", "tool", "--to", to]));
    assert!(
        error.contains("no compartment holds a capture \"tool\" at the tip of its branch; the captures there are Tool (agent); the capture \"Tool\" differs only in letter case"),
        "{error}"
    );
    let error = refused(f.export(&["-r", &agent, "--as", "tool", "--to", to]));
    assert!(
        error.contains("the capture \"Tool\" differs only in letter case"),
        "{error}"
    );
    let head = rows(
        &f.repo,
        "SELECT head FROM g_checkout WHERE checkout_id='one'",
    );
    for version in ["trunk", "prev", "2026-01-01", &head[0][..10]] {
        let error = refused(f.export(&["-r", version, "--as", "Tool", "--to", to]));
        assert!(
            error.contains("names no check-in C of a compartment"),
            "{version}: {error}"
        );
    }
    let error = refused(f.export(&["-r", "abcdef0123", "--as", "Tool", "--to", to]));
    assert!(
        error.contains("no version of the history matches"),
        "{error}"
    );
    for (name, words) in [
        ("main", "names the code, which holds no capture"),
        ("issues", "holds the tasks of gos i"),
        ("nobody", "no compartment is named"),
    ] {
        let error = refused(f.export(&["--as", "Tool", "--to", to, "--compartment", name]));
        assert!(error.contains(words), "{name}: {error}");
    }
    ok(f.run(
        &f.one,
        &[
            "v",
            "compartment",
            "new",
            "second",
            "--paths-from",
            "/dev/null",
        ],
    ));
    // One compartment of two holds the name.
    ok(f.export(&["--as", "Tool", "--to", f.home.join("o1").to_str().unwrap()]));
    let error = refused(f.export(&[
        "-r",
        &agent,
        "--as",
        "Tool",
        "--to",
        to,
        "--compartment",
        "second",
    ]));
    assert!(
        error.contains("names a check-in C of the compartment agent, not of second"),
        "{error}"
    );
    ok(f.capture(&f.src_text(), "Tool", &["--compartment", "second"]));
    let error = refused(f.export(&["--as", "Tool", "--to", to]));
    assert!(
        error.contains("the compartments agent, second each hold a capture \"Tool\""),
        "{error}"
    );
    let out = ok(f.export(&["--as", "Tool", "--to", to, "--compartment", "second"]));
    assert!(out.contains("of the compartment second at "), "{out}");
    let list = ok(f.run(&f.one, &["v", "capture", "list"]));
    assert_eq!(list.lines().count(), 2, "{list}");
    assert!(list.starts_with("Tool in agent: 1 file, at "), "{list}");
    let list = ok(f.run(&f.one, &["v", "capture", "list", "--compartment", "second"]));
    assert!(list.starts_with("Tool in second: 1 file, at "), "{list}");
    let error = refused(f.run(&f.one, &["v", "capture", "list", "--compartment", "main"]));
    assert!(error.contains("the code holds no capture"), "{error}");
}

/// List prints nothing when no compartment holds a capture, and export refuses (L2, C3).
#[test]
fn list_and_export_with_no_capture() {
    let f = Fixture::new();
    assert_eq!(ok(f.run(&f.one, &["v", "capture", "list"])), "");
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(
        error.contains("no compartment holds a capture there"),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
}

/// A purged file of the capture makes export refuse and name it, and write nothing; list
/// counts it (B1). The purge runs beside Git.
#[test]
fn export_refuses_a_purged_file_and_writes_nothing() {
    let f = Fixture::beside_git();
    write(&f.src, "keep.txt", "keep\n");
    write(&f.src, "secret.txt", "secret\n");
    ok(f.capture(&f.src_text(), "s", &[]));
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
    let list = ok(f.run(&f.one, &["v", "capture", "list"]));
    assert!(
        list.starts_with("s in agent: 2 files, 1 purged, at "),
        "{list}"
    );
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(
        error.contains("gos v purge removed one file of the capture \"s\"")
            && error.contains("secret.txt on "),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
}

/// Beside Git, a commit after a purge of a captured path writes a C that leaves the path
/// out (the orchestrator call of 2026-12-16). List and export of the new C see only the
/// kept file, and export of the older C still refuses and names the purged path. In
/// Gossil alone this build refuses the purge of a path of a compartment, as
/// `tests/purge_compartment_cli.rs` checks.
#[test]
fn a_commit_beside_git_leaves_out_a_purged_captured_path() {
    let f = &Fixture::beside_git();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.src, "keep.txt", "keep\n");
    write(&f.src, "secret.txt", "secret\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let old = f.shown("one");
    assert_eq!(old.len(), 1, "{old:?}");
    let old = &old[0];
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
    assert_ne!(&f.shown("one")[0], old);
    let list = ok(f.run(&f.one, &["v", "capture", "list"]));
    assert!(list.starts_with("s in agent: 1 file, at "), "{list}");
    ok(f.export(&["--as", "s", "--to", "../out"]));
    assert_eq!(
        std::fs::read_to_string(f.home.join("out/keep.txt")).unwrap(),
        "keep\n"
    );
    assert!(!f.home.join("out/secret.txt").exists());
    let error = refused(f.export(&["-r", old, "--as", "s", "--to", "../old"]));
    assert!(
        error.contains("gos v purge removed one file of the capture \"s\"")
            && error.contains("secret.txt on "),
        "{error}"
    );
    assert!(!f.home.join("old").exists());
    f.verify();
}

/// Two files whose names differ only in letter case are refused before any write (N7).
#[test]
fn export_refuses_names_that_fold_to_one() {
    let f = Fixture::new();
    write(&f.src, "A.txt", "upper\n");
    write(&f.src, "a.txt", "lower\n");
    if std::fs::read_dir(&f.src).unwrap().count() < 2 {
        return; // The file system folds case, so the source holds one file.
    }
    ok(f.capture(&f.src_text(), "s", &[]));
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(
        error.contains("\"A.txt\" and \"a.txt\" differ only in letter case"),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
}

/// Bytes that fail to read part-way stop the export at that file. DIR is not made, and
/// the folder of the export's own goes away (B3).
#[test]
fn a_failure_part_way_writes_nothing() {
    let f = Fixture::new();
    write(&f.src, "a.txt", "first\n");
    write(&f.src, "b.txt", "second\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    exec(
        &f.repo,
        "UPDATE blob SET content=x'00000007ff' WHERE rid=(SELECT m.fid FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='.gossil/capture/s/b.txt')",
    );
    let out = f.export(&["--as", "s", "--to", "../out"]);
    let error = refused(out.clone());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
    assert!(
        error.contains("capture export stopped at \"b.txt\"")
            && error.contains("nothing was written to")
            && !error.contains("remove"),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
    assert!(no_staging(&f.home));
}

/// Export reads while another process holds the write lock, and reads a SQLite file
/// that the user may not write (S3, S4).
#[test]
fn export_takes_no_write_lock() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let repo = f.repo.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let connection = runtime.block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute("BEGIN IMMEDIATE", ()).await.unwrap();
        (database, connection)
    });
    ok(f.export(&["--as", "s", "--to", "../out"]));
    runtime.block_on(async { connection.1.execute("ROLLBACK", ()).await.unwrap() });
    drop(connection);
    std::fs::set_permissions(&f.repo, std::fs::Permissions::from_mode(0o444)).unwrap();
    ok(f.export(&["--as", "s", "--to", "../out2"]));
    std::fs::set_permissions(&f.repo, std::fs::Permissions::from_mode(0o644)).unwrap();
}

/// Update and checkout to a C name the two commands that read it.
#[test]
fn update_to_a_capture_names_export() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    let c = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    for command in ["update", "checkout"] {
        let error = refused(f.run(&f.one, &["v", command, &c[..12]]));
        assert!(
            error.contains(&format!("names the check-in C {c} of a compartment"))
                && error.contains("gos v capture export -r")
                && error.contains("gos v update --compartment NAME"),
            "{command}: {error}"
        );
    }
    // A name that is no hash and names nothing gives the plain refusal.
    let error = refused(f.run(&f.one, &["v", "update", "no-such-name"]));
    assert!(!error.contains("capture export"), "{error}");
}

/// A file whose bytes the SQLite file lacks, as a phantom of stock Fossil, is refused
/// by the checks of each read, before any write (B2).
#[test]
fn export_refuses_a_file_with_no_bytes() {
    let f = Fixture::new();
    write(&f.src, "a.txt", "first\n");
    write(&f.src, "b.txt", "second\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    exec(
        &f.repo,
        "UPDATE blob SET size=-1,content=NULL WHERE rid=(SELECT m.fid FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='.gossil/capture/s/b.txt')",
    );
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    // The checks of each read find the missing bytes first.
    assert!(error.contains("content unavailable"), "{error}");
    assert!(!f.home.join("out").exists());
}

/// `-r current` reads the C that a working copy behind the tip shows, and no `-r` reads
/// the tip (V2, C1).
#[test]
fn current_reads_the_c_of_a_working_copy_behind_the_tip() {
    let f = Fixture::new();
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    write(&f.src, "t.txt", "old\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let two = f.open("two");
    write(&f.src, "t.txt", "new\n");
    let tip = captured_c(&ok(f.capture(&f.src_text(), "s", &[])));
    let shown = f.shown("two");
    assert_ne!(shown, std::slice::from_ref(&tip));
    let run = |dir: &str, more: &[&str]| {
        let mut args = vec!["v", "capture", "export", "--as", "s", "--to", dir];
        args.extend_from_slice(more);
        ok(f.run(&two, &args))
    };
    run("../cur", &["-r", "current"]);
    run("../tip", &[]);
    assert_eq!(
        std::fs::read_to_string(f.home.join("cur/t.txt")).unwrap(),
        "old\n"
    );
    assert_eq!(
        std::fs::read_to_string(f.home.join("tip/t.txt")).unwrap(),
        "new\n"
    );
}

/// Two folders of a capture whose names differ only in letter case are refused before
/// any write (finding 3 of review round 2).
#[test]
fn export_refuses_folders_that_fold_to_one() {
    let f = Fixture::new();
    write(&f.src, "a/B/c", "c\n");
    write(&f.src, "a/b/d", "d\n");
    if !f.src.join("a/b/d").exists()
        || !f.src.join("a/B/c").exists()
        || std::fs::read_dir(f.src.join("a")).unwrap().count() < 2
    {
        return; // The file system folds case.
    }
    ok(f.capture(&f.src_text(), "s", &[]));
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(
        error.contains("\"a/B\" and \"a/b\" differ only in letter case"),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
}

impl Fixture {
    /// A second source folder, beside the first.
    fn src2(&self) -> PathBuf {
        self.home.join("src2")
    }
}

/// Say whether a folder holds no staging folder of an export.
fn no_staging(folder: &Path) -> bool {
    std::fs::read_dir(folder).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".gossil-export-")
    })
}

/// An entry that appears at DIR while the export writes stays as it is, the export moves
/// nothing onto it, and its own folder goes away (D12, finding 2 of review round 3).
#[test]
fn an_entry_that_appears_at_the_folder_is_left_alone() {
    let f = Fixture::new();
    for n in 0..400 {
        write(&f.src, &format!("{n:04}"), "x\n");
    }
    ok(f.capture(&f.src_text(), "s", &[]));
    let home = f.home.clone();
    let out = home.join("out");
    let watcher = {
        let (home, out) = (home.clone(), out.clone());
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_secs(60) {
                if !no_staging(&home) {
                    std::fs::create_dir(&out).unwrap();
                    std::fs::write(out.join("mine.txt"), "precious").unwrap();
                    return true;
                }
            }
            false
        })
    };
    let result = f.export(&["--as", "s", "--to", "../out"]);
    assert!(watcher.join().unwrap(), "the staging folder never showed");
    let error = refused(result);
    assert!(
        error.contains("an entry appeared at")
            && error.contains("replaces nothing")
            && error.contains("nothing was written to")
            && !error.contains("remove"),
        "{error}"
    );
    let names: Vec<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["mine.txt"]);
    assert!(no_staging(&home));
}

/// A closed standard output after the move says that DIR holds every file (finding 5 of
/// review round 2).
#[test]
fn a_broken_output_says_that_the_folder_holds_every_file() {
    use std::os::fd::FromRawFd;
    let f = Fixture::new();
    write(&f.src, "a.txt", "a\n");
    write(&f.src, "b.txt", "b\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let mut fds = [0; 2];
    // SAFETY: the array holds two descriptors for pipe to fill.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: pipe returned both descriptors, and each is owned once here.
    let (reader, writer) = unsafe {
        (
            std::fs::File::from_raw_fd(fds[0]),
            std::fs::File::from_raw_fd(fds[1]),
        )
    };
    drop(reader);
    let out = Command::new(GOS)
        .env("HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.one)
        .args(["v", "capture", "export", "--as", "s", "--to", "../out"])
        .stdout(writer)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        error.contains("wrote all 2 files into") && error.contains("cannot print its lines"),
        "{error}"
    );
    assert!(f.home.join("out/a.txt").exists() && f.home.join("out/b.txt").exists());
}

/// A folder above DIR that the user may not write stops the export before any write
/// (D10).
#[test]
fn a_folder_above_that_cannot_be_written_stops_with_nothing_written() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return; // root writes into any folder.
    }
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let shut = f.home.join("shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o500)).unwrap();
    let error = refused(f.export(&["--as", "s", "--to", shut.join("out").to_str().unwrap()]));
    assert!(
        error.contains("cannot make a folder of its own in")
            && error.contains("nothing was written"),
        "{error}"
    );
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(std::fs::read_dir(&shut).unwrap().count(), 0);
}

/// Artifacts that stock Fossil added and no proof admitted stop an export before any
/// write, since `gos v verify` may refuse them (finding 3 of review round 3).
#[test]
fn export_refuses_artifacts_that_no_proof_admitted() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    exec(
        &f.repo,
        &format!(
            "INSERT INTO blob(rcvid,size,uuid,content) VALUES(0,-1,'{}',NULL)",
            "a".repeat(40)
        ),
    );
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(error.contains("stock Fossil added artifacts"), "{error}");
    assert!(!f.home.join("out").exists());
}

/// A path of the capture in a folder `.git`, in any letter case, is refused before any
/// write, since Git would run a command that `.git/config` names.
#[test]
fn export_refuses_a_path_in_a_git_folder() {
    let f = Fixture::new();
    write(&f.src, "a.txt", "a\n");
    write(&f.src, ".GIT/config", "[core]\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    write(&f.src2(), "sub/.git/config", "[core]\n");
    ok(f.capture(f.src2().to_str().unwrap(), "nested", &[]));
    let error = refused(f.export(&["--as", "nested", "--to", "../out"]));
    assert!(
        error.contains("\"sub/.git/config\" has a part .git"),
        "{error}"
    );
    let error = refused(f.export(&["--as", "s", "--to", "../out"]));
    assert!(error.contains("\".GIT/config\" has a part .GIT"), "{error}");
    assert!(!f.home.join("out").exists());
}

/// The options of the repository and the working copy, given in full, and the refusals of
/// the parser (A1 to A4).
#[test]
fn export_and_list_take_the_repository_and_the_checkout() {
    use std::os::unix::ffi::OsStrExt;
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let repo = f.repo.to_str().unwrap();
    let list = ok(f.run(
        &f.one,
        &[
            "v",
            "capture",
            "list",
            "--repository",
            repo,
            "--checkout",
            "one",
        ],
    ));
    assert!(list.starts_with("s in agent: 1 file"), "{list}");
    ok(f.export(&[
        "--repository",
        repo,
        "--checkout",
        "one",
        "--as",
        "s",
        "--to",
        "../out",
    ]));
    let error = refused(f.export(&["--checkout", "", "--as", "s", "--to", "../x"]));
    assert!(
        error.contains("checkout identity limit or spelling"),
        "{error}"
    );
    let many: Vec<String> = (0..17)
        .flat_map(|_| ["-r".to_owned(), "tip".to_owned()])
        .collect();
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let error = refused(f.export(&many));
    assert!(error.contains("takes at most 32 arguments"), "{error}");
    let out = Command::new(GOS)
        .env("HOME", &f.home)
        .current_dir(&f.one)
        .args(["v", "capture", "export", "--to", "../y", "--as"])
        .arg(std::ffi::OsStr::from_bytes(b"\xff"))
        .output()
        .unwrap();
    let error = refused(out);
    assert!(error.contains("--as must be UTF-8"), "{error}");
}

/// A check-in C that holds no capture names none, and `-r current` refuses a working copy
/// that shows no C of the compartment (N2, V2).
#[test]
fn export_names_a_c_with_no_capture_and_a_working_copy_with_no_c() {
    let f = Fixture::new();
    let two = f.open("two");
    write(&f.one, ".claude/notes.md", "one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".claude/notes.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    let c = f.shown("one").remove(0);
    let error = refused(f.export(&["-r", &c, "--as", "s", "--to", "../out"]));
    assert!(error.contains("it holds no capture"), "{error}");
    let error = refused(f.run(
        &two,
        &[
            "v",
            "capture",
            "export",
            "-r",
            "current",
            "--compartment",
            "agent",
            "--as",
            "s",
            "--to",
            "../out",
        ],
    ));
    assert!(
        error.contains("this working copy shows no check-in C of the compartment agent"),
        "{error}"
    );
}

/// A closed pipe on the output of a list stops it with exit 1.
#[test]
fn a_broken_output_stops_a_list() {
    use std::os::fd::FromRawFd;
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let mut fds = [0; 2];
    // SAFETY: the array holds two descriptors for pipe to fill.
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    // SAFETY: pipe returned both descriptors, and each is owned once here.
    let (reader, writer) = unsafe {
        (
            std::fs::File::from_raw_fd(fds[0]),
            std::fs::File::from_raw_fd(fds[1]),
        )
    };
    drop(reader);
    let out = Command::new(GOS)
        .env("HOME", &f.home)
        .current_dir(&f.one)
        .args(["v", "capture", "list"])
        .stdout(writer)
        .output()
        .unwrap();
    assert_ne!(out.status.code(), Some(0));
}

/// The folder above DIR that moves while the export writes stops it when it checks its
/// folders; its own folder goes away, and the message names no folder to remove (D25).
#[test]
fn a_folder_above_that_moves_stops_the_export() {
    let f = Fixture::new();
    for n in 0..400 {
        write(
            &f.src,
            &format!("{n:04}"),
            &format!("{n}{}\n", "x".repeat(20_000)),
        );
    }
    ok(f.capture(&f.src_text(), "s", &[]));
    let p1 = f.home.join("p1");
    std::fs::create_dir(&p1).unwrap();
    let watcher = {
        let (p1, moved) = (p1.clone(), f.home.join("p1moved"));
        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_secs(60) {
                // Wait until the export writes into its own folder.
                let written = std::fs::read_dir(&p1)
                    .unwrap()
                    .map(Result::unwrap)
                    .any(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".gossil-export-")
                            && std::fs::read_dir(entry.path())
                                .is_ok_and(|mut files| files.nth(20).is_some())
                    });
                if written {
                    std::fs::rename(&p1, &moved).unwrap();
                    std::fs::create_dir(&p1).unwrap();
                    return true;
                }
            }
            false
        })
    };
    let result = f.export(&["--as", "s", "--to", p1.join("out").to_str().unwrap()]);
    assert!(watcher.join().unwrap(), "the staging folder never showed");
    let error = refused(result);
    assert!(
        error.contains("its own folder were where they began") && !error.contains("; remove"),
        "{error}"
    );
    assert_eq!(std::fs::read_dir(&p1).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_dir(f.home.join("p1moved")).unwrap().count(),
        0
    );
}

/// An entry that another process puts at a name in the folder of the export stops it,
/// and the folder goes away with it.
#[test]
fn an_entry_in_the_folder_of_the_export_stops_it() {
    let f = Fixture::new();
    for n in 0..400 {
        write(
            &f.src,
            &format!("{n:04}"),
            &format!("{n}{}\n", "x".repeat(20_000)),
        );
    }
    write(&f.src, "zzz", "last\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let home = f.home.clone();
    let watcher = std::thread::spawn(move || {
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(60) {
            if let Some(entry) =
                std::fs::read_dir(&home)
                    .unwrap()
                    .map(Result::unwrap)
                    .find(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".gossil-export-")
                    })
            {
                return std::fs::write(entry.path().join("zzz"), "intruder").is_ok();
            }
        }
        false
    });
    let result = f.export(&["--as", "s", "--to", "../out"]);
    assert!(watcher.join().unwrap(), "the staging folder never showed");
    let error = refused(result);
    assert!(
        error.contains("capture export stopped at \"zzz\""),
        "{error}"
    );
    assert!(!f.home.join("out").exists());
    assert!(no_staging(&f.home));
}

/// A folder of a Git worktree that is no working copy takes an export (D9); the docs
/// warn that `git add` would take its files.
#[test]
fn export_takes_a_folder_in_a_git_worktree() {
    let f = Fixture::new();
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    std::fs::create_dir_all(f.home.join("gitwork/.git")).unwrap();
    ok(f.export(&["--as", "s", "--to", "../gitwork/out"]));
    assert_eq!(
        std::fs::read_to_string(f.home.join("gitwork/out/t.txt")).unwrap(),
        "t\n"
    );
}

/// Give the stored device and inode of a working copy the identity of a folder, as when
/// the file system gives the inode of a deleted root to a new folder.
fn inject_identity(repo: &Path, checkout: &str, folder: &Path) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(folder).unwrap();
    exec(
        repo,
        &format!(
            "UPDATE g_checkout_owner SET root_device='{}',root_inode='{}' WHERE checkout_id='{checkout}'",
            meta.dev(),
            meta.ino()
        ),
    );
}

/// A folder that has the inode of a deleted working copy is no working copy. Capture reads
/// it, and export writes into it. The stored identity is injected, so the test needs no
/// luck of the kernel. A folder `.gossil` in it makes it count again.
#[test]
fn a_folder_with_the_inode_of_a_deleted_working_copy_is_read() {
    let f = Fixture::new();
    let gone = f.open("gone");
    std::fs::remove_dir_all(&gone).unwrap();
    write(&f.src, "sub/a.txt", "a\n");
    inject_identity(&f.repo, "gone", &f.src);
    ok(f.capture(&f.src_text(), "s", &[]));
    ok(f.capture(f.src.join("sub").to_str().unwrap(), "t", &[]));
    ok(f.export(&["--as", "s", "--to", f.src.join("out").to_str().unwrap()]));
    assert_eq!(
        std::fs::read_to_string(f.src.join("out/sub/a.txt")).unwrap(),
        "a\n"
    );
    f.verify();
    std::fs::create_dir_all(f.src.join(".gossil")).unwrap();
    let before = f.checkins();
    let error = refused(f.capture(f.src.join("sub").to_str().unwrap(), "u", &[]));
    assert!(
        error.contains(&format!(
            "{} is a working copy of this repository",
            f.src.display()
        )),
        "{error}"
    );
    let error = refused(f.export(&["--as", "s", "--to", f.src.join("out2").to_str().unwrap()]));
    assert!(
        error.contains("is a working copy of this repository"),
        "{error}"
    );
    assert!(!f.src.join("out2").exists());
    assert_eq!(f.checkins(), before);
}

/// A working copy moved to a new path keeps its inode and its `.gossil`, so capture and
/// export refuse it by its stored identity, also when a new folder stands at the old path.
#[test]
fn a_moved_working_copy_is_refused_by_its_identity() {
    let f = Fixture::new();
    let w2 = f.open("w2");
    write(&w2, "sub/secret", "secret\n");
    write(&f.src, "t.txt", "t\n");
    ok(f.capture(&f.src_text(), "s", &[]));
    let moved = f.home.join("w2-moved");
    std::fs::rename(&w2, &moved).unwrap();
    let before = f.checkins();
    for fresh_at_old_path in [false, true] {
        if fresh_at_old_path {
            std::fs::create_dir_all(w2.join("x")).unwrap();
            let error = refused(f.capture(w2.join("x").to_str().unwrap(), "leak", &[]));
            assert!(error.contains("lies in the working copy"), "{error}");
        }
        let error = refused(f.capture(moved.join("sub").to_str().unwrap(), "leak", &[]));
        assert!(
            error.contains(&format!(
                "{} is a working copy of this repository",
                moved.display()
            )),
            "{error}"
        );
        let error =
            refused(f.export(&["--as", "s", "--to", moved.join("sub/out").to_str().unwrap()]));
        assert!(
            error.contains("is a working copy of this repository"),
            "{error}"
        );
        assert!(!moved.join("sub/out").exists());
    }
    assert_eq!(f.checkins(), before);
}
