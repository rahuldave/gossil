//! Check `gos i task list --branch NAME` (CBR-T27 of the compartment branches amendment)
//! through the real binary.
//!
//! The option keeps the tasks that have a commit on the branch NAME of the code: a live
//! point of a change names the task and a check-in of the code on NAME. The command reads
//! one snapshot, takes no write lock and writes no row.
//!
//! ## Recommendations
//! Keep each case on its own fixture, so that a read can compare every byte of the SQLite
//! file.
use libsql::Value;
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

/// Run `gos` in `cwd` and require success.
fn gos_in(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = run_in(home, cwd, args);
    assert!(
        output.status.success(),
        "{args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Run a Git command in `cwd` with a fixed identity and no user configuration.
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
        .env("GIT_COMMITTER_NAME", "Fixture Committer")
        .env("GIT_COMMITTER_EMAIL", "committer@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Read one text value of the SQLite file with `sqlite3`.
fn sql(repo: &Path, statement: &str) -> String {
    let output = Command::new("sqlite3")
        .arg(repo)
        .arg(statement)
        .output()
        .unwrap();
    assert!(output.status.success(), "{statement}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Give the value of a line of a command output that starts with a prefix.
fn after(output: &str, prefix: &str) -> String {
    output
        .lines()
        .find_map(|line| line.strip_prefix(prefix))
        .unwrap_or_else(|| panic!("{prefix}: {output}"))
        .trim()
        .to_owned()
}

/// The scratch repository of one test: the working copy `work`, the task U with a commit on
/// `trunk`, and the task T with a commit on the private branch `B`, each through the change
/// that the commit had current.
struct Fixture {
    /// The scratch folder, removed on drop.
    _temp: tempfile::TempDir,
    /// The canonical home.
    home: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
    /// The root of the working copy.
    root: PathBuf,
    /// The full Gest ID of the task T.
    t: String,
    /// The full Gest ID of the task U.
    u: String,
    /// The key of the change of U.
    u_change: String,
    /// The check-in of the code on `trunk` that U's commit wrote.
    a1: String,
    /// The first check-in of `B`, which T's commit wrote.
    b1: String,
}

impl Fixture {
    /// Make the fixture.
    fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("gossil-task-branch-")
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
        let t = after(
            &gos_in(&home, &root, &["i", "task", "create", "T", "-d", "t", "-j"]),
            "  \"id\": \"",
        )
        .trim_end_matches("\",")
        .to_owned();
        let u = after(
            &gos_in(&home, &root, &["i", "task", "create", "U", "-d", "u", "-j"]),
            "  \"id\": \"",
        )
        .trim_end_matches("\",")
        .to_owned();
        let started = gos_in(
            &home,
            &root,
            &["v", "change", "start", &format!("task:{u}")],
        );
        let u_change = after(&started, "current change: ");
        std::fs::write(root.join("a.txt"), "a\n").unwrap();
        gos_in(&home, &root, &["v", "add", "--path", "a.txt"]);
        let a1 = after(
            &gos_in(&home, &root, &["v", "commit", "-m", "A1"]),
            "Recorded shared check-in: ",
        );
        gos_in(
            &home,
            &root,
            &["v", "change", "start", &format!("task:{t}")],
        );
        std::fs::write(root.join("a.txt"), "b\n").unwrap();
        let b1 = after(
            &gos_in(&home, &root, &["v", "commit", "--branch", "B", "-m", "B1"]),
            "Recorded private check-in: ",
        );
        Self {
            _temp: temp,
            home,
            repo,
            root,
            t,
            u,
            u_change,
            a1,
            b1,
        }
    }

    /// Run `gos` at the root and require success.
    fn gos(&self, args: &[&str]) -> String {
        gos_in(&self.home, &self.root, args)
    }

    /// Run `gos i task list` with more arguments, and require that it writes no byte.
    /// # Returns
    /// The exit status, standard output and standard error.
    fn list(&self, args: &[&str]) -> (Option<i32>, String, String) {
        let before = std::fs::read(&self.repo).unwrap();
        let mut words = vec!["i", "task", "list"];
        words.extend_from_slice(args);
        let output = run_in(&self.home, &self.root, &words);
        assert_eq!(std::fs::read(&self.repo).unwrap(), before, "{args:?}");
        (
            output.status.code(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Give the full Gest IDs that the JSON of `task list` prints, in order.
    fn json_ids(&self, args: &[&str]) -> Vec<String> {
        let mut words = vec!["--json"];
        words.extend_from_slice(args);
        let (status, out, err) = self.list(&words);
        assert_eq!(status, Some(0), "{args:?}: {err}");
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        parsed
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["id"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Give the short IDs that the text of `task list` prints, in order.
    fn text_ids(&self, args: &[&str]) -> Vec<String> {
        let (status, out, err) = self.list(args);
        assert_eq!(status, Some(0), "{args:?}: {err}");
        out.lines()
            .map(|line| line.split(' ').next().unwrap().to_owned())
            .collect()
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

/// CBR-T27. T has a commit on `B` and U one on `trunk`. `--branch B` lists T and not U, in
/// text and in JSON, and `--branch trunk` lists U and not T, because the check-in before the
/// start of `B` is on `trunk`. Each read answers while another connection holds the write
/// lock with a change that it has not committed, and writes no byte. `--branch nosuch`
/// exits 1 and names `gos v branch list -a`.
#[test]
fn the_list_keeps_the_tasks_with_a_commit_on_the_branch() {
    let f = Fixture::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let database = runtime
        .block_on(libsql::Builder::new_local(&f.repo).build())
        .unwrap();
    let holder = database.connect().unwrap();
    runtime
        .block_on(holder.execute_batch("BEGIN IMMEDIATE; DELETE FROM g_change_point"))
        .unwrap();
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    assert_eq!(f.text_ids(&["--branch=B"]), vec![f.t[..8].to_owned()]);
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    assert_eq!(
        f.text_ids(&["--branch", "trunk"]),
        vec![f.u[..8].to_owned()]
    );
    let (status, out, err) = f.list(&["--branch", "nosuch"]);
    assert_eq!(status, Some(1), "{err}");
    assert_eq!(out, "");
    assert_eq!(
        err,
        "gossil: no branch of the code is named nosuch; gos v branch list -a lists the branches\n"
    );
    let left = runtime.block_on(async {
        let mut rows = holder
            .query("SELECT count(*) FROM g_change_point", ())
            .await
            .unwrap();
        rows.next().await.unwrap().unwrap().get_value(0).unwrap()
    });
    assert_eq!(left, Value::Integer(0));
    runtime.block_on(holder.execute_batch("ROLLBACK")).unwrap();
    // Without the option the list keeps both tasks.
    assert_eq!(f.json_ids(&[]).len(), 2);
    f.verify();
}

/// A plain name takes both scopes, `private:NAME` only private check-ins and `shared:NAME`
/// only public ones. A name that no branch of the code holds in the scope, an empty name and
/// the name of a branch of a compartment exit 1. Another prefix exits 69.
#[test]
fn the_name_takes_the_scope_prefixes() {
    let f = Fixture::new();
    assert_eq!(f.json_ids(&["--branch", "private:B"]), vec![f.t.clone()]);
    assert_eq!(f.json_ids(&["--branch", "shared:trunk"]), vec![f.u.clone()]);
    for (name, words) in [
        ("shared:B", "no branch of the code is named shared:B;"),
        (
            "private:trunk",
            "no branch of the code is named private:trunk;",
        ),
        (
            "",
            "a branch or tag name has 1 to 255 bytes, and this one is empty",
        ),
    ] {
        let (status, out, err) = f.list(&["--branch", name]);
        assert_eq!((status, out.as_str()), (Some(1), ""), "{name}: {err}");
        assert!(
            err.starts_with(&format!("gossil: {words}")),
            "{name}: {err}"
        );
    }
    let (status, _, err) = f.list(&["--branch", "bad:B"]);
    assert_eq!(status, Some(69), "{err}");
    assert!(err.contains("the prefix bad: is not supported"), "{err}");
    // A commit of notes on `B` writes a C on a branch of the compartment, which no code
    // check-in holds. The task W has no commit before it.
    let w = after(
        &f.gos(&["i", "task", "create", "W", "-d", "w", "-j"]),
        "  \"id\": \"",
    )
    .trim_end_matches("\",")
    .to_owned();
    f.gos(&["v", "change", "start", &format!("task:{w}")]);
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    f.gos(&["v", "compartment", "new", "notes", "--path", "notes/*"]);
    std::fs::create_dir(f.root.join("notes")).unwrap();
    std::fs::write(f.root.join("notes/plan.md"), "plan\n").unwrap();
    f.gos(&["v", "add", "--path", "notes/plan.md"]);
    f.gos(&["v", "commit", "-m", "plan"]);
    let branch = sql(
        &f.repo,
        "SELECT DISTINCT x.value FROM tagxref x JOIN tag t ON t.tagid=x.tagid AND t.tagname='branch' WHERE x.value GLOB 'gossil-compartment/*'",
    );
    assert!(branch.ends_with("/B"), "{branch}");
    let (status, _, err) = f.list(&["--branch", &branch]);
    assert_eq!(status, Some(1), "{err}");
    // The point of the commit of notes alone names the head B1, so W is on `B` now.
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![w, f.t.clone()]);
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    f.verify();
}

/// A point by hand that names a check-in of the code counts, and its withdrawal drops it. A
/// done mark of a change keeps its points.
#[test]
fn a_withdrawn_point_drops_out_and_a_done_change_stays() {
    let f = Fixture::new();
    let linked = f.gos(&[
        "v",
        "change",
        "link",
        &f.u_change,
        "--checkin",
        &f.b1,
        "--task",
        &f.u,
    ]);
    let point = after(&linked, "point:");
    // `--branch` keeps the order of the plain list: U, the newer task, first.
    let all = f.json_ids(&[]);
    assert_eq!(all, vec![f.u.clone(), f.t.clone()]);
    assert_eq!(f.json_ids(&["--branch", "B"]), all);
    assert_eq!(
        f.text_ids(&["--branch", "B"]),
        vec![f.u[..8].to_owned(), f.t[..8].to_owned()]
    );
    f.gos(&["v", "change", "unlink", &format!("point:{point}")]);
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    f.gos(&["v", "change", "done", &f.u_change]);
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    // A branch with no task of a live point lists nothing and exits 0.
    f.gos(&["v", "branch", "new", "E", &f.a1]);
    assert_eq!(
        f.list(&["--branch", "E"]),
        (Some(0), String::new(), String::new())
    );
    f.verify();
}

/// A point by hand that names a native version of a check-in of the code, and no check-in,
/// counts by the check-in of that version. A version of a check-in of `trunk` puts T on
/// `trunk`, and a withdrawal of the point drops it again.
#[test]
fn a_point_of_a_native_version_counts_by_its_check_in() {
    let f = Fixture::new();
    // The commit of U wrote the native version of A1 on the change of U. A point by hand
    // of that change may name it, with the task T and no check-in.
    let linked = f.gos(&[
        "v",
        "change",
        "link",
        &f.u_change,
        "--version",
        &f.a1,
        "--task",
        &f.t,
    ]);
    let point = after(&linked, "point:");
    let members = sql(
        &f.repo,
        &format!(
            "SELECT group_concat(member_kind,',') FROM (SELECT member_kind FROM g_change_point WHERE payload_hash GLOB '{point}*' ORDER BY 1)"
        ),
    );
    assert_eq!(members, "state,version");
    assert_eq!(
        f.json_ids(&["--branch", "trunk"]),
        vec![f.u.clone(), f.t.clone()]
    );
    assert_eq!(f.json_ids(&["--branch", "shared:trunk"]).len(), 2);
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    f.gos(&["v", "change", "unlink", &format!("point:{point}")]);
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    // A point with the version of A1 and the check-in B1 of the code counts by B1 alone,
    // the code member that `point:PREFIX` takes.
    f.gos(&[
        "v",
        "change",
        "link",
        &f.u_change,
        "--version",
        &f.a1,
        "--checkin",
        &f.b1,
        "--task",
        &f.t,
    ]);
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    f.verify();
}

/// A point with a native version and only a check-in C of a declared compartment counts by
/// the check-in of the version, because a C is no check-in of the code: T is then on
/// `trunk`, and the branch of the C is no branch of the code.
#[test]
fn a_native_version_beside_a_check_in_c_counts_by_its_check_in() {
    let f = Fixture::new();
    std::fs::create_dir_all(f.root.join(".agents")).unwrap();
    std::fs::write(f.root.join(".agents/n.md"), "n\n").unwrap();
    f.gos(&["v", "add", "--path", ".agents/n.md"]);
    f.gos(&["v", "commit", "-m", "notes"]);
    let c = sql(
        &f.repo,
        "SELECT s.head FROM g_checkout_compartment s JOIN g_compartment g ON g.compartment_id=s.compartment_id WHERE s.checkout_id='work' AND g.name='agent'",
    );
    let c_branch = sql(
        &f.repo,
        &format!(
            "SELECT x.value FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE b.uuid='{c}' AND x.tagtype>0 AND x.tagid=(SELECT tagid FROM tag WHERE tagname='branch')"
        ),
    );
    assert!(c_branch.starts_with("gossil-compartment/"), "{c_branch}");
    assert_eq!(f.json_ids(&["--branch", "trunk"]), vec![f.u.clone()]);
    f.gos(&[
        "v",
        "change",
        "link",
        &f.u_change,
        "--version",
        &f.a1,
        "--checkin",
        &format!("agent:{c}"),
        "--task",
        &f.t,
    ]);
    assert_eq!(
        f.json_ids(&["--branch", "trunk"]),
        vec![f.u.clone(), f.t.clone()]
    );
    let (status, _, stderr) = f.list(&["--branch", &c_branch]);
    assert_eq!(status, Some(1), "{stderr}");
    f.verify();
}

/// A point that names only the native version of the private check-in B1 counts for
/// `private:B` and for `B`, and `shared:B` names no branch of the code.
#[test]
fn a_native_version_of_a_private_check_in_counts_in_the_private_scope() {
    let f = Fixture::new();
    f.gos(&[
        "v",
        "change",
        "link",
        &format!("task:{}", f.t),
        "--version",
        &f.b1,
        "--task",
        &f.u,
    ]);
    assert_eq!(
        f.json_ids(&["--branch", "private:B"]),
        vec![f.u.clone(), f.t.clone()]
    );
    assert_eq!(f.json_ids(&["--branch", "B"]).len(), 2);
    let (status, _, stderr) = f.list(&["--branch", "shared:B"]);
    assert_eq!(status, Some(1), "{stderr}");
    assert!(
        stderr.contains("no branch of the code is named shared:B"),
        "{stderr}"
    );
    f.verify();
}

/// `--branch` keeps the rules of `--all` and `--status`: a done task with a commit on the
/// branch shows only with `--all`.
#[test]
fn the_branch_keeps_the_other_options() {
    let f = Fixture::new();
    let v = after(
        &f.gos(&["i", "task", "create", "V", "-d", "v", "-s", "done", "-j"]),
        "  \"id\": \"",
    )
    .trim_end_matches("\",")
    .to_owned();
    f.gos(&["v", "change", "start", &format!("task:{v}")]);
    std::fs::write(f.root.join("a.txt"), "c\n").unwrap();
    f.gos(&["v", "commit", "-m", "B2"]);
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    assert_eq!(f.json_ids(&["-a", "--branch", "B"]).len(), 2);
    assert_eq!(f.json_ids(&["--branch", "B", "-as", "done"]), vec![v]);
    assert_eq!(
        f.json_ids(&["--branch", "trunk", "-s", "done", "-a"]),
        Vec::<String>::new()
    );
    f.verify();
}

/// Beside Git, a point of `change bind` names a Git commit, which is on no branch of the
/// code, so no `--branch` lists its task.
#[test]
fn a_git_commit_is_on_no_branch_of_the_code() {
    let temp = tempfile::Builder::new()
        .prefix("gossil-task-branch-git-")
        .tempdir()
        .unwrap();
    let home = temp.path().canonicalize().unwrap();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo").to_str().unwrap().to_owned();
    gos_in(&home, &root, &["v", "init", &repo]);
    gos_in(
        &home,
        &root,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "work",
            "--root",
            ".",
        ],
    );
    gos_in(&home, &root, &["i", "init"]);
    gos_in(&home, &root, &["i", "task", "create", "G", "-d", "g"]);
    let list = gos_in(&home, &root, &["i", "task", "list", "--json"]);
    let parsed: serde_json::Value = serde_json::from_str(&list).unwrap();
    let task = parsed[0]["id"].as_str().unwrap().to_owned();
    let web = home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&home, &web, &["init", "-q", "-b", "trunk"]);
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
    gos_in(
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
    let oid = git(&home, &web, &["rev-parse", "HEAD"]).trim().to_owned();
    gos_in(
        &home,
        &root,
        &[
            "v",
            "change",
            "bind",
            &format!("--commit={oid}"),
            &format!("--path={web_text}"),
        ],
    );
    let at = gos_in(
        &home,
        &root,
        &["v", "change", "show", "--at", &format!("task:{task}")],
    );
    assert!(at.contains(&format!("version git {oid}")), "{at}");
    let listed = gos_in(&home, &root, &["i", "task", "list", "--branch", "trunk"]);
    assert_eq!(listed, "");
    gos_in(&home, &home, &["v", "verify", "--repository", &repo]);
}

/// A name over 255 bytes and a name that only a tag holds exit 1. A closed branch still
/// counts, and the help of `task list` names the option.
#[test]
fn a_long_name_and_a_tag_exit_1_and_a_closed_branch_counts() {
    let f = Fixture::new();
    let long = "b".repeat(256);
    let (status, out, err) = f.list(&["--branch", &long]);
    assert_eq!((status, out.as_str()), (Some(1), ""), "{err}");
    assert_eq!(
        err,
        "gossil: a branch or tag name has 1 to 255 bytes, and this one has 256\n"
    );
    f.gos(&["v", "tag", "add", "rel", &f.a1]);
    let (status, out, err) = f.list(&["--branch", "rel"]);
    assert_eq!((status, out.as_str()), (Some(1), ""), "{err}");
    assert_eq!(
        err,
        "gossil: no branch of the code is named rel; gos v branch list -a lists the branches\n"
    );
    f.gos(&["v", "update", "trunk"]);
    f.gos(&["v", "branch", "close", "B"]);
    let branches = f.gos(&["v", "branch", "list", "-c"]);
    assert!(branches.contains("B"), "{branches}");
    assert_eq!(f.json_ids(&["--branch", "B"]), vec![f.t.clone()]);
    let help = f.gos(&["i", "task", "list", "--help"]);
    assert!(
        help.contains("  --branch <NAME>        Only tasks with a commit on this branch"),
        "{help}"
    );
    f.verify();
}

/// The checks of each command refuse a SQLite file that holds the config row
/// `gossil-agentic-glob`, and `--branch` gives that refusal with status 74. The name is
/// checked before the SQLite file is opened, so a bad prefix still exits 69 and an empty
/// name 1.
#[test]
fn the_name_is_checked_before_a_refused_sqlite_file() {
    let f = Fixture::new();
    sql(
        &f.repo,
        "INSERT INTO config(name,value,mtime) VALUES('gossil-agentic-glob','x',0)",
    );
    let (status, out, err) = f.list(&["--branch", "B"]);
    assert_eq!((status, out.as_str()), (Some(74), ""), "{err}");
    assert!(err.contains("the config row gossil-agentic-glob"), "{err}");
    let (status, _, err) = f.list(&["--branch", "bad:B"]);
    assert_eq!(status, Some(69), "{err}");
    let (status, _, err) = f.list(&["--branch", ""]);
    assert_eq!(status, Some(1), "{err}");
    assert!(err.contains("this one is empty"), "{err}");
    // Outside a working copy the name comes first too; a good name gets the 78 of the open.
    for (name, code) in [("bad:B", 69), ("", 1), ("B", 78)] {
        let output = run_in(&f.home, &f.home, &["i", "task", "list", "--branch", name]);
        assert_eq!(output.status.code(), Some(code), "{name:?}");
    }
}

/// Run the pinned Fossil of `GOSSIL_FOSSIL_REFERENCE` in `cwd` and require success.
fn fossil(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let binary =
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
    let output = Command::new("jlog")
        .arg("run")
        .arg(binary)
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("FOSSIL_HOME", home)
        .env("USER", "tester")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "fossil {args:?}: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Stock Fossil writes, in a clone that it pushes back, a check-in on `trunk`, a fork of
/// `trunk` and a public branch `B` beside the private `B`. A point by hand that names each
/// of them counts: a stock check-in and a fork of NAME carry the name. A plain `B` takes
/// both scopes, `private:B` only the private check-in and `shared:B` only the public one.
/// `gos v verify` admits the file after each read.
#[test]
#[ignore = "needs the pinned Fossil reference; just tutorial-fossil runs it"]
fn stock_check_ins_a_fork_and_both_scopes_of_one_name_count() {
    let f = Fixture::new();
    let repo = f.repo.to_str().unwrap().to_owned();
    let team = f.home.join("team.fossil");
    let team_text = team.to_str().unwrap().to_owned();
    fossil(&f.home, &f.home, &["clone", &repo, &team_text]);
    fossil(
        &f.home,
        &f.home,
        &["branch", "new", "B", "trunk", "-R", &team_text],
    );
    let stock = f.home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    fossil(&f.home, &stock, &["open", &team_text, "trunk"]);
    std::fs::write(stock.join("a.txt"), "a stock check-in\n").unwrap();
    fossil(&f.home, &stock, &["commit", "-m", "A2"]);
    fossil(&f.home, &stock, &["update", &f.a1]);
    std::fs::write(stock.join("a.txt"), "a fork of trunk\n").unwrap();
    fossil(&f.home, &stock, &["commit", "-m", "A3", "--allow-fork"]);
    fossil(
        &f.home,
        &f.home,
        &["pull", &team_text, "-R", &repo, "--once"],
    );
    let by_comment = |comment: &str| {
        sql(
            &f.repo,
            &format!(
                "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid WHERE e.type='ci' AND e.comment='{comment}'"
            ),
        )
    };
    let a2 = by_comment("A2");
    let a3 = by_comment("A3");
    let shared_b = sql(
        &f.repo,
        "SELECT b.uuid FROM blob b JOIN tagxref x ON x.rid=b.rid AND x.tagtype>0 AND x.tagid=(SELECT tagid FROM tag WHERE tagname='branch') WHERE x.value='B' AND NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid)",
    );
    assert_eq!(
        (a2.len(), a3.len(), shared_b.len()),
        (64, 64, 64),
        "{a2} {a3} {shared_b}"
    );
    // A2 and A3 are two leaves of `trunk`, so A3 is a fork.
    let leaves = sql(
        &f.repo,
        "SELECT count(*) FROM leaf l JOIN tagxref x ON x.rid=l.rid AND x.tagtype>0 AND x.tagid=(SELECT tagid FROM tag WHERE tagname='branch') WHERE x.value='trunk'",
    );
    assert_eq!(leaves, "2");
    f.verify();
    let mut ids = Vec::new();
    for (name, checkin) in [("X", &a2), ("Y", &a3), ("Z", &shared_b)] {
        let id = after(
            &f.gos(&["i", "task", "create", name, "-d", name, "-j"]),
            "  \"id\": \"",
        )
        .trim_end_matches("\",")
        .to_owned();
        f.gos(&[
            "v",
            "change",
            "link",
            &f.u_change,
            "--checkin",
            checkin,
            "--task",
            &id,
        ]);
        ids.push(id);
    }
    let sorted = |mut list: Vec<String>| {
        list.sort();
        list
    };
    let on = |name: &str| sorted(f.json_ids(&["--branch", name]));
    assert_eq!(
        on("trunk"),
        sorted(vec![f.u.clone(), ids[0].clone(), ids[1].clone()])
    );
    assert_eq!(on("B"), sorted(vec![f.t.clone(), ids[2].clone()]));
    assert_eq!(on("private:B"), vec![f.t.clone()]);
    assert_eq!(on("shared:B"), vec![ids[2].clone()]);
    f.verify();
}
