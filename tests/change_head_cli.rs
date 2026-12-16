//! Check `gos v change bind --head`, with its snapshot, and `gos v change hooks` on the
//! real binary, through real `git commit` runs of the installed post-commit hook.
//!
//! Each test makes a scratch repository, a Git worktree with a working copy at its root, a
//! bound Gest project with one task, and the change of the task for the worktree. Git runs
//! with the home folder, the global configuration and the system configuration of the test.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Give the folder that holds the `gos` binary, which the hook finds through `PATH`.
fn bin_dir() -> PathBuf {
    Path::new(env!("CARGO_BIN_EXE_gos"))
        .parent()
        .unwrap()
        .to_path_buf()
}

/// Give `PATH` with the folder of the binary first.
fn path_env() -> std::ffi::OsString {
    let mut paths = vec![bin_dir()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// Run `gos` in `cwd`.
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
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(
            ["GIT", "CONFIG", "GLOBAL"].join("_"),
            home.join("gitconfig"),
        )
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

/// Run `git` in `cwd` with the identity, date and configuration of the test, and the
/// binary first on `PATH`, so a hook runs `gos`.
/// # Returns
/// The finished process.
fn git_output(home: &Path, cwd: &Path, args: &[&str], path: &OsStr) -> Output {
    let mut command = Command::new("git");
    command
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", path)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("GOSSIL_USER", "tester")
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(
            ["GIT", "CONFIG", "GLOBAL"].join("_"),
            home.join("gitconfig"),
        )
        .env("GIT_AUTHOR_NAME", "Fixture Author")
        .env("GIT_AUTHOR_EMAIL", "author@example.invalid")
        .env("GIT_COMMITTER_NAME", "Fixture Committer")
        .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    // A run with coverage writes the profile of each `gos` that a hook runs.
    if let Some(profile) = std::env::var_os("LLVM_PROFILE_FILE") {
        command.env("LLVM_PROFILE_FILE", profile);
    }
    command.output().unwrap()
}

/// Run `git` and require success.
/// # Returns
/// Standard output.
fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = git_output(home, cwd, args, &path_env());
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run `git commit` of everything that Git sees, and require success.
/// # Returns
/// The full ID of the new commit, and the output of the hook, from standard output and
/// standard error.
fn commit(home: &Path, web: &Path, message: &str) -> (String, String) {
    let output = git_output(
        home,
        web,
        &["commit", "-q", "--allow-empty", "-m", message],
        &path_env(),
    );
    assert!(
        output.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (head(home, web), said)
}

/// Give the full ID of `HEAD`.
fn head(home: &Path, web: &Path) -> String {
    git(home, web, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// Run a SQL query on the SQLite file and give one line of each row.
fn query(repo: &Path, sql: &str) -> Vec<String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        let mut rows = connection.query(sql, ()).await.unwrap();
        let mut lines = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            lines.push(row.get::<String>(0).unwrap());
        }
        lines
    })
}

/// The fixture of one test.
struct Fixture {
    /// Keeps the scratch folder until the test ends.
    _temp: tempfile::TempDir,
    /// The canonical scratch folder.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The Git worktree, with a working copy at its root.
    web: PathBuf,
    /// The full Gest ID of the task.
    task: String,
    /// The key of the change of the task for the worktree.
    key: String,
}

impl Fixture {
    /// Make the fixture. With `start` the change of the task is started for the worktree.
    fn new(start: bool) -> Self {
        let temp = tempfile::Builder::new()
            .prefix("gossil-head-")
            .tempdir()
            .unwrap();
        let home = temp.path().canonicalize().unwrap();
        std::fs::write(home.join("gitconfig"), "").unwrap();
        let web = home.join("web");
        std::fs::create_dir_all(&web).unwrap();
        git(&home, &web, &["init", "-q", "-b", "main"]);
        std::fs::write(web.join("a.txt"), "a\n").unwrap();
        git(&home, &web, &["add", "a.txt"]);
        git(&home, &web, &["commit", "-q", "-m", "one"]);
        std::fs::write(
            web.join(".git/info/exclude"),
            ".gossil/\n.agents/*\n.claude/*\n.jlog/*\n.agent/*\n",
        )
        .unwrap();
        let repo = home.join("repo");
        let repo_text = repo.to_str().unwrap();
        gos_in(&home, &web, &["v", "init", repo_text]);
        gos_in(
            &home,
            &web,
            &[
                "v",
                "open",
                "--repository",
                repo_text,
                "--checkout",
                "web",
                "--root",
                ".",
            ],
        );
        gos_in(&home, &web, &["i", "init"]);
        gos_in(
            &home,
            &web,
            &["i", "task", "create", "zqtaskxv parser", "-d", "body"],
        );
        let list = gos_in(&home, &web, &["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        let task = parsed[0]["id"].as_str().unwrap().to_owned();
        gos_in(
            &home,
            &web,
            &[
                "v",
                "source",
                "add",
                "--backend",
                "git",
                "--path",
                ".",
                "--label",
                "web",
            ],
        );
        let key = if start {
            let started = gos_in(
                &home,
                &web,
                &["v", "change", "start", &format!("task:{task}")],
            );
            started
                .lines()
                .find_map(|line| line.strip_prefix("current change: "))
                .unwrap()
                .to_owned()
        } else {
            String::new()
        };
        Self {
            _temp: temp,
            home,
            repo,
            web,
            task,
            key,
        }
    }

    /// Run `gos` in the worktree and require success.
    fn gos(&self, args: &[&str]) -> String {
        gos_in(&self.home, &self.web, args)
    }

    /// Run `gos` in the worktree and require a failure.
    fn refused(&self, args: &[&str]) -> (Option<i32>, String) {
        refused_in(&self.home, &self.web, args)
    }

    /// Install the hook.
    fn install(&self) -> String {
        self.gos(&["v", "change", "hooks", "install", "--hook", "post-commit"])
    }

    /// Run the full proof.
    fn verified(&self) {
        self.gos(&["v", "verify", "--repository", self.repo.to_str().unwrap()]);
    }

    /// Write a working file below the worktree, with its folders.
    fn write(&self, path: &str, text: &str) {
        let path = self.web.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Give the check-in C that the working copy shows of the compartment agent.
    fn shown(&self) -> Vec<String> {
        query(
            &self.repo,
            "SELECT head FROM g_checkout_compartment WHERE checkout_id='web'",
        )
    }

    /// Give the comments of the private check-ins, newest first.
    fn comments(&self) -> Vec<String> {
        query(
            &self.repo,
            "SELECT comment FROM event WHERE type='ci' AND objid IN (SELECT rid FROM private) ORDER BY mtime DESC",
        )
    }
}

/// Hash every entry below a Git directory, by its path, kind and bytes, less the hook.
fn git_state(git_dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(at).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            let name = path.strip_prefix(root).unwrap().to_path_buf();
            if name == Path::new("hooks/post-commit") {
                continue;
            }
            if kind.is_dir() {
                out.insert(name, b"dir".to_vec());
                walk(root, &path, out);
            } else if kind.is_symlink() {
                out.insert(
                    name,
                    std::fs::read_link(&path)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes(),
                );
            } else {
                out.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(git_dir, git_dir, &mut out);
    out
}

/// The installed hook binds each Git commit after a snapshot of the working files of the
/// compartments (CMP-T11, CMP-T27, COMP-T03). An edit and a new working file under a pattern
/// go into one C with the comment `Snapshot at Git commit OID`, and the point names it. A
/// commit with no change of a compartment records no check-in, and its point names the C
/// that the working copy shows. A second bind of the same commit writes nothing.
#[test]
fn the_hook_binds_each_commit_after_a_snapshot() {
    let fixture = Fixture::new(true);
    let installed = fixture.install();
    assert!(
        installed.starts_with("installed the post-commit hook at "),
        "{installed}"
    );
    assert!(installed.contains("\n.gossil/\n.agents/*\n"), "{installed}");
    let hook = fixture.web.join(".git/hooks/post-commit");
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(&hook).unwrap().permissions().mode() & 0o777,
        0o755
    );
    let shown_text = fixture.gos(&["v", "change", "hooks", "show"]);
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), shown_text);
    // A first edit, recorded by hand, so that the snapshot has an edit and a new file.
    fixture.write(".agents/plan.md", "plan\n");
    fixture.gos(&["v", "add", "--path", ".agents/plan.md"]);
    fixture.gos(&["v", "commit", "-m", "plan"]);
    fixture.write(".agents/plan.md", "plan, edited\n");
    fixture.write(".agents/deep/new.md", "new\n");
    fixture.write("src/code.rs", "code\n");
    git(&fixture.home, &fixture.web, &["add", "src/code.rs"]);
    let (first, said) = commit(&fixture.home, &fixture.web, "two");
    assert!(
        said.contains(&format!(
            "bound the Git commit {first} to the change {}, private",
            fixture.key
        )),
        "{said}"
    );
    let snapshot = fixture.shown();
    assert!(
        said.contains(&format!(
            "Recorded private check-in of the compartment agent: {}",
            snapshot[0]
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!("  checkin agent {}\n", snapshot[0])),
        "{said}"
    );
    assert_eq!(
        fixture.comments()[0],
        format!("Snapshot at Git commit {first}")
    );
    // The C holds both working files of the compartment, and no code path.
    let listed = fixture.gos(&["v", "status", "--compartment", "agent"]);
    assert!(listed.contains(".agents/deep/new.md"), "{listed}");
    assert!(!listed.contains("src/code.rs"), "{listed}");
    let cat = fixture.gos(&[
        "v",
        "cat",
        "--compartment",
        "agent",
        "--path",
        ".agents/plan.md",
    ]);
    assert_eq!(cat, "plan, edited\n");
    // No change of a compartment: no check-in, and the point names the shown C.
    let (second, said) = commit(&fixture.home, &fixture.web, "three");
    assert!(
        said.contains(&format!(
            "Snapshot at Git commit {second}: no working file of a compartment changed, so it records no check-in"
        )),
        "{said}"
    );
    assert!(
        said.contains(&format!("  checkin agent {}\n", snapshot[0])),
        "{said}"
    );
    assert_eq!(fixture.shown(), snapshot);
    fixture.verified();
    // A second bind of the same commit writes nothing, even after an edit.
    fixture.write(".agents/plan.md", "plan, edited again\n");
    let before = std::fs::read(&fixture.repo).unwrap();
    let again = fixture.gos(&["v", "change", "bind", "--head"]);
    assert!(
        again.starts_with(&format!(
            "the change {} already has the Git commit {second}; nothing to write\n",
            fixture.key
        )),
        "{again}"
    );
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    let shown = fixture.gos(&["v", "change", "show", &fixture.key]);
    assert!(
        shown.contains(&format!("versions:\n  git {first}\n  git {second}\n")),
        "{shown}"
    );
    assert!(
        shown.contains(&format!("    task {}\n", fixture.task)),
        "{shown}"
    );
}

/// A stop between the snapshot and the point leaves the C and no point. The next
/// `bind --head` of the commit records no check-in and writes the point that names that C.
/// A commit that the snapshot made by hand stands for the stop.
#[test]
fn a_second_bind_finishes_a_snapshot_that_stopped() {
    let fixture = Fixture::new(true);
    fixture.write(".agents/plan.md", "plan\n");
    let oid = head(&fixture.home, &fixture.web);
    fixture.gos(&["v", "add", "--path", ".agents/plan.md"]);
    fixture.gos(&[
        "v",
        "commit",
        "-m",
        &format!("Snapshot at Git commit {oid}"),
    ]);
    let snapshot = fixture.shown();
    let bound = fixture.gos(&["v", "change", "bind", "--head"]);
    assert!(
        bound.starts_with(&format!(
            "Snapshot at Git commit {oid}: no working file of a compartment changed, so it records no check-in\nUser: tester (from GOSSIL_USER)\nbound the Git commit {oid} to the change {}, private\n",
            fixture.key
        )),
        "{bound}"
    );
    assert!(
        bound.contains(&format!("  checkin agent {}\n", snapshot[0])),
        "{bound}"
    );
    assert_eq!(fixture.comments().len(), 1);
    fixture.verified();
}

/// The hook never makes `git commit` fail: a refusal of bind, and a missing `gos`, each
/// print a message, and the commit stands.
#[test]
fn the_hook_never_fails_a_commit() {
    let fixture = Fixture::new(false);
    fixture.install();
    // No current change: bind refuses, and the hook says how to bind later.
    let (oid, said) = commit(&fixture.home, &fixture.web, "two");
    assert!(said.contains("has no current change"), "{said}");
    assert!(
        said.contains(&format!(
            "gossil: change bind --head failed; bind this commit later with gos v change bind --commit {oid}"
        )),
        "{said}"
    );
    // No `gos` on the path.
    let bare = std::env::join_paths(
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|dir| !dir.join("gos").exists()),
    )
    .unwrap();
    let output = git_output(
        &fixture.home,
        &fixture.web,
        &["commit", "-q", "--allow-empty", "-m", "three"],
        &bare,
    );
    assert!(output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("gossil: change bind --head failed"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(fixture.comments().is_empty());
    fixture.verified();
}

/// Bind with `--head` refuses each bad state before any write: an unborn `HEAD`, a working
/// copy at PATH that is not the working copy of the current folder, and a take-in that
/// finds two edits of one working file. A detached `HEAD` binds its commit.
#[test]
fn bind_head_refuses_each_bad_state() {
    let fixture = Fixture::new(true);
    // Two edits of one working file: another working copy records the plan first. It too
    // lies over a Git worktree, so that its notes are on the one branch of the compartment
    // beside Git, which a take-in brings in.
    let other = fixture.home.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&fixture.home, &other, &["init", "-q", "-b", "main"]);
    std::fs::write(other.join("o.txt"), "o\n").unwrap();
    git(&fixture.home, &other, &["add", "o.txt"]);
    git(&fixture.home, &other, &["commit", "-q", "-m", "other"]);
    gos_in(
        &fixture.home,
        &other,
        &[
            "v",
            "open",
            "--repository",
            fixture.repo.to_str().unwrap(),
            "--checkout",
            "other",
            "--root",
            ".",
        ],
    );
    fixture.write(".agents/plan.md", "plan\n");
    fixture.gos(&["v", "add", "--path", ".agents/plan.md"]);
    fixture.gos(&["v", "commit", "-m", "plan"]);
    gos_in(&fixture.home, &other, &["v", "update"]);
    std::fs::write(other.join(".agents/plan.md"), "other\n").unwrap();
    gos_in(&fixture.home, &other, &["v", "commit", "-m", "other"]);
    fixture.write(".agents/plan.md", "mine\n");
    let before = std::fs::read(&fixture.repo).unwrap();
    let (code, stderr) = fixture.refused(&["v", "change", "bind", "--head"]);
    assert_eq!(code, Some(74), "{stderr}");
    assert!(stderr.contains(".agents/plan.md"), "{stderr}");
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    fixture.gos(&["v", "revert", "--path", ".agents/plan.md"]);
    fixture.gos(&["v", "update"]);
    // PATH in the worktree, from another working copy of the repository.
    let path = fixture.web.to_str().unwrap();
    let (code, stderr) = refused_in(
        &fixture.home,
        &other,
        &["v", "change", "bind", "--head", "--path", path],
    );
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("which is not the working copy of the current folder"),
        "{stderr}"
    );
    // A linked Git worktree inside the registered one has its own HEAD, which bind --head
    // must not take for the HEAD of the registered worktree.
    git(
        &fixture.home,
        &fixture.web,
        &["worktree", "add", "-q", "./wt", "-b", "side"],
    );
    let before = std::fs::read(&fixture.repo).unwrap();
    let wt = fixture.web.join("wt");
    let (code, stderr) = fixture.refused(&[
        "v",
        "change",
        "bind",
        "--head",
        "--path",
        wt.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(78), "{stderr}");
    // The worktree holds the anchor of the entry and is no location, so the search of the
    // source refuses it first, and names the locate that adds it.
    assert!(
        stderr.contains(&format!(
            "is in the Git worktree at {}, which is no location",
            wt.display()
        )),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    git(
        &fixture.home,
        &fixture.web,
        &["worktree", "remove", "--force", "./wt"],
    );
    // A Git repository of no entry inside the registered worktree has its own HEAD too.
    let other = fixture.web.join("other");
    std::fs::create_dir(&other).unwrap();
    git(&fixture.home, &other, &["init", "-q", "-b", "main"]);
    std::fs::write(other.join("o"), "o").unwrap();
    git(&fixture.home, &other, &["add", "o"]);
    git(&fixture.home, &other, &["commit", "-q", "-m", "o"]);
    let (code, stderr) = fixture.refused(&[
        "v",
        "change",
        "bind",
        "--head",
        "--path",
        other.to_str().unwrap(),
    ]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("is the root of another Git worktree inside the registered worktree"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    std::fs::remove_dir_all(&other).unwrap();
    // A detached HEAD names its commit.
    let oid = head(&fixture.home, &fixture.web);
    git(&fixture.home, &fixture.web, &["checkout", "-q", "--detach"]);
    let bound = fixture.gos(&["v", "change", "bind", "--head"]);
    assert!(
        bound.contains(&format!("bound the Git commit {oid} to the change")),
        "{bound}"
    );
    // An unborn HEAD.
    git(
        &fixture.home,
        &fixture.web,
        &["checkout", "-q", "--orphan", "empty"],
    );
    let before = std::fs::read(&fixture.repo).unwrap();
    let (code, stderr) = fixture.refused(&["v", "change", "bind", "--head"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("names the branch refs/heads/empty with no commit yet"),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    // Both forms of the commit, and neither.
    for args in [
        &["v", "change", "bind", "--head", "--commit", &oid][..],
        &["v", "change", "bind", "--head", "--head"][..],
    ] {
        let (code, _) = fixture.refused(args);
        assert_eq!(code, Some(64));
    }
    fixture.verified();
}

/// `hooks show` writes nothing, and `hooks install` writes only the hook file (COMP-T25,
/// GIT-T06). A second install of the same hook writes nothing. Install refuses an existing
/// hook with other bytes, a symbolic link, a hooks folder that is a symbolic link, and a
/// `core.hooksPath` (GIT-T10), each with the hook or the lines to add, and makes a missing
/// hooks folder.
#[test]
fn hooks_install_writes_only_the_hook() {
    let fixture = Fixture::new(true);
    let git_dir = fixture.web.join(".git");
    let hook = git_dir.join("hooks/post-commit");
    let state = git_state(&git_dir);
    let before = std::fs::read(&fixture.repo).unwrap();
    let text = fixture.gos(&["v", "change", "hooks", "show"]);
    assert!(text.starts_with("#!/bin/sh\n"), "{text}");
    assert!(
        text.contains(&format!(
            "gos v change bind --head --repository '{}' --path \"$(git rev-parse --show-toplevel)\" </dev/null",
            fixture.repo.display()
        )),
        "{text}"
    );
    assert!(!hook.exists());
    assert_eq!(git_state(&git_dir), state);
    // An existing hook of other bytes, and a symbolic link, stay.
    std::fs::write(&hook, "#!/bin/sh\necho mine\n").unwrap();
    let (code, stderr) =
        fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("Add these lines to it"), "{stderr}");
    assert!(
        stderr.contains("gos v change bind --head --repository"),
        "{stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(&hook).unwrap(),
        "#!/bin/sh\necho mine\n"
    );
    std::fs::remove_file(&hook).unwrap();
    std::os::unix::fs::symlink(fixture.home.join("elsewhere"), &hook).unwrap();
    let (code, _) = fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    assert_eq!(code, Some(78));
    assert!(!fixture.home.join("elsewhere").exists());
    std::fs::remove_file(&hook).unwrap();
    // A hooks folder that is a symbolic link out of the Git directory.
    let outside = fixture.home.join("outside-hooks");
    std::fs::create_dir(&outside).unwrap();
    std::fs::rename(git_dir.join("hooks"), fixture.home.join("saved-hooks")).unwrap();
    std::os::unix::fs::symlink(&outside, git_dir.join("hooks")).unwrap();
    let (code, stderr) =
        fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("is a symbolic link or no folder"),
        "{stderr}"
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    // A missing hooks folder is made.
    std::fs::remove_file(git_dir.join("hooks")).unwrap();
    fixture.install();
    assert!(hook.is_file());
    let mut expected = state.clone();
    expected.retain(|path, _| !path.starts_with("hooks"));
    expected.insert(PathBuf::from("hooks"), b"dir".to_vec());
    assert_eq!(git_state(&git_dir), expected);
    let installed = std::fs::read(&hook).unwrap();
    let again = fixture.install();
    assert!(
        again.contains("is the hook of Gossil already; nothing to write"),
        "{again}"
    );
    assert_eq!(std::fs::read(&hook).unwrap(), installed);
    assert_eq!(std::fs::read(&fixture.repo).unwrap(), before);
    // core.hooksPath in the local configuration.
    std::fs::remove_file(&hook).unwrap();
    git(
        &fixture.home,
        &fixture.web,
        &["config", "core.hooksPath", "githooks"],
    );
    let (code, stderr) =
        fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("core.hooksPath is set to githooks"),
        "{stderr}"
    );
    assert!(stderr.contains("#!/bin/sh"), "{stderr}");
    assert!(!hook.exists());
    git(
        &fixture.home,
        &fixture.web,
        &["config", "--unset", "core.hooksPath"],
    );
    // An include may set core.hooksPath, and a configuration file that cannot be read
    // stops the install.
    let config = fixture.home.join("gitconfig");
    std::fs::write(&config, "[include]\n\tpath = more\n").unwrap();
    let (code, stderr) =
        fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(stderr.contains("has an include"), "{stderr}");
    std::fs::write(&config, "").unwrap();
    set_mode(&config, 0o000);
    let (code, stderr) =
        fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
    set_mode(&config, 0o644);
    assert_eq!(code, Some(74), "{stderr}");
    // A hooks folder that cannot be searched or written.
    let hooks = git_dir.join("hooks");
    for folder_mode in [0o400, 0o500] {
        set_mode(&hooks, folder_mode);
        let (code, stderr) =
            fixture.refused(&["v", "change", "hooks", "install", "--hook", "post-commit"]);
        set_mode(&hooks, 0o755);
        assert_eq!(code, Some(74), "{stderr}");
        assert!(stderr.contains("cannot be read or written"), "{stderr}");
        assert!(!hook.exists());
    }
    fixture.install();
    assert!(hook.is_file());
    let (oid, said) = commit(&fixture.home, &fixture.web, "two");
    assert!(
        said.contains(&format!("bound the Git commit {oid}")),
        "{said}"
    );
    // The option forms.
    for (args, status) in [
        (&["v", "change", "hooks"][..], 64),
        (&["v", "change", "hooks", "frob"][..], 64),
        (&["v", "change", "hooks", "install"][..], 64),
        (
            &["v", "change", "hooks", "install", "--hook", "pre-commit"][..],
            64,
        ),
        (
            &["v", "change", "hooks", "install", "--hook", "post-rewrite"][..],
            69,
        ),
        (
            &["v", "change", "hooks", "show", "--hook", "post-commit"][..],
            64,
        ),
        (&["v", "change", "hooks", "show", "--path"][..], 64),
    ] {
        let (code, stderr) = fixture.refused(args);
        assert_eq!(code, Some(status), "{args:?}: {stderr}");
    }
    // A path in no registered Git worktree.
    let (code, stderr) = refused_in(
        &fixture.home,
        &fixture.web,
        &["v", "change", "hooks", "show", "--path", "/"],
    );
    assert_eq!(code, Some(78), "{stderr}");
    // A working copy with no Git worktree has no Git hook.
    let native = fixture.home.join("native");
    std::fs::create_dir(&native).unwrap();
    gos_in(
        &fixture.home,
        &native,
        &[
            "v",
            "open",
            "--repository",
            fixture.repo.to_str().unwrap(),
            "--checkout",
            "native",
            "--root",
            ".",
        ],
    );
    let (code, stderr) = refused_in(&fixture.home, &native, &["v", "change", "hooks", "show"]);
    assert_eq!(code, Some(78), "{stderr}");
    assert!(
        stderr.contains("is in no registered Git worktree"),
        "{stderr}"
    );
    fixture.verified();
}

/// Set the mode of a file or a folder.
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// The snapshot adds a new working file that a pattern with no `/` and no wildcard names,
/// such as `.top.md`, which the walk of the root skips because it begins with `.`.
#[test]
fn the_snapshot_adds_a_dotted_path_that_a_pattern_names() {
    let fixture = Fixture::new(true);
    fixture.gos(&[
        "v",
        "compartment",
        "new",
        "notes",
        "--path",
        ".top.md",
        "--path",
        "*.notes",
    ]);
    fixture.write(".top.md", "top\n");
    fixture.write("deep/x.notes", "x\n");
    fixture.install();
    let (_, said) = commit(&fixture.home, &fixture.web, "two");
    assert!(
        said.contains("Recorded private check-in of the compartment notes"),
        "{said}"
    );
    let status = fixture.gos(&["v", "status"]);
    assert!(status.contains("\".top.md\""), "{status}");
    assert!(status.contains("\"deep/x.notes\""), "{status}");
    fixture.verified();
}

/// `hooks show` and `hooks install` refuse a Git worktree whose root no working copy of
/// the repository holds, because Git runs the hook there and bind --head would find no
/// working copy.
#[test]
fn hooks_refuse_a_git_root_that_no_working_copy_holds() {
    let fixture = Fixture::new(false);
    let proj = fixture.home.join("proj");
    std::fs::create_dir_all(proj.join("sub")).unwrap();
    git(&fixture.home, &proj, &["init", "-q", "-b", "main"]);
    std::fs::write(proj.join("p.txt"), "p\n").unwrap();
    git(&fixture.home, &proj, &["add", "p.txt"]);
    git(&fixture.home, &proj, &["commit", "-q", "-m", "one"]);
    let sub = proj.join("sub");
    let repo = fixture.repo.to_str().unwrap();
    gos_in(
        &fixture.home,
        &sub,
        &[
            "v",
            "open",
            "--repository",
            repo,
            "--checkout",
            "sub",
            "--root",
            ".",
        ],
    );
    gos_in(&fixture.home, &sub, &["i", "init"]);
    gos_in(
        &fixture.home,
        &sub,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            "..",
            "--label",
            "proj",
        ],
    );
    for args in [
        &["v", "change", "hooks", "show", "--path", ".."][..],
        &[
            "v",
            "change",
            "hooks",
            "install",
            "--hook",
            "post-commit",
            "--path",
            "..",
        ][..],
    ] {
        let (code, stderr) = refused_in(&fixture.home, &sub, args);
        assert_eq!(code, Some(78), "{args:?}: {stderr}");
        assert!(
            stderr.contains("no working copy of this repository holds the root"),
            "{stderr}"
        );
    }
    assert!(!proj.join(".git/hooks/post-commit").exists());
}

/// The snapshot records no check-in while the working copy holds a saved state of undo,
/// because a commit clears it, so `gos v undo` still takes back a revert after a
/// `git commit`.
#[test]
fn the_snapshot_keeps_the_saved_state_of_undo() {
    let fixture = Fixture::new(true);
    fixture.write(".agents/n.md", "first\n");
    fixture.gos(&["v", "add", "--path", ".agents/n.md"]);
    fixture.gos(&["v", "commit", "-m", "notes"]);
    fixture.install();
    fixture.write(".agents/n.md", "precious edit\n");
    fixture.gos(&["v", "revert", "--path", ".agents/n.md"]);
    fixture.write(".agents/m.md", "new\n");
    let shown = fixture.shown();
    let (oid, said) = commit(&fixture.home, &fixture.web, "two");
    assert!(said.contains("holds a saved state of gos v undo"), "{said}");
    assert!(
        said.contains(&format!("bound the Git commit {oid}")),
        "{said}"
    );
    assert_eq!(fixture.shown(), shown);
    fixture.gos(&["v", "undo"]);
    assert_eq!(
        std::fs::read_to_string(fixture.web.join(".agents/n.md")).unwrap(),
        "precious edit\n"
    );
    fixture.verified();
}

/// The snapshot leaves a code file that the working copy tracks out of its commit, edited
/// or not, and refuses nothing for it, while it records the working files of a
/// compartment.
#[test]
fn the_snapshot_leaves_a_tracked_code_file_alone() {
    let fixture = Fixture::new(true);
    // Track a code file while the folder holds no `.git`, as a working copy made before
    // `git init` does.
    let git_dir = fixture.web.join(".git");
    let aside = fixture.home.join("git-aside");
    std::fs::rename(&git_dir, &aside).unwrap();
    fixture.gos(&["v", "add", "--path", "a.txt"]);
    fixture.gos(&["v", "commit", "-m", "code"]);
    std::fs::rename(&aside, &git_dir).unwrap();
    let code_head = query(
        &fixture.repo,
        "SELECT head FROM g_checkout WHERE checkout_id='web'",
    );
    fixture.write("a.txt", "edited\n");
    fixture.write(".agents/n.md", "note\n");
    let bound = fixture.gos(&["v", "change", "bind", "--head"]);
    assert!(
        bound.contains("Recorded private check-in of the compartment agent"),
        "{bound}"
    );
    assert!(!bound.contains("shared check-in"), "{bound}");
    let status = fixture.gos(&["v", "status"]);
    assert!(status.contains("E\t\"a.txt\""), "{status}");
    assert_eq!(
        query(
            &fixture.repo,
            "SELECT head FROM g_checkout WHERE checkout_id='web'",
        ),
        code_head
    );
    fixture.verified();
}

/// The snapshot never tracks a path below the `.git` of the root, even for a pattern that
/// names it.
#[test]
fn the_snapshot_never_enters_git() {
    let fixture = Fixture::new(true);
    fixture.gos(&[
        "v",
        "compartment",
        "new",
        "gitty",
        "--path",
        ".git/*",
        "--path",
        "*.cfg",
    ]);
    fixture.write("deep/x.cfg", "x\n");
    let bound = fixture.gos(&["v", "change", "bind", "--head"]);
    assert!(
        bound.contains("Recorded private check-in of the compartment gitty"),
        "{bound}"
    );
    let tracked = query(
        &fixture.repo,
        "SELECT pathname FROM g_vfile WHERE checkout_id='web'",
    );
    assert!(tracked.contains(&"deep/x.cfg".to_owned()), "{tracked:?}");
    assert!(
        tracked
            .iter()
            .all(|path| !path.to_ascii_lowercase().starts_with(".git")),
        "{tracked:?}"
    );
    fixture.verified();
}
