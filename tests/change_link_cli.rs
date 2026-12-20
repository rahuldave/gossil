//! Check `gos v change link` and `gos v change unlink` on the real binary (step 9, slice 2
//! of the compartment addressing amendment).
//!
//! Each test makes a scratch repository with the working copy `root`, a bound Gest
//! project with one task, a registered Git worktree `web` and a second working copy at the
//! root of `web`. A commit in `root` writes a check-in of the code, and a commit in `web` a
//! check-in C of the compartment `agent`.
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
            .prefix("gossil-change-link-")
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
            // The open binds a full folder to a used SQLite file, so it writes the guard.
            gos_in(
                &home,
                &web,
                &[
                    "v",
                    "backup",
                    "--repository",
                    &repo_text,
                    "--restore-done",
                    "--yes",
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

impl Fixture {
    /// Run `gos` in `root` and require success.
    fn gos_root(&self, args: &[&str]) -> String {
        gos_in(&self.home, &self.home.join("root"), args)
    }

    /// Commit one more working file of the code in `root`.
    /// # Returns
    /// The hash of the check-in.
    fn code_commit(&self, name: &str) -> String {
        std::fs::write(self.home.join("root").join(name), format!("{name}\n")).unwrap();
        self.gos_root(&["v", "add", "--path", name]);
        self.gos_root(&["v", "commit", "-m", name]);
        sql(
            &self.repo,
            "SELECT head FROM g_checkout WHERE checkout_id='work'",
        )
    }

    /// Commit one working file of the compartment `agent` in `web`.
    /// # Returns
    /// The hash of the check-in C.
    fn agent_commit(&self, path: &str, text: &str) -> String {
        self.write(path, text);
        self.gos(&["v", "add", "--path", path]);
        self.gos(&["v", "commit", "-m", path]);
        self.shown("agent")
    }

    /// Give the bytes of the SQLite file and of its WAL file.
    fn bytes(&self) -> (Vec<u8>, Option<Vec<u8>>) {
        let mut wal = self.repo.clone().into_os_string();
        wal.push("-wal");
        (
            std::fs::read(&self.repo).unwrap(),
            std::fs::read(PathBuf::from(wal)).ok(),
        )
    }
}

/// Give the address that the output of `link` or `bind` prints.
fn address(output: &str) -> String {
    output
        .lines()
        .find(|line| line.starts_with("point:"))
        .unwrap()
        .to_owned()
}

/// `link` writes a private point whose members are a check-in of the code, a check-in C of
/// a compartment, a version of the change and the state of a task (COMP-13, COMP-T01).
/// `show`, `show --at` and `point:PREFIX` read it, a second `link` of the same members writes
/// nothing, and `verify` admits it. `unlink` withdraws it: `show` lists it as withdrawn,
/// `show --at` leaves it out, `point:PREFIX` refuses it, and a second `unlink` writes nothing
/// (CMP-T16).
#[test]
fn link_writes_a_point_and_unlink_withdraws_it() {
    let f = Fixture::new(true);
    let c = f.agent_commit(".agents/plan.md", "plan one\n");
    let (oid, _) = f.bind("b.txt");
    let s = f.code_commit("code.txt");
    let linked = f.gos(&[
        "v",
        "change",
        "link",
        &f.key,
        "--checkin",
        &format!("AGENT:{}", &c[..8]),
        "--checkin",
        &s[..8].to_uppercase(),
        &format!("--version={}", &oid[..7]),
        "--task",
        &f.task[..8],
    ]);
    let point = address(&linked);
    let block = format!(
        "{point}\n  version git {oid}\n  checkin agent {c}\n  checkin main {s}\n  task {}\n",
        f.task
    );
    assert_eq!(
        linked,
        format!("linked a point to the change {}, private\n{block}", f.key)
    );
    assert_eq!(
        sql(
            &f.repo,
            &format!(
                "SELECT count(*) FROM private p JOIN blob b ON b.rid=p.rid JOIN g_change_record r ON r.payload_hash=b.uuid OR r.carrier_hash=b.uuid WHERE r.payload_hash LIKE '{}%'",
                &point[6..]
            )
        ),
        "2"
    );
    f.verify();
    // The same members, in another order and by other prefixes, write nothing.
    let before = f.bytes();
    let again = f.gos(&[
        "v",
        "change",
        "link",
        &format!("task:{}", f.task),
        "--task",
        &f.task,
        "--version",
        &oid,
        "--checkin",
        &s,
        "--checkin",
        &c,
        "--checkin",
        &format!("agent:{c}"),
    ]);
    assert_eq!(
        again,
        format!(
            "the change {} has a live point with these members; nothing to write\n{block}",
            f.key
        )
    );
    assert_eq!(f.bytes(), before);
    let show = f.gos(&["v", "change", "show", &f.key]);
    assert!(
        show.contains(&format!(
            "  {point}\n    version git {oid}\n    checkin agent {c}\n    checkin main {s}\n    task {}\n",
            f.task
        )),
        "{show}"
    );
    assert!(!show.contains("withdrawn"), "{show}");
    assert_eq!(
        f.gos(&["v", "change", "show", "--at", &format!("checkin:{s}")]),
        format!(
            "at: checkin:{s}\n{point} change {}\n  version git {oid}\n  checkin agent {c}\n  checkin main {s}\n  task {}\n",
            f.key, f.task
        )
    );
    // `point:PREFIX` reads the C of the compartment, and the one check-in of the code that
    // the point names, also with `--compartment main`.
    assert_eq!(
        f.gos(&["v", "cat", "-r", &point, "--path", ".agents/plan.md"]),
        "plan one\n"
    );
    for cwd in [f.web.clone(), f.home.join("root")] {
        assert_eq!(
            gos_in(
                &f.home,
                &cwd,
                &[
                    "v",
                    "cat",
                    "-r",
                    &point,
                    "--compartment",
                    "main",
                    "--path",
                    "code.txt",
                ]
            ),
            "code.txt\n"
        );
    }
    assert_eq!(
        gos_in(
            &f.home,
            &f.home.join("root"),
            &["v", "cat", "-r", &s, "--path", "code.txt"]
        ),
        "code.txt\n"
    );

    let unlinked = f.gos(&["v", "change", "unlink", &point]);
    assert_eq!(
        unlinked,
        format!(
            "withdrew {point} of the change {}, private; the history keeps it\n",
            f.key
        )
    );
    f.verify();
    let before = f.bytes();
    assert_eq!(
        f.gos(&[
            "v",
            "change",
            "unlink",
            &point.to_uppercase().replace("POINT:", "point:")
        ]),
        format!(
            "{point} of the change {} is withdrawn already; nothing to write\n",
            f.key
        )
    );
    assert_eq!(f.bytes(), before);
    let show = f.gos(&["v", "change", "show", &f.key]);
    let (live, withdrawn) = show.split_once("withdrawn points:\n").unwrap();
    assert!(!live.contains(&point), "{show}");
    assert!(withdrawn.starts_with(&format!("  {point}\n")), "{show}");
    let (status, stderr) = f.refused(&["v", "change", "show", "--at", &format!("checkin:{s}")]);
    assert_eq!(status, Some(78), "{stderr}");
    assert_eq!(
        stderr,
        format!(
            "gossil: no live point names checkin:{s}; each point that names it is withdrawn:\n  {point} change {}\n",
            f.key
        )
    );
    // The point of the bind still names the C, so `show --at` lists it alone.
    let at = f.gos(&["v", "change", "show", "--at", &format!("checkin:{c}")]);
    assert!(!at.contains(&point), "{at}");
    for args in [
        vec!["v", "cat", "-r", &point, "--path", ".agents/plan.md"],
        vec!["v", "diff", "--from", &point],
        vec!["v", "update", &point],
        vec!["v", "checkout", &point],
    ] {
        let (status, stderr) = f.refused(&args);
        assert_eq!(status, Some(1), "{args:?}: {stderr}");
        assert!(
            stderr.contains(&format!("{point} is withdrawn, so it names no version")),
            "{args:?}: {stderr}"
        );
    }
    // A prefix that names only the withdrawal names no point.
    let withdrawal = sql(&f.repo, "SELECT successor FROM g_change_supersedes");
    let (status, stderr) = f.refused(&[
        "v",
        "change",
        "unlink",
        &format!("point:{}", &withdrawal[..12]),
    ]);
    assert_eq!(status, Some(74), "{stderr}");
    assert!(stderr.contains("no point has the address"), "{stderr}");
}

/// A point that `bind` wrote may be withdrawn too. A later `bind` of the same Git commit
/// writes a new point, with a new relation ID, that names the same version, and writes no
/// second version.
#[test]
fn a_bind_after_a_withdrawal_writes_a_new_point() {
    let f = Fixture::new(true);
    f.agent_commit(".agents/plan.md", "plan one\n");
    let (oid, first) = f.bind("b.txt");
    f.gos(&["v", "change", "unlink", &first]);
    let show = f.gos(&["v", "change", "show", &f.key]);
    assert!(show.contains("versions:\n  git "), "{show}");
    assert!(
        show.contains("points: none live\nwithdrawn points:\n"),
        "{show}"
    );
    let bound = f.gos(&["v", "change", "bind", "--commit", &oid]);
    let second = address(&bound);
    assert_ne!(second, first);
    assert!(bound.starts_with("bound the Git commit"), "{bound}");
    assert_eq!(
        sql(
            &f.repo,
            "SELECT count(DISTINCT payload_hash) FROM g_change_commit"
        ),
        "1"
    );
    assert_eq!(
        sql(
            &f.repo,
            "SELECT count(DISTINCT relation_id) FROM g_change_point"
        ),
        "2"
    );
    // A second bind of the same commit finds the new point.
    let again = f.gos(&["v", "change", "bind", "--commit", &oid]);
    assert_eq!(address(&again), second);
    let show = f.gos(&["v", "change", "show", &f.key]);
    let (live, withdrawn) = show.split_once("withdrawn points:\n").unwrap();
    assert!(live.contains(&format!("points:\n  {second}\n")), "{show}");
    assert!(withdrawn.contains(&first), "{show}");
    assert_eq!(
        f.gos(&["v", "cat", "-r", &second, "--path", ".agents/plan.md"]),
        "plan one\n"
    );
    f.verify();
}

/// `link` refuses each member that may not be one, before any write: a version of another
/// change, a prefix of no check-in, a check-in of another compartment than the one named,
/// an unknown compartment, an unknown change and an unknown task. A C whose working file
/// is purged stays a member that a point may name, as a working copy may show it.
#[test]
fn link_refuses_each_member_that_may_not_be_one() {
    let f = Fixture::new(true);
    let c = f.agent_commit(".agents/plan.md", "plan one\n");
    let secret = f.agent_commit(".agents/secret.md", "secret\n");
    let (oid, _) = f.bind("b.txt");
    f.gos(&["v", "rm", "--path", ".agents/secret.md"]);
    f.gos(&["v", "commit", "-m", "gone"]);
    f.gos(&["v", "purge", "files", ".agents/secret.md", "--yes"]);
    let other = f.gos_root(&["v", "change", "new", "-m", "other"]);
    let other = other
        .split(|c: char| !c.is_ascii_lowercase())
        .find(|word| word.len() == 32 && word.bytes().all(|b| (b'k'..=b'z').contains(&b)))
        .unwrap_or_else(|| panic!("{other}"))
        .to_owned();
    let before = f.bytes();
    let link = |extra: &[&str]| {
        let mut args = vec!["v", "change", "link", f.key.as_str()];
        args.extend_from_slice(extra);
        f.refused(&args)
    };
    let cases: Vec<(Vec<String>, String)> = vec![
        (
            vec!["--checkin".into(), "abcdef0123".into()],
            "no check-in of this repository has a hash that starts with abcdef0123".into(),
        ),
        (
            vec!["--checkin".into(), format!("main:{}", &c[..10])],
            format!("the check-in {c} is a check-in of the compartment agent, not of main"),
        ),
        (
            vec!["--checkin".into(), format!("nope:{}", &c[..10])],
            "no native compartment is named nope".into(),
        ),
        (
            vec!["--version".into(), "abcd".into()],
            format!(
                "the change {} has no version of the Git commit or check-in abcd",
                f.key
            ),
        ),
        (
            vec!["--task".into(), "zzzzzzzz".into()],
            "no task has the ID zzzzzzzz".into(),
        ),
    ];
    for (extra, expected) in cases {
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        let (status, stderr) = link(&extra);
        assert!(matches!(status, Some(74 | 78)), "{extra:?}: {stderr}");
        assert!(stderr.contains(&expected), "{extra:?}: {stderr}");
    }
    // A version of the change is no member of a point of another change.
    let (status, stderr) = f.refused(&["v", "change", "link", &other, "--version", &oid]);
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "the Git commit {oid} is a version of the change {}, not of {other}",
            f.key
        )),
        "{stderr}"
    );
    let (status, stderr) = f.refused(&["v", "change", "link", "kkkkkkkk", "--checkin", &c]);
    assert_eq!(status, Some(78), "{stderr}");
    let (status, stderr) = f.refused(&["v", "change", "link", &f.key]);
    assert_eq!(status, Some(64), "{stderr}");
    assert_eq!(f.bytes(), before);
    let linked = f.gos(&["v", "change", "link", &f.key, "--checkin", &secret[..10]]);
    assert!(
        linked.contains(&format!("checkin agent {secret}")),
        "{linked}"
    );
    f.verify();
}

/// A point written by hand may name two check-ins C of one compartment. `point:PREFIX`
/// then names no one version of that compartment, so a read and a move refuse it and name
/// each hash. A point of a done change may be written.
#[test]
fn two_check_ins_of_one_compartment_name_no_one_version() {
    let f = Fixture::new(true);
    let first = f.agent_commit(".agents/plan.md", "plan one\n");
    let second = f.agent_commit(".agents/plan.md", "plan two\n");
    f.bind("b.txt");
    f.gos(&["v", "change", "done", &f.key]);
    let linked = f.gos(&[
        "v",
        "change",
        "link",
        &f.key,
        "--checkin",
        &first,
        "--checkin",
        &second,
    ]);
    let point = address(&linked);
    for args in [
        vec!["v", "cat", "-r", &point, "--path", ".agents/plan.md"],
        vec!["v", "update", &point, "--compartment", "agent"],
    ] {
        let (status, stderr) = f.refused(&args);
        assert_eq!(status, Some(1), "{args:?}: {stderr}");
        assert!(
            stderr.contains(&format!(
                "{point} names 2 check-ins of the compartment agent, so it names no one version of it; give -r HASH with one of: "
            )) && stderr.contains(&first) && stderr.contains(&second),
            "{args:?}: {stderr}"
        );
    }
    f.verify();
}

/// The fixed-cost rules refuse a withdrawal whose row of `g_change_supersedes` is gone, and
/// a row of `g_change_supersedes` that names no point, in each write; the full proof refuses
/// both.
#[test]
fn a_forged_supersession_is_refused() {
    for forge in [
        "DELETE FROM g_change_supersedes",
        "UPDATE g_change_supersedes SET predecessor=successor",
        "INSERT INTO g_change_supersedes SELECT 'combined',predecessor,successor FROM g_change_supersedes",
    ] {
        let f = Fixture::new(true);
        f.agent_commit(".agents/plan.md", "plan one\n");
        let (_, point) = f.bind("b.txt");
        f.gos(&["v", "change", "unlink", &point]);
        sql(&f.repo, forge);
        let (status, stderr) = f.refused(&["v", "change", "new", "-m", "x"]);
        assert!(status.is_some_and(|code| code != 0), "{forge}: {stderr}");
        assert!(
            stderr.contains("g_change_supersedes") || stderr.contains("g_change_point"),
            "{forge}: {stderr}"
        );
        let output = run_in(
            &f.home,
            &f.home,
            &["v", "verify", "--repository", f.repo.to_str().unwrap()],
        );
        assert!(!output.status.success(), "{forge}");
    }
}

/// A point written by hand that names the version of a bind is not the point of the bind.
/// After the point of the bind is withdrawn, a later bind of the same Git commit writes a
/// new point that names the C that the working copy shows, and does not give the point
/// written by hand.
#[test]
fn a_bind_after_a_withdrawal_ignores_a_point_written_by_hand() {
    let f = Fixture::new(true);
    let c = f.agent_commit(".agents/plan.md", "plan one\n");
    let (oid, first) = f.bind("b.txt");
    let hand = address(&f.gos(&["v", "change", "link", &f.key, "--version", &oid]));
    let by_hand_too = address(&f.gos(&[
        "v",
        "change",
        "link",
        &f.key,
        "--version",
        &oid,
        "--task",
        &f.task,
    ]));
    f.gos(&["v", "change", "unlink", &first]);
    for args in [
        vec!["v", "change", "bind", "--commit", oid.as_str()],
        vec!["v", "change", "bind", "--head"],
    ] {
        let bound = f.gos(&args);
        let point = address(&bound);
        assert!(
            point != hand && point != by_hand_too && point != first,
            "{bound}"
        );
        assert!(
            bound.contains(&format!("  checkin agent {c}\n")),
            "{args:?}: {bound}"
        );
    }
    f.verify();
}

/// A bind writes a new point when a live point of the change has as many members as the new
/// point but not the same ones, and keeps the old point live. So does a link of another set of
/// the same size.
#[test]
fn a_point_of_other_members_of_the_same_count_is_written() {
    let f = Fixture::new(true);
    let c1 = f.agent_commit(".agents/plan.md", "plan one\n");
    let (oid, first) = f.bind("b.txt");
    let c2 = f.agent_commit(".agents/plan.md", "plan two\n");
    assert_ne!(c1, c2);
    let bound = f.gos(&["v", "change", "bind", "--commit", &oid]);
    let second = address(&bound);
    assert_ne!(second, first, "{bound}");
    assert!(
        bound.contains(&format!("  checkin agent {c2}\n")),
        "{bound}"
    );
    assert_eq!(
        sql(
            &f.repo,
            "SELECT count(DISTINCT payload_hash) FROM g_change_commit"
        ),
        "1"
    );
    let show = f.gos(&["v", "change", "show", &f.key]);
    assert!(!show.contains("withdrawn points:"), "{show}");
    assert!(show.contains(&first) && show.contains(&second), "{show}");
    let one = f.gos(&["v", "change", "link", &f.key, "--checkin", &c1]);
    let other = f.gos(&["v", "change", "link", &f.key, "--checkin", &c2]);
    assert_ne!(address(&one), address(&other), "{one}{other}");
    assert_ne!(address(&one), first);
    f.verify();
}

/// The refusals of `link --version` name a native version a check-in: a check-in that is
/// a version of another change, and a change with no version of the prefix. Neither
/// writes.
#[test]
fn link_refusals_name_a_native_version_a_check_in() {
    let f = Fixture::new(true);
    let made = f.gos_root(&["v", "change", "new", "-m", "native"]);
    let native = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    let a1 = f.code_commit("n.txt");
    let before = f.bytes();
    let (status, stderr) = f.refused(&["v", "change", "link", &f.key, "--version", &a1]);
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "the check-in {a1} is a version of the change {native}, not of {}",
            f.key
        )),
        "{stderr}"
    );
    let (status, stderr) = f.refused(&["v", "change", "link", &native, "--version", "abcd"]);
    assert_eq!(status, Some(74), "{stderr}");
    assert!(
        stderr.contains(&format!(
            "the change {native} has no version of the Git commit or check-in abcd; gos v change bind binds a Git commit to a change of a Git source, and gos v commit stores a check-in of the code"
        )),
        "{stderr}"
    );
    assert_eq!(f.bytes(), before);
}
