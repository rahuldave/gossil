//! Check `gos v add` of a directory through fresh processes: the walk, its options,
//! the warnings for skipped symlinks and the rows of a removed path. Two rules of the
//! compartments hold: `add .` on a shared branch adds new working files only below the
//! top-level folders that the working copy tracks, and over a Git worktree add refuses
//! every path that no private compartment claims.
//!
//! The ignored test `stock_fossil_adds_the_same_tree` adds the same tree with
//! `fossil add DIR` and `gos v add --path DIR`, and compares the tracked set, the
//! order of the rows and the file list of each check-in. It then reads the repository
//! of `gos` with stock Fossil. Run it with `just add-oracle`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The heading of status, with the meaning of each state letter.
const HEADING: &str = "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\n";

/// Hold a fixture home with a repository and a registered checkout at `root`.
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
    /// Whether a commit has started the private branch `notes` of the working copy.
    branched: std::cell::Cell<bool>,
}

impl Checkout {
    /// Make a repository and register the checkout `work` at an empty root.
    /// # Arguments
    /// * `binary` - The executable under test.
    /// * `group` - The group name, `vcs` or `v`.
    /// # Returns
    /// The fixture.
    /// # Panics
    /// Panics if init or open fails.
    fn new(binary: &'static str, group: &'static str) -> Self {
        Self::place(binary, group, false)
    }

    /// Make a repository, inside the checkout root or beside it, and register the
    /// checkout `work` at the root.
    /// # Arguments
    /// * `binary` - The executable under test.
    /// * `group` - The group name, `vcs` or `v`.
    /// * `inside` - Whether the repository file lies inside the root.
    /// # Returns
    /// The fixture.
    /// # Panics
    /// Panics if init or open fails.
    fn place(binary: &'static str, group: &'static str, inside: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = if inside { &root } else { &home }.join("repo.fossil");
        let checkout = Self {
            _temp: temp,
            home,
            root,
            repo,
            binary,
            group,
            branched: std::cell::Cell::new(false),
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
    /// # Arguments
    /// * `args` - The arguments after the executable.
    /// # Returns
    /// The finished process.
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

    /// Run one verb on the repository and the checkout `work`.
    /// # Arguments
    /// * `verb` - The verb.
    /// * `flags` - The options after the selections.
    /// # Returns
    /// The finished process.
    fn verb(&self, verb: &str, flags: &[&str]) -> Output {
        let repo = self.repo.to_str().unwrap().to_owned();
        let mut args = vec![
            self.group,
            verb,
            "--repository",
            &repo,
            "--checkout",
            "work",
        ];
        args.extend_from_slice(flags);
        self.run(&args)
    }

    /// Give the state and path of each line of status.
    /// # Returns
    /// `(letter, path)` pairs in path order.
    fn states(&self) -> Vec<(String, String)> {
        let text = ok(self.verb("status", &[]));
        let body = text.strip_prefix(HEADING).expect("the heading of status");
        // The heading of the group of a compartment names no path.
        body.lines()
            .filter(|line| !line.starts_with("Compartment "))
            .map(|line| {
                let mut parts = line.split('\t');
                let state = parts.next().unwrap().to_owned();
                let path = parts.next().unwrap().trim_matches('"').to_owned();
                (state, path)
            })
            .collect()
    }

    /// Commit every tracked working file at the given second of 2026-11-20, and give
    /// the hash. The first commit starts the private branch `notes`, and each later
    /// commit extends it.
    /// # Arguments
    /// * `second` - The second of the date.
    /// # Returns
    /// The full hash of the new check-in.
    /// # Panics
    /// Panics if the commit fails or changes nothing.
    fn checkin(&self, second: u32) -> String {
        let date = format!("2026-11-20T00:00:{second:02}");
        let mut flags = vec![
            "--user",
            "tester",
            "--comment",
            "change",
            "--date-override",
            &date,
        ];
        if !self.branched.get() {
            flags.extend(["--branch", "notes"]);
        }
        let output = ok(self.verb("commit", &flags));
        self.branched.set(true);
        output
            .strip_prefix("Recorded private check-in: ")
            .expect("a check-in")
            .trim_end()
            .to_owned()
    }
    /// Commit every changed tracked working file on the branch of the head at the given
    /// second of 2026-11-20, a shared check-in on `trunk`.
    /// # Arguments
    /// * `second` - The second of the date.
    /// # Panics
    /// Panics if the commit fails or writes no shared check-in.
    fn share(&self, second: u32) {
        let date = format!("2026-11-20T00:00:{second:02}");
        let output = ok(self.verb(
            "commit",
            &[
                "--user",
                "tester",
                "--comment",
                "share",
                "--date-override",
                &date,
            ],
        ));
        assert!(output.starts_with("Recorded shared check-in: "), "{output}");
    }
}

/// Require success with an empty stderr, and give stdout.
/// # Arguments
/// * `output` - The finished process.
/// # Returns
/// Standard output.
/// # Panics
/// Panics if the process failed or wrote to stderr.
fn ok(output: Output) -> String {
    let stderr = passed(&output);
    assert!(stderr.is_empty(), "{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

/// Require success, and give stderr.
/// # Arguments
/// * `output` - The finished process.
/// # Returns
/// Standard error.
/// # Panics
/// Panics if the process failed.
fn passed(output: &Output) -> String {
    assert!(
        output.status.success(),
        "status {:?}: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// Write files below a folder, with their directories; each file holds its path.
/// # Arguments
/// * `base` - The folder.
/// * `files` - The relative paths.
fn write_tree(base: &Path, files: &[&str]) {
    for file in files {
        let full = base.join(file);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, file.as_bytes()).unwrap();
    }
}

/// Make `(letter, path)` pairs from string slices.
/// # Arguments
/// * `pairs` - The pairs.
/// # Returns
/// Owned pairs.
fn pairs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(state, path)| ((*state).to_owned(), (*path).to_owned()))
        .collect()
}

#[test]
/// Each executable and group adds every file below a directory; dot files come in
/// with `--dotfiles`, the patterns of `--ignore` and `--clean` leave paths out, and a
/// symlink gives one warning line on stderr.
/// # Panics
/// Panics if a tracked set or a warning differs.
fn add_walks_a_directory_through_every_alias() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
        (env!("CARGO_BIN_EXE_gos"), "v"),
    ] {
        let c = Checkout::new(binary, group);
        write_tree(&c.root, &["d/a", "d/sub/b", "d/.dot", "d/x.o", "d/x.tmp"]);
        std::os::unix::fs::symlink("a", c.root.join("d/link")).unwrap();
        let output = c.verb(
            "add",
            &["--path", "d", "--ignore", "*.o", "--clean", "*.tmp"],
        );
        assert_eq!(passed(&output), "add skipped \"d/link\": it is a symlink\n");
        assert_eq!(c.states(), pairs(&[("A", "d/a"), ("A", "d/sub/b")]));
        // The repository's ignore-glob leaves out only `.git`, so `*.o` comes in now.
        passed(&c.verb("add", &["--dotfiles", "--path", "d"]));
        assert_eq!(
            c.states(),
            pairs(&[
                ("A", "d/.dot"),
                ("A", "d/a"),
                ("A", "d/sub/b"),
                ("A", "d/x.o"),
                ("A", "d/x.tmp"),
            ])
        );
        // rm and status refuse the walk options.
        for verb in ["rm", "status"] {
            let output = c.verb(verb, &["--dotfiles"]);
            assert_eq!(output.status.code(), Some(1), "{output:?}");
        }
    }
}

#[test]
/// A walk skips a tracked path that `rm` marked, so it stays a pending removal, as
/// `fossil add DIR` leaves it; naming the file tracks it again, as `fossil add FILE`
/// does. `.` walks the whole checkout and leaves out `.gossil` and the repository.
/// # Panics
/// Panics if a state differs.
fn a_walk_keeps_a_removal_and_a_named_file_ends_it() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["d/a", "d/b"]);
    ok(c.verb("add", &["--path", "d"]));
    c.checkin(1);
    ok(c.verb("rm", &["--path", "d/a"]));
    write_tree(&c.root, &["d/c"]);
    ok(c.verb("add", &["--path", "."]));
    assert_eq!(
        c.states(),
        pairs(&[("D", "d/a"), ("R", "d/b"), ("A", "d/c")])
    );
    ok(c.verb("add", &["--path", "d", "--path", "d/a"]));
    assert_eq!(
        c.states(),
        pairs(&[("R", "d/a"), ("R", "d/b"), ("A", "d/c")])
    );
    // A repository inside the checkout, and its sidecars, are left out of a walk of
    // the root.
    let inner = Checkout::place(env!("CARGO_BIN_EXE_gos"), "v", true);
    write_tree(&inner.root, &["f"]);
    ok(inner.verb("add", &["--path", "."]));
    assert_eq!(inner.states(), pairs(&[("A", "f")]));
    // Naming the repository refuses the add.
    let output = inner.verb("add", &["--path", "repo.fossil"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
}

/// A named dot directory is walked, a named dot file or ignored file is tracked as
/// `fossil add --force` tracks it, and a large file that a walk finds gets the
/// large-file warning.
/// # Panics
/// Panics if add leaves one of them out or the warning is missing.
#[test]
fn named_entries_override_the_walk_rules_and_a_walked_large_file_warns() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &[".hid/x", ".env", "x.o", "d/a"]);
    ok(c.verb(
        "add",
        &[
            "--path", ".hid", "--path", ".env", "--path", "x.o", "--ignore", "*.o",
        ],
    ));
    assert_eq!(
        c.states(),
        pairs(&[("A", ".env"), ("A", ".hid/x"), ("A", "x.o")])
    );
    // A sparse file over Fossil's default large-file-size takes no disk space.
    let big = std::fs::File::create(c.root.join("d/big")).unwrap();
    big.set_len(20_000_001).unwrap();
    let output = c.verb("add", &["--path", "d"]);
    let stderr = passed(&output);
    assert!(
        stderr.contains("warning: the file \"d/big\" has 20000001 bytes"),
        "{stderr}"
    );
    assert_eq!(
        c.states(),
        pairs(&[
            ("A", ".env"),
            ("A", ".hid/x"),
            ("A", "d/a"),
            ("A", "d/big"),
            ("A", "x.o"),
        ])
    );
}

/// A named file with a name of Fossil's checkout database, or `.fos` at the root, is
/// refused, a named directory of such a name is walked, and the history that the
/// other files make still passes verify.
/// # Panics
/// Panics if add tracks a reserved name or verify fails.
#[test]
fn a_named_reserved_name_is_refused_and_verify_passes() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(
        &c.root,
        &[
            "d/_FOSSIL_",
            "d/a",
            "x_FOSSIL_-wal",
            "d/.fslckout-journal",
            "_fossil_",
            ".fos",
            ".FOS-wal",
            "x/_FOSSIL_/f",
        ],
    );
    for name in [
        "d/_FOSSIL_",
        "x_FOSSIL_-wal",
        "d/.fslckout-journal",
        "_fossil_",
        ".fos",
        ".FOS-wal",
    ] {
        let output = c.verb("add", &["--path", name, "--path", "d/a"]);
        assert_eq!(output.status.code(), Some(1), "{name}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("reserves for its checkout database"),
            "{stderr}"
        );
        assert!(c.states().is_empty(), "{name}");
    }
    // Below the root, `.fos` is no reserved name, so a named one is tracked.
    write_tree(&c.root, &["d/.fos", "d/.FOS-wal"]);
    ok(c.verb("add", &["--path", "d/.fos", "--path", "d/.FOS-wal"]));
    assert_eq!(c.states(), pairs(&[("A", "d/.FOS-wal"), ("A", "d/.fos")]));
    // A named directory of such a name is walked, as Fossil walks it.
    ok(c.verb("add", &["--path", "x/_FOSSIL_"]));
    assert_eq!(
        c.states(),
        pairs(&[("A", "d/.FOS-wal"), ("A", "d/.fos"), ("A", "x/_FOSSIL_/f")])
    );
    // A walk leaves the same names out.
    ok(c.verb("add", &["--path", "."]));
    assert_eq!(
        c.states(),
        pairs(&[
            ("A", "d/.FOS-wal"),
            ("A", "d/.fos"),
            ("A", "d/a"),
            ("A", "x/_FOSSIL_/f"),
        ])
    );
    c.checkin(1);
    ok(c.run(&[c.group, "verify", "--repository", c.repo.to_str().unwrap()]));
}

/// The line of add for a held new top-level path.
/// # Arguments
/// * `name` - The name at the root.
/// * `folder` - Whether it is a folder.
/// # Returns
/// The line, with its newline.
fn held(name: &str, folder: bool) -> String {
    let (kind, pattern) = if folder {
        ("folder", format!("{name}/*"))
    } else {
        ("working file", name.to_owned())
    };
    format!(
        "add held back the new top-level {kind} {name:?}: on the shared branch trunk, the walk of the root folder adds new working files only below the top-level folders that the working copy tracks. To share it, run gos v add --path '{name}'. To keep it private, give its pattern to a compartment: gos v compartment edit NAME --add-path '{pattern}', or gos v compartment new NAME --path '{pattern}'\n"
    )
}

/// The first import on `trunk` adds every new working file. Then `add .` adds new
/// working files only below the top-level folders that the working copy tracks, lists
/// each new top-level folder and working file once, and exits 3. The command that
/// shares one adds it, and the pattern that keeps one out makes `add .` pass with 0.
/// # Panics
/// Panics if a tracked set, a line or an exit status differs.
#[test]
fn add_of_dot_on_a_shared_branch_holds_new_top_level_paths() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
        (env!("CARGO_BIN_EXE_gos"), "v"),
    ] {
        let c = Checkout::new(binary, group);
        write_tree(&c.root, &["src/a", "README"]);
        ok(c.verb("add", &["--path", "."]));
        assert_eq!(c.states(), pairs(&[("A", "README"), ("A", "src/a")]));
        c.share(1);
        write_tree(
            &c.root,
            &[
                "src/b",
                "src/new/c",
                "scratch/s",
                "scratch/deep/t",
                "notes.txt",
            ],
        );
        let output = c.verb("add", &["--path", "."]);
        assert_eq!(output.status.code(), Some(3), "{output:?}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            held("notes.txt", false) + &held("scratch", true)
        );
        assert_eq!(
            c.states(),
            pairs(&[
                ("R", "README"),
                ("R", "src/a"),
                ("A", "src/b"),
                ("A", "src/new/c")
            ])
        );
        // A named folder other than `.` adds every new working file below it.
        ok(c.verb("add", &["--path", "scratch"]));
        // A pattern of a compartment takes the working file, so the walk tracks it for the
        // compartment and holds back nothing.
        ok(c.run(&["i", "init"]));
        ok(c.run(&[group, "compartment", "new", "notes", "--path", "notes.txt"]));
        let output = c.verb("add", &["--path", "."]);
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
        // Status lists the code first, then the group of the compartment `notes`.
        assert_eq!(
            c.states(),
            pairs(&[
                ("R", "README"),
                ("A", "scratch/deep/t"),
                ("A", "scratch/s"),
                ("R", "src/a"),
                ("A", "src/b"),
                ("A", "src/new/c"),
                ("A", "notes.txt"),
            ])
        );
    }
}

/// `add .` with a named path holds back only what no named path takes, and a working
/// copy whose tracked paths are all at the root holds back every new folder.
/// # Panics
/// Panics if a tracked set, a line or an exit status differs.
#[test]
fn add_of_dot_holds_only_what_no_named_path_takes() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["README"]);
    ok(c.verb("add", &["--path", "."]));
    c.share(1);
    write_tree(&c.root, &["docs/a", "docs/b", "lib/l", "top"]);
    let output = c.verb("add", &["--path", ".", "--path", "docs/a", "--path", "top"]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        held("docs", true) + &held("lib", true)
    );
    assert_eq!(
        c.states(),
        pairs(&[("R", "README"), ("A", "docs/a"), ("A", "top")])
    );
    // Now `docs` is a tracked folder, and only `lib` stays held.
    let output = c.verb("add", &["--path", ".", "--path", "lib"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        c.states(),
        pairs(&[
            ("R", "README"),
            ("A", "docs/a"),
            ("A", "docs/b"),
            ("A", "lib/l"),
            ("A", "top")
        ])
    );
}

/// A removal is no first import: after `rm` of every tracked working file on trunk,
/// `add .` still holds back each new top-level name, and a removed folder still counts
/// as tracked. After the removal is committed the head holds no file, and `add .` is a
/// first import again.
/// # Panics
/// Panics if add takes a held path or an exit status differs.
#[test]
fn a_removal_of_every_tracked_file_is_no_first_import() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["src/a", "README"]);
    ok(c.verb("add", &["--path", "."]));
    c.share(1);
    passed(&c.verb("rm", &["--path", "src/a", "--path", "README"]));
    write_tree(&c.root, &["scratch/secret", "notes.txt", "src/new"]);
    let output = c.verb("add", &["--path", "."]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        held("notes.txt", false) + &held("scratch", true)
    );
    assert_eq!(
        c.states(),
        pairs(&[("D", "README"), ("D", "src/a"), ("A", "src/new")])
    );
    passed(&c.verb("rm", &["--path", "src/new"]));
    c.share(2);
    assert!(c.states().is_empty());
    let output = c.verb("add", &["--path", "."]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        c.states(),
        pairs(&[
            ("A", "README"),
            ("A", "notes.txt"),
            ("A", "scratch/secret"),
            ("A", "src/a"),
            ("A", "src/new")
        ])
    );
}

/// The pattern that the held line gives for a folder whose name holds glob characters
/// matches that folder, so with it `add .` passes and tracks the folder for the
/// compartment.
/// # Panics
/// Panics if the pattern does not take the folder.
#[test]
fn the_suggested_pattern_keeps_out_a_folder_with_glob_characters() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["README"]);
    ok(c.verb("add", &["--path", "."]));
    c.share(1);
    write_tree(&c.root, &["x[1]/f", "x1/g"]);
    let output = c.verb("add", &["--path", "."]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("gos v compartment new NAME --path 'x[[]1]/*'\n"),
        "{stderr}"
    );
    ok(c.run(&["i", "init"]));
    ok(c.run(&[
        "v",
        "compartment",
        "new",
        "scratch",
        "--path",
        "x[[]1]/*",
        "--path",
        "x1/*",
    ]));
    let output = c.verb("add", &["--path", "."]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(
        c.states(),
        pairs(&[("R", "README"), ("A", "x1/g"), ("A", "x[1]/f")])
    );
    let committed = ok(c.verb("commit", &["-m", "scratch"]));
    assert!(
        committed.starts_with("Recorded private check-in of the compartment scratch: "),
        "{committed}"
    );
}

/// From a subfolder, the held line names the share command from the current folder,
/// as `--path` reads it, and the command that it prints adds the held folder.
/// # Panics
/// Panics if the printed command differs or does not add the folder.
#[test]
fn the_share_command_of_a_held_folder_works_from_a_subfolder() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["src/a"]);
    ok(c.verb("add", &["--path", "."]));
    c.share(1);
    write_tree(&c.root, &["newtop/n"]);
    let in_src = |args: &[&str]| {
        Command::new(c.binary)
            .env("HOME", &c.home)
            .env("XDG_CONFIG_HOME", &c.home)
            .env("XDG_DATA_HOME", &c.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(c.root.join("src"))
            .args(args)
            .output()
            .unwrap()
    };
    let output = in_src(&["v", "add", "--path", ".."]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("the walk of the root folder adds")
            && stderr.contains("To share it, run gos v add --path '../newtop'. To keep")
            && stderr.contains("gos v compartment new NAME --path 'newtop/*'"),
        "{stderr}"
    );
    let output = in_src(&["v", "add", "--path", "../newtop"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(c.states(), pairs(&[("A", "newtop/n"), ("R", "src/a")]));
}

/// A pending add does not end the first import: on a fresh `trunk` whose head holds
/// no working file, `add .` after an add of one named file adds every new working file.
/// # Panics
/// Panics if add holds a path back or an exit status differs.
#[test]
fn a_pending_add_keeps_the_first_import() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["README", "src/a", "scratch/s", "notes.txt"]);
    ok(c.verb("add", &["--path", "README"]));
    let output = c.verb("add", &["--path", "."]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        c.states(),
        pairs(&[
            ("A", "README"),
            ("A", "notes.txt"),
            ("A", "scratch/s"),
            ("A", "src/a")
        ])
    );
}

/// On a private branch `add .` adds every new working file, as `fossil add .` does.
/// # Panics
/// Panics if a tracked set or an exit status differs.
#[test]
fn add_of_dot_on_a_private_branch_adds_every_new_path() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    write_tree(&c.root, &["src/a"]);
    ok(c.verb("add", &["--path", "."]));
    c.checkin(1);
    write_tree(&c.root, &["scratch/s", "notes.txt", "src/b"]);
    ok(c.verb("add", &["--path", "."]));
    assert_eq!(
        c.states(),
        pairs(&[
            ("A", "notes.txt"),
            ("A", "scratch/s"),
            ("R", "src/a"),
            ("A", "src/b")
        ])
    );
}

/// Over a Git worktree, `.git` at the root as a folder or as a file, add refuses every
/// path before any write and names Git. A `.git` below the root changes nothing.
/// # Panics
/// Panics if add tracks a path or a message differs.
#[test]
fn add_over_a_git_worktree_refuses_every_path() {
    for git in ["folder", "file"] {
        let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
        write_tree(&c.root, &["src/a", "sub/.git/config", "sub/x"]);
        ok(c.verb("add", &["--path", "sub"]));
        assert_eq!(c.states(), pairs(&[("A", "sub/x")]));
        if git == "folder" {
            write_tree(&c.root, &[".git/HEAD"]);
        } else {
            std::fs::write(c.root.join(".git"), b"gitdir: /elsewhere\n").unwrap();
        }
        for (paths, shown) in [
            (vec!["src/a"], "\"src/a\""),
            (vec!["."], "\".\""),
            (vec!["src/a", "src"], "\"src/a\" and 1 other path"),
            (vec!["src/a", "src", "sub/x"], "\"src/a\" and 2 other paths"),
        ] {
            let mut flags = Vec::new();
            for path in paths {
                flags.extend(["--path", path]);
            }
            let output = c.verb("add", &flags);
            assert_eq!(output.status.code(), Some(1), "{git}: {output:?}");
            assert_eq!(
                String::from_utf8(output.stderr).unwrap(),
                format!(
                    "add refuses {shown}: the root of this working copy holds .git, so Git holds the code of this working copy; commit it with git. Gossil tracks only the paths of the private compartments here, and records them on the private branch of each compartment\n"
                ),
                "{git}"
            );
            assert_eq!(c.states(), pairs(&[("A", "sub/x")]), "{git}");
        }
    }
}

/// Run Fossil with the reference executable.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The home of the run.
/// * `dir` - The working folder.
/// * `args` - The arguments.
/// # Returns
/// The finished process.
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
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The home of the run.
/// * `dir` - The working folder.
/// * `args` - The arguments.
/// # Returns
/// Standard output.
/// # Panics
/// Panics if Fossil fails.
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

/// Give the paths of a checkout table in the order of their row IDs.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The home of the run.
/// * `dir` - The working folder of the query.
/// * `query` - The query.
/// # Returns
/// The paths, one for each row.
fn fossil_rows(fossil: &Path, home: &Path, dir: &Path, query: &[&str]) -> Vec<String> {
    fossil_ok(fossil, home, dir, query)
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just add-oracle"]
/// The same tree, added with `fossil add DIR` and with `gos v add --path DIR`, gives
/// the same tracked paths in the same row order, and the same file list in each
/// check-in, under the same ignore-glob, with and without `--dotfiles`. The one
/// difference is a symlink, which Fossil adds as a copy of its target and Gossil
/// skips. Stock Fossil then checks the repository of `gos`.
/// # Panics
/// Panics if a tracked set, an order, a file list or a check by Fossil differs.
fn stock_fossil_adds_the_same_tree() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let home = c.home.clone();
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let frepo = home.join("fossil.repo");
    let frepo_text = frepo.to_str().unwrap().to_owned();
    let repo = c.repo.to_str().unwrap().to_owned();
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
    // Both use the ignore-glob that `gos v init` writes, and one pattern more. Stock
    // Fossil also ignores `.claude/*`, a default agent pattern that claims its paths in
    // `gos` until a compartment holds it, and so keeps `.claude` out of the walk.
    let ignore = ".git,*/.git,.git/*,*/.git/*,*.o";
    let agentic = format!("{ignore},.claude/*");
    fossil_ok(
        &fossil,
        &home,
        &work,
        &["settings", "ignore-glob", &agentic],
    );
    fossil_ok(
        &fossil,
        &home,
        &home,
        &["settings", "ignore-glob", ignore, "-R", &repo],
    );
    let tree = [
        "src/main.c",
        "src/lib/z.c",
        "src/lib/a.c",
        "src/Zeta.c",
        "src/build.o",
        "src/.hidden",
        "src/.cache/x",
        "src/repo-a/.git/config",
        "src/repo-a/.git/objects/1",
        "src/repo-a/code.c",
        "src/_FOSSIL_",
        "src/x_FOSSIL_-wal",
        "docs/guide.md",
        "docs/a b.md",
        "top.txt",
        ".claude/settings.json",
    ];
    for base in [&c.root, &work] {
        write_tree(base, &tree);
        // A Git worktree keeps a `.git` file in place of the directory.
        std::fs::write(base.join("src/worktree.git"), b"not a pattern").unwrap();
        std::fs::create_dir_all(base.join("src/wt")).unwrap();
        std::fs::write(base.join("src/wt/.git"), b"gitdir: elsewhere").unwrap();
        std::fs::write(base.join("src/wt/w.c"), b"w").unwrap();
        std::os::unix::fs::symlink("main.c", base.join("src/link.c")).unwrap();
        std::fs::create_dir_all(base.join("empty/inner")).unwrap();
    }
    let gos_rows = || {
        fossil_rows(
            &fossil,
            &home,
            &home,
            &[
                "sql",
                "-R",
                &repo,
                "SELECT pathname FROM g_vfile ORDER BY id",
            ],
        )
    };
    let fossil_vfile = || {
        fossil_rows(
            &fossil,
            &home,
            &work,
            &["sql", "SELECT pathname FROM vfile ORDER BY id"],
        )
    };
    // One: the directories without dot files, and a named file.
    let stderr = passed(&c.verb(
        "add",
        &["--path", "src", "--path", "empty", "--path", "top.txt"],
    ));
    assert_eq!(stderr, "add skipped \"src/link.c\": it is a symlink\n");
    fossil_ok(&fossil, &home, &work, &["add", "src", "empty", "top.txt"]);
    let mut theirs = fossil_vfile();
    // Fossil adds the symlink as a copy of its target; Gossil skips it.
    assert!(theirs.contains(&"src/link.c".to_owned()), "{theirs:?}");
    theirs.retain(|path| path != "src/link.c");
    assert_eq!(gos_rows(), theirs);
    assert_eq!(
        theirs,
        [
            "src/Zeta.c",
            "src/lib/a.c",
            "src/lib/z.c",
            "src/main.c",
            "src/repo-a/code.c",
            "src/worktree.git",
            "src/wt/w.c",
            "top.txt",
        ]
    );
    fossil_ok(&fossil, &home, &work, &["rm", "src/link.c"]);
    let commit = |second: u32| {
        let date = format!("2026-11-20T00:00:{second:02}");
        fossil_ok(
            &fossil,
            &home,
            &work,
            &[
                "commit",
                "-m",
                "change",
                "--no-warnings",
                "--date-override",
                &date,
            ],
        );
        fossil_ok(&fossil, &home, &work, &["info"])
            .lines()
            .find_map(|line| line.strip_prefix("checkout:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    };
    let mut checkins = vec![(c.checkin(1), commit(1))];
    // Two: a removal under a directory stays, and the whole root with dot files.
    passed(&c.verb("rm", &["--path", "src/main.c"]));
    fossil_ok(&fossil, &home, &work, &["rm", "src/main.c"]);
    // The first check-in started the private branch `notes`, so `add .` adds every new
    // working file, as `fossil add .` does.
    let stderr = passed(&c.verb("add", &["--dotfiles", "--path", "."]));
    assert!(
        stderr.contains("add skipped \".claude\": it matches the agent pattern \".claude/*\""),
        "{stderr}"
    );
    fossil_ok(&fossil, &home, &work, &["add", "--dotfiles", "."]);
    let mut theirs = fossil_vfile();
    theirs.retain(|path| path != "src/link.c");
    assert_eq!(gos_rows(), theirs);
    assert!(theirs.contains(&"src/.cache/x".to_owned()), "{theirs:?}");
    assert!(
        !theirs
            .iter()
            .any(|path| path.contains(".git/") || path.starts_with(".claude/")),
        "{theirs:?}"
    );
    // The walk of Fossil found the symlink again; keep it out of both check-ins.
    fossil_ok(&fossil, &home, &work, &["rm", "src/link.c"]);
    checkins.push((c.checkin(2), commit(2)));
    let ls = |dir: &Path, repo: Option<&str>, hash: &str| {
        let mut args = vec!["ls"];
        if let Some(repo) = repo {
            args.extend(["-R", repo]);
        }
        args.extend(["-r", hash]);
        fossil_ok(&fossil, &home, dir, &args)
    };
    for (gos, theirs) in &checkins {
        assert_eq!(
            ls(&home, Some(&repo), gos),
            ls(&work, None, theirs),
            "{gos}"
        );
    }
    let integrity = fossil_ok(
        &fossil,
        &home,
        &home,
        &["test-integrity", "--parse", "-R", &repo],
    );
    assert!(
        integrity.ends_with("low-level database integrity-check: ok\n")
            && integrity.contains("blobs checked: 0 errors\n0 control artifacts failed to parse\n"),
        "{integrity}"
    );
    ok(c.run(&["v", "verify", "--repository", &repo]));
}
