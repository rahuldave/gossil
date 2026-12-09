//! Check shared commits on `trunk` through fresh processes.
//!
//! A working copy on `trunk` records public check-ins there with a plain `gos v commit`.
//! A private branch beside `trunk` holds the private check-ins. The tests check the
//! output, the dry run, the moves of `update`, `checkout` and `revert` across the
//! check-ins of `trunk` and of a private branch, and the name `trunk`. They also check
//! the refusals of `verify` for each broken rule, and each refusal of a commit with its
//! exit status.
//!
//! The ignored test `stock_fossil_matches_shared_commits` runs the same history in the
//! pinned Fossil 2.29, from a copy of the same root. It checks five results:
//!
//! 1. Each shared manifest is byte for byte the manifest of Fossil, with `repo-cksum`
//!    off, so each check-in has the hash of Fossil's.
//! 2. The native rows of Gossil equal those of the Fossil commits, and those that
//!    `fossil rebuild` makes again from the artifacts of a copy.
//! 3. `fossil open` of a copy at each check-in gives the tree of `gos v checkout`.
//! 4. A stock clone gets each shared check-in, and its tip holds the shared tree.
//! 5. The cluster that a stock Fossil server writes when a clone pulls from a
//!    history of 100 public artifacts or more leaves the repository verified. The
//!    repository also verifies after an update that stores the receive record of
//!    the cluster, and after a later commit.
//!
//! Run it with `just shared-oracle`.
use std::{
    collections::{BTreeMap, BTreeSet},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// A fixture home with a repository and a registered checkout at `root`.
struct Checkout {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home.
    home: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The repository file.
    repo: PathBuf,
    /// The executable under test.
    binary: &'static str,
    /// The group name, `vcs` or `v`.
    group: &'static str,
}

/// A text of `lines` numbered lines, long enough that Fossil stores a delta of it.
fn long(lines: usize, tail: &str) -> Vec<u8> {
    let mut text = String::new();
    for line in 0..lines {
        text.push_str(&format!("line {line} of a shared text\n"));
    }
    text.push_str(tail);
    text.into_bytes()
}

/// The three versions: an addition, an edit, a removal, a new file and a change of
/// the executable bit.
fn versions() -> [Vec<(String, Vec<u8>, bool)>; 3] {
    let own = |files: &[(&str, Vec<u8>, bool)]| {
        files
            .iter()
            .map(|(path, bytes, exe)| ((*path).to_owned(), bytes.clone(), *exe))
            .collect::<Vec<_>>()
    };
    [
        own(&[
            ("a", long(40, ""), false),
            ("d/b", b"bee\n".to_vec(), false),
            ("x", b"ex\n".to_vec(), false),
        ]),
        own(&[
            ("a", long(40, "one more line\n"), false),
            ("c", b"sea\n".to_vec(), false),
            ("d/b", b"bee\n".to_vec(), false),
            ("x", b"ex\n".to_vec(), true),
        ]),
        own(&[
            ("a", long(40, "one more line\nand another\n"), false),
            ("c", b"sea\n".to_vec(), false),
            ("d/e", b"deep\n".to_vec(), false),
            ("x", b"ex\n".to_vec(), true),
        ]),
    ]
}

/// The repository and checkout flags of every verb.
const SELECT: [&str; 2] = ["--checkout", "work"];

impl Checkout {
    /// Make a repository and register the checkout `work` at an empty root.
    fn new(binary: &'static str, group: &'static str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo.fossil");
        let checkout = Self {
            _temp: temp,
            home,
            root,
            repo,
            binary,
            group,
        };
        let repo = checkout.repo.to_str().unwrap().to_owned();
        ok(checkout.run(&[
            group,
            "init",
            "--date-override",
            "2026-11-20 00:00:00",
            &repo,
        ]));
        let root = checkout.root.to_str().unwrap().to_owned();
        ok(checkout.run(&[
            group,
            "open",
            "--repository",
            &repo,
            "--checkout",
            "work",
            "--root",
            &root,
        ]));
        checkout
    }

    /// Run the executable in the checkout root, with a clean environment.
    fn run(&self, args: &[&str]) -> Output {
        let mut command = Command::new(self.binary);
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
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }

    /// Run one verb on the repository and the checkout `work`, with arguments first.
    fn verb(&self, verb: &str, flags: &[&str]) -> Output {
        let repo = self.repo.to_str().unwrap().to_owned();
        let mut args = vec![self.group, verb];
        args.extend_from_slice(flags);
        args.extend_from_slice(&["--repository", &repo]);
        args.extend_from_slice(&SELECT);
        self.run(&args)
    }

    /// Make the tree of a version over the previous one, track its new paths, and mark
    /// its gone paths removed.
    fn stage(&self, previous: &[(String, Vec<u8>, bool)], files: &[(String, Vec<u8>, bool)]) {
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0.as_str()).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
        let gone: Vec<&str> = old.difference(&new).copied().collect();
        for path in &gone {
            std::fs::remove_file(self.root.join(path)).unwrap();
        }
        write_files(&self.root, files);
        let paths = |verb: &str, list: &[&str]| {
            let flags: Vec<&str> = list.iter().flat_map(|path| ["--path", *path]).collect();
            ok(self.verb(verb, &flags));
        };
        if !gone.is_empty() {
            paths("rm", &gone);
        }
        let added: Vec<&str> = new.difference(&old).copied().collect();
        if !added.is_empty() {
            paths("add", &added);
        }
    }

    /// Commit on the branch of the working copy at a second of 2026-11-20, and give the
    /// output.
    fn commit(&self, second: u32, extra: &[&str]) -> Output {
        self.commit_saying(second, &format!("change {second}"), extra)
    }

    /// Commit with a comment at a second of 2026-11-20, and give the output.
    fn commit_saying(&self, second: u32, comment: &str, extra: &[&str]) -> Output {
        let date = format!("2026-11-20T00:00:{second:02}.000");
        let mut flags = vec![
            "--all-tracked",
            "--user",
            "tester",
            "-m",
            comment,
            "--date-override",
            &date,
        ];
        flags.extend_from_slice(extra);
        self.verb("commit", &flags)
    }

    /// Commit the three versions on trunk, and give the hash of each.
    fn history(&self) -> Vec<String> {
        let mut previous = Vec::new();
        let mut hashes = Vec::new();
        for (index, files) in versions().into_iter().enumerate() {
            self.stage(&previous, &files);
            let second = u32::try_from(index).unwrap() + 1;
            let extra: &[&str] = if index == 1 { &["--nosync"] } else { &[] };
            hashes.push(recorded(
                &ok(self.commit(second, extra)),
                "Recorded shared check-in: ",
            ));
            previous = files;
        }
        hashes
    }

    /// Record the three versions on trunk, and beside them two check-ins of the private
    /// branch `plans`. Give each check-in in commit order, with whether it is private and
    /// the tree that it holds.
    ///
    /// The order is S1, W1, S2, W2, S3. W1 starts the branch from S1, and W2 follows W1.
    /// The private working file `secret/plan` and the private comments hold the word
    /// SECRET, which no public artifact may hold. The working copy ends at S3.
    #[allow(clippy::type_complexity, reason = "each check-in comes with its tree")]
    fn branch_beside_trunk(&self) -> Vec<(String, bool, BTreeMap<String, (Vec<u8>, bool)>)> {
        let [v1, v2, v3] = versions();
        let secret = |text: &str| {
            vec![(
                "secret/plan".to_owned(),
                format!("SECRET {text}\n").into_bytes(),
                false,
            )]
        };
        let tree_of = |files: &[(String, Vec<u8>, bool)], private: &[(String, Vec<u8>, bool)]| {
            let mut all = expected(files);
            all.extend(expected(private));
            all
        };
        let mut log = Vec::new();
        // S1: the files of v1 on trunk.
        self.stage(&[], &v1);
        let s1 = recorded(&ok(self.commit(1, &[])), "Recorded shared check-in: ");
        log.push((s1, false, expected(&v1)));
        // W1: the private branch `plans` from S1, with the private working file.
        self.stage(&[], &secret("one"));
        let out = ok(self.commit_saying(2, "SECRET first plan", &["--branch", "plans"]));
        let w1 = recorded(&out, "Recorded private check-in: ");
        log.push((w1, true, tree_of(&v1, &secret("one"))));
        // S2: back on trunk, the files of v2.
        ok(self.verb("update", &["trunk"]));
        self.stage(&v1, &v2);
        let s2 = recorded(&ok(self.commit(3, &[])), "Recorded shared check-in: ");
        log.push((s2, false, expected(&v2)));
        // W2: back on the branch, an edit of the private working file.
        ok(self.verb("update", &["plans"]));
        write_files(&self.root, &secret("two"));
        let out = ok(self.commit_saying(4, "SECRET second plan", &[]));
        let w2 = recorded(&out, "Recorded private check-in: ");
        log.push((w2, true, tree_of(&v1, &secret("two"))));
        // S3: back on trunk, the files of v3, with a removal and a new file.
        ok(self.verb("update", &["trunk"]));
        self.stage(&v2, &v3);
        let s3 = recorded(&ok(self.commit(5, &[])), "Recorded shared check-in: ");
        log.push((s3, false, expected(&v3)));
        log
    }

    /// Run verify and require success.
    fn verify(&self) -> String {
        ok(self.run(&[
            self.group,
            "verify",
            "--repository",
            self.repo.to_str().unwrap(),
        ]))
    }

    /// Give one line of `info`, without its name.
    fn info(&self, name: &str) -> String {
        let info = ok(self.verb("info", &[]));
        info.lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap()
            .to_owned()
    }
}

/// Write the files of a version into a folder.
fn write_files(root: &Path, files: &[(String, Vec<u8>, bool)]) {
    for (path, bytes, exe) in files {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        let mode = if *exe { 0o755 } else { 0o644 };
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// Read the files of a tree, without the checkout files of Gossil and Fossil, each
/// with its bytes and executable bit.
fn tree(root: &Path) -> BTreeMap<String, (Vec<u8>, bool)> {
    let mut files = BTreeMap::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if prefix.is_empty() && matches!(name.as_str(), ".gossil" | ".fslckout" | "_FOSSIL_") {
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            if entry.file_type().unwrap().is_dir() {
                stack.push((entry.path(), path));
            } else {
                let mode = entry.metadata().unwrap().permissions().mode();
                files.insert(
                    path,
                    (std::fs::read(entry.path()).unwrap(), mode & 0o100 != 0),
                );
            }
        }
    }
    files
}

/// Give the tree that a version must leave.
fn expected(files: &[(String, Vec<u8>, bool)]) -> BTreeMap<String, (Vec<u8>, bool)> {
    files
        .iter()
        .map(|(path, bytes, exe)| (path.clone(), (bytes.clone(), *exe)))
        .collect()
}

/// Require success with an empty stderr, and give stdout.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "status {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Require a failure with a status and an empty stdout, and give stderr.
fn refused(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// with each real rounded to a millisecond of a day.
fn rows(repo: &Path, sql: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                let line: Vec<String> = (0..row.column_count())
                    .map(|index| match row.get_value(index).unwrap() {
                        libsql::Value::Null => "NULL".to_owned(),
                        libsql::Value::Integer(value) => value.to_string(),
                        libsql::Value::Real(value) => format!("{value:.8}"),
                        libsql::Value::Text(value) => value,
                        libsql::Value::Blob(value) => format!("{} bytes", value.len()),
                    })
                    .collect();
                values.push(line.join("|"));
            }
            values
        })
}

/// A snapshot of every native and Gossil table that a commit writes.
fn snapshot(repo: &Path) -> Vec<String> {
    [
        "SELECT rid,uuid,size FROM blob ORDER BY rid",
        "SELECT rid FROM private ORDER BY rid",
        "SELECT rid FROM unclustered ORDER BY rid",
        "SELECT rid FROM unsent ORDER BY rid",
        "SELECT rid FROM leaf ORDER BY rid",
        "SELECT * FROM g_public_receipt ORDER BY 1,2,3",
        "SELECT checkout_id,shared_head,combined_head,generation,pending_version FROM g_checkout",
        "SELECT pathname,rid,deleted FROM g_vfile ORDER BY pathname",
    ]
    .iter()
    .flat_map(|sql| {
        let mut table = vec![(*sql).to_owned()];
        table.extend(rows(repo, sql));
        table
    })
    .collect()
}

#[test]
/// Each executable and group records shared check-ins on trunk. `info`, `status`,
/// `timeline` and `verify` show them public, and `update`, `checkout`, `revert` and the
/// name `trunk` move across them.
fn shared_commits_move_trunk_through_every_alias() {
    for (binary, group, checkout) in [
        (env!("CARGO_BIN_EXE_gos"), "v", "co"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs", "checkout"),
    ] {
        let c = Checkout::new(binary, group);
        let root = c.info("checkout: ");
        let hashes = c.history();
        assert_eq!(c.info("checkout: "), hashes[2]);
        assert_eq!(
            c.verify(),
            "verified: 3 check-ins, 0 issues, 16 tables compared\n"
        );
        let status = ok(c.verb("status", &[]));
        for path in ["a", "c", "d/e", "x"] {
            assert!(status.contains(&format!("R\t\"{path}\"")), "{status}");
        }
        let timeline = ok(c.verb("timeline", &[]));
        let entries: Vec<&str> = timeline.lines().collect();
        assert_eq!(entries.len(), 4, "{timeline}");
        for (entry, hash) in entries.iter().zip(hashes.iter().rev().chain([&root])) {
            assert!(entry.contains(&format!("\"hash\":\"{hash}\"")), "{entry}");
            assert!(
                entry.ends_with("\"private\":false,\"branch\":\"trunk\",\"tags\":[\"trunk\"]}"),
                "{entry}"
            );
        }
        let [v1, _, v3] = versions();
        // Back to the first check-in by name, to the root, and to trunk.
        ok(c.verb("update", &[&hashes[0]]));
        assert_eq!(tree(&c.root), expected(&v1));
        assert_eq!(c.info("checkout: "), hashes[0]);
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\t\"d/b\""), "{status}");
        ok(c.verb("update", &[&root]));
        assert_eq!(tree(&c.root), BTreeMap::new());
        assert_eq!(c.info("checkout: "), root);
        ok(c.verb("update", &["trunk"]));
        assert_eq!(tree(&c.root), expected(&v3));
        ok(c.verb(checkout, &["prev"]));
        assert_eq!(c.info("checkout: "), hashes[1]);
        ok(c.verb(checkout, &["trunk"]));
        assert_eq!(c.info("checkout: "), hashes[2]);
        // Revert drops an edit.
        std::fs::write(c.root.join("c"), b"edited\n").unwrap();
        ok(c.verb("revert", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\t\"c\""), "{status}");
        // Undo takes the revert back, and redo makes it again.
        ok(c.verb("undo", &[]));
        assert_eq!(std::fs::read(c.root.join("c")).unwrap(), b"edited\n");
        ok(c.verb("redo", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        // An undo of an update restores the tracked rows of the earlier version.
        ok(c.verb("update", &[&hashes[0]]));
        ok(c.verb("undo", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\t\"d/e\""), "{status}");
        c.verify();
        // A commit from an older check-in would fork trunk.
        ok(c.verb("update", &[&hashes[1]]));
        std::fs::write(c.root.join("c"), b"fork\n").unwrap();
        let error = refused(c.commit(9, &[]), 1);
        assert!(error.starts_with("would fork"), "{error}");
        assert!(error.contains(&hashes[2]), "{error}");
    }
}

#[test]
/// A dry run prints each path and the comment that the commit would publish, then
/// rolls back: the tables do not change, and the real commit records the check-in
/// that the dry run named. A dry run of a private check-in prints no PUBLISH line.
fn a_dry_run_names_what_it_would_publish_and_writes_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1);
    let before = snapshot(&c.repo);
    for flag in ["-n", "--dry-run"] {
        let report = ok(c.commit(1, &[flag]));
        let lines: Vec<&str> = report.lines().collect();
        assert_eq!(
            lines[..4],
            [
                "PUBLISH a",
                "PUBLISH d/b",
                "PUBLISH x",
                "Public comment: \"change 1\""
            ]
        );
        assert!(lines[4].starts_with(
            "Dry run, nothing recorded: the commit would record the shared check-in "
        ));
        assert_eq!(snapshot(&c.repo), before, "{flag}");
    }
    let report = ok(c.commit(1, &["-n"]));
    let named = report
        .lines()
        .last()
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned();
    let recorded = ok(c.commit(1, &[]));
    assert_eq!(recorded, format!("Recorded shared check-in: {named}\n"));
    // Each artifact that the check-in made public has one receipt of the check-in.
    let receipts = rows(
        &c.repo,
        &format!(
            "SELECT count(*) FROM g_public_receipt WHERE supporting_root='{named}' AND validation_class='local-explicit-publication'"
        ),
    );
    assert_eq!(receipts, ["4"]);
    // A dry run of the first check-in of a private branch, on a fresh repository,
    // prints no PUBLISH line.
    let p = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    p.stage(&[], &v1);
    let before = snapshot(&p.repo);
    let report = ok(p.commit(1, &["--branch", "plans", "-n"]));
    assert!(
        report.starts_with(
            "Dry run, nothing recorded: the commit would record the private check-in "
        ),
        "{report}"
    );
    assert_eq!(report.lines().count(), 1);
    assert_eq!(snapshot(&p.repo), before);
}

#[test]
/// Each refusal exits with its status, names the cause and changes nothing: a flag of
/// `fossil commit` that this build lacks, a positional FILE and `--scope` without
/// `--branch NAME --scope shared` exit 69, and a commit behind the tip of its branch
/// exits 1 with `would fork`.
fn refusals_name_the_cause_and_change_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1);
    let before = snapshot(&c.repo);
    for (flags, named) in [
        (vec!["--private"], "--private"),
        (vec!["--integrate"], "--integrate"),
        (vec!["--allow-fork"], "--allow-fork"),
        (vec!["--user-override", "u"], "--user-override"),
        (vec!["-w", "page"], "-w"),
        (vec!["a"], "FILE"),
        // Fossil also takes `--name=value`, and that form exits 69 too.
        (vec!["--bgcolor=red"], "--bgcolor"),
        (vec!["--private=x"], "--private"),
        (vec!["--user-override=u"], "--user-override"),
    ] {
        let error = refused(c.commit(1, &flags), 69);
        assert!(
            error.contains(&format!("does not support {named} ")),
            "{error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{named}");
    }
    // A working copy is on one branch, so --scope alone, and --scope private with a new
    // branch, exit 69 before any write.
    for flags in [
        vec!["--scope", "shared"],
        vec!["--scope", "private"],
        vec!["--branch", "b", "--scope", "private"],
    ] {
        let error = refused(c.commit(1, &flags), 69);
        assert!(
            error.starts_with(
                "gossil: commit takes --scope only as --branch NAME --scope shared, which starts a shared branch. A working copy is on one branch"
            ),
            "{error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{flags:?}");
    }
    // A commit with --branch NAME --scope shared makes a shared branch, in each form of
    // the flag. A dry run names it first and writes nothing.
    for flags in [
        vec!["--branch", "b", "--scope", "shared", "-n"],
        vec!["--branch=b", "--scope", "shared", "-n"],
        vec!["-b", "b", "--scope", "shared", "-n"],
    ] {
        let out = ok(c.commit(1, &flags));
        assert!(out.starts_with("PUBLISH branch b\n"), "{out}");
        assert_eq!(snapshot(&c.repo), before, "{flags:?}");
    }
    // A refused flag with a value that is not UTF-8, and a FILE that is not UTF-8, exit
    // 69 too.
    for (raw, named) in [
        (b"--bgcolor=\xff".as_slice(), "--bgcolor"),
        (b"notes\xff.txt".as_slice(), "FILE"),
    ] {
        use std::os::unix::ffi::OsStrExt;
        let repo = c.repo.to_str().unwrap();
        let output = Command::new(c.binary)
            .env("HOME", &c.home)
            .env("XDG_CONFIG_HOME", &c.home)
            .env("XDG_DATA_HOME", &c.home)
            .current_dir(&c.root)
            .args([
                c.group,
                "commit",
                "--repository",
                repo,
                "--checkout",
                "work",
            ])
            .args(["--all-tracked", "--user", "tester"])
            .args(["-m", "raw", "--date-override", "2026-11-20T00:00:01.000"])
            .arg(std::ffi::OsStr::from_bytes(raw))
            .output()
            .unwrap();
        let error = refused(output, 69);
        assert!(
            error.contains(&format!("does not support {named} ")),
            "{error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{named}");
    }
    let first = recorded(&ok(c.commit(1, &[])), "Recorded shared check-in: ");
    // A refusal of a shared manifest names a shared manifest.
    std::fs::write(c.root.join("x"), b"later\n").unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.commit(1, &[]), 1);
    assert!(
        error.starts_with("shared manifest date must follow all parents: the parent "),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    // So does the refusal of a commit with no tracked file.
    let empty = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let error = refused(empty.commit(1, &[]), 1);
    assert_eq!(error, "unsupported recording request\n");
    // From an older version of trunk, a commit with --branch NAME starts a private
    // branch there, whose first check-in names that version as its only parent, and a
    // plain commit would fork trunk.
    ok(c.verb("revert", &[]));
    ok(c.verb("update", &["prev"]));
    let older = c.info("checkout: ");
    assert_ne!(older, first);
    std::fs::write(c.root.join("q"), b"private at the root\n").unwrap();
    ok(c.verb("add", &["--path", "q"]));
    let before = snapshot(&c.repo);
    let error = refused(c.commit(2, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(
        error.contains(&format!("the tip of its branch trunk is {first}.")),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    let branch = recorded(
        &ok(c.commit(2, &["--branch", "side"])),
        "Recorded private check-in: ",
    );
    let text = String::from_utf8(artifact(
        &c.repo,
        &format!("(SELECT rid FROM blob WHERE uuid='{branch}')"),
    ))
    .unwrap();
    assert!(text.contains(&format!("\nP {older}\n")), "{text}");
    c.verify();
    // A commit from a version behind the tip of a private branch would fork it.
    let p = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    p.stage(&[], &v1);
    ok(p.commit(1, &["--branch", "plans"]));
    std::fs::write(p.root.join("a"), b"edited\n").unwrap();
    let tip = recorded(&ok(p.commit(2, &[])), "Recorded private check-in: ");
    ok(p.verb("update", &["prev"]));
    std::fs::write(p.root.join("n"), b"new at the first check-in\n").unwrap();
    ok(p.verb("add", &["--path", "n"]));
    let before = snapshot(&p.repo);
    let error = refused(p.commit(3, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(
        error.contains(&format!(
            "the tip of its private branch \"plans\" is {tip}."
        )),
        "{error}"
    );
    // The refusal names the way out, and each step of it works.
    assert!(
        error.contains(
            "copy the working file aside, drop the edit with gos v revert --path PATH, update,"
        ),
        "{error}"
    );
    assert_eq!(snapshot(&p.repo), before);
    // An update alone refuses the pending addition, so the way out starts with revert.
    let error = refused(p.verb("update", &[]), 1);
    assert!(error.contains("unsaved changes"), "{error}");
    assert_eq!(snapshot(&p.repo), before);
    let aside = p.home.join("aside");
    std::fs::rename(p.root.join("n"), &aside).unwrap();
    ok(p.verb("revert", &[]));
    ok(p.verb("update", &[]));
    assert_eq!(p.info("checkout: "), tip);
    std::fs::rename(&aside, p.root.join("n")).unwrap();
    ok(p.verb("add", &["--path", "n"]));
    let out = ok(p.commit(4, &[]));
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    p.verify();
    // The tip of trunk is still the root, so an update there empties the working copy.
    ok(p.verb("update", &["trunk"]));
    assert_eq!(tree(&p.root), BTreeMap::new());
    p.verify();
}

/// Give the hash of each check-in of the timeline, newest first, and whether it is private.
fn timeline(c: &Checkout) -> Vec<(String, bool)> {
    ok(c.verb("timeline", &["-n", "100"]))
        .lines()
        .map(|line| {
            let hash = line
                .split("\"hash\":\"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap()
                .to_owned();
            (hash, line.contains("\"private\":true"))
        })
        .collect()
}

#[test]
/// The first check-in of a private branch may follow a shared check-in. It names that
/// check-in as its only parent and has the T cards of a new branch, as `fossil commit
/// --private --branch` writes them. It must be later than its parent. `update prev`
/// from it moves to the shared check-in, which lacks the private working file, and
/// `update next` there stays on trunk. A later commit on trunk must be later than the
/// check-in of the private branch too, and the refusal names its date. Each refusal
/// changes nothing.
fn the_first_private_check_in_follows_a_shared_one() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, v2, ..] = versions();
    c.stage(&[], &v1);
    let s1 = recorded(&ok(c.commit(1, &[])), "Recorded shared check-in: ");
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    // A commit with the date of the shared tip is refused before it reads a file.
    let before = snapshot(&c.repo);
    let error = refused(c.commit(1, &["--branch", "plans"]), 1);
    assert!(
        error.starts_with("branch manifest date must follow all parents: the parent "),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    let out = ok(c.commit(3, &["--branch", "plans"]));
    assert_eq!(out.lines().count(), 1, "{out}");
    let w1 = recorded(&out, "Recorded private check-in: ");
    assert_eq!(c.info("checkout: "), w1);
    let text = String::from_utf8(artifact(
        &c.repo,
        &format!("(SELECT rid FROM blob WHERE uuid='{w1}')"),
    ))
    .unwrap();
    assert!(
        text.contains(&format!(
            "\nP {s1}\nT *branch * plans\nT *sym-plans *\nT -sym-trunk *\n"
        )),
        "{text}"
    );
    c.verify();
    // `prev` of w1 is s1, which lacks the private working file.
    ok(c.verb("update", &["prev"]));
    assert_eq!(c.info("checkout: "), s1);
    assert!(!c.root.join("p").exists());
    c.verify();
    // s1 is the tip of trunk, so it has no next version on its branch.
    let before = snapshot(&c.repo);
    let error = refused(c.verb("update", &["next"]), 1);
    assert!(error.contains("no next version"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    c.verify();
    // A commit on trunk between s1 and w1, or at the date of w1, is refused, and the
    // message names the date of w1.
    c.stage(&v1, &v2);
    let before = snapshot(&c.repo);
    for second in [2, 3] {
        let error = refused(c.commit(second, &[]), 1);
        assert_eq!(
            error,
            "the date of a new check-in must follow every check-in of the repository, private branches included; \
             the newest is at 2026-11-20 00:00:03.000; give --date-override with a date after 2026-11-20 00:00:03.000, \
             or leave it out to use the clock; a date more than one day after the clock also needs --allow-future\n"
        );
        assert_eq!(snapshot(&c.repo), before);
    }
    let out = ok(c.commit(4, &[]));
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    c.verify();
    ok(c.verb("update", &["plans"]));
    assert_eq!(c.info("checkout: "), w1);
    assert!(c.root.join("p").exists());
    c.verify();
}

/// Read the bytes of a full artifact, which is stored as zlib after a four-byte size.
fn artifact(repo: &Path, rid: &str) -> Vec<u8> {
    use std::io::Read;
    let packed = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(&format!("SELECT content FROM blob WHERE rid={rid}"), ())
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            match row.get_value(0).unwrap() {
                libsql::Value::Blob(bytes) => bytes,
                other => panic!("{other:?}"),
            }
        });
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(&packed[4..])
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[test]
/// A working file on a private branch may hold the bytes of a private issue artifact. A
/// commit on that branch then uses that artifact as the file version, as `fossil
/// commit` does, and `verify` and `verify --issue` still pass. A commit on trunk of
/// such a working file is refused.
fn a_private_file_may_hold_the_bytes_of_a_private_issue() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    ok(c.run(&["i", "init"]));
    let created: serde_json::Value = serde_json::from_str(&ok(c.run(&[
        "i",
        "task",
        "create",
        "Hold my bytes",
        "--json",
    ])))
    .unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    let tickets = rows(
        &c.repo,
        "SELECT objid FROM event WHERE type='t' ORDER BY objid",
    );
    assert_eq!(tickets.len(), 2, "{tickets:?}");
    let bytes = artifact(&c.repo, &tickets[1]);
    assert!(
        bytes.starts_with(b"D "),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    std::fs::write(c.root.join("t"), &bytes).unwrap();
    ok(c.verb("add", &["--path", "t"]));
    ok(c.commit(1, &["--branch", "plans"]));
    // The check-in uses the ticket artifact as the version of the file.
    assert_eq!(
        rows(
            &c.repo,
            &format!(
                "SELECT count(*) FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='t' AND m.fid={}",
                tickets[1]
            )
        ),
        ["1"]
    );
    assert_eq!(
        c.verify(),
        "verified: 1 check-ins, 2 issues, 16 tables compared\n"
    );
    ok(c.run(&[
        "v",
        "verify",
        "--repository",
        c.repo.to_str().unwrap(),
        "--issue",
        &id,
    ]));
    let shown = ok(c.run(&["i", "task", "show", &id]));
    assert!(shown.contains("Hold my bytes"), "{shown}");
    // A commit on trunk of a working file with those bytes would publish the issue, so
    // it is refused.
    ok(c.verb("update", &["trunk"]));
    assert!(!c.root.join("t").exists());
    std::fs::write(c.root.join("t"), &bytes).unwrap();
    ok(c.verb("add", &["--path", "t"]));
    let before = snapshot(&c.repo);
    let error = refused(c.commit(2, &[]), 1);
    assert!(error.contains("private artifact"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    // A later version of the file on the private branch names the artifact as its
    // parent version.
    ok(c.verb("revert", &[]));
    std::fs::remove_file(c.root.join("t")).unwrap();
    ok(c.verb("update", &["plans"]));
    assert_eq!(std::fs::read(c.root.join("t")).unwrap(), bytes);
    std::fs::write(c.root.join("t"), b"changed\n").unwrap();
    ok(c.commit(3, &[]));
    assert_eq!(
        rows(
            &c.repo,
            &format!(
                "SELECT count(*) FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='t' AND m.pid={}",
                tickets[1]
            )
        ),
        ["1"]
    );
    assert_eq!(
        c.verify(),
        "verified: 2 check-ins, 2 issues, 16 tables compared\n"
    );
    let listed = ok(c.run(&["i", "task", "list"]));
    assert!(listed.contains("Hold my bytes"), "{listed}");
    let shown = ok(c.run(&["i", "task", "show", &id]));
    assert!(shown.contains("Hold my bytes"), "{shown}");
}

#[test]
/// A timeline page of `-n` entries after `--offset` entries is the same slice of the
/// whole timeline of trunk and a private branch, at each offset.
fn timeline_pages_across_trunk_and_a_private_branch_are_slices_of_the_whole() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.branch_beside_trunk();
    let whole = timeline(&c);
    assert_eq!(whole.len(), 6);
    // Each check-in shows once, newest first, and whether it is private, above the root.
    let mut newest: Vec<(String, bool)> = log
        .iter()
        .map(|(hash, private, _)| (hash.clone(), *private))
        .collect();
    newest.reverse();
    assert_eq!(whole[..5], newest[..]);
    for offset in 0..=whole.len() {
        let page: Vec<(String, bool)> =
            ok(c.verb("timeline", &["-n", "2", "--offset", &offset.to_string()]))
                .lines()
                .map(|line| {
                    let hash = line
                        .split("\"hash\":\"")
                        .nth(1)
                        .and_then(|rest| rest.split('"').next())
                        .unwrap()
                        .to_owned();
                    (hash, line.contains("\"private\":true"))
                })
                .collect();
        let end = (offset + 2).min(whole.len());
        assert_eq!(page, whole[offset..end], "offset {offset}");
    }
}

/// Run SQL on a repository with the library engine of the test.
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
/// `verify` proves the rules of shared history. It refuses a public artifact with no
/// receipt, a receipt whose check-in does not hold its artifact, a public artifact
/// out of `unclustered`, a shared check-in or file in `private`, and a `leaf` row that
/// is not the tip. It refuses a changed native row of a shared check-in: a `tagxref`,
/// `plink`, `event` or `mlink` row. Each refusal changes no byte.
fn verify_refuses_each_broken_rule_of_shared_history() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let hashes = c.history();
    let file = "(SELECT rid FROM blob WHERE size=4 AND rid IN (SELECT fid FROM mlink) ORDER BY rid LIMIT 1)";
    let first = format!("(SELECT rid FROM blob WHERE uuid='{}')", hashes[0]);
    let second = format!("(SELECT rid FROM blob WHERE uuid='{}')", hashes[1]);
    for (case, statements) in [
        (
            "a file with no receipt",
            format!(
                "DELETE FROM g_public_receipt WHERE native_hash=(SELECT uuid FROM blob WHERE rid={file})"
            ),
        ),
        (
            "a check-in with no receipt",
            format!(
                "DELETE FROM g_public_receipt WHERE native_hash='{}'",
                hashes[1]
            ),
        ),
        (
            "a receipt of the root for a file",
            format!(
                "UPDATE g_public_receipt SET supporting_root=(SELECT uuid FROM blob WHERE rid=1) WHERE native_hash=(SELECT uuid FROM blob WHERE rid={file})"
            ),
        ),
        (
            "a public file out of unclustered",
            format!("DELETE FROM unclustered WHERE rid={file}"),
        ),
        (
            "a public check-in out of unclustered",
            format!("DELETE FROM unclustered WHERE rid={first}"),
        ),
        (
            "a private file",
            format!("INSERT INTO private(rid) VALUES({file})"),
        ),
        (
            "a private shared check-in",
            format!("INSERT INTO private(rid) VALUES({first})"),
        ),
        (
            "another value of the trunk tag",
            format!("UPDATE tagxref SET value='other' WHERE tagid=8 AND rid={second}"),
        ),
        (
            "another time of the inherited tag 12",
            format!("UPDATE tagxref SET mtime=mtime+1 WHERE tagid=12 AND rid={second}"),
        ),
        (
            "another source of the trunk tag",
            format!("UPDATE tagxref SET srcid=1 WHERE tagid=8 AND rid={second}"),
        ),
        (
            "an inherited tag row deleted",
            format!("DELETE FROM tagxref WHERE tagid=12 AND rid={second}"),
        ),
        (
            "an extra tag row",
            format!(
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(5,1,{second},{second},NULL,2461000.5,{second})"
            ),
        ),
        (
            "a merge link to the root",
            format!(
                "INSERT INTO plink(pid,cid,isprim,mtime,baseid) VALUES(1,{second},0,2461000.5,NULL)"
            ),
        ),
        (
            "a parent link that is not primary",
            format!("UPDATE plink SET isprim=0 WHERE cid={second}"),
        ),
        (
            "another comment in the event row",
            format!("UPDATE event SET comment='forged' WHERE objid={second}"),
        ),
        (
            "another mode in a file link",
            format!("UPDATE mlink SET mperm=1 WHERE mid={second}"),
        ),
        (
            "an older check-in as a leaf",
            format!("INSERT INTO leaf(rid) VALUES({first})"),
        ),
        (
            "the root as a leaf",
            "INSERT INTO leaf(rid) VALUES(1)".to_owned(),
        ),
    ] {
        let copy = c.home.join("tampered.fossil");
        std::fs::copy(&c.repo, &copy).unwrap();
        sql(&copy, &statements);
        let before = std::fs::read(&copy).unwrap();
        let output = c.run(&["v", "verify", "--repository", copy.to_str().unwrap()]);
        assert!(!output.status.success(), "{case}: {output:?}");
        assert!(output.stdout.is_empty(), "{case}");
        assert_eq!(std::fs::read(&copy).unwrap(), before, "{case}");
        std::fs::remove_file(&copy).unwrap();
    }
    c.verify();
}

#[test]
/// `verify` proves the rules of a private branch beside trunk, and each of its refusals
/// changes no byte.
///
/// It refuses each of these:
///
/// - a private check-in with a later receipt
/// - an extra merge link
/// - a lost leaf of either branch, or an extra leaf
/// - a private check-in out of `private`
/// - a shared file of a private check-in in `private`
/// - a private file out of `private`
/// - a changed branch tag
/// - a head in `combined_head`, which stays empty
/// - a row of `g_path_scope` or `g_checkin_scope`, which stay empty
/// - a head that the tracked rows do not hold
/// - a changed date of a shared check-in
fn verify_refuses_each_broken_rule_of_a_private_branch() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.branch_beside_trunk();
    let rid = |index: usize| format!("(SELECT rid FROM blob WHERE uuid='{}')", log[index].0);
    // The order of the log: S1, W1, S2, W2, S3.
    let (s1, w1, s2, w2, s3) = (rid(0), rid(1), rid(2), rid(3), rid(4));
    let secret = "(SELECT fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='secret/plan' LIMIT 1)";
    let shared_file =
        "(SELECT fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='a' LIMIT 1)";
    for (case, message, statements) in [
        (
            "a private check-in with a later receipt",
            "recording exact receipt sequence",
            format!("UPDATE blob SET rcvid=rcvid+1 WHERE rid={w1}"),
        ),
        (
            "an extra merge link",
            "recording native projection differs",
            format!(
                "INSERT INTO plink(pid,cid,isprim,mtime,baseid) VALUES({s1},{w2},0,(SELECT mtime FROM event WHERE objid={w2}),NULL)"
            ),
        ),
        (
            "the tip of trunk out of leaf",
            "recording checkout head is not a check-in of the history",
            format!("DELETE FROM leaf WHERE rid={s3}"),
        ),
        (
            "the tip of the private branch out of leaf",
            "recording native projection differs",
            format!("DELETE FROM leaf WHERE rid={w2}"),
        ),
        (
            "an older private check-in as a leaf",
            "recording private branch \"plans\" has two open leaves",
            format!("INSERT INTO leaf(rid) VALUES({w1})"),
        ),
        (
            "a private check-in out of private",
            "public content has a private delta source",
            format!("DELETE FROM private WHERE rid={w1}"),
        ),
        (
            "a private file out of private",
            "was private content that Gossil wrote",
            format!("DELETE FROM private WHERE rid={secret}"),
        ),
        (
            "a shared file in private",
            "names the private file",
            format!("INSERT INTO private(rid) VALUES({shared_file})"),
        ),
        (
            "a shared check-in in private",
            "public content has a private delta source",
            format!("INSERT INTO private(rid) VALUES({s2})"),
        ),
        (
            "another value of the private branch tag",
            "recording private branch shape",
            format!("UPDATE tagxref SET value='other' WHERE tagid=8 AND rid={w2}"),
        ),
        (
            "a head in combined_head",
            "unsupported recording checkout state",
            format!("UPDATE g_checkout SET combined_head='{}'", log[3].0),
        ),
        (
            "a row of g_path_scope",
            "unsupported nonempty table: g_path_scope",
            "INSERT INTO g_path_scope(checkout_id,path,scope) VALUES('work','secret/plan','private')".to_owned(),
        ),
        (
            "a row of g_checkin_scope",
            "unsupported nonempty table: g_checkin_scope",
            format!(
                "INSERT INTO g_checkin_scope(checkin,path,scope) VALUES('{}','secret/plan','private')",
                log[1].0
            ),
        ),
        (
            "an older head that the tracked rows do not hold",
            "recording native checkout selection",
            format!("UPDATE g_checkout SET shared_head='{}'", log[2].0),
        ),
        (
            "a shared check-in with another date",
            "recording native projection differs",
            format!("UPDATE event SET mtime=mtime+1.0/86400 WHERE objid={s2}"),
        ),
    ] {
        let copy = c.home.join("tampered.fossil");
        std::fs::copy(&c.repo, &copy).unwrap();
        sql(&copy, &statements);
        let before = std::fs::read(&copy).unwrap();
        let output = c.run(&["v", "verify", "--repository", copy.to_str().unwrap()]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{case}: {output:?}");
        assert!(output.stdout.is_empty(), "{case}");
        assert!(stderr.contains(message), "{case}: {stderr}");
        assert_eq!(std::fs::read(&copy).unwrap(), before, "{case}");
        std::fs::remove_file(&copy).unwrap();
    }
    c.verify();
}

/// The SQL that writes one cluster artifact as `create_cluster` of a stock Fossil
/// server does. The cluster names `names` and takes the place of every row of
/// `unclustered`. It gets a new receive record and a `tagxref` row of the tag
/// `cluster`.
fn cluster_sql(names: &[String]) -> String {
    let text = cluster_text(names);
    let hash =
        gossil::content_hash::hex(&gossil::content_hash::sha3(text.as_bytes(), 256).unwrap());
    let packed =
        gossil::content_hash::hex(&gossil::compression::pack(text.as_bytes(), -1).unwrap());
    format!(
        "INSERT INTO rcvfrom(rcvid,uid,mtime,nonce,ipaddr) VALUES((SELECT max(rcvid)+1 FROM rcvfrom),1,julianday('now'),NULL,'127.0.0.1');
         INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES((SELECT max(rid)+1 FROM blob),(SELECT max(rcvid) FROM rcvfrom),{},'{hash}',x'{packed}');
         INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) VALUES(7,1,(SELECT rid FROM blob WHERE uuid='{hash}'),(SELECT rid FROM blob WHERE uuid='{hash}'),NULL,julianday('now'),(SELECT rid FROM blob WHERE uuid='{hash}'));
         DELETE FROM unclustered;
         INSERT INTO unclustered(rid) SELECT rid FROM blob WHERE uuid='{hash}';",
        text.len()
    )
}

/// The bytes of the cluster artifact that names `names`, with its M and Z cards.
fn cluster_text(names: &[String]) -> String {
    let mut text = String::new();
    for name in names {
        text.push_str(&format!("M {name}\n"));
    }
    let sum = gossil::content_hash::hex(&gossil::artifact_checksum::md5(text.as_bytes()));
    text.push_str(&format!("Z {sum}\n"));
    text
}

/// The names of the artifacts of `unclustered`, in the order of a cluster.
fn unclustered(repo: &Path) -> Vec<String> {
    rows(
        repo,
        "SELECT b.uuid FROM unclustered u JOIN blob b ON b.rid=u.rid ORDER BY 1",
    )
}

/// Run `verify` and a commit, and require both to refuse with `words` and the
/// file to keep every byte. Both run before the check fails, so a change of the rule
/// that stops one of them shows at each.
/// # Panics
/// Panics with each run that did not refuse with `words`.
fn refused_at_both(c: &Checkout, case: &str, words: &str) {
    let before = std::fs::read(&c.repo).unwrap();
    let verify = c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]);
    std::fs::write(c.root.join("c"), b"sea once more\n").unwrap();
    let commit = c.commit(9, &[]);
    let branch_commit = c.commit(9, &["--branch", "side"]);
    let revert = c.verb("revert", &[]);
    let update = c.verb("update", &[]);
    let trunk = c.verb("update", &["trunk"]);
    // Every other write runs the same check, so a sample of them must refuse alike.
    std::fs::write(c.root.join("fresh"), b"fresh\n").unwrap();
    let add = c.verb("add", &["--path", "fresh"]);
    std::fs::remove_file(c.root.join("fresh")).unwrap();
    let rm = c.verb("rm", &["--path", "c"]);
    let undo = c.verb("undo", &[]);
    let date = "2026-11-20T00:00:30.000";
    let branch = c.verb(
        "branch",
        &[
            "new",
            "--user",
            "tester",
            "--date-override",
            date,
            "fresh",
            "trunk",
        ],
    );
    let three = c.home.join("three");
    std::fs::create_dir_all(&three).unwrap();
    let repo = c.repo.to_str().unwrap();
    let root = three.to_str().unwrap();
    let open = c.run(&[
        c.group,
        "open",
        "--repository",
        repo,
        "--checkout",
        "three",
        "--root",
        root,
    ]);
    let mut faults = Vec::new();
    for (site, output) in [
        ("verify", verify),
        ("commit", commit),
        ("commit --branch", branch_commit),
        ("revert", revert),
        ("update", update),
        ("update trunk", trunk),
        ("add", add),
        ("rm", rm),
        ("undo", undo),
        ("branch new", branch),
        ("open of a new checkout", open),
    ] {
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        if output.status.success() || !stderr.contains(words) {
            faults.push(format!("{site}: {:?} {stderr}", output.status.code()));
        }
    }
    if std::fs::read(&c.repo).unwrap() != before {
        faults.push("a refused commit changed the file".to_owned());
    }
    assert!(faults.is_empty(), "{case}: {faults:#?}");
}

#[test]
/// One public check-in that names a private file and also lost its receipt breaks two
/// parts of the rule of the public artifacts. Verify and each write name the private
/// file, the fault that would send a private hash, before the missing receipt.
fn an_artifact_that_breaks_two_rules_is_refused_for_the_private_file() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.branch_beside_trunk();
    let shared = "(SELECT b.rid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND b.rid NOT IN(SELECT rid FROM private) ORDER BY e.mtime DESC LIMIT 1)";
    let receipt = format!(
        "DELETE FROM g_public_receipt WHERE native_hash=(SELECT uuid FROM blob WHERE rid={shared})"
    );
    let link = format!(
        "INSERT INTO mlink(mid,fid,pmid,pid,fnid,mperm,isaux) SELECT {shared},(SELECT fid FROM mlink WHERE fid IN(SELECT rid FROM private) LIMIT 1),0,0,(SELECT fnid FROM filename WHERE name='secret/plan'),0,0"
    );
    let pristine = c.home.join("pristine.fossil");
    std::fs::copy(&c.repo, &pristine).unwrap();
    for (case, statements, words) in [
        ("the receipt alone", receipt.clone(), "was private content"),
        ("the file alone", link.clone(), "names the private file"),
        (
            "both",
            format!("{receipt}; {link}"),
            "names the private file",
        ),
    ] {
        std::fs::copy(&pristine, &c.repo).unwrap();
        sql(&c.repo, &statements);
        refused_at_both(&c, case, words);
    }
}

#[test]
/// The mark of `g_admitted` moves to the end of the file at each write. A mark that
/// names a row past the file, or no mark, is an edit by hand, which verify and each
/// write refuse. A lower mark over rows of Gossil alone admits a write, which moves it.
fn the_admitted_mark_moves_at_each_write_and_refuses_a_hand_edit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let mark = |c: &Checkout| {
        rows(
            &c.repo,
            "SELECT rid=(SELECT max(rid) FROM blob) AND rcvid=(SELECT max(rcvid) FROM rcvfrom) FROM g_admitted",
        )
    };
    assert_eq!(mark(&c), ["1"]);
    let pristine = c.home.join("pristine.fossil");
    std::fs::copy(&c.repo, &pristine).unwrap();
    for (case, statements) in [
        ("a mark past the blobs", "UPDATE g_admitted SET rid=rid+100"),
        (
            "a mark past the receive records",
            "UPDATE g_admitted SET rcvid=rcvid+100",
        ),
        ("no mark", "DELETE FROM g_admitted"),
    ] {
        std::fs::copy(&pristine, &c.repo).unwrap();
        sql(&c.repo, statements);
        refused_at_both(
            &c,
            case,
            "the admitted mark in g_admitted differs from the file",
        );
    }
    std::fs::copy(&pristine, &c.repo).unwrap();
    sql(&c.repo, "UPDATE g_admitted SET rid=1,rcvid=1");
    std::fs::write(c.root.join("c"), b"sea once more\n").unwrap();
    ok(c.commit(9, &[]));
    assert_eq!(mark(&c), ["1"]);
}

#[test]
/// A receive record of Gossil whose user ID a hand edit changed no longer matches its
/// row of `g_receive`, so verify and a commit refuse the file as an edit by hand.
fn a_receive_record_of_gossil_with_another_user_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    sql(&c.repo, "UPDATE rcvfrom SET uid=1 WHERE rcvid=2");
    refused_at_both(
        &c,
        "the user ID 1",
        "the receive records of Gossil in g_receive differ from rcvfrom",
    );
}

#[test]
/// A cluster artifact has no receipt of publication, so the rule of the public
/// artifacts admits one only under a receive record of stock Fossil. Under a receive
/// record that Gossil wrote, as `fossil publish` of private content and a hand edit to
/// the user ID 0 leave it, verify and a commit refuse it as content of Gossil made
/// public. A receive record with the user ID 0 that `g_receive` lacks is refused as an
/// edit by hand. A real cluster, under the user ID 1, passes at both, as
/// `verify_admits_the_cluster_of_a_stock_pull` shows.
fn a_cluster_under_a_receive_record_of_gossil_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let names = unclustered(&c.repo);
    let pristine = c.home.join("pristine.fossil");
    std::fs::copy(&c.repo, &pristine).unwrap();
    let all = cluster_sql(&names);
    let gossil = all.replacen(
        ",1,julianday('now'),NULL,'127.0.0.1')",
        ",0,julianday('now'),NULL,NULL)",
        1,
    );
    assert_ne!(gossil, all);
    for (case, statements, words) in [
        (
            "a cluster under a receive record of Gossil",
            format!(
                "{gossil} INSERT INTO g_receive SELECT rcvid,mtime FROM rcvfrom WHERE rcvid=(SELECT max(rcvid) FROM rcvfrom);"
            ),
            "was private content that Gossil wrote",
        ),
        (
            "a cluster under the user ID 0 that g_receive lacks",
            gossil.clone(),
            "the receive records of Gossil in g_receive differ from rcvfrom",
        ),
    ] {
        std::fs::copy(&pristine, &c.repo).unwrap();
        sql(&c.repo, &statements);
        refused_at_both(&c, case, words);
    }
    std::fs::copy(&pristine, &c.repo).unwrap();
    sql(&c.repo, &all);
    c.verify();
}

#[test]
/// A stock Fossil server that serves a pull writes a cluster artifact when
/// `unclustered` holds 100 rows or more. `verify` admits such a cluster. `verify`
/// passes again after an update stores the receive record of the cluster in the
/// checkout fingerprint, and after a later commit. `verify` refuses each of these:
///
/// - a cluster that names an artifact that the repository lacks, or a private one
/// - a private cluster
/// - a cluster with a receipt of publication
/// - a `cluster` tag row with another source
/// - a `cluster` tag on an artifact that is not a cluster
/// - a public artifact that leaves `unclustered` without a cluster that names it
fn verify_admits_the_cluster_of_a_stock_pull() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    ok(c.run(&["i", "init"]));
    let hashes = c.history();
    let names = unclustered(&c.repo);
    let issue = rows(
        &c.repo,
        "SELECT b.uuid FROM private p JOIN blob b ON b.rid=p.rid ORDER BY 1 LIMIT 1",
    );
    assert_eq!(issue.len(), 1);
    let pristine = c.home.join("pristine.fossil");
    std::fs::copy(&c.repo, &pristine).unwrap();
    let with = |extra: &str| {
        let mut list = names.clone();
        list.push(extra.to_owned());
        list.sort();
        cluster_sql(&list)
    };
    let missing = "0".repeat(64);
    let cluster = "(SELECT rid FROM tagxref WHERE tagid=7)";
    let all = cluster_sql(&names);
    for (case, statements) in [
        ("a name the repository lacks", with(&missing)),
        ("a private name", with(&issue[0])),
        (
            "a private cluster",
            format!("{all} INSERT INTO private(rid) SELECT {cluster};"),
        ),
        (
            "a cluster with a receipt",
            format!(
                "{all} INSERT INTO g_public_receipt SELECT uuid,'local-explicit-publication','{}' FROM blob WHERE rid={cluster};",
                hashes[2]
            ),
        ),
        (
            "a cluster tag row with another source",
            format!("{all} UPDATE tagxref SET srcid=1 WHERE tagid=7;"),
        ),
        (
            "a check-in tagged as a cluster",
            format!(
                "{all} INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT 7,1,rid,rid,NULL,1.5,rid FROM blob WHERE uuid='{}';",
                hashes[0]
            ),
        ),
        (
            "a public artifact in no cluster",
            format!("{} DELETE FROM unclustered;", cluster_sql(&names[1..])),
        ),
    ] {
        let copy = c.home.join("tampered.fossil");
        std::fs::copy(&pristine, &copy).unwrap();
        sql(&copy, &statements);
        let before = std::fs::read(&copy).unwrap();
        let output = c.run(&["v", "verify", "--repository", copy.to_str().unwrap()]);
        assert!(!output.status.success(), "{case}: {output:?}");
        assert!(output.stdout.is_empty(), "{case}");
        assert_eq!(std::fs::read(&copy).unwrap(), before, "{case}");
        std::fs::remove_file(&copy).unwrap();
    }
    sql(&c.repo, &all);
    c.verify();
    // An update stores the newest receive record in the checkout fingerprint, as
    // Fossil does. After the pull, the newest receive record is the record of the
    // cluster.
    ok(c.verb("update", &["prev"]));
    c.verify();
    ok(c.verb("update", &["trunk"]));
    c.verify();
    // A commit after the cluster takes the next receive record, after the one of the
    // stock server, and its new artifacts go into `unclustered` beside the cluster.
    std::fs::write(c.root.join("c"), b"sea again\n").unwrap();
    ok(c.commit(9, &[]));
    assert_eq!(unclustered(&c.repo).len(), 3);
    c.verify();
    // A shared file whose bytes are those of the cluster reuses the cluster artifact as
    // its version, as `fossil commit` does. `verify` admits it, and again after a
    // later commit stores the old version, the cluster, as a delta of the new one.
    let cluster_hash = rows(
        &c.repo,
        "SELECT b.uuid FROM tagxref t JOIN blob b ON b.rid=t.rid WHERE t.tagid=7",
    );
    std::fs::write(c.root.join("k"), cluster_text(&names)).unwrap();
    ok(c.verb("add", &["--path", "k"]));
    ok(c.commit(10, &[]));
    assert_eq!(
        rows(
            &c.repo,
            "SELECT b.uuid FROM mlink m JOIN blob b ON b.rid=m.fid JOIN filename f ON f.fnid=m.fnid WHERE f.name='k'",
        ),
        cluster_hash
    );
    c.verify();
    std::fs::write(c.root.join("k"), b"no longer a cluster\n").unwrap();
    ok(c.commit(11, &[]));
    c.verify();
}

/// Run the pinned Fossil reference through jlog in a folder.
fn fossil_run(fossil: &Path, home: &Path, dir: &Path, args: &[&str]) -> Output {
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

/// Run Fossil and require success.
fn fossil_ok(fossil: &Path, home: &Path, dir: &Path, args: &[&str]) -> String {
    let output = fossil_run(fossil, home, dir, args);
    assert!(
        output.status.success(),
        "fossil {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The native rows that a commit and a rebuild make, without `unsent`, which a
/// rebuild empties, and with each file name in place of its number.
const NATIVE: &[&str] = &[
    "SELECT rid,uuid,size FROM blob ORDER BY rid",
    "SELECT rid FROM private ORDER BY rid",
    "SELECT rid FROM unclustered ORDER BY rid",
    "SELECT rid FROM leaf ORDER BY rid",
    "SELECT rid,srcid FROM delta ORDER BY rid",
    "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref ORDER BY rid,tagid",
    "SELECT pid,cid,isprim,mtime,baseid FROM plink ORDER BY cid,pid",
    // A rebuild numbers the file names in its own order, so compare names.
    "SELECT m.mid,m.fid,m.pmid,m.pid,f.name,m.mperm,m.isaux,p.name FROM mlink m JOIN filename f ON f.fnid=m.fnid LEFT JOIN filename p ON p.fnid=m.pfnid ORDER BY m.mid,f.name",
    "SELECT type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime FROM event ORDER BY objid",
    "SELECT name FROM filename ORDER BY name",
];

/// Read the native tables of a repository.
fn native(repo: &Path, extra: &[&str]) -> Vec<String> {
    NATIVE
        .iter()
        .chain(extra)
        .flat_map(|sql| {
            let mut table = vec![(*sql).to_owned()];
            table.extend(rows(repo, sql));
            table
        })
        .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// The same history in `gos` and in the pinned Fossil, from one root, gives the same
/// manifests, the same native rows, the same trees, and a stock clone that holds the
/// shared check-ins.
fn stock_fossil_matches_shared_commits() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    // Fossil commits in a copy of the repository before the first check-in, so both
    // histories start at the same root.
    let frepo = home.join("fossil.repo");
    std::fs::copy(&c.repo, &frepo).unwrap();
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    fossil_ok(&fossil, &home, &work, &["open", &frepo_text, "--force"]);
    fossil_ok(&fossil, &home, &work, &["settings", "repo-cksum", "0"]);
    fossil_ok(&fossil, &home, &work, &["settings", "autosync", "0"]);
    let ours = c.history();
    let mut theirs = Vec::new();
    let mut previous: Vec<(String, Vec<u8>, bool)> = Vec::new();
    for (index, files) in versions().into_iter().enumerate() {
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0.as_str()).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
        for path in old.difference(&new) {
            fossil_ok(&fossil, &home, &work, &["rm", "--hard", path]);
        }
        write_files(&work, &files);
        let added: Vec<&str> = new.difference(&old).copied().collect();
        if !added.is_empty() {
            let mut args = vec!["add"];
            args.extend(added.iter().copied());
            fossil_ok(&fossil, &home, &work, &args);
        }
        let date = format!("2026-11-20 00:00:{:02}", index + 1);
        let comment = format!("change {}", index + 1);
        fossil_ok(
            &fossil,
            &home,
            &work,
            &[
                "commit",
                "-m",
                &comment,
                "--user-override",
                "tester",
                "--no-warnings",
                "--hash",
                "--date-override",
                &date,
            ],
        );
        theirs.push(
            fossil_ok(&fossil, &home, &work, &["info"])
                .lines()
                .find_map(|line| line.strip_prefix("checkout:"))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .to_owned(),
        );
        previous = files;
    }
    // Result 1: the same manifests, byte for byte, so the same hashes. Fossil's info
    // shows 40 digits of each.
    assert!(c.verify().starts_with("verified: 3 check-ins"));
    let repo_text = c.repo.to_str().unwrap().to_owned();
    for (hash, short) in ours.iter().zip(&theirs) {
        assert!(hash.starts_with(short.as_str()), "{hash} {short}");
        let mine = fossil_ok(&fossil, &home, &home, &["artifact", hash, "-R", &repo_text]);
        let other = fossil_ok(
            &fossil,
            &home,
            &home,
            &["artifact", hash, "-R", &frepo_text],
        );
        assert_eq!(mine, other);
        assert!(!mine.contains("\nT "), "{mine}");
        assert!(!mine.contains("\nR "), "{mine}");
    }
    // Result 2: the native rows of the Fossil commits, unsent included, and of a
    // rebuild of a copy.
    assert_eq!(
        native(&c.repo, &["SELECT rid FROM unsent ORDER BY rid"]),
        native(&frepo, &["SELECT rid FROM unsent ORDER BY rid"])
    );
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    fossil_ok(&fossil, &home, &home, &["rebuild", &rebuilt_text]);
    assert_eq!(native(&c.repo, &[]), native(&rebuilt, &[]));
    let integrity = fossil_ok(
        &fossil,
        &home,
        &home,
        &["test-integrity", "-R", c.repo.to_str().unwrap()],
    );
    assert!(integrity.contains(" 0 errors"), "{integrity}");
    // Result 3: stock Fossil opens a copy at each check-in, and its tree is the tree of
    // gos v checkout.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    for (index, (hash, files)) in ours.iter().zip(versions()).enumerate().rev() {
        let opened = home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        fossil_ok(
            &fossil,
            &home,
            &opened,
            &["open", &copy_text, hash, "--force"],
        );
        ok(c.verb("checkout", &[hash]));
        assert_eq!(tree(&opened), tree(&c.root), "{hash}");
        assert_eq!(tree(&c.root), expected(&files), "{hash}");
        fossil_ok(&fossil, &home, &opened, &["close", "--force"]);
    }
    // Result 4: a stock clone holds the root and each shared check-in, and its tip
    // holds the shared tree.
    let clone = home.join("clone.fossil");
    let clone_text = clone.to_str().unwrap().to_owned();
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["clone", c.repo.to_str().unwrap(), &clone_text],
    );
    let timeline = fossil_ok(
        &fossil,
        &home,
        &home,
        &["timeline", "-R", &clone_text, "-n", "10", "-F", "%H"],
    );
    for hash in &ours {
        assert!(timeline.contains(hash.as_str()), "{timeline}");
    }
    assert_eq!(rows(&clone, "SELECT count(*) FROM private"), ["0"]);
    assert_eq!(
        rows(
            &clone,
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'g\\_%' ESCAPE '\\'"
        ),
        ["0"]
    );
    let cloned = home.join("cloned");
    std::fs::create_dir(&cloned).unwrap();
    fossil_ok(
        &fossil,
        &home,
        &cloned,
        &["open", &clone_text, "trunk", "--force"],
    );
    assert_eq!(tree(&cloned), expected(&versions()[2]));
    let integrity = fossil_ok(
        &fossil,
        &home,
        &home,
        &["test-integrity", "-R", &clone_text],
    );
    assert!(integrity.contains(" 0 errors"), "{integrity}");
    // Result 5: a stock clone of a history with 100 public artifacts or more pulls
    // when it opens, and the Fossil server of that pull writes a cluster into the
    // repository of Gossil. `verify` admits it, and still passes after an update and
    // after a later commit.
    let big = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let files: Vec<(String, Vec<u8>, bool)> = (0..120)
        .map(|n| (format!("f{n}"), format!("file {n}\n").into_bytes(), false))
        .collect();
    big.stage(&[], &files);
    ok(big.commit(1, &[]));
    let big_clone = big.home.join("clone.fossil");
    let big_clone_text = big_clone.to_str().unwrap().to_owned();
    fossil_ok(
        &fossil,
        &big.home,
        &big.home,
        &["clone", big.repo.to_str().unwrap(), &big_clone_text],
    );
    let opened = big.home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil_ok(&fossil, &big.home, &opened, &["open", &big_clone_text]);
    assert_eq!(
        rows(&big.repo, "SELECT count(*) FROM tagxref WHERE tagid=7"),
        ["1"]
    );
    big.verify();
    // An update then stores the receive record of the cluster in the fingerprint.
    ok(big.verb("update", &["prev"]));
    big.verify();
    ok(big.verb("update", &["trunk"]));
    big.verify();
    std::fs::write(big.root.join("f0"), b"changed\n").unwrap();
    ok(big.commit(2, &[]));
    big.verify();
}

/// Give the hash at the end of the first output line that starts with `prefix`.
fn recorded(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} in {output}"))
        .to_owned()
}
