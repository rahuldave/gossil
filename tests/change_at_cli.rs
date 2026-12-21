//! Check `gos v change show --at REF` and the version name `point:PREFIX` on the real
//! binary (step 8, slice 4 of the compartment addressing amendment).
//!
//! Each test makes a scratch repository with the working copy `root`, a bound Gest
//! project with one task, a registered Git worktree `web` and a second working copy at the
//! root of `web`, so that a bind there names the check-in C of each compartment.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Run `gos` in `cwd`.
/// # Arguments
/// * `home` - The fixture home.
/// * `cwd` - The folder of the command.
/// * `args` - The arguments after the executable.
/// # Returns
/// The finished process.
fn run_in(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key
            .to_str()
            .is_some_and(|key| key.starts_with("GEST_") || key.starts_with("GIT_"))
        {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(cwd)
        .args(args.iter().map(OsStr::new))
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Run `gos` in `cwd` and require success.
/// # Returns
/// Standard output.
fn gos_in(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = run_in(home, cwd, args);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run `gos` in `cwd` and require a failure.
/// # Returns
/// The exit status and standard error.
fn refused_in(home: &Path, cwd: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = run_in(home, cwd, args);
    assert!(!output.status.success(), "{args:?} passed");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Run `git` with a fixed identity, date and no configuration of the user.
fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(["GIT", "CONFIG", "GLOBAL"].join("_"), "/dev/null")
        .env("GIT_AUTHOR_NAME", "Fixture Author")
        .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
        .env("GIT_AUTHOR_DATE", "1700000000 +0000")
        .env("GIT_COMMITTER_NAME", "Fixture Committer")
        .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
        .env("GIT_COMMITTER_DATE", "1700000000 +0000")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run one SQL statement on the SQLite file with the system `sqlite3`.
fn sql(repo: &Path, statement: &str) -> String {
    let output = Command::new("sqlite3")
        .arg(repo)
        .arg(statement)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{statement}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// The scratch repository of one test.
struct Fixture {
    /// The scratch folder, removed on drop.
    _temp: tempfile::TempDir,
    /// The canonical home.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The Git worktree, which is also the root of the working copy `web`.
    web: PathBuf,
    /// The full Gest ID of the task.
    task: String,
    /// The key of the change of the task for `web`.
    key: String,
}

impl Fixture {
    /// Make the fixture. With `open`, a working copy holds the root of `web`.
    fn new(open: bool) -> Self {
        let temp = tempfile::Builder::new()
            .prefix("gossil-change-at-")
            .tempdir()
            .unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo");
        let repo_text = repo.to_str().unwrap().to_owned();
        gos_in(&home, &root, &["v", "init", &repo_text]);
        gos_in(
            &home,
            &root,
            &[
                "v",
                "open",
                "--repository",
                &repo_text,
                "--checkout",
                "work",
                "--root",
                ".",
            ],
        );
        gos_in(&home, &root, &["i", "init"]);
        gos_in(
            &home,
            &root,
            &["i", "task", "create", "parser", "-d", "body"],
        );
        let list = gos_in(&home, &root, &["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        let task = parsed[0]["id"].as_str().unwrap().to_owned();
        let web = home.join("web");
        std::fs::create_dir(&web).unwrap();
        git(&home, &web, &["init", "-q", "-b", "main"]);
        std::fs::write(web.join("a.txt"), "a\n").unwrap();
        git(&home, &web, &["add", "a.txt"]);
        git(&home, &web, &["commit", "-q", "-m", "one"]);
        let web_text = web.to_str().unwrap().to_owned();
        gos_in(
            &home,
            &root,
            &[
                "v",
                "source",
                "add",
                "--backend",
                "git",
                "--path",
                &web_text,
                "--label",
                "web",
            ],
        );
        let started = gos_in(
            &home,
            &root,
            &[
                "v",
                "change",
                "start",
                &format!("task:{task}"),
                "--path",
                &web_text,
            ],
        );
        let key = started
            .lines()
            .find_map(|line| line.strip_prefix("current change: "))
            .unwrap()
            .to_owned();
        if open {
            gos_in(
                &home,
                &web,
                &[
                    "v",
                    "open",
                    "--repository",
                    &repo_text,
                    "--checkout",
                    "web",
                    "--root",
                    ".",
                ],
            );
        }
        Self {
            _temp: temp,
            home,
            repo,
            web,
            task,
            key,
        }
    }

    /// Run `gos` in `web` and require success.
    fn gos(&self, args: &[&str]) -> String {
        gos_in(&self.home, &self.web, args)
    }

    /// Run `gos` in `web` and require a failure.
    fn refused(&self, args: &[&str]) -> (Option<i32>, String) {
        refused_in(&self.home, &self.web, args)
    }

    /// Write a working file of `web`, with its folders.
    fn write(&self, path: &str, text: &str) {
        let full = self.web.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    /// Read a working file of `web`.
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.web.join(path)).unwrap()
    }

    /// Make a Git commit of one more file, and bind it with `--commit=OID`.
    /// # Returns
    /// The full ID of the commit and the address of the point.
    fn bind(&self, name: &str) -> (String, String) {
        std::fs::write(self.web.join(name), format!("{name}\n")).unwrap();
        git(&self.home, &self.web, &["add", name]);
        git(&self.home, &self.web, &["commit", "-q", "-m", name]);
        let oid = git(&self.home, &self.web, &["rev-parse", "HEAD"])
            .trim()
            .to_owned();
        let bound = self.gos(&["v", "change", "bind", &format!("--commit={oid}")]);
        let address = bound
            .lines()
            .find(|line| line.starts_with("point:"))
            .unwrap()
            .to_owned();
        (oid, address)
    }

    /// Give the C that the working copy `web` shows of a compartment.
    fn shown(&self, name: &str) -> String {
        sql(
            &self.repo,
            &format!(
                "SELECT s.head FROM g_checkout_compartment s JOIN g_compartment c ON c.compartment_id=s.compartment_id WHERE s.checkout_id='web' AND c.name='{name}'"
            ),
        )
    }

    /// Run the full proof.
    fn verify(&self) {
        gos_in(
            &self.home,
            &self.home,
            &["v", "verify", "--repository", self.repo.to_str().unwrap()],
        );
    }
}

/// From the Git commit, from the trace check-in and from the task, in full and by a
/// prefix, `change show --at` prints the same point with every member (CMP-T12). It writes
/// nothing, and a copy of the SQLite file alone gives the same output (CMP-T29). REF of no
/// point is refused with status 78.
#[test]
fn show_at_finds_the_point_from_each_member() {
    let f = Fixture::new(true);
    f.write(".agents/plan.md", "plan one\n");
    f.gos(&["v", "add", "--path", ".agents/plan.md"]);
    f.gos(&["v", "commit", "-m", "plan"]);
    let (oid, address) = f.bind("b.txt");
    let checkin = f.shown("agent");
    let block = format!(
        "{address} change {}\n  version git {oid}\n  checkin agent {checkin}\n  task {}\n",
        f.key, f.task
    );
    f.gos(&["v", "change", "show", "--at", &format!("git:{oid}")]);
    let before = std::fs::read(&f.repo).unwrap();
    for (at, name) in [
        (format!("git:{oid}"), format!("git:{oid}")),
        (
            format!("git:{}", oid[..7].to_uppercase()),
            format!("git:{oid}"),
        ),
        (oid[..7].to_owned(), format!("git:{oid}")),
        (format!("checkin:{checkin}"), format!("checkin:{checkin}")),
        (
            format!("checkin:{}", &checkin[..8]),
            format!("checkin:{checkin}"),
        ),
        (checkin[..8].to_owned(), format!("checkin:{checkin}")),
        (format!("task:{}", f.task), format!("task:{}", f.task)),
        (format!("task:{}", &f.task[..8]), format!("task:{}", f.task)),
    ] {
        assert_eq!(
            f.gos(&["v", "change", "show", "--at", &at]),
            format!("at: {name}\n{block}"),
            "{at}"
        );
    }
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // A copy of the SQLite file alone, read from a folder of no working copy.
    let copy = f.home.join("copy");
    std::fs::copy(&f.repo, &copy).unwrap();
    assert_eq!(
        gos_in(
            &f.home,
            &f.home,
            &[
                "v",
                "change",
                "show",
                "--repository",
                copy.to_str().unwrap(),
                &format!("--at=git:{oid}"),
            ],
        ),
        format!("at: git:{oid}\n{block}")
    );
    // A second bind of a later commit gives the task a second point.
    let (second, address_two) = f.bind("c.txt");
    let shown = f.gos(&["v", "change", "show", "--at", &format!("task:{}", f.task)]);
    assert!(
        shown.starts_with(&format!("at: task:{}\n{block}{address_two} change", f.task)),
        "{shown}"
    );
    assert!(
        shown.contains(&format!("  version git {second}\n")),
        "{shown}"
    );
    // REF of no point.
    gos_in(
        &f.home,
        &f.home.join("root"),
        &["i", "task", "create", "other", "-d", "b"],
    );
    let list = gos_in(
        &f.home,
        &f.home.join("root"),
        &["i", "task", "list", "--json"],
    );
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let other = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .find(|id| *id != f.task)
        .unwrap();
    for at in [
        "git:ffffffff".to_owned(),
        format!("checkin:{}", &oid[..8]),
        "fffffff1".to_owned(),
        format!("task:{other}"),
    ] {
        let (status, stderr) = f.refused(&["v", "change", "show", "--at", &at]);
        assert_eq!(status, Some(78), "{at}: {stderr}");
        assert!(stderr.contains(&format!("no point names {at}")), "{stderr}");
    }
    let (status, stderr) = f.refused(&["v", "change", "show", "--at", "task:zzzzzz"]);
    assert_eq!(status, Some(78), "{stderr}");
    let (status, _) = f.refused(&["v", "change", "show", "--at", "web"]);
    assert_eq!(status, Some(64));
    f.verify();
}

/// A bare prefix that matches a Git commit and a check-in is refused, and the refusal
/// gives both prefixed forms. A prefix of two Git commits is refused too.
#[test]
fn a_prefix_of_two_members_is_refused() {
    let f = Fixture::new(true);
    f.write(".agents/plan.md", "plan\n");
    f.gos(&["v", "add", "--path", ".agents/plan.md"]);
    f.gos(&["v", "commit", "-m", "plan"]);
    let (oid, _) = f.bind("b.txt");
    let (second, _) = f.bind("c.txt");
    let checkin = f.shown("agent");
    // The rows of a hand edit give the first commit the first digits of the check-in, and
    // the second commit the first digits of the first. A read does not replay the records.
    let prefix = &checkin[..8];
    sql(
        &f.repo,
        &format!(
            "UPDATE g_change_commit SET oid='{prefix}'||substr(oid,9) WHERE oid='{oid}'; UPDATE g_change_commit SET oid='{prefix}'||substr(oid,9) WHERE oid='{second}'"
        ),
    );
    let (status, stderr) = f.refused(&["v", "change", "show", "--at", prefix]);
    assert_eq!(status, Some(78), "{stderr}");
    assert!(
        stderr.contains("matches more than one Git commit or check-in that a point names")
            && stderr.contains(&format!("\n  git:{prefix}{}", &oid[8..]))
            && stderr.contains(&format!("\n  checkin:{checkin}")),
        "{stderr}"
    );
    let (status, stderr) = f.refused(&["v", "change", "show", "--at", &format!("git:{prefix}")]);
    assert_eq!(status, Some(78), "{stderr}");
    assert!(!stderr.contains("checkin:"), "{stderr}");
    let shown = f.gos(&["v", "change", "show", "--at", &format!("checkin:{prefix}")]);
    assert!(
        shown.starts_with(&format!("at: checkin:{checkin}\n")),
        "{shown}"
    );
    // Two points whose addresses share 10 digits: the short address names both.
    let first = sql(
        &f.repo,
        "SELECT payload_hash FROM g_change_point ORDER BY 1 LIMIT 1",
    );
    let other = sql(
        &f.repo,
        "SELECT payload_hash FROM g_change_point ORDER BY 1 DESC LIMIT 1",
    );
    let shared = format!("{}{}", &first[..10], &other[10..]);
    sql(
        &f.repo,
        &format!("UPDATE g_change_point SET payload_hash='{shared}' WHERE payload_hash='{other}'"),
    );
    let (status, stderr) = f.refused(&[
        "v",
        "cat",
        "-r",
        &format!("point:{}", &first[..10]),
        "--path",
        ".agents/plan.md",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("names more than one point; give more digits"),
        "{stderr}"
    );
}

/// `cat` and `diff` read each compartment at its member of the point, also a captured
/// file as it was at the bind (CMP-T13). `--compartment NAME` selects one member, and the
/// code, a compartment that the point does not name, a short prefix and an unknown one
/// are refused with status 1.
#[test]
fn cat_and_diff_read_each_compartment_at_the_point() {
    let f = Fixture::new(true);
    gos_in(
        &f.home,
        &f.home.join("root"),
        &["v", "compartment", "new", "notes", "--path", "notes/*"],
    );
    let outside = f.home.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("t.txt"), "tool one\n").unwrap();
    f.gos(&[
        "v",
        "capture",
        "--from",
        outside.to_str().unwrap(),
        "--as",
        "tool",
        "--compartment",
        "agent",
    ]);
    f.write(".agents/plan.md", "plan one\n");
    f.write("notes/n.md", "notes one\n");
    f.gos(&[
        "v",
        "add",
        "--path",
        ".agents/plan.md",
        "--path",
        "notes/n.md",
    ]);
    f.gos(&["v", "commit", "-m", "one"]);
    let (_, one) = f.bind("b.txt");
    std::fs::write(outside.join("t.txt"), "tool two\n").unwrap();
    f.gos(&[
        "v",
        "capture",
        "--from",
        outside.to_str().unwrap(),
        "--as",
        "tool",
        "--compartment",
        "agent",
    ]);
    f.write(".agents/plan.md", "plan two\n");
    f.write("notes/n.md", "notes two\n");
    f.gos(&["v", "commit", "-m", "two"]);
    let (_, two) = f.bind("c.txt");
    let cat = |args: &[&str]| {
        let mut all = vec!["v", "cat", "-r"];
        all.extend_from_slice(args);
        f.gos(&all)
    };
    assert_eq!(cat(&[&one, "--path", ".agents/plan.md"]), "plan one\n");
    assert_eq!(cat(&[&one, "--path", "notes/n.md"]), "notes one\n");
    assert_eq!(cat(&[&two, "--path", "notes/n.md"]), "notes two\n");
    assert_eq!(
        cat(&[&one, "--path", ".gossil/capture/tool/t.txt"]),
        "tool one\n"
    );
    assert_eq!(
        cat(&[&one, "--compartment", "notes", "--path", "notes/n.md"]),
        "notes one\n"
    );
    let (status, stderr) = f.refused(&[
        "v",
        "cat",
        "-r",
        &one,
        "--compartment",
        "agent",
        "--path",
        "notes/n.md",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("file notes/n.md does not exist in check-in {one}")),
        "{stderr}"
    );
    let (status, stderr) = f.refused(&["v", "cat", "-r", &one, "--path", "a.txt"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("file a.txt does not exist in check-in {one}")),
        "{stderr}"
    );
    let (status, stderr) = f.refused(&[
        "v",
        "cat",
        "-r",
        &one,
        "--compartment",
        "main",
        "--path",
        "a.txt",
    ]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("names no check-in of the code; its code is the Git commit")
            && stderr.contains(" names a check-in of: agent, notes"),
        "{stderr}"
    );
    let diff = f.gos(&["v", "diff", "--from", &one, "--to", &two]);
    assert!(
        diff.contains("COMPARTMENT agent: from check-in ")
            && diff.contains("COMPARTMENT notes: from check-in ")
            && !diff.contains("COMPARTMENT main")
            && diff.contains("-plan one\n+plan two\n")
            && diff.contains("-notes one\n+notes two\n")
            && diff.contains("-tool one\n+tool two\n"),
        "{diff}"
    );
    let working = f.gos(&["v", "diff", "--from", &one, "--compartment", "notes"]);
    assert!(
        working.contains("to the working files\n")
            && working.contains("-notes one\n+notes two\n")
            && !working.contains("plan"),
        "{working}"
    );
    for (version, words) in [
        ("point:abc", "is no address of a point"),
        (
            "point:0000000000",
            "no point has the address point:0000000000",
        ),
    ] {
        let (status, stderr) = f.refused(&["v", "cat", "-r", version, "--path", "a.txt"]);
        assert_eq!(status, Some(1), "{stderr}");
        assert!(stderr.contains(words), "{stderr}");
    }
    f.verify();
}

/// `update` and `checkout` move the one compartment of a point to its member, or the
/// compartment of `--compartment NAME`. A point of two compartments needs the option, and
/// `--compartment main` is refused. An edit of a working file that the move changes stops
/// the move, and the working file keeps the edit.
#[test]
fn update_and_checkout_move_one_compartment_to_its_member() {
    let f = Fixture::new(true);
    f.write(".agents/plan.md", "plan one\n");
    f.gos(&["v", "add", "--path", ".agents/plan.md"]);
    f.gos(&["v", "commit", "-m", "one"]);
    let (_, alone) = f.bind("b.txt");
    let first = f.shown("agent");
    gos_in(
        &f.home,
        &f.home.join("root"),
        &["v", "compartment", "new", "notes", "--path", "notes/*"],
    );
    f.write(".agents/plan.md", "plan two\n");
    f.write("notes/n.md", "notes one\n");
    f.gos(&["v", "add", "--path", "notes/n.md"]);
    f.gos(&["v", "commit", "-m", "two"]);
    let (_, both) = f.bind("c.txt");
    f.write(".agents/plan.md", "plan three\n");
    f.write("notes/n.md", "notes two\n");
    f.gos(&["v", "commit", "-m", "three"]);
    // An edit of the working file that the move changes stops it.
    f.write(".agents/plan.md", "unsaved\n");
    let before = f.shown("agent");
    let (status, stderr) = f.refused(&["v", "update", &alone]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains("there are unsaved changes"), "{stderr}");
    assert_eq!(f.read(".agents/plan.md"), "unsaved\n");
    assert_eq!(f.shown("agent"), before);
    f.gos(&["v", "revert"]);
    // One check-in member needs no option.
    f.gos(&["v", "update", &alone]);
    assert_eq!(f.read(".agents/plan.md"), "plan one\n");
    assert_eq!(f.read("notes/n.md"), "notes two\n");
    assert_eq!(f.shown("agent"), first);
    f.gos(&["v", "undo"]);
    assert_eq!(f.read(".agents/plan.md"), "plan three\n");
    let (status, stderr) = f.refused(&["v", "update", &both]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("names a check-in of each of agent, notes; give --compartment NAME"),
        "{stderr}"
    );
    f.gos(&["v", "checkout", &both, "--compartment", "notes"]);
    assert_eq!(f.read("notes/n.md"), "notes one\n");
    assert_eq!(f.read(".agents/plan.md"), "plan three\n");
    f.gos(&["v", "update", "--compartment=agent", &both]);
    assert_eq!(f.read(".agents/plan.md"), "plan two\n");
    for (args, words) in [
        (
            vec!["v", "update", "--compartment", "main", &both],
            "--compartment main moves the code",
        ),
        (
            vec!["v", "checkout", "--compartment", "notes", &alone],
            "names no check-in of the compartment notes. It names a check-in of: agent",
        ),
    ] {
        let (status, stderr) = f.refused(&args);
        assert_eq!(status, Some(1), "{stderr}");
        assert!(stderr.contains(words), "{stderr}");
    }
    f.gos(&["v", "update"]);
    assert_eq!(f.read(".agents/plan.md"), "plan three\n");
    assert_eq!(f.read("notes/n.md"), "notes two\n");
    // A diff of two points covers the compartments of each. The point `alone` names no
    // check-in of notes, so notes reads as no check-in on that side.
    let diff = f.gos(&[
        "v",
        "diff",
        "--from",
        &alone,
        "--to",
        &both,
        "--compartment",
        "notes",
    ]);
    assert!(
        diff.contains("COMPARTMENT notes: from no check-in to check-in ")
            && diff.contains("ADDED   notes/n.md")
            && !diff.contains("plan"),
        "{diff}"
    );
    // A version of the code beside a point reads the compartments of the point only.
    for args in [
        vec!["v", "diff", "--from", "trunk", "--to", &both],
        vec!["v", "diff", "--from", &both, "--to", "current"],
    ] {
        let diff = f.gos(&args);
        assert!(
            diff.contains("COMPARTMENT agent:")
                && diff.contains("COMPARTMENT notes:")
                && !diff.contains("COMPARTMENT main"),
            "{args:?}: {diff}"
        );
    }
    // A new working copy shows the code, so open refuses a point and a task, and
    // registers nothing.
    let fresh = f.home.join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    let repo = f.repo.to_str().unwrap();
    for version in [both.as_str(), "task:abc"] {
        let (status, stderr) = refused_in(
            &f.home,
            &fresh,
            &[
                "v",
                "open",
                "--repository",
                repo,
                "--checkout",
                "fresh",
                "--root",
                ".",
                version,
            ],
        );
        assert_eq!(status, Some(1), "{stderr}");
        assert!(
            stderr.contains("a point or a task names no version of the code"),
            "{stderr}"
        );
    }
    assert_eq!(
        sql(
            &f.repo,
            "SELECT count(*) FROM g_checkout WHERE checkout_id='fresh'"
        ),
        "0"
    );
    f.verify();
}

/// `task:ID` is no version name. Each command that reads a version refuses it with status
/// 1 and names `gos v change show --at task:ID`, and so does a move of one compartment.
#[test]
fn task_is_no_version_name() {
    let f = Fixture::new(true);
    let task = format!("task:{}", f.task);
    for args in [
        vec!["v", "update", &task],
        vec!["v", "checkout", &task],
        vec!["v", "update", "--compartment", "agent", &task],
        vec!["v", "cat", "-r", &task, "--path", "a.txt"],
        vec!["v", "diff", "--from", &task],
        vec!["v", "revert", "-r", &task],
        vec![
            "v", "capture", "export", "-r", &task, "--as", "x", "--to", "out",
        ],
    ] {
        let (status, stderr) = f.refused(&args);
        assert_eq!(status, Some(1), "{args:?}: {stderr}");
        assert!(
            stderr.contains(&format!("gos v change show --at {task} lists the points")),
            "{args:?}: {stderr}"
        );
    }
    // Revert and the other commands take no point. Over a Git worktree revert refuses a
    // real point in each form, and a prefix of no point, with the same words.
    f.write(".agents/plan.md", "plan one\n");
    f.gos(&["v", "add", "--path", ".agents/plan.md"]);
    f.gos(&["v", "commit", "-m", "plan"]);
    let (_, address) = f.bind("b.txt");
    f.write(".agents/plan.md", "edit\n");
    for name in [address.as_str(), "point:abcdef0123"] {
        for form in [
            vec!["v", "revert", "-r", name],
            vec!["v", "revert", "-r", name, "--path", ".agents/plan.md"],
            vec!["v", "revert", "-r", name, "--compartment", "agent"],
            vec!["v", "revert", "-r", name, "--compartment", "main"],
        ] {
            let (status, stderr) = f.refused(&form);
            assert_eq!(status, Some(1), "{form:?}: {stderr}");
            assert!(
                stderr.contains(&format!(
                    "\"{name}\" names a point, which only update, checkout, cat, diff and fork take as a version"
                )),
                "{form:?}: {stderr}"
            );
        }
    }
    assert_eq!(f.read(".agents/plan.md"), "edit\n");
}

/// A point with no check-in, from a bind where no working copy held the path, gives no
/// version to `cat`, which names its Git commit, and none to `update`, which names the
/// commands that read the notes of a point.
#[test]
fn a_point_with_no_check_in_is_no_version() {
    let f = Fixture::new(false);
    std::fs::write(f.web.join("b.txt"), "b\n").unwrap();
    git(&f.home, &f.web, &["add", "b.txt"]);
    git(&f.home, &f.web, &["commit", "-q", "-m", "b"]);
    let oid = git(&f.home, &f.web, &["rev-parse", "HEAD"])
        .trim()
        .to_owned();
    let root = f.home.join("root");
    let bound = gos_in(
        &f.home,
        &root,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &oid,
            &format!("--path={}", f.web.display()),
        ],
    );
    let address = bound.lines().nth(1).unwrap().to_owned();
    let (status, stderr) = refused_in(
        &f.home,
        &root,
        &["v", "cat", "-r", &address, "--path", "b.txt"],
    );
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("names no check-in of a compartment")
            && stderr.contains(&format!("its code is the Git commit {oid}")),
        "{stderr}"
    );
    // In Gossil alone update moves the code and each compartment together, so a point
    // with no check-in of the code gives it no version, and it names the reads.
    let (status, stderr) = refused_in(&f.home, &root, &["v", "update", &address]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("names no one check-in of the code")
            && stderr.contains("and it names no check-in of a compartment; nothing was changed")
            && !stderr.contains("gos v revert"),
        "{stderr}"
    );
}

/// After `gos v purge` of a working file of a check-in that a point names, `show --at`
/// reports the file as unavailable, `cat` names the purge, and `verify` passes (part of
/// CMP-T31).
#[test]
fn a_purged_file_of_a_member_reads_as_unavailable() {
    let f = Fixture::new(true);
    f.write(".agents/secret.md", "marker zq7\n");
    f.gos(&["v", "add", "--path", ".agents/secret.md"]);
    f.gos(&["v", "commit", "-m", "secret"]);
    let (oid, address) = f.bind("b.txt");
    let checkin = f.shown("agent");
    f.gos(&["v", "rm", "--path", ".agents/secret.md"]);
    std::fs::remove_file(f.web.join(".agents/secret.md")).unwrap();
    f.gos(&["v", "commit", "-m", "gone"]);
    f.gos(&["v", "purge", "files", ".agents/secret.md", "--yes"]);
    let shown = f.gos(&["v", "change", "show", "--at", &format!("git:{oid}")]);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[3], format!("  checkin agent {checkin}"), "{shown}");
    assert!(
        lines[4].starts_with("    unavailable: .agents/secret.md, purged on "),
        "{shown}"
    );
    let (status, stderr) = f.refused(&["v", "cat", "-r", &address, "--path", ".agents/secret.md"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains(".agents/secret.md: purged on "), "{stderr}");
    f.verify();
}

/// A check-in of a point whose bytes the SQLite file lacks reads as unavailable:
/// `show --at` prints the line below the check-in, `cat` with the point refuses with status
/// 1, and `update` refuses the SQLite file, as each write does, and moves nothing.
#[test]
fn a_check_in_that_the_sqlite_file_lacks_reads_as_unavailable() {
    let f = Fixture::new(true);
    f.write(".agents/plan.md", "plan one\n");
    f.gos(&["v", "add", "--path", ".agents/plan.md"]);
    f.gos(&["v", "commit", "-m", "one"]);
    let (oid, address) = f.bind("b.txt");
    let checkin = f.shown("agent");
    f.write(".agents/plan.md", "plan two\n");
    f.gos(&["v", "commit", "-m", "two"]);
    let head = f.shown("agent");
    sql(
        &f.repo,
        &format!(
            "UPDATE blob SET size=-1, content=NULL WHERE uuid='{checkin}'; INSERT INTO phantom SELECT rid FROM blob WHERE uuid='{checkin}'"
        ),
    );
    let shown = f.gos(&["v", "change", "show", "--at", &format!("git:{oid}")]);
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[3], format!("  checkin agent {checkin}"), "{shown}");
    assert_eq!(
        lines[4],
        format!("    unavailable: the SQLite file no longer holds the check-in {checkin}"),
        "{shown}"
    );
    let (status, stderr) = f.refused(&["v", "cat", "-r", &address, "--path", ".agents/plan.md"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "the check-in {checkin} of the compartment agent, which {address} names, is unavailable"
        )),
        "{stderr}"
    );
    // A write refuses the SQLite file before it moves anything.
    let (status, stderr) = f.refused(&["v", "update", &address]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(stderr.contains("phantom"), "{stderr}");
    assert_eq!(f.shown("agent"), head);
    assert_eq!(f.read(".agents/plan.md"), "plan two\n");
}

/// A point hash that a hand edit made other than lowercase hex, even multibyte, is
/// refused by `change show` with a message, not a panic.
#[test]
fn a_tampered_point_hash_is_refused_without_a_panic() {
    let f = Fixture::new(true);
    let (oid, _) = f.bind("b.txt");
    let payload = sql(&f.repo, "SELECT DISTINCT payload_hash FROM g_change_point");
    for bad in [
        format!("{}é{}", &payload[..9], &payload[10..]),
        format!("{}z{}", &payload[..9], &payload[10..]),
    ] {
        sql(
            &f.repo,
            &format!(
                "UPDATE g_change_point SET payload_hash='{bad}' WHERE payload_hash IN (SELECT payload_hash FROM g_change_point); UPDATE g_change_record SET payload_hash='{bad}' WHERE record_kind='change_point'"
            ),
        );
        for args in [
            vec!["v", "change", "show", f.key.as_str()],
            vec!["v", "change", "show", "--at", &oid],
        ] {
            let (status, stderr) = f.refused(&args);
            assert_ne!(status, Some(101), "{stderr}");
            assert!(
                stderr.contains("is not lowercase hex"),
                "{args:?}: {stderr}"
            );
        }
    }
}

/// The working copy `work` of a fixture, in Gossil alone, with a change of the native
/// history and two check-ins of the code, A1 and A2. Each commit wrote a native version and
/// a point of the change.
struct Native {
    /// The fixture, with no working copy in `web`.
    f: Fixture,
    /// The root of the working copy `work`.
    root: PathBuf,
    /// The key of the change of the native history.
    change: String,
    /// The first check-in of the code, which holds `a.txt` as `a`.
    a1: String,
    /// The second check-in of the code, which holds `a.txt` as `b`.
    a2: String,
}

impl Native {
    /// Make the fixture.
    fn new() -> Self {
        let f = Fixture::new(false);
        let root = f.home.join("root");
        let made = gos_in(&f.home, &root, &["v", "change", "new", "-m", "native"]);
        let change = made
            .lines()
            .find_map(|line| line.strip_prefix("current change: "))
            .unwrap_or_else(|| panic!("{made}"))
            .to_owned();
        let commit = |text: &str, message: &str| {
            std::fs::write(root.join("a.txt"), text).unwrap();
            gos_in(&f.home, &root, &["v", "add", "--path", "a.txt"]);
            let out = gos_in(&f.home, &root, &["v", "commit", "-m", message]);
            out.lines()
                .find_map(|line| line.strip_prefix("Recorded shared check-in: "))
                .unwrap_or_else(|| panic!("{out}"))
                .to_owned()
        };
        let a1 = commit("a\n", "A1");
        let a2 = commit("b\n", "A2");
        Self {
            f,
            root,
            change,
            a1,
            a2,
        }
    }

    /// Run `gos` in `root` and require success.
    fn gos(&self, args: &[&str]) -> String {
        gos_in(&self.f.home, &self.root, args)
    }

    /// Run `gos` in `root` and require a failure.
    fn refused(&self, args: &[&str]) -> (Option<i32>, String) {
        refused_in(&self.f.home, &self.root, args)
    }

    /// Link a point by hand to the change with the task and more members.
    /// # Returns
    /// The address of the point.
    fn link(&self, extra: &[&str]) -> String {
        let mut args = vec!["v", "change", "link", &self.change, "--task", &self.f.task];
        args.extend_from_slice(extra);
        let linked = self.gos(&args);
        linked
            .lines()
            .find(|line| line.starts_with("point:"))
            .unwrap_or_else(|| panic!("{linked}"))
            .to_owned()
    }

    /// Give the block that `show --at` prints of the point of the commit of a check-in.
    fn commit_block(&self, hash: &str) -> String {
        let shown = self.gos(&["v", "change", "show", "--at", &format!("checkin:{hash}")]);
        let lines: Vec<&str> = shown.lines().collect();
        lines[1..4].join("\n") + "\n"
    }
}

/// A point by hand that names a native version and no check-in of the code is found by
/// `checkin:HASH` and a bare prefix of the check-in of its version, and never by `git:`.
/// A point that also names a check-in of the code is found by that check-in alone, and a
/// withdrawn point is left out.
#[test]
fn show_at_finds_a_point_by_its_native_version() {
    let n = Native::new();
    let commit = n.commit_block(&n.a1);
    assert!(
        commit.ends_with(&format!(
            "  version native {a1}\n  checkin main {a1}\n",
            a1 = n.a1
        )),
        "{commit}"
    );
    let point = n.link(&["--version", &n.a1[..10]]);
    let block = format!(
        "{point} change {}\n  version native {}\n  task {}\n",
        n.change, n.a1, n.f.task
    );
    let before = std::fs::read(&n.f.repo).unwrap();
    for at in [format!("checkin:{}", n.a1), n.a1[..12].to_owned()] {
        assert_eq!(
            n.gos(&["v", "change", "show", "--at", &at]),
            format!("at: checkin:{}\n{commit}{block}", n.a1),
            "{at}"
        );
    }
    assert_eq!(std::fs::read(&n.f.repo).unwrap(), before);
    // A native version is no Git commit.
    let (status, stderr) = n.refused(&["v", "change", "show", "--at", &format!("git:{}", n.a1)]);
    assert_eq!(status, Some(78), "{stderr}");
    assert!(stderr.contains("no point names git:"), "{stderr}");
    // With the check-in A2 of the code, the point counts by A2 alone.
    let both = n.link(&["--version", &n.a1, "--checkin", &format!("main:{}", n.a2)]);
    let at_a1 = n.gos(&["v", "change", "show", "--at", &format!("checkin:{}", n.a1)]);
    assert!(!at_a1.contains(&both), "{at_a1}");
    let at_a2 = n.gos(&["v", "change", "show", "--at", &format!("checkin:{}", n.a2)]);
    assert!(at_a2.contains(&format!("{both} change ")), "{at_a2}");
    n.gos(&["v", "change", "unlink", &point]);
    assert_eq!(
        n.gos(&["v", "change", "show", "--at", &format!("checkin:{}", n.a1)]),
        format!("at: checkin:{}\n{commit}", n.a1)
    );
    n.f.verify();
}

/// `point:PREFIX` of a point with a native version and no check-in of the code names the
/// check-in of the version: `cat`, `diff`, `update` and `fork` take it. A check-in member of
/// the code wins over the version, and two native versions name no one version of the code.
#[test]
fn point_prefix_reads_the_check_in_of_a_native_version() {
    let n = Native::new();
    let point = n.link(&["--version", &n.a1]);
    assert_eq!(n.gos(&["v", "cat", "-r", &point, "--path", "a.txt"]), "a\n");
    assert_eq!(
        n.gos(&[
            "v",
            "cat",
            "-r",
            &point,
            "--compartment",
            "main",
            "--path",
            "a.txt"
        ]),
        "a\n"
    );
    let diff = n.gos(&["v", "diff", "--from", &point, "--to", &n.a2]);
    assert!(diff.contains("-a\n+b\n"), "{diff}");
    let both = n.link(&["--version", &n.a1, "--checkin", &format!("main:{}", n.a2)]);
    assert_eq!(n.gos(&["v", "cat", "-r", &both, "--path", "a.txt"]), "b\n");
    let two = n.link(&["--version", &n.a1, "--version", &n.a2]);
    let (status, stderr) = n.refused(&["v", "cat", "-r", &two, "--path", "a.txt"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("{two} names 2 check-ins of the code")),
        "{stderr}"
    );
    n.gos(&["v", "update", &point]);
    assert_eq!(
        std::fs::read_to_string(n.root.join("a.txt")).unwrap(),
        "a\n"
    );
    assert_eq!(
        sql(
            &n.f.repo,
            "SELECT head FROM g_checkout WHERE checkout_id='work'"
        ),
        n.a1
    );
    let fork = n.f.home.join("fork");
    let fork_text = fork.to_str().unwrap().to_owned();
    n.gos(&["v", "fork", &point, "--root", &fork_text, "--branch", "F"]);
    assert_eq!(std::fs::read_to_string(fork.join("a.txt")).unwrap(), "a\n");
    n.f.verify();
}

/// In Gossil alone revert takes no point (owner decision of 2026-12-21). Each form of
/// `revert -r point:PREFIX` refuses with status 1 before any write, and leaves the working
/// files and the saved state as they are. The revert of the hash of the C of the point
/// writes its notes.
#[test]
fn revert_refuses_a_real_point_in_gossil_alone() {
    let n = Native::new();
    std::fs::create_dir_all(n.root.join(".agents")).unwrap();
    std::fs::write(n.root.join(".agents/n.md"), "n\n").unwrap();
    n.gos(&["v", "add", "--path", ".agents/n.md"]);
    n.gos(&["v", "commit", "-m", "notes"]);
    let c = sql(
        &n.f.repo,
        "SELECT s.head FROM g_checkout_compartment s JOIN g_compartment c ON c.compartment_id=s.compartment_id WHERE s.checkout_id='work' AND c.name='agent'",
    );
    let point = n.link(&["--version", &n.a1, "--checkin", &format!("agent:{c}")]);
    std::fs::write(n.root.join("a.txt"), "edit\n").unwrap();
    std::fs::write(n.root.join(".agents/n.md"), "edit\n").unwrap();
    let state = || {
        sql(
            &n.f.repo,
            "SELECT group_concat(x, ';') FROM (SELECT name||'='||quote(value) AS x FROM g_vvar UNION ALL SELECT pathname||'='||quote(rid)||'='||quote(chnged)||'='||quote(mtime) FROM g_vfile UNION ALL SELECT 'undo='||count(*) FROM g_file_undo UNION ALL SELECT 'blob='||count(*) FROM blob ORDER BY 1)",
        )
    };
    let before = state();
    let upper = format!("point:{}", point["point:".len()..].to_uppercase());
    for name in [point.as_str(), upper.as_str()] {
        for form in [
            vec!["v", "revert", "-r", name],
            vec!["v", "revert", "-r", name, "--path", "a.txt"],
            vec!["v", "revert", "-r", name, "--path", ".agents/n.md"],
            vec!["v", "revert", "-r", name, "--compartment", "agent"],
            vec!["v", "revert", "--compartment=main", "--revision", name],
        ] {
            let (status, stderr) = n.refused(&form);
            assert_eq!(status, Some(1), "{form:?}: {stderr}");
            assert!(
                stderr.contains(&format!(
                    "\"{name}\" names a point, which only update, checkout, cat, diff and fork take as a version"
                )),
                "{form:?}: {stderr}"
            );
            assert_eq!(state(), before, "{form:?}");
        }
    }
    assert_eq!(
        std::fs::read_to_string(n.root.join("a.txt")).unwrap(),
        "edit\n"
    );
    n.gos(&["v", "revert", "-r", &c, "--compartment", "agent"]);
    assert_eq!(
        std::fs::read_to_string(n.root.join(".agents/n.md")).unwrap(),
        "n\n"
    );
    assert_eq!(
        std::fs::read_to_string(n.root.join("a.txt")).unwrap(),
        "edit\n"
    );
    n.f.verify();
}

/// A point of two native versions and a C names no one version of the code. `cat --path`
/// of a path of the compartment refuses it with status 1, because cat with no
/// `--compartment` reads the code too, and `--compartment NAME` reads the path (owner
/// decision of 2026-12-21).
#[test]
fn cat_of_a_point_of_two_native_versions_needs_the_compartment() {
    let n = Native::new();
    std::fs::create_dir_all(n.root.join(".agents")).unwrap();
    std::fs::write(n.root.join(".agents/n.md"), "n\n").unwrap();
    n.gos(&["v", "add", "--path", ".agents/n.md"]);
    n.gos(&["v", "commit", "-m", "notes"]);
    let c = sql(
        &n.f.repo,
        "SELECT s.head FROM g_checkout_compartment s JOIN g_compartment c ON c.compartment_id=s.compartment_id WHERE s.checkout_id='work' AND c.name='agent'",
    );
    let two = n.link(&[
        "--version",
        &n.a1,
        "--version",
        &n.a2,
        "--checkin",
        &format!("agent:{c}"),
    ]);
    let (status, stderr) = n.refused(&["v", "cat", "-r", &two, "--path", ".agents/n.md"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("{two} names 2 check-ins of the code")),
        "{stderr}"
    );
    assert_eq!(
        n.gos(&[
            "v",
            "cat",
            "-r",
            &two,
            "--compartment",
            "agent",
            "--path",
            ".agents/n.md"
        ]),
        "n\n"
    );
}

/// A native version that is the code of its point reads as unavailable in `show --at` when
/// the SQLite file no longer holds its check-in, as a check-in member does.
#[test]
fn an_unavailable_native_version_reads_as_unavailable() {
    let n = Native::new();
    let point = n.link(&["--version", &n.a1]);
    sql(
        &n.f.repo,
        &format!(
            "UPDATE blob SET size=-1, content=NULL WHERE uuid='{a1}'; INSERT INTO phantom SELECT rid FROM blob WHERE uuid='{a1}'",
            a1 = n.a1
        ),
    );
    let shown = n.gos(&["v", "change", "show", "--at", &format!("checkin:{}", n.a1)]);
    let gone = format!(
        "    unavailable: the SQLite file no longer holds the check-in {}",
        n.a1
    );
    assert!(
        shown.contains(&format!(
            "{point} change {}\n  version native {}\n{gone}\n  task ",
            n.change, n.a1
        )),
        "{shown}"
    );
    // The point of the commit names A1 as its version and as its check-in, and gives the
    // words once, below the check-in.
    assert!(
        shown.contains(&format!(
            " change {}\n  version native {a1}\n  checkin main {a1}\n{gone}\npoint:",
            n.change,
            a1 = n.a1
        )),
        "{shown}"
    );
    assert_eq!(shown.matches(&gone).count(), 2, "{shown}");
}
