//! Check `gos v land BRANCH`, the land of the code of slice 5 of the compartment branches
//! amendment, through fresh processes.
//!
//! A land writes the tree of the tip of a private branch into one public check-in L on
//! `trunk`, whose one parent is the tip of `trunk`. The check-ins of the branch stay
//! private, and no working copy moves. When the notes of a compartment differ between the two
//! tips, the land writes one private check-in C that names L. A land that would drop a change
//! of the notes of `trunk` exits 1. Every refusal writes nothing.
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

/// The registry ID of the compartment `agent`.
fn agent(f: &Fixture) -> String {
    f.rows("SELECT compartment_id FROM g_compartment WHERE name='agent'")[0].clone()
}

/// The hash of the line `Recorded private check-in of the compartment agent: HASH`.
fn c_of(out: &str) -> String {
    out.lines()
        .find_map(|line| line.strip_prefix("Recorded private check-in of the compartment agent: "))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// The generation of `w`.
fn generation(f: &Fixture) -> i64 {
    f.rows("SELECT CAST(generation AS TEXT) FROM g_checkout WHERE checkout_id='w'")[0]
        .parse()
        .unwrap()
}

#[test]
fn a_land_brings_the_notes_of_the_branch_in_one_private_check_in_c() {
    let (f, a1) = Fixture::new();
    // N1, the C that A1 wrote.
    let n1 = f.rows(&format!(
        "SELECT b.uuid FROM g_code_card g JOIN blob b ON b.rid=g.rid WHERE g.code='{a1}'"
    ))[0]
        .clone();
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, PLAN, "feat plan\n");
    write(&f.w, ".agents/more.md", "more\n");
    ok(f.w(&["v", "add", "--path", ".agents/more.md"]));
    let out = ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    let b1 = code(&out);
    let b1_c = c_of(&out);
    // The dry run names the C that the land would write, and writes nothing.
    let before = f.state();
    let dry = ok(f.land(&["feat", "-m", "Land feat", "-n"]));
    assert!(
        dry.contains("Dry run, nothing recorded: the land would record the private check-in ")
            && dry.contains(" of the compartment agent"),
        "{dry}"
    );
    assert_eq!(f.state(), before);
    let generation_before = generation(&f);
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    let l = code(&out);
    let c = c_of(&out);
    // L and the C count in the generation of the working copy.
    assert_eq!(generation(&f), generation_before + 2);
    // The C is private, with its row of the ledger, names L by its code card, follows N1
    // on the compartment branch of trunk, and holds the tree of the C of B1.
    assert!(f.private(&c) && !f.private(&l));
    assert_eq!(
        f.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM g_private_ledger g JOIN blob b ON b.rid=g.rid WHERE b.uuid='{c}'"
        )),
        ["1"]
    );
    assert_eq!(
        f.branch(&c),
        format!("gossil-compartment/{}/trunk", agent(&f))
    );
    assert_eq!(f.parents(&c), [n1]);
    assert_eq!(
        f.rows(&format!(
            "SELECT g.code FROM g_code_card g JOIN blob b ON b.rid=g.rid WHERE b.uuid='{c}'"
        )),
        std::slice::from_ref(&l)
    );
    for hash in [&l, &b1] {
        assert_eq!(
            ok(f.w(&["v", "cat", "-r", hash, "--path", PLAN])),
            "feat plan\n"
        );
        assert_eq!(
            ok(f.w(&["v", "cat", "-r", hash, "--path", ".agents/more.md"])),
            "more\n"
        );
    }
    assert_ne!(c, b1_c);
    // A1 keeps its notes, and a working copy that moves to L takes the C in.
    assert_eq!(ok(f.w(&["v", "cat", "-r", &a1, "--path", PLAN])), "n1\n");
    f.verify();
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(
        std::fs::read_to_string(f.w.join(PLAN)).unwrap(),
        "feat plan\n"
    );
    let status = ok(f.w(&["v", "status"]));
    assert!(
        status.contains(&format!("Compartment agent at check-in {c}")),
        "{status}"
    );
    // A commit of notes on trunk follows the C.
    write(&f.w, PLAN, "after the land\n");
    let n3 = c_of(&ok(f.w(&["v", "commit", "-m", "N3"])));
    assert_eq!(f.parents(&n3), [c]);
    f.verify();
}

#[test]
fn notes_of_a_branch_land_after_a_trunk_with_no_notes() {
    // The tip of trunk has no paired C, so the C follows the root and starts the
    // compartment branch of trunk.
    let (f, a1) = Fixture::with(false);
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, PLAN, "first plan\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    let (l, c) = (code(&out), c_of(&out));
    let root = f.parents(&a1);
    assert_eq!(f.parents(&c), root);
    assert_eq!(
        f.branch(&c),
        format!("gossil-compartment/{}/trunk", agent(&f))
    );
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", PLAN])),
        "first plan\n"
    );
    f.verify();
}

#[test]
fn a_land_keeps_the_captured_paths_of_the_branch() {
    let (f, _) = Fixture::new();
    write(&f.w, "src/a.rs", "feat\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    let source = f.home.join("source");
    write(&source, "page.html", "captured\n");
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "web",
    ]));
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    let l = code(&out);
    c_of(&out);
    assert_eq!(
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            &l,
            "--path",
            ".gossil/capture/web/page.html"
        ])),
        "captured\n"
    );
    assert_eq!(ok(f.w(&["v", "cat", "-r", &l, "--path", PLAN])), "n1\n");
    f.verify();
}

#[test]
fn a_land_that_would_drop_notes_of_trunk_is_refused_and_its_commands_copy_them() {
    // CBR-T31: the branch starts at A1, the open leaf of trunk, and the plan is then
    // committed alone at A1 as N1b, which first pins the first check-in of the branch.
    let (f, a1) = Fixture::new();
    write(&f.w, ".agents/old.md", "old\n");
    ok(f.w(&["v", "add", "--path", ".agents/old.md"]));
    ok(f.w(&["v", "commit", "-m", "old note"]));
    ok(f.w(&["v", "branch", "new", "late", "trunk"]));
    ok(f.w(&["v", "update", "late"]));
    write(&f.w, "src/a.rs", "late\n");
    ok(f.w(&["v", "commit", "-m", "L1"]));
    // A branch whose own notes changed, from the same start.
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, ".agents/mine.md", "mine\n");
    ok(f.w(&["v", "add", "--path", ".agents/mine.md"]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "F1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "n1b\n");
    write(&f.w, ".agents/new.md", "new on trunk\n");
    ok(f.w(&["v", "add", "--path", ".agents/new.md"]));
    ok(f.w(&["v", "rm", "--path", ".agents/old.md"]));
    let n1b = c_of(&ok(f.w(&["v", "commit", "-m", "N1b"])));
    let pins = f.rows(
        "SELECT b.uuid FROM g_code_card g JOIN blob b ON b.rid=g.rid JOIN event e ON e.objid=g.rid WHERE e.comment LIKE 'Keep the notes of agent at the start of late%'",
    );
    assert_eq!(pins.len(), 1);
    let before = f.state();
    for branch in ["late", "feat"] {
        for dry in [true, false] {
            let mut args = vec![branch, "-m", "x"];
            if dry {
                args.push("-n");
            }
            let err = failed(f.land(&args), 1);
            assert!(
                err.contains(&format!("land refuses \"{branch}\": the notes of trunk changed after the branch took its notes"))
                    && err.contains("for .agents/new.md, which the working copy lacks, run test ! -e '.agents/new.md' && mkdir -p '.agents' && gos v cat -r trunk --compartment 'agent' --path '.agents/new.md' > '.agents/new.md' and gos v add --path '.agents/new.md'")
                    && err.contains("for .agents/old.md, which trunk removed, run gos v rm --path '.agents/old.md'")
                    && err.contains("for .agents/plan.md run gos v revert -r trunk --compartment 'agent' --path '.agents/plan.md'")
                    && err.contains(&format!("(gos v update '{branch}')"))
                    && err.contains("The land then needs the version of trunk of each path named")
                    && !err.contains("replaces the change of the branch")
                    && !err.contains("mine.md"),
                "{branch}: {err}"
            );
            assert_eq!(f.state(), before, "{branch} {dry}");
        }
    }
    // The commands of the refusal copy the notes of trunk to feat, and the land then
    // writes a C that follows N1b with the notes of both.
    ok(f.w(&["v", "update", "feat"]));
    ok(f.w(&[
        "v",
        "revert",
        "-r",
        "trunk",
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    let new = ok(f.w(&[
        "v",
        "cat",
        "-r",
        "trunk",
        "--compartment",
        "agent",
        "--path",
        ".agents/new.md",
    ]));
    write(&f.w, ".agents/new.md", &new);
    ok(f.w(&["v", "add", "--path", ".agents/new.md"]));
    ok(f.w(&["v", "rm", "--path", ".agents/old.md"]));
    ok(f.w(&["v", "commit", "-m", "copy the notes of trunk"]));
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    let (l, c) = (code(&out), c_of(&out));
    assert_eq!(f.parents(&l), [a1]);
    assert_eq!(f.parents(&c), [n1b]);
    for (path, text) in [
        (PLAN, "n1b\n"),
        (".agents/new.md", "new on trunk\n"),
        (".agents/mine.md", "mine\n"),
    ] {
        assert_eq!(ok(f.w(&["v", "cat", "-r", &l, "--path", path])), text);
    }
    let err = failed(f.w(&["v", "cat", "-r", &l, "--path", ".agents/old.md"]), 1);
    assert!(!err.is_empty());
    f.verify();
}

#[test]
fn notes_that_trunk_added_after_a_branch_with_no_notes_are_refused() {
    // CBR-T23 with a land: the branch starts before any C, and the plan is then committed
    // alone at A1, which first writes an empty pin C of the branch. The two C share only
    // the root.
    let (f, _) = Fixture::with(false);
    write(&f.w, "src/a.rs", "feat\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "trunk plan\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    ok(f.w(&["v", "commit", "-m", "N1"]));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("for .agents/plan.md, which the working copy lacks, run test ! -e '.agents/plan.md' && mkdir -p '.agents' && gos v cat -r trunk --compartment 'agent' --path '.agents/plan.md' > '.agents/plan.md' and gos v add --path '.agents/plan.md'"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_copy_of_the_notes_of_trunk_that_leaves_the_same_tree_writes_no_c() {
    let (f, _) = Fixture::new();
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    write(&f.w, "src/a.rs", "feat\n");
    ok(f.w(&["v", "commit", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "n1b\n");
    let n1b = c_of(&ok(f.w(&["v", "commit", "-m", "N1b"])));
    ok(f.w(&["v", "update", "feat"]));
    ok(f.w(&[
        "v",
        "revert",
        "-r",
        "trunk",
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    ok(f.w(&["v", "commit", "-m", "copy"]));
    // The notes of the branch are those of trunk, so L takes N1b through its first parent.
    let out = ok(f.land(&["feat", "-m", "Land feat"]));
    assert!(!out.contains("compartment agent"), "{out}");
    let l = code(&out);
    assert_eq!(ok(f.w(&["v", "cat", "-r", &l, "--path", PLAN])), "n1b\n");
    ok(f.w(&["v", "update", "trunk"]));
    let status = ok(f.w(&["v", "status"]));
    assert!(
        status.contains(&format!("Compartment agent at check-in {n1b}")),
        "{status}"
    );
    f.verify();
}

#[test]
fn a_capture_of_trunk_that_the_branch_lacks_is_refused_and_its_commands_copy_it() {
    let (f, _) = Fixture::new();
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, PLAN, "feat plan\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    let source = f.home.join("source");
    write(&source, "log.txt", "trunk log\n");
    let captured = ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "log",
    ]));
    let c = captured
        .lines()
        .find_map(|line| line.strip_prefix("Captured log in the compartment agent: "))
        .unwrap_or_else(|| panic!("{captured}"))
        .to_owned();
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("for the capture log, which holds .gossil/capture/log/log.txt, with DIR a new folder outside the working copy, run mkdir DIR && gos v cat -r trunk --compartment 'agent' --path '.gossil/capture/log/log.txt' > DIR/'log.txt' && gos v capture --from DIR --as 'log' --compartment 'agent'"),
        "{err}"
    );
    assert!(!c.is_empty());
    assert_eq!(f.state(), before);
    ok(f.w(&["v", "update", "feat"]));
    for command in copy_commands(&err) {
        sh(&f, &in_dir(&f, &command, "out"));
    }
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            &l,
            "--path",
            ".gossil/capture/log/log.txt"
        ])),
        "trunk log\n"
    );
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", PLAN])),
        "feat plan\n"
    );
    f.verify();
}

/// Put a new folder NAME under the home of the fixture in the place of `DIR` in a
/// command of a refusal.
fn in_dir(f: &Fixture, command: &str, name: &str) -> String {
    command.replace("DIR", f.home.join(name).to_str().unwrap())
}

/// Capture the files of `files` as the capture `web` of the compartment `agent`, from a
/// new folder NAME under the home of the fixture.
fn capture_web(f: &Fixture, name: &str, files: &[(&str, &str)]) {
    let source = f.home.join(name);
    for (path, text) in files {
        write(&source, path, text);
    }
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "web",
    ]));
}

/// Read a file of the capture `web` at VERSION.
fn web(f: &Fixture, version: &str, file: &str) -> String {
    ok(f.w(&[
        "v",
        "cat",
        "-r",
        version,
        "--compartment",
        "agent",
        "--path",
        &format!(".gossil/capture/web/{file}"),
    ]))
}

#[test]
fn a_copy_of_a_capture_of_trunk_keeps_the_change_of_the_branch_to_another_file_of_it() {
    let (f, _) = Fixture::new();
    capture_web(&f, "s0", &[("a.html", "a1\n"), ("b.html", "b1\n")]);
    write(&f.w, "src/a.rs", "feat\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    capture_web(&f, "s1", &[("b.html", "b2-branch\n")]);
    ok(f.w(&["v", "update", "trunk"]));
    capture_web(&f, "s2", &[("a.html", "a2-trunk\n")]);
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(err.contains("a.html") && !err.contains("b.html"), "{err}");
    ok(f.w(&["v", "update", "feat"]));
    for command in copy_commands(&err) {
        sh(&f, &in_dir(&f, &command, "out"));
    }
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(web(&f, &l, "a.html"), "a2-trunk\n");
    assert_eq!(web(&f, &l, "b.html"), "b2-branch\n");
    f.verify();
}

#[test]
fn a_copy_of_a_capture_of_the_branch_keeps_the_change_of_trunk_to_another_file_of_it() {
    let (f, _) = Fixture::new();
    capture_web(&f, "s0", &[("a.html", "a1\n"), ("sub/b.sh", "b1\n")]);
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    let source = f.home.join("s1");
    write(&source, "sub/b.sh", "b2-branch\n");
    std::fs::set_permissions(
        source.join("sub/b.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "web",
    ]));
    ok(f.w(&["v", "update", "trunk"]));
    capture_web(&f, "s2", &[("a.html", "a2-trunk\n")]);
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("No changes") && err.contains("sub/b.sh") && !err.contains("a.html"),
        "{err}"
    );
    for command in copy_commands(&err) {
        sh(&f, &in_dir(&f, &command, "out"));
    }
    assert_eq!(web(&f, "trunk", "a.html"), "a2-trunk\n");
    assert_eq!(web(&f, "trunk", "sub/b.sh"), "b2-branch\n");
    f.verify();
}

#[test]
fn the_copy_of_a_capture_runs_when_the_capture_holds_a_purged_file() {
    let (f, _) = Fixture::new();
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    capture_web(&f, "s1", &[("b.html", "b\n"), ("x.html", "secret\n")]);
    ok(f.w(&[
        "v",
        "purge",
        "files",
        ".gossil/capture/web/x.html",
        "--compartment",
        "agent",
        "--yes",
    ]));
    ok(f.w(&["v", "update", "trunk"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("No changes") && err.contains("b.html") && !err.contains("x.html"),
        "{err}"
    );
    for command in copy_commands(&err) {
        sh(&f, &in_dir(&f, &command, "out"));
    }
    assert_eq!(web(&f, "trunk", "b.html"), "b\n");
    f.verify();
}

/// Run a line of a refusal in a POSIX shell in `w`, with `gos` on the path.
fn sh(f: &Fixture, line: &str) -> String {
    let dir = Path::new(GOS).parent().unwrap();
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    ok(Command::new("sh")
        .arg("-c")
        .arg(line)
        .env("PATH", path)
        .env("HOME", &f.home)
        .env("XDG_CONFIG_HOME", &f.home)
        .env("XDG_DATA_HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.w)
        .output()
        .unwrap())
}

/// Give the command of each clause of the copy in a refusal, joined by `&&`.
fn copy_commands(err: &str) -> Vec<String> {
    let start =
        err.find("In the compartment agent: ").unwrap() + "In the compartment agent: ".len();
    let rest = &err[start..];
    let end = rest.find(". ").unwrap_or(rest.len());
    rest[..end]
        .split("; ")
        .map(|clause| {
            let run = clause.split_once(" run ").unwrap().1;
            let run = run.split(", which replaces").next().unwrap();
            run.replace(" and gos v add", " && gos v add")
        })
        .collect()
}

#[test]
fn a_branch_whose_only_change_is_its_notes_names_the_commands_that_bring_them() {
    let (f, _) = Fixture::new();
    write(&f.w, ".agents/extra.md", "extra\n");
    ok(f.w(&["v", "add", "--path", ".agents/extra.md"]));
    ok(f.w(&["v", "commit", "-m", "extra"]));
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    write(&f.w, PLAN, "feat plan\n");
    write(&f.w, ".agents/new.md", "new\n");
    write(&f.w, ".agents/sub/run.sh", "run\n");
    std::fs::set_permissions(
        f.w.join(".agents/sub/run.sh"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    ok(f.w(&[
        "v",
        "add",
        "--path",
        ".agents/new.md",
        "--path",
        ".agents/sub/run.sh",
    ]));
    ok(f.w(&["v", "rm", "--path", ".agents/extra.md"]));
    ok(f.w(&["v", "commit", "-m", "B1"]));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("No changes: the tip of \"feat\" holds the tree of the tip of trunk, so the land records nothing. Its notes of the compartment agent differ from those of trunk. To bring them, run gos v update trunk, then copy them at the root of the working copy.")
            && err.contains("for .agents/extra.md, which the branch removed, run gos v rm --path '.agents/extra.md'")
            && err.contains("for .agents/plan.md run gos v revert -r 'feat' --compartment 'agent' --path '.agents/plan.md'")
            && err.contains("&& chmod +x '.agents/sub/run.sh' and gos v add --path '.agents/sub/run.sh'")
            && err.contains("Then run gos v commit -m COMMENT."),
        "{err}"
    );
    assert_eq!(f.state(), before);
    // The commands of the refusal bring every note of feat to trunk.
    ok(f.w(&["v", "update", "trunk"]));
    // The update took the working files of feat out of the working copy.
    assert!(!f.w.join(".agents/sub").exists() && !f.w.join(".agents/new.md").exists());
    for command in copy_commands(&err) {
        sh(&f, &command);
    }
    ok(f.w(&["v", "commit", "-m", "the notes of feat"]));
    let diff = ok(f.w(&["v", "diff", "-r", "feat", "--compartment", "agent"]));
    assert!(diff.is_empty(), "{diff}");
    let status = ok(f.w(&["v", "status"]));
    assert!(!status.contains(".agents/extra.md"), "{status}");
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", "trunk", "--path", ".agents/sub/run.sh"])),
        "run\n"
    );
    f.verify();
}

#[test]
fn notes_alone_on_both_sides_name_the_commit_on_trunk_and_keep_an_untracked_file() {
    // The code of the branch is the code of trunk, and both changed the notes: the land
    // records nothing, so it names the commit of the notes on trunk, not a copy to the
    // branch.
    let (f, _) = Fixture::new();
    write(&f.w, PLAN, "feat plan\n");
    write(&f.w, ".agents/new.md", "feat new\n");
    ok(f.w(&["v", "add", "--path", ".agents/new.md"]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "trunk plan\n");
    write(&f.w, ".agents/trunk.md", "trunk only\n");
    ok(f.w(&["v", "add", "--path", ".agents/trunk.md"]));
    ok(f.w(&["v", "commit", "-m", "N1b"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    // A change of trunk alone is not named, and a copy over a change of trunk says so.
    assert!(
        err.contains("No changes: the tip of \"feat\"")
            && err.contains("for .agents/plan.md run gos v revert -r 'feat' --compartment 'agent' --path '.agents/plan.md', which replaces the change of trunk")
            && !err.contains("trunk.md"),
        "{err}"
    );
    assert!(!err.contains("the notes of trunk changed"), "{err}");
    // An untracked working file at a path that the copy adds stays as it is.
    write(&f.w, ".agents/new.md", "untracked\n");
    let commands = copy_commands(&err);
    let add = commands
        .iter()
        .find(|c| c.contains(".agents/new.md"))
        .unwrap();
    let dir = Path::new(GOS).parent().unwrap();
    let out = Command::new("sh")
        .arg("-c")
        .arg(add)
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.w)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(
        std::fs::read_to_string(f.w.join(".agents/new.md")).unwrap(),
        "untracked\n"
    );
    std::fs::remove_file(f.w.join(".agents/new.md")).unwrap();
    for command in commands {
        sh(&f, &command);
    }
    ok(f.w(&["v", "commit", "-m", "the notes of feat"]));
    // Trunk keeps its own new note, and takes each change of feat.
    for (path, text) in [
        (PLAN, "feat plan\n"),
        (".agents/new.md", "feat new\n"),
        (".agents/trunk.md", "trunk only\n"),
    ] {
        assert_eq!(ok(f.w(&["v", "cat", "-r", "trunk", "--path", path])), text);
    }
    f.verify();
}

#[test]
fn a_path_that_both_sides_removed_is_not_named_by_the_commands_of_no_changes() {
    // The branch and trunk both removed a note since the base: the commands that bring
    // the notes of the branch name no copy of it, and each of them runs.
    let (f, _) = Fixture::new();
    write(&f.w, ".agents/old.md", "old\n");
    ok(f.w(&["v", "add", "--path", ".agents/old.md"]));
    ok(f.w(&["v", "commit", "-m", "N0"]));
    ok(f.w(&["v", "rm", "--path", ".agents/old.md"]));
    write(&f.w, ".agents/b.md", "feat b\n");
    ok(f.w(&["v", "add", "--path", ".agents/b.md"]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    ok(f.w(&["v", "rm", "--path", ".agents/old.md"]));
    write(&f.w, PLAN, "trunk plan\n");
    ok(f.w(&["v", "commit", "-m", "N1"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("No changes: the tip of \"feat\"")
            && err.contains(".agents/b.md")
            && !err.contains("old.md")
            && !err.contains("plan.md"),
        "{err}"
    );
    for command in copy_commands(&err) {
        sh(&f, &command);
    }
    ok(f.w(&["v", "commit", "-m", "the notes of feat"]));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", "trunk", "--path", ".agents/b.md"])),
        "feat b\n"
    );
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", "trunk", "--path", PLAN])),
        "trunk plan\n"
    );
    f.verify();
}

#[test]
fn a_branch_that_changed_a_path_that_trunk_changed_needs_the_version_of_trunk() {
    let (f, _) = Fixture::new();
    write(&f.w, "src/a.rs", "feat\n");
    write(&f.w, PLAN, "feat plan\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "trunk plan\n");
    ok(f.w(&["v", "commit", "-m", "N1b"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("for .agents/plan.md run gos v revert -r trunk --compartment 'agent' --path '.agents/plan.md', which replaces the change of the branch")
            && err.contains("so a change of the branch to such a path waits: commit it again on trunk after the land"),
        "{err}"
    );
    // A hand merge on the branch still refuses, as the refusal says.
    ok(f.w(&["v", "update", "feat"]));
    write(&f.w, PLAN, "trunk plan\nfeat plan\n");
    ok(f.w(&["v", "commit", "-m", "merge by hand"]));
    failed(f.land(&["feat", "-m", "x"]), 1);
    // The way of the refusal: the version of trunk, the land, then the change on trunk.
    for command in copy_commands(&err) {
        sh(&f, &command);
    }
    ok(f.w(&["v", "commit", "-m", "take trunk"]));
    ok(f.land(&["feat", "-m", "Land feat"]));
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "trunk plan\nfeat plan\n");
    ok(f.w(&["v", "commit", "-m", "the change of feat"]));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", "trunk", "--path", PLAN])),
        "trunk plan\nfeat plan\n"
    );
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

/// Set a setting of the SQLite file, a row of the table `config`, as `fossil settings`
/// does.
fn setting(repo: &Path, name: &str, value: &str) {
    let (repo, name, value) = (repo.to_owned(), name.to_owned(), value.to_owned());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection
                .execute(
                    "INSERT OR REPLACE INTO config(name,value,mtime) VALUES(?1,?2,unixepoch())",
                    libsql::params![name, value],
                )
                .await
                .unwrap();
        });
}

/// Start the private branch `feat` at A1 with the code `src/b.rs` and each named path,
/// which a named add tracks whatever the settings say.
fn feat_with(f: &Fixture, paths: &[&str]) {
    write(&f.w, "src/b.rs", "b\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs"]));
    for path in paths {
        write(&f.w, path, "private\n");
        ok(f.w(&["v", "add", "--path", path]));
    }
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
}

#[test]
fn a_path_that_add_would_skip_is_refused_and_a_named_add_shares_it() {
    let (f, a1) = Fixture::new();
    // A named add takes a dot file and a path in a dot folder, which the walk of add .
    // leaves out.
    feat_with(&f, &["src/.env", "src/.cache/k"]);
    let before = f.state();
    for dry in [true, false] {
        let mut args = vec!["feat", "-m", "x"];
        if dry {
            args.push("--dry-run");
        }
        let err = failed(f.land(&args), 1);
        assert!(
            err.contains("land refuses \"feat\": its tip holds \"src/.cache/k\" (the folder \"src/.cache\" begins with a dot and the setting dotfiles is off) and \"src/.env\" (its name begins with a dot and the setting dotfiles is off), which the tip of trunk does not hold")
                && err.contains("On the branch run gos v rm --path 'src/.cache/k' --path 'src/.env' and gos v commit -m COMMENT")
                && err.contains("then gos v land 'feat' -m COMMENT")
                && err.contains("gos v add --path 'src/.cache/k' --path 'src/.env' at the root")
                && !err.contains("src/b.rs"),
            "{err}"
        );
        assert_eq!(f.state(), before, "dry run {dry}");
    }
    assert!(private_path(&f, "src/.env") && private_path(&f, "src/.cache/k"));
    // The walk of the refusal lands the branch without them and adds them on trunk.
    ok(f.w(&["v", "rm", "--path", "src/.cache/k", "--path", "src/.env"]));
    ok(f.w(&["v", "commit", "-m", "B2"]));
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(f.parents(&l), [a1]);
    assert!(private_path(&f, "src/.env") && private_path(&f, "src/.cache/k"));
    ok(f.w(&["v", "update", "trunk"]));
    ok(f.w(&["v", "add", "--path", "src/.cache/k", "--path", "src/.env"]));
    let a2 = code(&ok(f.w(&["v", "commit", "-m", "Share them"])));
    assert!(!f.private(&a2));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &a2, "--path", "src/.env"])),
        "private\n"
    );
    f.verify();
}

#[test]
fn a_land_refuses_by_ignore_glob_and_clean_glob_and_takes_dot_files_with_the_setting() {
    let (f, _) = Fixture::new();
    setting(&f.repo, "ignore-glob", "*.o,src/gen");
    setting(&f.repo, "clean-glob", "*.tmp");
    feat_with(&f, &["src/a.o", "src/gen/x.rs", "src/t.tmp", "src/.env"]);
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x", "--dry-run"]), 1);
    assert!(
        err.contains("its tip holds \"src/.env\" (its name begins with a dot and the setting dotfiles is off), \"src/a.o\" (a pattern of the setting ignore-glob matches its name), \"src/gen/x.rs\" (a pattern of the setting ignore-glob matches the folder \"src/gen\") and \"src/t.tmp\" (a pattern of the setting clean-glob matches its name), which"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    // With the setting dotfiles on and no patterns, add . takes each path, and so does
    // the land.
    setting(&f.repo, "dotfiles", "1");
    setting(&f.repo, "ignore-glob", "");
    setting(&f.repo, "clean-glob", "");
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert!(!f.private(&l));
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", "src/.env"])),
        "private\n"
    );
    f.verify();
}

/// Run one SQL statement on the SQLite file, as a stock tool could.
fn edit(repo: &Path, sql: &str) {
    let (repo, sql) = (repo.to_owned(), sql.to_owned());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            database.connect().unwrap().execute(&sql, ()).await.unwrap();
        });
}

#[test]
fn a_land_refuses_a_name_that_add_never_takes_and_gives_no_add_for_it() {
    let (f, a1) = Fixture::new();
    // With dot files on, the name `.fos` at the root is left out as a name that Fossil
    // reserves, and a copy of gos v backup by its name, whatever the settings say. A named
    // add refuses both, so the test tracks them under other names and renames the rows,
    // as only a stock commit could bring them.
    setting(&f.repo, "dotfiles", "1");
    setting(&f.repo, "ignore-glob", "*.o");
    let backup = "src/repo.fossil.before-restore-20270101T000000Z";
    write(&f.w, "src/b.rs", "b\n");
    write(&f.w, "src/a.o", "private\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs", "--path", "src/a.o"]));
    for (from, to) in [("src/fos", ".fos"), ("src/copy", backup)] {
        write(&f.w, from, "private\n");
        ok(f.w(&["v", "add", "--path", from]));
        std::fs::rename(f.w.join(from), f.w.join(to)).unwrap();
        edit(
            &f.repo,
            &format!("UPDATE g_vfile SET pathname='{to}' WHERE pathname='{from}'"),
        );
    }
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    assert!(private_path(&f, ".fos") && private_path(&f, backup));
    let before = f.state();
    for dry in [true, false] {
        let mut args = vec!["feat", "-m", "x"];
        if dry {
            args.push("--dry-run");
        }
        let err = failed(f.land(&args), 1);
        assert!(
            err.contains(&format!("its tip holds \".fos\" (Fossil reserves its name for its checkout database), \"src/a.o\" (a pattern of the setting ignore-glob matches its name) and \"{backup}\" (its name is that of a copy of gos v backup, which holds all private data), which the tip of trunk does not hold"))
                && err.contains(&format!("gos v add refuses \".fos\" and \"{backup}\" by name too, so no land may share such a path"))
                && err.contains(&format!("On the branch run gos v rm --path '.fos' --path 'src/a.o' --path '{backup}' and gos v commit -m COMMENT"))
                && err.contains("To share the others, then run gos v update trunk, gos v add --path 'src/a.o' at the root")
                && err.trim_end().ends_with("; nothing was changed"),
            "{err}"
        );
        assert_eq!(f.state(), before, "dry run {dry}");
    }
    // With only such names, the refusal names no add.
    ok(f.w(&["v", "rm", "--path", "src/a.o"]));
    ok(f.w(&["v", "commit", "-m", "B2"]));
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("so no land may share such a path") && !err.contains("gos v add --path"),
        "{err}"
    );
    // The walk of the refusal lands the branch without them, and they stay private.
    ok(f.w(&["v", "rm", "--path", ".fos", "--path", backup]));
    ok(f.w(&["v", "commit", "-m", "B3"]));
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(f.parents(&l), [a1]);
    assert!(private_path(&f, ".fos") && private_path(&f, backup));
    f.verify();
}

/// Track each path under another name and rename its row, as only a stock commit could
/// bring a path that a named add refuses, then commit the branch `feat`.
fn feat_renamed(f: &Fixture, paths: &[&str]) {
    write(&f.w, "src/b.rs", "b\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs"]));
    for (index, to) in paths.iter().enumerate() {
        let from = format!("src/renamed{index}");
        write(&f.w, &from, "private\n");
        ok(f.w(&["v", "add", "--path", &from]));
        if let Some(folder) = std::path::Path::new(to).parent() {
            std::fs::create_dir_all(f.w.join(folder)).unwrap();
        }
        std::fs::rename(f.w.join(&from), f.w.join(to)).unwrap();
        edit(
            &f.repo,
            &format!("UPDATE g_vfile SET pathname='{to}' WHERE pathname='{from}'"),
        );
    }
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
}

#[test]
fn a_land_gives_no_add_for_a_name_that_add_never_takes_whichever_rule_comes_first() {
    // With dot files off, the dot-file rule meets `.fos`, a backup copy and a folder
    // `.gossil` first, yet a named add refuses each, so the refusal names no add.
    let (f, _) = Fixture::new();
    feat_renamed(&f, &[".fos", "src/.restore-12-34", "src/.gossil/x.txt"]);
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("(its name begins with a dot and the setting dotfiles is off)")
            && err.contains("(the folder \"src/.gossil\" begins with a dot")
            && err.contains("so no land may share such a path")
            && !err.contains("gos v add --path"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_land_refuses_a_folder_gossil_with_dot_files_on() {
    // The walk of add . never enters a folder `.gossil`, in any letter case, even with dot
    // files on, and update never writes one, so a land must not put one on trunk.
    let (f, _) = Fixture::new();
    setting(&f.repo, "dotfiles", "1");
    feat_renamed(&f, &["src/.Gossil/x.txt"]);
    let before = f.state();
    for dry in [true, false] {
        let mut args = vec!["feat", "-m", "x"];
        if dry {
            args.push("--dry-run");
        }
        let err = failed(f.land(&args), 1);
        assert!(
            err.contains("its tip holds \"src/.Gossil/x.txt\" (the folder \"src/.Gossil\" is a folder .gossil, which Gossil never tracks)")
                && err.contains("so no land may share such a path")
                && !err.contains("gos v add --path"),
            "{err}"
        );
        assert_eq!(f.state(), before, "dry run {dry}");
    }
    assert!(private_path(&f, "src/.Gossil/x.txt"));
    f.verify();
}

#[test]
fn a_first_land_on_an_empty_trunk_refuses_a_dot_file_too() {
    // The first import of add . takes every new top-level name, and still leaves out a
    // dot file, so a land onto the shared root refuses it.
    let f = Fixture::open();
    ok(f.w(&["v", "branch", "new", "feat", "trunk"]));
    ok(f.w(&["v", "update", "feat"]));
    for path in ["a.rs", ".env"] {
        write(&f.w, path, "1\n");
        ok(f.w(&["v", "add", "--path", path]));
    }
    ok(f.w(&["v", "commit", "-m", "B1"]));
    let before = f.state();
    let err = failed(f.land(&["feat", "-m", "x"]), 1);
    assert!(
        err.contains("its tip holds \".env\" (its name begins with a dot and the setting dotfiles is off), which the tip of trunk does not hold"),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_path_that_trunk_holds_already_lands_though_add_would_skip_it() {
    let f = Fixture::open();
    for path in ["src/a.rs", "src/.cfg"] {
        write(&f.w, path, "1\n");
        ok(f.w(&["v", "add", "--path", path]));
    }
    let a1 = code(&ok(f.w(&["v", "commit", "-m", "A1"])));
    write(&f.w, "src/.cfg", "2\n");
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "B1"]));
    let l = code(&ok(f.land(&["feat", "-m", "Land feat"])));
    assert_eq!(f.parents(&l), [a1]);
    assert_eq!(
        ok(f.w(&["v", "cat", "-r", &l, "--path", "src/.cfg"])),
        "2\n"
    );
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

/// Stock Fossil reads L and the C of the land: a rebuild of a copy, an open at L and at
/// the C, both clone forms and a push. No clone holds a private hash, path, branch name or
/// comment of the branch, the C or the notes that it lands.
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
    write(&f.w, PLAN, "orchid plan secret\n");
    let b2 = code(&ok(f.w(&["v", "commit", "-m", "second orchid comment"])));
    let landed = ok(f.land(&["orchid", "-m", "Land the work"]));
    let l = code(&landed);
    // The C of the land, which brings the plan of the branch to trunk.
    let c = c_of(&landed);
    let secrets = [
        b1.clone(),
        b2.clone(),
        "orchid".to_owned(),
        "hidden-path.txt".to_owned(),
        "hidden bytes".to_owned(),
        "first orchid comment".to_owned(),
        "second orchid comment".to_owned(),
        "n1\n".to_owned(),
        c.clone(),
        "orchid plan secret".to_owned(),
        "gossil-code".to_owned(),
        "gossil-compartment/".to_owned(),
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
    // An open at the C gives the notes of the land.
    let notes = f.home.join("notes");
    std::fs::create_dir(&notes).unwrap();
    fossil(&f.home, &notes, &["open", copy.to_str().unwrap(), &c]);
    assert_eq!(
        std::fs::read_to_string(notes.join(PLAN)).unwrap(),
        "orchid plan secret\n"
    );
    let integrity = fossil(
        &f.home,
        &f.home,
        &["test-integrity", "-R", copy.to_str().unwrap()],
    );
    assert!(integrity.contains("0 errors"), "{integrity}");
    f.verify();
}
