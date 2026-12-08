//! Check explicit scope selection and private recording through fresh processes.
//!
//! ## Recommendations
//! Qualify both aliases with the shared locator and complete producer admission.
#[path = "support/closed_stdout.rs"]
mod closed_stdout;

use std::{
    path::Path,
    process::{Command, Output},
};
/// Keep command invocations independent of inherited Gest selection/preferences.
/// # Arguments
/// * `binary` - Product executable to invoke.
/// * `home` - Isolated fixture home and platform configuration directory.
/// # Returns
/// A command with inherited Gest environment values removed and fixture paths set.
fn command(binary: &str, home: &Path) -> Command {
    let mut value = Command::new(binary);
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|key| key.starts_with("GEST_")) {
            value.env_remove(key);
        }
    }
    value
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .env("XDG_DATA_HOME", home);
    value
}
/// Invoke one fresh process with explicit repository and registration selections.
/// # Arguments
/// * `binary` - Product executable to invoke.
/// * `home` - Isolated fixture home and configuration directory.
/// * `root` - Invocation directory inside the registered checkout.
/// * `repo` - Explicit repository database filename.
/// * `verb` - Checkout operation within the `v` group.
/// * `flags` - Additional explicit options for that operation.
/// # Returns
/// Exit status and captured standard output and error from the fresh process.
/// # Panics
/// Panics if the fixture process cannot be started or its output cannot be collected.
fn invoke(
    binary: &str,
    home: &Path,
    root: &Path,
    repo: &Path,
    verb: &str,
    flags: &[&str],
) -> Output {
    command(binary, home)
        .current_dir(root)
        .args(["v", verb, "--repository"])
        .arg(repo)
        .args(["--checkout", "work"])
        .args(flags)
        .output()
        .unwrap()
}
/// Capture every persisted table row using exact provider value debug encodings, without
/// the racy stamp.
/// # Arguments
/// * `path` - Existing fixture database filename.
/// # Returns
/// Ordered table rows with scalar types and byte encodings preserved.
/// # Panics
/// Panics when fixture SQL cannot enumerate the complete database.
async fn snapshot(path: &Path) -> Vec<String> {
    let database = libsql::Builder::new_local(path).build().await.unwrap();
    let connection = database.connect().unwrap();
    let mut catalog = connection
        .query(
            "SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name",
            (),
        )
        .await
        .unwrap();
    let mut names = Vec::new();
    while let Some(row) = catalog.next().await.unwrap() {
        names.push(row.get::<String>(0).unwrap());
    }
    let mut result = Vec::new();
    for name in names {
        let escaped = name.replace('"', "\"\"");
        let mut columns = connection
            .query(&format!("PRAGMA table_info(\"{escaped}\")"), ())
            .await
            .unwrap();
        let mut projections = Vec::new();
        while let Some(column) = columns.next().await.unwrap() {
            let column = column.get::<String>(1).unwrap().replace('"', "\"\"");
            projections.push(format!(
                "typeof(\"{column}\"),hex(CAST(\"{column}\" AS BLOB))"
            ));
        }
        // A commit with no change may move the racy stamp, the second at which it began.
        let filter = if name == "g_vvar" {
            " WHERE name<>'racy-stamp'"
        } else {
            ""
        };
        let mut rows = connection
            .query(
                &format!(
                    "SELECT {} FROM \"{escaped}\"{filter}",
                    projections.join(",")
                ),
                (),
            )
            .await
            .unwrap();
        let mut records = Vec::new();
        while let Some(row) = rows.next().await.unwrap() {
            let values: Vec<_> = (0..row.column_count())
                .map(|index| format!("{:?}", row.get_value(index).unwrap()))
                .collect();
            records.push(format!("{name}:{values:?}"));
        }
        records.sort();
        result.extend(records);
    }
    result
}
/// Capture complete safe raw database state from a synchronous process control.
/// # Arguments
/// * `path` - Existing fixture database filename.
/// # Returns
/// Deterministically ordered all-table scalar types and byte encodings.
/// # Panics
/// Panics if fixture SQL or runtime construction fails.
fn state(path: &Path) -> Vec<String> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(snapshot(path))
}
/// Read the recorded checkout head independently of the command's printed receipt.
/// # Arguments
/// * `path` - Existing fixture repository with one recorded checkout named work.
/// # Returns
/// The exact persisted private manifest name.
/// # Panics
/// Panics on fixture SQL failure, a missing head or unexpected result cardinality.
fn recorded_head(path: &Path) -> String {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT combined_head FROM g_checkout WHERE checkout_id='work'",
                    (),
                )
                .await
                .unwrap();
            let head = rows
                .next()
                .await
                .unwrap()
                .unwrap()
                .get::<String>(0)
                .unwrap();
            assert!(rows.next().await.unwrap().is_none());
            head
        })
}
/// Check the current check-in's persisted metadata independently of CLI output.
/// # Arguments
/// * `path` - Existing fixture database with a recorded checkout named work.
/// * `actor` - Literal expected actor passed to the CLI.
/// * `comment` - Literal expected comment passed to the CLI.
/// * `date` - Literal expected date whose native SQL value must be stored.
/// # Panics
/// Panics if fixture SQL fails, metadata differs or the current event is not unique.
fn assert_recorded_metadata(path: &Path, actor: &str, comment: &str, date: &str) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT event.user, event.comment, event.mtime=julianday(?1) \
                     FROM g_checkout JOIN blob ON blob.uuid=g_checkout.combined_head \
                     JOIN event ON event.objid=blob.rid \
                     WHERE g_checkout.checkout_id='work' AND event.type='ci'",
                    libsql::params![date],
                )
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            assert_eq!(row.get::<String>(0).unwrap(), actor);
            assert_eq!(row.get::<String>(1).unwrap(), comment);
            assert_eq!(
                row.get::<i64>(2).unwrap(),
                1,
                "stored date differs from {date}"
            );
            assert!(rows.next().await.unwrap().is_none());
        });
}
/// Supply complete explicit recording metadata with a deterministic future date.
/// # Returns
/// Private all-tracked recording flags independent of the invocation clock.
fn commit_flags() -> [&'static str; 10] {
    [
        "--scope",
        "private",
        "--all-tracked",
        "--user",
        "CLI Owner",
        "--comment",
        "private child",
        "--date-override",
        "2099-01-01T00:00:01",
        "--allow-future",
    ]
}
#[test]
/// Record edits through both aliases, preserve commits after output failure, and reject mixed scopes.
/// # Panics
/// Panics if either alias infers scope, loses durable state or changes working files.
fn fresh_process_scope_and_private_recording_lifecycle() {
    for binary in [env!("CARGO_BIN_EXE_gos"), env!("CARGO_BIN_EXE_gossil")] {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join("root");
        std::fs::create_dir(&root).unwrap();
        let repo = home.join("repo");
        let init = command(binary, home)
            .args(["v", "init"])
            .arg(&repo)
            .output()
            .unwrap();
        assert!(
            init.status.success(),
            "{}",
            String::from_utf8_lossy(&init.stderr)
        );
        let open = invoke(
            binary,
            home,
            &root,
            &repo,
            "open",
            &["--root", root.to_str().unwrap()],
        );
        assert!(
            open.status.success(),
            "{}",
            String::from_utf8_lossy(&open.stderr)
        );
        let locator = root.join(".gossil/checkout.json");
        let marker = std::fs::read(&locator).unwrap();
        std::fs::write(root.join("first"), b"live original").unwrap();
        let before = state(&repo);
        assert!(
            !invoke(
                binary,
                home,
                &root,
                &repo,
                "scope",
                &["--scope", "private", "--path", "first"]
            )
            .status
            .success()
        );
        assert_eq!(state(&repo), before);
        assert!(
            invoke(binary, home, &root, &repo, "add", &["--path", "first"])
                .status
                .success()
        );
        let unselected = state(&repo);
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &commit_flags())
                .status
                .success()
        );
        assert_eq!(state(&repo), unselected);
        let scope = invoke(
            binary,
            home,
            &root,
            &repo,
            "scope",
            &["--scope", "private", "--path", "first"],
        );
        assert!(
            scope.status.success(),
            "{}",
            String::from_utf8_lossy(&scope.stderr)
        );
        assert_eq!(scope.stdout, b"Selected scopes: 1\n");
        let selected = state(&repo);
        assert!(
            invoke(
                binary,
                home,
                &root,
                &repo,
                "scope",
                &["--scope", "private", "--path", "first"]
            )
            .status
            .success()
        );
        assert_eq!(state(&repo), selected);
        let result = invoke(binary, home, &root, &repo, "commit", &commit_flags());
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let first_head = recorded_head(&repo);
        assert_recorded_metadata(&repo, "CLI Owner", "private child", "2099-01-01T00:00:01");
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            format!("Recorded private check-in: {first_head}\n")
        );
        let recorded = state(&repo);
        assert_ne!(recorded, selected);
        let status = invoke(binary, home, &root, &repo, "status", &[]);
        assert!(status.status.success());
        assert_eq!(
            String::from_utf8(status.stdout).unwrap(),
            "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\nR\tprivate\t\"first\"\n"
        );
        let mut noop_flags = commit_flags();
        noop_flags[8] = "2099-01-01T00:00:02";
        let noop = invoke(binary, home, &root, &repo, "commit", &noop_flags);
        assert_eq!(noop.status.code(), Some(1), "{noop:?}");
        assert!(noop.stdout.is_empty());
        assert_eq!(String::from_utf8_lossy(&noop.stderr), NO_CHANGE);
        assert_eq!(state(&repo), recorded);
        std::fs::write(root.join("first"), b"edited without re-add").unwrap();
        let mut repeated_flags = commit_flags();
        repeated_flags[4] = "Second Owner";
        repeated_flags[6] = "updated private child";
        repeated_flags[8] = "2099-01-01T12:00:00";
        use std::process::Stdio;
        let failed = closed_stdout::configure(command(binary, home))
            .current_dir(&root)
            .args(["v", "commit", "--repository"])
            .arg(&repo)
            .args(["--checkout", "work"])
            .args(repeated_flags)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
            .wait_with_output()
            .unwrap();
        assert_eq!(failed.status.code(), Some(1));
        let diagnostic = String::from_utf8_lossy(&failed.stderr);
        assert!(
            diagnostic.contains("Broken pipe") || diagnostic.contains("broken pipe"),
            "{diagnostic}"
        );
        let repeated = state(&repo);
        assert_ne!(repeated, recorded);
        assert_ne!(recorded_head(&repo), first_head);
        assert_recorded_metadata(
            &repo,
            "Second Owner",
            "updated private child",
            "2099-01-01T12:00:00",
        );
        for table in ["plink:", "event:", "mlink:"] {
            assert_eq!(
                repeated.iter().filter(|row| row.starts_with(table)).count(),
                3,
                "{table}"
            );
        }
        assert!(
            invoke(binary, home, &root, &repo, "open", &[])
                .status
                .success()
        );
        assert_eq!(state(&repo), repeated);
        let mut repeated_noop = commit_flags();
        repeated_noop[8] = "2099-01-02T00:00:00";
        let nochange = invoke(binary, home, &root, &repo, "commit", &repeated_noop);
        assert_eq!(nochange.status.code(), Some(1), "{nochange:?}");
        assert_eq!(String::from_utf8_lossy(&nochange.stderr), NO_CHANGE);
        assert_eq!(state(&repo), repeated);
        assert_eq!(
            std::fs::read(root.join("first")).unwrap(),
            b"edited without re-add"
        );
        std::fs::write(root.join("second"), b"new unselected").unwrap();
        assert!(
            invoke(binary, home, &root, &repo, "add", &["--path", "second"])
                .status
                .success()
        );
        let status = invoke(binary, home, &root, &repo, "status", &[]);
        assert!(status.status.success());
        assert_eq!(
            String::from_utf8(status.stdout).unwrap(),
            "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\nR\tprivate\t\"first\"\nA\tunselected\t\"second\"\n"
        );
        let added = state(&repo);
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &noop_flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), added);
        assert!(
            invoke(
                binary,
                home,
                &root,
                &repo,
                "scope",
                &["--scope", "shared", "--path", "second"]
            )
            .status
            .success()
        );
        let mixed = state(&repo);
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &noop_flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), mixed);
        // A named file, a pending addition too, changes its stored scope.
        assert!(
            invoke(
                binary,
                home,
                &root,
                &repo,
                "scope",
                &["--scope", "private", "--path", "second"]
            )
            .status
            .success()
        );
        let status = invoke(binary, home, &root, &repo, "status", &[]);
        assert_eq!(
            String::from_utf8(status.stdout).unwrap(),
            "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\nR\tprivate\t\"first\"\nA\tprivate\t\"second\"\n"
        );
        let mixed = state(&repo);
        assert!(
            invoke(binary, home, &root, &repo, "open", &[])
                .status
                .success()
        );
        assert_eq!(state(&repo), mixed);
        assert_eq!(
            std::fs::read(root.join("first")).unwrap(),
            b"edited without re-add"
        );
        assert_eq!(
            std::fs::read(root.join("second")).unwrap(),
            b"new unselected"
        );
        assert_eq!(std::fs::read(&locator).unwrap(), marker);
        // Existing exact selection still requires the complete locator binding.
        std::fs::remove_file(&locator).unwrap();
        let expected = state(&repo);
        assert!(
            !invoke(
                binary,
                home,
                &root,
                &repo,
                "scope",
                &["--scope", "private", "--path", "first"]
            )
            .status
            .success()
        );
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &noop_flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), expected);
    }
}
#[test]
/// Reject incomplete grammar and private recording of shared scopes without writes.
/// # Panics
/// Panics if malformed selectors or metadata mutate durable state.
fn explicit_grammar_and_shared_recording_refuse_without_writes() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    assert!(
        command(binary, home)
            .args(["v", "init"])
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        invoke(
            binary,
            home,
            &root,
            &repo,
            "open",
            &["--root", root.to_str().unwrap()]
        )
        .status
        .success()
    );
    let expected = state(&repo);
    for flags in [
        vec![],
        vec!["--path", "first"],
        vec!["--scope", "private"],
        vec!["--scope", "automatic", "--path", "first"],
        vec![
            "--scope",
            "private",
            "--path",
            "first",
            "--checkout",
            "other",
        ],
        vec!["--scope", "private", "--path", "first", "--all-tracked"],
    ] {
        assert!(
            !invoke(binary, home, &root, &repo, "scope", &flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), expected);
    }
    let complete = commit_flags();
    for remove in [0usize, 2, 3, 5, 7] {
        let mut flags = complete.to_vec();
        let count = if remove == 2 { 1 } else { 2 };
        flags.drain(remove..remove + count);
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), expected);
    }
    for suffix in [
        vec!["--path", "first"],
        vec!["--scope", "private"],
        vec!["--all-tracked"],
        vec!["--user", "Other"],
        vec!["--force"],
        vec!["--date-override", "2099-01-01T00:00:02"],
    ] {
        let mut flags = complete.to_vec();
        flags.extend(suffix);
        assert!(
            !invoke(binary, home, &root, &repo, "commit", &flags)
                .status
                .success()
        );
        assert_eq!(state(&repo), expected);
    }
    let mut shared = complete;
    shared[1] = "shared";
    assert!(
        !invoke(binary, home, &root, &repo, "commit", &shared)
            .status
            .success()
    );
    assert_eq!(state(&repo), expected);
    std::fs::write(root.join("shared-note"), b"keep shared bytes").unwrap();
    assert!(
        invoke(
            binary,
            home,
            &root,
            &repo,
            "add",
            &["--path", "shared-note"]
        )
        .status
        .success()
    );
    assert!(
        invoke(
            binary,
            home,
            &root,
            &repo,
            "scope",
            &["--scope", "shared", "--path", "shared-note"]
        )
        .status
        .success()
    );
    let shared_state = state(&repo);
    let status = invoke(binary, home, &root, &repo, "status", &[]);
    assert!(status.status.success());
    assert_eq!(
        String::from_utf8(status.stdout).unwrap(),
        "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\nA\tshared\t\"shared-note\"\n"
    );
    // A private commit records the private files only, so a new shared file stays a
    // pending addition and the commit has nothing to record.
    let private = invoke(binary, home, &root, &repo, "commit", &complete);
    assert_eq!(private.status.code(), Some(1), "{private:?}");
    assert_eq!(
        String::from_utf8_lossy(&private.stderr),
        "No private changes: 1 shared file is edited, which only a shared commit records; record it with gos v commit --scope shared, which publishes it\n"
    );
    assert_eq!(state(&repo), shared_state);
    // `.` does not change the stored scope; the named file does.
    let refused = invoke(
        binary,
        home,
        &root,
        &repo,
        "scope",
        &["--scope", "private", "--path", "."],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("scope selection is immutable"));
    assert_eq!(state(&repo), shared_state);
    let moved = invoke(
        binary,
        home,
        &root,
        &repo,
        "scope",
        &["--scope", "private", "--path", "shared-note"],
    );
    assert!(moved.status.success());
    assert_ne!(state(&repo), shared_state);
    assert_eq!(
        std::fs::read(root.join("shared-note")).unwrap(),
        b"keep shared bytes"
    );
}

/// Say whether the repository stores the given file content.
/// # Arguments
/// * `path` - Existing fixture repository.
/// * `bytes` - The content.
/// # Returns
/// Whether a `blob` row holds the SHA3-256 name of the content.
/// # Panics
/// Panics on fixture SQL failure.
fn stores(path: &Path, bytes: &[u8]) -> bool {
    let name = gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap());
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT count(*) FROM blob WHERE uuid=?1",
                    libsql::params![name],
                )
                .await
                .unwrap();
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap() == 1
        })
}

/// Set the modification time of a fixture file, as `touch -d` does.
/// # Arguments
/// * `path` - The file.
/// * `time` - The new time.
/// # Panics
/// Panics if the time cannot be set.
fn set_mtime(path: &Path, time: std::time::SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

#[test]
/// Commit follows Fossil's rule of size and time, with Git's guard for a racy file.
///
/// A `touch` alone records nothing. An edit of the same size with a new time is
/// recorded. An edit of the same size whose time is set back to the recorded one is not
/// seen, as in Fossil, until `--hash`. A file whose recorded time is not two seconds
/// before its commit is read again: here its time lies in the future, so the test
/// does not depend on the speed of the commit. A change of mode alone is recorded
/// without a read. Every state passes `verify` and a fresh open.
/// # Panics
/// Panics if a commit misses a change that the rule must find, or records one that it
/// must skip.
fn commit_skips_files_by_size_and_time() {
    use std::{os::unix::fs::PermissionsExt, time::Duration, time::SystemTime};
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    assert!(
        command(binary, home)
            .args(["v", "init"])
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    let open = invoke(
        binary,
        home,
        &root,
        &repo,
        "open",
        &["--root", root.to_str().unwrap()],
    );
    assert!(open.status.success());
    let old = SystemTime::now() - Duration::from_secs(100);
    for (name, bytes) in [("same", b"0123456789"), ("other", b"abcdefghij")] {
        std::fs::write(root.join(name), bytes).unwrap();
        set_mtime(&root.join(name), old);
    }
    for (verb, extra) in [("add", &[][..]), ("scope", &["--scope", "private"][..])] {
        let mut flags = extra.to_vec();
        flags.extend(["--path", "same", "--path", "other"]);
        assert!(
            invoke(binary, home, &root, &repo, verb, &flags)
                .status
                .success()
        );
    }
    let mut day = 0;
    let mut commit = |extra: &[&str]| {
        day += 1;
        let date = format!("2099-01-{day:02}T00:00:00");
        let mut flags = commit_flags().to_vec();
        flags[8] = &date;
        flags.extend(extra);
        let output = invoke(binary, home, &root, &repo, "commit", &flags);
        committed(output)
    };
    let verify = || {
        let output = command(binary, home)
            .args(["v", "verify", "--repository"])
            .arg(&repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            invoke(binary, home, &root, &repo, "open", &[])
                .status
                .success()
        );
    };
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    verify();
    // A touch alone: the time differs, the file is hashed and found equal.
    set_mtime(&root.join("same"), old + Duration::from_secs(30));
    assert_eq!(commit(&[]), NO_CHANGE);
    // An edit of the same size with a new time is hashed and recorded.
    std::fs::write(root.join("same"), b"9876543210").unwrap();
    set_mtime(&root.join("same"), old + Duration::from_secs(40));
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    assert!(stores(&repo, b"9876543210"));
    verify();
    // An edit of the same size whose time is set back keeps the size and the time, but
    // the write gives it a new change time, so it is read and recorded. Fossil misses
    // it until --hash; Gossil follows Git's rule here.
    std::fs::write(root.join("other"), b"ABCDEFGHIJ").unwrap();
    set_mtime(&root.join("other"), old);
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    assert!(stores(&repo, b"ABCDEFGHIJ"));
    verify();
    // `--hash` reads every file, and a file with equal bytes is no change.
    assert_eq!(commit(&["--hash"]), NO_CHANGE);
    verify();
    // The racy file: its recorded time is not two seconds before its commit. An edit
    // of the same size that keeps that time is still found at the next commit.
    let future = SystemTime::now() + Duration::from_secs(3600);
    std::fs::write(root.join("same"), b"racy edit").unwrap();
    set_mtime(&root.join("same"), future);
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    std::fs::write(root.join("same"), b"racy EDIT").unwrap();
    set_mtime(&root.join("same"), future);
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    assert!(stores(&repo, b"racy EDIT"));
    verify();
    // A change of mode alone keeps the size and time of the file, and is recorded.
    std::fs::set_permissions(root.join("other"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(commit(&[]).starts_with("Recorded private check-in: "));
    verify();
    assert_eq!(std::fs::read(root.join("other")).unwrap(), b"ABCDEFGHIJ");
    // `--hash` is a commit flag, once.
    let expected = state(&repo);
    for flags in [
        ["--hash", "--hash"].as_slice(),
        ["--hash", "--scope", "private", "--path", "same"].as_slice(),
    ] {
        let verb = if flags.len() == 2 { "commit" } else { "scope" };
        let mut all = if verb == "commit" {
            commit_flags().to_vec()
        } else {
            Vec::new()
        };
        all.extend(flags);
        assert!(
            !invoke(binary, home, &root, &repo, verb, &all)
                .status
                .success()
        );
        assert_eq!(state(&repo), expected);
    }
}

/// Print the status of the checkout `work`, and require exit 0.
/// # Arguments
/// * `binary` - The executable.
/// * `home` - The fixture home.
/// * `root` - The checkout root.
/// * `repo` - The repository.
/// # Returns
/// The standard output.
/// # Panics
/// Panics if status fails.
fn status_of(binary: &str, home: &Path, root: &Path, repo: &Path) -> String {
    let output = invoke(binary, home, root, repo, "status", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Put a file of the same size in place of a tracked file with `rename`, as `mv` does,
/// and give it the time of the file that it replaces.
/// # Arguments
/// * `root` - The checkout root.
/// * `name` - The tracked path.
/// * `bytes` - The new content, of the size of the old one.
/// # Panics
/// Panics on a file system failure or a size that differs.
fn rename_into_place(root: &Path, name: &str, bytes: &[u8]) {
    let target = root.join(name);
    let old = std::fs::metadata(&target).unwrap();
    assert_eq!(old.len(), bytes.len() as u64);
    let staged = root.join(".staged");
    std::fs::write(&staged, bytes).unwrap();
    set_mtime(&staged, old.modified().unwrap());
    std::fs::rename(&staged, &target).unwrap();
    let new = std::fs::metadata(&target).unwrap();
    assert_eq!(
        (new.len(), new.modified().unwrap()),
        (old.len(), old.modified().unwrap())
    );
}

#[test]
/// A file of the same size and time that `mv` puts in place of a tracked file shows as
/// edited without `--hash`, after a recorded commit and after a commit with no change,
/// and the next commit records it. The rename gives the path another inode and a new
/// change time, which the checkout record holds since catalog 7.
/// # Panics
/// Panics if status or commit trusts the replaced file.
fn a_file_renamed_into_place_is_edited_without_hash() {
    use std::time::{Duration, SystemTime};
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    assert!(
        command(binary, home)
            .args(["v", "init"])
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    let open = invoke(
        binary,
        home,
        &root,
        &repo,
        "open",
        &["--root", root.to_str().unwrap()],
    );
    assert!(open.status.success());
    let old = SystemTime::now() - Duration::from_secs(100);
    std::fs::write(root.join("a"), b"0123456789").unwrap();
    set_mtime(&root.join("a"), old);
    for (verb, flags) in [
        ("add", &["--path", "a"][..]),
        ("scope", &["--scope", "private", "--path", "a"][..]),
    ] {
        assert!(
            invoke(binary, home, &root, &repo, verb, flags)
                .status
                .success()
        );
    }
    let mut day = 0;
    let mut commit = || {
        day += 1;
        let date = format!("2099-01-{day:02}T00:00:00");
        let mut flags = commit_flags().to_vec();
        flags[8] = &date;
        let output = invoke(binary, home, &root, &repo, "commit", &flags);
        committed(output)
    };
    assert!(commit().starts_with("Recorded private check-in: "));
    assert_eq!(
        status_of(binary, home, &root, &repo).lines().nth(1),
        Some("R\tprivate\t\"a\"")
    );
    // After a recorded commit.
    rename_into_place(&root, "a", b"abcdefghij");
    assert_eq!(
        status_of(binary, home, &root, &repo).lines().nth(1),
        Some("E\tprivate\t\"a\"")
    );
    assert!(commit().starts_with("Recorded private check-in: "));
    assert!(stores(&repo, b"abcdefghij"));
    assert_eq!(
        status_of(binary, home, &root, &repo).lines().nth(1),
        Some("R\tprivate\t\"a\"")
    );
    // After a commit with no change, which stores the new time of a touched file.
    set_mtime(&root.join("a"), old + Duration::from_secs(10));
    assert_eq!(commit(), NO_CHANGE);
    rename_into_place(&root, "a", b"ABCDEFGHIJ");
    assert_eq!(
        status_of(binary, home, &root, &repo).lines().nth(1),
        Some("E\tprivate\t\"a\"")
    );
    assert!(commit().starts_with("Recorded private check-in: "));
    assert!(stores(&repo, b"ABCDEFGHIJ"));
    let verify = command(binary, home)
        .args(["v", "verify", "--repository"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(
        verify.status.success(),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
}

/// Read the time, inode and change time that the checkout record of `a` holds.
/// # Arguments
/// * `path` - Existing fixture repository.
/// # Returns
/// The three values of the row.
/// # Panics
/// Panics on fixture SQL failure or a missing row.
fn record_of_a(path: &Path) -> (i64, Option<i64>, Option<i64>) {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT mtime,inode,ctime FROM g_vfile WHERE checkout_id='work' AND pathname='a'",
                    (),
                )
                .await
                .unwrap();
            let row = rows.next().await.unwrap().unwrap();
            (
                row.get::<i64>(0).unwrap(),
                row.get::<Option<i64>>(1).unwrap(),
                row.get::<Option<i64>>(2).unwrap(),
            )
        })
}

#[test]
/// A file whose bytes did not change is not edited, though a `chmod`, a `touch` back
/// to its time or a rename into place gives it another change time or inode. Status
/// reads and hashes such a file, as it reads a racy one, and a commit with no change
/// then stores its new inode and change time.
/// # Panics
/// Panics if status lists the file as edited, a commit records it, or the record
/// keeps the old identity.
fn a_file_with_the_same_bytes_is_not_edited() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::time::{Duration, SystemTime};
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    assert!(
        command(binary, home)
            .args(["v", "init"])
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    let root_text = root.to_str().unwrap();
    assert!(
        invoke(binary, home, &root, &repo, "open", &["--root", root_text])
            .status
            .success()
    );
    let old = SystemTime::now() - Duration::from_secs(100);
    std::fs::write(root.join("a"), b"0123456789").unwrap();
    set_mtime(&root.join("a"), old);
    for (verb, flags) in [
        ("add", &["--path", "a"][..]),
        ("scope", &["--scope", "private", "--path", "a"][..]),
    ] {
        assert!(
            invoke(binary, home, &root, &repo, verb, flags)
                .status
                .success()
        );
    }
    let commit = || {
        let output = invoke(binary, home, &root, &repo, "commit", &commit_flags());
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(commit().starts_with("Recorded private check-in: "));
    let file = root.join("a");
    let changes: [&dyn Fn(); 3] = [
        &|| {
            let mut mode = std::fs::metadata(&file).unwrap().permissions();
            mode.set_mode(mode.mode() ^ 0o020);
            std::fs::set_permissions(&file, mode).unwrap();
        },
        &|| set_mtime(&file, old),
        &|| rename_into_place(&root, "a", b"0123456789"),
    ];
    for (step, change) in changes.into_iter().enumerate() {
        let date = format!("2099-01-02T00:00:{step:02}");
        let before = record_of_a(&repo);
        change();
        let meta = std::fs::metadata(&file).unwrap();
        let now = (
            meta.mtime(),
            Some(meta.ino() as i64),
            Some(meta.ctime() * 1_000_000_000 + meta.ctime_nsec()),
        );
        assert_ne!(before, now);
        assert_eq!(
            status_of(binary, home, &root, &repo).lines().nth(1),
            Some("R\tprivate\t\"a\"")
        );
        let mut flags = commit_flags().to_vec();
        flags[8] = &date;
        let output = invoke(binary, home, &root, &repo, "commit", &flags);
        assert_eq!(output.status.code(), Some(1), "{step}");
        assert_eq!(String::from_utf8_lossy(&output.stderr), NO_CHANGE, "{step}");
        assert_eq!(record_of_a(&repo), now, "{step}");
    }
}

/// Read the pending version of the checkout `work`.
/// # Arguments
/// * `path` - Existing fixture repository.
/// # Returns
/// The stored `pending_version`.
/// # Panics
/// Panics on fixture SQL failure or a missing checkout.
fn pending_version(path: &Path) -> i64 {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT pending_version FROM g_checkout WHERE checkout_id='work'",
                    (),
                )
                .await
                .unwrap();
            rows.next().await.unwrap().unwrap().get::<i64>(0).unwrap()
        })
}

#[test]
/// A directory selects every tracked path below it, `.` selects every tracked path,
/// and each refusal changes nothing.
/// # Panics
/// Panics if a directory selects the wrong paths, changes a stored scope, or a
/// refused command leaves a trace.
fn scope_of_a_directory_selects_the_tracked_paths_below_it() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    let init = command(binary, home)
        .args(["v", "init"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(init.status.success());
    let run = |verb: &str, flags: &[&str]| invoke(binary, home, &root, &repo, verb, flags);
    assert!(
        run("open", &["--root", root.to_str().unwrap()])
            .status
            .success()
    );
    let refused = |flags: &[&str], message: &str| {
        let before = state(&repo);
        let output = run("scope", flags);
        assert!(!output.status.success(), "{flags:?} passed");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(stderr.contains(message), "{flags:?}: {stderr}");
        assert_eq!(state(&repo), before, "{flags:?} changed the repository");
    };
    // A checkout that tracks nothing has nothing below the root.
    refused(
        &["--scope", "private", "--path", "."],
        "scope path is not tracked: no tracked path is \".\" or lies below it",
    );
    for (file, bytes) in [
        ("a.txt", "a"),
        ("src/x.rs", "x"),
        ("src/sub/y.rs", "y"),
        ("srcfoo/z.rs", "z"),
        ("docs/.hidden", "h"),
        ("untracked/u.txt", "u"),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let add = run(
        "add",
        &[
            "--path",
            "a.txt",
            "--path",
            "src",
            "--path",
            "srcfoo",
            "--path",
            "docs/.hidden",
        ],
    );
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );
    let status = |rows: &[(&str, &str, &str)]| {
        let output = run("status", &[]);
        assert!(output.status.success());
        let mut expected = String::from(
            "Tracked paths (A: pending addition, R: recorded, E: edited, D: pending removal, !: missing):\n",
        );
        for (state, scope, path) in rows {
            expected.push_str(&format!("{state}\t{scope}\t{path:?}\n"));
        }
        assert_eq!(String::from_utf8(output.stdout).unwrap(), expected);
    };
    let pending = pending_version(&repo);
    let scope = run("scope", &["--scope", "private", "--path", "src"]);
    assert!(
        scope.status.success(),
        "{}",
        String::from_utf8_lossy(&scope.stderr)
    );
    assert_eq!(scope.stdout, b"Selected scopes: 2\n");
    assert_eq!(pending_version(&repo), pending + 1);
    // `srcfoo` shares the prefix `src` but lies outside the directory `src`.
    status(&[
        ("A", "unselected", "a.txt"),
        ("A", "unselected", "docs/.hidden"),
        ("A", "private", "src/sub/y.rs"),
        ("A", "private", "src/x.rs"),
        ("A", "unselected", "srcfoo/z.rs"),
    ]);
    // A repeat is a checked no-op that keeps the pending version.
    let before = state(&repo);
    let again = run("scope", &["--scope", "private", "--path", "src"]);
    assert!(again.status.success());
    assert_eq!(again.stdout, b"Selected scopes: 2\n");
    assert_eq!(state(&repo), before);
    // A directory on disk that holds no tracked path, a missing name, another case, a
    // final slash and an overlap are refused.
    for (flags, message) in [
        (
            vec!["--path", "untracked"],
            "no tracked path is \"untracked\" or lies below it",
        ),
        (
            vec!["--path", "nothere"],
            "no tracked path is \"nothere\" or lies below it",
        ),
        (
            vec!["--path", "SRC"],
            "no tracked path is \"SRC\" or lies below it",
        ),
        (vec!["--path", "src/"], "invalid tracking path"),
        (
            vec!["--path", "src", "--path", "src/x.rs"],
            "duplicate or aliased scope path: \"src/x.rs\" is selected twice",
        ),
        (
            vec!["--path", ".", "--path", "a.txt"],
            "duplicate or aliased scope path: \"a.txt\" is selected twice",
        ),
        (
            vec!["--path", "a.txt", "--path", "nothere"],
            "no tracked path is \"nothere\" or lies below it",
        ),
    ] {
        let mut args = vec!["--scope", "private"];
        args.extend(flags);
        refused(&args, message);
    }
    // One stored scope that differs refuses the whole command, and names the first such
    // path in path order. No unselected path takes the shared scope.
    refused(
        &["--scope", "shared", "--path", "."],
        "scope selection is immutable: \"src/sub/y.rs\" already has the private scope",
    );
    refused(
        &["--scope", "shared", "--path", "src"],
        "scope selection is immutable: \"src/sub/y.rs\" already has the private scope",
    );
    // Across requests too, the refusal names the first path in path order, and not
    // the first path that the command names.
    refused(
        &[
            "--scope", "shared", "--path", "src/x.rs", "--path", "src/sub",
        ],
        "scope selection is immutable: \"src/sub/y.rs\" already has the private scope",
    );
    let shared = run("scope", &["--scope", "shared", "--path", "srcfoo"]);
    assert!(shared.status.success());
    refused(
        &["--scope", "private", "--path", "."],
        "scope selection is immutable: \"srcfoo/z.rs\" already has the shared scope",
    );
    status(&[
        ("A", "unselected", "a.txt"),
        ("A", "unselected", "docs/.hidden"),
        ("A", "private", "src/sub/y.rs"),
        ("A", "private", "src/x.rs"),
        ("A", "shared", "srcfoo/z.rs"),
    ]);
    // Without the shared path, `.` selects every tracked path, the dot file that the
    // add named included, and advances the pending version once.
    assert!(run("rm", &["--path", "srcfoo/z.rs"]).status.success());
    let pending = pending_version(&repo);
    let all = run("scope", &["--scope", "private", "--path", "."]);
    assert!(
        all.status.success(),
        "{}",
        String::from_utf8_lossy(&all.stderr)
    );
    assert_eq!(all.stdout, b"Selected scopes: 4\n");
    assert_eq!(pending_version(&repo), pending + 1);
    let recorded = run("commit", &commit_flags());
    assert!(
        recorded.status.success(),
        "{}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    // A path that `rm` marked is a row of the checkout, so `.` selects it too.
    assert!(run("rm", &["--path", "a.txt"]).status.success());
    std::fs::write(root.join("src/new.rs"), b"n").unwrap();
    assert!(run("add", &["--path", "src"]).status.success());
    let next = run("scope", &["--scope", "private", "--path", "."]);
    assert!(
        next.status.success(),
        "{}",
        String::from_utf8_lossy(&next.stderr)
    );
    assert_eq!(next.stdout, b"Selected scopes: 5\n");
    status(&[
        ("D", "private", "a.txt"),
        ("R", "private", "docs/.hidden"),
        ("A", "private", "src/new.rs"),
        ("R", "private", "src/sub/y.rs"),
        ("R", "private", "src/x.rs"),
    ]);
    // The other executable name takes the same directory form.
    let other = invoke(
        env!("CARGO_BIN_EXE_gossil"),
        home,
        &root,
        &repo,
        "scope",
        &["--scope", "private", "--path", "src"],
    );
    assert!(other.status.success());
    assert_eq!(other.stdout, b"Selected scopes: 3\n");
}

/// Read every scope row of the checkout `work`, in path order.
/// # Arguments
/// * `path` - Existing fixture repository.
/// # Returns
/// Each stored path and its scope token.
/// # Panics
/// Panics on fixture SQL failure.
fn scope_rows(path: &Path) -> Vec<(String, String)> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            let mut rows = connection
                .query(
                    "SELECT path,scope FROM g_path_scope WHERE checkout_id='work' ORDER BY path",
                    (),
                )
                .await
                .unwrap();
            let mut found = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                found.push((row.get::<String>(0).unwrap(), row.get::<String>(1).unwrap()));
            }
            found
        })
}

#[test]
/// Scope of a directory reads the rows of the checkout and not the disk. A file that
/// add never tracked gets no scope row, and a file that an ignore pattern matches but
/// that add named gets one.
/// # Panics
/// Panics if an untracked file gets a scope or a named ignored file gets none.
fn scope_of_a_directory_follows_the_rows_and_not_the_disk() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let repo = home.join("repo");
    let init = command(binary, home)
        .args(["v", "init"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(init.status.success());
    let run = |verb: &str, flags: &[&str]| invoke(binary, home, &root, &repo, verb, flags);
    assert!(
        run("open", &["--root", root.to_str().unwrap()])
            .status
            .success()
    );
    for file in ["src/a.rs", "src/debug.log", "src/trace.log"] {
        std::fs::write(root.join(file), file).unwrap();
    }
    // The directory add skips both log files, and the named add tracks one of them.
    for flags in [
        ["--path", "src", "--ignore", "*.log"].as_slice(),
        ["--path", "src/debug.log"].as_slice(),
    ] {
        let add = run("add", flags);
        assert!(
            add.status.success(),
            "{flags:?}: {}",
            String::from_utf8_lossy(&add.stderr)
        );
    }
    // A file written after the add is not tracked either.
    std::fs::write(root.join("src/late.rs"), b"late").unwrap();
    let scope = run("scope", &["--scope", "private", "--path", "src"]);
    assert!(
        scope.status.success(),
        "{}",
        String::from_utf8_lossy(&scope.stderr)
    );
    assert_eq!(scope.stdout, b"Selected scopes: 2\n");
    assert_eq!(
        scope_rows(&repo),
        [
            ("src/a.rs".to_owned(), "private".to_owned()),
            ("src/debug.log".to_owned(), "private".to_owned()),
        ]
    );
}

#[test]
/// A commit checks the manifest grammar before it looks for missing files. A date
/// that does not follow the parent refuses the commit with its own message while a
/// tracked file is missing, and the missing file refuses it once the date is good.
/// A removed file stands for the unreadable one, so the test holds as root too.
/// # Panics
/// Panics if the missing file refuses first, or a refusal changes the repository.
fn commit_refuses_a_bad_manifest_before_a_missing_file() {
    let binary = env!("CARGO_BIN_EXE_gos");
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    let init = command(binary, home)
        .args(["v", "init"])
        .arg(&repo)
        .output()
        .unwrap();
    assert!(init.status.success());
    let run = |verb: &str, flags: &[&str]| invoke(binary, home, &root, &repo, verb, flags);
    assert!(
        run("open", &["--root", root.to_str().unwrap()])
            .status
            .success()
    );
    for name in ["kept", "gone"] {
        std::fs::write(root.join(name), name).unwrap();
    }
    assert!(
        run("add", &["--path", "kept", "--path", "gone"])
            .status
            .success()
    );
    assert!(
        run("scope", &["--scope", "private", "--path", "."])
            .status
            .success()
    );
    std::fs::remove_file(root.join("gone")).unwrap();
    let before = state(&repo);
    for (date, message) in [
        (
            "2000-01-01T00:00:00",
            "private manifest date must follow all parents",
        ),
        (
            "2099-01-01T00:00:01",
            "the tracked file \"gone\" is missing from the checkout",
        ),
    ] {
        let mut flags = commit_flags();
        flags[8] = date;
        let output = run("commit", &flags);
        assert!(!output.status.success(), "{date} passed");
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(stderr.contains(message), "{date}: {stderr}");
        assert_eq!(state(&repo), before, "{date} changed the repository");
    }
}

/// The refusal of a commit that has nothing to record, as `fossil commit` refuses it.
const NO_CHANGE: &str =
    "No changes: no tracked file of the commit has changed, so it records nothing\n";

/// Give the output of a commit: its standard output on success, or its standard error
/// when it exits with status 1, as a commit with no change does.
/// # Panics
/// Panics on any other status.
fn committed(output: std::process::Output) -> String {
    if output.status.success() {
        String::from_utf8(output.stdout).unwrap()
    } else {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        String::from_utf8(output.stderr).unwrap()
    }
}
