//! Check `gos v land BRANCH`, the land of the code of slice 5 of the compartment branches
//! amendment, through fresh processes.
//!
//! A land writes the tree of the tip of a private branch into one public check-in L on
//! `trunk`, whose one parent is the tip of `trunk`. The check-ins of the branch stay
//! private, and no working copy moves. This build lands the code only. When the notes of a
//! compartment differ between the two tips, the land exits 69. Every refusal writes nothing.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// The plan, a working file of the compartment `agent`.
const PLAN: &str = ".agents/plan.md";

/// A fixture home with a SQLite file, the working copy `w` at `w/`, and the compartment
/// `agent` of `gos i init`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no working copy holds.
    home: PathBuf,
    /// The root of the working copy `w`.
    w: PathBuf,
    /// The SQLite file.
    repo: PathBuf,
}

impl Fixture {
    /// Make the SQLite file, open `w`, run `gos i init` there, and commit A1: the code
    /// `src/a.rs` and the plan, on `trunk`. Gives the fixture and A1.
    fn new() -> (Self, String) {
        Self::with(true)
    }

    /// Make the SQLite file, open `w`, run `gos i init` there, and commit A1: the code
    /// `src/a.rs`, with the plan when `plan` holds. Gives the fixture and A1.
    fn with(plan: bool) -> (Self, String) {
        let f = Self::open();
        write(&f.w, "src/a.rs", "a1\n");
        ok(f.w(&["v", "add", "--path", "src/a.rs"]));
        if plan {
            write(&f.w, PLAN, "n1\n");
            ok(f.w(&["v", "add", "--path", PLAN]));
        }
        let a1 = code(&ok(f.w(&["v", "commit", "-m", "A1"])));
        (f, a1)
    }

    /// Make the SQLite file, open `w` and run `gos i init` there, with no check-in on
    /// `trunk` but the shared root.
    fn open() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let f = Self {
            _temp: temp,
            w: home.join("w"),
            repo: home.join("repo.gossil"),
            home,
        };
        ok(f.run(&f.home, &["v", "init", &f.repo_text()]));
        std::fs::create_dir(&f.w).unwrap();
        ok(f.run(
            &f.home,
            &[
                "v",
                "open",
                "--repository",
                &f.repo_text(),
                "--checkout",
                "w",
                "--root",
                f.w.to_str().unwrap(),
            ],
        ));
        ok(f.w(&["i", "init"]));
        f
    }

    /// The SQLite file as text.
    fn repo_text(&self) -> String {
        self.repo.to_str().unwrap().to_owned()
    }

    /// Run `gos` in a folder, with a clean environment and the user `tester`.
    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        Command::new(GOS)
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    }

    /// Run `gos` in the working copy `w`.
    fn w(&self, args: &[&str]) -> Output {
        self.run(&self.w, args)
    }

    /// Run `gos v land` in `w`.
    fn land(&self, args: &[&str]) -> Output {
        let mut all = vec!["v", "land"];
        all.extend_from_slice(args);
        self.w(&all)
    }

    /// Run `gos v verify` on the SQLite file.
    fn verify(&self) {
        ok(self.run(
            &self.home,
            &["v", "verify", "--repository", &self.repo_text()],
        ));
    }

    /// Give the first column of each row of a query, as text.
    fn rows(&self, sql: &str) -> Vec<String> {
        rows(&self.repo, sql)
    }

    /// Whether a check-in is private.
    fn private(&self, hash: &str) -> bool {
        self.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{hash}'"
        )) == ["1"]
    }

    /// The parents of a check-in, first parent first.
    fn parents(&self, hash: &str) -> Vec<String> {
        self.rows(&format!(
            "SELECT p.uuid FROM plink k JOIN blob c ON c.rid=k.cid JOIN blob p ON p.rid=k.pid WHERE c.uuid='{hash}' ORDER BY k.isprim DESC"
        ))
    }

    /// The branch of a check-in.
    fn branch(&self, hash: &str) -> String {
        self.rows(&format!(
            "SELECT x.value FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND b.uuid='{hash}'"
        ))[0]
            .clone()
    }

    /// The rows of `w`: its registration, less its generation and pending version, its
    /// tracked rows, its shown C and its keys.
    fn rows_of_w(&self) -> Vec<String> {
        self.rows(
            "SELECT (SELECT head||' '||availability FROM g_checkout WHERE checkout_id='w')||'|'||coalesce((SELECT group_concat(id||' '||coalesce(vid,'')||' '||chnged||' '||deleted||' '||coalesce(rid,'')||' '||pathname,';') FROM g_vfile WHERE checkout_id='w'),'')||'|'||coalesce((SELECT group_concat(compartment_id||' '||coalesce(head,''),';') FROM g_checkout_compartment WHERE checkout_id='w'),'')||'|'||coalesce((SELECT group_concat(name||'='||value,';') FROM g_vvar WHERE checkout_id='w'),'')",
        )
    }

    /// What a refusal must leave unchanged: the artifacts, the private and public rows,
    /// the ledger, the registrations with their counters and the rows of `w`.
    fn state(&self) -> Vec<String> {
        let mut state = self.rows(
            "SELECT (SELECT count(*) FROM blob)||'|'||(SELECT count(*) FROM private)||'|'||(SELECT count(*) FROM g_private_ledger)||'|'||(SELECT count(*) FROM unclustered)||'|'||(SELECT group_concat(checkout_id||' '||head||' '||generation||' '||pending_version,';') FROM g_checkout)||'|'||(SELECT count(*) FROM tagxref)",
        );
        state.extend(self.rows_of_w());
        state
    }
}

/// The hash of the line `Recorded shared check-in: HASH` or `Recorded private check-in:
/// HASH` of a commit or a land.
fn code(out: &str) -> String {
    out.lines()
        .find_map(|line| {
            line.strip_prefix("Recorded shared check-in: ")
                .or_else(|| line.strip_prefix("Recorded private check-in: "))
        })
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// Write a working file, with its folders.
fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Read the first column of each row of a query, as text.
fn rows(repo: &Path, sql: &str) -> Vec<String> {
    let repo = repo.to_owned();
    let sql = sql.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(&sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                values.push(row.get::<String>(0).unwrap());
            }
            values
        })
}

/// Check that a command passed, and give its standard output.
fn ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "status {:?}\nstdout: {}\nstderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Check that a command failed with a status, and give its standard error.
fn failed(out: Output, status: i32) -> String {
    assert_eq!(
        out.status.code(),
        Some(status),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stderr).unwrap()
}

/// Start the private branch `feat` at A1 with a change of the code alone in two commits,
/// B1 and B2: B1 adds `src/b.rs`, and B2 changes `src/a.rs`. Gives B1 and B2.
fn feat(f: &Fixture) -> (String, String) {
    write(&f.w, "src/b.rs", "b1\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs"]));
    let b1 = code(&ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"])));
    write(&f.w, "src/a.rs", "a2 of feat\n");
    let b2 = code(&ok(f.w(&["v", "commit", "-m", "B2"])));
    (b1, b2)
}

#[test]
fn a_land_writes_one_public_check_in_with_the_tree_of_the_branch() {
    let (f, a1) = Fixture::new();
    let (b1, b2) = feat(&f);
    let before = f.rows_of_w();
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    let l = code(&out);
    assert!(
        out.contains(&format!(
            "Landed the tree of the private branch feat at {b2} on trunk, after {a1}"
        )),
        "{out}"
    );
    assert!(out.contains("No working copy moved"), "{out}");
    // L is public, on trunk, with A1 as its one parent, and names no private check-in.
    assert!(!f.private(&l));
    assert_eq!(f.branch(&l), "trunk");
    assert_eq!(f.parents(&l), std::slice::from_ref(&a1));
    assert!(f.private(&b1) && f.private(&b2));
    // L holds the tree of B2, and its files are public, with no row of the ledger.
    for (path, text) in [("src/a.rs", "a2 of feat\n"), ("src/b.rs", "b1\n")] {
        assert_eq!(ok(f.w(&["v", "cat", "-r", &l, "--path", path])), text);
    }
    assert_eq!(
        f.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN blob c ON c.rid=m.mid JOIN private p ON p.rid=m.fid WHERE c.uuid='{l}'"
        )),
        ["0"]
    );
    assert_eq!(
        f.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN blob c ON c.rid=m.mid JOIN g_private_ledger g ON g.rid=m.fid WHERE c.uuid='{l}'"
        )),
        ["0"]
    );
    // The notes of L are the notes of A1, through its first parent, and stay private.
    assert_eq!(ok(f.w(&["v", "cat", "-r", &l, "--path", PLAN])), "n1\n");
    // The working copy stays at B2 with every row; only its counters moved.
    assert_eq!(f.rows_of_w(), before);
    f.verify();
    // The branch still starts at A1, so a second land of it refuses.
    let again = failed(f.land(&["feat", "-m", "again"]), 1);
    assert!(again.contains("gos v update trunk"), "{again}");
    // The update to trunk changes no working file, and a commit on trunk follows L.
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(
        f.rows("SELECT head FROM g_checkout WHERE checkout_id='w'"),
        std::slice::from_ref(&l)
    );
    write(&f.w, "src/a.rs", "a3\n");
    let a3 = code(&ok(f.w(&["v", "commit", "-m", "A3"])));
    assert_eq!(f.parents(&a3), [l]);
    f.verify();
}

#[test]
fn a_dry_run_names_what_would_become_public_and_writes_nothing() {
    let (f, _) = Fixture::new();
    feat(&f);
    let before = f.state();
    let out = ok(f.land(&["feat", "-m", "Land \"feat\"", "-n"]));
    assert!(
        out.starts_with("PUBLISH src/a.rs\nPUBLISH src/b.rs\nPublic comment: \"Land \\\"feat\\\"\"\nDry run, nothing recorded: the land would record the shared check-in "),
        "{out}"
    );
    assert!(out.contains("User: tester (from GOSSIL_USER)"), "{out}");
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_land_keeps_unsaved_edits_and_the_comment_and_user_of_a_commit() {
    let (f, a1) = Fixture::new();
    feat(&f);
    // An unsaved edit of the working copy stays: the land reads no working file.
    write(&f.w, "src/a.rs", "unsaved\n");
    std::fs::write(f.home.join("message"), "From a file\n").unwrap();
    let out = ok(f.land(&[
        "feat",
        "-M",
        "../message",
        "--user",
        "ann",
        "--date-override",
        "2030-01-01T00:00:00",
        "--allow-future",
    ]));
    let l = code(&out);
    assert!(!out.contains("User:"), "{out}");
    assert_eq!(
        std::fs::read_to_string(f.w.join("src/a.rs")).unwrap(),
        "unsaved\n"
    );
    assert_eq!(
        f.rows(&format!(
            "SELECT e.user||'|'||e.comment||'|'||datetime(e.mtime) FROM event e JOIN blob b ON b.rid=e.objid WHERE b.uuid='{l}'"
        )),
        ["ann|From a file\n|2030-01-01 00:00:00"]
    );
    assert_eq!(f.parents(&l), [a1]);
    f.verify();
}

#[test]
fn a_date_before_the_tip_of_the_branch_is_refused() {
    // L is public, so its date must follow every check-in, the private tip included.
    let (f, _) = Fixture::new();
    write(&f.w, "src/a.rs", "late\n");
    ok(f.w(&[
        "v",
        "commit",
        "--branch",
        "feat",
        "-m",
        "B1",
        "--date-override",
        "2030-01-03T00:00:00",
        "--allow-future",
    ]));
    let before = f.state();
    let err = failed(
        f.land(&[
            "feat",
            "-m",
            "x",
            "--date-override",
            "2030-01-02T00:00:00",
            "--allow-future",
        ]),
        1,
    );
    assert!(err.contains("must follow every check-in"), "{err}");
    assert_eq!(f.state(), before);
    let l = code(&ok(f.land(&[
        "feat",
        "-m",
        "x",
        "--date-override",
        "2030-01-04T00:00:00",
        "--allow-future",
    ])));
    assert_eq!(f.branch(&l), "trunk");
    f.verify();
}

#[test]
fn a_branch_from_the_shared_root_lands_on_an_empty_trunk() {
    // As add takes every new working file of a first import, a land onto an empty trunk
    // takes each new top-level name.
    let f = Fixture::open();
    write(&f.w, "src/a.rs", "first\n");
    write(&f.w, "README", "r\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", "README"]));
    let b1 = code(&ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"])));
    let root = f.parents(&b1);
    assert_eq!(root.len(), 1);
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert!(!f.private(&l));
    assert_eq!(f.branch(&l), "trunk");
    assert_eq!(f.parents(&l), root);
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", "src/a.rs"])),
        "first\n"
    );
    f.verify();
}

#[test]
fn a_commit_on_the_branch_after_a_land_stays_private() {
    let (f, _) = Fixture::new();
    feat(&f);
    ok(f.land(&["feat", "-m", "Land feat"]));
    // The working copy is still at the tip of feat.
    write(&f.w, "src/a.rs", "after the land\n");
    let b3 = code(&ok(f.w(&["v", "commit", "-m", "B3"])));
    assert!(f.private(&b3));
    assert_eq!(f.branch(&b3), "feat");
    for table in ["private", "g_private_ledger"] {
        assert_eq!(
            f.rows(&format!(
                "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN blob c ON c.rid=m.mid JOIN filename n ON n.fnid=m.fnid JOIN {table} t ON t.rid=m.fid WHERE c.uuid='{b3}' AND n.name='src/a.rs'"
            )),
            ["1"],
            "{table}"
        );
    }
    f.verify();
}

#[test]
fn each_refusal_writes_nothing_and_names_its_cause() {
    let (f, a1) = Fixture::new();
    feat(&f);
    // A shared branch, a closed private branch and a branch with no change of the code.
    ok(f.w(&["v", "branch", "new", "--scope", "shared", "pub", &a1]));
    ok(f.w(&["v", "branch", "new", "shut", &a1]));
    ok(f.w(&["v", "branch", "close", "shut"]));
    ok(f.w(&["v", "branch", "new", "same", &a1]));
    let agent = f.rows("SELECT compartment_id FROM g_compartment WHERE name='agent'")[0].clone();
    let compartment_branch = format!("gossil-compartment/{agent}/trunk");
    let before = f.state();
    let cases: [(&str, i32, &str); 6] = [
        ("trunk", 1, "land refuses trunk"),
        (&compartment_branch, 1, "is a branch of a compartment"),
        ("nosuch", 1, "no branch has that name"),
        ("pub", 69, "it is a shared branch"),
        ("shut", 1, "the branch is closed"),
        (
            "same",
            1,
            "No changes: the tip of \"same\" holds the tree of the tip of trunk",
        ),
    ];
    for (branch, status, words) in cases {
        let err = failed(f.land(&[branch, "-m", "x"]), status);
        assert!(err.contains(words), "{branch}: {err}");
        assert_eq!(f.state(), before, "{branch}");
    }
    f.verify();
}

#[test]
fn a_branch_that_does_not_start_at_the_tip_of_trunk_is_refused() {
    // Open question c: trunk moved since the branch started.
    let (f, a1) = Fixture::new();
    feat(&f);
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "a2\n");
    let a2 = code(&ok(f.w(&["v", "commit", "-m", "A2"])));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains(&format!(
            "the branch starts at {a1}, and the tip of trunk is {a2}"
        )) && err.contains("gos v update trunk"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn notes_that_would_need_a_check_in_c_are_refused_with_69() {
    let (f, a1) = Fixture::new();
    // The branch changes the plan: its tip has a paired C of its own.
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, PLAN, "feat plan\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    // CBR-T31: a branch that starts at A1, and a commit of the plan alone at A1, which
    // first pins the first check-in of the branch.
    ok(f.w(&["v", "branch", "new", "late", &a1]));
    ok(f.w(&["v", "update", "late"]));
    write(&f.w, "src/a.rs", "late\n");
    ok(f.w(&["v", "commit", "-m", "L1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "n1b\n");
    ok(f.w(&["v", "commit", "-m", "N1b"]));
    let before = f.state();
    for branch in ["feat", "late"] {
        let err = failed(f.land(&[branch, "-m", "x"]), 69);
        assert!(
            err.contains("the notes of the compartment agent at the tip of the branch")
                && err.contains("this build does not yet land the notes of a compartment"),
            "{branch}: {err}"
        );
        assert_eq!(f.state(), before, "{branch}");
    }
    f.verify();
}

#[test]
fn a_path_that_a_compartment_claims_does_not_land_as_code() {
    let (f, _) = Fixture::new();
    write(&f.w, "notes/x", "secret\n");
    ok(f.w(&["v", "add", "--path", "notes/x"]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "compartment", "new", "keep", "--path", "notes/*"]));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("its tip holds \"notes/x\" as code, which trunk does not hold")
            && err.contains("the compartment keep claims it"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

/// Whether the latest version of a path is private, by the table `private`.
fn private_path(f: &Fixture, path: &str) -> bool {
    f.rows(&format!(
        "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN filename n ON n.fnid=m.fnid JOIN private p ON p.rid=m.fid WHERE n.name='{path}'"
    )) != ["0"]
}

#[test]
fn a_new_top_level_name_is_refused_and_the_walk_in_the_refusal_shares_it() {
    // A private branch takes each new top-level name, which add of . on trunk holds back.
    let (f, a1) = Fixture::new();
    write(&f.w, "src/a.rs", "a2 of feat\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    write(&f.w, "scratch/x", "private scratch\n");
    write(&f.w, "notes.txt", "private notes\n");
    // A new working file below a folder that trunk holds is no new name.
    write(&f.w, "src/b.rs", "b\n");
    ok(f.w(&["v", "add", "--path", "."]));
    ok(f.w(&["v", "commit", "-m", "B2"]));
    let before = f.state();
    for dry in [true, false] {
        let mut args = vec!["feat", "-m", "x"];
        if dry {
            args.push("--dry-run");
        }
        let err = failed(f.land(&args), 1);
        assert!(
            err.contains("land refuses \"feat\": its tip holds the new top-level working file \"notes.txt\" and the new top-level folder \"scratch\", which the tip of trunk does not hold")
                && err.contains("gos v commit -m COMMENT, which keep the working files, then gos v land 'feat' -m COMMENT, unless the name was the only change of the branch")
                && err.contains("gos v add --path 'notes.txt' --path 'scratch'")
                && !err.contains("src"),
            "{err}"
        );
        assert_eq!(f.state(), before, "dry run {dry}");
    }
    assert!(private_path(&f, "scratch/x") && private_path(&f, "notes.txt"));
    // The walk of the refusal: take the names out of the branch, which keeps the working
    // files, and land.
    ok(f.w(&["v", "rm", "--path", "scratch/x", "--path", "notes.txt"]));
    ok(f.w(&["v", "commit", "-m", "B3"]));
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(f.parents(&l), [a1]);
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", "src/b.rs"])),
        "b\n"
    );
    assert!(private_path(&f, "scratch/x") && private_path(&f, "notes.txt"));
    // Then add them on trunk, which shares them.
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(
        std::fs::read_to_string(f.w.join("scratch/x")).unwrap(),
        "private scratch\n"
    );
    ok(f.w(&["v", "add", "--path", "notes.txt", "--path", "scratch"]));
    let a3 = code(&ok(f.w(&[
        "v",
        "commit",
        "-m",
        "Share scratch and notes.txt",
    ])));
    assert_eq!(f.parents(&a3), [l]);
    assert!(!f.private(&a3));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &a3, "--path", "scratch/x"])),
        "private scratch\n"
    );
    f.verify();
}

#[test]
fn a_branch_whose_only_change_is_a_new_name_skips_the_land_of_the_walk() {
    let (f, _) = Fixture::new();
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    write(&f.w, "notes.txt", "n\n");
    ok(f.w(&["v", "add", "--path", "notes.txt"]));
    ok(f.w(&["v", "commit", "-m", "B1"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("unless the name was the only change of the branch"),
        "{err}"
    );
    ok(f.w(&["v", "rm", "--path", "notes.txt"]));
    ok(f.w(&["v", "commit", "-m", "B2"]));
    // The land would record nothing, so the walk goes on at trunk.
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(err.contains("No changes"), "{err}");
    ok(f.w(&["v", "update", "trunk"]));
    ok(f.w(&["v", "add", "--path", "notes.txt"]));
    let a2 = code(&ok(f.w(&["v", "commit", "-m", "Share notes.txt"])));
    assert!(!f.private(&a2));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &a2, "--path", "notes.txt"])),
        "n\n"
    );
    f.verify();
}

#[test]
fn a_top_level_name_compares_by_kind_and_by_bytes() {
    let f = Fixture::open();
    for (path, text) in [
        ("src/a.rs", "a\n"),
        ("top.txt", "t\n"),
        ("x", "x\n"),
        ("y/a", "y\n"),
    ] {
        write(&f.w, path, text);
        ok(f.w(&["v", "add", "--path", path]));
    }
    let a1 = code(&ok(f.w(&["v", "commit", "-m", "A1"])));
    // A branch that changes a top-level working file of trunk and adds below a folder of
    // trunk lands.
    write(&f.w, "top.txt", "t2\n");
    write(&f.w, "src/b.rs", "b\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs"]));
    ok(f.w(&["v", "commit", "--branch", "good", "-m", "G1"]));
    // A folder where trunk holds a working file, a working file where trunk holds a
    // folder, and a folder that differs from a folder of trunk only in letter case.
    ok(f.w(&["v", "update", "trunk"]));
    ok(f.w(&["v", "rm", "--path", "x", "--path", "y/a"]));
    std::fs::remove_file(f.w.join("x")).unwrap();
    std::fs::remove_dir_all(f.w.join("y")).unwrap();
    for (path, text) in [
        ("x/a", "xa\n"),
        ("y", "yf\n"),
        ("SRC/c.rs", "c\n"),
        ("q$(x)", "q\n"),
    ] {
        write(&f.w, path, text);
        ok(f.w(&["v", "add", "--path", path]));
    }
    ok(f.w(&["v", "commit", "--branch", "bad$(x)", "-m", "D1"]));
    let before = f.state();
    let err = failed(f.land(&["bad$(x)", "-m", "x"]), 1);
    assert!(
        err.contains("its tip holds the new top-level folder \"SRC\", the new top-level working file \"q$(x)\", the new top-level folder \"x\" and the new top-level working file \"y\", which the tip of trunk does not hold")
            && err.contains("gos v add --path 'SRC' --path 'q$(x)' --path 'x' --path 'y' at the root")
            && err.contains("then gos v land 'bad$(x)' -m COMMENT"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    let l = code(&ok(f.land(&["good", "-m", "Land good"])));
    assert_eq!(f.parents(&l), [a1]);
    f.verify();
}

#[test]
fn a_tree_with_a_purged_file_is_refused() {
    let (f, _) = Fixture::new();
    write(&f.w, "s.txt", "secret\n");
    ok(f.w(&["v", "add", "--path", "s.txt"]));
    let p1 = code(&ok(f.w(&["v", "commit", "--branch", "p", "-m", "P1"])));
    ok(f.w(&["v", "rm", "--path", "s.txt"]));
    std::fs::remove_file(f.w.join("s.txt")).unwrap();
    ok(f.w(&["v", "commit", "-m", "P2"]));
    ok(f.w(&["v", "purge", "files", "s.txt", "--branch", "p", "--yes"]));
    // A new branch at P1 keeps the purged path in its tree.
    ok(f.w(&["v", "branch", "new", "x", &p1]));
    let before = f.state();
    let err = failed(f.land(&["x", "-m", "x"]), 1);
    assert!(err.contains("names s.txt: purged on "), "{err}");
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_working_copy_over_git_is_refused() {
    // With no check-in C to show, the working copy has no card that names its root, so
    // the land refuses .git itself.
    let (f, _) = Fixture::with(false);
    feat(&f);
    std::fs::create_dir(f.w.join(".git")).unwrap();
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("the root of this working copy holds .git"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    // With a C, the refusal of a root that gained .git comes first, as for each write.
    let (f, _) = Fixture::new();
    feat(&f);
    std::fs::create_dir(f.w.join(".git")).unwrap();
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("The root of the working copy gained .git"),
        "{err}"
    );
    assert_eq!(f.state(), before);
}

#[test]
fn the_restore_guard_refuses_a_land_and_lets_private_notes_go_on() {
    // CBR-T20.
    let (f, _) = Fixture::new();
    feat(&f);
    let backup = f.home.join("b1");
    ok(f.w(&[
        "v",
        "backup",
        "--repository",
        &f.repo_text(),
        backup.to_str().unwrap(),
    ]));
    ok(f.w(&[
        "v",
        "backup",
        "--repository",
        &f.repo_text(),
        "--restore",
        backup.to_str().unwrap(),
    ]));
    // A commit of notes on the private branch goes on.
    write(&f.w, PLAN, "notes after the restore\n");
    ok(f.w(&["v", "commit", "-m", "notes"]));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("this SQLite file holds a restore guard, so Gossil writes nothing public"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

/// Run the pinned Fossil in a folder, and give its output.
fn fossil(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("jlog")
        .arg("run")
        .arg(std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"))
        .args(args)
        .current_dir(cwd)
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

/// Tell whether a SQLite file holds some text, in its raw bytes or in an artifact.
fn holds(home: &Path, path: &Path, secret: &str) -> bool {
    let raw = std::fs::read(path)
        .unwrap()
        .windows(secret.len())
        .any(|window| window == secret.as_bytes());
    let found = fossil(
        home,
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

/// Stock Fossil reads L: a rebuild of a copy, an open at L, both clone forms and a push.
/// No clone holds a private hash, path, branch name or comment of the branch.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_a_land_and_no_clone_holds_the_branch() {
    let (f, _) = Fixture::new();
    let pushed = f.home.join("pushed");
    fossil(
        &f.home,
        &f.home,
        &["clone", &f.repo_text(), pushed.to_str().unwrap()],
    );
    // The branch adds a path that its tip no longer holds, and has its own comments.
    write(&f.w, "hidden-path.txt", "hidden bytes\n");
    ok(f.w(&["v", "add", "--path", "hidden-path.txt"]));
    let b1 = code(&ok(f.w(&[
        "v",
        "commit",
        "--branch",
        "orchid",
        "-m",
        "first orchid comment",
    ])));
    ok(f.w(&["v", "rm", "--path", "hidden-path.txt"]));
    std::fs::remove_file(f.w.join("hidden-path.txt")).unwrap();
    write(&f.w, "src/a.rs", "landed code\n");
    let b2 = code(&ok(f.w(&["v", "commit", "-m", "second orchid comment"])));
    let l = code(&ok(f.land(&["orchid", "-m", "Land the work"])));
    let secrets = [
        b1.clone(),
        b2.clone(),
        "orchid".to_owned(),
        "hidden-path.txt".to_owned(),
        "hidden bytes".to_owned(),
        "first orchid comment".to_owned(),
        "second orchid comment".to_owned(),
        "n1\n".to_owned(),
    ];
    let url = format!("file://{}", f.repo.display());
    for (source, clone) in [(f.repo_text(), "clone-file"), (url, "clone-url")] {
        let clone = f.home.join(clone);
        fossil(
            &f.home,
            &f.home,
            &["clone", &source, clone.to_str().unwrap()],
        );
        for secret in &secrets {
            assert!(
                !holds(&f.home, &clone, secret),
                "{} holds {secret}",
                clone.display()
            );
        }
        assert!(holds(&f.home, &clone, &l), "{} lacks L", clone.display());
        assert!(holds(&f.home, &clone, "landed code\n"));
        let integrity = fossil(
            &f.home,
            &f.home,
            &["test-integrity", "-R", clone.to_str().unwrap()],
        );
        assert!(integrity.contains("0 errors"), "{integrity}");
    }
    fossil(
        &f.home,
        &f.home,
        &["push", pushed.to_str().unwrap(), "-R", &f.repo_text()],
    );
    for secret in &secrets {
        assert!(!holds(&f.home, &pushed, secret), "the push holds {secret}");
    }
    assert!(holds(&f.home, &pushed, &l));
    // A rebuild of a copy keeps L on trunk, and an open at L gives its tree.
    let copy = f.home.join("copy.gossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    fossil(&f.home, &f.home, &["rebuild", copy.to_str().unwrap()]);
    let timeline = fossil(
        &f.home,
        &f.home,
        &["timeline", "-R", copy.to_str().unwrap(), "-t", "ci"],
    );
    assert!(
        timeline.contains(&format!("[{}] Land the work", &l[..10])),
        "{timeline}"
    );
    let opened = f.home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(&f.home, &opened, &["open", copy.to_str().unwrap(), &l]);
    assert_eq!(
        std::fs::read_to_string(opened.join("src/a.rs")).unwrap(),
        "landed code\n"
    );
    assert!(!opened.join(PLAN).exists());
    assert!(!opened.join("hidden-path.txt").exists());
    f.verify();
}
