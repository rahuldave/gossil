//! Check every command on a history whose old versions are stored as Fossil deltas.
//!
//! No command writes a delta yet, so [`deltify`] stores the old version of each changed
//! file and each old manifest as a delta, with the rules of `content_deltify` of Fossil.
//! The cases run every user command on that history and read every version back. Then
//! `verify` refuses each broken chain: a loop, a missing source, a wrong hash or size, a
//! private source under the public root and a malformed row.
//!
//! ## Recommendations
//! Each case runs in its own home, so no locator or configuration leaks between cases.
use gossil::storage::{AdmissionLimits, Limits, LocalOwnerRepository};
use libsql::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Output;

#[path = "support/deltify.rs"]
mod deltify;

/// The ceilings of the library reads that compare every version.
/// # Returns
/// Ceilings that every fixture fits.
fn limits() -> AdmissionLimits {
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 1 << 24,
            max_output_bytes: 1 << 24,
            max_total_stored_bytes: 1 << 40,
            max_total_decoded_bytes: 1 << 40,
        },
        parser: gossil::artifact::ParseLimits {
            input_bytes: 1 << 24,
            cards: 1 << 20,
            owned_bytes: 1 << 26,
            entries: 1 << 20,
        },
    }
}

/// Run `gos` in the checkout root of a fixture home, with an isolated environment.
/// # Arguments
/// * `home` - The fixture home, which holds the root `root`.
/// * `args` - The arguments after the executable.
/// # Returns
/// The finished process.
fn run(home: &Path, args: &[&str]) -> Output {
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_gos"));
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
        .args(args)
        .output()
        .unwrap()
}

/// Run `gos` and require success with an empty stderr.
/// # Arguments
/// * `home` - The fixture home.
/// * `args` - The arguments after the executable.
/// # Returns
/// Standard output.
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty(), "{args:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// Run one `vcs` verb on the repository and the checkout `work`.
/// # Arguments
/// * `home` - The fixture home.
/// * `verb` - The verb.
/// * `rest` - The options after the selections.
/// # Returns
/// Standard output.
fn verb(home: &Path, verb: &str, rest: &[&str]) -> String {
    let repo = home.join("repo");
    let mut args = vec![
        "v",
        verb,
        "--repository",
        repo.to_str().unwrap(),
        "--checkout",
        "work",
    ];
    args.extend(rest);
    ok(home, &args)
}

/// Commit every tracked file at one second of 2099-01-01.
/// # Arguments
/// * `home` - The fixture home.
/// * `second` - The second of the date.
/// # Returns
/// Standard output.
fn commit(home: &Path, second: u32) -> String {
    let date = format!("2099-01-01T00:00:{second:02}");
    verb(
        home,
        "commit",
        &[
            "--scope",
            "private",
            "--all-tracked",
            "--user",
            "tester",
            "--comment",
            "change",
            "--date-override",
            &date,
        ],
    )
}

/// The text of the large file at one version: 2,000 lines, and one more line for each version.
/// # Arguments
/// * `version` - The version, from 0.
/// # Returns
/// The bytes of the file.
fn big(version: usize) -> Vec<u8> {
    let mut text = String::new();
    for line in 0..2000 {
        text.push_str(&format!("line {line} of the tracked text file\n"));
        if line < version {
            text.push_str(&format!("added in version {line}\n"));
        }
    }
    text.into_bytes()
}

/// Run one query or statement on the repository with a plain connection.
/// # Arguments
/// * `path` - The repository file.
/// * `sql` - One query, or a batch when `write` is true.
/// * `write` - True to execute a batch.
/// # Returns
/// The rows of a query.
fn sql(path: &Path, sql: &str, write: bool) -> Vec<Vec<Value>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let database = libsql::Builder::new_local(path).build().await.unwrap();
            let connection = database.connect().unwrap();
            if write {
                connection.execute_batch(sql).await.unwrap();
                return Vec::new();
            }
            let mut rows = connection.query(sql, ()).await.unwrap();
            let mut values = Vec::new();
            while let Some(row) = rows.next().await.unwrap() {
                values.push(
                    (0..row.column_count())
                        .map(|index| row.get_value(index).unwrap())
                        .collect(),
                );
            }
            values
        })
}

/// Give one integer of a query of one row.
/// # Arguments
/// * `path` - The repository file.
/// * `query` - The query.
/// # Returns
/// The integer.
fn integer(path: &Path, query: &str) -> i64 {
    match sql(path, query, false).as_slice() {
        [row] => *row[0].as_integer().unwrap(),
        rows => panic!("{query}: {rows:?}"),
    }
}

/// Make a repository with one checkout, a project, two tasks and six commits of three files.
/// # Arguments
/// * `home` - An empty fixture home.
/// # Returns
/// The repository file.
fn history(home: &Path) -> PathBuf {
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    ok(home, &["v", "init", repo.to_str().unwrap()]);
    let root = root.canonicalize().unwrap();
    verb(home, "open", &["--root", root.to_str().unwrap()]);
    ok(home, &["i", "init"]);
    ok(home, &["i", "task", "create", "First task"]);
    ok(home, &["i", "task", "create", "Second task"]);
    std::fs::write(
        root.join("notes.txt"),
        "notes that never change\n".repeat(4),
    )
    .unwrap();
    for version in 0..6 {
        std::fs::write(root.join("big.txt"), big(version)).unwrap();
        std::fs::write(root.join("small.txt"), format!("small {version}\n")).unwrap();
        if version == 0 {
            let paths = [
                "--path",
                "big.txt",
                "--path",
                "small.txt",
                "--path",
                "notes.txt",
            ];
            verb(home, "add", &paths);
            let mut scope = vec!["--scope", "private"];
            scope.extend(paths);
            verb(home, "scope", &scope);
        }
        commit(home, version as u32 + 1);
    }
    repo
}

/// Read every named artifact through the library, which reads each chain.
/// # Arguments
/// * `repo` - The repository file.
/// * `names` - The names to read.
/// # Returns
/// The bytes of each name.
fn library_contents(repo: &Path, names: &[String]) -> BTreeMap<String, Vec<u8>> {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let mut owner = LocalOwnerRepository::open(repo, limits()).await.unwrap();
            let mut all = BTreeMap::new();
            for name in names {
                let bytes = owner.read_content(name, limits().content).await.unwrap();
                all.insert(name.clone(), bytes);
            }
            all
        })
}

/// The RIDs of each version of one file, oldest first.
/// # Arguments
/// * `repo` - The repository file.
/// * `file` - The path of the file.
/// # Returns
/// The RIDs.
fn versions(repo: &Path, file: &str) -> Vec<i64> {
    sql(
        repo,
        &format!(
            "SELECT DISTINCT m.fid FROM mlink m JOIN filename f ON f.fnid=m.fnid WHERE f.name='{file}' AND m.fid>0 ORDER BY m.fid"
        ),
        false,
    )
    .into_iter()
    .map(|row| *row[0].as_integer().unwrap())
    .collect()
}

#[test]
/// With old file versions and old manifests stored as deltas, `status`, `timeline`,
/// `verify`, `task list`, `task show`, `task create`, `add`, `scope`, `rm` and `commit`
/// all succeed. Every version reads back with its exact bytes. A commit of the
/// oldest content again reads that version through its whole chain and stores no copy.
fn every_command_reads_a_history_stored_as_deltas() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = history(home);
    let before = deltify::contents(&repo);
    let made = deltify::deltify_history(&repo);
    // Five old versions of the large file and five old manifests. The small file and
    // the first manifest's public parent stay full.
    assert_eq!(made, 10);
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta"), 10);
    let big_versions = versions(&repo, "big.txt");
    // The oldest version is the deepest link. Its chain passes every later version.
    let mut depth = 0;
    let mut rid = big_versions[0];
    while let [row] = sql(
        &repo,
        &format!("SELECT srcid FROM delta WHERE rid={rid}"),
        false,
    )
    .as_slice()
    {
        rid = *row[0].as_integer().unwrap();
        depth += 1;
    }
    assert_eq!(depth, 5);
    // One task ticket stored as a delta of the other, which Fossil also reads.
    let tickets: Vec<i64> = sql(
        &repo,
        "SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE t.tagname GLOB 'tkt-*' ORDER BY x.rid",
        false,
    )
    .into_iter()
    .map(|row| *row[0].as_integer().unwrap())
    .collect();
    assert_eq!(tickets.len(), 3);
    assert!(deltify::deltify_pair(&repo, tickets[1], tickets[2]));
    let names: Vec<String> = before.keys().cloned().collect();
    assert_eq!(library_contents(&repo, &names), before);
    assert_eq!(deltify::contents(&repo), before);

    let status = verb(home, "status", &[]);
    assert!(status.contains("R\tprivate\t\"big.txt\""), "{status}");
    let timeline = verb(home, "timeline", &["-n", "0"]);
    assert_eq!(timeline.lines().count(), 7, "{timeline}");
    let repo_text = repo.to_str().unwrap();
    assert_eq!(
        ok(home, &["v", "verify", "--repository", repo_text]),
        "verified: 6 check-ins, 3 issues, 15 tables compared\n"
    );
    let list = ok(home, &["i", "task", "list"]);
    assert!(
        list.contains("First task") && list.contains("Second task"),
        "{list}"
    );
    let ids: Vec<String> = sql(&repo, "SELECT id FROM g_gest_tasks ORDER BY id", false)
        .into_iter()
        .map(|row| row[0].as_text().unwrap().clone())
        .collect();
    for id in &ids {
        let show = ok(home, &["i", "task", "show", id]);
        assert!(show.contains("task"), "{show}");
        ok(
            home,
            &["v", "verify", "--repository", repo_text, "--issue", id],
        );
    }
    ok(home, &["i", "task", "create", "Third task"]);

    // The oldest content again: the commit reads the stored version through its chain.
    let root = home.join("root");
    std::fs::write(root.join("big.txt"), big(0)).unwrap();
    std::fs::write(root.join("extra.txt"), "a new file\n").unwrap();
    verb(home, "add", &["--path", "extra.txt"]);
    verb(
        home,
        "scope",
        &["--scope", "private", "--path", "extra.txt"],
    );
    verb(home, "rm", &["--path", "notes.txt"]);
    let blobs = integer(&repo, "SELECT count(*) FROM blob");
    assert!(commit(home, 30).starts_with("Recorded private check-in: "));
    // The manifest and the new file are new. The large file reuses its oldest version.
    assert_eq!(integer(&repo, "SELECT count(*) FROM blob"), blobs + 2);
    let status = verb(home, "status", &[]);
    assert!(!status.contains("notes.txt"), "{status}");
    assert_eq!(
        ok(home, &["v", "verify", "--repository", repo_text]),
        "verified: 7 check-ins, 4 issues, 15 tables compared\n"
    );
    assert_eq!(library_contents(&repo, &names), before);
}

#[test]
/// `verify` refuses each broken chain with its fixed message and exit 74, and changes
/// no byte: a loop, a missing source or target, a delta that rebuilds other bytes, a
/// wrong size, a private source under the public root and a malformed source.
/// `timeline` refuses a loop of manifests.
fn verify_refuses_each_broken_chain() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = history(home);
    let original = deltify::contents(&repo);
    assert_eq!(deltify::deltify_history(&repo), 10);
    let big_versions = versions(&repo, "big.txt");
    let (oldest, second, newest) = (big_versions[0], big_versions[1], big_versions[5]);
    let name_of = |rid: i64| {
        sql(
            &repo,
            &format!("SELECT uuid FROM blob WHERE rid={rid}"),
            false,
        )[0][0]
            .as_text()
            .unwrap()
            .clone()
    };
    // A delta that makes bytes of the right size but another hash.
    let source = &original[&name_of(second)];
    let mut wrong = original[&name_of(oldest)].clone();
    wrong[0] ^= 1;
    let wrong = gossil::delta::create(source, &wrong).unwrap();
    let wrong = hex(&gossil::compression::pack(&wrong, -1).unwrap());
    // The public root as a real delta of the first private manifest.
    let first = integer(
        &repo,
        "SELECT min(objid) FROM event WHERE type='ci' AND objid>1",
    );
    let root = gossil::delta::create(&original[&name_of(first)], &original[&name_of(1)]).unwrap();
    let root = hex(&gossil::compression::pack(&root, -1).unwrap());
    let manifests: Vec<i64> = sql(
        &repo,
        "SELECT objid FROM event WHERE type='ci' AND objid>1 ORDER BY objid",
        false,
    )
    .into_iter()
    .map(|row| *row[0].as_integer().unwrap())
    .collect();
    let cases = [
        (
            format!("INSERT INTO delta(rid,srcid) VALUES({newest},{oldest})"),
            "content delta cycle",
        ),
        (
            format!("UPDATE delta SET srcid=999999 WHERE rid={oldest}"),
            "content delta source unavailable",
        ),
        (
            format!("INSERT INTO delta(rid,srcid) VALUES(999999,{oldest})"),
            "content delta target unavailable",
        ),
        (
            format!("UPDATE blob SET content=x'{wrong}' WHERE rid={oldest}"),
            "native content hash mismatch",
        ),
        (
            format!("UPDATE blob SET size=size+1 WHERE rid={oldest}"),
            "native content size mismatch",
        ),
        (
            format!(
                "UPDATE blob SET content=x'{root}' WHERE rid=1; INSERT INTO delta(rid,srcid) VALUES(1,{first})"
            ),
            "public content has a private delta source",
        ),
        (
            format!("UPDATE delta SET srcid='other' WHERE rid={oldest}"),
            "corrupt delta baseline RID",
        ),
    ];
    for (index, (change, message)) in cases.iter().enumerate() {
        let copy = home.join(format!("case-{index}"));
        std::fs::copy(&repo, &copy).unwrap();
        sql(&copy, change, true);
        let before = std::fs::read(&copy).unwrap();
        let out = run(
            home,
            &["v", "verify", "--repository", copy.to_str().unwrap()],
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(74), "{change}: {stderr}");
        assert!(stderr.contains(message), "{change}: {stderr}");
        assert!(out.stdout.is_empty(), "{change}");
        assert_eq!(std::fs::read(&copy).unwrap(), before, "{change}");
    }
    // The newest manifest, stored in full, named as a delta of the oldest: a loop that
    // the timeline meets when it reads the manifests.
    let (oldest_manifest, newest_manifest) = (manifests[0], manifests[5]);
    sql(
        &repo,
        &format!("INSERT INTO delta(rid,srcid) VALUES({newest_manifest},{oldest_manifest})"),
        true,
    );
    let repo_text = repo.to_str().unwrap();
    let out = run(
        home,
        &[
            "v",
            "timeline",
            "--repository",
            repo_text,
            "--checkout",
            "work",
        ],
    );
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!out.status.success(), "{stderr}");
    assert!(stderr.contains("content delta cycle"), "{stderr}");
}

/// Spell bytes as lowercase hexadecimal for an SQL blob literal.
/// # Arguments
/// * `bytes` - The bytes.
/// # Returns
/// Two digits for each byte.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Run the pinned Fossil reference and require success.
/// # Arguments
/// * `fossil` - The reference executable.
/// * `home` - The fixture home.
/// * `args` - The arguments.
/// # Returns
/// Standard output.
fn fossil(fossil: &Path, home: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new(fossil)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home)
        .current_dir(home)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just delta-oracle"]
/// Stock Fossil reads a `gos` history stored as deltas. `test-integrity` finds no error,
/// and `artifact` gives every version byte for byte. A copy that `fossil repack`
/// deltifies, and one that `fossil rebuild --compress-only` deltifies, keep the `g_`
/// tables, and `gos` reads, commits to and verifies each. Fossil then checks each again.
/// # Panics
/// Panics if a reading by Fossil or a command of `gos` fails, or a byte differs.
fn stock_fossil_reads_and_deltifies_a_gos_history() {
    let reference = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = history(home);
    let repo_text = repo.to_str().unwrap().to_owned();
    let original = repo.with_extension("original");
    std::fs::copy(&repo, &original).unwrap();
    let before = deltify::contents(&repo);
    assert_eq!(deltify::deltify_history(&repo), 10);
    let integrity = fossil(&reference, home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains("0 errors"), "{integrity}");
    assert!(integrity.contains("integrity-check: ok"), "{integrity}");
    for (name, bytes) in &before {
        let out = std::process::Command::new(&reference)
            .current_dir(home)
            .env("HOME", home)
            .args(["artifact", name, "-R", &repo_text])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}");
        assert_eq!(&out.stdout, bytes, "{name}");
    }
    for (step, args) in [
        ("repack", vec!["repack"]),
        ("compress-only", vec!["rebuild", "--compress-only"]),
    ] {
        std::fs::copy(&original, &repo).unwrap();
        let mut args = args;
        args.push(&repo_text);
        fossil(&reference, home, &args);
        assert!(
            integer(&repo, "SELECT count(*) FROM delta") >= 10,
            "{step} made no deltas"
        );
        assert!(
            integer(
                &repo,
                "SELECT count(*) FROM sqlite_schema WHERE name GLOB 'g_*'"
            ) > 0,
            "{step} dropped the g_ tables"
        );
        let names: Vec<String> = before.keys().cloned().collect();
        assert_eq!(library_contents(&repo, &names), before, "{step}");
        ok(home, &["v", "verify", "--repository", &repo_text]);
        verb(home, "status", &[]);
        verb(home, "timeline", &["-n", "0"]);
        ok(home, &["i", "task", "list"]);
        std::fs::write(home.join("root/small.txt"), format!("after {step}\n")).unwrap();
        commit(home, 40);
        ok(home, &["i", "task", "create", "After the repack"]);
        ok(home, &["v", "verify", "--repository", &repo_text]);
        let integrity = fossil(&reference, home, &["test-integrity", "-R", &repo_text]);
        assert!(integrity.contains("0 errors"), "{step}: {integrity}");
    }
}
