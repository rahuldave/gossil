//! Check `gos v fork`, slice 6 of the compartment branches amendment, through fresh
//! processes.
//!
//! A fork starts a branch at a version and opens a new working copy of it in a folder. It
//! writes the first check-in of the branch as `gos v branch new` does, and no C, and the
//! new working copy shows the notes of the version. Each test names the cases CBR-T35 to
//! CBR-T43 that it checks.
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
    /// Make the SQLite file, open `w` and run `gos i init` there.
    fn new() -> Self {
        let fixture = Self::bare();
        ok(fixture.run(&fixture.w, &["i", "init"]));
        fixture
    }

    /// Make the SQLite file and open `w`, with no Gest project.
    fn bare() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let fixture = Self {
            _temp: temp,
            w: home.join("w"),
            repo: home.join("repo.gossil"),
            home,
        };
        ok(fixture.run(&fixture.home, &["v", "init", &fixture.repo_text()]));
        std::fs::create_dir(&fixture.w).unwrap();
        ok(fixture.run(
            &fixture.home,
            &[
                "v",
                "open",
                "--repository",
                &fixture.repo_text(),
                "--checkout",
                "w",
                "--root",
                fixture.w.to_str().unwrap(),
            ],
        ));
        fixture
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

    /// The registry ID of the compartment `agent`.
    fn agent(&self) -> String {
        self.rows("SELECT compartment_id FROM g_compartment WHERE name='agent'")[0].clone()
    }

    /// The branch of a check-in.
    fn branch(&self, hash: &str) -> String {
        self.rows(&format!(
            "SELECT x.value FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND b.uuid='{hash}'"
        ))[0]
            .clone()
    }

    /// The first parent of a check-in.
    fn parent(&self, hash: &str) -> String {
        self.rows(&format!(
            "SELECT p.uuid FROM plink k JOIN blob c ON c.rid=k.cid JOIN blob p ON p.rid=k.pid WHERE k.isprim=1 AND c.uuid='{hash}'"
        ))[0]
            .clone()
    }

    /// The code check-in that the card of a C names.
    fn card(&self, hash: &str) -> String {
        self.rows(&format!(
            "SELECT k.code FROM g_code_card k JOIN blob b ON b.rid=k.rid WHERE b.uuid='{hash}'"
        ))[0]
            .clone()
    }

    /// The C that name a code check-in, oldest first.
    fn naming(&self, code: &str) -> Vec<String> {
        self.rows(&format!(
            "SELECT b.uuid FROM g_code_card k JOIN blob b ON b.rid=k.rid WHERE k.code='{code}' ORDER BY k.rid"
        ))
    }

    /// Whether a check-in is private.
    fn private(&self, hash: &str) -> bool {
        self.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{hash}'"
        )) == ["1"]
    }

    /// The rows of the working copy `w`: its registration, its tracked rows, its shown C
    /// and its keys.
    fn rows_of_w(&self) -> Vec<String> {
        self.rows(
            "SELECT coalesce((SELECT group_concat(head||' '||generation||' '||pending_version||' '||availability) FROM g_checkout WHERE checkout_id='w'),'')||'|'||coalesce((SELECT group_concat(id||' '||coalesce(vid,'')||' '||chnged||' '||deleted||' '||coalesce(rid,'')||' '||coalesce(mtime,'')||' '||pathname,';') FROM g_vfile WHERE checkout_id='w'),'')||'|'||coalesce((SELECT group_concat(compartment_id||' '||coalesce(head,''),';') FROM g_checkout_compartment WHERE checkout_id='w'),'')||'|'||coalesce((SELECT group_concat(name||'='||value,';') FROM g_vvar WHERE checkout_id='w'),'')",
        )
    }

    /// What a refusal must leave unchanged: the artifacts, the registrations, the
    /// bindings of the Gest project, the config rows of Gossil and the rows of `w`.
    fn state(&self) -> Vec<String> {
        let mut state = self.rows(
            "SELECT (SELECT count(*) FROM blob)||'|'||(SELECT group_concat(checkout_id||' '||root||' '||head||' '||generation||' '||pending_version,';') FROM g_checkout)||'|'||coalesce((SELECT group_concat(name||'='||value,';') FROM config WHERE name GLOB 'gossil-*'),'')||'|'||(SELECT count(*) FROM tagxref)",
        );
        state.extend(self.bindings());
        state.extend(self.rows_of_w());
        state
    }

    /// Each binding of the Gest project: the working copy, the project and the root, and
    /// the project of each `g_checkout_project` row.
    fn bindings(&self) -> Vec<String> {
        let mut bindings = self.rows(
            "SELECT 'binding '||checkout_id||' '||project_id||' '||root FROM g_project_binding ORDER BY checkout_id",
        );
        bindings.extend(self.rows(
            "SELECT 'project '||checkout_id||' '||project_id FROM g_checkout_project ORDER BY checkout_id",
        ));
        bindings
    }

    /// The Gest ID of the project of the working copy `w`.
    fn project(&self) -> String {
        self.rows("SELECT project_id FROM g_checkout_project WHERE checkout_id='w'")[0].clone()
    }

    /// The A1 and A2 of the owner's example: the code `src/a.rs` and the plan, each
    /// committed twice on `trunk`. Gives A1, N1, A2 and N2.
    fn example(&self) -> [String; 4] {
        write(&self.w, "src/a.rs", "a1\n");
        write(&self.w, PLAN, "n1\n");
        ok(self.w(&["v", "add", "--path", "src/a.rs", "--path", PLAN]));
        let (a1, n1) = recorded(&ok(self.w(&["v", "commit", "-m", "A1"])));
        write(&self.w, "src/a.rs", "a2\n");
        write(&self.w, PLAN, "n2\n");
        let (a2, n2) = recorded(&ok(self.w(&["v", "commit", "-m", "A2"])));
        [a1.unwrap(), n1.unwrap(), a2.unwrap(), n2.unwrap()]
    }

    /// Run `gos v fork` in `w`, and give its output.
    fn fork(&self, args: &[&str]) -> Output {
        let mut all = vec!["v", "fork"];
        all.extend_from_slice(args);
        self.w(&all)
    }
}

/// Give the code check-in and the C of `agent` in the output of a commit.
fn recorded(out: &str) -> (Option<String>, Option<String>) {
    let code = out
        .lines()
        .find(|line| {
            line.starts_with("Recorded shared check-in: ")
                || line.starts_with("Recorded private check-in: ")
        })
        .map(hash_of);
    let c = out
        .lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment agent: "))
        .map(hash_of);
    (code, c)
}

/// The full hash at the end of a line.
fn hash_of(line: &str) -> String {
    line.rsplit(' ').next().unwrap().to_owned()
}

/// The hash of the line `New branch: HASH` of a fork.
fn new_branch(out: &str) -> String {
    out.lines()
        .find_map(|line| line.strip_prefix("New branch: "))
        .unwrap_or_else(|| panic!("{out}"))
        .to_owned()
}

/// Write a working file, with its folders.
fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Read a working file.
fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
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

#[test]
fn two_forks_from_one_point_grow_their_own_notes() {
    // CBR-T35 and CBR-T36: the garden.
    let f = Fixture::new();
    let [a1, n1, a2, n2] = f.example();
    let id = f.agent();
    let w_before = f.rows_of_w();
    let cs = f.rows("SELECT CAST(count(*) AS TEXT) FROM g_code_card");
    let roses = f.home.join("roses");
    let herbs = f.home.join("herbs");
    // Neither folder exists, so each fork creates its own.
    let out = ok(f.fork(&[&a1, "--root", "../roses", "--branch", "roses"]));
    let r0 = new_branch(&out);
    assert!(
        out.contains(&format!("Opened checkout roses at {}", roses.display()))
            && out.contains(&format!("head {r0}")),
        "{out}"
    );
    let h0 = new_branch(&ok(
        f.fork(&[&a1, "--root", "../herbs", "--branch", "herbs"])
    ));
    for (hash, name) in [(&r0, "roses"), (&h0, "herbs")] {
        assert_eq!(f.branch(hash), name);
        assert_eq!(f.parent(hash), a1);
        assert!(f.private(hash));
    }
    assert_eq!(f.rows("SELECT CAST(count(*) AS TEXT) FROM g_code_card"), cs);
    assert!(
        f.rows("SELECT name FROM config WHERE name='gossil-restore-guard'")
            .is_empty()
    );
    for root in [&roses, &herbs] {
        assert_eq!(read(root, "src/a.rs"), "a1\n");
        assert_eq!(read(root, PLAN), "n1\n");
    }
    // The working copy where the forks ran is unchanged.
    assert_eq!(f.rows_of_w(), w_before);
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("a2\n".into(), "n2\n".into())
    );
    // Each new working copy counts the first check-in of its branch.
    assert_eq!(
        f.rows("SELECT checkout_id||' '||head||' '||generation FROM g_checkout WHERE checkout_id IN ('herbs','roses') ORDER BY checkout_id"),
        [format!("herbs {h0} 2"), format!("roses {r0} 2")]
    );
    let list = ok(f.w(&["v", "branch", "list"]));
    assert!(
        list.contains("#  roses\n") && list.contains("#  herbs\n"),
        "{list}"
    );
    f.verify();
    // CBR-T36: each fork grows its own notes from N1.
    write(&roses, "src/a.rs", "r1\n");
    write(&roses, PLAN, "n5\n");
    let (r1, n5) = recorded(&ok(f.run(&roses, &["v", "commit", "-m", "R1"])));
    write(&herbs, "src/a.rs", "h1\n");
    write(&herbs, PLAN, "n6\n");
    let (h1, n6) = recorded(&ok(f.run(&herbs, &["v", "commit", "-m", "H1"])));
    let (r1, n5, h1, n6) = (r1.unwrap(), n5.unwrap(), h1.unwrap(), n6.unwrap());
    for (c, code, name) in [(&n5, &r1, "roses"), (&n6, &h1, "herbs")] {
        assert_eq!(f.branch(c), format!("gossil-compartment/{id}/{name}"));
        assert_eq!(&f.parent(c), &n1);
        assert_eq!(&f.card(c), code);
    }
    for root in [&roses, &herbs] {
        let status = ok(f.run(root, &["v", "status"]));
        assert!(!status.contains("behind"), "{status}");
    }
    ok(f.run(&herbs, &["v", "update"]));
    assert_eq!(read(&herbs, PLAN), "n6\n");
    let cat = ok(f.run(
        &herbs,
        &[
            "v",
            "cat",
            "-r",
            "roses",
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ],
    ));
    assert_eq!(cat, "n5\n");
    assert_eq!(f.naming(&a2), [n2]);
    f.verify();
}

#[test]
fn a_fork_leaves_the_unsaved_changes_where_they_are() {
    // CBR-T37.
    let f = Fixture::new();
    let [_, _, a2, _] = f.example();
    write(&f.w, "src/a.rs", "edit\n");
    write(&f.w, PLAN, "plan edit\n");
    let out = f.fork(&["--root", "../side", "--branch", "side"]);
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let stdout = ok(out);
    assert!(
        stderr.contains("does not carry the unsaved changes")
            && stderr.contains("src/a.rs")
            && stderr.contains(PLAN),
        "{stderr}"
    );
    let side = f.home.join("side");
    assert_eq!(f.parent(&new_branch(&stdout)), a2);
    assert_eq!(
        (read(&side, "src/a.rs"), read(&side, PLAN)),
        ("a2\n".into(), "n2\n".into())
    );
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("edit\n".into(), "plan edit\n".into())
    );
    f.verify();
}

#[test]
fn each_refusal_writes_nothing() {
    // CBR-T38, with the refusals of a folder and of an ID.
    let f = Fixture::new();
    let [a1, n1, _, _] = f.example();
    ok(f.fork(&[&a1, "--root", "../roses", "--branch", "roses"]));
    ok(f.w(&["v", "branch", "new", "old", &a1]));
    ok(f.w(&["v", "branch", "close", "old"]));
    let before = f.state();
    std::fs::write(f.home.join("plain"), "x").unwrap();
    let cases: Vec<(Vec<String>, i32, &str)> = vec![
        // DIR inside W, and DIR that holds a working copy.
        (
            vec![
                "--root".into(),
                "inner".into(),
                "--branch".into(),
                "x1".into(),
            ],
            1,
            "overlaps",
        ),
        (
            vec!["--root".into(), "..".into(), "--branch".into(), "x2".into()],
            1,
            "new or empty folder",
        ),
        // A taken ID, given and by default.
        (
            vec![
                "--root".into(),
                "../x3".into(),
                "--branch".into(),
                "x3".into(),
                "--checkout".into(),
                "w".into(),
            ],
            1,
            "another working copy has that ID",
        ),
        (
            vec![
                "--root".into(),
                "../x4".into(),
                "--branch".into(),
                "w".into(),
            ],
            1,
            "--checkout ID",
        ),
        // The name of an open branch, `trunk`, and the branch of VERSION.
        (
            vec![
                "--root".into(),
                "../x5".into(),
                "--branch".into(),
                "roses".into(),
                "--checkout".into(),
                "x5".into(),
            ],
            1,
            "already exists",
        ),
        (
            vec![
                "--root".into(),
                "../x6".into(),
                "--branch".into(),
                "trunk".into(),
                "--checkout".into(),
                "x6".into(),
            ],
            1,
            "trunk",
        ),
        (
            vec![
                "old".into(),
                "--root".into(),
                "../x7".into(),
                "--branch".into(),
                "old".into(),
                "--checkout".into(),
                "x7".into(),
            ],
            1,
            "on the branch \"old\" already",
        ),
        // `--scope shared` at a private check-in, and a C as VERSION.
        (
            vec![
                "roses".into(),
                "--root".into(),
                "../x8".into(),
                "--branch".into(),
                "x8".into(),
                "--scope".into(),
                "shared".into(),
            ],
            1,
            "private",
        ),
        (
            vec![
                n1.clone(),
                "--root".into(),
                "../x9".into(),
                "--branch".into(),
                "x9".into(),
            ],
            1,
            "names the check-in C",
        ),
        (
            vec![
                "task:abc".into(),
                "--root".into(),
                "../x10".into(),
                "--branch".into(),
                "x10".into(),
            ],
            1,
            "task",
        ),
        // A DIR that is no folder, and a missing parent.
        (
            vec![
                "--root".into(),
                "../plain".into(),
                "--branch".into(),
                "x11".into(),
            ],
            1,
            "no folder",
        ),
        (
            vec![
                "--root".into(),
                "../no/x12".into(),
                "--branch".into(),
                "x12".into(),
            ],
            1,
            "parent folder is missing",
        ),
        // `--scope` in another form, and a flag that this build lacks.
        (
            vec![
                "--root".into(),
                "../x13".into(),
                "--branch".into(),
                "x13".into(),
                "--scope".into(),
                "private".into(),
            ],
            69,
            "--scope shared",
        ),
        (
            vec![
                "--root".into(),
                "../x14".into(),
                "--branch".into(),
                "x14".into(),
                "--dry-run".into(),
            ],
            69,
            "--dry-run",
        ),
    ];
    for (args, status, words) in &cases {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let err = failed(f.fork(&args), *status);
        assert!(err.contains(words), "{args:?}: {err}");
        assert_eq!(f.state(), before, "{args:?}");
    }
    // No refusal left a folder or a `.gossil` folder.
    for name in [
        "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x12", "x13", "x14", "no",
    ] {
        assert!(!f.home.join(name).exists(), "{name}");
    }
    assert!(!f.w.join("inner").exists());
    assert!(!f.home.join(".gossil").exists());
    f.verify();
}

#[test]
fn a_shared_fork_is_public_and_a_private_one_stays_private() {
    // CBR-T39 without stock Fossil. The ignored test `stock_fossil_holds_a_shared_fork_and_no_private_one`
    // checks the clones and the push.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let p0 = new_branch(&ok(f.fork(&[&a1, "--root", "../own", "--branch", "own"])));
    assert!(f.private(&p0));
    assert_eq!(
        f.rows(&format!(
            "SELECT CAST(count(*) AS TEXT) FROM g_private_ledger l JOIN blob b ON b.rid=l.rid WHERE b.uuid='{p0}'"
        )),
        ["1"]
    );
    assert!(
        f.rows("SELECT name FROM config WHERE name='gossil-branch:own'")
            .is_empty()
    );
    let out = ok(f.fork(&[
        &a1, "--root", "../share", "--branch", "share", "--scope", "shared",
    ]));
    let s0 = new_branch(&out);
    assert!(!f.private(&s0));
    assert_eq!(f.branch(&s0), "share");
    assert_eq!(f.parent(&s0), a1);
    assert_eq!(
        f.rows("SELECT value FROM config WHERE name='gossil-branch:share'"),
        ["shared"]
    );
    assert_eq!(read(&f.home.join("share"), PLAN), "n1\n");
    f.verify();
    // While the restore guard stands, a shared fork refuses and writes nothing. A second
    // `open` into a folder with a working file writes the guard here.
    let full = f.home.join("full");
    write(&full, "notes.txt", "x\n");
    ok(f.run(
        &full,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "full",
            "--root",
            ".",
        ],
    ));
    assert_eq!(
        f.rows("SELECT CAST(count(*) AS TEXT) FROM config WHERE name='gossil-restore-guard'"),
        ["1"]
    );
    let before = f.state();
    let err = failed(
        f.fork(&[
            &a1, "--root", "../later", "--branch", "later", "--scope", "shared",
        ]),
        1,
    );
    assert!(err.contains("restore guard"), "{err}");
    assert_eq!(f.state(), before);
    assert!(!f.home.join("later").exists());
    f.verify();
}

#[test]
fn a_fork_of_a_point_shows_the_notes_of_its_code_member() {
    // CBR-T40.
    let f = Fixture::new();
    let [a1, n1, _, _] = f.example();
    ok(f.w(&["v", "update", &a1]));
    write(&f.w, "src/a.rs", "b1\n");
    ok(f.w(&["v", "commit", "-m", "B1", "--branch", "B"]));
    let made = ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    let change = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    write(&f.w, "src/a.rs", "b2\n");
    write(&f.w, PLAN, "n8\n");
    let out = ok(f.w(&["v", "commit", "-m", "B2"]));
    let (b2, n8) = recorded(&out);
    let (b2, n8) = (b2.unwrap(), n8.unwrap());
    let point = point_of(&out);
    // A later commit of the plan alone at B2 moves the paired C of B2.
    write(&f.w, PLAN, "n9\n");
    ok(f.w(&["v", "commit", "-m", "n9"]));
    let out = ok(f.fork(&[&point, "--root", "../pt", "--branch", "pt"]));
    let pt = f.home.join("pt");
    assert_eq!(f.parent(&new_branch(&out)), b2);
    assert_eq!(
        (read(&pt, "src/a.rs"), read(&pt, PLAN)),
        ("b2\n".into(), "n9\n".into())
    );
    // Revert takes no point, so the note names the revert of the C of the point, which
    // writes its notes in the new working copy.
    assert!(
        out.contains(&format!("gos v cat -r {point}"))
            && out.contains(&format!(
                "gos v revert -r {n8} --compartment agent in the new working copy"
            ))
            && !out.contains(&format!("revert -r {point}")),
        "{out}"
    );
    ok(f.run(&pt, &["v", "revert", "-r", &n8, "--compartment", "agent"]));
    assert_eq!(read(&pt, PLAN), "n8\n");
    // A point with no check-in of the code exits 1 and writes nothing.
    let linked = ok(f.w(&[
        "v",
        "change",
        "link",
        &change,
        "--checkin",
        &format!("agent:{n1}"),
    ]));
    let bare = point_of(&linked);
    let before = f.state();
    let err = failed(f.fork(&[&bare, "--root", "../bare", "--branch", "bare"]), 1);
    assert!(err.contains("names no one check-in of the code"), "{err}");
    assert_eq!(f.state(), before);
    assert!(!f.home.join("bare").exists());
    // Update refuses it too, and names the revert of its C.
    let err = failed(f.w(&["v", "update", &bare]), 1);
    assert!(
        err.contains(&format!(
            "to write the bytes of a check-in C of the point into each working file of its compartment that this working copy tracks and the C holds, run gos v revert -r {n1} --compartment agent; nothing was changed"
        )),
        "{err}"
    );
    assert_eq!(f.state(), before);
    f.verify();
}

/// The first `point:` word of an output.
fn point_of(out: &str) -> String {
    out.split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{out}"))
        .trim_end_matches([',', ':'])
        .to_owned()
}

#[test]
fn a_fork_beside_git_exits_78_and_writes_nothing() {
    // CBR-T41.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let before = f.state();
    let gitted = f.home.join("gitted");
    std::fs::create_dir_all(gitted.join(".git")).unwrap();
    let err = failed(f.fork(&[&a1, "--root", "../gitted", "--branch", "g1"]), 78);
    assert!(err.contains(".git"), "{err}");
    assert!(!gitted.join(".gossil").exists());
    std::fs::create_dir(f.w.join(".git")).unwrap();
    let err = failed(f.fork(&[&a1, "--root", "../g2", "--branch", "g2"]), 78);
    assert!(err.contains(".git"), "{err}");
    assert!(!f.home.join("g2").exists());
    std::fs::remove_dir(f.w.join(".git")).unwrap();
    // `.git` as a regular file, as `git worktree add` and a submodule make it, refuses the
    // same way, at DIR and at the root of the working copy.
    let linked = f.home.join("linked");
    std::fs::create_dir(&linked).unwrap();
    std::fs::write(linked.join(".git"), "gitdir: /elsewhere\n").unwrap();
    let err = failed(f.fork(&[&a1, "--root", "../linked", "--branch", "g3"]), 78);
    assert!(err.contains(".git"), "{err}");
    assert!(!linked.join(".gossil").exists());
    std::fs::write(f.w.join(".git"), "gitdir: /elsewhere\n").unwrap();
    let err = failed(f.fork(&[&a1, "--root", "../g4", "--branch", "g4"]), 78);
    assert!(err.contains(".git"), "{err}");
    assert!(!f.home.join("g4").exists());
    std::fs::remove_file(f.w.join(".git")).unwrap();
    assert_eq!(f.state(), before);
    f.verify();
}

#[test]
fn a_folder_with_an_entry_is_refused_before_any_write() {
    // CBR-T42: a fork takes only a new or empty folder (orchestrator call of 2026-12-16).
    // A folder with a working file, with only a `.gossil` folder, or with the SQLite file
    // refuses, writes no row and no guard, and keeps the folder as it was.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let file = f.home.join("file");
    write(&file, "src/a.rs", "mine\n");
    let dot = f.home.join("dot");
    std::fs::create_dir_all(dot.join(".gossil")).unwrap();
    let held = f.home.join("held");
    std::fs::create_dir(&held).unwrap();
    std::fs::hard_link(&f.repo, held.join("repo.gossil")).unwrap();
    let before = f.state();
    for (dir, entry) in [("file", "src"), ("dot", ".gossil"), ("held", "repo.gossil")] {
        for scope in [&[][..], &["--scope", "shared"][..]] {
            let root = format!("../{dir}");
            let mut args = vec![a1.as_str(), "--root", &root, "--branch", "b"];
            args.extend_from_slice(scope);
            let err = failed(f.fork(&args), 1);
            assert!(
                err.contains(&format!("holds \"{entry}\"")) && err.contains("new or empty folder"),
                "{dir}: {err}"
            );
            assert_eq!(f.state(), before, "{dir}");
        }
    }
    assert_eq!(read(&file, "src/a.rs"), "mine\n");
    assert!(!file.join(".gossil").exists() && !held.join(".gossil").exists());
    assert!(
        std::fs::read_dir(dot.join(".gossil"))
            .unwrap()
            .next()
            .is_none()
    );
    let err = failed(f.fork(&[&a1, "--root", "../file", "--branch", "b"]), 1);
    assert!(
        err.contains("gos v open --repository REPO --checkout ID --root"),
        "{err}"
    );
    // An empty folder is taken, and the fork writes no guard.
    std::fs::create_dir(f.home.join("empty")).unwrap();
    ok(f.fork(&[&a1, "--root", "../empty", "--branch", "b"]));
    assert!(
        f.rows("SELECT name FROM config WHERE name='gossil-restore-guard'")
            .is_empty()
    );
    f.verify();
}

#[test]
fn a_fork_whose_locator_is_lost_is_finished_or_removed() {
    // The recoveries of the section "When a fork stops" of docs/cli.md. A lost locator is
    // built again by `open`, which writes the restore guard, and `update NAME` moves the
    // working copy to the branch.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let dir = f.home.join("stopped");
    ok(f.fork(&[&a1, "--root", "../stopped", "--branch", "stopped"]));
    std::fs::remove_dir_all(dir.join(".gossil")).unwrap();
    // The same fork again refuses the name, and writes nothing.
    let before = f.state();
    let err = failed(
        f.fork(&[
            &a1,
            "--root",
            "../again",
            "--branch",
            "stopped",
            "--checkout",
            "again",
        ]),
        1,
    );
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(f.state(), before);
    ok(f.run(
        &dir,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "stopped",
        ],
    ));
    ok(f.run(&dir, &["v", "update", "stopped"]));
    assert_eq!(
        (read(&dir, "src/a.rs"), read(&dir, PLAN)),
        ("a1\n".into(), "n1\n".into())
    );
    // That open wrote the guard, and `backup --restore-done --yes` clears it.
    assert_eq!(
        f.rows("SELECT CAST(count(*) AS TEXT) FROM config WHERE name='gossil-restore-guard'"),
        ["1"]
    );
    ok(f.run(
        &f.home,
        &[
            "v",
            "backup",
            "--repository",
            &f.repo_text(),
            "--restore-done",
            "--yes",
        ],
    ));
    assert!(
        f.rows("SELECT name FROM config WHERE name='gossil-restore-guard'")
            .is_empty()
    );
    f.verify();
    // Or remove it: close the working copy and close the branch. The name is then free.
    ok(f.run(&dir, &["v", "close", "--force"]));
    ok(f.w(&["v", "branch", "close", "stopped"]));
    assert!(
        f.rows("SELECT checkout_id FROM g_checkout WHERE checkout_id='stopped'")
            .is_empty()
    );
    ok(f.fork(&[
        &a1,
        "--root",
        "../other",
        "--branch",
        "stopped",
        "--checkout",
        "other",
    ]));
    f.verify();
}

#[test]
fn a_fork_at_an_open_leaf_keeps_its_notes_through_a_pin() {
    // CBR-T43.
    let f = Fixture::new();
    let [_, _, a2, n2] = f.example();
    let side = f.home.join("side");
    let f0 = new_branch(&ok(f.fork(&["--root", "../side", "--branch", "side"])));
    assert_eq!(f.parent(&f0), a2);
    write(&f.w, PLAN, "n2b\n");
    let (_, n2b) = recorded(&ok(f.w(&["v", "commit", "-m", "plan"])));
    let pin = f.naming(&f0);
    assert_eq!(pin.len(), 1, "{pin:?}");
    assert_eq!(f.parent(&pin[0]), n2);
    assert_eq!(f.naming(&a2), [n2, n2b.unwrap()]);
    ok(f.run(&side, &["v", "update"]));
    assert_eq!(read(&side, PLAN), "n2\n");
    f.verify();
}

#[test]
fn a_version_with_a_purged_working_file_is_refused_before_any_write() {
    // A fork must refuse a version that no working copy can show, as `update` does, and
    // not write a branch whose update can never pass.
    let f = Fixture::new();
    f.example();
    write(&f.w, "s.txt", "secret\n");
    ok(f.w(&["v", "add", "--path", "s.txt"]));
    let (p1, _) = recorded(&ok(f.w(&["v", "commit", "-m", "P1", "--branch", "priv"])));
    let p1 = p1.unwrap();
    ok(f.w(&["v", "rm", "--path", "s.txt"]));
    ok(f.w(&["v", "commit", "-m", "P2"]));
    ok(f.w(&["v", "purge", "files", "s.txt", "--yes"]));
    let before = f.state();
    let err = failed(f.fork(&[&p1, "--root", "../pf", "--branch", "pf"]), 1);
    assert!(err.contains("which gos v purge removed"), "{err}");
    assert_eq!(f.state(), before);
    assert!(!f.home.join("pf").exists());
    f.verify();
}

#[test]
fn the_edges_of_dir_and_of_the_options_refuse_and_write_nothing() {
    // Each refusal of a path or an option exits 1, writes nothing and leaves no folder.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    std::os::unix::fs::symlink(f.home.join("nowhere"), f.home.join("dangling")).unwrap();
    std::fs::write(f.home.join("plain"), "x").unwrap();
    let locked = f.home.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::create_dir_all(f.home.join("marked/.gossil")).unwrap();
    let long = "i".repeat(1025);
    let before = f.state();
    let cases: Vec<(Vec<&str>, &str)> = vec![
        (
            vec!["--root", "../dangling", "--branch", "e1"],
            "--root ../dangling",
        ),
        (
            vec!["--root", "../missing/..", "--branch", "e2"],
            "no folder name",
        ),
        (
            vec!["--root", "../plain/x", "--branch", "e3"],
            "Not a directory",
        ),
        (
            vec!["--root", "../marked/new", "--branch", "e4"],
            "holds it",
        ),
        (
            vec!["--root", "../e5", "--branch", "e5", "--checkout", &long],
            "an ID has 1 to 1024 bytes",
        ),
    ];
    for (args, words) in &cases {
        let mut all = vec![a1.as_str()];
        all.extend_from_slice(args);
        let err = failed(f.fork(&all), 1);
        assert!(err.contains(words), "{args:?}: {err}");
        assert_eq!(f.state(), before, "{args:?}");
    }
    assert!(!f.home.join("marked/new").exists() && !f.home.join("e5").exists());
    // A folder that the user may not search refuses before any write.
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o000)).unwrap();
    let out = f.fork(&[&a1, "--root", "../locked/x", "--branch", "e6"]);
    std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    failed(out, 1);
    assert_eq!(f.state(), before);
    // A folder that the user may read but not search refuses before any write.
    let closed = f.home.join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let out = f.fork(&[&a1, "--root", "../closed", "--branch", "e7"]);
    std::fs::set_permissions(&closed, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    failed(out, 1);
    assert_eq!(f.state(), before);
    // A refusal in the transaction keeps an empty folder that the user made, and removes
    // only the `.gossil` folder of the fork.
    let kept = f.home.join("kept");
    std::fs::create_dir(&kept).unwrap();
    ok(f.w(&["v", "branch", "new", "taken", &a1]));
    let before = f.state();
    let err = failed(
        f.fork(&[
            &a1,
            "--root",
            "../kept",
            "--branch",
            "taken",
            "--checkout",
            "kept",
        ]),
        1,
    );
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(f.state(), before);
    assert!(kept.is_dir() && std::fs::read_dir(&kept).unwrap().next().is_none());
    f.verify();
}

#[test]
fn a_fork_with_a_given_user_prints_no_user_note_and_help_prints_the_usage() {
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    // The fixture sets GOSSIL_USER to `tester`, so another name shows that `--user` wins.
    let out = ok(f.fork(&[
        &a1, "--root", "../given", "--branch", "given", "--user", "gardener",
    ]));
    assert!(!out.contains("User: "), "{out}");
    let hash = new_branch(&out);
    assert_eq!(
        f.rows(&format!(
            "SELECT e.user FROM event e JOIN blob b ON b.rid=e.objid WHERE b.uuid='{hash}'"
        )),
        ["gardener"]
    );
    let help = ok(f.fork(&["--help"]));
    assert!(help.starts_with("Usage: gossil vcs fork"), "{help}");
}

#[test]
fn a_fork_of_a_point_whose_notes_are_those_of_its_code_member_prints_no_note() {
    let f = Fixture::new();
    f.example();
    ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    write(&f.w, "src/a.rs", "a3\n");
    write(&f.w, PLAN, "n3\n");
    let point = point_of(&ok(f.w(&["v", "commit", "-m", "A3"])));
    let out = ok(f.fork(&[&point, "--root", "../same", "--branch", "same"]));
    assert!(!out.contains("gos v revert -r"), "{out}");
    assert_eq!(read(&f.home.join("same"), PLAN), "n3\n");
    f.verify();
}

#[test]
fn a_fork_shares_the_gest_project_and_close_drops_its_binding() {
    // The new working copy shares the one live project of the SQLite file, as `gos i init`
    // there would bind it, so its issue commands work at once.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let project = f.project();
    let roses = f.home.join("roses");
    let out = ok(f.fork(&[&a1, "--root", "../roses", "--branch", "roses"]));
    assert!(
        out.contains(&format!(
            "The new working copy shares the Gest project {}.\n",
            &project[..8]
        )),
        "{out}"
    );
    assert_eq!(
        f.bindings(),
        [
            format!("binding roses {project} {}", roses.display()),
            format!("binding w {project} {}", f.w.display()),
            format!("project roses {project}"),
            format!("project w {project}"),
        ]
    );
    f.verify();
    ok(f.run(
        &roses,
        &["i", "task", "create", "prune the roses", "-d", "body"],
    ));
    for root in [&roses, &f.w] {
        let list = ok(f.run(root, &["i", "task", "list"]));
        assert!(list.contains("prune the roses"), "{list}");
    }
    // A fork refused in its transaction, after the binding, leaves no binding.
    let before = f.state();
    let err = failed(
        f.fork(&[
            &a1,
            "--root",
            "../again",
            "--branch",
            "roses",
            "--checkout",
            "again",
        ]),
        1,
    );
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(f.state(), before);
    assert!(!f.home.join("again").exists());
    // Close drops the binding of the forked working copy, and `w` keeps its own.
    ok(f.run(&roses, &["v", "close"]));
    assert_eq!(
        f.bindings(),
        [
            format!("binding w {project} {}", f.w.display()),
            format!("project w {project}"),
        ]
    );
    assert!(ok(f.w(&["i", "task", "list"])).contains("prune the roses"));
    f.verify();
}

#[test]
fn a_fork_with_no_gest_project_binds_nothing() {
    // With no live project the fork binds nothing and prints no line of a project. A fork
    // from a working copy with no binding still binds the one live project, as `gos i init`
    // in the new working copy would.
    let f = Fixture::bare();
    write(&f.w, "src/a.rs", "a1\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    ok(f.w(&["v", "commit", "-m", "A1"]));
    let plain = f.home.join("plain");
    let out = ok(f.fork(&["--root", "../plain", "--branch", "plain"]));
    assert!(!out.contains("Gest project"), "{out}");
    assert!(f.bindings().is_empty());
    let err = failed(f.run(&plain, &["i", "task", "list"]), 78);
    assert!(err.contains("gos i init"), "{err}");
    f.verify();
    ok(f.w(&["i", "init"]));
    let project = f.project();
    let out = ok(f.run(
        &plain,
        &["v", "fork", "--root", "../later", "--branch", "later"],
    ));
    assert!(out.contains("shares the Gest project"), "{out}");
    let later = f.home.join("later");
    assert_eq!(
        f.rows("SELECT project_id FROM g_checkout_project WHERE checkout_id='later'"),
        [project]
    );
    assert!(
        f.rows("SELECT project_id FROM g_checkout_project WHERE checkout_id='plain'")
            .is_empty()
    );
    ok(f.run(&later, &["i", "task", "list"]));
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

/// No stock clone and no push holds a private fork, its check-in, its notes, its working
/// copy or the ID of the Gest project, and each holds the check-in of a shared fork
/// (CBR-T39).
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_holds_a_shared_fork_and_no_private_one() {
    let f = Fixture::new();
    let pushed = f.home.join("pushed");
    fossil(
        &f.home,
        &f.home,
        &["clone", &f.repo_text(), pushed.to_str().unwrap()],
    );
    let [a1, _, _, _] = f.example();
    let r0 = new_branch(&ok(
        f.fork(&[&a1, "--root", "../roses", "--branch", "roses"])
    ));
    let h0 = new_branch(&ok(
        f.fork(&[&a1, "--root", "../herbs", "--branch", "herbs"])
    ));
    let roses = f.home.join("roses");
    write(&roses, "src/a.rs", "rose code\n");
    write(&roses, PLAN, "rose notes\n");
    let (r1, n5) = recorded(&ok(f.run(&roses, &["v", "commit", "-m", "R1"])));
    let s0 = new_branch(&ok(f.fork(&[
        &a1, "--root", "../share", "--branch", "share", "--scope", "shared",
    ])));
    let secrets = [
        f.project(),
        "roses".to_owned(),
        "herbs".to_owned(),
        "rose notes\n".to_owned(),
        "rose code\n".to_owned(),
        r0,
        h0,
        r1.unwrap(),
        n5.unwrap(),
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
        assert!(
            holds(&f.home, &clone, &s0),
            "{} lacks the shared fork",
            clone.display()
        );
    }
    fossil(
        &f.home,
        &f.home,
        &["push", pushed.to_str().unwrap(), "-R", &f.repo_text()],
    );
    for secret in &secrets {
        assert!(!holds(&f.home, &pushed, secret), "the push holds {secret}");
    }
    assert!(holds(&f.home, &pushed, &s0));
    let listed = fossil(
        &f.home,
        &f.home,
        &["branch", "list", "-a", "-R", &f.repo_text()],
    );
    assert!(
        listed.contains("#  roses") && listed.contains("   share\n"),
        "{listed}"
    );
    f.verify();
}

/// A fork refuses, before any write, a version whose tree `update` refuses, such as a
/// stock check-in of a path in a folder `.GOSSIL`, so it never writes a branch that no
/// update can open.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn a_version_that_update_refuses_is_refused_before_any_write() {
    let f = Fixture::new();
    f.example();
    let stock = f.home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    fossil(&f.home, &stock, &["open", &f.repo_text(), "--force"]);
    write(&stock, "x/.GOSSIL/b", "b\n");
    fossil(&f.home, &stock, &["add", "x/.GOSSIL/b"]);
    fossil(
        &f.home,
        &stock,
        &[
            "commit",
            "-m",
            "reserved",
            "--user",
            "tester",
            "--no-warnings",
        ],
    );
    fossil(&f.home, &stock, &["close", "--force"]);
    let reserved = f.rows(
        "SELECT b.uuid FROM event e JOIN blob b ON b.rid=e.objid WHERE e.type='ci' ORDER BY e.mtime DESC LIMIT 1",
    )[0]
        .clone();
    f.verify();
    let before = f.state();
    for args in [
        vec![reserved.as_str(), "--root", "../r1", "--branch", "r1"],
        vec![
            reserved.as_str(),
            "--root",
            "../r2",
            "--branch",
            "r2",
            "--scope",
            "shared",
        ],
    ] {
        let err = failed(f.fork(&args), 1);
        assert!(err.contains(".GOSSIL"), "{err}");
        assert!(!err.contains("the fork made the branch"), "{err}");
        assert_eq!(f.state(), before, "{args:?}");
    }
    assert!(!f.home.join("r1").exists() && !f.home.join("r2").exists());
    f.verify();
}
