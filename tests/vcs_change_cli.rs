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
        "change: {key}\ntitle: zqtaskxv parser\ntask: {task}\nsource: native\nprivacy: private\ndone: no\npoints: none yet\n"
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
            "change: {git_key}\ntitle: zqtaskxv parser\ntask: {task}\nsource: git web ({entry})\nprivacy: private\ndone: no\npoints: none yet\n"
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
        (
            vec!["v", "change"],
            64,
            "start, new, describe, done, bind, link, unlink, show or hooks",
        ),
        (vec!["v", "change", "start", "kkk"], 64, "takes task:ID"),
        (
            vec!["v", "change", "bind", "x"],
            64,
            "change bind needs --commit OID",
        ),
        (
            vec!["v", "change", "bind", "--head", "--head"],
            64,
            "--head is given twice",
        ),
        (vec!["v", "change", "link"], 64, "change link needs CHANGE"),
        (
            vec!["v", "change", "show", "kkk", "--at", "abcd"],
            64,
            "takes no CHANGE and no --path",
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

/// Give the address of the point in the output of `bind`.
fn address_of(bound: &str) -> String {
    bound.lines().nth(1).unwrap().to_owned()
}

/// Bind with no working copy at PATH writes a version and a point with no check-in, and
/// warns. A second bind of the commit writes nothing. A merge commit binds too, by the key
/// of the change and by its task, and show lists the versions and the points.
#[test]
fn bind_without_a_working_copy_warns_and_writes_a_point() {
    let (_temp, home, task, web, key) = bind_fixture();
    let path = web.to_str().unwrap();
    let root_commit = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    let output = run_in(
        &home,
        &home.join("root"),
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &root_commit,
            "--path",
            path,
        ],
    );
    assert!(output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        stderr,
        format!(
            "gossil: warning: no working copy of this repository holds {path}, so the point names no check-in of a compartment\n"
        )
    );
    let bound = String::from_utf8(output.stdout).unwrap();
    let first = address_of(&bound);
    assert_eq!(
        bound,
        format!(
            "bound the Git commit {root_commit} to the change {key}, private\n{first}\n  version git {root_commit}\n  task {task}\n"
        )
    );
    verified(&home);
    let before = std::fs::read(home.join("repo")).unwrap();
    let output = run_in(
        &home,
        &home.join("root"),
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &root_commit.to_uppercase(),
            "--path",
            path,
        ],
    );
    assert!(output.status.success());
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!(
            "the change {key} already has the Git commit {root_commit}; nothing to write\n{first}\n  version git {root_commit}\n  task {task}\n"
        )
    );
    assert_eq!(std::fs::read(home.join("repo")).unwrap(), before);
    // One commit binds to a second change too, of another task of the same source.
    gos(&home, &["i", "task", "create", "second task", "-d", "body"]);
    let list = gos(&home, &["i", "task", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let second = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .find(|id| *id != task)
        .unwrap();
    let other_key = key_of(&gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{second}"),
            "--path",
            path,
        ],
    ));
    assert_ne!(other_key, key);
    let again = gos(
        &home,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &root_commit,
            "--path",
            path,
            &other_key,
        ],
    );
    assert!(
        again.starts_with(&format!(
            "bound the Git commit {root_commit} to the change {other_key}, private\n"
        )),
        "{again}"
    );
    for change in [&key, &other_key] {
        let shown = gos(&home, &["v", "change", "show", change, "--path", path]);
        assert!(
            shown.contains(&format!("versions:\n  git {root_commit}\n")),
            "{shown}"
        );
    }
    verified(&home);
    // A merge commit, with two parents.
    git(&home, &web, &["checkout", "-q", "-b", "side"]);
    commit_file(&home, &web, "side.txt");
    git(&home, &web, &["checkout", "-q", "main"]);
    commit_file(&home, &web, "main.txt");
    git(&home, &web, &["merge", "-q", "--no-edit", "side"]);
    let merge = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    let bound = gos(
        &home,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &merge,
            "--path",
            path,
            &key[..6],
        ],
    );
    let second = address_of(&bound);
    let again = gos(
        &home,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &merge,
            "--path",
            path,
            &format!("task:{task}"),
        ],
    );
    assert!(
        again.starts_with(&format!("the change {key} already has")),
        "{again}"
    );
    verified(&home);
    let shown = gos(&home, &["v", "change", "show", &key]);
    assert_eq!(
        shown,
        format!(
            "change: {key}\ntitle: zqtaskxv parser\ntask: {task}\nsource: git web ({})\nprivacy: private\ndone: no\nversions:\n  git {root_commit}\n  git {merge}\npoints:\n  {first}\n    version git {root_commit}\n    task {task}\n  {second}\n    version git {merge}\n    task {task}\n",
            query(
                &home.join("repo"),
                "SELECT compartment_id FROM g_compartment WHERE name='web'"
            )[0]
        )
    );
}

/// Bind in a working copy at the root of the worktree names the check-in C that it shows
/// of each compartment, and prints no warning. Before the first C it names none.
#[test]
fn bind_names_the_check_in_that_the_working_copy_shows() {
    let (_temp, home, task, web, key) = bind_fixture();
    let repo = home.join("repo");
    gos_in(
        &home,
        &web,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "web",
            "--root",
            ".",
        ],
    );
    // The open binds a full folder to a used SQLite file, so it writes the restore guard.
    gos_in(
        &home,
        &web,
        &[
            "v",
            "backup",
            "--repository",
            repo.to_str().unwrap(),
            "--restore-done",
            "--yes",
        ],
    );
    let first = commit_file(&home, &web, "b.txt");
    let output = run_in(&home, &web, &["v", "change", "bind", "--commit", &first]);
    assert!(output.status.success());
    assert!(
        output.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bound = String::from_utf8(output.stdout).unwrap();
    assert!(
        bound.ends_with(&format!("  version git {first}\n  task {task}\n")),
        "{bound}"
    );
    std::fs::create_dir(web.join(".agents")).unwrap();
    std::fs::write(web.join(".agents/plan.md"), "plan\n").unwrap();
    gos_in(&home, &web, &["v", "add", "--path", ".agents/plan.md"]);
    gos_in(&home, &web, &["v", "commit", "-m", "plan"]);
    let shown = query(
        &repo,
        "SELECT head FROM g_checkout_compartment WHERE checkout_id='web'",
    );
    let second = commit_file(&home, &web, "c.txt");
    std::fs::create_dir_all(web.join("sub")).unwrap();
    let bound = gos_in(
        &home,
        &web.join("sub"),
        &["v", "change", "bind", "--commit", &second],
    );
    assert_eq!(
        bound,
        format!(
            "bound the Git commit {second} to the change {key}, private\n{}\n  version git {second}\n  checkin agent {}\n  task {task}\n",
            address_of(&bound),
            shown[0]
        )
    );
    // Another working copy moves the compartment past the C that `web` shows. A bind in
    // `web` still names the C that `web` shows, not the tip.
    let root = home.join("root");
    std::fs::create_dir(root.join(".agents")).unwrap();
    std::fs::write(root.join(".agents/notes.md"), "notes\n").unwrap();
    gos(&home, &["v", "add", "--path", ".agents/notes.md"]);
    gos(&home, &["v", "commit", "-m", "notes"]);
    let tip = query(
        &repo,
        "SELECT head FROM g_checkout_compartment WHERE checkout_id<>'web'",
    );
    assert_ne!(tip, shown);
    assert_eq!(
        query(
            &repo,
            "SELECT head FROM g_checkout_compartment WHERE checkout_id='web'"
        ),
        shown
    );
    let third = commit_file(&home, &web, "d.txt");
    let bound = gos_in(&home, &web, &["v", "change", "bind", "--commit", &third]);
    assert!(
        bound.contains(&format!("  checkin agent {}\n", shown[0])),
        "{bound}"
    );
    verified(&home);
}

/// Bind refuses each state that the specification does not allow or leaves open, and
/// writes nothing.
#[test]
fn bind_refuses_each_bad_state() {
    let (_temp, home, task) = fixture();
    let web = worktree(&home, "web");
    source_add(&home, &web, "web");
    let path = web.to_str().unwrap();
    let head = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    let repo = home.join("repo");
    let before = std::fs::read(&repo).unwrap();
    let (code, stderr) = refused(
        &home,
        &["v", "change", "bind", "--commit", &head, "--path", path],
    );
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("has no current change; gos v change start task:ID --path"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    let native = key_of(&gos(
        &home,
        &["v", "change", "start", &format!("task:{task}")],
    ));
    gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{task}"),
            "--path",
            path,
        ],
    );
    gos(&home, &["i", "task", "create", "other", "-d", "body"]);
    let list = gos(&home, &["i", "task", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let other = parsed
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .find(|id| *id != task)
        .unwrap();
    let tree = git(&home, &web, &["rev-parse", "HEAD^{tree}"])
        .trim()
        .to_owned();
    let output = Command::new("git")
        .args([
            "hash-object",
            "-t",
            "commit",
            "--literally",
            "-w",
            "--stdin",
        ])
        .current_dir(&web)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            child.stdin.take().unwrap().write_all(b"no header\n")?;
            child.wait_with_output()
        })
        .unwrap();
    let broken = String::from_utf8(output.stdout).unwrap().trim().to_owned();
    // A second marker below the root, with no locator, and a copy of the locator of a
    // working copy below its root.
    std::fs::create_dir_all(web.join("bare/.gossil")).unwrap();
    gos_in(
        &home,
        &web,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "web",
            "--root",
            ".",
        ],
    );
    // The open binds a full folder to a used SQLite file, so it writes the restore guard.
    gos_in(
        &home,
        &web,
        &[
            "v",
            "backup",
            "--repository",
            repo.to_str().unwrap(),
            "--restore-done",
            "--yes",
        ],
    );
    std::fs::create_dir_all(web.join("copied/.gossil")).unwrap();
    std::fs::copy(
        web.join(".gossil/checkout.json"),
        web.join("copied/.gossil/checkout.json"),
    )
    .unwrap();
    let copied = web.join("copied");
    let before = std::fs::read(&repo).unwrap();
    let missing = "1".repeat(40);
    let long = "1".repeat(64);
    let root = home.join("root");
    let cases: [(&[&str], i32, &str); 9] = [
        (
            &["--commit", &missing, "--path", path],
            78,
            &format!("holds no commit {missing}"),
        ),
        (
            &["--commit", &tree, "--path", path],
            78,
            &format!("{tree} names a tree of the Git repository"),
        ),
        (
            &["--commit", &long, "--path", path],
            64,
            "has sha1 IDs of 40 hex digits",
        ),
        (&["--commit", &broken, "--path", path], 74, "gossil: "),
        (
            &["--commit", &head, "--path", root.to_str().unwrap()],
            78,
            "is in the working copy, not in a registered Git worktree",
        ),
        (
            &["--commit", &head, "--path", path, &native],
            78,
            "has the source native, and",
        ),
        (
            &["--commit", &head, "--path", path, "zzzz"],
            78,
            "no change has a key that starts with zzzz",
        ),
        (
            &["--commit", &head, "--path", path, &format!("task:{other}")],
            78,
            "has no live change for this source",
        ),
        (
            &["--commit", &head, "--path", copied.to_str().unwrap()],
            78,
            "no checkout is registered at",
        ),
    ];
    for (args, status, words) in cases {
        let mut all = vec!["v", "change", "bind"];
        all.extend_from_slice(args);
        let (code, stderr) = refused(&home, &all);
        assert_eq!(code, Some(status), "{args:?}: {stderr}");
        assert!(stderr.contains(words), "{words}: {stderr}");
    }
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    // Each `.gossil` folder that the admission of a command run there refuses is refused,
    // with the reason of the admission, so that no point leaves out the check-ins of a
    // working copy: a marker with no locator, a locator of another SQLite file, a copy of
    // the locator of this one at an unregistered root, a locator of another repository and
    // a locator of this repository at another path, as after a move.
    let own = web.join(".gossil/checkout.json");
    let kept = std::fs::read(&own).unwrap();
    let foreign = web.join("foreign");
    std::fs::create_dir_all(foreign.join(".gossil")).unwrap();
    let locator = foreign.join(".gossil/checkout.json");
    std::fs::copy(&own, &locator).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    value["repository_path_hex"] = serde_json::Value::String(
        home.join("other.gossil")
            .to_str()
            .unwrap()
            .bytes()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    );
    std::fs::write(&locator, serde_json::to_vec(&value).unwrap()).unwrap();
    let mut stale: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    stale["repository_id"] = serde_json::Value::String("0".repeat(40));
    let admits = "holds no working copy that this repository admits";
    for (folder, edit, words) in [
        (
            web.join("bare"),
            None,
            "has a .gossil folder with no checkout.json",
        ),
        (foreign.clone(), None, "no checkout is registered at"),
        (
            web.clone(),
            Some(&stale),
            "differs from admitted native binding",
        ),
        (
            web.clone(),
            Some(&value),
            "differs from admitted native binding",
        ),
    ] {
        if let Some(edit) = edit {
            std::fs::write(&own, serde_json::to_vec(edit).unwrap()).unwrap();
        }
        let (code, stderr) = refused(
            &home,
            &[
                "v",
                "change",
                "bind",
                "--commit",
                &head,
                "--path",
                folder.to_str().unwrap(),
            ],
        );
        std::fs::write(&own, &kept).unwrap();
        assert_eq!(code, Some(78), "{folder:?}: {stderr}");
        assert!(
            stderr.contains(admits) && stderr.contains(words) && stderr.contains("gos v open"),
            "{folder:?}: {stderr}"
        );
        assert!(!stderr.contains("warning"), "{stderr}");
    }
    assert_eq!(std::fs::read(&repo).unwrap(), before);
    // A PATH of a working file finds the working copy of its folder, as start does.
    let third = commit_file(&home, &web, "third.txt");
    let output = run_in(
        &home,
        &root,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &third,
            "--path",
            web.join("third.txt").to_str().unwrap(),
        ],
    );
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    verified(&home);
}

/// Bind reads a commit of a SHA-256 Git repository, in either letter case, and the proof
/// admits its version.
#[test]
fn bind_takes_a_commit_of_a_sha256_repository() {
    let (_temp, home, task) = fixture();
    let deep = home.join("deep");
    std::fs::create_dir_all(&deep).unwrap();
    git(
        &home,
        &deep,
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    );
    std::fs::write(deep.join("a.txt"), "a\n").unwrap();
    git(&home, &deep, &["add", "a.txt"]);
    git(&home, &deep, &["commit", "-q", "-m", "one"]);
    source_add(&home, &deep, "deep");
    let path = deep.to_str().unwrap();
    gos(
        &home,
        &[
            "v",
            "change",
            "start",
            &format!("task:{task}"),
            "--path",
            path,
        ],
    );
    let head = git(&home, &deep, &["rev-parse", "HEAD"]).trim().to_owned();
    assert_eq!(head.len(), 64);
    let bound = gos(
        &home,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &head.to_uppercase(),
            "--path",
            path,
        ],
    );
    assert!(
        bound.starts_with(&format!("bound the Git commit {head} to the change ")),
        "{bound}"
    );
    verified(&home);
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

/// Stock Fossil reads a repository with a change and a bound Git commit. Its integrity
/// check passes, a rebuild of a copy keeps the change private, and neither clone form,
/// `FILE` or `file://`, nor a push holds the change key, its ticket, its declaration, its
/// link, the title of its task, the version, the point, the Git commit or the check-in C
/// that the point names. The same holds for a bind of `HEAD` and the check-in C of its
/// snapshot, with an edit and a new working file of the compartment, and for a
/// description, a done mark, its `implements` link and a change with no task. It holds
/// for a point written by hand that names a public check-in of the code, and for the
/// withdrawal of that point and of a point of a bind. It holds for the native version and
/// the point that a public commit writes of the current change: a clone gets the check-in,
/// and nothing of the change.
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
    // A bind of a Git commit, in a working copy of the worktree that shows a check-in C of
    // the compartment agent.
    gos_in(
        &home,
        &web,
        &[
            "v",
            "open",
            "--repository",
            repo.to_str().unwrap(),
            "--checkout",
            "web",
            "--root",
            ".",
        ],
    );
    // The open binds a full folder to a used SQLite file, so it writes the restore guard.
    gos_in(
        &home,
        &web,
        &[
            "v",
            "backup",
            "--repository",
            repo.to_str().unwrap(),
            "--restore-done",
            "--yes",
        ],
    );
    std::fs::create_dir(web.join(".agents")).unwrap();
    std::fs::write(web.join(".agents/plan.md"), "zqplanxv of the agent\n").unwrap();
    gos_in(&home, &web, &["v", "add", "--path", ".agents/plan.md"]);
    gos_in(&home, &web, &["v", "commit", "-m", "zqcommentxv"]);
    let oid = commit_file(&home, &web, "b.txt");
    let bound = gos_in(&home, &web, &["v", "change", "bind", "--commit", &oid]);
    assert!(bound.contains("  checkin agent "), "{bound}");
    // A bind of HEAD, after a snapshot of an edit and of a new working file of agent.
    std::fs::write(web.join(".agents/plan.md"), "zqsnapxv of the agent\n").unwrap();
    std::fs::write(web.join(".agents/new.md"), "zqnewxv\n").unwrap();
    let head_oid = commit_file(&home, &web, "c.txt");
    let snapped = gos_in(&home, &web, &["v", "change", "bind", "--head"]);
    assert!(
        snapped.starts_with("Recorded private check-in of the compartment agent: "),
        "{snapped}"
    );
    // A description and a done mark of the Git change, with an implements link to its
    // task, and a described change with no task.
    gos_in(
        &home,
        &web,
        &[
            "v",
            "change",
            "describe",
            &git_key,
            "--title",
            "zqtitlexv",
            "-m",
            "zqdescxv",
        ],
    );
    let done = gos_in(&home, &web, &["v", "change", "done", &git_key]);
    assert!(done.contains("implements: task "), "{done}");
    let made = gos(
        &home,
        &[
            "v",
            "change",
            "new",
            "--title",
            "zqnewtitlexv",
            "-m",
            "zqnewbodyxv",
        ],
    );
    let new_key = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    // A point written by hand, with a check-in of the code, and the withdrawal of it and of
    // the point of the first bind.
    std::fs::write(home.join("root/zqcodexv.txt"), "zqcodebodyxv\n").unwrap();
    gos(&home, &["v", "add", "--path", "zqcodexv.txt"]);
    // The working copy has the change with no task as its current change, so the public
    // commit also writes a private native version and a point of that change.
    let committed = gos(&home, &["v", "commit", "-m", "zqcodecommentxv"]);
    assert!(
        committed.contains(&format!(
            "of the change {new_key}, private:\n  version native "
        )),
        "{committed}"
    );
    assert!(!committed.contains("checkin agent"), "{committed}");
    let code = fossil(
        &home,
        &[
            "sql",
            "-R",
            repo.to_str().unwrap(),
            "SELECT head FROM g_checkout WHERE checkout_id='work'",
        ],
    );
    let linked = gos_in(
        &home,
        &web,
        &[
            "v",
            "change",
            "link",
            &git_key,
            "--version",
            &oid,
            "--checkin",
            code.trim(),
            "--task",
            &task,
        ],
    );
    assert!(linked.starts_with("linked a point"), "{linked}");
    for output in [&bound, &linked] {
        let point = output
            .lines()
            .find(|line| line.starts_with("point:"))
            .unwrap();
        let withdrawn = gos_in(&home, &web, &["v", "change", "unlink", point]);
        assert!(withdrawn.starts_with("withdrew "), "{withdrawn}");
    }
    let rows = fossil(
        &home,
        &[
            "sql",
            "-R",
            repo.to_str().unwrap(),
            "SELECT ticket_uuid||' '||json_extract(declaration_heads,'$[0]') FROM g_change; SELECT payload_hash FROM g_change_issue; SELECT carrier_hash FROM g_change_record WHERE record_kind<>'compartment'; SELECT payload_hash FROM g_change_commit; SELECT DISTINCT payload_hash FROM g_change_point; SELECT member_ref FROM g_change_point WHERE member_kind='checkin' AND member_ref NOT IN (SELECT uuid FROM blob WHERE rid NOT IN (SELECT rid FROM private)); SELECT payload_hash FROM g_change_done; SELECT successor FROM g_change_supersedes; SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid JOIN tag t ON t.tagid=x.tagid WHERE t.tagname IN (SELECT 'tkt-'||ticket_uuid FROM g_change)",
        ],
    );
    let mut secrets: Vec<String> = rows.split_whitespace().map(str::to_owned).collect();
    // The working copy at the root has no `.git`, so it shows no check-in C of the Git form
    // that the worktree wrote, and its commit point names no C (slice 1 of the compartment
    // branches amendment).
    assert_eq!(secrets.len(), 44, "{rows}");
    secrets.extend([
        key,
        git_key,
        new_key,
        "zqtitlexv".to_owned(),
        "zqdescxv".to_owned(),
        "zqnewtitlexv".to_owned(),
        "zqnewbodyxv".to_owned(),
        "implements".to_owned(),
        "change_done".to_owned(),
        task,
        oid,
        head_oid,
        "zqsnapxv".to_owned(),
        "zqnewxv".to_owned(),
        "Snapshot at Git commit".to_owned(),
        "zqtaskxv parser".to_owned(),
        "zqplanxv".to_owned(),
        "zqcommentxv".to_owned(),
        "change_point".to_owned(),
        "change_version".to_owned(),
    ]);
    let checked = fossil(&home, &["test-integrity", "-R", repo.to_str().unwrap()]);
    assert!(checked.contains("0 errors"), "{checked}");
    // The public check-in of the code and its working file are the only public artifacts
    // beside the root, before and after a rebuild.
    let public = |path: &Path| {
        fossil(
            &home,
            &[
                "sql",
                "-R",
                path.to_str().unwrap(),
                "SELECT group_concat(uuid,' ') FROM (SELECT uuid FROM blob WHERE rid NOT IN (SELECT rid FROM private) AND rid<>1 ORDER BY uuid)",
            ],
        )
    };
    let before = public(&repo);
    assert_eq!(before.split_whitespace().count(), 2, "{before}");
    assert!(before.contains(code.trim()), "{before}");
    let rebuilt = home.join("rebuilt");
    std::fs::copy(&repo, &rebuilt).unwrap();
    fossil(&home, &["rebuild", rebuilt.to_str().unwrap()]);
    assert_eq!(
        public(&rebuilt),
        before,
        "a rebuild made an artifact public"
    );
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
