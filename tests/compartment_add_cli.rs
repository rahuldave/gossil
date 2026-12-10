//! Check how `gos v add` and `gos v commit` treat the paths that the compartments claim,
//! through fresh processes (step 6, slices 2 and 3 of the compartment addressing
//! amendment).
//!
//! A pattern of a compartment claims each path that it matches, in any letter case. So
//! does each of the four agent patterns `.agents/*`, `.claude/*`, `.jlog/*` and `.agent/*`
//! until a compartment holds it, and `gos i init` makes the compartment `agent` that holds
//! them. A path that only an agent pattern claims goes on no branch: a walk skips a new
//! one, and add refuses a named one. Add tracks a path that a private compartment claims
//! for that compartment, and commit records it on the private branch
//! `gossil-compartment/ID` of the compartment, in a check-in C. Commit refuses a pending
//! add of the code that a pattern claims. A path that a check-in records stays tracked
//! when a later pattern claims it (decision 4). Over a Git worktree add takes only the
//! paths of the compartments, and commit records only them. `gos v roles` and the config
//! row `gossil-agentic-glob` are gone.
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

    /// Run several SQL statements on the repository.
    fn edit_all(&self, sql: &str) {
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

/// What commit says of a pending add of the code that a compartment claims.
const COMPARTMENT_NEXT: &str = "Gossil records the working files of a compartment on the private branch of that compartment, so add such a path with gos v add, which tracks it for that compartment";

/// The ID of a compartment, from `compartment list`.
/// # Arguments
/// * `f` - The fixture.
/// * `name` - The name of the compartment.
/// # Returns
/// Its registry ID.
fn id_of(f: &Fixture, name: &str) -> String {
    let listed = ok(f.here(&["v", "compartment", "list"]));
    listed
        .lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            (fields.first() == Some(&name)).then(|| fields[fields.len() - 1].to_owned())
        })
        .unwrap_or_else(|| panic!("no compartment {name}: {listed}"))
}

/// The compartment of each tracked row, as `PATH=ID` or `PATH=code`, in path order.
/// # Arguments
/// * `f` - The fixture.
/// # Returns
/// The rows.
fn owners(f: &Fixture) -> Vec<String> {
    rows(
        &f.repo,
        "SELECT pathname||'='||coalesce(compartment,'code') FROM g_vfile ORDER BY pathname",
    )
}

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
/// then tracks for it a named path, one of its folders, a path in another letter case and
/// each working file of a walk of a named folder.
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
    let agent = id_of(&f, "agent");
    f.write(".claude/a.json", "a\n");
    f.write(".claude/deep/b", "b\n");
    f.write(".claude/deep/c", "c\n");
    f.write("src/main.c", "m\n");
    ok(f.here(&["v", "add", "--path", ".claude/a.json"]));
    ok(f.here(&[
        "v",
        "add",
        "--path",
        "src/main.c",
        "--path",
        ".claude/deep/b",
    ]));
    ok(f.here(&["v", "add", "--path", ".claude/deep"]));
    assert_eq!(
        owners(&f),
        [
            format!(".claude/a.json={agent}"),
            format!(".claude/deep/b={agent}"),
            format!(".claude/deep/c={agent}"),
            "src/main.c=code".to_owned(),
        ]
    );
    // A walk of `.` takes the new working files of the compartment too, and holds back
    // none of them.
    f.write(".claude/z", "z\n");
    let out = f.here(&["v", "add", "--dotfiles", "--path", "."]);
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    assert!(owners(&f).contains(&format!(".claude/z={agent}")));
    // A compartment of another name claims its own patterns, and a walk of a named
    // folder tracks them for it.
    f.write("docs/a.md", "a\n");
    f.write("docs/trace/t.log", "t\n");
    ok(f.here(&["v", "compartment", "new", "notes", "--path", "docs/trace/*"]));
    let notes = id_of(&f, "notes");
    ok(f.here(&["v", "add", "--path", "docs"]));
    let owned = owners(&f);
    assert!(owned.contains(&"docs/a.md=code".to_owned()), "{owned:?}");
    assert!(
        owned.contains(&format!("docs/trace/t.log={notes}")),
        "{owned:?}"
    );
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
/// (decision 4): its add changes nothing, a commit records its edit on the code branch,
/// and a walk tracks the new working files beside it for the compartment. A pending add
/// of the code that a later pattern claims stops the commit, by name, until `rm` drops
/// it.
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
    let notes = id_of(&f, "notes");
    let out = f.here(&["v", "add", "--path", "."]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        owners(&f),
        [
            format!("plans/p.md={notes}"),
            "traces/t=code".to_owned(),
            format!("traces/u={notes}"),
        ]
    );
    assert_eq!(
        f.status(),
        ["A\t\"plans/p.md\"", "E\t\"traces/t\"", "A\t\"traces/u\""]
    );
    let out = ok(f.here(&["v", "commit", "-m", "edit"]));
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    assert!(
        out.contains("\nRecorded private check-in of the compartment notes: "),
        "{out}"
    );
    assert_eq!(
        f.status(),
        ["R\t\"plans/p.md\"", "R\t\"traces/t\"", "R\t\"traces/u\""]
    );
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

/// Over a Git worktree add takes only the paths of the private compartments: it refuses a
/// code path, because Git holds the code, and a path that only an agent pattern claims.
/// A commit there records the working files of the compartments, and refuses a change of
/// the code, which Git records (decision 9).
#[test]
fn over_a_git_worktree_gossil_tracks_only_the_compartments() {
    let f = Fixture::new();
    f.write("src/a.rs", "a\n");
    ok(f.here(&["v", "add", "--path", "src/a.rs"]));
    ok(f.here(&["v", "commit", "-m", "before git"]));
    std::fs::create_dir(f.root.join(".git")).unwrap();
    f.write(".claude/plan.md", "p\n");
    f.write("src/b.rs", "b\n");
    let code = refused(f.here(&[
        "v",
        "add",
        "--path",
        "src/b.rs",
        "--path",
        ".claude/plan.md",
    ]));
    assert_eq!(
        code,
        "add refuses \"src/b.rs\" and 1 other path: the root of this working copy holds .git, so Git holds the code of this working copy; commit it with git. Gossil tracks only the paths of the private compartments here, and records them on the private branch of each compartment\n"
    );
    // Before `gos i init`, only an agent pattern claims `.claude`.
    let claimed = refused(f.here(&["v", "add", "--path", ".claude"]));
    assert!(
        claimed
            .contains("it matches the agent pattern \".claude/*\", which no compartment holds yet"),
        "{claimed}"
    );
    refused(f.here(&["v", "add", "--path", "."]));
    ok(f.here(&["i", "init"]));
    ok(f.here(&["v", "add", "--path", ".claude"]));
    assert_eq!(f.status(), ["A\t\".claude/plan.md\"", "R\t\"src/a.rs\""]);
    let out = ok(f.here(&["v", "commit", "-m", "plan"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    // A change of the code that Gossil tracks from before stops the commit.
    f.write("src/a.rs", "edited\n");
    f.write(".claude/plan.md", "p2\n");
    let refusal = refused(f.here(&["v", "commit", "-m", "both"]));
    assert!(
        refusal.starts_with(
            "commit refuses the changes of the code: the root of this working copy holds .git"
        ),
        "{refusal}"
    );
    ok(f.here(&["v", "revert", "--path", "src/a.rs"]));
    let out = ok(f.here(&["v", "commit", "-m", "plan 2"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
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

/// The cards of a manifest, one per line. A commit stores an older manifest as a Fossil
/// delta of a newer one, so the helper follows the `delta` rows to a full envelope and
/// applies each delta outward, as `tests/vcs_timeline_cli.rs` does.
/// # Arguments
/// * `f` - The fixture.
/// * `hash` - The full hash of the check-in.
/// # Returns
/// The lines of the manifest.
fn manifest(f: &Fixture, hash: &str) -> Vec<String> {
    use std::io::Read;
    let repo = f.repo.clone();
    let hash = hash.to_owned();
    let bytes = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async move {
            let db = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = db.connect().unwrap();
            let mut links = Vec::new();
            let mut key = libsql::Value::Text(hash.clone());
            let mut by = "uuid";
            loop {
                let sql = format!(
                    "SELECT b.size,b.content,d.srcid FROM blob b LEFT JOIN delta d ON d.rid=b.rid WHERE b.{by}=?1"
                );
                let mut rows = connection.query(&sql, [key.clone()]).await.unwrap();
                let row = rows.next().await.unwrap().unwrap();
                let size = row.get::<i64>(0).unwrap();
                let packed = row.get::<Vec<u8>>(1).unwrap();
                let source = row.get::<Option<i64>>(2).unwrap();
                drop(rows);
                let mut unpacked = Vec::new();
                flate2::read::ZlibDecoder::new(&packed[4..])
                    .read_to_end(&mut unpacked)
                    .unwrap();
                links.push((size, unpacked));
                let Some(source) = source else {
                    break;
                };
                key = libsql::Value::Integer(source);
                by = "rid";
            }
            let (_, mut bytes) = links.pop().unwrap();
            while let Some((size, delta)) = links.pop() {
                bytes =
                    gossil::delta::apply(&bytes, &delta, gossil::delta::Limits::default()).unwrap();
                assert_eq!(bytes.len() as i64, size);
            }
            bytes
        });
    String::from_utf8(bytes)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// The full hash at the end of a line of commit.
fn hash_of(line: &str) -> String {
    line.rsplit(' ').next().unwrap().to_owned()
}

/// A commit records the code on the branch of the working copy, and the working files of
/// a private compartment in a private check-in C on `gossil-compartment/ID`, in one
/// transaction. The first C follows the shared root with the T cards of a new private
/// branch, and a later C follows it with no T card. A commit of one kind writes only that
/// check-in, and a commit of the compartment alone keeps the head of the working copy.
#[test]
fn a_commit_records_the_code_and_each_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    let agent = id_of(&f, "agent");
    let branch = format!("gossil-compartment/{agent}");
    f.write("a.txt", "code\n");
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]));
    let out = ok(f.here(&["v", "commit", "-m", "first"]));
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("Recorded shared check-in: "), "{out}");
    assert!(
        lines[1].starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    let shared = hash_of(lines[0]);
    let first = hash_of(lines[1]);
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    assert_eq!(
        rows(
            &f.repo,
            &format!(
                "SELECT CAST(EXISTS(SELECT 1 FROM private p JOIN blob b ON b.rid=p.rid WHERE b.uuid='{first}') AS TEXT)"
            )
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            &f.repo,
            &format!(
                "SELECT CAST(EXISTS(SELECT 1 FROM g_private_ledger l JOIN blob b ON b.rid=l.rid WHERE b.uuid='{first}') AS TEXT)"
            )
        ),
        ["1"]
    );
    let cards = manifest(&f, &first);
    assert!(cards.contains(&format!("P {root}")), "{cards:?}");
    assert!(
        cards.contains(&format!("T *branch * {branch}")),
        "{cards:?}"
    );
    assert!(cards.contains(&format!("T *sym-{branch} *")), "{cards:?}");
    assert!(cards.contains(&"T -sym-trunk *".to_owned()), "{cards:?}");
    assert!(
        cards
            .iter()
            .any(|card| card.starts_with("F .agents/notes.md ")),
        "{cards:?}"
    );
    assert!(
        !cards.iter().any(|card| card.starts_with("F a.txt ")),
        "{cards:?}"
    );
    let code = manifest(&f, &shared);
    assert!(
        !code.iter().any(|card| card.contains(".agents")),
        "{code:?}"
    );
    // A change of the compartment alone writes one later C, and keeps the head.
    f.write(".agents/notes.md", "secret 2\n");
    let out = ok(f.here(&["v", "commit", "-m", "notes"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    let second = hash_of(out.lines().next().unwrap());
    let cards = manifest(&f, &second);
    assert!(cards.contains(&format!("P {first}")), "{cards:?}");
    assert!(
        !cards.iter().any(|card| card.starts_with("T ")),
        "{cards:?}"
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT head FROM g_checkout WHERE checkout_id='work'"
        ),
        std::slice::from_ref(&shared)
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT head FROM g_checkout_compartment WHERE checkout_id='work'"
        ),
        std::slice::from_ref(&second)
    );
    // A change of the code alone writes one S.
    f.write("a.txt", "code 2\n");
    let out = ok(f.here(&["v", "commit", "-m", "code"]));
    assert_eq!(
        out.lines()
            .filter(|line| line.starts_with("Recorded"))
            .count(),
        1,
        "{out}"
    );
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    // Nothing changed: the commit exits 1, as before.
    refused(f.here(&["v", "commit", "-m", "none"]));
    // A removal of the working file of the compartment is a change of the compartment.
    ok(f.here(&["v", "rm", "--path", ".agents/notes.md"]));
    let out = ok(f.here(&["v", "commit", "-m", "drop"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    let third = hash_of(out.lines().next().unwrap());
    assert!(
        !manifest(&f, &third)
            .iter()
            .any(|card| card.starts_with("F "))
    );
    let timeline = ok(f.here(&["v", "timeline", "--format", "text"]));
    assert!(timeline.contains(&format!("tags: {branch})")), "{timeline}");
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// A dry run names the C that it would record and records nothing.
#[test]
fn a_dry_run_names_the_check_in_of_the_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", ".agents/notes.md"]));
    let before = rows(
        &f.repo,
        "SELECT CAST(count(*) AS TEXT) FROM event WHERE type='ci'",
    );
    let out = ok(f.here(&["v", "commit", "-m", "n", "--dry-run"]));
    assert!(
        out.starts_with("Dry run, nothing recorded: the commit would record the private check-in "),
        "{out}"
    );
    assert!(out.contains(" of the compartment agent"), "{out}");
    assert!(!out.contains("PUBLISH"), "{out}");
    assert_eq!(
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM event WHERE type='ci'"
        ),
        before
    );
}

/// All working copies share the branch of a compartment. A second working copy that does
/// not show its tip records no change of the compartment, and names the way out; its code
/// commits as before.
#[test]
fn a_second_working_copy_that_is_behind_records_no_change_of_the_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", ".agents/notes.md"]));
    ok(f.here(&["v", "commit", "-m", "first"]));
    let second = f.home.join("second");
    std::fs::create_dir(&second).unwrap();
    let repo = f.repo_text();
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "two",
            "--root",
            second.to_str().unwrap(),
        ],
    ));
    // The second working copy shows no working file of the compartment.
    assert!(!second.join(".agents").exists());
    std::fs::create_dir(second.join(".agents")).unwrap();
    std::fs::write(second.join(".agents/other.md"), "other\n").unwrap();
    std::fs::write(second.join("b.txt"), "b\n").unwrap();
    ok(f.run(
        &second,
        &["v", "add", "--path", ".agents/other.md", "--path", "b.txt"],
    ));
    let refusal = refused(f.run(&second, &["v", "commit", "-m", "two"]));
    assert!(
        refusal.starts_with("commit refuses the changes of the compartment agent: the working copy shows no check-in of it"),
        "{refusal}"
    );
    assert!(
        refusal.contains("keep a copy of each changed working file"),
        "{refusal}"
    );
    ok(f.run(&second, &["v", "rm", "--path", ".agents/other.md"]));
    let out = ok(f.run(&second, &["v", "commit", "-m", "code"]));
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    assert!(second.join(".agents/other.md").exists());
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// Update, revert, undo and redo keep the working files of a compartment correct: an
/// update of the code keeps an edit of one, a version that holds the path of one is
/// refused, and revert takes one back to its C.
#[test]
fn update_and_revert_keep_the_working_files_of_a_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "one\n");
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]));
    let out = ok(f.here(&["v", "commit", "-m", "first"]));
    let first = hash_of(out.lines().next().unwrap());
    f.write("a.txt", "two\n");
    ok(f.here(&["v", "commit", "-m", "second"]));
    f.write(".agents/notes.md", "edited\n");
    let diff = ok(f.here(&["v", "diff"]));
    assert!(diff.contains("-secret\n+edited\n"), "{diff}");
    ok(f.here(&["v", "update", &first]));
    assert_eq!(
        std::fs::read_to_string(f.root.join("a.txt")).unwrap(),
        "one\n"
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join(".agents/notes.md")).unwrap(),
        "edited\n"
    );
    assert_eq!(f.status()[..2], ["E\t\".agents/notes.md\"", "R\t\"a.txt\""]);
    ok(f.here(&["v", "update"]));
    assert_eq!(
        std::fs::read_to_string(f.root.join("a.txt")).unwrap(),
        "two\n"
    );
    ok(f.here(&["v", "revert", "--path", ".agents/notes.md"]));
    assert_eq!(
        std::fs::read_to_string(f.root.join(".agents/notes.md")).unwrap(),
        "secret\n"
    );
    ok(f.here(&["v", "undo"]));
    assert_eq!(
        std::fs::read_to_string(f.root.join(".agents/notes.md")).unwrap(),
        "edited\n"
    );
    ok(f.here(&["v", "redo"]));
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
    // A check-in C is no version of the code.
    let c = rows(
        &f.repo,
        "SELECT head FROM g_checkout_compartment WHERE checkout_id='work'",
    )[0]
    .clone();
    for args in [
        vec!["v", "update", c.as_str()],
        vec!["v", "cat", "-r", c.as_str(), "--path", ".agents/notes.md"],
        vec!["v", "tag", "add", "t", c.as_str()],
    ] {
        let out = f.here(&args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
    }
    // `tip` is the newest check-in of the code.
    f.write(".agents/notes.md", "later\n");
    ok(f.here(&["v", "commit", "-m", "notes"]));
    let out = ok(f.here(&["v", "update", "tip"]));
    assert!(out.contains("Already up-to-date"), "{out}");
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// No command of Gossil takes a name of the branch of a compartment for another branch
/// or tag.
#[test]
fn the_names_of_the_compartment_branches_are_reserved() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "a\n");
    ok(f.here(&["v", "add", "--path", "a.txt"]));
    for args in [
        vec!["v", "commit", "-m", "b", "--branch", "gossil-compartment/x"],
        vec!["v", "commit", "-m", "b", "--tag", "gossil-compartment/x"],
    ] {
        let out = f.here(&args);
        assert!(!out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stderr).unwrap();
        assert!(text.contains("gossil-compartment/"), "{args:?}: {text}");
    }
}

/// The proof refuses rows of a working copy that differ from the check-in C that it shows,
/// and a path of a compartment whose patterns do not claim it.
#[test]
fn verify_refuses_rows_of_a_compartment_that_differ() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "a\n");
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]));
    ok(f.here(&["v", "commit", "-m", "first"]));
    let repo = f.repo_text();
    let shared = rows(
        &f.repo,
        "SELECT head FROM g_checkout WHERE checkout_id='work'",
    )[0]
    .clone();
    let saved = rows(&f.repo, "SELECT head FROM g_checkout_compartment")[0].clone();
    // The working copy names the code check-in as the C that it shows.
    f.edit(&format!(
        "UPDATE g_checkout_compartment SET head='{shared}'"
    ));
    assert!(
        !f.here(&["v", "verify", "--repository", &repo])
            .status
            .success()
    );
    f.edit(&format!("UPDATE g_checkout_compartment SET head='{saved}'"));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    // A row of the compartment whose path its patterns do not claim.
    f.edit("UPDATE g_vfile SET pathname='notes.md' WHERE pathname='.agents/notes.md'");
    let out = f.here(&["v", "verify", "--repository", &repo]);
    assert!(!out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stderr).unwrap();
    assert!(
        text.contains("whose path patterns do not claim it"),
        "{text}"
    );
}

/// A working copy that is not at the open leaf of its branch records a change of a
/// compartment alone, since it writes no check-in of the code there. A change of the code
/// beside it is refused as `would fork`, and nothing is recorded.
#[test]
fn a_working_copy_off_the_leaf_records_only_the_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "one\n");
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]));
    let out = ok(f.here(&["v", "commit", "-m", "first"]));
    let first = hash_of(out.lines().next().unwrap());
    f.write("a.txt", "two\n");
    ok(f.here(&["v", "commit", "-m", "second"]));
    ok(f.here(&["v", "update", &first]));
    f.write(".agents/notes.md", "edited\n");
    f.write("a.txt", "three\n");
    let events = || {
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM event WHERE type='ci'",
        )
    };
    let before = events();
    let refusal = refused(f.here(&["v", "commit", "-m", "both"]));
    assert!(refusal.contains("would fork"), "{refusal}");
    assert_eq!(events(), before);
    ok(f.here(&["v", "revert", "--path", "a.txt"]));
    // An option of the code check-in makes the refusal of the open leaf stand.
    let refusal = refused(f.here(&["v", "commit", "-m", "tagged", "--tag", "t1"]));
    assert!(refusal.contains("would fork"), "{refusal}");
    assert_eq!(events(), before);
    let out = ok(f.here(&["v", "commit", "-m", "notes"]));
    assert!(
        out.starts_with("Recorded private check-in of the compartment agent: "),
        "{out}"
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT head FROM g_checkout WHERE checkout_id='work'"
        ),
        [first]
    );
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// Close refuses the last working copy that shows the newest C of a compartment, since no
/// other working copy could record the compartment then. It closes a working copy that
/// shows no C, and the last one that shows the C with `--force`.
#[test]
fn close_keeps_the_last_working_copy_of_a_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", ".agents/notes.md"]));
    ok(f.here(&["v", "commit", "-m", "first"]));
    let second = f.home.join("second");
    std::fs::create_dir(&second).unwrap();
    let repo = f.repo_text();
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "two",
            "--root",
            second.to_str().unwrap(),
        ],
    ));
    let refusal = refused(f.here(&["v", "close"]));
    assert!(
        refusal.contains(
            "it is the only working copy that shows the newest check-in of the compartment agent"
        ),
        "{refusal}"
    );
    // The working copy without a C of the compartment closes.
    ok(f.run(&second, &["v", "close"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    // With --force, close takes the last working copy that shows the C, after a new one
    // is open, since the last checkout of a history stays.
    let third = f.home.join("third");
    std::fs::create_dir(&third).unwrap();
    ok(f.run(
        &f.home,
        &[
            "v",
            "open",
            "--repository",
            &repo,
            "--checkout",
            "three",
            "--root",
            third.to_str().unwrap(),
        ],
    ));
    ok(f.here(&["v", "close", "--force"]));
    assert_eq!(
        rows(
            &f.repo,
            "SELECT CAST(count(*) AS TEXT) FROM g_checkout_compartment"
        ),
        ["0"]
    );
    ok(f.run(&third, &["v", "verify", "--repository", &repo]));
}

/// One commit that starts several branches from the shared root, the first C of two
/// compartments and a new branch of the code, writes a repository that `verify` admits:
/// the new names of one commit get their IDs in path order. Each check-in of the commit
/// has its comment and its user, and the dates follow in steps of 1 ms.
#[test]
fn one_commit_that_starts_several_branches_from_the_root_verifies() {
    for code in [
        None,
        Some(vec!["--branch", "feat"]),
        Some(vec!["--branch", "feat", "--scope", "shared"]),
    ] {
        let f = Fixture::new();
        ok(f.here(&["i", "init"]));
        ok(f.here(&["v", "compartment", "new", "beta", "--path", "notes/*"]));
        f.write(".agents/n.md", "n\n");
        f.write("notes/m.md", "m\n");
        let mut add = vec!["v", "add", "--path", ".agents/n.md", "--path", "notes/m.md"];
        let mut commit = vec![
            "v",
            "commit",
            "-m",
            "first",
            "--date-override",
            "2030-01-01T00:00:00",
            "--allow-future",
        ];
        if let Some(options) = &code {
            f.write("a.txt", "a\n");
            add.extend(["--path", "a.txt"]);
            commit.extend(options.iter().copied());
        }
        ok(f.here(&add));
        let out = ok(f.here(&commit));
        assert_eq!(
            out.matches("Recorded private check-in of the compartment ")
                .count(),
            2,
            "{code:?}: {out}"
        );
        // The first check-in takes the date of the commit, and each later one a date
        // 1 ms after it. Each has the comment and the user of the commit.
        let cards: Vec<Vec<String>> = out
            .lines()
            .filter(|line| line.starts_with("Recorded "))
            .enumerate()
            .map(|(n, line)| {
                let cards = manifest(&f, &hash_of(line));
                let date = match n {
                    0 => "D 2030-01-01T00:00:00".to_owned(),
                    n => format!("D 2030-01-01T00:00:00.{n:03}"),
                };
                assert!(cards.contains(&date), "{code:?} {n}: {cards:?}");
                assert!(cards.contains(&"C first".to_owned()), "{cards:?}");
                cards
                    .into_iter()
                    .filter(|card| card.starts_with("U "))
                    .collect()
            })
            .collect();
        assert_eq!(cards.len(), if code.is_some() { 3 } else { 2 });
        assert!(
            cards
                .iter()
                .all(|user| user == &cards[0] && user.len() == 1)
        );
        let repo = f.repo_text();
        ok(f.here(&["v", "verify", "--repository", &repo]));
    }
}

/// `--branch`, `--tag` and `--close` name the check-in of the code, so a commit that
/// changes only the working files of a compartment refuses them and records nothing.
#[test]
fn a_commit_of_a_compartment_alone_refuses_the_options_of_the_code() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "a\n");
    f.write(".agents/notes.md", "secret\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/notes.md"]));
    ok(f.here(&["v", "commit", "-m", "first"]));
    f.write(".agents/notes.md", "edited\n");
    let events = || rows(&f.repo, "SELECT CAST(count(*) AS TEXT) FROM event");
    let before = events();
    for args in [
        vec!["v", "commit", "-m", "x", "--tag", "v1"],
        vec!["v", "commit", "-m", "x", "--branch", "feat"],
    ] {
        let refusal = refused(f.here(&args));
        assert!(
            refusal.starts_with("commit refuses --branch, --tag and --close here"),
            "{args:?}: {refusal}"
        );
        assert_eq!(events(), before, "{args:?}");
    }
    ok(f.here(&["v", "commit", "-m", "notes"]));
}

/// The proof refuses each row of a working copy that breaks a rule of the branch of a
/// compartment, and names the rule. Each case is undone before the next.
#[test]
fn verify_refuses_each_broken_rule_of_a_compartment_branch() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    let agent = id_of(&f, "agent");
    let repo = f.repo_text();
    let verify = |f: &Fixture| {
        let out = f.here(&["v", "verify", "--repository", &repo]);
        String::from_utf8(out.stderr).unwrap()
    };
    // A pending add tracked for a compartment that does not exist.
    f.write(".agents/a.md", "a\n");
    ok(f.here(&["v", "add", "--path", ".agents/a.md"]));
    let other = "k".repeat(32);
    f.edit(&format!("UPDATE g_vfile SET compartment='{other}'"));
    let text = verify(&f);
    assert!(
        text.contains("unsupported nonempty table: g_checkout_compartment"),
        "{text}"
    );
    f.edit(&format!("UPDATE g_vfile SET compartment='{agent}'"));
    f.write("a.txt", "a\n");
    ok(f.here(&["v", "add", "--path", "a.txt"]));
    ok(f.here(&["v", "commit", "-m", "first"]));
    f.write("a.txt", "side\n");
    ok(f.here(&["v", "commit", "--branch", "side", "-m", "side"]));
    ok(f.here(&["v", "verify", "--repository", &repo]));
    let c = rows(&f.repo, "SELECT head FROM g_checkout_compartment")[0].clone();
    let c_rid = rows(
        &f.repo,
        &format!("SELECT CAST(rid AS TEXT) FROM blob WHERE uuid='{c}'"),
    )[0]
    .clone();
    let root = rows(
        &f.repo,
        "SELECT b.uuid FROM blob b WHERE b.rid=(SELECT min(objid) FROM event WHERE type='ci')",
    )[0]
    .clone();
    let code = rows(
        &f.repo,
        "SELECT head FROM g_checkout WHERE checkout_id='work'",
    )[0]
    .clone();
    let cases: Vec<(String, String, &str)> = vec![
        (
            "PRAGMA ignore_check_constraints=ON; UPDATE g_checkout_compartment SET agentic=1"
                .into(),
            "PRAGMA ignore_check_constraints=ON; UPDATE g_checkout_compartment SET agentic=0"
                .into(),
            "unsupported nonempty table: g_checkout_compartment",
        ),
        (
            format!("UPDATE g_checkout_compartment SET compartment_id='{other}'"),
            format!("UPDATE g_checkout_compartment SET compartment_id='{agent}'"),
            "unsupported nonempty table: g_checkout_compartment",
        ),
        (
            format!("UPDATE g_checkout_compartment SET head='{root}'"),
            format!("UPDATE g_checkout_compartment SET head='{c}'"),
            "unsupported nonempty table: g_checkout_compartment",
        ),
        (
            format!(
                "UPDATE g_checkout_compartment SET head='{code}'; UPDATE g_vfile SET vid=(SELECT rid FROM blob WHERE uuid='{code}') WHERE compartment IS NOT NULL"
            ),
            format!(
                "UPDATE g_checkout_compartment SET head='{c}'; UPDATE g_vfile SET vid={c_rid} WHERE compartment IS NOT NULL"
            ),
            "but it is not on the branch",
        ),
        (
            "UPDATE g_vfile SET isexe=1 WHERE pathname='.agents/a.md'".into(),
            "UPDATE g_vfile SET isexe=0 WHERE pathname='.agents/a.md'".into(),
            "that differs from the check-in of the compartment agent",
        ),
        (
            "DELETE FROM g_vfile WHERE pathname='.agents/a.md'; UPDATE g_vfile SET id=1 WHERE pathname='a.txt'".into(),
            String::new(),
            "lacks a row of a working file",
        ),
    ];
    for (break_it, mend, expected) in cases {
        f.edit_all(&break_it);
        let text = verify(&f);
        assert!(text.contains(expected), "{break_it}: {text}");
        if mend.is_empty() {
            break;
        }
        f.edit_all(&mend);
        assert_eq!(verify(&f), "", "{mend}");
    }
}

/// Update refuses a version that records the path of a working file of a compartment,
/// and changes nothing.
#[test]
fn update_refuses_a_version_that_holds_a_path_of_a_compartment() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("notes.txt", "public\n");
    ok(f.here(&["v", "add", "--path", "notes.txt"]));
    let out = ok(f.here(&["v", "commit", "-m", "notes"]));
    let first = hash_of(out.lines().next().unwrap());
    ok(f.here(&["v", "rm", "--path", "notes.txt"]));
    ok(f.here(&["v", "commit", "-m", "drop"]));
    ok(f.here(&["v", "compartment", "new", "private", "--path", "notes.txt"]));
    ok(f.here(&["v", "add", "--path", "notes.txt"]));
    let refusal = refused(f.here(&["v", "update", &first]));
    assert!(
        refusal.contains("which this working copy tracks for a compartment; nothing was changed"),
        "{refusal}"
    );
    assert_eq!(
        std::fs::read_to_string(f.root.join("notes.txt")).unwrap(),
        "public\n"
    );
}

/// A working file of the code and one of a compartment with the same bytes commit
/// together: the C takes the public version of the bytes, and stores no private one that
/// the public check-in would need.
#[test]
fn equal_bytes_in_the_code_and_a_compartment_commit_together() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("a.txt", "same\n");
    f.write(".agents/a.md", "same\n");
    ok(f.here(&["v", "add", "--path", "a.txt", "--path", ".agents/a.md"]));
    let out = ok(f.here(&["v", "commit", "-m", "both"]));
    assert!(out.starts_with("Recorded shared check-in: "), "{out}");
    f.write("a.txt", "next\n");
    f.write(".agents/a.md", "next\n");
    let out = ok(f.here(&["v", "commit", "-m", "both again"]));
    assert!(
        out.contains("\nRecorded private check-in of the compartment agent: "),
        "{out}"
    );
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}

/// A new compartment may not take a working file that a working copy tracks for another
/// compartment, also when the older pattern claims it through its folder. Otherwise every
/// commit and `verify` would refuse the row.
#[test]
fn a_new_compartment_may_not_take_a_working_file_of_another() {
    let f = Fixture::new();
    ok(f.here(&["i", "init"]));
    f.write("docs/x.md", "x\n");
    ok(f.here(&["v", "compartment", "new", "alpha", "--path", "docs"]));
    ok(f.here(&["v", "add", "--path", "docs/x.md"]));
    ok(f.here(&["v", "commit", "-m", "alpha"]));
    for pattern in ["docs/*", "d*/x.md"] {
        let out = f.here(&["v", "compartment", "new", "beta", "--path", pattern]);
        assert!(!out.status.success(), "{out:?}");
        let refusal = String::from_utf8(out.stderr).unwrap();
        assert!(
            refusal.contains("which a working copy tracks for another compartment"),
            "{pattern}: {refusal}"
        );
    }
    f.write("docs/x.md", "y\n");
    ok(f.here(&["v", "commit", "-m", "alpha 2"]));
    let repo = f.repo_text();
    ok(f.here(&["v", "verify", "--repository", &repo]));
}
