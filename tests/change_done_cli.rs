//! Check `gos v change new`, `describe` and `done` on the real binary.
//!
//! Each test makes a scratch repository with one open working copy and a bound Gest
//! project with one task, as `tests/vcs_change_cli.rs` does.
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

/// Run `gos` in the root of the working copy and require success.
fn gos(home: &Path, args: &[&str]) -> String {
    gos_in(home, &home.join("root"), args)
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

/// Run `gos` in the root of the working copy and require a failure.
fn refused(home: &Path, args: &[&str]) -> (Option<i32>, String) {
    refused_in(home, &home.join("root"), args)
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

/// Make a Git worktree with one commit at `home/NAME`, with the folder `sub`.
fn worktree(home: &Path, name: &str) -> PathBuf {
    let root = home.join(name);
    std::fs::create_dir_all(root.join("sub")).unwrap();
    git(home, &root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("sub/a.txt"), "a\n").unwrap();
    git(home, &root, &["add", "sub/a.txt"]);
    git(home, &root, &["commit", "-q", "-m", "one"]);
    root
}

/// Make a fixture home with the repository `repo`, the open working copy `root`, a bound
/// project and one task.
/// # Returns
/// The scratch folder, the canonical home and the full Gest ID of the task.
fn fixture() -> (tempfile::TempDir, PathBuf, String) {
    let temp = tempfile::Builder::new()
        .prefix("gossil-change-")
        .tempdir()
        .unwrap();
    let home = temp.path().canonicalize().unwrap();
    std::fs::create_dir(home.join("root")).unwrap();
    let repo = home.join("repo");
    gos(&home, &["v", "init", repo.to_str().unwrap()]);
    gos(
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "work",
            "--root",
            ".",
        ],
    );
    gos(&home, &["i", "init"]);
    gos(
        &home,
        &["i", "task", "create", "zqtaskxv parser", "-d", "body"],
    );
    let list = gos(&home, &["i", "task", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let task = parsed[0]["id"].as_str().unwrap().to_owned();
    (temp, home, task)
}

/// Give the change key of the output of `change start`.
fn key_of(started: &str) -> String {
    let line = started
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap();
    line.to_owned()
}

/// Run the full proof of the fixture repository.
fn verified(home: &Path) {
    let repo = home.join("repo");
    gos(
        home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}

/// Read the first column of each row of a query of the SQLite file.
fn query(repo: &Path, sql: &str) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut out = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                out.push(match row.get_value(0).unwrap() {
                    libsql::Value::Text(text) => text,
                    other => format!("{other:?}"),
                });
            }
            out
        })
}

/// Register a Git worktree with a label.
fn source_add(home: &Path, root: &Path, label: &str) {
    gos(
        home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            root.to_str().unwrap(),
            "--label",
            label,
        ],
    );
}

/// Make the fixture, with the Git worktree `web` registered and the change of the task
/// started for it.
/// # Returns
/// The scratch folder, the home, the task, the worktree and the key of the change.
fn bind_fixture() -> (tempfile::TempDir, PathBuf, String, PathBuf, String) {
    let (temp, home, task) = fixture();
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let key = key_of(&gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{task}"),
            "--path",
            web.to_str().unwrap(),
        ],
    ));
    (temp, home, task, web, key)
}

/// Make a Git commit of one more working file of the worktree.
/// # Returns
/// The full ID of the commit.
fn commit_file(home: &Path, web: &Path, name: &str) -> String {
    std::fs::write(web.join(name), format!("{name}\n")).unwrap();
    git(home, web, &["add", name]);
    git(home, web, &["commit", "-q", "-m", name]);
    git(home, web, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// Give the key of the output of `change new`.
fn new_key(made: &str) -> String {
    made.lines()
        .next()
        .and_then(|line| line.strip_prefix("made the change "))
        .and_then(|rest| rest.split(',').next())
        .unwrap()
        .to_owned()
}

/// Count the artifacts of the SQLite file.
fn artifacts(home: &Path) -> String {
    query(&home.join("repo"), "SELECT count(*) FROM blob")
        .pop()
        .unwrap()
}

/// `new` makes a change with no task for the source of the current folder, makes it the
/// current change, and writes its title and description. `describe` replaces them by a
/// ticket change, writes nothing when they stay the same, and `show` prints them.
#[test]
fn new_makes_a_change_with_no_task_and_describe_replaces_its_text() {
    let (_temp, home, task) = fixture();
    let made = gos(
        &home,
        &[
            "v",
            "change",
            "new",
            "--title",
            "Tidy the parser",
            "-m",
            "one\ntwo",
        ],
    );
    let key = new_key(&made);
    assert_eq!(
        made,
        format!(
            "made the change {key}, with no task, source native, private\ncurrent change: {key}\n"
        )
    );
    let repo = home.join("repo");
    assert_eq!(
        query(&repo, "SELECT change_key FROM g_current_change"),
        vec![key.clone()]
    );
    assert!(
        query(
            &repo,
            &format!("SELECT issue_key FROM g_change_issue WHERE change_key='{key}'")
        )
        .is_empty()
    );
    assert_eq!(
        gos(&home, &["v", "change", "show", &key[..6]]),
        format!(
            "change: {key}\ntitle: Tidy the parser\nsource: native\nprivacy: private\ndone: no\ndescription:\n  one\n  two\npoints: none yet\n"
        )
    );
    verified(&home);
    // Describe by a prefix: the body only, then the title only, then nothing new.
    let before = artifacts(&home);
    assert_eq!(
        gos(
            &home,
            &["v", "change", "describe", &key[..8], "-m", "three"]
        ),
        format!("described the change {key}\n")
    );
    assert_eq!(
        gos(
            &home,
            &["v", "change", "describe", &key, "--title=Parse dates"]
        ),
        format!("described the change {key}\n")
    );
    let described = artifacts(&home);
    assert_ne!(described, before);
    assert_eq!(
        gos(
            &home,
            &[
                "v",
                "change",
                "describe",
                &key,
                "--title",
                "Parse dates",
                "-m",
                "three"
            ]
        ),
        format!("the change {key} already has that description; nothing to write\n")
    );
    assert_eq!(artifacts(&home), described);
    let shown = gos(&home, &["v", "change", "show", &key]);
    assert!(
        shown.contains("title: Parse dates\n") && shown.contains("description:\n  three\n"),
        "{shown}"
    );
    // A body from a file, and an empty body from the standard input.
    std::fs::write(home.join("root/body.txt"), "from a file\n").unwrap();
    gos(&home, &["v", "change", "describe", &key, "-M", "body.txt"]);
    assert!(gos(&home, &["v", "change", "show", &key]).contains("description:\n  from a file\n"));
    gos(
        &home,
        &["v", "change", "describe", &key, "--message-file", "-"],
    );
    assert!(!gos(&home, &["v", "change", "show", &key]).contains("description:"));
    // The change of a task takes a description by its task too.
    let started = gos(&home, &["v", "change", "start", &format!("task:{task}")]);
    let started = started
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    gos(
        &home,
        &[
            "v",
            "change",
            "describe",
            &format!("task:{task}"),
            "-m",
            "the plan",
        ],
    );
    assert!(gos(&home, &["v", "change", "show", &started]).contains("description:\n  the plan\n"));
    // A change with no title and no body prints neither.
    let bare = new_key(&gos(&home, &["v", "change", "new"]));
    let shown = gos(&home, &["v", "change", "show", &bare]);
    assert!(
        !shown.contains("title:") && !shown.contains("description:"),
        "{shown}"
    );
    verified(&home);
}

/// `done` of a change with a bound Git commit writes a final done mark with that version,
/// and an `implements` link to its task. It clears the current change and closes no task.
/// A second `done` writes nothing. `task:ID` then names no change, so `start` makes a new
/// one, and a bind and a describe of the done change still pass.
#[test]
fn done_writes_a_final_mark_with_an_implements_link() {
    let (_temp, home, task, web, key) = bind_fixture();
    let path = web.to_str().unwrap();
    let oid = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    gos(
        &home,
        &["v", "change", "bind", "--commit", &oid, "--path", path],
    );
    let task_ref = format!("task:{task}");
    assert_eq!(
        gos(&home, &["v", "change", "done", &task_ref, "--path", path]),
        format!(
            "marked the change {key} done, with 1 version, private\nimplements: task {task}\ncurrent change: none where it was the change {key}, so gos v change start or new names the next one\na done mark closes no task\n"
        )
    );
    let repo = home.join("repo");
    assert_eq!(
        query(
            &repo,
            "SELECT role||' '||issue_key FROM g_change_issue ORDER BY role"
        ),
        vec![format!("implements {task}"), format!("planned_for {task}")]
    );
    assert_eq!(
        query(&repo, "SELECT change_key FROM g_change_done"),
        vec![key.clone()]
    );
    assert!(query(&repo, "SELECT change_key FROM g_current_change").is_empty());
    let shown = gos(&home, &["v", "change", "show", &key]);
    assert!(
        shown.contains(&format!("done: yes, with the versions\n  git {oid}\n")),
        "{shown}"
    );
    verified(&home);
    // The task stays open.
    let listed = gos(&home, &["i", "task", "show", &task, "--json"]);
    let listed: serde_json::Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["status"], "open", "{listed}");
    // A second done writes nothing.
    let before = artifacts(&home);
    assert_eq!(
        gos(&home, &["v", "change", "done", &key]),
        format!("the change {key} is done already, and a done mark is final; nothing to write\n")
    );
    assert_eq!(artifacts(&home), before);
    // task:ID no longer names the done change.
    let (status, stderr) = refused(&home, &["v", "change", "show", &task_ref, "--path", path]);
    assert_eq!(status, Some(78), "{stderr}");
    assert!(
        stderr.contains("has no live change for this source"),
        "{stderr}"
    );
    let (status, _) = refused(&home, &["v", "change", "done", &task_ref, "--path", path]);
    assert_eq!(status, Some(78));
    // A bind and a describe of the done change pass (COMP-T10, COMP-T19).
    let later = commit_file(&home, &web, "b.txt");
    gos(
        &home,
        &[
            "v", "change", "bind", "--commit", &later, "--path", path, &key,
        ],
    );
    gos(&home, &["v", "change", "describe", &key, "-m", "after"]);
    let shown = gos(&home, &["v", "change", "show", &key]);
    assert!(
        shown.contains(&format!("done: yes, with the versions\n  git {oid}\n")),
        "{shown}"
    );
    verified(&home);
    // The next start of the task makes a new change.
    let next = gos(&home, &["v", "change", "start", &task_ref, "--path", path]);
    assert!(next.starts_with("made the change "), "{next}");
    assert!(!next.contains(&key), "{next}");
    verified(&home);
}

/// `done` of a change with no version writes a done mark with no `implements` link
/// (COMP-T21), and keeps the current change of each other change.
#[test]
fn done_with_no_version_writes_no_link() {
    let (_temp, home, task) = fixture();
    let key = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{task}")],
    ));
    let other = new_key(&gos(&home, &["v", "change", "new"]));
    assert_eq!(
        gos(&home, &["v", "change", "done", &key]),
        format!(
            "marked the change {key} done, with no version, private\nno implements link, because the change has no version\na done mark closes no task\n"
        )
    );
    let repo = home.join("repo");
    assert_eq!(
        query(&repo, "SELECT role FROM g_change_issue"),
        vec!["planned_for".to_owned()]
    );
    assert_eq!(
        query(&repo, "SELECT change_key FROM g_current_change"),
        vec![other]
    );
    assert!(gos(&home, &["v", "change", "show", &key]).contains("done: yes, with no version\n"));
    verified(&home);
}

/// Each bad request of `new`, `describe` and `done` is refused with its status, and
/// writes nothing.
#[test]
fn new_describe_and_done_refuse_each_bad_request() {
    let (_temp, home, _task) = fixture();
    let key = new_key(&gos(&home, &["v", "change", "new"]));
    let before = artifacts(&home);
    std::fs::write(home.join("root/bad.txt"), [0xff, 0xfe]).unwrap();
    for (args, status, words) in [
        (vec!["describe", "kkkkkkkk", "-m", "x"], 78, "kkkkkkkk"),
        (vec!["done", "kkkkkkkk"], 78, "kkkkkkkk"),
        (
            vec!["describe", &key, "-M", "missing.txt"],
            74,
            "cannot be read",
        ),
        (vec!["describe", &key, "-M", "bad.txt"], 64, "not UTF-8"),
        (vec!["new", "--issue", "x"], 69, "not available"),
        (vec!["done", &key, "--version", "x"], 69, "not available"),
        (vec!["link"], 64, "change link needs CHANGE"),
    ] {
        let mut full = vec!["v", "change"];
        full.extend(args.iter().copied());
        let (code, stderr) = refused(&home, &full);
        assert_eq!(code, Some(status), "{args:?}: {stderr}");
        assert!(stderr.contains(words), "{args:?}: {stderr}");
        assert_eq!(artifacts(&home), before, "{args:?}");
    }
}

/// `new` refuses a repository with no project, and writes nothing. `gos i init` makes the
/// project.
#[test]
fn new_needs_a_project() {
    let temp = tempfile::Builder::new()
        .prefix("gossil-change-")
        .tempdir()
        .unwrap();
    let home = temp.path().canonicalize().unwrap();
    std::fs::create_dir(home.join("root")).unwrap();
    let repo = home.join("repo");
    gos(&home, &["v", "init", repo.to_str().unwrap()]);
    gos(
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "work",
            "--root",
            ".",
        ],
    );
    let before = artifacts(&home);
    let (status, stderr) = refused(&home, &["v", "change", "new", "--title", "x"]);
    assert_eq!(status, Some(78), "{stderr}");
    assert!(stderr.contains("gos i init makes one"), "{stderr}");
    assert_eq!(artifacts(&home), before);
}

/// `new --path` makes the change of a Git worktree, and a bind of a Git commit then names
/// that change, with a point that names no task. Its done mark has no `implements` link,
/// since the change has no task.
#[test]
fn a_new_change_of_a_git_worktree_takes_a_bind() {
    let (_temp, home, _task) = fixture();
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let path = web.to_str().unwrap();
    let made = gos(&home, &["v", "change", "new", "--path", path]);
    let key = new_key(&made);
    assert!(made.contains("source git web ("), "{made}");
    let oid = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    let bound = gos(
        &home,
        &[
            "v", "change", "bind", "--commit", &oid, "--path", path, &key,
        ],
    );
    assert!(bound.contains(&format!("to the change {key}")), "{bound}");
    assert!(!bound.contains("  task "), "{bound}");
    let done = gos(&home, &["v", "change", "done", &key]);
    assert!(
        done.starts_with(&format!("marked the change {key} done, with 1 version")),
        "{done}"
    );
    assert!(!done.contains("implements:"), "{done}");
    verified(&home);
}
