//! Check `gos v source locate` and `gos v source forget` on the real binary, and the commands
//! that resolve a path to one location: `change start`, `bind`, `bind --head` through the
//! installed hook, `hooks` and `change show`.
//!
//! Each test makes a scratch SQLite file, a Git worktree `web` with a working copy at its
//! root, a bound Gest project with one task, and the registry entry of `web`. Git runs with
//! the home folder, the global configuration and the system configuration of the test.
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Give `PATH` with the folder of the binary first, so a hook runs `gos`.
fn path_env() -> std::ffi::OsString {
    let bin = Path::new(env!("CARGO_BIN_EXE_gos")).parent().unwrap();
    let mut paths = vec![bin.to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    std::env::join_paths(paths).unwrap()
}

/// Run `gos` in `cwd`.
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

/// Run `gos` in `cwd`, require a failure with no standard output, and give the status and
/// standard error.
fn refused_in(home: &Path, cwd: &Path, args: &[&str]) -> (Option<i32>, String) {
    let output = run_in(home, cwd, args);
    assert!(!output.status.success(), "{args:?} passed");
    assert!(output.stdout.is_empty(), "{args:?}");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

/// Run `git` in `cwd` with the identity and configuration of the test.
fn git_output(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    let mut command = Command::new("git");
    command
        .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", path_env())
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
fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = git_output(home, cwd, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Make a Git repository at `path` with one commit of `text`.
fn git_repository(home: &Path, path: &Path, text: &str) {
    std::fs::create_dir_all(path).unwrap();
    git(home, path, &["init", "-q", "-b", "main"]);
    std::fs::write(path.join("README"), text).unwrap();
    git(home, path, &["add", "README"]);
    git(home, path, &["commit", "-q", "-m", text]);
}

/// Run `git commit --allow-empty`, which runs the hook, and give the new commit and what
/// the hook printed.
fn commit(home: &Path, cwd: &Path, message: &str) -> (String, String) {
    let output = git_output(home, cwd, &["commit", "-q", "--allow-empty", "-m", message]);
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
    (head(home, cwd), said)
}

/// Give the full ID of `HEAD`.
fn head(home: &Path, cwd: &Path) -> String {
    git(home, cwd, &["rev-parse", "HEAD"]).trim().to_owned()
}

/// Run a SQL query on the SQLite file and give the first column of each row as text.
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
            lines.push(match row.get_value(0).unwrap() {
                libsql::Value::Integer(number) => number.to_string(),
                libsql::Value::Text(text) => text,
                other => panic!("{other:?}"),
            });
        }
        lines
    })
}

/// Run statements on the SQLite file with libSQL, as a stock edit would.
fn edit(repo: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(sql)
                .await
                .unwrap();
        });
}

/// Give the first line that starts with a prefix, less the prefix.
fn after(text: &str, prefix: &str) -> String {
    text.lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("no line {prefix} in {text}"))
        .to_owned()
}

/// Give the location ID of the line of `source list` whose root is `root`.
fn location_of(list: &str, root: &Path) -> String {
    list.lines()
        .filter_map(|line| line.strip_prefix("  "))
        .find(|line| line.split('\t').nth(1) == Some(root.to_str().unwrap()))
        .unwrap_or_else(|| panic!("no location {} in {list}", root.display()))
        .split('\t')
        .next()
        .unwrap()
        .to_owned()
}

/// The fixture of one test.
struct Fixture {
    /// Keeps the scratch folder until the test ends.
    _temp: tempfile::TempDir,
    /// The canonical scratch folder.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The Git worktree, with the working copy `web` at its root.
    web: PathBuf,
    /// The full Gest ID of the task.
    task: String,
    /// The registry ID of `web`.
    entry: String,
}

impl Fixture {
    /// Make the fixture.
    fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("gossil-locate-")
            .tempdir()
            .unwrap();
        let home = temp.path().canonicalize().unwrap();
        std::fs::write(home.join("gitconfig"), "").unwrap();
        let web = home.join("web");
        git_repository(&home, &web, "web");
        std::fs::write(web.join(".git/info/exclude"), ".gossil/\n").unwrap();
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
        let task = Self::task_in(&home, &web, "zqtaskxv first");
        let added = gos_in(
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
        let entry = added.lines().next().unwrap().to_owned();
        Self {
            _temp: temp,
            home,
            repo,
            web,
            task,
            entry,
        }
    }

    /// Make a task and give its full Gest ID.
    fn task_in(home: &Path, cwd: &Path, title: &str) -> String {
        let made = gos_in(home, cwd, &["i", "task", "create", "-q", title, "-d", "d"]);
        let id = made.trim().to_owned();
        let list = gos_in(home, cwd, &["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        parsed
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["id"].as_str().unwrap().to_owned())
            .find(|full| full.starts_with(&id))
            .unwrap()
    }

    /// Run `gos` in a folder and require success.
    fn gos(&self, cwd: &Path, args: &[&str]) -> String {
        gos_in(&self.home, cwd, args)
    }

    /// Run `gos` in a folder and require a failure.
    fn refused(&self, cwd: &Path, args: &[&str]) -> (Option<i32>, String) {
        refused_in(&self.home, cwd, args)
    }

    /// Open a working copy of the SQLite file at the root of a folder.
    fn open(&self, root: &Path, checkout: &str) {
        self.gos(
            root,
            &[
                "v",
                "open",
                "--repository",
                self.repo.to_str().unwrap(),
                "--checkout",
                checkout,
                "--root",
                ".",
            ],
        );
    }

    /// Give the output of `source list`.
    fn list(&self) -> String {
        self.gos(&self.web, &["v", "source", "list"])
    }

    /// Run the full proof and require a pass.
    fn verified(&self) {
        let out = self.gos(
            &self.web,
            &["v", "verify", "--repository", self.repo.to_str().unwrap()],
        );
        assert!(out.starts_with("verified:"), "{out}");
    }

    /// Start the change of a task for the source of a folder, and give its key.
    fn start(&self, cwd: &Path, task: &str, path: Option<&Path>) -> String {
        let name = format!("task:{task}");
        let mut args = vec!["v", "change", "start", name.as_str()];
        if let Some(path) = path {
            args.extend(["--path", path.to_str().unwrap()]);
        }
        after(&self.gos(cwd, &args), "current change: ")
    }
}

/// SRC-T02: a second worktree of one Git repository is a second location of the entry. Each
/// location has its own current change, one hook in the common Git directory serves both,
/// and a commit in each worktree binds to the change of that worktree.
#[test]
fn src_t02_two_worktrees_of_one_repository_have_their_own_current_change() {
    let f = Fixture::new();
    let wt = f.home.join("wt");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    f.open(&wt, "wt");
    let located = f.gos(&wt, &["v", "source", "locate", &f.entry, "--path", "."]);
    let list = f.list();
    let (first, second) = (location_of(&list, &f.web), location_of(&list, &wt));
    assert_eq!(
        located,
        format!(
            "added the location {second} at {} to the registry entry {} (web)\n",
            wt.display(),
            f.entry
        )
    );
    // A second locate of the same worktree writes nothing.
    let before = std::fs::read(&f.repo).unwrap();
    let again = f.gos(&wt, &["v", "source", "locate", &f.entry, "--path", "."]);
    assert!(again.contains("already has the location"), "{again}");
    assert!(again.ends_with("; nothing to write\n"), "{again}");
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // Each worktree starts the change of its own task.
    let other = Fixture::task_in(&f.home, &f.web, "zqtaskxv second");
    let key_web = f.start(&f.web, &f.task, None);
    let key_wt = f.start(&wt, &other, None);
    assert_ne!(key_web, key_wt);
    // The list gives each location in the order of the bytes of its root, `web` before
    // `wt`, with its default mark and its current change.
    assert_eq!(
        f.list(),
        format!(
            "{}\tweb\tgit\tsha1\tprivate\n  {first}\t{}\tdefault\t{key_web}\n  {second}\t{}\t-\t{key_wt}\n",
            f.entry,
            f.web.display(),
            wt.display()
        )
    );
    // One hook serves both worktrees, so install needs no note of a missing working copy.
    let installed = f.gos(
        &f.web,
        &["v", "change", "hooks", "install", "--hook", "post-commit"],
    );
    assert!(!installed.contains("note:"), "{installed}");
    let (in_web, said) = commit(&f.home, &f.web, "web work");
    assert!(
        said.contains(&format!(
            "bound the Git commit {in_web} to the change {key_web}, private"
        )),
        "{said}"
    );
    let (in_wt, said) = commit(&f.home, &wt, "side work");
    assert!(
        said.contains(&format!(
            "bound the Git commit {in_wt} to the change {key_wt}, private"
        )),
        "{said}"
    );
    // `change show task:ID` names the change of the location of PATH.
    let shown = f.gos(&wt, &["v", "change", "show", &format!("task:{other}")]);
    assert!(shown.contains(&format!("git {in_wt}")), "{shown}");
    // The source of a change is the entry, so the other worktree names the same change.
    let shown = f.gos(&f.web, &["v", "change", "show", &format!("task:{other}")]);
    assert!(shown.contains(&format!("change: {key_wt}")), "{shown}");
    f.verified();
}

/// SRC-T03: a moved repository and another repository cloned at the old path. Each
/// operation through the old location refuses before any effect and names `locate
/// --replace`. `locate --replace` binds the new path in the same row, so the records and
/// the current change stay, and a bind then goes to the same change.
#[test]
fn src_t03_a_moved_repository_is_located_again_with_replace() {
    let f = Fixture::new();
    let lib = f.home.join("lib");
    git_repository(&f.home, &lib, "lib");
    let added = f.gos(
        &f.web,
        &["v", "source", "add", "--backend", "git", "--path", "../lib"],
    );
    let lib_entry = added.lines().next().unwrap().to_owned();
    let key = f.start(&f.web, &f.task, Some(&lib));
    let first = head(&f.home, &lib);
    let path = lib.to_str().unwrap();
    f.gos(
        &f.web,
        &["v", "change", "bind", "--commit", &first, "--path", path],
    );
    let location = location_of(&f.list(), &lib);
    // Move the repository, and clone another repository at the old path.
    let moved = f.home.join("lib-moved");
    std::fs::rename(&lib, &moved).unwrap();
    let url = format!("file://{}", f.web.display());
    git(&f.home, &f.home, &["clone", "-q", &url, "lib"]);
    let before = std::fs::read(&f.repo).unwrap();
    let records = query(&f.repo, "SELECT count(*) FROM g_change_record");
    let start = format!("task:{}", f.task);
    for args in [
        &["v", "change", "start", start.as_str(), "--path", path][..],
        &["v", "change", "bind", "--commit", &first, "--path", path][..],
        &["v", "change", "show", start.as_str(), "--path", path][..],
        &["v", "change", "hooks", "show", "--path", path][..],
    ] {
        let (status, said) = f.refused(&f.web, args);
        assert_eq!(status, Some(78), "{args:?}: {said}");
        assert!(
            said.contains(&format!(
                "gos v source locate {lib_entry} --path NEW_ROOT --replace {location}"
            )),
            "{said}"
        );
        assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    }
    // The moved worktree is no location yet, and the refusal names locate.
    let (status, said) = f.refused(
        &f.web,
        &[
            "v",
            "change",
            "start",
            &start,
            "--path",
            moved.to_str().unwrap(),
        ],
    );
    assert_eq!(status, Some(78));
    assert!(
        said.contains(&format!(
            "it is a worktree of the registry entry {lib_entry}"
        )),
        "{said}"
    );
    // SRC-T04: the repository at the old path is another repository, and it is the
    // repository of the entry web.
    let (status, said) = f.refused(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &lib_entry,
            "--path",
            path,
            "--replace",
            &location,
        ],
    );
    assert_eq!(status, Some(78), "{said}");
    assert!(
        said.contains("holds no anchor commit of the registry entry"),
        "{said}"
    );
    assert!(
        said.contains(&format!(
            "it is a worktree of the registry entry {} (web)",
            f.entry
        )),
        "{said}"
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // locate --replace writes the new root into the row, so the change stays current.
    let replaced = f.gos(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &lib_entry,
            "--path",
            moved.to_str().unwrap(),
            "--replace",
            &location,
        ],
    );
    assert_eq!(
        replaced,
        format!(
            "wrote the new root {} into the location {location} of the registry entry {lib_entry} (lib)\nits current change {key} stays\nthe default location of the entry is now {}\n",
            moved.display(),
            moved.display()
        )
    );
    assert_eq!(
        query(&f.repo, "SELECT count(*) FROM g_change_record"),
        records
    );
    assert_eq!(
        query(
            &f.repo,
            "SELECT location_id||' '||change_key FROM g_current_change WHERE location_id NOT LIKE 'checkout:%'"
        ),
        [format!("{location} {key}")]
    );
    assert_eq!(query(&f.repo, "SELECT path FROM g_git_checkout WHERE git_registry_id IN (SELECT registry_id FROM g_source_location WHERE location_id='{location}')".replace("{location}", &location).as_str()), [moved.to_str().unwrap()]);
    std::fs::write(moved.join("new.txt"), "new\n").unwrap();
    git(&f.home, &moved, &["add", "new.txt"]);
    git(&f.home, &moved, &["commit", "-q", "-m", "after the move"]);
    let second = head(&f.home, &moved);
    let bound = f.gos(
        &f.web,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &second,
            "--path",
            moved.to_str().unwrap(),
        ],
    );
    assert!(
        bound.contains(&format!("to the change {key}, private")),
        "{bound}"
    );
    f.verified();
}

/// SRC-T13 and GIT-T08: `locate` refuses a shallow clone of a registered repository and a
/// linked worktree of it, and `bind` refuses a location that is now a shallow clone. Each
/// refusal names shallow clones and comes before any effect, and the Git directories stay
/// unchanged. Each other bad path is refused before any effect too.
#[test]
fn src_t13_locate_and_bind_refuse_a_shallow_clone() {
    let f = Fixture::new();
    git(
        &f.home,
        &f.web,
        &["commit", "-q", "--allow-empty", "-m", "two"],
    );
    let url = format!("file://{}", f.web.display());
    git(
        &f.home,
        &f.home,
        &["clone", "-q", "--depth", "1", &url, "shallow"],
    );
    let shallow = f.home.join("shallow");
    git(
        &f.home,
        &shallow,
        &["worktree", "add", "-q", "-b", "x", "../shallow-wt"],
    );
    git(&f.home, &f.home, &["clone", "-q", "--bare", &url, "bare"]);
    let before = std::fs::read(&f.repo).unwrap();
    for (path, status, reason) in [
        ("shallow", 69, "is a shallow clone"),
        ("shallow-wt", 69, "is a shallow clone"),
        ("bare", 69, "is a bare Git repository"),
        ("web/.git", 78, "source locate refuses the Git repository"),
        ("absent", 74, "No such file or directory"),
    ] {
        let path = f.home.join(path);
        let git_before = path.exists().then(|| tree(&shallow));
        let (code, said) = f.refused(
            &f.web,
            &[
                "v",
                "source",
                "locate",
                &f.entry,
                "--path",
                path.to_str().unwrap(),
            ],
        );
        assert_eq!(code, Some(status), "{}: {said}", path.display());
        assert!(said.contains(reason), "{said}");
        assert_eq!(std::fs::read(&f.repo).unwrap(), before);
        if let Some(git_before) = git_before {
            assert_eq!(tree(&shallow), git_before);
        }
    }
    // A location that becomes a shallow clone refuses a bind, by that name.
    let lib = f.home.join("lib");
    git_repository(&f.home, &lib, "lib");
    git(
        &f.home,
        &lib,
        &["commit", "-q", "--allow-empty", "-m", "two"],
    );
    f.gos(
        &f.web,
        &["v", "source", "add", "--backend", "git", "--path", "../lib"],
    );
    f.start(&f.web, &f.task, Some(&lib));
    let tip = head(&f.home, &lib);
    std::fs::rename(&lib, f.home.join("lib-full")).unwrap();
    let full = format!("file://{}", f.home.join("lib-full").display());
    git(
        &f.home,
        &f.home,
        &["clone", "-q", "--depth", "1", &full, "lib"],
    );
    let before = std::fs::read(&f.repo).unwrap();
    let (code, said) = f.refused(
        &f.web,
        &[
            "v",
            "change",
            "bind",
            "--commit",
            &tip,
            "--path",
            lib.to_str().unwrap(),
        ],
    );
    assert_eq!(code, Some(78), "{said}");
    assert!(said.contains("is a shallow clone"), "{said}");
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // An ID of no entry, a native compartment, a bad --replace and a non-UTF-8 default.
    let agent = query(
        &f.repo,
        "SELECT compartment_id FROM g_compartment WHERE name='agent'",
    );
    for (id, reason) in [
        ("z".repeat(32), "no registry entry has the ID"),
        (agent[0].clone(), "native compartment agent"),
    ] {
        let (code, said) = f.refused(&f.web, &["v", "source", "locate", &id, "--path", "."]);
        assert_eq!(code, Some(78), "{said}");
        assert!(said.contains(reason), "{said}");
    }
    let (code, said) = f.refused(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &f.entry,
            "--path",
            ".",
            "--replace",
            &"z".repeat(32),
        ],
    );
    assert_eq!(code, Some(78), "{said}");
    assert!(said.contains("its locations are: "), "{said}");
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
}

/// Hash every entry below a folder, by its path and bytes.
fn tree(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

/// A second clone of a registered repository is refused as a location of the same entry,
/// since it has another common Git directory (SRC-09). A worktree at a registered root
/// whose folder changed needs `--replace`, which keeps the row.
#[test]
fn a_second_clone_is_refused_and_a_new_folder_needs_replace() {
    let f = Fixture::new();
    let url = format!("file://{}", f.web.display());
    git(&f.home, &f.home, &["clone", "-q", &url, "clone"]);
    let before = std::fs::read(&f.repo).unwrap();
    let (code, said) = f.refused(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../clone"],
    );
    assert_eq!(code, Some(78), "{said}");
    assert!(
        said.contains("so ") && said.contains("is another clone"),
        "{said}"
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    // A clone at the root of a location that is gone: locate names --replace.
    let lib = f.home.join("lib");
    git_repository(&f.home, &lib, "lib");
    let added = f.gos(
        &f.web,
        &["v", "source", "add", "--backend", "git", "--path", "../lib"],
    );
    let lib_entry = added.lines().next().unwrap().to_owned();
    let location = location_of(&f.list(), &lib);
    std::fs::rename(&lib, f.home.join("lib-old")).unwrap();
    let old = format!("file://{}", f.home.join("lib-old").display());
    git(&f.home, &f.home, &["clone", "-q", &old, "lib"]);
    let (code, said) = f.refused(
        &f.web,
        &["v", "source", "locate", &lib_entry, "--path", "../lib"],
    );
    assert_eq!(code, Some(78), "{said}");
    assert!(
        said.contains(&format!("--replace {location} writes it again")),
        "{said}"
    );
    let replaced = f.gos(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &lib_entry,
            "--path",
            "../lib",
            "--replace",
            &location,
        ],
    );
    assert!(
        replaced.starts_with(&format!(
            "wrote the new root {} into the location {location}",
            lib.display()
        )),
        "{replaced}"
    );
    assert!(
        replaced.contains("it has no current change\n"),
        "{replaced}"
    );
    // The root is still the default, so no line moves it.
    assert!(!replaced.contains("default"), "{replaced}");
    // The root of one location cannot be the new root of another.
    let wt = f.home.join("wt");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    f.gos(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &f.entry,
            "--path",
            "../wt",
            "--default",
        ],
    );
    let first = location_of(&f.list(), &f.web);
    let (code, said) = f.refused(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &f.entry,
            "--path",
            "../wt",
            "--replace",
            &first,
        ],
    );
    assert_eq!(code, Some(78), "{said}");
    assert!(
        said.contains("cannot be the new root of the location"),
        "{said}"
    );
    // --default moved the default to the worktree.
    let list = f.list();
    assert!(
        list.contains(&format!("\t{}\tdefault\t-\n", wt.display())),
        "{list}"
    );
    assert!(
        list.contains(&format!("\t{}\t-\t-\n", f.web.display())),
        "{list}"
    );
    f.verified();
}

/// SRC-T18: `forget` removes one location and its current change, clears the default when
/// it names that root, and leaves the entry and every record. It says that the hook stays,
/// and a later commit in that worktree leaves the commit unbound with a message that names
/// `locate`. A location whose folder is gone is forgotten by its old path.
#[test]
fn src_t18_forget_removes_a_location_and_keeps_the_entry() {
    let f = Fixture::new();
    let wt = f.home.join("wt");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    f.open(&wt, "wt");
    f.gos(&wt, &["v", "source", "locate", &f.entry, "--path", "."]);
    let key = f.start(&wt, &f.task, None);
    f.gos(
        &f.web,
        &["v", "change", "hooks", "install", "--hook", "post-commit"],
    );
    let records = query(&f.repo, "SELECT count(*) FROM g_change_record");
    let location = location_of(&f.list(), &wt);
    let forgot = f.gos(
        &f.web,
        &["v", "source", "forget", &f.entry, "--path", "../wt"],
    );
    assert!(
        forgot.starts_with(&format!(
            "forgot the location {location} at {} of the registry entry {} (web); the entry and its records stay\nthe change {key} is no longer the current change there;",
            wt.display(),
            f.entry
        )),
        "{forgot}"
    );
    assert!(
        forgot.contains("it still binds in the other locations of the entry"),
        "{forgot}"
    );
    assert!(!forgot.contains("no default location"), "{forgot}");
    assert!(
        query(
            &f.repo,
            &format!("SELECT change_key FROM g_current_change WHERE location_id='{location}'")
        )
        .is_empty()
    );
    assert_eq!(
        query(&f.repo, "SELECT count(*) FROM g_change_record"),
        records
    );
    f.verified();
    // A commit in the forgotten worktree runs the hook, which fails and names locate.
    let (commit_id, said) = commit(&f.home, &wt, "unbound");
    assert!(said.contains("gossil: change bind --head failed"), "{said}");
    assert!(
        said.contains(&format!(
            "gos v source locate {} --path {}",
            f.entry,
            wt.display()
        )),
        "{said}"
    );
    let shown = f.gos(&f.web, &["v", "change", "show", &key]);
    assert!(!shown.contains(&commit_id), "{shown}");
    // Forget of the default: the entry keeps no location and no default.
    let forgot = f.gos(&f.web, &["v", "source", "forget", &f.entry, "--path", "."]);
    assert!(forgot.contains(&format!("the entry has no default location now; gos v source locate {} --path ROOT --default sets one\n", f.entry)), "{forgot}");
    assert!(
        forgot.contains("the entry has no location on this machine now"),
        "{forgot}"
    );
    assert!(forgot.contains("the post-commit hook at"), "{forgot}");
    assert!(!forgot.contains("other locations"), "{forgot}");
    assert_eq!(f.list(), format!("{}\tweb\tgit\tsha1\tprivate\n", f.entry));
    assert_eq!(query(&f.repo, "SELECT count(*) FROM g_git_checkout"), ["0"]);
    f.verified();
    // A path of no location is refused, with the list of none.
    let (code, said) = f.refused(&f.web, &["v", "source", "forget", &f.entry, "--path", "."]);
    assert_eq!(code, Some(78), "{said}");
    assert!(said.ends_with("its locations are: none\n"), "{said}");
    // locate --default makes the root the default again.
    let located = f.gos(
        &f.web,
        &[
            "v",
            "source",
            "locate",
            &f.entry,
            "--path",
            ".",
            "--default",
        ],
    );
    assert!(
        located.ends_with(&format!(
            "{} is now the default location of the entry\n",
            f.web.display()
        )),
        "{located}"
    );
    // A location whose folder is gone is forgotten by its old path.
    let lib = f.home.join("lib");
    git_repository(&f.home, &lib, "lib");
    let added = f.gos(
        &f.web,
        &["v", "source", "add", "--backend", "git", "--path", "../lib"],
    );
    let lib_entry = added.lines().next().unwrap().to_owned();
    std::fs::remove_dir_all(&lib).unwrap();
    let forgot = f.gos(
        &f.web,
        &[
            "v",
            "source",
            "forget",
            &lib_entry,
            "--path",
            lib.to_str().unwrap(),
        ],
    );
    assert!(
        forgot.contains("no location on this machine now"),
        "{forgot}"
    );
    assert!(!forgot.contains("hook"), "{forgot}");
    f.verified();
}

/// COMP-T13 and CMP-T25: one task with code in two Git repositories. Each repository has its
/// own entry and its own working copy, `start task:ID` makes one change for each, and the
/// hook of each binds its commits to its own change. Both changes are done, and the task
/// stays open, since a done mark closes no task.
#[test]
fn comp_t13_one_task_with_code_in_two_git_repositories() {
    let f = Fixture::new();
    let api = f.home.join("api");
    git_repository(&f.home, &api, "api");
    std::fs::write(api.join(".git/info/exclude"), ".gossil/\n").unwrap();
    f.open(&api, "api");
    f.gos(&api, &["i", "init"]);
    f.gos(
        &api,
        &[
            "v",
            "source",
            "add",
            "--backend",
            "git",
            "--path",
            ".",
            "--label",
            "api",
        ],
    );
    let key_web = f.start(&f.web, &f.task, None);
    let key_api = f.start(&api, &f.task, None);
    assert_ne!(key_web, key_api);
    for root in [&f.web, &api] {
        f.gos(
            root,
            &["v", "change", "hooks", "install", "--hook", "post-commit"],
        );
    }
    let (in_web, said) = commit(&f.home, &f.web, "web part");
    assert!(
        said.contains(&format!(
            "bound the Git commit {in_web} to the change {key_web}, private"
        )),
        "{said}"
    );
    let (in_api, said) = commit(&f.home, &api, "api part");
    assert!(
        said.contains(&format!(
            "bound the Git commit {in_api} to the change {key_api}, private"
        )),
        "{said}"
    );
    let task = format!("task:{}", f.task);
    let in_each = |root: &Path| f.gos(root, &["v", "change", "show", &task]);
    let (shown_web, shown_api) = (in_each(&f.web), in_each(&api));
    assert!(
        shown_web.contains(&format!("change: {key_web}")) && shown_web.contains(&in_web),
        "{shown_web}"
    );
    assert!(
        shown_api.contains(&format!("change: {key_api}")) && shown_api.contains(&in_api),
        "{shown_api}"
    );
    assert!(!shown_web.contains(&in_api) && !shown_api.contains(&in_web));
    // Each `show --at task:ID` lists the points of both changes.
    let at = f.gos(&f.web, &["v", "change", "show", "--at", &task]);
    assert!(at.contains(&key_web) && at.contains(&key_api), "{at}");
    f.gos(&f.web, &["v", "change", "done", &key_web]);
    let status = |f: &Fixture| {
        let list = f.gos(&f.web, &["i", "task", "list", "--all", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        parsed
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["id"] == f.task.as_str())
            .unwrap()["status"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(status(&f), "open");
    f.gos(&api, &["v", "change", "done", &key_api]);
    assert_eq!(status(&f), "open");
    f.verified();
}

/// One proof: `verify` and each write refuse a location of no entry, a second common Git
/// directory of one entry, a default that names no location and a current change whose
/// location is gone.
#[test]
fn verify_and_each_write_refuse_a_bad_location_row() {
    let f = Fixture::new();
    let wt = f.home.join("wt");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../wt"],
    );
    f.start(&f.web, &f.task, Some(&wt));
    let location = location_of(&f.list(), &wt);
    let backup = f.home.join("good");
    std::fs::copy(&f.repo, &backup).unwrap();
    let repo = f.repo.to_str().unwrap();
    for (sql, words) in [
        (
            format!(
                "UPDATE g_source_location SET registry_id='{}' WHERE location_id='{location}'",
                "k".repeat(32)
            ),
            "g_source_location",
        ),
        (
            format!(
                "UPDATE g_source_location SET common_dir_hex='2f78' WHERE location_id='{location}'"
            ),
            "g_source_location",
        ),
        (
            "UPDATE g_git_checkout SET path='/elsewhere'".to_owned(),
            "g_git_checkout",
        ),
        (
            format!("DELETE FROM g_source_location WHERE location_id='{location}'"),
            "g_current_change",
        ),
    ] {
        std::fs::copy(&backup, &f.repo).unwrap();
        edit(&f.repo, &sql);
        let (code, said) = f.refused(&f.web, &["i", "task", "create", "another", "-d", "d"]);
        assert_eq!(code, Some(74), "{sql}: {said}");
        assert!(said.contains(words), "{sql}: {said}");
        let (code, said) = f.refused(&f.web, &["v", "verify", "--repository", repo]);
        assert_ne!(code, Some(0), "{sql}: {said}");
    }
}

/// A backup holds the locations, and a restore brings back the locations and the current
/// changes of the backup. A location that the backup lacks is gone after the restore, and
/// `locate` adds it again.
#[test]
fn a_restore_brings_back_the_locations_of_the_backup() {
    let f = Fixture::new();
    let backup = f.home.join("backup");
    let repo = f.repo.to_str().unwrap();
    f.gos(
        &f.web,
        &[
            "v",
            "backup",
            "--repository",
            repo,
            backup.to_str().unwrap(),
        ],
    );
    let wt = f.home.join("wt");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "side", "../wt"],
    );
    f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../wt"],
    );
    f.start(&f.web, &f.task, Some(&wt));
    assert_eq!(f.list().lines().count(), 3);
    f.gos(
        &f.web,
        &[
            "v",
            "backup",
            "--repository",
            repo,
            "--restore",
            backup.to_str().unwrap(),
        ],
    );
    let list = f.list();
    assert_eq!(list.lines().count(), 2, "{list}");
    assert!(!list.contains(wt.to_str().unwrap()), "{list}");
    assert!(
        query(
            &f.repo,
            "SELECT location_id FROM g_current_change WHERE location_id NOT LIKE 'checkout:%'"
        )
        .is_empty()
    );
    f.verified();
    let located = f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../wt"],
    );
    assert!(located.starts_with("added the location "), "{located}");
}

/// A Git worktree of an entry that is no location, nested in a location or in a native
/// working copy, is refused: neither the outer location nor the native history is its
/// source, so no change and no bind lands on the wrong source.
#[test]
fn a_forgotten_worktree_nested_in_a_source_is_refused() {
    let f = Fixture::new();
    // A linked worktree in the folder of `web`, located and then forgotten.
    let inner = f.web.join("inner");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "inner", "inner"],
    );
    f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "inner"],
    );
    f.gos(
        &f.web,
        &["v", "change", "hooks", "install", "--hook", "post-commit"],
    );
    f.gos(
        &f.web,
        &["v", "source", "forget", &f.entry, "--path", "inner"],
    );
    let (status, said) = f.refused(
        &inner,
        &["v", "change", "start", &format!("task:{}", f.task)],
    );
    assert_eq!(status, Some(78), "{said}");
    assert!(
        said.contains(&format!(
            "is in the Git worktree at {}, which is no location; it is a worktree of the registry entry {} (web)",
            inner.display(),
            f.entry
        )),
        "{said}"
    );
    // The hook of a commit there fails, so the commit stays unbound.
    let (commit_id, said) = commit(&f.home, &inner, "unbound");
    assert!(said.contains("gossil: change bind --head failed"), "{said}");
    let (_, shown) = f.refused(
        &f.web,
        &["v", "change", "show", "--at", &format!("git:{commit_id}")],
    );
    assert!(shown.contains("no point names"), "{shown}");
    // A Git repository in a native working copy, registered and then forgotten.
    let wc = f.home.join("wc");
    std::fs::create_dir(&wc).unwrap();
    f.open(&wc, "wc");
    f.gos(&wc, &["i", "init"]);
    let proj = wc.join("proj");
    git_repository(&f.home, &proj, "proj");
    let added = f.gos(
        &wc,
        &["v", "source", "add", "--backend", "git", "--path", "proj"],
    );
    let entry = added.lines().next().unwrap().to_owned();
    f.gos(&wc, &["v", "source", "forget", &entry, "--path", "proj"]);
    let (status, said) = f.refused(
        &proj,
        &["v", "change", "start", &format!("task:{}", f.task)],
    );
    assert_eq!(status, Some(78), "{said}");
    assert!(said.contains("which is no location"), "{said}");
    assert!(
        said.contains(&format!("gos v source locate {entry} --path")),
        "{said}"
    );
    // The native working copy outside the Git repository keeps the native history.
    let started = f.gos(&wc, &["v", "change", "start", &format!("task:{}", f.task)]);
    assert!(started.contains("source native"), "{started}");
    f.verified();
}

/// `hooks install` names each other location that no working copy holds, because the hook
/// runs there too, and `locate` and `forget` refuse a SQLite file that does not open.
#[test]
fn hooks_install_names_a_location_with_no_working_copy() {
    let f = Fixture::new();
    let bare = f.home.join("bare");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "bare", "../bare"],
    );
    f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../bare"],
    );
    let location = location_of(&f.list(), &bare);
    let installed = f.gos(
        &f.web,
        &["v", "change", "hooks", "install", "--hook", "post-commit"],
    );
    assert!(
        installed.contains(&format!(
            "note: the hook also runs in the worktree {} of the location {location}, where no working copy of this repository is",
            bare.display()
        )),
        "{installed}"
    );
    // With the hook in place, locate of a worktree that no working copy holds says that
    // the hook fails there.
    let late = f.home.join("late");
    git(
        &f.home,
        &f.web,
        &["worktree", "add", "-q", "-b", "late", "../late"],
    );
    let located = f.gos(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../late"],
    );
    assert!(
        located.contains(&format!(
            "note: the post-commit hook at {} runs gos v change bind --head in each worktree of this Git repository, and no working copy of this repository holds {}",
            f.web.join(".git/hooks/post-commit").display(),
            late.display()
        )),
        "{located}"
    );
    // A root that is not UTF-8 cannot be the default, so locate --default refuses it.
    let odd = f.web.join(std::ffi::OsStr::from_bytes(b"odd\xff"));
    let made = Command::new("git")
        .args(["-c", "gc.auto=0", "worktree", "add", "-q", "-b", "odd"])
        .arg(&odd)
        .current_dir(&f.web)
        .env("HOME", &f.home)
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(
            ["GIT", "CONFIG", "GLOBAL"].join("_"),
            f.home.join("gitconfig"),
        )
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let before = std::fs::read(&f.repo).unwrap();
    let (status, said) = f.refused(
        &odd,
        &[
            "v",
            "source",
            "locate",
            &f.entry,
            "--path",
            ".",
            "--default",
        ],
    );
    assert_eq!(status, Some(78), "{said}");
    assert!(
        said.contains("is not UTF-8, so it cannot be the default location"),
        "{said}"
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    f.verified();
    // A SQLite file whose catalog differs does not open, so neither command writes.
    edit(&f.repo, "DROP TABLE g_current_change");
    let (status, said) = f.refused(
        &f.web,
        &["v", "source", "locate", &f.entry, "--path", "../bare"],
    );
    assert_eq!(status, Some(74), "{said}");
    assert!(
        said.contains("missing required repository catalog object"),
        "{said}"
    );
    let (status, said) = f.refused(
        &f.web,
        &["v", "source", "forget", &f.entry, "--path", "../bare"],
    );
    assert_eq!(status, Some(74), "{said}");
    assert!(
        said.contains("missing required repository catalog object"),
        "{said}"
    );
}
