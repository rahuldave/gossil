//! Check the compartment branches of slice 1 of the compartment branches amendment,
//! through fresh processes.
//!
//! In Gossil alone each check-in C of a compartment names one check-in of the code in its
//! code card, and goes on the compartment branch of the branch of that check-in. A working
//! copy shows the paired C of its head, the newest C that names the head or one of its
//! first-parent ancestors. Beside Git the built behaviour stays, with a card that records
//! the commit of `HEAD`. Each test names the cases CBR-T01 to CBR-T34 that it checks, the cases CBR-T07 and
//! CBR-T19 of slice 2, and the cases CBR-T18 and CBR-T24 of slice 3, the purge.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// The plan, a working file of the compartment `agent`.
const PLAN: &str = ".agents/plan.md";

/// A fixture home with a repository, the working copy `w` at `w/`, and the compartment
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

    /// Make the SQLite file and open `w`, with no compartment.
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
        fixture.open("w");
        fixture
    }

    /// The SQLite file as text.
    fn repo_text(&self) -> String {
        self.repo.to_str().unwrap().to_owned()
    }

    /// Open a new working copy at `home/NAME`, and give its root.
    fn open(&self, name: &str) -> PathBuf {
        let root = self.home.join(name);
        std::fs::create_dir_all(&root).unwrap();
        ok(self.run(
            &self.home,
            &[
                "v",
                "open",
                "--repository",
                &self.repo_text(),
                "--checkout",
                name,
                "--root",
                root.to_str().unwrap(),
            ],
        ));
        root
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

    /// The count of C.
    fn cs(&self) -> usize {
        self.rows("SELECT CAST(count(*) AS TEXT) FROM g_code_card")[0]
            .parse()
            .unwrap()
    }

    /// Commit in `w`, and give the code check-in and the C that it recorded.
    fn commit(&self, root: &Path, args: &[&str]) -> (Option<String>, Option<String>) {
        let mut all = vec!["v", "commit", "-m", "change"];
        all.extend_from_slice(args);
        let out = ok(self.run(root, &all));
        recorded(&out)
    }

    /// The A1 and A2 of the owner's example: the code `src/a.rs` and the plan, each
    /// committed twice on `trunk`. Gives A1, N1, A2 and N2.
    fn example(&self) -> [String; 4] {
        write(&self.w, "src/a.rs", "a1\n");
        write(&self.w, PLAN, "n1\n");
        ok(self.w(&["v", "add", "--path", "src/a.rs", "--path", PLAN]));
        let (a1, n1) = self.commit(&self.w, &[]);
        write(&self.w, "src/a.rs", "a2\n");
        write(&self.w, PLAN, "n2\n");
        let (a2, n2) = self.commit(&self.w, &[]);
        [a1.unwrap(), n1.unwrap(), a2.unwrap(), n2.unwrap()]
    }

    /// The rewind of CBR-T01 after the example: B1 on `B` from A1, with N3. Gives B1 and
    /// N3.
    fn rewind(&self, a1: &str) -> (String, String) {
        ok(self.w(&["v", "update", a1]));
        write(&self.w, "src/a.rs", "b1\n");
        write(&self.w, PLAN, "n3\n");
        let (b1, n3) = self.commit(&self.w, &["--branch", "B"]);
        (b1.unwrap(), n3.unwrap())
    }
}

/// Give the code check-in and the C in the output of a commit.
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

/// Run several SQL statements on the SQLite file, as a hand edit does.
fn edit(repo: &Path, sql: &str) {
    let repo = repo.to_owned();
    let sql = sql.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            database
                .connect()
                .unwrap()
                .execute_batch(&sql)
                .await
                .unwrap();
        });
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

/// Give the hash of each entry of the NDJSON of `timeline`.
fn timeline_hashes(out: &str) -> Vec<String> {
    out.lines()
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            value["hash"].as_str().unwrap().to_owned()
        })
        .collect()
}

#[test]
fn the_rewind_starts_a_branch_with_the_notes_of_its_start() {
    // CBR-T01 and CBR-T02.
    let f = Fixture::new();
    let [a1, n1, a2, n2] = f.example();
    let id = f.agent();
    assert_eq!(f.card(&n1), a1);
    assert_eq!(f.card(&n2), a2);
    assert_eq!(f.branch(&n2), format!("gossil-compartment/{id}/trunk"));
    ok(f.w(&["v", "update", &a1]));
    assert_eq!(read(&f.w, PLAN), "n1\n");
    let (b1, n3) = f.rewind(&a1);
    assert_eq!(f.branch(&b1), "B");
    assert_eq!(f.branch(&n3), format!("gossil-compartment/{id}/B"));
    assert_eq!(f.parent(&n3), n1);
    assert_eq!(f.card(&n3), b1);
    assert_eq!(f.naming(&a2), std::slice::from_ref(&n2));
    f.verify();
    // CBR-T02: each move takes the code and the notes of its version.
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("a2\n".into(), "n2\n".into())
    );
    ok(f.w(&["v", "update", "B"]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("b1\n".into(), "n3\n".into())
    );
    ok(f.w(&["v", "update", &a1]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("a1\n".into(), "n1\n".into())
    );
    ok(f.w(&["v", "update", "B"]));
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent"]));
    assert_eq!(timeline_hashes(&out), [n3.clone(), n1.clone()]);
    assert!(out.contains(&format!("\"code\":\"{b1}\"")), "{out}");
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-r", "trunk"]));
    assert_eq!(timeline_hashes(&out), [n2, n1]);
    // A plain timeline names the code check-in of each C, and branch list leaves out
    // the compartment branches.
    let out = ok(f.w(&["v", "timeline", "--format", "text"]));
    assert!(
        out.contains(&format!("compartment: agent code: {}", &b1[..10])),
        "{out}"
    );
    let out = ok(f.w(&["v", "branch", "list"]));
    assert!(!out.contains("gossil-compartment"), "{out}");
    f.verify();
}

#[test]
fn notes_alone_at_an_old_version_need_a_branch() {
    // CBR-T03.
    let f = Fixture::new();
    let [a1, n1, _, _] = f.example();
    ok(f.w(&["v", "update", &a1]));
    write(&f.w, PLAN, "n-e\n");
    let before = f.cs();
    let err = failed(f.w(&["v", "commit", "-m", "plan"]), 1);
    assert!(
        err.contains("would fork") && err.contains("--branch"),
        "{err}"
    );
    assert_eq!(f.cs(), before);
    let (e1, ne) = f.commit(&f.w, &["--branch", "E"]);
    let (e1, ne) = (e1.unwrap(), ne.unwrap());
    assert_eq!(f.branch(&e1), "E");
    assert_eq!(f.card(&ne), e1);
    assert_eq!(f.parent(&ne), n1);
    let out = ok(f.w(&["v", "cat", "-r", &e1, "--path", "src/a.rs"]));
    assert_eq!(out, "a1\n");
    f.verify();
}

#[test]
fn a_commit_of_the_code_alone_keeps_the_paired_notes() {
    // CBR-T04 and CBR-T05.
    let f = Fixture::new();
    let [a1, _, a2, n2] = f.example();
    let (_b1, _n3) = f.rewind(&a1);
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "a3\n");
    let (a3, none) = f.commit(&f.w, &[]);
    let a3 = a3.unwrap();
    assert_eq!(none, None);
    assert!(f.naming(&a3).is_empty());
    ok(f.w(&["v", "update", "B"]));
    ok(f.w(&["v", "update", &a3]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    // CBR-T05: the notes alone at the open leaf.
    write(&f.w, PLAN, "n5\n");
    let (none, n5) = f.commit(&f.w, &[]);
    assert_eq!(none, None);
    let n5 = n5.unwrap();
    assert_eq!(f.card(&n5), a3);
    assert_eq!(f.parent(&n5), n2);
    ok(f.w(&["v", "update", &a2]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    ok(f.w(&["v", "update", &a3]));
    assert_eq!(read(&f.w, PLAN), "n5\n");
    let cat = |version: &str| {
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            version,
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ]))
    };
    assert_eq!(cat(&a2), "n2\n");
    assert_eq!(cat(&a3), "n5\n");
    f.verify();
}

#[test]
fn a_new_branch_keeps_the_notes_of_its_start_by_a_pin() {
    // CBR-T06.
    let f = Fixture::new();
    let [_, _, a2, n2] = f.example();
    let before = f.cs();
    ok(f.w(&["v", "branch", "new", "D", &a2]));
    assert_eq!(f.cs(), before);
    let d1 = f.rows(
        "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.value='D'",
    )[0]
    .clone();
    write(&f.w, PLAN, "n6\n");
    let (_, n6) = f.commit(&f.w, &[]);
    let n6 = n6.unwrap();
    let pins = f.naming(&d1);
    assert_eq!(pins.len(), 1);
    let pin = &pins[0];
    assert_eq!(f.parent(pin), n2);
    assert_eq!(f.branch(pin), format!("gossil-compartment/{}/D", f.agent()));
    assert_eq!(f.parent(&n6), n2);
    assert_eq!(f.cs(), before + 2);
    ok(f.w(&["v", "update", "D"]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    f.verify();
}

#[test]
fn a_capture_counts_each_pin_in_the_generation() {
    // CBR-05a: a capture at a version where two branches start writes two pin C and its
    // own C, and the generation of the working copy counts all three.
    let f = Fixture::new();
    let [_, _, a2, _] = f.example();
    ok(f.w(&["v", "branch", "new", "D1", &a2]));
    ok(f.w(&["v", "branch", "new", "D2", &a2]));
    let generation = |f: &Fixture| -> i64 {
        f.rows("SELECT CAST(generation AS TEXT) FROM g_checkout")[0]
            .parse()
            .unwrap()
    };
    let before = (generation(&f), f.cs());
    let source = f.home.join("source");
    write(&source, "notes.txt", "outside\n");
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "s",
    ]));
    assert_eq!(f.cs(), before.1 + 3);
    assert_eq!(generation(&f), before.0 + 3);
    ok(f.w(&["v", "timeline"]));
    f.verify();
}

#[test]
fn a_point_moves_the_code_and_shows_its_paired_notes() {
    // CBR-T08.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let (_b1, _n3) = f.rewind(&a1);
    ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    write(&f.w, "src/a.rs", "b2\n");
    write(&f.w, PLAN, "n8\n");
    let (b2, n8) = f.commit(&f.w, &[]);
    let (b2, n8) = (b2.unwrap(), n8.unwrap());
    let show = ok(f.w(&["v", "change", "show", "--at", &b2]));
    let point = show
        .split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{show}"))
        .trim_end_matches(':')
        .to_owned();
    ok(f.w(&["v", "update", "trunk"]));
    ok(f.w(&["v", "update", &point]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("b2\n".into(), "n8\n".into())
    );
    assert_eq!(f.card(&n8), b2);
    write(&f.w, PLAN, "n9\n");
    let (_, n9) = f.commit(&f.w, &[]);
    let n9 = n9.unwrap();
    ok(f.w(&["v", "update", "trunk"]));
    let out = ok(f.w(&["v", "update", &point]));
    assert_eq!(read(&f.w, PLAN), "n9\n");
    // Revert takes no point, so the note names the revert of the C of the point.
    assert!(
        out.contains(&format!("gos v cat -r {point}"))
            && out.contains(&format!(
                "to write the bytes of that check-in into each working file of agent that the working copy tracks and that check-in holds, on the current path, run gos v revert -r {n8} --compartment agent"
            ))
            && !out.contains(&format!("revert -r {point}")),
        "{out}"
    );
    assert_eq!(
        f.rows("SELECT head FROM g_checkout_compartment WHERE checkout_id='w'"),
        std::slice::from_ref(&n9)
    );
    // Each form of revert -r with the point refuses with status 1, and writes nothing.
    write(&f.w, PLAN, "edit\n");
    let state = |f: &Fixture| {
        f.rows(
            "SELECT group_concat(x, ';') FROM (SELECT name||'='||quote(value) AS x FROM g_vvar UNION ALL SELECT pathname||'='||quote(rid)||'='||quote(chnged)||'='||quote(mtime) FROM g_vfile UNION ALL SELECT 'undo='||count(*) FROM g_file_undo ORDER BY 1)",
        )
    };
    let before = state(&f);
    for form in [
        vec!["v", "revert", "-r", &point],
        vec!["v", "revert", "-r", &point, "--path", PLAN],
        vec!["v", "revert", "-r", &point, "--compartment", "agent"],
        vec!["v", "revert", "--compartment=main", "-r", &point],
    ] {
        let err = failed(f.w(&form), 1);
        assert!(
            err.contains(&format!(
                "\"{point}\" names a point, which only update, checkout, cat, diff and fork take as a version"
            )),
            "{form:?}: {err}"
        );
        assert_eq!(read(&f.w, PLAN), "edit\n", "{form:?}");
        assert_eq!(state(&f), before, "{form:?}");
    }
    // The revert that the note names writes the notes of the C of the point.
    ok(f.w(&["v", "revert", "-r", &n8, "--compartment", "agent"]));
    assert_eq!(read(&f.w, PLAN), "n8\n");
    f.verify();
}

#[test]
fn a_point_whose_compartment_moves_to_no_check_in_names_only_cat() {
    // A point of a check-in of the code with no notes and a C: the move leaves the
    // compartment at no check-in, where a revert of that compartment writes nothing.
    let f = Fixture::new();
    write(&f.w, "src/a.rs", "a0\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (a0, _) = f.commit(&f.w, &[]);
    let a0 = a0.unwrap();
    write(&f.w, "src/a.rs", "a1\n");
    write(&f.w, PLAN, "n1\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (_, n1) = f.commit(&f.w, &[]);
    let n1 = n1.unwrap();
    let made = ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    let change = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    let linked = ok(f.w(&[
        "v",
        "change",
        "link",
        &change,
        "--checkin",
        &format!("main:{a0}"),
        "--checkin",
        &format!("agent:{n1}"),
    ]));
    let point = linked
        .split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{linked}"))
        .to_owned();
    let out = ok(f.w(&["v", "update", &point]));
    assert!(!f.w.join(PLAN).exists());
    assert!(
        out.contains(&format!(
            "the point {point} names the check-in {n1} of the compartment agent, and the working copy now shows no check-in of agent"
        )) && out.contains(&format!("gos v cat -r {point} --compartment agent --path PATH"))
            && !out.contains("gos v revert"),
        "{out}"
    );
    f.verify();
}

#[test]
fn an_unsaved_edit_of_the_notes_stops_a_move_that_changes_them() {
    // CBR-T09.
    let f = Fixture::new();
    write(&f.w, ".agents/keep.md", "s\n");
    ok(f.w(&["v", "add", "--path", ".agents/keep.md"]));
    let [a1, _, _, _] = f.example();
    let (_b1, _n3) = f.rewind(&a1);
    write(&f.w, PLAN, "edit\n");
    let err = failed(f.w(&["v", "update", "trunk"]), 1);
    assert!(err.contains(PLAN), "{err}");
    assert_eq!(read(&f.w, "src/a.rs"), "b1\n");
    assert_eq!(read(&f.w, PLAN), "edit\n");
    ok(f.w(&["v", "revert", "--path", PLAN]));
    // An edit of a working file that the move does not change stays.
    write(&f.w, ".agents/keep.md", "s2\n");
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(read(&f.w, "src/a.rs"), "a2\n");
    assert_eq!(read(&f.w, PLAN), "n2\n");
    assert_eq!(read(&f.w, ".agents/keep.md"), "s2\n");
    ok(f.w(&["v", "undo"]));
    assert_eq!(read(&f.w, "src/a.rs"), "b1\n");
    assert_eq!(read(&f.w, PLAN), "n3\n");
    f.verify();
}

#[test]
fn a_move_of_one_part_is_gone_and_reads_look_at_other_notes() {
    // CBR-T10.
    let f = Fixture::new();
    let [a1, _, a2, _] = f.example();
    let (b1, n3) = f.rewind(&a1);
    for args in [
        ["v", "update", "--compartment", "agent", a2.as_str()],
        ["v", "checkout", "--compartment", "main", a2.as_str()],
    ] {
        let err = failed(f.w(&args), 69);
        assert!(err.contains("cat -r") && err.contains("revert -r"), "{err}");
    }
    let out = ok(f.w(&[
        "v",
        "cat",
        "-r",
        &a2,
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    assert_eq!(out, "n2\n");
    let out = ok(f.w(&["v", "diff", "-r", &a2, "--compartment", "agent"]));
    assert!(out.contains("-n2") && out.contains("+n3"), "{out}");
    assert_eq!(
        f.rows("SELECT head FROM g_checkout WHERE checkout_id='w'"),
        [b1]
    );
    assert_eq!(
        f.rows("SELECT head FROM g_checkout_compartment WHERE checkout_id='w'"),
        [n3]
    );
}

#[test]
fn revert_brings_other_notes_onto_the_current_path() {
    // CBR-T11.
    let f = Fixture::new();
    let [a1, n1, a2, _] = f.example();
    let (_b1, n3) = f.rewind(&a1);
    ok(f.w(&[
        "v",
        "revert",
        "-r",
        &a2,
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    let (_, n4) = f.commit(&f.w, &[]);
    let n4 = n4.unwrap();
    assert_eq!(f.parent(&n4), n3);
    assert_eq!(f.branch(&n4), format!("gossil-compartment/{}/B", f.agent()));
    ok(f.w(&["v", "revert", "-r", &n1, "--compartment", "agent"]));
    assert_eq!(read(&f.w, PLAN), "n1\n");
    ok(f.w(&["v", "undo"]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    f.verify();
}

#[test]
fn two_working_copies_at_one_leaf_share_the_notes() {
    // CBR-T12.
    let f = Fixture::new();
    write(&f.w, ".agents/other.md", "o1\n");
    let _ = f.example();
    ok(f.w(&["v", "add", "--path", ".agents/other.md"]));
    ok(f.w(&["v", "commit", "-m", "other"]));
    let two = f.open("two");
    assert_eq!(read(&two, PLAN), "n2\n");
    write(&f.w, PLAN, "n-w\n");
    let (_, nw) = f.commit(&f.w, &[]);
    let nw = nw.unwrap();
    let status = ok(f.run(&two, &["v", "status"]));
    assert!(status.contains("behind"), "{status}");
    write(&two, ".agents/other.md", "o2\n");
    let (_, nt) = f.commit(&two, &[]);
    let nt = nt.unwrap();
    assert_eq!(f.parent(&nt), nw);
    assert_eq!(read(&two, PLAN), "n-w\n");
    // An edit of the plan in both: the second commit refuses by name.
    write(&f.w, PLAN, "x\n");
    write(&two, PLAN, "y\n");
    ok(f.w(&["v", "commit", "-m", "x"]));
    let err = failed(f.run(&two, &["v", "commit", "-m", "y"]), 1);
    assert!(err.contains(PLAN), "{err}");
    f.verify();
}

#[test]
fn working_copies_on_two_branches_keep_their_own_notes() {
    // CBR-T13.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let (_b1, n3) = f.rewind(&a1);
    let e = f.open("e");
    ok(f.run(&e, &["v", "update", &a1]));
    write(&e, PLAN, "ne\n");
    let (_, ne) = f.commit(&e, &["--branch", "E"]);
    let ne = ne.unwrap();
    write(&f.w, PLAN, "nb\n");
    let (_, nb) = f.commit(&f.w, &[]);
    let nb = nb.unwrap();
    assert_eq!(f.parent(&nb), n3);
    write(&e, PLAN, "ne2\n");
    let (_, ne2) = f.commit(&e, &[]);
    assert_eq!(f.parent(&ne2.unwrap()), ne);
    assert_eq!(read(&f.w, PLAN), "nb\n");
    assert_eq!(read(&e, PLAN), "ne2\n");
    f.verify();
}

#[test]
fn a_capture_names_the_head_at_an_open_leaf_only() {
    // CBR-T14.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let (b1, _n3) = f.rewind(&a1);
    let source = f.home.join("source");
    write(&source, "notes.txt", "outside\n");
    let out = ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "s",
    ]));
    let c = hash_of(
        out.lines()
            .find(|line| line.starts_with("Captured"))
            .unwrap_or_else(|| panic!("{out}")),
    );
    assert_eq!(f.card(&c), b1);
    ok(f.w(&["v", "update", &a1]));
    let err = failed(
        f.w(&[
            "v",
            "capture",
            "--from",
            source.to_str().unwrap(),
            "--as",
            "t",
        ]),
        1,
    );
    assert!(
        err.contains("gos v branch new NAME current") && err.contains("gos v update NAME"),
        "{err}"
    );
    f.verify();
}

#[test]
fn the_proof_refuses_broken_cards() {
    // CBR-T17, for the rules that a hand edit of the derived table and of the tag rows
    // can break.
    let f = Fixture::new();
    let [a1, _, a2, n2] = f.example();
    let (b1, n3) = f.rewind(&a1);
    let copy = |name: &str| {
        let path = f.home.join(name);
        std::fs::copy(&f.repo, &path).unwrap();
        path
    };
    let verify = |repo: &Path| {
        let out = f.run(
            &f.home,
            &["v", "verify", "--repository", repo.to_str().unwrap()],
        );
        assert!(!out.status.success());
        String::from_utf8(out.stderr).unwrap()
    };
    // A row of the table that differs from the card.
    let repo = copy("differs.gossil");
    edit(
        &repo,
        &format!(
            "UPDATE g_code_card SET code='{a2}' WHERE rid=(SELECT rid FROM blob WHERE uuid='{n3}')"
        ),
    );
    let err = verify(&repo);
    assert!(err.contains(&n3) && err.contains("g_code_card"), "{err}");
    // A row of a check-in that is no C.
    let repo = copy("extra.gossil");
    edit(
        &repo,
        &format!(
            "INSERT INTO g_code_card(rid,compartment_id,kind,code) SELECT rid,'{}','code','{a1}' FROM blob WHERE uuid='{b1}'",
            f.agent()
        ),
    );
    let err = verify(&repo);
    assert!(err.contains(&b1) || err.contains("code card"), "{err}");
    // A C with no row.
    let repo = copy("missing.gossil");
    edit(
        &repo,
        &format!("DELETE FROM g_code_card WHERE rid=(SELECT rid FROM blob WHERE uuid='{n2}')"),
    );
    let err = verify(&repo);
    assert!(err.contains(&n2), "{err}");
}

#[test]
fn notes_at_the_root_pair_with_the_root() {
    // CBR-T29.
    let f = Fixture::new();
    write(&f.w, PLAN, "n0\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (none, n0) = f.commit(&f.w, &[]);
    assert_eq!(none, None);
    let n0 = n0.unwrap();
    let root = f.rows("SELECT head FROM g_checkout WHERE checkout_id='w'")[0].clone();
    assert_eq!(f.card(&n0), root);
    ok(f.w(&["v", "update"]));
    assert_eq!(read(&f.w, PLAN), "n0\n");
    f.verify();
}

#[test]
fn a_branch_with_code_first_starts_its_notes_at_the_first_note() {
    // CBR-T30 and CBR-T23.
    let f = Fixture::new();
    let [a1, n1, _, _] = f.example();
    ok(f.w(&["v", "update", &a1]));
    write(&f.w, "src/a.rs", "b1\n");
    let (b1, none) = f.commit(&f.w, &["--branch", "B"]);
    let b1 = b1.unwrap();
    assert_eq!(none, None);
    assert!(f.naming(&b1).is_empty());
    write(&f.w, "src/a.rs", "b2\n");
    write(&f.w, PLAN, "nb2\n");
    let (b2, c) = f.commit(&f.w, &[]);
    let (b2, c) = (b2.unwrap(), c.unwrap());
    assert_eq!(f.card(&c), b2);
    assert_eq!(f.parent(&c), n1);
    let id = f.agent();
    let manifest = ok(f.w(&[
        "v",
        "cat",
        "-r",
        &c,
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    assert_eq!(manifest, "nb2\n");
    let cards = f.rows(&format!(
        "SELECT t.tagname FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE b.uuid='{c}' AND x.srcid=x.rid AND x.tagtype>0 ORDER BY t.tagname"
    ));
    assert!(
        cards.contains(&"branch".to_owned())
            && cards.contains(&format!("sym-gossil-compartment/{id}/B")),
        "{cards:?}"
    );
    f.verify();
}

#[test]
fn a_pin_with_no_notes_yet_holds_no_file() {
    // CBR-T23.
    let f = Fixture::new();
    write(&f.w, "src/a.rs", "a1\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (a1, _) = f.commit(&f.w, &[]);
    let a1 = a1.unwrap();
    write(&f.w, "src/a.rs", "b1\n");
    let (b1, _) = f.commit(&f.w, &["--branch", "B"]);
    let b1 = b1.unwrap();
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, PLAN, "n1\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (_, n1) = f.commit(&f.w, &[]);
    assert_eq!(f.card(&n1.unwrap()), a1);
    let pins = f.naming(&b1);
    assert_eq!(pins.len(), 1);
    let files = f.rows(&format!(
        "SELECT CAST(count(*) AS TEXT) FROM mlink m JOIN blob b ON b.rid=m.mid WHERE b.uuid='{}'",
        pins[0]
    ));
    assert_eq!(files, ["0"]);
    ok(f.w(&["v", "update", "B"]));
    assert!(!f.w.join(PLAN).exists());
    f.verify();
}

#[test]
fn a_purge_of_old_notes_keeps_old_code_open() {
    // CBR-T18, with the plan on two compartment branches.
    let f = Fixture::new();
    let [a1, n1, a2, n2] = f.example();
    let (_, n3) = f.rewind(&a1);
    ok(f.w(&["v", "rm", "--path", PLAN]));
    std::fs::remove_file(f.w.join(PLAN)).unwrap();
    let (_, gone) = f.commit(&f.w, &[]);
    assert!(gone.is_some());
    let done = ok(f.w(&["v", "purge", "files", PLAN, "--yes"]));
    for c in [&n1, &n2, &n3] {
        assert!(done.contains(&format!("  commit  {c}\n")), "{done}");
    }
    f.verify();
    let moved = ok(f.w(&["v", "update", &a2]));
    assert!(!f.w.join(PLAN).exists(), "{moved}");
    let status = ok(f.w(&["v", "status"]));
    assert!(status.contains(&format!("{PLAN}: purged on ")), "{status}");
    assert!(
        status.contains(&format!("Compartment agent at check-in {n2}:")),
        "{status}"
    );
    write(&f.w, ".agents/other.md", "other\n");
    ok(f.w(&["v", "add", "--path", ".agents/other.md"]));
    let (code, next) = f.commit(&f.w, &[]);
    assert_eq!(code, None);
    let next = next.unwrap();
    assert_eq!(f.card(&next), a2);
    assert_eq!(f.parent(&next), n2);
    let read = failed(f.w(&["v", "cat", "-r", &next, "--path", PLAN]), 1);
    assert!(!read.contains("purged on"), "{read}");
    ok(f.w(&["v", "update", &a1]));
    assert!(!f.w.join(PLAN).exists());
    f.verify();
}

#[test]
fn the_pin_of_a_new_branch_after_a_purge_names_no_purged_artifact() {
    // CBR-T24, with `branch new`; the ignored oracle of `tests/purge_compartment_cli.rs`
    // adds stock `fossil branch new` and `fossil open`.
    let f = Fixture::new();
    write(&f.w, "src/a.rs", "a1\n");
    write(&f.w, ".agents/keep.md", "keep\n");
    write(&f.w, PLAN, "secret plan\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", ".agents"]));
    let (a1, n1) = f.commit(&f.w, &[]);
    let (a1, n1) = (a1.unwrap(), n1.unwrap());
    ok(f.w(&["v", "rm", "--path", PLAN]));
    std::fs::remove_file(f.w.join(PLAN)).unwrap();
    let (b1, _) = f.commit(&f.w, &["--branch", "B"]);
    assert!(f.naming(&b1.unwrap()).len() == 1);
    ok(f.w(&["v", "purge", "files", PLAN, "--yes"]));
    ok(f.w(&["v", "branch", "new", "F", &a1]));
    let f1 = f.rows(
        "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.value='F'",
    )[0]
    .clone();
    ok(f.w(&["v", "update", "trunk"]));
    assert!(!f.w.join(PLAN).exists());
    // A new plan is a pending add at the purged path, which the commit records.
    write(&f.w, PLAN, "fresh plan\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (_, fresh) = f.commit(&f.w, &[]);
    assert_eq!(f.card(&fresh.unwrap()), a1);
    let pins = f.naming(&f1);
    assert_eq!(pins.len(), 1);
    let pin = &pins[0];
    assert_eq!(f.parent(pin), n1);
    let refusal = failed(
        f.w(&[
            "v",
            "cat",
            "-r",
            pin,
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ]),
        1,
    );
    assert!(!refusal.contains("purged on"), "{refusal}");
    assert_eq!(
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            pin,
            "--compartment",
            "agent",
            "--path",
            ".agents/keep.md"
        ])),
        "keep\n"
    );
    ok(f.w(&["v", "update", "F"]));
    assert!(!f.w.join(PLAN).exists());
    assert_eq!(read(&f.w, ".agents/keep.md"), "keep\n");
    f.verify();
}

#[test]
fn a_shared_branch_of_notes_alone_is_refused() {
    // CBR-T25.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    ok(f.w(&["v", "update", &a1]));
    write(&f.w, PLAN, "r\n");
    let before = f.rows("SELECT CAST(count(*) AS TEXT) FROM blob");
    failed(
        f.w(&[
            "v", "commit", "-m", "r", "--branch", "R", "--scope", "shared",
        ]),
        69,
    );
    assert_eq!(f.rows("SELECT CAST(count(*) AS TEXT) FROM blob"), before);
}

/// Run `git` in a folder, with a fixed author.
fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn beside_git_the_notes_keep_one_branch_and_record_head() {
    // CBR-T28 and CBR-T32.
    let f = Fixture::new();
    git(&f.w, &["init", "-q"]);
    write(&f.w, PLAN, "g1\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    // CBR-T32: an unborn HEAD.
    let before = f.cs();
    let err = failed(f.w(&["v", "commit", "-m", "plan"]), 78);
    assert!(err.contains("git commit"), "{err}");
    assert_eq!(f.cs(), before);
    write(&f.w, "README", "r\n");
    git(&f.w, &["add", "README"]);
    git(&f.w, &["commit", "-q", "-m", "one"]);
    let head = git(&f.w, &["rev-parse", "HEAD"]).trim().to_owned();
    let (none, c) = f.commit(&f.w, &[]);
    assert_eq!(none, None);
    let c = c.unwrap();
    assert_eq!(f.branch(&c), format!("gossil-compartment/{}", f.agent()));
    assert_eq!(f.card(&c), head);
    assert_eq!(
        f.rows(&format!(
            "SELECT kind FROM g_code_card k JOIN blob b ON b.rid=k.rid WHERE b.uuid='{c}'"
        )),
        ["git"]
    );
    write(&f.w, PLAN, "g2\n");
    let (_, c2) = f.commit(&f.w, &[]);
    assert_eq!(f.parent(&c2.unwrap()), c);
    f.verify();
    // `revert -r` with no `--compartment` takes a version of the code, as built.
    let root = f.rows(
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    let err = failed(f.w(&["v", "revert", "-r", &root, "--path", PLAN]), 1);
    assert!(err.contains("has no file"), "{err}");
}

#[test]
fn a_git_folder_that_git_cannot_read_stops_a_commit_of_the_notes() {
    // CBR-T32: a `.git` that is no repository gives no commit to record.
    let f = Fixture::new();
    std::fs::create_dir(f.w.join(".git")).unwrap();
    write(&f.w, PLAN, "p\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let err = failed(f.w(&["v", "commit", "-m", "plan"]), 1);
    assert!(
        err.contains("could not read HEAD of the Git worktree"),
        "{err}"
    );
    assert_eq!(f.cs(), 0);
}

#[test]
fn a_root_that_gains_or_loses_git_refuses_each_write() {
    // CBR-T33.
    let f = Fixture::new();
    let _ = f.example();
    std::fs::create_dir(f.w.join(".git")).unwrap();
    write(&f.w, PLAN, "x\n");
    let err = failed(f.w(&["v", "commit", "-m", "x"]), 1);
    assert!(
        err.contains("gos v close") && err.contains("gos v open") && err.contains("gained .git"),
        "{err}"
    );
    let err = failed(f.w(&["v", "revert"]), 1);
    assert!(err.contains("gained .git"), "{err}");
    std::fs::remove_dir(f.w.join(".git")).unwrap();
    ok(f.w(&["v", "revert"]));
    // A working copy over a Git worktree whose .git goes away.
    let g = f.home.join("g");
    std::fs::create_dir(&g).unwrap();
    git(&g, &["init", "-q"]);
    f.open("g");
    write(&g, "README", "r\n");
    git(&g, &["add", "README"]);
    git(&g, &["commit", "-q", "-m", "one"]);
    write(&g, ".agents/g.md", "g\n");
    ok(f.run(&g, &["v", "add", "--path", ".agents/g.md"]));
    ok(f.run(&g, &["v", "commit", "-m", "g"]));
    std::fs::rename(g.join(".git"), f.home.join("aside.git")).unwrap();
    let err = failed(f.run(&g, &["v", "commit", "-m", "g"]), 1);
    assert!(err.contains("lost .git"), "{err}");
    ok(f.run(&g, &["v", "close", "--force"]));
}

/// Run the pinned Fossil in a folder, with the fixture home.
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

/// Stock Fossil reads the check-ins C of the compartment branches, and no clone and no
/// push holds one (CBR-T15 and CBR-T16). Stock check-ins on a fork of `trunk` take notes
/// on each leaf, and the compartment branch of `trunk` then has two open leaves
/// (CBR-T22).
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_reads_the_compartment_branches_and_no_clone_holds_one() {
    let f = Fixture::new();
    let pushed = f.home.join("pushed");
    fossil(
        &f.home,
        &f.home,
        &["clone", &f.repo_text(), pushed.to_str().unwrap()],
    );
    let [a1, _, a2, _] = f.example();
    let (b1, n3) = f.rewind(&a1);
    let id = f.agent();
    let secrets = [
        "n3\n".to_owned(),
        format!("gossil-compartment/{id}"),
        "gossil-code".to_owned(),
        n3.clone(),
        b1.clone(),
    ];
    // CBR-T16: a rebuild of a copy reads each C, and an open at N3 gives its notes.
    let integrity = f.home.join("integrity");
    std::fs::copy(&f.repo, &integrity).unwrap();
    let checked = fossil(
        &f.home,
        &f.home,
        &["test-integrity", "-R", integrity.to_str().unwrap()],
    );
    assert!(checked.contains("0 errors"), "{checked}");
    let rebuilt = f.home.join("rebuilt");
    std::fs::copy(&f.repo, &rebuilt).unwrap();
    fossil(
        &f.home,
        &f.home,
        &["rebuild", "-R", rebuilt.to_str().unwrap()],
    );
    let opened = f.home.join("opened");
    std::fs::create_dir(&opened).unwrap();
    fossil(
        &f.home,
        &opened,
        &["open", rebuilt.to_str().unwrap(), &n3, "--force"],
    );
    assert_eq!(read(&opened, PLAN), "n3\n");
    // CBR-T15: no clone and no push holds a C.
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
        assert!(holds(&f.home, &clone, "a2\n"), "{}", clone.display());
    }
    fossil(
        &f.home,
        &f.home,
        &["push", pushed.to_str().unwrap(), "-R", &f.repo_text()],
    );
    for secret in &secrets {
        assert!(!holds(&f.home, &pushed, secret), "the push holds {secret}");
    }
    // CBR-T22: two stock children of A2 fork `trunk`, and each leaf takes notes.
    ok(f.w(&["v", "update", "trunk"]));
    let stock = f.home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    fossil(&f.home, &stock, &["open", &f.repo_text(), &a2, "--force"]);
    write(&stock, "src/a.rs", "stock one\n");
    fossil(
        &f.home,
        &stock,
        &["commit", "-m", "s1", "--allow-fork", "--no-warnings"],
    );
    fossil(&f.home, &stock, &["update", &a2]);
    write(&stock, "src/a.rs", "stock two\n");
    fossil(
        &f.home,
        &stock,
        &["commit", "-m", "s2", "--allow-fork", "--no-warnings"],
    );
    fossil(&f.home, &stock, &["close", "--force"]);
    let leaves = f.rows(&format!(
        "SELECT b.uuid FROM leaf l JOIN blob b ON b.rid=l.rid JOIN plink p ON p.cid=l.rid JOIN blob q ON q.rid=p.pid WHERE q.uuid='{a2}'"
    ));
    assert_eq!(leaves.len(), 2, "{leaves:?}");
    for (leaf, notes) in leaves.iter().zip(["on s1\n", "on s2\n"]) {
        ok(f.w(&["v", "update", leaf]));
        write(&f.w, PLAN, notes);
        let (_, c) = f.commit(&f.w, &[]);
        assert_eq!(&f.card(&c.unwrap()), leaf);
    }
    let open = f.rows(&format!(
        "SELECT CAST(count(*) AS TEXT) FROM leaf l JOIN tagxref x ON x.rid=l.rid AND x.tagid=8 AND x.tagtype>0 WHERE x.value='gossil-compartment/{id}/trunk'"
    ));
    assert_eq!(open, ["2"]);
    f.verify();
}

/// The path of the notes of the compartment `notes`.
const NOTE: &str = "n/p.md";

/// A fixture whose `trunk` holds `n/p.md` as code, from before `gos v compartment new`
/// made the compartment `notes` with the pattern `n/*`, as a pulled stock check-in does.
/// The working copy `w` is then at A on the branch `B`, whose C N holds `n/p.md` for
/// `notes`. Gives the fixture, the code check-in X of `trunk`, A and N.
fn plan_as_code() -> (Fixture, String, String, String) {
    let temp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(temp.path()).unwrap();
    let f = Fixture {
        _temp: temp,
        w: home.join("w"),
        repo: home.join("repo.gossil"),
        home,
    };
    ok(f.run(&f.home, &["v", "init", &f.repo_text()]));
    f.open("w");
    write(&f.w, NOTE, "code\n");
    ok(f.w(&["v", "add", "--path", NOTE]));
    let (x, _) = f.commit(&f.w, &[]);
    let x = x.unwrap();
    let root = f.parent(&x);
    ok(f.w(&["v", "update", &root]));
    ok(f.w(&["i", "init"]));
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "n/*"]));
    write(&f.w, "src/a.rs", "a\n");
    write(&f.w, NOTE, "notes\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", NOTE]));
    let out = ok(f.w(&["v", "commit", "-m", "change", "--branch", "B"]));
    let n = out
        .lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment notes: "))
        .map(hash_of);
    let (a, _) = recorded(&out);
    (f, x, a.unwrap(), n.unwrap())
}

#[test]
fn a_version_that_holds_a_path_of_the_notes_as_code_holds_the_notes_back() {
    // CBR-T26: the move takes the path as code, and `notes` stays at no C.
    let (f, x, a, n) = plan_as_code();
    let out = ok(f.w(&["v", "update", &x]));
    assert!(out.contains("notes at no check-in"), "{out}");
    assert!(out.contains("stays at no check-in"), "{out}");
    assert_eq!(read(&f.w, NOTE), "code\n");
    assert!(f.rows("SELECT head FROM g_checkout_compartment").is_empty());
    assert_eq!(
        f.rows("SELECT pathname FROM g_vfile WHERE compartment IS NULL ORDER BY pathname"),
        [NOTE]
    );
    f.verify();
    // A move to a version whose code lacks the path, then a plain update, ends the state.
    let out = ok(f.w(&["v", "update", &a]));
    assert!(out.contains("notes stays at no check-in"), "{out}");
    let out = ok(f.w(&["v", "update"]));
    assert!(out.contains(&format!("notes at {}", &n[..10])), "{out}");
    assert_eq!(read(&f.w, NOTE), "notes\n");
    assert_eq!(
        f.rows("SELECT head FROM g_checkout_compartment"),
        std::slice::from_ref(&n)
    );
    f.verify();
    // Undo of a move into the state brings the notes back.
    ok(f.w(&["v", "update", &x]));
    ok(f.w(&["v", "undo"]));
    assert_eq!(read(&f.w, NOTE), "notes\n");
    assert_eq!(f.rows("SELECT head FROM g_checkout_compartment"), [n]);
    f.verify();
    // An unsaved edit of the plan stops the move, and is kept.
    write(&f.w, NOTE, "edited\n");
    failed(f.w(&["v", "update", &x]), 1);
    assert_eq!(read(&f.w, NOTE), "edited\n");
    // An rm of the code path and a commit end the state, and keep the working file.
    ok(f.w(&["v", "revert"]));
    ok(f.w(&["v", "update", &x]));
    ok(f.w(&["v", "rm", "--path", NOTE]));
    let (code, c) = f.commit(&f.w, &[]);
    assert!(code.is_some() && c.is_none());
    assert_eq!(read(&f.w, NOTE), "code\n");
    assert!(f.rows("SELECT pathname FROM g_vfile").is_empty());
    f.verify();
}

/// A second working file of `agent`, beside the plan.
const OTHER: &str = ".agents/other.md";

/// Builds the state of CBR-T26, where a working copy is at a check-in whose code holds the plan.
/// N, the first C of `agent`, names the root R and holds the plan and `OTHER`.
/// X, the child of R on `trunk`, holds `src/code.txt`. A hand edit of its manifest, such as
/// a pulled stock check-in gives, adds the plan as code with the bytes of `src/code.txt`.
///
/// No command of Gossil writes such a check-in. Add refuses the plan as code, and a pin
/// leaves out each path that its child holds as code. The working copy `w` then moves to
/// X, whose paired C N holds the plan. Gives the fixture, X, N and the output of the move.
fn held_at_x() -> (Fixture, String, String, String) {
    let (f, x, n) = forged_x();
    let out = ok(f.w(&["v", "update", &x]));
    (f, x, n, out)
}

/// Builds the check-ins of [`held_at_x`], with the working copy `w` still at the root R.
/// Gives the fixture, X and N.
fn forged_x() -> (Fixture, String, String) {
    let f = Fixture::new();
    let root = f.rows("SELECT head FROM g_checkout")[0].clone();
    write(&f.w, PLAN, "notes\n");
    write(&f.w, OTHER, "other\n");
    ok(f.w(&["v", "add", "--path", PLAN, "--path", OTHER]));
    let (_, n) = f.commit(&f.w, &[]);
    let n = n.unwrap();
    write(&f.w, "src/code.txt", "code\n");
    ok(f.w(&["v", "add", "--path", "src/code.txt"]));
    let (x, _) = f.commit(&f.w, &[]);
    let x = x.unwrap();
    ok(f.w(&["v", "update", &root]));
    let file = f.rows(&format!(
        "SELECT b.uuid FROM mlink m JOIN blob b ON b.rid=m.fid JOIN blob c ON c.rid=m.mid JOIN filename n ON n.fnid=m.fnid WHERE c.uuid='{x}' AND n.name='src/code.txt'"
    ))[0]
        .clone();
    let rid = f.rows(&format!(
        "SELECT CAST(rid AS TEXT) FROM blob WHERE uuid='{x}'"
    ))[0]
        .clone();
    let sql = format!(
        "INSERT OR IGNORE INTO filename(name) VALUES('{PLAN}');
         INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) SELECT m.mid,m.fid,m.pmid,0,(SELECT fnid FROM filename WHERE name='{PLAN}'),0,0,0 FROM mlink m JOIN filename n ON n.fnid=m.fnid WHERE n.name='src/code.txt' AND m.mid={rid};"
    );
    let x = forge(
        &f.repo,
        &x,
        |body| {
            body.replacen(
                "F src/code.txt",
                &format!("F {PLAN} {file}\nF src/code.txt"),
                1,
            )
        },
        &sql,
    );
    (f, x, n)
}

/// The count of the artifacts that are not private.
fn public_count(f: &Fixture) -> Vec<String> {
    f.rows("SELECT CAST(count(*) AS TEXT) FROM blob WHERE rid NOT IN (SELECT rid FROM private)")
}

#[test]
fn a_commit_of_an_edit_of_a_held_path_is_refused() {
    // CBR-T26: the code of X holds the plan, and `agent` shows no C while its paired C N
    // holds the plan. A commit of an edit of the plan would make it public on `trunk`, so
    // it refuses, and writes no public artifact.
    let (f, _, _, _) = held_at_x();
    assert_eq!(read(&f.w, PLAN), "code\n");
    let public = public_count(&f);
    write(&f.w, PLAN, "zqsecretxv\n");
    for extra in [&[][..], &["--dry-run"][..]] {
        let mut args = vec!["v", "commit", "-m", "edit"];
        args.extend_from_slice(extra);
        let err = failed(f.w(&args), 1);
        assert!(
            err.contains(&format!("commit refuses the change of \"{PLAN}\"")),
            "{err}"
        );
    }
    assert_eq!(public_count(&f), public);
    assert_eq!(read(&f.w, PLAN), "zqsecretxv\n");
    f.verify();
}

#[test]
fn a_commit_of_the_code_alone_of_an_edit_of_a_held_path_is_refused() {
    // CBR-T26: `--compartment main` covers no compartment, and still refuses the edit.
    let (f, _, _, _) = held_at_x();
    let public = public_count(&f);
    write(&f.w, PLAN, "zqsecretxv\n");
    for extra in [&[][..], &["--dry-run"][..]] {
        let mut args = vec!["v", "commit", "-m", "edit", "--compartment", "main"];
        args.extend_from_slice(extra);
        let err = failed(f.w(&args), 1);
        assert!(
            err.contains(&format!("commit refuses the change of \"{PLAN}\"")),
            "{err}"
        );
    }
    assert_eq!(public_count(&f), public);
    assert_eq!(read(&f.w, PLAN), "zqsecretxv\n");
    f.verify();
}

#[test]
fn a_revert_in_the_held_state_writes_the_code_and_no_notes() {
    // CBR-T34: X2 changes the code after X, and the plan is edited. `revert -r X` writes
    // the code of X into both. R, the parent of X, has no plan in its code, and its
    // paired C N holds the plan. `revert -r R` keeps the plan and names it, and writes
    // no bytes of N, with or without `--compartment agent`.
    let (f, x, _, _) = held_at_x();
    write(&f.w, "src/code.txt", "code2\n");
    let (x2, _) = f.commit(&f.w, &[]);
    assert!(x2.is_some());
    let public = public_count(&f);
    write(&f.w, PLAN, "edited\n");
    let out = ok(f.w(&["v", "revert", "-r", &x]));
    assert!(out.contains("REVERT   src/code.txt"), "{out}");
    assert!(out.contains(&format!("REVERT   {PLAN}")), "{out}");
    assert_eq!(read(&f.w, "src/code.txt"), "code\n");
    assert_eq!(read(&f.w, PLAN), "code\n");
    let r = f.parent(&x);
    let out = ok(f.w(&["v", "revert", "-r", &r]));
    assert!(out.contains(&format!("KEPT     {PLAN}")), "{out}");
    assert_eq!(read(&f.w, PLAN), "code\n");
    // With `--compartment agent` the revert does not name the plan yet (follow-up
    // muxryzrm), and it still writes no bytes of N.
    ok(f.w(&["v", "revert", "-r", &r, "--compartment", "agent"]));
    assert_eq!(read(&f.w, PLAN), "code\n");
    // `agent` shows no C, so no revert writes its working files.
    assert!(!f.w.join(OTHER).exists());
    assert_eq!(public_count(&f), public);
    f.verify();
}

#[test]
fn a_point_of_a_held_compartment_names_no_revert() {
    // In the held state `agent` shows no C, so a revert of `agent` writes nothing. The
    // refusal of a point with no check-in of the code names `cat` and no revert.
    let (f, _, n, _) = held_at_x();
    let made = ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    let change = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    let linked = ok(f.w(&[
        "v",
        "change",
        "link",
        &change,
        "--checkin",
        &format!("agent:{n}"),
    ]));
    let point = linked
        .split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{linked}"))
        .to_owned();
    let err = failed(f.w(&["v", "update", &point]), 1);
    assert!(
        err.contains(&format!(
            "the point names no one check-in of the code, so update has no version of the code to move to. To look at its notes, run gos v cat -r {point} --compartment NAME --path PATH; nothing was changed"
        )) && !err.contains("gos v revert"),
        "{err}"
    );
    f.verify();
}

#[test]
fn a_point_of_a_compartment_that_the_move_holds_back_names_no_revert() {
    // The move to the point holds `agent` back at no check-in, because the code of the
    // working copy tracks `.agents`. A revert of `agent` would write nothing there, so the
    // note of the point names `cat` and no revert.
    let f = Fixture::new();
    write(&f.w, "a.txt", "a\n");
    write(&f.w, PLAN, "n0\n");
    ok(f.w(&["v", "add", "--path", "a.txt", "--path", PLAN]));
    let (x, c0) = f.commit(&f.w, &[]);
    let (x, c0) = (x.unwrap(), c0.unwrap());
    write(&f.w, PLAN, "n1\n");
    let (_, c1) = f.commit(&f.w, &[]);
    assert!(c1.is_some());
    ok(f.w(&["v", "update", &f.parent(&x)]));
    assert!(!f.w.join(".agents").exists());
    write(&f.w, ".agents", "code\n");
    ok(f.w(&["v", "add", "--path", ".agents"]));
    ok(f.w(&["v", "commit", "-m", "yb", "--branch", "yb"]));
    let made = ok(f.w(&["v", "change", "new", "--title", "plan work"]));
    let change = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    let linked = ok(f.w(&[
        "v",
        "change",
        "link",
        &change,
        "--checkin",
        &format!("main:{x}"),
        "--checkin",
        &format!("agent:{c0}"),
    ]));
    let point = linked
        .split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{linked}"))
        .to_owned();
    let out = ok(f.w(&["v", "update", &point]));
    assert!(out.contains("stays at no check-in"), "{out}");
    assert!(
        out.contains(&format!(
            "the point {point} names the check-in {c0} of the compartment agent, and the working copy now shows no check-in of agent"
        )) && !out.contains("gos v revert"),
        "{out}"
    );
    f.verify();
}

#[test]
fn the_note_of_a_held_path_names_each_step_of_the_way_out() {
    // CBR-T26: the note names the rm, the commit and the removal of the working file. After
    // these steps, `update` takes in the paired C.
    let (f, _, n, out) = held_at_x();
    assert!(
        out.contains(&format!(
            "To end this, run gos v rm --path {PLAN:?} and commit, then delete or move the working file before gos v update takes the notes in"
        )),
        "{out}"
    );
    // The other working file of `agent` left the working copy, and stays in N.
    assert!(!f.w.join(OTHER).exists());
    assert_eq!(
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            &n,
            "--compartment",
            "agent",
            "--path",
            OTHER
        ])),
        "other\n"
    );
    ok(f.w(&["v", "rm", "--path", PLAN]));
    let (code, _) = f.commit(&f.w, &[]);
    assert!(code.is_some());
    assert_eq!(read(&f.w, PLAN), "code\n");
    std::fs::remove_file(f.w.join(PLAN)).unwrap();
    let out = ok(f.w(&["v", "update"]));
    assert!(out.contains(&format!("agent at {}", &n[..10])), "{out}");
    assert_eq!(read(&f.w, PLAN), "notes\n");
    assert_eq!(read(&f.w, OTHER), "other\n");
    f.verify();
}

#[test]
fn a_code_branch_name_of_255_bytes_takes_notes() {
    // CBR-01: the compartment branch of a code branch name of 255 bytes has 307 bytes.
    let f = Fixture::new();
    let name = "z".repeat(255);
    write(&f.w, "src/a.rs", "a\n");
    write(&f.w, PLAN, "n\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", PLAN]));
    let (_, c) = f.commit(&f.w, &["--branch", &name]);
    let c = c.unwrap();
    let branch = f.branch(&c);
    assert_eq!(branch.len(), 307);
    assert_eq!(branch, format!("gossil-compartment/{}/{name}", f.agent()));
    write(&f.w, PLAN, "n2\n");
    let (code, c2) = f.commit(&f.w, &[]);
    assert!(code.is_none() && c2.is_some());
    f.verify();
}

#[test]
fn revert_of_a_version_with_no_part_takes_the_code_and_the_paired_notes() {
    // Answer 14: `revert -r A2` at B1 writes the code of A2 and N2, and keeps the head.
    let f = Fixture::new();
    let [a1, _, a2, _] = f.example();
    let (b1, n3) = f.rewind(&a1);
    let out = ok(f.w(&["v", "revert", "-r", &a2]));
    assert!(out.contains("REVERT   src/a.rs"), "{out}");
    assert!(out.contains(&format!("REVERT   {PLAN}")), "{out}");
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("a2\n".into(), "n2\n".into())
    );
    assert_eq!(f.rows("SELECT head FROM g_checkout"), [b1]);
    assert_eq!(f.rows("SELECT head FROM g_checkout_compartment"), [n3]);
    ok(f.w(&["v", "undo"]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("b1\n".into(), "n3\n".into())
    );
    f.verify();
}

#[test]
#[ignore = "needs GOSSIL_FOSSIL_REFERENCE, the pinned Fossil"]
fn a_stock_check_in_of_the_plan_as_code_holds_agent_back() {
    // CBR-T26: a stock child X of A2 tracks the plan as code. The update takes the plan as
    // code, `agent` stays at no C while the paired C N2 holds the plan, and a commit of
    // an edit of the plan refuses and names it. An rm of the code path and a commit end
    // the state, and the next update takes N2 in.
    let f = Fixture::new();
    let [_, _, a2, n2] = f.example();
    let stock = f.home.join("stock");
    std::fs::create_dir(&stock).unwrap();
    fossil(&f.home, &stock, &["open", &f.repo_text(), &a2, "--force"]);
    write(&stock, PLAN, "stock plan\n");
    fossil(&f.home, &stock, &["add", PLAN]);
    fossil(&f.home, &stock, &["commit", "-m", "stock", "--no-warnings"]);
    fossil(&f.home, &stock, &["close", "--force"]);
    let x = f.rows(&format!(
        "SELECT b.uuid FROM plink p JOIN blob b ON b.rid=p.cid JOIN blob q ON q.rid=p.pid WHERE q.uuid='{a2}' AND b.uuid NOT IN (SELECT b2.uuid FROM g_code_card k JOIN blob b2 ON b2.rid=k.rid)"
    ));
    let [x] = x.as_slice() else { panic!("{x:?}") };
    let out = ok(f.w(&["v", "update", x]));
    assert!(out.contains("agent at no check-in"), "{out}");
    assert_eq!(read(&f.w, PLAN), "stock plan\n");
    write(&f.w, PLAN, "zqsecretxv\n");
    let err = failed(f.w(&["v", "commit", "-m", "edit"]), 1);
    assert!(
        err.contains(&format!("commit refuses the change of \"{PLAN}\"")),
        "{err}"
    );
    failed(f.w(&["v", "commit", "-m", "edit", "--dry-run"]), 1);
    // A commit of the code alone refuses it too.
    let err = failed(
        f.w(&["v", "commit", "-m", "edit", "--compartment", "main"]),
        1,
    );
    assert!(
        err.contains(&format!("commit refuses the change of \"{PLAN}\"")),
        "{err}"
    );
    assert_eq!(read(&f.w, PLAN), "zqsecretxv\n");
    ok(f.w(&["v", "revert", "--path", PLAN]));
    ok(f.w(&["v", "rm", "--path", PLAN]));
    let (code, _) = f.commit(&f.w, &[]);
    assert!(code.is_some());
    // The rm keeps the working file, which the take-in would find in its way.
    std::fs::remove_file(f.w.join(PLAN)).unwrap();
    let out = ok(f.w(&["v", "update"]));
    assert!(out.contains(&format!("agent at {}", &n2[..10])), "{out}");
    assert_eq!(read(&f.w, PLAN), "n2\n");
    f.verify();
}

/// Give the `point:` address in the output of a change command.
fn point_of(out: &str) -> String {
    out.split_whitespace()
        .find(|word| word.starts_with("point:"))
        .unwrap_or_else(|| panic!("{out}"))
        .trim_end_matches(',')
        .to_owned()
}

#[test]
fn timeline_of_a_compartment_reads_each_kind_of_version() {
    // CBR-T08: `timeline --compartment K -r VERSION` starts at the C of K that VERSION
    // gives, a code check-in, a C of K, a C of another compartment or a point.
    let f = Fixture::new();
    let [a1, n1, a2, n2] = f.example();
    // `-r` needs `--compartment`.
    let err = failed(f.w(&["v", "timeline", "-r", &a1]), 69);
    assert!(err.contains("only with --compartment NAME"), "{err}");
    // A page of one entry.
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-n", "1"]));
    assert_eq!(timeline_hashes(&out), std::slice::from_ref(&n2));
    // A C of `agent` starts the chain at itself.
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-r", &n1]));
    assert_eq!(timeline_hashes(&out), std::slice::from_ref(&n1));
    // A C of another compartment starts at the paired C of its code check-in.
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "n/*"]));
    write(&f.w, "n/x.md", "x\n");
    ok(f.w(&["v", "add", "--path", "n/x.md"]));
    let out = ok(f.w(&["v", "commit", "-m", "notes"]));
    let other = out
        .lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment notes: "))
        .map(hash_of)
        .unwrap();
    assert_eq!(f.card(&other), a2);
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-r", &other]));
    assert_eq!(timeline_hashes(&out), [n2.clone(), n1.clone()]);
    // A point with a check-in of the code starts at the paired C of that check-in.
    let made = ok(f.w(&["v", "change", "new", "--title", "t"]));
    let change = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap()
        .to_owned();
    write(&f.w, "src/a.rs", "a3\n");
    let out = ok(f.w(&["v", "commit", "-m", "a3"]));
    let point = point_of(&out);
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-r", &point]));
    assert_eq!(timeline_hashes(&out), [n2.clone(), n1.clone()]);
    // A point with no check-in of the code starts at the C that it names.
    let linked = ok(f.w(&[
        "v",
        "change",
        "link",
        &change,
        "--checkin",
        &format!("agent:{n1}"),
    ]));
    let point = point_of(&linked);
    let out = ok(f.w(&["v", "timeline", "--compartment", "agent", "-r", &point]));
    assert_eq!(timeline_hashes(&out), [n1]);
    f.verify();
}

#[test]
fn a_new_note_pins_each_branch_that_starts_at_its_version() {
    // CBR-T06: two branches start at A0 with no notes, then a note at A0 writes a pin C
    // for each of them.
    let f = Fixture::new();
    write(&f.w, "src/a.rs", "a0\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (a0, _) = f.commit(&f.w, &[]);
    let a0 = a0.unwrap();
    for name in ["B", "C"] {
        write(&f.w, "src/a.rs", &format!("{name}\n"));
        f.commit(&f.w, &["--branch", name]);
        ok(f.w(&["v", "update", &a0]));
    }
    write(&f.w, PLAN, "n\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (_, c) = f.commit(&f.w, &[]);
    assert_eq!(f.card(&c.unwrap()), a0);
    let id = f.agent();
    for name in ["B", "C"] {
        let pins = f.rows(&format!(
            "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND x.value='gossil-compartment/{id}/{name}'"
        ));
        assert_eq!(pins.len(), 1, "{name}");
        ok(f.w(&["v", "update", name]));
        assert!(!f.w.join(PLAN).exists(), "{name}");
    }
    f.verify();
}

#[test]
fn a_whole_revert_keeps_a_pending_add_and_a_part_with_no_notes() {
    // Answer 14: `revert -r` of the root writes no file of the code, keeps a pending add,
    // and `agent`, which has no C at the root, keeps its working files.
    let f = Fixture::new();
    let [a1, _, _, _] = f.example();
    let root = f.parent(&a1);
    write(&f.w, "src/b.rs", "b\n");
    ok(f.w(&["v", "add", "--path", "src/b.rs"]));
    let out = ok(f.w(&["v", "revert", "-r", &root]));
    assert!(out.contains("KEPT     src/b.rs"), "{out}");
    assert!(out.contains("KEPT     src/a.rs"), "{out}");
    assert_eq!(read(&f.w, PLAN), "n2\n");
    f.verify();
}

#[test]
fn a_version_with_a_file_below_a_path_of_the_notes_is_refused() {
    // CBR-T26: the move can take a path of the notes as code, but not one whose folder
    // the version holds as a file.
    let temp = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(temp.path()).unwrap();
    let f = Fixture {
        _temp: temp,
        w: home.join("w"),
        repo: home.join("repo.gossil"),
        home,
    };
    ok(f.run(&f.home, &["v", "init", &f.repo_text()]));
    f.open("w");
    write(&f.w, NOTE, "code\n");
    write(&f.w, "n/q/x", "code\n");
    ok(f.w(&["v", "add", "--path", NOTE, "--path", "n/q/x"]));
    let (x, _) = f.commit(&f.w, &[]);
    let x = x.unwrap();
    ok(f.w(&["v", "update", &f.parent(&x)]));
    ok(f.w(&["i", "init"]));
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "n/*"]));
    write(&f.w, NOTE, "notes\n");
    write(&f.w, "n/q", "notes\n");
    ok(f.w(&["v", "add", "--path", NOTE, "--path", "n/q"]));
    ok(f.w(&["v", "commit", "-m", "notes", "--branch", "B"]));
    let err = failed(f.w(&["v", "update", &x]), 1);
    assert!(
        err.contains("holds \"n/q/x\", and this working copy tracks \"n/q\""),
        "{err}"
    );
    assert_eq!(read(&f.w, "n/q"), "notes\n");
}

#[test]
fn verify_refuses_a_card_row_of_an_artifact_that_is_no_check_in() {
    // CBR-T17: a row of `g_code_card` of a file artifact.
    let f = Fixture::new();
    f.example();
    let file = f
        .rows("SELECT b.uuid FROM blob b WHERE b.rid NOT IN (SELECT objid FROM event) LIMIT 1")[0]
        .clone();
    edit(
        &f.repo,
        &format!(
            "INSERT INTO g_code_card(rid,compartment_id,kind,code) SELECT rid,'{}','code','{}' FROM blob WHERE uuid='{file}'",
            f.agent(),
            "a".repeat(64)
        ),
    );
    let out = f.run(&f.home, &["v", "verify", "--repository", &f.repo_text()]);
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(
        err.contains(&file) && err.contains("names no check-in C"),
        "{err}"
    );
}

/// Read the full bytes of an artifact, through its chain of deltas.
async fn full_bytes(connection: &libsql::Connection, rid: i64) -> Vec<u8> {
    let mut rid = rid;
    let mut chain = Vec::new();
    loop {
        let mut rows = connection
            .query(
                "SELECT b.content,coalesce((SELECT srcid FROM delta WHERE rid=b.rid),0) FROM blob b WHERE b.rid=?1",
                [rid],
            )
            .await
            .unwrap();
        let row = rows.next().await.unwrap().unwrap();
        let packed = row.get::<Vec<u8>>(0).unwrap();
        let source = row.get::<i64>(1).unwrap();
        let gossil::compression::Unpacked::Bytes(bytes) =
            gossil::compression::unpack(&packed, usize::MAX).unwrap()
        else {
            panic!("an artifact with no payload")
        };
        chain.push(bytes);
        if source == 0 {
            break;
        }
        rid = source;
    }
    let mut bytes = chain.pop().unwrap();
    while let Some(delta) = chain.pop() {
        bytes = gossil::delta::apply(&bytes, &delta, gossil::delta::Limits::default()).unwrap();
    }
    bytes
}

/// Rewrite the manifest of a check-in C in a copy of the SQLite file, as a hand edit
/// does. `edit` changes its text before the Z card, and the rewrite computes the Z card
/// again. The artifacts stored as deltas of it become full first, and each row of
/// `g_checkout_compartment` that names its hash takes the new hash. `sql` then runs on
/// the copy. Gives the new hash.
fn forge(repo: &Path, hash: &str, edit: impl Fn(&str) -> String, sql: &str) -> String {
    let repo = repo.to_owned();
    let (hash, sql) = (hash.to_owned(), sql.to_owned());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query("SELECT rid FROM blob WHERE uuid=?1", [hash.as_str()])
                .await
                .unwrap();
            let rid = rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap();
            drop(rows);
            let mut rows = connection
                .query("SELECT rid FROM delta WHERE srcid=?1", [rid])
                .await
                .unwrap();
            let mut dependants = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                dependants.push(row.get::<i64>(0).unwrap());
            }
            drop(rows);
            for dependant in dependants {
                let bytes = full_bytes(&connection, dependant).await;
                let packed = gossil::compression::pack(&bytes, -1).unwrap();
                connection
                    .execute(
                        "UPDATE blob SET content=?1 WHERE rid=?2",
                        libsql::params![packed, dependant],
                    )
                    .await
                    .unwrap();
                connection
                    .execute("DELETE FROM delta WHERE rid=?1", [dependant])
                    .await
                    .unwrap();
            }
            let text = String::from_utf8(full_bytes(&connection, rid).await).unwrap();
            let body = &text[..text.rfind("Z ").unwrap()];
            let body = edit(body);
            let sum = gossil::content_hash::hex(&gossil::artifact_checksum::md5(body.as_bytes()));
            let bytes = format!("{body}Z {sum}\n").into_bytes();
            let new = gossil::content_hash::hex(&gossil::content_hash::sha3(&bytes, 256).unwrap());
            let packed = gossil::compression::pack(&bytes, -1).unwrap();
            connection
                .execute(
                    "UPDATE blob SET uuid=?1,size=?2,content=?3 WHERE rid=?4",
                    libsql::params![new.clone(), bytes.len() as i64, packed, rid],
                )
                .await
                .unwrap();
            connection
                .execute("DELETE FROM delta WHERE rid=?1", [rid])
                .await
                .unwrap();
            connection
                .execute(
                    "UPDATE g_checkout_compartment SET head=?1 WHERE head=?2",
                    [new.as_str(), hash.as_str()],
                )
                .await
                .unwrap();
            connection.execute_batch(&sql).await.unwrap();
            new
        })
}

#[test]
fn the_proof_refuses_a_c_that_breaks_a_rule_of_its_card() {
    // CBR-T17: the proof refuses a hand edit of the manifest of a C, with the derived rows
    // to match, and names the rule that the edit breaks.
    let f = Fixture::new();
    let [a1, n1, a2, n2] = f.example();
    let (b1, n3) = f.rewind(&a1);
    let copy = |name: &str| {
        let path = f.home.join(name);
        std::fs::copy(&f.repo, &path).unwrap();
        path
    };
    let verify = |repo: &Path| {
        let out = f.run(
            &f.home,
            &["v", "verify", "--repository", repo.to_str().unwrap()],
        );
        assert!(!out.status.success());
        String::from_utf8(out.stderr).unwrap()
    };
    // The card of N3 names B1. Each case gives a new value of the card, the rule that it
    // breaks and a part of the refusal.
    let rid3 = f.rows(&format!(
        "SELECT CAST(rid AS TEXT) FROM blob WHERE uuid='{n3}'"
    ))[0]
        .clone();
    let cases = [
        (b1.to_uppercase(), "P1", "40 or 64 lowercase hex digits"),
        (
            "a".repeat(64),
            "P1",
            "no check-in that the SQLite file holds",
        ),
        (n1.clone(), "P1", "names the check-in C"),
        (a2.clone(), "P4", &*format!("must follow {n2}")),
    ];
    for (index, (value, rule, what)) in cases.iter().enumerate() {
        let repo = copy(&format!("card{index}.gossil"));
        let card = format!("T +gossil-code * {b1}\n");
        let new = format!("T +gossil-code * {value}\n");
        forge(
            &repo,
            &n3,
            |body| {
                assert!(body.contains(&card), "{body}");
                body.replace(&card, &new)
            },
            &format!(
                "PRAGMA ignore_check_constraints=ON; UPDATE g_code_card SET code='{value}' WHERE rid={rid3}; UPDATE tagxref SET value='{value}' WHERE rid={rid3} AND tagid=(SELECT tagid FROM tag WHERE tagname='gossil-code')"
            ),
        );
        let err = verify(&repo);
        assert!(
            err.contains(&format!("breaks rule {rule}")) && err.contains(what),
            "{value}: {err}"
        );
    }
    // A card of a code check-in dated after the C.
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "a3\n");
    let (a3, _) = f.commit(&f.w, &[]);
    let a3 = a3.unwrap();
    let repo = copy("later.gossil");
    let card = format!("T +gossil-code * {b1}\n");
    let later = format!("T +gossil-code * {a3}\n");
    forge(
        &repo,
        &n3,
        |body| body.replace(&card, &later),
        &format!(
            "UPDATE g_code_card SET code='{a3}' WHERE rid={rid3}; UPDATE tagxref SET value='{a3}' WHERE rid={rid3} AND tagid=(SELECT tagid FROM tag WHERE tagname='gossil-code')"
        ),
    );
    let err = verify(&repo);
    assert!(
        err.contains("breaks rule P1") && err.contains("dated after the C"),
        "{err}"
    );
    // A Git card on a branch of a code branch.
    let repo = copy("git.gossil");
    let oid = "c".repeat(40);
    let git = format!("T +gossil-git * {oid}\n");
    forge(
        &repo,
        &n3,
        |body| body.replace(&card, &git),
        &format!(
            "INSERT OR IGNORE INTO tag(tagname) VALUES('gossil-git'); UPDATE g_code_card SET kind='git',code='{oid}' WHERE rid={rid3}; UPDATE tagxref SET value='{oid}',tagid=(SELECT tagid FROM tag WHERE tagname='gossil-git') WHERE rid={rid3} AND tagid=(SELECT tagid FROM tag WHERE tagname='gossil-code')"
        ),
    );
    let err = verify(&repo);
    assert!(err.contains("breaks rule P2"), "{err}");
    // A C whose parent is a C of another compartment.
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "n/*"]));
    write(&f.w, "n/x.md", "x\n");
    ok(f.w(&["v", "add", "--path", "n/x.md"]));
    let out = ok(f.w(&["v", "commit", "-m", "notes"]));
    let other = out
        .lines()
        .find(|line| line.starts_with("Recorded private check-in of the compartment notes: "))
        .map(hash_of)
        .unwrap();
    let notes = f.rows("SELECT compartment_id FROM g_compartment WHERE name='notes'")[0].clone();
    let agent = f.agent();
    let repo = copy("parent.gossil");
    forge(
        &repo,
        &n3,
        |body| {
            body.replace(&format!("P {n1}\n"), &format!("P {other}\n"))
                .replace(
                    &format!("T -sym-gossil-compartment/{agent}/trunk *\n"),
                    &format!("T -sym-gossil-compartment/{notes}/trunk *\n"),
                )
        },
        &format!(
            "UPDATE plink SET pid=(SELECT rid FROM blob WHERE uuid='{other}') WHERE cid={rid3}"
        ),
    );
    let err = verify(&repo);
    assert!(err.contains("breaks rule P3"), "{err}");
    // A C with no card.
    let repo = copy("nocard.gossil");
    let card = format!("T +gossil-code * {b1}\n");
    forge(
        &repo,
        &n3,
        |body| body.replace(&card, ""),
        &format!(
            "DELETE FROM g_code_card WHERE rid={rid3}; DELETE FROM tagxref WHERE rid={rid3} AND tagid=(SELECT tagid FROM tag WHERE tagname='gossil-code')"
        ),
    );
    let err = verify(&repo);
    assert!(
        err.contains("breaks rule P1") && err.contains("holds 0 code cards"),
        "{err}"
    );
    // A C with two code cards.
    let repo = copy("twocards.gossil");
    let both = format!("T +gossil-code * {b1}\nT +gossil-git * {oid}\n");
    forge(
        &repo,
        &n3,
        |body| body.replace(&card, &both),
        &format!(
            "INSERT OR IGNORE INTO tag(tagname) VALUES('gossil-git'); INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT (SELECT tagid FROM tag WHERE tagname='gossil-git'),tagtype,srcid,origid,'{oid}',mtime,rid FROM tagxref WHERE rid={rid3} AND tagid=(SELECT tagid FROM tag WHERE tagname='gossil-code')"
        ),
    );
    let err = verify(&repo);
    assert!(
        err.contains("breaks rule P1") && err.contains("holds 2 code cards"),
        "{err}"
    );
    // A C with a code card on the branch of the compartment that has no code branch.
    let repo = copy("branch.gossil");
    let named = format!("gossil-compartment/{agent}/B");
    let bare = format!("gossil-compartment/{agent}");
    forge(
        &repo,
        &n3,
        |body| {
            assert!(body.contains(&named), "{body}");
            body.replace(&named, &bare)
        },
        &format!(
            "UPDATE tagxref SET value='{bare}' WHERE rid={rid3} AND value='{named}'; UPDATE tag SET tagname='sym-{bare}' WHERE tagname='sym-{named}'"
        ),
    );
    let err = verify(&repo);
    assert!(err.contains("breaks rule P2"), "{err}");
    // A first C that does not follow the C of the nearest ancestor. N3, the first C that
    // names B1, must follow N1, the C of A1.
    let repo = copy("first.gossil");
    forge(
        &repo,
        &n3,
        |body| body.replace(&format!("P {n1}\n"), &format!("P {n2}\n")),
        &format!("UPDATE plink SET pid=(SELECT rid FROM blob WHERE uuid='{n2}') WHERE cid={rid3}"),
    );
    let err = verify(&repo);
    assert!(
        err.contains("breaks rule P5") && err.contains(&format!("must follow {n1}")),
        "{err}"
    );
}

#[test]
fn a_fork_of_the_code_forks_its_notes() {
    // CBR-T22 without stock Fossil: a hand edit turns a shared branch from A2 into a
    // fork of `trunk`, as a stock commit with --allow-fork gives. Notes on both leaves
    // fork the compartment branch of `trunk`, and the proof reads both lines.
    let f = Fixture::new();
    let [_, _, a2, n2] = f.example();
    write(&f.w, "src/a.rs", "a3\n");
    write(&f.w, PLAN, "n3\n");
    let (a3, c3) = f.commit(&f.w, &[]);
    let (a3, c3) = (a3.unwrap(), c3.unwrap());
    ok(f.w(&["v", "update", &a2]));
    write(&f.w, "src/a.rs", "x\n");
    let out = ok(f.w(&[
        "v", "commit", "-m", "x", "--branch", "B2", "--scope", "shared",
    ]));
    let (x, _) = recorded(&out);
    let x = x.unwrap();
    let rid = |hash: &str| {
        f.rows(&format!(
            "SELECT CAST(rid AS TEXT) FROM blob WHERE uuid='{hash}'"
        ))[0]
            .clone()
    };
    let (x_rid, a3_rid) = (rid(&x), rid(&a3));
    let new = forge(
        &f.repo,
        &x,
        |body| {
            body.lines()
                .filter(|line| !line.starts_with("T "))
                .map(|line| format!("{line}\n"))
                .collect()
        },
        &format!(
            "DELETE FROM tagxref WHERE rid={x_rid}; INSERT INTO tagxref(tagid,tagtype,srcid,origid,value,mtime,rid) SELECT tagid,tagtype,srcid,origid,value,mtime,{x_rid} FROM tagxref WHERE rid={a3_rid}; DELETE FROM config WHERE name='gossil-branch:B2'; DELETE FROM tag WHERE tagname='sym-B2'; UPDATE g_checkout SET head=(SELECT uuid FROM blob WHERE rid={x_rid}); UPDATE g_vvar SET value=(SELECT uuid FROM blob WHERE rid={x_rid}) WHERE name='checkout-hash'"
        ),
    );
    assert_ne!(new, x);
    f.verify();
    write(&f.w, PLAN, "on x\n");
    let (_, cx) = f.commit(&f.w, &[]);
    let cx = cx.unwrap();
    assert_eq!(f.parent(&cx), n2);
    assert_eq!(f.parent(&c3), n2);
    assert_eq!(f.branch(&cx), f.branch(&c3));
    f.verify();
}

#[test]
fn a_read_of_the_code_at_an_old_version_takes_that_version() {
    // CBR-T08: `--compartment main` reads the code of the version alone.
    let f = Fixture::new();
    let [a1, _, a2, _] = f.example();
    let out = ok(f.w(&[
        "v",
        "cat",
        "-r",
        &a1,
        "--compartment",
        "main",
        "--path",
        "src/a.rs",
    ]));
    assert_eq!(out, "a1\n");
    let out = ok(f.w(&[
        "v",
        "diff",
        "--from",
        &a1,
        "--to",
        &a2,
        "--compartment",
        "main",
    ]));
    assert!(out.contains("+a2") && !out.contains(PLAN), "{out}");
}

/// A move to a version with no paired C removes the working files of the compartment. An
/// unsaved edit of one of them stops the move, which names it and keeps the edit.
#[test]
fn an_unsaved_edit_of_the_notes_stops_a_move_to_no_c() {
    let f = Fixture::new();
    let root = f.rows("SELECT head FROM g_checkout")[0].clone();
    f.example();
    write(&f.w, PLAN, "edit\n");
    let err = failed(f.w(&["v", "update", &root]), 1);
    assert!(err.contains(PLAN), "{err}");
    assert_eq!(read(&f.w, PLAN), "edit\n");
    assert_eq!(read(&f.w, "src/a.rs"), "a2\n");
    f.verify();
}

/// A pending add of a working file of a compartment stops a move to a version with no
/// paired C, which names the file before any write, also when the working file is gone.
#[test]
fn a_pending_add_of_the_notes_stops_a_move_to_no_c() {
    let f = Fixture::new();
    let root = f.rows("SELECT head FROM g_checkout")[0].clone();
    f.example();
    write(&f.w, ".agents/new.md", "new\n");
    ok(f.w(&["v", "add", "--path", ".agents/new.md"]));
    let err = failed(f.w(&["v", "update", &root]), 1);
    assert!(err.contains(".agents/new.md"), "{err}");
    assert!(!err.contains("recording unsupported"), "{err}");
    assert_eq!(read(&f.w, PLAN), "n2\n");
    assert_eq!(read(&f.w, "src/a.rs"), "a2\n");
    assert_eq!(read(&f.w, ".agents/new.md"), "new\n");
    // A pending add whose working file is gone is still an add.
    std::fs::remove_file(f.w.join(".agents/new.md")).unwrap();
    let err = failed(f.w(&["v", "update", &root]), 1);
    assert!(err.contains("ADDED    .agents/new.md"), "{err}");
    assert_eq!(read(&f.w, PLAN), "n2\n");
    // Once the add is dropped, the move runs.
    ok(f.w(&["v", "rm", "--path", ".agents/new.md"]));
    ok(f.w(&["v", "update", &root]));
    assert!(!f.w.join(PLAN).exists());
    f.verify();
}

/// A pending add of a working file of a compartment stops the move into the held state
/// of CBR-T26, which names the file before any write.
#[test]
fn a_pending_add_of_the_notes_stops_the_move_into_the_held_state() {
    let (f, x, _n) = forged_x();
    write(&f.w, ".agents/new.md", "new\n");
    ok(f.w(&["v", "add", "--path", ".agents/new.md"]));
    let head = f.rows("SELECT head FROM g_checkout")[0].clone();
    let err = failed(f.w(&["v", "update", &x]), 1);
    assert!(err.contains(".agents/new.md"), "{err}");
    assert!(!err.contains("recording unsupported"), "{err}");
    assert_eq!(f.rows("SELECT head FROM g_checkout")[0], head);
    assert_eq!(read(&f.w, PLAN), "notes\n");
    assert_eq!(read(&f.w, OTHER), "other\n");
    ok(f.w(&["v", "rm", "--path", ".agents/new.md"]));
    ok(f.w(&["v", "update", &x]));
    f.verify();
}

/// Give the `NOTE:` lines of an output.
fn notes(out: &str) -> Vec<&str> {
    out.lines()
        .filter(|line| line.starts_with("NOTE: "))
        .collect()
}

#[test]
fn a_tag_reaches_the_notes_through_the_paired_c() {
    // CBR-T07.
    let f = Fixture::new();
    let [a1, n1, a2, _n2] = f.example();
    // A tag names a check-in of the code, never a C.
    let err = failed(f.w(&["v", "tag", "add", "vc", &n1]), 1);
    assert!(!err.is_empty());
    // A1 has the child A2 on trunk, so its notes are fixed and the tag prints no note.
    let out = ok(f.w(&["v", "tag", "add", "v1", &a1]));
    assert!(notes(&out).is_empty(), "{out}");
    write(&f.w, "src/a.rs", "a3\n");
    let (a3, none) = f.commit(&f.w, &[]);
    let a3 = a3.unwrap();
    assert_eq!(none, None);
    // A3 is the open leaf of trunk, so a later commit of notes alone there moves its notes.
    let out = ok(f.w(&["v", "tag", "add", "v2", &a3]));
    assert_eq!(
        notes(&out),
        [format!(
            "NOTE: the tag v2 names the open leaf {short} of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update v2 gives; a point from gos v change link fixes the code and the notes together",
            short = &a3[..10]
        )]
    );
    // A dry run prints the note too, and a cancel prints none.
    let out = ok(f.w(&["v", "tag", "add", "-n", "v3", &a3]));
    assert_eq!(notes(&out).len(), 1, "{out}");
    let out = ok(f.w(&["v", "tag", "cancel", "v2", &a3]));
    assert!(notes(&out).is_empty(), "{out}");
    let out = ok(f.w(&["v", "tag", "add", "v2", &a3]));
    assert_eq!(notes(&out).len(), 1, "{out}");
    // No C holds a sym-v1 card; the tag is on A1 alone.
    assert_eq!(
        f.rows("SELECT b.uuid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN blob b ON b.rid=x.rid WHERE t.tagname='sym-v1' AND x.tagtype>0"),
        std::slice::from_ref(&a1)
    );
    assert!(
        f.rows("SELECT CAST(x.rid AS TEXT) FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN g_code_card k ON k.rid=x.rid WHERE t.tagname GLOB 'sym-v*'")
            .is_empty()
    );
    // update v1 gives A1 and N1, and cat -r v1 reads N1.
    ok(f.w(&["v", "update", "v1"]));
    assert_eq!(
        (read(&f.w, "src/a.rs"), read(&f.w, PLAN)),
        ("a1\n".into(), "n1\n".into())
    );
    let out = ok(f.w(&[
        "v",
        "cat",
        "-r",
        "v1",
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    assert_eq!(out, "n1\n");
    assert_eq!(f.naming(&a1), [n1]);
    // The note holds: a commit of notes alone at A3 changes what v2 gives, and not v1.
    ok(f.w(&["v", "update", "trunk"]));
    assert_eq!(read(&f.w, PLAN), "n2\n");
    write(&f.w, PLAN, "n3b\n");
    let (none, c) = f.commit(&f.w, &[]);
    assert_eq!(none, None);
    assert_eq!(f.card(&c.unwrap()), a3);
    ok(f.w(&["v", "update", &a2]));
    ok(f.w(&["v", "update", "v2"]));
    assert_eq!(read(&f.w, PLAN), "n3b\n");
    ok(f.w(&["v", "update", "v1"]));
    assert_eq!(read(&f.w, PLAN), "n1\n");
    // A tag on the leaf of a closed branch prints no note.
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "c1\n");
    let (c1, _) = f.commit(&f.w, &["--branch", "C"]);
    let c1 = c1.unwrap();
    ok(f.w(&["v", "branch", "close", "C"]));
    let out = ok(f.w(&["v", "tag", "add", "v4", &c1]));
    assert!(notes(&out).is_empty(), "{out}");
    f.verify();
}

#[test]
fn a_tag_prints_no_note_without_notes_to_move() {
    // CBR-T07: with no native compartment, and beside Git, a tag reaches no notes.
    let f = Fixture::bare();
    write(&f.w, "src/a.rs", "a1\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (a1, _) = f.commit(&f.w, &[]);
    let a1 = a1.unwrap();
    let out = ok(f.w(&["v", "tag", "add", "v1", &a1]));
    assert!(notes(&out).is_empty(), "{out}");
    // With no compartment, `commit --tag` on the new open leaf prints none either.
    write(&f.w, "src/a.rs", "a2\n");
    let out = ok(f.w(&["v", "commit", "-m", "a2", "--tag", "v0"]));
    assert!(notes(&out).is_empty(), "{out}");
    let a1 = recorded(&out).0.unwrap();
    ok(f.w(&["i", "init"]));
    // The working copy shows no C, so a root that gains .git refuses no write.
    std::fs::create_dir(f.w.join(".git")).unwrap();
    let out = ok(f.w(&["v", "tag", "add", "v2", &a1]));
    assert!(notes(&out).is_empty(), "{out}");
    std::fs::remove_dir(f.w.join(".git")).unwrap();
    let out = ok(f.w(&["v", "tag", "add", "v3", &a1]));
    assert_eq!(notes(&out).len(), 1, "{out}");
    f.verify();
}

/// The note of a tag of `check_in`, as `tag add`, `commit --tag` and `branch reopen` print
/// it.
fn tag_note(name: &str, check_in: &str) -> String {
    format!(
        "NOTE: the tag {name} names the open leaf {short} of its branch, so a later commit of notes alone or a capture there changes the notes that gos v update {name} gives; a point from gos v change link fixes the code and the notes together",
        short = &check_in[..10]
    )
}

#[test]
fn a_working_copy_over_git_prints_the_note_while_another_is_in_gossil_alone() {
    // CBR-T07: the note asks each working copy of the SQLite file, and not only the one
    // that runs the command.
    let f = Fixture::bare();
    write(&f.w, "src/a.rs", "a1\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (a1, _) = f.commit(&f.w, &[]);
    let a1 = a1.unwrap();
    ok(f.w(&["i", "init"]));
    let w2 = f.open("w2");
    std::fs::create_dir(f.w.join(".git")).unwrap();
    let out = ok(f.w(&["v", "tag", "add", "v1", &a1]));
    assert_eq!(notes(&out), [tag_note("v1", &a1)]);
    // The note holds: a commit of notes alone in w2, at the open leaf A1, changes what v1
    // gives there.
    write(&w2, PLAN, "w2\n");
    ok(f.run(&w2, &["v", "add", "--path", PLAN]));
    let (none, c) = f.commit(&w2, &[]);
    assert_eq!(none, None);
    assert_eq!(f.card(&c.unwrap()), a1);
    let out = ok(f.run(
        &w2,
        &[
            "v",
            "cat",
            "-r",
            "v1",
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ],
    ));
    assert_eq!(out, "w2\n");
    // With w2 closed, each working copy is over Git, and a tag prints no note.
    ok(f.run(&w2, &["v", "close"]));
    let out = ok(f.w(&["v", "tag", "add", "v2", &a1]));
    assert!(notes(&out).is_empty(), "{out}");
    f.verify();
}

#[test]
fn a_commit_tag_and_a_reopen_print_the_note_of_an_open_leaf() {
    // CBR-T07: `commit --tag` and `branch reopen` follow the rule of `tag add`.
    let f = Fixture::new();
    let _ = f.example();
    write(&f.w, "src/a.rs", "c1\n");
    let out = ok(f.w(&[
        "v", "commit", "-m", "c1", "--branch", "C", "--tag", "v5", "--tag", "v4",
    ]));
    let c1 = recorded(&out).0.unwrap();
    // One note for each tag, in the order given, after the line of the default user.
    assert_eq!(notes(&out), [tag_note("v5", &c1), tag_note("v4", &c1)]);
    let user = out.lines().position(|line| line.starts_with("User: "));
    let first = out.lines().position(|line| line.starts_with("NOTE: "));
    assert!(user.unwrap() < first.unwrap(), "{out}");
    // A dry run prints the note too.
    write(&f.w, "src/a.rs", "c2\n");
    let out = ok(f.w(&["v", "commit", "-m", "c2", "-n", "--tag", "v6"]));
    assert_eq!(notes(&out).len(), 1, "{out}");
    // --close leaves a closed leaf, so no note, and tag add on it prints none either.
    let out = ok(f.w(&["v", "commit", "-m", "c2", "--tag", "v6", "--close"]));
    let c2 = recorded(&out).0.unwrap();
    assert!(notes(&out).is_empty(), "{out}");
    let out = ok(f.w(&["v", "tag", "add", "v7", &c2]));
    assert!(notes(&out).is_empty(), "{out}");
    // A reopen prints the note of each tag of the leaf, by name, a dry run included. C1
    // has the child C2 on its branch, so v4 and v5 stay fixed.
    let out = ok(f.w(&["v", "branch", "reopen", "-n", "C"]));
    assert_eq!(notes(&out), [tag_note("v6", &c2), tag_note("v7", &c2)]);
    let out = ok(f.w(&["v", "branch", "reopen", "C"]));
    assert_eq!(notes(&out), [tag_note("v6", &c2), tag_note("v7", &c2)]);
    let user = out.lines().position(|line| line.starts_with("User: "));
    let first = out.lines().position(|line| line.starts_with("NOTE: "));
    assert!(user.unwrap() < first.unwrap(), "{out}");
    // The note holds: a commit of notes alone at C2 changes what v6 gives, and not v5.
    write(&f.w, PLAN, "n9\n");
    let (none, c) = f.commit(&f.w, &[]);
    assert_eq!(none, None);
    assert_eq!(f.card(&c.unwrap()), c2);
    let cat = |tag: &str| {
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            tag,
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ]))
    };
    assert_eq!(cat("v6"), "n9\n");
    assert_eq!(cat("v5"), "n2\n");
    // A close prints none, and neither does the reopen of a leaf with no tag.
    let out = ok(f.w(&["v", "branch", "close", "C"]));
    assert!(notes(&out).is_empty(), "{out}");
    ok(f.w(&["v", "update", "trunk"]));
    write(&f.w, "src/a.rs", "d1\n");
    f.commit(&f.w, &["--branch", "D", "--close"]);
    let out = ok(f.w(&["v", "branch", "reopen", "D"]));
    assert!(notes(&out).is_empty(), "{out}");
    f.verify();
}

#[test]
fn a_tag_of_a_check_in_with_a_child_keeps_its_notes_through_a_pin() {
    // CBR-T07 and CBR-05a: an open leaf whose only child is on another branch prints the
    // note, and a check-in with a child on its own branch keeps its notes, because a
    // commit of notes alone at its parent writes a pin C first.
    let f = Fixture::new();
    let [_, _, a2, _] = f.example();
    write(&f.w, "src/a.rs", "b1\n");
    let (b1, none) = f.commit(&f.w, &["--branch", "B"]);
    assert_eq!(none, None);
    let b1 = b1.unwrap();
    write(&f.w, "src/a.rs", "b2\n");
    f.commit(&f.w, &[]);
    let out = ok(f.w(&["v", "tag", "add", "va", &a2]));
    assert_eq!(notes(&out), [tag_note("va", &a2)]);
    let out = ok(f.w(&["v", "tag", "add", "vb", &b1]));
    assert!(notes(&out).is_empty(), "{out}");
    ok(f.w(&["v", "update", &a2]));
    write(&f.w, PLAN, "n7\n");
    let (_, c) = f.commit(&f.w, &[]);
    assert_eq!(f.card(&c.unwrap()), a2);
    assert_eq!(f.naming(&b1).len(), 1);
    let cat = |tag: &str| {
        ok(f.w(&[
            "v",
            "cat",
            "-r",
            tag,
            "--compartment",
            "agent",
            "--path",
            PLAN,
        ]))
    };
    assert_eq!(cat("va"), "n7\n");
    assert_eq!(cat("vb"), "n2\n");
    f.verify();
}

#[test]
fn a_capture_at_a_tagged_open_leaf_changes_what_the_tag_gives() {
    // CBR-T07 and CBR-T14: a capture names the open leaf, as a commit of notes alone does.
    let f = Fixture::new();
    let [_, _, a2, _] = f.example();
    let out = ok(f.w(&["v", "tag", "add", "v1", &a2]));
    assert_eq!(notes(&out), [tag_note("v1", &a2)]);
    let source = f.home.join("source");
    write(&source, "notes.txt", "outside\n");
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        source.to_str().unwrap(),
        "--as",
        "s",
    ]));
    let out = ok(f.w(&[
        "v",
        "cat",
        "-r",
        "v1",
        "--compartment",
        "agent",
        "--path",
        ".gossil/capture/s/notes.txt",
    ]));
    assert_eq!(out, "outside\n");
    f.verify();
}

#[test]
fn an_edit_keeps_a_pattern_while_any_c_of_any_branch_holds_its_path() {
    // CBR-T19.
    let f = Fixture::new();
    write(&f.w, "src/a.rs", "a1\n");
    write(&f.w, PLAN, "n1\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", PLAN]));
    let (_, n1) = f.commit(&f.w, &[]);
    let n1 = n1.unwrap();
    // On B the plan goes, so only N1, on the compartment branch of trunk, holds it.
    ok(f.w(&["v", "rm", "--path", PLAN]));
    std::fs::remove_file(f.w.join(PLAN)).unwrap();
    write(&f.w, "src/a.rs", "b1\n");
    let (b1, n3) = f.commit(&f.w, &["--branch", "B"]);
    let n3 = n3.unwrap();
    assert_eq!(f.card(&n3), b1.unwrap());
    assert_eq!(f.branch(&n3), format!("gossil-compartment/{}/B", f.agent()));
    assert_eq!(
        f.branch(&n1),
        format!("gossil-compartment/{}/trunk", f.agent())
    );
    assert!(f.rows("SELECT pathname FROM g_vfile WHERE pathname GLOB '.agents/*' UNION SELECT pathname FROM g_undo_vfile WHERE pathname GLOB '.agents/*'").is_empty());
    let tickets = f.rows("SELECT CAST(count(*) AS TEXT) FROM ticketchng");
    let err = failed(
        f.w(&[
            "v",
            "compartment",
            "edit",
            "agent",
            "--remove-path",
            ".agents/*",
        ]),
        78,
    );
    assert!(
        err.contains(&format!(
            "no pattern of the new list claims \"{PLAN}\", but the check-in {n1} of a branch of agent holds it for the compartment agent"
        )),
        "{err}"
    );
    assert!(err.contains("any branch of the compartment"), "{err}");
    let out = ok(f.w(&[
        "v",
        "cat",
        "-r",
        &n1,
        "--compartment",
        "agent",
        "--path",
        PLAN,
    ]));
    assert_eq!(out, "n1\n");
    assert_eq!(
        f.rows("SELECT CAST(count(*) AS TEXT) FROM ticketchng"),
        tickets
    );
    // The refusal names the newest C that holds the path.
    write(&f.w, PLAN, "n4\n");
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (_, n4) = f.commit(&f.w, &[]);
    let n4 = n4.unwrap();
    let err = failed(
        f.w(&[
            "v",
            "compartment",
            "edit",
            "agent",
            "--remove-path",
            ".agents/*",
        ]),
        78,
    );
    assert!(
        err.contains(&format!("the check-in {n4} of a branch of agent")),
        "{err}"
    );
    f.verify();
}
