//! Check `gos v commit --change CHANGE|task:ID`, and the point that a commit with a current
//! change writes (COMP-T17), through the real binary.
//!
//! The commit writes its check-ins, the native version of its code check-in and the point
//! in one transaction. A version name `point:PREFIX` then reads the code of the point in
//! `cat`, `diff`, `update` and `checkout`.
//!
//! ## Recommendations
//! Keep each case on its own fixture, so that a refusal can compare every byte of the
//! SQLite file.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Run `gos` in `cwd` with a scratch home.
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

/// Run a Git command in `cwd` with a fixed identity and no user configuration.
fn git(home: &Path, cwd: &Path, args: &[&str]) {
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
        .env("GIT_COMMITTER_NAME", "Fixture Committer")
        .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The scratch repository of one test: a working copy `work` at `root`, one task, and the
/// native change of the task as the current change of `work`.
struct Fixture {
    /// The scratch folder, removed on drop.
    _temp: tempfile::TempDir,
    /// The canonical home.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The root of the working copy.
    root: PathBuf,
    /// The full Gest ID of the task.
    task: String,
    /// The key of the native change of the task.
    key: String,
}

impl Fixture {
    /// Make the fixture. With `start`, the change of the task is the current change, else a
    /// change with no task, which `change new` makes current.
    fn new(start: bool) -> Self {
        let temp = tempfile::Builder::new()
            .prefix("gossil-commit-change-")
            .tempdir()
            .unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo");
        let mut fixture = Self {
            _temp: temp,
            home,
            repo,
            root,
            task: String::new(),
            key: String::new(),
        };
        let repo_text = fixture.repo.to_str().unwrap().to_owned();
        fixture.gos(&["v", "init", &repo_text]);
        fixture.gos(&[
            "v",
            "open",
            "--repository",
            &repo_text,
            "--checkout",
            "work",
            "--root",
            ".",
        ]);
        fixture.gos(&["i", "init"]);
        fixture.gos(&["i", "task", "create", "parser", "-d", "body"]);
        let list = fixture.gos(&["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        fixture.task = parsed[0]["id"].as_str().unwrap().to_owned();
        let made = if start {
            fixture.gos(&["v", "change", "start", &format!("task:{}", fixture.task)])
        } else {
            fixture.gos(&["v", "change", "new", "--title", "spare"])
        };
        fixture.key = made
            .lines()
            .find_map(|line| line.strip_prefix("current change: ").map(str::to_owned))
            .unwrap_or_else(|| panic!("a change key: {made}"));
        fixture
    }

    /// Run `gos` at the root and require success.
    fn gos(&self, args: &[&str]) -> String {
        let output = run_in(&self.home, &self.root, args);
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Run `gos` at the root and require a failure, with every byte of the SQLite file kept.
    fn refused(&self, args: &[&str]) -> (Option<i32>, String) {
        let before = std::fs::read(&self.repo).unwrap();
        let output = run_in(&self.home, &self.root, args);
        assert!(!output.status.success(), "{args:?} passed");
        assert_eq!(std::fs::read(&self.repo).unwrap(), before, "{args:?}");
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }

    /// Write a working file, with its folders.
    fn write(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    /// Read a working file.
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root.join(path)).unwrap()
    }

    /// Run the full proof.
    fn verify(&self) {
        let repo = self.repo.to_str().unwrap();
        let output = run_in(
            &self.home,
            &self.home,
            &["v", "verify", "--repository", repo],
        );
        assert!(
            output.status.success(),
            "verify: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Count the rows of a table of the SQLite file.
    fn count(&self, table: &str) -> usize {
        let output = Command::new("sqlite3")
            .arg(&self.repo)
            .arg(format!("SELECT count(*) FROM {table}"))
            .output()
            .unwrap();
        String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }
}

/// Give the address of the point that a commit wrote, from its output.
fn address(output: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix("Wrote "))
        .and_then(|rest| rest.split(' ').next())
        .unwrap_or_else(|| panic!("a point: {output}"))
        .to_owned()
}

/// Give the hash of the check-in that a commit recorded, from its output.
fn recorded(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("{prefix}: {output}"))
        .trim()
        .to_owned()
}

/// A commit of a working copy with a current change writes the native version of its code
/// check-in and a private point that names the version, the check-in and the task (open
/// question i, COMP-T17). `change show` and `show --at checkin:HASH` read the point, a
/// `git:` prefix of the hash finds no point, and the full proof admits it.
#[test]
fn a_commit_with_a_current_change_writes_its_point() {
    let f = Fixture::new(true);
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let output = f.gos(&["v", "commit", "-m", "one"]);
    let hash = recorded(&output, "Recorded shared check-in: ");
    let point = address(&output);
    assert!(
        output.contains(&format!(
            "Wrote {point} of the change {}, private:\n  version native {hash}\n  checkin main {hash}\n  task {}\n",
            f.key, f.task
        )),
        "{output}"
    );
    let shown = f.gos(&["v", "change", "show", &f.key]);
    assert!(
        shown.contains(&format!("versions:\n  native {hash}\n")),
        "{shown}"
    );
    assert!(shown.contains(&format!("  {point}\n")), "{shown}");
    let at = f.gos(&["v", "change", "show", "--at", &format!("checkin:{hash}")]);
    assert!(at.contains(&format!("{point} change {}", f.key)), "{at}");
    let (code, error) = f.refused(&[
        "v",
        "change",
        "show",
        "--at",
        &format!("git:{}", &hash[..12]),
    ]);
    assert_eq!(code, Some(78), "{error}");
    assert!(error.contains("no point names git:"), "{error}");
    f.verify();
    // The version, the point and their carriers are private; the check-in is public.
    assert_eq!(f.count("g_change_commit WHERE backend='native'"), 1);
}

/// `--change KEY`, a prefix of the key, `--change=KEY` and `--change task:ID` name the
/// change of a commit of a working copy with no current change. A change with a done mark
/// is taken by its key, and `task:ID` names no done change.
#[test]
fn change_names_the_change_of_a_commit() {
    let f = Fixture::new(false);
    // The done mark ends the current change of the working copy.
    f.gos(&["v", "change", "done", &f.key]);
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    // With no current change and no option, the commit writes no point.
    let output = f.gos(&["v", "commit", "-m", "one"]);
    assert!(!output.contains("Wrote point:"), "{output}");
    for (n, name) in [f.key.clone(), f.key[..8].to_owned()].iter().enumerate() {
        f.write("a.txt", &format!("{n}\n"));
        let output = f.gos(&["v", "commit", "-m", "more", "--change", name]);
        assert!(
            output.contains(&format!("of the change {}", f.key)),
            "{output}"
        );
    }
    f.write("a.txt", "eq\n");
    let output = f.gos(&["v", "commit", "-m", "eq", &format!("--change={}", f.key)]);
    assert!(
        output.contains(&format!("of the change {}", f.key)),
        "{output}"
    );
    // The change of the task, started in another step, is its live change.
    let started = f.gos(&["v", "change", "start", &format!("task:{}", f.task)]);
    let live = recorded(&started, "current change: ");
    f.write("a.txt", "task\n");
    let output = f.gos(&[
        "v",
        "commit",
        "-m",
        "task",
        "--change",
        &format!("task:{}", &f.task[..8]),
    ]);
    assert!(
        output.contains(&format!("of the change {live}")),
        "{output}"
    );
    assert!(output.contains(&format!("  task {}\n", f.task)), "{output}");
    // Done, the change is taken by its key and not through its task.
    f.gos(&["v", "change", "done", &live]);
    f.write("a.txt", "done\n");
    let (code, error) = f.refused(&[
        "v",
        "commit",
        "-m",
        "late",
        "--change",
        &format!("task:{}", f.task),
    ]);
    assert_eq!(code, Some(1), "{error}");
    assert!(error.contains("has no live change"), "{error}");
    let output = f.gos(&["v", "commit", "-m", "late", "--change", &live]);
    assert!(
        output.contains(&format!("of the change {live}")),
        "{output}"
    );
    f.verify();
}

/// Each bad `--change` is refused with status 1 before any write: an empty value, the option
/// twice, a key of no change, and a change whose source is a Git worktree.
#[test]
fn a_bad_change_is_refused_before_any_write() {
    let f = Fixture::new(true);
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let web = f.home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&f.home, &web, &["init", "-q", "-b", "main"]);
    std::fs::write(web.join("w.txt"), "w\n").unwrap();
    git(&f.home, &web, &["add", "w.txt"]);
    git(&f.home, &web, &["commit", "-q", "-m", "one"]);
    let web_text = web.to_str().unwrap().to_owned();
    f.gos(&[
        "v",
        "source",
        "add",
        "--backend",
        "git",
        "--path",
        &web_text,
        "--label",
        "web",
    ]);
    let made = f.gos(&["v", "change", "new", "--title", "web", "--path", &web_text]);
    let git_key = made
        .lines()
        .find_map(|line| line.strip_prefix("made the change "))
        .map(|rest| rest.split([' ', ',']).next().unwrap().to_owned())
        .unwrap_or_else(|| panic!("{made}"));
    // Two changes and two tasks whose keys and IDs share a first letter.
    let mut keys = vec![f.key.clone()];
    let shared_key = loop {
        let made = f.gos(&["v", "change", "new", "--title", "spare"]);
        let key = made
            .lines()
            .find_map(|line| line.strip_prefix("current change: "))
            .unwrap()
            .to_owned();
        if let Some(twin) = keys.iter().find(|other| other[..1] == key[..1]) {
            break twin[..1].to_owned();
        }
        keys.push(key);
    };
    let list = |f: &Fixture| -> Vec<String> {
        let list = f.gos(&["i", "task", "list", "--json"]);
        let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
        parsed
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let shared_task = loop {
        f.gos(&["i", "task", "create", "spare", "-d", "body"]);
        let ids = list(&f);
        if let Some(id) = ids
            .iter()
            .find(|id| ids.iter().filter(|other| other[..1] == id[..1]).count() > 1)
        {
            break format!("task:{}", &id[..1]);
        }
    };
    for (args, expected) in [
        (
            vec!["--change", &shared_key],
            "changes; give one change key",
        ),
        (
            vec!["--change", &shared_task],
            "tasks have an ID that starts with",
        ),
        (vec!["--change", ""], "takes a change key"),
        (vec!["--change", "task:"], "takes a change key"),
        (vec!["--change", &f.key, "--change", &f.key], "--change"),
        (vec!["--change", "zzzzzzzz"], "no change has a key"),
        (vec!["--change", &git_key], "has the source git web"),
        (vec!["--change", "task:zzzzzzzz"], "no task has the ID"),
    ] {
        let mut all = vec!["v", "commit", "-m", "one"];
        all.extend(args.iter().copied());
        let (code, error) = f.refused(&all);
        assert_eq!(code, Some(1), "{args:?}: {error}");
        assert!(error.contains(expected), "{args:?}: {error}");
    }
    f.verify();
}

/// A dry run writes nothing and names what the point would hold. A commit with nothing to
/// record exits 1 and writes no point.
#[test]
fn a_dry_run_and_an_empty_commit_write_no_point() {
    let f = Fixture::new(true);
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let before = std::fs::read(&f.repo).unwrap();
    let output = f.gos(&["v", "commit", "-m", "one", "-n"]);
    assert!(
        output.contains(&format!(
            "Dry run: the commit would write a private point of the change {} that names:\n  version native ",
            f.key
        )),
        "{output}"
    );
    assert_eq!(std::fs::read(&f.repo).unwrap(), before);
    f.gos(&["v", "commit", "-m", "one"]);
    let points = (f.count("g_change_point"), f.count("g_change_record"));
    // A commit with nothing to record may store the new times of the working files, so only
    // the records are compared.
    let output = run_in(&f.home, &f.root, &["v", "commit", "-m", "again"]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        (f.count("g_change_point"), f.count("g_change_record")),
        points
    );
}

/// A commit of the compartments only, by `--compartment NAME` or because only they changed,
/// writes no version. Its point names the check-in of the code that the working copy is at,
/// unless it is the shared root, and the C that the commit wrote. A commit of the code and
/// a compartment names both, and the C of each other compartment that the working copy
/// shows.
#[test]
fn a_commit_of_a_compartment_names_its_c_and_the_code_of_the_working_copy() {
    let f = Fixture::new(true);
    f.write(".agent/notes.md", "n\n");
    f.gos(&["v", "add", "--path", ".agent/notes.md"]);
    let output = f.gos(&["v", "commit", "-m", "notes"]);
    let c = recorded(
        &output,
        "Recorded private check-in of the compartment agent: ",
    );
    assert!(!output.contains("version native"), "{output}");
    assert!(
        output.contains(&format!("  checkin agent {c}\n")),
        "{output}"
    );
    assert!(!output.contains("checkin main"), "{output}");
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let output = f.gos(&["v", "commit", "-m", "code"]);
    let code = recorded(&output, "Recorded shared check-in: ");
    assert!(
        output.contains(&format!("  version native {code}\n")),
        "{output}"
    );
    assert!(
        output.contains(&format!("  checkin agent {c}\n")),
        "{output}"
    );
    f.write(".agent/notes.md", "m\n");
    f.write("a.txt", "b\n");
    let output = f.gos(&["v", "commit", "-m", "notes", "--compartment", "agent"]);
    let c2 = recorded(
        &output,
        "Recorded private check-in of the compartment agent: ",
    );
    assert!(!output.contains("version native"), "{output}");
    assert!(
        output.contains(&format!("  checkin agent {c2}\n  checkin main {code}\n")),
        "{output}"
    );
    f.verify();
}

/// On a private branch, the version names the private check-in W that the commit wrote,
/// and the options of the code branch apply to the code check-in only.
#[test]
fn a_commit_on_a_private_branch_names_its_private_check_in() {
    let f = Fixture::new(true);
    f.write("a.txt", "a\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let output = f.gos(&[
        "v", "commit", "-m", "one", "--branch", "feature", "--tag", "t1",
    ]);
    let hash = recorded(&output, "Recorded private check-in: ");
    assert!(
        output.contains(&format!("  version native {hash}\n")),
        "{output}"
    );
    f.verify();
}

/// A version name `point:PREFIX` of a point that names one check-in of the code reads that
/// code in `cat` and `diff`, with no option and with `--compartment main`, and moves the
/// code in `update` and `checkout` (the fix of the read of a code member). A point that
/// also names a C moves each part. In Gossil alone `checkout --compartment main` exits 69.
#[test]
fn point_prefix_reads_the_code_of_a_commit_point() {
    let f = Fixture::new(true);
    f.write("a.txt", "one\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let first = address(&f.gos(&["v", "commit", "-m", "one"]));
    f.write("a.txt", "two\n");
    f.gos(&["v", "commit", "-m", "two"]);
    for scope in [&[][..], &["--compartment", "main"][..]] {
        let mut cat = vec!["v", "cat", "-r", &first, "--path", "a.txt"];
        cat.extend(scope);
        assert_eq!(f.gos(&cat), "one\n", "{scope:?}");
        let mut diff = vec!["v", "diff", "-r", &first];
        diff.extend(scope);
        let output = f.gos(&diff);
        assert!(output.contains("-one\n+two\n"), "{scope:?}: {output}");
    }
    f.gos(&["v", "update", &first]);
    assert_eq!(f.read("a.txt"), "one\n");
    f.gos(&["v", "update"]);
    assert_eq!(f.read("a.txt"), "two\n");
    f.gos(&["v", "checkout", &first]);
    assert_eq!(f.read("a.txt"), "one\n");
    f.gos(&["v", "update"]);
    // In Gossil alone a move of one part is gone, `main` included.
    let (code, error) = f.refused(&["v", "checkout", "--compartment", "main", &first]);
    assert_eq!(code, Some(69), "{error}");
    assert!(
        error.contains("gos v cat -r VERSION") && error.contains("gos v revert -r VERSION"),
        "{error}"
    );
    assert_eq!(f.read("a.txt"), "two\n");
    assert_eq!(f.read("a.txt"), "two\n");
    // A point of the code and a compartment moves the code to its code member, and the
    // compartment to the C paired with that member, which is the member C of the point.
    f.write(".agent/notes.md", "n\n");
    f.write("a.txt", "three\n");
    f.gos(&["v", "add", "--path", ".agent/notes.md"]);
    let both = address(&f.gos(&["v", "commit", "-m", "three"]));
    f.gos(&["v", "update", &first]);
    assert_eq!(f.read("a.txt"), "one\n");
    assert!(!f.root.join(".agent/notes.md").exists());
    f.gos(&["v", "update", &both]);
    assert_eq!(f.read("a.txt"), "three\n");
    assert_eq!(f.read(".agent/notes.md"), "n\n");
    let output = f.gos(&[
        "v",
        "cat",
        "-r",
        &both,
        "--path",
        "a.txt",
        "--compartment",
        "main",
    ]);
    assert_eq!(output, "three\n");
    f.verify();
}

/// A point whose check-in of the code the SQLite file lacks refuses `cat` with the point, and
/// names the check-in.
#[test]
fn a_code_check_in_that_the_sqlite_file_lacks_reads_as_unavailable() {
    let f = Fixture::new(true);
    f.write("a.txt", "one\n");
    f.gos(&["v", "add", "--path", "a.txt"]);
    let output = f.gos(&["v", "commit", "-m", "one", "--branch", "feature"]);
    let first = recorded(&output, "Recorded private check-in: ");
    let point = address(&output);
    f.write("a.txt", "two\n");
    f.gos(&["v", "commit", "-m", "two"]);
    let status = Command::new("sqlite3")
        .arg(&f.repo)
        .arg(format!(
            "UPDATE blob SET size=-1, content=NULL WHERE uuid='{first}'; INSERT INTO phantom SELECT rid FROM blob WHERE uuid='{first}'"
        ))
        .status()
        .unwrap();
    assert!(status.success());
    let (code, error) = f.refused(&["v", "cat", "-r", &point, "--path", "a.txt"]);
    assert_eq!(code, Some(1), "{error}");
    assert!(
        error.contains(&format!(
            "the check-in {first} of the code, which {point} names, is unavailable"
        )),
        "{error}"
    );
}

/// A commit that takes in the check-in C of a compartment that another working copy recorded
/// names that C in its point, not the C that the working copy showed before.
#[test]
fn a_commit_point_names_the_c_that_the_commit_took_in() {
    let f = Fixture::new(true);
    let other = f.home.join("other");
    std::fs::create_dir(&other).unwrap();
    let repo = f.repo.to_str().unwrap().to_owned();
    let open = run_in(
        &f.home,
        &other,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "other",
            "--root",
            ".",
        ],
    );
    assert!(open.status.success(), "{open:?}");
    std::fs::create_dir(other.join(".agents")).unwrap();
    std::fs::write(other.join(".agents/plan.md"), "plan\n").unwrap();
    for args in [
        vec!["v", "add", "--path", ".agents/plan.md"],
        vec!["v", "commit", "-m", "plan"],
    ] {
        let output = run_in(&f.home, &other, &args);
        assert!(output.status.success(), "{args:?}: {output:?}");
        if args[1] == "commit" {
            let text = String::from_utf8(output.stdout).unwrap();
            let tip = recorded(
                &text,
                "Recorded private check-in of the compartment agent: ",
            );
            f.write("a.txt", "a\n");
            f.gos(&["v", "add", "--path", "a.txt"]);
            let committed = f.gos(&["v", "commit", "-m", "code"]);
            assert!(
                committed.contains(&format!("  checkin agent {tip}\n")),
                "{committed}"
            );
            assert_eq!(f.read(".agents/plan.md"), "plan\n");
        }
    }
    f.verify();
}
