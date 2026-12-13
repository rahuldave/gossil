//! Check `vcs backup` and its `--restore` through fresh processes.
//!
//! A backup beside a writer of another process must pass `verify`. A restore must
//! give back the repository of the backup with one and with several checkouts, keep
//! the file from before the restore, name each checkout that the backup lacks, and
//! stay valid while another connection holds the write-ahead log. The refusals name
//! the way out. Stock Fossil reads a backup in the ignored test of `just backup-oracle`.
use std::{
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

    /// The folder of a checkout.
    fn root(&self, id: &str) -> PathBuf {
        self.home.join(id)
    }

    /// Run `gos` in a folder, with a clean environment.
    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        self.run_with(env!("CARGO_BIN_EXE_gos"), dir, args)
    }

    /// Run one executable in a folder, with a clean environment.
    fn run_with(&self, binary: &str, dir: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(binary);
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

    /// Open a new checkout `id` in its own folder.
    fn open(&self, id: &str) -> Output {
        let root = self.root(id);
        std::fs::create_dir_all(&root).unwrap();
        let repo = self.path();
        self.run(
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
        )
    }

    /// Run one `vcs` verb in the folder of checkout `id`.
    fn v(&self, id: &str, verb: &[&str]) -> Output {
        let repo = self.path();
        let mut args = vec!["v"];
        args.extend_from_slice(verb);
        args.extend_from_slice(&["--repository", &repo, "--checkout", id]);
        self.run(&self.root(id), &args)
    }

    /// Back up the repository into a file of the fixture home.
    fn backup(&self, name: &str, extra: &[&str]) -> Output {
        let (repo, target) = (self.path(), self.home.join(name));
        let mut args = vec!["v", "backup", "--repository", &repo];
        args.extend_from_slice(extra);
        args.push(target.to_str().unwrap());
        self.run(&self.home, &args)
    }

    /// Restore a backup of the fixture home over the repository.
    fn restore(&self, name: &str) -> Output {
        let (repo, backup) = (self.path(), self.home.join(name));
        self.run(
            &self.home,
            &[
                "v",
                "backup",
                "--repository",
                &repo,
                "--restore",
                backup.to_str().unwrap(),
            ],
        )
    }

    /// Run the full proof of a file, and give its summary.
    fn verify(&self, file: &Path) -> String {
        ok(self.run(
            &self.home,
            &["v", "verify", "--repository", file.to_str().unwrap()],
        ))
    }

    /// Commit the tracked files of checkout `id`.
    fn commit(&self, id: &str) -> Output {
        self.commit_as(id, "work")
    }

    /// Commit the tracked files of checkout `id` with `comment`.
    fn commit_as(&self, id: &str, comment: &str) -> Output {
        self.commit_with(id, comment, &[])
    }

    /// Commit the tracked files of checkout `id` with `comment` and the options `extra`.
    fn commit_with(&self, id: &str, comment: &str, extra: &[&str]) -> Output {
        let second = self
            .second
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let date = format!("2026-12-08T10:{:02}:{:02}", second / 60, second % 60);
        let mut args = vec![
            "commit",
            "--all-tracked",
            "--user",
            "me",
            "--comment",
            comment,
            "--date-override",
            &date,
        ];
        args.extend_from_slice(extra);
        self.v(id, &args)
    }

    /// Write and add a working file in checkout `id`.
    fn add(&self, id: &str, path: &str, bytes: &[u8]) {
        std::fs::write(self.root(id).join(path), bytes).unwrap();
        ok(self.v(id, &["add", "--path", path]));
    }

    /// Give the status lines of checkout `id`, without the legend.
    fn status(&self, id: &str) -> String {
        ok(self.v(id, &["status"]))
            .lines()
            .skip(1)
            .map(|line| format!("{line}\n"))
            .collect()
    }

    /// Give the hash of the version of checkout `id`.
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

/// Require a failure with this status and no output, and give standard error.
fn fails(output: Output, status: i32) -> String {
    assert_eq!(
        output.status.code(),
        Some(status),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    String::from_utf8(output.stderr).unwrap()
}

/// Give the one file of the fixture home whose name starts with `prefix`.
fn one_named(home: &Path, prefix: &str) -> PathBuf {
    let found: Vec<PathBuf> = std::fs::read_dir(home)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with(prefix)
        })
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    found[0].clone()
}

/// Make a repository with checkout `a` and one commit, which starts the private
/// branch `notes`. Each later commit of `a` follows it on that branch.
fn one_commit() -> Repo {
    let r = Repo::new();
    ok(r.open("a"));
    r.add("a", "notes.txt", b"one\n");
    ok(r.commit_with("a", "work", &["--branch", "notes"]));
    r
}

#[test]
/// Each executable and group makes a backup that only the owner may read, that
/// verifies, and whose output warns about private data. With a folder as the target,
/// the backup gets the name of the repository file.
fn each_form_backs_up_a_copy_that_verifies() {
    let r = one_commit();
    let repo = r.path();
    for (index, (binary, group)) in [
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
        (env!("CARGO_BIN_EXE_gossil"), "v"),
        (env!("CARGO_BIN_EXE_gos"), "vcs"),
        (env!("CARGO_BIN_EXE_gos"), "v"),
    ]
    .into_iter()
    .enumerate()
    {
        let target = r.home.join(format!("b{index}.gossil"));
        let text = ok(r.run_with(
            binary,
            &r.home,
            &[
                group,
                "backup",
                "--repository",
                &repo,
                target.to_str().unwrap(),
            ],
        ));
        let size = std::fs::metadata(&target).unwrap().len();
        let id = text.split_whitespace().nth(3).unwrap();
        assert_eq!(
            text,
            format!(
                "Backed up repository {id} to {} ({size} bytes)\nThe backup holds every private file, check-in and task of the repository. Keep it private: never push it, serve it or put it where others can read it.\nThe backup holds a restore guard: a repository restored or copied from it writes nothing public until gos v backup --restore-done --yes clears the guard.\n",
                target.display()
            )
        );
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&target).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(r.verify(&target), r.verify(&r.repo));
    }
    let folder = r.home.join("saved");
    std::fs::create_dir(&folder).unwrap();
    ok(r.run(
        &r.home,
        &[
            "v",
            "backup",
            "--repository",
            &repo,
            folder.to_str().unwrap(),
        ],
    ));
    r.verify(&folder.join("repo.gossil"));
    let help = ok(r.run(&r.home, &["v", "backup", "--help"]));
    assert!(help.starts_with("Usage: gossil vcs backup --repository REPO"));
}

#[test]
/// A backup that exists is kept without `--overwrite`, and replaced with it. A target
/// that names the repository or its log is refused, and so is a folder that cannot be
/// written, which then holds no new file.
fn a_backup_refuses_to_replace_without_overwrite() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let first = std::fs::read(r.home.join("b.gossil")).unwrap();
    std::fs::write(r.root("a").join("notes.txt"), b"two\n").unwrap();
    ok(r.commit("a"));
    let target = r.home.join("b.gossil");
    assert_eq!(
        fails(r.backup("b.gossil", &[]), 1),
        format!(
            "backup \"{}\" already exists; add --overwrite to replace it\n",
            target.display()
        )
    );
    assert_eq!(std::fs::read(&target).unwrap(), first);
    ok(r.backup("b.gossil", &["--overwrite"]));
    assert_ne!(std::fs::read(&target).unwrap(), first);
    assert_eq!(r.verify(&target), r.verify(&r.repo));
    for name in ["repo.gossil", "repo.gossil-wal", "repo.gossil-shm"] {
        let refused = fails(r.backup(name, &["--overwrite"]), 1);
        assert!(
            refused.contains("would replace the repository file"),
            "{refused}"
        );
    }
    use std::os::unix::fs::PermissionsExt;
    let locked = r.home.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let refused = fails(r.backup("locked/b.gossil", &[]), 1);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(refused.starts_with("unable to write backup "), "{refused}");
    assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 0);
    let usage = fails(
        r.run(&r.home, &["v", "backup", "--repository", &r.path()]),
        1,
    );
    assert!(usage.starts_with("Usage: gossil vcs backup"), "{usage}");
}

#[test]
/// Backups taken while another process commits again and again each verify, and each
/// holds a whole number of the commits.
fn a_backup_beside_a_running_writer_verifies() {
    let r = one_commit();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for round in 0..12 {
                std::fs::write(r.root("a").join("notes.txt"), format!("round {round}\n")).unwrap();
                ok(r.commit("a"));
            }
        });
        for index in 0..6 {
            ok(r.backup(&format!("live{index}.gossil"), &[]));
        }
        writer.join().unwrap();
    });
    for index in 0..6 {
        let summary = r.verify(&r.home.join(format!("live{index}.gossil")));
        let count: u32 = summary.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!((1..=13).contains(&count), "{summary}");
    }
    assert_eq!(
        r.verify(&r.repo),
        "verified: 13 check-ins, 0 issues, 15 tables compared\n"
    );
}

#[test]
/// A restore gives back the repository of the backup in each of three checkouts. A
/// checkout keeps its files, and a commit after the backup shows as an edit. A checkout
/// that the backup lacks is named, and opens again after its `.gossil` folder is
/// removed, and a checkout closed after the backup opens and closes again. The file
/// from before the restore keeps the lost commit, and verifies.
fn a_restore_with_several_checkouts() {
    let r = one_commit();
    ok(r.open("b"));
    ok(r.open("d"));
    let before = r.version("a");
    ok(r.backup("b.gossil", &[]));
    ok(r.v("d", &["close"]));
    std::fs::write(r.root("a").join("notes.txt"), b"later\n").unwrap();
    ok(r.commit("a"));
    ok(r.open("c"));
    let after = r.verify(&r.repo);
    let text = ok(r.restore("b.gossil"));
    let kept = one_named(&r.home, "repo.gossil.before-restore-");
    let id = text.split_whitespace().nth(2).unwrap();
    assert_eq!(
        text,
        format!(
            "Restored repository {id} at {repo} from {backup}\n\
             The repository from before the restore is in {kept}; it holds all private data, so remove it once the restore is right\n\
             Checkout c is not in the backup. To use its folder again, remove the .gossil folder in it, then run gos v open --repository {repo} --checkout c --root . there\n\
             Work recorded after the backup is gone from the repository, and each checkout keeps its files. gos v status shows a file changed after the backup as E, and a deleted file as !\n\
             The restore went back to the path patterns of the backup, which can be older than the ones you had. A working file that was private may now look like code, and a commit on trunk or a shared branch would make its bytes public. So the restored repository holds a restore guard: Gossil writes nothing public until you check. Run gos v backup --repository '{repo}' --restore-done to list the working files that no pattern claims now, keep each private one private, then run it again with --yes to clear the guard\n\
             Run gos v verify --repository {repo} to prove the history\n",
            repo = r.repo.display(),
            backup = r.home.join("b.gossil").display(),
            kept = kept.display(),
        )
    );
    assert_eq!(r.verify(&kept), after);
    assert_eq!(
        r.verify(&r.repo),
        "verified: 1 check-ins, 0 issues, 15 tables compared\n"
    );
    assert_eq!(r.version("a"), before);
    assert_eq!(r.status("a"), "E\t\"notes.txt\"\n");
    assert_eq!(r.status("b"), "");
    let refused = fails(r.v("c", &["status"]), 1);
    assert!(
        refused.starts_with("no checkout is registered at"),
        "{refused}"
    );
    std::fs::remove_dir_all(r.root("c").join(".gossil")).unwrap();
    ok(r.open("c"));
    // A checkout closed after the backup is registered again: open it in its folder
    // without --root, then close it there.
    let repo = r.path();
    ok(r.run(
        &r.root("d"),
        &["v", "open", "--repository", &repo, "--checkout", "d"],
    ));
    ok(r.v("d", &["close"]));
    ok(r.commit("a"));
    r.verify(&r.repo);
}

#[test]
/// A restore runs while another connection holds a read of the write-ahead log, and
/// the log stays valid. The reader ends, and the next command sees the restored file.
fn a_restore_beside_an_open_log_keeps_the_file_whole() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    std::fs::write(r.root("a").join("notes.txt"), b"later\n").unwrap();
    ok(r.commit("a"));
    let repo = r.repo.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let held = runtime.block_on(async {
        let database = libsql::Builder::new_local(&repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute("BEGIN", ()).await.unwrap();
        let mut rows = connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap();
        (database, connection)
    });
    let mut wal = repo.as_os_str().to_owned();
    wal.push("-wal");
    assert!(Path::new(&wal).exists());
    ok(r.restore("b.gossil"));
    runtime.block_on(async {
        held.1.execute("COMMIT", ()).await.unwrap();
    });
    drop(held);
    assert_eq!(
        r.verify(&r.repo),
        "verified: 1 check-ins, 0 issues, 15 tables compared\n"
    );
    assert_eq!(r.status("a"), "E\t\"notes.txt\"\n");
}

#[test]
/// A restore shows each file of a lost commit as the restore output says.
///
/// A working file that the lost commit changed shows as an edit, and a working file that
/// it removed and deleted shows as missing. A working file that it added is not tracked,
/// and the restore does not tell the user to add it, because a pattern of the backup may
/// no longer claim it. The edits commit again on the private branch once each working file
/// is added and removed again.
fn a_restore_shows_how_to_record_lost_work_again() {
    let r = one_commit();
    r.add("a", "gone.txt", b"gone\n");
    ok(r.commit("a"));
    ok(r.backup("b.gossil", &[]));
    std::fs::write(r.root("a").join("notes.txt"), b"two\n").unwrap();
    r.add("a", "new.txt", b"new\n");
    ok(r.v("a", &["rm", "--path", "gone.txt"]));
    std::fs::remove_file(r.root("a").join("gone.txt")).unwrap();
    ok(r.commit("a"));
    let text = ok(r.restore("b.gossil"));
    assert!(!text.contains("gos v add for each file"), "{text}");
    assert!(text.contains("holds a restore guard"), "{text}");
    assert_eq!(r.status("a"), "!\t\"gone.txt\"\nE\t\"notes.txt\"\n");
    ok(r.v("a", &["rm", "--path", "gone.txt"]));
    r.add("a", "new.txt", b"new\n");
    ok(r.commit("a"));
    assert_eq!(r.status("a"), "R\t\"new.txt\"\nR\t\"notes.txt\"\n");
    assert!(
        r.verify(&r.repo).contains("3 check-ins"),
        "{}",
        r.verify(&r.repo)
    );
}

#[test]
/// A file that lost its Gossil tables, as after `fossil rebuild`, is refused with the
/// restore command, and the restore makes it usable again. A file that SQLite cannot
/// read, a backup of another repository and the repository itself as the backup are
/// refused, and a missing repository file is made again.
fn a_restore_recovers_lost_tables_and_refuses_the_wrong_file() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        let mut rows = connection
            .query(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name GLOB 'g_*'",
                (),
            )
            .await
            .unwrap();
        let mut drop_all = String::from("PRAGMA foreign_keys=OFF;");
        while let Some(row) = rows.next().await.unwrap() {
            drop_all.push_str(&format!("DROP TABLE {};", row.get::<String>(0).unwrap()));
        }
        connection.execute_batch(&drop_all).await.unwrap();
    });
    assert_eq!(
        fails(r.v("a", &["status"]), 78),
        "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP\n"
    );
    assert_eq!(fails(r.backup("lost.gossil", &[]), 78).lines().count(), 1);
    std::fs::copy(&r.repo, r.home.join("lost-copy.gossil")).unwrap();
    ok(r.restore("b.gossil"));
    assert_eq!(r.status("a"), "R\t\"notes.txt\"\n");

    // Each refusal changes no byte of the repository and keeps no copy of it.
    let kept = |home: &Path| {
        std::fs::read_dir(home)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("repo.gossil.before-restore-")
            })
            .count()
    };
    let (image, copies) = (std::fs::read(&r.repo).unwrap(), kept(&r.home));
    let unchanged = |r: &Repo| {
        assert_eq!(std::fs::read(&r.repo).unwrap(), image);
        assert_eq!(kept(&r.home), copies);
    };
    assert_eq!(
        fails(r.restore("lost-copy.gossil"), 78),
        "this repository has lost its Gossil tables (was `fossil rebuild` run on it?); restore a backup with gos v backup --repository REPO --restore BACKUP\n"
    );
    unchanged(&r);
    let refused = fails(r.restore("repo.gossil"), 1);
    assert!(
        refused.starts_with("the backup is the repository file"),
        "{refused}"
    );
    unchanged(&r);
    let other = r.home.join("other.gossil");
    ok(r.run(&r.home, &["v", "init", other.to_str().unwrap()]));
    let refused = fails(r.restore("other.gossil"), 1);
    assert!(
        refused.starts_with("the backup is of repository"),
        "{refused}"
    );
    unchanged(&r);

    std::fs::rename(&r.repo, r.home.join("aside.gossil")).unwrap();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut leftover = r.repo.as_os_str().to_owned();
        leftover.push(suffix);
        std::fs::write(&leftover, b"stale").unwrap();
        let refused = fails(r.restore("b.gossil"), 1);
        assert!(
            refused.contains(&format!("{suffix} of the old file is still there")),
            "{refused}"
        );
        assert!(!r.repo.exists());
        std::fs::remove_file(&leftover).unwrap();
    }
    std::fs::write(&r.repo, b"not a database").unwrap();
    let refused = fails(r.restore("b.gossil"), 1);
    assert!(
        refused.starts_with("SQLite cannot read the repository file"),
        "{refused}"
    );
    std::fs::remove_file(&r.repo).unwrap();
    let text = ok(r.restore("b.gossil"));
    assert!(!text.contains("before the restore"), "{text}");
    assert_eq!(r.status("a"), "R\t\"notes.txt\"\n");
    r.verify(&r.repo);
}

#[test]
/// A backup refuses a target with the log of an old SQLite file beside it, which
/// SQLite would apply to the new file. A restore over a corrupt repository changes no
/// byte, and refuses with the advice to move the file aside. After the move, the
/// restore works.
fn a_backup_and_a_restore_refuse_a_damaged_file() {
    let r = one_commit();
    for (suffix, overwrite) in [
        ("-wal", false),
        ("-wal", true),
        ("-journal", false),
        ("-journal", true),
    ] {
        let target = r.home.join("t.gossil");
        let log = r.home.join(format!("t.gossil{suffix}"));
        std::fs::write(&log, b"old frames").unwrap();
        if overwrite {
            std::fs::write(&target, b"old backup").unwrap();
        }
        let extra: &[&str] = if overwrite { &["--overwrite"] } else { &[] };
        let refused = fails(r.backup("t.gossil", extra), 1);
        assert_eq!(
            refused,
            format!(
                "backup \"{}\" has the log {} of a SQLite file beside it, which SQLite would apply to the backup; name another file\n",
                target.display(),
                log.display()
            )
        );
        assert_eq!(std::fs::read(&log).unwrap(), b"old frames");
        if overwrite {
            assert_eq!(std::fs::read(&target).unwrap(), b"old backup");
        } else {
            assert!(!target.exists());
        }
        std::fs::remove_file(&log).unwrap();
        let _ = std::fs::remove_file(&target);
    }

    ok(r.backup("b.gossil", &[]));
    let mut image = std::fs::read(&r.repo).unwrap();
    let page = usize::from(u16::from_be_bytes([image[16], image[17]]));
    image[page..page + 64].fill(0xa5);
    std::fs::write(&r.repo, &image).unwrap();
    let refused = fails(r.restore("b.gossil"), 1);
    assert!(
        refused.starts_with(&format!(
            "unable to keep a copy of the repository file {} before the restore (",
            r.repo.display()
        )) && refused.ends_with(
            "); move it aside with each of its -wal, -shm and -journal files, then restore again\n"
        ),
        "{refused}"
    );
    assert_eq!(std::fs::read(&r.repo).unwrap(), image);
    let left: Vec<_> = std::fs::read_dir(&r.home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains("before-restore"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    std::fs::rename(&r.repo, r.home.join("damaged.gossil")).unwrap();

    // A restore refuses a file that has the project code but no Gossil table and no
    // private artifact, as a stock clone has, so the file never takes the private data.
    let clone = r.home.join("clone.gossil");
    std::fs::copy(r.home.join("b.gossil"), &clone).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&clone).build().await.unwrap();
        let connection = database.connect().unwrap();
        let mut rows = connection
            .query(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name GLOB 'g_*'",
                (),
            )
            .await
            .unwrap();
        let mut drop_all = String::from("PRAGMA foreign_keys=OFF;DELETE FROM private;");
        while let Some(row) = rows.next().await.unwrap() {
            drop_all.push_str(&format!("DROP TABLE {};", row.get::<String>(0).unwrap()));
        }
        connection.execute_batch(&drop_all).await.unwrap();
    });
    let image = std::fs::read(&clone).unwrap();
    let out = r.run(
        &r.home,
        &[
            "v",
            "backup",
            "--repository",
            clone.to_str().unwrap(),
            "--restore",
            r.home.join("b.gossil").to_str().unwrap(),
        ],
    );
    assert_eq!(
        fails(out, 1),
        format!(
            "{} has no Gossil table and no private artifact, so it may be a stock Fossil clone, which must not receive private data; if it is the repository, move it aside with each of its -wal, -shm and -journal files, then restore again\n",
            clone.canonicalize().unwrap().display()
        )
    );
    assert_eq!(std::fs::read(&clone).unwrap(), image);
    ok(r.restore("b.gossil"));
    assert_eq!(r.status("a"), "R\t\"notes.txt\"\n");
}

#[test]
/// A commit of another process during a restore is never lost. The copy from before
/// the restore and the restore hold one write lock, so each commit that succeeds is in
/// that copy, or comes after the restore and is in the repository.
fn a_commit_beside_a_restore_is_kept() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let done = std::sync::atomic::AtomicBool::new(false);
    let committed = std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            let mut committed = Vec::new();
            let mut round = 0;
            while !done.load(std::sync::atomic::Ordering::SeqCst) && round < 40 {
                round += 1;
                std::fs::write(r.root("a").join("notes.txt"), format!("round {round}\n")).unwrap();
                let comment = format!("round {round}");
                if r.commit_as("a", &comment).status.success() {
                    committed.push(comment);
                }
            }
            committed
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        ok(r.restore("b.gossil"));
        std::thread::sleep(std::time::Duration::from_millis(300));
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        writer.join().unwrap()
    });
    assert!(!committed.is_empty());
    let comments = |file: &Path| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let database = libsql::Builder::new_local(file).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query("SELECT comment FROM event WHERE type='ci'", ())
                .await
                .unwrap();
            let mut found = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                found.push(row.get::<String>(0).unwrap());
            }
            found
        })
    };
    let kept = comments(&one_named(&r.home, "repo.gossil.before-restore-"));
    let restored = comments(&r.repo);
    for comment in &committed {
        assert!(
            kept.contains(comment) || restored.contains(comment),
            "{comment} is lost: {committed:?} {kept:?} {restored:?}"
        );
    }
}

#[test]
/// A restore waits for the write transaction of another process, and then restores.
/// A restore into a repository of another page size refuses, keeps no copy, and
/// changes nothing.
fn a_restore_waits_for_a_writer_and_refuses_another_page_size() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let (held, release) = std::sync::mpsc::channel();
    let repo = r.repo.clone();
    let holder = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let database = libsql::Builder::new_local(&repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch("BEGIN IMMEDIATE").await.unwrap();
            held.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(1500));
            connection.execute_batch("COMMIT").await.unwrap();
        });
    });
    release.recv().unwrap();
    let text = ok(r.restore("b.gossil"));
    holder.join().unwrap();
    assert!(text.starts_with("Restored repository "), "{text}");

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .execute_batch("PRAGMA journal_mode=DELETE; PRAGMA page_size=8192; VACUUM;")
            .await
            .unwrap();
    });
    let image = std::fs::read(&r.repo).unwrap();
    // The count also shows that the restore removes its copy of the backup after it fails.
    let copies = std::fs::read_dir(&r.home).unwrap().count();
    assert_eq!(r.restore("b.gossil").status.code(), Some(1));
    assert_eq!(std::fs::read(&r.repo).unwrap().len(), image.len());
    assert_eq!(std::fs::read_dir(&r.home).unwrap().count(), copies);
    r.verify(&r.repo);
}

#[test]
/// A commit that is still only in the WAL file is in the backup and in the copy that a
/// restore keeps. Another connection keeps the log open, so the commit stays in the WAL file.
fn a_commit_in_the_log_reaches_the_backup_and_the_kept_copy() {
    let r = one_commit();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let comments = |file: &Path| {
        runtime.block_on(async {
            let database = libsql::Builder::new_local(file).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query("SELECT comment FROM event WHERE type='ci'", ())
                .await
                .unwrap();
            let mut found = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                found.push(row.get::<String>(0).unwrap());
            }
            found
        })
    };
    let reader = runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        (database, connection)
    });
    let mut log = r.repo.as_os_str().to_owned();
    log.push("-wal");
    std::fs::write(r.root("a").join("notes.txt"), b"logged\n").unwrap();
    ok(r.commit_as("a", "logged"));
    assert!(std::fs::metadata(&log).unwrap().len() > 0);
    ok(r.backup("b.gossil", &[]));
    assert!(comments(&r.home.join("b.gossil")).contains(&"logged".to_owned()));
    std::fs::write(r.root("a").join("notes.txt"), b"later\n").unwrap();
    ok(r.commit_as("a", "later"));
    assert!(std::fs::metadata(&log).unwrap().len() > 0);
    ok(r.restore("b.gossil"));
    drop(reader);
    let kept = comments(&one_named(&r.home, "repo.gossil.before-restore-"));
    assert!(kept.contains(&"later".to_owned()), "{kept:?}");
    assert!(!comments(&r.repo).contains(&"later".to_owned()));
}

#[test]
/// A repository file that the process may only read backs up with the commit in its
/// log, as a read command reads it. The log and its index stay beside the file, and
/// the backup is the only new file.
fn a_read_only_repository_backs_up_the_commit_in_its_log() {
    use std::os::unix::fs::PermissionsExt;
    let r = one_commit();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    // A reader keeps the log and its index after the commit.
    let reader = runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .query("SELECT count(*) FROM blob", ())
            .await
            .unwrap();
        (database, connection)
    });
    std::fs::write(r.root("a").join("notes.txt"), b"logged\n").unwrap();
    ok(r.commit_as("a", "logged"));
    let mut log = r.repo.as_os_str().to_owned();
    log.push("-wal");
    assert!(std::fs::metadata(&log).unwrap().len() > 0);
    std::fs::set_permissions(&r.repo, std::fs::Permissions::from_mode(0o444)).unwrap();
    let before: Vec<_> = std::fs::read_dir(&r.home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    ok(r.backup("b.gossil", &[]));
    let after = std::fs::read_dir(&r.home).unwrap().count();
    assert_eq!(after, before.len() + 1);
    let found = runtime.block_on(async {
        let backup = r.home.join("b.gossil");
        let database = libsql::Builder::new_local(&backup).build().await.unwrap();
        let connection = database.connect().unwrap();
        let mut rows = connection
            .query("SELECT comment FROM event WHERE type='ci'", ())
            .await
            .unwrap();
        let mut found = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            found.push(row.get::<String>(0).unwrap());
        }
        found
    });
    drop(reader);
    std::fs::set_permissions(&r.repo, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(found.contains(&"logged".to_owned()), "{found:?}");
}

#[test]
/// A backup with `--overwrite` refuses a repository that holds stock artifacts that
/// `gos v verify` refuses, so it keeps the last good backup. A backup to a new file
/// still works.
fn an_overwrite_keeps_the_good_backup_after_a_refused_arrival() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let good = std::fs::read(r.home.join("b.gossil")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .execute_batch(
                "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(1,julianday('now'),NULL,'x');
                 INSERT INTO blob(rcvid,size,uuid,content) VALUES((SELECT max(rcvid) FROM rcvfrom),5,'3a8fbf1c616bb9aa9877624476b4469a704a226e8ecaf919f92d15ed8c311375',x'6a756e6b0a');",
            )
            .await
            .unwrap();
    });
    let refused = fails(r.backup("b.gossil", &["--overwrite"]), 1);
    assert!(
        refused.starts_with("gos v verify refuses the repository ("),
        "{refused}"
    );
    assert!(
        refused
            .ends_with("--overwrite would replace a backup with this file, so name another file\n")
    );
    assert_eq!(std::fs::read(r.home.join("b.gossil")).unwrap(), good);
    r.verify(&r.home.join("b.gossil"));
    ok(r.backup("later.gossil", &[]));
}

#[test]
/// A backup with `--overwrite` keeps the good backup when an edit of a row adds no
/// artifact, such as a new comment of a check-in, and `gos v verify` refuses the edit.
fn an_overwrite_keeps_the_good_backup_after_an_edit_with_no_artifact() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let good = std::fs::read(r.home.join("b.gossil")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(&r.repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection
            .execute_batch("UPDATE event SET comment='edited' WHERE type='ci';")
            .await
            .unwrap();
    });
    let refused = fails(r.backup("b.gossil", &["--overwrite"]), 1);
    assert!(
        refused.starts_with("gos v verify refuses the repository ("),
        "{refused}"
    );
    assert_eq!(std::fs::read(r.home.join("b.gossil")).unwrap(), good);
    ok(r.backup("later.gossil", &[]));
}

#[test]
/// A restore that meets a lock on the repository for longer than the busy timeout
/// runs once more, as each command does, and never tells the user to move the live
/// repository aside.
fn a_restore_runs_again_after_a_held_lock() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let (held, release) = std::sync::mpsc::channel();
    let repo = r.repo.clone();
    let holder = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            let database = libsql::Builder::new_local(&repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute_batch(
                    "PRAGMA locking_mode=EXCLUSIVE; BEGIN EXCLUSIVE; SELECT count(*) FROM config;",
                )
                .await
                .unwrap();
            held.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(17));
            connection.execute_batch("COMMIT").await.unwrap();
        });
    });
    release.recv().unwrap();
    let out = r.restore("b.gossil");
    holder.join().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(!stderr.contains("move it aside"), "{stderr}");
    let text = ok(out);
    assert!(text.starts_with("Restored repository "), "{text}");
    assert_eq!(r.status("a"), "R\t\"notes.txt\"\n");
}

#[test]
/// A checkout refuses a backup at another path while its repository file is there.
/// When the repository file is gone, `gos v open` without `--root` binds the checkout
/// to the backup, as it binds a moved repository file.
fn a_checkout_binds_to_a_backup_only_after_its_file_is_gone() {
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let backup = r.home.join("b.gossil");
    let open = |path: &Path| {
        r.run(
            &r.root("a"),
            &[
                "v",
                "open",
                "--repository",
                path.to_str().unwrap(),
                "--checkout",
                "a",
            ],
        )
    };
    let refused = fails(open(&backup), 1);
    assert!(
        refused.starts_with("explicit repository conflicts with checkout locator"),
        "{refused}"
    );
    std::fs::rename(&r.repo, r.home.join("lost.gossil")).unwrap();
    let bound = ok(open(&backup));
    assert!(
        bound.starts_with("Bound the moved repository of checkout a again"),
        "{bound}"
    );
    let status = ok(r.run(
        &r.root("a"),
        &[
            "v",
            "status",
            "--repository",
            backup.to_str().unwrap(),
            "--checkout",
            "a",
        ],
    ));
    assert!(status.ends_with("R\t\"notes.txt\"\n"), "{status}");
}

#[test]
/// A backup keeps the lock against stock Fossil of `gos v lock`. A restore keeps the
/// lock state of the repository, and says so when it differs from the backup. A restore
/// to a missing repository file takes the state of the backup and prints it. No copy of
/// the backup stays in the folder.
fn a_restore_keeps_the_lock_of_the_repository() {
    let r = one_commit();
    let repo = r.path();
    let set = |verb: &str, file: &Path| {
        ok(r.run(
            &r.home,
            &["v", verb, "--repository", file.to_str().unwrap()],
        ))
    };
    let is_locked = |file: &Path| {
        set("lock", file).contains("is already locked against stock Fossil; nothing changed")
    };
    let is_unlocked = |file: &Path| set("unlock", file).contains("is not locked; nothing changed");
    set("lock", &r.repo);
    ok(r.backup("locked.gossil", &[]));
    assert!(is_locked(&r.home.join("locked.gossil")));
    set("unlock", &r.repo);
    ok(r.backup("unlocked.gossil", &[]));
    assert!(is_unlocked(&r.home.join("unlocked.gossil")));
    let names = || -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&r.home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = names();
    // Two restores in one second would give the kept copy the same name.
    let restore = |name: &str| {
        let text = ok(r.restore(name));
        std::fs::remove_file(one_named(&r.home, "repo.gossil.before-restore-")).unwrap();
        assert_eq!(names(), before, "a copy of the backup stays");
        text
    };
    // A commit after the backups, which each restore that changes the copy must drop,
    // so the test sees that the restore wrote the pages of the backup.
    let late = |comment: &str| {
        std::fs::write(r.root("a").join("notes.txt"), comment.as_bytes()).unwrap();
        ok(r.commit_as("a", comment));
        assert!(ok(r.v("a", &["timeline"])).contains(comment));
    };
    let dropped = |comment: &str| {
        assert!(!ok(r.v("a", &["timeline"])).contains(comment), "{comment}");
        r.verify(&r.repo);
    };
    // The repository is unlocked, and the backup is locked.
    late("late-one");
    let text = restore("locked.gossil");
    dropped("late-one");
    assert!(
        text.contains(&format!(
            "The repository stays unlocked against stock Fossil, though the backup is locked. Run gos v lock --repository {repo} to lock it\n"
        )),
        "{text}"
    );
    assert!(is_unlocked(&r.repo));
    // The repository is locked, and the backup is unlocked: a locked server stays locked.
    set("lock", &r.repo);
    late("late-two");
    let text = restore("unlocked.gossil");
    dropped("late-two");
    assert!(
        text.contains(
            "The repository stays locked against stock Fossil, though the backup is not locked\n"
        ),
        "{text}"
    );
    assert!(is_locked(&r.repo));
    // A restore whose backup has the state of the repository says nothing of the lock.
    let text = restore("locked.gossil");
    assert!(!text.contains("stock Fossil"), "{text}");
    assert!(is_locked(&r.repo));
    r.verify(&r.repo);
    // A missing repository file takes the state of the backup, and the restore prints it.
    for (backup, line) in [
        (
            "locked.gossil",
            format!(
                "The restored repository is locked against stock Fossil, as the backup is. Run gos v unlock --repository {repo} to unlock it\n"
            ),
        ),
        (
            "unlocked.gossil",
            format!(
                "The restored repository is not locked against stock Fossil, as the backup is not. On a server, run gos v lock --repository {repo} to lock it\n"
            ),
        ),
    ] {
        let aside = r.home.join("aside");
        std::fs::create_dir_all(&aside).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let mut file = r.repo.as_os_str().to_owned();
            file.push(suffix);
            let _ = std::fs::rename(&file, aside.join(format!("repo{suffix}")));
        }
        let text = ok(r.restore(backup));
        assert!(text.contains(&line), "{text}");
        assert_eq!(is_locked(&r.repo), backup == "locked.gossil");
        std::fs::remove_dir_all(&aside).unwrap();
        let mut left = names();
        left.retain(|name| !name.starts_with("repo.gossil-"));
        let mut expected = before.clone();
        expected.retain(|name| !name.starts_with("repo.gossil-"));
        assert_eq!(left, expected, "a copy of the backup stays");
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just backup-oracle"]
/// Stock Fossil reads a backup of a repository with a check-in on a private branch and
/// one on trunk, and a backup of `gos` has the same size as the `fossil backup` of the
/// same file.
fn stock_fossil_reads_a_backup() {
    let r = one_commit();
    // Back to trunk, which does not hold notes.txt, for a public check-in there.
    ok(r.v("a", &["update", "trunk"]));
    std::fs::write(r.root("a").join("pub.txt"), b"public\n").unwrap();
    ok(r.v("a", &["add", "--path", "pub.txt"]));
    ok(r.commit_as("a", "public"));
    ok(r.backup("b.gossil", &[]));
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let stock = |args: &[&str]| {
        let out = Command::new("jlog")
            .arg("run")
            .arg(&fossil)
            .args(args)
            .current_dir(&r.home)
            .env("HOME", &r.home)
            .env("FOSSIL_HOME", &r.home)
            .env("USER", "tester")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let backup = r.home.join("b.gossil");
    let backup = backup.to_str().unwrap();
    let stock_copy = r.home.join("f.gossil");
    stock(&["backup", "-R", &r.path(), stock_copy.to_str().unwrap()]);
    assert_eq!(
        std::fs::metadata(&stock_copy).unwrap().len(),
        std::fs::metadata(backup).unwrap().len()
    );
    r.verify(&stock_copy);
    let integrity = stock(&["test-integrity", "--parse", "-R", backup]);
    assert!(integrity.contains("0 errors"), "{integrity}");
    let files = stock(&["ls", "-r", "trunk", "-R", backup]);
    assert_eq!(files, "pub.txt\n");

    // A stock clone has the project code of the repository, and a restore refuses it.
    let clone = r.home.join("clone.fossil");
    stock(&[
        "clone",
        &format!("file://{}", r.path()),
        clone.to_str().unwrap(),
    ]);
    let image = std::fs::read(&clone).unwrap();
    let out = r.run(
        &r.home,
        &[
            "v",
            "backup",
            "--repository",
            clone.to_str().unwrap(),
            "--restore",
            backup,
        ],
    );
    let refused = fails(out, 1);
    assert!(refused.contains("may be a stock Fossil clone"), "{refused}");
    assert_eq!(std::fs::read(&clone).unwrap(), image);
}

#[test]
/// A repository file that the process may only read backs up as a read command reads
/// it, with no log beside it. A restore over it is refused as a write, before SQLite
/// opens it. After `chmod u+w` the next commit works, so neither left a file that
/// blocks a writer.
fn a_read_only_repository_backs_up_and_refuses_a_restore() {
    use std::os::unix::fs::PermissionsExt;
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    let sides = |r: &Repo| {
        ["-wal", "-shm"]
            .iter()
            .filter(|suffix| {
                let mut side = r.repo.as_os_str().to_owned();
                side.push(suffix);
                Path::new(&side).exists()
            })
            .count()
    };
    assert_eq!(sides(&r), 0);
    let chmod =
        |mode| std::fs::set_permissions(&r.repo, std::fs::Permissions::from_mode(mode)).unwrap();
    chmod(0o444);
    let image = std::fs::read(&r.repo).unwrap();
    ok(r.backup("c.gossil", &[]));
    assert_eq!(sides(&r), 0);
    assert_eq!(r.verify(&r.home.join("c.gossil")), r.verify(&r.repo));
    assert_eq!(
        fails(r.restore("b.gossil"), 1),
        format!(
            "the repository file {0} is read-only, and this command writes to it; make it writable, as with chmod u+w {0}, or run a command that only reads\n",
            r.repo.display()
        )
    );
    assert_eq!(sides(&r), 0);
    assert_eq!(std::fs::read(&r.repo).unwrap(), image);
    chmod(0o644);
    std::fs::write(r.root("a").join("notes.txt"), b"two\n").unwrap();
    ok(r.commit("a"));
}

#[test]
/// A restore beside a log of the repository that the process may only read refuses
/// before the copy of pages, names each such file and the fix, and changes no byte of the
/// file.
fn a_restore_names_a_read_only_log() {
    use std::os::unix::fs::PermissionsExt;
    let r = one_commit();
    ok(r.backup("b.gossil", &[]));
    // A reader that holds the database open keeps the log and its index beside it.
    let mut sides = Vec::new();
    for suffix in ["-wal", "-shm"] {
        let mut side = r.repo.as_os_str().to_owned();
        side.push(suffix);
        std::fs::write(&side, b"").unwrap();
        std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o444)).unwrap();
        sides.push(PathBuf::from(side));
    }
    let image = std::fs::read(&r.repo).unwrap();
    let refused = fails(r.restore("b.gossil"), 1);
    assert!(
        refused.contains(&format!(
            "its side files {} and {} are read-only",
            sides[0].display(),
            sides[1].display()
        )),
        "{refused}"
    );
    assert!(refused.contains("chmod u+w"), "{refused}");
    assert_eq!(std::fs::read(&r.repo).unwrap(), image);
    for side in sides {
        std::fs::remove_file(side).unwrap();
    }
}

#[test]
/// A restore of a repository whose file lies in the folder of a checkout warns, removes
/// only the copies of a backup that a restore which stopped left behind, and gives a
/// second restore in the same second a name of its own. `gos v add` of the folder then
/// skips each copy by its name and says so, and refuses a named copy.
fn a_restore_in_a_checkout_folder_keeps_its_copies_out_of_add() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    let repo = r.path();
    let top = |args: &[&str]| {
        let mut all = vec!["v"];
        all.extend_from_slice(args);
        all.extend_from_slice(&["--repository", &repo, "--checkout", "top"]);
        r.run(&r.home, &all)
    };
    ok(r.run(
        &r.home,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "top",
            "--root",
            ".",
        ],
    ));
    std::fs::write(r.home.join("notes.txt"), b"one\n").unwrap();
    ok(top(&["add", "--path", "notes.txt"]));
    ok(top(&[
        "commit",
        "--branch",
        "notes",
        "--all-tracked",
        "--user",
        "me",
        "--comment",
        "one",
    ]));
    let saved = tempfile::tempdir().unwrap();
    let backup = saved.path().join("b.gossil");
    let backup = backup.to_str().unwrap();
    ok(r.run(&r.home, &["v", "backup", "--repository", &repo, backup]));
    // Copies of restores that stopped: a process ID above the largest one, which no
    // process has, a live process, and a mode that a restore never gives.
    let copy = |name: &str, mode: u32| {
        let path = r.home.join(name);
        std::fs::write(&path, b"private").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    };
    let stale = copy(".restore-2147483646-1", 0o600);
    let stale_log = copy(".restore-2147483646-1-wal", 0o600);
    let live = copy(&format!(".restore-{}-2", std::process::id()), 0o600);
    let other_mode = copy(".restore-2147483645-3", 0o644);
    // Each second of the next minute already has a copy, so a restore in it takes the
    // counter `-2`.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for second in now..now + 60 {
        let stamp = chrono::DateTime::from_timestamp(second, 0)
            .unwrap()
            .format("%Y%m%dT%H%M%SZ");
        std::fs::write(
            r.home.join(format!("repo.gossil.before-restore-{stamp}")),
            b"",
        )
        .unwrap();
    }
    let restore = || {
        ok(r.run(
            &r.home,
            &["v", "backup", "--repository", &repo, "--restore", backup],
        ))
    };
    let first = restore();
    assert!(
        first.contains(&format!(
            "Removed {}, a copy of a backup that a restore which stopped left behind\n",
            stale.display()
        )),
        "{first}"
    );
    assert!(
        first.contains(&format!("Removed {}", stale_log.display())),
        "{first}"
    );
    assert!(!stale.exists() && !stale_log.exists());
    assert!(live.exists() && other_mode.exists());
    assert!(
        first.contains(&format!(
            "Warning: the repository file is in the folder of the checkout at {}",
            r.home.display()
        )),
        "{first}"
    );
    let second = restore();
    for text in [&first, &second] {
        let kept = text
            .lines()
            .find_map(|line| line.strip_prefix("The repository from before the restore is in "))
            .unwrap();
        assert!(kept.contains("Z-"), "{kept}");
    }
    assert_ne!(first.lines().nth(1), second.lines().nth(1));
    let added = r.run(
        &r.home,
        &[
            "v",
            "add",
            "--path",
            ".",
            "--dotfiles",
            "--repository",
            &repo,
            "--checkout",
            "top",
        ],
    );
    let warned = String::from_utf8_lossy(&added.stderr).into_owned();
    assert!(added.status.success(), "{warned}");
    assert!(
        warned.contains("it is a copy of the repository that gos v backup made"),
        "{warned}"
    );
    let status = ok(top(&["status"]));
    assert!(
        !status.contains("before-restore") && !status.contains(".restore-"),
        "{status}"
    );
    let named = live.file_name().unwrap().to_str().unwrap();
    let refused = fails(top(&["add", "--path", named]), 1);
    assert!(
        refused.contains("names a copy of the repository"),
        "{refused}"
    );
}
