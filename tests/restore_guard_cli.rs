//! Check the restore guard through fresh processes.
//!
//! A restore can go back to an older list of path patterns, so a working file that was
//! private can look like code. The restore writes a guard, and while it stands each write
//! of a public artifact is refused before any write: a commit on trunk or a shared branch,
//! its dry run, a shared branch, a shared tag and a close of a shared branch. Private
//! writes go on, and reads print a note. `gos v backup --restore-done` lists the working
//! files to check, and `--yes` clears the guard. A backup keeps the guard, each restore
//! over a SQLite file writes it, and a `gos v open` that binds a working copy to a moved
//! SQLite file writes it too.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The start of the refusal of a public write while the guard stands.
const REFUSAL: &str = "this SQLite file holds a restore guard, so Gossil writes nothing public";

/// A repository with working copies in folders under one fixture home.
struct Repo {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The repository file.
    repo: PathBuf,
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
        };
        let path = made.path();
        ok(made.run(
            &made.home,
            &["v", "init", "--date-override", "2026-11-20 00:00:00", &path],
        ));
        made
    }

    /// The repository path as text.
    fn path(&self) -> String {
        self.repo.to_str().unwrap().to_owned()
    }

    /// The folder of a working copy.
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

    /// Open a new working copy `id` in its own folder, and bind the Gest project to it.
    fn open(&self, id: &str) {
        let root = self.root(id);
        std::fs::create_dir_all(&root).unwrap();
        let repo = self.path();
        ok(self.run(
            &root,
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                id,
                "--root",
                ".",
            ],
        ));
        ok(self.run(&root, &["i", "init"]));
    }

    /// Run one `vcs` verb in the folder of working copy `id`.
    fn v(&self, id: &str, verb: &[&str]) -> Output {
        let mut args = vec!["v"];
        args.extend_from_slice(verb);
        self.run(&self.root(id), &args)
    }

    /// Run `gos v backup --repository REPO` with `extra`.
    fn backup(&self, extra: &[&str]) -> Output {
        let repo = self.path();
        let mut args = vec!["v", "backup", "--repository", &repo];
        args.extend_from_slice(extra);
        self.run(&self.home, &args)
    }

    /// Write a working file of working copy `id`, with its folders.
    fn write(&self, id: &str, path: &str, bytes: &[u8]) {
        let file = self.root(id).join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    /// Give the backup file `name` of the fixture home as text.
    fn file(&self, name: &str) -> String {
        self.home.join(name).to_str().unwrap().to_owned()
    }

    /// Count the public artifacts of the repository: each blob that the table `private`
    /// does not list.
    fn public_artifacts(&self) -> i64 {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let db = libsql::Builder::new_local(&self.repo)
                .build()
                .await
                .unwrap();
            let connection = db.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT count(*) FROM blob WHERE rid NOT IN (SELECT rid FROM private)",
                    (),
                )
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            row.get::<i64>(0).unwrap()
        })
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

/// Require a refusal of a public write with exit 1, and give standard error.
fn refused(output: Output) -> String {
    assert_eq!(
        output.status.code(),
        Some(1),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains(REFUSAL), "{stderr}");
    stderr
}

/// Make a repository with working copy `a`, one public commit of `a.txt` on trunk and a
/// backup `b1` of that state.
fn backed_up() -> Repo {
    let r = Repo::new();
    r.open("a");
    r.write("a", "a.txt", b"one\n");
    ok(r.v("a", &["add", "--path", "a.txt"]));
    ok(r.v("a", &["commit", "-m", "one"]));
    ok(r.backup(&[&r.file("b1")]));
    r
}

#[test]
/// The leak of the task: after the backup, a new pattern makes `code2/secret` private, and
/// a commit records it in a private check-in of the compartment. The restore brings back
/// the old list, so `gos v add` takes the working file as code. Each public write is then
/// refused before any write, the check names the working file, and only `--yes` clears
/// the guard.
fn a_restore_to_older_patterns_keeps_a_private_working_file_off_every_public_branch() {
    let r = backed_up();
    let repo = r.path();
    ok(r.v(
        "a",
        &["compartment", "edit", "agent", "--add-path", "code2/*"],
    ));
    r.write("a", "code2/secret", b"SECRET\n");
    ok(r.v("a", &["add", "--path", "code2/secret"]));
    ok(r.v("a", &["commit", "-m", "private"]));
    let text = ok(r.backup(&["--restore", &r.file("b1")]));
    assert!(
        text.contains("So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository"),
        "{text}"
    );
    assert!(!text.contains("gos v add for each file"), "{text}");
    // A read goes on, and prints the note with the command to run.
    let status = r.v("a", &["status"]);
    assert!(status.status.success());
    let note = String::from_utf8_lossy(&status.stderr);
    assert!(
        note.contains(&format!(
            "NOTE: a restore went back to an older copy of this repository, and so to an older list of path patterns. A working file that was private may now look like code. Until you check, Gossil writes nothing public. Run gos v backup --repository '{repo}' --restore-done"
        )),
        "{note}"
    );
    // Add reads no byte, so it stays allowed, and tracks the working file as code.
    ok(r.v("a", &["add", "--path", "code2/secret"]));
    let public = r.public_artifacts();
    refused(r.v("a", &["commit", "-m", "leak"]));
    refused(r.v("a", &["commit", "-m", "leak", "--dry-run"]));
    refused(r.v(
        "a",
        &[
            "commit", "-m", "leak", "--branch", "rel", "--scope", "shared",
        ],
    ));
    refused(r.v("a", &["branch", "new", "--scope", "shared", "rel", "trunk"]));
    refused(r.v("a", &["tag", "add", "--scope", "shared", "v1", "trunk"]));
    assert_eq!(r.public_artifacts(), public);
    // The check lists the working file, says how to keep it private, and keeps the guard.
    let check = ok(r.backup(&["--restore-done"]));
    let root = r.root("a");
    let root = root.to_str().unwrap();
    assert!(
        check.contains(&format!(
            "  'code2/secret', a pending add of the code: cd '{root}' && gos v rm --path 'code2/secret', then cd '{root}' && gos v compartment edit 'agent' --add-path 'code2/secret'\n"
        )),
        "{check}"
    );
    assert!(check.contains("Working files to check: 1. "), "{check}");
    assert!(
        check.ends_with("--restore-done --yes to clear it\n"),
        "{check}"
    );
    refused(r.v("a", &["commit", "-m", "leak"]));
    // The user keeps the working file private, then clears the guard.
    ok(r.v("a", &["rm", "--path", "code2/secret"]));
    ok(r.v(
        "a",
        &["compartment", "edit", "agent", "--add-path", "code2/*"],
    ));
    let cleared = ok(r.backup(&["--restore-done", "--yes"]));
    assert!(
        cleared.contains("each working file is claimed by a pattern or recorded as code"),
        "{cleared}"
    );
    assert!(
        cleared.ends_with(
            "Cleared the restore guard. Gossil writes public check-ins, branches and tags again\n"
        ),
        "{cleared}"
    );
    let status = r.v("a", &["status"]);
    assert!(!String::from_utf8_lossy(&status.stderr).contains("NOTE"));
    ok(r.v("a", &["add", "--path", "code2/secret"]));
    let text = ok(r.v("a", &["commit", "-m", "private again"]));
    assert!(
        text.contains("private check-in of the compartment agent"),
        "{text}"
    );
    assert_eq!(r.public_artifacts(), public);
    assert_eq!(
        ok(r.backup(&["--restore-done"])),
        "This repository holds no restore guard, so there is nothing to clear\n"
    );
}

#[test]
/// Private writes go on while the guard stands: a commit that records only the working
/// files of a compartment from a public head, a commit that starts a private branch, a
/// private tag, a private branch and a capture. `gos v verify` admits the guard.
fn private_writes_go_on_while_the_guard_stands() {
    let r = backed_up();
    ok(r.backup(&["--restore", &r.file("b1")]));
    let public = r.public_artifacts();
    r.write("a", ".agents/notes.md", b"private\n");
    ok(r.v("a", &["add", "--path", ".agents/notes.md"]));
    let text = ok(r.v("a", &["commit", "-m", "notes"]));
    assert!(
        text.contains("private check-in of the compartment agent"),
        "{text}"
    );
    ok(r.v("a", &["tag", "add", "mine", "trunk"]));
    ok(r.v("a", &["branch", "new", "side", "trunk"]));
    let outside = r.home.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("log.txt"), b"log\n").unwrap();
    ok(r.v(
        "a",
        &[
            "capture",
            "--from",
            outside.to_str().unwrap(),
            "--as",
            "logs",
        ],
    ));
    r.write("a", "a.txt", b"two\n");
    ok(r.v("a", &["commit", "-m", "two", "--branch", "feature"]));
    assert_eq!(r.public_artifacts(), public);
    let verify = r.run(&r.home, &["v", "verify", "--repository", &r.path()]);
    assert!(verify.status.success());
    assert!(String::from_utf8_lossy(&verify.stderr).contains("NOTE: a restore went back"));
}

#[test]
/// A backup keeps the guard, and each restore over a SQLite file writes it, also a
/// restore of a guarded backup and a second restore. A restore to a missing SQLite file
/// writes it too. A clear on a SQLite file with no guard says so.
fn the_guard_holds_through_a_backup_and_each_restore() {
    let r = backed_up();
    ok(r.backup(&["--restore", &r.file("b1")]));
    ok(r.backup(&[&r.file("guarded")]));
    ok(r.backup(&["--restore-done", "--yes"]));
    let note = |r: &Repo| String::from_utf8_lossy(&r.v("a", &["status"]).stderr).into_owned();
    assert!(!note(&r).contains("NOTE: a restore"));
    for backup in ["guarded", "b1", "b1"] {
        ok(r.backup(&["--restore", &r.file(backup)]));
        assert!(note(&r).contains("NOTE: a restore"), "{backup}");
        ok(r.backup(&["--restore-done", "--yes"]));
    }
    // A restore to a missing file of a backup that registers a working copy.
    std::fs::remove_file(&r.repo).unwrap();
    let text = ok(r.backup(&["--restore", &r.file("b1")]));
    assert!(text.contains("holds a restore guard"), "{text}");
    assert!(note(&r).contains("NOTE: a restore"));
    ok(r.backup(&["--restore-done", "--yes"]));
    assert_eq!(
        ok(r.backup(&["--restore-done", "--yes"])),
        "This repository holds no restore guard, so there is nothing to clear\n"
    );
}

/// Make a repository whose backup `b0` has no working copy. Then a working copy `a`
/// records `secret/key.txt` in a private check-in of the compartment `secretc`, whose
/// pattern the backup lacks.
fn secret_after_an_empty_backup() -> Repo {
    let r = Repo::new();
    ok(r.backup(&[&r.file("b0")]));
    r.open("a");
    ok(r.v(
        "a",
        &["compartment", "new", "secretc", "--path", "secret/*"],
    ));
    r.write("a", "secret/key.txt", b"TOPSECRET\n");
    ok(r.v("a", &["add", "--path", "secret/key.txt"]));
    ok(r.v("a", &["commit", "-m", "private"]));
    r
}

/// Open working copy `a` again in its folder as a new registration, add the secret and
/// require that the commit is refused with no new public artifact.
fn reopen_and_try_the_leak(r: &Repo) {
    std::fs::rename(r.root("a").join(".gossil"), r.home.join("old-gossil")).unwrap();
    let repo = r.path();
    ok(r.run(
        &r.root("a"),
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
    ));
    ok(r.v("a", &["add", "--path", "secret/key.txt"]));
    let public = r.public_artifacts();
    refused(r.v("a", &["commit", "-m", "leak"]));
    assert_eq!(r.public_artifacts(), public);
}

#[test]
/// A restore to a missing SQLite file of a backup with no working copy writes the guard,
/// because the folders of the working copies of the old SQLite file still hold their
/// working files.
fn a_restore_to_a_missing_file_writes_the_guard() {
    let r = secret_after_an_empty_backup();
    std::fs::remove_file(&r.repo).unwrap();
    let text = ok(r.backup(&["--restore", &r.file("b0")]));
    assert!(text.contains("holds a restore guard"), "{text}");
    reopen_and_try_the_leak(&r);
}

#[test]
/// A backup holds the guard, so a backup put in place of the repository by
/// `gos v backup --overwrite`, by a backup to the missing path, or by a plain copy, writes
/// nothing public.
fn a_backup_put_back_in_any_way_writes_nothing_public() {
    for way in ["overwrite", "missing", "copy"] {
        let r = secret_after_an_empty_backup();
        let backup = r.file("b0");
        let repo = r.path();
        match way {
            "overwrite" => {
                ok(r.run(
                    &r.home,
                    &["v", "backup", "--repository", &backup, "--overwrite", &repo],
                ));
            }
            "missing" => {
                std::fs::remove_file(&r.repo).unwrap();
                ok(r.run(&r.home, &["v", "backup", "--repository", &backup, &repo]));
            }
            _ => {
                for suffix in ["-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{repo}{suffix}"));
                }
                std::fs::copy(&backup, &r.repo).unwrap();
            }
        }
        let note = String::from_utf8_lossy(
            &r.run(&r.home, &["v", "verify", "--repository", &repo])
                .stderr,
        )
        .into_owned();
        assert!(
            note.contains("NOTE: this SQLite file is a copy that gos v backup made"),
            "{way}: {note}"
        );
        reopen_and_try_the_leak(&r);
    }
}

#[test]
/// The check lists a working file that is not tracked, a dot file, a pending add of the
/// code and a row of the code that rm marked, claimed or not. It leaves out a recorded
/// working file of the code, a working file that a pattern claims, and a working file of
/// a compartment. It names a working copy whose folder is gone and one over a Git
/// worktree.
fn the_check_lists_each_working_file_to_check() {
    let r = backed_up();
    r.write("a", "b.txt", b"b\n");
    r.write("a", ".agents/claimed.md", b"r\n");
    ok(r.v("a", &["add", "--path", "b.txt"]));
    ok(r.v("a", &["commit", "-m", "two"]));
    r.write("a", "c.txt", b"c\n");
    r.write("a", "n/s.txt", b"s\n");
    ok(r.v("a", &["add", "--path", "c.txt", "--path", "n/s.txt"]));
    ok(r.v("a", &["commit", "-m", "three"]));
    ok(r.v("a", &["rm", "--path", "c.txt", "--path", "n/s.txt"]));
    // A row of the code that rm marked is listed even when a pattern claims its path,
    // because an add would clear the mark and keep the path as code.
    ok(r.v("a", &["compartment", "edit", "agent", "--add-path", "n/*"]));
    r.write("a", "new.txt", b"n\n");
    r.write("a", ".env", b"KEY\n");
    r.write("a", "pending.txt", b"p\n");
    // A symbolic link is no working file that add takes, so the list leaves it out.
    std::os::unix::fs::symlink("a.txt", r.root("a").join("link")).unwrap();
    ok(r.v("a", &["add", "--path", "pending.txt"]));
    r.open("b");
    r.open("g");
    std::fs::create_dir(r.root("g").join(".git")).unwrap();
    ok(r.backup(&[&r.file("b2")]));
    ok(r.backup(&["--restore", &r.file("b2")]));
    std::fs::rename(r.root("b"), r.home.join("moved")).unwrap();
    let check = ok(r.backup(&["--restore-done"]));
    for line in [
        "  '.env', not tracked: ",
        "  'new.txt', not tracked: ",
        "  'pending.txt', a pending add of the code: ",
        "  'c.txt', marked by gos v rm: ",
        "  'n/s.txt', marked by gos v rm: ",
        "Working copy b at ",
        ": Gossil cannot read its folder (",
        "Working copy g at ",
        ": Git holds its code",
        "Working files to check: 5. ",
    ] {
        assert!(check.contains(line), "{line}\n{check}");
    }
    for left_out in ["'a.txt'", "'b.txt'", ".agents/claimed.md", "'link'"] {
        assert!(!check.contains(left_out), "{left_out}\n{check}");
    }
    // A folder that the walk cannot read makes the working copy one to check by hand.
    use std::os::unix::fs::PermissionsExt;
    let locked = r.root("a").join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    let check = ok(r.backup(&["--restore-done"]));
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        check.contains(
            "Gossil cannot read its folder (checkout filesystem syscall failed at \"locked\")"
        ),
        "{check}"
    );
}

#[test]
/// A `gos v open` that binds a working copy to a moved SQLite file writes the guard,
/// because Gossil cannot tell it from an older copy. The note and the check say so.
fn a_bind_to_a_moved_repository_writes_the_guard() {
    let r = backed_up();
    let moved = r.home.join("moved.gossil");
    std::fs::rename(&r.repo, &moved).unwrap();
    let moved = moved.to_str().unwrap();
    let text = ok(r.v("a", &["open", "--repository", moved, "--checkout", "a"]));
    assert!(text.contains("Bound the moved repository"), "{text}");
    r.write("a", "a.txt", b"two\n");
    let stderr = refused(r.v("a", &["commit", "-m", "two"]));
    assert!(
        stderr.contains(
            "NOTE: gos v open bound a folder that already held working files to this repository"
        ),
        "{stderr}"
    );
    let check = ok(r.run(
        &r.home,
        &[
            "v",
            "backup",
            "--repository",
            moved,
            "--restore-done",
            "--yes",
        ],
    ));
    assert!(
        check.starts_with("This repository holds a restore guard: gos v open bound a folder that already held working files"),
        "{check}"
    );
    ok(r.v("a", &["commit", "-m", "two"]));
}

#[test]
/// While the guard stands, a close and a reopen of a shared branch are refused, because
/// each writes a public control artifact, and a private branch closes.
fn a_shared_branch_neither_closes_nor_reopens_while_the_guard_stands() {
    let r = backed_up();
    ok(r.v("a", &["branch", "new", "--scope", "shared", "rel", "trunk"]));
    ok(r.v("a", &["branch", "new", "side", "trunk"]));
    ok(r.backup(&[&r.file("b2")]));
    ok(r.backup(&["--restore", &r.file("b2")]));
    let public = r.public_artifacts();
    refused(r.v("a", &["branch", "close", "rel"]));
    ok(r.v("a", &["branch", "close", "side"]));
    assert_eq!(r.public_artifacts(), public);
    ok(r.backup(&["--restore-done", "--yes"]));
    ok(r.v("a", &["branch", "close", "rel"]));
    ok(r.backup(&[&r.file("b3")]));
    ok(r.backup(&["--restore", &r.file("b3")]));
    let public = r.public_artifacts();
    refused(r.v("a", &["branch", "reopen", "rel"]));
    assert_eq!(r.public_artifacts(), public);
}

#[test]
/// A `gos v open` without `--root` that builds the lost locator of a folder again binds
/// the folder to the SQLite file that it names, which can be an older copy that
/// `gos v backup` did not make. So it writes the guard, while the repository stays in its
/// place.
fn a_bind_that_builds_a_lost_locator_writes_the_guard() {
    let r = backed_up();
    let copy = r.home.join("copy.gossil");
    assert!(!r.home.join("repo.gossil-wal").exists());
    std::fs::copy(&r.repo, &copy).unwrap();
    ok(r.v(
        "a",
        &["compartment", "edit", "agent", "--add-path", "code2/*"],
    ));
    r.write("a", "code2/secret", b"SECRET\n");
    ok(r.v("a", &["add", "--path", "code2/secret"]));
    ok(r.v("a", &["commit", "-m", "private"]));
    std::fs::rename(r.root("a").join(".gossil"), r.home.join("old-gossil")).unwrap();
    let copy = copy.to_str().unwrap();
    ok(r.v("a", &["open", "--repository", copy, "--checkout", "a"]));
    ok(r.v("a", &["add", "--path", "code2/secret"]));
    let stderr = refused(r.v("a", &["commit", "-m", "leak"]));
    assert!(
        stderr.contains("NOTE: gos v open bound a folder that already held working files"),
        "{stderr}"
    );
}

#[test]
/// The check without `--yes` only reads, so it runs on a SQLite file that the user may
/// only read, and `--yes` refuses that SQLite file.
fn the_check_reads_a_repository_that_the_user_may_only_read() {
    use std::os::unix::fs::PermissionsExt;
    let r = backed_up();
    ok(r.backup(&["--restore", &r.file("b1")]));
    std::fs::set_permissions(&r.repo, std::fs::Permissions::from_mode(0o444)).unwrap();
    let check = ok(r.backup(&["--restore-done"]));
    assert!(check.contains("The guard stands."), "{check}");
    let yes = r.backup(&["--restore-done", "--yes"]);
    assert_eq!(yes.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&yes.stderr).contains("read-only"));
}

/// Say whether the repository holds the restore guard, by the note of `gos v verify`.
fn has_guard(r: &Repo, repo: &str) -> bool {
    String::from_utf8_lossy(
        &r.run(&r.home, &["v", "verify", "--repository", repo])
            .stderr,
    )
    .contains("NOTE: ")
}

/// Open working copy `id` with `--root .` in its folder, as it is, with `repo`.
fn open_root(r: &Repo, id: &str, repo: &str) -> Output {
    let root = r.root(id);
    std::fs::create_dir_all(&root).unwrap();
    r.run(
        &root,
        &[
            "v",
            "open",
            "--repository",
            repo,
            "--checkout",
            id,
            "--root",
            ".",
        ],
    )
}

#[test]
/// Each way of binding a folder to a SQLite file writes the guard when the folder holds
/// something and the SQLite file is not fresh, and only then: a first registration with
/// `--root`, a registration again after a close, and a bind of a moved folder. The first
/// import, a fresh SQLite file that meets a full folder, writes none, and neither does a
/// second working copy in an empty folder.
fn each_bind_of_a_full_folder_to_a_used_file_writes_the_guard() {
    // A fresh SQLite file meets a full folder: no guard.
    let r = Repo::new();
    let repo = r.path();
    r.write("a", "a.txt", b"one\n");
    ok(open_root(&r, "a", &repo));
    assert!(!has_guard(&r, &repo));
    ok(r.v("a", &["add", "--path", "a.txt"]));
    ok(r.v("a", &["commit", "-m", "one"]));
    // A second working copy in an empty folder: no guard.
    ok(open_root(&r, "b", &repo));
    assert!(!has_guard(&r, &repo));
    // A full folder over a Git worktree is no exception, because its `.git` can leave.
    r.write("g", ".git", b"gitdir: /nowhere\n");
    r.write("g", "code.txt", b"code\n");
    ok(open_root(&r, "g", &repo));
    assert!(has_guard(&r, &repo));
    ok(r.backup(&["--restore-done", "--yes"]));
    // A first registration of a full folder with a used SQLite file.
    r.write("c", "notes.txt", b"mine\n");
    ok(open_root(&r, "c", &repo));
    assert!(has_guard(&r, &repo));
    ok(r.backup(&["--restore-done", "--yes"]));
    // An empty folder again after a close.
    ok(r.v("b", &["close"]));
    std::fs::remove_dir_all(r.root("b")).unwrap();
    ok(open_root(&r, "b", &repo));
    assert!(!has_guard(&r, &repo));
    // A registration again after a close, in the full folder.
    ok(r.v("c", &["close"]));
    let _ = std::fs::remove_dir_all(r.root("c").join(".gossil"));
    ok(open_root(&r, "c", &repo));
    assert!(has_guard(&r, &repo));
    ok(r.backup(&["--restore-done", "--yes"]));
    // A bind of a moved folder, which holds its working files.
    std::fs::rename(r.root("a"), r.home.join("a2")).unwrap();
    ok(r.run(
        &r.home.join("a2"),
        &["v", "open", "--repository", &repo, "--checkout", "a"],
    ));
    assert!(has_guard(&r, &repo));
}

#[test]
/// A first registration with `--root` in a folder whose `.gossil` folder is gone, with an
/// older copy that `gos v backup` did not make, writes the guard, so a working file that a
/// pattern of the newer SQLite file kept private is not published.
fn a_first_registration_with_an_older_copy_writes_the_guard() {
    let r = backed_up();
    let copy = r.home.join("copy.gossil");
    assert!(!r.home.join("repo.gossil-wal").exists());
    std::fs::copy(&r.repo, &copy).unwrap();
    // A second working copy, which the copy does not register, keeps a working file
    // private by a pattern that the copy lacks.
    let repo = r.path();
    ok(open_root(&r, "n", &repo));
    ok(r.v(
        "n",
        &["compartment", "edit", "agent", "--add-path", "code2/*"],
    ));
    r.write("n", "code2/secret", b"SECRET\n");
    ok(r.v("n", &["add", "--path", "code2/secret"]));
    ok(r.v("n", &["commit", "-m", "private"]));
    std::fs::remove_dir_all(r.root("n").join(".gossil")).unwrap();
    let copy = copy.to_str().unwrap();
    ok(open_root(&r, "n", copy));
    ok(r.v("n", &["add", "--path", "code2/secret"]));
    let stderr = refused(r.v("n", &["commit", "-m", "leak"]));
    assert!(
        stderr.contains("NOTE: gos v open bound a folder that already held working files"),
        "{stderr}"
    );
}

#[test]
/// A SQLite file with no check-in other than the shared root is still not fresh when it
/// holds the ticket and the compartment of `gos i init`, so a full folder bound to it gets
/// the guard.
fn a_file_with_a_compartment_or_a_ticket_and_no_commit_is_not_fresh() {
    // The project ticket and the compartment of `gos i init`, with no commit. A native
    // compartment needs `gos i init`, so the CLI cannot make one without the other.
    let r = Repo::new();
    let repo = r.path();
    ok(open_root(&r, "a", &repo));
    ok(r.run(&r.root("a"), &["i", "init"]));
    r.write("full", "x.txt", b"x\n");
    ok(open_root(&r, "full", &repo));
    assert!(has_guard(&r, &repo));
}

#[test]
/// With no compartment, the check names the compartment `agent` and says to run
/// `gos i init` first, which makes it. Each printed command then passes, and the next
/// check lists no working file.
fn the_keep_commands_work_in_a_repository_with_no_compartment() {
    let r = Repo::new();
    let repo = r.path();
    ok(open_root(&r, "w", &repo));
    r.write("w", "a.txt", b"a\n");
    ok(r.v("w", &["add", "--path", "a.txt"]));
    ok(r.v("w", &["commit", "-m", "one"]));
    ok(r.backup(&[&r.file("b1")]));
    r.write("w", "p,q r", b"z\n");
    r.write("w", "s.txt", b"s\n");
    ok(r.backup(&["--restore", &r.file("b1")]));
    let check = ok(r.backup(&["--restore-done"]));
    assert!(
        check.contains("no compartment yet, so run gos i init first"),
        "{check}"
    );
    assert!(!check.contains("compartment new"), "{check}");
    ok(r.run(&r.root("w"), &["i", "init"]));
    let commands: Vec<String> = check
        .lines()
        .filter_map(|line| {
            line.split_once(", not tracked: ")
                .map(|(_, command)| command.to_owned())
        })
        .collect();
    assert_eq!(commands.len(), 2, "{check}");
    for command in commands {
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(command.replace("gos ", &format!("{} ", env!("CARGO_BIN_EXE_gos"))))
            .env("HOME", &r.home)
            .env("FOSSIL_HOME", &r.home)
            .output()
            .unwrap();
        ok(output);
    }
    let check = ok(r.backup(&["--restore-done"]));
    assert!(check.contains("Working files to check: 0. "), "{check}");
}
