//! Check the path roles of COMP-09 through fresh processes: `gos v roles show` and
//! `gos v roles set`. A working copy is on one branch, so `gos v add` gives an agentic
//! path no scope. Until step 6 of the build order, where compartments own path
//! patterns, the list guards `gos v add`: a walk skips a new agentic path, and add
//! refuses a named one.
//!
//! The tests follow the acceptance cases ROLE-T01, ROLE-T03 and ROLE-T05 to ROLE-T08,
//! and CAT-T14 of the specification. The ignored tests run the pinned Fossil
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

    /// The lines of `status` after its legend, each as `STATE\t"PATH"`.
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

/// ROLE-T03: `roles set` writes the lists `.agent/*` and `.agent/**`, and `roles show`
/// prints each as written.
#[test]
fn set_and_show_keep_both_forms_of_a_list() {
    for list in [".agent/*", ".agent/**"] {
        let f = Fixture::new();
        assert_eq!(
            ok(f.here(&["v", "roles", "set", list])),
            format!("{list}\n")
        );
        assert_eq!(ok(f.here(&["v", "roles", "show"])), format!("{list}\n"));
    }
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

/// An absent row is an empty list, and add still tracks a path.
#[test]
fn an_absent_row_is_an_empty_list() {
    let f = Fixture::new();
    f.edit("DELETE FROM config WHERE name='gossil-agentic-glob'");
    assert_eq!(ok(f.here(&["v", "roles", "show"])), "");
    f.write(".agents/a.md", "a\n");
    ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
    assert_eq!(f.status(), ["A\t\".agents/a.md\""]);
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
        ok(f.here(&["v", "roles", "set", ".x/*"]));
        ok(f.here(&["v", "verify", "--repository", &repo]));
        ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
        assert_eq!(f.status(), ["A\t\".agents/a.md\""]);
    }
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

/// Revert, undo and redo of a lone add before the first check-in keep a state that
/// verify and commit accept. An undo that brings the row back must leave the pending
/// version as high as the add left it.
#[test]
fn undo_of_a_reverted_add_keeps_a_valid_counter() {
    let f = Fixture::new();
    f.write("notes/x.md", "x\n");
    ok(f.here(&["v", "add", "--path", "notes/x.md"]));
    ok(f.here(&["v", "revert"]));
    assert_eq!(f.status(), Vec::<String>::new());
    ok(f.here(&["v", "undo"]));
    assert_eq!(f.status(), ["A\t\"notes/x.md\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "redo"]));
    assert_eq!(f.status(), Vec::<String>::new());
    ok(f.here(&["v", "undo"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    ok(f.here(&["v", "commit", "-m", "x"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// After a check-in, admission takes a pending version one above the generation of
/// the working copy, since no scope step lifts it a second time, and refuses a pending
/// version equal to the generation.
#[test]
fn admission_takes_a_pending_version_one_above_the_generation() {
    let f = Fixture::new();
    f.write("a.txt", "a\n");
    ok(f.here(&["v", "add", "--path", "a.txt"]));
    ok(f.here(&["v", "commit", "-m", "a"]));
    let repo = f.repo_text();
    let generation: i64 = rows(&f.repo, "SELECT CAST(generation AS TEXT) FROM g_checkout")[0]
        .parse()
        .unwrap();
    assert!(generation > 0, "{generation}");
    f.edit(&format!(
        "UPDATE g_checkout SET pending_version={} WHERE checkout_id='work'",
        generation + 1
    ));
    ok(f.here(&["v", "status"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    f.edit(&format!(
        "UPDATE g_checkout SET pending_version={generation} WHERE checkout_id='work'"
    ));
    let refusal = refused(f.here(&["v", "status"]));
    assert!(
        refusal.contains("unsupported recording checkout state"),
        "{refusal}"
    );
}

/// The refusal of a named agentic path, TEMPORARY until step 6.
fn agentic_refusal(path: &str) -> String {
    format!(
        "add refuses {path:?}: the config row gossil-agentic-glob matches it, so it is an agent working file. Compartments in a later release will take such working files; until then add leaves them out. gos v roles show prints the list, and gos v roles set changes it\n"
    )
}

/// The line of a walk for an agentic path, TEMPORARY until step 6.
fn agentic_skip(path: &str) -> String {
    format!(
        "add skipped {path:?}: the config row gossil-agentic-glob matches it, and add leaves such working files out until compartments in a later release take them; gos v roles set changes the list\n"
    )
}

/// The guard of add: a named new path that the list matches is refused before any
/// write, also when the list matches one of its folders, and the message names the
/// path, the row, the compartments and `gos v roles set`. A walk with `--dotfiles`
/// skips a matched folder and reports it once.
#[test]
fn add_refuses_a_named_agentic_path_and_a_walk_skips_one() {
    let f = Fixture::new();
    f.write(".claude/a.json", "a\n");
    f.write(".claude/deep/b", "b\n");
    f.write("src/main.c", "m\n");
    for (paths, shown) in [
        (vec![".claude/a.json"], ".claude/a.json"),
        (vec!["src/main.c", ".claude/deep/b"], ".claude/deep/b"),
        (vec![".claude"], ".claude"),
        (vec![".claude/deep"], ".claude/deep"),
    ] {
        let mut args = vec!["v", "add"];
        for path in paths {
            args.extend(["--path", path]);
        }
        assert_eq!(refused(f.here(&args)), agentic_refusal(shown), "{shown}");
        assert_eq!(f.status(), Vec::<String>::new(), "{shown}");
    }
    let out = f.here(&["v", "add", "--dotfiles", "--path", "."]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        agentic_skip(".claude")
    );
    assert_eq!(f.status(), ["A\t\"src/main.c\""]);
    // A named folder is walked under the same guard.
    f.write("docs/a.md", "a\n");
    f.write("docs/trace/t.log", "t\n");
    ok(f.here(&["v", "roles", "set", ".claude/*", "docs/trace/*"]));
    let out = f.here(&["v", "add", "--path", "docs"]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        agentic_skip("docs/trace")
    );
    assert_eq!(f.status(), ["A\t\"docs/a.md\"", "A\t\"src/main.c\""]);
}

/// A tracked path stays tracked when a later list matches it, as with Fossil's
/// `ignore-glob`: its add changes nothing, a commit records its edit, and a walk
/// skips only the new working files beside it.
#[test]
fn a_tracked_path_stays_tracked_when_a_new_pattern_matches_it() {
    let f = Fixture::new();
    f.write("traces/t", "t\n");
    ok(f.here(&["v", "add", "--path", "traces/t"]));
    ok(f.here(&["v", "commit", "-m", "t"]));
    ok(f.here(&["v", "roles", "set", "traces/*"]));
    let out = f.here(&["v", "add", "--path", "traces/t"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(f.status(), ["R\t\"traces/t\""]);
    f.write("traces/t", "edited\n");
    f.write("traces/u", "u\n");
    let out = f.here(&["v", "add", "--path", "."]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        agentic_skip("traces")
    );
    assert_eq!(f.status(), ["E\t\"traces/t\""]);
    assert_eq!(
        refused(f.here(&["v", "add", "--path", "traces/u"])),
        agentic_refusal("traces/u")
    );
    // A named folder is never a tracked working file, so add refuses it even though
    // it holds one.
    assert_eq!(
        refused(f.here(&["v", "add", "--path", "traces"])),
        agentic_refusal("traces")
    );
    ok(f.here(&["v", "commit", "-m", "edit"]));
    assert_eq!(f.status(), ["R\t\"traces/t\""]);
    // A pattern of the working file itself: the walk says nothing of the tracked working file.
    ok(f.here(&["v", "roles", "set", "traces/t"]));
    f.write("traces/t", "again\n");
    let out = f.here(&["v", "add", "--path", "."]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    // `traces/u` matches no pattern now, so add takes it.
    assert_eq!(f.status(), ["E\t\"traces/t\"", "A\t\"traces/u\""]);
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
