//! Check `gos v cat` through fresh processes.
//!
//! The tests record a history of private and shared check-ins, with a binary file, an
//! empty file, an executable file, a removed file and a file whose old versions are
//! stored as deltas. They print each file of each version by every name of a version,
//! and check the refusals with their exit statuses, and that a read changes no byte
//! of the repository.
//!
//! The ignored test `stock_fossil_cats_every_version` reads the same repository with
//! the pinned Fossil 2.29: `fossil cat -R` at every version of both lines, and
//! `fossil cat` in a Fossil checkout of a copy at each version. At a shared version the
//! Gossil checkout keeps the private files of the last private check-in, and `cat`
//! reads them there, where Fossil has no such file. Run it with `just cat-oracle`.
#[path = "support/closed_stdout.rs"]
mod closed_stdout;

use std::{
    collections::BTreeSet,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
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

/// One file of a version, with its path, bytes and executable bit.
type File = (&'static str, Vec<u8>, bool);

/// A text of many lines, so that an edit of one line stores the old version as a
/// delta of the new one.
fn long_text(edit: &str) -> Vec<u8> {
    let mut text: String = (0..400)
        .map(|n| format!("line {n} of the long file\n"))
        .collect();
    text.push_str(edit);
    text.into_bytes()
}

/// The files of each version of the fixture, with the scope of each commit.
///
/// The first two versions are private. The third publishes `README.md` in a shared
/// commit beside the private files. The last two edit the long file twice, so that
/// its first versions are deltas.
fn versions() -> Vec<(&'static str, Vec<File>)> {
    let bin = vec![0, 1, 2, 255, b'\n', 0, b'x'];
    let v1 = vec![
        ("a", b"one\n".to_vec(), false),
        ("bin", bin.clone(), false),
        ("d/deep", b"deep\n".to_vec(), false),
        ("empty", Vec::new(), false),
        ("long", long_text("first\n"), false),
        ("x", b"ex\n".to_vec(), true),
    ];
    let v2 = vec![
        ("a", b"two\n".to_vec(), false),
        ("bin", bin.clone(), false),
        ("c", b"sea, with no newline".to_vec(), false),
        ("empty", Vec::new(), false),
        ("long", long_text("first\n"), false),
        ("x", b"ex\n".to_vec(), true),
    ];
    let mut v3 = v2.clone();
    v3.push(("README.md", b"# Shared\n".to_vec(), false));
    let mut v4 = v3.clone();
    v4[4].1 = long_text("second\n");
    let mut v5 = v4.clone();
    v5[4].1 = long_text("third\n");
    v5[0].1 = b"five\n".to_vec();
    vec![
        ("private", v1),
        ("private", v2),
        ("shared", v3),
        ("private", v4),
        ("private", v5),
    ]
}

impl Checkout {
    /// Make a repository and register the checkout `work` at an empty root.
    fn new(binary: &'static str, group: &'static str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().to_owned();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo.gossil");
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
    fn command(&self, args: &[&str]) -> Command {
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
            .args(args);
        command
    }

    /// Run the executable and give its output.
    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// The arguments of one verb on the repository and the checkout `work`.
    fn args<'a>(&'a self, verb: &'a str, flags: &[&'a str]) -> Vec<&'a str> {
        let mut args = vec![self.group, verb];
        args.extend_from_slice(flags);
        args.extend_from_slice(&[
            "--repository",
            self.repo.to_str().unwrap(),
            "--checkout",
            "work",
        ]);
        args
    }

    /// Run one verb on the repository and the checkout `work`.
    fn verb(&self, verb: &str, flags: &[&str]) -> Output {
        self.run(&self.args(verb, flags))
    }

    /// Print files with `cat`.
    fn cat(&self, flags: &[&str]) -> Output {
        self.verb("cat", flags)
    }

    /// Record each version of [`versions`], and give the hash of each check-in that
    /// the commits print, the shared check-in included.
    fn history(&self) -> Vec<String> {
        let mut previous: Vec<File> = Vec::new();
        let mut hashes = Vec::new();
        for (index, (scope, files)) in versions().into_iter().enumerate() {
            let old: BTreeSet<&str> = previous.iter().map(|f| f.0).collect();
            let new: BTreeSet<&str> = files.iter().map(|f| f.0).collect();
            let gone: Vec<&str> = old.difference(&new).copied().collect();
            for path in &gone {
                std::fs::remove_file(self.root.join(path)).unwrap();
            }
            write_files(&self.root, &files);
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
            let date = format!("2026-11-20T00:00:{:02}.000", index + 1);
            let out = ok(self.verb(
                "commit",
                &[
                    "--scope",
                    scope,
                    "--all-tracked",
                    "--user",
                    "tester",
                    "--comment",
                    "change",
                    "--date-override",
                    &date,
                ],
            ));
            for line in out.lines() {
                let hash = line
                    .strip_prefix("Recorded private check-in: ")
                    .or_else(|| line.strip_prefix("Recorded shared check-in: "));
                hashes.extend(hash.map(str::to_owned));
            }
            previous = files;
        }
        hashes
    }

    /// Give each check-in of `log`, newest first, with the shared root last.
    fn log(&self) -> Vec<(String, bool)> {
        ok(self.verb("log", &["--limit", "0"]))
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                (
                    value["hash"].as_str().unwrap().to_owned(),
                    value["private"].as_bool().unwrap(),
                )
            })
            .collect()
    }
}

/// Write the files of a version into a folder.
fn write_files(root: &Path, files: &[File]) {
    for (path, bytes, exe) in files {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        let mode = if *exe { 0o755 } else { 0o644 };
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// Require success and give standard output as text.
fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Require success and give standard output as bytes, with nothing on stderr.
fn bytes(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    output.stdout
}

/// Require a refusal with an exit status, and give standard error.
fn refused(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// The bytes of a file of a version of [`versions`].
fn content(version: &[File], path: &str) -> Option<Vec<u8>> {
    version.iter().find(|f| f.0 == path).map(|f| f.1.clone())
}

#[test]
/// Each name of a version prints the files of that version, byte for byte, through
/// both executables and both group names.
fn cat_prints_each_version_through_every_alias() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gos"), "v"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    ] {
        let c = Checkout::new(binary, group);
        let hashes = c.history();
        assert_eq!(hashes.len(), 6, "{hashes:?}");
        let all = versions();
        // The commits print L1, L2, S, L3, L4 and L5, in that order.
        let private = [&hashes[0], &hashes[1], &hashes[3], &hashes[4], &hashes[5]];
        for (index, hash) in private.iter().enumerate() {
            for (path, _, _) in &all[all.len() - 1].1 {
                let want = content(&all[index].1, path);
                let out = c.cat(&["--path", path, "-r", hash]);
                match want {
                    Some(want) => assert_eq!(bytes(out), want, "{path} at {index}"),
                    None => assert_eq!(
                        refused(out, 1),
                        format!("file {path} does not exist in check-in {hash}\n")
                    ),
                }
            }
        }
        // The shared check-in holds only the shared file, and a prefix names it.
        assert_eq!(
            bytes(c.cat(&["--path", "README.md", "-r", &hashes[2][..10]])),
            b"# Shared\n"
        );
        assert_eq!(
            bytes(c.cat(&["--path", "README.md", "--revision", "trunk"])),
            b"# Shared\n"
        );
        assert_eq!(
            refused(c.cat(&["--path", "a", "-r", "trunk"]), 1),
            "file a does not exist in check-in trunk\n"
        );
        // With no -r, cat reads the version of the checkout, and current names it.
        let last = &all[4].1;
        for flags in [
            &[][..],
            &["-r", "current"],
            &["-r", "tip"],
            &["-r", "latest"],
        ] {
            let mut args = vec![
                "--path", "a", "--path", "long", "--path", "empty", "--path", "a",
            ];
            args.extend_from_slice(flags);
            let mut want = content(last, "a").unwrap();
            want.extend(content(last, "long").unwrap());
            want.extend(content(last, "a").unwrap());
            assert_eq!(bytes(c.cat(&args)), want, "{flags:?}");
        }
        assert_eq!(
            bytes(c.cat(&["--path", "long", "-r", "prev"])),
            long_text("second\n")
        );
        // After an update to the first version, cat reads that version, and next
        // names the second.
        ok(c.verb("update", &[&hashes[0]]));
        assert_eq!(bytes(c.cat(&["--path", "a"])), b"one\n");
        assert_eq!(bytes(c.cat(&["--path", "d/deep"])), b"deep\n");
        assert_eq!(bytes(c.cat(&["--path", "a", "-r", "next"])), b"two\n");
        assert_eq!(
            bytes(c.cat(&["--path", "long", "-r", "tip"])),
            long_text("third\n")
        );
        // An edit on disk does not change what cat prints.
        std::fs::write(c.root.join("a"), b"edited\n").unwrap();
        assert_eq!(bytes(c.cat(&["--path", "a"])), b"one\n");
        assert_eq!(refused(c.cat(&["--path", "c"]), 1), "no such file: c\n");
        // From a folder below the root, a path is still relative to the root, unlike
        // Fossil, which reads it from the current folder.
        let below = |flags: &[&str]| {
            let mut command = c.command(&c.args("cat", flags));
            command.current_dir(c.root.join("d")).output().unwrap()
        };
        assert_eq!(bytes(below(&["--path", "d/deep"])), b"deep\n");
        assert_eq!(bytes(below(&["--path", "a"])), b"one\n");
        assert_eq!(
            refused(below(&["--path", "deep"]), 1),
            "no such file: deep\n"
        );
    }
}

#[test]
/// Each refusal names its cause, prints nothing before it, and exits with its
/// status: 69 for a Fossil flag that this build lacks, 1 for the others.
fn refusals_name_the_cause() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    // At the shared root, before any commit, the checkout holds no file.
    assert_eq!(refused(c.cat(&["--path", "a"]), 1), "no such file: a\n");
    let hashes = c.history();
    for flag in ["-o", "--out", "-R"] {
        let out = c.cat(&["--path", "a", flag, "x"]);
        assert!(out.stdout.is_empty());
        assert_eq!(
            refused(out, 69),
            format!("gossil: cat does not support {flag} in this build\n")
        );
    }
    for (flags, words) in [
        (
            &["a"][..],
            "cat names each file with --path PATH, not \"a\"",
        ),
        (&[], "cat requires --path PATH"),
        (
            &["--path", "a", "-r", "zzzz"],
            "no check-in has the branch or tag name \"zzzz\"",
        ),
        (
            &["--path", "a", "-r", "abcdef0123"],
            "no version of the line of this checkout matches",
        ),
        (
            &["--path", "a", "-r", "tip", "-r", "tip"],
            "duplicate cat option -r",
        ),
        (&["--path", "../a"], "invalid tracking path"),
        (&["--path", "d"], "no such file: d"),
        (
            &["--path", "a", "-r", "next"],
            "the tip of its line, which has no next version",
        ),
    ] {
        let out = c.cat(flags);
        assert!(out.stdout.is_empty(), "{flags:?}");
        let error = refused(out, 1);
        assert!(error.contains(words), "{flags:?}: {error}");
    }
    // A later missing file leaves the files before it printed, as Fossil does.
    let out = c.cat(&["--path", "a", "--path", "nope", "--path", "x"]);
    assert_eq!(out.stdout, b"five\n");
    assert_eq!(refused(out, 1), "no such file: nope\n");
    let root = c.log().last().unwrap().0.clone();
    assert_eq!(
        refused(c.cat(&["--path", "a", "-r", &root]), 1),
        format!("file a does not exist in check-in {root}\n")
    );
    assert_eq!(hashes.len(), 6);
    // A checkout that was never opened has no locator.
    let elsewhere = c.run(&[
        "v",
        "cat",
        "--repository",
        c.repo.to_str().unwrap(),
        "--checkout",
        "other",
        "--path",
        "a",
    ]);
    assert_eq!(
        refused(elsewhere, 1),
        "explicit checkout conflicts with checkout locator\n"
    );
    // The help names the command.
    let help = ok(c.run(&["v", "cat", "--help"]));
    assert!(help.starts_with("Usage: gossil vcs cat --repository REPO --checkout ID --path PATH"));
}

/// Run one batch of SQL on a repository through its own connection.
fn sql(path: &Path, batch: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(batch)
                .await
                .unwrap();
        });
}

#[test]
/// Stored bytes that do not hash to the name of the file refuse the cat with the
/// cause, after the files before it, and change nothing.
fn cat_refuses_corrupt_content() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let hash = gossil::content_hash::hex(&gossil::content_hash::sha3(b"five\n", 256).unwrap());
    let wrong = gossil::content_hash::hex(&gossil::compression::pack(b"FIVE\n", -1).unwrap());
    sql(
        &c.repo,
        &format!("UPDATE blob SET content=x'{wrong}' WHERE uuid='{hash}'"),
    );
    let before = std::fs::read(&c.repo).unwrap();
    let out = c.cat(&["--path", "x", "--path", "a"]);
    assert_eq!(out.stdout, b"ex\n");
    let error = refused(out, 1);
    assert!(error.contains("hash mismatch"), "{error}");
    assert_eq!(std::fs::read(&c.repo).unwrap(), before);
}

#[test]
/// A read changes no byte of the repository, and a closed standard output exits 1
/// with the cause.
fn cat_changes_nothing_and_reports_a_closed_output() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let before = std::fs::read(&c.repo).unwrap();
    let files = || {
        let mut names: Vec<_> = std::fs::read_dir(&c.home)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let listed = files();
    bytes(c.cat(&["--path", "long", "-r", "prev", "--path", "bin"]));
    let output = closed_stdout::configure(c.command(&c.args("cat", &["--path", "long"])))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
        .wait_with_output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.to_ascii_lowercase().contains("broken pipe"),
        "{error}"
    );
    assert_eq!(std::fs::read(&c.repo).unwrap(), before);
    assert_eq!(files(), listed);
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
}

/// Give the paths that `status` prints with the private scope.
fn private_paths(status: Output) -> Vec<String> {
    ok(status)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            parts.next()?;
            let scope = parts.next()?;
            let path = parts.next()?.trim_matches('"');
            (scope == "private").then(|| path.to_owned())
        })
        .collect()
}

/// Run the pinned Fossil reference through jlog in a folder.
fn fossil(fossil: &Path, home: &Path, dir: &Path, args: &[&str]) -> Output {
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

/// Require the same bytes on stdout, the same status and the same refusal from `gos`
/// and from Fossil. Fossil prints a refusal with a final newline, as `gos` does.
fn same(ours: Output, theirs: Output, what: &str) {
    assert_eq!(
        ours.status.code(),
        theirs.status.code(),
        "{what}: {ours:?} {theirs:?}"
    );
    assert_eq!(ours.stdout, theirs.stdout, "{what}");
    assert_eq!(
        String::from_utf8_lossy(&ours.stderr),
        String::from_utf8_lossy(&theirs.stderr),
        "{what}"
    );
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just cat-oracle"]
/// Stock Fossil prints the same bytes as `gos v cat` for each file of each version
/// of both lines and of the root, by full hash and by prefix, and gives the same
/// refusal for a file that a version does not hold. In a Fossil checkout of a copy
/// at each version, `fossil cat` with no version and with `prev` prints what
/// `gos v cat` prints at the same version.
fn stock_fossil_cats_every_version() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let log = c.log();
    assert_eq!(log.len(), 7, "{log:?}");
    let repo = c.repo.to_str().unwrap().to_owned();
    let mut paths: Vec<&str> = versions()
        .iter()
        .flat_map(|v| v.1.iter().map(|f| f.0))
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths.push("never");
    let mut compared = 0;
    for (hash, _) in &log {
        for name in [hash.as_str(), &hash[..12]] {
            for path in &paths {
                let ours = c.cat(&["--path", path, "-r", name]);
                let theirs = fossil(
                    &binary,
                    &c.home,
                    &c.home,
                    &["cat", "-R", &repo, "-r", name, path],
                );
                same(ours, theirs, &format!("{path} at {name}"));
                compared += 1;
            }
        }
    }
    assert_eq!(compared, log.len() * 2 * paths.len());
    // A Fossil checkout of a copy at each version, beside the Gossil checkout there.
    let copy = c.home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let work = c.home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    let opened = fossil(
        &binary,
        &c.home,
        &work,
        &["open", &copy_text, &log[0].0, "--force"],
    );
    assert!(opened.status.success(), "{opened:?}");
    // At a shared check-in, the Gossil checkout keeps the private files of the last
    // private check-in, and `cat` of a current file reads them there, where Fossil has
    // no such file.
    let mut last = log[0].0.clone();
    for (hash, private) in &log {
        if *private {
            last = hash.clone();
        }
        let moved = fossil(&binary, &c.home, &work, &["checkout", hash, "--force"]);
        assert!(moved.status.success(), "{moved:?}");
        ok(c.verb("checkout", &[hash]));
        let kept = private_paths(c.verb("status", &[]));
        for path in &paths {
            let ours = c.cat(&["--path", path]);
            if !private && kept.iter().any(|p| p == path) {
                assert_eq!(
                    ours.stdout,
                    c.cat(&["--path", path, "-r", &last]).stdout,
                    "{path} at the checkout {hash}"
                );
                assert!(ours.status.success(), "{path} at the checkout {hash}");
                continue;
            }
            let theirs = fossil(&binary, &c.home, &work, &["cat", path]);
            same(ours, theirs, &format!("{path} at the checkout {hash}"));
            if hash != &log.last().unwrap().0 {
                let ours = c.cat(&["--path", path, "-r", "prev"]);
                let theirs = fossil(&binary, &c.home, &work, &["cat", "-r", "prev", path]);
                same(ours, theirs, &format!("{path} before the checkout {hash}"));
            }
        }
    }
    // Several files in one command print one after the other in both.
    let ours = c.cat(&[
        "--path", "a", "--path", "bin", "--path", "a", "-r", &log[0].0,
    ]);
    let theirs = fossil(
        &binary,
        &c.home,
        &c.home,
        &["cat", "-R", &repo, "-r", &log[0].0, "a", "bin", "a"],
    );
    same(ours, theirs, "three files");
    names_after_a_shared_commit(&binary, &c);
    ok(c.run(&["v", "verify", "--repository", &repo]));
}

/// After a shared commit S, which writes the private check-in L beside it with the
/// same date, the names `tip`, `latest` and `next` are known differences. `gos` takes
/// `tip` and `latest` as the private tip L, as `update` does, and Fossil takes `tip` as
/// S and has no `latest`. Without a checkout, Fossil has no `next`, and `gos` refuses
/// it at the tip. A file of both check-ins gives the same bytes in both.
fn names_after_a_shared_commit(binary: &Path, c: &Checkout) {
    ok(c.verb("checkout", &["tip"]));
    std::fs::write(c.root.join("README.md"), b"# Shared again\n").unwrap();
    ok(c.verb(
        "commit",
        &[
            "--scope",
            "shared",
            "--all-tracked",
            "--user",
            "tester",
            "--comment",
            "again",
            "--date-override",
            "2026-11-20T00:00:09.000",
        ],
    ));
    let copy = c.home.join("after-shared.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy = copy.to_str().unwrap().to_owned();
    let theirs = |name: &str, path: &str| {
        fossil(
            binary,
            &c.home,
            &c.home,
            &["cat", "-R", &copy, "-r", name, path],
        )
    };
    same(
        c.cat(&["--path", "README.md", "-r", "tip"]),
        theirs("tip", "README.md"),
        "a shared file at tip",
    );
    for name in ["tip", "latest"] {
        assert_eq!(
            bytes(c.cat(&["--path", "a", "-r", name])),
            b"five\n",
            "{name}"
        );
    }
    assert_eq!(
        refused(theirs("tip", "a"), 1),
        "file a does not exist in check-in tip\n"
    );
    assert_eq!(
        refused(theirs("latest", "a"), 1),
        "cannot resolve name: latest\n"
    );
    assert_eq!(
        refused(c.cat(&["--path", "a", "-r", "next"]), 1),
        "the checkout is at the tip of its line, which has no next version\n"
    );
    assert_eq!(
        refused(theirs("next", "a"), 1),
        "cannot resolve name: next\n"
    );
}
