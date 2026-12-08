//! Check `gos v diff` through fresh processes.
//!
//! The tests record a history of private and shared check-ins, with a binary file, an
//! empty file, an executable file, a removed file, files with a UTF-8 and a UTF-16
//! byte order mark and a file with no final newline. They then edit, add, remove and
//! delete working files, and check the text of the diff of the working files and of
//! two versions, its refusals with their exit statuses, and that a diff changes no
//! byte of the repository.
//!
//! The ignored test `stock_fossil_diffs_every_pair_and_the_working_files` runs the
//! pinned Fossil 2.29 on a copy of the same repository, and compares `fossil diff`
//! with `gos v diff`: between each pair of versions, and in a Fossil checkout of the
//! copy with the same working edits. Run it with `just diff-oracle`.
#[path = "support/closed_stdout.rs"]
mod closed_stdout;

use std::{
    collections::BTreeSet,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    time::{Duration, SystemTime},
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

/// Thirty numbered lines, with some lines replaced.
fn numbers(changes: &[(usize, &str)]) -> Vec<u8> {
    (1..=30)
        .map(|n| {
            changes
                .iter()
                .find(|(line, _)| *line == n)
                .map_or(format!("{n}\n"), |(_, text)| format!("{text}\n"))
        })
        .collect::<String>()
        .into_bytes()
}

/// A text of many lines, with one line replaced, so that old versions are deltas.
fn long_text(edit: &str) -> Vec<u8> {
    (0..400)
        .map(|n| {
            if n == 200 {
                format!("{edit}\n")
            } else {
                format!("line {n} of the long file\n")
            }
        })
        .collect::<String>()
        .into_bytes()
}

/// UTF-16 with a little-endian byte order mark.
fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// The files of each version of the fixture, with the scope of each commit.
///
/// The first two versions are private. The third publishes `README.md` in a shared
/// commit beside the private files. The last two change the long file and others.
fn versions() -> Vec<(&'static str, Vec<File>)> {
    let v1 = vec![
        ("a", numbers(&[]), false),
        ("bin", vec![0, 1, 2], false),
        ("bom", b"\xef\xbb\xbfbom\n".to_vec(), false),
        ("d/deep", b"deep\n".to_vec(), false),
        ("empty", Vec::new(), false),
        ("long", long_text("first"), false),
        ("u16", utf16("hi\nthere\n"), false),
        ("x", b"ex\n".to_vec(), true),
    ];
    let mut v2: Vec<File> = v1.iter().filter(|f| f.0 != "d/deep").cloned().collect();
    v2[0].1 = numbers(&[(7, "seven")]);
    v2.push(("c", b"sea, with no newline".to_vec(), false));
    v2[5].1 = utf16("hi\nyou\n");
    v2.sort_by_key(|f| f.0);
    let mut v3 = v2.clone();
    v3.push(("README.md", b"# Shared\n".to_vec(), false));
    v3.sort_by_key(|f| f.0);
    let mut v4 = v3.clone();
    set(&mut v4, "long", long_text("second"));
    set(&mut v4, "bom", b"\xef\xbb\xbfbom two\n".to_vec());
    let mut v5 = v4.clone();
    set(&mut v5, "long", long_text("third"));
    set(&mut v5, "a", numbers(&[(7, "seven"), (25, "twenty-five")]));
    set(&mut v5, "c", b"sea, with no newline\n".to_vec());
    vec![
        ("private", v1),
        ("private", v2),
        ("shared", v3),
        ("private", v4),
        ("private", v5),
    ]
}

/// Replace the bytes of a file of a version.
fn set(files: &mut [File], path: &str, bytes: Vec<u8>) {
    files.iter_mut().find(|f| f.0 == path).unwrap().1 = bytes;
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

    /// Show changes with `diff`.
    fn diff(&self, flags: &[&str]) -> Output {
        self.verb("diff", flags)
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
    fn log(&self) -> Vec<String> {
        ok(self.verb("log", &["--limit", "0"]))
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).unwrap();
                value["hash"].as_str().unwrap().to_owned()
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

/// Make the working edits of the tests in a folder, and give each file a time far
/// from its record, so that both Gossil and Fossil read it again.
///
/// `a`, `bin` and `long` change, `u16` gains a line, `c` goes, `empty` becomes
/// executable, and `n` appears. The caller then adds `n` and removes `x`.
fn edit(root: &Path) {
    std::fs::write(
        root.join("a"),
        numbers(&[(1, "uno"), (7, "seven"), (25, "twenty-five")]),
    )
    .unwrap();
    std::fs::write(root.join("bin"), [0, 1, 3]).unwrap();
    std::fs::write(root.join("long"), long_text("edited")).unwrap();
    std::fs::write(root.join("u16"), utf16("hi\nyou\nall\n")).unwrap();
    std::fs::remove_file(root.join("c")).unwrap();
    std::fs::set_permissions(root.join("empty"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(root.join("n"), b"new\n").unwrap();
    let later = SystemTime::UNIX_EPOCH + Duration::from_secs(1_900_000_000);
    for path in ["a", "bin", "long", "u16", "empty", "n"] {
        let file = std::fs::File::options()
            .write(true)
            .open(root.join(path))
            .unwrap();
        file.set_modified(later).unwrap();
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

/// Require success with nothing on stderr, and give standard output as text.
fn text(output: Output) -> String {
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    ok(output)
}

/// Require a refusal with an exit status, and give standard error.
fn refused(output: Output, code: i32) -> String {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

/// The `Index:` line and its rule.
fn index(path: &str) -> String {
    format!("Index: {path}\n{}\n", "=".repeat(66))
}

#[test]
/// The diff of the working files and of two versions prints Fossil's text, through
/// both executables and both group names.
fn diff_shows_changes_through_every_alias() {
    for (binary, group) in [
        (env!("CARGO_BIN_EXE_gos"), "v"),
        (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    ] {
        let c = Checkout::new(binary, group);
        // With no check-in and no tracked file, there is nothing to show.
        assert_eq!(text(c.diff(&[])), "");
        let hashes = c.history();
        assert_eq!(hashes.len(), 6, "{hashes:?}");
        // A clean checkout shows nothing, and so does a version against itself.
        assert_eq!(text(c.diff(&[])), "");
        assert_eq!(text(c.diff(&["-r", "tip", "--to", "current"])), "");
        // The last commit, as two versions: a changed line, the added newline of `c`,
        // which changes no line, and the changed long file.
        let last = text(c.diff(&["-r", "prev", "--to", "tip", "-c", "1"]));
        assert_eq!(
            last,
            format!(
                "{}--- a\t\n+++ a\t\n@@ -24,3 +24,3 @@\n 24\n-25\n+twenty-five\n 26\n\n\
                 {}--- c\t\n+++ c\t\n\n\
                 {}--- long\t\n+++ long\t\n@@ -200,3 +200,3 @@\n line 199 of the long file\n-second\n+third\n line 201 of the long file\n\n",
                index("a"),
                index("c"),
                index("long")
            )
        );
        // The first private check-in against the second: a removed file, an added one,
        // and a changed UTF-16 file, compared as UTF-8.
        let first = text(c.diff(&["-r", &hashes[0], "--to", &hashes[1], "-c", "0"]));
        assert!(first.contains("ADDED   c\n"), "{first}");
        assert!(first.contains("DELETED d/deep\n"), "{first}");
        assert!(
            first.contains("--- u16\t\n+++ u16\t\n@@ -2,1 +2,1 @@\n-there\n+you\n\n"),
            "{first}"
        );
        let brief = text(c.diff(&["-r", &hashes[0], "--to", &hashes[1], "--brief"]));
        assert_eq!(brief, "CHANGED a\nADDED   c\nDELETED d/deep\nCHANGED u16\n");
        // A file after the last path of the new version is deleted too.
        let back = text(c.diff(&["-r", &hashes[0], "--to", "trunk", "--brief"]));
        assert!(back.ends_with("DELETED u16\nDELETED x\n"), "{back}");
        let back = text(c.diff(&["-r", &hashes[0], "--to", "trunk", "-v", "--path", "x"]));
        assert_eq!(
            back,
            format!(
                "DELETED x\n{}--- x\t\n+++ /dev/null\t\n@@ -1,1 +0,0 @@\n-ex\n\n",
                index("x")
            )
        );
        // The shared check-in holds only README.md.
        let shared = text(c.diff(&["-r", "trunk", "--to", &hashes[1], "--brief"]));
        // Paths sort by their bytes, so README.md comes before a.
        assert!(
            shared.starts_with("DELETED README.md\nADDED   a\n"),
            "{shared}"
        );
        // With -v, an added file shows whole, from /dev/null.
        let verbose = text(c.diff(&[
            "-r", &hashes[0], "--to", &hashes[1], "-v", "--path", "c", "--path", "d",
        ]));
        assert_eq!(
            verbose,
            format!(
                "ADDED   c\n{}--- /dev/null\t\n+++ c\t\n@@ -0,0 +1,1 @@\n+sea, with no newline\n\n\
                 DELETED d/deep\n{}--- d/deep\t\n+++ /dev/null\t\n@@ -1,1 +0,0 @@\n-deep\n\n",
                index("c"),
                index("d/deep")
            )
        );
        // Working edits: a pending addition and removal, a missing file, a binary
        // file, an executable bit alone, which shows nothing, and the UTF-16 file.
        edit(&c.root);
        ok(c.verb("add", &["--path", "n"]));
        ok(c.verb("rm", &["--path", "x"]));
        let work = text(c.diff(&["-c", "1"]));
        assert_eq!(
            work,
            format!(
                "{}--- a\t\n+++ a\t\n@@ -1,2 +1,2 @@\n-1\n+uno\n 2\n\n\
                 {}--- bin\t\n+++ bin\t\ncannot compute difference between binary files\n\n\
                 MISSING  c\n\
                 {}--- long\t\n+++ long\t\n@@ -200,3 +200,3 @@\n line 199 of the long file\n-third\n+edited\n line 201 of the long file\n\n\
                 ADDED    n\n\
                 {}--- u16\t\n+++ u16\t\n@@ -2,1 +2,2 @@\n you\n+all\n\n\
                 DELETED  x\n",
                index("a"),
                index("bin"),
                index("long"),
                index("u16")
            )
        );
        assert_eq!(
            text(c.diff(&["--brief"])),
            "CHANGED  a\nCHANGED  bin\nMISSING  c\nCHANGED  long\nADDED    n\nCHANGED  u16\nDELETED  x\n"
        );
        let verbose = text(c.diff(&["-v", "--path", "c", "--path", "n", "--path", "x"]));
        assert_eq!(
            verbose,
            format!(
                "MISSING  c\n{}--- c\t\n+++ /dev/null\t\n@@ -1,1 +0,0 @@\n-sea, with no newline\n\n\
                 ADDED    n\n{}--- /dev/null\t\n+++ n\t\n@@ -0,0 +1,1 @@\n+new\n\n\
                 DELETED  x\n{}--- x\t\n+++ /dev/null\t\n@@ -1,1 +0,0 @@\n-ex\n\n",
                index("c"),
                index("n"),
                index("x")
            )
        );
        // From the shared check-in, which holds only README.md, each other file of the
        // checkout is added, even the pending removal, as in Fossil.
        let from = text(c.diff(&["-r", &hashes[2], "--brief"]));
        assert_eq!(
            from,
            "ADDED    a\nADDED    bin\nADDED    bom\nMISSING  c\nADDED    empty\nADDED    long\nADDED    n\nADDED    u16\nADDED    x\n"
        );
        // From the first version, the file of that version only is deleted, and `empty`,
        // whose bytes on disk are those of that version, shows nothing.
        let from = text(c.diff(&["-r", &hashes[0], "--brief"]));
        assert_eq!(
            from,
            "ADDED    README.md\nCHANGED  a\nCHANGED  bin\nCHANGED  bom\nMISSING  c\nDELETED  d/deep\nCHANGED  long\nADDED    n\nCHANGED  u16\nDELETED  x\n"
        );
        // A directory selects the files below it, and `.` selects all.
        assert_eq!(
            text(c.diff(&["--brief", "--path", "."])),
            text(c.diff(&["--brief"]))
        );
        // From a folder below the root, a path is relative to the current folder, as
        // in Fossil, and the output names the path from the root.
        std::fs::create_dir_all(c.root.join("sub")).unwrap();
        let mut below = c.command(&c.args("diff", &["--brief", "--path", "../a"]));
        let below = text(below.current_dir(c.root.join("sub")).output().unwrap());
        assert_eq!(below, "CHANGED  a\n");
    }
}

#[test]
/// A pending scope move shows nothing. A file that became a symlink, a final newline
/// alone and the byte order marks follow Fossil, and a large context shows every line.
fn diff_reads_every_kind_of_file() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    // A pending move to the other scope changes no byte, so it shows nothing.
    ok(c.verb("scope", &["--scope", "shared", "--path", "a"]));
    assert!(ok(c.verb("status", &[])).contains("private>shared"));
    assert_eq!(text(c.diff(&[])), "");
    ok(c.verb("scope", &["--scope", "private", "--path", "a"]));
    std::fs::remove_file(c.root.join("bom")).unwrap();
    std::os::unix::fs::symlink("a", c.root.join("bom")).unwrap();
    std::fs::write(c.root.join("x"), b"ex").unwrap();
    let out = text(c.diff(&[]));
    assert_eq!(
        out,
        format!(
            "{}--- bom\t\n+++ bom\t\ncannot compute difference between symlink and regular file\n{}",
            index("bom"),
            index("x")
        )
    );
    // Under --brief, it is a changed file, as a symlink that Fossil follows.
    assert_eq!(text(c.diff(&["--brief"])), "CHANGED  bom\nCHANGED  x\n");
    std::fs::remove_file(c.root.join("bom")).unwrap();
    // A directory, a FIFO or a symlink to a directory in place of a tracked file stops
    // the diff before any output, with one line for each, whatever the named paths, as
    // Fossil's `vfile_check_signature` does. A pending addition is not checked.
    std::fs::create_dir(c.root.join("bom")).unwrap();
    std::fs::remove_file(c.root.join("bin")).unwrap();
    let fifo = std::ffi::CString::new(c.root.join("bin").to_str().unwrap()).unwrap();
    // SAFETY: the name is a live NUL-terminated path, and mkfifo makes one new FIFO.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    std::fs::remove_file(c.root.join("long")).unwrap();
    std::os::unix::fs::symlink("bom", c.root.join("long")).unwrap();
    std::fs::write(c.root.join("n2"), b"new\n").unwrap();
    ok(c.verb("add", &["--path", "n2"]));
    std::fs::remove_file(c.root.join("n2")).unwrap();
    std::fs::create_dir(c.root.join("n2")).unwrap();
    for flags in [&[][..], &["--brief", "--path", "a"], &["-r", "prev"]] {
        let out = c.diff(flags);
        assert!(out.stdout.is_empty(), "{flags:?}");
        let root = std::fs::canonicalize(&c.root).unwrap();
        let root = root.display();
        assert_eq!(
            refused(out, 1),
            format!(
                "not an ordinary file: {root}/bin\nnot an ordinary file: {root}/bom\nnot an ordinary file: {root}/long\nabort due to prior errors\n"
            ),
            "{flags:?}"
        );
    }
    // Two versions read no working file, so they are no refusal.
    text(c.diff(&["-r", "prev", "--to", "tip"]));
    std::fs::remove_dir(c.root.join("bom")).unwrap();
    std::fs::remove_file(c.root.join("bin")).unwrap();
    std::fs::remove_file(c.root.join("long")).unwrap();
    std::fs::remove_dir(c.root.join("n2")).unwrap();
    ok(c.verb("rm", &["--path", "n2"]));
    ok(c.verb("revert", &["--path", "bin", "--path", "long"]));
    // A UTF-8 byte order mark alone changes no line.
    std::fs::write(c.root.join("bom"), b"bom two\n").unwrap();
    std::fs::write(c.root.join("x"), b"ex\n").unwrap();
    assert_eq!(text(c.diff(&[])), index("bom"));
    std::fs::write(c.root.join("bom"), b"\xef\xbb\xbfbom three\n").unwrap();
    assert_eq!(
        text(c.diff(&["-c", "-1"])),
        format!(
            "{}--- bom\t\n+++ bom\t\n@@ -1,1 +1,1 @@\n-bom two\n+bom three\n\n",
            index("bom")
        )
    );
    std::fs::write(c.root.join("a"), numbers(&[(7, "seven"), (25, "25")])).unwrap();
    let all = text(c.diff(&["-c", "-1", "--path", "a"]));
    assert!(all.contains("@@ -1,30 +1,30 @@\n 1\n"), "{all}");
    // An odd final byte of UTF-16 is one more character, as in Fossil.
    let mut odd = utf16("hi\nyou\n");
    odd.push(b'c');
    std::fs::write(c.root.join("u16"), odd).unwrap();
    let u16 = text(c.diff(&["--path", "u16"]));
    assert!(u16.contains("@@ -1,2 +1,3 @@\n hi\n you\n+c\n\n"), "{u16}");
    let none = text(c.diff(&["-c", "0", "--path", "a"]));
    assert!(
        none.contains("@@ -25,1 +25,1 @@\n-twenty-five\n+25\n\n"),
        "{none}"
    );
    let bad = text(c.diff(&["-c", "x", "--path", "a"]));
    assert!(bad.contains("@@ -20,11 +20,11 @@\n"), "{bad}");
}

#[test]
/// Files over 1,000,000 lines together print the size text in place of hunks, and a
/// missing empty file under `-v --brief` has no change to name.
fn diff_names_files_over_the_limits() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    // A working file that diff cannot open is judged from its size and time, as Fossil
    // does. Unchanged, it shows nothing, and status lists it. Changed, the diff prints
    // its Index: line, then stops in Fossil's words with status 1, and so does status.
    // `x` is executable, so it keeps the bit of its owner, which Fossil reads. Root
    // opens every file, so this part runs only for another user.
    // SAFETY: geteuid reads the effective user of the process and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        use std::os::unix::fs::PermissionsExt;
        let x = c.root.join("x");
        let mode =
            |bits| std::fs::set_permissions(&x, std::fs::Permissions::from_mode(bits)).unwrap();
        let old = SystemTime::now() - Duration::from_secs(100);
        std::fs::File::options()
            .write(true)
            .open(&x)
            .unwrap()
            .set_modified(old)
            .unwrap();
        // A commit with no change stores the new time, and exits 1 as Fossil does.
        let stored = c.verb(
            "commit",
            &[
                "--all-tracked",
                "--user",
                "tester",
                "-m",
                "time",
                "--date-override",
                "2026-11-20T00:01:00.000",
            ],
        );
        assert_eq!(
            refused(stored, 1),
            "No changes: no tracked file of the commit has changed, so it records nothing\n"
        );
        mode(0o100);
        assert_eq!(text(c.diff(&["--path", "x"])), "");
        assert_eq!(text(c.diff(&["--brief"])), "");
        assert!(text(c.verb("status", &[])).contains("R\tprivate\t\"x\"\n"));
        mode(0o755);
        std::fs::write(&x, b"a longer edit\n").unwrap();
        mode(0o100);
        let root = std::fs::canonicalize(&c.root).unwrap();
        let refusal = format!("cannot open {}/x for reading\n", root.display());
        let locked = c.diff(&["--path", "x"]);
        assert_eq!(locked.stdout, index("x").as_bytes());
        assert_eq!(refused(locked, 1), refusal);
        let brief = c.diff(&["--brief", "--path", "x"]);
        assert!(brief.stdout.is_empty());
        assert_eq!(refused(brief, 1), refusal);
        let status = c.verb("status", &[]);
        assert!(status.stdout.is_empty());
        assert_eq!(refused(status, 1), refusal);
        // An edit of the recorded size: Fossil reads the file to compare it before the
        // Index: line, so the diff stops with no output.
        mode(0o755);
        let recorded = text(c.verb("cat", &["--path", "x"]));
        std::fs::write(&x, recorded.to_uppercase()).unwrap();
        mode(0o100);
        let locked = c.diff(&["--path", "x"]);
        assert!(locked.stdout.is_empty());
        assert_eq!(refused(locked, 1), refusal);
        mode(0o755);
    }
    std::fs::write(c.root.join("long"), "x\n".repeat(1_000_001)).unwrap();
    assert_eq!(
        text(c.diff(&["--path", "long"])),
        format!(
            "{}--- long\t\n+++ long\t\ncannot compute difference between files this large\n\n",
            index("long")
        )
    );
    std::fs::remove_file(c.root.join("empty")).unwrap();
    assert_eq!(
        text(c.diff(&["-v", "--brief", "--path", "empty"])),
        "MISSING  empty\n"
    );
    // A pending removal shows the old file, whatever now stands at its path.
    let old = String::from_utf8(std::fs::read(c.root.join("a")).unwrap()).unwrap();
    std::fs::remove_file(c.root.join("a")).unwrap();
    std::os::unix::fs::symlink("x", c.root.join("a")).unwrap();
    ok(c.verb("rm", &["--path", "a"]));
    let removed: String = old.lines().map(|line| format!("-{line}\n")).collect();
    assert_eq!(
        text(c.diff(&["-v", "--path", "a"])),
        format!(
            "DELETED  a\n{}--- a\t\n+++ /dev/null\t\n@@ -1,{n} +0,0 @@\n{removed}\n",
            index("a"),
            n = old.lines().count()
        )
    );
}

#[test]
/// Each refusal names its cause and exits with its status: 69 for a Fossil flag that
/// this build lacks, 1 for the others. A named path that matched nothing is refused
/// after the text of the other files, as Fossil does.
fn refusals_name_the_cause() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    for flag in [
        "--tk",
        "-y",
        "--side-by-side",
        "--webpage",
        "-b",
        "--by",
        "--json",
        "--undo",
        "-w",
        "-Z",
        "--strip-trailing-cr",
        "--invert",
        "-n",
        "--numstat",
        "-h",
        "--tclsh=x",
        "--command=x",
        "-R",
        "-R=x",
    ] {
        let out = c.diff(&[flag]);
        assert!(out.stdout.is_empty(), "{flag}");
        let name = flag.split('=').next().unwrap();
        assert_eq!(
            refused(out, 69),
            format!("gossil: diff does not support {name} in this build\n")
        );
    }
    for (flags, words) in [
        (
            &["a"][..],
            "diff names each file with --path PATH, not \"a\"",
        ),
        (&["--to", "tip"], "must use --from if --to is present"),
        (
            &["-r", "zzzz"],
            "no check-in has the branch or tag name \"zzzz\"",
        ),
        (
            &["-r", "tip", "--to", "zzzz"],
            "no check-in has the branch or tag name \"zzzz\"",
        ),
        (
            &["-r", "abcdef0123"],
            "no version of the line of this checkout matches",
        ),
        (&["--path", "../a"], "invalid tracking path"),
        (&["--path", "nope"], "not found: 'nope'"),
        (&["-r", "tip", "-r", "tip"], "duplicate diff option -r"),
        (
            &["-r", "next"],
            "the tip of its line, which has no next version",
        ),
    ] {
        let out = c.diff(flags);
        assert!(out.stdout.is_empty(), "{flags:?}");
        let error = refused(out, 1);
        assert!(error.contains(words), "{flags:?}: {error}");
    }
    // `--from` with a name that holds a `/` and names a directory is Fossil's diff of
    // that directory, which this build lacks.
    std::fs::create_dir_all(c.root.join("tree/below")).unwrap();
    for from in ["--from=tree/below", "--from=./tree"] {
        let out = c.diff(&[from]);
        assert!(out.stdout.is_empty(), "{from}");
        assert_eq!(
            refused(out, 69),
            "gossil: diff does not support --from DIRECTORY in this build\n"
        );
    }
    // A name with no `/` is a version, even when a directory has the name.
    let error = refused(c.diff(&["-r", "tree"]), 1);
    assert!(
        error.contains("no check-in has the branch or tag name \"tree\""),
        "{error}"
    );
    std::fs::remove_dir_all(c.root.join("tree")).unwrap();
    // A symlink that leads nowhere is not found, as Fossil's `stat` finds nothing at
    // its end. A path below a symlinked folder is refused with both names.
    std::os::unix::fs::symlink("nowhere", c.root.join("dangling")).unwrap();
    assert_eq!(
        refused(c.diff(&["--path", "dangling"]), 1),
        "not found: 'dangling'\n"
    );
    std::fs::create_dir(c.root.join("real")).unwrap();
    std::fs::write(c.root.join("real/x"), b"x\n").unwrap();
    std::os::unix::fs::symlink("real", c.root.join("linked")).unwrap();
    assert_eq!(
        refused(c.diff(&["--path", "linked/x"]), 1),
        "\"linked\" is a symlink, and gossil follows no symlink to a folder, so it cannot look at \"linked/x\"\n"
    );
    // A tracked file below a folder that became a symlink stops diff and status with
    // the same words.
    ok(c.verb("add", &["--path", "real/x"]));
    std::fs::rename(c.root.join("real"), c.root.join("moved")).unwrap();
    std::os::unix::fs::symlink("moved", c.root.join("real")).unwrap();
    for verb in ["diff", "status"] {
        let out = c.verb(verb, &[]);
        assert!(out.stdout.is_empty(), "{verb}");
        assert_eq!(
            refused(out, 1),
            "\"real\" is a symlink, and gossil follows no symlink to a folder, so it cannot look at \"real/x\"\n",
            "{verb}"
        );
    }
    std::fs::remove_file(c.root.join("real")).unwrap();
    std::fs::rename(c.root.join("moved"), c.root.join("real")).unwrap();
    ok(c.verb("rm", &["--path", "real/x"]));
    std::fs::remove_dir_all(c.root.join("real")).unwrap();
    std::fs::remove_file(c.root.join("dangling")).unwrap();
    std::fs::remove_file(c.root.join("linked")).unwrap();
    // The changes of the named files that exist print before the refusal.
    std::fs::write(c.root.join("a"), b"edited\n").unwrap();
    let out = c.diff(&["--brief", "--path", "a", "--path", "nope"]);
    assert_eq!(out.stdout, b"CHANGED  a\n");
    assert_eq!(refused(out, 1), "not found: 'nope'\n");
    // A directory under the root that holds no changed file is no refusal, and nor is
    // a file that did not change, or one that no version tracks.
    std::fs::create_dir(c.root.join("e")).unwrap();
    std::fs::write(c.root.join("loose"), b"loose\n").unwrap();
    for path in ["e", "bom", "loose"] {
        assert_eq!(text(c.diff(&["--brief", "--path", path])), "", "{path}");
    }
    assert_eq!(
        refused(c.diff(&["-r", "tip", "--to", "prev", "--path", "gone"]), 1),
        "not found: 'gone'\n"
    );
    // A checkout that was never opened has no locator.
    let elsewhere = c.run(&[
        "v",
        "diff",
        "--repository",
        c.repo.to_str().unwrap(),
        "--checkout",
        "other",
    ]);
    assert!(!refused(elsewhere, 1).is_empty());
    let help = ok(c.run(&["v", "diff", "--help"]));
    assert!(help.starts_with("Usage: gossil vcs diff [--repository REPO] [--checkout ID]"));
}

#[test]
/// Fossil's spellings of the options with a value, `--NAME=VALUE`, and of a path, such
/// as `d/` and `./a`, give the same output as the plain forms. A path keeps its
/// spelling in the refusal of a path that matched nothing.
fn diff_takes_the_spellings_of_fossil() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let hashes = c.history();
    edit(&c.root);
    for (joined, plain) in [
        (&["--context=1"][..], &["-c", "1"][..]),
        (&["--from=prev", "--to=tip"], &["-r", "prev", "--to", "tip"]),
        (&["--from", &hashes[0]], &["-r", &hashes[0]]),
        (
            &["--path=./a", "--path=long"],
            &["--path", "a", "--path", "long"],
        ),
        (
            &["--path", "./u16", "--brief"],
            &["--path", "u16", "--brief"],
        ),
        (&["--path", "a//", "-N"], &["--path", "a", "-v"]),
        (&["--path", "./"], &[]),
    ] {
        let ours = text(c.diff(joined));
        assert!(!ours.is_empty(), "{joined:?}");
        assert_eq!(ours, text(c.diff(plain)), "{joined:?}");
    }
    std::fs::create_dir_all(c.root.join("d")).unwrap();
    std::fs::write(c.root.join("d/deep"), b"deep\n").unwrap();
    ok(c.verb("add", &["--path", "d/deep"]));
    assert_eq!(
        text(c.diff(&["--path", "d/", "--brief"])),
        "ADDED    d/deep\n"
    );
    assert_eq!(
        refused(c.diff(&["--path", "nope/"]), 1),
        "not found: 'nope/'\n"
    );
    // Fossil takes one of -v and -N, and refuses the second.
    let error = refused(c.diff(&["-v", "-N"]), 1);
    assert!(error.contains("duplicate diff option -N"), "{error}");
}

#[test]
/// A diff changes no byte of the repository, and a closed standard output exits 1
/// with the cause.
fn diff_changes_nothing_and_reports_a_closed_output() {
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    let hashes = c.history();
    edit(&c.root);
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
    text(c.diff(&["-v"]));
    text(c.diff(&["-r", &hashes[0], "--to", &hashes[5], "-v"]));
    let output = closed_stdout::configure(c.command(&c.args("diff", &["-c", "-1"])))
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
/// and from Fossil.
fn same(ours: Output, theirs: Output, what: &str) {
    assert_eq!(
        ours.status.code(),
        theirs.status.code(),
        "{what}: {ours:?} {theirs:?}"
    );
    assert_eq!(
        String::from_utf8_lossy(&ours.stdout),
        String::from_utf8_lossy(&theirs.stdout),
        "{what}"
    );
    assert_eq!(
        String::from_utf8_lossy(&ours.stderr),
        String::from_utf8_lossy(&theirs.stderr),
        "{what}"
    );
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just diff-oracle"]
/// Stock Fossil prints the same text as `gos v diff` between each pair of versions
/// of both lines and the root, with each output option. In a Fossil checkout of a
/// copy, with the same working edits, pending addition, removal and missing file,
/// `fossil diff` prints what `gos v diff` prints, against the checkout and against
/// each version, and refuses a path that matched nothing in the same words.
fn stock_fossil_diffs_every_pair_and_the_working_files() {
    let binary = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let c = Checkout::new(env!("CARGO_BIN_EXE_gos"), "v");
    c.history();
    let log = c.log();
    assert_eq!(log.len(), 7, "{log:?}");
    let copy = c.home.join("copy.fossil");
    std::fs::copy(&c.repo, &copy).unwrap();
    let copy = copy.to_str().unwrap().to_owned();
    let options: [&[&str]; 5] = [&[], &["-v"], &["--brief"], &["-c", "1"], &["-v", "--brief"]];
    let mut compared = 0;
    for from in &log {
        for to in &log {
            for flags in options {
                let mut ours = vec!["-r", from, "--to", to];
                ours.extend_from_slice(flags);
                let mut theirs = vec!["diff", "-i", "-R", &copy, "--from", from, "--to", to];
                theirs.extend_from_slice(flags);
                same(
                    c.diff(&ours),
                    fossil(&binary, &c.home, &c.home, &theirs),
                    &format!("{from} to {to} with {flags:?}"),
                );
                compared += 1;
            }
        }
    }
    assert_eq!(compared, log.len() * log.len() * options.len());
    // A Fossil checkout of the copy at the tip, with the same working edits.
    let work = c.home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    let opened = fossil(
        &binary,
        &c.home,
        &work,
        &["open", &copy, &log[0], "--force"],
    );
    assert!(opened.status.success(), "{opened:?}");
    for root in [&c.root, &work] {
        edit(root);
        std::fs::write(root.join("loose"), b"untracked\n").unwrap();
    }
    ok(c.verb("add", &["--path", "n"]));
    ok(c.verb("rm", &["--path", "x"]));
    for args in [&["add", "n"][..], &["rm", "x"]] {
        let done = fossil(&binary, &c.home, &work, args);
        assert!(done.status.success(), "{done:?}");
    }
    let working: [(&[&str], &[&str]); 11] = [
        (&[], &[]),
        (&["-v"], &["-v"]),
        (&["--brief"], &["--brief"]),
        (&["-v", "--brief"], &["-v", "--brief"]),
        (&["-c", "0"], &["-c", "0"]),
        (&["-c", "-1"], &["-c", "-1"]),
        (&["--path", "a", "--path", "u16"], &["a", "u16"]),
        (&["--path", "."], &["."]),
        (
            &["--path", "README.md", "--path", "loose"],
            &["README.md", "loose"],
        ),
        (&["--path", "n", "--brief", "-v"], &["n", "--brief", "-v"]),
        (&["--path", "a", "--path", "nope"], &["a", "nope"]),
    ];
    for (ours, theirs) in working {
        let mut args = vec!["diff", "-i"];
        args.extend_from_slice(theirs);
        same(
            c.diff(ours),
            fossil(&binary, &c.home, &work, &args),
            &format!("working files with {ours:?}"),
        );
    }
    for from in &log {
        for flags in [&[][..], &["-v"], &["--brief"]] {
            let mut ours = vec!["-r", from.as_str()];
            ours.extend_from_slice(flags);
            let mut theirs = vec!["diff", "-i", "--from", from.as_str()];
            theirs.extend_from_slice(flags);
            same(
                c.diff(&ours),
                fossil(&binary, &c.home, &work, &theirs),
                &format!("{from} to the working files with {flags:?}"),
            );
        }
    }
    same(
        c.diff(&["--to", &log[0]]),
        fossil(&binary, &c.home, &work, &["diff", "-i", "--to", &log[0]]),
        "--to with no --from",
    );
    unusual_files(&binary, &c, &work, &log);
    ok(c.run(&["v", "verify", "--repository", c.repo.to_str().unwrap()]));
}

/// Require what [`same`] requires, with each root written as `ROOT` on stderr, since
/// Fossil and Gossil name a file by its path under their own checkout.
fn same_under(ours: Output, theirs: Output, roots: [&Path; 2], what: &str) {
    let rooted = |output: Output, root: &Path| {
        let root = std::fs::canonicalize(root).unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr)
            .replace(root.to_str().unwrap(), "ROOT")
            .into_bytes();
        Output { stderr, ..output }
    };
    same(rooted(ours, roots[0]), rooted(theirs, roots[1]), what);
}

/// In both checkouts, with the working edits of the oracle: Fossil's spellings of the
/// options and paths, a symlink that leads nowhere, a file with no read permission,
/// a directory and a FIFO in place of a tracked file, and UTF-16 with an odd final byte
/// and with a lone surrogate give the same text, status and refusal in both. A symlink
/// in place of a tracked file is a known difference: Fossil follows it, and Gossil
/// prints the text of a symlink.
fn unusual_files(binary: &Path, c: &Checkout, work: &Path, log: &[String]) {
    let roots = [c.root.as_path(), work];
    let both = |ours: &[&str], theirs: &[&str], what: &str| {
        let mut args = vec!["diff", "-i"];
        args.extend_from_slice(theirs);
        same_under(
            c.diff(ours),
            fossil(binary, &c.home, work, &args),
            roots,
            what,
        );
    };
    for (ours, theirs) in [
        (&["--context=1"][..], &["--context=1"][..]),
        (&["--from=prev"], &["--from=prev"]),
        (
            &["--from", &log[1], "--to=tip"],
            &["--from", &log[1], "--to=tip"],
        ),
        (&["--path", "./a", "--path", "u16/"], &["./a", "u16/"]),
        (&["--path", "nope/"], &["nope/"]),
    ] {
        both(ours, theirs, &format!("spelling {ours:?}"));
    }
    for root in roots {
        std::os::unix::fs::symlink("nowhere", root.join("dangling")).unwrap();
    }
    both(
        &["--path", "dangling"],
        &["dangling"],
        "a symlink that leads nowhere",
    );
    // A file with no read permission: unchanged, it shows nothing, and changed, both
    // print its Index: line and stop. Root opens every file.
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &str, bits| {
        for root in roots {
            std::fs::set_permissions(root.join(path), std::fs::Permissions::from_mode(bits))
                .unwrap();
        }
    };
    // SAFETY: geteuid reads the effective user of the process and cannot fail.
    if unsafe { libc::geteuid() } != 0 {
        mode("bom", 0o000);
        both(&[], &[], "an unchanged file with no read permission");
        mode("bom", 0o644);
        mode("a", 0o000);
        both(&[], &[], "a changed file with no read permission");
        both(&["--brief"], &["--brief"], "--brief and no read permission");
        mode("a", 0o644);
        // An edit of the recorded size, which Fossil reads before the Index: line. The
        // UTF-16 cases below write `u16` again.
        let mut same_size = c.verb("cat", &["--path", "u16"]).stdout;
        let last = same_size.len() - 1;
        same_size[last] ^= 0x01;
        for root in roots {
            std::fs::write(root.join("u16"), &same_size).unwrap();
        }
        mode("u16", 0o000);
        both(
            &[],
            &[],
            "an edit of the recorded size with no read permission",
        );
        mode("u16", 0o644);
    }
    // UTF-16 with an odd final byte, and with a lone surrogate.
    let mut odd = utf16("hi\nyou\nall\n");
    odd.push(b'c');
    let mut lone = utf16("hi\n");
    lone.extend([0x00, 0xd8, b'\n', 0x00]);
    for bytes in [odd, lone] {
        for root in roots {
            std::fs::write(root.join("u16"), &bytes).unwrap();
        }
        both(&["--path", "u16"], &["u16"], &format!("UTF-16 {bytes:?}"));
    }
    // A directory, a FIFO and a symlink to a directory in place of tracked files.
    for root in roots {
        std::fs::remove_file(root.join("bin")).unwrap();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::remove_file(root.join("long")).unwrap();
        let fifo = std::ffi::CString::new(root.join("long").to_str().unwrap()).unwrap();
        // SAFETY: the name is a live NUL-terminated path, and mkfifo makes one new FIFO.
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
        std::fs::remove_file(root.join("bom")).unwrap();
        std::os::unix::fs::symlink("bin", root.join("bom")).unwrap();
    }
    both(&[], &[], "a directory, a FIFO and a symlink to a directory");
    both(&["--path", "a"], &["a"], "special files and a named path");
    for root in roots {
        std::fs::remove_dir(root.join("bin")).unwrap();
        std::fs::write(root.join("bin"), [0, 1, 3]).unwrap();
        std::fs::remove_file(root.join("long")).unwrap();
        std::fs::write(root.join("long"), long_text("edited")).unwrap();
        std::fs::remove_file(root.join("bom")).unwrap();
        std::fs::write(root.join("other"), b"other text\n").unwrap();
        std::os::unix::fs::symlink("other", root.join("bom")).unwrap();
    }
    // The known difference: Fossil, with allow-symlinks off, diffs the file at the end
    // of the symlink, and Gossil follows no symlink.
    let ours = text(c.diff(&["--path", "bom"]));
    assert!(
        ours.ends_with("cannot compute difference between symlink and regular file\n"),
        "{ours}"
    );
    let theirs = fossil(binary, &c.home, work, &["diff", "-i", "bom"]);
    let stdout = String::from_utf8_lossy(&theirs.stdout);
    assert!(stdout.contains("+other text\n"), "{theirs:?}");
}
