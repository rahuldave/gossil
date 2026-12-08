//! Check the path roles of COMP-09 through fresh processes: `gos v roles show`,
//! `gos v roles set`, and the private scope that `gos v add` gives a new agentic path.
//!
//! The tests follow the acceptance cases ROLE-T01 to ROLE-T09, COMP-T15, COMP-T26,
//! COMP-T27 and CAT-T14 of the specification. The ignored tests run the pinned Fossil
//! 2.29. A rebuild keeps the row (ROLE-T06), a clone over HTTP does not get it, and a
//! clone of the file keeps it, as the accepted difference SYNC-DEV-04 says (ROLE-T05).
//! `roles set` repairs a bad row after a stock arrival. Run them with
//! `just tutorial-fossil`.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

/// The list that `gos v init` writes.
const DEFAULT: &str = ".agents/*\n.claude/*\n.jlog/*\n.agent/*\n";

/// A fixture home with a repository and a checkout `work` at `root`.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The fixture home, which no checkout holds.
    home: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The repository file.
    repo: PathBuf,
}

impl Fixture {
    /// Make the repository with `init` and open `work` at the root.
    fn new() -> Self {
        Self::with("init")
    }

    /// Make the repository with `verb`, `init` or `new`, and open `work` at the root.
    fn with(verb: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let home = std::fs::canonicalize(temp.path()).unwrap();
        let root = home.join("root");
        std::fs::create_dir_all(&root).unwrap();
        let fixture = Self {
            _temp: temp,
            repo: home.join("repo.gossil"),
            home,
            root,
        };
        let repo = fixture.repo_text();
        ok(fixture.run(&fixture.home, &["v", verb, &repo]));
        let root = fixture.root.to_str().unwrap().to_owned();
        ok(fixture.run(
            &fixture.home,
            &[
                "v",
                "open",
                "--repository",
                &repo,
                "--checkout",
                "work",
                "--root",
                &root,
            ],
        ));
        fixture
    }

    /// The repository path as text.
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

    /// Run `gos` in the root of the checkout.
    fn here(&self, args: &[&str]) -> Output {
        self.run(&self.root, args)
    }

    /// Write a file of the checkout, with its folders.
    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// The lines of `status` after its legend, each as `STATE\tSCOPE\t"PATH"`.
    fn status(&self) -> Vec<String> {
        let out = ok(self.here(&["v", "status"]));
        out.lines().skip(1).map(str::to_owned).collect()
    }

    /// The value of the row `gossil-agentic-glob`, or `None` when it is absent.
    fn row(&self) -> Option<String> {
        rows(
            &self.repo,
            "SELECT value FROM config WHERE name='gossil-agentic-glob'",
        )
        .into_iter()
        .next()
    }

    /// Run one SQL statement on the repository, as a hand edit would.
    fn edit(&self, sql: &str) {
        let repo = self.repo.clone();
        let sql = sql.to_owned();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async move {
                let database = libsql::Builder::new_local(repo).build().await.unwrap();
                database.connect().unwrap().execute(&sql, ()).await.unwrap();
            });
    }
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

/// Check that a command failed with status 1, and give its standard error.
fn refused(out: Output) -> String {
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stderr).unwrap()
}

/// ROLE-T01: `init` and `new` write the default list, which `roles show` prints in
/// order from the checkout, from a subfolder, and with `--repository` from a folder
/// that no checkout holds.
#[test]
fn init_writes_the_default_list() {
    for verb in ["init", "new"] {
        let f = Fixture::with(verb);
        assert_eq!(ok(f.here(&["v", "roles", "show"])), DEFAULT);
        std::fs::create_dir(f.root.join("sub")).unwrap();
        assert_eq!(
            ok(f.run(&f.root.join("sub"), &["v", "roles", "show"])),
            DEFAULT
        );
        let repo = f.repo_text();
        assert_eq!(
            ok(f.run(&f.home, &["v", "roles", "show", "--repository", &repo])),
            DEFAULT
        );
        assert_eq!(
            f.row().as_deref(),
            Some(".agents/*,.claude/*,.jlog/*,.agent/*")
        );
        let error = refused(f.run(&f.home, &["v", "roles", "show"]));
        assert!(error.contains("give --repository REPO"), "{error}");
    }
}

/// ROLE-T02, ROLE-T09 and COMP-T15: with the default list, an add gives each agentic
/// path the private scope, and leaves each code path unselected. A private commit then
/// records the agentic files.
#[test]
fn add_gives_agentic_paths_the_private_scope() {
    let f = Fixture::new();
    let agentic = [
        ".agents/a.md",
        ".agents/notes.md",
        ".claude/settings.json",
        ".jlog/run/x.log",
        ".agent/a/b.md",
    ];
    // The file `.agent` cannot sit beside the folder `.agent`, so the unit tests of
    // the match check that name.
    let code = ["src/a.rs", ".gest/gest.db", ".agentic", "x/.agent/y"];
    for path in agentic.iter().chain(&code) {
        f.write(path, "text\n");
    }
    let mut args = vec!["v", "add"];
    for path in agentic.iter().chain(&code) {
        args.extend(["--path", path]);
    }
    ok(f.here(&args));
    let mut expected: Vec<String> = agentic
        .iter()
        .map(|path| format!("A\tprivate\t\"{path}\""))
        .chain(code.iter().map(|path| format!("A\tunselected\t\"{path}\"")))
        .collect();
    expected.sort_by_key(|line| line.rsplit('\t').next().unwrap().to_owned());
    assert_eq!(f.status(), expected);
    // An add that stores a scope advances the counter twice: once for the rows, once
    // for the scope.
    let pending = "SELECT CAST(pending_version AS TEXT) FROM g_checkout";
    assert_eq!(rows(&f.repo, pending), ["2"]);
    // Verify accepts the state after the add, before any commit.
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    // A commit refuses each code path that has no scope.
    let error = refused(f.here(&["v", "commit", "-m", "traces"]));
    assert!(error.contains("\".gest/gest.db\""), "{error}");
    for path in code {
        ok(f.here(&["v", "rm", "--path", path]));
    }
    let out = ok(f.here(&["v", "commit", "-m", "traces"]));
    assert!(out.starts_with("Recorded private check-in: "), "{out}");
    for line in f.status() {
        assert!(line.starts_with("R\tprivate\t"), "{line}");
    }
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// The walk of a directory gives each agentic file that it finds the private scope too.
#[test]
fn a_walk_gives_agentic_files_the_private_scope() {
    let f = Fixture::new();
    f.write(".agents/plan.md", "plan\n");
    f.write("hello.py", "print()\n");
    ok(f.here(&["v", "add", "--dotfiles", "--path", "."]));
    assert_eq!(
        f.status(),
        [
            "A\tprivate\t\".agents/plan.md\"",
            "A\tunselected\t\"hello.py\""
        ]
    );
}

/// ROLE-T03 and COMP-T26: `.agent/*` and `.agent/**` match the same paths, and a code
/// path needs an explicit scope before a commit.
#[test]
fn set_lists_choose_the_agentic_paths() {
    for list in [".agent/*", ".agent/**"] {
        let f = Fixture::new();
        assert_eq!(
            ok(f.here(&["v", "roles", "set", list])),
            format!("{list}\n")
        );
        assert_eq!(ok(f.here(&["v", "roles", "show"])), format!("{list}\n"));
        f.write(".agent/a/b.md", "b\n");
        f.write(".claude/x", "x\n");
        ok(f.here(&["v", "add", "--path", ".agent/a/b.md", "--path", ".claude/x"]));
        assert_eq!(
            f.status(),
            [
                "A\tprivate\t\".agent/a/b.md\"",
                "A\tunselected\t\".claude/x\""
            ]
        );
        let error = refused(f.here(&["v", "commit", "-m", "x"]));
        assert!(error.contains("\".claude/x\""), "{error}");
        ok(f.here(&["v", "scope", "--scope", "private", "--path", ".claude/x"]));
        ok(f.here(&["v", "commit", "-m", "x"]));
    }
}

/// ROLE-T04: a change of the list changes no stored scope, and a path that is already
/// tracked with no scope stays unselected.
#[test]
fn a_new_list_keeps_each_scope() {
    let f = Fixture::new();
    f.write(".claude/x", "x\n");
    f.write("src/a.rs", "a\n");
    ok(f.here(&["v", "add", "--path", ".claude/x", "--path", "src/a.rs"]));
    ok(f.here(&["v", "roles", "set", "src/*"]));
    let before = f.status();
    assert_eq!(
        before,
        ["A\tprivate\t\".claude/x\"", "A\tunselected\t\"src/a.rs\""]
    );
    // An add of a path that is already tracked changes nothing.
    ok(f.here(&["v", "add", "--path", "src/a.rs", "--path", ".claude/x"]));
    assert_eq!(f.status(), before);
    // A new path takes the new list.
    f.write("src/b.rs", "b\n");
    f.write(".claude/y", "y\n");
    ok(f.here(&["v", "add", "--path", "src/b.rs", "--path", ".claude/y"]));
    assert!(f.status().contains(&"A\tprivate\t\"src/b.rs\"".to_owned()));
    assert!(
        f.status()
            .contains(&"A\tunselected\t\".claude/y\"".to_owned())
    );
}

/// ROLE-T07: each invalid list is refused before any effect, and the row keeps its
/// value.
#[test]
fn set_refuses_invalid_patterns() {
    let f = Fixture::new();
    let before = f.row();
    for (pattern, words) in [
        ("", "is empty"),
        ("../x", ".. part"),
        ("a/../b", ".. part"),
        (".agents/", "ends with /"),
        ("./.agents/*", "a . part"),
        ("a//*", "empty part"),
        ("/abs/*", "starts with /"),
        ("it's, \"x\"", "both ' and \""),
        ("a\nb", "control character"),
    ] {
        let error = refused(f.here(&["v", "roles", "set", ".agents/*", pattern]));
        assert!(error.contains(words), "{pattern:?}: {error}");
        assert_eq!(f.row(), before, "{pattern:?}");
    }
    let error = refused(f.here(&["v", "roles", "set"]));
    assert!(error.contains("at least one PATTERN"), "{error}");
    let error = refused(f.here(&["v", "roles", "set", "-x"]));
    assert!(error.contains("unknown or repeated"), "{error}");
    assert_eq!(f.row(), before);
}

/// ROLE-T08: patterns with a comma, a space and each quote come back as written, and
/// `--` lets a pattern start with `-`.
#[test]
fn set_keeps_patterns_with_separators_and_quotes() {
    let f = Fixture::new();
    let patterns = ["a,b/*", "c d/*", "it's/*", "say \"hi\"/*", "'lead"];
    let mut args = vec!["v", "roles", "set"];
    args.extend(patterns);
    let expected: String = patterns.iter().map(|p| format!("{p}\n")).collect();
    assert_eq!(ok(f.here(&args)), expected);
    assert_eq!(ok(f.here(&["v", "roles", "show"])), expected);
    assert_eq!(
        f.row().as_deref(),
        Some("'a,b/*','c d/*',it's/*,'say \"hi\"/*',\"'lead\"")
    );
    // A path under the quoted pattern is agentic.
    f.write("c d/x", "x\n");
    ok(f.here(&["v", "add", "--path", "c d/x"]));
    assert_eq!(f.status(), ["A\tprivate\t\"c d/x\""]);
    assert_eq!(
        ok(f.here(&["v", "roles", "set", "--", "-dash/*"])),
        "-dash/*\n"
    );
    let repo = f.repo_text();
    ok(f.run(
        &f.home,
        &["v", "roles", "set", "--repository", &repo, ".x/*"],
    ));
    assert_eq!(f.row().as_deref(), Some(".x/*"));
}

/// An absent row is an empty list, so no path is agentic.
#[test]
fn an_absent_row_is_an_empty_list() {
    let f = Fixture::new();
    f.edit("DELETE FROM config WHERE name='gossil-agentic-glob'");
    assert_eq!(ok(f.here(&["v", "roles", "show"])), "");
    f.write(".agents/a.md", "a\n");
    ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
    assert_eq!(f.status(), ["A\tunselected\t\".agents/a.md\""]);
}

/// CAT-T14: a value that `roles set` would not write makes verify, show and add refuse,
/// and `roles set` replaces it.
#[test]
fn a_bad_row_is_refused_until_set_replaces_it() {
    let repo_of = |f: &Fixture| f.repo_text();
    for value in [
        "'.agents/*, .claude/*'",
        "'.agents/*,  .claude/*'",
        "'../x'",
        "''",
        "X'2e6167656e74732f2a'",
        "NULL",
        "CAST(X'2e61ff2f2a' AS TEXT)",
        "printf('%.*c', 1048577, 'a')",
    ] {
        let f = Fixture::new();
        f.edit(&format!(
            "UPDATE config SET value={value} WHERE name='gossil-agentic-glob'"
        ));
        let repo = repo_of(&f);
        let out = f.here(&["v", "verify", "--repository", &repo]);
        assert!(!out.status.success(), "{value}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("gossil-agentic-glob"),
            "{value}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let error = refused(f.here(&["v", "roles", "show"]));
        assert!(error.contains("gos v roles set"), "{value}: {error}");
        f.write(".agents/a.md", "a\n");
        let error = refused(f.here(&["v", "add", "--path", ".agents/a.md"]));
        assert!(error.contains("gossil-agentic-glob"), "{value}: {error}");
        assert_eq!(f.status(), Vec::<String>::new());
        ok(f.here(&["v", "roles", "set", ".agents/*"]));
        ok(f.here(&["v", "verify", "--repository", &repo]));
        ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
        assert_eq!(f.status(), ["A\tprivate\t\".agents/a.md\""]);
    }
}

/// COMP-T27: the owner may share an agentic file by its exact path. The shared commit
/// then records it in the shared check-in beside code.
#[test]
fn an_agentic_file_can_be_shared_on_purpose() {
    let f = Fixture::new();
    f.write(".agents/howto.md", "how\n");
    f.write("src/a.rs", "a\n");
    ok(f.here(&[
        "v",
        "add",
        "--path",
        ".agents/howto.md",
        "--path",
        "src/a.rs",
    ]));
    ok(f.here(&[
        "v",
        "scope",
        "--scope",
        "shared",
        "--path",
        ".agents/howto.md",
        "--path",
        "src/a.rs",
    ]));
    ok(f.here(&["v", "commit", "--scope", "shared", "-m", "share"]));
    assert_eq!(
        f.status(),
        ["R\tshared\t\".agents/howto.md\"", "R\tshared\t\"src/a.rs\""]
    );
    assert_eq!(
        ok(f.here(&["v", "cat", "-r", "trunk", "--path", ".agents/howto.md"])),
        "how\n"
    );
}

/// `rm` of a new agentic path drops its scope, and an add of it again gives it the
/// private scope again.
#[test]
fn rm_and_add_again_keep_the_role() {
    let f = Fixture::new();
    f.write(".agents/a.md", "a\n");
    ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
    ok(f.here(&["v", "rm", "--path", ".agents/a.md"]));
    assert_eq!(f.status(), Vec::<String>::new());
    ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
    assert_eq!(f.status(), ["A\tprivate\t\".agents/a.md\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "commit", "-m", "a"]));
    // After a check-in, an agentic add advances the counter by 2 as well.
    let pending = "SELECT CAST(pending_version AS TEXT) FROM g_checkout";
    let before: i64 = rows(&f.repo, pending)[0].parse().unwrap();
    f.write(".agents/b.md", "b\n");
    ok(f.here(&["v", "add", "--path", ".agents/b.md"]));
    let after: i64 = rows(&f.repo, pending)[0].parse().unwrap();
    assert_eq!(after, before + 2);
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "commit", "-m", "b"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// ROLE-T05 and ROLE-T06 with the pinned Fossil: a rebuild of a copy keeps the row, a
/// clone over HTTP holds no row, and a clone of the file keeps the set list.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_keeps_the_row_local() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let f = Fixture::new();
    ok(f.here(&["v", "roles", "set", "traces/*", "c d/*"]));
    let set = Some("traces/*,'c d/*'".to_owned());
    assert_eq!(f.row(), set);
    let stock = |args: &[&str]| {
        let out = Command::new(&fossil)
            .env("HOME", &f.home)
            .env("USER", "tester")
            .current_dir(&f.home)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "fossil {args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    // ROLE-T06: a stock rebuild keeps the row and its value.
    let copy = f.home.join("rebuilt.gossil");
    std::fs::copy(&f.repo, &copy).unwrap();
    stock(&["rebuild", copy.to_str().unwrap()]);
    let value = rows(
        &copy,
        "SELECT value FROM config WHERE name='gossil-agentic-glob'",
    );
    assert_eq!(value.first(), set.as_ref());
    // A clone of the file keeps the row, the accepted difference SYNC-DEV-04.
    let file_clone = f.home.join("file.fossil");
    let repo = f.repo_text();
    stock(&["clone", &repo, file_clone.to_str().unwrap()]);
    let value = rows(
        &file_clone,
        "SELECT value FROM config WHERE name='gossil-agentic-glob'",
    );
    assert_eq!(value.first(), set.as_ref());
    // ROLE-T05: a clone over HTTP from a stock server holds no row.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut server = Command::new(&fossil)
        .env("HOME", &f.home)
        .current_dir(&f.home)
        .args(["server", "--localhost", "--port", &port.to_string(), &repo])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}/");
    let http_clone = f.home.join("http.fossil");
    let mut cloned = false;
    for _ in 0..100 {
        let out = Command::new(&fossil)
            .env("HOME", &f.home)
            .env("USER", "tester")
            .current_dir(&f.home)
            .args(["clone", &url, http_clone.to_str().unwrap()])
            .output()
            .unwrap();
        if out.status.success() {
            cloned = true;
            break;
        }
        let _ = std::fs::remove_file(&http_clone);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(cloned, "no clone over HTTP");
    let value = rows(
        &http_clone,
        "SELECT CAST(count(*) AS TEXT) FROM config WHERE name='gossil-agentic-glob'",
    );
    assert_eq!(value, ["0"]);
}

/// A bad row with an artifact that stock Fossil added: `roles set` still replaces the
/// row, because only verify, `roles show` and add check it, and not the proof that each
/// write runs on an arrival.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn set_repairs_a_bad_row_after_a_stock_arrival() {
    let fossil = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let f = Fixture::new();
    f.edit("UPDATE config SET value='.agents/*, .claude/*' WHERE name='gossil-agentic-glob'");
    let page = f.home.join("page.txt");
    std::fs::write(&page, "a page\n").unwrap();
    let repo = f.repo_text();
    let out = Command::new(&fossil)
        .env("HOME", &f.home)
        .env("USER", "tester")
        .current_dir(&f.home)
        .args([
            "wiki",
            "create",
            "Page",
            page.to_str().unwrap(),
            "-R",
            &repo,
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        ok(f.here(&["v", "roles", "set", ".agents/*"])),
        ".agents/*\n"
    );
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// Revert, undo and redo of a lone agentic add before the first check-in keep a state
/// that verify and commit accept. The add stores a scope with the row, so an undo that
/// brings the row back must leave the pending version as high as an add and a scope do.
#[test]
fn undo_of_a_reverted_agentic_add_keeps_a_valid_counter() {
    let f = Fixture::new();
    f.write(".agents/x.md", "x\n");
    ok(f.here(&["v", "add", "--path", ".agents/x.md"]));
    ok(f.here(&["v", "revert"]));
    assert_eq!(f.status(), Vec::<String>::new());
    ok(f.here(&["v", "undo"]));
    assert_eq!(f.status(), ["A\tprivate\t\".agents/x.md\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "redo"]));
    assert_eq!(f.status(), Vec::<String>::new());
    ok(f.here(&["v", "undo"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "commit", "-m", "x"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// Before the first check-in, revert and undo of a code path with an explicit scope keep
/// a counter that commit and verify accept, as for an agentic path.
#[test]
fn undo_of_a_reverted_scoped_code_add_keeps_a_valid_counter() {
    let f = Fixture::new();
    f.write("src/a.rs", "a\n");
    ok(f.here(&["v", "add", "--path", "src/a.rs"]));
    ok(f.here(&["v", "scope", "--scope", "private", "--path", "src/a.rs"]));
    ok(f.here(&["v", "revert"]));
    ok(f.here(&["v", "undo"]));
    assert_eq!(f.status(), ["A\tprivate\t\"src/a.rs\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "commit", "-m", "a"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// `--help` after the subcommand prints the usage and writes nothing.
#[test]
fn help_after_a_subcommand_prints_the_usage() {
    let f = Fixture::new();
    for args in [
        ["v", "roles", "show", "--help"],
        ["v", "roles", "set", "-h"],
    ] {
        let out = ok(f.here(&args));
        assert!(out.starts_with("Usage: gossil vcs roles show"), "{out}");
    }
    assert_eq!(
        f.row().as_deref(),
        Some(".agents/*,.claude/*,.jlog/*,.agent/*")
    );
}
