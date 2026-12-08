//! Check `gos v lock` and `gos v unlock`, the lock against stock Fossil.
//!
//! The tests that are not ignored need no Fossil. They run both commands in the four
//! executable and group forms, check what each prints and that a second call changes
//! nothing, and check that `info` shows the state and that `verify`, `status` and a
//! commit accept both states. They also check that every command refuses a trigger
//! that a person made by hand, and that a lock and an unlock leave no note that stock
//! Fossil added artifacts.
//!
//! The ignored test needs the pinned Fossil in `GOSSIL_FOSSIL_REFERENCE`, and
//! `just tutorial-fossil` runs it. It locks a Gossil file with a private history, then
//! runs a sweep of stock commands on the file. Each one must exit with a status other
//! than 0 and the message `not a valid repository` or `not a fossil repository`, print
//! no private string, and leave each byte of the file as it was. A stock checkout and a
//! teammate's clone that were made before the lock are part of the sweep. After the
//! unlock, the same stock commands work again.
//!
//! ## Recommendations
//! Add a row to [`SWEEP`] for each stock command that a page names as refused by the
//! lock. Never add a command that may open a window, such as `fossil ui`, because the
//! CI hosts have Tcl/Tk.
#[path = "support/closed_stdout.rs"]
mod closed_stdout;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The four executable and group forms.
const FORMS: [(&str, &str); 4] = [
    (env!("CARGO_BIN_EXE_gossil"), "vcs"),
    (env!("CARGO_BIN_EXE_gossil"), "v"),
    (env!("CARGO_BIN_EXE_gos"), "vcs"),
    (env!("CARGO_BIN_EXE_gos"), "v"),
];

/// The strings that only the private side of the fixture holds.
const PRIVATE: &[&str] = &[
    "PRIVSECRET",
    "PRIVCOMMENT",
    "PRIVBRANCHCOMMENT",
    "privbranch",
    "privtag",
    "PRIVTASK",
    "gossil-private",
];

/// Build the fixture: a private file, a shared check-in, a private branch, a private
/// tag and a private task. With `STOCK=1`, also a teammate's stock clone with a
/// checkout, and a stock checkout of the Gossil file, both made before the lock.
const FIXTURE: &str = r##"
set -eu
mkdir -p "$CK" "$SCO" "$TCO" "$RUN" "$HOME"
cd "$CK"
gos v init --date-override 2026-12-01T09:00:00 "$R" >/dev/null
gos v open --repository "$R" --checkout work --root "$CK" >/dev/null
v() { verb=$1; shift; gos v "$verb" --repository "$R" --checkout work "$@" >/dev/null; }
echo "secret plan PRIVSECRET" > plan.md
v add --path plan.md
v scope --scope private --path plan.md
v commit --all-tracked --user me --comment "Private plan PRIVCOMMENT" --date-override 2026-12-01T09:01:00
echo "# Hello" > README.md
v add --path README.md
v scope --scope shared --path README.md
v commit --all-tracked --user me --comment "Add readme" --date-override 2026-12-01T09:02:00 --scope shared
echo "idea" >> plan.md
v commit --all-tracked --user me --comment "Idea PRIVBRANCHCOMMENT" --date-override 2026-12-01T09:03:00 --branch privbranch
v update tip
v tag add --user me --date-override 2026-12-01T09:04:00 privtag trunk
gos i init >/dev/null
gos i task create "Private task PRIVTASK" --description d >/dev/null
if [ "${STOCK:-0}" = 1 ]; then
  fossil clone "$R" "$C" >/dev/null
  (cd "$TCO" && fossil open "$C" >/dev/null)
  (cd "$SCO" && fossil open "$R" trunk >/dev/null)
fi
"##;

/// One fixture: its folder, its variables and the Gossil file.
struct Fixture {
    /// Keeps the folder until the test ends.
    _temp: tempfile::TempDir,
    /// Keeps the folder of the executables until the test ends.
    _bin: tempfile::TempDir,
    /// The folder of `gos` and, with a reference, `fossil`.
    bin: PathBuf,
    /// The variables that each script reads.
    vars: BTreeMap<&'static str, String>,
    /// The Gossil repository file.
    repo: PathBuf,
}

/// What one script gave.
struct Ran {
    /// The exit status, or `None` after a signal.
    status: Option<i32>,
    /// Standard output.
    stdout: String,
    /// Standard error.
    stderr: String,
}

impl Ran {
    /// Give standard output and standard error together.
    fn text(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

impl Fixture {
    /// Build a fresh fixture.
    /// # Arguments
    /// * `stock` - Also make the stock clone and the stock checkout, with the pinned Fossil.
    fn new(stock: bool) -> Self {
        let temp = match std::env::var_os("TMPDIR") {
            Some(dir) => tempfile::tempdir_in(dir).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        let root = temp.path().canonicalize().unwrap();
        let bin_dir = tempfile::tempdir().unwrap();
        let bin = bin_dir.path().to_path_buf();
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_gos"), bin.join("gos")).unwrap();
        if stock {
            let reference =
                std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable");
            std::os::unix::fs::symlink(reference, bin.join("fossil")).unwrap();
        }
        let path = |name: &str| root.join(name).display().to_string();
        let mut vars = BTreeMap::new();
        vars.insert("HOME", path("home"));
        vars.insert("FOSSIL_HOME", path("home"));
        vars.insert("XDG_CONFIG_HOME", path("home"));
        vars.insert("XDG_DATA_HOME", path("home"));
        vars.insert("R", path("repo.gossil"));
        vars.insert("C", path("team.fossil"));
        vars.insert("CK", path("ck"));
        vars.insert("SCO", path("sco"));
        vars.insert("TCO", path("tco"));
        vars.insert("RUN", path("run"));
        vars.insert("STOCK", if stock { "1" } else { "0" }.to_owned());
        let fixture = Self {
            _temp: temp,
            _bin: bin_dir,
            bin,
            repo: root.join("repo.gossil"),
            vars,
        };
        let built = fixture.bash(&root, FIXTURE);
        assert_eq!(built.status, Some(0), "fixture: {}", built.text());
        fixture
    }

    /// Run a bash script with the variables of the fixture, `USER` and `LOGNAME` pinned,
    /// and no display, so that no command can open a window.
    /// # Arguments
    /// * `dir` - The folder where it runs.
    /// * `script` - The script.
    /// # Returns
    /// Its status and its output.
    fn bash(&self, dir: &Path, script: &str) -> Ran {
        let mut command = Command::new("bash");
        command.env_clear();
        for (name, value) in &self.vars {
            command.env(name, value);
        }
        command
            .env("USER", "me")
            .env("LOGNAME", "me")
            .env("LANG", "C")
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin.display()))
            .current_dir(dir)
            .arg("-c")
            .arg(script)
            .stdin(Stdio::null());
        for name in ["LLVM_PROFILE_FILE", "TMPDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let output = command.output().unwrap();
        Ran {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Run `gos v VERB` on the checkout of the fixture, in its folder.
    /// # Arguments
    /// * `verb` - The command and its arguments after the selection.
    /// # Returns
    /// What it gave.
    fn gv(&self, verb: &str) -> Ran {
        self.bash(
            Path::new(&self.vars["CK"]),
            &format!("gos v {verb} --repository \"$R\" --checkout work"),
        )
    }

    /// Run one form of a command that takes only the repository.
    /// # Arguments
    /// * `form` - The executable and the group name.
    /// * `verb` - `lock` or `unlock`.
    /// # Returns
    /// What it gave.
    fn repository_command(&self, form: (&str, &str), verb: &str) -> Ran {
        let output = Command::new(form.0)
            .env("HOME", &self.vars["HOME"])
            .env("XDG_CONFIG_HOME", &self.vars["HOME"])
            .env("XDG_DATA_HOME", &self.vars["HOME"])
            .args([form.1, verb, "--repository"])
            .arg(&self.repo)
            .current_dir(&self.vars["RUN"])
            .output()
            .unwrap();
        Ran {
            status: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// Give the bytes of the Gossil file.
    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.repo).unwrap()
    }
}

/// Require a status of 0 and give standard output.
fn passed(ran: Ran, what: &str) -> String {
    assert_eq!(ran.status, Some(0), "{what}: {}", ran.text());
    ran.stdout
}

/// Run SQL statements on a file, as a person with `sqlite3` would.
fn exec(repo: &Path, sql: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            connection.execute_batch(sql).await.unwrap();
        });
}

/// Give the one integer of a query.
fn count(repo: &Path, sql: &str) -> i64 {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(repo).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection.query(sql, ()).await.unwrap();
            let row = rows.next().await.unwrap().unwrap();
            row.get::<i64>(0).unwrap()
        })
}

/// Count the triggers named `user`, which is 1 when the file holds the lock.
fn locked(repo: &Path) -> i64 {
    count(
        repo,
        "SELECT count(*) FROM sqlite_schema WHERE type='trigger' AND name='user'",
    )
}

/// Each form locks and unlocks, says what it did, and changes nothing the second time.
/// `info` shows the state, and `verify`, `status` and a commit accept both states.
#[test]
fn lock_and_unlock_in_every_form() {
    let fixture = Fixture::new(false);
    let shown = |fixture: &Fixture| {
        let info = passed(fixture.gv("info"), "info");
        info.lines()
            .find_map(|line| line.strip_prefix("fossil-lock: "))
            .unwrap()
            .to_owned()
    };
    assert_eq!(shown(&fixture), "unlocked");
    assert_eq!(locked(&fixture.repo), 0);
    let name = fixture.repo.display().to_string();
    for (n, form) in FORMS.into_iter().enumerate() {
        let text = passed(fixture.repository_command(form, "lock"), "lock");
        assert!(
            text.starts_with(&format!("locked {name} against stock Fossil\n")),
            "{text}"
        );
        for words in [
            "not a valid repository",
            "fossil clone, pull, push and sync",
            "ui",
            "sqlite3",
            "a copy of the file",
            "fossil uv add FILE",
            "gos v unlock",
        ] {
            assert!(text.contains(words), "{words}: {text}");
        }
        assert_eq!(locked(&fixture.repo), 1);
        assert_eq!(shown(&fixture), "locked");
        let before = fixture.bytes();
        assert_eq!(
            passed(fixture.repository_command(form, "lock"), "lock again"),
            format!("{name} is already locked against stock Fossil; nothing changed\n")
        );
        assert_eq!(locked(&fixture.repo), 1);
        let after = fixture.bytes();
        assert_eq!(before.len(), after.len());
        passed(
            fixture.bash(
                Path::new(&fixture.vars["CK"]),
                "gos v verify --repository \"$R\"",
            ),
            "verify locked",
        );
        // A commit on a locked file works, and keeps the lock.
        std::fs::write(
            Path::new(&fixture.vars["CK"]).join("plan.md"),
            format!("plan {n}\n"),
        )
        .unwrap();
        passed(
            fixture.gv(&format!(
                "commit --all-tracked --user me --comment c{n} --date-override 2026-12-02T09:0{n}:00"
            )),
            "commit locked",
        );
        assert_eq!(locked(&fixture.repo), 1);
        let text = passed(fixture.repository_command(form, "unlock"), "unlock");
        assert!(text.starts_with(&format!("unlocked {name}\n")), "{text}");
        assert!(text.contains("docs/fossil.md"), "{text}");
        assert_eq!(locked(&fixture.repo), 0);
        assert_eq!(shown(&fixture), "unlocked");
        assert_eq!(
            passed(fixture.repository_command(form, "unlock"), "unlock again"),
            format!("{name} is not locked; nothing changed\n")
        );
        passed(
            fixture.bash(
                Path::new(&fixture.vars["CK"]),
                "gos v verify --repository \"$R\"",
            ),
            "verify unlocked",
        );
    }
    // A file that the process may only read: info reads the lock as a read command
    // does, and lock and unlock refuse it before any write.
    use std::os::unix::fs::PermissionsExt;
    passed(fixture.repository_command(FORMS[3], "lock"), "lock");
    std::fs::set_permissions(&fixture.repo, std::fs::Permissions::from_mode(0o444)).unwrap();
    assert_eq!(shown(&fixture), "locked");
    for verb in ["unlock", "lock"] {
        let ran = fixture.repository_command(FORMS[3], verb);
        assert_eq!(ran.status, Some(74), "{verb}: {}", ran.text());
        assert!(ran.stderr.contains("is read-only"), "{}", ran.stderr);
    }
    std::fs::set_permissions(&fixture.repo, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(locked(&fixture.repo), 1);
    passed(fixture.repository_command(FORMS[3], "unlock"), "unlock");
}

#[test]
/// `-h` and `--help` print the usage line of each command. A write to a closed stdout
/// exits with 1 and names the error, and the change stands, as in every write command.
fn help_and_a_closed_stdout() {
    for (verb, usage) in [("lock", "lock [--status]"), ("unlock", "unlock")] {
        for flag in ["-h", "--help"] {
            let output = Command::new(env!("CARGO_BIN_EXE_gos"))
                .args(["v", verb, flag])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(0), "{verb} {flag}");
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                format!("Usage: gossil vcs {usage} --repository REPO\n")
            );
        }
    }
    let fixture = Fixture::new(false);
    for (verb, count) in [("lock", 1), ("unlock", 0)] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
        command
            .env("HOME", &fixture.vars["HOME"])
            .env("XDG_CONFIG_HOME", &fixture.vars["HOME"])
            .env("XDG_DATA_HOME", &fixture.vars["HOME"])
            .args(["v", verb, "--repository"])
            .arg(&fixture.repo);
        let output = closed_stdout::configure(command).output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{verb}: {stderr}");
        assert!(
            stderr.contains("gossil: unable to write the result: Broken pipe"),
            "{stderr}"
        );
        assert_eq!(locked(&fixture.repo), count, "{verb}");
    }
}

/// A repository with no checkout, as on a server, locks and unlocks with the
/// repository alone.
#[test]
fn a_repository_without_a_checkout_locks() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("server.gossil");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gos"))
            .env("HOME", temp.path())
            .env("XDG_CONFIG_HOME", temp.path())
            .env("XDG_DATA_HOME", temp.path())
            .args(args)
            .current_dir(temp.path())
            .output()
            .unwrap()
    };
    let path = repo.to_str().unwrap();
    assert!(run(&["v", "init", path]).status.success());
    assert_eq!(locked(&repo), 0);
    // `lock --status` prints the state with no checkout, and changes nothing.
    let status = |want: &str| {
        let before = std::fs::read(&repo).unwrap();
        let out = run(&["v", "lock", "--status", "--repository", path]);
        assert!(out.status.success(), "{out:?}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("repository: {path:?}\nfossil-lock: {want}\n")
        );
        assert_eq!(std::fs::read(&repo).unwrap(), before);
    };
    status("unlocked");
    let out = run(&["v", "lock", "--repository", path]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(locked(&repo), 1);
    status("locked");
    assert!(run(&["v", "verify", "--repository", path]).status.success());
    let out = run(&["v", "unlock", "--repository", path]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(locked(&repo), 0);
    // A missing repository and a usage error fail without a change.
    let missing = run(&["v", "lock", "--repository", "absent.gossil"]);
    assert_eq!(missing.status.code(), Some(74), "{missing:?}");
    let missing = run(&["v", "lock", "--status", "--repository", "absent.gossil"]);
    assert_eq!(missing.status.code(), Some(74), "{missing:?}");
    assert!(!temp.path().join("absent.gossil").exists());
    let usage = run(&["v", "lock", "--repository", path, "--checkout", "work"]);
    assert_eq!(usage.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(usage.stderr).unwrap(),
        "Usage: gossil vcs lock [--status] --repository REPO\n"
    );
}

/// Every command refuses a trigger that a person made by hand, also when stock Fossil
/// would take it as the lock, and changes nothing.
#[test]
fn a_hand_made_lock_is_refused() {
    let lock = "CREATE TRIGGER \"user\" BEFORE DELETE ON g_storage WHEN 0 BEGIN SELECT 'gos v lock: stock Fossil counts this trigger as its table user and refuses the file; gos v unlock drops it'; END";
    for variant in [
        // Stock Fossil compares the names without case.
        lock.replace("\"user\"", "\"USER\""),
        // Another body.
        "CREATE TRIGGER \"user\" BEFORE DELETE ON g_storage WHEN 0 BEGIN SELECT 1; END".to_owned(),
        // Another table, whose writes would run it.
        "CREATE TRIGGER \"user\" AFTER INSERT ON g_vfile BEGIN SELECT 1; END".to_owned(),
        // The lock, and a second trigger beside it.
        format!("{lock}; CREATE TRIGGER g_more AFTER INSERT ON g_vfile BEGIN SELECT 1; END"),
        // A name that `LIKE 'sqlite_%'` would take for one of SQLite's own, and whose
        // trigger would run on each write of Gossil.
        "CREATE TRIGGER sqliteXevil AFTER INSERT ON blob BEGIN DELETE FROM g_vfile; END".to_owned(),
        format!("{lock}; CREATE VIEW sqlite1user AS SELECT 1"),
        // A name that starts with `sqlite_`, as SQLite's own objects do, which only an edit
        // of the schema by hand can add, and whose trigger runs on each write of Gossil.
        "PRAGMA writable_schema=ON; INSERT INTO sqlite_schema(type,name,tbl_name,rootpage,sql) VALUES('trigger','sqlite_evil','blob',0,'CREATE TRIGGER sqlite_evil AFTER INSERT ON blob BEGIN DELETE FROM g_vfile; END'); PRAGMA writable_schema=OFF".to_owned(),
        // Another name that stock Fossil counts.
        lock.replace("\"user\"", "config"),
    ] {
        let fixture = Fixture::new(false);
        exec(&fixture.repo, &variant);
        let before = fixture.bytes();
        for (verb, refusal) in [
            ("verify", "gos v verify --repository \"$R\""),
            ("lock", "gos v lock --repository \"$R\""),
            ("unlock", "gos v unlock --repository \"$R\""),
            ("status", "gos v status --repository \"$R\" --checkout work"),
            ("info", "gos v info --repository \"$R\" --checkout work"),
            (
                "commit",
                "echo more >> plan.md; gos v commit --repository \"$R\" --checkout work --all-tracked --user me -m x --date-override 2026-12-03T09:00:00",
            ),
        ] {
            let ran = fixture.bash(Path::new(&fixture.vars["CK"]), refusal);
            // The commands that take only the repository exit with 74, and the commands
            // of a checkout with 1, as `docs/cli.md` says.
            let status = if ["verify", "lock", "unlock"].contains(&verb) {
                74
            } else {
                1
            };
            assert_eq!(ran.status, Some(status), "{variant}: {verb}: {}", ran.text());
            assert!(
                ran.stderr.contains("unsupported repository catalog")
                    || ran.stderr.contains("unregistered persistent"),
                "{variant}: {verb}: {}",
                ran.text()
            );
        }
        assert!(before == fixture.bytes(), "{variant}: the file changed");
    }
}

/// A lock and an unlock write no artifact and no receive record, so no read then says
/// that stock Fossil added artifacts, and the next write needs no full proof.
#[test]
fn unlock_leaves_no_note_of_stock_arrivals() {
    let fixture = Fixture::new(false);
    let marks = |fixture: &Fixture| {
        [
            "SELECT max(rid) FROM blob",
            "SELECT max(rcvid) FROM rcvfrom",
            "SELECT rid FROM g_admitted",
            "SELECT rcvid FROM g_admitted",
        ]
        .map(|sql| count(&fixture.repo, sql))
    };
    let before = marks(&fixture);
    passed(
        fixture.bash(
            Path::new(&fixture.vars["RUN"]),
            "gos v lock --repository \"$R\" && gos v unlock --repository \"$R\"",
        ),
        "lock and unlock",
    );
    assert_eq!(marks(&fixture), before);
    for read in ["status", "info", "timeline"] {
        let ran = fixture.gv(read);
        assert_eq!(ran.status, Some(0), "{read}: {}", ran.text());
        assert!(!ran.stderr.contains("NOTE"), "{read}: {}", ran.stderr);
    }
    std::fs::write(Path::new(&fixture.vars["CK"]).join("plan.md"), "after\n").unwrap();
    passed(
        fixture.gv(
            "commit --all-tracked --user me --comment after --date-override 2026-12-03T09:00:00",
        ),
        "commit after the unlock",
    );
    let ran = fixture.gv("status");
    assert!(!ran.stderr.contains("NOTE"), "{}", ran.stderr);
}

/// The stock commands of the sweep, each run on the locked file with a fresh folder.
/// `$N` is a new path in that folder.
const SWEEP: &[(&str, &str)] = &[
    ("timeline", "fossil timeline -R \"$R\""),
    ("info", "fossil info \"$R\""),
    ("info -R", "fossil info -R \"$R\""),
    ("open", "fossil open \"$R\""),
    ("open --force", "fossil open \"$R\" --force"),
    ("clone", "fossil clone \"$R\" \"$N\""),
    ("clone file://", "fossil clone \"file://$R\" \"$N\""),
    ("clone --private", "fossil clone --private \"$R\" \"$N\""),
    ("push from a clone", "fossil push \"$R\" -R \"$C\" --once"),
    ("pull into a clone", "fossil pull \"$R\" -R \"$C\" --once"),
    ("sync with a clone", "fossil sync \"$R\" -R \"$C\" --once"),
    ("pull into the file", "fossil pull \"$C\" -R \"$R\" --once"),
    ("push from the file", "fossil push \"$C\" -R \"$R\" --once"),
    (
        "http one request",
        "printf 'GET /timeline HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' | fossil http \"$R\"",
    ),
    (
        "http raw",
        "printf 'GET /raw?name=tip HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' | fossil http \"$R\"",
    ),
    (
        "server",
        "timeout 10 fossil server \"$R\" --localhost --port 18977",
    ),
    ("rebuild", "fossil rebuild \"$R\""),
    ("rebuild -R", "fossil rebuild -R \"$R\""),
    ("export --git", "fossil export --git \"$R\""),
    ("git export", "fossil git export \"$N\" -R \"$R\""),
    ("scrub", "fossil scrub --force --verily \"$R\""),
    ("scrub --private", "fossil scrub --force --private \"$R\""),
    ("sql", "fossil sql -R \"$R\" \"SELECT comment FROM event\""),
    (
        "sqlite3",
        "fossil sqlite3 -R \"$R\" \"SELECT comment FROM event\"",
    ),
    ("publish", "fossil publish privbranch -R \"$R\""),
    ("tag add", "fossil tag add stocktag trunk -R \"$R\""),
    ("backup", "fossil backup -R \"$R\" \"$N\""),
    ("bundle export", "fossil bundle export \"$N\" -R \"$R\""),
    ("test-integrity", "fossil test-integrity -R \"$R\""),
    ("uv add", "echo x > f; fossil uv add f -R \"$R\""),
    (
        "wiki create",
        "echo x > f; fossil wiki create P f -R \"$R\"",
    ),
    ("settings", "fossil settings -R \"$R\""),
    ("ticket show", "fossil ticket show 0 -R \"$R\""),
    (
        "import --incremental",
        "fossil import --incremental --git \"$R\" </dev/null",
    ),
    ("status in a stock checkout", "cd \"$SCO\" && fossil status"),
    (
        "timeline in a stock checkout",
        "cd \"$SCO\" && fossil timeline",
    ),
    (
        "commit in a stock checkout",
        "cd \"$SCO\" && echo stock >> README.md && fossil commit -m stock --no-warnings",
    ),
    ("update in a stock checkout", "cd \"$SCO\" && fossil update"),
    (
        "close in a stock checkout",
        "cd \"$SCO\" && fossil close --force",
    ),
    (
        "pull in the teammate's checkout",
        "cd \"$TCO\" && fossil pull",
    ),
    (
        "push in the teammate's checkout",
        "cd \"$TCO\" && fossil push",
    ),
    (
        "sync in the teammate's checkout",
        "cd \"$TCO\" && fossil sync",
    ),
];

/// Stock Fossil refuses each command of [`SWEEP`] on a locked file, leaks nothing and
/// changes no byte of the file. A stock checkout and a teammate's clone that were made
/// before the lock keep their own files. After the unlock, the stock commands work again.
#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just tutorial-fossil"]
fn stock_fossil_refuses_a_locked_file() {
    let fixture = Fixture::new(true);
    let run = PathBuf::from(&fixture.vars["RUN"]);
    // `fossil open` wrote the file into the list of `fossil all`, as it does for a user.
    let list = passed(fixture.bash(&run, "fossil all list"), "all list");
    assert!(list.contains(&fixture.vars["R"]), "{list}");
    passed(fixture.bash(&run, "gos v lock --repository \"$R\""), "lock");
    let before = fixture.bytes();
    let tree = |dir: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let mut files = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    files.push((path.clone(), std::fs::read(&path).unwrap()));
                }
            }
        }
        files.sort();
        files
    };
    let sco_before = tree(Path::new(&fixture.vars["SCO"]));
    let mut report = Vec::new();
    for (n, (label, script)) in SWEEP.iter().enumerate() {
        let dir = run.join(format!("case{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        let new = dir.join("new.out");
        let ran = fixture.bash(&dir, &format!("N={}\n{script}", new.display()));
        let text = ran.text();
        assert_ne!(ran.status, Some(0), "{label}: {text}");
        assert!(
            text.contains("not a valid repository") || text.contains("not a fossil repository"),
            "{label}: {text}"
        );
        for private in PRIVATE {
            assert!(!text.contains(private), "{label} printed {private}: {text}");
        }
        assert!(before == fixture.bytes(), "{label} changed the file");
        // A clone copies the bytes before it checks them, so a refused clone can leave a
        // raw copy, which keeps the lock.
        if new.exists() {
            let check = fixture.bash(&dir, &format!("fossil test-is-repo {}", new.display()));
            assert!(
                check.stdout.starts_with(" no: ") || std::fs::metadata(&new).unwrap().len() == 0,
                "{label} left an unlocked copy: {}",
                check.text()
            );
        }
        report.push(format!(
            "{label}: {}",
            text.lines().last().unwrap_or_default()
        ));
    }
    // The lock does not stop `fossil test-without-rowid`, which takes the path as a plain
    // SQLite file and rewrites three tables, so Gossil then refuses the copy.
    let copy = run.join("rowid.gossil");
    std::fs::copy(&fixture.repo, &copy).unwrap();
    let rewrite = fixture.bash(
        &run,
        &format!("fossil test-without-rowid {}", copy.display()),
    );
    assert_eq!(rewrite.status, Some(0), "{}", rewrite.text());
    assert!(std::fs::read(&copy).unwrap() != before);
    let refused = fixture.bash(
        &run,
        &format!("gos v verify --repository {}", copy.display()),
    );
    assert_eq!(refused.status, Some(74), "{}", refused.text());
    // The lock does not stop the list of a folder that a stock server shows: it names the
    // locked file, with the age of its newest check-in.
    let folder = run.join("served");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(&fixture.repo, folder.join("locked.fossil")).unwrap();
    let listed = fixture.bash(
        &run,
        &format!(
            "printf 'GET / HTTP/1.0\\r\\nHost: localhost\\r\\n\\r\\n' | fossil http {} --repolist",
            folder.display()
        ),
    );
    assert!(listed.text().contains("locked.fossil"), "{}", listed.text());
    assert!(
        std::fs::read(folder.join("locked.fossil")).unwrap() == before,
        "the list changed the file"
    );
    // The lock does not stop `fossil login-group join`, which takes the path as a plain
    // SQLite file and writes the rows of the login group into its `config`.
    let joined = run.join("joined.gossil");
    std::fs::copy(&fixture.repo, &joined).unwrap();
    let join = fixture.bash(
        &run,
        &format!(
            "fossil init other.fossil >/dev/null && fossil login-group join {} -R other.fossil --name grp",
            joined.display()
        ),
    );
    assert_eq!(join.status, Some(0), "{}", join.text());
    assert!(std::fs::read(&joined).unwrap() != before);
    assert_eq!(
        count(
            &joined,
            "SELECT count(*) FROM config WHERE name='login-group-name'"
        ),
        1
    );
    // `fossil all rebuild` names the locked file and goes on with the others, such as
    // the teammate's clone.
    let all = fixture.bash(&run, "fossil all rebuild");
    assert!(
        all.text()
            .contains(&format!("not a valid repository: {}", fixture.vars["R"])),
        "{}",
        all.text()
    );
    assert!(
        before == fixture.bytes(),
        "fossil all rebuild changed the file"
    );
    // The teammate keeps the clone, and reads it.
    passed(
        fixture.bash(Path::new(&fixture.vars["TCO"]), "fossil timeline -n 3"),
        "teammate timeline",
    );
    // The stock checkout keeps its files, but for the line of the commit case.
    let sco_after = tree(Path::new(&fixture.vars["SCO"]));
    assert_eq!(sco_before.len(), sco_after.len());
    eprintln!("{}", report.join("\n"));

    passed(
        fixture.bash(&run, "gos v unlock --repository \"$R\""),
        "unlock",
    );
    passed(
        fixture.bash(&run, "fossil timeline -R \"$R\""),
        "timeline after unlock",
    );
    passed(
        fixture.bash(&run, "fossil test-integrity -R \"$R\""),
        "test-integrity after unlock",
    );
    passed(
        fixture.bash(&run, "fossil clone \"$R\" again.fossil"),
        "clone after unlock",
    );
    passed(
        fixture.bash(Path::new(&fixture.vars["TCO"]), "fossil pull"),
        "teammate pull after unlock",
    );
    passed(
        fixture.bash(
            Path::new(&fixture.vars["SCO"]),
            "fossil revert && fossil status",
        ),
        "stock checkout after unlock",
    );
    let clone = fixture.bash(
        &run,
        "fossil sql -R again.fossil \"SELECT group_concat(comment) FROM event\"",
    );
    for private in PRIVATE {
        assert!(
            !clone.text().contains(private),
            "{private}: {}",
            clone.text()
        );
    }
    passed(
        fixture.bash(&run, "gos v verify --repository \"$R\""),
        "verify after unlock",
    );
    let status = fixture.gv("status");
    assert_eq!(status.status, Some(0), "{}", status.text());
    assert!(!status.stderr.contains("NOTE"), "{}", status.stderr);
}
