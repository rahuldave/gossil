//! Check shared commits on `trunk` through fresh processes.
//!
//! `gos v commit --scope shared` records public check-ins on `trunk`. Beside a private
//! line, the same commit also writes the private check-in that includes the shared one.
//! The tests check the output, the dry run, the moves of `update`, `checkout` and
//! `revert` across the check-ins of both lines, and the name `trunk`. They also check the
//! refusals of `verify` for each broken rule, and each refusal of a commit with its exit
//! status.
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
//! The ignored test `stock_fossil_reads_shared_commits_beside_private_files` records
//! shared check-ins beside private files. It checks that `fossil rebuild` gives the
//! same rows, that `fossil open` gives each tree of both lines, less the private files
//! that a Gossil checkout at a shared check-in keeps, and that both forms of
//! a stock clone and a push hold nothing private.
//!
//! Run both with `just shared-oracle`.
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

    /// Make the tree of a version over the previous one, track its new paths with
    /// `scope`, and mark its gone paths removed.
    fn stage(
        &self,
        previous: &[(String, Vec<u8>, bool)],
        files: &[(String, Vec<u8>, bool)],
        scope: &str,
    ) {
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0.as_str()).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
        let gone: Vec<&str> = old.difference(&new).copied().collect();
        for path in &gone {
            std::fs::remove_file(self.root.join(path)).unwrap();
        }
        write_files(&self.root, files);
        let paths = |verb: &str, list: &[&str], extra: &[&str]| {
            let mut flags: Vec<&str> = extra.to_vec();
            flags.extend(list.iter().flat_map(|path| ["--path", *path]));
            ok(self.verb(verb, &flags));
        };
        if !gone.is_empty() {
            paths("rm", &gone, &[]);
        }
        let added: Vec<&str> = new.difference(&old).copied().collect();
        if !added.is_empty() {
            paths("add", &added, &[]);
            paths("scope", &added, &["--scope", scope]);
        }
    }

    /// Commit with a scope at a second of 2026-11-20, and give the output.
    fn commit(&self, scope: &str, second: u32, extra: &[&str]) -> Output {
        self.commit_saying(scope, second, &format!("change {second}"), extra)
    }

    /// Commit with a scope and a comment at a second of 2026-11-20, and give the output.
    fn commit_saying(&self, scope: &str, second: u32, comment: &str, extra: &[&str]) -> Output {
        let date = format!("2026-11-20T00:00:{second:02}.000");
        let mut flags = vec![
            "--scope",
            scope,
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
            self.stage(&previous, &files, "shared");
            let second = u32::try_from(index).unwrap() + 1;
            let extra: &[&str] = if index == 1 { &["--nosync"] } else { &[] };
            hashes.push(
                ok(self.commit("shared", second, extra))
                    .strip_prefix("Recorded shared check-in: ")
                    .expect("a shared check-in")
                    .trim_end()
                    .to_owned(),
            );
            previous = files;
        }
        hashes
    }

    /// Record two lines: private check-ins beside shared ones. Give each check-in in
    /// commit order, with whether it is private and the tree that it holds.
    ///
    /// The private file `secret/plan` and the private comments hold the word SECRET,
    /// which no public artifact may hold. The shared files follow [`versions`].
    #[allow(clippy::type_complexity, reason = "each check-in comes with its tree")]
    fn two_lines(&self) -> Vec<(String, bool, BTreeMap<String, (Vec<u8>, bool)>)> {
        let [v1, v2, v3] = versions();
        let secret = |text: &str| {
            vec![(
                "secret/plan".to_owned(),
                format!("SECRET {text}\n").into_bytes(),
                false,
            )]
        };
        let tree_of = |shared: &[(String, Vec<u8>, bool)], private: &[(String, Vec<u8>, bool)]| {
            let mut all = expected(shared);
            all.extend(expected(private));
            all
        };
        let mut log = Vec::new();
        let mut record = |output: String, trees: [BTreeMap<String, (Vec<u8>, bool)>; 2]| {
            let [shared, private] = trees;
            for line in output.lines() {
                if let Some(hash) = line.strip_prefix("Recorded shared check-in: ") {
                    log.push((hash.to_owned(), false, shared.clone()));
                } else if let Some(hash) = line.strip_prefix("Recorded private check-in: ") {
                    log.push((hash.to_owned(), true, private.clone()));
                } else {
                    panic!("{output}");
                }
            }
        };
        // L1: the private file alone, on the private line from the root.
        self.stage(&[], &secret("one"), "private");
        let out = ok(self.commit_saying("private", 1, "SECRET first plan", &[]));
        record(out, [BTreeMap::new(), tree_of(&[], &secret("one"))]);
        // S1 and L2: the shared files of v1, and the private check-in that includes them.
        self.stage(&[], &v1, "shared");
        let out = ok(self.commit("shared", 2, &[]));
        record(out, [expected(&v1), tree_of(&v1, &secret("one"))]);
        // S2 and L3: the shared files of v2. The edit of the private file stays pending,
        // so L3 holds the private file of L2.
        write_files(&self.root, &secret("two"));
        self.stage(&v1, &v2, "shared");
        let out = ok(self.commit("shared", 3, &[]));
        record(out, [expected(&v2), tree_of(&v2, &secret("one"))]);
        // L4: the pending edit of the private file.
        let out = ok(self.commit_saying("private", 4, "SECRET second plan", &[]));
        record(out, [expected(&v2), tree_of(&v2, &secret("two"))]);
        // S3 and L5: the shared files of v3, with a removal and a new file.
        self.stage(&v2, &v3, "shared");
        let out = ok(self.commit("shared", 5, &[]));
        record(out, [expected(&v3), tree_of(&v3, &secret("two"))]);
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

/// Read rows of a repository with the library engine of the test, each value as text,
/// Give the tree of the checkout, less each file that `status` prints with the private
/// scope when the checkout is at the shared check-in `hash`. There the checkout keeps
/// the private files, which a Fossil checkout of `hash` lacks.
fn shared_part(c: &Checkout, hash: &str) -> BTreeMap<String, (Vec<u8>, bool)> {
    let mut files = tree(&c.root);
    let private = rows(
        &c.repo,
        &format!("SELECT count(*) FROM private JOIN blob USING(rid) WHERE uuid='{hash}'"),
    );
    if private == ["0"] {
        for line in ok(c.verb("status", &[])).lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            if let [_, "private", path] = parts.as_slice() {
                files.remove(path.trim_matches('"'));
            }
        }
    }
    files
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
        let root = c.info("shared-head: ");
        let hashes = c.history();
        assert_eq!(c.info("shared-head: "), hashes[2]);
        assert_eq!(c.info("checkout: "), hashes[2]);
        assert_eq!(c.info("private-head: "), "none");
        assert_eq!(
            c.verify(),
            "verified: 3 check-ins, 0 issues, 16 tables compared\n"
        );
        let status = ok(c.verb("status", &[]));
        for path in ["a", "c", "d/e", "x"] {
            assert!(
                status.contains(&format!("R\tshared\t\"{path}\"")),
                "{status}"
            );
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
        assert_eq!(c.info("shared-head: "), hashes[0]);
        assert_eq!(c.info("private-head: "), "none");
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\tshared\t\"d/b\""), "{status}");
        ok(c.verb("update", &[&root]));
        assert_eq!(tree(&c.root), BTreeMap::new());
        assert_eq!(c.info("shared-head: "), root);
        ok(c.verb("update", &["trunk"]));
        assert_eq!(tree(&c.root), expected(&v3));
        ok(c.verb(checkout, &["prev"]));
        assert_eq!(c.info("checkout: "), hashes[1]);
        ok(c.verb(checkout, &["trunk"]));
        assert_eq!(c.info("checkout: "), hashes[2]);
        // Revert drops an edit and keeps the shared scope.
        std::fs::write(c.root.join("c"), b"edited\n").unwrap();
        ok(c.verb("revert", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\tshared\t\"c\""), "{status}");
        // Undo takes the revert back, and redo makes it again.
        ok(c.verb("undo", &[]));
        assert_eq!(std::fs::read(c.root.join("c")).unwrap(), b"edited\n");
        ok(c.verb("redo", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        // An undo of an update restores the shared scopes of the earlier version.
        ok(c.verb("update", &[&hashes[0]]));
        ok(c.verb("undo", &[]));
        assert_eq!(tree(&c.root), expected(&v3));
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("R\tshared\t\"d/e\""), "{status}");
        c.verify();
        // A commit from an older check-in would fork trunk.
        ok(c.verb("update", &[&hashes[1]]));
        std::fs::write(c.root.join("c"), b"fork\n").unwrap();
        let error = refused(c.commit("shared", 9, &[]), 1);
        assert!(error.starts_with("would fork"), "{error}");
        assert!(error.contains(&hashes[2]), "{error}");
    }
}

#[test]
/// A dry run prints each path and the comment that the commit would publish, then
/// rolls back: the tables do not change, and the real commit records the check-in
/// that the dry run named. A private dry run prints no PUBLISH line.
fn a_dry_run_names_what_it_would_publish_and_writes_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    let before = snapshot(&c.repo);
    for flag in ["-n", "--dry-run"] {
        let report = ok(c.commit("shared", 1, &[flag]));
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
    let report = ok(c.commit("shared", 1, &["-n"]));
    let named = report
        .lines()
        .last()
        .unwrap()
        .rsplit(' ')
        .next()
        .unwrap()
        .to_owned();
    let recorded = ok(c.commit("shared", 1, &[]));
    assert_eq!(recorded, format!("Recorded shared check-in: {named}\n"));
    // Each artifact that the check-in made public has one receipt of the check-in.
    let receipts = rows(
        &c.repo,
        &format!(
            "SELECT count(*) FROM g_public_receipt WHERE supporting_root='{named}' AND validation_class='local-explicit-publication'"
        ),
    );
    assert_eq!(receipts, ["4"]);
    // A private dry run on a fresh repository prints no PUBLISH line.
    let p = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    p.stage(&[], &v1, "private");
    let before = snapshot(&p.repo);
    let report = ok(p.commit("private", 1, &["-n"]));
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
/// `fossil commit` that this build lacks and a positional FILE exit 69, a private file
/// in a shared commit and the other line exit 69, and a shared commit behind the tip
/// of the shared line exits 1 with `would fork`.
fn refusals_name_the_cause_and_change_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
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
        let error = refused(c.commit("shared", 1, &flags), 69);
        assert!(
            error.contains(&format!("does not support {named} ")),
            "{error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{named}");
    }
    // A shared commit with --branch makes a shared branch, in each form of the flag. A
    // dry run names it first and writes nothing.
    for flags in [
        vec!["--branch", "b", "-n"],
        vec!["--branch=b", "-n"],
        vec!["-b", "b", "-n"],
    ] {
        let out = ok(c.commit("shared", 1, &flags));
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
            .args(["--scope", "shared", "--all-tracked", "--user", "tester"])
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
    // A path with no scope stops the commit with status 1, as before.
    std::fs::write(c.root.join("u"), b"unscoped\n").unwrap();
    ok(c.verb("add", &["--path", "u"]));
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 1, &[]), 1);
    assert!(
        error.contains("recording requires explicit shared scope for every tracked path"),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    ok(c.verb("rm", &["--path", "u"]));
    let first = ok(c.commit("shared", 1, &[]));
    let first = first.trim_end().rsplit(' ').next().unwrap().to_owned();
    // A refusal of a shared manifest names a shared manifest.
    std::fs::write(c.root.join("x"), b"later\n").unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 1, &[]), 1);
    assert!(
        error.starts_with("shared manifest date must follow all parents: the parent "),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    // So does the refusal of a shared commit with no tracked file.
    let empty = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let error = refused(empty.commit("shared", 1, &[]), 1);
    assert_eq!(error, "unsupported shared recording request\n");
    // With no private line, a private commit from an older version of the shared line
    // starts the private line there, and a shared commit from there would fork.
    ok(c.verb("revert", &[]));
    ok(c.verb("update", &["prev"]));
    let older = c.info("shared-head: ");
    assert_ne!(older, first);
    std::fs::write(c.root.join("q"), b"private at the root\n").unwrap();
    ok(c.verb("add", &["--path", "q"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "q"]));
    let line = recorded(
        &ok(c.commit("private", 2, &[])),
        "Recorded private check-in: ",
    );
    let text = String::from_utf8(artifact(
        &c.repo,
        &format!("(SELECT rid FROM blob WHERE uuid='{line}')"),
    ))
    .unwrap();
    assert!(text.contains(&format!("\nP {older}\n")), "{text}");
    c.verify();
    std::fs::write(c.root.join("x"), b"later\n").unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 3, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(
        error.contains(&format!("the tip of its shared line is {first}.")),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    // A directory never changes the stored scope of a recorded file.
    let p = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    p.stage(&[], &v1, "private");
    ok(p.commit("private", 1, &[]));
    let before = snapshot(&p.repo);
    let error = refused(p.verb("scope", &["--scope", "shared", "--path", "."]), 1);
    assert!(
        error.starts_with("scope selection is immutable: \"a\" already has the private scope. A directory or . never changes a stored scope"),
        "{error}"
    );
    assert_eq!(snapshot(&p.repo), before);
    // A shared commit from a version behind the tip of the private line would fork,
    // and so would a private one.
    std::fs::write(p.root.join("a"), b"edited\n").unwrap();
    let tip = recorded(
        &ok(p.commit("private", 2, &[])),
        "Recorded private check-in: ",
    );
    ok(p.verb("update", &["prev"]));
    std::fs::write(p.root.join("n"), b"new at the root\n").unwrap();
    ok(p.verb("add", &["--path", "n"]));
    ok(p.verb("scope", &["--scope", "shared", "--path", "n"]));
    let before = snapshot(&p.repo);
    let error = refused(p.commit("shared", 3, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(error.contains(&tip), "{error}");
    assert!(
        error.contains("behind the tip of the private line"),
        "{error}"
    );
    // The refusal names the way out, and each step of it works.
    assert!(
        error.contains("copy the file aside, drop the edit with gos v revert --path PATH, run gos v update tip,"),
        "{error}"
    );
    // A private commit starts from the tip of the private line, which the refusal
    // names as such.
    let error = refused(p.commit("private", 3, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(
        error.contains(&format!("the tip of its private line is {tip}.")),
        "{error}"
    );
    assert_eq!(snapshot(&p.repo), before);
    // An update alone refuses the pending addition, so the way out starts with revert.
    let error = refused(p.verb("update", &["tip"]), 1);
    assert!(error.contains("unsaved changes"), "{error}");
    assert_eq!(snapshot(&p.repo), before);
    let aside = p.home.join("aside");
    std::fs::rename(p.root.join("n"), &aside).unwrap();
    ok(p.verb("revert", &[]));
    ok(p.verb("update", &["tip"]));
    std::fs::rename(&aside, p.root.join("n")).unwrap();
    ok(p.verb("add", &["--path", "n"]));
    ok(p.verb("scope", &["--scope", "shared", "--path", "n"]));
    // From the private tip, the shared commit records the shared check-in and the
    // private check-in that includes it.
    let out = ok(p.commit("shared", 4, &[]));
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 2, "{out}");
    assert!(lines[0].starts_with("Recorded shared check-in: "), "{out}");
    assert!(lines[1].starts_with("Recorded private check-in: "), "{out}");
    p.verify();
    // The tip of trunk is the S of the private tip, so an update there keeps the
    // private files.
    let mut expected: Vec<String> = v1.iter().map(|f| f.0.clone()).collect();
    expected.push("n".into());
    expected.sort();
    for name in ["trunk", "tip"] {
        ok(p.verb("update", &[name]));
        assert_eq!(tree(&p.root).keys().cloned().collect::<Vec<_>>(), expected);
        assert_eq!(std::fs::read(p.root.join("a")).unwrap(), b"edited\n");
    }
    p.verify();
}

/// Give the hash and the line of each check-in of the timeline, newest first.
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
/// A shared commit beside private files writes the shared check-in and then the
/// private check-in that includes it, in one transaction, with one receipt and one
/// date. A private commit records the private files beside the tip of the shared line.
/// An edit of a file of the other scope stays pending. `verify`, `timeline`, `info`,
/// `checkout`, `update` with each name, and `undo` work across both lines.
fn shared_commits_beside_private_files_keep_both_lines() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.two_lines();
    let hashes: Vec<&str> = log.iter().map(|entry| entry.0.as_str()).collect();
    let [l1, s1, l2, s2, l3, l4, s3, l5] = hashes[..] else {
        panic!("{log:?}");
    };
    assert_eq!(
        c.verify(),
        "verified: 8 check-ins, 0 issues, 16 tables compared\n"
    );
    assert_eq!(c.info("shared-head: "), s3);
    assert_eq!(c.info("private-head: "), l5);
    assert_eq!(c.info("checkout: "), l5);
    // Each shared check-in and the private check-in that includes it share the receipt
    // and the date of the commit.
    let facts = |hash: &str| {
        rows(
            &c.repo,
            &format!(
                "SELECT b.rcvid,e.mtime FROM blob b JOIN event e ON e.objid=b.rid WHERE b.uuid='{hash}'"
            ),
        )
    };
    for (shared, private) in [(s1, l2), (s2, l3), (s3, l5)] {
        assert_eq!(facts(shared), facts(private), "{shared} {private}");
    }
    assert_ne!(facts(l3), facts(l4));
    // The private check-in names the private check-in before it, then its included S.
    let parents = |hash: &str| {
        rows(
            &c.repo,
            &format!(
                "SELECT p.uuid FROM plink l JOIN blob c ON c.rid=l.cid JOIN blob p ON p.rid=l.pid WHERE c.uuid='{hash}' ORDER BY l.isprim DESC"
            ),
        )
    };
    assert_eq!(parents(l2), [l1, s1]);
    assert_eq!(parents(l4), [l3, s2]);
    assert_eq!(parents(s2), [s1]);
    // A file that L3 takes from S2 is added by the merge, so its row has pid -1, as the
    // crosslink of Fossil gives it.
    assert_eq!(
        rows(
            &c.repo,
            &format!(
                "SELECT m.pid,m.isaux FROM mlink m JOIN blob b ON b.rid=m.mid JOIN filename f ON f.fnid=m.fnid WHERE b.uuid='{l3}' AND f.name='c'"
            ),
        ),
        ["-1|0"]
    );
    // No public artifact is a delta of a private one, and no private file is public.
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM delta d WHERE NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=d.rid) AND EXISTS(SELECT 1 FROM private p WHERE p.rid=d.srcid)",
        ),
        ["0"]
    );
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename f ON f.fnid=m.fnid WHERE f.name='secret/plan' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",
        ),
        ["0"]
    );
    // The timeline gives both lines newest first, and the private check-in of a shared
    // commit before its shared check-in.
    let root = c.info("shared-head: ");
    let lines = timeline(&c);
    let order: Vec<(&str, bool)> = lines
        .iter()
        .map(|(hash, private)| (hash.as_str(), *private))
        .collect();
    assert_eq!(
        order[..8],
        [
            (l5, true),
            (s3, false),
            (l4, true),
            (l3, true),
            (s2, false),
            (l2, true),
            (s1, false),
            (l1, true),
        ]
    );
    assert_eq!(order.len(), 9, "{root}");
    // Each check-in of both lines checks out with its tree.
    // A check-in of the shared line keeps the private file of the checkout beside it.
    for (hash, private, files) in log.iter().rev() {
        ok(c.verb("checkout", &[hash]));
        let tree = tree(&c.root);
        if *private {
            assert_eq!(tree, *files, "{hash}");
        } else {
            let (own, kept): (BTreeMap<_, _>, BTreeMap<_, _>) = tree
                .into_iter()
                .partition(|(path, _)| files.contains_key(path));
            assert_eq!(own, *files, "{hash}");
            assert!(kept.keys().all(|path| path == "secret/plan"), "{hash}");
        }
        c.verify();
    }
    // `prev` follows the first parent, and `next` the line of the version.
    ok(c.verb("update", &["tip"]));
    assert_eq!(c.info("checkout: "), l5);
    for expected in [l4, l3, l2, l1] {
        ok(c.verb("update", &["prev"]));
        assert_eq!(c.info("checkout: "), expected);
    }
    // The S of l1 is the root, so `prev` keeps l1.
    ok(c.verb("update", &["prev"]));
    assert_eq!(c.info("checkout: "), l1);
    // From an S beside l1, `next` follows the shared line and keeps the private file.
    ok(c.verb("update", &[s1]));
    assert_eq!(c.info("checkout: "), l1);
    assert_eq!(c.info("shared-head: "), s1);
    ok(c.verb("update", &["next"]));
    assert_eq!(c.info("shared-head: "), s2);
    assert_eq!(c.info("checkout: "), l1);
    ok(c.verb("update", &["trunk"]));
    assert_eq!(c.info("shared-head: "), s3);
    assert_eq!(c.info("private-head: "), l1);
    assert!(c.root.join("secret/plan").exists());
    let refused_next = refused(c.verb("update", &["next"]), 1);
    assert!(refused_next.contains("no next version"), "{refused_next}");
    // Undo of a move from the private tip to an older S brings the newer S back.
    ok(c.verb("update", &["tip"]));
    ok(c.verb("update", &[s1]));
    assert_eq!(c.info("shared-head: "), s1);
    assert_eq!(c.info("checkout: "), l5);
    ok(c.verb("undo", &[]));
    assert_eq!(tree(&c.root), log[7].2);
    assert_eq!(c.info("checkout: "), l5);
    assert_eq!(c.info("shared-head: "), s3);
    c.verify();
    // Redo goes back to the carried pair, and undo again to the tip.
    ok(c.verb("redo", &[]));
    assert_eq!(c.info("shared-head: "), s1);
    assert_eq!(c.info("checkout: "), l5);
    c.verify();
    ok(c.verb("undo", &[]));
    assert_eq!(c.info("shared-head: "), s3);
    c.verify();
    // A later shared commit from the tip carries the private file of the tip.
    std::fs::write(c.root.join("c"), b"sea change\n").unwrap();
    let out = ok(c.commit("shared", 6, &[]));
    assert_eq!(out.lines().count(), 2, "{out}");
    assert!(c.root.join("secret/plan").exists());
    c.verify();
    // A removal of a shared file stays pending through a private commit, and the next
    // shared commit records it.
    ok(c.verb("rm", &["--path", "c"]));
    std::fs::write(c.root.join("secret/plan"), b"SECRET three\n").unwrap();
    let out = ok(c.commit("private", 7, &[]));
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    assert!(ok(c.verb("status", &[])).contains("D\tshared\t\"c\""));
    c.verify();
    let out = ok(c.commit("shared", 8, &[]));
    let shared = out
        .lines()
        .next()
        .unwrap()
        .strip_prefix("Recorded shared check-in: ")
        .unwrap();
    let files = ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
    assert!(files.starts_with("verified: 13 check-ins"), "{files}");
    assert_eq!(
        rows(
            &c.repo,
            &format!(
                "SELECT count(*) FROM mlink m JOIN blob b ON b.rid=m.mid JOIN filename f ON f.fnid=m.fnid WHERE b.uuid='{shared}' AND f.name='c' AND m.fid=0"
            ),
        ),
        ["1"]
    );
}

#[test]
/// The first private check-in may follow a shared check-in. It names that check-in as
/// its only parent, and `update prev` from it keeps it, since an update to a shared
/// version keeps the private files. A private commit
/// must be later than that check-in. A later shared commit must be later than the tip
/// of the private line too, though that tip is not its parent, and the refusal names
/// the tip and its date. Each refusal changes nothing.
fn the_first_private_check_in_follows_a_shared_one() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, v2, ..] = versions();
    c.stage(&[], &v1, "shared");
    let s1 = ok(c.commit("shared", 1, &[]));
    let s1 = s1.trim_end().rsplit(' ').next().unwrap().to_owned();
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    // A private commit with the date of the shared tip is refused before it reads a file.
    let before = snapshot(&c.repo);
    let error = refused(c.commit("private", 1, &[]), 1);
    assert!(
        error.starts_with("private manifest date must follow all parents: the parent "),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    let out = ok(c.commit("private", 3, &[]));
    assert_eq!(out.lines().count(), 1, "{out}");
    let l1 = out.trim_end().rsplit(' ').next().unwrap().to_owned();
    assert_eq!(c.info("private-head: "), l1);
    assert_eq!(c.info("shared-head: "), s1);
    c.verify();
    // `prev` of l1 is s1, and an update to s1 keeps the private file, which gives l1
    // again.
    let out = ok(c.verb("update", &["prev"]));
    assert!(out.ends_with("Already up-to-date.\n"), "{out}");
    assert_eq!(c.info("checkout: "), l1);
    assert_eq!(c.info("shared-head: "), s1);
    c.verify();
    // l1, the tip, has no next version.
    let error = refused(c.verb("update", &["next"]), 1);
    assert!(error.contains("no next version"), "{error}");
    assert!(c.root.join("p").exists());
    c.verify();
    // A shared commit between the two tips, or at the date of the private tip, is
    // refused, and the message names that tip and its date.
    c.stage(&v1, &v2, "shared");
    let before = snapshot(&c.repo);
    for second in [2, 3] {
        let error = refused(c.commit("shared", second, &[]), 1);
        assert_eq!(
            error,
            format!(
                "shared manifest date must follow the tip of the private line, {l1}, of 2026-11-20T00:00:03.000. \
                 A shared commit also writes the private check-in that includes it, after that tip. \
                 Commit again with a --date-override later than 2026-11-20T00:00:03.000, or leave it out to use the clock.\n"
            )
        );
        assert_eq!(snapshot(&c.repo), before);
    }
    let out = ok(c.commit("shared", 4, &[]));
    assert_eq!(out.lines().count(), 2, "{out}");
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
/// A private file may hold the bytes of a private issue artifact. A private commit then
/// uses that artifact as the file version, as `fossil commit` does, and `verify` and
/// `verify --issue` still pass. A shared commit of such a file is refused.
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
    ok(c.verb("scope", &["--scope", "private", "--path", "t"]));
    ok(c.commit("private", 1, &[]));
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
    // A move of the file to the shared scope would publish the issue, so the shared
    // commit refuses it.
    ok(c.verb("scope", &["--scope", "shared", "--path", "t"]));
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 2, &[]), 1);
    assert!(error.contains("private artifact"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    // A later version of the file names the artifact as its parent version.
    ok(c.verb("scope", &["--scope", "private", "--path", "t"]));
    std::fs::write(c.root.join("t"), b"changed\n").unwrap();
    ok(c.commit("private", 3, &[]));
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
/// Revert, undo and redo at a private check-in that holds files of both scopes keep
/// the scope of each file and the heads of the checkout. A later shared commit then
/// publishes no private file.
fn revert_undo_and_redo_keep_both_scopes_at_a_private_check_in() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.two_lines();
    let tip = &log[7];
    let shared_head = c.info("shared-head: ");
    let edited_a = b"edited shared\n".to_vec();
    let edited_plan = b"SECRET edited\n".to_vec();
    std::fs::write(c.root.join("a"), &edited_a).unwrap();
    std::fs::write(c.root.join("secret/plan"), &edited_plan).unwrap();
    let check = |edited: bool| {
        let status = ok(c.verb("status", &[]));
        let state = if edited { "E" } else { "R" };
        assert!(
            status.contains(&format!("{state}\tshared\t\"a\"")),
            "{status}"
        );
        assert!(
            status.contains(&format!("{state}\tprivate\t\"secret/plan\"")),
            "{status}"
        );
        let (a, plan) = if edited {
            (edited_a.clone(), edited_plan.clone())
        } else {
            (tip.2["a"].0.clone(), tip.2["secret/plan"].0.clone())
        };
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), a);
        assert_eq!(std::fs::read(c.root.join("secret/plan")).unwrap(), plan);
        assert_eq!(c.info("checkout: "), tip.0);
        assert_eq!(c.info("private-head: "), tip.0);
        assert_eq!(c.info("shared-head: "), shared_head);
        c.verify();
    };
    check(true);
    ok(c.verb("revert", &[]));
    check(false);
    ok(c.verb("undo", &[]));
    check(true);
    ok(c.verb("redo", &[]));
    check(false);
    ok(c.verb("undo", &[]));
    check(true);
    // A shared commit records the shared edit, and the private one stays private.
    let out = ok(c.commit("shared", 6, &[]));
    assert_eq!(out.lines().count(), 2, "{out}");
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM blob b JOIN mlink m ON m.fid=b.rid JOIN filename f ON f.fnid=m.fnid WHERE f.name='secret/plan' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",
        ),
        ["0"]
    );
    assert!(ok(c.verb("status", &[])).contains("E\tprivate\t\"secret/plan\""));
    c.verify();
}

#[test]
/// At a carried pair, an older shared check-in beside the private tip, revert, undo
/// and redo keep both heads and the private files, and a private commit there with no
/// change writes a private check-in that includes that shared check-in. Verify refuses
/// such an included check-in when it is private or on no shared branch.
fn revert_undo_and_redo_keep_a_carried_pair() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.two_lines();
    // The order of the log: L1, S1, L2, S2, L3, L4, S3, L5.
    let (s2, l5) = (&log[3], &log[7]);
    ok(c.verb("update", &[&s2.0]));
    let plan = l5.2["secret/plan"].0.clone();
    let check = |edited: bool| {
        assert_eq!(c.info("shared-head: "), s2.0);
        assert_eq!(c.info("private-head: "), l5.0);
        let a = if edited {
            b"edited\n".to_vec()
        } else {
            s2.2["a"].0.clone()
        };
        let p = if edited {
            b"SECRET edited\n".to_vec()
        } else {
            plan.clone()
        };
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), a);
        assert_eq!(std::fs::read(c.root.join("secret/plan")).unwrap(), p);
        c.verify();
    };
    check(false);
    std::fs::write(c.root.join("a"), b"edited\n").unwrap();
    std::fs::write(c.root.join("secret/plan"), b"SECRET edited\n").unwrap();
    check(true);
    ok(c.verb("revert", &[]));
    check(false);
    ok(c.verb("undo", &[]));
    check(true);
    ok(c.verb("redo", &[]));
    check(false);
    // A private commit with no change records the check-in that includes S2.
    let out = ok(c.commit("private", 9, &[]));
    let l6 = recorded(&out, "Recorded private check-in: ");
    let cards = rows(
        &c.repo,
        &format!(
            "SELECT group_concat(p.uuid, ' ') FROM (SELECT b.uuid FROM plink k JOIN blob b ON b.rid=k.pid WHERE k.cid=(SELECT rid FROM blob WHERE uuid='{l6}') ORDER BY k.isprim DESC) p"
        ),
    );
    assert_eq!(cards, [format!("{} {}", l5.0, s2.0)]);
    assert_eq!(c.info("shared-head: "), s2.0);
    c.verify();
    // The included S of the tip is S2. An S2 that is private, or on no shared branch,
    // is refused before the walk meets it: a private S2 by the rule of the public
    // artifacts, since the public check-in after it names it as a parent, and one on no
    // shared branch by the check of the native rows.
    let s2_rid = format!("(SELECT rid FROM blob WHERE uuid='{}')", s2.0);
    for (case, message, statements) in [
        (
            "private",
            "as a parent",
            format!("INSERT INTO private(rid) VALUES({s2_rid})"),
        ),
        (
            "private beside another shared head",
            "public content has a private delta source",
            format!(
                "INSERT INTO private(rid) VALUES({s2_rid}); UPDATE g_checkout SET shared_head='{}'",
                log[6].0
            ),
        ),
        (
            "on no shared branch",
            "recording native projection differs",
            format!(
                "DELETE FROM tagxref WHERE rid={s2_rid} AND tagid=(SELECT tagid FROM tag WHERE tagname='sym-trunk')"
            ),
        ),
    ] {
        let copy = c.home.join("tampered.fossil");
        std::fs::copy(&c.repo, &copy).unwrap();
        sql(&copy, &statements);
        let before = std::fs::read(&copy).unwrap();
        let output = c.run(&["v", "verify", "--repository", copy.to_str().unwrap()]);
        assert!(!output.status.success(), "{case}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(message), "{case}: {stderr}");
        assert_eq!(std::fs::read(&copy).unwrap(), before, "{case}");
        std::fs::remove_file(&copy).unwrap();
    }
}

#[test]
/// With no private line, a shared commit that starts a branch and withdraws a file
/// writes the first private check-in beside the first check-in of the branch, and
/// verify proves both, whatever the order of the names of their tags.
fn a_shared_branch_with_a_withdrawal_starts_the_private_line() {
    for name in ["rel", "abc"] {
        let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
        let files = vec![
            ("s".to_owned(), b"s1\n".to_vec(), false),
            ("u".to_owned(), b"u1\n".to_vec(), false),
        ];
        c.stage(&[], &files, "shared");
        ok(c.commit("shared", 1, &[]));
        ok(c.verb("scope", &["--scope", "private", "--path", "u"]));
        let out = ok(c.commit("shared", 2, &["--branch", name]));
        let s1 = recorded(&out, "Recorded shared check-in: ");
        let l1 = recorded(&out, "Recorded private check-in: ");
        let tags = rows(
            &c.repo,
            "SELECT t.tagname FROM tag t WHERE t.tagid>12 ORDER BY t.tagid",
        );
        assert_eq!(tags[0], format!("sym-{name}"), "{tags:?}");
        assert!(tags[1].starts_with("sym-gossil-private/"), "{tags:?}");
        assert_eq!(
            rows(
                &c.repo,
                &format!(
                    "SELECT count(*) FROM private JOIN blob USING(rid) WHERE uuid IN ('{s1}','{l1}')"
                )
            ),
            ["1"]
        );
        assert_eq!(std::fs::read(c.root.join("u")).unwrap(), b"u1\n");
        c.verify();
    }
}

/// Set the modification time of a file, as `touch -d` does.
fn set_mtime(path: &Path, time: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

/// Wait until the system clock is at least `seconds` past `time`.
fn wait_past(time: std::time::SystemTime, seconds: u64) {
    let until = time + std::time::Duration::from_secs(seconds);
    while std::time::SystemTime::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[test]
/// A commit of one scope does not read the files of the other scope. So before it
/// stores its racy stamp, it sets the time 0 on each racy record of the other scope.
/// An edit of the other scope that kept the size and the time of its file then stays
/// pending, and the next commit of that scope records it.
fn a_commit_keeps_a_racy_edit_of_the_other_scope_pending() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"pub1\n").unwrap();
    ok(c.verb("add", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    ok(c.commit("shared", 1, &[]));
    // The private file has a time 3 seconds after the start of the commit, so its
    // record is racy however slow the commit is to start.
    std::fs::write(c.root.join("p"), b"aaaa\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    let before = std::time::SystemTime::now() + std::time::Duration::from_secs(3);
    set_mtime(&c.root.join("p"), before);
    ok(c.commit("private", 2, &[]));
    // An edit of the same size, with the time of the record.
    std::fs::write(c.root.join("p"), b"bbbb\n").unwrap();
    set_mtime(&c.root.join("p"), before);
    assert!(ok(c.verb("status", &[])).contains("E\tprivate\t\"p\""));
    // A shared commit whose stamp is far past the time of the private record.
    wait_past(before, 3);
    std::fs::write(c.root.join("s"), b"pub2\n").unwrap();
    let shared_time = std::time::SystemTime::now() + std::time::Duration::from_secs(3);
    set_mtime(&c.root.join("s"), shared_time);
    ok(c.commit("shared", 3, &[]));
    assert!(ok(c.verb("status", &[])).contains("E\tprivate\t\"p\""));
    c.verify();
    // The mirror: a racy edit of the shared file stays pending through a private
    // commit, which records the private edit.
    std::fs::write(c.root.join("s"), b"pub3\n").unwrap();
    set_mtime(&c.root.join("s"), shared_time);
    wait_past(shared_time, 3);
    let out = ok(c.commit("private", 4, &[]));
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("E\tshared\t\"s\""), "{status}");
    assert!(status.contains("R\tprivate\t\"p\""), "{status}");
    c.verify();
    let out = ok(c.commit("shared", 5, &[]));
    assert_eq!(out.lines().count(), 2, "{out}");
    assert!(ok(c.verb("status", &[])).contains("R\tshared\t\"s\""));
    // The tips hold both edits.
    ok(c.verb("update", &["trunk"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"pub3\n");
    ok(c.verb("update", &[]));
    assert_eq!(std::fs::read(c.root.join("p")).unwrap(), b"bbbb\n");
    c.verify();
}

#[test]
/// A timeline page of `-n` entries after `--offset` entries is the same slice of the
/// whole timeline of both lines, at each offset.
fn timeline_pages_across_both_lines_are_slices_of_the_whole() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.two_lines();
    let whole = timeline(&c);
    assert_eq!(whole.len(), 9);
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

#[test]
/// A dry run of a shared commit from the private tip names the shared check-in and the
/// private check-in that includes it, and writes no byte. The commit then records
/// those two check-ins.
fn a_dry_run_of_a_paired_commit_names_both_check_ins_and_writes_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.two_lines();
    std::fs::write(c.root.join("c"), b"sea change\n").unwrap();
    let before = std::fs::read(&c.repo).unwrap();
    let dry = ok(c.commit("shared", 6, &["--dry-run"]));
    assert_eq!(std::fs::read(&c.repo).unwrap(), before);
    let last = dry.lines().last().unwrap();
    let names = last
        .strip_prefix("Dry run, nothing recorded: the commit would record the shared check-in ")
        .unwrap();
    let (shared, private) = names.split_once(" and the private check-in ").unwrap();
    assert!(dry.starts_with("PUBLISH c\n"), "{dry}");
    let out = ok(c.commit("shared", 6, &[]));
    assert_eq!(
        out,
        format!("Recorded shared check-in: {shared}\nRecorded private check-in: {private}\n")
    );
    c.verify();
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
/// `verify` proves the rules of two lines, and each of its refusals changes no byte.
///
/// It refuses each of these:
///
/// - a private check-in of a shared commit with another receipt
/// - a missing or extra merge link
/// - a changed or missing aux file link
/// - a file link of a merge whose parent is no longer -1
/// - a lost leaf of either line, or an extra leaf
/// - a private check-in out of `private`
/// - a shared file of a private check-in in `private`
/// - a private file out of `private`
/// - a changed branch tag
/// - a public check-in as the private head
/// - a scope that differs from the line
fn verify_refuses_each_broken_rule_of_two_lines() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let log = c.two_lines();
    let rid = |index: usize| format!("(SELECT rid FROM blob WHERE uuid='{}')", log[index].0);
    // The order of the log: L1, S1, L2, S2, L3, L4, S3, L5.
    let (l1, s1, l2, s2, l3, l4, l5) = (rid(0), rid(1), rid(2), rid(3), rid(4), rid(5), rid(7));
    let secret = "(SELECT fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='secret/plan' LIMIT 1)";
    let shared_file =
        "(SELECT fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='a' LIMIT 1)";
    for (case, message, statements) in [
        (
            "a paired private check-in with a later receipt",
            "recording exact receipt sequence",
            format!("UPDATE blob SET rcvid=rcvid+1 WHERE rid={l2}"),
        ),
        (
            "a paired private check-in with no merge link",
            "recording native projection differs",
            format!("DELETE FROM plink WHERE cid={l2} AND isprim=0"),
        ),
        (
            "a merge link to another shared check-in",
            "recording native projection differs",
            format!("UPDATE plink SET pid={s1} WHERE cid={l4} AND isprim=0"),
        ),
        (
            "an extra merge link",
            "recording native projection differs",
            format!(
                "INSERT INTO plink(pid,cid,isprim,mtime,baseid) VALUES({s1},{l4},0,(SELECT mtime FROM event WHERE objid={l4}),NULL)"
            ),
        ),
        (
            "an aux file link deleted",
            "recording native projection differs",
            "DELETE FROM mlink WHERE isaux=1".to_owned(),
        ),
        (
            "an aux file link made primary",
            "recording native projection differs",
            "UPDATE mlink SET isaux=0 WHERE isaux=1".to_owned(),
        ),
        (
            "a file link of a merge with parent 0",
            "recording native projection differs",
            format!("UPDATE mlink SET pid=0 WHERE mid={l3} AND pid=-1"),
        ),
        (
            "the shared tip out of leaf",
            "recording exact paired parents",
            format!(
                "DELETE FROM leaf WHERE rid=(SELECT rid FROM blob WHERE uuid='{}')",
                log[6].0
            ),
        ),
        (
            "the private tip out of leaf",
            "recording checkout version is not on the private line",
            format!("DELETE FROM leaf WHERE rid={l5}"),
        ),
        (
            "an older private check-in as a leaf",
            "recording private line has two tips",
            format!("INSERT INTO leaf(rid) VALUES({l4})"),
        ),
        (
            "a private check-in out of private",
            "public content has a private delta source",
            format!("DELETE FROM private WHERE rid={l1}"),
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
            "recording native projection differs",
            format!("UPDATE tagxref SET value='other' WHERE tagid=8 AND rid={l3}"),
        ),
        (
            "a shared check-in as the private head",
            "unsupported recording checkout state",
            format!("UPDATE g_checkout SET combined_head='{}'", log[6].0),
        ),
        (
            "a recorded private file with no scope",
            "recording historical private scope missing",
            "DELETE FROM g_path_scope WHERE path='secret/plan'".to_owned(),
        ),
        (
            "a recorded shared file with no scope",
            "recording historical private scope missing",
            "DELETE FROM g_path_scope WHERE path='a'".to_owned(),
        ),
        (
            "a first private check-in with the receipt of a later shared one",
            "recording exact receipt sequence",
            format!("UPDATE blob SET rcvid=(SELECT rcvid FROM blob WHERE rid={s1}) WHERE rid={l1}"),
        ),
        (
            "an older shared head that the tracked rows do not hold",
            "recording tracked/manifest mismatch",
            format!("UPDATE g_checkout SET shared_head='{}'", log[3].0),
        ),
        (
            "a shared check-in with the date of its child",
            "recording native projection differs",
            format!("UPDATE event SET mtime=mtime+1.0/86400 WHERE objid={s2}"),
        ),
    ] {
        let copy = c.home.join("tampered.fossil");
        std::fs::copy(&c.repo, &copy).unwrap();
        sql(&copy, &statements);
        let before = std::fs::read(&copy).unwrap();
        let output = c.run(&["v", "verify", "--repository", copy.to_str().unwrap()]);
        assert!(!output.status.success(), "{case}: {output:?}");
        assert!(output.stdout.is_empty(), "{case}");
        let stderr = String::from_utf8_lossy(&output.stderr);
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

/// Run `verify` and a shared commit, and require both to refuse with `words` and the
/// file to keep every byte. Both run before the check fails, so a change of the rule
/// that stops one of them shows at each.
/// # Panics
/// Panics with each run that did not refuse with `words`.
fn refused_at_both(c: &Checkout, case: &str, words: &str) {
    let before = std::fs::read(&c.repo).unwrap();
    let verify = c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]);
    std::fs::write(c.root.join("c"), b"sea once more\n").unwrap();
    let shared = c.commit("shared", 9, &[]);
    let private = c.commit("private", 9, &[]);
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
        ("commit --scope shared", shared),
        ("commit --scope private", private),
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
    c.two_lines();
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
    ok(c.commit("shared", 9, &[]));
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
    ok(c.commit("shared", 9, &[]));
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
    ok(c.verb("scope", &["--scope", "shared", "--path", "k"]));
    ok(c.commit("shared", 10, &[]));
    assert_eq!(
        rows(
            &c.repo,
            "SELECT b.uuid FROM mlink m JOIN blob b ON b.rid=m.fid JOIN filename f ON f.fnid=m.fnid WHERE f.name='k'",
        ),
        cluster_hash
    );
    c.verify();
    std::fs::write(c.root.join("k"), b"no longer a cluster\n").unwrap();
    ok(c.commit("shared", 11, &[]));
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
    big.stage(&[], &files, "shared");
    ok(big.commit("shared", 1, &[]));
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
    ok(big.commit("shared", 2, &[]));
    big.verify();
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Stock Fossil reads two lines that `gos` recorded, with shared check-ins beside
/// private files. The test checks five results:
///
/// 1. `fossil rebuild` of a copy gives the same native rows. The one difference is the
///    time fudge of a rebuild, which moves the `event` time of each shared check-in whose
///    private check-in has its date 25 ms earlier, as `fossil rebuild` does with any
///    parent and child of one date. `fossil test-integrity` finds no error.
/// 2. `fossil open` of a copy at each check-in of both lines gives the tree of
///    `gos v checkout`.
/// 3. Each form of a stock clone, `fossil clone FILE` and `fossil clone file://FILE`,
///    holds each shared check-in, and no private hash, path, branch name or comment,
///    no `private` row and no `g_` table.
/// 4. A `fossil push --once` from the Gossil repository file to such a clone, after a
///    later shared commit, sends the new shared check-in and nothing private.
/// 5. `verify`, a commit of each scope and an update still pass after the push.
fn stock_fossil_reads_shared_commits_beside_private_files() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let log = c.two_lines();
    c.verify();
    let repo_text = c.repo.to_str().unwrap().to_owned();
    let private: Vec<&str> = log.iter().filter(|e| e.1).map(|e| e.0.as_str()).collect();
    let shared: Vec<&str> = log.iter().filter(|e| !e.1).map(|e| e.0.as_str()).collect();
    // Result 1: a rebuild gives the same rows, apart from its time fudge.
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    fossil_ok(&fossil, &home, &home, &["rebuild", &rebuilt_text]);
    let fudged = rows(
        &rebuilt,
        "SELECT b.uuid,(e.omtime-e.mtime)*86400000.0 FROM event e JOIN blob b ON b.rid=e.objid WHERE e.mtime<>e.omtime ORDER BY b.uuid",
    );
    let mut paired: Vec<&str> = shared.clone();
    paired.sort_unstable();
    assert_eq!(
        fudged
            .iter()
            .map(|row| row.split('|').next().unwrap())
            .collect::<Vec<_>>(),
        paired
    );
    for row in &fudged {
        let shift: f64 = row.split('|').nth(1).unwrap().parse().unwrap();
        assert!((20.0..=30.0).contains(&shift), "{row}");
    }
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["sql", "-R", &rebuilt_text, "UPDATE event SET mtime=omtime"],
    );
    assert_eq!(native(&c.repo, &[]), native(&rebuilt, &[]));
    for repo in [&repo_text, &rebuilt_text] {
        let integrity = fossil_ok(&fossil, &home, &home, &["test-integrity", "-R", repo]);
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    }
    // Result 2: stock Fossil opens a copy at each check-in of both lines.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    for (index, (hash, _, files)) in log.iter().enumerate() {
        let opened = home.join(format!("opened-{index}"));
        std::fs::create_dir(&opened).unwrap();
        fossil_ok(
            &fossil,
            &home,
            &opened,
            &["open", &copy_text, hash, "--force"],
        );
        ok(c.verb("checkout", &[hash]));
        // At a shared check-in, the Gossil checkout also keeps the private files.
        let ours = shared_part(&c, hash);
        assert_eq!(tree(&opened), ours, "{hash}");
        assert_eq!(ours, *files, "{hash}");
        fossil_ok(&fossil, &home, &opened, &["close", "--force"]);
    }
    ok(c.verb("update", &["tip"]));
    // Result 3: both forms of a stock clone hold the shared check-ins and nothing
    // private.
    let private_names: Vec<String> = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    assert!(private_names.len() >= private.len());
    let branch = rows(
        &c.repo,
        "SELECT value FROM tagxref WHERE tagid=8 AND value<>'trunk' LIMIT 1",
    );
    assert!(branch[0].starts_with("gossil-private/"), "{branch:?}");
    let leaks = |clone: &Path| {
        let clone_text = clone.to_str().unwrap().to_owned();
        let timeline = fossil_ok(
            &fossil,
            &home,
            &home,
            &["timeline", "-R", &clone_text, "-n", "100", "-F", "%H %c"],
        );
        for hash in &shared {
            assert!(timeline.contains(hash), "{timeline}");
        }
        let names = rows(clone, "SELECT uuid FROM blob");
        for name in &private_names {
            assert!(!names.contains(name), "{name}");
        }
        assert!(!timeline.contains("SECRET"), "{timeline}");
        assert_eq!(rows(clone, "SELECT count(*) FROM private"), ["0"]);
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'g\\_%' ESCAPE '\\'"
            ),
            ["0"]
        );
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM filename WHERE name LIKE 'secret%'"
            ),
            ["0"]
        );
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM tag WHERE tagname LIKE '%gossil-private%'"
            ),
            ["0"]
        );
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM event WHERE comment LIKE '%SECRET%'"
            ),
            ["0"]
        );
        // No artifact of the clone holds a private hash, path, branch or comment.
        let held = fossil_ok(
            &fossil,
            &home,
            &home,
            &[
                "sql",
                "-R",
                &clone_text,
                "SELECT count(*) FROM blob WHERE CAST(content(uuid) AS TEXT) LIKE '%SECRET%' OR CAST(content(uuid) AS TEXT) LIKE '%secret/%' OR CAST(content(uuid) AS TEXT) LIKE '%gossil-private%'",
            ],
        );
        assert_eq!(held.trim(), "0", "{held}");
        for name in &private_names {
            let held = fossil_ok(
                &fossil,
                &home,
                &home,
                &[
                    "sql",
                    "-R",
                    &clone_text,
                    &format!(
                        "SELECT count(*) FROM blob WHERE instr(CAST(content(uuid) AS TEXT),'{name}')>0"
                    ),
                ],
            );
            assert_eq!(held.trim(), "0", "{name}");
        }
        let integrity = fossil_ok(
            &fossil,
            &home,
            &home,
            &["test-integrity", "-R", &clone_text],
        );
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    };
    let plain = home.join("plain.fossil");
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["clone", &repo_text, plain.to_str().unwrap()],
    );
    leaks(&plain);
    let url = home.join("url.fossil");
    fossil_ok(
        &fossil,
        &home,
        &home,
        &[
            "clone",
            &format!("file://{repo_text}"),
            url.to_str().unwrap(),
        ],
    );
    leaks(&url);
    let cloned = home.join("cloned");
    std::fs::create_dir(&cloned).unwrap();
    fossil_ok(
        &fossil,
        &home,
        &cloned,
        &["open", url.to_str().unwrap(), "trunk", "--force"],
    );
    assert_eq!(tree(&cloned), expected(&versions()[2]));
    fossil_ok(&fossil, &home, &cloned, &["close", "--force"]);
    // Result 4: a push to the stock clone sends a later shared check-in and nothing
    // private.
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["remote", "off", "-R", plain.to_str().unwrap()],
    );
    std::fs::write(c.root.join("c"), b"sea change\n").unwrap();
    std::fs::write(c.root.join("secret/plan"), b"SECRET three\n").unwrap();
    let out = ok(c.commit("shared", 6, &[]));
    let later = out
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Recorded shared check-in: "))
        .unwrap()
        .to_owned();
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["push", plain.to_str().unwrap(), "-R", &repo_text, "--once"],
    );
    let mut all_shared = shared.clone();
    all_shared.push(&later);
    let private_names = rows(
        &c.repo,
        "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
    );
    let names = rows(&plain, "SELECT uuid FROM blob");
    assert!(names.contains(&later));
    for name in &private_names {
        assert!(!names.contains(name), "{name}");
    }
    leaks(&plain);
    // Result 5: the Gossil repository still verifies, commits and updates.
    c.verify();
    let out = ok(c.commit("private", 7, &[]));
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    c.verify();
    ok(c.verb("update", &["trunk"]));
    c.verify();
    ok(c.verb("update", &["tip"]));
    assert_eq!(
        std::fs::read(c.root.join("secret/plan")).unwrap(),
        b"SECRET three\n"
    );
    c.verify();
}

/// Give the hash at the end of the first output line that starts with `prefix`.
fn recorded(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("no {prefix:?} in {output}"))
        .to_owned()
}

/// Count the blobs with the bytes `content` that the `private` table holds, and those
/// that it does not.
fn classes(repo: &Path, content: &[u8]) -> (String, String) {
    let all = rows(
        repo,
        &format!(
            "SELECT (SELECT count(*) FROM private p WHERE p.rid=b.rid) FROM blob b WHERE b.uuid=lower('{}')",
            hash(content)
        ),
    );
    let private = all.iter().filter(|value| *value == "1").count();
    (private.to_string(), (all.len() - private).to_string())
}

/// Give the SHA3-256 name of some bytes, as Fossil names an artifact.
fn hash(content: &[u8]) -> String {
    gossil::content_hash::hex(&gossil::content_hash::sha3(content, 256).unwrap())
}

#[test]
/// A named private file moves to the shared scope. Status shows the move, and update
/// and undo refuse it as an unsaved change. A dry run names the file and writes
/// nothing. The shared commit publishes the current bytes of the file alone, and its
/// earlier private versions stay private. A named shared file then moves back: the
/// next shared commit leaves it out of trunk, and the private line keeps it.
fn a_named_file_moves_to_the_shared_scope_and_back() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    ok(c.commit("shared", 1, &[]));
    std::fs::write(c.root.join("p"), b"SECRET one\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    ok(c.commit("private", 2, &[]));
    std::fs::write(c.root.join("p"), b"SECRET two\n").unwrap();
    ok(c.commit("private", 3, &[]));
    // The bytes to publish are a pending edit.
    std::fs::write(c.root.join("p"), b"public three\n").unwrap();
    ok(c.verb("scope", &["--scope", "shared", "--path", "p"]));
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("E\tprivate>shared\t\"p\""), "{status}");
    assert!(status.contains("R\tshared\t\"a\""), "{status}");
    let before = snapshot(&c.repo);
    let error = refused(c.verb("update", &["trunk"]), 1);
    assert!(error.contains("  SCOPE    p (private>shared)"), "{error}");
    assert!(error.contains("gos v commit --scope shared"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    assert_eq!(std::fs::read(c.root.join("p")).unwrap(), b"public three\n");
    let report = ok(c.commit("shared", 4, &["-n"]));
    assert!(report.starts_with("PUBLISH p\n"), "{report}");
    assert_eq!(snapshot(&c.repo), before);
    let out = ok(c.commit("shared", 4, &[]));
    assert_eq!(out.lines().count(), 2, "{out}");
    let s2 = recorded(&out, "Recorded shared check-in: ");
    assert_eq!(
        classes(&c.repo, b"public three\n"),
        ("0".into(), "1".into())
    );
    for old in [&b"SECRET one\n"[..], b"SECRET two\n"] {
        assert_eq!(classes(&c.repo, old), ("1".into(), "0".into()));
    }
    // No public artifact is a delta of a private one.
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM delta WHERE rid NOT IN (SELECT rid FROM private) AND srcid IN (SELECT rid FROM private)"
        ),
        ["0"]
    );
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared\t\"p\""), "{status}");
    c.verify();
    // The shared file a moves to the private scope. Revert keeps the move.
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    let kept = std::fs::read(c.root.join("a")).unwrap();
    std::fs::write(c.root.join("a"), b"an edit to revert\n").unwrap();
    ok(c.verb("revert", &["--path", "a"]));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), kept);
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared>private\t\"a\""), "{status}");
    let before = snapshot(&c.repo);
    let report = ok(c.commit("shared", 5, &["-n"]));
    assert!(report.starts_with("WITHDRAW a\n"), "{report}");
    assert_eq!(snapshot(&c.repo), before);
    let out = ok(c.commit("shared", 5, &[]));
    assert!(
        out.ends_with("Now private: a. Each earlier shared check-in, and each clone of it, still holds its shared versions\n"),
        "{out}"
    );
    let s3 = recorded(&out, "Recorded shared check-in: ");
    assert_ne!(s3, s2);
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tprivate\t\"a\""), "{status}");
    c.verify();
    // The tip of trunk is the S of the private tip, so an update there keeps both.
    ok(c.verb("update", &["trunk"]));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), kept);
    assert_eq!(std::fs::read(c.root.join("p")).unwrap(), b"public three\n");
    ok(c.verb("update", &[]));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), kept);
    c.verify();
}

#[test]
/// A shared commit that withdraws a file when there is no private line writes the
/// first private check-in, whose only parent is the new shared check-in. An update to
/// the S before it, which holds the file as a shared file, is refused by name.
fn a_withdrawal_with_no_private_line_starts_one() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    let s1 = recorded(
        &ok(c.commit("shared", 1, &[])),
        "Recorded shared check-in: ",
    );
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    let out = ok(c.commit("shared", 2, &[]));
    assert_eq!(out.lines().count(), 3, "{out}");
    let s2 = recorded(&out, "Recorded shared check-in: ");
    let l1 = recorded(&out, "Recorded private check-in: ");
    assert_eq!(c.info("shared-head: "), s2);
    assert_eq!(c.info("private-head: "), l1);
    c.verify();
    let kept = std::fs::read(c.root.join("a")).unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.verb("update", &[&s1]), 1);
    assert!(
        error.contains("holds each of these paths as a shared file or directory, and the checkout keeps it as a private file:\n  a\n"),
        "{error}"
    );
    assert!(error.ends_with("Nothing was changed.\n"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), kept);
    assert_eq!(c.info("checkout: "), l1);
    c.verify();
}

#[test]
/// Two files swap scopes in one shared commit. The private check-in keeps the tree
/// of the one before it and includes the new shared check-in.
fn two_files_swap_scopes_in_one_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared\n").unwrap();
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "s", "--path", "p"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    ok(c.commit("shared", 1, &[]));
    ok(c.commit("private", 2, &[]));
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "p"]));
    let out = ok(c.commit("shared", 3, &[]));
    assert!(out.contains("Recorded private check-in: "), "{out}");
    assert!(out.contains("Now private: s."), "{out}");
    assert_eq!(classes(&c.repo, b"private\n"), ("0".into(), "1".into()));
    c.verify();
    // The tip of trunk is the S of the private tip, so an update there keeps s.
    ok(c.verb("update", &["trunk"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared\n");
    assert_eq!(std::fs::read(c.root.join("p")).unwrap(), b"private\n");
    c.verify();
}

#[test]
/// A file marked for removal keeps its scope, and a commit refuses a file that has
/// both a mark and a move. Revert of the path keeps the file and its move.
fn a_marked_file_and_a_move_are_refused_together() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    ok(c.commit("shared", 1, &[]));
    ok(c.verb("rm", &["--path", "a"]));
    let before = snapshot(&c.repo);
    let error = refused(c.verb("scope", &["--scope", "private", "--path", "a"]), 1);
    assert!(
        error.contains("\"a\" is marked for removal, so it keeps the shared scope"),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);
    // The move first, then the mark.
    ok(c.verb("revert", &["--path", "a"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    ok(c.verb("rm", &["--path", "a"]));
    let before = snapshot(&c.repo);
    for scope in ["shared", "private"] {
        let error = refused(c.commit(scope, 2, &[]), 1);
        assert!(
            error.contains("\"a\" is marked for removal and moves to the private scope"),
            "{scope}: {error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{scope}");
    }
    ok(c.verb("revert", &["--path", "a"]));
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared>private\t\"a\""), "{status}");
    c.verify();
}

#[test]
/// A private file that moves to the shared scope and is then marked by rm is refused by
/// both commits. The scope that would move it back is refused too, and names the revert
/// that keeps the file and its move. Each suggested command quotes a path with a space,
/// and following the steps removes the file with a private commit. A file of the shared
/// tip that moves to private and is marked gets the same refusal the other way.
fn a_marked_private_file_that_moves_to_shared_is_refused() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    // A shared check-in first, so the refusal reads a shared tip that does not hold
    // the private file.
    let shared = [("s".to_owned(), b"shared\n".to_vec(), false)];
    c.stage(&[], &shared, "shared");
    ok(c.commit("shared", 1, &[]));
    let notes = [("my notes".to_owned(), b"plans\n".to_vec(), false)];
    c.stage(&shared, &[shared[0].clone(), notes[0].clone()], "private");
    ok(c.commit("private", 2, &[]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "my notes"]));
    ok(c.verb("rm", &["--path", "my notes"]));
    let before = snapshot(&c.repo);
    for scope in ["shared", "private"] {
        let error = refused(c.commit(scope, 3, &[]), 1);
        assert!(
            error.starts_with("\"my notes\" is marked for removal and moves to the shared scope, so no commit can record both. Run gos v revert --path 'my notes', which keeps the file and its move. To remove the file instead, then run gos v scope --scope private --path 'my notes' and gos v rm --path 'my notes'"),
            "{scope}: {error}"
        );
        assert_eq!(snapshot(&c.repo), before, "{scope}");
    }
    // The scope that would undo the move names the file as one that moves, and not as
    // one that the next private commit removes.
    let error = refused(
        c.verb("scope", &["--scope", "private", "--path", "my notes"]),
        1,
    );
    assert_eq!(
        error,
        "\"my notes\" is marked for removal and moves to the shared scope, so no commit removes it and its scope cannot change. Run gos v revert --path 'my notes', which keeps the file and its move, then gos v scope --scope private --path 'my notes'; nothing was changed\n"
    );
    assert_eq!(snapshot(&c.repo), before);
    // Each step of the way out works.
    ok(c.verb("revert", &["--path", "my notes"]));
    let status = ok(c.verb("status", &[]));
    assert!(
        status.contains("R\tprivate>shared\t\"my notes\""),
        "{status}"
    );
    ok(c.verb("scope", &["--scope", "private", "--path", "my notes"]));
    ok(c.verb("rm", &["--path", "my notes"]));
    let out = ok(c.commit("private", 3, &[]));
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    assert_eq!(std::fs::read(c.root.join("my notes")).unwrap(), b"plans\n");
    c.verify();
    // The other way: a file of the shared tip moves to private and is marked. The
    // scope back to shared names the private move and the way out.
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    ok(c.verb("rm", &["--path", "s"]));
    let before = snapshot(&c.repo);
    let error = refused(c.verb("scope", &["--scope", "shared", "--path", "s"]), 1);
    assert_eq!(
        error,
        "\"s\" is marked for removal and moves to the private scope, so no commit removes it and its scope cannot change. Run gos v revert --path s, which keeps the file and its move, then gos v scope --scope shared --path s; nothing was changed\n"
    );
    assert_eq!(snapshot(&c.repo), before);
    ok(c.verb("revert", &["--path", "s"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared\t\"s\""), "{status}");
    c.verify();
}

#[test]
/// With no shared check-in, a private file that moves to the shared scope and is then
/// marked by rm is named as a file that moves. The scope that would move it back is
/// refused, and names the revert that keeps the file and its move.
fn a_marked_move_is_named_before_any_shared_check_in() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let notes = [("my notes".to_owned(), b"plans\n".to_vec(), false)];
    c.stage(&[], &notes, "private");
    ok(c.commit("private", 1, &[]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "my notes"]));
    ok(c.verb("rm", &["--path", "my notes"]));
    let before = snapshot(&c.repo);
    let error = refused(
        c.verb("scope", &["--scope", "private", "--path", "my notes"]),
        1,
    );
    assert_eq!(
        error,
        "\"my notes\" is marked for removal and moves to the shared scope, so no commit removes it and its scope cannot change. Run gos v revert --path 'my notes', which keeps the file and its move, then gos v scope --scope private --path 'my notes'; nothing was changed\n"
    );
    assert_eq!(snapshot(&c.repo), before);
}

#[test]
/// A private commit does not record a file on its way to the shared scope, nor a
/// file on its way to the private one. Both wait for the shared commit.
fn a_private_commit_leaves_each_move_to_the_shared_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared\n").unwrap();
    std::fs::write(c.root.join("p"), b"SECRET p\n").unwrap();
    std::fs::write(c.root.join("q"), b"SECRET q\n").unwrap();
    ok(c.verb("add", &["--path", "s", "--path", "p", "--path", "q"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    ok(c.verb(
        "scope",
        &["--scope", "private", "--path", "p", "--path", "q"],
    ));
    ok(c.commit("shared", 1, &[]));
    ok(c.commit("private", 2, &[]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    std::fs::write(c.root.join("p"), b"public p\n").unwrap();
    std::fs::write(c.root.join("s"), b"now private s\n").unwrap();
    std::fs::write(c.root.join("q"), b"SECRET q2\n").unwrap();
    let out = ok(c.commit("private", 3, &[]));
    assert_eq!(out.lines().count(), 1, "{out}");
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("E\tprivate>shared\t\"p\""), "{status}");
    assert!(status.contains("E\tshared>private\t\"s\""), "{status}");
    assert!(status.contains("R\tprivate\t\"q\""), "{status}");
    assert_eq!(classes(&c.repo, b"public p\n"), ("0".into(), "0".into()));
    c.verify();
    let out = ok(c.commit("shared", 4, &[]));
    assert_eq!(out.lines().count(), 3, "{out}");
    assert_eq!(classes(&c.repo, b"public p\n"), ("0".into(), "1".into()));
    // The shared commit keeps the recorded version of the withdrawn file, and its
    // edit stays pending for the next private commit.
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("R\tshared\t\"p\""), "{status}");
    assert!(status.contains("E\tprivate\t\"s\""), "{status}");
    ok(c.commit("private", 5, &[]));
    assert_eq!(
        classes(&c.repo, b"now private s\n"),
        ("1".into(), "0".into())
    );
    assert!(ok(c.verb("status", &[])).contains("R\tprivate\t\"s\""));
    c.verify();
}

#[test]
/// A private commit does not read a file that moves to the private scope, so it sets
/// the time 0 on its racy record before it stores its stamp. An edit that kept the
/// size and the time of the file then stays pending through the shared commit that
/// withdraws the file, and the next private commit records it. This holds for a
/// private commit that records another file and for one that has nothing to record.
fn a_private_commit_keeps_a_racy_edit_of_a_withdrawn_file_pending() {
    for record in [true, false] {
        let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
        // The record of s is racy however slow the commit is to start. The shared
        // commit sets the time 0 on the record of p, so the next private commit reads p.
        let before = std::time::SystemTime::now() + std::time::Duration::from_secs(3);
        std::fs::write(c.root.join("p"), b"private\n").unwrap();
        ok(c.verb("add", &["--path", "p"]));
        ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
        ok(c.commit("private", 1, &[]));
        std::fs::write(c.root.join("s"), b"pub1\n").unwrap();
        ok(c.verb("add", &["--path", "s"]));
        ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
        set_mtime(&c.root.join("s"), before);
        ok(c.commit("shared", 2, &[]));
        ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
        std::fs::write(c.root.join("s"), b"sec2\n").unwrap();
        set_mtime(&c.root.join("s"), before);
        wait_past(before, 3);
        // A private commit that records an edit, or that reads p, finds it unchanged
        // and stores its stamp all the same.
        if record {
            std::fs::write(c.root.join("p"), b"edited\n").unwrap();
        }
        let out = c.commit("private", 3, &[]);
        if record {
            ok(out);
        } else {
            let refusal = refused(out, 1);
            assert!(refusal.starts_with("No private changes"), "{refusal}");
        }
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("E\tshared>private\t\"s\""), "{status}");
        ok(c.commit("shared", 4, &[]));
        assert!(ok(c.verb("status", &[])).contains("E\tprivate\t\"s\""));
        ok(c.commit("private", 5, &[]));
        assert_eq!(classes(&c.repo, b"sec2\n"), ("1".into(), "0".into()));
        // The private file stays through an update to trunk.
        ok(c.verb("update", &["trunk"]));
        assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"sec2\n");
        ok(c.verb("update", &[]));
        assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"sec2\n");
        c.verify();
    }
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just shared-oracle"]
/// Result 5 of the shared oracle. A private file moves to the shared scope with bytes
/// equal to an older private version, and then a shared file moves to the private
/// scope. Fossil makes the same trunk commits: a commit of those bytes, which makes the
/// private blob public, and a delete. Each shared manifest of `gos` equals the one of
/// Fossil, and both publish the same blobs. After each move, a rebuild gives the same
/// native rows, both forms of a stock clone and a push hold exactly the public set with
/// no private hash, path or comment, and no public blob is a delta of a private one.
fn stock_fossil_matches_a_change_of_scope() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let repo_text = c.repo.to_str().unwrap().to_owned();
    let frepo = home.join("fossil.repo");
    std::fs::copy(&c.repo, &frepo).unwrap();
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let f = |dir: &Path, args: &[&str]| fossil_ok(&fossil, &home, dir, args);
    f(&work, &["open", &frepo_text, "--force"]);
    f(&work, &["settings", "repo-cksum", "0"]);
    f(&work, &["settings", "autosync", "0"]);
    let fcommit = |second: u32, comment: &str, extra: &[&str]| {
        let date = format!("2026-11-20 00:00:{second:02}");
        let mut args = vec![
            "commit",
            "-m",
            comment,
            "--user-override",
            "tester",
            "--no-warnings",
            "--hash",
            "--date-override",
            &date,
        ];
        args.extend_from_slice(extra);
        f(&work, &args);
    };
    let [v1, ..] = versions();
    let one = long(300, "draft one\n");
    let two = long(300, "draft two\n");
    let plan = b"SECRET plan\n".to_vec();
    // S1: the shared files, in both.
    c.stage(&[], &v1, "shared");
    let s1 = recorded(
        &ok(c.commit("shared", 1, &[])),
        "Recorded shared check-in: ",
    );
    write_files(&work, &v1);
    f(&work, &["add", "a", "d/b", "x"]);
    fcommit(1, "change 1", &[]);
    // Two private check-ins: the first version of notes/p becomes a delta of the second.
    for (dir, gos) in [(&c.root, true), (&work, false)] {
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::create_dir_all(dir.join("secret")).unwrap();
        std::fs::write(dir.join("notes/p"), &one).unwrap();
        std::fs::write(dir.join("secret/plan"), &plan).unwrap();
        if gos {
            ok(c.verb("add", &["--path", "notes/p", "--path", "secret/plan"]));
            ok(c.verb(
                "scope",
                &[
                    "--scope",
                    "private",
                    "--path",
                    "notes/p",
                    "--path",
                    "secret/plan",
                ],
            ));
            ok(c.commit_saying("private", 2, "SECRET first", &[]));
            std::fs::write(dir.join("notes/p"), &two).unwrap();
            ok(c.commit_saying("private", 3, "SECRET second", &[]));
        } else {
            f(&work, &["add", "notes/p", "secret/plan"]);
            fcommit(2, "SECRET first", &["--private"]);
            std::fs::write(dir.join("notes/p"), &two).unwrap();
            fcommit(3, "SECRET second", &[]);
        }
    }
    assert_eq!(
        rows(
            &c.repo,
            &format!(
                "SELECT count(*) FROM delta d JOIN blob b ON b.rid=d.rid JOIN private p ON p.rid=d.srcid WHERE b.uuid='{}'",
                hash(&one)
            )
        ),
        ["1"]
    );
    // The bytes of the first version go to trunk.
    std::fs::write(c.root.join("notes/p"), &one).unwrap();
    ok(c.verb("scope", &["--scope", "shared", "--path", "notes/p"]));
    let s2 = recorded(
        &ok(c.commit("shared", 4, &[])),
        "Recorded shared check-in: ",
    );
    f(&work, &["update", "trunk"]);
    std::fs::create_dir_all(work.join("notes")).unwrap();
    std::fs::write(work.join("notes/p"), &one).unwrap();
    f(&work, &["add", "notes/p"]);
    fcommit(4, "change 4", &[]);
    // The withdrawal of a: a delete on trunk, and the file stays in the private line.
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    let out = ok(c.commit("shared", 5, &[]));
    assert!(out.contains("Now private: a."), "{out}");
    let s3 = recorded(&out, "Recorded shared check-in: ");
    f(&work, &["rm", "a"]);
    fcommit(5, "change 5", &[]);
    // The same shared manifests, byte for byte.
    for hash in [&s1, &s2, &s3] {
        let mine = f(&home, &["artifact", hash, "-R", &repo_text]);
        let other = f(&home, &["artifact", hash, "-R", &frepo_text]);
        assert_eq!(mine, other, "{hash}");
    }
    let public = |repo: &Path| {
        rows(
            repo,
            "SELECT uuid FROM blob WHERE rid NOT IN (SELECT rid FROM private) AND size>=0 ORDER BY uuid",
        )
    };
    assert_eq!(public(&c.repo), public(&frepo));
    assert!(public(&c.repo).contains(&hash(&one)));
    assert!(!public(&c.repo).contains(&hash(&two)));
    // The trees of the shared line.
    ok(c.verb("update", &["trunk"]));
    let mut trunk = expected(&v1);
    trunk.remove("a");
    trunk.insert("notes/p".into(), (one.clone(), false));
    assert_eq!(shared_part(&c, &s3), trunk);
    assert!(c.root.join("a").exists());
    let ftrunk: BTreeMap<_, _> = tree(&work)
        .into_iter()
        .filter(|(path, _)| path != "a")
        .collect();
    assert_eq!(ftrunk, trunk);
    ok(c.verb("update", &[]));
    assert!(c.root.join("a").exists());
    c.verify();
    // The checks of the repository after both moves.
    assert_eq!(
        rows(
            &c.repo,
            "SELECT count(*) FROM delta WHERE rid NOT IN (SELECT rid FROM private) AND srcid IN (SELECT rid FROM private)"
        ),
        ["0"]
    );
    let rebuilt = home.join("rebuilt.fossil");
    std::fs::copy(&c.repo, &rebuilt).unwrap();
    let rebuilt_text = rebuilt.to_str().unwrap().to_owned();
    f(&home, &["rebuild", &rebuilt_text]);
    f(
        &home,
        &["sql", "-R", &rebuilt_text, "UPDATE event SET mtime=omtime"],
    );
    assert_eq!(native(&c.repo, &[]), native(&rebuilt, &[]));
    let held = |clone: &Path| {
        let clone_text = clone.to_str().unwrap().to_owned();
        let private_names = rows(
            &c.repo,
            "SELECT b.uuid FROM blob b JOIN private p ON p.rid=b.rid ORDER BY b.uuid",
        );
        assert_eq!(public(clone), public(&c.repo), "{clone_text}");
        let names = rows(clone, "SELECT uuid FROM blob");
        for name in &private_names {
            assert!(!names.contains(name), "{name}");
        }
        assert_eq!(rows(clone, "SELECT count(*) FROM private"), ["0"]);
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM filename WHERE name LIKE 'secret%'"
            ),
            ["0"]
        );
        assert_eq!(
            rows(
                clone,
                "SELECT count(*) FROM event WHERE comment LIKE '%SECRET%'"
            ),
            ["0"]
        );
        let leaked = f(
            &home,
            &[
                "sql",
                "-R",
                &clone_text,
                "SELECT count(*) FROM blob WHERE CAST(content(uuid) AS TEXT) LIKE '%SECRET%' OR CAST(content(uuid) AS TEXT) LIKE '%secret/%' OR CAST(content(uuid) AS TEXT) LIKE '%gossil-private%' OR CAST(content(uuid) AS TEXT) LIKE '%draft two%'",
            ],
        );
        assert_eq!(leaked.trim(), "0", "{clone_text}");
        for name in &private_names {
            let leaked = f(
                &home,
                &[
                    "sql",
                    "-R",
                    &clone_text,
                    &format!(
                        "SELECT count(*) FROM blob WHERE instr(CAST(content(uuid) AS TEXT),'{name}')>0"
                    ),
                ],
            );
            assert_eq!(leaked.trim(), "0", "{name}");
        }
        let integrity = f(&home, &["test-integrity", "-R", &clone_text]);
        assert!(integrity.contains(" 0 errors"), "{integrity}");
    };
    let plain = home.join("plain.fossil");
    f(&home, &["clone", &repo_text, plain.to_str().unwrap()]);
    held(&plain);
    let url = home.join("url.fossil");
    f(
        &home,
        &[
            "clone",
            &format!("file://{repo_text}"),
            url.to_str().unwrap(),
        ],
    );
    held(&url);
    // A push after one more move to the shared scope sends exactly the new public set.
    f(&home, &["remote", "off", "-R", plain.to_str().unwrap()]);
    ok(c.verb("scope", &["--scope", "shared", "--path", "a"]));
    let out = ok(c.commit("shared", 6, &[]));
    let s4 = recorded(&out, "Recorded shared check-in: ");
    f(
        &home,
        &["push", plain.to_str().unwrap(), "-R", &repo_text, "--once"],
    );
    assert!(public(&plain).contains(&s4));
    held(&plain);
    c.verify();
}

#[test]
/// A pending change of scope drops when `scope` names the file again with the scope
/// of its version. Nothing is recorded, status shows the plain scope, and update and
/// undo run again.
fn scope_with_the_scope_of_the_version_drops_a_change() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    ok(c.commit("shared", 1, &[]));
    std::fs::write(c.root.join("a"), b"an edit to revert\n").unwrap();
    ok(c.verb("revert", &["--path", "a"]));
    let before = snapshot(&c.repo);
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    assert!(ok(c.verb("status", &[])).contains("R\tshared>private\t\"a\""));
    refused(c.verb("update", &["trunk"]), 1);
    ok(c.verb("scope", &["--scope", "shared", "--path", "a"]));
    assert!(ok(c.verb("status", &[])).contains("R\tshared\t\"a\""));
    assert_eq!(
        rows(&c.repo, "SELECT scope FROM g_path_scope WHERE path='a'"),
        ["shared"]
    );
    // The heads, the blobs and the tracked rows are those before the change.
    let after = snapshot(&c.repo);
    let same = |rows: &[String]| -> Vec<String> {
        rows.iter()
            .filter(|row| !row.contains("|work|") && !row.starts_with("work|"))
            .cloned()
            .collect()
    };
    assert_eq!(same(&after), same(&before));
    // Undo brings back the reverted edit, and redo drops it again.
    ok(c.verb("undo", &[]));
    assert_eq!(
        std::fs::read(c.root.join("a")).unwrap(),
        b"an edit to revert\n"
    );
    ok(c.verb("redo", &[]));
    ok(c.verb("update", &["trunk"]));
    c.verify();
}

#[test]
/// The undo of a revert stays at the version, so it keeps a pending change of scope
/// and brings back the reverted edit. The undo of an update moves to another version,
/// so it refuses a pending change, and its refusal names only `gos v scope`, because a
/// commit would clear the saved state. After the change drops, the undo runs.
fn undo_keeps_a_change_of_scope_or_refuses_without_a_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("s"), b"shared\n").unwrap();
    std::fs::write(c.root.join("p"), b"private\n").unwrap();
    ok(c.verb("add", &["--path", "s", "--path", "p"]));
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    ok(c.commit("shared", 1, &[]));
    ok(c.commit("private", 2, &[]));
    // Undo of a revert, then redo, with a change of scope pending.
    std::fs::write(c.root.join("s"), b"valuable work\n").unwrap();
    ok(c.verb("scope", &["--scope", "shared", "--path", "p"]));
    ok(c.verb("revert", &["--path", "s"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared\n");
    ok(c.verb("undo", &[]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"valuable work\n");
    let status = ok(c.verb("status", &[]));
    assert!(status.contains("E\tshared\t\"s\""), "{status}");
    assert!(status.contains("R\tprivate>shared\t\"p\""), "{status}");
    ok(c.verb("redo", &[]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared\n");
    assert!(ok(c.verb("status", &[])).contains("R\tprivate>shared\t\"p\""));
    c.verify();
    // Undo of an update to another version refuses the change of scope.
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    std::fs::write(c.root.join("s"), b"shared two\n").unwrap();
    ok(c.commit("shared", 3, &[]));
    ok(c.verb("update", &["prev"]));
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared\n");
    ok(c.verb("scope", &["--scope", "private", "--path", "s"]));
    let before = snapshot(&c.repo);
    let error = refused(c.verb("undo", &[]), 1);
    assert!(error.contains("  SCOPE    s (shared>private)"), "{error}");
    assert!(
        error.contains("Drop each change of scope with gos v scope"),
        "{error}"
    );
    assert!(!error.contains("gos v commit"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    ok(c.verb("scope", &["--scope", "shared", "--path", "s"]));
    ok(c.verb("undo", &[]));
    assert!(c.root.join("p").exists());
    assert_eq!(std::fs::read(c.root.join("s")).unwrap(), b"shared two\n");
    c.verify();
}
