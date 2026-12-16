//! Check `gos v update` and `gos v checkout` through fresh processes.
//!
//! The tests check the lines, the trees, the refusals with their exit statuses,
//! and the recovery of an update that did not finish.
//!
//! The ignored test `stock_fossil_matches_updates` runs the same history in the
//! pinned Fossil 2.29. It moves both checkouts forward and backward, to the root
//! too, and compares the lines and the trees, bytes and modes. It then opens a copy of the
//! Gossil repository with stock Fossil at each version and compares that tree with
//! `gos v checkout`. Run it with `just update-oracle`.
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

/// One file of a version, with its path, bytes and executable bit.
type File<'a> = (&'a str, &'a [u8], bool);

/// The first version.
const V1: &[File<'_>] = &[
    ("a", b"one\n", false),
    ("d/b", b"bee\n", false),
    ("m", b"mode\n", false),
    ("x", b"ex\n", true),
];
/// The second version, in which `d/b` goes, `c` and `d/e/f` come, and `m` becomes
/// executable.
const V2: &[File<'_>] = &[
    ("a", b"two\n", false),
    ("c", b"sea\n", false),
    ("d/e/f", b"deep\n", false),
    ("m", b"mode\n", true),
    ("x", b"ex\n", true),
];
/// The third version, in which `c` goes and `g` comes.
const V3: &[File<'_>] = &[
    ("a", b"three\n", false),
    ("d/e/f", b"deep\n", false),
    ("g", b"gee\n", false),
    ("m", b"mode\n", true),
    ("x", b"ex\n", true),
];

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
        args.extend_from_slice(&["--repository", &repo, "--checkout", "work"]);
        self.run(&args)
    }

    /// Commit a version over the previous one, and give the hash of the check-in.
    fn commit(&self, previous: &[File<'_>], files: &[File<'_>], second: u32) -> String {
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0).collect();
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
        }
        let date = format!("2026-11-20T00:00:{second:02}");
        ok(self.verb(
            "commit",
            &[
                "--user",
                "tester",
                "--comment",
                "change",
                "--date-override",
                &date,
            ],
        ))
        .strip_prefix("Recorded shared check-in: ")
        .expect("a check-in")
        .trim_end()
        .to_owned()
    }

    /// Commit the three versions on trunk, and give the hash of each.
    fn history(&self) -> Vec<String> {
        vec![
            self.commit(&[], V1, 1),
            self.commit(V1, V2, 2),
            self.commit(V2, V3, 3),
        ]
    }

    /// Run verify and require success.
    fn verify(&self) {
        ok(self.run(&[
            self.group,
            "verify",
            "--repository",
            self.repo.to_str().unwrap(),
        ]));
    }
}

/// Write the files of a version into a folder.
fn write_files(root: &Path, files: &[File<'_>]) {
    for (path, bytes, exe) in files {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        let mode = if *exe { 0o755 } else { 0o644 };
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// The files of a tree, each with its bytes and its mode or executable bit.
type Files = BTreeMap<String, (Vec<u8>, u32)>;

/// Read a tree, without the checkout files of Gossil and Fossil, as each file with
/// its bytes and permission bits, and each directory.
fn tree(root: &Path) -> (Files, BTreeSet<String>) {
    let mut files = BTreeMap::new();
    let mut directories = BTreeSet::new();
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
                directories.insert(path.clone());
                stack.push((entry.path(), path));
            } else {
                let mode = entry.metadata().unwrap().permissions().mode() & 0o777;
                files.insert(path, (std::fs::read(entry.path()).unwrap(), mode));
            }
        }
    }
    (files, directories)
}

/// Give the files of a tree with their executable bit only.
fn files_of(root: &Path) -> BTreeMap<String, (Vec<u8>, bool)> {
    tree(root)
        .0
        .into_iter()
        .map(|(path, (bytes, mode))| (path, (bytes, mode & 0o100 != 0)))
        .collect()
}

/// Give the tree that a version must leave.
fn expected(files: &[File<'_>]) -> BTreeMap<String, (Vec<u8>, bool)> {
    files
        .iter()
        .map(|(path, bytes, exe)| ((*path).to_owned(), (bytes.to_vec(), *exe)))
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

/// Require a failure with a status, and give stderr.
fn refused(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// Keep the file lines of an update, which are the lines before the rule of 79 dashes.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .take_while(|line| !line.starts_with("-----"))
        .map(str::to_owned)
        .collect()
}

#[test]
/// Each executable, group and name moves the checkout and prints Fossil's lines.
fn update_and_checkout_through_every_alias() {
    for (binary, group, checkout) in [
        (env!("CARGO_BIN_EXE_gos"), "v", "co"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs", "checkout"),
    ] {
        let c = Checkout::new(binary, group);
        let versions = c.history();
        let text = ok(c.verb("update", &[&versions[0][..10]]));
        assert_eq!(
            lines(&text),
            ["UPDATE a", "ADD d/b", "REMOVE d/e/f", "REMOVE g"]
        );
        assert!(
            text.contains(&format!(
                "updated-from: {} 2026-11-20 00:00:03 UTC\n",
                &versions[2][..40]
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "updated-to:   {} 2026-11-20 00:00:01 UTC\n",
                &versions[0][..40]
            )),
            "{text}"
        );
        assert!(
            text.ends_with(&format!("changes:      4 files modified.\n{UNDO_NOTE}")),
            "{text}"
        );
        assert_eq!(files_of(&c.root), expected(V1));
        assert!(!c.root.join("d/e").exists());
        c.verify();
        let info = ok(c.verb("info", &[]));
        assert!(
            info.contains(&format!("checkout: {}\n", versions[0])),
            "{info}"
        );
        // -v adds the unchanged lines; a dry run changes nothing and warns on stderr.
        let dry = c.verb("update", &["-n", "-v", "--nosync"]);
        assert!(dry.status.success());
        let stdout = String::from_utf8(dry.stdout).unwrap();
        assert_eq!(
            lines(&stdout),
            [
                "UPDATE a",
                "REMOVE d/b",
                "ADD d/e/f",
                "ADD g",
                "UNCHANGED m",
                "UNCHANGED x"
            ]
        );
        assert_eq!(
            String::from_utf8(dry.stderr).unwrap(),
            format!(
                "\nREMINDER: this was a dry run - no files were actually changed (checkout is still {}).\n",
                &versions[0][..10]
            )
        );
        assert_eq!(files_of(&c.root), expected(V1));
        // checkout prints each path of the version.
        assert_eq!(ok(c.verb(checkout, &["--latest"])), "a\nd/e/f\ng\nm\nx\n");
        assert_eq!(files_of(&c.root), expected(V3));
        assert_eq!(ok(c.verb(checkout, &["tip"])), "");
        let text = ok(c.verb("update", &[]));
        assert!(
            text.ends_with("changes:      None. Already up-to-date.\n"),
            "{text}"
        );
        assert_eq!(ok(c.verb(checkout, &["prev"])), "a\nc\nd/e/f\nm\nx\n");
        assert_eq!(files_of(&c.root), expected(V2));
        assert_eq!(
            lines(&ok(c.verb("update", &["next"]))),
            ["UPDATE a", "REMOVE c", "ADD g"]
        );
        c.verify();
        let help = ok(c.run(&[group, checkout, "--help"]));
        assert!(help.starts_with("Usage: gossil vcs checkout|co "), "{help}");
    }
}

#[test]
/// Each refusal names the path and the way out, with Fossil's exit status, and
/// changes nothing.
fn refusals_name_the_path_and_change_nothing() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let versions = c.history();
    std::fs::write(c.root.join("a"), b"edited\n").unwrap();
    let error = refused(c.verb("update", &[&versions[0]]), 1);
    assert!(
        error.starts_with("there are unsaved changes in the current check-out:\n  EDITED   a\n"),
        "{error}"
    );
    assert!(error.contains("gos v commit"), "{error}");
    assert!(refused(c.verb("co", &[&versions[0]]), 1).contains("EDITED   a"));
    std::fs::write(c.root.join("a"), b"three\n").unwrap();
    std::fs::create_dir_all(c.root.join("d")).unwrap();
    std::fs::write(c.root.join("d/b"), b"mine\n").unwrap();
    let error = refused(c.verb("update", &[&versions[0]]), 1);
    assert!(
        error.contains(
            "untracked entries are in the way of the version:\n  d/b (an untracked file)\n"
        ),
        "{error}"
    );
    assert_eq!(std::fs::read(c.root.join("d/b")).unwrap(), b"mine\n");
    std::fs::remove_file(c.root.join("d/b")).unwrap();
    for (verb, flag) in [
        ("update", "--setmtime"),
        ("update", "-K"),
        ("co", "--force"),
        ("checkout", "-k"),
    ] {
        let error = refused(c.verb(verb, &["tip", flag]), 69);
        assert!(error.contains(flag), "{error}");
    }
    assert!(refused(c.verb("update", &["tip", "a"]), 69).contains("FILES"));
    assert!(
        refused(c.verb("update", &["main"]), 1)
            .contains("tip, latest, trunk, current, prev, previous, next, a branch or tag name")
    );
    assert!(refused(c.verb("update", &["ffff"]), 1).contains("no version"));
    assert!(refused(c.verb("co", &[]), 1).contains("VERSION or --latest"));
    // A commit from an older version would fork.
    ok(c.verb("update", &["prev"]));
    std::fs::write(c.root.join("a"), b"fork\n").unwrap();
    let error = refused(
        c.verb(
            "commit",
            &[
                "--user",
                "tester",
                "--comment",
                "x",
                "--date-override",
                "2026-11-20T00:00:09",
            ],
        ),
        1,
    );
    assert!(error.starts_with("would fork"), "{error}");
    assert!(error.contains("gos v update"), "{error}");
    // The way out that the refusal gives keeps the edit: copy it aside, drop it
    // with revert, update, and make it again in the new version, never copy it back.
    assert!(
        error.contains("copy the working file aside, drop the edit with gos v revert --path PATH, update, and make the edit again in the new version of the working file, instead of copying your copy back"),
        "{error}"
    );
    std::fs::copy(c.root.join("a"), c._temp.path().join("a.copy")).unwrap();
    assert!(refused(c.verb("update", &[]), 1).contains("EDITED   a"));
    ok(c.verb("revert", &["--path", "a"]));
    ok(c.verb("update", &[]));
    std::fs::copy(c._temp.path().join("a.copy"), c.root.join("a")).unwrap();
    ok(c.verb(
        "commit",
        &[
            "--user",
            "tester",
            "--comment",
            "kept",
            "--date-override",
            "2026-11-20T00:00:09",
        ],
    ));
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"fork\n");
    c.verify();
}

/// The line that follows a command that undo can take back.
const UNDO_NOTE: &str = " \"gos v undo\" is available to undo changes to the working checkout.\n";

#[test]
/// Each executable and group drops edits with revert, and takes the revert and an
/// update back with undo and redo, with Fossil's lines.
fn revert_undo_and_redo_through_every_alias() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gos"), "v"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    ] {
        let c = Checkout::new(binary, group);
        let versions = c.history();
        std::fs::write(c.root.join("a"), b"edit\n").unwrap();
        ok(c.verb("rm", &["--path", "m"]));
        std::fs::write(c.root.join("new"), b"new\n").unwrap();
        ok(c.verb("add", &["--path", "new"]));
        assert_eq!(
            ok(c.verb("revert", &[])),
            format!("REVERT   a\nREVERT   m\nUNMANAGE new\n{UNDO_NOTE}")
        );
        let mut tree = expected(V3);
        tree.insert("new".into(), (b"new\n".to_vec(), false));
        assert_eq!(files_of(&c.root), tree);
        let status = ok(c.verb("status", &[]));
        assert!(
            !status.contains("\nE\t") && !status.contains("new"),
            "{status}"
        );
        let repo = c.repo.to_str().unwrap();
        assert_eq!(
            ok(c.verb("undo", &["-n"])),
            format!(
                "An undo is available for the following command:\n\n   gos v revert --repository {repo} --checkout work\n\nThe following file changes would occur if the command above is undone:\n\nUPDATE a\nUPDATE m\n"
            )
        );
        assert_eq!(ok(c.verb("undo", &[])), "UNDO   a\nUNDO   m\n");
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"edit\n");
        let status = ok(c.verb("status", &[]));
        assert!(status.contains("E\t\"a\"\n"), "{status}");
        assert!(status.contains("D\t\"m\"\n"), "{status}");
        assert!(status.contains("A\t"), "{status}");
        assert_eq!(refused(c.verb("undo", &[]), 1), "nothing to undo\n");
        assert!(ok(c.verb("redo", &["--explain"])).starts_with("A redo is available"));
        assert_eq!(ok(c.verb("redo", &[])), "REDO   a\nREDO   m\n");
        assert_eq!(files_of(&c.root), tree);
        assert_eq!(refused(c.verb("redo", &[]), 1), "nothing to redo\n");
        std::fs::remove_file(c.root.join("new")).unwrap();
        c.verify();
        // Undo takes an update back, with the version.
        assert!(ok(c.verb("update", &[&versions[0]])).ends_with(UNDO_NOTE));
        assert_eq!(files_of(&c.root), expected(V1));
        let text = ok(c.verb("undo", &[]));
        assert_eq!(
            text,
            format!(
                "UNDO   a\nDELETE d/b\nNEW    d/e/f\nNEW    g\nUNDO   m\n--------------------\nupdated-to:   {} 2026-11-20 00:00:03 UTC\n",
                &versions[2][..40]
            )
        );
        assert_eq!(files_of(&c.root), expected(V3));
        c.verify();
        // A clean checkout has nothing to revert, and the refusals change nothing.
        assert_eq!(ok(c.verb("revert", &[])), "");
        assert!(refused(c.verb("revert", &["--noundo"]), 69).contains("--noundo"));
        assert!(refused(c.verb("undo", &["--path", "a"]), 69).contains("FILES"));
        assert!(refused(c.verb("revert", &["--path", "zz"]), 1).contains("not tracked"));
        // In Gossil alone `revert -r` with no path takes the whole tree of the version
        // (answer 14 of the compartment branches amendment), and undo takes it back.
        assert!(ok(c.verb("revert", &["-r", &versions[0]])).contains("REVERT   a\n"));
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"one\n");
        ok(c.verb("undo", &[]));
        assert_eq!(files_of(&c.root), expected(V3));
        assert!(
            refused(c.verb("revert", &["-r", &versions[0], "--path", "."]), 1)
                .contains("directories or the entire tree")
        );
        assert_eq!(
            ok(c.verb("revert", &["-r", &versions[0], "--path", "a"])),
            format!("REVERT   a\n{UNDO_NOTE}")
        );
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"one\n");
        assert!(ok(c.verb("status", &[])).contains("E\t\"a\"\n"));
        for name in ["revert", "undo", "redo"] {
            let help = ok(c.run(&[group, name, "--help"]));
            assert!(help.starts_with("Usage: gossil vcs "), "{help}");
        }
        c.verify();
    }
}

#[test]
/// Before the first check-in, revert drops a pending addition and undo brings it
/// back, with no journal.
fn revert_and_undo_before_the_first_check_in() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("f"), b"f\n").unwrap();
    ok(c.verb("add", &["--path", "f"]));
    assert_eq!(ok(c.verb("revert", &[])), "UNMANAGE f\n");
    assert!(!ok(c.verb("status", &[])).contains("\"f\""));
    assert_eq!(ok(c.verb("undo", &[])), "");
    assert!(ok(c.verb("status", &[])).contains("A\t\"f\""));
    assert_eq!(std::fs::read(c.root.join("f")).unwrap(), b"f\n");
    c.verify();
}

#[test]
/// A file that the command cannot open stops update and revert before they write, by
/// its path, whether its facts match its record or not, and a commit of a pending
/// addition that cannot be opened is refused by its path, as `fossil commit` refuses
/// it. Nothing changes, and after the mode comes back each command passes. Root opens
/// every file, so the test runs only for another user.
fn a_file_that_cannot_be_opened_stops_update_revert_and_commit() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: geteuid reads the effective user of the process and cannot fail.
    let false = unsafe { libc::geteuid() } == 0 else {
        return;
    };
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let versions = c.history();
    let root = std::fs::canonicalize(&c.root).unwrap();
    let mode = |path: &str, bits| {
        std::fs::set_permissions(root.join(path), std::fs::Permissions::from_mode(bits)).unwrap()
    };
    let words = |path: &str| format!("cannot open {} for reading\n", root.join(path).display());
    // Every byte of the checkout and the repository, read while `denied` can be read.
    let every_byte = |denied: &str| {
        mode(denied, 0o644);
        let bytes = (tree(&c.root), std::fs::read(&c.repo).unwrap());
        mode(denied, 0o000);
        bytes
    };
    // The file `a` with the facts of its record.
    mode("a", 0o000);
    let before = every_byte("a");
    assert_eq!(refused(c.verb("update", &[&versions[0]]), 1), words("a"));
    assert_eq!(refused(c.verb("revert", &[]), 1), words("a"));
    assert_eq!(refused(c.verb("revert", &["--path", "g"]), 1), words("a"));
    assert_eq!(every_byte("a"), before);
    // No update was planned, so status passes with no note.
    ok(c.verb("status", &[]));
    // A commit trusts the facts of `a` once they are older than the racy stamp, as
    // Fossil trusts them, and records an edit of `g` beside it with the old version of
    // `a`. A commit with no change, two seconds later, moves the stamp past `a`.
    let commit = |comment: &str, second: u32| {
        let date = format!("2026-11-20T00:00:{second:02}");
        c.verb(
            "commit",
            &[
                "--all-tracked",
                "--user",
                "tester",
                "--comment",
                comment,
                "--date-override",
                &date,
            ],
        )
    };
    mode("a", 0o644);
    std::thread::sleep(std::time::Duration::from_millis(2100));
    assert_eq!(
        refused(commit("nothing", 7), 1),
        "No changes: no tracked file of the commit has changed, so it records nothing\n"
    );
    mode("a", 0o000);
    std::fs::write(c.root.join("g"), b"gee, edited\n").unwrap();
    let edited = ok(commit("edit g", 8));
    assert!(edited.starts_with("Recorded shared check-in: "), "{edited}");
    assert_eq!(ok(c.verb("cat", &["--path", "a"])), "three\n");
    assert_eq!(ok(c.verb("cat", &["--path", "g"])), "gee, edited\n");
    c.verify();
    // An edit of another size: status, update and revert refuse it by its path.
    mode("a", 0o644);
    std::fs::write(c.root.join("a"), b"three, edited\n").unwrap();
    mode("a", 0o000);
    let before = every_byte("a");
    assert_eq!(refused(c.verb("status", &[]), 1), words("a"));
    assert_eq!(refused(c.verb("update", &[&versions[0]]), 1), words("a"));
    assert_eq!(refused(c.verb("revert", &["--path", "a"]), 1), words("a"));
    assert_eq!(every_byte("a"), before);
    mode("a", 0o644);
    ok(c.verb("revert", &["--path", "a"]));
    // A pending addition that cannot be opened.
    std::fs::write(c.root.join("n"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n"]));
    mode("n", 0o000);
    let before = every_byte("n");
    let commit = [
        "--all-tracked",
        "--user",
        "tester",
        "--comment",
        "new",
        "--date-override",
        "2026-11-20T00:00:09",
    ];
    assert_eq!(refused(c.verb("commit", &commit), 1), words("n"));
    assert_eq!(every_byte("n"), before);
    mode("n", 0o644);
    ok(c.verb("commit", &commit));
    ok(c.verb("update", &[&versions[0]]));
    c.verify();
}

/// Run SQL on the repository with the library engine of the test.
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

/// Give the availability of the checkout and the counts of the rows of the journal
/// and of its files.
fn journal(repo: &Path) -> (String, i64, i64) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT (SELECT availability FROM g_checkout),(SELECT count(*) FROM g_journal),(SELECT count(*) FROM g_journal_file)",
                    (),
                )
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            (
                row.get::<String>(0).unwrap(),
                row.get::<i64>(1).unwrap(),
                row.get::<i64>(2).unwrap(),
            )
        })
}

#[test]
/// A crash after the plan leaves the journal. A read command says so, and the next
/// write command finishes the update.
fn an_interrupted_update_is_noted_by_reads_and_finished_by_writes() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let versions = c.history();
    ok(c.verb("update", &[&versions[0]]));
    // Put back the state of a crash just after the plan: the journal of the move
    // from v3 to v1, with the file `a` still at v3.
    let hash =
        |bytes: &[u8]| gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap());
    let (old, new) = (hash(b"three\n"), hash(b"one\n"));
    std::fs::write(c.root.join("a"), b"three\n").unwrap();
    sql(
        &c.repo,
        &format!(
            "UPDATE g_checkout SET availability='recovering';\
         INSERT INTO g_journal SELECT checkout_id,'test',generation-1,pending_version-1,pending_version,generation,'{v3}',head,'pending' FROM g_checkout;\
         INSERT INTO g_journal_file VALUES('work','a','{old}','{new}',0,0,'pending','regular','regular');",
            v3 = versions[2]
        ),
    );
    let note = "gossil: an update of this checkout was interrupted; run any write command, such as gos v update, to finish it\n";
    let status = c.verb("status", &[]);
    assert!(status.status.success());
    assert_eq!(String::from_utf8(status.stderr).unwrap(), note);
    // cat and diff note it too, and read the version that the checkout row names, v1,
    // beside the file that the update did not write.
    let cat = c.verb("cat", &["--path", "a"]);
    assert!(cat.status.success(), "{cat:?}");
    assert_eq!(String::from_utf8(cat.stderr).unwrap(), note);
    assert_eq!(cat.stdout, b"one\n");
    let diff = c.verb("diff", &["--path", "a", "-c", "0"]);
    assert!(diff.status.success(), "{diff:?}");
    assert_eq!(String::from_utf8(diff.stderr).unwrap(), note);
    assert!(
        String::from_utf8(diff.stdout)
            .unwrap()
            .ends_with("@@ -1,1 +1,1 @@\n-one\n+three\n\n"),
    );
    // A dry run finishes nothing and writes nothing: it notes the update and refuses.
    let dry = c.verb("update", &["-n", &versions[0]]);
    assert_eq!(dry.status.code(), Some(1), "{dry:?}");
    let stderr = String::from_utf8(dry.stderr).unwrap();
    assert!(
        stderr.starts_with("gossil: an update of this checkout was interrupted"),
        "{stderr}"
    );
    assert!(stderr.contains("did not finish"), "{stderr}");
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"three\n");
    // A dry-run commit also finishes nothing: it notes the update and refuses, and the
    // journal stays. It is checked on trunk and when it starts a private branch.
    for branch in [&[][..], &["--branch", "notes"][..]] {
        let mut flags = vec!["-n"];
        flags.extend_from_slice(branch);
        let dry = c.verb(
            "commit",
            &[
                flags.as_slice(),
                &[
                    "--user",
                    "tester",
                    "-m",
                    "dry",
                    "--date-override",
                    "2026-11-20T00:01:00.000",
                ],
            ]
            .concat(),
        );
        assert_eq!(dry.status.code(), Some(1), "{dry:?}");
        assert!(dry.stdout.is_empty(), "{dry:?}");
        let stderr = String::from_utf8(dry.stderr).unwrap();
        assert!(
            stderr.starts_with("gossil: an update of this checkout was interrupted"),
            "{stderr}"
        );
        assert!(!stderr.contains("finished"), "{stderr}");
        assert!(stderr.contains("did not finish"), "{stderr}");
        assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"three\n");
        assert_eq!(
            journal(&c.repo),
            ("recovering".to_owned(), 1, 1),
            "{branch:?}"
        );
    }
    let finished = c.verb("update", &[&versions[0]]);
    assert!(finished.status.success(), "{finished:?}");
    assert_eq!(
        String::from_utf8(finished.stderr).unwrap(),
        "gossil: finished an update that was interrupted\n"
    );
    assert!(
        String::from_utf8(finished.stdout)
            .unwrap()
            .ends_with("None. Already up-to-date.\n")
    );
    assert_eq!(files_of(&c.root), expected(V1));
    ok(c.verb("status", &[]));
    c.verify();
    // An edit that is in neither version blocks the recovery, which names it and
    // keeps it.
    sql(
        &c.repo,
        &format!(
            "UPDATE g_checkout SET availability='recovering';\
         INSERT INTO g_journal SELECT checkout_id,'test2',generation-1,pending_version-1,pending_version,generation,'{v3}',head,'pending' FROM g_checkout;\
         INSERT INTO g_journal_file VALUES('work','a','{old}','{new}',0,0,'pending','regular','regular');",
            v3 = versions[2]
        ),
    );
    std::fs::write(c.root.join("a"), b"neither\n").unwrap();
    let error = refused(c.verb("update", &[]), 1);
    assert!(error.contains("the update stopped at \"a\""), "{error}");
    assert_eq!(std::fs::read(c.root.join("a")).unwrap(), b"neither\n");
    std::fs::rename(c.root.join("a"), c.home.join("a.saved")).unwrap();
    let finished = c.verb("status", &[]);
    assert!(
        String::from_utf8(finished.stderr)
            .unwrap()
            .contains("interrupted")
    );
    // Any write command finishes it, here add of a tracked path.
    let finished = c.verb("add", &["--path", "m"]);
    assert!(finished.status.success(), "{finished:?}");
    assert_eq!(
        String::from_utf8(finished.stderr).unwrap(),
        "gossil: finished an update that was interrupted\n"
    );
    assert_eq!(files_of(&c.root), expected(V1));
    ok(c.verb("status", &[]));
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

/// Give the file lines of a revert, undo or redo, sorted, with the name of the
/// executable taken out of the note about undo. Fossil writes the lines in the order
/// of its saved rows, and Gossil in path order.
fn sorted(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text
        .lines()
        .take_while(|line| !line.starts_with("-----"))
        .map(|line| line.replace("\"fossil undo\"", "\"gos v undo\""))
        .collect();
    lines.sort();
    lines
}

/// Revert, undo and redo the same edits in `gos` and in the pinned Fossil, from the
/// first version, and compare the lines and the trees after each command.
fn revert_and_undo_match(
    fossil: &Path,
    c: &Checkout,
    work: &Path,
    ours: &[String],
    theirs: &[String],
) {
    let home = c.home.clone();
    let both = |mine: &[&str], other: &[&str]| {
        let a = ok(c.verb(mine[0], &mine[1..]));
        let b = fossil_ok(fossil, &home, work, other);
        assert_eq!(sorted(&a), sorted(&b), "{mine:?}");
        assert_eq!(tree(&c.root), tree(work), "{mine:?}");
        c.verify();
    };
    // Undo and redo of an update. Fossil's update changes an executable bit alone
    // without a saved row, so its undo leaves the bit; Gossil saves the bit and
    // takes it back. The update that undo takes back here changes no bit alone.
    both(&["update", &ours[1]], &["update", &theirs[1]]);
    both(&["update", &ours[2]], &["update", &theirs[2]]);
    both(&["undo"], &["undo"]);
    both(&["redo"], &["redo"]);
    // Edits of each kind: bytes, a missing file, an executable bit, a pending
    // removal and a pending addition.
    for root in [&c.root, &work.to_path_buf()] {
        std::fs::write(root.join("a"), b"edit\n").unwrap();
        std::fs::remove_file(root.join("g")).unwrap();
        std::fs::set_permissions(root.join("x"), std::fs::Permissions::from_mode(0o644)).unwrap();
        std::fs::write(root.join("new"), b"new\n").unwrap();
    }
    ok(c.verb("rm", &["--path", "m"]));
    fossil_ok(fossil, &home, work, &["rm", "m"]);
    ok(c.verb("add", &["--path", "new"]));
    fossil_ok(fossil, &home, work, &["add", "new"]);
    assert_eq!(tree(&c.root), tree(work));
    both(&["revert"], &["revert"]);
    // The dry runs name the same paths; the command lines differ.
    let tail = |text: &str| {
        text.split_once("\n\n")
            .unwrap()
            .1
            .split_once("\n\n")
            .unwrap()
            .1
            .to_owned()
    };
    let a = ok(c.verb("undo", &["-n"]));
    let b = fossil_ok(fossil, &home, work, &["undo", "-n"]);
    assert_eq!(a.lines().next(), b.lines().next());
    assert_eq!(sorted(&tail(&a)), sorted(&tail(&b)));
    both(&["undo"], &["undo"]);
    both(&["redo"], &["redo"]);
    both(&["undo"], &["undo"]);
    // Revert of one path, then of a directory, then of another version's file.
    both(&["revert", "--path", "a"], &["revert", "a"]);
    both(&["revert", "--path", "d"], &["revert", "d"]);
    both(&["revert", "--path", "."], &["revert", "."]);
    both(
        &["revert", "-r", &ours[0], "--path", "a"],
        &["revert", "-r", &theirs[0], "a"],
    );
    both(&["undo"], &["undo"]);
    for root in [&c.root, &work.to_path_buf()] {
        std::fs::remove_file(root.join("new")).unwrap();
    }
    // Back to the first version, where the moves of the oracle continue.
    both(&["update", &ours[0]], &["update", &theirs[0]]);
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just update-oracle"]
/// The same history in `gos` and in the pinned Fossil gives the same lines and the
/// same trees, bytes and modes, at each move. The moves go back to the first
/// version, to the tip, to the root, and by checkout. Stock Fossil then opens a copy
/// of the Gossil repository at each version, and its tree equals that of
/// `gos v checkout`.
fn stock_fossil_matches_updates() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let frepo = home.join("fossil.repo");
    let frepo_text = frepo.to_str().unwrap().to_owned();
    fossil_ok(
        &fossil,
        &home,
        &home,
        &[
            "init",
            "--date-override",
            "2026-11-20 00:00:00",
            &frepo_text,
        ],
    );
    fossil_ok(&fossil, &home, &work, &["open", &frepo_text, "--force"]);
    // The hash of the check-in of each working copy, from its info.
    let head = |text: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix("checkout:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    };
    let our_root = head(&ok(c.verb("info", &[])));
    let their_root = head(&fossil_ok(&fossil, &home, &work, &["info"]));
    let ours = c.history();
    let mut theirs = Vec::new();
    let mut previous: &[File<'_>] = &[];
    for (index, files) in [V1, V2, V3].into_iter().enumerate() {
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0).collect();
        for path in old.difference(&new) {
            fossil_ok(&fossil, &home, &work, &["rm", "--hard", path]);
        }
        write_files(&work, files);
        let added: Vec<&str> = new.difference(&old).copied().collect();
        if !added.is_empty() {
            let mut args = vec!["add"];
            args.extend(added.iter().copied());
            fossil_ok(&fossil, &home, &work, &args);
        }
        let date = format!("2026-11-20T00:00:{:02}", index + 1);
        fossil_ok(
            &fossil,
            &home,
            &work,
            &[
                "commit",
                "-m",
                "change",
                "--no-warnings",
                "--hash",
                "--date-override",
                &date,
            ],
        );
        theirs.push(head(&fossil_ok(&fossil, &home, &work, &["info"])));
        previous = files;
    }
    assert_eq!(tree(&c.root), tree(&work));
    // Each move, in both: the lines and the tree. An update to the root removes every
    // working file in both.
    let moves: [(&str, String, String); 6] = [
        ("update", ours[0].clone(), theirs[0].clone()),
        ("update", ours[2].clone(), theirs[2].clone()),
        ("update", our_root.clone(), their_root.clone()),
        ("update", ours[1].clone(), theirs[1].clone()),
        ("checkout", our_root, their_root),
        ("checkout", ours[0].clone(), theirs[0].clone()),
    ];
    for (verb, gos_version, fossil_version) in &moves {
        let mine = ok(c.verb(verb, &[gos_version]));
        let other = fossil_ok(&fossil, &home, &work, &[verb, fossil_version]);
        if *verb == "update" {
            assert_eq!(lines(&mine), lines(&other), "{verb} {gos_version}");
        } else {
            assert_eq!(mine, other, "{verb} {gos_version}");
        }
        assert_eq!(tree(&c.root), tree(&work), "{verb} {gos_version}");
        c.verify();
    }
    // A dry run prints the same lines and changes nothing in either.
    let mine = c.verb("update", &["-n", &ours[2]]);
    let other = fossil_run(&fossil, &home, &work, &["update", "-n", &theirs[2]]);
    assert!(mine.status.success() && other.status.success());
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
    assert_eq!(lines(&text(&mine.stdout)), lines(&text(&other.stdout)));
    // Both warn on stderr; the short hashes differ, so compare the shape.
    for stderr in [&mine.stderr, &other.stderr] {
        assert!(text(stderr).starts_with("\nREMINDER: this was a dry run - no files were actually changed (checkout is still "), "{}", text(stderr));
    }
    assert_eq!(tree(&c.root), tree(&work));
    revert_and_undo_match(&fossil, &c, &work, &ours, &theirs);
    // Stock Fossil opens a copy of the Gossil repository at each version, and its tree
    // is the tree of gos v checkout.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy_text = copy.to_str().unwrap().to_owned();
    let opened = home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil_ok(
        &fossil,
        &home,
        &opened,
        &["open", &copy_text, &ours[2], "--force"],
    );
    ok(c.verb("update", &[&ours[2]]));
    for version in ours.iter().rev() {
        // Without --force, which would skip the removal of the old files.
        let theirs = fossil_ok(&fossil, &home, &opened, &["checkout", version]);
        assert_eq!(ok(c.verb("checkout", &[version])), theirs, "{version}");
        assert_eq!(tree(&c.root).0, tree(&opened).0, "{version}");
    }
    // Stock Fossil still reads the repository after the updates.
    let repo = c.repo.to_str().unwrap().to_owned();
    let integrity = fossil_ok(
        &fossil,
        &home,
        &home,
        &["test-integrity", "--parse", "-R", &repo],
    );
    assert!(
        integrity.ends_with("low-level database integrity-check: ok\n"),
        "{integrity}"
    );
    c.verify();
}

/// The checkout record of each tracked path, which holds the time, the inode and the
/// change time.
type Records = BTreeMap<String, (i64, Option<i64>, Option<i64>)>;

/// Read the checkout record of each tracked path of the checkout `work`.
/// # Arguments
/// * `repo` - The repository.
/// # Returns
/// The time, inode and change time of each path.
/// # Panics
/// Panics on a fixture SQL failure.
fn records(repo: &Path) -> Records {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT pathname,mtime,inode,ctime FROM g_vfile WHERE checkout_id='work'",
                    (),
                )
                .await
                .unwrap();
            let mut records = BTreeMap::new();
            while let Some(row) = rows.next().await.unwrap() {
                records.insert(
                    row.get::<String>(0).unwrap(),
                    (
                        row.get::<i64>(1).unwrap(),
                        row.get::<Option<i64>>(2).unwrap(),
                        row.get::<Option<i64>>(3).unwrap(),
                    ),
                );
            }
            records
        })
}

/// Give the record that a file on disk would have.
///
/// The record holds its time in whole seconds, its inode and its change time in
/// nanoseconds.
/// # Arguments
/// * `root` - The checkout root.
/// * `path` - The tracked path.
/// # Returns
/// The facts of the file.
/// # Panics
/// Panics if the file cannot be read.
fn on_disk(root: &Path, path: &str) -> (i64, Option<i64>, Option<i64>) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(root.join(path)).unwrap();
    (
        meta.mtime(),
        Some(meta.ino() as i64),
        Some(meta.ctime() * 1_000_000_000 + meta.ctime_nsec()),
    )
}

/// Require that each record holds the inode and change time of its file, and its time
/// or 0, except the paths in `stale`, whose record holds time 0 and no identity. A
/// command forgets the time of a file written in the second of its racy stamp, so the
/// next status reads that file once.
/// # Arguments
/// * `c` - The checkout.
/// * `stale` - The paths whose file differs from its record.
/// # Panics
/// Panics if a record differs.
fn assert_records(c: &Checkout, stale: &[&str]) {
    for (path, record) in records(&c.repo) {
        if stale.contains(&path.as_str()) {
            assert_eq!(record, (0, None, None), "{path}");
            continue;
        }
        let (mtime, inode, ctime) = on_disk(&c.root, &path);
        assert_eq!((record.1, record.2), (inode, ctime), "{path}");
        assert!(record.0 == mtime || record.0 == 0, "{path}");
    }
}

#[test]
/// Update, revert, undo and redo store the time, inode and change time of each file
/// that they write, so the next status reads no file. A file that an undo puts back
/// with bytes that differ from its record gets time 0 and no identity, so each status
/// reads it.
/// # Panics
/// Panics if a record differs from its file.
fn written_files_keep_their_inode_and_change_time() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let versions = c.history();
    // A commit forgets the time of each file written in its second. Set every time
    // back, and let a commit with no change store the times.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
    for (path, _) in files_of(&c.root) {
        std::fs::File::options()
            .write(true)
            .open(c.root.join(path))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    let no_change = refused(
        c.verb(
            "commit",
            &[
                "--user",
                "tester",
                "--comment",
                "none",
                "--date-override",
                "2026-11-20T00:00:04",
            ],
        ),
        1,
    );
    assert_eq!(
        no_change,
        "No changes: no tracked file of the commit has changed, so it records nothing\n"
    );
    assert_records(&c, &[]);
    ok(c.verb("update", &[&versions[0]]));
    assert_records(&c, &[]);
    std::fs::write(c.root.join("a"), b"edit\n").unwrap();
    ok(c.verb("revert", &[]));
    assert_records(&c, &[]);
    assert!(!ok(c.verb("status", &[])).contains("\nE\t"));
    std::fs::write(c.root.join("a"), b"edit\n").unwrap();
    ok(c.verb("revert", &[]));
    ok(c.verb("undo", &[]));
    assert_records(&c, &["a"]);
    ok(c.verb("redo", &[]));
    assert_records(&c, &[]);
    ok(c.verb("checkout", &[&versions[2]]));
    assert_records(&c, &[]);
    c.verify();
}

/// Run the executable of a fixture in another working copy, with the clean environment of
/// [`Checkout::run`].
fn run_in(c: &Checkout, dir: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(c.binary);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", &c.home)
        .env("XDG_CONFIG_HOME", &c.home)
        .env("XDG_DATA_HOME", &c.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}

/// Commit the working files of `work` with a comment and a date, and give the hash.
fn commit_now(c: &Checkout, extra: &[&str], second: u32) -> String {
    let date = format!("2026-11-20T00:01:{second:02}");
    let mut flags = extra.to_vec();
    flags.extend_from_slice(&["--comment", "change", "--date-override", &date]);
    let text = ok(c.verb("commit", &flags));
    let first = text.lines().next().unwrap_or_default();
    first
        .strip_prefix("Recorded shared check-in: ")
        .or_else(|| first.strip_prefix("Recorded private check-in: "))
        .expect("a check-in")
        .to_owned()
}

#[test]
/// Regression: an update after add, commit and revert failed on a CHECK constraint of
/// `g_journal`. After an add, a commit, an edit, a revert and two more commits, `update
/// prev` moves the working copy back one version.
fn revert_then_commits_then_update_prev() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    std::fs::write(c.root.join("f"), b"one\n").unwrap();
    ok(c.verb("add", &["--path", "f"]));
    commit_now(&c, &[], 1);
    std::fs::write(c.root.join("f"), b"edit\n").unwrap();
    assert_eq!(
        ok(c.verb("revert", &[])),
        format!("REVERT   f\n{UNDO_NOTE}")
    );
    assert_eq!(std::fs::read(c.root.join("f")).unwrap(), b"one\n");
    std::fs::write(c.root.join("f"), b"two\n").unwrap();
    let second = commit_now(&c, &[], 2);
    std::fs::write(c.root.join("f"), b"three\n").unwrap();
    commit_now(&c, &[], 3);
    ok(c.verb("update", &["prev"]));
    assert_eq!(std::fs::read(c.root.join("f")).unwrap(), b"two\n");
    assert!(
        ok(c.verb("info", &[])).contains(&format!("checkout: {second}")),
        "update prev moves to the second check-in"
    );
    c.verify();
}

#[test]
/// Regression: an open of a SQLite file that has history failed on a CHECK constraint of
/// `g_journal`. A second working copy opens at the tip of trunk and a third at a private
/// branch, and `update` runs in each.
fn a_new_working_copy_of_a_history_opens_and_updates() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let versions = c.history();
    std::fs::write(c.root.join("a"), b"private\n").unwrap();
    let private = commit_now(&c, &["--branch", "notes"], 1);
    let repo = c.repo.to_str().unwrap().to_owned();
    for (name, version, a) in [
        ("trunk-copy", None, &b"three\n"[..]),
        ("notes-copy", Some("notes"), &b"private\n"[..]),
    ] {
        let dir = c.home.join(name);
        std::fs::create_dir(&dir).unwrap();
        let mut args = vec![
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            name,
            "--root",
            dir.to_str().unwrap(),
        ];
        args.extend(version);
        ok(run_in(&c, &dir, &args));
        assert_eq!(std::fs::read(dir.join("a")).unwrap(), a, "{name}");
        let head = if version.is_some() {
            &private
        } else {
            &versions[2]
        };
        let info = ok(run_in(&c, &dir, &["v", "info"]));
        assert!(
            info.contains(&format!("checkout: {head}")),
            "{name}: {info}"
        );
        ok(run_in(&c, &dir, &["v", "update"]));
        assert_eq!(std::fs::read(dir.join("a")).unwrap(), a, "{name}");
        ok(run_in(&c, &dir, &["v", "update", &versions[0]]));
        assert_eq!(std::fs::read(dir.join("a")).unwrap(), b"one\n", "{name}");
    }
    c.verify();
}
