//! Check that the read commands take no write lock, read one snapshot and write nothing.
//!
//! The read commands are `vcs info`, `vcs status`, `vcs timeline`, `vcs log`,
//! `vcs verify` with and without `--issue`, `issue task list` and `issue task show`.
//! Each one answers while another connection holds the write lock, many of them run
//! at once, and none changes a byte of the repository file or its data version. A
//! commit beside a held read snapshot does not wait, and the snapshot keeps the old
//! state. An ignored test reads the repository with the pinned Fossil reference
//! afterwards; `just read-lock-oracle` runs it.
//!
//! ## Recommendations
//! Each case runs in its own home, so no locator or configuration leaks between cases.
//! A case waits for no clock: the held lock stays held until every reader has ended.
use gossil::artifact::ParseLimits;
use gossil::storage::{AdmissionLimits, IssueLimits, Limits, LocalOwnerRepository};
use libsql::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

/// Build one command of an executable in the checkout root of a fixture home, with an
/// isolated environment.
/// # Arguments
/// * `home` - The fixture home, which holds the root `root`.
/// * `args` - The arguments after the executable.
/// # Returns
/// The command, ready to run.
fn command(home: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gos"));
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            command.env_remove(key);
        }
    }
    command
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home)
        .env("GOSSIL_USER", "tester")
        .current_dir(home.join("root"))
        .args(args.iter().map(OsStr::new));
    command
}

/// Run `gos` and require success with an empty stderr.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments after the executable.
/// # Returns
/// Standard output.
fn ok(home: &Path, args: &[&str]) -> String {
    checked(command(home, args).output().unwrap(), args)
}

/// Require a successful run with an empty stderr.
/// # Arguments
/// * `out` - The output of the finished process.
/// * `args` - The arguments, for the message of a failure.
/// # Returns
/// Standard output.
fn checked(out: Output, args: &[&str]) -> String {
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty(), "{args:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// The repository file of a fixture home.
/// # Arguments
/// * `home` - The fixture home.
/// # Returns
/// The path of `repo` in the home.
fn repo(home: &Path) -> PathBuf {
    home.join("repo")
}

/// Commit the tracked file of the fixture with a new content and date.
/// # Arguments
/// * `home` - The fixture home.
/// * `n` - The number of the check-in, for the content, the comment and the date.
/// # Returns
/// The arguments of the commit, for a caller that spawns it.
fn commit_args(home: &Path, n: u32) -> Vec<String> {
    std::fs::write(home.join("root").join("file"), format!("content {n}\n")).unwrap();
    let repo = repo(home);
    [
        "v",
        "commit",
        "--repository",
        repo.to_str().unwrap(),
        "--checkout",
        "work",
        "--scope",
        "private",
        "--all-tracked",
        "--user",
        "tester",
        "--comment",
        &format!("check-in {n}"),
        "--date-override",
        &format!("2099-01-01T00:00:{n:02}"),
        "--allow-future",
    ]
    .map(String::from)
    .to_vec()
}

/// Make a repository with one checkout, one project, two tasks and one check-in.
/// # Arguments
/// * `home` - An empty fixture home.
/// # Returns
/// The IDs of the two tasks.
fn fixture(home: &Path) -> Vec<String> {
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = repo(home);
    let repo = repo.to_str().unwrap();
    ok(home, &["v", "init", repo]);
    let root = root.canonicalize().unwrap();
    let select = ["--repository", repo, "--checkout", "work"];
    let with = |verb: &str, rest: &[&str]| {
        let mut args = vec!["v", verb];
        args.extend(select);
        args.extend(rest);
        ok(home, &args);
    };
    with("open", &["--root", root.to_str().unwrap()]);
    ok(home, &["i", "init"]);
    ok(home, &["i", "task", "create", "First"]);
    ok(home, &["i", "task", "create", "Second"]);
    std::fs::write(root.join("file"), "content 1\n").unwrap();
    with("add", &["--path", "file"]);
    with("scope", &["--scope", "private", "--path", "file"]);
    let args = commit_args(home, 1);
    ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
    let listed: serde_json::Value =
        serde_json::from_str(&ok(home, &["i", "task", "list", "--json"])).unwrap();
    let mut ids: Vec<String> = listed
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    assert_eq!(ids.len(), 2);
    ids
}

/// Give every read command of the fixture, each with the text that its output holds.
/// # Arguments
/// * `home` - The fixture home.
/// * `ids` - The IDs of the tasks of the fixture.
/// # Returns
/// The arguments of each command and a piece of its expected output.
fn reads(home: &Path, ids: &[String]) -> Vec<(Vec<String>, String)> {
    let repo = repo(home).to_str().unwrap().to_owned();
    let select = |verb: &str| {
        ["v", verb, "--repository", &repo, "--checkout", "work"]
            .map(String::from)
            .to_vec()
    };
    let prefix = ids[0][..8].to_owned();
    vec![
        (select("info"), "checkout: ".into()),
        (select("status"), "R\tprivate\t\"file\"".into()),
        (select("timeline"), "check-in 1".into()),
        (select("log"), "check-in 1".into()),
        (
            [select("cat"), vec!["--path".into(), "file".into()]].concat(),
            "content ".into(),
        ),
        (
            [
                select("diff"),
                ["-r", "prev", "--to", "current"].map(String::from).to_vec(),
            ]
            .concat(),
            "ADDED   file\n".into(),
        ),
        (
            ["v", "verify", "--repository", &repo]
                .map(String::from)
                .to_vec(),
            "verified: 1 check-ins, 3 issues".into(),
        ),
        (
            ["v", "verify", "--repository", &repo, "--issue", &prefix]
                .map(String::from)
                .to_vec(),
            format!("verified issue {}", ids[0]),
        ),
        (
            ["i", "task", "list", "--json"].map(String::from).to_vec(),
            ids[1].clone(),
        ),
        (
            ["i", "task", "show", &prefix, "--json"]
                .map(String::from)
                .to_vec(),
            ids[0].clone(),
        ),
    ]
}

/// A plain connection of the test, which holds a transaction while commands run.
struct Holder {
    /// The runtime of the connection.
    runtime: tokio::runtime::Runtime,
    /// The connection.
    connection: libsql::Connection,
}

impl Holder {
    /// Open a plain connection with no busy wait.
    /// # Arguments
    /// * `path` - The repository file.
    /// # Returns
    /// The idle connection.
    fn open(path: &Path) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let database = runtime
            .block_on(libsql::Builder::new_local(path).build())
            .unwrap();
        let connection = database.connect().unwrap();
        Self {
            runtime,
            connection,
        }
    }

    /// Run statements on the connection.
    /// # Arguments
    /// * `sql` - The statements.
    fn execute(&self, sql: &str) {
        self.runtime
            .block_on(self.connection.execute_batch(sql))
            .unwrap();
    }

    /// Read one integer.
    /// # Arguments
    /// * `sql` - A query of one row and one integer column.
    /// # Returns
    /// The integer.
    fn integer(&self, sql: &str) -> i64 {
        self.runtime.block_on(async {
            let mut rows = self.connection.query(sql, ()).await.unwrap();
            let row = rows.next().await.unwrap().unwrap();
            match row.get_value(0).unwrap() {
                Value::Integer(value) => value,
                other => panic!("{sql}: {other:?}"),
            }
        })
    }
}

/// Spawn one command with piped output.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments after the executable.
/// # Returns
/// The running child.
fn spawn(home: &Path, args: &[String]) -> Child {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    command(home, &args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

#[test]
/// Each read command answers, with its normal output, while another connection holds
/// the write lock with a change that it has not committed. The lock stays held until
/// every command has ended, so a command that waited for it would fail with
/// `database is locked` after two busy timeouts instead.
/// # Panics
/// Panics if a read command fails, waits for the lock or sees the open change.
fn each_read_command_answers_beside_a_held_write_lock() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    let holder = Holder::open(&repo(home));
    holder.execute(
        "BEGIN IMMEDIATE; UPDATE ticket SET title='\"Changed\"'; DELETE FROM g_vfile; DELETE FROM event",
    );
    for (args, expected) in reads(home, &ids) {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = ok(home, &words);
        assert!(out.contains(&expected), "{words:?}: {out}");
        assert!(!out.contains("Changed"), "{words:?}: {out}");
    }
    assert_eq!(holder.integer("SELECT count(*) FROM event"), 0);
    holder.execute("ROLLBACK");
}

#[test]
/// Eight read commands start together beside a held write lock, and every one of them
/// ends with its output before the lock is released. So the readers wait neither for
/// the writer nor for each other.
/// # Panics
/// Panics if a reader fails or gives the wrong output.
fn many_readers_run_at_once_beside_a_held_write_lock() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    let holder = Holder::open(&repo(home));
    holder.execute("BEGIN IMMEDIATE");
    let commands = reads(home, &ids);
    let children: Vec<_> = commands.iter().map(|(args, _)| spawn(home, args)).collect();
    for ((args, expected), child) in commands.iter().zip(children) {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = checked(child.wait_with_output().unwrap(), &words);
        assert!(out.contains(expected), "{words:?}: {out}");
    }
    holder.execute("ROLLBACK");
}

#[test]
/// A read-only owner keeps the state of its open. A commit, a `task create`, an `add` and a
/// `scope` of other processes run beside it without waiting. The owner still reads one check-in
/// after the root, two tasks and the old tracked state, and its full proof still passes on that
/// state. The three reads of `status`, the changes, the scopes and the moves of scope, all
/// read that state, so `status` never lists a mix of two states. A later owner reads the new
/// state.
/// # Panics
/// Panics if a writer fails, or an owner reads a mixed or a later state.
fn a_read_snapshot_keeps_the_old_state_while_others_write() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let admission = AdmissionLimits {
        content: Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 64 << 20,
            max_total_decoded_bytes: 64 << 20,
        },
        parser: ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        },
    };
    let issues = IssueLimits {
        admission,
        sql_rows: 100_000,
        sql_bytes: 64 << 20,
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let state = |owner: &mut LocalOwnerRepository| {
        runtime.block_on(async {
            let page = owner
                .recorded_timeline_page("work", 0, 20, admission)
                .await
                .unwrap();
            let tasks = owner.list_private_issues(issues).await.unwrap();
            let pending = owner
                .pending_adds("work", admission, tracking())
                .await
                .unwrap();
            let summary = owner.verify(admission).await.unwrap();
            (page.len(), tasks.len(), pending.len(), summary.checkins)
        })
    };
    // The three reads of `status`: the changes, the chosen scopes and the moves of
    // scope. The changes read the files on disk, so only their paths stay the same.
    let status = |owner: &mut LocalOwnerRepository| {
        runtime.block_on(async {
            let changes = owner
                .checkout_changes("work", false, admission, tracking())
                .await
                .unwrap();
            let scopes = owner
                .path_scopes("work", admission, tracking())
                .await
                .unwrap();
            let moves = owner
                .scope_moves("work", admission, tracking())
                .await
                .unwrap();
            let paths: Vec<String> = changes.into_iter().map(|change| change.path).collect();
            let scopes: Vec<String> = scopes
                .into_iter()
                .map(|scope| format!("{} {:?}", scope.path, scope.scope))
                .collect();
            let moves: Vec<String> = moves
                .into_iter()
                .map(|change| format!("{} {:?}>{:?}", change.path, change.recorded, change.chosen))
                .collect();
            (paths, scopes, moves)
        })
    };
    let mut old = runtime
        .block_on(LocalOwnerRepository::open_read_only(repo(home), admission))
        .unwrap();
    assert_eq!(state(&mut old), (2, 3, 0, 1));
    // A file recorded in this second is racy, so the first status may list it.
    let unmoved = (vec!["file Private".to_owned()], Vec::<String>::new());
    let (paths, scopes, moves) = status(&mut old);
    assert!(paths.iter().all(|path| path == "file"), "{paths:?}");
    assert_eq!((scopes, moves), unmoved);
    let view = runtime
        .block_on(old.checkout_view("work", admission))
        .unwrap();
    let args = commit_args(home, 2);
    ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
    ok(home, &["i", "task", "create", "Third"]);
    std::fs::write(home.join("root").join("added"), "new\n").unwrap();
    let path = repo(home);
    ok(
        home,
        &[
            "v",
            "add",
            "--repository",
            path.to_str().unwrap(),
            "--checkout",
            "work",
            "--path",
            "added",
        ],
    );
    ok(
        home,
        &[
            "v",
            "scope",
            "--repository",
            path.to_str().unwrap(),
            "--checkout",
            "work",
            "--scope",
            "shared",
            "--path",
            "file",
        ],
    );
    assert_eq!(state(&mut old), (2, 3, 0, 1));
    // The snapshot sees neither the new path nor the new scope. The file on disk now
    // holds the bytes of the new check-in, so the snapshot shows its edit.
    let (paths, scopes, moves) = status(&mut old);
    assert_eq!((scopes, moves), unmoved);
    assert_eq!(paths, ["file"]);
    assert_eq!(
        runtime
            .block_on(old.checkout_view("work", admission))
            .unwrap(),
        view
    );
    drop(old);
    let mut new = runtime
        .block_on(LocalOwnerRepository::open_read_only(repo(home), admission))
        .unwrap();
    assert_eq!(state(&mut new), (3, 4, 1, 2));
    let (paths, scopes, moves) = status(&mut new);
    assert!(paths.contains(&"added".to_owned()), "{paths:?}");
    assert_eq!(
        (scopes, moves),
        (
            vec!["file Shared".to_owned()],
            vec!["file Private>Shared".to_owned()],
        )
    );
}

/// The tracking ceilings of the test owners.
/// # Returns
/// Ceilings that the fixture fits.
fn tracking() -> gossil::storage::TrackingLimits {
    gossil::storage::TrackingLimits {
        paths: 1024,
        path_bytes: 4096,
        components: 128,
        retained_bytes: 1 << 20,
        io_buffer_bytes: 65536,
    }
}

#[test]
/// A commit and a `task create` beside a read snapshot that another connection holds
/// pass without waiting. The snapshot still sees the old count of events, and a new
/// connection sees the new one.
/// # Panics
/// Panics if a writer fails, or the snapshot sees the commit.
fn a_writer_beside_a_held_read_snapshot_does_not_wait() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let reader = Holder::open(&repo(home));
    reader.execute("BEGIN");
    let before = reader.integer("SELECT count(*) FROM event");
    let args = commit_args(home, 2);
    ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
    ok(home, &["i", "task", "create", "Beside"]);
    assert_eq!(reader.integer("SELECT count(*) FROM event"), before);
    reader.execute("COMMIT");
    assert_eq!(reader.integer("SELECT count(*) FROM event"), before + 2);
}

/// Give the bytes of the repository file and the names of its side files.
/// # Arguments
/// * `home` - The fixture home.
/// # Returns
/// The bytes of the file, and the sorted names of the files beside it whose names
/// start with the name of the repository.
fn on_disk(home: &Path) -> (Vec<u8>, Vec<String>) {
    let mut names: Vec<String> = std::fs::read_dir(home)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("repo"))
        .collect();
    names.sort();
    (std::fs::read(repo(home)).unwrap(), names)
}

#[test]
/// No read command changes one byte of the repository file or leaves a side file,
/// and none changes the data version that another connection sees. A `task create`
/// then changes the data version, so the check can see a change.
/// # Panics
/// Panics if a read command changes the file, its side files or the data version.
fn read_commands_change_no_byte_and_no_data_version() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    let commands = reads(home, &ids);
    let before = on_disk(home);
    assert_eq!(before.1, ["repo"]);
    for (args, _) in &commands {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(home, &words);
        assert!(on_disk(home) == before, "{words:?} changed the repository");
    }
    let watcher = Holder::open(&repo(home));
    let version = watcher.integer("PRAGMA data_version");
    for (args, _) in &commands {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        ok(home, &words);
        assert_eq!(watcher.integer("PRAGMA data_version"), version, "{words:?}");
    }
    ok(home, &["i", "task", "create", "Later"]);
    assert_ne!(watcher.integer("PRAGMA data_version"), version);
}

#[test]
/// A read command reads a repository whose journal mode another tool set to DELETE,
/// and keeps that mode and every byte. A later write sets WAL again.
/// # Panics
/// Panics if a read command fails, changes the file or changes the mode.
fn a_read_command_keeps_a_rollback_journal_file_as_it_is() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    Holder::open(&repo(home)).execute("PRAGMA journal_mode=DELETE");
    let before = on_disk(home);
    for (args, expected) in reads(home, &ids) {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        assert!(ok(home, &words).contains(&expected), "{words:?}");
        assert!(on_disk(home) == before, "{words:?} changed the repository");
    }
    ok(home, &["i", "task", "create", "Later"]);
    let mut rows = Vec::new();
    let holder = Holder::open(&repo(home));
    holder.runtime.block_on(async {
        let mut found = holder
            .connection
            .query("PRAGMA journal_mode", ())
            .await
            .unwrap();
        while let Some(row) = found.next().await.unwrap() {
            rows.push(row.get_value(0).unwrap());
        }
    });
    assert_eq!(rows, [Value::Text("wal".into())]);
}

/// Find the pinned Fossil reference.
/// # Returns
/// The path in `GOSSIL_FOSSIL_REFERENCE`, or `.jlog/bin/fossil` of the checkout.
/// # Panics
/// Panics if neither exists, so an ignored run never passes without Fossil.
fn fossil() -> PathBuf {
    let path = std::env::var_os("GOSSIL_FOSSIL_REFERENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join(".jlog/bin/fossil"));
    assert!(path.exists(), "the pinned Fossil reference is absent");
    path
}

/// Run the pinned Fossil reference on the repository of a fixture.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments before the repository.
/// * `flag` - The option that names the repository, such as `-R`, or `None` when the
///   repository is the last argument.
/// # Returns
/// Standard output, after a successful run.
fn run_fossil(home: &Path, args: &[&str], flag: Option<&str>) -> String {
    let out = Command::new(fossil())
        .env("HOME", home)
        .current_dir(home)
        .args(args)
        .args(flag)
        .arg(repo(home))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fossil {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
#[ignore = "needs the pinned Fossil reference; run just read-lock-oracle"]
/// After the read commands, stock Fossil checks, lists and repacks the repository,
/// and every read command of gos passes on the repacked file. Fossil lists the
/// repository beside a held write lock, at its first open too, because `gos v init`
/// stores the `hash-policy` row that Fossil would otherwise write.
/// # Panics
/// Panics if Fossil refuses the repository, or gos refuses it after Fossil.
fn stock_fossil_reads_and_repacks_after_the_read_commands() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    for (args, _) in reads(home, &ids) {
        ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
    }
    // The first Fossil open finds the `hash-policy` row and writes nothing, so it
    // passes beside a held write lock.
    let holder = Holder::open(&repo(home));
    holder.execute("BEGIN IMMEDIATE");
    assert!(run_fossil(home, &["timeline"], Some("-R")).contains("check-in 1"));
    holder.execute("ROLLBACK");
    drop(holder);
    let integrity = run_fossil(home, &["test-integrity"], Some("-R"));
    assert!(integrity.contains("0 errors"), "{integrity}");
    run_fossil(home, &["repack"], None);
    let integrity = run_fossil(home, &["test-integrity"], Some("-R"));
    assert!(integrity.contains("0 errors"), "{integrity}");
    for (args, expected) in reads(home, &ids) {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        assert!(ok(home, &words).contains(&expected), "{words:?}");
    }
}

#[test]
/// In a repository that another tool set to the rollback journal, a read holds a
/// shared lock until it ends, and a write of Gossil waits for it. A `task create`
/// that starts while another connection holds a read transaction is still running
/// three seconds later, and passes once the read ends.
/// # Panics
/// Panics if the write ends before the read, or fails.
fn a_write_waits_for_a_read_in_a_rollback_journal_file() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let reader = Holder::open(&repo(home));
    reader.execute("PRAGMA journal_mode=DELETE");
    reader.execute("BEGIN");
    let before = reader.integer("SELECT count(*) FROM event");
    let args: Vec<String> = ["i", "task", "create", "Behind", "-d", "beside a read"]
        .map(String::from)
        .to_vec();
    let mut child = spawn(home, &args);
    std::thread::sleep(std::time::Duration::from_secs(3));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the write did not wait"
    );
    reader.execute("COMMIT");
    checked(child.wait_with_output().unwrap(), &["i", "task", "create"]);
    assert_eq!(reader.integer("SELECT count(*) FROM event"), before + 1);
}

#[test]
/// Each read command reads a repository file with no write bit, and again when its
/// folder also forbids the file of shared memory, which needs an immutable open. A
/// commit refuses the file and says that it is read-only.
/// # Panics
/// Panics if a read fails or the commit does not give the plain refusal.
fn read_commands_read_a_read_only_file() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ids = fixture(home);
    let commands = reads(home, &ids);
    let file = repo(home);
    let set = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set(&file, 0o444);
    // A user who writes any file, such as root, cannot run this check.
    if std::fs::OpenOptions::new().write(true).open(&file).is_ok() {
        set(&file, 0o644);
        return;
    }
    let all_read = |case: &str| {
        for (args, expected) in &commands {
            let words: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = ok(home, &words);
            assert!(out.contains(expected.as_str()), "{case} {words:?}: {out}");
        }
    };
    all_read("file 444");
    let args = commit_args(home, 2);
    let out = command(home, &args.iter().map(String::as_str).collect::<Vec<_>>())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(&format!(
            "the repository file {} is read-only, and this command writes to it",
            file.display()
        )),
        "{stderr}"
    );
    // The refused commit wrote a new content into the file; put the recorded one back.
    std::fs::write(home.join("root").join("file"), "content 1\n").unwrap();
    // The folder of the repository is the home, which also holds the checkout.
    set(home, 0o555);
    all_read("folder 555");
    set(home, 0o755);
    set(&file, 0o644);
    // The reads left no file beside the repository, so a commit writes again.
    assert_eq!(on_disk(home).1, ["repo"]);
    let args = commit_args(home, 2);
    ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
/// A read through a link to a read-only file finds the log beside the file that the
/// link names, as SQLite does, so it reads the check-ins that only the log holds.
/// # Panics
/// Panics if the read through the link misses a check-in of the log.
fn a_read_through_a_link_reads_the_log_of_its_target() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    // A plain connection stays open, so the commit leaves its frames in the log.
    let holder = Holder::open(&repo(home));
    holder.execute("PRAGMA wal_autocheckpoint=0");
    assert!(holder.integer("SELECT count(*) FROM event") > 0);
    let args = commit_args(home, 2);
    ok(home, &args.iter().map(String::as_str).collect::<Vec<_>>());
    // A copy of the file, its log and the index of its log, with no live connection.
    // A space in the folder must reach SQLite as `%20` in the URI of an immutable open.
    let copies = home.join("copies dir");
    std::fs::create_dir(&copies).unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let name = format!("repo{suffix}");
        std::fs::copy(home.join(&name), copies.join(&name)).unwrap();
    }
    drop(holder);
    assert!(std::fs::metadata(copies.join("repo-wal")).unwrap().len() > 0);
    let file = copies.join("repo");
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
    if std::fs::OpenOptions::new().write(true).open(&file).is_ok() {
        return;
    }
    let link = home.join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    for path in [&file, &link] {
        let out = ok(
            home,
            &["v", "verify", "--repository", path.to_str().unwrap()],
        );
        assert!(out.contains("verified: 2 check-ins"), "{path:?}: {out}");
    }
    // Without the index of the log, the read refuses and says how to move the log in.
    std::fs::remove_file(copies.join("repo-shm")).unwrap();
    let out = command(
        home,
        &["v", "verify", "--repository", link.to_str().unwrap()],
    )
    .output()
    .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("holds changes that are not yet in the file"),
        "{stderr}"
    );
    assert!(!copies.join("repo-shm").exists());
    // Without the log, the file alone is read immutable, through a path with a space,
    // and it holds the first check-in.
    std::fs::remove_file(copies.join("repo-wal")).unwrap();
    let out = ok(
        home,
        &["v", "verify", "--repository", link.to_str().unwrap()],
    );
    assert!(out.contains("verified: 1 check-ins"), "{out}");
}

#[test]
/// A read of a repository file with no write bit, by a program such as `sqlite3`, leaves
/// its log and the index of the log with no write bit. After the file alone is made
/// writable, a commit names each such side file and the fix, and changes nothing. After
/// the fix, the commit runs.
/// # Panics
/// Panics if the commit gives another refusal, or fails after the fix.
fn a_write_names_a_read_only_side_file() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    fixture(home);
    let file = repo(home);
    let side = |suffix: &str| {
        let mut name = file.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    // The side files of a read-only open of SQLite: an empty log, and an index of the
    // log, each with the mode of the file.
    std::fs::write(side("-wal"), b"").unwrap();
    std::fs::write(side("-shm"), vec![0_u8; 32768]).unwrap();
    for suffix in ["-wal", "-shm"] {
        std::fs::set_permissions(side(suffix), std::fs::Permissions::from_mode(0o444)).unwrap();
    }
    // A user who writes any file, such as root, cannot run this check.
    if std::fs::OpenOptions::new()
        .write(true)
        .open(side("-wal"))
        .is_ok()
    {
        return;
    }
    let before = std::fs::read(&file).unwrap();
    let args = commit_args(home, 2);
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = command(home, &words).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let (wal, shm) = (side("-wal"), side("-shm"));
    assert!(
        stderr.contains(&format!(
            "its side files {} and {} are read-only",
            wal.display(),
            shm.display()
        )),
        "{stderr}"
    );
    assert!(
        stderr.contains(&format!("chmod u+w {} {}", wal.display(), shm.display())),
        "{stderr}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), before);
    for suffix in ["-wal", "-shm"] {
        std::fs::set_permissions(side(suffix), std::fs::Permissions::from_mode(0o644)).unwrap();
    }
    ok(home, &words);
}
