//! Check the rule of an unfinished wipe of `gos v purge` in every command.
//!
//! While the config row `gossil-purge-unwiped` exists, each write tries the wipe again.
//! A read and a dry run change nothing, so they only print the note of the unfinished
//! wipe. Plain `verify` also exits 1, and `purge --finish` is the wipe itself.
//!
//! The sweep reads the command names from `gos v --help` and `gos i --help`. Each first
//! name of a line must have a case below, or be in [`NO_FILE`]. A new sub-form, such as
//! one of `branch`, needs its case added by hand.
//!
//! ## Recommendations
//! Add a case for each new command. A case runs in the state that the cases before it
//! left, so keep the order.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// The row of an unfinished wipe.
const ROW: &str = "gossil-purge-unwiped";

/// The words of the note of an unfinished wipe.
const NOTE: &str = "the wipe of a purge is unfinished";

/// The commands of `gos v --help` that open no existing SQLite file.
const NO_FILE: &[&str] = &[
    "init",
    "test-delta-create",
    "test-delta-apply",
    "test-delta",
    "test-glob",
];

/// How a case opens the SQLite file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// A command that only reads, which prints the note.
    Read,
    /// A dry run or a plan, which prints the note and writes nothing.
    Dry,
    /// A write, which tries the wipe again.
    Write,
    /// `purge --finish`, which is the wipe itself and gives its own message.
    Finish,
}

/// One command of the sweep.
struct Case {
    /// The arguments after `gos`, with `{repo}`, `{home}`, `{task}`, `{source}`,
    /// `{commit}`, the Git commit at the head of `source`, and `{entry}`, the registry ID of
    /// the entry of `source`, to fill in.
    args: &'static [&'static str],
    /// The folder under the fixture home to run in.
    dir: &'static str,
    /// How the command opens the SQLite file.
    kind: Kind,
    /// The exit status that the command gives in this state.
    status: i32,
    /// Edit the working file `a.txt` of `work` before the command.
    edit: bool,
}

/// Give a case that runs in the root of the working copy and exits 0.
const fn case(args: &'static [&'static str], kind: Kind) -> Case {
    Case {
        args,
        dir: "root",
        kind,
        status: 0,
        edit: false,
    }
}

/// Give a case that edits `a.txt`, then runs in the root of the working copy and exits 0.
const fn edited(args: &'static [&'static str], kind: Kind) -> Case {
    Case {
        edit: true,
        ..case(args, kind)
    }
}

/// Give a case that runs in the root of the working copy and exits 69, as a move of one
/// part does in Gossil alone, after it opens the SQLite file.
const fn gone(args: &'static [&'static str], kind: Kind) -> Case {
    Case {
        status: 69,
        ..case(args, kind)
    }
}

/// Each case of the sweep, in the order that it runs.
const CASES: &[Case] = &[
    case(
        &["v", "open", "--repository", "{repo}", "--checkout", "work"],
        Kind::Write,
    ),
    case(&["v", "info"], Kind::Read),
    case(&["v", "status"], Kind::Read),
    case(&["v", "add", "--path", "b.txt"], Kind::Write),
    case(&["v", "rm", "--path", "b.txt"], Kind::Write),
    case(&["v", "commit", "-n", "-m", "dry"], Kind::Dry),
    case(&["v", "commit", "-m", "two"], Kind::Write),
    case(&["v", "update", "-n"], Kind::Dry),
    case(&["v", "update"], Kind::Write),
    case(&["v", "checkout", "trunk"], Kind::Write),
    case(&["v", "timeline"], Kind::Read),
    case(&["v", "log", "--format", "text"], Kind::Read),
    case(&["v", "cat", "--path", "a.txt"], Kind::Read),
    case(&["v", "links", "--path", "a.txt", "--markdown"], Kind::Read),
    case(
        &["v", "links", "--private", "--path", "a.txt", "--markdown"],
        Kind::Read,
    ),
    case(&["v", "diff"], Kind::Read),
    case(&["v", "status", "--compartment", "main"], Kind::Read),
    case(&["v", "diff", "--compartment", "main"], Kind::Read),
    case(
        &["v", "cat", "--path", "a.txt", "--compartment", "main"],
        Kind::Read,
    ),
    case(&["v", "timeline", "--compartment", "main"], Kind::Read),
    edited(&["v", "revert"], Kind::Write),
    case(&["v", "undo", "-n"], Kind::Dry),
    case(&["v", "undo"], Kind::Write),
    case(&["v", "redo"], Kind::Write),
    edited(&["v", "revert", "--compartment", "main"], Kind::Write),
    case(&["v", "undo", "-n", "--compartment", "main"], Kind::Dry),
    case(&["v", "undo", "--compartment", "main"], Kind::Write),
    case(&["v", "redo", "--compartment", "main"], Kind::Write),
    gone(&["v", "update", "-n", "--compartment", "main"], Kind::Dry),
    gone(&["v", "update", "--compartment", "main"], Kind::Write),
    gone(
        &["v", "checkout", "--compartment", "main", "trunk"],
        Kind::Write,
    ),
    edited(
        &["v", "commit", "-n", "-m", "dry", "--compartment", "main"],
        Kind::Dry,
    ),
    edited(
        &["v", "commit", "-m", "three", "--compartment", "main"],
        Kind::Write,
    ),
    case(&["v", "branch", "list"], Kind::Read),
    case(&["v", "branch", "current"], Kind::Read),
    case(&["v", "branch", "info", "trunk"], Kind::Read),
    case(&["v", "branch", "new", "-n", "feat", "trunk"], Kind::Dry),
    case(&["v", "branch", "new", "feat", "trunk"], Kind::Write),
    case(&["v", "branch", "close", "-n", "feat"], Kind::Dry),
    case(&["v", "branch", "close", "feat"], Kind::Write),
    case(&["v", "branch", "reopen", "feat"], Kind::Write),
    case(
        &["v", "fork", "--root", "{home}/forked", "--branch", "forked"],
        Kind::Write,
    ),
    // The branch feat holds the tree of trunk, so a land records nothing and exits 1
    // after the open.
    Case {
        args: &["v", "land", "-n", "-m", "dry", "feat"],
        dir: "root",
        kind: Kind::Dry,
        status: 1,
        edit: false,
    },
    Case {
        args: &["v", "land", "-m", "land", "feat"],
        dir: "root",
        kind: Kind::Write,
        status: 1,
        edit: false,
    },
    case(&["v", "tag", "add", "-n", "t1", "trunk"], Kind::Dry),
    case(&["v", "tag", "add", "t1", "trunk"], Kind::Write),
    case(&["v", "tag", "list"], Kind::Read),
    case(&["v", "tag", "find", "t1"], Kind::Read),
    case(&["v", "tag", "cancel", "t1", "trunk"], Kind::Write),
    case(&["v", "user", "default"], Kind::Write),
    case(&["v", "user", "default", "tester"], Kind::Write),
    case(&["v", "purge", "list"], Kind::Read),
    Case {
        args: &["v", "purge", "files", "a.txt"],
        dir: "root",
        kind: Kind::Read,
        status: 1,
        edit: false,
    },
    Case {
        args: &["v", "purge", "files", "a.txt", "--dry-run"],
        dir: "root",
        kind: Kind::Read,
        status: 1,
        edit: false,
    },
    // The part of a compartment purge is chosen after the open, as a read.
    Case {
        args: &[
            "v",
            "purge",
            "files",
            "a.txt",
            "--compartment",
            "main",
            "--dry-run",
        ],
        dir: "root",
        kind: Kind::Read,
        status: 1,
        edit: false,
    },
    // The public version of a.txt is refused after the open.
    Case {
        args: &["v", "purge", "files", "a.txt", "--yes"],
        dir: "root",
        kind: Kind::Write,
        status: 1,
        edit: false,
    },
    Case {
        args: &["v", "purge", "--finish"],
        dir: "root",
        kind: Kind::Finish,
        status: 0,
        edit: false,
    },
    case(
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            "{source}",
        ],
        Kind::Write,
    ),
    case(&["v", "source", "list"], Kind::Read),
    case(
        &[
            "v",
            "source",
            "locate",
            "{entry}",
            "--path",
            "{source}",
            "--default",
        ],
        Kind::Write,
    ),
    case(
        &["v", "source", "forget", "{entry}", "--path", "{source}"],
        Kind::Write,
    ),
    case(
        &["v", "source", "locate", "{entry}", "--path", "{source}"],
        Kind::Write,
    ),
    case(
        &["v", "source", "publish", "{entry}", "--dry-run"],
        Kind::Dry,
    ),
    case(&["v", "source", "publish", "{entry}"], Kind::Write),
    case(
        &["v", "compartment", "new", "sweep", "--path", "sweep/*"],
        Kind::Write,
    ),
    case(
        &[
            "v",
            "compartment",
            "edit",
            "sweep",
            "--add-path",
            "sweep2/*",
        ],
        Kind::Write,
    ),
    case(
        &[
            "v",
            "capture",
            "--from",
            "{source}/.git/HEAD",
            "--as",
            "sweep",
            "--compartment",
            "agent",
        ],
        Kind::Write,
    ),
    case(&["v", "capture", "list"], Kind::Read),
    case(
        &[
            "v",
            "capture",
            "export",
            "--as",
            "sweep",
            "--to",
            "{home}/export",
        ],
        Kind::Read,
    ),
    case(&["v", "compartment", "list"], Kind::Read),
    case(&["v", "compartment", "show", "main"], Kind::Read),
    case(
        &["v", "lock", "--status", "--repository", "{repo}"],
        Kind::Read,
    ),
    case(&["v", "lock", "--repository", "{repo}"], Kind::Write),
    case(&["v", "unlock", "--repository", "{repo}"], Kind::Write),
    Case {
        args: &["v", "verify", "--repository", "{repo}"],
        dir: "root",
        kind: Kind::Read,
        status: 1,
        edit: false,
    },
    case(
        &["v", "verify", "--repository", "{repo}", "--issue", "{task}"],
        Kind::Read,
    ),
    case(
        &["v", "backup", "--repository", "{repo}", "{home}/b1"],
        Kind::Read,
    ),
    case(
        &[
            "v",
            "backup",
            "--repository",
            "{repo}",
            "--restore",
            "{home}/b1",
        ],
        Kind::Write,
    ),
    case(
        &["v", "backup", "--repository", "{repo}", "--restore-done"],
        Kind::Read,
    ),
    case(
        &[
            "v",
            "backup",
            "--repository",
            "{repo}",
            "--restore-done",
            "--yes",
        ],
        Kind::Write,
    ),
    case(&["i", "task", "create", "-d", "d", "second"], Kind::Write),
    case(&["i", "task", "list"], Kind::Read),
    case(&["i", "task", "list", "--branch", "trunk"], Kind::Read),
    case(&["i", "task", "show", "{task}"], Kind::Read),
    case(&["v", "links", "task:{task}"], Kind::Read),
    // No working copy holds `source`, so the source of a task opens the SQLite file alone.
    Case {
        args: &["v", "links", "--repository", "{repo}", "task:{task}"],
        dir: "source",
        kind: Kind::Read,
        status: 0,
        edit: false,
    },
    case(&["v", "change", "start", "task:{task}"], Kind::Write),
    case(
        &["v", "change", "start", "task:{task}", "--path", "{source}"],
        Kind::Write,
    ),
    case(
        &[
            "v", "change", "bind", "--commit", "{commit}", "--path", "{source}",
        ],
        Kind::Write,
    ),
    case(
        &["v", "change", "bind", "--head", "--path", "{source}"],
        Kind::Write,
    ),
    case(&["v", "change", "show", "task:{task}"], Kind::Read),
    case(&["v", "change", "show", "--at", "task:{task}"], Kind::Read),
    case(
        &[
            "v",
            "change",
            "show",
            "--at",
            "git:{commit}",
            "--repository",
            "{repo}",
        ],
        Kind::Read,
    ),
    case(&["v", "change", "new", "--title", "sweep"], Kind::Write),
    case(
        &["v", "change", "describe", "task:{task}", "-m", "sweep"],
        Kind::Write,
    ),
    // No working copy holds the root of `source`, so both hooks commands refuse with 78
    // after they print the note.
    Case {
        args: &["v", "change", "hooks", "show", "--path", "{source}"],
        dir: "root",
        kind: Kind::Read,
        status: 78,
        edit: false,
    },
    Case {
        args: &[
            "v",
            "change",
            "hooks",
            "install",
            "--hook",
            "post-commit",
            "--path",
            "{source}",
        ],
        dir: "root",
        kind: Kind::Read,
        status: 78,
        edit: false,
    },
    case(
        &[
            "v",
            "change",
            "link",
            "task:{task}",
            "--path",
            "{source}",
            "--version",
            "{commit}",
            "--task",
            "{task}",
        ],
        Kind::Write,
    ),
    // No point has this address, so unlink refuses with 74 after the wipe.
    Case {
        args: &["v", "change", "unlink", "point:0000000000"],
        dir: "root",
        kind: Kind::Write,
        status: 74,
        edit: false,
    },
    // Done comes after each other case that names the change of the task.
    case(&["v", "change", "done", "task:{task}"], Kind::Write),
    Case {
        args: &["v", "close"],
        dir: "other",
        kind: Kind::Write,
        status: 0,
        edit: false,
    },
    case(
        &[
            "v",
            "close",
            "--repository",
            "{repo}",
            "--checkout",
            "gone",
            "--force",
        ],
        Kind::Write,
    ),
];

/// The case of `issue init`, which runs in a second working copy of its own, so that
/// the project of the first stays.
const ISSUE_INIT: Case = Case {
    args: &["i", "init"],
    dir: "third",
    kind: Kind::Write,
    status: 0,
    edit: false,
};

/// A fixture home with a repository and three working copies.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The ID of the task that the setup made.
    task: String,
}

/// Run SQL on a SQLite file through a connection that closes at once.
fn sql(repo: &Path, statements: &str) {
    runtime().block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute_batch(statements).await.unwrap();
    });
}

/// Say whether the row of an unfinished wipe exists.
fn has_row(repo: &Path) -> bool {
    runtime().block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        let mut rows = connection
            .query(
                &format!("SELECT count(*) FROM config WHERE name='{ROW}'"),
                (),
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        row.get::<i64>(0).unwrap() == 1
    })
}

/// Write the row of an unfinished wipe, as a purge whose wipe was blocked leaves it.
fn add_row(repo: &Path) {
    sql(
        repo,
        &format!(
            "INSERT OR REPLACE INTO config(name,value,mtime) VALUES('{ROW}','2026-12-09 00:00:00',0)"
        ),
    );
}

/// Open a connection that holds one read snapshot, which blocks the checkpoint of a
/// wipe until the connection closes.
fn hold_read(
    runtime: &tokio::runtime::Runtime,
    repo: &Path,
) -> (libsql::Database, libsql::Connection) {
    runtime.block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute("BEGIN", ()).await.unwrap();
        let mut rows = connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        rows.next().await.unwrap();
        drop(rows);
        (database, connection)
    })
}

/// Make a runtime for one call.
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// Require a successful exit, and give the output.
fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

impl Fixture {
    /// Make the repository and its state for the sweep, with no row of an unfinished
    /// wipe.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let repo = home.join("repo.fossil");
        for dir in ["root", "other", "gone", "third", "source"] {
            std::fs::create_dir(home.join(dir)).unwrap();
        }
        let mut f = Self {
            _temp: temp,
            home,
            repo,
            task: String::new(),
        };
        let repo = f.repo.to_str().unwrap().to_owned();
        ok(f.gos(
            "root",
            &["v", "init", "--date-override", "2026-11-20 00:00:00", &repo],
        ));
        for (dir, id) in [
            ("root", "work"),
            ("other", "other"),
            ("gone", "gone"),
            ("third", "third"),
        ] {
            let root = f.home.join(dir).to_str().unwrap().to_owned();
            ok(f.gos(
                dir,
                &[
                    "v",
                    "open",
                    "--repository",
                    &repo,
                    "--checkout",
                    id,
                    "--root",
                    &root,
                ],
            ));
        }
        let source = f.home.join("source");
        for args in [
            &["init", "-q"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "root",
            ],
        ] {
            ok(Command::new("git")
                .args(args)
                .current_dir(&source)
                .output()
                .unwrap());
        }
        // Delete the working copy `gone` only after Git made each folder of `source`, so
        // that no folder of `source` can take the inode of `gone`. A folder that a later
        // case makes may take it, and capture reads such a folder, since it holds no
        // `.gossil`.
        std::fs::remove_dir_all(f.home.join("gone")).unwrap();
        f.write("a.txt", "one\n");
        ok(f.gos("root", &["v", "add", "--path", "a.txt"]));
        ok(f.gos("root", &["v", "commit", "-m", "one"]));
        f.write("a.txt", "two\n");
        f.write("b.txt", "b\n");
        ok(f.gos("root", &["i", "init"]));
        let task = ok(f.gos("root", &["i", "task", "create", "-q", "-d", "d", "first"]));
        f.task = String::from_utf8(task.stdout).unwrap().trim().to_owned();
        f
    }

    /// Write a working file of `work`.
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.home.join("root").join(path), text).unwrap();
    }

    /// Run `gos` in a folder of the home, with no terminal on standard input.
    fn gos(&self, dir: &str, args: &[&str]) -> Output {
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
            .current_dir(self.home.join(dir))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Run one case, with its placeholders filled in.
    fn run(&self, case: &Case) -> Output {
        if case.edit {
            self.write("a.txt", "edited\n");
        }
        let home = self.home.to_str().unwrap();
        let repo = self.repo.to_str().unwrap();
        let source = self.home.join("source");
        let commit = Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&source)
            .output()
            .unwrap();
        let commit = String::from_utf8(commit.stdout).unwrap();
        // The registry ID of the entry of `source`, the first field of `source list`.
        let entry = if case.args.contains(&"{entry}") {
            let list = ok(self.gos("root", &["v", "source", "list"]));
            let list = String::from_utf8(list.stdout).unwrap();
            list.split('\t').next().unwrap().to_owned()
        } else {
            String::new()
        };
        let args: Vec<String> = case
            .args
            .iter()
            .map(|arg| {
                arg.replace("{repo}", repo)
                    .replace("{home}", home)
                    .replace("{task}", &self.task)
                    .replace("{source}", source.to_str().unwrap())
                    .replace("{commit}", commit.trim())
                    .replace("{entry}", &entry)
            })
            .collect();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        self.gos(case.dir, &args)
    }
}

/// Run a case and check its exit status.
/// # Arguments
/// * `f` - The fixture.
/// * `case` - The case.
/// * `blocked` - Whether a reader blocks the wipe, which makes `purge --finish` exit 1.
/// # Returns
/// Standard error.
fn checked(f: &Fixture, case: &Case, blocked: bool) -> String {
    let output = f.run(case);
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let status = if blocked && case.kind == Kind::Finish {
        1
    } else {
        case.status
    };
    assert_eq!(
        output.status.code(),
        Some(status),
        "{:?}: {}{stderr}",
        case.args,
        String::from_utf8_lossy(&output.stdout)
    );
    stderr
}

/// Give each case, with `issue init` first.
fn all_cases() -> Vec<&'static Case> {
    std::iter::once(&ISSUE_INIT).chain(CASES.iter()).collect()
}

#[test]
/// Each command name of the help of `gos v` and `gos i` that runs has a case, or opens
/// no existing SQLite file.
fn every_command_of_the_help_has_a_case() {
    let help = |group: &str| {
        let output = ok(Command::new(env!("CARGO_BIN_EXE_gos"))
            .args([group, "--help"])
            .output()
            .unwrap());
        String::from_utf8(output.stdout).unwrap()
    };
    let covered = |group: &str, path: &[&str]| {
        all_cases()
            .iter()
            .any(|case| case.args[0] == group && case.args[1..].starts_with(path))
    };
    let vcs = help("v");
    let commands = vcs
        .split("Commands:\n")
        .nth(1)
        .unwrap()
        .lines()
        .take_while(|line| line.starts_with("  "));
    let mut names = 0;
    for line in commands {
        let first = line.trim_start().split([',', ' ']).next().unwrap();
        names += 1;
        assert!(
            NO_FILE.contains(&first) || covered("v", &[first]),
            "gos v {first} has no case in the sweep of an unfinished wipe"
        );
    }
    assert!(names >= 25, "{vcs}");
    let issue = help("i");
    let runs = issue
        .lines()
        .find_map(|line| line.strip_prefix("It runs "))
        .unwrap();
    let runs = runs.split(';').next().unwrap();
    for name in runs.split(", ") {
        let path: Vec<&str> = name.split(' ').collect();
        assert!(
            covered("i", &path),
            "gos i {name} has no case in the sweep of an unfinished wipe"
        );
    }
}

#[test]
/// While another process holds a read, the wipe stays blocked. Each command then
/// prints the note, each write goes on, and the row stays.
fn every_command_prints_the_note_while_the_wipe_is_blocked() {
    let f = Fixture::new();
    add_row(&f.repo);
    let runtime = runtime();
    let (database, connection) = hold_read(&runtime, &f.repo);
    for case in all_cases() {
        let stderr = checked(&f, case, true);
        let words = if case.kind == Kind::Finish {
            "the WAL still holds old pages"
        } else {
            NOTE
        };
        assert!(stderr.contains(words), "{:?}: {stderr}", case.args);
        assert!(has_row(&f.repo), "{:?}", case.args);
    }
    drop(connection);
    drop(database);
}

#[test]
/// With no other process, each write finishes the wipe and prints no note, and each
/// read and dry run prints the note and leaves the row.
fn every_write_finishes_the_wipe_and_every_read_notes_it() {
    let f = Fixture::new();
    for case in all_cases() {
        add_row(&f.repo);
        let stderr = checked(&f, case, false);
        match case.kind {
            Kind::Read | Kind::Dry => {
                assert!(stderr.contains(NOTE), "{:?}: {stderr}", case.args);
                assert!(has_row(&f.repo), "{:?}", case.args);
            }
            Kind::Write | Kind::Finish => {
                assert!(!stderr.contains(NOTE), "{:?}: {stderr}", case.args);
                assert!(!has_row(&f.repo), "{:?}", case.args);
            }
        }
    }
}

#[test]
/// A restore keeps the unfinished wipe of the SQLite file that it replaces, from a
/// backup with no row, and the restore then finishes the wipe, or notes it while a
/// reader blocks it.
fn a_restore_keeps_the_unfinished_wipe_of_the_old_file() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    let backup = f.home.join("clean").to_str().unwrap().to_owned();
    ok(f.gos("root", &["v", "backup", "--repository", &repo, &backup]));
    let restore = ["v", "backup", "--repository", &repo, "--restore", &backup];
    add_row(&f.repo);
    let runtime = runtime();
    let (database, connection) = hold_read(&runtime, &f.repo);
    let blocked = ok(f.gos("root", &restore));
    assert!(String::from_utf8_lossy(&blocked.stderr).contains(NOTE));
    drop(connection);
    drop(database);
    assert!(has_row(&f.repo));
    let done = ok(f.gos("root", &restore));
    assert!(!String::from_utf8_lossy(&done.stderr).contains(NOTE));
    assert!(!has_row(&f.repo));
}

#[test]
/// A retry that fails, as a `VACUUM` does on a full disk, leaves the row. The write
/// prints the cause and the note, and goes on. A limit on the size of a file that the
/// process writes stands in for the full disk. The row holds 8 MB, so the copy that the
/// `VACUUM` writes passes the limit of 2 MB, and the coverage profile of the process,
/// under 1 MB, stays below it.
fn a_failed_retry_leaves_the_row_and_the_write_goes_on() {
    let f = Fixture::new();
    sql(
        &f.repo,
        &format!("INSERT INTO config(name,value,mtime) VALUES('{ROW}',hex(randomblob(4000000)),0)"),
    );
    let script = "trap '' XFSZ; ulimit -f 2048; exec \"$0\" \"$@\"";
    let repo = f.repo.to_str().unwrap();
    let output = Command::new("bash")
        .args([
            "-c",
            script,
            env!("CARGO_BIN_EXE_gos"),
            "v",
            "lock",
            "--repository",
            repo,
        ])
        .env("HOME", &f.home)
        .env("XDG_CONFIG_HOME", &f.home)
        .env("XDG_DATA_HOME", &f.home)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("the retry of the wipe of a purge failed"),
        "{stderr}"
    );
    assert!(stderr.contains(NOTE), "{stderr}");
    assert!(has_row(&f.repo));
    let status = ok(f.gos("root", &["v", "lock", "--status", "--repository", repo]));
    assert!(String::from_utf8_lossy(&status.stdout).contains("fossil-lock: locked"));
}

#[test]
/// A backup made during an unfinished wipe holds the row, and a restore of it over a
/// SQLite file with no row keeps the row, then finishes the wipe.
fn a_restore_of_a_backup_with_the_row_finishes_the_wipe() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    let backup = f.home.join("noted").to_str().unwrap().to_owned();
    add_row(&f.repo);
    ok(f.gos("root", &["v", "backup", "--repository", &repo, &backup]));
    ok(f.gos("root", &["v", "purge", "--finish"]));
    assert!(!has_row(&f.repo));
    assert!(has_row(Path::new(&backup)));
    let done = ok(f.gos(
        "root",
        &["v", "backup", "--repository", &repo, "--restore", &backup],
    ));
    assert!(!String::from_utf8_lossy(&done.stderr).contains(NOTE));
    assert!(!has_row(&f.repo));
}
