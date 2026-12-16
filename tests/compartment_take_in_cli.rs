//! Check how a working copy takes in the check-ins C that other working copies recorded
//! on the branch of a compartment, through fresh processes (step 6 of the compartment
//! addressing amendment, model point 6 and D1).
//!
//! In Gossil alone each C names a check-in of the code, and a working copy shows the C
//! paired with its head. Working copies at the same head share that C: when one of them
//! commits the notes alone, `open` of a new working copy and a plain `update` bring the
//! others to the new C, and a commit first takes it in. They write the working files
//! through the journal of the update engine. Until merge exists, they refuse two edits of
//! one working file. `update VERSION` moves the code and each compartment to the C paired
//! with that version, and `undo` takes a take-in of an update back. Beside Git all working
//! copies share the one branch `gossil-compartment/ID` of a compartment, and take in its
//! tip, so the cases of a tip that the code of a working copy keeps out run there.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// A fixture home with a repository, the working copy `one` at `one/`, and the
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

    /// Make `home/NAME` a Git worktree, open a new working copy there at VERSION, or at
    /// the tip of `trunk` with none, and give its root.
    fn open_git(&self, name: &str, version: Option<&str>) -> PathBuf {
        let root = self.home.join(name);
        git_worktree(&root);
        let mut args = vec![
            "v".to_owned(),
            "open".to_owned(),
            "--repository".to_owned(),
            self.repo_text(),
            "--checkout".to_owned(),
            name.to_owned(),
            "--root".to_owned(),
            root.to_str().unwrap().to_owned(),
        ];
        args.extend(version.map(str::to_owned));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(self.run(&self.home, &args));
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

/// Make a folder a Git worktree with one commit of the file `README`. Git keeps the
/// working files of Gossil out.
fn git_worktree(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q"]);
    std::fs::write(
        dir.join(".git/info/exclude"),
        ".gossil/\n.agents/\nnotes/\ndocs\n",
    )
    .unwrap();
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

/// Read a working file.
fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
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

/// Run several SQL statements on the SQLite file, as a crash or a hand edit leaves it.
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

/// The hash of the C of the compartment `agent` in the output of a commit.
fn c_of(out: &str) -> String {
    hash_of(
        out.lines()
            .find(|line| line.starts_with("Recorded private check-in of the compartment agent: "))
            .unwrap_or_else(|| panic!("no C: {out}")),
    )
}

/// The hash of the C of the compartment `beta` in the output of a commit.
fn c_of_beta(out: &str) -> String {
    hash_of(
        out.lines()
            .find(|line| line.starts_with("Recorded private check-in of the compartment beta: "))
            .unwrap_or_else(|| panic!("no C: {out}")),
    )
}

/// The lines of `status` after its legend, less the heading of each compartment, so the
/// paths of the code come first and those of the compartments follow.
fn status(f: &Fixture, root: &Path) -> Vec<String> {
    ok(f.run(root, &["v", "status"]))
        .lines()
        .skip(1)
        .filter(|line| !line.starts_with("Compartment "))
        .map(str::to_owned)
        .collect()
}

/// Make the first commit of the fixture, with the code working file `a.txt` and the working
/// files `.agents/notes.md` and `.agents/old.md` of the compartment `agent`.
/// # Returns
/// The code check-in S and the C.
fn first_commit(f: &Fixture) -> (String, String) {
    write(&f.one, "a.txt", "code\n");
    write(&f.one, ".agents/notes.md", "one\n");
    write(&f.one, ".agents/old.md", "old\n");
    ok(f.run(
        &f.one,
        &[
            "v",
            "add",
            "--path",
            "a.txt",
            "--path",
            ".agents/notes.md",
            "--path",
            ".agents/old.md",
        ],
    ));
    let out = ok(f.run(&f.one, &["v", "commit", "-m", "first"]));
    (hash_of(out.lines().next().unwrap()), c_of(&out))
}

/// `open` of a new working copy shows the working files of each compartment at the C of
/// its head, and a plain `update` brings them to a later C of that head. `update VERSION`
/// moves the code and each compartment to the C paired with the version. `undo` and `redo`
/// take the take-in of an update back and forth, and `verify` admits each state.
#[test]
fn open_and_a_plain_update_show_each_compartment_at_its_tip() {
    let f = Fixture::new();
    let (code, first) = first_commit(&f);
    let two = f.open("two");
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    assert_eq!(read(&two, "a.txt"), "code\n");
    assert_eq!(f.shown("two"), [first.as_str()]);
    assert_eq!(
        status(&f, &two),
        [
            "R\t\"a.txt\"",
            "R\t\".agents/notes.md\"",
            "R\t\".agents/old.md\""
        ]
    );
    f.verify();
    // The working copy one records a later C.
    write(&f.one, ".agents/notes.md", "two\n");
    write(&f.one, ".agents/plan.md", "plan\n");
    ok(f.run(&f.one, &["v", "rm", "--path", ".agents/old.md"]));
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/plan.md"]));
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    // A dry run names each working file and the tip, and changes nothing.
    let dry = ok(f.run(&two, &["v", "update", "-n"]));
    assert!(dry.contains("UPDATE .agents/notes.md\n"), "{dry}");
    assert!(dry.contains("ADD .agents/plan.md\n"), "{dry}");
    assert!(dry.contains("REMOVE .agents/old.md\n"), "{dry}");
    assert!(
        dry.ends_with(&format!("compartment:  agent at {}\n", &second[..40])),
        "{dry}"
    );
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    assert_eq!(f.shown("two"), [first.as_str()]);
    // An update refuses an edit of the code first, as it does with no compartment.
    write(&two, "a.txt", "edited\n");
    let refusal = refused(f.run(&two, &["v", "update"]));
    assert!(refusal.contains("EDITED   a.txt"), "{refusal}");
    write(&two, "a.txt", "code\n");
    let out = ok(f.run(&two, &["v", "update"]));
    assert!(
        out.ends_with(&format!(
            "compartment:  agent at {}\n \"gos v undo\" is available to undo changes to the working checkout.\n",
            &second[..40]
        )),
        "{out}"
    );
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    assert_eq!(read(&two, ".agents/plan.md"), "plan\n");
    assert!(!two.join(".agents/old.md").exists());
    assert_eq!(f.shown("two"), [second.as_str()]);
    assert_eq!(
        status(&f, &two),
        [
            "R\t\"a.txt\"",
            "R\t\".agents/notes.md\"",
            "R\t\".agents/plan.md\""
        ]
    );
    f.verify();
    // Undo shows the C before the update again, and redo the tip.
    let undo = ok(f.run(&two, &["v", "undo"]));
    assert!(undo.contains(".agents/notes.md"), "{undo}");
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    assert_eq!(read(&two, ".agents/old.md"), "old\n");
    assert!(!two.join(".agents/plan.md").exists());
    assert_eq!(f.shown("two"), [first.as_str()]);
    f.verify();
    ok(f.run(&two, &["v", "redo"]));
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    assert_eq!(f.shown("two"), [second.as_str()]);
    f.verify();
    // A version of the code moves the code and the compartment to the C of that version.
    write(&f.one, "a.txt", "code 2\n");
    write(&f.one, ".agents/notes.md", "three\n");
    let out = ok(f.run(&f.one, &["v", "commit", "-m", "third"]));
    let third = c_of(&out);
    let out = ok(f.run(
        &two,
        &["v", "update", &hash_of(out.lines().next().unwrap())],
    ));
    assert!(
        out.contains(&format!("compartment:  agent at {}", &third[..40])),
        "{out}"
    );
    assert_eq!(read(&two, "a.txt"), "code 2\n");
    assert_eq!(read(&two, ".agents/notes.md"), "three\n");
    assert_eq!(f.shown("two"), [third.as_str()]);
    // The first version of the code takes the newest C that names it.
    ok(f.run(&two, &["v", "update", &code]));
    assert_eq!(read(&two, "a.txt"), "code\n");
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    assert_eq!(f.shown("two"), [second]);
    // A plain update moves the code to the leaf and the compartment to its C.
    ok(f.run(&two, &["v", "update"]));
    assert_eq!(read(&two, "a.txt"), "code 2\n");
    assert_eq!(read(&two, ".agents/notes.md"), "three\n");
    assert_eq!(f.shown("two"), [third]);
    f.verify();
}

/// A commit first takes in the later C that another working copy recorded. It writes
/// those working files, and records each change of this working copy on the tip. A commit
/// of the code alone takes in too, and writes no C.
#[test]
fn a_commit_takes_in_what_another_working_copy_recorded() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "two\n");
    write(&f.one, ".agents/plan.md", "plan\n");
    ok(f.run(&f.one, &["v", "rm", "--path", ".agents/old.md"]));
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/plan.md"]));
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    write(&two, "a.txt", "code two\n");
    write(&two, ".agents/mine.md", "mine\n");
    ok(f.run(&two, &["v", "add", "--path", ".agents/mine.md"]));
    let before = f.checkins();
    // A dry run names the take-in and changes nothing.
    let dry = ok(f.run(&two, &["v", "commit", "-m", "dry", "--dry-run"]));
    assert!(
        dry.contains(&format!(
            "Dry run: the commit would first take in the check-in {second} of the compartment agent\n  UPDATE .agents/notes.md\n  REMOVE .agents/old.md\n  ADD .agents/plan.md"
        )),
        "{dry}"
    );
    assert_eq!(f.checkins(), before);
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    let out = ok(f.run(&two, &["v", "commit", "-m", "third"]));
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("Recorded shared check-in: "), "{out}");
    let third = c_of(&out);
    assert!(
        out.contains(&format!(
            "Took in the check-in {second} of the compartment agent\n  UPDATE .agents/notes.md\n  REMOVE .agents/old.md\n  ADD .agents/plan.md\n"
        )),
        "{out}"
    );
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    assert_eq!(read(&two, ".agents/plan.md"), "plan\n");
    assert_eq!(read(&two, ".agents/mine.md"), "mine\n");
    assert!(!two.join(".agents/old.md").exists());
    assert_eq!(f.shown("two"), [third.as_str()]);
    // The new C follows the tip, and holds the working files of both working copies.
    let parent = rows(
        &f.repo,
        &format!(
            "SELECT p.uuid FROM plink l JOIN blob c ON c.rid=l.cid JOIN blob p ON p.rid=l.pid WHERE c.uuid='{third}'"
        ),
    );
    assert_eq!(parent, [second]);
    let files = rows(
        &f.repo,
        &format!(
            "SELECT n.name FROM mlink m JOIN filename n ON n.fnid=m.fnid JOIN blob c ON c.rid=m.mid WHERE c.uuid='{third}' AND m.fid>0 ORDER BY n.name"
        ),
    );
    assert_eq!(files, [".agents/mine.md"]);
    assert_eq!(
        status(&f, &two),
        [
            "R\t\"a.txt\"",
            "R\t\".agents/mine.md\"",
            "R\t\".agents/notes.md\"",
            "R\t\".agents/plan.md\""
        ]
    );
    f.verify();
    // The first working copy takes the new C in with a plain update. Its working file
    // old.md, which rm kept, stays an untracked working file.
    ok(f.run(&f.one, &["v", "update"]));
    assert_eq!(read(&f.one, ".agents/mine.md"), "mine\n");
    assert_eq!(read(&f.one, "a.txt"), "code two\n");
    // A commit of the code alone takes in a later C, and records no C.
    write(&f.one, ".agents/notes.md", "four\n");
    let fourth = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "fourth"])));
    write(&two, "a.txt", "code three\n");
    let out = ok(f.run(&two, &["v", "commit", "-m", "code"]));
    assert!(!out.contains("Recorded private"), "{out}");
    assert!(
        out.contains(&format!(
            "Took in the check-in {fourth} of the compartment agent\n  UPDATE .agents/notes.md"
        )),
        "{out}"
    );
    assert_eq!(read(&two, ".agents/notes.md"), "four\n");
    assert_eq!(f.shown("two"), [fourth]);
    f.verify();
    // A commit with nothing to record takes nothing in, and exits 1.
    ok(f.run(&f.one, &["v", "update"]));
    write(&f.one, ".agents/notes.md", "five\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "fifth"]));
    refused(f.run(&two, &["v", "commit", "-m", "none"]));
    assert_eq!(read(&two, ".agents/notes.md"), "four\n");
    f.verify();
}

/// A take-in refuses two edits of one working file, and an untracked working file in the
/// way of a working file of the tip, before any write. Its message gives the way out,
/// which works.
#[test]
fn a_take_in_refuses_two_edits_of_one_working_file() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "one edit\n");
    write(&f.one, ".agents/new.md", "new one\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/new.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "second"]));
    write(&two, ".agents/notes.md", "two edit\n");
    write(&two, ".agents/new.md", "new two\n");
    write(&two, "a.txt", "code two\n");
    ok(f.run(&two, &["v", "add", "--path", ".agents/new.md"]));
    let before = f.checkins();
    let refusal = refused(f.run(&two, &["v", "commit", "-m", "third"]));
    assert!(
        refusal.starts_with("commit refuses: another working copy recorded the check-in "),
        "{refusal}"
    );
    assert!(refusal.contains("  ADDED    .agents/new.md\n"), "{refusal}");
    assert!(
        refusal.contains("  EDITED   .agents/notes.md\n"),
        "{refusal}"
    );
    assert!(
        refusal.contains("run gos v revert --path PATH"),
        "{refusal}"
    );
    assert!(refusal.ends_with("Nothing was changed.\n"), "{refusal}");
    assert_eq!(f.checkins(), before);
    assert_eq!(read(&two, ".agents/notes.md"), "two edit\n");
    assert_eq!(read(&two, "a.txt"), "code two\n");
    // An update refuses the edit of the code first, as it does without a compartment.
    let refusal = refused(f.run(&two, &["v", "update"]));
    assert!(refusal.contains("EDITED   a.txt"), "{refusal}");
    // The way out: keep a copy, revert, delete what revert leaves, take in, edit again.
    std::fs::copy(two.join(".agents/notes.md"), f.home.join("notes.saved")).unwrap();
    ok(f.run(
        &two,
        &[
            "v",
            "revert",
            "--path",
            ".agents/notes.md",
            "--path",
            ".agents/new.md",
        ],
    ));
    std::fs::remove_file(two.join(".agents/new.md")).unwrap();
    let out = ok(f.run(&two, &["v", "commit", "-m", "third"]));
    assert!(out.contains("Took in the check-in "), "{out}");
    assert_eq!(read(&two, ".agents/notes.md"), "one edit\n");
    std::fs::copy(f.home.join("notes.saved"), two.join(".agents/notes.md")).unwrap();
    let third = c_of(&ok(f.run(&two, &["v", "commit", "-m", "notes again"])));
    assert_eq!(f.shown("two"), [third]);
    assert_eq!(read(&two, ".agents/new.md"), "new one\n");
    f.verify();
    // An untracked working file in the way of a working file of the tip stops the take-in;
    // one with the same bytes is taken as it is. The first working copy moves to the leaf
    // first, since it commits there.
    ok(f.run(&f.one, &["v", "update"]));
    assert_eq!(read(&f.one, ".agents/notes.md"), "two edit\n");
    write(&f.one, ".agents/plan.md", "plan\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/plan.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "plan"]));
    write(&two, ".agents/plan.md", "other\n");
    // With nothing to record, the commit exits 1 as before, and reads no take-in.
    let none = refused(f.run(&two, &["v", "commit", "-m", "none"]));
    assert!(!none.contains("in the way"), "{none}");
    write(&two, "a.txt", "code three\n");
    let before = f.checkins();
    let refusal = refused(f.run(&two, &["v", "commit", "-m", "in the way"]));
    assert!(
        refusal.contains("untracked entries are in the way"),
        "{refusal}"
    );
    assert!(refusal.contains(".agents/plan.md"), "{refusal}");
    assert_eq!(f.checkins(), before);
    assert_eq!(read(&two, ".agents/plan.md"), "other\n");
    write(&two, ".agents/plan.md", "plan\n");
    ok(f.run(&two, &["v", "commit", "-m", "adopted"]));
    assert_eq!(
        status(&f, &two)
            .iter()
            .filter(|line| line.contains("plan.md"))
            .collect::<Vec<_>>(),
        ["R\t\".agents/plan.md\""]
    );
    f.verify();
}

/// Beside Git, a working copy keeps a compartment whose tip holds a path that it tracks as
/// code at the C that it shows, since a path that a check-in of the code records stays
/// code (decision 4). The code tracked the path before the root held `.git`. Its update,
/// its commits of another compartment and a new working copy go on, and a change of that
/// compartment there is refused before any write.
#[test]
fn a_tip_that_holds_a_path_of_the_code_stays_out() {
    let f = Fixture::new();
    write(&f.one, "notes/x.md", "code\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/x.md"]));
    let out = ok(f.run(&f.one, &["v", "commit", "-m", "code"]));
    let code = hash_of(out.lines().next().unwrap());
    git_worktree(&f.one);
    ok(f.run(
        &f.one,
        &["v", "compartment", "new", "beta", "--path", "notes/*"],
    ));
    // The first working copy records a first C of beta.
    write(&f.one, "notes/y.md", "beta one\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/y.md"]));
    let first = c_of_beta(&ok(f.run(&f.one, &["v", "commit", "-m", "beta one"])));
    // A second working copy at the shared root records notes/x.md in beta.
    let two = f.open_git("two", None);
    assert_eq!(read(&two, "notes/y.md"), "beta one\n");
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    ok(f.run(&two, &["v", "update", &root]));
    write(&two, "notes/x.md", "private\n");
    ok(f.run(&two, &["v", "add", "--path", "notes/x.md"]));
    let out = ok(f.run(&two, &["v", "commit", "-m", "beta"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment beta: "),
        "{out}"
    );
    // The first working copy keeps beta at its first C, and its update, its commit of the
    // compartment agent and a new working copy go on.
    let out = ok(f.run(&f.one, &["v", "update"]));
    assert!(
        out.contains(&format!(
            "compartment:  beta stays at {}: its check-in ",
            &first[..40]
        )) && out.contains("holds \"notes/x.md\", which this working copy tracks as code\n"),
        "{out}"
    );
    assert_eq!(read(&f.one, "notes/x.md"), "code\n");
    write(&f.one, ".agents/a.md", "agent\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/a.md"]));
    let out = ok(f.run(&f.one, &["v", "commit", "-m", "agent"]));
    assert!(
        out.contains(&format!(
            "Kept the compartment beta at its check-in {first}: its check-in "
        )),
        "{out}"
    );
    assert_eq!(read(&f.one, "notes/x.md"), "code\n");
    let three = f.open_git("three", None);
    assert_eq!(read(&three, "notes/x.md"), "code\n");
    f.verify();
    // A change of beta there needs its tip, so the commit refuses it before any write.
    write(&f.one, "notes/z.md", "new\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/z.md"]));
    let before = f.checkins();
    let refusal = refused(f.run(&f.one, &["v", "commit", "-m", "beta here"]));
    assert!(
        refusal.contains("commit refuses the changes of the compartment beta: its check-in "),
        "{refusal}"
    );
    assert_eq!(f.checkins(), before);
    // An update of the second working copy to the code version refuses the path of beta.
    let refusal = refused(f.run(&two, &["v", "update", &code]));
    assert!(refusal.contains("tracks for a compartment"), "{refusal}");
    f.verify();
}

/// Beside Git, a tip of a compartment whose path has a folder that the working copy tracks
/// as code, a working file `docs` beside a tip that holds `docs/x.md`, stays out as well.
/// Open with a version moves the code only.
#[test]
fn a_tip_below_a_working_file_of_the_code_stays_out() {
    let f = Fixture::new();
    write(&f.one, "docs", "code\n");
    ok(f.run(&f.one, &["v", "add", "--path", "docs"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "code"]));
    git_worktree(&f.one);
    ok(f.run(
        &f.one,
        &["v", "compartment", "new", "beta", "--path", "docs/*"],
    ));
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    let two = f.open_git("two", Some(&root));
    write(&two, "docs/x.md", "private\n");
    ok(f.run(&two, &["v", "add", "--path", "docs/x.md"]));
    let beta = ok(f.run(&two, &["v", "commit", "-m", "beta"]));
    assert!(
        beta.starts_with("Recorded private check-in of the compartment beta: "),
        "{beta}"
    );
    // Open at the root moves the code only, so the third working copy shows no C of beta.
    let three = f.open_git("three", Some(&root));
    assert!(!three.join("docs").exists());
    assert!(
        f.shown("three")
            .iter()
            .all(|head| !beta.contains(head.as_str()))
    );
    let out = ok(f.run(&f.one, &["v", "update"]));
    assert!(
        out.contains("compartment:  beta stays at no check-in: its check-in ")
            && out.contains("holds \"docs/x.md\", and this working copy tracks \"docs\" as code\n"),
        "{out}"
    );
    write(&f.one, ".agents/a.md", "more\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/a.md"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "agent"]));
    assert_eq!(read(&f.one, "docs"), "code\n");
    let four = f.open_git("four", None);
    assert_eq!(read(&four, "docs"), "code\n");
    // The plain update of the third working copy takes the code to the leaf, which
    // tracks docs, so beta stays out there too.
    let out = ok(f.run(&three, &["v", "update"]));
    assert!(
        out.contains("compartment:  beta stays at no check-in"),
        "{out}"
    );
    assert_eq!(read(&three, "docs"), "code\n");
    f.verify();
}

/// A take-in that stops after the commit leaves the journal, which a read notes and the
/// next write finishes. The state is that of a crash after the transaction of the commit.
#[test]
fn a_stopped_take_in_is_finished_by_the_next_write() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "two\n");
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    write(&two, "a.txt", "code two\n");
    ok(f.run(&two, &["v", "commit", "-m", "third"]));
    assert_eq!(f.shown("two"), [second]);
    // Put back the working file that the take-in wrote, and the journal of its write.
    let hash =
        |bytes: &[u8]| gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap());
    let (old, new) = (hash(b"one\n"), hash(b"two\n"));
    std::fs::write(two.join(".agents/notes.md"), b"one\n").unwrap();
    edit(
        &f.repo,
        &format!(
            "UPDATE g_checkout SET availability='recovering' WHERE checkout_id='two';\
             INSERT INTO g_journal SELECT checkout_id,'take-in:test',generation-1,pending_version-1,pending_version,generation,head,head,'pending' FROM g_checkout WHERE checkout_id='two';\
             INSERT INTO g_journal_file VALUES('two','.agents/notes.md','{old}','{new}',0,0,'pending','regular','regular');\
             UPDATE g_vfile SET mtime=0,inode=NULL,ctime=NULL WHERE checkout_id='two' AND pathname='.agents/notes.md';"
        ),
    );
    let note = String::from_utf8(f.run(&two, &["v", "status"]).stderr).unwrap();
    assert!(note.contains("was interrupted"), "{note}");
    let finished = f.run(&two, &["v", "update"]);
    assert!(finished.status.success(), "{finished:?}");
    assert!(
        String::from_utf8(finished.stderr)
            .unwrap()
            .contains("finished an update that was interrupted")
    );
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    f.verify();
}

/// A commit whose writes of the working files of its take-in stop, here at a folder that
/// the user may not write, stays recorded. It exits 0 with a warning, keeps every working
/// file, and the next write command finishes the writes.
#[test]
fn a_commit_whose_take_in_stops_is_recorded_and_warns() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/plan.md", "plan\n");
    ok(f.run(&f.one, &["v", "add", "--path", ".agents/plan.md"]));
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    write(&two, "a.txt", "code two\n");
    let folder = two.join(".agents");
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let before = f.checkins();
    let out = f.run(&two, &["v", "commit", "-m", "third"]);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("gossil: the commit is recorded, but the writes of the working files that it took in stopped: "),
        "{stderr}"
    );
    assert!(
        stderr.contains("run any write command, such as gos v update"),
        "{stderr}"
    );
    assert_ne!(f.checkins(), before);
    assert_eq!(read(&two, "a.txt"), "code two\n");
    assert!(!two.join(".agents/plan.md").exists());
    assert_eq!(f.shown("two"), [second.as_str()]);
    f.verify();
    let finished = f.run(&two, &["v", "update"]);
    assert!(finished.status.success(), "{finished:?}");
    assert_eq!(read(&two, ".agents/plan.md"), "plan\n");
    f.verify();
}

/// Undo of the first take-in of a compartment, from a working copy that showed no C of
/// it, drops the C again, and redo shows it.
#[test]
fn undo_of_a_first_take_in_shows_no_check_in_again() {
    let f = Fixture::new();
    let (_, first) = first_commit(&f);
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    let two = f.home.join("two");
    std::fs::create_dir(&two).unwrap();
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "two",
            "--root",
            two.to_str().unwrap(),
            &root,
        ],
    ));
    assert!(f.shown("two").is_empty());
    ok(f.run(&two, &["v", "update"]));
    assert_eq!(f.shown("two"), [first.as_str()]);
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    ok(f.run(&two, &["v", "undo"]));
    assert!(f.shown("two").is_empty());
    assert!(!two.join(".agents/notes.md").exists());
    f.verify();
    ok(f.run(&two, &["v", "redo"]));
    assert_eq!(f.shown("two"), [first.as_str()]);
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    f.verify();
}

/// A commit that takes in a later C leaves out a working file that `rm` marked in this
/// working copy, in the new C and in the rows. When the tip changes that working file too,
/// the commit refuses it as two edits and changes nothing.
#[test]
fn a_take_in_keeps_a_removal_of_this_working_copy() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "two\n");
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    ok(f.run(&two, &["v", "rm", "--path", ".agents/old.md"]));
    let out = ok(f.run(&two, &["v", "commit", "-m", "remove"]));
    assert!(
        out.contains(&format!(
            "Took in the check-in {second} of the compartment agent"
        )),
        "{out}"
    );
    let third = c_of(&out);
    let files = rows(
        &f.repo,
        &format!(
            "SELECT n.name FROM mlink m JOIN filename n ON n.fnid=m.fnid JOIN blob c ON c.rid=m.mid WHERE c.uuid='{third}' ORDER BY n.name"
        ),
    );
    assert_eq!(
        files,
        [".agents/old.md"],
        "only the removal is a change of the new C"
    );
    let manifest = rows(
        &f.repo,
        "SELECT CAST(count(*) AS TEXT) FROM g_vfile WHERE checkout_id='two' AND pathname='.agents/old.md'",
    );
    assert_eq!(manifest, ["0"]);
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    assert_eq!(
        status(&f, &two),
        ["R\t\"a.txt\"", "R\t\".agents/notes.md\""]
    );
    f.verify();
    // The first working copy then takes the removal in.
    ok(f.run(&f.one, &["v", "update"]));
    assert!(!f.one.join(".agents/old.md").exists());
    // A removal of a working file that the tip changes is two edits.
    write(&f.one, ".agents/notes.md", "three\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "three"]));
    ok(f.run(&two, &["v", "rm", "--path", ".agents/notes.md"]));
    write(&two, "a.txt", "code two\n");
    let before = f.checkins();
    let refusal = refused(f.run(&two, &["v", "commit", "-m", "both"]));
    assert!(
        refusal.contains("  DELETED  .agents/notes.md\n"),
        "{refusal}"
    );
    assert_eq!(f.checkins(), before);
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    f.verify();
}

/// A plain update with no edit of the code refuses an edit of a working file of a
/// compartment that the new C changes, as it refuses an edit of the code, and keeps it.
/// An edit of a working file that the new C does not change stays through the update.
#[test]
fn an_update_refuses_two_edits_and_keeps_other_edits() {
    let f = Fixture::new();
    let (_, first) = first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "one edit\n");
    let second = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "second"])));
    write(&two, ".agents/notes.md", "two edit\n");
    write(&two, ".agents/old.md", "old edit\n");
    let refusal = refused(f.run(&two, &["v", "update"]));
    assert!(
        refusal.starts_with("there are unsaved changes in the current check-out:\n"),
        "{refusal}"
    );
    assert!(
        refusal.contains("  EDITED   .agents/notes.md\n"),
        "{refusal}"
    );
    assert!(!refusal.contains("old.md"), "{refusal}");
    assert_eq!(read(&two, ".agents/notes.md"), "two edit\n");
    assert_eq!(read(&two, ".agents/old.md"), "old edit\n");
    assert_eq!(f.shown("two"), [first.as_str()]);
    ok(f.run(&two, &["v", "revert", "--path", ".agents/notes.md"]));
    ok(f.run(&two, &["v", "update"]));
    assert_eq!(read(&two, ".agents/notes.md"), "one edit\n");
    assert_eq!(read(&two, ".agents/old.md"), "old edit\n");
    assert_eq!(f.shown("two"), [second.as_str()]);
    f.verify();
}

/// Update and commit refuse a tip of a compartment that holds the name of the SQLite file,
/// in a working copy whose folder holds that SQLite file. They refuse it before any write.
#[test]
fn a_take_in_never_writes_the_sqlite_file() {
    let temp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(temp.path()).unwrap();
    let one = home.join("one");
    std::fs::create_dir_all(one.join(".agents")).unwrap();
    let repo = one.join(".agents/repo.gossil");
    let run = |dir: &Path, args: &[&str]| {
        Command::new(GOS)
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("XDG_DATA_HOME", &home)
            .env("GOSSIL_USER", "tester")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    };
    let open = |name: &str| {
        let root = home.join(name);
        std::fs::create_dir_all(&root).unwrap();
        ok(run(
            &home,
            &[
                "v",
                "open",
                "--repository",
                repo.to_str().unwrap(),
                "--checkout",
                name,
                "--root",
                root.to_str().unwrap(),
            ],
        ));
        root
    };
    ok(run(&home, &["v", "init", repo.to_str().unwrap()]));
    open("one");
    ok(run(&one, &["i", "init"]));
    write(&one, "a.txt", "code\n");
    ok(run(&one, &["v", "add", "--path", "a.txt"]));
    ok(run(&one, &["v", "commit", "-m", "code"]));
    // Another working copy records a working file named like a sidecar of the SQLite
    // file of one, which one does not hold now.
    let two = open("two");
    write(&two, ".agents/repo.gossil-journal", "not a journal\n");
    ok(run(
        &two,
        &["v", "add", "--path", ".agents/repo.gossil-journal"],
    ));
    ok(run(&two, &["v", "commit", "-m", "agent"]));
    let bytes = std::fs::read(&repo).unwrap();
    let refusal = refused(run(&one, &["v", "update"]));
    assert!(
        refusal.contains("reserved name of the repository database"),
        "{refusal}"
    );
    write(&one, "a.txt", "code one\n");
    let refusal = refused(run(&one, &["v", "commit", "-m", "code one"]));
    assert!(
        refusal.contains(
            "commit refuses: a later check-in of a compartment holds \".agents/repo.gossil-journal\""
        ),
        "{refusal}"
    );
    assert_eq!(std::fs::read(&repo).unwrap().len(), bytes.len());
    assert!(!one.join(".agents/repo.gossil-journal").exists());
    ok(run(
        &home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    ));
}

/// Close no longer keeps the last working copy that shows the newest C of a compartment,
/// since another working copy takes it in.
#[test]
fn close_takes_the_last_working_copy_that_shows_the_newest_c() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "two\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "second"]));
    ok(f.run(&f.one, &["v", "close"]));
    ok(f.run(&two, &["v", "update"]));
    assert_eq!(read(&two, ".agents/notes.md"), "two\n");
    f.verify();
}

/// The proof refuses a saved undo state whose key of the compartments differs from the
/// rows that it saved.
#[test]
fn verify_refuses_a_saved_state_of_the_compartments_that_differs() {
    let f = Fixture::new();
    first_commit(&f);
    let two = f.open("two");
    write(&f.one, ".agents/notes.md", "two\n");
    ok(f.run(&f.one, &["v", "commit", "-m", "second"]));
    ok(f.run(&two, &["v", "update"]));
    let saved = rows(
        &f.repo,
        "SELECT value FROM g_vvar WHERE checkout_id='two' AND name='undo_compartments'",
    );
    assert_eq!(saved.len(), 1, "{saved:?}");
    f.verify();
    let (id, hash) = saved[0].split_once(':').unwrap();
    for bad in [
        format!("{id}:"),
        format!("{id}:{}", "0".repeat(64)),
        format!("{id}:{hash} {id}:"),
        "x".into(),
    ] {
        edit(
            &f.repo,
            &format!(
                "UPDATE g_vvar SET value='{bad}' WHERE checkout_id='two' AND name='undo_compartments'"
            ),
        );
        let out = f.run(&f.home, &["v", "verify", "--repository", &f.repo_text()]);
        assert!(!out.status.success(), "{bad}: {out:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("saved undo state"),
            "{bad}: {out:?}"
        );
    }
    // A value that is not text is refused too.
    edit(
        &f.repo,
        "UPDATE g_vvar SET value=CAST(value AS BLOB) WHERE checkout_id='two' AND name='undo_compartments'",
    );
    let out = f.run(&f.home, &["v", "verify", "--repository", &f.repo_text()]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("saved undo state"),
        "{out:?}"
    );
    edit(
        &f.repo,
        &format!(
            "UPDATE g_vvar SET value='{}' WHERE checkout_id='two' AND name='undo_compartments'",
            saved[0]
        ),
    );
    f.verify();
}

/// An update and a commit take in two compartments in one command. The saved undo state
/// names both compartments in the order of their IDs, and undo and redo move both, with
/// `verify` admitting each state.
#[test]
fn one_command_takes_in_two_compartments() {
    let f = Fixture::new();
    first_commit(&f);
    ok(f.run(
        &f.one,
        &["v", "compartment", "new", "beta", "--path", "notes/*"],
    ));
    write(&f.one, "notes/y.md", "beta one\n");
    ok(f.run(&f.one, &["v", "add", "--path", "notes/y.md"]));
    let beta_first = c_of_beta(&ok(f.run(&f.one, &["v", "commit", "-m", "beta one"])));
    let agent_first = f
        .shown("one")
        .into_iter()
        .find(|head| *head != beta_first)
        .unwrap();
    let two = f.open("two");
    let three = f.open("three");
    let mut before = vec![agent_first.clone(), beta_first.clone()];
    before.sort();
    let mut shown = f.shown("two");
    shown.sort();
    assert_eq!(shown, before);
    // The working copy one records a later C of both compartments.
    write(&f.one, ".agents/notes.md", "agent two\n");
    write(&f.one, "notes/y.md", "beta two\n");
    let out = ok(f.run(&f.one, &["v", "commit", "-m", "both"]));
    let mut after = vec![c_of(&out), c_of_beta(&out)];
    after.sort();
    // A plain update takes in both, and saves both C before it in the order of the IDs.
    let out = ok(f.run(&two, &["v", "update"]));
    assert!(out.contains("compartment:  agent at "), "{out}");
    assert!(out.contains("compartment:  beta at "), "{out}");
    assert_eq!(read(&two, ".agents/notes.md"), "agent two\n");
    assert_eq!(read(&two, "notes/y.md"), "beta two\n");
    let mut shown = f.shown("two");
    shown.sort();
    assert_eq!(shown, after);
    let saved = rows(
        &f.repo,
        "SELECT value FROM g_vvar WHERE checkout_id='two' AND name='undo_compartments'",
    );
    let entries: Vec<(&str, &str)> = saved[0]
        .split(' ')
        .map(|entry| entry.split_once(':').unwrap())
        .collect();
    assert_eq!(entries.len(), 2, "{saved:?}");
    assert!(entries[0].0 < entries[1].0, "{saved:?}");
    let mut hashes: Vec<String> = entries.iter().map(|(_, hash)| (*hash).to_owned()).collect();
    hashes.sort();
    assert_eq!(hashes, before);
    f.verify();
    // Undo shows both C before the update again, and redo both tips.
    ok(f.run(&two, &["v", "undo"]));
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    assert_eq!(read(&two, "notes/y.md"), "beta one\n");
    let mut shown = f.shown("two");
    shown.sort();
    assert_eq!(shown, before);
    f.verify();
    ok(f.run(&two, &["v", "redo"]));
    assert_eq!(read(&two, ".agents/notes.md"), "agent two\n");
    assert_eq!(read(&two, "notes/y.md"), "beta two\n");
    let mut shown = f.shown("two");
    shown.sort();
    assert_eq!(shown, after);
    f.verify();
    // A commit of the code in a third working copy takes in both.
    write(&three, "a.txt", "code three\n");
    let out = ok(f.run(&three, &["v", "commit", "-m", "code"]));
    assert!(out.contains("Took in the check-in "), "{out}");
    assert!(out.contains("of the compartment agent\n"), "{out}");
    assert!(out.contains("of the compartment beta\n"), "{out}");
    assert_eq!(read(&three, ".agents/notes.md"), "agent two\n");
    assert_eq!(read(&three, "notes/y.md"), "beta two\n");
    let mut shown = f.shown("three");
    shown.sort();
    assert_eq!(shown, after);
    f.verify();
}

/// Beside Git, a commit from a working copy that shows no C of a compartment, opened at
/// the shared root, takes in the tip and records its own change on it. The new C has the
/// tip as its one parent, so no second chain of commits starts from the shared root. The
/// first working copy recorded its code before its root held `.git`.
#[test]
fn a_commit_from_no_check_in_takes_in_the_tip() {
    let f = Fixture::new();
    write(&f.one, "a.txt", "code\n");
    ok(f.run(&f.one, &["v", "add", "--path", "a.txt"]));
    ok(f.run(&f.one, &["v", "commit", "-m", "code"]));
    git_worktree(&f.one);
    write(&f.one, ".agents/notes.md", "one\n");
    write(&f.one, ".agents/old.md", "old\n");
    ok(f.run(
        &f.one,
        &[
            "v",
            "add",
            "--path",
            ".agents/notes.md",
            "--path",
            ".agents/old.md",
        ],
    ));
    let first = c_of(&ok(f.run(&f.one, &["v", "commit", "-m", "first"])));
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    let two = f.open_git("two", Some(&root));
    assert!(f.shown("two").is_empty());
    write(&two, ".agents/mine.md", "mine\n");
    ok(f.run(&two, &["v", "add", "--path", ".agents/mine.md"]));
    let out = ok(f.run(&two, &["v", "commit", "-m", "mine"]));
    assert!(
        out.contains(&format!(
            "Took in the check-in {first} of the compartment agent\n  ADD .agents/notes.md\n  ADD .agents/old.md\n"
        )),
        "{out}"
    );
    let second = c_of(&out);
    let parents = rows(
        &f.repo,
        &format!(
            "SELECT p.uuid FROM plink l JOIN blob c ON c.rid=l.cid JOIN blob p ON p.rid=l.pid WHERE c.uuid='{second}'"
        ),
    );
    assert_eq!(parents, [first]);
    assert_eq!(f.shown("two"), [second.as_str()]);
    assert_eq!(read(&two, ".agents/notes.md"), "one\n");
    // The code stays at the shared root, so status also notes the leaf of trunk.
    let lines = status(&f, &two);
    assert!(lines[0].starts_with("NOTE: trunk moved to "), "{lines:?}");
    assert_eq!(
        lines[1..],
        [
            "R\t\".agents/mine.md\"",
            "R\t\".agents/notes.md\"",
            "R\t\".agents/old.md\""
        ]
    );
    f.verify();
}
