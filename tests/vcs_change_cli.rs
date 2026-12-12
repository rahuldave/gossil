//! Check `gos v change start` and `gos v change show` on the real binary.
//!
//! Each test makes a scratch repository with one open working copy and a bound Gest
//! project with one task. The ignored test reads the repository with the pinned Fossil in
//! `GOSSIL_FOSSIL_REFERENCE`, which `just tutorial-fossil` runs.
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

/// The first start makes the change of the task for the native history, and later starts
/// take it. Show prints it by its key, a prefix and its task, the proof admits it, and the
/// change is no task and no compartment.
#[test]
fn start_makes_a_change_and_show_prints_it() {
    let (_temp, home, task) = fixture();
    let compartments = gos(&home, &["v", "compartment", "list"]);
    let started = gos(&home, &["v", "change", "start", &format!("task:{task}")]);
    let key = key_of(&started);
    assert_eq!(
        started,
        format!(
            "made the change {key} for the task {task}, source native, private\ncurrent change: {key}\n"
        )
    );
    verified(&home);
    // A prefix of the task, and a subfolder, name the same task and source.
    std::fs::create_dir(home.join("root/docs")).unwrap();
    let again = gos_in(
        &home,
        &home.join("root/docs"),
        &["v", "change", "start", &format!("task:{}", &task[..8])],
    );
    assert_eq!(
        again,
        format!("the task {task} has the change {key}, source native\ncurrent change: {key}\n")
    );
    let shown = format!(
        "change: {key}\ntask: {task}\nsource: native\nprivacy: private\npoints: none yet\n"
    );
    for change in [key.clone(), key[..6].to_owned(), format!("task:{task}")] {
        assert_eq!(gos(&home, &["v", "change", "show", &change]), shown);
    }
    let tasks = gos(&home, &["i", "task", "list"]);
    assert_eq!(tasks.lines().count(), 1, "{tasks}");
    assert_eq!(gos(&home, &["v", "compartment", "list"]), compartments);
    verified(&home);
}

/// A path in a registered Git worktree has that worktree as its source, and a path in the
/// working copy has the working copy as its source. Each source has its own change of the
/// task, and its own current change.
#[test]
fn each_source_has_its_own_change() {
    let (_temp, home, task) = fixture();
    let web = worktree(&home, "web");
    let added = gos(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            web.to_str().unwrap(),
            "--label",
            "web",
        ],
    );
    let entry = added.lines().next().unwrap().to_owned();
    let sub = web.join("sub");
    let started = gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{task}"),
            "--path",
            sub.to_str().unwrap(),
        ],
    );
    let git_key = key_of(&started);
    assert!(
        started.contains(&format!("source git web ({entry}), private")),
        "{started}"
    );
    let native = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{task}")],
    ));
    assert_ne!(native, git_key);
    let shown = gos(
        &home,
        &[
            "v",
            "change",
            "show",
            &format!("task:{task}"),
            "--path",
            web.to_str().unwrap(),
        ],
    );
    assert_eq!(
        shown,
        format!(
            "change: {git_key}\ntask: {task}\nsource: git web ({entry})\nprivacy: private\npoints: none yet\n"
        )
    );
    let shown = gos(&home, &["v", "change", "show", &format!("task:{task}")]);
    assert!(shown.starts_with(&format!("change: {native}\n")), "{shown}");
    let again = gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{task}"),
            "--path",
            web.to_str().unwrap(),
        ],
    );
    assert_eq!(key_of(&again), git_key);
    verified(&home);
}

/// A start that takes the live change writes the current change of its own location.
/// Close removes the current change of the working copy that it closes, keeps every other
/// current change, and the proof admits the repository after it.
#[test]
fn close_removes_the_current_change_of_its_working_copy() {
    let (_temp, home, task) = fixture();
    let repo = home.join("repo");
    let second = home.join("second");
    std::fs::create_dir(&second).unwrap();
    gos(
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "two",
            "--root",
            second.to_str().unwrap(),
        ],
    );
    gos_in(&home, &second, &["i", "init"]);
    gos_in(
        &home,
        &second,
        &["v", "change", "start", &format!("task:{task}")],
    );
    let taken = gos(&home, &["v", "change", "start", &format!("task:{task}")]);
    assert!(taken.starts_with("the task "), "{taken}");
    let key = key_of(&taken);
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let git_key = key_of(&gos(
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
    let rows = || {
        query(
            &repo,
            "SELECT owner_id||' '||location_id||' '||change_key FROM g_current_change ORDER BY location_id",
        )
    };
    // A start that takes the live change writes the current change of its own location.
    let before = rows();
    assert_eq!(before.len(), 3, "{before:?}");
    assert!(
        before
            .iter()
            .any(|row| row.ends_with(&format!(" checkout:two {key}"))),
        "{before:?}"
    );
    assert!(
        before
            .iter()
            .any(|row| row.ends_with(&format!(" checkout:work {key}"))),
        "{before:?}"
    );
    let git_row = before
        .iter()
        .find(|row| row.ends_with(&format!(" {git_key}")))
        .unwrap()
        .clone();
    assert!(!git_row.contains(" checkout:"), "{git_row}");
    gos_in(&home, &second, &["v", "close"]);
    // Close removes the row of its own working copy and keeps every other row.
    let after = rows();
    let kept: Vec<String> = before
        .into_iter()
        .filter(|row| !row.contains(" checkout:two "))
        .collect();
    assert_eq!(after, kept);
    verified(&home);
    // A write after the close admits the repository too.
    gos(&home, &["v", "change", "start", &format!("task:{task}")]);
}

/// A start of another task in the same working copy makes the change of that task the
/// current change of the location. It replaces the change before it.
#[test]
fn a_start_of_another_task_replaces_the_current_change() {
    let (_temp, home, first) = fixture();
    let repo = home.join("repo");
    gos(&home, &["i", "task", "create", "second task", "-d", "body"]);
    let list = gos(&home, &["i", "task", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let second = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .find(|id| *id != first)
        .unwrap();
    let current = || {
        query(
            &repo,
            "SELECT location_id||' '||change_key FROM g_current_change ORDER BY location_id",
        )
    };
    let a = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{first}")],
    ));
    assert_eq!(current(), vec![format!("checkout:work {a}")]);
    let b = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{second}")],
    ));
    assert_ne!(a, b);
    assert_eq!(current(), vec![format!("checkout:work {b}")]);
    let again = gos(&home, &["v", "change", "start", &format!("task:{first}")]);
    assert!(again.starts_with("the task "), "{again}");
    assert_eq!(key_of(&again), a);
    assert_eq!(current(), vec![format!("checkout:work {a}")]);
    verified(&home);
}

/// A repository keeps its changes after its last working copy closes. A working copy
/// opened again finds the change of each source, and the proof admits the repository.
#[test]
fn the_changes_outlive_the_last_working_copy() {
    let (_temp, home, task) = fixture();
    let repo = home.join("repo");
    let start = format!("task:{task}");
    let native = key_of(&gos(&home, &["v", "change", "start", &start]));
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let web_path = web.to_str().unwrap();
    let git_key = key_of(&gos(
        &home,
        &["v", "change", "start", &start, "--path", web_path],
    ));
    gos(&home, &["v", "close"]);
    // With no working copy, no current change names a checkout, and the current change of
    // the Git location stays.
    assert_eq!(
        query(&repo, "SELECT location_id FROM g_current_change")
            .iter()
            .filter(|row| row.starts_with("checkout:"))
            .count(),
        0
    );
    verified(&home);
    gos(
        &home,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "again",
            "--root",
            ".",
        ],
    );
    verified(&home);
    let shown = gos(&home, &["v", "change", "show", &start]);
    assert!(shown.starts_with(&format!("change: {native}\n")), "{shown}");
    let shown = gos(&home, &["v", "change", "show", &start, "--path", web_path]);
    assert!(
        shown.starts_with(&format!("change: {git_key}\n")),
        "{shown}"
    );
    let taken = gos(&home, &["v", "change", "start", &start]);
    assert!(taken.starts_with("the task "), "{taken}");
    assert_eq!(key_of(&taken), native);
    verified(&home);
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

/// Each bad request is refused with its status, and writes nothing.
#[test]
fn change_refuses_each_bad_request() {
    let (_temp, home, task) = fixture();
    let start = format!("task:{task}");
    let outside = home.join("outside");
    std::fs::create_dir(&outside).unwrap();
    for (args, status, words) in [
        (vec!["v", "change"], 64, "start or show"),
        (vec!["v", "change", "start", "kkk"], 64, "takes task:ID"),
        (vec!["v", "change", "bind", "x"], 69, "not available"),
        (
            vec!["v", "change", "show", "kkk", "--at", "p"],
            69,
            "not available",
        ),
        (
            vec!["v", "change", "start", "task:zzzzzz"],
            78,
            "no task has the ID zzzzzz",
        ),
        (
            vec![
                "v",
                "change",
                "start",
                &start,
                "--path",
                outside.to_str().unwrap(),
            ],
            78,
            "no source holds",
        ),
        (
            vec!["v", "change", "start", &start, "--path", "missing"],
            74,
            "cannot be read",
        ),
        (
            vec!["v", "change", "show", "zzzz"],
            78,
            "no change has a key",
        ),
        (
            vec!["v", "change", "show", &start],
            78,
            "has no live change",
        ),
        (
            vec!["v", "change", "show", "task:zzzzzz"],
            78,
            "no task has the ID zzzzzz",
        ),
    ] {
        let (code, stderr) = refused(&home, &args);
        assert_eq!(code, Some(status), "{args:?}: {stderr}");
        assert!(stderr.contains(words), "{args:?}: {stderr}");
    }
    // A working copy whose root holds `.git` has the Git repository as its source.
    std::fs::create_dir(home.join("root/.git")).unwrap();
    let (code, stderr) = refused(&home, &["v", "change", "start", &start]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("gos v source add --backend git --path"),
        "{stderr}"
    );
    std::fs::remove_dir(home.join("root/.git")).unwrap();
    // A registered worktree that is no longer the folder that `source add` read.
    let web = worktree(&home, "web");
    gos(
        &home,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            web.to_str().unwrap(),
            "--label",
            "web",
        ],
    );
    // A change of the worktree, made before the folder is swapped.
    gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &start,
            "--path",
            web.to_str().unwrap(),
        ],
    );
    std::fs::rename(&web, home.join("web-old")).unwrap();
    let web = worktree(&home, "web");
    let (code, stderr) = refused(
        &home,
        &[
            "v",
            "change",
            "start",
            &start,
            "--path",
            web.to_str().unwrap(),
        ],
    );
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("is another folder"), "{stderr}");
    let (code, stderr) = refused(&home, &["v", "change", "show", &start]);
    assert_eq!(code, Some(78), "{stderr}");
    // Show of the task checks the worktree too, and writes nothing.
    let before = std::fs::read(home.join("repo")).unwrap();
    let (code, stderr) = refused(
        &home,
        &[
            "v",
            "change",
            "show",
            &start,
            "--path",
            web.to_str().unwrap(),
        ],
    );
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("is another folder"), "{stderr}");
    assert_eq!(std::fs::read(home.join("repo")).unwrap(), before);
    verified(&home);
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

/// `change start` refuses a registered worktree whose Git directory is gone, has another
/// object format or holds no anchor commit of the entry, and writes nothing.
#[test]
fn a_changed_git_worktree_is_refused() {
    let (_temp, home, task) = fixture();
    let start = format!("task:{task}");
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let path = web.join("sub");
    for (init, words) in [
        (None, "is no Git worktree that this build reads"),
        (
            Some(&["init", "-q", "--object-format=sha256"][..]),
            "has another root, Git directory or object format",
        ),
        (
            Some(&["init", "-q", "-b", "main"][..]),
            "holds no anchor commit of the entry",
        ),
    ] {
        let _ = std::fs::remove_dir_all(web.join(".git"));
        if let Some(args) = init {
            git(&home, &web, args);
        }
        let (code, stderr) = refused(
            &home,
            &[
                "v",
                "change",
                "start",
                &start,
                "--path",
                path.to_str().unwrap(),
            ],
        );
        assert_eq!(code, Some(78), "{stderr}");
        assert!(stderr.contains(words), "{words}: {stderr}");
    }
    verified(&home);
}

/// The deepest registered worktree that holds PATH is its source.
#[test]
fn the_deepest_worktree_is_the_source() {
    let (_temp, home, task) = fixture();
    let start = format!("task:{task}");
    let outer = worktree(&home, "outer");
    // The inner worktree has its own first commit, so it is another Git repository.
    let inner = outer.join("inner");
    std::fs::create_dir_all(inner.join("sub")).unwrap();
    git(&home, &inner, &["init", "-q", "-b", "main"]);
    std::fs::write(inner.join("sub/b.txt"), "b\n").unwrap();
    git(&home, &inner, &["add", "sub/b.txt"]);
    git(&home, &inner, &["commit", "-q", "-m", "inner"]);
    source_add(&home, &outer, "outer");
    source_add(&home, &inner, "inner");
    for (path, label) in [(inner.join("sub"), "inner"), (outer.join("sub"), "outer")] {
        let started = gos(
            &home,
            &[
                "v",
                "change",
                "start",
                &start,
                "--path",
                path.to_str().unwrap(),
            ],
        );
        assert!(
            started.contains(&format!(", source git {label} (")),
            "{label}: {started}"
        );
    }
    verified(&home);
}

/// A prefix that two tasks share names no task.
#[test]
fn a_prefix_of_two_tasks_is_refused() {
    let (_temp, home, _task) = fixture();
    // Of 17 IDs, two share the first of the 16 letters from k to z.
    let shared = (0..16)
        .find_map(|index| {
            gos(
                &home,
                &[
                    "i",
                    "task",
                    "create",
                    &format!("task {index}"),
                    "-d",
                    "body",
                ],
            );
            let list = gos(&home, &["i", "task", "list", "--json"]);
            let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
            let mut firsts: Vec<char> = parsed
                .as_array()
                .unwrap()
                .iter()
                .map(|task| task["id"].as_str().unwrap().chars().next().unwrap())
                .collect();
            firsts.sort_unstable();
            firsts
                .windows(2)
                .find(|pair| pair[0] == pair[1])
                .map(|pair| pair[0])
        })
        .unwrap();
    let (code, stderr) = refused(&home, &["v", "change", "start", &format!("task:{shared}")]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains(&format!("tasks have an ID that starts with {shared}")),
        "{stderr}"
    );
}

#[path = "support/closed_stdout.rs"]
mod closed_stdout;

/// A failed write to stdout after start exits 74 and says so. The change is stored, as
/// the write came first.
#[test]
fn a_closed_stdout_exits_74() {
    let (_temp, home, task) = fixture();
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    command
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .env("XDG_DATA_HOME", &home)
        .env("GOSSIL_USER", "tester")
        .current_dir(home.join("root"))
        .args(["v", "change", "start", &format!("task:{task}")]);
    let output = closed_stdout::configure(command).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(74), "{stderr}");
    assert!(stderr.starts_with("gossil: stdout failed: "), "{stderr}");
    let shown = gos(&home, &["v", "change", "show", &format!("task:{task}")]);
    assert!(shown.contains("source: native"), "{shown}");
}

/// Every executable and group name runs `change`, and its help.
#[test]
fn every_executable_and_group_name_runs_change() {
    let (_temp, home, _task) = fixture();
    let gossil = PathBuf::from(env!("CARGO_BIN_EXE_gossil"));
    let gos_bin = PathBuf::from(env!("CARGO_BIN_EXE_gos"));
    for executable in [&gossil, &gos_bin] {
        for group in ["vcs", "v"] {
            let output = Command::new(executable)
                .env("HOME", &home)
                .current_dir(home.join("root"))
                .args([group, "change", "--help"])
                .output()
                .unwrap();
            assert!(output.status.success());
            let text = String::from_utf8(output.stdout).unwrap();
            assert!(text.starts_with("Usage: gossil vcs change start"), "{text}");
        }
    }
}

/// Run the pinned stock Fossil.
fn fossil(home: &Path, args: &[&str]) -> String {
    let output = Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"))
        .args(args)
        .current_dir(home)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Say whether a SQLite file holds a run of bytes, in its raw pages or in the
/// decompressed content of an artifact.
fn holds(home: &Path, path: &Path, secret: &str) -> bool {
    let raw = std::fs::read(path)
        .unwrap()
        .windows(secret.len())
        .any(|window| window == secret.as_bytes());
    let found = fossil(
        home,
        &[
            "sql",
            "-R",
            path.to_str().unwrap(),
            &format!(
                "SELECT count(*) FROM blob WHERE size>=0 AND instr(CAST(content(uuid) AS BLOB),CAST('{secret}' AS BLOB))>0"
            ),
        ],
    );
    raw || found != "0\n"
}

/// Stock Fossil reads a repository with a change. Its integrity check passes, a rebuild
/// of a copy keeps the change private, and neither clone form, `FILE` or `file://`, holds
/// the change key, its ticket, its declaration, its link or the title of its task.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_a_change_and_no_clone_holds_one() {
    let (_temp, home, task) = fixture();
    let repo = home.join("repo");
    // A stock clone before the change, for the push.
    let pushed = home.join("pushed");
    fossil(
        &home,
        &["clone", repo.to_str().unwrap(), pushed.to_str().unwrap()],
    );
    let key = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{task}")],
    ));
    // A second change, of a Git source.
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let git_key = key_of(&gos(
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
    let rows = fossil(
        &home,
        &[
            "sql",
            "-R",
            repo.to_str().unwrap(),
            "SELECT ticket_uuid||' '||json_extract(declaration_heads,'$[0]') FROM g_change; SELECT payload_hash FROM g_change_issue; SELECT carrier_hash FROM g_change_record WHERE record_kind<>'compartment'",
        ],
    );
    let mut secrets: Vec<String> = rows.split_whitespace().map(str::to_owned).collect();
    assert_eq!(secrets.len(), 10, "{rows}");
    secrets.extend([key, git_key, task, "zqtaskxv parser".to_owned()]);
    let checked = fossil(&home, &["test-integrity", "-R", repo.to_str().unwrap()]);
    assert!(checked.contains("0 errors"), "{checked}");
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(&home, &["rebuild", rebuilt.to_str().unwrap()]);
    let private = fossil(
        &home,
        &[
            "sql",
            "-R",
            rebuilt.to_str().unwrap(),
            "SELECT count(*) FROM blob WHERE rid NOT IN (SELECT rid FROM private) AND rid<>1",
        ],
    );
    assert_eq!(private, "0\n", "a rebuild made an artifact public");
    let url = format!("file://{}", repo.display());
    for (source, clone) in [
        (repo.to_str().unwrap(), "clone-file"),
        (url.as_str(), "clone-url"),
    ] {
        let clone = home.join(clone);
        fossil(&home, &["clone", source, clone.to_str().unwrap()]);
        for secret in &secrets {
            assert!(
                !holds(&home, &clone, secret),
                "{} holds {secret}",
                clone.display()
            );
        }
    }
    fossil(
        &home,
        &[
            "push",
            pushed.to_str().unwrap(),
            "-R",
            repo.to_str().unwrap(),
        ],
    );
    for secret in &secrets {
        assert!(
            !holds(&home, &pushed, secret),
            "the pushed clone holds {secret}"
        );
    }
    verified(&home);
}
