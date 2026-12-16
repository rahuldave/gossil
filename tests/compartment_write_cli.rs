//! Check `--compartment NAME` on the write commands, through fresh processes (step 6,
//! slice 5b, D1 and points i, k and l of the compartment addressing amendment).
//!
//! `commit`, `revert`, `undo`, `redo`, `update` and `checkout` act on the code and on
//! every compartment that the working copy shows. `--compartment main` limits a command
//! to the code, and `--compartment NAME` to one compartment. Each other part keeps its
//! working files and its tracked rows, and one `undo` takes back exactly what the limited
//! command changed. In Gossil alone `update --compartment` and `checkout --compartment`
//! exit 69, since a move of one part would leave the others off the notes of their
//! version. Beside Git they still move one part, so their cases run over a Git worktree.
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

    /// Make the SQLite file, record two check-ins of the code `a.txt`, then make the root
    /// of `one` a Git worktree and record two check-ins of `.agents/notes.md`. Run `pre`
    /// in `one` before the root holds `.git`, since add takes no path of the code there.
    /// # Returns
    /// The fixture, and the two check-ins of the code and the two C, as
    /// [`Fixture::two_commits`] gives them.
    fn beside_git(pre: impl FnOnce(&Self)) -> (Self, [String; 4]) {
        let f = Self::new();
        write(&f.one, "a.txt", "code 1\n");
        f.ok(&["v", "add", "--path", "a.txt"]);
        let s1 = hash_of(
            f.ok(&["v", "commit", "-m", "code 1"])
                .lines()
                .next()
                .unwrap(),
        );
        write(&f.one, "a.txt", "code 2\n");
        let s2 = hash_of(
            f.ok(&["v", "commit", "-m", "code 2"])
                .lines()
                .next()
                .unwrap(),
        );
        pre(&f);
        git_worktree(&f.one);
        write(&f.one, ".agents/notes.md", "notes 1\n");
        f.ok(&["v", "add", "--path", ".agents/notes.md"]);
        let first = f.ok(&["v", "commit", "-m", "first", "--compartment", "agent"]);
        write(&f.one, ".agents/notes.md", "notes 2\n");
        let second = f.ok(&["v", "commit", "-m", "second", "--compartment", "agent"]);
        let hashes = [s1, c_of(&first, "agent"), s2, c_of(&second, "agent")];
        (f, hashes)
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

/// Make a folder a Git worktree with one commit of the file `README`.
fn git_worktree(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    std::fs::write(dir.join(".git/info/exclude"), ".gossil/\n.agents/\n").unwrap();
    std::fs::write(dir.join("README"), "r\n").unwrap();
    git(dir, &["add", "README"]);
    git(dir, &["commit", "-q", "-m", "one"]);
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

/// The text of each tracked working file of the working copy `one`.
fn files(f: &Fixture) -> Vec<String> {
    ["a.txt", ".agents/notes.md"]
        .iter()
        .map(|path| std::fs::read_to_string(f.one.join(path)).unwrap_or_default())
        .collect()
}

/// `commit --compartment NAME` records the working files of that compartment only, in a
/// C on its branch, and `--compartment main` the code only. Each other part keeps its
/// edits, and a commit with no change of its part records nothing.
#[test]
fn commit_records_one_part_and_keeps_the_rest() {
    let f = Fixture::new();
    let [s1, ..] = f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let out = f.ok(&["v", "commit", "-m", "agent only", "--compartment", "agent"]);
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    assert!(!out.contains("shared check-in"), "{out}");
    let c3 = c_of(&out, "agent");
    assert_eq!(
        status(&f, &f.one, &[]),
        [
            "E\t\"a.txt\"".to_owned(),
            format!("Compartment agent at check-in {c3}:"),
            "R\t\".agents/notes.md\"".to_owned(),
        ]
    );
    // The code did not move.
    let head = f.ok(&["v", "info"]);
    assert!(!head.contains(&s1), "{head}");
    let none = f.refused(&["v", "commit", "-m", "again", "--compartment", "agent"]);
    assert!(none.starts_with("No changes"), "{none}");
    write(&f.one, ".agents/notes.md", "notes 4\n");
    let out = f.ok(&["v", "commit", "-m", "code only", "--compartment=main"]);
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    assert!(!out.contains("compartment agent"), "{out}");
    assert_eq!(
        status(&f, &f.one, &[]),
        [
            "R\t\"a.txt\"".to_owned(),
            format!("Compartment agent at check-in {c3}:"),
            "E\t\".agents/notes.md\"".to_owned(),
        ]
    );
    assert_eq!(files(&f), ["code 3\n", "notes 4\n"]);
    f.verify();
}

/// A commit of one compartment refuses the options that name the check-in of the code.
#[test]
fn commit_of_a_compartment_refuses_branch_tag_and_close() {
    let f = Fixture::new();
    f.two_commits();
    write(&f.one, ".agents/notes.md", "notes 3\n");
    for extra in [
        &["--branch", "b"][..],
        &["--tag", "t"],
        &["--close"],
        &["-b", "b", "--scope", "shared"],
    ] {
        let mut args = vec!["v", "commit", "-m", "x", "--compartment", "agent"];
        args.extend_from_slice(extra);
        let error = f.refused(&args);
        assert!(
            error.starts_with("commit refuses --branch, --tag and --close with --compartment NAME"),
            "{extra:?}: {error}"
        );
    }
    // With main they keep their meaning.
    write(&f.one, "a.txt", "code 3\n");
    let out = f.ok(&[
        "v",
        "commit",
        "-m",
        "x",
        "--compartment",
        "main",
        "--tag",
        "t1",
    ]);
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    f.verify();
}

/// `revert --compartment NAME` drops the edits of that part only, and refuses a path of
/// another part by name. `undo` takes it back, and `redo` again. With `-r VERSION` it
/// writes the working files of that part from the C of the version.
#[test]
fn revert_drops_the_edits_of_one_part_and_undo_takes_it_back() {
    let f = Fixture::new();
    let [s1, ..] = f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let out = f.ok(&["v", "revert", "--compartment", "agent"]);
    assert!(out.starts_with("REVERT   .agents/notes.md\n"), "{out}");
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    let error = f.refused(&["v", "revert", "--compartment", "agent", "--path", "a.txt"]);
    assert_eq!(
        error,
        "\"a.txt\" is a working file of main, and --compartment agent covers only the working files of agent; nothing was changed\n"
    );
    f.ok(&["v", "undo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 3\n"]);
    f.ok(&["v", "redo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.ok(&["v", "undo"]);
    let out = f.ok(&["v", "revert", "--compartment=main"]);
    assert_eq!(out.lines().next(), Some("REVERT   a.txt"));
    assert_eq!(files(&f), ["code 2\n", "notes 3\n"]);
    // A revert of main may take -r, with a path, as in Fossil.
    f.ok(&["v", "undo"]);
    f.ok(&[
        "v",
        "revert",
        "--compartment",
        "main",
        "-r",
        "trunk",
        "--path",
        "a.txt",
    ]);
    assert_eq!(files(&f), ["code 2\n", "notes 3\n"]);
    // A revert of a compartment with -r takes its working files from the C of the version,
    // and keeps the code.
    f.ok(&["v", "revert", "--compartment", "agent", "-r", &s1]);
    assert_eq!(files(&f), ["code 2\n", "notes 1\n"]);
    f.ok(&["v", "undo"]);
    assert_eq!(files(&f), ["code 2\n", "notes 3\n"]);
    f.verify();
}

/// `undo --compartment NAME` and `redo --compartment NAME` take the saved state back only
/// when it changes that part alone. Each other saved state is refused, with the parts that
/// it changes, also in a dry run, and nothing changes.
#[test]
fn undo_of_one_part_takes_back_only_a_saved_state_of_that_part() {
    let f = Fixture::new();
    f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    f.ok(&["v", "revert", "--compartment", "agent"]);
    for args in [
        &["v", "undo", "--compartment", "main"][..],
        &["v", "undo", "-n", "--compartment", "main"],
    ] {
        let error = f.refused(args);
        assert_eq!(
            error,
            "undo --compartment main refuses: the saved state of gos v revert --compartment agent differs from the working copy in agent, which --compartment main leaves out, and undo takes a saved state back whole. Run gos v undo without --compartment to take all of it back; nothing was changed\n"
        );
    }
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    let out = f.ok(&["v", "undo", "--compartment", "agent"]);
    assert_eq!(out, "UNDO   .agents/notes.md\n");
    assert_eq!(files(&f), ["code 3\n", "notes 3\n"]);
    // The code keeps its edit and its row.
    assert_eq!(
        status(&f, &f.one, &["--compartment", "main"]),
        ["E\t\"a.txt\""]
    );
    f.refused(&["v", "redo", "--compartment", "main"]);
    f.ok(&["v", "redo", "--compartment=agent"]);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    // A plain undo then takes the partial redo back exactly.
    f.ok(&["v", "undo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 3\n"]);
    // A revert of both parts can only be taken back whole.
    f.ok(&["v", "revert"]);
    let error = f.refused(&["v", "undo", "--compartment", "agent"]);
    assert!(
        error.contains(
            "differs from the working copy in main, which --compartment agent leaves out"
        ),
        "{error}"
    );
    f.ok(&["v", "undo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 3\n"]);
    f.verify();
}

/// Beside Git, `update --compartment NAME VERSION` moves that compartment alone to a C of
/// its branch, and keeps the code with its edits. With no version, or `tip`, it moves it
/// to the tip. One `undo` takes the move back. A version of the code, and a name that
/// matches no C of the branch, are refused.
#[test]
fn update_of_one_compartment_moves_it_alone() {
    let (f, [s1, c1, s2, c2]) = Fixture::beside_git(|_| {});
    write(&f.one, "a.txt", "code 3\n");
    let out = f.ok(&["v", "update", "--compartment", "agent", &c1[..12]]);
    assert!(
        out.contains(&format!("compartment:  agent at {}", &c1[..40])),
        "{out}"
    );
    assert!(
        out.contains(&format!("updated-to:   {}", &s2[..40])),
        "{out}"
    );
    assert_eq!(files(&f), ["code 3\n", "notes 1\n"]);
    f.ok(&["v", "undo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.ok(&["v", "redo"]);
    assert_eq!(files(&f), ["code 3\n", "notes 1\n"]);
    f.ok(&["v", "update", "--compartment=agent", "tip"]);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.ok(&["v", "update", "--compartment", "agent", &c1]);
    f.ok(&["v", "update", "--compartment", "agent"]);
    assert_eq!(
        status(&f, &f.one, &["--compartment", "agent"]),
        [
            format!("Compartment agent at check-in {c2}:"),
            "R\t\".agents/notes.md\"".to_owned()
        ]
    );
    for name in ["trunk", s1.as_str(), "nope"] {
        let error = f.refused(&["v", "update", "--compartment", "agent", name]);
        assert!(
            error.contains("names no single check-in of the compartment agent")
                || error.contains("takes the hash of a check-in of the compartment agent"),
            "{name}: {error}"
        );
    }
    // An edit of a working file that the move changes stops it.
    write(&f.one, ".agents/notes.md", "notes 9\n");
    let error = f.refused(&["v", "update", "--compartment", "agent", &c1]);
    assert!(
        error.starts_with("update --compartment agent refuses: there are unsaved changes"),
        "{error}"
    );
    assert_eq!(files(&f), ["code 3\n", "notes 9\n"]);
    f.verify();
}

/// Beside Git, `update --compartment NAME` with `current`, the C that the working copy
/// shows, or a compartment with no check-in changes nothing. `undo --compartment NAME`
/// takes back an update of that compartment alone, and `undo --compartment main` refuses
/// it.
#[test]
fn update_of_one_compartment_that_is_there_changes_nothing() {
    let (f, [_, c1, _, c2]) = Fixture::beside_git(|_| {});
    for version in ["current", c2.as_str()] {
        let out = f.ok(&["v", "update", "--compartment", "agent", version]);
        assert!(out.contains("Already up-to-date"), "{version}: {out}");
    }
    f.ok(&["v", "compartment", "new", "beta", "--path", "notes/*"]);
    let out = f.ok(&["v", "update", "--compartment", "beta"]);
    assert!(out.contains("Already up-to-date"), "{out}");
    f.ok(&["v", "update", "--compartment", "agent", &c1]);
    let error = f.refused(&["v", "undo", "--compartment", "main"]);
    assert!(
        error.contains(
            "differs from the working copy in agent, which --compartment main leaves out"
        ),
        "{error}"
    );
    f.ok(&["v", "undo", "--compartment", "agent"]);
    assert_eq!(files(&f), ["code 2\n", "notes 2\n"]);
    f.ok(&["v", "redo", "--compartment", "agent"]);
    assert_eq!(files(&f), ["code 2\n", "notes 1\n"]);
    // A path that no part tracks is refused as revert refuses it.
    let error = f.refused(&[
        "v",
        "revert",
        "--compartment",
        "agent",
        "--path",
        "nothere.txt",
    ]);
    assert!(error.contains("it is not tracked"), "{error}");
    // A name of --compartment=NAME must be UTF-8.
    use std::os::unix::ffi::OsStringExt;
    let out = Command::new(GOS)
        .env("HOME", &f.home)
        .env("XDG_CONFIG_HOME", &f.home)
        .env("XDG_DATA_HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.one)
        .args(["v", "update"])
        .arg(std::ffi::OsString::from_vec(b"--compartment=\xff".to_vec()))
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("--compartment NAME must be UTF-8"),
        "{out:?}"
    );
    assert!(!out.status.success());
    f.verify();
}

/// Beside Git, `undo --compartment main` after `update --compartment main` takes back the
/// move of the code, and keeps a pending add that a later `add` made in a compartment. A
/// revert of a pending add of a compartment counts as a change of that compartment.
#[test]
fn undo_of_one_part_keeps_a_later_add_of_another_part() {
    let (f, [s1, ..]) = Fixture::beside_git(|_| {});
    f.ok(&["v", "update", "--compartment", "main", &s1]);
    write(&f.one, ".agents/w.md", "w\n");
    f.ok(&["v", "add", "--path", ".agents/w.md"]);
    f.ok(&["v", "undo", "--compartment", "main"]);
    assert_eq!(files(&f), ["code 2\n", "notes 2\n"]);
    assert_eq!(
        status(&f, &f.one, &["--compartment", "agent"])[2],
        "A\t\".agents/w.md\""
    );
    f.ok(&["v", "commit", "-m", "w", "--compartment", "agent"]);
    write(&f.one, ".agents/q.md", "q\n");
    f.ok(&["v", "add", "--path", ".agents/q.md"]);
    f.ok(&["v", "revert", "--compartment", "agent"]);
    let error = f.refused(&["v", "undo", "--compartment", "main"]);
    assert!(
        error.contains("differs from the working copy in agent"),
        "{error}"
    );
    f.ok(&["v", "undo", "--compartment", "agent"]);
    assert!(
        status(&f, &f.one, &["--compartment", "agent"]).contains(&"A\t\".agents/q.md\"".to_owned())
    );
    f.verify();
}

/// A path that moved to another part after a revert stops a partial undo with the
/// documented refusal, also with `-n`, and a plain undo still works.
#[test]
fn a_path_that_moved_to_another_part_stops_a_partial_undo() {
    let f = Fixture::new();
    f.two_commits();
    write(&f.one, "c.txt", "c\n");
    f.ok(&["v", "add", "--path", "c.txt"]);
    f.ok(&["v", "compartment", "new", "q", "--path", "*.txt"]);
    f.ok(&["v", "revert", "--compartment", "main"]);
    f.ok(&["v", "add", "--path", "c.txt"]);
    for args in [
        &["v", "undo", "-n", "--compartment", "main"][..],
        &["v", "undo", "--compartment", "main"],
    ] {
        let error = f.refused(args);
        assert!(
            error.contains("differs from the working copy in q"),
            "{args:?}: {error}"
        );
    }
    f.ok(&["v", "undo"]);
    f.verify();
}

/// Beside Git, `update --compartment NAME` keeps each row of the code: a pending add and an
/// rm mark, made before the root held `.git`, survive the move and its undo.
#[test]
fn update_of_one_compartment_keeps_the_rows_of_the_code() {
    let (f, [_, c1, ..]) = Fixture::beside_git(|f| {
        write(&f.one, "new.txt", "new\n");
        f.ok(&["v", "add", "--path", "new.txt"]);
        f.ok(&["v", "rm", "--path", "a.txt"]);
    });
    let code = ["D\t\"a.txt\"", "A\t\"new.txt\""];
    f.ok(&["v", "update", "--compartment", "agent", &c1]);
    assert_eq!(status(&f, &f.one, &["--compartment", "main"]), code);
    assert_eq!(files(&f)[1], "notes 1\n");
    f.ok(&["v", "undo"]);
    assert_eq!(status(&f, &f.one, &["--compartment", "main"]), code);
    assert_eq!(files(&f)[1], "notes 2\n");
    f.verify();
}

/// A write of one part leaves a second compartment that is behind at its C: a commit of
/// `agent` and a commit of the code take in no other compartment, and the commit of the
/// code is not refused.
#[test]
fn a_write_of_one_part_leaves_another_compartment_behind() {
    let f = Fixture::new();
    f.two_commits();
    f.ok(&["v", "compartment", "new", "beta", "--path", "notes/*"]);
    write(&f.one, "notes/b.md", "beta 1\n");
    f.ok(&["v", "add", "--path", "notes/b.md"]);
    let b1 = c_of(&f.ok(&["v", "commit", "-m", "beta 1"]), "beta");
    let two = f.open("two");
    write(&two, "notes/b.md", "beta 2\n");
    let b2 = c_of(&ok(f.run(&two, &["v", "commit", "-m", "beta 2"])), "beta");
    assert_ne!(b1, b2);
    let heading = format!("Compartment beta at check-in {b1}:");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    f.ok(&["v", "commit", "-m", "agent", "--compartment", "agent"]);
    write(&f.one, "a.txt", "code 3\n");
    f.ok(&["v", "commit", "-m", "code", "--compartment", "main"]);
    assert_eq!(status(&f, &f.one, &["--compartment", "beta"])[0], heading);
    assert_eq!(
        std::fs::read_to_string(f.one.join("notes/b.md")).unwrap(),
        "beta 1\n"
    );
    f.verify();
}

/// Beside Git, `update --compartment main` moves the code only, and leaves each compartment
/// at its C.
#[test]
fn update_of_main_moves_the_code_alone() {
    let (f, [s1, c1, _, c2]) = Fixture::beside_git(|_| {});
    f.ok(&["v", "update", "--compartment", "agent", &c1]);
    f.ok(&["v", "update", "--compartment", "main", &s1]);
    assert_eq!(files(&f), ["code 1\n", "notes 1\n"]);
    f.ok(&["v", "update", "--compartment", "main"]);
    assert_eq!(files(&f), ["code 2\n", "notes 1\n"]);
    f.ok(&["v", "update"]);
    assert_eq!(files(&f), ["code 2\n", "notes 2\n"]);
    let lines = status(&f, &f.one, &["--compartment", "agent"]);
    assert_eq!(lines[0], format!("Compartment agent at check-in {c2}:"));
    f.verify();
}

/// Beside Git, `revert --compartment NAME -r VERSION` is refused before any write, since
/// a version names the code and a compartment there goes back only to the C that the
/// working copy shows.
#[test]
fn revert_of_a_compartment_with_a_version_is_refused_beside_git() {
    let (f, [s1, ..]) = Fixture::beside_git(|_| {});
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let error = f.refused(&["v", "revert", "--compartment", "agent", "-r", &s1]);
    assert!(
        error.starts_with("revert -r takes a version of the code"),
        "{error}"
    );
    assert_eq!(files(&f), ["code 2\n", "notes 3\n"]);
    f.verify();
}

/// Beside Git, `checkout --compartment NAME VERSION` moves that compartment alone, names
/// the C that it moved to, and clears the saved state, as checkout does.
#[test]
fn checkout_of_one_compartment_moves_it_alone() {
    let (f, [_, c1, _, _]) = Fixture::beside_git(|_| {});
    write(&f.one, "a.txt", "code 3\n");
    let out = f.ok(&["v", "checkout", "--compartment", "agent", &c1]);
    assert_eq!(out, format!("compartment:  agent at {}\n", &c1[..40]));
    assert_eq!(files(&f), ["code 3\n", "notes 1\n"]);
    let error = f.refused(&["v", "undo"]);
    assert!(error.contains("nothing to undo"), "{error}");
    f.ok(&["v", "co", "--compartment=agent", "--latest"]);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.verify();
}

/// In Gossil alone `update --compartment NAME` and `checkout --compartment NAME`, `main`
/// included, exit 69 and name `cat -r` and `revert -r`, before any write.
#[test]
fn a_move_of_one_part_is_gone_in_gossil_alone() {
    let f = Fixture::new();
    let [s1, c1, ..] = f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    let before = std::fs::read(&f.repo).unwrap();
    for args in [
        &["v", "update", "--compartment", "agent", &c1][..],
        &["v", "update", "--compartment", "agent"],
        &["v", "update", "--compartment", "main", &s1],
        &["v", "checkout", "--compartment", "agent", &c1],
        &["v", "checkout", "--compartment", "main", &s1],
    ] {
        let out = f.run(&f.one, args);
        assert_eq!(out.status.code(), Some(69), "{args:?}: {out:?}");
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(
            error.contains("gos v cat -r VERSION") && error.contains("gos v revert -r VERSION"),
            "{args:?}: {error}"
        );
    }
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.verify();
}

/// Each write command refuses `issues`, a name that names no compartment, and the option
/// given twice, before any write.
#[test]
fn each_write_command_refuses_a_name_of_no_compartment_of_working_files() {
    let f = Fixture::new();
    f.two_commits();
    write(&f.one, "a.txt", "code 3\n");
    for command in [
        &["v", "commit", "-m", "x"][..],
        &["v", "revert"],
        &["v", "undo"],
        &["v", "redo"],
        &["v", "update"],
        &["v", "checkout", "--latest"],
    ] {
        for (extra, words) in [
            (&["--compartment", "issues"][..], "holds the tasks of gos i"),
            (&["--compartment=nope"], "no compartment is named \"nope\""),
            (
                &["--compartment", "main", "--compartment", "agent"],
                "takes --compartment once",
            ),
        ] {
            let mut args = command.to_vec();
            args.extend_from_slice(extra);
            let error = f.refused(&args);
            assert!(error.contains(words), "{args:?}: {error}");
        }
    }
    assert_eq!(files(&f), ["code 3\n", "notes 2\n"]);
    f.verify();
}

/// `--compartment=NAME` works on every command that takes the option.
#[test]
fn the_attached_form_works_on_every_command() {
    let f = Fixture::new();
    let [_, c1, ..] = f.two_commits();
    write(&f.one, ".agents/notes.md", "notes 3\n");
    for args in [
        &["v", "status", "--compartment=agent"][..],
        &["v", "diff", "--compartment=agent"],
        &[
            "v",
            "cat",
            "--path",
            ".agents/notes.md",
            "--compartment=agent",
        ],
        &["v", "timeline", "--compartment=agent"],
        &["v", "log", "--compartment=agent"],
        &["v", "revert", "--compartment=agent"],
        &["v", "undo", "--compartment=agent"],
        &["v", "redo", "--compartment=agent"],
    ] {
        f.ok(args);
    }
    // In Gossil alone a move of one part reads the attached form, then exits 69.
    for args in [
        &["v", "update", "--compartment=agent", &c1][..],
        &["v", "checkout", "--compartment=agent", "--latest"],
    ] {
        let out = f.run(&f.one, args);
        assert_eq!(out.status.code(), Some(69), "{args:?}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("--compartment is gone in Gossil alone"),
            "{args:?}: {out:?}"
        );
    }
    write(&f.one, ".agents/notes.md", "notes 4\n");
    f.ok(&["v", "commit", "-m", "x", "--compartment=agent"]);
    f.verify();
}

/// Over a Git worktree, a commit of a compartment records it, and a commit of main
/// refuses a change of the code (decision 9).
#[test]
fn over_a_git_worktree_a_commit_of_main_refuses_the_code() {
    let (f, _) = Fixture::beside_git(|_| {});
    write(&f.one, "a.txt", "code 3\n");
    write(&f.one, ".agents/notes.md", "notes 3\n");
    let out = f.ok(&["v", "commit", "-m", "agent", "--compartment", "agent"]);
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    let error = f.refused(&["v", "commit", "-m", "code", "--compartment", "main"]);
    assert!(
        error.starts_with(
            "commit refuses the changes of the code: the root of this working copy holds .git"
        ),
        "{error}"
    );
    f.verify();
}

/// A Git source is refused by each write command.
#[test]
fn each_write_command_refuses_a_git_source() {
    let f = Fixture::new();
    f.two_commits();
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
        &["v", "commit", "-m", "x"][..],
        &["v", "revert"],
        &["v", "undo"],
        &["v", "update"],
        &["v", "checkout", "--latest"],
    ] {
        let mut args = command.to_vec();
        args.extend_from_slice(&["--compartment", "gsrc"]);
        let error = f.refused(&args);
        assert!(
            error.contains("\"gsrc\" is a Git source"),
            "{command:?}: {error}"
        );
    }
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

/// Give whether a SQLite file holds some bytes, raw or in an artifact that stock Fossil
/// reads with its SQL function `content`.
fn holds(f: &Fixture, path: &Path, secret: &str) -> bool {
    let raw = std::fs::read(path)
        .unwrap()
        .windows(secret.len())
        .any(|window| window == secret.as_bytes());
    let found = fossil(
        f,
        &[
            "sql",
            "-R",
            path.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM blob WHERE size>=0 AND instr(CAST(content(uuid) AS BLOB),CAST('{secret}' AS BLOB))>0"
            ),
        ],
    );
    raw || found != "0\n"
}

/// `commit --compartment agent` writes no public artifact. Stock Fossil keeps each C
/// private after a rebuild of a copy, opens a copy at the C, and a clone in both forms,
/// `FILE` and `file://`, and a push to a stock clone hold no byte, hash or comment of it.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_finds_nothing_of_a_commit_of_one_compartment() {
    let f = Fixture::new();
    let pushed = f.home.join("pushed.fossil");
    fossil(&f, &["clone", &f.repo_text(), pushed.to_str().unwrap()]);
    f.two_commits();
    let public_before = rows(
        &f.repo,
        "SELECT CAST(count(*) AS TEXT) FROM blob WHERE rid NOT IN (SELECT rid FROM private)",
    );
    write(&f.one, ".agents/notes.md", "secret-part-notes\n");
    let c = c_of(
        &f.ok(&[
            "v",
            "commit",
            "-m",
            "secret-part-comment",
            "--compartment",
            "agent",
        ]),
        "agent",
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM blob WHERE rid NOT IN (SELECT rid FROM private)"
        ),
        public_before,
        "the commit of one compartment wrote a public artifact"
    );
    let secrets = ["secret-part-notes", "secret-part-comment", c.as_str()];
    // A rebuild of a copy keeps the C private and readable.
    let copy = f.home.join("copy.fossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    fossil(&f, &["rebuild", copy.to_str().unwrap()]);
    let private = fossil(
        &f,
        &[
            "sql",
            "-R",
            copy.to_str().unwrap(),
            &format!("SELECT count(*) FROM private JOIN blob USING(rid) WHERE uuid='{c}'"),
        ],
    );
    assert_eq!(private, "1\n");
    let work = f.home.join("stock-work");
    std::fs::create_dir(&work).unwrap();
    let opened = Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").unwrap())
        .args(["open", copy.to_str().unwrap(), &c, "--force"])
        .current_dir(&work)
        .env("HOME", &f.home)
        .env("FOSSIL_HOME", &f.home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(opened.status.success(), "{opened:?}");
    assert_eq!(
        std::fs::read_to_string(work.join(".agents/notes.md")).unwrap(),
        "secret-part-notes\n"
    );
    let plain = f.home.join("plain.fossil");
    fossil(&f, &["clone", &f.repo_text(), plain.to_str().unwrap()]);
    let url = f.home.join("url.fossil");
    fossil(
        &f,
        &[
            "clone",
            &format!("file://{}", f.repo_text()),
            url.to_str().unwrap(),
        ],
    );
    fossil(
        &f,
        &["push", pushed.to_str().unwrap(), "-R", &f.repo_text()],
    );
    for clone in [&plain, &url, &pushed] {
        for secret in secrets {
            assert!(!holds(&f, clone, secret), "{clone:?} holds {secret}");
        }
        assert!(holds(&f, clone, "code 2"), "{clone:?}");
    }
    f.verify();
}
