//! Check how `gos v add` and `gos v commit` treat the paths that the compartments claim,
//! through fresh processes (step 6, slice 2 of the compartment addressing amendment).
//!
//! A pattern of a compartment claims each path that it matches, in any letter case. So
//! does each of the four agent patterns `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`
//! until a compartment holds it, and `gos i init` makes the compartment `agent` that holds
//! them. A claimed path goes on no code branch: a walk skips a new one, add refuses a named
//! one, and commit refuses a pending add of one. A path that a check-in records stays
//! tracked when a later pattern claims it (decision 4). Over a Git worktree add refuses
//! every path. `gos v roles` and the config row `gossil-agentic-glob` are gone.
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// The executable under test.
const GOS: &str = env!("CARGO_BIN_EXE_gos");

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

    /// The standard error of a command that passed.
    fn warned(&self, args: &[&str]) -> String {
        let out = self.here(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stderr).unwrap()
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

/// The line of a walk for a path that a compartment claims.
fn claimed_skip(path: &str, compartment: &str, pattern: &str) -> String {
    format!(
        "add skipped {path:?}: the compartment {compartment} claims it with the pattern {pattern:?}. {COMPARTMENT_NEXT}\n"
    )
}

/// The refusal of a named path that a compartment claims.
fn claimed_refusal(path: &str, compartment: &str, pattern: &str) -> String {
    format!(
        "add refuses {path:?}: the compartment {compartment} claims it with the pattern {pattern:?}. {COMPARTMENT_NEXT}\n"
    )
}

/// What add says of a path that a compartment claims.
const COMPARTMENT_NEXT: &str = "Gossil records the working files of a compartment on the private branch of that compartment, which comes in the next step of compartments, so until then add leaves such working files out of every branch";

/// What add says of a path that a default agent pattern claims.
const DEFAULT_NEXT: &str = "Gossil keeps such working files out of every branch until a compartment holds the pattern: gos i init makes the compartment agent with the four agent patterns, and gos v compartment new NAME --path PATTERN makes another";

/// `init` writes no row `gossil-agentic-glob`. Before `gos i init`, the four agent patterns claim their paths, in
/// any letter case, and the messages name `gos i init`.
#[test]
fn the_agent_patterns_claim_their_paths_before_issue_init() {
    let f = Fixture::new();
    assert_eq!(
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM config WHERE name='gossil-agentic-glob'"
        ),
        ["0"]
    );
    f.write(".claude/a.json", "a\n");
    f.write("src/main.c", "m\n");
    // The folder `.jlog`, which the pattern `.jlog/*` claims as a named folder.
    f.write(".jlog/run.log", "r\n");
    for (path, pattern) in [
        (".claude/a.json", ".claude/*"),
        (".CLAUDE/a.json", ".claude/*"),
        (".Agents/x", ".agents/*"),
        (".jlog", ".jlog/*"),
    ] {
        assert_eq!(
            refused(f.here(&["v", "add", "--path", path])),
            format!(
                "add refuses {path:?}: it matches the agent pattern {pattern:?}, which no compartment holds yet. {DEFAULT_NEXT}\n"
            ),
            "{path}"
        );
    }
    let warned = f.warned(&["v", "add", "--dotfiles", "--path", "."]);
    assert_eq!(
        warned,
        format!(
            "add skipped \".claude\": it matches the agent pattern \".claude/*\", which no compartment holds yet. {DEFAULT_NEXT}\nadd skipped \".jlog\": it matches the agent pattern \".jlog/*\", which no compartment holds yet. {DEFAULT_NEXT}\n"
        )
    );
    assert_eq!(f.status(), ["A\t\"src/main.c\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// `gos i init` makes the compartment `agent` with the four agent patterns once, and add
/// then names it. A named path, one of its folders, a path in another letter case and a
/// walk of a named folder are all claimed.
#[test]
fn issue_init_makes_agent_and_add_names_it() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    ok(f.here(&["i", "init"]));
    let listed = ok(f.here(&["v", "compartment", "list"]));
    let agents: Vec<&str> = listed
        .lines()
        .filter(|line| line.starts_with("agent\t"))
        .collect();
    assert_eq!(agents.len(), 1, "{listed}");
    assert_eq!(
        ok(f.here(&["v", "compartment", "show", "agent", "--paths"])),
        ".agents/*\n.claude/*\n.jlog/*\n.agent/*\n"
    );
    f.write(".claude/a.json", "a\n");
    f.write(".claude/deep/b", "b\n");
    f.write("src/main.c", "m\n");
    for (paths, shown) in [
        (vec![".claude/a.json"], ".claude/a.json"),
        (vec!["src/main.c", ".claude/deep/b"], ".claude/deep/b"),
        (vec![".claude"], ".claude"),
        (vec![".claude/deep"], ".claude/deep"),
        (vec![".Claude/deep/b"], ".Claude/deep/b"),
    ] {
        let mut args = vec!["v", "add"];
        for path in paths {
            args.extend(["--path", path]);
        }
        assert_eq!(
            refused(f.here(&args)),
            claimed_refusal(shown, "agent", ".claude/*"),
            "{shown}"
        );
        assert_eq!(f.status(), Vec::<String>::new(), "{shown}");
    }
    assert_eq!(
        f.warned(&["v", "add", "--dotfiles", "--path", "."]),
        claimed_skip(".claude", "agent", ".claude/*")
    );
    assert_eq!(f.status(), ["A\t\"src/main.c\""]);
    // A compartment of another name claims its own patterns, and a walk of a named
    // folder skips them.
    f.write("docs/a.md", "a\n");
    f.write("docs/trace/t.log", "t\n");
    ok(f.here(&["v", "compartment", "new", "notes", "--path", "docs/trace/*"]));
    assert_eq!(
        f.warned(&["v", "add", "--path", "docs"]),
        claimed_skip("docs/trace", "notes", "docs/trace/*")
    );
    assert_eq!(f.status(), ["A\t\"docs/a.md\"", "A\t\"src/main.c\""]);
    // A new compartment with no pattern takes none of the four, which agent holds.
    let made = ok(f.here(&["v", "compartment", "new", "spare"]));
    assert!(made.contains("path patterns: 0\n"), "{made}");
    assert!(
        made.contains("NOTE: the compartment agent holds the pattern .claude/*"),
        "{made}"
    );
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// A path that a check-in records stays tracked when a later pattern claims it
/// (decision 4): its add changes nothing, a commit records its edit, and a walk skips
/// only the new working files beside it. A pending add that a later pattern claims
/// stops the commit, by name, until `rm` drops it.
#[test]
fn a_recorded_path_stays_and_a_claimed_pending_add_stops_the_commit() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("traces/t", "t\n");
    f.write("plans/p.md", "p\n");
    ok(f.here(&["v", "add", "--path", "traces/t"]));
    ok(f.here(&["v", "commit", "-m", "t"]));
    ok(f.here(&["v", "add", "--path", "plans/p.md"]));
    let made = ok(f.here(&[
        "v",
        "compartment",
        "new",
        "notes",
        "--path",
        "traces/*",
        "--path",
        "plans/*",
    ]));
    assert!(
        made.contains("NOTE: the tracked working file plans/p.md matches a pattern of notes; it stays on each branch that records it, and while it is a pending add, a commit refuses it"),
        "{made}"
    );
    let refusal = refused(f.here(&["v", "commit", "-m", "plans"]));
    assert_eq!(
        refusal,
        format!(
            "commit refuses the pending add \"plans/p.md\": the compartment notes claims it with the pattern \"plans/*\". A commit would record it on the code branch of this working copy, where a push makes it public. {COMPARTMENT_NEXT}. Run gos v rm --path \"plans/p.md\" to drop the add, which keeps the working file\n"
        )
    );
    // A dry run refuses it too.
    refused(f.here(&["v", "commit", "-m", "plans", "--dry-run"]));
    ok(f.here(&["v", "rm", "--path", "plans/p.md"]));
    assert!(f.root.join("plans/p.md").exists());
    let out = f.here(&["v", "add", "--path", "traces/t"]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(f.status(), ["R\t\"traces/t\""]);
    f.write("traces/t", "edited\n");
    f.write("traces/u", "u\n");
    let warned = f.warned(&["v", "add", "--path", "."]);
    assert_eq!(
        warned,
        format!(
            "{}{}",
            claimed_skip("plans", "notes", "plans/*"),
            claimed_skip("traces", "notes", "traces/*")
        )
    );
    assert_eq!(f.status(), ["E\t\"traces/t\""]);
    assert_eq!(
        refused(f.here(&["v", "add", "--path", "traces/u"])),
        claimed_refusal("traces/u", "notes", "traces/*")
    );
    // A named folder is never a tracked working file, so add refuses it even though
    // it holds one.
    assert_eq!(
        refused(f.here(&["v", "add", "--path", "traces"])),
        claimed_refusal("traces", "notes", "traces/*")
    );
    ok(f.here(&["v", "commit", "-m", "edit"]));
    assert_eq!(f.status(), ["R\t\"traces/t\""]);
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// A commit refuses a pending add whose folder a pattern claims, by the rule of add, so a
/// pattern with no wildcard, such as `sec`, keeps `sec/z` off `trunk`.
#[test]
fn a_commit_refuses_a_pending_add_that_a_folder_pattern_claims() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("sec/z", "z\n");
    f.write("x.md/y", "y\n");
    ok(f.here(&["v", "add", "--path", "sec/z"]));
    ok(f.here(&["v", "add", "--path", "x.md/y"]));
    ok(f.here(&[
        "v",
        "compartment",
        "new",
        "n",
        "--path",
        "sec",
        "--path",
        "*.md",
    ]));
    let refusal = refused(f.here(&["v", "commit", "-m", "two"]));
    assert!(
        refusal.starts_with("commit refuses the pending add \"sec/z\": the compartment n claims it with the pattern \"sec\""),
        "{refusal}"
    );
    ok(f.here(&["v", "rm", "--path", "sec/z"]));
    let refusal = refused(f.here(&["v", "commit", "-m", "two"]));
    assert!(
        refusal.starts_with("commit refuses the pending add \"x.md/y\": the compartment n claims it with the pattern \"*.md\""),
        "{refusal}"
    );
    ok(f.here(&["v", "rm", "--path", "x.md/y"]));
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// Two patterns that differ only in letter case claim the same paths, so `new` refuses
/// the second, and the claim of `.claude` stays with `agent`.
#[test]
fn a_pattern_in_another_case_is_refused() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    let out = f.here(&["v", "compartment", "new", "k2", "--path", ".CLAUDE/*"]);
    assert_eq!(out.status.code(), Some(78), "{out:?}");
    let text = String::from_utf8(out.stderr).unwrap();
    assert!(text.contains("differ only in letter case"), "{text}");
}

/// Over a Git worktree add refuses every path: a code path because Git holds the code,
/// and a claimed path because the branch of a compartment comes later.
#[test]
fn over_a_git_worktree_add_refuses_every_path() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    std::fs::create_dir(f.root.join(".git")).unwrap();
    f.write("src/a.rs", "a\n");
    f.write(".claude/plan.md", "p\n");
    let code = refused(f.here(&[
        "v",
        "add",
        "--path",
        "src/a.rs",
        "--path",
        ".claude/plan.md",
    ]));
    assert_eq!(
        code,
        "add refuses \"src/a.rs\" and 1 other path: the root of this working copy holds .git, so Git holds the code of this working copy; commit it with git. Gossil tracks only the paths of the compartments here, and records them on the private branch of a compartment, which comes in the next step of compartments\n"
    );
    let claimed = refused(f.here(&["v", "add", "--path", ".claude"]));
    assert_eq!(
        claimed,
        format!(
            "add refuses \".claude\": the root of this working copy holds .git, so Gossil tracks only the paths of the compartments here, and the compartment agent claims it with the pattern \".claude/*\". {COMPARTMENT_NEXT}\n"
        )
    );
    refused(f.here(&["v", "add", "--path", "."]));
    assert_eq!(f.status(), Vec::<String>::new());
}

/// `gos v roles` is gone: the group refuses it as an unknown command, with status 2.
#[test]
fn roles_is_an_unknown_command() {
    let f = Fixture::new();
    for args in [["v", "roles", "show"], ["vcs", "roles", "set"]] {
        let out = f.here(&args);
        assert_eq!(out.status.code(), Some(2), "{out:?}");
    }
}

/// The config row `gossil-agentic-glob` of Gossil 0.62.0, which a stock command can
/// still write, stops `verify`, a read and a write by its name. A list there would read as
/// a rule of add that guards nothing.
#[test]
fn the_old_row_of_agentic_paths_is_refused() {
    let f = Fixture::new();
    f.write("a.txt", "a\n");
    f.edit("INSERT INTO config(name,value,mtime) VALUES('gossil-agentic-glob','secret/*',0)");
    let repo = f.repo_text();
    for args in [
        vec!["v", "verify", "--repository", &repo],
        vec!["v", "status"],
        vec!["v", "add", "--path", "a.txt"],
    ] {
        let out = f.here(&args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stderr).unwrap();
        assert!(
            text.contains("the config row gossil-agentic-glob held the agentic paths of Gossil 0.62.0 and before"),
            "{args:?}: {text}"
        );
    }
    f.edit("DELETE FROM config WHERE name='gossil-agentic-glob'");
    ok(f.here(&["v", "add", "--path", "a.txt"]));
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
