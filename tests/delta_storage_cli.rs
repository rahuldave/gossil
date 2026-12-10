//! Check every command on a history whose old versions are stored as Fossil deltas.
//!
//! `gos v commit` stores the old version of each changed file and each old manifest as
//! a delta, with the rules of `content_deltify` of Fossil, and [`deltify`] is a model of
//! those rules in plain SQL. The cases run every user command on such a history, read
//! every version back and compare the deltas with the model and with stock Fossil. Then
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

/// Commit every tracked file at one second of 2099-01-01, on the private branch `delta`.
///
/// The commit of second 1, the first of each history, starts the branch from the root
/// with `--branch delta`, as `fossil commit --private` starts its branch. Each later
/// commit follows the head of the working copy on that branch.
/// # Arguments
/// * `home` - The fixture home.
/// * `second` - The second of the date.
/// # Returns
/// Standard output.
fn commit(home: &Path, second: u32) -> String {
    let date = format!("2099-01-01T00:00:{second:02}");
    let branch: &[&str] = if second == 1 {
        &["--branch", "delta"]
    } else {
        &[]
    };
    verb(
        home,
        "commit",
        &[
            branch,
            &[
                "--all-tracked",
                "--user",
                "tester",
                "--comment",
                "change",
                "--date-override",
                &date,
                "--allow-future",
            ],
        ]
        .concat(),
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
/// `verify`, `task list`, `task show`, `task create`, `add`, `rm` and `commit`
/// all succeed. Every version reads back with its exact bytes. A commit of the
/// oldest content again reads that version through its whole chain and stores no copy.
fn every_command_reads_a_history_stored_as_deltas() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = history(home);
    let before = deltify::contents(&repo);
    // The commits stored five old versions of the large file and four old manifests as
    // deltas. The small file and the public root stay full. The first manifest of the
    // branch holds the T cards of a new branch, so its delta against the next is not
    // under three quarters of its size, and it stays full, as `content_deltify` does.
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta"), 9);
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
        // The tickets of the project and the tasks; the ticket of the compartment agent
        // that `gos i init` makes is no issue.
        "SELECT x.rid FROM tagxref x JOIN tag t ON t.tagid=x.tagid JOIN ticket k ON t.tagname='tkt-'||k.tkt_uuid WHERE k.gossil_kind IN('project','task') ORDER BY x.rid",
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
    assert!(status.contains("R\t\"big.txt\""), "{status}");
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
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta"), 9);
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
    // The newest manifest, stored in full, named as a delta of the oldest one stored as a
    // delta, the second: a loop that the timeline meets when it reads the manifests. The
    // first manifest of the branch is stored in full.
    let (oldest_manifest, newest_manifest) = (manifests[1], manifests[5]);
    sql(
        &repo,
        &format!("INSERT INTO delta(rid,srcid) VALUES({newest_manifest},{oldest_manifest})"),
        true,
    );
    let repo_text = repo.to_str().unwrap();
    let before = std::fs::read(&repo).unwrap();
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
    // The usual failure status of `timeline` is 1, as docs/cli.md says.
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("content delta cycle"), "{stderr}");
    assert!(out.stdout.is_empty());
    assert_eq!(std::fs::read(&repo).unwrap(), before);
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
    // The copy for the stock writers holds every artifact in full, so each must make
    // its own deltas.
    deltify::undeltify_all(&original);
    let before = deltify::contents(&repo);
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta"), 9);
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
            integer(&repo, "SELECT count(*) FROM delta") >= 9,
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

/// One check-in of the scenario: the files to write, to add and to remove.
struct Step {
    /// Each file and its new bytes.
    writes: Vec<(&'static str, Vec<u8>)>,
    /// Each file to add, in order, one command each, so that both tools give the rows
    /// of the checkout the same order.
    adds: Vec<&'static str>,
    /// Each file to remove from tracking and from the disk.
    removes: Vec<&'static str>,
}

/// Bytes with no repeated run that a delta could copy, from a simple generator.
/// # Arguments
/// * `seed` - The seed.
/// * `length` - The length.
/// # Returns
/// The bytes.
fn noise(seed: u64, length: usize) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u8
        })
        .collect()
}

/// Text of `lines` numbered lines that name `label`, with one changed line `changed`.
/// # Arguments
/// * `label` - A word in each line.
/// * `lines` - The count of lines.
/// * `changed` - The line that reads differently, if any.
/// # Returns
/// The bytes.
fn lines(label: &str, lines: usize, changed: Option<usize>) -> Vec<u8> {
    (0..lines)
        .map(|line| {
            if changed == Some(line) {
                format!("line {line} of {label}, changed\n")
            } else {
                format!("line {line} of {label}\n")
            }
        })
        .collect::<String>()
        .into_bytes()
}

/// The large file: 200,000 bytes of text, then one more line for each later version.
/// # Arguments
/// * `added` - The count of added lines.
/// # Returns
/// The bytes.
fn large(added: usize) -> Vec<u8> {
    let mut bytes = lines("the large file", 8_000, None)[..200_000].to_vec();
    for line in 0..added {
        let at = 50_000 * (line + 1);
        bytes.splice(at..at, format!("added line {line}\n").into_bytes());
    }
    bytes
}

/// The steps of the scenario. They change, keep, remove and add again files, bring a
/// file back to an old content, hold an empty file, a file under 50 bytes, binary
/// bytes, a version that shares nothing with the next, and two files with the same old
/// content that both change in one check-in.
/// # Returns
/// The steps, one for each check-in.
fn scenario() -> Vec<Step> {
    let mut binary = noise(1, 4096);
    let all = vec![
        "large.txt",
        "notes.txt",
        "small.txt",
        "empty.txt",
        "binary.dat",
        "random.dat",
        "back.txt",
        "gone.txt",
        "twin1.txt",
        "twin2.txt",
    ];
    let first = Step {
        writes: vec![
            ("large.txt", large(0)),
            ("notes.txt", lines("the notes", 20, None)),
            ("small.txt", b"small 1\n".to_vec()),
            ("empty.txt", Vec::new()),
            ("binary.dat", binary.clone()),
            ("random.dat", noise(10, 4096)),
            ("back.txt", lines("the returning file", 40, None)),
            ("gone.txt", lines("the removed file", 40, None)),
            ("twin1.txt", lines("the twins", 40, None)),
            ("twin2.txt", lines("the twins", 40, None)),
        ],
        adds: all,
        removes: vec![],
    };
    binary[100] ^= 0xff;
    binary[3000] ^= 0x0f;
    let second = Step {
        writes: vec![
            ("large.txt", large(1)),
            ("small.txt", b"small 2\n".to_vec()),
            ("empty.txt", lines("the once empty file", 5, None)),
            ("binary.dat", binary.clone()),
            ("random.dat", noise(11, 4096)),
            ("back.txt", lines("the returning file", 40, Some(7))),
            ("twin1.txt", lines("the twins", 40, Some(1))),
            ("twin2.txt", lines("the twins", 40, Some(30))),
        ],
        adds: vec![],
        removes: vec!["gone.txt"],
    };
    let third = Step {
        writes: vec![
            ("large.txt", large(2)),
            ("empty.txt", Vec::new()),
            ("random.dat", noise(12, 4096)),
            ("back.txt", lines("the returning file", 40, None)),
            ("gone.txt", lines("the removed file", 40, None)),
        ],
        adds: vec!["gone.txt"],
        removes: vec![],
    };
    binary[2000] ^= 0x01;
    let fourth = Step {
        writes: vec![
            ("small.txt", b"small 4\n".to_vec()),
            ("binary.dat", binary),
            ("back.txt", lines("the returning file", 40, Some(20))),
        ],
        adds: vec![],
        removes: vec![],
    };
    let fifth = Step {
        writes: vec![
            ("large.txt", large(3)),
            ("gone.txt", lines("the removed file", 40, Some(2))),
            ("back.txt", lines("the returning file", 40, None)),
        ],
        adds: vec![],
        removes: vec![],
    };
    vec![first, second, third, fourth, fifth]
}

/// Write the files of one step into a checkout root.
/// # Arguments
/// * `root` - The checkout root.
/// * `step` - The step.
fn write_step(root: &Path, step: &Step) {
    for (file, bytes) in &step.writes {
        std::fs::write(root.join(file), bytes).unwrap();
    }
}

/// Run the scenario in `gos`, and give the bytes of every version that it stored.
/// # Arguments
/// * `home` - An empty fixture home.
/// # Returns
/// The repository file, and the bytes of each file version by native name.
fn gos_scenario(home: &Path, steps: &[Step]) -> (PathBuf, BTreeMap<String, Vec<u8>>) {
    let root = home.join("root");
    std::fs::create_dir(&root).unwrap();
    let repo = home.join("repo");
    ok(home, &["v", "init", repo.to_str().unwrap()]);
    let root = root.canonicalize().unwrap();
    verb(home, "open", &["--root", root.to_str().unwrap()]);
    let mut versions = BTreeMap::new();
    for (index, step) in steps.iter().enumerate() {
        write_step(&root, step);
        for file in &step.adds {
            verb(home, "add", &["--path", file]);
        }
        for file in &step.removes {
            verb(home, "rm", &["--path", file]);
        }
        for (_, bytes) in &step.writes {
            versions.insert(hash(bytes), bytes.clone());
        }
        assert!(commit(home, index as u32 + 1).starts_with("Recorded private check-in: "));
        ok(
            home,
            &["v", "verify", "--repository", repo.to_str().unwrap()],
        );
    }
    versions.remove(&hash(b""));
    (repo, versions)
}

/// SHA3-256 native name of `bytes`.
/// # Arguments
/// * `bytes` - The content.
/// # Returns
/// The lowercase name.
fn hash(bytes: &[u8]) -> String {
    gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap())
}

/// The stored envelope of one name, unpacked: full bytes or delta instructions.
/// # Arguments
/// * `repo` - The repository file.
/// * `name` - The native name.
/// # Returns
/// The unpacked payload.
fn payload(repo: &Path, name: &str) -> Vec<u8> {
    let rows = sql(
        repo,
        &format!("SELECT content FROM blob WHERE uuid='{name}'"),
        false,
    );
    let Value::Blob(packed) = &rows[0][0] else {
        panic!("no content for {name}")
    };
    match gossil::compression::unpack(packed, i32::MAX as usize).unwrap() {
        gossil::compression::Unpacked::Bytes(bytes) => bytes,
        gossil::compression::Unpacked::NoPayload => panic!("empty envelope of {name}"),
    }
}

#[test]
/// Each commit stores the old version of each changed file, and the parent manifest,
/// as a delta against the new one, as `fossil commit` does, and `verify` passes after
/// each commit. Every version reads back byte for byte. The old version of 200,000
/// bytes with one line added takes less than 100 stored bytes. An empty file, a file
/// under 50 bytes and a version that shares nothing with the next stay full. A file
/// that returns to an old content leaves its newest version full and no loop. The
/// deltas are those of the model of Fossil's rules on the same history.
fn commit_stores_old_versions_as_deltas_and_reads_every_version() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (repo, versions) = gos_scenario(home, &scenario());
    let names: Vec<String> = versions.keys().cloned().collect();
    assert_eq!(library_contents(&repo, &names), versions);
    let all = deltify::contents(&repo);
    let shape = deltify::shape(&repo);
    // The model of Fossil's calls on a copy stored in full gives the same deltas.
    let model = home.join("model");
    std::fs::copy(&repo, &model).unwrap();
    deltify::undeltify_all(&model);
    assert!(deltify::shape(&model).is_empty());
    deltify::deltify_history(&model);
    assert_eq!(deltify::shape(&model), shape);
    assert_eq!(deltify::contents(&model), all);
    let delta = |bytes: &[u8]| shape.get(&hash(bytes)).cloned();
    // The large file: each older version is a delta of the next, and the newest is full.
    for added in 0..3 {
        assert_eq!(
            delta(&large(added)),
            Some(hash(&large(added + 1))),
            "{added}"
        );
    }
    assert_eq!(delta(&large(3)), None);
    let stored = integer(
        &repo,
        &format!(
            "SELECT length(content) FROM blob WHERE uuid='{}'",
            hash(&large(0))
        ),
    );
    assert!(stored < 100, "{stored}");
    // Under 50 bytes, unrelated noise and the empty file stay full.
    for full in [
        b"small 1\n".to_vec(),
        b"small 2\n".to_vec(),
        noise(10, 4096),
        noise(11, 4096),
    ] {
        assert_eq!(delta(&full), None);
    }
    // Binary content takes a delta.
    assert!(delta(&noise(1, 4096)).is_some());
    // The returning file: its content of the first and the fifth check-in is the newest
    // version, so it is full, and every other version is a delta.
    let back = lines("the returning file", 40, None);
    assert_eq!(delta(&back), None);
    for changed in [7, 20] {
        assert_eq!(
            delta(&lines("the returning file", 40, Some(changed))),
            Some(hash(&back))
        );
    }
    // The public root stays full, and no public artifact has a private source.
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta WHERE rid=1"), 0);
    assert_eq!(
        integer(
            &repo,
            "SELECT count(*) FROM delta d WHERE NOT EXISTS(SELECT 1 FROM private p WHERE p.rid=d.rid)"
        ),
        0
    );
    // Each older manifest is a delta of the next newer one, except the first of the
    // branch, whose T cards of a new branch keep its delta over three quarters of its
    // size, so it stays full, as `content_deltify` does.
    let manifests: Vec<i64> = sql(
        &repo,
        "SELECT objid FROM event WHERE type='ci' AND objid>1 ORDER BY mtime",
        false,
    )
    .into_iter()
    .map(|row| *row[0].as_integer().unwrap())
    .collect();
    assert_eq!(
        integer(
            &repo,
            &format!("SELECT count(*) FROM delta WHERE rid={}", manifests[0])
        ),
        0
    );
    for pair in manifests[1..].windows(2) {
        assert_eq!(
            integer(
                &repo,
                &format!("SELECT srcid FROM delta WHERE rid={}", pair[0])
            ),
            pair[1]
        );
    }
    verb(home, "status", &[]);
    verb(home, "timeline", &["-n", "0"]);
}

#[test]
/// A file whose bytes equal the public root manifest shares its artifact. When the
/// file changes, the root is the old version, and it takes no delta of the private new
/// version, so it stays full and public, and `verify` still passes.
fn the_public_root_takes_no_private_source() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = history(home);
    let root_bytes = deltify::contents(&repo)
        .remove(
            &sql(&repo, "SELECT uuid FROM blob WHERE rid=1", false)[0][0]
                .as_text()
                .unwrap()
                .clone(),
        )
        .unwrap();
    assert!(root_bytes.len() >= 50);
    let root = home.join("root");
    std::fs::write(root.join("copy.txt"), &root_bytes).unwrap();
    verb(home, "add", &["--path", "copy.txt"]);
    commit(home, 20);
    assert_eq!(
        integer(&repo, "SELECT rid FROM g_vfile WHERE pathname='copy.txt'"),
        1
    );
    let mut changed = root_bytes.clone();
    changed.extend_from_slice(b"one more line\n");
    std::fs::write(root.join("copy.txt"), &changed).unwrap();
    commit(home, 21);
    assert_eq!(integer(&repo, "SELECT count(*) FROM delta WHERE rid=1"), 0);
    assert_eq!(
        integer(&repo, "SELECT count(*) FROM private WHERE rid=1"),
        0
    );
    ok(
        home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}

/// Run the scenario in the pinned Fossil, with private check-ins as in `gos`.
/// # Arguments
/// * `reference` - The Fossil executable.
/// * `home` - The fixture home.
/// # Returns
/// The Fossil repository file.
fn fossil_scenario(reference: &Path, home: &Path, steps: &[Step]) -> PathBuf {
    let repo = home.join("fossil.repo");
    let work = home.join("fossil-work");
    std::fs::create_dir(&work).unwrap();
    fossil(
        reference,
        home,
        &["init", "-A", "tester", repo.to_str().unwrap()],
    );
    let run = |args: &[&str]| {
        let out = std::process::Command::new(reference)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .current_dir(&work)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["open", repo.to_str().unwrap()]);
    for (index, step) in steps.iter().enumerate() {
        write_step(&work, step);
        for file in &step.adds {
            run(&["add", file]);
        }
        for file in &step.removes {
            run(&["rm", file]);
        }
        let date = format!("2099-01-01T00:00:{:02}", index + 1);
        let mut args = vec![
            "commit",
            "-m",
            "change",
            "--hash",
            "--no-warnings",
            "--user",
            "tester",
            "--date-override",
            &date,
        ];
        if index == 0 {
            args.push("--private");
        }
        run(&args);
    }
    repo
}

/// The file versions of a repository, by native name: the native name of the delta
/// source of each, if any, and its stored payload, unpacked.
/// # Arguments
/// * `repo` - The repository file.
/// # Returns
/// The source and the payload of each file version.
fn file_storage(repo: &Path) -> BTreeMap<String, (Option<String>, Vec<u8>)> {
    let shape = deltify::shape(repo);
    sql(
        repo,
        "SELECT DISTINCT b.uuid FROM blob b JOIN mlink m ON m.fid=b.rid",
        false,
    )
    .into_iter()
    .map(|row| row[0].as_text().unwrap().clone())
    .map(|name| {
        let source = shape.get(&name).cloned();
        let stored = payload(repo, &name);
        (name, (source, stored))
    })
    .collect()
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just delta-oracle"]
/// `gos` and stock Fossil store the same file versions the same way for the same
/// history: the same versions are deltas, each against the same source, with the same
/// delta bytes, and the same versions stay full. Fossil then reads the `gos`
/// repository: `test-integrity` finds no error and `artifact` gives every version byte
/// for byte, and after a stock `fossil repack` `gos` verifies and commits again.
/// # Panics
/// Panics if a version is stored otherwise than in Fossil, or a read by Fossil fails.
fn stock_fossil_stores_the_same_deltas_for_the_same_history() {
    let reference = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (repo, versions) = gos_scenario(home, &scenario());
    let theirs = fossil_scenario(&reference, home, &scenario());
    let ours = file_storage(&repo);
    assert_eq!(ours, file_storage(&theirs));
    assert!(ours.values().filter(|(source, _)| source.is_some()).count() >= 6);
    // Each older manifest of Fossil is a delta of the next newer one too.
    for repository in [&repo, &theirs] {
        let manifests: Vec<i64> = sql(
            repository,
            "SELECT objid FROM event WHERE type='ci' ORDER BY mtime",
            false,
        )
        .into_iter()
        .map(|row| *row[0].as_integer().unwrap())
        .collect();
        // The first is the public root, which stays full.
        assert_eq!(
            integer(
                repository,
                &format!("SELECT count(*) FROM delta WHERE rid={}", manifests[0])
            ),
            0
        );
        for pair in manifests[2..].windows(2) {
            assert_eq!(
                integer(
                    repository,
                    &format!("SELECT srcid FROM delta WHERE rid={}", pair[0])
                ),
                pair[1]
            );
        }
    }
    // The stored content takes at most 1.5 times the bytes of Fossil. The files differ
    // by the tables of Gossil, which do not grow with the history.
    let stored = |repository: &Path| integer(repository, "SELECT sum(length(content)) FROM blob");
    assert!(
        stored(&repo) * 2 <= stored(&theirs) * 3,
        "{} {}",
        stored(&repo),
        stored(&theirs)
    );
    let repo_text = repo.to_str().unwrap().to_owned();
    let integrity = fossil(&reference, home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains("0 errors"), "{integrity}");
    assert!(integrity.contains("integrity-check: ok"), "{integrity}");
    for (name, bytes) in deltify::contents(&repo) {
        let out = std::process::Command::new(&reference)
            .current_dir(home)
            .env("HOME", home)
            .args(["artifact", &name, "-R", &repo_text])
            .output()
            .unwrap();
        assert!(out.status.success(), "{name}");
        assert_eq!(out.stdout, bytes, "{name}");
    }
    let names: Vec<String> = versions.keys().cloned().collect();
    fossil(&reference, home, &["repack", &repo_text]);
    assert_eq!(library_contents(&repo, &names), versions);
    ok(home, &["v", "verify", "--repository", &repo_text]);
    std::fs::write(home.join("root/large.txt"), large(4)).unwrap();
    commit(home, 40);
    ok(home, &["v", "verify", "--repository", &repo_text]);
    let integrity = fossil(&reference, home, &["test-integrity", "-R", &repo_text]);
    assert!(integrity.contains("0 errors"), "{integrity}");
}

/// A history where the second call of Fossil for one pair stores a source in full.
///
/// In the third check-in, the old version of "b" is P+R and its new version is Q+S.
/// They share nothing, so the first call refuses the delta. The next call makes the
/// old version Q+S of "a" a delta of its new version P+Q. Then P+R is an ancestor of
/// Q+S, so the second call for "b" stores Q+S in full and makes no delta, as
/// `content_undelta` of Fossil does.
/// # Returns
/// The steps, one for each check-in.
fn returning_source() -> Vec<Step> {
    let block = |seed| noise(seed, 4096);
    let join = |a: u64, b: u64| [block(a), block(b)].concat();
    let (p, q, r, s) = (20, 21, 22, 23);
    vec![
        Step {
            writes: vec![("b.dat", join(p, q)), ("a.dat", join(q, s))],
            adds: vec!["b.dat", "a.dat"],
            removes: vec![],
        },
        Step {
            writes: vec![("b.dat", join(p, r))],
            adds: vec![],
            removes: vec![],
        },
        Step {
            writes: vec![("b.dat", join(q, s)), ("a.dat", join(p, q))],
            adds: vec![],
            removes: vec![],
        },
    ]
}

#[test]
/// A refusal of the first call for a pair that comes after the loop walk does not
/// settle the pair. The second call finds the loop and stores the source in full, so
/// the commit stores the deltas of the model of Fossil, and every version reads back.
fn a_second_call_stores_a_source_in_full_as_fossil_does() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (repo, versions) = gos_scenario(home, &returning_source());
    let names: Vec<String> = versions.keys().cloned().collect();
    assert_eq!(library_contents(&repo, &names), versions);
    let shape = deltify::shape(&repo);
    let model = home.join("model");
    std::fs::copy(&repo, &model).unwrap();
    deltify::undeltify_all(&model);
    deltify::deltify_history(&model);
    assert_eq!(deltify::shape(&model), shape);
    let block = |seed| noise(seed, 4096);
    let q_s = hash(&[block(21), block(23)].concat());
    // Q+S is the new version of "b", so it stays full after the second call.
    assert_eq!(shape.get(&q_s), None);
    // P+Q, the first version of "b", is a delta of P+R, and P+R of Q+S is refused.
    assert_eq!(
        shape.get(&hash(&[block(20), block(21)].concat())),
        Some(&hash(&[block(20), block(22)].concat()))
    );
    ok(
        home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just delta-oracle"]
/// Stock Fossil stores the history of [`returning_source`] as `gos` does: the second
/// call for one pair stores a source in full in both.
/// # Panics
/// Panics if a file version is stored otherwise than in Fossil.
fn stock_fossil_stores_a_returning_source_in_full_too() {
    let reference = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let (repo, _) = gos_scenario(home, &returning_source());
    let theirs = fossil_scenario(&reference, home, &returning_source());
    assert_eq!(file_storage(&repo), file_storage(&theirs));
}

/// Run two check-ins of two files with the same first content, added in one command
/// in the reverse of their name order, and change both files in the second check-in.
/// # Arguments
/// * `home` - An empty fixture home.
/// * `reference` - The Fossil executable, or `None` for `gos`.
/// # Returns
/// The repository file.
fn one_add_of_two_paths(home: &Path, reference: Option<&Path>) -> PathBuf {
    let shared = lines("the shared file", 40, None);
    let second = |name: &str| [shared.clone(), format!("{name}\n").into_bytes()].concat();
    let work = home.join(if reference.is_some() {
        "fossil-work"
    } else {
        "root"
    });
    std::fs::create_dir(&work).unwrap();
    for name in ["b.txt", "a.txt"] {
        std::fs::write(work.join(name), &shared).unwrap();
    }
    let Some(reference) = reference else {
        let repo = home.join("repo");
        ok(home, &["v", "init", repo.to_str().unwrap()]);
        let root = work.canonicalize().unwrap();
        verb(home, "open", &["--root", root.to_str().unwrap()]);
        verb(home, "add", &["--path", "b.txt", "--path", "a.txt"]);
        commit(home, 1);
        for name in ["b.txt", "a.txt"] {
            std::fs::write(work.join(name), second(name)).unwrap();
        }
        commit(home, 2);
        return repo;
    };
    let repo = home.join("fossil.repo");
    fossil(
        reference,
        home,
        &["init", "-A", "tester", repo.to_str().unwrap()],
    );
    let run = |args: &[&str]| {
        let out = std::process::Command::new(reference)
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home)
            .current_dir(&work)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["open", "-k", repo.to_str().unwrap()]);
    run(&["add", "b.txt", "a.txt"]);
    let commit = |second: u32, private: bool| {
        let date = format!("2099-01-01T00:00:{second:02}");
        let mut args = vec![
            "commit",
            "-m",
            "change",
            "--hash",
            "--no-warnings",
            "--user",
            "tester",
            "--date-override",
            &date,
        ];
        if private {
            args.push("--private");
        }
        run(&args);
    };
    commit(1, true);
    for name in ["b.txt", "a.txt"] {
        std::fs::write(work.join(name), second(name)).unwrap();
    }
    commit(2, false);
    repo
}

#[test]
/// One add of several paths gives the checkout rows the order of the paths, as
/// `fossil add` does, so the first calls of a commit come in the order of Fossil.
/// The shared old version of two files is a delta of the new version of the file
/// whose name comes first.
fn one_add_orders_rows_by_path_as_fossil_does() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = one_add_of_two_paths(home, None);
    let rows = sql(&repo, "SELECT pathname FROM g_vfile ORDER BY id", false);
    let paths: Vec<&str> = rows
        .iter()
        .map(|row| row[0].as_text().unwrap().as_str())
        .collect();
    assert_eq!(paths, ["a.txt", "b.txt"]);
    let shape = deltify::shape(&repo);
    let shared = lines("the shared file", 40, None);
    let first = [shared.clone(), b"a.txt\n".to_vec()].concat();
    assert_eq!(shape.get(&hash(&shared)), Some(&hash(&first)));
    ok(
        home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}

#[test]
#[ignore = "needs the pinned Fossil reference in GOSSIL_FOSSIL_REFERENCE; run just delta-oracle"]
/// Stock Fossil stores the history of one add of two paths as `gos` does.
/// # Panics
/// Panics if a file version is stored otherwise than in Fossil.
fn stock_fossil_orders_one_add_of_two_paths_the_same_way() {
    let reference = PathBuf::from(
        std::env::var_os("GOSSIL_FOSSIL_REFERENCE").expect("explicit reference executable"),
    );
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let ours = one_add_of_two_paths(home, None);
    let theirs = one_add_of_two_paths(home, Some(&reference));
    assert_eq!(file_storage(&ours), file_storage(&theirs));
}

/// Make a repository with 60 files in two folders, one commit of every file on trunk,
/// then commits on trunk of one changed file each.
/// # Arguments
/// * `home` - An empty fixture home.
/// * `edits` - The count of commits after the first.
/// # Returns
/// The repository file.
fn trunk_history(home: &Path, edits: u32) -> PathBuf {
    let root = home.join("root");
    let repo = home.join("repo");
    for folder in ["one", "two"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        for n in 0..30 {
            std::fs::write(
                root.join(folder).join(format!("f{n:02}.txt")),
                lines(&format!("{folder} {n}"), 40, None),
            )
            .unwrap();
        }
    }
    ok(home, &["v", "init", repo.to_str().unwrap()]);
    let root = root.canonicalize().unwrap();
    verb(home, "open", &["--root", root.to_str().unwrap()]);
    verb(home, "add", &["--path", "."]);
    let commit_at = |second: u32| {
        let date = format!("2099-01-01T00:{:02}:{:02}", second / 60, second % 60);
        verb(
            home,
            "commit",
            &[
                "--all-tracked",
                "--user",
                "tester",
                "--comment",
                "change",
                "--date-override",
                &date,
                "--allow-future",
            ],
        )
    };
    commit_at(1);
    for k in 0..edits {
        let path = root.join("one").join(format!("f{:02}.txt", k % 30));
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(format!("change {k}\n").as_bytes());
        std::fs::write(&path, bytes).unwrap();
        commit_at(k + 2);
    }
    repo
}

#[test]
/// Each commit on trunk stores its manifest and the new version of one working file in
/// full, and the next commit makes both small deltas. The pages of the `blob` table stay at least half
/// full, so the file grows with the bytes that it holds, and not by one mostly empty
/// page for each commit. Every version still reads back, and `verify` passes.
fn the_pages_of_the_blob_table_stay_dense() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path();
    let repo = trunk_history(home, 40);
    // Each of the 40 commits made the manifest and the changed working file of the
    // commit before it deltas.
    assert!(integer(&repo, "SELECT count(*) FROM delta") >= 80);
    let used = integer(
        &repo,
        "SELECT CAST(100*sum(pgsize-unused)/sum(pgsize) AS INTEGER) FROM dbstat WHERE name='blob'",
    );
    assert!(used >= 50, "the blob pages are {used} percent full");
    // The library reads every chain and checks the hash of each version. The model
    // applies each delta in plain SQL.
    let model = deltify::contents(&repo);
    let names: Vec<String> = model.keys().cloned().collect();
    assert_eq!(library_contents(&repo, &names), model);
    ok(
        home,
        &["v", "verify", "--repository", repo.to_str().unwrap()],
    );
}
