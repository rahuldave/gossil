//! Check `gos v rm`, its alias `forget`, the states of status and the refusal of a
//! missing file at commit, through fresh processes.
//!
//! The ignored test `stock_fossil_matches_removals` runs the same steps in the pinned
//! Fossil, with `fossil rm` and `fossil commit`, and compares the file list of each
//! check-in and the states of status. It then reads the repository of `gos` with
//! stock Fossil. Run it with `just remove-oracle`.
use std::{
    collections::BTreeSet,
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

    /// Run a verb on paths, each after `--path`.
    /// # Arguments
    /// * `verb` - The verb, such as `add` or `rm`.
    /// * `paths` - The paths.
    /// # Returns
    /// The finished process.
    fn paths(&self, verb: &str, paths: &[&str]) -> Output {
        let flags: Vec<&str> = paths.iter().flat_map(|path| ["--path", path]).collect();
        self.verb(verb, &flags)
    }

    /// Track paths.
    /// # Arguments
    /// * `paths` - The paths.
    /// # Panics
    /// Panics if add fails.
    fn track(&self, paths: &[&str]) {
        ok(self.paths("add", paths));
    }

    /// Commit every tracked working file at the given second of 2026-11-20. The first
    /// commit that passes starts the private branch `notes`, and each later commit
    /// extends it.
    /// # Arguments
    /// * `second` - The second of the date.
    /// # Returns
    /// The finished process.
    fn commit(&self, second: u32) -> Output {
        self.commit_with(second, &[])
    }

    /// Commit every tracked working file at the given second of 2026-11-20, with more
    /// flags. The first commit that passes starts the private branch `notes`.
    /// # Arguments
    /// * `second` - The second of the date.
    /// * `extra` - The flags after the others, such as `--hash`.
    /// # Returns
    /// The finished process.
    fn commit_with(&self, second: u32, extra: &[&str]) -> Output {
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
        flags.extend_from_slice(extra);
        let output = self.verb("commit", &flags);
        if output.status.success() {
            self.branched.set(true);
        }
        output
    }

    /// Commit and return the hash of the new check-in.
    /// # Arguments
    /// * `second` - The second of the date.
    /// # Returns
    /// The full hash.
    /// # Panics
    /// Panics if the commit fails or changes nothing.
    fn checkin(&self, second: u32) -> String {
        ok(self.commit(second))
            .strip_prefix("Recorded private check-in: ")
            .expect("a check-in")
            .trim_end()
            .to_owned()
    }

    /// Give the state letter of each path that status prints.
    /// # Returns
    /// `(letter, path)` pairs in path order.
    fn states(&self) -> Vec<(String, String)> {
        let text = ok(self.verb("status", &[]));
        let body = text.strip_prefix(HEADING).expect("the heading of status");
        body.lines()
            .map(|line| {
                let mut parts = line.split('\t');
                let state = parts.next().unwrap().to_owned();
                let path = parts.next().unwrap().trim_matches('"').to_owned();
                (state, path)
            })
            .collect()
    }

    /// Give the state and path of each line of status, run with `flags`.
    /// # Arguments
    /// * `flags` - The flags after the selections, such as `--hash`.
    /// # Returns
    /// The pairs of state and path, in path order.
    fn states_with(&self, flags: &[&str]) -> Vec<(String, String)> {
        let text = ok(self.verb("status", flags));
        let body = text.strip_prefix(HEADING).expect("the heading of status");
        body.lines()
            .map(|line| {
                let mut parts = line.split('\t');
                let state = parts.next().unwrap().to_owned();
                let path = parts.next().unwrap().trim_matches('"').to_owned();
                (state, path)
            })
            .collect()
    }

    /// Write a file below the root, with its directories.
    /// # Arguments
    /// * `path` - The relative path.
    /// * `bytes` - The content.
    fn write(&self, path: &str, bytes: &[u8]) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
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

/// Require a failure with status 1, and give stderr.
/// # Arguments
/// * `output` - The finished process.
/// # Returns
/// Standard error.
/// # Panics
/// Panics if the process did not fail with 1.
fn refused(output: Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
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
/// Each executable, group and name of the command marks a recorded file `D`, keeps it
/// on disk, and the next commit, whose only change is the removal, leaves it out.
/// # Panics
/// Panics if a state, a file or a commit differs.
fn rm_and_forget_through_every_alias() {
    for (binary, group, name) in [
        (env!("CARGO_BIN_EXE_gos"), "v", "rm"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs", "forget"),
        (env!("CARGO_BIN_EXE_gos"), "vcs", "forget"),
        (env!("CARGO_BIN_EXE_gossil"), "v", "rm"),
    ] {
        let c = Checkout::new(binary, group);
        c.write("a", b"a1");
        c.write("b", b"b1");
        c.track(&["a", "b"]);
        c.checkin(1);
        let listed = ok(c.paths(name, &["b"]));
        assert_eq!(listed, format!("{HEADING}R\t\"a\"\nD\t\"b\"\n"));
        assert_eq!(std::fs::read(c.root.join("b")).unwrap(), b"b1");
        c.checkin(2);
        assert_eq!(c.states(), pairs(&[("R", "a")]));
        assert_eq!(std::fs::read(c.root.join("b")).unwrap(), b"b1");
        ok(c.run(&[group, "verify", "--repository", c.repo.to_str().unwrap()]));
    }
}

#[test]
/// Status marks a missing tracked file `!`, a commit refuses with its name and
/// `gos v rm`, and after rm the commit passes.
/// # Panics
/// Panics if the state, the refusal or the commit differs.
fn missing_file_in_status_and_at_commit() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.write("a", b"a1");
    c.write("d/c", b"c1");
    c.track(&["a", "d/c"]);
    c.checkin(1);
    std::fs::remove_file(c.root.join("d/c")).unwrap();
    assert_eq!(c.states(), pairs(&[("R", "a"), ("!", "d/c")]));
    assert_eq!(
        refused(c.commit(2)),
        "the tracked file \"d/c\" is missing from the checkout; restore it, or run gos v rm to stop tracking it\n"
    );
    ok(c.paths("rm", &["d/c"]));
    assert_eq!(c.states(), pairs(&[("R", "a"), ("D", "d/c")]));
    c.checkin(2);
    assert_eq!(c.states(), pairs(&[("R", "a")]));
}

#[test]
/// rm refuses an untracked path and a call without `--path`, and changes nothing.
/// An added path that was never committed loses its row.
/// # Panics
/// Panics if a refusal passes or a state differs.
fn rm_refusals_and_added_paths() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gossil"), "vcs");
    c.write("a", b"a1");
    c.write("e", b"e1");
    c.track(&["a"]);
    ok(c.paths("add", &["e"]));
    assert_eq!(
        refused(c.paths("rm", &["e", "nope"])),
        "cannot remove \"nope\": it is not tracked\n"
    );
    assert_eq!(
        refused(c.verb("rm", &[])),
        "rm requires at least one --path PATH\n"
    );
    assert_eq!(c.states(), pairs(&[("A", "a"), ("A", "e")]));
    ok(c.paths("forget", &["e"]));
    assert_eq!(c.states(), pairs(&[("A", "a")]));
    assert!(c.root.join("e").exists());
    let help = ok(c.run(&["vcs", "rm", "--help"]));
    assert!(help.starts_with("Usage: gossil vcs rm|forget "), "{help}");
    assert_eq!(ok(c.run(&["v", "help", "forget"])), help);
}

#[test]
/// An added file that is missing shows `!`, and a commit refuses with its name. rm
/// drops its row at once. A removed file that add tracks again is `R`,
/// and the commit records no change.
/// # Panics
/// Panics if a state, a refusal or a commit differs.
fn missing_added_file_and_add_after_rm() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.write("a", b"a1");
    c.write("b", b"b1");
    c.track(&["a", "b"]);
    c.checkin(1);
    c.write("n", b"n1");
    c.track(&["n"]);
    std::fs::remove_file(c.root.join("n")).unwrap();
    assert_eq!(c.states(), pairs(&[("R", "a"), ("R", "b"), ("!", "n")]));
    assert_eq!(
        refused(c.commit(2)),
        "the tracked file \"n\" is missing from the checkout; restore it, or run gos v rm to stop tracking it\n"
    );
    ok(c.paths("rm", &["n"]));
    assert_eq!(c.states(), pairs(&[("R", "a"), ("R", "b")]));
    ok(c.paths("rm", &["b"]));
    assert_eq!(c.states(), pairs(&[("R", "a"), ("D", "b")]));
    let listed = ok(c.paths("add", &["b"]));
    assert!(listed.ends_with("R\t\"b\"\n"), "{listed}");
    assert_eq!(
        refused(c.commit(2)),
        "No changes: no tracked file of the commit has changed, so it records nothing\n"
    );
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
}

#[test]
/// While rm marks a path, add tracks a case alias or a path below it, as Fossil does.
/// The marked path leaves at the commit, so no check-in holds both. A path that stays
/// tracked still may not alias another, and rm's path may not come back beside its
/// alias. Open, commit and verify admit each state.
/// # Panics
/// Panics if a state, a refusal or a check-in differs.
fn add_tracks_an_alias_of_a_removed_path() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.write("a", b"a1");
    c.write("b", b"b1");
    c.track(&["a", "b"]);
    c.checkin(1);
    // A live path still refuses its case alias.
    c.write("B", b"B1");
    assert!(refused(c.paths("add", &["B"])).contains("aliased tracked path \"B\""));
    std::fs::remove_file(c.root.join("B")).unwrap();
    // A case alias of a removed path.
    ok(c.paths("rm", &["a"]));
    std::fs::remove_file(c.root.join("a")).unwrap();
    c.write("A", b"A1");
    c.track(&["A"]);
    assert_eq!(c.states(), pairs(&[("A", "A"), ("D", "a"), ("R", "b")]));
    // The removed path may not come back beside its alias.
    c.write("a", b"a2");
    assert!(refused(c.paths("add", &["a"])).contains("aliased tracked path \"a\""));
    std::fs::remove_file(c.root.join("a")).unwrap();
    c.checkin(2);
    assert_eq!(c.states(), pairs(&[("R", "A"), ("R", "b")]));
    // A path below a removed file, which is now a directory.
    ok(c.paths("rm", &["b"]));
    std::fs::remove_file(c.root.join("b")).unwrap();
    c.write("b/x", b"x1");
    ok(c.paths("add", &["b/x"]));
    assert_eq!(c.states(), pairs(&[("R", "A"), ("D", "b"), ("A", "b/x")]));
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
    c.checkin(3);
    assert_eq!(c.states(), pairs(&[("R", "A"), ("R", "b/x")]));
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
}

/// Run the pinned Fossil reference through jlog in a folder, and give the process.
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

/// Give the states of `fossil changes` as the letters of `gos v status`.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The home of the run.
/// * `dir` - The Fossil checkout.
/// # Returns
/// `(letter, path)` pairs for each removed, missing, added and edited path, in path
/// order.
fn fossil_states(fossil: &Path, home: &Path, dir: &Path) -> Vec<(String, String)> {
    let mut states: Vec<(String, String)> = fossil_ok(fossil, home, dir, &["changes"])
        .lines()
        .filter_map(|line| {
            let (class, path) = line.split_once(char::is_whitespace)?;
            let letter = match class {
                "DELETED" => "D",
                "MISSING" => "!",
                "ADDED" => "A",
                "EDITED" | "EXECUTABLE" | "UNEXEC" => "E",
                _ => return None,
            };
            Some((letter.to_owned(), path.trim().to_owned()))
        })
        .collect();
    states.sort_by(|a, b| a.1.cmp(&b.1));
    states
}

/// Keep the removed, missing, added and edited states of `gos v status`.
/// # Arguments
/// * `c` - The checkout.
/// # Returns
/// The pairs whose letter is `D`, `!`, `A` or `E`.
fn gos_changes(c: &Checkout) -> Vec<(String, String)> {
    c.states()
        .into_iter()
        .filter(|(state, _)| state != "R")
        .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just remove-oracle"]
/// The same steps in `gos` and in the pinned Fossil give the same file list in each
/// check-in and the same removed, missing and added states, a case alias of a removed
/// path included. Both add a path below a removed file. There Fossil's commit refuses,
/// and `gos` records the check-in. Stock Fossil then reads
/// the repository of `gos`: `test-integrity` finds no error, `timeline` lists each
/// check-in, and a rebuild of a copy makes the same `mlink` rows as `gos` wrote.
/// # Panics
/// Panics if a file list, a state or a reading by Fossil differs.
fn stock_fossil_matches_removals() {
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
    let both_write = |path: &str, bytes: &[u8]| {
        c.write(path, bytes);
        let full = work.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, bytes).unwrap();
    };
    let fossil_commit = |second: u32| {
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
    let fossil_ls = |hash: &str| fossil_ok(&fossil, &home, &work, &["ls", "-r", hash]);
    let gos_ls = |hash: &str| {
        fossil_ok(
            &fossil,
            &home,
            &home,
            &["ls", "-R", c.repo.to_str().unwrap(), "-r", hash],
        )
    };
    let mut checkins = Vec::new();

    // One: three files.
    for path in ["a", "b", "d/c"] {
        both_write(path, path.as_bytes());
    }
    c.track(&["a", "b", "d/c"]);
    fossil_ok(&fossil, &home, &work, &["add", "a", "b", "d/c"]);
    checkins.push((c.checkin(1), fossil_commit(1)));

    // Two: a commit whose only change is the removal of b, which stays on disk.
    ok(c.paths("rm", &["b"]));
    fossil_ok(&fossil, &home, &work, &["rm", "b"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    assert_eq!(gos_changes(&c), pairs(&[("D", "b")]));
    checkins.push((c.checkin(2), fossil_commit(2)));
    assert!(c.root.join("b").exists() && work.join("b").exists());

    // Three: d/c is deleted from disk; both refuse the commit, then rm clears it.
    std::fs::remove_file(c.root.join("d/c")).unwrap();
    std::fs::remove_file(work.join("d/c")).unwrap();
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    assert_eq!(gos_changes(&c), pairs(&[("!", "d/c")]));
    assert!(refused(c.commit(3)).contains("\"d/c\""));
    assert!(
        !fossil_run(
            &fossil,
            &home,
            &work,
            &["commit", "-m", "x", "--no-warnings"]
        )
        .status
        .success()
    );
    ok(c.paths("rm", &["d/c"]));
    fossil_ok(&fossil, &home, &work, &["rm", "d/c"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    checkins.push((c.checkin(3), fossil_commit(3)));

    // An added path that rm names loses its row in both.
    both_write("e", b"e");
    ok(c.paths("add", &["e"]));
    fossil_ok(&fossil, &home, &work, &["add", "e"]);
    ok(c.paths("rm", &["e"]));
    fossil_ok(&fossil, &home, &work, &["rm", "e"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    assert!(gos_changes(&c).is_empty());

    // Four: b comes back.
    c.track(&["b"]);
    fossil_ok(&fossil, &home, &work, &["add", "b"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    checkins.push((c.checkin(4), fossil_commit(4)));

    // Five: a is removed and a case alias A is added; both accept it.
    ok(c.paths("rm", &["a"]));
    fossil_ok(&fossil, &home, &work, &["rm", "a"]);
    std::fs::remove_file(c.root.join("a")).unwrap();
    std::fs::remove_file(work.join("a")).unwrap();
    both_write("A", b"A");
    c.track(&["A"]);
    fossil_ok(&fossil, &home, &work, &["add", "A"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    checkins.push((c.checkin(5), fossil_commit(5)));

    for (gos, theirs) in &checkins {
        assert_eq!(gos_ls(gos), fossil_ls(theirs), "{gos}");
    }

    // Six: b is removed, becomes a directory, and b/x is added below it. Both add
    // b/x and show the same states. Fossil's commit then refuses, because it looks
    // at b as a file; gos records the check-in, and Fossil reads it below.
    ok(c.paths("rm", &["b"]));
    fossil_ok(&fossil, &home, &work, &["rm", "b"]);
    std::fs::remove_file(c.root.join("b")).unwrap();
    std::fs::remove_file(work.join("b")).unwrap();
    both_write("b/x", b"x");
    c.track(&["b/x"]);
    fossil_ok(&fossil, &home, &work, &["add", "b/x"]);
    assert_eq!(gos_changes(&c), fossil_states(&fossil, &home, &work));
    let refusal = fossil_run(
        &fossil,
        &home,
        &work,
        &["commit", "-m", "change", "--no-warnings"],
    );
    assert!(
        !refusal.status.success()
            && String::from_utf8_lossy(&refusal.stderr).contains("not an ordinary file"),
        "{refusal:?}"
    );
    checkins.push((c.checkin(6), String::new()));

    let listed: Vec<String> = checkins.iter().map(|(gos, _)| gos_ls(gos)).collect();
    assert_eq!(
        listed,
        [
            "a\nb\nd/c\n",
            "a\nd/c\n",
            "a\n",
            "a\nb\n",
            "A\nb\n",
            "A\nb/x\n"
        ]
    );

    // Stock Fossil reads the repository of gos.
    let repo = c.repo.to_str().unwrap().to_owned();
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
    assert!(integrity.contains("  7 manifests\n"), "{integrity}");
    let timeline = fossil_ok(
        &fossil,
        &home,
        &home,
        &["timeline", "-n", "10", "-R", &repo],
    );
    for (gos, _) in &checkins {
        assert!(
            timeline.contains(&format!("[{}]", &gos[..10])),
            "{timeline}"
        );
    }
    // A rebuild of a copy crosslinks each check-in with Fossil's own code.
    let copy = home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy = copy.to_str().unwrap().to_owned();
    fossil_ok(&fossil, &home, &home, &["rebuild", &copy]);
    let mlink = |repo: &str| -> BTreeSet<String> {
        fossil_ok(
            &fossil,
            &home,
            &home,
            &[
                "sql",
                "-R",
                repo,
                "SELECT (SELECT uuid FROM blob WHERE rid=mid),coalesce((SELECT uuid FROM blob WHERE rid=fid),'-'),(SELECT uuid FROM blob WHERE rid=pmid),coalesce((SELECT uuid FROM blob WHERE rid=pid),'-'),(SELECT name FROM filename WHERE fnid=mlink.fnid),pfnid,mperm,isaux FROM mlink",
            ],
        )
        .lines()
        .map(str::to_owned)
        .collect()
    };
    let ours = mlink(&repo);
    assert_eq!(ours, mlink(&copy));
    assert_eq!(
        ours.iter()
            .filter(|row| row.split('|').nth(1) == Some("-"))
            .count(),
        4,
        "four removal rows: {ours:?}"
    );
    ok(c.run(&["v", "verify", "--repository", &repo]));
}

#[test]
/// Status prints `E` for an edited file through every alias, and `--hash` finds an
/// edit of the same size that keeps the recorded time. A commit records the edit, and
/// status then prints `R` again.
/// # Panics
/// Panics if a state or a commit differs.
fn status_prints_e_for_an_edit_and_hash_reads_every_file() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gos"), "v"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    ] {
        let c = Checkout::new(binary, group);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
        let set_mtime = |path: &str| {
            std::fs::File::options()
                .write(true)
                .open(c.root.join(path))
                .unwrap()
                .set_modified(old)
                .unwrap();
        };
        for path in ["a", "b", "c"] {
            c.write(path, b"same");
            set_mtime(path);
        }
        c.track(&["a", "b", "c"]);
        c.checkin(1);
        assert_eq!(
            c.states_with(&["--hash"]),
            pairs(&[("R", "a"), ("R", "b"), ("R", "c")])
        );
        // An edit of another size, and one of the same size that keeps the time. The
        // write moves the change time of b, so status reads it, where Fossil does not.
        c.write("a", b"longer");
        c.write("b", b"SAME");
        set_mtime("b");
        assert_eq!(c.states(), pairs(&[("E", "a"), ("E", "b"), ("R", "c")]));
        assert_eq!(
            c.states_with(&["--hash"]),
            pairs(&[("E", "a"), ("E", "b"), ("R", "c")])
        );
        assert!(!c.verb("status", &["--hash", "--hash"]).status.success());
        assert!(!c.verb("status", &["--hash", "x"]).status.success());
        let out = c.commit_with(2, &["--hash"]);
        assert!(ok(out).starts_with("Recorded private check-in: "));
        assert_eq!(
            c.states_with(&["--hash"]),
            pairs(&[("R", "a"), ("R", "b"), ("R", "c")])
        );
    }
}
