//! Commit with the comment in a file or on standard input, through the real executable.
//!
//! `gos v commit --message-file FILE` reads the comment from a file, and `-` reads
//! standard input, as `fossil commit -M FILE` and `git commit -F FILE` do. So a comment
//! can be larger than one argument, which Linux bounds at 131,071 bytes. The comment of
//! a commit may have at most 999,994,880 bytes, so that the comment and the actor fit
//! one row of `event`. An ignored test, the oracle, commits the same comment with stock Fossil and compares the `C` cards.
//!
//! ## Recommendations
//! Run the oracle with `just commit-oracle`, which names the pinned Fossil reference.
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// The date of the first check-in of each fixture.
const FIRST: &str = "2099-01-01T00:00:01";
/// The date of the second check-in of each fixture.
const SECOND: &str = "2099-01-01T00:00:02";

/// Run `gos` in the checkout root of a fixture home, with an isolated environment.
/// # Arguments
/// * `home` - The fixture home, which holds the checkout `root`.
/// * `args` - The arguments after the executable.
/// * `stdin` - The bytes of standard input, or `None` for no input.
/// # Returns
/// The finished process output.
fn gos(home: &Path, args: &[&OsStr], stdin: Option<&[u8]>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .current_dir(home.join("root"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.unwrap_or_default().to_vec();
    // Write from a thread, so that a command that refuses before it reads cannot block it.
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    output
}

/// Run one `vcs` verb on the fixture repository and checkout `work`.
/// # Arguments
/// * `home` - The fixture home.
/// * `verb` - The verb, then its own flags.
/// * `stdin` - The bytes of standard input, or `None`.
/// # Returns
/// The finished process output.
fn vcs(home: &Path, verb: &[&OsStr], stdin: Option<&[u8]>) -> Output {
    let repo = home.join("repo.gossil");
    let mut args = vec![
        OsStr::new("v"),
        verb[0],
        OsStr::new("--repository"),
        repo.as_os_str(),
        OsStr::new("--checkout"),
        OsStr::new("work"),
    ];
    args.extend(&verb[1..]);
    gos(home, &args, stdin)
}

/// Run one `vcs` verb, and require status 0 and an empty stderr.
/// # Arguments
/// * `home` - The fixture home.
/// * `verb` - The verb, then its own flags.
/// # Returns
/// Standard output.
fn ok(home: &Path, verb: &[&str]) -> String {
    let verb: Vec<&OsStr> = verb.iter().map(OsStr::new).collect();
    let output = vcs(home, &verb, None);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{verb:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty(), "{verb:?}");
    String::from_utf8(output.stdout).unwrap()
}

/// Make a repository and a working copy `root` that tracks the working file `a.txt`.
/// # Returns
/// The fixture home.
fn checkout() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo.gossil");
    let made = gos(
        home,
        &[OsStr::new("v"), OsStr::new("init"), repo.as_os_str()],
        None,
    );
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    ok(home, &["open", "--root", root.to_str().unwrap()]);
    std::fs::write(root.join("a.txt"), b"one\n").unwrap();
    ok(home, &["add", "--path", "a.txt"]);
    temp
}

/// Commit every tracked working file with the comment in `--message-file FILE`, on the
/// private branch `notes`. The first commit from `trunk` starts the branch.
/// # Arguments
/// * `home` - The fixture home.
/// * `file` - The value of `--message-file`.
/// * `date` - The check-in date.
/// * `stdin` - The bytes of standard input, or `None`.
/// # Returns
/// The finished process output.
fn commit(home: &Path, file: &OsStr, date: &str, stdin: Option<&[u8]>) -> Output {
    let start = ok(home, &["branch", "current"]) == "trunk\n";
    let branch: &[&str] = if start { &["--branch", "notes"] } else { &[] };
    let flags = [
        "commit",
        "--all-tracked",
        "--user",
        "tester",
        "--date-override",
        date,
        "--allow-future",
        "--message-file",
    ];
    let mut verb: Vec<&OsStr> = flags.iter().map(OsStr::new).collect();
    verb.push(file);
    verb.extend(branch.iter().map(OsStr::new));
    vcs(home, &verb, stdin)
}

/// Commit, and require a new check-in.
/// # Arguments
/// * `home` - The fixture home.
/// * `file` - The value of `--message-file`.
/// * `date` - The check-in date.
/// * `stdin` - The bytes of standard input, or `None`.
/// # Returns
/// The full hash of the new check-in.
fn recorded(home: &Path, file: &OsStr, date: &str, stdin: Option<&[u8]>) -> String {
    let output = commit(home, file, date, stdin);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8(output.stdout).unwrap();
    out.strip_prefix("Recorded private check-in: ")
        .and_then(|rest| rest.strip_suffix('\n'))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// A comment of `size` bytes with several lines, spaces, tabs and non-ASCII text.
/// # Arguments
/// * `size` - The size of the comment, in bytes; at least 64.
/// # Returns
/// The comment, which ends with a newline.
fn comment(size: usize) -> String {
    let mut text = String::from("Long comment: caf\u{e9}\ttab\n\nline three\\slash\n");
    while text.len() < size - 1 {
        text.push(['w', 'o', 'r', 'd', ' ', '\n'][text.len() % 6]);
    }
    text.push('\n');
    assert_eq!(text.len(), size);
    text
}

/// The comment of each check-in of the checkout, newest first, from `timeline`.
/// # Arguments
/// * `home` - The fixture home.
/// # Returns
/// Each check-in hash and comment, the shared root last.
fn comments(home: &Path) -> Vec<(String, String)> {
    ok(home, &["timeline", "-n", "0"])
        .lines()
        .map(|row| {
            let row: serde_json::Value = serde_json::from_str(row).unwrap();
            (
                row["hash"].as_str().unwrap().to_owned(),
                row["comment"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// A comment larger than one argument and larger than the old ceiling of 1 MiB is read
/// from a file, then from standard input, and stored as written. `verify` admits both.
#[test]
fn a_comment_larger_than_an_argument_is_committed_whole() {
    let temp = checkout();
    let home = temp.path();
    let first = comment(1_200_000);
    // A byte order mark is dropped, as Fossil drops it. The name is relative to the
    // directory of the command, the checkout root.
    let marked = [b"\xEF\xBB\xBF".as_slice(), first.as_bytes()].concat();
    std::fs::write(home.join("message.txt"), &marked).unwrap();
    let one = recorded(home, OsStr::new("../message.txt"), FIRST, None);
    std::fs::write(home.join("root/a.txt"), b"two\n").unwrap();
    let second = comment(300_000);
    let two = recorded(home, OsStr::new("-"), SECOND, Some(second.as_bytes()));
    let rows = comments(home);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], (two, second));
    assert_eq!(rows[1], (one, first));
    let repo = home.join("repo.gossil");
    let verified = gos(
        home,
        &[
            OsStr::new("v"),
            OsStr::new("verify"),
            OsStr::new("--repository"),
            repo.as_os_str(),
        ],
        None,
    );
    assert_eq!(
        String::from_utf8(verified.stdout).unwrap(),
        "verified: 2 check-ins, 0 issues, 16 tables compared\n",
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
}

/// The whole repository file and its write-ahead log, byte for byte.
/// # Arguments
/// * `home` - The fixture home.
/// # Returns
/// The bytes of `repo.gossil`, then of its `-wal` file when one exists.
fn repository_bytes(home: &Path) -> Vec<Vec<u8>> {
    let repo = home.join("repo.gossil");
    let mut wal = repo.clone().into_os_string();
    wal.push("-wal");
    [repo, PathBuf::from(wal)]
        .iter()
        .map(|path| std::fs::read(path).unwrap_or_default())
        .collect()
}

/// Each bad message file, and a commit that names both comment options, is refused with
/// its own message before the command opens the repository.
#[test]
fn a_bad_message_file_is_refused_and_changes_nothing() {
    let temp = checkout();
    let home = temp.path();
    let before = repository_bytes(home);
    let refused = |file: &OsStr, stdin: Option<&[u8]>, message: &str| {
        let output = commit(home, file, FIRST, stdin);
        assert_eq!(output.status.code(), Some(1), "{message}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(message), "{stderr}");
        assert_eq!(repository_bytes(home), before, "{message}");
    };
    for (name, bytes, message) in [
        (
            "empty.txt",
            b"".as_slice(),
            "is empty, and a commit needs a comment",
        ),
        (
            "mark.txt",
            b"\xEF\xBB\xBF",
            "is empty, and a commit needs a comment",
        ),
        ("nul.txt", b"a\0b", "contains NUL"),
        ("latin.txt", b"caf\xE9", "is not UTF-8"),
    ] {
        std::fs::write(home.join(name), bytes).unwrap();
        let path = home.join(name);
        refused(
            path.as_os_str(),
            None,
            &format!("the message file {} {message}", path.display()),
        );
        refused(
            OsStr::new("-"),
            Some(bytes),
            &format!("the message file - {message}"),
        );
    }
    // One byte over the ceiling of 999,994,880 bytes, which one event row sets. The file
    // is sparse, and commit refuses it from its size, before it reads a byte.
    let over = home.join("over.txt");
    std::fs::File::create(&over)
        .unwrap()
        .set_len(999_994_881)
        .unwrap();
    refused(
        over.as_os_str(),
        None,
        &format!(
            "the message file {} has more than the 999994880 bytes that one comment may have",
            over.display()
        ),
    );
    std::fs::remove_file(&over).unwrap();
    refused(
        home.join("absent.txt").as_os_str(),
        None,
        "cannot read the message file ",
    );
    std::fs::write(home.join("good.txt"), b"good").unwrap();
    let both = vcs(
        home,
        &[
            "commit",
            "--all-tracked",
            "--user",
            "tester",
            "--date-override",
            FIRST,
            "--allow-future",
            "--comment",
            "text",
            "--message-file",
            home.join("good.txt").to_str().unwrap(),
        ]
        .map(OsStr::new),
        None,
    );
    assert_eq!(both.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&both.stderr)
            .contains("commit takes --comment or --message-file, not both")
    );
    assert_eq!(repository_bytes(home), before);
    // A comment of 1,100,000 spaces needs 2,200,000 bytes in the manifest, which is
    // well under the ceiling, so it is committed.
    std::fs::write(home.join("spaces.txt"), " ".repeat(1_100_000)).unwrap();
    recorded(home, home.join("spaces.txt").as_os_str(), FIRST, None);
    assert_eq!(comments(home)[0].1, " ".repeat(1_100_000));
}

/// Run the pinned stock Fossil in a directory, and require status 0.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The fixture home, set as `HOME` and `FOSSIL_HOME`, so that Fossil reads
///   no user configuration.
/// * `cwd` - The working directory.
/// * `args` - The arguments.
/// * `stdin` - The bytes of standard input.
/// # Returns
/// Standard output.
fn fossil(fossil: &OsStr, home: &Path, cwd: &Path, args: &[&OsStr], stdin: &[u8]) -> String {
    let mut child = Command::new("jlog")
        .arg("run")
        .arg(fossil)
        .args(args)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let bytes = stdin.to_vec();
    let writer = std::thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// The `C` card of a manifest.
/// # Arguments
/// * `manifest` - The text of the manifest.
/// # Returns
/// The line that starts with `C `.
fn c_card(manifest: &str) -> String {
    let cards: Vec<&str> = manifest
        .lines()
        .filter(|line| line.starts_with("C "))
        .collect();
    assert_eq!(cards.len(), 1, "{manifest}");
    cards[0].to_owned()
}

/// Stock Fossil commits the same comments from `-M FILE` and `-M -`, and writes the same
/// `C` cards as `gos`. Fossil also reads the `gos` repository whole.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just commit-oracle"]
fn stock_fossil_writes_the_same_comment_card() {
    let reference =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let temp = checkout();
    let home = temp.path();
    let first = comment(1_200_000);
    let marked = [b"\xEF\xBB\xBF".as_slice(), first.as_bytes()].concat();
    let message = home.join("message.txt");
    std::fs::write(&message, &marked).unwrap();
    let one = recorded(home, message.as_os_str(), FIRST, None);
    std::fs::write(home.join("root/a.txt"), b"two\n").unwrap();
    let second = comment(300_000);
    let two = recorded(home, OsStr::new("-"), SECOND, Some(second.as_bytes()));

    let theirs = home.join("theirs.fossil");
    let work = home.join("theirs");
    std::fs::create_dir(&work).unwrap();
    let run = |cwd: &Path, args: &[&str], stdin: &[u8]| {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        fossil(&reference, home, cwd, &args, stdin)
    };
    run(
        home,
        &["init", theirs.to_str().unwrap(), "-A", "tester"],
        b"",
    );
    run(&work, &["open", theirs.to_str().unwrap(), "--force"], b"");
    std::fs::write(work.join("a.txt"), b"one\n").unwrap();
    run(&work, &["add", "a.txt"], b"");
    let commit = |file: &str, date: &str, stdin: &[u8]| {
        run(
            &work,
            &[
                "commit",
                "-M",
                file,
                "--date-override",
                date,
                "--no-warnings",
                "--user-override",
                "tester",
            ],
            stdin,
        );
        run(&work, &["info"], b"")
            .lines()
            .find_map(|line| line.strip_prefix("checkout:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned()
    };
    let fossil_one = commit(message.to_str().unwrap(), FIRST, b"");
    // Fossil skips a file whose size and time equal its record, so change the size.
    std::fs::write(work.join("a.txt"), b"two!\n").unwrap();
    let fossil_two = commit("-", SECOND, second.as_bytes());

    let ours = home.join("repo.gossil");
    let artifact =
        |repo: &Path, hash: &str| run(home, &["artifact", hash, "-R", repo.to_str().unwrap()], b"");
    for (gos_hash, fossil_hash) in [(&one, &fossil_one), (&two, &fossil_two)] {
        assert_eq!(
            c_card(&artifact(&ours, gos_hash)),
            c_card(&artifact(&theirs, fossil_hash))
        );
    }
    let integrity = run(home, &["test-integrity", "-R", ours.to_str().unwrap()], b"");
    assert!(integrity.contains(" 0 errors"), "{integrity}");
}

/// A commit that meets a write lock held past the busy timeout of 15 seconds runs a
/// second time, and the second run takes the comment that the first read from
/// standard input. The parser reads standard input once, before the first run.
#[test]
fn a_retry_after_a_held_lock_keeps_the_comment_from_stdin() {
    let temp = checkout();
    let home = temp.path();
    let repo = home.join("repo.gossil");
    let (ready, held) = std::sync::mpsc::channel();
    // Hold the lock longer than the busy timeout of the first run, and shorter than
    // that of the second.
    let holder = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let database = libsql::Builder::new_local(&repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute("BEGIN IMMEDIATE", ()).await.unwrap();
            ready.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(22));
            connection.execute("ROLLBACK", ()).await.unwrap();
        });
    });
    held.recv().unwrap();
    let start = std::time::Instant::now();
    let text = comment(4096);
    let hash = recorded(home, OsStr::new("-"), FIRST, Some(text.as_bytes()));
    assert!(start.elapsed() >= std::time::Duration::from_secs(15));
    holder.join().unwrap();
    assert_eq!(comments(home)[0], (hash, text));
}
