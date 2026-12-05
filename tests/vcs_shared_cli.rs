//! Check shared commits on `trunk` through fresh processes.
//!
//! A checkout with no private line records public check-ins with
//! `gos v commit --scope shared`. The tests check the output, the dry run, the moves of
//! `update`, `checkout` and `revert` across trunk check-ins, the name `trunk`, and each
//! refusal with its exit status.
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
        let date = format!("2026-11-20T00:00:{second:02}.000");
        let comment = format!("change {second}");
        let mut flags = vec![
            "--scope",
            scope,
            "--all-tracked",
            "--user",
            "tester",
            "-m",
            &comment,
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
            "verified: 3 check-ins, 0 issues, 15 tables compared\n"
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
            assert!(entry.ends_with("\"private\":false}"), "{entry}");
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
/// in a shared commit and the other line exit 69, and a shared commit while a private
/// tip exists exits 1 with `would fork`.
fn refusals_name_the_cause_and_change_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let [v1, ..] = versions();
    c.stage(&[], &v1, "shared");
    let before = snapshot(&c.repo);
    for (flags, named) in [
        (vec!["--private"], "--private"),
        (vec!["--branch", "b"], "--branch"),
        (vec!["--tag", "t"], "--tag"),
        (vec!["--allow-fork"], "--allow-fork"),
        (vec!["--user-override", "u"], "--user-override"),
        (vec!["-w", "page"], "-w"),
        (vec!["a"], "FILE"),
        // Fossil also takes `--name=value`, and that form exits 69 too.
        (vec!["--branch=b"], "--branch"),
        (vec!["--tag=t"], "--tag"),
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
    // A private file stops a shared commit, and a shared file a private one.
    std::fs::write(c.root.join("p"), b"private notes\n").unwrap();
    ok(c.verb("add", &["--path", "p"]));
    ok(c.verb("scope", &["--scope", "private", "--path", "p"]));
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 1, &[]), 69);
    assert!(error.contains("\"p\" has the private scope"), "{error}");
    let error = refused(c.commit("private", 1, &[]), 69);
    assert!(error.contains("has the shared scope"), "{error}");
    assert_eq!(snapshot(&c.repo), before);
    // A path with no scope stops the commit with status 1, as before.
    ok(c.verb("rm", &["--path", "p"]));
    std::fs::write(c.root.join("u"), b"unscoped\n").unwrap();
    ok(c.verb("add", &["--path", "u"]));
    let error = refused(c.commit("shared", 1, &[]), 1);
    assert!(
        error.contains("recording requires explicit shared scope for every tracked path"),
        "{error}"
    );
    ok(c.verb("rm", &["--path", "u"]));
    // With a shared line, a private commit is refused.
    ok(c.commit("shared", 1, &[]));
    // A refusal of a shared manifest names a shared manifest.
    std::fs::write(c.root.join("x"), b"later\n").unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.commit("shared", 1, &[]), 1);
    assert_eq!(error, "shared manifest date must follow all parents\n");
    assert_eq!(snapshot(&c.repo), before);
    // So does the refusal of a shared commit with no tracked file.
    let empty = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let error = refused(empty.commit("shared", 1, &[]), 1);
    assert_eq!(error, "unsupported shared recording request\n");
    std::fs::write(c.root.join("x"), b"edit\n").unwrap();
    let before = snapshot(&c.repo);
    let error = refused(c.commit("private", 2, &[]), 69);
    assert!(
        error.contains("private commit beside shared check-ins"),
        "{error}"
    );
    assert_eq!(snapshot(&c.repo), before);

    // With a private line, a shared commit from the private tip is refused with 69,
    // and from the root, which would leave the private tip behind, with 1.
    let p = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    p.stage(&[], &v1, "private");
    let tip = ok(p.commit("private", 1, &[]));
    let tip = tip.trim_end().rsplit(' ').next().unwrap().to_owned();
    std::fs::write(p.root.join("x"), b"edit\n").unwrap();
    let before = snapshot(&p.repo);
    let error = refused(p.commit("shared", 2, &[]), 69);
    assert!(
        error.contains("shared commit beside private check-ins"),
        "{error}"
    );
    assert_eq!(snapshot(&p.repo), before);
    ok(p.verb("revert", &[]));
    ok(p.verb("update", &["trunk"]));
    assert_eq!(tree(&p.root), BTreeMap::new());
    p.stage(&[], &v1, "shared");
    // An edit of a file of the tip, and a file that the tip lacks.
    std::fs::write(p.root.join("x"), b"root edit\n").unwrap();
    std::fs::write(p.root.join("n"), b"new at the root\n").unwrap();
    ok(p.verb("add", &["--path", "n"]));
    ok(p.verb("scope", &["--scope", "shared", "--path", "n"]));
    let before = snapshot(&p.repo);
    let error = refused(p.commit("shared", 2, &[]), 1);
    assert!(error.starts_with("would fork"), "{error}");
    assert!(error.contains(&tip), "{error}");
    // The refusal names the way out, and each step of it works.
    assert!(
        error.contains(
            "To commit on the private line instead, run gos v revert, move each file added here aside, run gos v update tip,"
        ),
        "{error}"
    );
    assert!(
        error.contains("then commit with --scope private."),
        "{error}"
    );
    assert_eq!(snapshot(&p.repo), before);
    // An update alone refuses the pending additions, so the message starts with revert.
    let error = refused(p.verb("update", &["tip"]), 1);
    assert!(error.contains("unsaved changes"), "{error}");
    assert_eq!(snapshot(&p.repo), before);
    let kept = tree(&p.root);
    ok(p.verb("revert", &[]));
    assert_eq!(tree(&p.root), kept);
    let aside = p.home.join("aside");
    for path in kept.keys() {
        let target = aside.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::rename(p.root.join(path), target).unwrap();
    }
    ok(p.verb("update", &["tip"]));
    for path in kept.keys() {
        std::fs::rename(aside.join(path), p.root.join(path)).unwrap();
    }
    ok(p.verb("add", &["--path", "n"]));
    ok(p.verb("scope", &["--scope", "private", "--path", "n"]));
    assert!(ok(p.commit("private", 3, &[])).starts_with("Recorded private check-in: "));
    ok(p.verb("update", &["prev"]));
    ok(p.verb("update", &["tip"]));
    assert_eq!(tree(&p.root), kept);
    p.verify();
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
