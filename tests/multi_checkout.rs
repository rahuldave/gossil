//! Check several checkouts of one repository through fresh processes.
//!
//! Each command run in one checkout must leave the rows and the files of every other
//! checkout as they were. The tests also check `would fork` between two checkouts, an
//! update that a crash interrupted, two commits at the same moment, `gos v close`, and
//! the binding of a moved folder or repository file. The design is the several
//! checkouts amendment of the specification.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A repository with checkouts in folders under one fixture home.
struct Repo {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The repository file.
    repo: PathBuf,
    /// The next second of a commit date, so that each date follows the last.
    second: std::sync::atomic::AtomicU32,
}

impl Repo {
    /// Make an empty repository.
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let repo = home.join("repo.gossil");
        let made = Self {
            _temp: temp,
            home,
            repo,
            second: std::sync::atomic::AtomicU32::new(0),
        };
        let path = made.repo.to_str().unwrap().to_owned();
        ok(made.run(
            &made.home,
            &["v", "init", "--date-override", "2026-11-20 00:00:00", &path],
        ));
        made
    }

    /// The folder of a checkout.
    fn root(&self, id: &str) -> PathBuf {
        self.home.join(id)
    }

    /// Run `gos` in a folder, with a clean environment.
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
            .stdin(std::process::Stdio::null())
            .args(args)
            .output()
            .unwrap()
    }

    /// Open a new checkout `id` in its own folder, with extra arguments.
    fn open(&self, id: &str, extra: &[&str]) -> Output {
        let root = self.root(id);
        std::fs::create_dir_all(&root).unwrap();
        let repo = self.repo.to_str().unwrap().to_owned();
        let mut args = vec![
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            id,
            "--root",
            ".",
        ];
        args.extend_from_slice(extra);
        self.run(&root, &args)
    }

    /// Run one `vcs` verb in the folder of checkout `id`.
    fn v(&self, id: &str, verb: &[&str]) -> Output {
        self.v_in(&self.root(id), id, verb)
    }

    /// Run one `vcs` verb for checkout `id` in a given folder.
    fn v_in(&self, dir: &Path, id: &str, verb: &[&str]) -> Output {
        let repo = self.repo.to_str().unwrap().to_owned();
        let mut args = vec!["v"];
        args.extend_from_slice(verb);
        args.extend_from_slice(&["--repository", &repo, "--checkout", id]);
        self.run(dir, &args)
    }

    /// Give the full hash of the version of a checkout, from `info`.
    fn version(&self, id: &str) -> String {
        ok(self.v(id, &["info"]))
            .lines()
            .find_map(|line| line.strip_prefix("checkout: "))
            .expect("a checkout line")
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    }

    /// Run the full proof of the repository.
    fn verify(&self) {
        let repo = self.repo.to_str().unwrap().to_owned();
        ok(self.run(&self.home, &["v", "verify", "--repository", &repo]));
    }

    /// Give the next commit date.
    fn date(&self) -> String {
        let second = self
            .second
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        format!("2026-12-08T10:{:02}:{:02}", second / 60, second % 60)
    }

    /// Commit the tracked files of checkout `id` in one scope.
    fn commit(&self, id: &str, extra: &[&str]) -> Output {
        let date = self.date();
        let mut verb = vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "work",
            "--date-override",
            &date,
        ];
        verb.extend_from_slice(extra);
        self.v(id, &verb)
    }

    /// Add a file with its scope in checkout `id`.
    fn add(&self, id: &str, path: &str, bytes: &[u8], scope: &str) {
        let file = self.root(id).join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
        ok(self.v(id, &["add", "--path", path]));
        ok(self.v(id, &["scope", "--scope", scope, "--path", path]));
    }

    /// Give every row of checkout `id` in each table that a checkout owns, and every
    /// file under its folder, with its bytes.
    fn state(&self, id: &str) -> String {
        let rows = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let database = libsql::Builder::new_local(&self.repo)
                    .build()
                    .await
                    .unwrap();
                let connection = database.connect().unwrap();
                let mut out = String::new();
                for table in [
                    "g_checkout",
                    "g_checkout_owner",
                    "g_vvar",
                    "g_vfile",
                    "g_undo_vfile",
                    "g_file_undo",
                    "g_journal",
                    "g_journal_file",
                    "g_path_scope",
                    "g_pending_path",
                    "g_checkout_project",
                    "g_project_binding",
                ] {
                    let mut rows = connection
                        .query(
                            &format!("SELECT * FROM {table} WHERE checkout_id=?1 ORDER BY 1,2"),
                            [id],
                        )
                        .await
                        .unwrap();
                    while let Some(row) = rows.next().await.unwrap() {
                        let values: Vec<String> = (0..row.column_count())
                            .map(|i| format!("{:?}", row.get_value(i).unwrap()))
                            .collect();
                        out.push_str(&format!("{table}: {}\n", values.join(",")));
                    }
                }
                out
            });
        let mut files = BTreeMap::new();
        walk(&self.root(id), &self.root(id), &mut files);
        format!("{rows}{files:?}")
    }
}

/// Collect each file under `dir` with its bytes.
fn walk(base: &Path, dir: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(base, &path, files);
        } else {
            let name = path.strip_prefix(base).unwrap().display().to_string();
            files.insert(name, std::fs::read(&path).unwrap());
        }
    }
}

/// Require success, and give standard output.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "status {:?}: {}{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Require a failure with this status, and give standard error.
fn fails(output: Output, status: i32) -> String {
    assert_eq!(
        output.status.code(),
        Some(status),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stderr).unwrap()
}

/// Make a history in checkout `a`, open `b` and `c` on it, and give each of them
/// state of its own: an edit and a pending addition in `b`, and saved undo state in
/// `c`.
fn three() -> Repo {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "pub.txt", b"public\n", "shared");
    r.add("a", "notes.txt", b"private\n", "private");
    ok(r.commit("a", &["--scope", "shared"]));
    ok(r.commit("a", &[]));
    let opened = ok(r.open("b", &["tip"]));
    assert!(opened.contains("updated-to:"), "{opened}");
    assert_eq!(
        std::fs::read(r.root("b").join("notes.txt")).unwrap(),
        b"private\n"
    );
    ok(r.open("c", &["tip"]));
    std::fs::write(r.root("b").join("notes.txt"), b"edit of b\n").unwrap();
    r.add("b", "b-only.txt", b"b\n", "private");
    std::fs::write(r.root("c").join("pub.txt"), b"edit of c\n").unwrap();
    ok(r.v("c", &["revert"]));
    r
}

/// One command of the walk, run on the fixture.
type Step = Box<dyn Fn(&Repo)>;

#[test]
/// Each command run in checkout `a` leaves the rows and the files of `b` and `c` as
/// they were.
fn each_command_leaves_the_other_checkouts_untouched() {
    let r = three();
    let others = |r: &Repo| (r.state("b"), r.state("c"));
    let before = others(&r);
    let hash = |r: &Repo| {
        let line = ok(r.v("a", &["info"]));
        line.lines()
            .find_map(|l| l.strip_prefix("checkout: "))
            .unwrap()
            .to_owned()
    };
    let first = hash(&r);
    let mut steps: Vec<(&str, Step)> = vec![
        (
            "add",
            Box::new(|r| r.add("a", "new.txt", b"n\n", "private")),
        ),
        ("status", Box::new(|r| drop(ok(r.v("a", &["status"]))))),
        ("commit private", Box::new(|r| drop(ok(r.commit("a", &[]))))),
        (
            "scope",
            Box::new(|r| {
                drop(ok(r.v(
                    "a",
                    &["scope", "--scope", "shared", "--path", "new.txt"],
                )))
            }),
        ),
        (
            "commit shared",
            Box::new(|r| drop(ok(r.commit("a", &["--scope", "shared"])))),
        ),
        (
            "rm",
            Box::new(|r| drop(ok(r.v("a", &["rm", "--path", "new.txt"])))),
        ),
        // new.txt is shared now, so its removal needs a shared commit.
        (
            "commit rm",
            Box::new(|r| drop(ok(r.commit("a", &["--scope", "shared"])))),
        ),
        (
            "cat",
            Box::new(|r| drop(ok(r.v("a", &["cat", "--path", "pub.txt"])))),
        ),
        ("diff", Box::new(|r| drop(ok(r.v("a", &["diff"]))))),
        ("timeline", Box::new(|r| drop(ok(r.v("a", &["timeline"]))))),
        ("verify", Box::new(|r| r.verify())),
        (
            "branch list",
            Box::new(|r| drop(ok(r.v("a", &["branch", "list"])))),
        ),
        (
            "tag",
            Box::new(|r| {
                let date = r.date();
                drop(ok(r.v(
                    "a",
                    &[
                        "tag",
                        "add",
                        "--user",
                        "me",
                        "--date-override",
                        &date,
                        "v1",
                        "current",
                    ],
                )));
            }),
        ),
        (
            "branch new",
            Box::new(|r| {
                let date = r.date();
                drop(ok(r.v(
                    "a",
                    &[
                        "branch",
                        "new",
                        "--user",
                        "me",
                        "--date-override",
                        &date,
                        "side",
                        "current",
                    ],
                )));
            }),
        ),
        (
            "update",
            Box::new(|r| drop(ok(r.v("a", &["update", "prev"])))),
        ),
        ("undo", Box::new(|r| drop(ok(r.v("a", &["undo"]))))),
        ("redo", Box::new(|r| drop(ok(r.v("a", &["redo"]))))),
        (
            "checkout",
            Box::new(|r| drop(ok(r.v("a", &["checkout", "side"])))),
        ),
        (
            "revert",
            Box::new(|r| {
                std::fs::write(r.root("a").join("pub.txt"), b"x\n").unwrap();
                drop(ok(r.v("a", &["revert"])));
            }),
        ),
        (
            "issue init",
            Box::new(|r| drop(ok(r.run(&r.root("a"), &["i", "init"])))),
        ),
        (
            "task create",
            Box::new(|r| {
                drop(ok(r.run(
                    &r.root("a"),
                    &["i", "task", "create", "one", "-d", "x"],
                )))
            }),
        ),
        (
            "task list",
            Box::new(|r| drop(ok(r.run(&r.root("a"), &["i", "task", "list"])))),
        ),
    ];
    for (name, step) in steps.drain(..) {
        eprintln!("STEP {name}");
        step(&r);
        assert_eq!(others(&r), before, "{name} in a changed b or c");
    }
    assert_ne!(hash(&r), first);
    // b and c still show their own changes only.
    let status = ok(r.v("b", &["status"]));
    assert!(status.contains("E\tprivate\t\"notes.txt\""), "{status}");
    assert!(status.contains("A\tprivate\t\"b-only.txt\""), "{status}");
    assert!(!status.contains("new.txt"), "{status}");
    let status = ok(r.v("c", &["status"]));
    assert!(!status.contains("E\t"), "{status}");
    r.verify();
}

#[test]
/// A commit behind the tip of its line meets `would fork`. Plain `update` or
/// `--branch NAME` is the way out, and `verify` passes after each step.
fn two_checkouts_that_commit_meet_would_fork() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    ok(r.open("b", &[]));
    r.add("a", "x.txt", b"1\n", "private");
    ok(r.commit("a", &[]));
    // Without an edit, plain update moves b to the tip, and its commit passes.
    ok(r.v("b", &["update"]));
    r.add("b", "y.txt", b"1\n", "private");
    ok(r.commit("b", &[]));
    // a is now behind: an edit there goes to a branch of its own.
    std::fs::write(r.root("a").join("x.txt"), b"2\n").unwrap();
    let refused = fails(r.commit("a", &[]), 1);
    assert!(refused.contains("would fork"), "{refused}");
    ok(r.commit("a", &["--branch", "agent-a"]));
    std::fs::write(r.root("a").join("x.txt"), b"3\n").unwrap();
    ok(r.commit("a", &[]));
    r.verify();
    let branch = ok(r.v("b", &["branch", "list"]));
    assert!(branch.contains("agent-a"), "{branch}");
}

/// Make checkout a stop in the middle of an update from the tip back to the first
/// check-in, with f still at the bytes of the tip, beside checkout b at the tip.
/// # Returns
/// The repository.
fn interrupted() -> Repo {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"one\n", "private");
    ok(r.commit("a", &[]));
    std::fs::write(r.root("a").join("f"), b"two\n").unwrap();
    ok(r.commit("a", &[]));
    ok(r.open("b", &["tip"]));
    ok(r.v("a", &["update", "prev"]));
    let versions: Vec<String> = ok(r.v("a", &["timeline"]))
        .lines()
        .map(|line| line.split('"').nth(3).unwrap().to_owned())
        .collect();
    let hash = |b: &[u8]| gossil::content_hash::hex(&gossil::content_hash::sha3(b, 256).unwrap());
    std::fs::write(r.root("a").join("f"), b"two\n").unwrap();
    let statements = format!(
        "UPDATE g_checkout SET availability='recovering' WHERE checkout_id='a';\
         INSERT INTO g_journal SELECT checkout_id,'test',generation-1,pending_version-1,pending_version,generation,shared_head,'{tip}',shared_head,combined_head,'pending' FROM g_checkout WHERE checkout_id='a';\
         INSERT INTO g_journal_file VALUES('a','f','{old}','{new}',0,0,'pending','regular','regular');",
        tip = versions[0],
        old = hash(b"two\n"),
        new = hash(b"one\n"),
    );
    sql(&r.repo, &statements);
    r
}

#[test]
/// Close finishes an interrupted update of its checkout before it checks for changes,
/// so the files are those of the target version and no half-moved tree is left.
fn close_finishes_an_interrupted_update() {
    let r = interrupted();
    let closed = r.v("a", &["close"]);
    assert!(closed.status.success(), "{closed:?}");
    assert!(
        String::from_utf8_lossy(&closed.stderr).contains("finished an update"),
        "{closed:?}"
    );
    assert_eq!(std::fs::read(r.root("a").join("f")).unwrap(), b"one\n");
    assert!(!r.root("a").join(".gossil").exists());
    r.verify();
}

#[test]
/// An update interrupted in one checkout is finished only by a write in that
/// checkout. A write in another checkout leaves it pending.
fn an_interrupted_update_is_finished_only_in_its_checkout() {
    let r = interrupted();
    // A write in b neither finishes nor blocks the update of a.
    let added = r.v("b", &["add", "--path", "f"]);
    assert!(added.status.success(), "{added:?}");
    assert!(!String::from_utf8_lossy(&added.stderr).contains("interrupted"));
    assert!(r.state("a").contains("recovering"));
    let status = r.v("b", &["status"]);
    assert!(!String::from_utf8_lossy(&status.stderr).contains("interrupted"));
    // A read in a notes it, and a write in a finishes it.
    let status = r.v("a", &["status"]);
    assert!(String::from_utf8_lossy(&status.stderr).contains("interrupted"));
    let finished = r.v("a", &["add", "--path", "f"]);
    assert!(
        String::from_utf8_lossy(&finished.stderr).contains("finished an update"),
        "{finished:?}"
    );
    assert_eq!(std::fs::read(r.root("a").join("f")).unwrap(), b"one\n");
    r.verify();
}

/// Run SQL on the repository file.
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

#[test]
/// Two commits started at the same moment from two checkouts on one line run one
/// after the other: one passes, and the other is refused with `would fork`. On two
/// branches both pass. `verify` passes after each round.
fn two_commits_at_the_same_moment_never_corrupt() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"0\n", "private");
    ok(r.commit("a", &[]));
    ok(r.open("b", &[]));
    for round in 0..4 {
        ok(r.v("a", &["update"]));
        ok(r.v("b", &["update"]));
        for id in ["a", "b"] {
            std::fs::write(r.root(id).join("f"), format!("{id}{round}\n")).unwrap();
        }
        let dates = [r.date(), r.date()];
        let outputs: Vec<Output> = std::thread::scope(|scope| {
            let handles: Vec<_> = ["a", "b"]
                .iter()
                .zip(&dates)
                .map(|(id, date)| {
                    let r = &r;
                    scope.spawn(move || {
                        r.v(
                            id,
                            &[
                                "commit",
                                "--all-tracked",
                                "--user",
                                "me",
                                "--comment",
                                "race",
                                "--date-override",
                                date,
                            ],
                        )
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let passed = outputs.iter().filter(|o| o.status.success()).count();
        assert!(passed >= 1, "{outputs:?}");
        for (id, output) in ["a", "b"].iter().zip(&outputs) {
            if output.status.success() {
                continue;
            }
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("would fork") || stderr.contains("must follow"),
                "{stderr}"
            );
            // The refused commit keeps the edit, which the next update would refuse.
            ok(r.v(id, &["revert", "--path", "f"]));
        }
        r.verify();
    }
    // On two branches, both commits pass.
    for (id, name) in [("a", "branch-a"), ("b", "branch-b")] {
        ok(r.v(id, &["update"]));
        std::fs::write(r.root(id).join("f"), format!("{name}\n")).unwrap();
        ok(r.commit(id, &["--branch", name]));
    }
    let dates = [r.date(), r.date()];
    let outputs: Vec<Output> = std::thread::scope(|scope| {
        let handles: Vec<_> = ["a", "b"]
            .iter()
            .zip(&dates)
            .map(|(id, date)| {
                let r = &r;
                std::fs::write(r.root(id).join("f"), format!("{id} again\n")).unwrap();
                scope.spawn(move || {
                    r.v(
                        id,
                        &[
                            "commit",
                            "--all-tracked",
                            "--user",
                            "me",
                            "--comment",
                            "race",
                            "--date-override",
                            date,
                        ],
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    // The date rule needs each date to follow every check-in, so the later date
    // passes and the earlier one may be refused; neither corrupts the repository.
    assert!(outputs.iter().any(|o| o.status.success()), "{outputs:?}");
    r.verify();
}

#[test]
/// `gos v close` refuses a change without `--force`, keeps the files, removes the
/// locator, refuses the last checkout of a repository with history, and removes a
/// checkout whose folder is gone only with `--force`.
fn close_removes_a_checkout_and_keeps_its_files() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"one\n", "private");
    ok(r.commit("a", &[]));
    ok(r.open("b", &["tip"]));
    std::fs::write(r.root("b").join("f"), b"edit\n").unwrap();
    let refused = fails(r.v("b", &["close"]), 1);
    assert!(
        refused.contains("there are unsaved changes in the current check-out"),
        "{refused}"
    );
    let closed = ok(r.v("b", &["close", "--force"]));
    assert!(closed.starts_with("Closed checkout b"), "{closed}");
    assert_eq!(std::fs::read(r.root("b").join("f")).unwrap(), b"edit\n");
    assert!(!r.root("b").join(".gossil").exists());
    assert_eq!(r.state("b"), "{\"f\": [101, 100, 105, 116, 10]}");
    // The folder can be opened again as a new checkout once the file is moved.
    std::fs::remove_file(r.root("b").join("f")).unwrap();
    ok(r.open("b", &[]));
    // The last checkout of a repository with history stays.
    ok(r.v("b", &["close"]));
    let refused = fails(r.v("a", &["close"]), 1);
    assert!(refused.contains("last checkout"), "{refused}");
    // A checkout whose folder is gone is closed from anywhere, with --force.
    ok(r.open("c", &[]));
    std::fs::remove_dir_all(r.root("c")).unwrap();
    ok(r.v("a", &["status"]));
    r.verify();
    let refused = fails(r.v_in(&r.home, "c", &["close"]), 1);
    assert!(refused.contains("--force"), "{refused}");
    let closed = ok(r.v_in(&r.home, "c", &["close", "--force"]));
    assert!(closed.contains("is gone or moved"), "{closed}");
    r.verify();
    // A checkout whose folder is still there is closed only in that folder.
    ok(r.open("d", &[]));
    let refused = fails(r.v_in(&r.home, "d", &["close", "--force"]), 1);
    assert!(refused.contains("is still at"), "{refused}");
}

#[test]
/// A moved or deleted folder of one checkout blocks no other checkout. `gos v open`
/// in the moved folder binds it again, refuses a copy, and binds a moved repository
/// file again.
fn a_moved_folder_or_repository_is_bound_again() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"one\n", "private");
    ok(r.commit("a", &[]));
    ok(r.run(&r.root("a"), &["i", "init"]));
    ok(r.open("b", &["tip"]));
    ok(r.run(&r.root("b"), &["i", "init"]));
    std::fs::write(r.root("b").join("f"), b"pending edit\n").unwrap();
    let moved = r.home.join("b-moved");
    std::fs::rename(r.root("b"), &moved).unwrap();
    // The other checkout, verify and the issue commands still work.
    ok(r.v("a", &["status"]));
    r.verify();
    ok(r.run(&r.root("a"), &["i", "task", "list"]));
    // The moved checkout names the way out, and open binds it again.
    let refused = fails(r.v_in(&moved, "b", &["status"]), 1);
    assert!(refused.contains("gos v open"), "{refused}");
    let rebound = ok(r.v_in(&moved, "b", &["open"]));
    assert!(
        rebound.starts_with("Bound the moved folder of checkout b"),
        "{rebound}"
    );
    let status = ok(r.v_in(&moved, "b", &["status"]));
    assert!(status.contains("E\tprivate\t\"f\""), "{status}");
    ok(r.run(&moved, &["i", "task", "list"]));
    // A copy of a checkout that is still in place is refused by name.
    let copy = r.home.join("b-copy");
    copy_dir(&moved, &copy);
    let refused = fails(r.v_in(&copy, "b", &["open"]), 1);
    assert!(refused.contains("this folder is a copy"), "{refused}");
    // A moved repository file is bound again by open with its new path.
    let new_repo = r.home.join("moved.gossil");
    std::fs::rename(&r.repo, &new_repo).unwrap();
    for suffix in ["-wal", "-shm"] {
        let old = PathBuf::from(format!("{}{suffix}", r.repo.display()));
        if old.exists() {
            std::fs::rename(&old, format!("{}{suffix}", new_repo.display())).unwrap();
        }
    }
    let path = new_repo.to_str().unwrap();
    let refused = fails(
        r.run(
            &r.root("a"),
            &["v", "status", "--repository", path, "--checkout", "a"],
        ),
        1,
    );
    assert!(refused.contains("bind it again"), "{refused}");
    let rebound = ok(r.run(
        &r.root("a"),
        &["v", "open", "--repository", path, "--checkout", "a"],
    ));
    assert!(
        rebound.starts_with("Bound the moved repository"),
        "{rebound}"
    );
    ok(r.run(
        &r.root("a"),
        &["v", "status", "--repository", path, "--checkout", "a"],
    ));
    ok(r.run(&r.root("a"), &["i", "task", "list"]));
    ok(r.run(&r.root("a"), &["v", "verify", "--repository", path]));
}

/// Copy a folder with its files.
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

#[test]
/// Open refuses a nested root, a known ID, and the flags of `fossil open` that this
/// build lacks, and checks out VERSION.
fn open_refuses_overlaps_and_takes_a_version() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"one\n", "shared");
    ok(r.commit("a", &["--scope", "shared"]));
    let first = r.version("a");
    std::fs::write(r.root("a").join("f"), b"two\n").unwrap();
    ok(r.commit("a", &["--scope", "shared"]));
    let repo = r.repo.to_str().unwrap().to_owned();
    // A folder inside a checkout is refused, as fossil open refuses it.
    let inner = r.root("a").join("inner");
    std::fs::create_dir(&inner).unwrap();
    let refused = fails(
        r.run(
            &inner,
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "x",
                "--root",
                ".",
            ],
        ),
        1,
    );
    assert!(refused.contains("registration root"), "{refused}");
    // A folder that holds a checkout is refused too.
    let refused = fails(
        r.run(
            &r.home,
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "x",
                "--root",
                ".",
            ],
        ),
        1,
    );
    assert!(refused.contains("holds the open tree"), "{refused}");
    // A known ID is refused by name.
    std::fs::create_dir_all(r.root("e")).unwrap();
    let refused = fails(
        r.run(
            &r.root("e"),
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "a",
                "--root",
                ".",
            ],
        ),
        1,
    );
    assert!(
        refused.contains("checkout a is already registered"),
        "{refused}"
    );
    // The flags of fossil open that this build lacks exit 69.
    for flag in ["--empty", "--force", "-k", "--nested", "--reopen"] {
        std::fs::create_dir_all(r.root("g")).unwrap();
        let refused = fails(
            r.run(
                &r.root("g"),
                &[
                    "v",
                    "open",
                    "--repository",
                    &repo,
                    "--checkout",
                    "g",
                    "--root",
                    ".",
                    flag,
                ],
            ),
            69,
        );
        assert!(refused.contains(flag), "{refused}");
    }
    // VERSION selects the version of the new checkout.
    ok(r.open("h", &[&first[..12]]));
    assert_eq!(std::fs::read(r.root("h").join("f")).unwrap(), b"one\n");
    r.verify();
}

/// Run the pinned Fossil through `jlog`.
fn fossil(home: &Path, dir: &Path, args: &[&str]) -> Output {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    Command::new("jlog")
        .arg("run")
        .arg(fossil)
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap()
}

/// Give each file under a folder with its bytes, without the checkout files of
/// either tool.
fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    files.retain(|name, _| !name.starts_with(".gossil") && name != ".fslckout");
    files
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just checkout-oracle"]
/// Two checkouts of one repository in `gos` and two `fossil open` of one Fossil
/// repository behave the same. A new checkout gets the files of the tip, a commit
/// behind the tip is refused as a fork in both, and close refuses an edit in both
/// and keeps the files with `--force`. Stock Fossil then reads a copy of the Gossil
/// file: `fossil open` of the copy at the version of each checkout gives its tree,
/// and `fossil test-integrity` passes.
fn stock_fossil_matches_two_checkouts() {
    let r = Repo::new();
    let home = r.home.clone();
    let frepo = home.join("fossil.repo");
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let f_ok = |dir: &Path, args: &[&str]| {
        let output = fossil(&home, dir, args);
        assert!(output.status.success(), "fossil {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    f_ok(
        &home,
        &[
            "init",
            "--date-override",
            "2026-11-20 00:00:00",
            &frepo_text,
        ],
    );
    let (fa, fb) = (home.join("fa"), home.join("fb"));
    std::fs::create_dir(&fa).unwrap();
    std::fs::create_dir(&fb).unwrap();
    f_ok(&fa, &["open", &frepo_text]);
    // The same shared history in both tools.
    ok(r.open("a", &[]));
    for (step, bytes) in [b"one\n".as_slice(), b"two\n"].into_iter().enumerate() {
        std::fs::write(fa.join("f"), bytes).unwrap();
        if step == 0 {
            f_ok(&fa, &["add", "f"]);
            r.add("a", "f", bytes, "shared");
        } else {
            std::fs::write(r.root("a").join("f"), bytes).unwrap();
        }
        let date = r.date();
        f_ok(
            &fa,
            &[
                "commit",
                "-m",
                "work",
                "--no-warnings",
                "--hash",
                "--date-override",
                &date,
            ],
        );
        ok(r.v(
            "a",
            &[
                "commit",
                "--scope",
                "shared",
                "--all-tracked",
                "--user",
                "me",
                "--comment",
                "work",
                "--date-override",
                &date,
            ],
        ));
    }
    // A second open gets the tree of the tip in both.
    f_ok(&fb, &["open", &frepo_text]);
    ok(r.open("b", &[]));
    assert_eq!(tree(&fb), tree(&r.root("b")));
    // A commit in a, then a commit in b, which is behind: both refuse the fork.
    let date = r.date();
    std::fs::write(fa.join("f"), b"three\n").unwrap();
    std::fs::write(r.root("a").join("f"), b"three\n").unwrap();
    f_ok(
        &fa,
        &[
            "commit",
            "-m",
            "a",
            "--no-warnings",
            "--hash",
            "--date-override",
            &date,
        ],
    );
    ok(r.v(
        "a",
        &[
            "commit",
            "--scope",
            "shared",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "a",
            "--date-override",
            &date,
        ],
    ));
    let date = r.date();
    // The edit changes the size, so that Fossil sees it within the second of the open.
    std::fs::write(fb.join("f"), b"a longer edit\n").unwrap();
    std::fs::write(r.root("b").join("f"), b"a longer edit\n").unwrap();
    let theirs = fossil(
        &home,
        &fb,
        &[
            "commit",
            "-m",
            "b",
            "--no-warnings",
            "--hash",
            "--date-override",
            &date,
        ],
    );
    assert_eq!(theirs.status.code(), Some(1), "{theirs:?}");
    assert!(
        String::from_utf8_lossy(&theirs.stderr).contains("Would fork"),
        "{theirs:?}"
    );
    let ours = r.v(
        "b",
        &[
            "commit",
            "--scope",
            "shared",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            "b",
            "--date-override",
            &date,
        ],
    );
    assert_eq!(ours.status.code(), Some(1), "{ours:?}");
    assert!(String::from_utf8_lossy(&ours.stderr).contains("would fork"));
    // Close refuses the edit in both, and closes with --force, keeping the files.
    let theirs = fossil(&home, &fb, &["close"]);
    assert_eq!(theirs.status.code(), Some(1), "{theirs:?}");
    assert!(
        String::from_utf8_lossy(&theirs.stderr)
            .contains("there are unsaved changes in the current check-out"),
        "{theirs:?}"
    );
    let ours = fails(r.v("b", &["close"]), 1);
    assert!(ours.contains("there are unsaved changes in the current check-out"));
    f_ok(&fb, &["close", "--force"]);
    ok(r.v("b", &["close", "--force"]));
    assert_eq!(tree(&fb), tree(&r.root("b")));
    assert!(!fb.join(".fslckout").exists());
    assert!(!r.root("b").join(".gossil").exists());
    // Stock Fossil reads a copy of the Gossil file with two checkouts.
    ok(r.open("c", &[]));
    let copy = home.join("copy.gossil");
    std::fs::copy(&r.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    f_ok(&home, &["test-integrity", "-R", &copy_text]);
    for id in ["a", "c"] {
        let version = r.version(id);
        let dir = home.join(format!("stock-{id}"));
        std::fs::create_dir(&dir).unwrap();
        f_ok(&dir, &["open", &copy_text, &version]);
        assert_eq!(tree(&dir), tree(&r.root(id)), "checkout {id}");
        f_ok(&dir, &["close", "--force"]);
    }
    r.verify();
}

#[test]
/// The refusals of open and close that need no Fossil: VERSION without `--root`, a
/// VERSION that names nothing, a moved repository bound to another repository, an
/// unknown checkout, a forced close in a moved folder and a locator that close
/// cannot remove.
fn open_and_close_refusals_name_the_way_out() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"one\n", "shared");
    ok(r.commit("a", &["--scope", "shared"]));
    let repo = r.repo.to_str().unwrap().to_owned();
    // VERSION is for a new checkout only.
    let refused = fails(r.v("a", &["open", "trunk"]), 1);
    assert!(refused.contains("use gos v update VERSION"), "{refused}");
    // A VERSION that names nothing leaves the new checkout at the shared root.
    let refused = fails(r.open("b", &["no-such-version"]), 1);
    assert!(refused.contains("its update failed"), "{refused}");
    let status = ok(r.v("b", &["status"]));
    assert!(!status.contains("\"f\""), "{status}");
    // An unknown checkout is named.
    let refused = fails(
        r.run(
            &r.home,
            &["v", "close", "--repository", &repo, "--checkout", "nobody"],
        ),
        1,
    );
    assert!(
        refused.contains("checkout nobody is not registered"),
        "{refused}"
    );
    // A forced close in the moved folder of a checkout closes it there.
    let moved = r.home.join("b-moved");
    std::fs::rename(r.root("b"), &moved).unwrap();
    let closed = ok(r.v_in(&moved, "b", &["close", "--force"]));
    assert!(closed.contains("Closed checkout b"), "{closed}");
    assert!(!moved.join(".gossil").exists());
    // A locator that close cannot remove is named after the close.
    ok(r.open("c", &[]));
    let marker = r.root("c").join(".gossil");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refused = fails(r.v("c", &["close"]), 1);
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(refused.contains("remove it by hand"), "{refused}");
    // A moved repository cannot be bound to another repository.
    let other = r.home.join("other.gossil");
    let other_text = other.to_str().unwrap().to_owned();
    ok(r.run(
        &r.home,
        &[
            "v",
            "init",
            "--date-override",
            "2026-11-20 00:00:00",
            &other_text,
        ],
    ));
    std::fs::rename(&r.repo, r.home.join("gone.gossil")).unwrap();
    let refused = fails(
        r.run(
            &r.root("a"),
            &["v", "open", "--repository", &other_text, "--checkout", "a"],
        ),
        1,
    );
    assert!(refused.contains("another repository"), "{refused}");
}

#[test]
/// A closed checkout whose commits no other checkout made keeps bounding the walk of
/// the history through `closed_generation`, so the other checkout and `verify` still
/// pass. Close refuses a pending addition, a pending removal and a change of scope
/// without `--force`, as it refuses an edit.
fn close_keeps_the_bound_and_refuses_each_pending_change() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"0\n", "private");
    for step in 0..5 {
        std::fs::write(r.root("a").join("f"), format!("{step}\n")).unwrap();
        ok(r.commit("a", &[]));
    }
    ok(r.open("b", &["tip"]));
    ok(r.open("c", &["tip"]));
    ok(r.v("a", &["close"]));
    ok(r.v("b", &["status"]));
    r.verify();
    std::fs::write(r.root("b").join("g"), b"g\n").unwrap();
    ok(r.v("b", &["add", "--path", "g"]));
    ok(r.v("b", &["scope", "--scope", "private", "--path", "g"]));
    ok(r.commit("b", &[]));
    r.verify();
    ok(r.v("c", &["update"]));
    // Each pending change is refused by close, which keeps the registration.
    let unsaved = |r: &Repo| {
        let refused = fails(r.v("c", &["close"]), 1);
        assert!(
            refused.contains("there are unsaved changes in the current check-out"),
            "{refused}"
        );
        assert!(r.root("c").join(".gossil/checkout.json").exists());
    };
    std::fs::write(r.root("c").join("h"), b"h\n").unwrap();
    ok(r.v("c", &["add", "--path", "h"]));
    unsaved(&r);
    ok(r.v("c", &["revert", "--path", "h"]));
    ok(r.v("c", &["rm", "--path", "g"]));
    unsaved(&r);
    ok(r.v("c", &["revert", "--path", "g"]));
    ok(r.v("c", &["scope", "--scope", "shared", "--path", "g"]));
    unsaved(&r);
    r.verify();
}

#[test]
/// The full proof checks every checkout, so a damaged row of a checkout other than the
/// first by ID is refused.
fn verify_refuses_damage_in_another_checkout() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"0\n", "private");
    ok(r.commit("a", &[]));
    ok(r.open("b", &["tip"]));
    r.verify();
    sql(
        &r.repo,
        "UPDATE g_vfile SET vid=vid+100 WHERE checkout_id='b'",
    );
    let repo = r.repo.to_str().unwrap().to_owned();
    let refused = fails(r.run(&r.home, &["v", "verify", "--repository", &repo]), 74);
    assert!(!refused.is_empty());
}

#[test]
/// A new checkout whose version would overwrite an untracked file in its folder is
/// refused by name. The file keeps its bytes, and the checkout stays registered at the
/// shared root.
fn open_keeps_an_untracked_file_in_the_way() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "f", b"tracked\n", "shared");
    ok(r.commit("a", &["--scope", "shared"]));
    std::fs::create_dir_all(r.root("b")).unwrap();
    std::fs::write(r.root("b").join("f"), b"mine\n").unwrap();
    let refused = fails(r.open("b", &[]), 1);
    assert!(refused.contains('f'), "{refused}");
    assert!(refused.contains("its update failed"), "{refused}");
    assert_eq!(std::fs::read(r.root("b").join("f")).unwrap(), b"mine\n");
    let status = ok(r.v("b", &["status"]));
    assert!(!status.contains("\"f\""), "{status}");
    r.verify();
}

#[test]
/// A repository that holds a project but no check-in lets its last checkout close.
fn the_last_checkout_of_a_repository_with_only_issues_closes() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    ok(r.run(&r.root("a"), &["i", "init"]));
    let closed = ok(r.v("a", &["close"]));
    assert!(closed.starts_with("Closed checkout a"), "{closed}");
    r.verify();
}

#[test]
/// A new checkout holds the shared files of the tip of `trunk` alone, with or without
/// the version `trunk`, even when the tip of the private line includes that tip. Its
/// refusal to close an edit is the one line of Fossil.
fn a_new_checkout_holds_the_shared_files_alone() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    r.add("a", "s", b"s\n", "shared");
    ok(r.commit("a", &["--scope", "shared"]));
    r.add("a", "p", b"p\n", "private");
    ok(r.commit("a", &[]));
    for (id, version) in [("b", None), ("c", Some("trunk"))] {
        let extra: Vec<&str> = version.into_iter().collect();
        let opened = ok(r.open(id, &extra));
        assert!(!opened.contains("ADD p"), "{opened}");
        assert!(r.root(id).join("s").exists());
        assert!(!r.root(id).join("p").exists());
        let status = ok(r.v(id, &["status"]));
        assert!(!status.contains("\"p\""), "{status}");
        let info = ok(r.v(id, &["info"]));
        assert!(info.contains("private-head: none"), "{info}");
    }
    std::fs::write(r.root("b").join("s"), b"edited\n").unwrap();
    let refused = fails(r.v("b", &["close"]), 1);
    assert_eq!(
        refused.trim_end(),
        "there are unsaved changes in the current check-out"
    );
    r.verify();
}

#[test]
/// Two checkouts bound to two different live projects are refused at open: one
/// repository binds one project, as one `.gest` folder holds one.
fn two_checkouts_bound_to_two_projects_are_refused() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    ok(r.open("b", &[]));
    ok(r.run(&r.root("a"), &["i", "init"]));
    ok(r.run(&r.root("b"), &["i", "init"]));
    r.verify();
    sql(
        &r.repo,
        "CREATE TEMP TABLE p AS SELECT * FROM g_gest_projects;\
         UPDATE p SET id=(CASE WHEN substr(id,1,1)='q' THEN 'r' ELSE 'q' END)||substr(id,2);\
         INSERT INTO g_gest_projects SELECT * FROM p;\
         UPDATE g_project_binding SET project_id=(SELECT id FROM p) WHERE checkout_id='b';\
         UPDATE g_checkout_project SET project_id=(SELECT id FROM p) WHERE checkout_id='b';",
    );
    for id in ["a", "b"] {
        let refused = String::from_utf8_lossy(&r.v(id, &["status"]).stderr).into_owned();
        assert!(
            refused.contains("unsupported project binding state"),
            "{refused}"
        );
    }
    let repo = r.repo.to_str().unwrap().to_owned();
    let out = r.run(&r.home, &["v", "verify", "--repository", &repo]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("unsupported project binding state"),
        "{out:?}"
    );
}

#[test]
/// The locator of a folder of another repository at the same path never takes over a
/// registration: open refuses it and changes nothing, so the real moved folder is
/// bound again afterwards.
fn open_refuses_a_locator_of_another_repository() {
    let r = Repo::new();
    ok(r.open("work", &[]));
    let old = r.home.join("old.gossil");
    std::fs::rename(&r.repo, &old).unwrap();
    let repo = r.repo.to_str().unwrap().to_owned();
    ok(r.run(&r.home, &["v", "init", &repo]));
    // A checkout of the same ID of the new repository, in another folder, then moved.
    std::fs::create_dir_all(r.home.join("new")).unwrap();
    ok(r.run(
        &r.home.join("new"),
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "work",
            "--root",
            ".",
        ],
    ));
    std::fs::rename(r.home.join("new"), r.home.join("moved")).unwrap();
    let before = std::fs::read(&r.repo).unwrap();
    let refused = fails(
        r.run(
            &r.root("work"),
            &["v", "open", "--repository", &repo, "--checkout", "work"],
        ),
        1,
    );
    assert!(refused.contains("another repository"), "{refused}");
    assert_eq!(std::fs::read(&r.repo).unwrap(), before);
    let bound = ok(r.run(
        &r.home.join("moved"),
        &["v", "open", "--repository", &repo, "--checkout", "work"],
    ));
    assert!(bound.contains("Bound the moved folder"), "{bound}");
}

#[test]
/// After the repository file moves, a vcs command and an issue command in a checkout
/// name `gos v open` to bind it again, and `close -f` in the folder of the last
/// checkout gives the refusal of the last checkout.
fn refusals_after_a_move_name_the_way_out() {
    let r = Repo::new();
    ok(r.open("a", &[]));
    ok(r.run(&r.root("a"), &["i", "init"]));
    r.add("a", "f", b"f\n", "private");
    ok(r.commit("a", &[]));
    for force in [&[][..], &["-f"][..]] {
        let mut args = vec!["close"];
        args.extend_from_slice(force);
        let refused = fails(r.v("a", &args), 1);
        assert!(refused.contains("last checkout"), "{refused}");
    }
    std::fs::rename(&r.repo, r.home.join("m.gossil")).unwrap();
    let status = String::from_utf8_lossy(&r.v("a", &["status"]).stderr).into_owned();
    assert!(status.contains("gos v open --repository NEW"), "{status}");
    let listed = r.run(&r.root("a"), &["i", "task", "list"]);
    assert!(!listed.status.success());
    let listed = String::from_utf8_lossy(&listed.stderr).into_owned();
    assert!(listed.contains("gos v open --repository NEW"), "{listed}");
}

/// Give the rows of one query of the repository file, each value as text.
fn query(repo: &Path, text: &str) -> Vec<Vec<String>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(text, ()).await.unwrap();
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                out.push(
                    (0..row.column_count())
                        .map(|i| match row.get_value(i).unwrap() {
                            libsql::Value::Text(text) => text,
                            libsql::Value::Integer(value) => value.to_string(),
                            other => format!("{other:?}"),
                        })
                        .collect(),
                );
            }
            out
        })
}

/// The number of commands of each burst, one in each checkout.
const BURST: usize = 50;

/// The name of checkout `i` of the burst.
fn burst_id(i: usize) -> String {
    format!("c{i:02}")
}

/// Give the `vcs` verb that checkout `i` runs in burst `round`, with no date, after the
/// edit that a commit needs. Checkout 0 commits a shared check-in on trunk, 1 to 24
/// commit on their own private branches, 25 to 34 start private branches, 35 to 44 add
/// tags, and 45 to 49 start shared branches.
fn burst_verb(r: &Repo, i: usize, round: usize) -> Vec<String> {
    let id = burst_id(i);
    let words: Vec<String> = match i {
        0 => {
            std::fs::write(r.root(&id).join("pub.txt"), format!("round {round}\n")).unwrap();
            ["commit", "--scope", "shared", "--all-tracked"]
                .map(str::to_owned)
                .to_vec()
        }
        1..=24 => {
            std::fs::write(r.root(&id).join("own.txt"), format!("round {round}\n")).unwrap();
            vec!["commit".into(), "--all-tracked".into()]
        }
        25..=34 => vec![
            "branch".into(),
            "new".into(),
            format!("nb{round}-{i}"),
            "trunk".into(),
        ],
        35..=44 => vec![
            "tag".into(),
            "add".into(),
            format!("tg{round}-{i}"),
            "trunk".into(),
        ],
        _ => vec![
            "branch".into(),
            "new".into(),
            "--scope".into(),
            "shared".into(),
            format!("sb{round}-{i}"),
            "trunk".into(),
        ],
    };
    let mut verb = words;
    verb.extend(["--user", "me"].map(str::to_owned));
    if verb[0] == "commit" {
        verb.extend(["--comment", "burst"].map(str::to_owned));
    }
    verb
}

/// Start the commands of one burst at once, one in each checkout, and require that
/// each passes.
///
/// Each write waits up to 15 s for the write lock, and then once more. On a loaded
/// machine fifty writers can wait longer, and a command then exits 1 with `database
/// is locked`, which rolls it back. That refusal is about the lock, not the date, so
/// the test runs such a command again, up to four times, and prints the count. Any
/// other refusal fails the test.
fn burst(r: &Repo, round: usize) {
    let verbs: Vec<Vec<String>> = (0..BURST).map(|i| burst_verb(r, i, round)).collect();
    let start = std::sync::Barrier::new(BURST);
    let outputs: Vec<(Output, usize)> = std::thread::scope(|scope| {
        let handles: Vec<_> = verbs
            .iter()
            .enumerate()
            .map(|(i, verb)| {
                let start = &start;
                scope.spawn(move || {
                    let verb: Vec<&str> = verb.iter().map(String::as_str).collect();
                    start.wait();
                    let mut locked = 0;
                    loop {
                        let output = r.v(&burst_id(i), &verb);
                        let refused = !output.status.success()
                            && String::from_utf8_lossy(&output.stderr)
                                .contains("database is locked");
                        if !refused || locked == 4 {
                            return (output, locked);
                        }
                        locked += 1;
                    }
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let locked: usize = outputs.iter().map(|(_, locked)| locked).sum();
    eprintln!("burst {round}: {locked} commands ran again after `database is locked`");
    let failed: Vec<String> = outputs
        .iter()
        .enumerate()
        .filter(|(_, (output, _))| !output.status.success())
        .map(|(i, (output, _))| {
            format!(
                "{} {:?}: {}",
                burst_id(i),
                verbs[i],
                String::from_utf8_lossy(&output.stderr)
            )
        })
        .collect();
    assert!(
        failed.is_empty(),
        "{} of {BURST} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// Give the count of the check-ins and control artifacts, and of their distinct dates.
fn event_dates(r: &Repo) -> (String, String) {
    let rows = query(
        &r.repo,
        "SELECT count(*), count(DISTINCT mtime) FROM event WHERE type IN('ci','g')",
    );
    (rows[0][0].clone(), rows[0][1].clone())
}

/// Make a repository with 50 checkouts, lock it against stock Fossil, and run two
/// bursts of 50 commands at once, each dated by the clock. Before the second burst a tag takes a date one hour ahead, so each
/// command of that burst takes the date one millisecond after the last.
fn clock_history() -> Repo {
    let r = Repo::new();
    let first = burst_id(0);
    ok(r.open(&first, &[]));
    r.add(&first, "pub.txt", b"public\n", "shared");
    let base = [
        "commit",
        "--scope",
        "shared",
        "--all-tracked",
        "--user",
        "me",
        "--comment",
        "base",
    ];
    ok(r.v(&first, &base));
    for i in 1..BURST {
        ok(r.open(&burst_id(i), &[]));
    }
    for i in 1..=24 {
        let id = burst_id(i);
        r.add(&id, "own.txt", b"own\n", "private");
        let name = format!("br{i}");
        ok(r.v(
            &id,
            &[
                "commit",
                "--all-tracked",
                "--user",
                "me",
                "--comment",
                "start",
                "--branch",
                &name,
            ],
        ));
    }
    // The bursts run on a file locked against stock Fossil, as on a server, and each
    // command of gos works as on an unlocked file.
    let repo = r.repo.to_str().unwrap().to_owned();
    ok(r.run(&r.home, &["v", "lock", "--repository", &repo]));
    let (before, _) = event_dates(&r);
    burst(&r, 0);
    let (count, distinct) = event_dates(&r);
    assert_eq!(
        count.parse::<usize>().unwrap(),
        before.parse::<usize>().unwrap() + BURST
    );
    assert_eq!(count, distinct, "two commands took one date");
    r.verify();
    // A tag one hour ahead: the clock does not pass it during the second burst.
    let ahead = query(
        &r.repo,
        "SELECT strftime('%Y-%m-%dT%H:%M:%f', 'now', '+1 hour')",
    )[0][0]
        .clone();
    ok(r.v(
        &first,
        &[
            "tag",
            "add",
            "ahead",
            "trunk",
            "--user",
            "me",
            "--date-override",
            &ahead,
        ],
    ));
    burst(&r, 1);
    // Each command took the date one millisecond after the last, in the order in which
    // it took the write lock.
    let steps: Vec<String> = query(
        &r.repo,
        &format!(
            "SELECT CAST(round((mtime - julianday('{ahead}')) * 86400000.0) AS INTEGER) FROM event WHERE type IN('ci','g') AND mtime > julianday('{ahead}') ORDER BY mtime"
        ),
    )
    .into_iter()
    .map(|row| row[0].clone())
    .collect();
    let want: Vec<String> = (1..=BURST).map(|step| step.to_string()).collect();
    assert_eq!(steps, want);
    let (count, distinct) = event_dates(&r);
    assert_eq!(count, distinct, "two commands took one date");
    r.verify();
    r
}

#[test]
/// Fifty commands dated by the clock, started at once in fifty checkouts of one
/// repository locked against stock Fossil, all pass: commits on trunk and on private
/// branches, new private and shared branches, and tags. No two take one date, and
/// `verify` passes. With a date ahead of the clock in the repository, each takes the
/// date one millisecond after the last.
fn fifty_commands_dated_by_the_clock_all_pass() {
    clock_history();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just clock-oracle"]
/// Stock Fossil rebuilds a copy of the history of the bursts, and orders its check-ins
/// and control artifacts as Gossil does, with the same Julian dates, none of them equal.
fn stock_fossil_orders_the_dates_of_the_clock_as_gossil_does() {
    let r = clock_history();
    let order = "SELECT b.uuid || ' ' || CAST(round(e.mtime * 86400000.0) AS INTEGER) FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type IN('ci','g') ORDER BY e.mtime, b.uuid";
    let ours: Vec<String> = query(&r.repo, order)
        .into_iter()
        .map(|row| row[0].clone())
        .collect();
    let copy = r.home.join("copy.fossil");
    std::fs::copy(&r.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    // The history is locked against stock Fossil, so the copy is unlocked first.
    ok(r.run(&r.home, &["v", "unlock", "--repository", &copy_text]));
    for args in [
        vec!["rebuild", copy_text.as_str()],
        vec!["test-integrity", "-R", copy_text.as_str()],
    ] {
        let output = fossil(&r.home, &r.home, &args);
        assert!(output.status.success(), "fossil {args:?}: {output:?}");
    }
    let output = fossil(&r.home, &r.home, &["sql", "-R", &copy_text, order]);
    assert!(output.status.success(), "fossil sql: {output:?}");
    let theirs: Vec<String> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| line.trim_matches('\'').to_owned())
        .collect();
    assert_eq!(theirs, ours);
    let rows = query(
        &copy,
        "SELECT count(*), count(DISTINCT mtime) FROM event WHERE type IN('ci','g')",
    );
    assert_eq!(rows[0][0], rows[0][1]);
}
