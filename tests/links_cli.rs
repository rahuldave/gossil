//! Check `gos v links`, the resolver of wikilinks for the working files of a working copy and
//! the text of a task, an artifact or a change, and its check `--private`, through fresh
//! processes (slice 2 of the wikilinks amendment).
//!
//! Each test names the cases WKL-T02 to WKL-T29 that it checks. The ignored oracle of WKL-T18
//! and WKL-T19, which `just tutorial-fossil` runs, checks the clones with stock Fossil. Each
//! read checks that no row changed, by a dump of every table and `PRAGMA schema_version`
//! before and after the read (WKL-10), and most cases end with `gos v verify`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// The plan, a working file of the compartment `agent` that `gos i init` makes.
const PLAN: &str = ".agents/plan.md";

/// A fixture home with a SQLite file and the working copy `w` at `w/`.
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
    /// Make the SQLite file, open `w` and run `gos i init` there, which makes `agent`.
    fn new() -> Self {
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
        ok(fixture.w(&["i", "init"]));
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
        let mut command = Command::new(GOS);
        for (key, _) in std::env::vars_os() {
            if key
                .to_str()
                .is_some_and(|key| key.starts_with("GEST_") || key.starts_with("GIT_"))
            {
                command.env_remove(key);
            }
        }
        command
            .env("HOME", &self.home)
            .env("XDG_CONFIG_HOME", &self.home)
            .env("XDG_DATA_HOME", &self.home)
            .env("GOSSIL_USER", "tester")
            .current_dir(dir)
            .args(args)
            .stdin(Stdio::null())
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
        sqlite(&self.repo, &[sql])
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Run SQL on the SQLite file, as a hand edit or a stock command does.
    fn edit(&self, sql: &str) {
        let repo = self.repo.clone();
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

    /// Give a dump of every table and the schema version.
    fn dump(&self) -> String {
        sqlite(&self.repo, &[".dump", "PRAGMA schema_version"])
    }

    /// Commit in a working copy, and give the code check-in and the C of `agent` that it
    /// recorded.
    fn commit(&self, root: &Path, args: &[&str]) -> (Option<String>, Option<String>) {
        let mut all = vec!["v", "commit", "-m", "change"];
        all.extend_from_slice(args);
        let out = ok(self.run(root, &all));
        recorded(&out)
    }

    /// Make a task, and give its full ID.
    fn task(&self, title: &str, extra: &[&str]) -> String {
        let mut args = vec!["i", "task", "create", "-q", "-d", "body", title];
        args.extend_from_slice(extra);
        ok(self.w(&args)).trim().to_owned()
    }

    /// Run `gos v links` in a folder, and check that it changed no row (WKL-10).
    /// # Returns
    /// The exit status, standard output and standard error.
    fn links_in(&self, dir: &Path, args: &[&str]) -> (i32, String, String) {
        let before = self.dump();
        let beside = self.beside();
        let mut all = vec!["v", "links"];
        all.extend_from_slice(args);
        let out = self.run(dir, &all);
        assert_eq!(self.dump(), before, "links {args:?} changed a row");
        assert_eq!(self.beside(), beside, "links {args:?} made a file");
        (
            out.status.code().unwrap(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }

    /// List the names in the fixture home and in `.gossil` of `w`, less the sidecars of
    /// SQLite, which a read may open and close.
    fn beside(&self) -> Vec<String> {
        let mut names = Vec::new();
        for dir in [self.home.clone(), self.w.join(".gossil")] {
            for entry in std::fs::read_dir(dir).unwrap() {
                let name = entry.unwrap().file_name().into_string().unwrap();
                if !name.ends_with("-wal") && !name.ends_with("-shm") && !name.ends_with("-journal")
                {
                    names.push(name);
                }
            }
        }
        names.sort();
        names
    }

    /// Run `gos v links` in `w`.
    fn links(&self, args: &[&str]) -> (i32, String, String) {
        self.links_in(&self.w, args)
    }

    /// Give the row of standard output of `gos v links` for one written link.
    fn row(&self, args: &[&str], written: &str) -> String {
        let (_, out, err) = self.links(args);
        out.lines()
            .find(|line| line.contains(&format!(" {written} -> ")))
            .unwrap_or_else(|| panic!("no row of {written} in {out}{err}"))
            .to_owned()
    }
}

/// Run `sqlite3` on a SQLite file with each argument as one command.
fn sqlite(repo: &Path, commands: &[&str]) -> String {
    let output = Command::new("sqlite3")
        .arg(repo)
        .args(commands)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{commands:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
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

/// Write a working file, with its folders.
fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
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

/// The first ten digits of a hash.
fn short(hash: &str) -> &str {
    &hash[..10]
}

/// The example of the amendment: A1 with the plan N1, A2 with N2 on `trunk`, then B1 with N3
/// on the branch `B` from A1. `docs/design.md` links to the plan at each of them.
struct Example {
    /// The fixture, with `w` at B1.
    f: Fixture,
    /// A1, N1, A2, N2, B1 and N3.
    a1: String,
    n1: String,
    a2: String,
    n2: String,
    b1: String,
    n3: String,
}

impl Example {
    /// Build the example.
    fn new() -> Self {
        let f = Fixture::new();
        write(
            &f.w,
            "docs/design.md",
            "The plan is [[agent:.agents/plan.md|the agent's plan]].\n",
        );
        write(&f.w, "src/a.rs", "a1\n");
        write(&f.w, PLAN, "n1 [[src/a.rs]]\n");
        ok(f.w(&[
            "v",
            "add",
            "--path",
            "docs/design.md",
            "--path",
            "src/a.rs",
            "--path",
            PLAN,
        ]));
        let (a1, n1) = f.commit(&f.w, &[]);
        write(&f.w, "src/a.rs", "a2\n");
        write(&f.w, PLAN, "n2 [[src/a.rs]]\n");
        let (a2, n2) = f.commit(&f.w, &[]);
        let (a1, n1, a2, n2) = (a1.unwrap(), n1.unwrap(), a2.unwrap(), n2.unwrap());
        ok(f.w(&["v", "update", &a1]));
        write(&f.w, "src/a.rs", "b1\n");
        write(&f.w, PLAN, "n3 [[src/a.rs]]\n");
        let (b1, n3) = f.commit(&f.w, &["--branch", "B"]);
        Self {
            f,
            a1,
            n1,
            a2,
            n2,
            b1: b1.unwrap(),
            n3: n3.unwrap(),
        }
    }

    /// Make a change and link a point to it by hand, and give the key and the address.
    fn point(&self, task: &str, members: &[&str]) -> (String, String) {
        let made = ok(self.f.w(&["v", "change", "new", "--title", "native"]));
        let key = made
            .lines()
            .find_map(|line| line.strip_prefix("current change: "))
            .unwrap_or_else(|| panic!("{made}"))
            .to_owned();
        let mut args = vec!["v", "change", "link", &key, "--task", task];
        args.extend_from_slice(members);
        let linked = ok(self.f.w(&args));
        let address = linked
            .lines()
            .find(|line| line.starts_with("point:"))
            .unwrap_or_else(|| panic!("{linked}"))
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        (key, address)
    }
}

#[test]
fn wkl_t02_t03_t10_t11_the_form_of_each_target() {
    let f = Fixture::new();
    write(&f.w, "notes.md", "root notes\n");
    write(&f.w, "docs/notes.md", "docs notes\n");
    write(&f.w, "docs/a:b.md", "colon\n");
    write(&f.w, "a:b.md", "colon at the root\n");
    write(&f.w, PLAN, "plan\n");
    write(
        &f.w,
        "docs/design.md",
        "[[docs/a:b.md]] [[a:b.md]] [[main:a:b.md]] [[https://example.org]]\n\
         [[notes.md]] [[./notes.md]] [[../../x.md]] [[main:./x.md]] [[/x.md]] [[NOTES.md]] [[docs]]\n\
         [[git:abc]] [[agent:.agents/plan.md#Next steps|plan]] [[notes.md|it's -- \"done\"]]\n\
         [[task:]] [[main:]] [[#Next steps]] ![[notes.md]] `[[task:x]]`\n",
    );
    ok(f.w(&["v", "add", "--path", "."]));
    ok(f.w(&["v", "add", "--path", PLAN]));
    let (code, _) = f.commit(&f.w, &[]);
    let code = code.unwrap();
    let at = format!("at {}", short(&code));
    let row = |written: &str| f.row(&[], written);
    // WKL-T02: the text before the first `:` is a prefix only when it holds no `/`.
    assert!(
        row("[[docs/a:b.md]]").ends_with(&format!("main docs/a:b.md {at} (public)")),
        "{}",
        row("[[docs/a:b.md]]")
    );
    let refused = row("[[a:b.md]]");
    assert!(
        refused.contains(
            "refused: the prefix \"a\" is no kind word, not main and no compartment; a prefix is one of: task, artifact, change, checkin, point, git, main, agent"
        ),
        "{refused}"
    );
    assert!(row("[[main:a:b.md]]").contains(&format!("main a:b.md {at}")));
    assert!(row("[[https://example.org]]").contains("the prefix \"https\" is no kind word"));
    // WKL-T03: from the root, or relative with `./` and `../`.
    assert!(row("[[notes.md]]").contains("-> main notes.md "));
    assert!(row("[[./notes.md]]").contains("-> main docs/notes.md "));
    assert!(row("[[../../x.md]]").contains("refused: the path climbs above the root"));
    assert!(row("[[main:./x.md]]").contains("refused: a path after a prefix"));
    assert!(row("[[/x.md]]").contains("never starts with /; write [[x.md]]"));
    let case = row("[[NOTES.md]]");
    assert!(
        case.contains("refused: no part holds path NOTES.md in the working copy; candidates: [[main:notes.md]]"),
        "{case}"
    );
    assert!(row("[[docs]]").contains(&format!("-> main docs (folder) {at} (public)")));
    // WKL-T10: no Git commit in v1.
    assert!(row("[[git:abc]]").contains("Git commits come in a later amendment"));
    // WKL-T11: the anchor is unchecked, and the label keeps its quotes and dashes.
    let anchored = row("[[agent:.agents/plan.md#Next steps|plan]]");
    assert!(
        anchored.ends_with(", anchor \"Next steps\" unchecked"),
        "{anchored}"
    );
    assert!(
        anchored.contains("-> agent .agents/plan.md at "),
        "{anchored}"
    );
    for empty in ["[[task:]]", "[[main:]]", "[[#Next steps]]"] {
        assert!(
            row(empty).contains("refused: the target is empty"),
            "{empty}"
        );
    }
    assert!(row("![[notes.md]]").contains("-> main notes.md "));
    let (status, out, _) = f.links(&["--json", "--path", "docs/design.md"]);
    assert_eq!(status, 1);
    let objects: Vec<serde_json::Value> = out
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    // The code span holds no link.
    assert!(objects.iter().all(|o| o["target"] != "task:x"));
    let label = objects
        .iter()
        .find(|o| o["target"] == "notes.md" && !o["label"].is_null())
        .unwrap();
    assert_eq!(label["label"], "it's -- \"done\"");
    let embed = objects.iter().find(|o| o["kind"] == "embed").unwrap();
    assert_eq!(embed["resolved"]["path"], "notes.md");
    let anchor = objects
        .iter()
        .find(|o| o["anchor"] == "Next steps" && o["label"] == "plan")
        .unwrap();
    assert_eq!(anchor["anchor_checked"], false);
    assert_eq!(anchor["resolved"]["part"], "agent");
    assert_eq!(anchor["resolved"]["privacy"], "private");
    f.verify();
}

#[test]
fn wkl_t05_the_rewind_reads_the_plan_of_each_version() {
    let e = Example::new();
    let f = &e.f;
    for (version, plan) in [(&e.a1, &e.n1), (&e.a2, &e.n2), (&e.b1, &e.n3)] {
        let row = f.row(
            &["--path", "docs/design.md", "-r", version],
            "[[agent:.agents/plan.md|the agent's plan]]",
        );
        assert!(
            row.ends_with(&format!(
                "-> agent .agents/plan.md at {} (private)",
                short(plan)
            )),
            "{row}"
        );
    }
    // A C names the code check-in of its card.
    let row = f.row(&["--path", PLAN, "-r", &e.n3], "[[src/a.rs]]");
    assert!(
        row.starts_with("agent:.agents/plan.md:1:4 [[src/a.rs]] -> main src/a.rs at ")
            && row.contains(short(&e.b1)),
        "{row}"
    );
    // A point gives each part its member: the code A2 and the plan N1.
    let task = f.task("Parser", &[]);
    let (_, point) = e.point(
        &task,
        &["--checkin", &e.a2, "--checkin", &format!("agent:{}", e.n1)],
    );
    let row = f.row(
        &["--path", "docs/design.md", "-r", &point],
        "[[agent:.agents/plan.md|the agent's plan]]",
    );
    assert!(row.contains(&format!("at {}", short(&e.n1))), "{row}");
    f.verify();
}

#[test]
fn wkl_t06_without_a_version_the_working_copy_counts() {
    let e = Example::new();
    let f = &e.f;
    // A second working copy at B1 records N4, so `w` is behind: it reads N3 with no
    // version, and N4, the paired C of its head, with `-r current`.
    let w2 = f.open("w2");
    ok(f.run(&w2, &["v", "update", &e.b1]));
    write(&w2, PLAN, "n4\n");
    let (_, n4) = f.commit(&w2, &[]);
    let n4 = n4.unwrap();
    let plan = "[[agent:.agents/plan.md|the agent's plan]]";
    assert!(f.row(&[], plan).contains(short(&e.n3)));
    assert!(f.row(&["-r", "current"], plan).contains(short(&n4)));
    // The same version gives the same answer in each working copy.
    let (_, from_w2, _) = f.links_in(&w2, &["-r", &e.b1, "--path", "docs/design.md"]);
    let (_, from_w, _) = f.links(&["-r", &e.b1, "--path", "docs/design.md"]);
    assert!(from_w.contains(short(&n4)), "{from_w}");
    assert_eq!(from_w, from_w2);
    // A pending add counts, a pending removal does not, and an unsaved edit of the source
    // counts.
    ok(f.w(&["v", "update"]));
    write(&f.w, "gone.md", "gone\n");
    ok(f.w(&["v", "add", "--path", "gone.md"]));
    f.commit(&f.w, &[]);
    ok(f.w(&["v", "rm", "--path", "gone.md"]));
    write(&f.w, "new.md", "new\n");
    ok(f.w(&["v", "add", "--path", "new.md"]));
    write(&f.w, "docs/design.md", "[[new.md]] [[gone.md]]\n");
    let new = f.row(&[], "[[new.md]]");
    assert!(
        new.ends_with("-> main new.md, a pending add of the working copy (private)"),
        "{new}"
    );
    assert!(
        f.row(&[], "[[gone.md]]")
            .contains("refused: no part holds path gone.md")
    );
    f.verify();
}

#[test]
fn wkl_t07_t15_check_ins_and_purged_working_files() {
    let e = Example::new();
    let f = &e.f;
    write(&f.w, ".agents/secret.md", "secret\n");
    write(&f.w, "docs/d.md", "[[agent:.agents/secret.md]]\n");
    ok(f.w(&[
        "v",
        "add",
        "--path",
        ".agents/secret.md",
        "--path",
        "docs/d.md",
    ]));
    let (with_secret, secret) = f.commit(&f.w, &[]);
    let (with_secret, secret) = (with_secret.unwrap(), secret.unwrap());
    ok(f.w(&["v", "rm", "--path", ".agents/secret.md"]));
    std::fs::remove_file(f.w.join(".agents/secret.md")).unwrap();
    // A change of the code too, so that the new C pairs with a new code check-in.
    write(&f.w, "src/a.rs", "b2\n");
    f.commit(&f.w, &[]);
    let gone = f.row(&["--path", "docs/d.md"], "[[agent:.agents/secret.md]]");
    assert!(
        gone.contains("refused: the compartment agent holds no path"),
        "{gone}"
    );
    ok(f.w(&["v", "purge", "files", ".agents/secret.md", "--yes"]));
    // WKL-T15: at a version that holds it, the path whose bytes a purge removed resolves,
    // with the date of the purge.
    let t15 = f.row(
        &["--path", "docs/d.md", "-r", &with_secret],
        "[[agent:.agents/secret.md]]",
    );
    assert!(
        t15.contains(&format!("-> agent .agents/secret.md at {}", short(&secret)))
            && t15.contains("purged on "),
        "{t15}"
    );
    write(
        &f.w,
        "docs/c.md",
        &format!(
            "[[checkin:{}]] [[checkin:{}]] [[checkin:{}]] [[checkin:{}]] [[checkin:{}]]\n",
            short(&e.a1),
            e.a1.to_ascii_uppercase(),
            &e.a1[..9],
            short(&e.n3),
            short(&secret),
        ),
    );
    ok(f.w(&["v", "add", "--path", "docs/c.md"]));
    let row = |written: &str| f.row(&["--path", "docs/c.md"], written);
    let a1 = row(&format!("[[checkin:{}]]", short(&e.a1)));
    assert!(
        a1.ends_with(&format!("-> checkin {} main trunk (public)", short(&e.a1))),
        "{a1}"
    );
    // The whole hash, in upper case, is the last key of the range of the index.
    let whole = row(&format!("[[checkin:{}]]", e.a1.to_ascii_uppercase()));
    assert!(
        whole.ends_with(&format!("-> checkin {} main trunk (public)", short(&e.a1))),
        "{whole}"
    );
    assert!(row(&format!("[[checkin:{}]]", &e.a1[..9])).contains("refused: checkin:"));
    let n3 = row(&format!("[[checkin:{}]]", short(&e.n3)));
    assert!(n3.contains(" agent gossil-compartment/"), "{n3}");
    assert!(n3.ends_with("(private)"), "{n3}");
    let purged = row(&format!("[[checkin:{}]]", short(&secret)));
    assert!(
        purged.contains("(private); unavailable: .agents/secret.md, purged on "),
        "{purged}"
    );
    f.verify();
}

#[test]
fn wkl_t07_a_prefix_of_two_check_ins_lists_both() {
    let f = Fixture::new();
    write(&f.w, "t.md", "[[checkin:abcdefabcd]]\n");
    ok(f.w(&["v", "add", "--path", "t.md"]));
    // Two phantoms of check-ins share the prefix, as a pull of two stock check-ins can
    // leave them.
    f.edit(
        "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(900,0,-1,'abcdefabcd0000000000000000000000000000000000000000000000000000aa',NULL),(901,0,-1,'abcdefabcd1111111111111111111111111111111111111111111111111111bb',NULL); INSERT INTO phantom VALUES(900),(901); INSERT INTO event(type,mtime,objid) VALUES('ci',2461406.0,900),('ci',2461406.0,901);",
    );
    let row = f.row(&[], "[[checkin:abcdefabcd]]");
    assert!(
        row.contains("names two or more")
            && row.contains("[[checkin:abcdefabcd0000")
            && row.contains("[[checkin:abcdefabcd1111"),
        "{row}"
    );
    // A prefix of nine check-ins lists eight of them in full (WKL-06).
    let nine: Vec<String> = (0..9)
        .map(|n| {
            format!(
                "({},0,-1,'abcdef9999{}',NULL)",
                910 + n,
                n.to_string().repeat(54)
            )
        })
        .collect();
    let events: Vec<String> = (0..9)
        .map(|n| format!("('ci',2461406.0,{})", 910 + n))
        .collect();
    let phantoms: Vec<String> = (0..9).map(|n| format!("({})", 910 + n)).collect();
    f.edit(&format!(
        "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES{}; INSERT INTO phantom VALUES{}; INSERT INTO event(type,mtime,objid) VALUES{};",
        nine.join(","),
        phantoms.join(","),
        events.join(",")
    ));
    write(&f.w, "t.md", "[[checkin:abcdef9999]]\n");
    let row = f.row(&[], "[[checkin:abcdef9999]]");
    let listed: Vec<&str> = row
        .split("candidates: ")
        .nth(1)
        .unwrap_or_else(|| panic!("{row}"))
        .split(", ")
        .collect();
    assert_eq!(listed.len(), 8, "{row}");
    for (n, candidate) in listed.iter().enumerate() {
        assert_eq!(
            *candidate,
            format!("[[checkin:abcdef9999{}]]", n.to_string().repeat(54))
        );
    }
    write(&f.w, "t.md", "[[checkin:abcdefabcd]]\n");
    // A check-in that the SQLite file no longer holds is refused with the line of
    // `unavailable_in`, as a pull can leave a phantom.
    f.edit("DELETE FROM event WHERE objid=901; DELETE FROM phantom WHERE rid=901; DELETE FROM blob WHERE rid=901;");
    let lost = f.row(&[], "[[checkin:abcdefabcd]]");
    assert!(
        lost.ends_with("refused: unavailable: the SQLite file no longer holds the check-in abcdefabcd0000000000000000000000000000000000000000000000000000aa"),
        "{lost}"
    );
}

#[test]
fn wkl_t08_t09_t24_points_tasks_changes_and_artifacts() {
    let e = Example::new();
    let f = &e.f;
    let task = f.task("Parser", &[]);
    let (key, point) = e.point(&task, &["--checkin", &e.a2]);
    let (_, two) = e.point(
        &task,
        &[
            "--checkin",
            &format!("agent:{}", e.n1),
            "--checkin",
            &format!("agent:{}", e.n2),
        ],
    );
    let (_, withdrawn) = e.point(&task, &["--checkin", &e.a1]);
    ok(f.w(&["v", "change", "unlink", &withdrawn]));
    let agent = f.rows("SELECT compartment_id FROM g_compartment WHERE name='agent'")[0].clone();
    let p = |address: &str| address.trim_start_matches("point:")[..10].to_owned();
    // The whole payload hash of the live point, in upper case: the last key of the range of
    // the index.
    let hashes = f.rows(&format!(
        "SELECT DISTINCT payload_hash FROM g_change_point WHERE payload_hash GLOB '{}*'",
        p(&point)
    ));
    let whole_hash = hashes[0].to_ascii_uppercase();
    assert_eq!((hashes.len(), whole_hash.len()), (1, 64));
    write(
        &f.w,
        "docs/t.md",
        &format!(
            "[[point:{}]] [[point:{}]] [[point:{}]] [[point:{}]] [[point:{}]]\n\
             [[task:{task}]] [[change:{key}]] [[artifact:{agent}]] [[change:{agent}]] [[change:task:{task}]]\n",
            p(&point),
            whole_hash,
            &p(&point)[..9],
            p(&withdrawn),
            p(&two),
        ),
    );
    ok(f.w(&["v", "add", "--path", "docs/t.md"]));
    let row = |written: String| f.row(&["--path", "docs/t.md"], &written);
    let live = row(format!("[[point:{}]]", p(&point)));
    assert!(
        live.ends_with(&format!(
            "-> point:{} of the change {key} (private)",
            p(&point)
        )),
        "{live}"
    );
    let whole = row(format!("[[point:{whole_hash}]]"));
    assert!(
        whole.ends_with(&format!(
            "-> point:{} of the change {key} (private)",
            p(&point)
        )),
        "{whole}"
    );
    assert!(
        row(format!("[[point:{}]]", &p(&point)[..9]))
            .contains("is no address of a point: an address has 10 to 64 hexadecimal digits")
    );
    assert!(
        row(format!("[[point:{}]]", p(&withdrawn)))
            .contains("is withdrawn, so it names no version")
    );
    assert!(row(format!("[[point:{}]]", p(&two))).contains(" of the change "));
    // WKL-T09.
    assert!(row(format!("[[task:{task}]]")).ends_with("-> task \"Parser\" open (private)"));
    let change = row(format!("[[change:{key}]]"));
    assert!(
        change.ends_with("-> change \"native\" open (private)"),
        "{change}"
    );
    assert!(
        row(format!("[[artifact:{agent}]]"))
            .ends_with("-> artifact compartment \"agent\" (private)")
    );
    let wrong = row(format!("[[change:{agent}]]"));
    assert!(
        wrong.contains("names no change") && wrong.contains(&format!("[[artifact:{agent}]]")),
        "{wrong}"
    );
    assert!(row(format!("[[change:task:{task}]]")).contains("a task can have several changes"));
    // WKL-T24: a point with two C of one compartment names no version to read, in the words
    // of `cat -r point:PREFIX`.
    let (status, _, err) = f.links(&["-r", &two]);
    assert_eq!(status, 1);
    let cat = failed(
        f.w(&["v", "cat", "-r", &two, "--path", "docs/design.md"]),
        1,
    );
    let words = format!("{two} names 2 check-ins of the compartment agent");
    assert!(err.contains(&words) && cat.contains(&words), "{err}\n{cat}");
    f.verify();
}

/// Run `git` with a fixed identity and no configuration of the user.
fn git(home: &Path, cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "gc.auto=0", "-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env(["GIT", "CONFIG", "NOSYSTEM"].join("_"), "1")
        .env(["GIT", "CONFIG", "GLOBAL"].join("_"), "/dev/null")
        .env("GIT_AUTHOR_NAME", "A")
        .env("GIT_AUTHOR_EMAIL", "a@example.invalid")
        .env("GIT_COMMITTER_NAME", "A")
        .env("GIT_COMMITTER_EMAIL", "a@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn wkl_t16_t24_over_a_git_worktree_and_a_point_of_a_git_commit() {
    let f = Fixture::new();
    let web = f.home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&f.home, &web, &["init", "-q", "-b", "main"]);
    std::fs::write(web.join("x.md"), "[[task:x]]\n").unwrap();
    git(&f.home, &web, &["add", "x.md"]);
    git(&f.home, &web, &["commit", "-q", "-m", "one"]);
    let web_text = web.to_str().unwrap().to_owned();
    ok(f.w(&[
        "v",
        "source",
        "add",
        "--backend",
        "git",
        "--path",
        &web_text,
        "--label",
        "web",
    ]));
    let task = f.task("Parser", &[]);
    ok(f.w(&[
        "v",
        "change",
        "start",
        &format!("task:{task}"),
        "--path",
        &web_text,
    ]));
    // A bind with no working copy in `web` writes a point that names only the Git commit.
    let bound = ok(f.w(&["v", "change", "bind", "--head", "--path", &web_text]));
    let point = bound
        .lines()
        .find(|line| line.starts_with("point:"))
        .unwrap_or_else(|| panic!("{bound}"))
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned();
    let (status, _, err) = f.links(&["-r", &point]);
    assert_eq!(status, 1, "{err}");
    let cat = failed(f.w(&["v", "cat", "-r", &point, "--path", "x.md"]), 1);
    assert_eq!(err.lines().next(), cat.lines().next(), "{err}\n{cat}");
    // WKL-T16: over a Git worktree the path forms exit 69 and read nothing.
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "web",
            "--root",
            &web_text,
        ],
    ));
    for args in [&["--path", "x.md"][..], &[][..]] {
        let (status, out, err) = f.links_in(&web, args);
        assert_eq!(status, 69, "{err}");
        assert!(out.is_empty());
        assert!(err.contains("WKL-13 of the wikilinks amendment"), "{err}");
    }
    // A C that the working copy over Git writes names a Git commit, and no check-in of the
    // code, so no other working copy reads at it.
    write(&web, PLAN, "notes\n");
    ok(f.run(&web, &["v", "add", "--path", PLAN]));
    let (_, c) = f.commit(&web, &[]);
    let (status, out, err) = f.links(&["-r", &c.unwrap()]);
    assert_eq!(status, 69, "{err}");
    assert!(out.is_empty());
    assert!(err.contains("names no check-in of the code"), "{err}");
    f.verify();
}

#[test]
fn wkl_t12_t14_exit_statuses_and_json() {
    let f = Fixture::new();
    write(&f.w, "a.md", "[[b.md]]\n");
    write(&f.w, "b.md", "b\n");
    ok(f.w(&["v", "add", "--path", "a.md", "--path", "b.md"]));
    let (status, out, _) = f.links(&["--json"]);
    assert_eq!(status, 0);
    let object: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    for field in [
        "source", "part", "line", "column", "offset", "written", "kind", "target", "label",
        "anchor", "resolved", "refusal",
    ] {
        assert!(object.get(field).is_some(), "{field}: {object}");
    }
    assert_eq!(object["resolved"]["pending"], true);
    assert_eq!(object["part"], "main");
    assert!(object["resolved"]["checkin"].is_null());
    write(&f.w, "a.md", "[[c.md]]\n");
    let (status, out, _) = f.links(&["--json"]);
    assert_eq!(status, 1);
    let object: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert!(object["resolved"].is_null());
    assert!(
        object["refusal"]["reason"]
            .as_str()
            .unwrap()
            .contains("no part holds path c.md")
    );
    std::fs::write(f.w.join("a.md"), [0xff, 0xfe]).unwrap();
    let (status, out, _) = f.links(&["--json"]);
    assert_eq!(status, 1);
    let object: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(object["source"], "a.md");
    assert_eq!(
        object["refusal"]["reason"],
        "the working file is not UTF-8 text"
    );
    // A --path that names no working file gives a row with no part and no resolved target.
    let (status, out, _) = f.links(&["--json", "--path", "missing"]);
    assert_eq!(status, 1);
    let object: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(object["source"], "missing");
    assert_eq!(object["part"], serde_json::Value::Null);
    assert!(object.get("resolved").is_none(), "{object}");
    assert!(
        object["refusal"]["reason"]
            .as_str()
            .unwrap()
            .starts_with("no Markdown working file"),
        "{object}"
    );
    for args in [&["--frob"][..], &["x.md"], &["-r"]] {
        let (status, _, err) = f.links(args);
        assert_eq!(status, 64, "{args:?}: {err}");
    }
    for args in [
        &["--private", "--compartment", "agent"][..],
        &["task:lpsw", "--private"],
    ] {
        let (status, out, err) = f.links(args);
        assert_eq!((status, out.as_str()), (64, ""), "{args:?}: {err}");
    }
    // WKL-T12: a path form with `--repository` and no working copy exits 69.
    let (status, _, err) = f.links_in(&f.home, &["--repository", &f.repo_text(), "--path", "x.md"]);
    assert_eq!(status, 69, "{err}");
    // With no working copy and no --repository, the command finds no SQLite file.
    let (status, out, err) = f.links_in(&f.home, &[]);
    assert_eq!((status, out.as_str()), (1, ""), "{err}");
    assert!(err.contains("no checkout holds"), "{err}");
    // WKL-T14: a SQLite file of catalog 24 exits 78.
    f.edit(include_str!("fixtures/catalog24-from-25.sql"));
    let out = f.w(&["v", "links"]);
    assert_eq!(out.status.code(), Some(78));
}

#[test]
fn wkl_t13_a_read_beside_a_writer_changes_no_row() {
    let f = Fixture::new();
    write(&f.w, "a.md", "[[b.md]]\n");
    write(&f.w, "b.md", "b\n");
    ok(f.w(&["v", "add", "--path", "a.md", "--path", "b.md"]));
    f.commit(&f.w, &[]);
    let repo = f.repo.clone();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (_database, connection) = runtime.block_on(async {
        let database = libsql::Builder::new_local(repo).build().await.unwrap();
        let connection = database.connect().unwrap();
        connection.execute("BEGIN IMMEDIATE", ()).await.unwrap();
        (database, connection)
    });
    let before = f.dump();
    let out = f.w(&["v", "links"]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("-> main b.md at ")
    );
    runtime.block_on(async { connection.execute("ROLLBACK", ()).await.unwrap() });
    assert_eq!(f.dump(), before);
    assert_eq!(
        f.rows("SELECT storage_version FROM g_storage"),
        ["25".to_owned()]
    );
    f.verify();
}

#[test]
fn wkl_t17_kind_words_are_no_compartment_names() {
    let f = Fixture::new();
    let before = f.dump();
    for name in ["task", "Point", "CHECKIN", "git", "artifact", "change"] {
        let err = failed(f.w(&["v", "compartment", "new", name, "--path", "n/*"]), 64);
        assert!(err.contains("is a kind word of a wikilink"), "{err}");
    }
    assert_eq!(f.dump(), before);
    // In a SQLite file of an older build that holds such a name, the kind word wins.
    let task = f.task("Parser", &[]);
    write(&f.w, "a.md", &format!("[[task:{task}]]\n"));
    ok(f.w(&["v", "add", "--path", "a.md"]));
    f.edit("UPDATE g_compartment SET name='task' WHERE name='agent'");
    assert!(
        f.row(&[], &format!("[[task:{task}]]"))
            .contains("-> task \"Parser\" open")
    );
}

#[test]
fn wkl_t21_the_sources_that_the_command_reads() {
    let f = Fixture::new();
    write(&f.w, "a.md", "[[b.md]]\n");
    write(&f.w, "docs/c.MARKDOWN", "[[b.md]]\n");
    write(&f.w, "b.md", "b\n");
    write(&f.w, "notes.txt", "[[b.md]]\n");
    write(&f.w, PLAN, "[[b.md]]\n");
    ok(f.w(&["v", "add", "--path", "."]));
    ok(f.w(&["v", "add", "--path", PLAN]));
    let sources = |args: &[&str]| -> Vec<String> {
        let (_, out, _) = f.links(args);
        out.lines()
            .map(|line| line.split(':').next().unwrap().to_owned())
            .collect()
    };
    assert_eq!(sources(&[]), ["a.md", "docs/c.MARKDOWN", "agent"]);
    assert_eq!(sources(&["--compartment", "agent"]), ["agent"]);
    assert_eq!(
        sources(&["--compartment", "main"]),
        ["a.md", "docs/c.MARKDOWN"]
    );
    assert_eq!(sources(&["--path", "docs"]), ["docs/c.MARKDOWN"]);
    // From a subfolder, a path is relative to it.
    let (_, out, _) = f.links_in(&f.w.join("docs"), &["--path", "."]);
    assert!(out.starts_with("docs/c.MARKDOWN:1:1 "), "{out}");
    let (status, out, _) = f.links(&["--path", "notes.txt"]);
    assert_eq!(status, 1);
    assert!(
        out.contains("notes.txt: cannot read: the working file is not Markdown"),
        "{out}"
    );
    let (status, out, _) = f.links(&["--path", "notes.txt", "--markdown"]);
    assert_eq!(status, 0, "{out}");
    assert!(
        out.starts_with("notes.txt:1:1 [[b.md]] -> main b.md"),
        "{out}"
    );
    assert_eq!(sources(&["--path", ".", "--markdown"]).len(), 4);
    let (status, out, _) = f.links(&["--path", "missing"]);
    assert_eq!(status, 1);
    assert!(
        out.contains("missing: cannot read: no Markdown working file"),
        "{out}"
    );
    // A folder with no Markdown working file names no source.
    write(&f.w, "src/a.rs", "a\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs"]));
    let (status, out, _) = f.links(&["--path", "src"]);
    assert_eq!(status, 1);
    let (_, with, _) = f.links(&["--path", "nowhere", "--markdown"]);
    assert!(!with.contains("--markdown reads"), "{with}");
    assert!(
        out.starts_with("src: cannot read: no Markdown working file"),
        "{out}"
    );
}

#[test]
fn wkl_t22_a_source_that_cannot_be_read_is_refused_by_name() {
    let f = Fixture::new();
    write(&f.w, "a.md", "x\n");
    write(&f.w, "b.md", "[[a.md]]\n");
    ok(f.w(&["v", "add", "--path", "a.md", "--path", "b.md"]));
    std::fs::write(f.w.join("a.md"), [b'[', 0xff]).unwrap();
    let (status, out, _) = f.links(&[]);
    assert_eq!(status, 1);
    assert!(
        out.contains("a.md: cannot read: the working file is not UTF-8 text"),
        "{out}"
    );
    assert!(out.contains("b.md:1:1 [[a.md]] -> main a.md"), "{out}");
    // A sparse working file over the ceiling of one artifact is refused with no read.
    write(&f.w, "big.md", "small\n");
    ok(f.w(&["v", "add", "--path", "big.md"]));
    let big = std::fs::OpenOptions::new()
        .write(true)
        .open(f.w.join("big.md"))
        .unwrap();
    big.set_len(0x7fff_0000).unwrap();
    drop(big);
    let (status, out, _) = f.links(&["--path", "big.md"]);
    assert_eq!(status, 1);
    assert!(
        out.contains(
            "big.md: cannot read: the working file is larger than the ceiling of one artifact"
        ),
        "{out}"
    );
}

#[test]
fn wkl_t25_a_captured_path_of_two_compartments_is_ambiguous() {
    let f = Fixture::new();
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "n/*"]));
    let outside = f.home.join("outside");
    write(&outside, "x.md", "captured\n");
    let from = outside.join("x.md");
    for part in ["agent", "notes"] {
        ok(f.w(&[
            "v",
            "capture",
            "--from",
            from.to_str().unwrap(),
            "--as",
            "claude",
            "--compartment",
            part,
        ]));
    }
    write(
        &f.w,
        "a.md",
        "[[.gossil/capture/claude/x.md]] [[agent:.gossil/capture/claude/x.md]] [[notes:.gossil/capture/claude/x.md]]\n",
    );
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let both = f.row(&[], "[[.gossil/capture/claude/x.md]]");
    assert!(
        both.contains("refused: 2 parts hold the path .gossil/capture/claude/x.md")
            && both.contains("[[agent:.gossil/capture/claude/x.md]]")
            && both.contains("[[notes:.gossil/capture/claude/x.md]]"),
        "{both}"
    );
    for part in ["agent", "notes"] {
        let one = f.row(&[], &format!("[[{part}:.gossil/capture/claude/x.md]]"));
        assert!(
            one.contains(&format!(
                "-> {part} .gossil/capture/claude/x.md (captured) at "
            )),
            "{one}"
        );
    }
    f.verify();
}

#[test]
fn wkl_t26_a_link_binds_a_compartment_by_name() {
    let f = Fixture::new();
    write(&f.w, "links.md", "[[notes:a.md]]\n");
    ok(f.w(&["v", "add", "--path", "links.md"]));
    f.commit(&f.w, &[]);
    assert!(
        f.row(&[], "[[notes:a.md]]")
            .contains("the prefix \"notes\" is no kind word")
    );
    ok(f.w(&["v", "compartment", "new", "notes", "--path", "a.md"]));
    write(&f.w, "a.md", "a\n");
    ok(f.w(&["v", "add", "--path", "a.md"]));
    f.commit(&f.w, &[]);
    let row = f.row(&[], "[[notes:a.md]]");
    assert!(row.contains("-> notes a.md at "), "{row}");
    f.verify();
}

#[test]
fn wkl_t27_a_task_prefix_of_two_tasks_lists_both() {
    let f = Fixture::new();
    let open = f.task("Open", &[]);
    let mut done = None;
    for index in 0..400 {
        let id = f.task(&format!("Done {index}"), &["-s", "done"]);
        if id[..1] == open[..1] {
            done = Some(id);
            break;
        }
    }
    let done = done.expect("a task that shares the first letter");
    // `task create -q` prints the short ID, so the candidates must start with it.
    let prefix = &open[..1];
    write(&f.w, "a.md", &format!("[[task:{prefix}]]\n"));
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let row = f.row(&[], &format!("[[task:{prefix}]]"));
    assert!(
        row.contains("names two or more")
            && row.contains(&format!("[[task:{open}"))
            && row.contains(&format!("[[task:{done}")),
        "{row}"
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

/// Rewrite the manifest of a check-in, as a hand edit or a pulled stock check-in does.
/// `edit` changes its text before the Z card, and the rewrite computes the Z card again.
/// The artifacts stored as deltas of it become full first. `sql` then runs. Gives the new
/// hash.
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
            connection.execute_batch(&sql).await.unwrap();
            new
        })
}

#[test]
fn wkl_t04_t23_a_path_of_the_code_and_of_a_compartment_and_a_held_compartment() {
    // The state of CBR-T26: N, the first C of `agent`, names the root and holds the plan
    // and `other.md`. X, the child of the root on `trunk`, holds `src/code.txt` and
    // `src/links.md`, and a hand edit of its manifest adds the plan as code, as a pulled
    // stock check-in gives. The working copy moves to X, and `agent` is held at no C.
    let f = Fixture::new();
    let root = f.rows("SELECT head FROM g_checkout")[0].clone();
    write(&f.w, PLAN, "notes\n");
    write(&f.w, ".agents/other.md", "[[src/code.txt]]\n");
    ok(f.w(&["v", "add", "--path", PLAN, "--path", ".agents/other.md"]));
    let (_, n) = f.commit(&f.w, &[]);
    let n = n.unwrap();
    write(&f.w, "src/code.txt", "code\n");
    write(
        &f.w,
        "src/links.md",
        "[[.agents/plan.md]] [[main:.agents/plan.md]] [[agent:.agents/plan.md]] [[agent:.agents/other.md]]\n",
    );
    ok(f.w(&["v", "add", "--path", "src"]));
    let (x, _) = f.commit(&f.w, &[]);
    let x = x.unwrap();
    ok(f.w(&["v", "update", &root]));
    let file = f.rows(&format!(
        "SELECT b.uuid FROM mlink m JOIN blob b ON b.rid=m.fid JOIN blob c ON c.rid=m.mid JOIN filename n ON n.fnid=m.fnid WHERE c.uuid='{x}' AND n.name='src/code.txt'"
    ))[0]
        .clone();
    let rid = f.rows(&format!("SELECT rid FROM blob WHERE uuid='{x}'"))[0].clone();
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
    ok(f.w(&["v", "update", &x]));
    f.verify();
    let row = |args: &[&str], written: &str| f.row(args, written);
    // With no version, the working copy shows `agent` at no C, so only the code holds the plan.
    assert!(
        row(&[], "[[.agents/plan.md]]")
            .contains(&format!("-> main .agents/plan.md at {}", short(&x)))
    );
    assert!(
        row(&[], "[[agent:.agents/other.md]]")
            .contains("refused: the compartment agent holds no path")
    );
    // WKL-T04: at X the code and the paired C N each hold the plan.
    let both = row(&["-r", "current"], "[[.agents/plan.md]]");
    assert!(
        both.contains("refused: 2 parts hold the path .agents/plan.md")
            && both.contains("candidates: [[main:.agents/plan.md]], [[agent:.agents/plan.md]]"),
        "{both}"
    );
    assert!(
        row(&["-r", "current"], "[[main:.agents/plan.md]]").contains("-> main .agents/plan.md at ")
    );
    assert!(
        row(&["-r", "current"], "[[agent:.agents/plan.md]]")
            .contains(&format!("-> agent .agents/plan.md at {}", short(&n)))
    );
    // WKL-T23: `-r current` reads the held compartment at the paired C of the head, also
    // for a source of that compartment, where `cat -r current` reads the C that the working
    // copy shows.
    assert!(
        row(&["-r", "current"], "[[agent:.agents/other.md]]")
            .contains(&format!("at {}", short(&n)))
    );
    let source = row(
        &["-r", "current", "--compartment", "agent"],
        "[[src/code.txt]]",
    );
    assert!(
        source.starts_with("agent:.agents/other.md:1:1 [[src/code.txt]] -> main src/code.txt at "),
        "{source}"
    );
    failed(
        f.w(&[
            "v",
            "cat",
            "-r",
            "current",
            "--compartment",
            "agent",
            "--path",
            ".agents/other.md",
        ]),
        1,
    );
    f.verify();
}

#[test]
fn wkl_t08_a_source_that_fails_leaves_the_others_read() {
    let f = Fixture::new();
    write(&f.w, "docs/a.md", "[[b.md]]\n");
    write(&f.w, "b.md", "[[docs/a.md]]\n");
    write(&f.w, PLAN, "[[b.md]]\n");
    ok(f.w(&[
        "v",
        "add",
        "--path",
        "docs/a.md",
        "--path",
        "b.md",
        "--path",
        PLAN,
    ]));
    f.commit(&f.w, &[]);
    // A folder that became a symbolic link, and a missing working file.
    std::fs::rename(f.w.join("docs"), f.home.join("docs")).unwrap();
    std::os::unix::fs::symlink(f.home.join("docs"), f.w.join("docs")).unwrap();
    let (status, out, _) = f.links(&[]);
    assert_eq!(status, 1, "{out}");
    assert!(out.contains("docs/a.md: cannot read: "), "{out}");
    assert!(
        out.contains("b.md:1:1 [[docs/a.md]] -> main docs/a.md"),
        "{out}"
    );
    assert!(out.contains("agent:.agents/plan.md:1:1 [[b.md]]"), "{out}");
    std::fs::remove_file(f.w.join("docs")).unwrap();
    std::fs::rename(f.home.join("docs"), f.w.join("docs")).unwrap();
    std::fs::remove_file(f.w.join("b.md")).unwrap();
    let (status, out, _) = f.links(&[]);
    assert_eq!(status, 1, "{out}");
    assert!(
        out.contains("b.md: cannot read: the working file is missing"),
        "{out}"
    );
}

#[test]
fn wkl_t11_a_pending_add_on_a_public_head_is_private() {
    let f = Fixture::new();
    write(&f.w, "a.md", "[[new.md]] [[fresh]] [[a.md]]\n");
    ok(f.w(&["v", "add", "--path", "a.md"]));
    f.commit(&f.w, &[]);
    write(&f.w, "new.md", "new\n");
    write(&f.w, "fresh/x.md", "x\n");
    ok(f.w(&["v", "add", "--path", "new.md", "--path", "fresh/x.md"]));
    assert!(
        f.row(&[], "[[new.md]]")
            .ends_with("a pending add of the working copy (private)")
    );
    assert!(f.row(&[], "[[fresh]]").ends_with("(private)"));
    assert!(f.row(&[], "[[a.md]]").ends_with("(public)"));
}

#[test]
fn wkl_t05_the_compartments_of_a_refused_state_are_not_left_out() {
    // A stock `fossil publish` of the newest C deletes its row of `private`. A read of
    // every part then shows the code only, so `links` refuses, and gives no answer that
    // another working copy would not give.
    let f = Fixture::new();
    write(&f.w, "a.md", "[[agent:.agents/plan.md]]\n");
    write(&f.w, PLAN, "plan\n");
    ok(f.w(&["v", "add", "--path", "a.md", "--path", PLAN]));
    let (_, c) = f.commit(&f.w, &[]);
    f.edit(&format!(
        "DELETE FROM private WHERE rid=(SELECT rid FROM blob WHERE uuid='{}');",
        c.unwrap()
    ));
    let (status, out, err) = f.links(&[]);
    assert_eq!(status, 1, "{out}");
    assert!(out.is_empty(), "{out}");
    assert!(
        err.contains("links cannot read the compartments of this working copy, and reads nothing"),
        "{err}"
    );
    assert!(!err.contains("shows the code only"), "{err}");
    // With a version too, because the list of the compartments comes from this state.
    let (status, out, _) = f.links(&["-r", "trunk"]);
    assert_eq!(status, 1, "{out}");
    assert!(out.is_empty(), "{out}");
}

#[test]
fn wkl_t24_a_point_with_no_code_and_compartment_main() {
    let e = Example::new();
    let task = e.f.task("Parser", &[]);
    let (_, point) = e.point(&task, &["--checkin", &format!("agent:{}", e.n1)]);
    let (status, _, err) = e.f.links(&["-r", &point, "--compartment", "main"]);
    assert_eq!(status, 1, "{err}");
    let cat = failed(
        e.f.w(&[
            "v",
            "cat",
            "-r",
            &point,
            "--compartment",
            "main",
            "--path",
            "a.md",
        ]),
        1,
    );
    assert!(err.contains("--compartment main: a point"), "{err}");
    assert!(cat.contains("--compartment main: a point"), "{cat}");
}

#[test]
fn wkl_t04_a_missing_path_names_the_pattern_that_claims_it() {
    let f = Fixture::new();
    write(
        &f.w,
        "a.md",
        "[[.agents/none.md]] [[main:.agents/none.md]] [[.claude-x/none.md]]\n",
    );
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let row = f.row(&[], "[[.agents/none.md]]");
    assert!(
        row.ends_with("no part holds path .agents/none.md in the working copy; the pattern .agents/* of the compartment agent claims it"),
        "{row}"
    );
    let main = f.row(&[], "[[main:.agents/none.md]]");
    assert!(
        main.contains("the code holds no path .agents/none.md") && main.contains("claims it"),
        "{main}"
    );
    // A pattern that no compartment holds names no compartment.
    let row = f.row(&[], "[[.claude-x/none.md]]");
    assert!(!row.contains("claims it"), "{row}");
}

#[test]
fn wkl_t07_the_shared_root_resolves() {
    let f = Fixture::new();
    let root = f.rows("SELECT head FROM g_checkout")[0].clone();
    write(&f.w, "a.md", &format!("[[checkin:{}]]\n", short(&root)));
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let row = f.row(&[], &format!("[[checkin:{}]]", short(&root)));
    assert!(
        row.ends_with(&format!("-> checkin {} main trunk (public)", short(&root))),
        "{row}"
    );
}

#[test]
fn wkl_t11_a_published_git_entry_is_public_and_a_task_stays_private() {
    let f = Fixture::new();
    let web = f.home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&f.home, &web, &["init", "-q", "-b", "main"]);
    std::fs::write(web.join("a.txt"), "a\n").unwrap();
    git(&f.home, &web, &["add", "a.txt"]);
    git(&f.home, &web, &["commit", "-q", "-m", "one"]);
    let added = ok(f.w(&[
        "v",
        "source",
        "add",
        "--backend",
        "git",
        "--path",
        web.to_str().unwrap(),
        "--label",
        "web",
    ]));
    let id = added.lines().next().unwrap().trim().to_owned();
    let task = f.task("Parser", &[]);
    write(
        &f.w,
        "a.md",
        &format!("[[artifact:{id}]] [[task:{task}]]\n"),
    );
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let artifact = format!("[[artifact:{id}]]");
    assert!(
        f.row(&[], &artifact)
            .ends_with("-> artifact git source \"web\" (private)"),
        "{}",
        f.row(&[], &artifact)
    );
    ok(f.w(&["v", "source", "publish", &id]));
    let row = f.row(&[], &artifact);
    assert!(
        row.ends_with("-> artifact git source \"web\" (public)"),
        "{row}"
    );
    assert!(
        f.row(&[], &format!("[[task:{task}]]"))
            .ends_with("(private)")
    );
    f.verify();
}

#[test]
fn wkl_t08_t15_captured_and_purged_sources_and_a_pending_add_over_a_purge() {
    let f = Fixture::new();
    // N1 holds the note .agents/t.md, with the code X1; X2 removes the note.
    write(&f.w, "src/a.rs", "x1\n");
    write(&f.w, ".agents/t.md", "[[src/a.rs]]\n");
    ok(f.w(&["v", "add", "--path", "src/a.rs", "--path", ".agents/t.md"]));
    let (x1, _) = f.commit(&f.w, &[]);
    let x1 = x1.unwrap();
    ok(f.w(&["v", "rm", "--path", ".agents/t.md"]));
    std::fs::remove_file(f.w.join(".agents/t.md")).unwrap();
    write(&f.w, "src/a.rs", "x2\n");
    f.commit(&f.w, &[]);
    // A captured Markdown working file.
    let outside = f.home.join("outside");
    write(&outside, "c.md", "Captured: [[src/a.rs]]\n");
    ok(f.w(&[
        "v",
        "capture",
        "--from",
        outside.join("c.md").to_str().unwrap(),
        "--as",
        "claude",
    ]));
    let (_, out, _) = f.links(&[]);
    assert!(!out.contains(".gossil/capture/"), "{out}");
    let c = f.rows(
        "SELECT b.uuid FROM blob b JOIN event e ON e.objid=b.rid ORDER BY e.mtime DESC LIMIT 1",
    )[0]
    .clone();
    let (_, out, err) = f.links(&["-r", &c]);
    assert!(
        out.contains("agent:.gossil/capture/claude/c.md:1:11 [[src/a.rs]] -> main src/a.rs"),
        "{out}{err}"
    );
    // A purge of the note: at X1 the source gives the line of the purge, and with no
    // version the working copy at X1 reads no such source.
    ok(f.w(&[
        "v",
        "purge",
        "files",
        ".agents/t.md",
        "--compartment",
        "agent",
        "--yes",
    ]));
    ok(f.w(&["v", "update", &x1]));
    let (status, out, _) = f.links(&["-r", &x1]);
    assert_eq!(status, 1, "{out}");
    assert!(
        out.contains("agent:.agents/t.md: cannot read: .agents/t.md: purged on "),
        "{out}"
    );
    write(&f.w, "a.md", "[[agent:.agents/t.md]]\n");
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let (_, out, _) = f.links(&[]);
    assert!(!out.contains("agent:.agents/t.md:"), "{out}");
    // A pending add over the purged working file is a source and a pending add.
    write(&f.w, ".agents/t.md", "[[a.md]]\n");
    ok(f.w(&["v", "add", "--path", ".agents/t.md"]));
    let (_, out, _) = f.links(&[]);
    assert!(
        out.contains("agent:.agents/t.md:1:1 [[a.md]] -> main a.md"),
        "{out}"
    );
    let row = f.row(&[], "[[agent:.agents/t.md]]");
    assert!(
        row.ends_with("-> agent .agents/t.md, a pending add of the working copy (private)"),
        "{row}"
    );
}

/// Store an artifact whose bytes are no manifest, as a check-in event of a pull can leave
/// it, and give its hash.
fn broken_checkin(repo: &Path) -> String {
    let repo = repo.to_owned();
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let bytes = b"no manifest\n";
            let hash = format!("abcdef0123{}", "0".repeat(54));
            let packed = gossil::compression::pack(bytes, -1).unwrap();
            connection
                .execute(
                    "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(902,0,?1,?2,?3)",
                    libsql::params![bytes.len() as i64, hash.clone(), packed],
                )
                .await
                .unwrap();
            connection
                .execute(
                    "INSERT INTO event(type,mtime,objid) VALUES('ci',2461406.0,902)",
                    (),
                )
                .await
                .unwrap();
            hash
        })
}

#[test]
fn wkl_t02_t08_each_target_that_names_nothing_and_each_source_that_cannot_be_read() {
    let e = Example::new();
    let f = &e.f;
    let task = f.task("Parser", &[]);
    let (_, first) = e.point(&task, &["--checkin", &e.a2]);
    let (_, second) = e.point(&task, &["--checkin", &e.a1]);
    let digits = |address: &str| address.trim_start_matches("point:").to_owned();
    let full = f.rows(&format!(
        "SELECT DISTINCT payload_hash FROM g_change_point WHERE payload_hash LIKE '{}%'",
        digits(&first)
    ))[0]
        .clone();
    let prefix = digits(&second)[..10].to_owned();
    let broken = format!("abcdef0123{}", "0".repeat(54));
    write(
        &f.w,
        "docs/t.md",
        &format!(
            "[[task:abc]] [[task:zzzzzz]] [[artifact:zzzzzz]] [[change:zzzzzz]]\n\
             [[checkin:0000000000]] [[point:0000000000]] [[point:{prefix}]] [[checkin:{}]]\n",
            &broken[..10]
        ),
    );
    write(&f.w, "docs/closed.md", "[[docs/t.md]]\n");
    write(&f.w, "docs/folder.md", "[[docs/t.md]]\n");
    ok(f.w(&[
        "v",
        "add",
        "--path",
        "docs/t.md",
        "--path",
        "docs/closed.md",
        "--path",
        "docs/folder.md",
    ]));
    // A second point whose address starts with the prefix of `second`, as a hand edit can
    // leave it.
    f.edit(&format!(
        "INSERT INTO g_change_point SELECT scope_key,'{prefix}'||substr(payload_hash,11),change_key,relation_id||'x',active,member_kind,compartment_id,compartment_store,member_ref FROM g_change_point WHERE payload_hash='{full}';"
    ));
    assert_eq!(broken_checkin(&f.repo), broken);
    let row = |written: &str| f.row(&["--path", "docs/t.md"], written);
    assert!(
        row("[[task:abc]]")
            .ends_with("task:abc is no Gest ID: an ID has up to 32 letters from k to z")
    );
    for (written, noun) in [
        ("[[task:zzzzzz]]", "task"),
        ("[[artifact:zzzzzz]]", "artifact"),
        ("[[change:zzzzzz]]", "change"),
    ] {
        let refused = row(written);
        assert!(
            refused.ends_with(&format!(
                "the SQLite file holds no {noun} whose ID starts with zzzzzz"
            )),
            "{refused}"
        );
    }
    assert!(
        row("[[checkin:0000000000]]")
            .ends_with("the SQLite file holds no check-in whose hash starts with 0000000000")
    );
    assert!(
        row("[[point:0000000000]]")
            .ends_with("the SQLite file holds no point whose address starts with point:0000000000")
    );
    let two = row(&format!("[[point:{prefix}]]"));
    assert!(
        two.contains(&format!("point:{prefix} names two or more points"))
            && two.contains(&format!("[[point:{prefix}"))
            && two.contains(&format!("[[point:{}", digits(&second))),
        "{two}"
    );
    let unread = row(&format!("[[checkin:{}]]", &broken[..10]));
    assert!(
        unread.contains(&format!("refused: the check-in {broken} cannot be read: ")),
        "{unread}"
    );
    // A working file that the user may not open, and a folder where a working file was.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(
        f.w.join("docs/closed.md"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    std::fs::remove_file(f.w.join("docs/folder.md")).unwrap();
    std::fs::create_dir(f.w.join("docs/folder.md")).unwrap();
    let (status, out, err) = f.links(&["--path", "docs"]);
    std::fs::set_permissions(
        f.w.join("docs/closed.md"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert_eq!(status, 1, "{err}");
    assert!(
        out.contains("docs/closed.md: cannot read: the working file cannot be opened"),
        "{out}"
    );
    assert!(
        out.contains("docs/folder.md: cannot read: the working file is not a regular file"),
        "{out}"
    );
    assert!(out.contains("docs/design.md:1:"), "{out}");
    // `--compartment agent` reads no working file of the code.
    let (status, out, err) = f.links(&["--compartment", "agent"]);
    assert_eq!(status, 0, "{err}");
    assert!(out.starts_with("agent:.agents/plan.md:1:"), "{out}");
    assert!(!out.contains("docs/"), "{out}");
    // At a version, a working file whose recorded size passes the ceiling of one artifact
    // is refused with no read.
    let plan =
        gossil::content_hash::hex(&gossil::content_hash::sha3(b"n1 [[src/a.rs]]\n", 256).unwrap());
    f.edit(&format!(
        "UPDATE blob SET size=3000000000 WHERE uuid='{plan}';"
    ));
    let (status, out, err) = f.links(&["-r", &e.a1, "--compartment", "agent"]);
    assert_eq!(status, 1, "{err}");
    assert!(
        out.contains(".agents/plan.md: cannot read: the working file is larger than the ceiling of one artifact"),
        "{out}"
    );
}

#[test]
fn wkl_t08_a_phantom_source_at_a_version_stops_the_read_as_cat_does() {
    let f = Fixture::new();
    write(&f.w, "docs/x.md", "[[docs/y.md]]\n");
    write(&f.w, "docs/y.md", "[[docs/x.md]]\n");
    ok(f.w(&["v", "add", "--path", "docs/x.md", "--path", "docs/y.md"]));
    f.commit(&f.w, &[]);
    // A stock content erase of an older artifact leaves its blob a phantom.
    let hash =
        gossil::content_hash::hex(&gossil::content_hash::sha3(b"[[docs/x.md]]\n", 256).unwrap());
    f.edit(&format!(
        "UPDATE blob SET size=-1,content=NULL WHERE uuid='{hash}'; INSERT INTO phantom SELECT rid FROM blob WHERE uuid='{hash}';"
    ));
    let (status, out, err) = f.links(&["-r", "current"]);
    assert_eq!(status, 1, "{err}");
    assert_eq!(out, "");
    let cat = failed(
        f.w(&["v", "cat", "-r", "current", "--path", "docs/x.md"]),
        1,
    );
    assert!(err.contains("recording full content unavailable"), "{err}");
    assert!(cat.contains("recording full content unavailable"), "{cat}");
}

#[test]
fn wkl_t12_an_empty_path_and_a_failed_write_of_the_rows() {
    let f = Fixture::new();
    write(&f.w, "a.md", "[[a.md]]\n");
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let (status, _, err) = f.links(&["--path", ""]);
    assert_eq!(status, 1, "{err}");
    assert!(err.contains("an empty path names no file"), "{err}");
    // Standard output that takes no byte fails the command after the read.
    let mut command = Command::new(GOS);
    command
        .env("HOME", &f.home)
        .env("XDG_CONFIG_HOME", &f.home)
        .env("XDG_DATA_HOME", &f.home)
        .env("GOSSIL_USER", "tester")
        .current_dir(&f.w)
        .args(["v", "links"])
        .stdin(Stdio::null())
        .stdout(std::fs::File::create("/dev/full").unwrap());
    let out = command.output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{err}");
    assert!(err.contains("No space left on device"), "{err}");
}

#[test]
fn wkl_t11_a_path_and_a_check_in_of_a_private_branch_are_private() {
    let e = Example::new();
    let f = &e.f;
    // The working copy is at B1, a check-in of the private branch B.
    let shown = f.row(&["--path", PLAN], "[[src/a.rs]]");
    assert!(
        shown.ends_with(&format!("-> main src/a.rs at {} (private)", short(&e.b1))),
        "{shown}"
    );
    let at_b1 = f.row(&["--path", PLAN, "-r", &e.b1], "[[src/a.rs]]");
    assert!(at_b1.ends_with("(private)"), "{at_b1}");
    let at_a1 = f.row(&["--path", PLAN, "-r", &e.a1], "[[src/a.rs]]");
    assert!(
        at_a1.ends_with(&format!("-> main src/a.rs at {} (public)", short(&e.a1))),
        "{at_a1}"
    );
    write(
        &f.w,
        "docs/c.md",
        &format!(
            "[[checkin:{}]] [[checkin:{}]]\n",
            short(&e.b1),
            short(&e.a1)
        ),
    );
    ok(f.w(&["v", "add", "--path", "docs/c.md"]));
    let b1 = f.row(
        &["--path", "docs/c.md"],
        &format!("[[checkin:{}]]", short(&e.b1)),
    );
    assert!(b1.ends_with(" main B (private)"), "{b1}");
    let a1 = f.row(
        &["--path", "docs/c.md"],
        &format!("[[checkin:{}]]", short(&e.a1)),
    );
    assert!(a1.ends_with(" main trunk (public)"), "{a1}");
}

#[test]
fn wkl_t21_a_path_with_a_dot_or_a_trailing_slash_at_the_root() {
    let f = Fixture::new();
    write(&f.w, "docs/a.md", "[[docs/b.md]]\n");
    write(&f.w, "docs/b.md", "b\n");
    ok(f.w(&["v", "add", "--path", "docs"]));
    let (status, plain, err) = f.links(&["--path", "docs"]);
    assert_eq!(status, 0, "{err}");
    assert!(
        plain.contains("docs/a.md:1:1 [[docs/b.md]] -> main docs/b.md"),
        "{plain}"
    );
    for form in ["./docs", "docs/", "./docs/a.md"] {
        let (status, out, err) = f.links(&["--path", form]);
        assert_eq!(status, 0, "{form}: {err}");
        assert_eq!(out, plain, "{form}");
    }
}

#[test]
fn wkl_t09_a_check_in_with_a_long_branch_name_resolves() {
    let e = Example::new();
    let f = &e.f;
    write(
        &f.w,
        "docs/c.md",
        &format!("[[checkin:{}]] [[docs/design.md]]\n", short(&e.b1)),
    );
    ok(f.w(&["v", "add", "--path", "docs/c.md"]));
    // A stock `fossil branch new` takes a branch name of any length.
    let long = "b".repeat(4100);
    f.edit(&format!(
        "UPDATE tagxref SET value='{long}' WHERE tagid=8 AND rid=(SELECT rid FROM blob WHERE uuid='{}');",
        e.b1
    ));
    let (status, out, err) = f.links(&["--path", "docs/c.md"]);
    assert_eq!(status, 0, "{err}");
    assert!(
        out.contains(&format!(" main {long} (private)")),
        "{out}{err}"
    );
    assert!(
        out.contains("[[docs/design.md]] -> main docs/design.md"),
        "{out}"
    );
}

/// Make a task with a description, and give its full ID.
fn task_with(f: &Fixture, title: &str, description: &str) -> String {
    let short = ok(f.w(&["i", "task", "create", "-q", "-d", description, title]));
    full(f, short.trim())
}

/// Give the full ID of a task from the short ID that `task create -q` prints.
fn full(f: &Fixture, short: &str) -> String {
    let ids = f.rows(&format!(
        "SELECT id FROM g_gest_tasks WHERE id GLOB '{short}*'"
    ));
    assert_eq!(ids.len(), 1, "{ids:?}");
    ids[0].clone()
}

/// Make a change with no task and a description, and give its key.
fn change_with(f: &Fixture, title: &str, description: &str) -> String {
    let made = ok(f.w(&["v", "change", "new", "--title", title]));
    let key = made
        .lines()
        .find_map(|line| line.strip_prefix("current change: "))
        .unwrap_or_else(|| panic!("{made}"))
        .to_owned();
    ok(f.w(&["v", "change", "describe", &key, "-m", description]));
    key
}

/// Give the row of an output that holds a written link.
fn row_of<'a>(out: &'a str, written: &str) -> &'a str {
    out.lines()
        .find(|line| line.contains(&format!(" {written} -> ")))
        .unwrap_or_else(|| panic!("no row of {written} in {out}"))
}

#[test]
fn kyoknqnk_rows_of_text_escape_the_control_characters_of_a_source() {
    let f = Fixture::new();
    let task = task_with(&f, "Red \u{1b}[31mtitle\u{7}", "body");
    write(
        &f.w,
        "a.md",
        &format!("[[x\u{1b}]0;owned\u{7}.md|la\u{1b}[2Jbel]] [[task:{task}]] [[ab\u{202e}c.md]]\n"),
    );
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let (status, out, err) = f.links(&[]);
    assert_eq!(status, 1, "{err}");
    assert!(
        !out.chars().any(|c| c.is_control() && c != '\n') && !out.contains('\u{202e}'),
        "{out:?}"
    );
    assert!(
        out.contains("a.md:1:1 [[x\\u{1b}]0;owned\\u{7}.md|la\\u{1b}[2Jbel]] -> refused: no part holds path x\\u{1b}]0;owned\\u{7}.md"),
        "{out}"
    );
    assert!(out.contains("[[ab\\u{202e}c.md]]"), "{out}");
    assert!(
        row_of(&out, &format!("[[task:{task}]]"))
            .ends_with("-> task \"Red \\u{1b}[31mtitle\\u{7}\" open (private)"),
        "{out}"
    );
    // The text of a task as a source is escaped too.
    let (_, out, _) = f.links(&[&format!("task:{task}")]);
    assert!(out.is_empty(), "{out}");
    let other = task_with(&f, "Plain", &format!("[[task:{task}]] [[\u{1b}c]]"));
    let (status, out, _) = f.links(&[&format!("task:{other}")]);
    assert_eq!(status, 1);
    assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{out:?}");
    assert!(out.contains("[[\\u{1b}c]] -> refused"), "{out}");
    // JSON gives the exact text, escaped as JSON escapes it.
    let (_, out, _) = f.links(&["--json"]);
    assert!(!out.chars().any(|c| c.is_control() && c != '\n'), "{out:?}");
    let first: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(
        first["written"],
        "[[x\u{1b}]0;owned\u{7}.md|la\u{1b}[2Jbel]]"
    );
    assert_eq!(first["label"], "la\u{1b}[2Jbel");
    f.verify();
}

#[test]
fn wkl_t09_t10_t12_a_task_and_a_change_as_sources() {
    let e = Example::new();
    let f = &e.f;
    let agent = f.rows("SELECT compartment_id FROM g_compartment WHERE name='agent'")[0].clone();
    let parser = full(f, &f.task("Parser", &[]));
    let key = change_with(f, "native", "native");
    // The description of a change is a source of its own.
    let described = change_with(f, "described", &format!("Starts at [[checkin:{}]].", e.a1));
    let task = task_with(
        f,
        &format!("Plan of [[checkin:{}]]", e.a2),
        &format!(
            "Follow [[agent:{PLAN}]].\n\
             [[task:{parser}]] [[change:{key}]] [[artifact:{agent}]]\n\
             [[change:{agent}]] [[change:task:{parser}]] [[git:abc123]] [[./x.md]]\n"
        ),
    );
    let (status, out, err) = f.links(&[&format!("task:{}", &task[..10])]);
    assert_eq!(status, 1, "{err}");
    let source = format!("task:{task}");
    // The title is row 1, and the description starts on row 2.
    assert!(
        out.starts_with(&format!(
            "{source}:1:9 [[checkin:{}]] -> checkin {} main trunk (public)\n{source}:2:8 [[agent:{PLAN}]] -> agent {PLAN} at {} (private)\n",
            e.a2,
            short(&e.a2),
            short(&e.n3)
        )),
        "{out}"
    );
    assert!(
        row_of(&out, &format!("[[task:{parser}]]")).ends_with("-> task \"Parser\" open (private)")
    );
    assert!(
        row_of(&out, &format!("[[change:{key}]]")).ends_with("-> change \"native\" open (private)")
    );
    assert!(
        row_of(&out, &format!("[[artifact:{agent}]]"))
            .ends_with("-> artifact compartment \"agent\" (private)")
    );
    assert!(row_of(&out, &format!("[[change:{agent}]]")).contains("names no change"));
    assert!(
        row_of(&out, &format!("[[change:task:{parser}]]"))
            .contains("a task can have several changes")
    );
    // WKL-T10.
    assert!(row_of(&out, "[[git:abc123]]").contains("Git commits come in a later amendment"));
    assert!(row_of(&out, "[[./x.md]]").contains("a task, an artifact or a change has none"));
    // WKL-T12: the path link resolves in the working copy where the command runs, at B1 in
    // `w` and at A2 in a working copy at the tip of `trunk`.
    let v = f.open("v");
    let (_, out, _) = f.links_in(&v, &[&source]);
    assert!(
        row_of(&out, &format!("[[agent:{PLAN}]]"))
            .ends_with(&format!("-> agent {PLAN} at {} (private)", short(&e.n2))),
        "{out}"
    );
    let (_, out, _) = f.links(&[&source, "-r", &e.a1]);
    assert!(
        row_of(&out, &format!("[[agent:{PLAN}]]")).contains(short(&e.n1)),
        "{out}"
    );
    // With --repository and no working copy, the path link is refused by name, also with -r,
    // and each other link resolves.
    let repo = f.repo_text();
    for extra in [&[][..], &["-r", e.a1.as_str()]] {
        let mut args = vec!["--repository", repo.as_str(), source.as_str()];
        args.extend_from_slice(extra);
        let (status, out, err) = f.links_in(&f.home, &args);
        assert_eq!(status, 1, "{err}");
        assert!(
            row_of(&out, &format!("[[agent:{PLAN}]]")).contains(
                "refused: the link names a path, and no working copy holds the current folder"
            ),
            "{out}"
        );
        assert!(row_of(&out, &format!("[[task:{parser}]]")).ends_with("open (private)"));
        assert!(row_of(&out, &format!("[[checkin:{}]]", e.a2)).ends_with("(public)"));
    }
    // A change as a source reads its description, by a prefix of its key.
    let (status, out, err) = f.links(&[&format!("change:{}", &described[..8])]);
    assert_eq!(status, 0, "{err}");
    assert_eq!(
        out,
        format!(
            "change:{described}:2:11 [[checkin:{}]] -> checkin {} main trunk (public)\n",
            e.a1,
            short(&e.a1)
        )
    );
    // An artifact as a source, and the sources in the order given, in JSON.
    let (status, out, _) = f.links(&[&format!("artifact:{described}"), &source, "--json"]);
    assert_eq!(status, 1);
    let first: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    assert_eq!(first["source"], format!("artifact:{described}"));
    assert_eq!(first["part"], serde_json::Value::Null);
    assert_eq!(first["offset"], 20);
    // A source that names nothing, or two, cannot be read, and the command reads the next.
    let other = full(f, &f.task("Other", &[]));
    let common = parser
        .chars()
        .zip(other.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let (status, out, _) = f.links(&["task:zzzz", &format!("task:{}", &parser[..common]), &source]);
    assert_eq!(status, 1);
    let mut rows = out.lines();
    assert_eq!(
        rows.next().unwrap(),
        "task:zzzz: cannot read: the SQLite file holds no task whose ID starts with zzzz"
    );
    if common > 0 {
        let two = rows.next().unwrap();
        assert!(
            two.contains("names two or more") && two.contains(&other),
            "{two}"
        );
    }
    assert!(out.contains(&format!("{source}:1:9 ")), "{out}");
    f.verify();
}

#[test]
fn wkl_t16_a_task_source_over_a_git_worktree() {
    let f = Fixture::new();
    write(&f.w, "a.md", "a\n");
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let (code, _) = f.commit(&f.w, &[]);
    let code = code.unwrap();
    let web = f.home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&f.home, &web, &["init", "-q", "-b", "main"]);
    std::fs::write(web.join("x.md"), "x\n").unwrap();
    git(&f.home, &web, &["add", "x.md"]);
    git(&f.home, &web, &["commit", "-q", "-m", "one"]);
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "web",
            "--root",
            web.to_str().unwrap(),
        ],
    ));
    let key = change_with(&f, "native", "native");
    let task = task_with(
        &f,
        "Web",
        &format!("[[change:{key}]] [[checkin:{code}]] [[agent:{PLAN}]] [[a.md]]"),
    );
    let (status, out, err) = f.links_in(&web, &[&format!("task:{task}")]);
    assert_eq!(status, 1, "{err}");
    assert!(
        row_of(&out, &format!("[[change:{key}]]")).ends_with("open (private)"),
        "{out}"
    );
    assert!(row_of(&out, &format!("[[checkin:{code}]]")).ends_with("main trunk (public)"));
    for path in [format!("[[agent:{PLAN}]]"), "[[a.md]]".to_owned()] {
        assert!(
            row_of(&out, &path)
                .contains("gos v links reads no path over a Git worktree in this build")
                && row_of(&out, &path).contains("WKL-13"),
            "{out}"
        );
    }
    // The path forms and the check exit 69 there and read nothing.
    for args in [&["--private"][..], &["--path", "x.md"]] {
        let (status, out, err) = f.links_in(&web, args);
        assert_eq!((status, out.as_str()), (69, ""), "{err}");
        assert!(err.contains("WKL-13"), "{err}");
    }
    f.verify();
}

/// Write `docs/design.md` in `w`.
fn design(e: &Example, text: &str) {
    write(&e.f.w, "docs/design.md", text);
}

#[test]
fn wkl_t20_the_check_lists_each_private_refused_or_short_link() {
    let e = Example::new();
    let f = &e.f;
    let task = full(f, &f.task("Parser", &[]));
    write(&f.w, "new.md", "new\n");
    ok(f.w(&["v", "add", "--path", "new.md"]));
    design(
        &e,
        &format!(
            "The plan is [[agent:{PLAN}|the agent's plan]].\n\
             The work is [[task:{task}]], which started at [[checkin:{}]].\n\
             Public: [[checkin:{}]] [[src/a.rs]] [[new.md]] [[docs]] [[main:docs/design.md]].\n\
             Private: [[checkin:{}]]. Missing: [[gone.md]].\n",
            &e.a1[..12],
            e.a2,
            e.b1
        ),
    );
    let (status, out, err) = f.links(&["--private"]);
    assert_eq!(status, 1, "{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 5, "{out}");
    assert!(
        rows[0].starts_with(&format!(
            "docs/design.md:1:13 [[agent:{PLAN}|the agent's plan]] -> agent {PLAN} at {} (private)",
            short(&e.n3)
        )),
        "{out}"
    );
    assert!(
        rows[1].ends_with("-> task \"Parser\" open (private)"),
        "{out}"
    );
    assert_eq!(
        rows[2],
        format!(
            "docs/design.md:2:73 [[checkin:{}]] -> checkin {} main trunk (public), a prefix of 12 digits",
            &e.a1[..12],
            short(&e.a1)
        )
    );
    assert!(
        rows[3].contains(&format!(
            "[[checkin:{}]] -> checkin {} main B (private)",
            e.b1,
            short(&e.b1)
        )),
        "{out}"
    );
    assert!(
        rows[4].contains("[[gone.md]] -> refused: no part holds path gone.md"),
        "{out}"
    );
    // At a version the check reads the tree of the version, where the pending add is missing.
    let (status, out, _) = f.links(&["--private", "-r", &e.a1]);
    assert_eq!(status, 1);
    assert_eq!(
        out,
        format!(
            "docs/design.md:1:13 [[agent:{PLAN}|the agent's plan]] -> agent {PLAN} at {} (private)\n",
            short(&e.n1)
        )
    );
    let (_, out, _) = f.links(&["--private", "-r", &e.b1, "--json"]);
    let object: serde_json::Value = serde_json::from_str(out.lines().next().unwrap()).unwrap();
    for field in [
        "source", "part", "line", "written", "short", "resolved", "refusal",
    ] {
        assert!(object.get(field).is_some(), "{field}: {object}");
    }
    // Plain text names the same things with no link, and the check lists nothing.
    design(
        &e,
        &format!("The plan is in {PLAN} of agent. The work is task {task}.\n[[src/a.rs]]\n"),
    );
    let (status, out, err) = f.links(&["--private"]);
    assert_eq!((status, out.as_str()), (0, ""), "{err}");
    // A Markdown working file of the code that is not UTF-8 is listed by name.
    std::fs::write(f.w.join("new.md"), [0xff, 0xfe]).unwrap();
    let (status, out, _) = f.links(&["--private"]);
    assert_eq!(status, 1);
    assert_eq!(
        out,
        "new.md: cannot read: the working file is not UTF-8 text\n"
    );
    f.verify();
}

#[test]
fn wkl_t28_the_check_lists_a_path_of_a_private_branch_and_an_unknown_prefix_alone() {
    let e = Example::new();
    let f = &e.f;
    // Only the private branch B holds src/x.rs.
    write(&f.w, "src/x.rs", "x\n");
    ok(f.w(&["v", "add", "--path", "src/x.rs"]));
    f.commit(&f.w, &[]);
    ok(f.w(&["v", "update", "trunk"]));
    design(
        &e,
        "[[main:src/x.rs]] [[notes:a.md]] `[[task:lpsw]]`\n\n<!-- [[change:mnop]] -->\n",
    );
    write(&f.w, "notes.txt", "[[notes:a.md]]\n");
    ok(f.w(&["v", "add", "--path", "notes.txt"]));
    let comment = format!("see [[task:lpsw]] and [[agent:{PLAN}]]");
    ok(f.w(&["v", "commit", "-m", &comment]));
    let (status, out, err) = f.links(&["--private"]);
    assert_eq!(status, 1, "{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 2, "{out}");
    assert!(
        rows[0].starts_with(
            "docs/design.md:1:1 [[main:src/x.rs]] -> refused: the code holds no path src/x.rs"
        ),
        "{out}"
    );
    assert!(
        rows[1].starts_with("docs/design.md:1:19 [[notes:a.md]] -> refused: the prefix \"notes\""),
        "{out}"
    );
    let (status, out, _) = f.links(&["--private", "--path", "notes.txt", "--markdown"]);
    assert_eq!(status, 1);
    assert!(
        out.starts_with("notes.txt:1:1 [[notes:a.md]] -> refused"),
        "{out}"
    );
    f.verify();
}

#[test]
fn wkl_t29_the_check_refuses_a_compartment_and_a_task_and_reads_the_code_alone() {
    let f = Fixture::new();
    let task = f.task("Parser", &[]);
    // A commit and a land read no link text, and print what they print with no link.
    write(&f.w, "a.md", &format!("[[task:{task}]]\n"));
    ok(f.w(&["v", "add", "--path", "a.md"]));
    let committed = ok(f.w(&["v", "commit", "--branch", "feat", "-m", "links"]));
    assert!(
        !committed.contains("[[") && !committed.to_lowercase().contains("link"),
        "{committed}"
    );
    let landed = ok(f.w(&["v", "land", "feat", "-m", "land"]));
    assert!(
        !landed.contains("[[") && !landed.to_lowercase().contains("link"),
        "{landed}"
    );
    write(&f.w, PLAN, &format!("[[task:{task}]]\n"));
    ok(f.w(&["v", "add", "--path", PLAN]));
    for args in [
        &["--private", "--compartment", "agent"][..],
        &["--private", &format!("task:{task}")],
        &["--private", "--path", PLAN],
    ] {
        let (status, out, err) = f.links(args);
        assert_eq!((status, out.as_str()), (64, ""), "{args:?}: {err}");
    }
    let (_, _, err) = f.links(&["--private", "--path", PLAN]);
    assert!(
        err.contains(".agents/plan.md is a working file of the compartment agent"),
        "{err}"
    );
    // A path that no part holds is no working file of a compartment, and is listed as a
    // source that cannot be read.
    let (status, out, err) = f.links(&["--private", "--path", "gone.md"]);
    assert_eq!(status, 1, "{err}");
    assert!(out.starts_with("gone.md: cannot read: "), "{out}");
    // A folder takes only the working files of the code below it.
    let (status, out, _) = f.links(&["--private", "--path", "."]);
    assert_eq!(status, 1);
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(out.starts_with("a.md:1:1 "), "{out}");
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

/// WKL-T18 and WKL-T19: a public working file with links to private things, then a rebuild of
/// a copy, both clone forms, a push, `fossil clone --private` and a ticket configuration
/// import. No clone and no push holds anything because of a link, and stock Fossil writes no
/// `backlink` row for a wikilink in the text of a task.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn wkl_t18_t19_stock_fossil_and_the_links_of_a_public_working_file() {
    let e = Example::new();
    let f = &e.f;
    let pushed = f.home.join("pushed");
    fossil(
        &f.home,
        &f.home,
        &["clone", &f.repo_text(), pushed.to_str().unwrap()],
    );
    ok(f.w(&["v", "update", "trunk"]));
    let task = task_with(
        f,
        "Secret task title",
        &format!(
            "Secret task text [[checkin:{}]] [[agent:x.md]] [{}]",
            e.b1,
            &e.a1[..10]
        ),
    );
    let (key, point) = e.point(&task, &["--checkin", &e.b1]);
    let point = point.trim_start_matches("point:").to_owned();
    let text = format!(
        "Plan [[agent:{PLAN}]], task [[task:{task}]], check-in [[checkin:{}]], point [[point:{point}]].\n",
        e.b1
    );
    design(&e, &text);
    let (public, _) = f.commit(&f.w, &[]);
    let public = public.unwrap();
    let (status, out, _) = f.links(&["--private"]);
    assert_eq!(status, 1);
    assert_eq!(out.lines().count(), 4, "{out}");
    // The text of the working file names B1, the task and the point, and the clones hold that
    // text. They hold no artifact of B1 and no C, task, change or point.
    let secrets = [
        e.n2.clone(),
        e.n3.clone(),
        key.clone(),
        "n2 [[src/a.rs]]".to_owned(),
        "Secret task title".to_owned(),
        "Secret task text".to_owned(),
        "n3 [[src/a.rs]]".to_owned(),
        "gossil-compartment/".to_owned(),
    ];
    let url = format!("file://{}", f.repo.display());
    let backlinks = |path: &Path| {
        fossil(
            &f.home,
            &f.home,
            &[
                "sql",
                "-R",
                path.to_str().unwrap(),
                "SELECT target||' '||srctype FROM backlink ORDER BY 1",
            ],
        )
    };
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
            holds(&f.home, &clone, &public),
            "{} lacks the commit",
            clone.display()
        );
        assert!(holds(&f.home, &clone, &text));
        assert_eq!(backlinks(&clone), "");
        let held = fossil(
            &f.home,
            &f.home,
            &[
                "sql",
                "-R",
                clone.to_str().unwrap(),
                &format!("SELECT count(*) FROM blob WHERE uuid='{}'", e.b1),
            ],
        );
        assert_eq!(held, "0\n", "{} holds B1", clone.display());
        let tickets = fossil(
            &f.home,
            &f.home,
            &[
                "sql",
                "-R",
                clone.to_str().unwrap(),
                "SELECT count(*) FROM ticket",
            ],
        );
        assert_eq!(tickets, "0\n");
    }
    fossil(
        &f.home,
        &f.home,
        &["push", pushed.to_str().unwrap(), "-R", &f.repo_text()],
    );
    for secret in &secrets {
        assert!(!holds(&f.home, &pushed, secret), "the push holds {secret}");
    }
    assert!(holds(&f.home, &pushed, &text));
    assert_eq!(backlinks(&pushed), "");
    assert_eq!(backlinks(&f.repo), "");
    // A rebuild of a copy fills `backlink` only from Fossil's hash links, and never from a
    // wikilink of a working file or of a task.
    let copy = f.home.join("copy.gossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    fossil(&f.home, &f.home, &["rebuild", copy.to_str().unwrap()]);
    let rebuilt = backlinks(&copy);
    assert!(!rebuilt.contains(&e.b1[..10]), "{rebuilt}");
    // WKL-T19: a clone with the private artifacts and a ticket configuration import read the
    // `[HASH]` link of the task, and no wikilink.
    let private = f.home.join("private.fossil");
    fossil(
        &f.home,
        &f.home,
        &[
            "clone",
            "--no-open",
            "--private",
            &f.repo_text(),
            private.to_str().unwrap(),
        ],
    );
    let found = backlinks(&private);
    assert!(found.contains(&format!("{} 1", &e.a1[..10])), "{found}");
    assert!(!found.contains(&e.b1[..10]), "{found}");
    let imported = f.home.join("imported.gossil");
    std::fs::copy(&f.repo, &imported).unwrap();
    let settings = f.home.join("ticket.cfg");
    fossil(
        &f.home,
        &f.home,
        &[
            "configuration",
            "export",
            "ticket",
            settings.to_str().unwrap(),
            "-R",
            imported.to_str().unwrap(),
        ],
    );
    fossil(
        &f.home,
        &f.home,
        &[
            "configuration",
            "import",
            settings.to_str().unwrap(),
            "-R",
            imported.to_str().unwrap(),
        ],
    );
    let found = backlinks(&imported);
    assert_eq!(found, format!("{} 1\n", &e.a1[..10]));
    f.verify();
}

#[test]
fn wkl_t20_before_a_land_the_check_reads_the_tip_of_the_branch() {
    let f = Fixture::new();
    write(&f.w, PLAN, "plan\n");
    write(&f.w, "docs/c.md", &format!("Plan: [[agent:{PLAN}]]\n"));
    ok(f.w(&["v", "add", "--path", PLAN, "--path", "docs/c.md"]));
    ok(f.w(&["v", "commit", "--branch", "feat", "-m", "feat"]));
    // An unsaved edit drops the link on disk, and the tip of the branch still holds it.
    write(&f.w, "docs/c.md", "Plan: see the agent\n");
    let (status, out, err) = f.links(&["--private"]);
    assert_eq!((status, out.as_str()), (0, ""), "{err}");
    let (status, out, err) = f.links(&["--private", "-r", "feat"]);
    assert_eq!(status, 1, "{err}");
    assert!(
        out.starts_with(&format!(
            "docs/c.md:1:7 [[agent:{PLAN}]] -> agent {PLAN} at "
        )),
        "{out}"
    );
    f.verify();
}

/// Give finite admission ceilings that every fixture fits, for a call of the library.
fn library_limits() -> gossil::storage::AdmissionLimits {
    gossil::storage::AdmissionLimits {
        content: gossil::storage::Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 64 << 20,
            max_total_decoded_bytes: 256 << 20,
        },
        parser: gossil::artifact::ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        },
    }
}

/// Give the tracking ceilings of a call of the library, with a largest text of `retained`
/// bytes.
fn library_tracking(retained: u64) -> gossil::storage::TrackingLimits {
    gossil::storage::TrackingLimits {
        paths: 128,
        path_bytes: 4096,
        components: 32,
        retained_bytes: retained,
        io_buffer_bytes: 1024,
    }
}

/// The library refuses by itself each form that the command line refuses first, reads a
/// task source over a Git worktree, and lists a text over the ceiling of one artifact by its
/// reason (WKL-08, WKL-12, WKL-13 and WKL-14). A prefix that names two tasks lists both, and
/// the path forms with `--repository` and no working copy exit 69.
#[test]
fn the_library_refuses_each_form_and_lists_a_source_over_the_ceiling() {
    let f = Fixture::new();
    let web = f.home.join("web");
    std::fs::create_dir(&web).unwrap();
    git(&f.home, &web, &["init", "-q", "-b", "main"]);
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &f.repo_text(),
            "--checkout",
            "web",
            "--root",
            web.to_str().unwrap(),
        ],
    ));
    let task = task_with(
        &f,
        "Long",
        "[[a.md]] and a description of more than four bytes",
    );
    let source = [format!("task:{task}")];
    let other = ["checkin:abcd".to_owned()];
    let paths = ["a.md".to_owned()];
    let none: [String; 0] = [];
    let before = f.dump();
    let request = |entities, paths, compartment, private| gossil::storage::LinksRequest {
        version: None,
        paths,
        compartment,
        markdown: false,
        entities,
        private,
    };
    let refusals = [
        (
            Some("w"),
            request(&source[..], &paths[..], None, false),
            "with no --path",
        ),
        (
            Some("w"),
            request(&none[..], &none[..], Some("agent"), true),
            "takes no --compartment",
        ),
        (
            None,
            request(&none[..], &none[..], None, false),
            "no working copy holds the current folder",
        ),
        (
            Some("w"),
            request(&other[..], &none[..], None, false),
            "links takes a source",
        ),
        (
            Some("web"),
            request(&none[..], &none[..], None, false),
            "over a Git worktree",
        ),
    ];
    let repo = f.repo.clone();
    let report = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut owner =
                gossil::storage::LocalOwnerRepository::open_read_only(&repo, library_limits())
                    .await
                    .unwrap();
            for (checkout, request, words) in refusals {
                let error = owner
                    .resolve_links(
                        checkout,
                        request,
                        library_limits(),
                        library_tracking(1 << 20),
                    )
                    .await
                    .unwrap_err();
                let cause = std::error::Error::source(&error).unwrap().to_string();
                assert!(cause.contains(words), "{cause}");
                assert_eq!(cause, error.to_string());
            }
            // Over a Git worktree a task source is read, and a text over the ceiling of one
            // artifact is listed by its reason.
            owner
                .resolve_links(
                    Some("web"),
                    request(&source[..], &none[..], None, false),
                    library_limits(),
                    library_tracking(4),
                )
                .await
                .unwrap()
        });
    assert_eq!(f.dump(), before, "a call of the library changed a row");
    assert_eq!(report.sources.len(), 1);
    assert_eq!(report.sources[0].path, format!("task:{task}"));
    assert_eq!(
        report.sources[0].links.as_ref().unwrap_err(),
        "the text is larger than the ceiling of one artifact, 4 bytes"
    );
    // A prefix of a source that names two tasks lists both as candidates.
    let first = &task[..1];
    let mut twin = None;
    for index in 0..400 {
        let id = full(
            &f,
            ok(f.w(&["i", "task", "create", "-q", "-d", "x", &format!("T{index}")])).trim(),
        );
        if id[..1] == *first {
            twin = Some(id);
            break;
        }
    }
    let twin = twin.expect("a task that shares the first letter");
    let (status, out, err) = f.links(&[&format!("task:{first}")]);
    assert_eq!(status, 1, "{err}");
    assert!(
        out.starts_with(&format!("task:{first}: cannot read: "))
            && out.contains("; candidates: ")
            && out.contains(&task[..8])
            && out.contains(&twin[..8]),
        "{out}"
    );
    // With `--repository` and no working copy, a path form exits 69 and reads nothing.
    for args in [&[][..], &["--private"]] {
        let mut all = vec!["--repository", f.repo.to_str().unwrap()];
        all.extend_from_slice(args);
        let (status, out, err) = f.links_in(&f.home, &all);
        assert_eq!((status, out.as_str()), (69, ""), "{err}");
        assert!(
            err.contains("no working copy holds the current folder") && err.contains("WKL-14"),
            "{err}"
        );
    }
    f.verify();
}
