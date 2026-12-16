//! Check how the read commands cover the code and each compartment, through fresh
//! processes (step 6, slice 5a, D1 and point j of the compartment addressing amendment).
//!
//! `status`, `diff`, `cat`, `timeline` and `log` act on the code and on every compartment
//! that the working copy shows. `--compartment main` limits a command to the code, and
//! `--compartment NAME` to one compartment. A version names a check-in of one part, and
//! each other part takes its commit at the date of that version, or the commit that the
//! same `gos v commit` wrote. Each read takes no write lock and writes nothing.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// A fixture home with a SQLite file, the working copy `one` at `one/`, and the
/// compartment `agent` of `gos i init`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no working copy holds.
    home: PathBuf,
    /// The root of the working copy `one`.
    one: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
}

impl Fixture {
    /// Make the SQLite file, open `one` and run `gos i init` there.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let fixture = Self {
            _temp: temp,
            one: home.join("one"),
            repo: home.join("repo.gossil"),
            home,
        };
        ok(fixture.run(&fixture.home, &["v", "init", &fixture.repo_text()]));
        fixture.open("one");
        ok(fixture.run(&fixture.one, &["i", "init"]));
        fixture
    }

    /// The SQLite file as text.
    fn repo_text(&self) -> String {
        self.repo.to_str().unwrap().to_owned()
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

    /// Run `gos` in the working copy `one`, and give its standard output.
    fn ok(&self, args: &[&str]) -> String {
        ok(self.run(&self.one, args))
    }

    /// Run `gos` in the working copy `one`, require status 1, and give its standard
    /// error.
    fn refused(&self, args: &[&str]) -> String {
        refused(self.run(&self.one, args))
    }

    /// Run `gos v verify` on the SQLite file.
    fn verify(&self) {
        ok(self.run(
            &self.home,
            &["v", "verify", "--repository", &self.repo_text()],
        ));
    }

    /// The first two commits of the fixture. The first records `a.txt` and
    /// `.agents/notes.md`, the second an edit of each.
    /// # Returns
    /// The S and the C of the first commit, then those of the second.
    fn two_commits(&self) -> [String; 4] {
        write(&self.one, "a.txt", "code 1\n");
        write(&self.one, ".agents/notes.md", "notes 1\n");
        self.ok(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]);
        let first = self.ok(&["v", "commit", "-m", "first"]);
        write(&self.one, "a.txt", "code 2\n");
        write(&self.one, ".agents/notes.md", "notes 2\n");
        let second = self.ok(&["v", "commit", "-m", "second"]);
        [
            hash_of(first.lines().next().unwrap()),
            c_of(&first, "agent"),
            hash_of(second.lines().next().unwrap()),
            c_of(&second, "agent"),
        ]
    }

    /// The hash of the shared root.
    fn root_hash(&self) -> String {
        rows(
            &self.repo,
            "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
        )[0]
        .clone()
    }
}

/// Write a working file, with its folders.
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

/// The full hash at the end of a line.
fn hash_of(line: &str) -> String {
    line.rsplit(' ').next().unwrap().to_owned()
}

/// The hash of the C of a compartment in the output of a commit.
fn c_of(out: &str, name: &str) -> String {
    let start = format!("Recorded private check-in of the compartment {name}: ");
    hash_of(
        out.lines()
            .find(|line| line.starts_with(&start))
            .unwrap_or_else(|| panic!("no C of {name}: {out}")),
    )
}

/// The lines of `status` after its legend.
fn status(f: &Fixture, root: &Path, rest: &[&str]) -> Vec<String> {
    let mut args = vec!["v", "status"];
    args.extend_from_slice(rest);
    ok(f.run(root, &args))
        .lines()
        .skip(1)
        .map(str::to_owned)
        .collect()
}

/// `status` lists the code first, then one group for each compartment with a working
/// file, under a heading that names the C that the working copy shows. `--compartment
/// main` lists the code only, and `--compartment NAME` one compartment, with its heading
/// even when it has no working file.
#[test]
fn status_groups_the_working_files_of_each_compartment() {
    let f = Fixture::new();
    // A compartment with no working file and no check-in has no group.
    write(&f.one, "a.txt", "code 1\n");
    f.ok(&["v", "add", "--path", "a.txt"]);
    assert_eq!(status(&f, &f.one, &[]), ["A\t\"a.txt\""]);
    write(&f.one, ".agents/notes.md", "notes 1\n");
    f.ok(&["v", "add", "--path", ".agents/notes.md"]);
    assert_eq!(
        status(&f, &f.one, &[]),
        [
            "A\t\"a.txt\"",
            "Compartment agent, with no check-in yet:",
            "A\t\".agents/notes.md\""
        ]
    );
    let out = f.ok(&["v", "commit", "-m", "first"]);
    let c = c_of(&out, "agent");
    write(&f.one, ".agents/notes.md", "notes 2\n");
    let heading = format!("Compartment agent at check-in {c}:");
    assert_eq!(
        status(&f, &f.one, &[]),
        ["R\t\"a.txt\"", heading.as_str(), "E\t\".agents/notes.md\""]
    );
    assert_eq!(
        status(&f, &f.one, &["--compartment", "agent"]),
        [heading.as_str(), "E\t\".agents/notes.md\""]
    );
    assert_eq!(
        status(&f, &f.one, &["--compartment", "main", "--hash"]),
        ["R\t\"a.txt\""]
    );
    // Each path is named from the current folder, in each group.
    assert_eq!(
        status(&f, &f.one.join(".agents"), &[]),
        ["R\t\"../a.txt\"", heading.as_str(), "E\t\"notes.md\""]
    );
    // A named compartment with no working file keeps its heading.
    f.ok(&["v", "compartment", "new", "beta", "--path", "notes/*"]);
    assert_eq!(
        status(&f, &f.one, &["--compartment", "beta"]),
        ["Compartment beta, with no check-in yet:"]
    );
    assert_eq!(
        status(&f, &f.one, &[]),
        ["R\t\"a.txt\"", heading.as_str(), "E\t\".agents/notes.md\""]
    );
    f.verify();
}

/// `status` says when a compartment is behind: another working copy at the same head
/// committed the notes alone, so the C of that head moved (CBR-06).
#[test]
fn status_notes_a_compartment_behind_its_tip() {
    let f = Fixture::new();
    let [_, c1, _, c2] = f.two_commits();
    let two = f.open("two");
    // The working copy one records a later C at the same head.
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let c3 = c_of(&f.ok(&["v", "commit", "-m", "third"]), "agent");
    let note = format!(
        "NOTE: the compartment agent is behind the tip of its branch, {c3}. Run gos v update, or commit, to take it in."
    );
    assert_eq!(
        status(&f, &two, &[]),
        [
            "R\t\"a.txt\"".to_owned(),
            format!("Compartment agent at check-in {c2}:"),
            "R\t\".agents/notes.md\"".to_owned(),
            note.clone(),
        ]
    );
    assert_eq!(
        status(&f, &two, &["--compartment", "main"]),
        ["R\t\"a.txt\""]
    );
    assert_eq!(
        status(&f, &two, &["--compartment", "agent"]).last(),
        Some(&note)
    );
    // The note goes once the working copy takes the tip in.
    ok(f.run(&two, &["v", "update"]));
    assert!(
        !status(&f, &two, &[])
            .iter()
            .any(|line| line.starts_with("NOTE"))
    );
    assert_ne!(c1, c3);
    f.verify();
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

/// Make a folder a Git worktree with one commit, which Git keeps `.gossil` out of.
fn git_worktree(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    std::fs::write(dir.join(".git/info/exclude"), ".gossil/\nnotes/\n").unwrap();
    std::fs::write(dir.join("README"), "r\n").unwrap();
    git(dir, &["add", "README"]);
    git(dir, &["commit", "-q", "-m", "one"]);
}

/// Beside Git, `status` says when the working copy keeps a compartment behind the tip of
/// its one branch, because the tip holds a path that the working copy tracks as code. A
/// path that the code tracked before the root held `.git` gives that state.
#[test]
fn status_notes_a_compartment_held_back_beside_git() {
    let f = Fixture::new();
    write(&f.one, "notes/x.md", "code\n");
    f.ok(&["v", "add", "--path", "notes/x.md"]);
    f.ok(&["v", "commit", "-m", "code notes"]);
    git_worktree(&f.one);
    f.ok(&["v", "compartment", "new", "beta", "--path", "notes/*"]);
    let three = f.home.join("three");
    git_worktree(&three);
    f.open("three");
    ok(f.run(&three, &["v", "update", &f.root_hash()]));
    write(&three, "notes/x.md", "private\n");
    ok(f.run(&three, &["v", "add", "--path", "notes/x.md"]));
    let tip = c_of(&ok(f.run(&three, &["v", "commit", "-m", "beta"])), "beta");
    let lines = status(&f, &f.one, &["--compartment", "beta"]);
    assert_eq!(
        lines,
        [
            "Compartment beta, with no check-in yet:".to_owned(),
            format!(
                "NOTE: the compartment beta stays behind the tip of its branch, {tip}: its check-in {tip} holds \"notes/x.md\", which this working copy tracks as code."
            ),
        ]
    );
    f.verify();
}

/// A name of `--compartment` that names no compartment of working files is refused by
/// each read command, before any read, with exit status 1.
#[test]
fn each_read_command_refuses_a_name_that_names_no_compartment() {
    let f = Fixture::new();
    f.two_commits();
    let commands: [&[&str]; 5] = [
        &["v", "status"],
        &["v", "diff"],
        &["v", "cat", "--path", "a.txt"],
        &["v", "timeline"],
        &["v", "log"],
    ];
    for command in commands {
        let with = |name: &str| {
            let mut args = command.to_vec();
            args.extend_from_slice(&["--compartment", name]);
            refused(f.run(&f.one, &args))
        };
        let error = with("nope");
        assert!(
            error.contains(
                "--compartment: no compartment is named \"nope\". Give main for the code"
            ),
            "{command:?}: {error}"
        );
        // The name is exact, in its letter case.
        assert!(with("Agent").contains("no compartment is named \"Agent\""));
        assert!(with("MAIN").contains("no compartment is named \"MAIN\""));
        let error = with("issues");
        assert!(
            error.contains("the compartment issues holds the tasks of gos i"),
            "{command:?}: {error}"
        );
        let long = "x".repeat(256);
        assert!(with(&long).contains("--compartment NAME must have 1 to 255 bytes"));
        assert!(with("").contains("--compartment NAME must have 1 to 255 bytes"));
        let mut twice = command.to_vec();
        twice.extend_from_slice(&["--compartment", "main", "--compartment", "agent"]);
        assert!(!f.run(&f.one, &twice).status.success(), "{command:?}");
        let mut bare = command.to_vec();
        bare.push("--compartment");
        assert!(!f.run(&f.one, &bare).status.success(), "{command:?}");
    }
}

/// `diff` shows the code first, then each compartment under a line that names its
/// commits. A code version takes each compartment at the C that the same commit wrote, or
/// at the newest C before it, and a C as the version takes the code at its date.
#[test]
fn diff_covers_each_compartment_and_takes_each_other_part_at_the_date_of_a_version() {
    let f = Fixture::new();
    let [s1, c1, s2, c2] = f.two_commits();
    // Nothing changed since the second commit, in either part.
    assert_eq!(f.ok(&["v", "diff"]), "");
    assert_eq!(f.ok(&["v", "diff", "-r", &s2]), "");
    assert_eq!(f.ok(&["v", "diff", "-r", &c2[..12]]), "");
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let header = format!("COMPARTMENT agent: from check-in {c2} to the working files\n");
    let diff = f.ok(&["v", "diff"]);
    let code = "Index: a.txt\n==================================================================\n--- a.txt\t\n+++ a.txt\t\n@@ -1,1 +1,1 @@\n-code 2\n+code 3\n\n";
    let notes = "Index: .agents/notes.md\n==================================================================\n--- .agents/notes.md\t\n+++ .agents/notes.md\t\n@@ -1,1 +1,1 @@\n-notes 2\n+notes 3\n\n";
    assert_eq!(diff, format!("{code}{header}{notes}"));
    assert_eq!(f.ok(&["v", "diff", "--compartment", "main"]), code);
    assert_eq!(
        f.ok(&["v", "diff", "--compartment", "agent"]),
        format!("{header}{notes}")
    );
    // A named path shows only its part.
    assert_eq!(
        f.ok(&["v", "diff", "--path", ".agents/notes.md"]),
        format!("{header}{notes}")
    );
    // A version of the code: the code against it, the compartment against the C of the
    // same commit, which is dated after the S.
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "-r", &s1]),
        format!(
            "CHANGED  a.txt\nCOMPARTMENT agent: from check-in {c1} to the working files\nCHANGED  .agents/notes.md\n"
        )
    );
    // A C as the version: the compartment against it, the code against its S.
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "-r", &c1[..10]]),
        format!(
            "COMPARTMENT main: from check-in {s1} to the working files\nCHANGED  a.txt\nCOMPARTMENT agent: from check-in {c1} to the working files\nCHANGED  .agents/notes.md\n"
        )
    );
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "-r", &c1, "--compartment", "agent"]),
        format!(
            "COMPARTMENT agent: from check-in {c1} to the working files\nCHANGED  .agents/notes.md\n"
        )
    );
    // Two versions.
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "--from", &s1, "--to", &s2]),
        format!(
            "CHANGED a.txt\nCOMPARTMENT agent: from check-in {c1} to check-in {c2}\nCHANGED .agents/notes.md\n"
        )
    );
    assert_eq!(
        f.ok(&[
            "v",
            "diff",
            "--from",
            &s1,
            "--to",
            &s2,
            "--compartment",
            "agent"
        ]),
        format!(
            "COMPARTMENT agent: from check-in {c1} to check-in {c2}\nIndex: .agents/notes.md\n==================================================================\n--- .agents/notes.md\t\n+++ .agents/notes.md\t\n@@ -1,1 +1,1 @@\n-notes 1\n+notes 2\n\n"
        )
    );
    // The shared root is older than every C, so the compartment had no check-in then.
    let root = f.root_hash();
    assert_eq!(
        f.ok(&[
            "v",
            "diff",
            "--brief",
            "-r",
            &root,
            "--compartment",
            "agent"
        ]),
        "COMPARTMENT agent: from no check-in to the working files\nADDED    .agents/notes.md\n"
    );
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "--from", &root, "--to", &c2]),
        format!(
            "COMPARTMENT main: from check-in {root} to check-in {s2}\nADDED   a.txt\nCOMPARTMENT agent: from no check-in to check-in {c2}\nADDED   .agents/notes.md\n"
        )
    );
    // A path that no part holds is refused after the output, as in Fossil.
    let error = f.refused(&["v", "diff", "--path", "nothing.md"]);
    assert!(error.contains("not found: 'nothing.md'"), "{error}");
    f.verify();
}

/// `cat` reads each path from the part that holds it: with no version, from the head of
/// the code or the C that the working copy shows, and with a version, from that version
/// or the commit of the part at its date.
#[test]
fn cat_reads_each_path_from_its_part() {
    let f = Fixture::new();
    let [s1, c1, s2, _] = f.two_commits();
    write(&f.one, ".agents/notes.md", "unsaved\n");
    assert_eq!(
        f.ok(&["v", "cat", "--path", "a.txt", "--path", ".agents/notes.md"]),
        "code 2\nnotes 2\n"
    );
    assert_eq!(
        f.ok(&[
            "v",
            "cat",
            "-r",
            &s1,
            "--path",
            ".agents/notes.md",
            "--path",
            "a.txt"
        ]),
        "notes 1\ncode 1\n"
    );
    assert_eq!(
        f.ok(&["v", "cat", "-r", &c1[..8], "--path", "a.txt"]),
        "code 1\n"
    );
    assert_eq!(
        f.ok(&[
            "v",
            "cat",
            "--compartment",
            "agent",
            "-r",
            &s2,
            "--path",
            ".agents/notes.md"
        ]),
        "notes 2\n"
    );
    // Each part holds its own paths only.
    let error = f.refused(&[
        "v",
        "cat",
        "--compartment",
        "main",
        "--path",
        ".agents/notes.md",
    ]);
    assert!(error.contains("no such file: .agents/notes.md"), "{error}");
    let error = f.refused(&["v", "cat", "--compartment", "agent", "--path", "a.txt"]);
    assert!(error.contains("no such file: a.txt"), "{error}");
    let root = f.root_hash();
    let error = f.refused(&["v", "cat", "-r", &root, "--path", ".agents/notes.md"]);
    assert!(
        error.contains(&format!(
            "file .agents/notes.md does not exist in check-in {root}"
        )),
        "{error}"
    );
    // A C is still no version of the code for update.
    assert!(!f.run(&f.one, &["v", "update", &c1]).status.success());
}

/// `timeline` and `log` name the compartment of each entry, and the text names the code
/// check-in of each C. `--compartment NAME` lists the chain of that compartment that ends
/// at the C of the head, with no shared root, and `--compartment main` the code only, with
/// the shared root last. Pages count the entries of the part.
#[test]
fn timeline_names_the_compartment_of_each_entry() {
    let f = Fixture::new();
    let [s1, c1, s2, c2] = f.two_commits();
    let root = f.root_hash();
    let entries = |args: &[&str]| -> Vec<(String, String)> {
        f.ok(args)
            .lines()
            .map(|line| {
                let row: serde_json::Value = serde_json::from_str(line).unwrap();
                (
                    row["hash"].as_str().unwrap().to_owned(),
                    row["compartment"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let pair = |hash: &str, name: &str| (hash.to_owned(), name.to_owned());
    assert_eq!(
        entries(&["v", "timeline"]),
        [
            pair(&c2, "agent"),
            pair(&s2, "main"),
            pair(&c1, "agent"),
            pair(&s1, "main"),
            pair(&root, "main"),
        ]
    );
    assert_eq!(
        entries(&["v", "log", "--compartment", "agent"]),
        [pair(&c2, "agent"), pair(&c1, "agent")]
    );
    assert_eq!(
        entries(&["v", "timeline", "--compartment", "main"]),
        [pair(&s2, "main"), pair(&s1, "main"), pair(&root, "main")]
    );
    assert_eq!(
        entries(&[
            "v",
            "timeline",
            "--compartment",
            "agent",
            "-n",
            "1",
            "--offset",
            "1"
        ]),
        [pair(&c1, "agent")]
    );
    assert_eq!(
        entries(&["v", "timeline", "--compartment", "main", "--offset", "2"]),
        [pair(&root, "main")]
    );
    assert!(entries(&["v", "timeline", "--compartment", "agent", "--offset", "2"]).is_empty());
    // A compartment with no check-in has an empty timeline.
    f.ok(&["v", "compartment", "new", "beta", "--path", "notes/*"]);
    assert!(entries(&["v", "timeline", "--compartment", "beta"]).is_empty());
    // The text names the compartment of a C only.
    let text = f.ok(&["v", "timeline", "--format", "text"]);
    let line = |hash: &str| {
        text.lines()
            .find(|line| line.contains(&format!("[{}]", &hash[..10])))
            .unwrap()
            .to_owned()
    };
    assert!(
        line(&c2).ends_with(&format!(" compartment: agent code: {})", &s2[..10])),
        "{text}"
    );
    assert!(line(&s2).ends_with("(user: tester tags: trunk)"), "{text}");
}

/// The state of the SQLite file: the bytes of each file of the home whose name starts
/// with the name of the SQLite file.
fn on_disk(f: &Fixture) -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(&f.home)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("repo.gossil")
        })
        .map(|path| {
            (
                path.file_name().unwrap().to_str().unwrap().to_owned(),
                std::fs::read(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// Each read command with each scope answers while another connection holds the write
/// lock, and none changes a byte of the SQLite file. So a read takes no write lock and
/// writes no row and no artifact.
#[test]
fn the_reads_take_no_write_lock_and_write_nothing() {
    let f = Fixture::new();
    let [s1, c1, _, _] = f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let mut commands: Vec<Vec<&str>> = Vec::new();
    for scope in [None, Some("main"), Some("agent")] {
        let reads: [&[&str]; 8] = [
            &["v", "status"],
            &["v", "diff"],
            &["v", "diff", "-r", &s1],
            &["v", "diff", "--from", &c1, "--to", "current"],
            &["v", "cat", "--path", "a.txt"],
            &["v", "cat", "-r", &c1, "--path", ".agents/notes.md"],
            &["v", "timeline"],
            &["v", "log", "--format", "text"],
        ];
        for read in reads {
            let mut args = read.to_vec();
            if let Some(name) = scope {
                args.extend_from_slice(&["--compartment", name]);
            }
            commands.push(args);
        }
    }
    let before = on_disk(&f);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let database = runtime
        .block_on(libsql::Builder::new_local(&f.repo).build())
        .unwrap();
    let connection = database.connect().unwrap();
    runtime
        .block_on(connection.execute_batch("BEGIN IMMEDIATE; DELETE FROM g_vfile"))
        .unwrap();
    for args in &commands {
        let out = f.run(&f.one, args);
        // A refusal of a path that the part does not hold is a read too.
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success()
                || text.contains("no such file")
                || text.contains("does not exist"),
            "{args:?}: {text}"
        );
        assert!(!text.contains("locked"), "{args:?}: {text}");
    }
    runtime
        .block_on(connection.execute_batch("ROLLBACK"))
        .unwrap();
    drop(connection);
    drop(database);
    for args in &commands {
        f.run(&f.one, args);
    }
    assert!(on_disk(&f) == before, "a read changed the SQLite file");
    f.verify();
}

/// Run the pinned Fossil in the fixture home, and give its standard output.
fn fossil(f: &Fixture, args: &[&str]) -> String {
    let output = Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"))
        .args(args)
        .current_dir(&f.home)
        .env("HOME", &f.home)
        .env("FOSSIL_HOME", &f.home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Stock Fossil reads the same state as the reads of Gossil, on a copy of the SQLite file.
/// `fossil cat -R` gives the bytes of `gos v cat -r` at each check-in of each part,
/// `fossil diff -R --from --to` the text of `gos v diff --from --to` of one part, and
/// `fossil timeline` the check-ins of `gos v timeline`, each C on the branch of its
/// compartment that follows `trunk`.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_what_the_reads_of_each_part_print() {
    let f = Fixture::new();
    let [s1, c1, s2, c2] = f.two_commits();
    let copy = f.home.join("copy.fossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    let copy = copy.to_str().unwrap();
    for (version, path) in [
        (&s1, "a.txt"),
        (&s2, "a.txt"),
        (&c1, ".agents/notes.md"),
        (&c2, ".agents/notes.md"),
    ] {
        assert_eq!(
            f.ok(&["v", "cat", "-r", version, "--path", path]),
            fossil(&f, &["cat", "-R", copy, "-r", version, path]),
            "{version} {path}"
        );
    }
    assert_eq!(
        f.ok(&[
            "v",
            "diff",
            "--from",
            &s1,
            "--to",
            &s2,
            "--compartment",
            "main"
        ]),
        fossil(&f, &["diff", "-R", copy, "--from", &s1, "--to", &s2])
    );
    let gos = f.ok(&[
        "v",
        "diff",
        "--from",
        &c1,
        "--to",
        &c2,
        "--compartment",
        "agent",
    ]);
    let header = format!("COMPARTMENT agent: from check-in {c1} to check-in {c2}\n");
    assert_eq!(
        gos.strip_prefix(&header).unwrap(),
        fossil(&f, &["diff", "-R", copy, "--from", &c1, "--to", &c2])
    );
    // The same check-ins, newest first, and each C on the branch of its compartment.
    let id = rows(
        &f.repo,
        "SELECT compartment_id FROM g_compartment WHERE name='agent'",
    )[0]
    .clone();
    let ours: Vec<String> = f
        .ok(&["v", "timeline", "-n", "0"])
        .lines()
        .map(|line| {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            let branch = match row["compartment"].as_str().unwrap() {
                "main" => row["branch"].as_str().unwrap().to_owned(),
                "agent" => format!("gossil-compartment/{id}/trunk"),
                other => panic!("{other}"),
            };
            format!("{} {branch}", row["hash"].as_str().unwrap())
        })
        .collect();
    let stock: Vec<String> = fossil(
        &f,
        &["timeline", "-R", copy, "-t", "ci", "-n", "0", "-F", "%H %b"],
    )
    .lines()
    .filter(|line| !line.starts_with("+++"))
    .map(str::to_owned)
    .collect();
    assert_eq!(ours, stock);
}

/// The version that the working copy is at, `current` or the name of its branch, reads
/// each compartment at the C that the working copy shows, as no version does, also after
/// a commit of a compartment alone.
#[test]
fn the_version_of_the_working_copy_reads_each_compartment_at_its_shown_c() {
    let f = Fixture::new();
    f.two_commits();
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let c3 = c_of(&f.ok(&["v", "commit", "-m", "notes only"]), "agent");
    for version in ["current", "trunk"] {
        assert_eq!(
            f.ok(&["v", "cat", "-r", version, "--path", ".agents/notes.md"]),
            "notes 3\n",
            "{version}"
        );
        assert_eq!(f.ok(&["v", "diff", "-r", version]), "", "{version}");
    }
    write(&f.one, ".agents/notes.md", "notes 4\n");
    assert_eq!(
        f.ok(&["v", "diff", "--brief", "-r", "current"]),
        f.ok(&["v", "diff", "--brief"])
    );
    assert!(
        f.ok(&["v", "diff", "--brief"])
            .starts_with(&format!("COMPARTMENT agent: from check-in {c3} ")),
    );
}

/// `--compartment` refuses the label of a Git source, whose working files Git holds.
#[test]
fn each_read_command_refuses_a_git_source() {
    let f = Fixture::new();
    let source = f.home.join("src");
    std::fs::create_dir(&source).unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&source)
            .env("HOME", &f.home)
            .env("GIT_AUTHOR_NAME", "A")
            .env("GIT_AUTHOR_EMAIL", "a@example.invalid")
            .env("GIT_COMMITTER_NAME", "A")
            .env("GIT_COMMITTER_EMAIL", "a@example.invalid")
            .output()
            .expect("not-run: no git executable on PATH");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(source.join("README"), "text").unwrap();
    git(&["add", "README"]);
    git(&["commit", "-q", "-m", "one"]);
    f.ok(&[
        "v",
        "source",
        "add",
        "--backend",
        "git",
        "--path",
        source.to_str().unwrap(),
        "--label",
        "gsrc",
    ]);
    for command in [
        &["v", "status"][..],
        &["v", "diff"],
        &["v", "cat", "--path", "a.txt"],
        &["v", "timeline"],
    ] {
        let mut args = command.to_vec();
        args.extend_from_slice(&["--compartment", "gsrc"]);
        let error = f.refused(&args);
        assert!(
            error
                .contains("--compartment: \"gsrc\" is a Git source, whose working files Git holds"),
            "{command:?}: {error}"
        );
    }
}

/// A C as the version takes the code at the check-in that its card names, also in a
/// working copy at the shared root, whose chain of commits holds only the root.
#[test]
fn a_working_copy_at_the_root_reads_the_code_that_the_card_of_a_c_names() {
    let f = Fixture::new();
    let [s1, c1, s2, _] = f.two_commits();
    let root = f.root_hash();
    let two = f.open("two");
    ok(f.run(&two, &["v", "update", &root]));
    assert_eq!(
        ok(f.run(
            &two,
            &[
                "v",
                "diff",
                "--brief",
                "--from",
                &c1,
                "--to",
                &s2,
                "--compartment",
                "main"
            ]
        )),
        format!("COMPARTMENT main: from check-in {s1} to check-in {s2}\nCHANGED a.txt\n")
    );
}

/// Run SQL statements on the SQLite file, as a stock Fossil command leaves it.
fn edit(repo: &Path, sql: &str) {
    let repo = repo.to_owned();
    let sql = sql.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(&sql)
                .await
                .unwrap();
        });
}

/// Check the reads after a stock `fossil publish` of the newest C, which deletes its row of
/// the table `private`. A read of every part shows the code only, with a note on standard
/// error, and a read of the code shows it with no note, as before the change. A read of
/// the compartment refuses that state.
fn reads_after_a_published_c(f: &Fixture) {
    let out = f.run(&f.one, &["v", "status"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .skip(1)
            .collect::<Vec<_>>(),
        ["R\t\"a.txt\""]
    );
    let note = String::from_utf8(out.stderr).unwrap();
    assert!(
        note.contains("NOTE: this read shows the code only, because gos v verify refuses the state of the compartments: "),
        "{note}"
    );
    let out = f.run(&f.one, &["v", "status", "--compartment", "main"]);
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    let out = f.run(&f.one, &["v", "cat", "--path", "a.txt"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"code 2\n");
    assert!(
        String::from_utf8_lossy(&out.stderr).starts_with("NOTE: this read shows the code only")
    );
    let error = f.refused(&["v", "cat", "--path", ".agents/notes.md"]);
    assert!(error.contains("no such file: .agents/notes.md"), "{error}");
    let out = f.run(&f.one, &["v", "diff"]);
    assert!(out.status.success() && out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).starts_with("NOTE: this read shows the code only")
    );
    f.ok(&["v", "diff", "--compartment", "main"]);
    f.ok(&["v", "timeline"]);
    for command in [
        &["v", "status"][..],
        &["v", "diff"],
        &["v", "cat", "--path", "a.txt"],
    ] {
        let mut args = command.to_vec();
        args.extend_from_slice(&["--compartment", "agent"]);
        let error = f.refused(&args);
        assert!(
            error.contains("is not an open private check-in"),
            "{command:?}: {error}"
        );
    }
}

/// The reads go on after the newest C lost its row of the table `private`, as a stock
/// `fossil publish` leaves it.
#[test]
fn the_reads_go_on_after_a_c_lost_its_privacy() {
    let f = Fixture::new();
    let [_, _, _, c2] = f.two_commits();
    edit(
        &f.repo,
        &format!("DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{c2}')"),
    );
    reads_after_a_published_c(&f);
}

/// The reads go on after a stock `fossil publish` of the newest C.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn the_reads_go_on_after_a_stock_publish_of_a_c() {
    let f = Fixture::new();
    let [_, _, _, c2] = f.two_commits();
    let repo = f.repo_text();
    fossil(&f, &["publish", "-R", &repo, &c2]);
    reads_after_a_published_c(&f);
}
