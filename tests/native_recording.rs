//! Test explicit private recording of complete file trees.
//!
//! ## Recommendations
//! Run these controls with the accepted tracking base and complete private admission checks.
use gossil::artifact::ParseLimits;
use gossil::storage::{
    AdmissionLimits, CheckoutView, InitializeOptions, Limits, LocalOwnerRepository, PathScope,
    PathScopeSelection, PrivateRecordingOutcome, PrivateRecordingRequest, StorageError,
    TrackingLimits,
};
use libsql::Value;
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[path = "support/proof.rs"]
mod proof;
#[path = "support/shares.rs"]
mod shares;

/// Supply generous finite cumulative admission and operation ceilings.
/// # Arguments
/// No arguments.
/// # Returns
/// Explicit bounded native and parser work.
/// # Errors
/// Cannot fail.
fn limits() -> AdmissionLimits {
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 64 << 20,
            max_total_decoded_bytes: 256 << 20,
        },
        parser: ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        },
    }
}
/// Supply complete descriptor/path bounds.
/// # Arguments
/// No arguments.
/// # Returns
/// Finite tracking limits.
/// # Errors
/// Cannot fail.
fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 128,
        path_bytes: 4096,
        components: 32,
        retained_bytes: 4 << 20,
        io_buffer_bytes: 1024,
    }
}

/// Retain a canonical working root and owned initialized repository fixture.
struct Fixture {
    /// Owns the disposable directory through every reopen assertion.
    _temp: tempfile::TempDir,
    /// Fixture native database filename.
    repo: PathBuf,
    /// Canonical retained working directory.
    root: PathBuf,
    /// Admitted local owner for public operation calls.
    owner: LocalOwnerRepository,
    /// Complete expected public checkout snapshot.
    view: CheckoutView,
}
impl Fixture {
    /// Initialize and enroll two regular/binary paths without hidden scope selection.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// An owned initialized and tracked fixture.
    /// # Panics
    /// Panics on fixture setup failure.
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("a"), b"a1").unwrap();
        std::fs::write(root.join("b"), b"\0\xff\n").unwrap();
        let b = limits();
        let mut owner = LocalOwnerRepository::initialize(
            &repo,
            InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-11-20T00:00:00",
                user: b"Owner",
                password: "secret",
                sha1: false,
                content_limits: b.content,
                parse_limits: b.parser,
            },
        )
        .await
        .unwrap();
        let view = owner.register_checkout("work", &root, b).await.unwrap();
        let view = owner
            .add_files("work", &["b", "a"], &view, b, tracking())
            .await
            .unwrap();
        Self {
            _temp: temp,
            repo,
            root,
            owner,
            view,
        }
    }
    /// Select explicit immutable private scope for each currently tracked fixture path.
    /// # Arguments
    /// * `paths` - Exact paths to select.
    /// # Returns
    /// Updates the retained expected checkout view.
    /// # Panics
    /// Panics on fixture setup failure.
    async fn private(&mut self, paths: &[&str]) {
        let selections: Vec<_> = paths
            .iter()
            .map(|path| PathScopeSelection {
                path: (*path).into(),
                scope: PathScope::Private,
            })
            .collect();
        self.view = self
            .owner
            .select_path_scopes("work", &self.view, &selections, limits(), tracking())
            .await
            .unwrap();
    }
    /// Invoke the stable recording request with explicit all-tracked private intent.
    /// # Arguments
    /// * `paths` - Exact duplicate-free complete tracked set.
    /// * `date` - Explicit native date token.
    /// * `comment` - Decoded bounded comment without NUL.
    /// # Returns
    /// The recorder result without suppressing failures.
    /// # Errors
    /// Propagates any recording refusal.
    async fn record(
        &mut self,
        paths: &[&str],
        date: &[u8],
        comment: &[u8],
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        self.owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &self.view,
                    paths,
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment,
                    date,
                },
                limits(),
                tracking(),
            )
            .await
    }
    /// Persist a successful fixture recording view.
    /// # Arguments
    /// * `paths` - Complete tracked set.
    /// * `date` - Strictly later native date.
    /// # Returns
    /// Actual manifest name.
    /// # Panics
    /// Panics on failure or unexpected NoChange.
    async fn changed(&mut self, paths: &[&str], date: &[u8]) -> String {
        match self.record(paths, date, b"fixture").await.unwrap() {
            PrivateRecordingOutcome::Recorded {
                view, native_name, ..
            } => {
                self.view = view;
                native_name
            }
            PrivateRecordingOutcome::NoChange { .. } => panic!("expected changed commit"),
        }
    }
}

/// Read complete exact result values from a fixture database.
/// # Arguments
/// * `path` - Fixture repository.
/// * `sql` - Test-owned SELECT.
/// # Returns
/// Complete rows retaining native types and NULLs.
/// # Panics
/// Panics on fixture provider failure.
async fn rows(path: &Path, sql: &str) -> Vec<Vec<Value>> {
    let db = libsql::Builder::new_local(path).build().await.unwrap();
    let conn = db.connect().unwrap();
    let mut result = conn.query(sql, ()).await.unwrap();
    let mut all = Vec::new();
    while let Some(row) = result.next().await.unwrap() {
        let mut cells = Vec::new();
        for i in 0..row.column_count() {
            cells.push(row.get_value(i).unwrap());
        }
        all.push(cells);
    }
    all
}
/// Capture every table and exact value for rollback and NoChange controls.
/// # Arguments
/// * `path` - Fixture repository.
/// # Returns
/// Complete native/local catalog rows, deterministically sorted per table.
/// # Panics
/// Panics on fixture provider or unexpected schema naming failures.
async fn snapshot(path: &Path) -> Vec<(String, Vec<Vec<Value>>)> {
    let mut all = vec![(
        "sqlite_schema".into(),
        rows(
            path,
            "SELECT type,name,tbl_name,rootpage,sql FROM sqlite_schema ORDER BY name",
        )
        .await,
    )];
    for row in rows(
        path,
        "SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name",
    )
    .await
    {
        let Value::Text(name) = &row[0] else {
            panic!("table name");
        };
        assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        let mut values = rows(path, &format!("SELECT * FROM {name}")).await;
        values.sort_by_key(|row| format!("{row:?}"));
        all.push((name.clone(), values));
    }
    all
}
/// Drop the row `racy-stamp` of `g_vvar` from a snapshot, whose value names the
/// second at which the last commit began.
/// # Arguments
/// * `tables` - A snapshot from [`snapshot`].
/// # Returns
/// The snapshot without that row.
fn without_stamp(mut tables: Vec<(String, Vec<Vec<Value>>)>) -> Vec<(String, Vec<Vec<Value>>)> {
    for (name, rows) in &mut tables {
        if name == "g_vvar" {
            rows.retain(|row| row.get(1) != Some(&Value::Text("racy-stamp".into())));
        }
    }
    tables
}

/// Apply test corruption through an independent connection.
/// # Arguments
/// * `path` - Fixture repository.
/// * `sql` - Test-owned mutation, never used by the producer.
/// # Returns
/// Unit after the independent mutation.
/// # Panics
/// Panics if fixture mutation fails.
async fn mutate(path: &Path, sql: &str) {
    let db = libsql::Builder::new_local(path).build().await.unwrap();
    db.connect().unwrap().execute(sql, ()).await.unwrap();
}

#[tokio::test]
/// Three real recordings reproduce the native five/eight/three/four/eleven fixture.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit on exact full-tree/parent/native projection equality.
/// # Panics
/// Panics on any contract regression.
async fn three_commits_exact_native_projection_and_reopen() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let shared = f.view.shared_head.clone();
    let clock_before = fixture_date(&f.repo, "now").await;
    let one = f.changed(&["b", "a"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("a"), b"a2").unwrap();
    let two = f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    std::fs::set_permissions(f.root.join("b"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(f.root.join("c"), b"").unwrap();
    f.view = f
        .owner
        .add_files("work", &["c"], &f.view, limits(), tracking())
        .await
        .unwrap();
    f.private(&["c"]).await;
    let three = f.changed(&["c", "b", "a"], b"2026-11-20T00:00:03").await;
    assert_eq!(rows(&f.repo,"SELECT (SELECT count(*) FROM plink),(SELECT count(*) FROM mlink),(SELECT count(*) FROM filename),(SELECT count(*) FROM event),(SELECT count(*) FROM tagxref)").await,vec![vec![Value::Integer(5),Value::Integer(8),Value::Integer(3),Value::Integer(4),Value::Integer(11)]]);
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM mlink WHERE pid=-1").await,
        vec![vec![Value::Integer(0)]]
    );
    assert_eq!(rows(&f.repo,"SELECT count(*) FROM mlink WHERE mid=(SELECT rid FROM blob ORDER BY rid DESC LIMIT 1) AND isaux=1 AND pid=0").await,vec![vec![Value::Integer(2)]]);
    for (name, parent) in [
        (&one, format!("P {shared}\n")),
        (&two, format!("P {one} {shared}\n")),
        (&three, format!("P {two} {shared}\n")),
    ] {
        let bytes = f.owner.read_content(name, limits().content).await.unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains(&parent));
        assert_eq!(text.lines().filter(|s| s.starts_with("T ")).count(), 3);
    }
    let clock_after = fixture_date(&f.repo, "now").await;
    assert_complete_three_tree_oracle(&f, [&one, &two, &three], clock_before, clock_after).await;
    assert_eq!(f.view.shared_head, shared);
    assert_eq!(f.view.generation, 3);
    let expected = f.view.clone();
    let Fixture {
        _temp,
        owner,
        repo,
        root,
        ..
    } = f;
    drop(owner);
    let mut reopened = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
    assert_eq!(
        reopened.checkout_view("work", limits()).await.unwrap(),
        expected
    );
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"a2");
    assert_eq!(std::fs::read(root.join("b")).unwrap(), b"\0\xff\n");
}

#[tokio::test]
/// Record integral and fractional native dates through the public API and reopen each history.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after exact stored date types, unchanged no-op state and working bytes agree.
/// # Panics
/// Panics on a recording, native projection, reopen or no-op regression.
async fn private_numeric_dates_preserve_affinity_through_recording_and_reopen() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let shared = f.view.shared_head.clone();
    for (index, (date, expected)) in [
        (b"2026-11-20T12:00:00".as_slice(), Value::Integer(2461365)),
        (b"2026-11-21T12:00:00".as_slice(), Value::Integer(2461366)),
        (
            b"2026-11-21T12:00:00.001".as_slice(),
            Value::Real(2461366.0 + 1.0 / 86400000.0),
        ),
        (b"2026-11-22T00:00:00".as_slice(), Value::Real(2461366.5)),
    ]
    .into_iter()
    .enumerate()
    {
        let bytes = format!("date case {index}").into_bytes();
        std::fs::write(f.root.join("a"), &bytes).unwrap();
        f.changed(&["a", "b"], date).await;
        assert_eq!(f.view.shared_head, shared);
        assert_eq!(f.view.generation, index as u64 + 1);
        let selected = "(SELECT rid FROM blob ORDER BY rid DESC LIMIT 1)";
        assert_eq!(
            rows(
                &f.repo,
                &format!("SELECT mtime,omtime FROM event WHERE objid={selected}")
            )
            .await,
            vec![vec![expected.clone(), expected.clone()]]
        );
        assert_eq!(
            rows(
                &f.repo,
                &format!("SELECT mtime FROM plink WHERE cid={selected} ORDER BY isprim DESC")
            )
            .await,
            vec![vec![expected.clone()]; if index == 0 { 1 } else { 2 }]
        );
        assert_eq!(
            rows(
                &f.repo,
                &format!("SELECT mtime FROM tagxref WHERE rid={selected} ORDER BY tagid")
            )
            .await,
            vec![vec![expected]; 3]
        );
        let mut reopened = LocalOwnerRepository::open(&f.repo, limits()).await.unwrap();
        assert_eq!(
            reopened.checkout_view("work", limits()).await.unwrap(),
            f.view
        );
        f.owner = reopened;
        let before = snapshot(&f.repo).await;
        assert!(matches!(
            f.record(&["b", "a"], b"2026-11-24T00:00:00", b"no change").await.unwrap(),
            PrivateRecordingOutcome::NoChange { view } if view == f.view
        ));
        // A file written in the second of the last commit is racy, so the commit with no
        // change reads it and moves the racy stamp; it changes nothing else.
        assert_eq!(
            without_stamp(snapshot(&f.repo).await),
            without_stamp(before)
        );
        assert_eq!(std::fs::read(f.root.join("a")).unwrap(), bytes);
        assert_eq!(std::fs::read(f.root.join("b")).unwrap(), b"\0\xff\n");
    }
}

#[tokio::test]
/// A commit with no change that reads every file and finds no new time stores no time,
/// writes only the racy stamp, and leaves the checkout view as it was.
/// # Panics
/// Panics if the commit records a check-in or changes another row.
async fn nochange_with_no_new_time_changes_only_the_stamp() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let before = snapshot(&f.repo).await;
    let outcome = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: true,
                expected: &f.view,
                paths: &["a", "b"],
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"no change",
                date: b"2026-11-20T00:00:02",
            },
            limits(),
            tracking(),
        )
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        PrivateRecordingOutcome::NoChange { view } if view == f.view
    ));
    assert_eq!(
        without_stamp(snapshot(&f.repo).await),
        without_stamp(before)
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*) FROM g_vvar WHERE name='racy-stamp'"
        )
        .await,
        vec![vec![Value::Integer(1)]]
    );
}

#[tokio::test]
/// A commit of each scope refuses an empty, NUL or non-UTF-8 actor, and a NUL or
/// non-UTF-8 comment, with a message that names its scope, and changes no table.
/// # Panics
/// Panics if a request passes, names another scope or changes a table.
async fn bad_actor_or_comment_refusal_names_the_scope() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let before = snapshot(&f.repo).await;
    let good: (&[u8], &[u8]) = (b"Owner", b"valid");
    let requests: [(&[u8], &[u8]); 5] = [
        (b"", good.1),
        (b"Ow\0ner", good.1),
        (b"\xff", good.1),
        (good.0, b"com\0ment"),
        (good.0, b"\xfe\xff"),
    ];
    for (scope, name) in [
        (PathScope::Private, "private"),
        (PathScope::Shared, "shared"),
    ] {
        for (actor, comment) in requests {
            let error = f
                .owner
                .commit_private_tracked_files(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &f.view,
                        paths: &["a", "b"],
                        scope,
                        actor,
                        comment,
                        date: b"2026-11-20T00:00:01",
                    },
                    limits(),
                    tracking(),
                )
                .await
                .err()
                .unwrap();
            assert_eq!(
                error.to_string(),
                format!("unsupported {name} recording request"),
                "{actor:?} {comment:?}"
            );
        }
    }
    assert_eq!(snapshot(&f.repo).await, before);
}

#[tokio::test]
/// Metadata and mtime-only requests are checked while preserving complete database state.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit for exact NoChange behavior.
/// # Panics
/// Panics if any native value/counter/classification changes or malformed metadata passes.
async fn nochange_and_metadata_refusals_preserve_every_table() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let old = without_stamp(snapshot(&f.repo).await);
    let view = f.view.clone();
    // Rewriting identical bytes changes the observation time without a content edit.
    std::fs::write(f.root.join("a"), b"a1").unwrap();
    let written = std::fs::metadata(f.root.join("a")).unwrap().mtime();
    match f
        .record(&["b", "a"], b"2026-11-20T00:00:02", b"checked no-op")
        .await
        .unwrap()
    {
        PrivateRecordingOutcome::NoChange { view: actual } => assert_eq!(actual, view),
        _ => panic!("unexpected change"),
    }
    // The commit with no change stores the new time of a, and the racy stamp, and
    // changes nothing else.
    let before = snapshot(&f.repo).await;
    let mut now = without_stamp(before.clone());
    let mut was = old;
    for tables in [&mut now, &mut was] {
        tables.retain(|(name, _)| name != "g_vfile");
    }
    assert_eq!(now, was);
    assert_eq!(
        rows(&f.repo, "SELECT mtime FROM g_vfile WHERE pathname='a'").await,
        vec![vec![Value::Integer(written)]]
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*) FROM g_vvar WHERE name='racy-stamp'"
        )
        .await,
        vec![vec![Value::Integer(1)]]
    );
    for (date, comment) in [
        (b"2026-11-20T00:00:01".as_slice(), b"bad date".as_slice()),
        (b"invalid", b"bad date"),
        (b"2026-11-20T00:00:02", b"\0"),
    ] {
        assert!(f.record(&["a", "b"], date, comment).await.is_err());
    }
    for actor in [b"".as_slice(), b"\0".as_slice(), b"\xff".as_slice()] {
        assert!(
            f.owner
                .commit_private_tracked_files(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &f.view,
                        paths: &["a", "b"],
                        scope: PathScope::Private,
                        actor,
                        comment: b"valid",
                        date: b"2026-11-20T00:00:02"
                    },
                    limits(),
                    tracking()
                )
                .await
                .is_err()
        );
    }
    assert_eq!(snapshot(&f.repo).await, before);
}

#[tokio::test]
/// Mode-only change creates a manifest and primary/auxiliary links without replacing content.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit for exact mode-only behavior.
/// # Panics
/// Panics on native identity or projection regression.
async fn mode_only_retains_payload_receipt_and_uses_zero_auxiliary_parent_content() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let payload=rows(&f.repo,"SELECT b.rid,b.uuid,b.rcvid,b.content FROM blob b WHERE b.rid IN(SELECT rid FROM g_vfile) ORDER BY b.rid").await;
    std::fs::set_permissions(f.root.join("a"), std::fs::Permissions::from_mode(0o755)).unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    assert_eq!(rows(&f.repo,"SELECT b.rid,b.uuid,b.rcvid,b.content FROM blob b WHERE b.rid IN(SELECT rid FROM g_vfile) ORDER BY b.rid").await,payload);
    assert_eq!(rows(&f.repo,"SELECT pid=fid,isaux,mperm FROM mlink WHERE mid=(SELECT rid FROM blob ORDER BY rid DESC LIMIT 1) ORDER BY isaux").await,vec![vec![Value::Integer(1),Value::Integer(0),Value::Integer(1)],vec![Value::Integer(0),Value::Integer(1),Value::Integer(1)]]);
}

#[tokio::test]
/// A manifest over the parser input ceiling is refused with its own message before
/// the commit reads a file, and the refusal changes no table. One tracked file is
/// missing, so the missing-file check would give another refusal. A removed file,
/// unlike one with no read permission, is missing for root too.
/// # Panics
/// Panics if the commit passes, gives another message, or changes a table.
async fn a_manifest_over_the_input_ceiling_is_refused_and_changes_no_table() {
    let mut f = Fixture::new().await;
    let names: Vec<String> = (0..10).map(|i| format!("{i:0>200}")).collect();
    for name in &names {
        std::fs::write(f.root.join(name), name.as_bytes()).unwrap();
    }
    let added: Vec<&str> = names.iter().map(String::as_str).collect();
    f.view = f
        .owner
        .add_files("work", &added, &f.view, limits(), tracking())
        .await
        .unwrap();
    let mut paths = vec!["a", "b"];
    paths.extend(added.iter().copied());
    f.private(&paths).await;
    let before = snapshot(&f.repo).await;
    let gone = f.root.join(&names[0]);
    std::fs::remove_file(&gone).unwrap();
    let mut small = limits();
    small.parser.input_bytes = 2048;
    let error = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &f.view,
                paths: &paths,
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"too large",
                date: b"2026-11-20T00:00:01",
            },
            small,
            tracking(),
        )
        .await
        .unwrap_err();
    let (start, end) = (
        "the check-in manifest of 12 files needs at least ",
        " bytes, more than the 2048 bytes of one manifest",
    );
    let needed = error
        .operation
        .strip_prefix(start)
        .and_then(|rest| rest.strip_suffix(end))
        .unwrap_or_else(|| panic!("{}", error.operation));
    assert!(needed.parse::<usize>().unwrap() > 2048);
    assert_eq!(snapshot(&f.repo).await, before);
}

#[tokio::test]
/// A commit trusts the stored content of a file that it carries forward, and the
/// full proof checks that content.
/// # Panics
/// Panics if the commit over a corrupt unchanged row fails, or the proof admits it.
async fn commit_trusts_carried_content_and_verify_refuses_it() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    mutate(
        &f.repo,
        "UPDATE blob SET content=X'00000002789c' WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a')",
    )
    .await;
    f.owner = LocalOwnerRepository::open(&f.repo, limits()).await.unwrap();
    std::fs::write(f.root.join("b"), b"b2").unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    assert!(f.owner.verify(limits()).await.is_err());
}

#[tokio::test]
/// Paths added after a recording remain unselected; reusing existing payloads preserves `rcvid`.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit for recorded-plus-pending admission and dedup behavior.
/// # Panics
/// Panics on implicit future scope, premature writes or changed existing provenance.
async fn recorded_plus_new_unselected_then_dedup_recording() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let original=rows(&f.repo,"SELECT b.rid,b.uuid,b.rcvid,b.content FROM blob b JOIN g_vfile v ON v.rid=b.rid WHERE v.pathname='a'").await;
    std::fs::write(f.root.join("c"), b"a1").unwrap();
    f.view = f
        .owner
        .add_files("work", &["c"], &f.view, limits(), tracking())
        .await
        .unwrap();
    f.owner = LocalOwnerRepository::open(&f.repo, limits()).await.unwrap();
    assert_eq!(
        f.owner.checkout_view("work", limits()).await.unwrap(),
        f.view
    );
    let before = snapshot(&f.repo).await;
    assert!(
        f.record(&["a", "b", "c"], b"2026-11-20T00:00:02", b"unselected")
            .await
            .is_err()
    );
    assert!(
        f.record(&["a", "b"], b"2026-11-20T00:00:02", b"partial")
            .await
            .is_err()
    );
    assert_eq!(snapshot(&f.repo).await, before);
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM g_path_scope WHERE path='c'").await,
        vec![vec![Value::Integer(0)]]
    );
    assert_eq!(
        rows(&f.repo, "SELECT count(*) FROM g_pending_path").await,
        vec![vec![Value::Integer(0)]]
    );
    f.private(&["c"]).await;
    f.changed(&["c", "a", "b"], b"2026-11-20T00:00:02").await;
    assert_eq!(rows(&f.repo,"SELECT b.rid,b.uuid,b.rcvid,b.content FROM blob b JOIN g_vfile v ON v.rid=b.rid WHERE v.pathname='a'").await,original);
    assert_eq!(
        rows(
            &f.repo,
            "SELECT a.rid=c.rid FROM g_vfile a,g_vfile c WHERE a.pathname='a' AND c.pathname='c'"
        )
        .await,
        vec![vec![Value::Integer(1)]]
    );
}

#[tokio::test]
/// Reusing public S bytes as opaque file content preserves public classification and receipt.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit for classification-preserving native dedup.
/// # Panics
/// Panics on private promotion or changed public blob provenance.
async fn public_payload_reuse_does_not_reclassify_native_identity() {
    let mut f = Fixture::new().await;
    let shared = f.view.shared_head.clone();
    let bytes = f
        .owner
        .read_content(&shared, limits().content)
        .await
        .unwrap();
    std::fs::write(f.root.join("a"), bytes).unwrap();
    let original = rows(
        &f.repo,
        "SELECT rid,uuid,rcvid,content FROM blob ORDER BY rid",
    )
    .await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    assert_eq!(rows(&f.repo,"SELECT rid,uuid,rcvid,content FROM blob WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a')").await,original);
    assert_eq!(
        rows(
            &f.repo,
            "SELECT count(*) FROM private WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a')"
        )
        .await,
        vec![vec![Value::Integer(0)]]
    );
    assert_eq!(
        f.owner
            .shared_view()
            .read_content(&shared, limits().content)
            .await
            .unwrap(),
        std::fs::read(f.root.join("a")).unwrap()
    );
}

#[tokio::test]
/// Every one of the seven public expectation fields participates in no-op admission.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after stale expectation refusals preserve all native tables.
/// # Panics
/// Panics if a stale or foreign field is ignored.
async fn stale_each_of_all_seven_expectation_fields_refuses_even_nochange() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let before = snapshot(&f.repo).await;
    for field in 0..7 {
        let mut wanted = f.view.clone();
        match field {
            0 => wanted.repository_id.push('x'),
            1 => wanted.checkout_id.push('x'),
            2 => wanted.registered_root.push("foreign"),
            3 => wanted.shared_head = "0".repeat(64),
            4 => wanted.combined_head = None,
            5 => wanted.generation += 1,
            _ => wanted.pending_version += 1,
        };
        assert!(
            f.owner
                .commit_private_tracked_files(
                    "work",
                    PrivateRecordingRequest {
                        clock: None,
                        hash_every_file: false,
                        expected: &wanted,
                        paths: &["a", "b"],
                        scope: PathScope::Private,
                        actor: b"Owner",
                        comment: b"no-op",
                        date: b"2026-11-20T00:00:02"
                    },
                    limits(),
                    tracking()
                )
                .await
                .is_err()
        );
    }
    assert_eq!(snapshot(&f.repo).await, before);
}

#[tokio::test]
/// Partial, duplicate and unselected requests, and a private or shared request over
/// a mixed set of scopes, never produce canonical rows.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after complete pre-mutation refusal controls.
/// # Panics
/// Panics on unsupported-scope acceptance or database mutation.
async fn selection_and_explicit_scope_refusals_are_atomic() {
    let mut f = Fixture::new().await;
    let before = snapshot(&f.repo).await;
    assert!(
        f.record(&["a", "b"], b"2026-11-20T00:00:01", b"unselected")
            .await
            .is_err()
    );
    assert_eq!(snapshot(&f.repo).await, before);
    f.private(&["a"]).await;
    let before = snapshot(&f.repo).await;
    for paths in [
        &["a"][..],
        &["a", "a"][..],
        &["a", "b"][..],
        &["a", "b", "unknown"][..],
    ] {
        assert!(
            f.record(paths, b"2026-11-20T00:00:01", b"bad set")
                .await
                .is_err()
        );
    }
    assert_eq!(snapshot(&f.repo).await, before);
    f.view = f
        .owner
        .select_path_scopes(
            "work",
            &f.view,
            &[PathScopeSelection {
                path: "b".into(),
                scope: PathScope::Shared,
            }],
            limits(),
            tracking(),
        )
        .await
        .unwrap();
    // A request over a mixed set records the files of its scope. The private commit
    // records `a`, and the shared commit after it records `b` and the private check-in
    // that includes it.
    let PrivateRecordingOutcome::Recorded {
        view,
        changed,
        paired,
        ..
    } = f
        .record(&["a", "b"], b"2026-11-20T00:00:01", b"mixed")
        .await
        .unwrap()
    else {
        panic!("the private commit recorded nothing");
    };
    assert_eq!((changed.as_slice(), paired), (&["a".to_owned()][..], None));
    f.view = view;
    let PrivateRecordingOutcome::Recorded {
        view,
        changed,
        paired,
        native_name,
        withdrawn,
    } = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &f.view,
                paths: &["a", "b"],
                scope: PathScope::Shared,
                actor: b"Owner",
                comment: b"shared",
                date: b"2026-11-20T00:00:02",
            },
            limits(),
            tracking(),
        )
        .await
        .unwrap()
    else {
        panic!("the shared commit recorded nothing");
    };
    assert_eq!(changed, ["b"]);
    assert!(withdrawn.is_empty());
    assert_eq!(view.shared_head, native_name);
    assert_eq!(view.combined_head, paired);
    f.owner.verify(limits()).await.unwrap();
}

#[tokio::test]
/// Missing files and a second file over its read or content ceiling retain the admitted head.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after descriptor and per-file ceiling refusals, each after file `a` is stored.
/// # Panics
/// Panics if any refused request leaves content, counters or metadata behind.
async fn capture_and_per_file_ceiling_failures_are_atomic() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let before = snapshot(&f.repo).await;
    // File `a` has 2 bytes and file `b` 3, so only `b` is over each ceiling.
    let mut small = tracking();
    small.retained_bytes = 2;
    assert!(
        f.owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &f.view,
                    paths: &["a", "b"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"over batch",
                    date: b"2026-11-20T00:00:01"
                },
                limits(),
                small
            )
            .await
            .is_err()
    );
    let mut small = limits();
    small.content.max_output_bytes = 2;
    assert!(
        f.owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &f.view,
                    paths: &["a", "b"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"work",
                    date: b"2026-11-20T00:00:01"
                },
                small,
                tracking()
            )
            .await
            .is_err()
    );
    std::fs::remove_file(f.root.join("b")).unwrap();
    assert!(
        f.record(&["a", "b"], b"2026-11-20T00:00:01", b"missing")
            .await
            .is_err()
    );
    assert_eq!(snapshot(&f.repo).await, before);
    // The read ceiling bounds each file, not the sum. Files of 2 and 3 bytes pass under 3.
    std::fs::write(f.root.join("b"), b"\0\xff\n").unwrap();
    let mut each = tracking();
    each.retained_bytes = 3;
    let outcome = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &f.view,
                paths: &["a", "b"],
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"each file fits",
                date: b"2026-11-20T00:00:01",
            },
            limits(),
            each,
        )
        .await
        .unwrap();
    assert!(matches!(outcome, PrivateRecordingOutcome::Recorded { .. }));
}

/// The number of tests that split the 22 projection and bookkeeping corruptions.
const PROJECTION_PARTS: usize = 4;

/// Enumerate independent projection, provenance, scope and checkout corruptions.
/// # Arguments
/// * `part` - The share of the 22 projection and bookkeeping corruptions, below `PROJECTION_PARTS`. Each case gets its own fixture.
/// # Returns
/// Unit after the full proof refuses each independently produced fixture without repair.
/// # Panics
/// Panics if the full proof admits or repairs any unsupported exact-state mutation, or
/// if open refuses a changed link row.
async fn every_native_projection_and_bookkeeping_surface_rejects_corruption(part: usize) {
    for sql in shares::share(
        vec![
            "UPDATE plink SET isprim=0",
            "UPDATE plink SET baseid=pid",
            "DELETE FROM mlink",
            "UPDATE mlink SET pid=-1",
            "UPDATE mlink SET isaux=1",
            "UPDATE mlink SET mperm=2",
            "UPDATE filename SET name='wrong' WHERE name='a'",
            "UPDATE event SET uid=0 WHERE objid<>1",
            "UPDATE tagxref SET srcid=0 WHERE rid<>1",
            "DELETE FROM leaf WHERE rid<>1",
            "INSERT INTO unclustered SELECT rid FROM private LIMIT 1",
            "INSERT INTO unsent VALUES(1)",
            "DELETE FROM private",
            "UPDATE blob SET rcvid=1 WHERE rid<>1",
            "UPDATE rcvfrom SET uid=1 WHERE rcvid>1",
            "UPDATE rcvfrom SET nonce='unexpected' WHERE rcvid>1",
            "INSERT INTO rcvfrom(uid,mtime) VALUES(0,julianday('now'))",
            "UPDATE g_vfile SET mrid=0",
            "UPDATE g_vfile SET vid=1",
            "DELETE FROM g_path_scope WHERE path='a'",
            "UPDATE g_vvar SET value='1/00000000000000000000000000000000' WHERE name='fingerprint'",
            "UPDATE g_checkout SET generation=generation+1",
            "DELETE FROM blob WHERE uuid=(SELECT combined_head FROM g_checkout)",
        ],
        part,
        PROJECTION_PARTS,
    ) {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp, owner, repo, ..
        } = f;
        drop(owner);
        mutate(&repo, sql).await;
        let corrupt = snapshot(&repo).await;
        let (opened, message) = proof::verify_refusal(&repo, limits()).await;
        proof::assert_refusal(sql, &message);
        // Open reads no link row, so only the full proof sees a changed link.
        if sql.contains("plink") || sql.contains("mlink") {
            assert!(opened, "{sql}");
        }
        assert_eq!(snapshot(&repo).await, corrupt, "repaired {sql}");
    }
}

#[tokio::test]
/// Stock `fossil push` and `fossil sync` delete the `unsent` rows that they sent or
/// considered. The full proof admits an `unsent` table that holds any subset of its
/// replay rows. A later commit, and the full proof after it, still pass.
async fn the_full_proof_admits_unsent_rows_that_a_push_removed() {
    for sql in [
        "DELETE FROM unsent",
        "DELETE FROM unsent WHERE rid=(SELECT min(rid) FROM unsent)",
    ] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp,
            owner,
            repo,
            root,
            ..
        } = f;
        drop(owner);
        mutate(&repo, sql).await;
        let before = snapshot(&repo).await;
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        owner.verify(limits()).await.unwrap();
        drop(owner);
        assert_eq!(snapshot(&repo).await, before, "{sql}");
        std::fs::write(root.join("a"), b"a2").unwrap();
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        let view = owner.checkout_view("work", limits()).await.unwrap();
        owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a", "b"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"after push",
                    date: b"2026-11-20T00:00:02",
                },
                limits(),
                tracking(),
            )
            .await
            .unwrap();
        owner.verify(limits()).await.unwrap();
    }
}

#[tokio::test]
/// A commit checks every field of the tracked rows that it reads, and that the tables
/// that must stay empty are empty. So it refuses each changed tracked row and a
/// pending remove, changes no byte, and never stores a check-in that the full proof
/// would then refuse. The full proof refuses each change too.
async fn commit_refuses_changed_tracked_rows_and_pending_paths() {
    for sql in [
        "UPDATE g_vfile SET chnged=1",
        "UPDATE g_vfile SET deleted=1 WHERE pathname='a'",
        "UPDATE g_vfile SET islink=1",
        "UPDATE g_vfile SET origname='z'",
        "UPDATE g_vfile SET mhash='x'",
        "UPDATE g_vfile SET id=id+10",
        "UPDATE g_vfile SET vid=vid+100",
        "UPDATE g_vfile SET mrid=0",
        "UPDATE g_vfile SET mtime='x'",
        "INSERT INTO g_pending_path(checkout_id,path,action,selected_scope) VALUES('work','a','remove','private')",
    ] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp,
            owner,
            repo,
            root,
            ..
        } = f;
        drop(owner);
        mutate(&repo, sql).await;
        let before = snapshot(&repo).await;
        std::fs::write(root.join("a"), b"a2").unwrap();
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        let view = owner.checkout_view("work", limits()).await.unwrap();
        let commit = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a", "b"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"after",
                    date: b"2026-11-20T00:00:02",
                },
                limits(),
                tracking(),
            )
            .await;
        drop(owner);
        assert_eq!(snapshot(&repo).await, before, "{sql}");
        let (opened, proof) = proof::verify_refusal(&repo, limits()).await;
        assert!(opened, "{sql}");
        // The commit refuses with the same message as the full proof, so the check
        // that refuses is the one for the changed fact.
        assert_eq!(
            commit.err().map(|error| error.to_string()),
            Some(proof),
            "{sql}"
        );
    }
}

#[tokio::test]
/// Share 0 of the projection and bookkeeping corruptions.
/// # Panics
/// Panics as the shared body does.
async fn every_native_projection_and_bookkeeping_surface_rejects_corruption_0() {
    every_native_projection_and_bookkeeping_surface_rejects_corruption(0).await;
}

#[tokio::test]
/// Share 1 of the projection and bookkeeping corruptions.
/// # Panics
/// Panics as the shared body does.
async fn every_native_projection_and_bookkeeping_surface_rejects_corruption_1() {
    every_native_projection_and_bookkeeping_surface_rejects_corruption(1).await;
}

#[tokio::test]
/// Share 2 of the projection and bookkeeping corruptions.
/// # Panics
/// Panics as the shared body does.
async fn every_native_projection_and_bookkeeping_surface_rejects_corruption_2() {
    every_native_projection_and_bookkeeping_surface_rejects_corruption(2).await;
}

#[tokio::test]
/// Share 3 of the projection and bookkeeping corruptions.
/// # Panics
/// Panics as the shared body does.
async fn every_native_projection_and_bookkeeping_surface_rejects_corruption_3() {
    every_native_projection_and_bookkeeping_surface_rejects_corruption(3).await;
}

/// Borrow the fixture's selected SQL engine for independent parser validation.
struct FixtureDates(libsql::Connection);
impl gossil::artifact::DateProvider for FixtureDates {
    /// Convert a native date using the same provider without recording admission.
    /// # Arguments
    /// * `token` - Exact optional native date bytes.
    /// # Returns
    /// Provider-native Julian day or unavailable conversion.
    /// # Errors
    /// Retains SQL, missing-row and invalid-type failures.
    async fn julianday(
        &self,
        token: Option<&[u8]>,
    ) -> Result<Option<f64>, gossil::artifact::DateProviderError> {
        async {
            let value = token.map_or(Value::Null, |t| Value::Blob(t.to_vec()));
            let mut rows = self
                .0
                .query("SELECT julianday(CAST(?1 AS TEXT))", [value])
                .await?;
            let row = rows
                .next()
                .await?
                .ok_or_else(|| std::io::Error::other("missing date"))?;
            match row.get_value(0)? {
                Value::Null => Ok(None),
                Value::Real(day) => Ok(Some(day)),
                _ => Err(Box::<dyn std::error::Error + Send + Sync>::from(
                    std::io::Error::other("invalid date type"),
                )),
            }
        }
        .await
        .map_err(gossil::artifact::DateProviderError)
    }
}

/// Read the independently retained full manifest without consulting its projections.
/// # Arguments
/// * `repo` - Closed fixture database.
/// * `name` - Exact existing manifest identity.
/// # Returns
/// UTF-8 full native manifest, independently decompressed from its stored envelope.
/// # Panics
/// Panics on missing content, wrong types or invalid native compression.
async fn fixture_manifest(repo: &Path, name: &str) -> String {
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let conn = db.connect().unwrap();
    let mut result = conn
        .query("SELECT content FROM blob WHERE uuid=?1", [name])
        .await
        .unwrap();
    let packed: Vec<u8> = result.next().await.unwrap().unwrap().get(0).unwrap();
    assert!(result.next().await.unwrap().is_none());
    let gossil::compression::Unpacked::Bytes(bytes) =
        gossil::compression::unpack(&packed, 1 << 20).unwrap()
    else {
        panic!("full manifest envelope");
    };
    String::from_utf8(bytes).unwrap()
}

/// Store every artifact of a closed fixture in full, as `fossil rebuild` without
/// deltas would, so that a case can rewrite one artifact without breaking another.
/// # Arguments
/// * `repo` - Closed fixture repository.
/// # Panics
/// Panics if a delta does not apply.
async fn store_in_full(repo: &Path) {
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let conn = db.connect().unwrap();
    let unpack = |packed: &[u8]| match gossil::compression::unpack(packed, 1 << 20).unwrap() {
        gossil::compression::Unpacked::Bytes(bytes) => bytes,
        gossil::compression::Unpacked::NoPayload => panic!("empty envelope"),
    };
    loop {
        // A delta whose source is full applies at once; repeat until none is left.
        let mut found = conn
            .query(
                "SELECT d.rid,t.content,s.content FROM delta d JOIN blob t ON t.rid=d.rid JOIN blob s ON s.rid=d.srcid WHERE d.srcid NOT IN(SELECT rid FROM delta) LIMIT 1",
                (),
            )
            .await
            .unwrap();
        let Some(row) = found.next().await.unwrap() else {
            break;
        };
        let rid: i64 = row.get(0).unwrap();
        let delta = unpack(&row.get::<Vec<u8>>(1).unwrap());
        let source = unpack(&row.get::<Vec<u8>>(2).unwrap());
        drop(found);
        let bytes =
            gossil::delta::apply(&source, &delta, gossil::delta::Limits::default()).unwrap();
        conn.execute(
            "UPDATE blob SET content=?1 WHERE rid=?2",
            vec![
                Value::Blob(gossil::compression::pack(&bytes, -1).unwrap()),
                Value::Integer(rid),
            ],
        )
        .await
        .unwrap();
        conn.execute("DELETE FROM delta WHERE rid=?1", vec![Value::Integer(rid)])
            .await
            .unwrap();
    }
}

/// Replace only the selected fixture manifest and its checkout selection identity.
/// # Arguments
/// * `repo` - Closed independently mutated fixture.
/// * `old` - Exact original selected manifest name.
/// * `body` - Complete pre-Z native cards authored by the negative control.
/// * `sha1` - Whether the control tests the unsupported private SHA1 policy.
/// # Returns
/// Unit after parser-valid bytes, checksum, envelope and selection are installed.
/// # Panics
/// Panics if the fixture is syntactically invalid or its target identity is not unique.
async fn replace_fixture_manifest(repo: &Path, old: &str, body: &str, sha1: bool) {
    let checksum = gossil::content_hash::hex(&gossil::artifact_checksum::md5(body.as_bytes()));
    let bytes = format!("{body}Z {checksum}\n").into_bytes();
    let name = if sha1 {
        gossil::content_hash::hex(&gossil::content_hash::sha1(&bytes))
    } else {
        gossil::content_hash::hex(&gossil::content_hash::sha3(&bytes, 256).unwrap())
    };
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let conn = db.connect().unwrap();
    gossil::artifact::parse_artifact(&bytes, limits().parser, &FixtureDates(conn.clone()))
        .await
        .unwrap();
    let packed = gossil::compression::pack(&bytes, -1).unwrap();
    assert_eq!(
        conn.execute(
            "UPDATE blob SET uuid=?1,size=?2,content=?3 WHERE uuid=?4",
            vec![
                Value::Text(name.clone()),
                Value::Integer(bytes.len() as i64),
                Value::Blob(packed),
                Value::Text(old.into())
            ]
        )
        .await
        .unwrap(),
        1
    );
    assert_eq!(
        conn.execute(
            "UPDATE g_checkout SET combined_head=?1 WHERE combined_head=?2",
            vec![Value::Text(name.clone()), Value::Text(old.into())]
        )
        .await
        .unwrap(),
        1
    );
    // The cheap checks of open compare the checkout key with the head, so the key
    // follows the new name too.
    assert_eq!(
        conn.execute(
            "UPDATE g_vvar SET value=?1 WHERE name='checkout-hash' AND value=?2",
            vec![Value::Text(name), Value::Text(old.into())]
        )
        .await
        .unwrap(),
        1
    );
}

/// The number of tests that split the 8 parser-valid unsupported histories.
const PARSER_PARTS: usize = 3;

/// Parser-valid native artifacts outside the private family are refused without repair.
/// # Arguments
/// * `part` - The share of the 8 parser-valid unsupported histories, below `PARSER_PARTS`. Each case gets its own fixture.
/// # Returns
/// Unit after every independent family violation reaches its exact intended guard.
/// # Panics
/// Panics on parser failure, an earlier unexpected refusal, history that the full
/// proof admits, a commit on a parent that it can refuse, or mutation.
async fn parser_valid_unsupported_histories_refuse_without_repair(part: usize) {
    for (case, expected) in shares::share(
        vec![
            ("sha1", "recording manifest hash policy"),
            ("parents", "recording exact paired parents"),
            (
                "mode",
                "the version holds the symlink \"a\", and Gossil does not support symlinks",
            ),
            // Only a check-in of stock Fossil may rename a file. Gossil writes no prior
            // name, so a check-in with a receipt that renames one is not its manifest.
            ("rename", "recording noncanonical full manifest"),
            ("date", "recording SQL parent date ordering"),
            (
                "unchanged",
                "recording unchanged historical commit unsupported",
            ),
            // A check-in may now leave a file out, but this forged one keeps the
            // projections and the tracked row of the file that it drops.
            ("deletion", "recording native projection differs"),
            ("extra-card", "recording noncanonical full manifest"),
        ],
        part,
        PARSER_PARTS,
    ) {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        let previous = f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        std::fs::write(f.root.join("a"), b"a2").unwrap();
        let current = f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
        let Fixture {
            _temp,
            owner,
            repo,
            root,
            view,
        } = f;
        drop(owner);
        // The neighboring unmodified two-commit fixture must remain admissible.
        drop(LocalOwnerRepository::open(&repo, limits()).await.unwrap());
        // The commit stored the previous manifest as a delta of the current one. Store
        // it in full, so that it keeps its bytes when the case rewrites the current one.
        store_in_full(&repo).await;
        let original = fixture_manifest(&repo, &current).await;
        let prior = fixture_manifest(&repo, &previous).await;
        let mut cards: Vec<String> = original
            .lines()
            .filter(|line| !line.starts_with("Z "))
            .map(str::to_owned)
            .collect();
        match case {
            "sha1" => (),
            "parents" => {
                let line = cards
                    .iter_mut()
                    .find(|line| line.starts_with("P "))
                    .unwrap();
                *line = format!("P {} {previous}", view.shared_head);
            }
            "mode" | "rename" => {
                let line = cards
                    .iter_mut()
                    .find(|line| line.starts_with("F a "))
                    .unwrap();
                line.push_str(if case == "mode" { " l" } else { " x old-a" });
            }
            "date" => {
                *cards
                    .iter_mut()
                    .find(|line| line.starts_with("D "))
                    .unwrap() = "D 2026-11-20T00:00:01".into()
            }
            "unchanged" => {
                for line in cards.iter_mut().filter(|line| line.starts_with("F ")) {
                    let path = line.split_whitespace().nth(1).unwrap();
                    *line = prior
                        .lines()
                        .find(|old| old.starts_with(&format!("F {path} ")))
                        .unwrap()
                        .into();
                }
            }
            "deletion" => cards.retain(|line| !line.starts_with("F b ")),
            "extra-card" => {
                let at = cards
                    .iter()
                    .position(|line| line.starts_with("T "))
                    .unwrap();
                cards.insert(at, "R 00000000000000000000000000000000".into());
            }
            _ => unreachable!("enumerated fixture case"),
        }
        let body = format!("{}\n", cards.join("\n"));
        replace_fixture_manifest(&repo, &current, &body, case == "sha1").await;
        let before = snapshot(&repo).await;
        let files = [
            std::fs::read(root.join("a")).unwrap(),
            std::fs::read(root.join("b")).unwrap(),
        ];
        let modes = [
            std::fs::metadata(root.join("a"))
                .unwrap()
                .permissions()
                .mode(),
            std::fs::metadata(root.join("b"))
                .unwrap()
                .permissions()
                .mode(),
        ];
        let (opened, error) = proof::verify_refusal(&repo, limits()).await;
        assert_eq!((opened, error.as_str()), (true, expected), "case {case}");
        assert_eq!(snapshot(&repo).await, before, "repaired {case}");
        // A commit reads its parent manifest, so it refuses the changed one too.
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        let view = owner.checkout_view("work", limits()).await.unwrap();
        std::fs::write(root.join("a"), b"a3").unwrap();
        let commit = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a", "b"],
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"after",
                    date: b"2026-11-20T00:00:03",
                },
                limits(),
                tracking(),
            )
            .await;
        std::fs::write(root.join("a"), &files[0]).unwrap();
        drop(owner);
        // The commit checks its parent in full against the grandparent, so it refuses
        // every case and never builds on a parent that the full proof refuses. For the
        // forged deletion, it first finds the tracked row of b that the parent lacks.
        let expected = if case == "deletion" {
            "recording tracked/manifest mismatch"
        } else {
            expected
        };
        assert_eq!(
            commit.err().map(|error| error.to_string()).as_deref(),
            Some(expected),
            "case {case}"
        );
        assert_eq!(snapshot(&repo).await, before, "repaired {case}");
        assert_eq!(
            [
                std::fs::read(root.join("a")).unwrap(),
                std::fs::read(root.join("b")).unwrap()
            ],
            files
        );
        assert_eq!(
            [
                std::fs::metadata(root.join("a"))
                    .unwrap()
                    .permissions()
                    .mode(),
                std::fs::metadata(root.join("b"))
                    .unwrap()
                    .permissions()
                    .mode(),
            ],
            modes,
            "changed modes for {case}"
        );
    }
}

/// Rewrite one manifest of a closed fixture, and the parent card of each newer one.
///
/// Each newer manifest names its parent by hash, so the chain is rewritten from the
/// changed manifest to the newest, and the checkout selection follows the new name of
/// the newest.
/// # Arguments
/// * `repo` - Closed fixture whose artifacts are stored in full.
/// * `chain` - The names of the private check-ins, oldest first.
/// * `at` - The index in `chain` of the manifest to change.
/// * `edit` - The change to the cards of that manifest, without its Z card.
/// # Panics
/// Panics if a rewritten manifest does not parse or a name is not unique.
async fn rewrite_chain(repo: &Path, chain: &[String], at: usize, edit: impl Fn(&mut Vec<String>)) {
    let mut renamed: Option<(String, String)> = None;
    for (index, old) in chain.iter().enumerate().skip(at) {
        let mut cards: Vec<String> = fixture_manifest(repo, old)
            .await
            .lines()
            .filter(|line| !line.starts_with("Z "))
            .map(str::to_owned)
            .collect();
        if index == at {
            edit(&mut cards);
        }
        if let Some((from, to)) = &renamed {
            let line = cards
                .iter_mut()
                .find(|line| line.starts_with("P "))
                .unwrap();
            *line = line.replace(from.as_str(), to);
        }
        let newest = index + 1 == chain.len();
        let body = format!("{}\n", cards.join("\n"));
        if newest {
            replace_fixture_manifest(repo, old, &body, false).await;
            break;
        }
        let checksum = gossil::content_hash::hex(&gossil::artifact_checksum::md5(body.as_bytes()));
        let bytes = format!("{body}Z {checksum}\n").into_bytes();
        let name = gossil::content_hash::hex(&gossil::content_hash::sha3(&bytes, 256).unwrap());
        let db = libsql::Builder::new_local(repo).build().await.unwrap();
        let conn = db.connect().unwrap();
        let changed = conn
            .execute(
                "UPDATE blob SET uuid=?1,size=?2,content=?3 WHERE uuid=?4",
                vec![
                    Value::Text(name.clone()),
                    Value::Integer(bytes.len() as i64),
                    Value::Blob(gossil::compression::pack(&bytes, -1).unwrap()),
                    Value::Text(old.clone()),
                ],
            )
            .await
            .unwrap();
        assert_eq!(changed, 1);
        renamed = Some((old.clone(), name));
    }
}

#[tokio::test]
/// The proof checks every check-in against its parent while it walks the chain.
///
/// The walk reads the newest check-in first and checks each one when it reads its
/// parent, and the oldest one against the shared root. An extra card in the oldest
/// or in the middle manifest of three is refused by the proof, though each newer
/// manifest names the changed one as its parent. A page of the timeline checks no
/// manifest against its parent, so it still lists the whole chain.
/// # Panics
/// Panics if the proof admits a changed manifest or the page refuses the chain.
async fn the_proof_checks_each_older_check_in_against_its_parent() {
    for at in [0, 1] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        let mut chain = vec![f.changed(&["a", "b"], b"2026-11-20T00:00:01").await];
        for (n, content) in [(2, b"a2"), (3, b"a3")] {
            std::fs::write(f.root.join("a"), content).unwrap();
            let date = format!("2026-11-20T00:00:0{n}");
            chain.push(f.changed(&["a", "b"], date.as_bytes()).await);
        }
        let Fixture {
            _temp, owner, repo, ..
        } = f;
        drop(owner);
        store_in_full(&repo).await;
        rewrite_chain(&repo, &chain, at, |cards| {
            let at = cards
                .iter()
                .position(|line| line.starts_with("T "))
                .unwrap();
            cards.insert(at, "R 00000000000000000000000000000000".into());
        })
        .await;
        let (opened, error) = proof::verify_refusal(&repo, limits()).await;
        assert_eq!(
            (opened, error.as_str()),
            (true, "recording noncanonical full manifest"),
            "manifest {at}"
        );
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        let page = owner
            .recorded_timeline_page("work", 0, 0, limits())
            .await
            .unwrap();
        assert_eq!(page.len(), 4, "manifest {at}");
    }
}

#[tokio::test]
/// A commit checks a sole private check-in against the shared root.
///
/// The walk of a commit reads the selected check-in, and when its parent is the
/// shared root it checks it against that root. An extra card in the only private
/// manifest makes both the commit and the proof refuse, and the commit changes
/// nothing.
/// # Panics
/// Panics if the commit builds on the forged check-in or changes a row.
async fn a_commit_checks_a_sole_check_in_against_the_shared_root() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let only = f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let Fixture {
        _temp,
        owner,
        repo,
        root,
        ..
    } = f;
    drop(owner);
    let mut cards: Vec<String> = fixture_manifest(&repo, &only)
        .await
        .lines()
        .filter(|line| !line.starts_with("Z "))
        .map(str::to_owned)
        .collect();
    let at = cards
        .iter()
        .position(|line| line.starts_with("T "))
        .unwrap();
    cards.insert(at, "R 00000000000000000000000000000000".into());
    replace_fixture_manifest(&repo, &only, &format!("{}\n", cards.join("\n")), false).await;
    let before = snapshot(&repo).await;
    std::fs::write(root.join("a"), b"a2").unwrap();
    let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
    let view = owner.checkout_view("work", limits()).await.unwrap();
    let commit = owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["a", "b"],
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"after",
                date: b"2026-11-20T00:00:02",
            },
            limits(),
            tracking(),
        )
        .await;
    drop(owner);
    assert_eq!(
        commit.err().map(|error| error.to_string()).as_deref(),
        Some("recording noncanonical full manifest")
    );
    assert_eq!(snapshot(&repo).await, before);
    assert_eq!(
        proof::verify_refusal(&repo, limits()).await,
        (true, "recording noncanonical full manifest".to_owned())
    );
}

#[tokio::test]
/// Share 0 of the parser-valid unsupported histories.
/// # Panics
/// Panics as the shared body does.
async fn parser_valid_unsupported_histories_refuse_without_repair_0() {
    parser_valid_unsupported_histories_refuse_without_repair(0).await;
}

#[tokio::test]
/// Share 1 of the parser-valid unsupported histories.
/// # Panics
/// Panics as the shared body does.
async fn parser_valid_unsupported_histories_refuse_without_repair_1() {
    parser_valid_unsupported_histories_refuse_without_repair(1).await;
}

#[tokio::test]
/// Share 2 of the parser-valid unsupported histories.
/// # Panics
/// Panics as the shared body does.
async fn parser_valid_unsupported_histories_refuse_without_repair_2() {
    parser_valid_unsupported_histories_refuse_without_repair(2).await;
}

#[tokio::test]
/// Reject invalid provenance, fingerprints and tracked relationships even when their scalar values are valid.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after exact policy causes and complete table/working-byte preservation.
/// # Panics
/// Panics if a relationship is accepted, masked by another error or repaired.
async fn provenance_and_tracking_relationships_are_exact() {
    for (sql, expected) in [
        (
            "UPDATE blob SET rcvid=1 WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a')",
            "recording first-use receipt mismatch",
        ),
        // Open reads the checkout keys, and refuses a fingerprint that is not text.
        (
            "UPDATE g_vvar SET value=x'00' WHERE name='fingerprint'",
            "recording native checkout keys",
        ),
        (
            "UPDATE g_vvar SET value=NULL WHERE name='fingerprint'",
            "recording native checkout keys",
        ),
        (
            "UPDATE g_vfile SET rid=1,mrid=1 WHERE pathname='a'",
            "recording tracked/manifest mismatch",
        ),
        (
            "UPDATE g_vfile SET isexe=1 WHERE pathname='a'",
            "recording tracked/manifest mismatch",
        ),
        // The last checkout row, so the rows keep their keys. An add gives its rows the
        // order of the paths, so "b" holds the last row.
        (
            "DELETE FROM g_vfile WHERE pathname='b'",
            "recording selected file missing",
        ),
    ] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp,
            owner,
            repo,
            root,
            ..
        } = f;
        drop(owner);
        if sql.starts_with("DELETE") {
            mutate(&repo, "DELETE FROM g_path_scope WHERE path='b'").await;
        }
        mutate(&repo, sql).await;
        if sql.contains("value=x'") {
            assert_eq!(
                rows(
                    &repo,
                    "SELECT typeof(value) FROM g_vvar WHERE name='fingerprint'"
                )
                .await,
                vec![vec![Value::Text("blob".into())]]
            );
        }
        let before = snapshot(&repo).await;
        let files = [
            std::fs::read(root.join("a")).unwrap(),
            std::fs::read(root.join("b")).unwrap(),
        ];
        let (_, error) = proof::verify_refusal(&repo, limits()).await;
        assert_eq!(error, expected, "mutation {sql}");
        assert_eq!(snapshot(&repo).await, before);
        assert_eq!(
            [
                std::fs::read(root.join("a")).unwrap(),
                std::fs::read(root.join("b")).unwrap()
            ],
            files
        );
    }
}

#[tokio::test]
/// An authentic retained older checksum cannot select the latest private head.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after exact current witness/head/latest policy refusal.
/// # Panics
/// Panics if algorithm-valid historical witness is accepted as current authority.
async fn valid_old_fingerprint_is_rejected_for_current_private_head() {
    let mut f = Fixture::new().await;
    let old = rows(&f.repo, "SELECT value FROM g_vvar WHERE name='fingerprint'").await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let Value::Text(value) = &old[0][0] else {
        panic!("fingerprint type");
    };
    assert!(value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'/'));
    let Fixture {
        _temp, owner, repo, ..
    } = f;
    drop(owner);
    mutate(
        &repo,
        &format!("UPDATE g_vvar SET value='{value}' WHERE name='fingerprint'"),
    )
    .await;
    let before = snapshot(&repo).await;
    assert!(LocalOwnerRepository::open(&repo, limits()).await.is_err());
    assert_eq!(snapshot(&repo).await, before);
}

#[tokio::test]
/// Later lexically earlier paths retain persistent filename IDs during replay.
/// # Arguments
/// No arguments.
/// # Returns
/// Unit after exact native-key mlink projection, poststate validation and reopen.
/// # Panics
/// Panics if pathname ordering is mistaken for persistent native filename order.
async fn lexically_earlier_new_path_and_changed_old_path_keep_native_link_order() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("0"), b"new earlier pathname").unwrap();
    std::fs::write(f.root.join("a"), b"a2").unwrap();
    f.view = f
        .owner
        .add_files("work", &["0"], &f.view, limits(), tracking())
        .await
        .unwrap();
    f.private(&["0"]).await;
    f.changed(&["0", "a", "b"], b"2026-11-20T00:00:02").await;
    assert_eq!(
        rows(&f.repo, "SELECT fnid,name FROM filename ORDER BY fnid").await,
        vec![
            vec![Value::Integer(1), Value::Text("a".into())],
            vec![Value::Integer(2), Value::Text("b".into())],
            vec![Value::Integer(3), Value::Text("0".into())]
        ]
    );
    assert_eq!(rows(&f.repo,"SELECT fnid,isaux FROM mlink WHERE mid=(SELECT rid FROM blob ORDER BY rid DESC LIMIT 1) ORDER BY fnid,isaux").await,vec![vec![Value::Integer(1),Value::Integer(0)],vec![Value::Integer(1),Value::Integer(1)],vec![Value::Integer(3),Value::Integer(0)],vec![Value::Integer(3),Value::Integer(1)]]);
    let expected = f.view.clone();
    let Fixture {
        _temp,
        owner,
        repo,
        root,
        ..
    } = f;
    drop(owner);
    let mut reopened = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
    assert_eq!(
        reopened.checkout_view("work", limits()).await.unwrap(),
        expected
    );
    assert_eq!(
        std::fs::read(root.join("0")).unwrap(),
        b"new earlier pathname"
    );
    assert_eq!(std::fs::read(root.join("a")).unwrap(), b"a2");
}

/// Resolve a fixture's independently computed native name to its actual RID.
/// # Arguments
/// * `repo` - Fixture database.
/// * `name` - Known lowercase full native identity from authored bytes/output receipt.
/// # Returns
/// Its unique exact native RID, without consulting any projection under assertion.
/// # Panics
/// Panics if the identity is absent, ambiguous or malformed.
async fn fixture_rid(repo: &Path, name: &str) -> i64 {
    assert!(
        matches!(name.len(), 40 | 64)
            && name
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    let result = rows(repo, &format!("SELECT rid FROM blob WHERE uuid='{name}'")).await;
    let [row] = result.as_slice() else {
        panic!("fixture RID cardinality");
    };
    let [Value::Integer(id)] = row.as_slice() else {
        panic!("fixture RID type");
    };
    *id
}
/// Convert a separately selected SQL clock/date scalar to a finite Julian day.
/// # Arguments
/// * `repo` - Fixture selected SQL provider.
/// * `token` - Trusted test literal date, or now.
/// # Returns
/// Exact provider-native finite date value.
/// # Panics
/// Panics on unsupported test token, unavailable or nonfinite conversion.
async fn fixture_date(repo: &Path, token: &str) -> f64 {
    assert!(
        token == "now"
            || token
                .bytes()
                .all(|b| b.is_ascii_digit() || b"-:T.".contains(&b))
    );
    let result = rows(repo, &format!("SELECT julianday('{token}')")).await;
    let [row] = result.as_slice() else {
        panic!("fixture date cardinality");
    };
    let [Value::Real(date)] = row.as_slice() else {
        panic!("fixture date type");
    };
    assert!(date.is_finite());
    *date
}
/// Compare complete native rowsets with the pinned three-tree oracle contract.
/// # Arguments
/// * `f` - Fixture whose authored trees are a1/binary, a2/binary, a2/executable-binary/empty.
/// * `names` - Three actual manifest identities returned by successful recording.
/// * `clock_before` - Selected SQL clock independently sampled before recording starts.
/// * `clock_after` - Selected SQL clock independently sampled after all three recordings.
/// # Returns
/// Unit for complete native graph, metadata, classification and receipt equality.
/// # Panics
/// Panics on any extra/missing row, wrong type/NULL, native field or receipt policy.
/// Native IDs bind independently authored content identities; projections never
/// supply expected parent/content/mode/isaux/tag/event/classification values.
async fn assert_complete_three_tree_oracle(
    f: &Fixture,
    names: [&str; 3],
    clock_before: f64,
    clock_after: f64,
) {
    let hash =
        |bytes: &[u8]| gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap());
    let s = fixture_rid(&f.repo, &f.view.shared_head).await;
    let a1 = fixture_rid(&f.repo, &hash(b"a1")).await;
    let b = fixture_rid(&f.repo, &hash(b"\0\xff\n")).await;
    let a2 = fixture_rid(&f.repo, &hash(b"a2")).await;
    let empty = fixture_rid(&f.repo, &hash(b"")).await;
    let l1 = fixture_rid(&f.repo, names[0]).await;
    let l2 = fixture_rid(&f.repo, names[1]).await;
    let l3 = fixture_rid(&f.repo, names[2]).await;
    let d0 = fixture_date(&f.repo, "2026-11-20T00:00:00").await;
    let d1 = fixture_date(&f.repo, "2026-11-20T00:00:01").await;
    let d2 = fixture_date(&f.repo, "2026-11-20T00:00:02").await;
    let d3 = fixture_date(&f.repo, "2026-11-20T00:00:03").await;
    let i = Value::Integer;
    let real = Value::Real;
    let text = |s: &str| Value::Text(s.into());
    let null = Value::Null;
    assert_eq!(
        rows(
            &f.repo,
            "SELECT pid,cid,isprim,mtime,baseid FROM plink ORDER BY cid,isprim DESC"
        )
        .await,
        vec![
            vec![i(s), i(l1), i(1), real(d1), null.clone()],
            vec![i(l1), i(l2), i(1), real(d2), null.clone()],
            vec![i(s), i(l2), i(0), real(d2), null.clone()],
            vec![i(l2), i(l3), i(1), real(d3), null.clone()],
            vec![i(s), i(l3), i(0), real(d3), null.clone()]
        ]
    );
    assert_eq!(
        rows(
            &f.repo,
            "SELECT mid,fid,pmid,pid,fnid,pfnid,mperm,isaux FROM mlink ORDER BY mid,fnid,isaux"
        )
        .await,
        vec![
            vec![i(l1), i(a1), i(s), i(0), i(1), i(0), i(0), i(0)],
            vec![i(l1), i(b), i(s), i(0), i(2), i(0), i(0), i(0)],
            vec![i(l2), i(a2), i(l1), i(a1), i(1), i(0), i(0), i(0)],
            vec![i(l2), i(a2), i(s), i(0), i(1), i(0), i(0), i(1)],
            vec![i(l3), i(b), i(l2), i(b), i(2), i(0), i(1), i(0)],
            vec![i(l3), i(b), i(s), i(0), i(2), i(0), i(1), i(1)],
            vec![i(l3), i(empty), i(l2), i(0), i(3), i(0), i(0), i(0)],
            vec![i(l3), i(empty), i(s), i(0), i(3), i(0), i(0), i(1)]
        ]
    );
    assert_eq!(
        rows(&f.repo, "SELECT fnid,name FROM filename ORDER BY fnid").await,
        vec![
            vec![i(1), text("a")],
            vec![i(2), text("b")],
            vec![i(3), text("c")]
        ]
    );
    let events: Vec<_> = [
        (s, d0, "initial empty check-in"),
        (l1, d1, "fixture"),
        (l2, d2, "fixture"),
        (l3, d3, "fixture"),
    ]
    .into_iter()
    .map(|(rid, date, comment)| {
        vec![
            text("ci"),
            real(date),
            i(rid),
            null.clone(),
            null.clone(),
            null.clone(),
            null.clone(),
            text("Owner"),
            null.clone(),
            text(comment),
            null.clone(),
            real(date),
        ]
    })
    .collect();
    assert_eq!(rows(&f.repo,"SELECT type,mtime,objid,tagid,uid,bgcolor,euser,user,ecomment,comment,brief,omtime FROM event ORDER BY objid").await,events);
    let code = rows(&f.repo, "SELECT value FROM config WHERE name='server-code'").await;
    let Value::Text(code) = &code[0][0] else {
        panic!("replica type");
    };
    let branch = format!("gossil-private/{code}");
    let mut tags = vec![
        vec![i(8), i(2), i(s), i(s), text("trunk"), real(d0), i(s)],
        vec![i(12), i(2), i(s), i(s), null.clone(), real(d0), i(s)],
    ];
    for (rid, date) in [(l1, d1), (l2, d2), (l3, d3)] {
        for (tag, kind, value) in [
            (8, 2, text(&branch)),
            (12, 0, null.clone()),
            (13, 2, null.clone()),
        ] {
            tags.push(vec![
                i(tag),
                i(kind),
                i(rid),
                i(rid),
                value,
                real(date),
                i(rid),
            ]);
        }
    }
    assert_eq!(
        rows(
            &f.repo,
            "SELECT tagid,tagtype,srcid,origid,value,mtime,rid FROM tagxref ORDER BY rid,tagid"
        )
        .await,
        tags
    );
    assert_eq!(
        rows(&f.repo, "SELECT rid FROM leaf ORDER BY rid").await,
        vec![vec![i(s)], vec![i(l3)]]
    );
    let mut private = [a1, b, l1, a2, l2, empty, l3];
    private.sort_unstable();
    let private: Vec<_> = private.into_iter().map(|rid| vec![i(rid)]).collect();
    assert_eq!(
        rows(&f.repo, "SELECT rid FROM private ORDER BY rid").await,
        private
    );
    assert_eq!(
        rows(&f.repo, "SELECT rid FROM unsent ORDER BY rid").await,
        private
    );
    assert_eq!(
        rows(&f.repo, "SELECT rid FROM unclustered ORDER BY rid").await,
        vec![vec![i(s)]]
    );
    let mut provenance = vec![
        vec![i(s), i(1)],
        vec![i(a1), i(2)],
        vec![i(b), i(2)],
        vec![i(l1), i(2)],
        vec![i(a2), i(3)],
        vec![i(l2), i(3)],
        vec![i(empty), i(4)],
        vec![i(l3), i(4)],
    ];
    provenance.sort_by_key(|row| match row[0] {
        Value::Integer(id) => id,
        _ => unreachable!(),
    });
    assert_eq!(
        rows(&f.repo, "SELECT rid,rcvid FROM blob ORDER BY rid").await,
        provenance
    );
    let mut receipts = vec![vec![i(1), i(0), real(d0), null.clone(), null.clone()]];
    for id in 2..=4 {
        // Only unpredictable receipt time is sampled independently, then checked
        // against surrounding SQL clock observations. All remaining fields and
        // complete receipt cardinality are authored expectations.
        let clock = rows(
            &f.repo,
            &format!("SELECT mtime FROM rcvfrom WHERE rcvid={id}"),
        )
        .await;
        let [row] = clock.as_slice() else {
            panic!("operation clock cardinality");
        };
        let [Value::Real(time)] = row.as_slice() else {
            panic!("operation clock type");
        };
        assert!(time.is_finite() && *time >= clock_before && *time <= clock_after);
        receipts.push(vec![i(id), i(0), real(*time), null.clone(), null.clone()]);
    }
    assert_eq!(
        rows(
            &f.repo,
            "SELECT rcvid,uid,mtime,nonce,ipaddr FROM rcvfrom ORDER BY rcvid"
        )
        .await,
        receipts
    );
}

/// Find the least total decoded ceiling under which open, the checkout view and a
/// commit that changes nothing all succeed.
/// # Arguments
/// * `f` - The fixture, whose files match its last check-in.
/// * `date` - A date later than the last check-in.
/// # Returns
/// The least ceiling.
/// # Panics
/// Panics if the commit changes the history.
async fn least_ceiling(f: &Fixture, date: &[u8]) -> u64 {
    let (mut low, mut high) = (0_u64, 256 << 20);
    while high - low > 1 {
        let midpoint = low + (high - low) / 2;
        let mut bound = limits();
        bound.content.max_total_decoded_bytes = midpoint;
        let passed = match LocalOwnerRepository::open(&f.repo, bound).await {
            Err(_) => false,
            Ok(mut owner) => match owner.checkout_view("work", bound).await {
                Err(_) => false,
                Ok(view) => {
                    let outcome = owner
                        .commit_private_tracked_files(
                            "work",
                            PrivateRecordingRequest {
                                clock: None,
                                hash_every_file: false,
                                expected: &view,
                                paths: &["a", "b"],
                                scope: PathScope::Private,
                                actor: b"Owner",
                                comment: b"fixture",
                                date,
                            },
                            bound,
                            tracking(),
                        )
                        .await;
                    match outcome {
                        Ok(PrivateRecordingOutcome::NoChange { .. }) => true,
                        Ok(PrivateRecordingOutcome::Recorded { .. }) => panic!("recorded"),
                        Err(_) => false,
                    }
                }
            },
        };
        if passed {
            high = midpoint;
        } else {
            low = midpoint;
        }
    }
    high
}

#[tokio::test]
/// Open, the checkout view and commit charge the same at 3, 6 and 12 check-ins.
///
/// Open reads no history, the view reads the registration, and commit reads its
/// parent and grandparent only. So the least ceiling under which all three succeed
/// does not grow with the count of check-ins.
/// # Panics
/// Panics if a commit fails, or if the least ceiling changes with the count.
async fn open_view_and_commit_do_not_grow_with_checkins() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    let mut least = Vec::new();
    for n in 1..=12_u8 {
        std::fs::write(f.root.join("a"), [b'a', b'a' + n]).unwrap();
        f.changed(&["a", "b"], format!("2026-11-20T00:00:{n:02}").as_bytes())
            .await;
        if [3, 6, 12].contains(&n) {
            least.push(least_ceiling(&f, b"2026-11-20T00:00:59").await);
        }
    }
    assert!(least[0] > 0);
    // Values that the checks read as text, such as row numbers and receipt times,
    // vary by a few bytes. A charge that grew with the history would add at least a
    // manifest, about 200 bytes, at each step.
    let (min, max) = (least.iter().min().unwrap(), least.iter().max().unwrap());
    assert!(max - min <= 16, "{least:?}");
}

#[tokio::test]
/// A commit checks the receipt of its parent against the grandparent. So it refuses
/// a parent whose receipt does not follow the receipt of the grandparent, and changes
/// no byte. Open reads only the receipt of the head, so it admits the change. The full
/// proof refuses it with the same message, when its walk checks the parent.
async fn commit_refuses_a_parent_receipt_out_of_order() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("a"), b"a2").unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    let Fixture {
        _temp,
        owner,
        repo,
        root,
        ..
    } = f;
    drop(owner);
    // The first private check-in takes the receipt of the second.
    mutate(
        &repo,
        "UPDATE blob SET rcvid=(SELECT rcvid FROM blob WHERE rid=(SELECT objid FROM event WHERE type='ci' ORDER BY mtime DESC LIMIT 1)) WHERE rid=(SELECT objid FROM event WHERE type='ci' ORDER BY mtime DESC LIMIT 1 OFFSET 1)",
    )
    .await;
    let before = snapshot(&repo).await;
    std::fs::write(root.join("a"), b"a3").unwrap();
    let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
    let view = owner.checkout_view("work", limits()).await.unwrap();
    let commit = owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["a", "b"],
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"after",
                date: b"2026-11-20T00:00:03",
            },
            limits(),
            tracking(),
        )
        .await;
    drop(owner);
    assert_eq!(
        commit.err().map(|error| error.to_string()).as_deref(),
        Some("recording exact receipt sequence")
    );
    assert_eq!(snapshot(&repo).await, before);
    // The walk of the proof checks each check-in against its parent before the
    // replay checks the receipt of each file, so it gives the same refusal.
    assert_eq!(
        proof::verify_refusal(&repo, limits()).await,
        (true, "recording exact receipt sequence".to_owned())
    );
}

/// Give `size` bytes that do not compress.
/// # Arguments
/// * `seed` - A nonzero seed, so that two files differ.
/// * `size` - The length of the content.
/// # Returns
/// The bytes of a xorshift generator.
fn noise(seed: u64, size: usize) -> Vec<u8> {
    let mut state = seed;
    (0..size)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

/// Commit `paths` of the fixture under explicit ceilings.
/// # Arguments
/// * `f` - The fixture.
/// * `paths` - The complete tracked set.
/// * `limits` - The admission ceilings.
/// * `tracking` - The tracking ceilings.
/// * `second` - The second of the check-in date, later than each parent.
/// # Returns
/// The result of the commit.
async fn commit_all(
    f: &mut Fixture,
    paths: &[&str],
    limits: AdmissionLimits,
    tracking: TrackingLimits,
    second: u32,
) -> Result<PrivateRecordingOutcome, StorageError> {
    let date = format!("2026-11-20T00:00:{second:02}");
    f.owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &f.view,
                paths,
                scope: PathScope::Private,
                actor: b"Owner",
                comment: b"ceiling",
                date: date.as_bytes(),
            },
            limits,
            tracking,
        )
        .await
}

#[tokio::test]
/// `add` and `commit` refuse the same file with the same message, the smaller of the
/// read and output ceilings binds both, and an incompressible file at the ceiling is
/// stored when the stored ceiling is the packed bound. An envelope over the stored
/// ceiling and a tracked set over the path ceiling are refused plainly. No refusal
/// changes a table.
/// # Panics
/// Panics if a boundary passes or refuses on the wrong side, or a refusal changes a table.
async fn add_and_commit_agree_on_the_file_ceiling() {
    const CEILING: usize = 1 << 20;
    let mut f = Fixture::new().await;
    let mut bounds = limits();
    bounds.content.max_output_bytes = CEILING as u32;
    bounds.content.max_stored_bytes = gossil::compression::packed_bound(CEILING as u64);
    // The read ceiling is larger, so the output ceiling binds both commands.
    let wide = TrackingLimits {
        retained_bytes: 4 * CEILING as u64,
        ..tracking()
    };
    std::fs::write(f.root.join("big"), noise(7, CEILING)).unwrap();
    f.view = f
        .owner
        .add_files("work", &["big"], &f.view, bounds, wide)
        .await
        .unwrap();
    f.private(&["a", "b", "big"]).await;
    let paths = ["a", "b", "big"];
    let outcome = commit_all(&mut f, &paths, bounds, wide, 1).await.unwrap();
    let PrivateRecordingOutcome::Recorded { view, .. } = outcome else {
        panic!("expected a check-in");
    };
    f.view = view;
    let before = snapshot(&f.repo).await;
    let over = |path: &str| {
        format!(
            "the file \"{path}\" has 1048577 bytes, more than the 1048576 bytes that one file may have"
        )
    };
    std::fs::write(f.root.join("over"), noise(9, CEILING + 1)).unwrap();
    let error = f
        .owner
        .add_files("work", &["over"], &f.view, bounds, wide)
        .await
        .unwrap_err();
    assert_eq!(error.operation, over("over"));
    std::fs::write(f.root.join("big"), noise(11, CEILING + 1)).unwrap();
    let error = commit_all(&mut f, &paths, bounds, wide, 2)
        .await
        .unwrap_err();
    assert_eq!(error.operation, over("big"));
    assert_eq!(snapshot(&f.repo).await, before);
    // A stored ceiling below the envelope of incompressible bytes refuses plainly.
    std::fs::write(f.root.join("big"), noise(13, CEILING)).unwrap();
    let mut tight = bounds;
    tight.content.max_stored_bytes = CEILING as u64;
    let error = commit_all(&mut f, &paths, tight, wide, 2)
        .await
        .unwrap_err();
    assert!(
        error.operation.starts_with("the content ")
            && error.operation.ends_with(
                " of 1048576 bytes does not compress into the 1048576 bytes that one stored artifact may have"
            ),
        "{}",
        error.operation
    );
    assert_eq!(snapshot(&f.repo).await, before);
    // The path ceiling bounds the tracked set of add and of commit alike.
    std::fs::write(f.root.join("more"), b"more").unwrap();
    let three = TrackingLimits { paths: 3, ..wide };
    let error = f
        .owner
        .add_files("work", &["more"], &f.view, bounds, three)
        .await
        .unwrap_err();
    assert_eq!(
        error.operation,
        "the checkout would track 4 files, more than the 3 files that one checkout may track"
    );
    let two = TrackingLimits { paths: 2, ..wide };
    let error = commit_all(&mut f, &paths, bounds, two, 2)
        .await
        .unwrap_err();
    assert_eq!(
        error.operation,
        "the checkout tracks 3 files, more than the 2 files that one checkout may track"
    );
    assert_eq!(snapshot(&f.repo).await, before);
    // At the path ceiling, commit and add pass.
    let outcome = commit_all(&mut f, &paths, bounds, three, 2).await.unwrap();
    let PrivateRecordingOutcome::Recorded { view, changed, .. } = outcome else {
        panic!("expected a check-in");
    };
    // Only `big` differs from the parent, so only `big` is stored.
    assert_eq!(changed, ["big"]);
    f.view = view;
    let four = TrackingLimits { paths: 4, ..wide };
    f.owner
        .add_files("work", &["more"], &f.view, bounds, four)
        .await
        .unwrap();
}

#[tokio::test]
/// The full proof refuses a second row of a name in `filename` that a stale unique
/// index hides. The earlier proof, which read the table whole, refused it too.
/// The check of the indexes comes first, so it gives the refusal.
/// # Panics
/// Panics if the proof admits the repository or refuses it with another message.
async fn the_proof_refuses_a_name_with_two_rows_behind_a_stale_index() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("a"), b"a longer second version").unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    let Fixture {
        _temp, owner, repo, ..
    } = f;
    drop(owner);
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    let c = db.connect().unwrap();
    // A copy of `filename` with a second row of `a` takes the place of the table,
    // and the unique index of the old table stays, so the index no longer matches.
    c.execute_batch(
        "CREATE TABLE f2(fnid INTEGER PRIMARY KEY, name TEXT);
         INSERT INTO f2 SELECT fnid,name FROM filename;
         INSERT INTO f2 VALUES((SELECT max(fnid)+1 FROM filename),'a');
         UPDATE mlink SET fnid=(SELECT max(fnid) FROM f2)
           WHERE fnid=(SELECT fnid FROM filename WHERE name='a')
           AND mid=(SELECT max(mid) FROM mlink);
         CREATE TEMP TABLE roots AS SELECT name,rootpage FROM sqlite_schema WHERE name IN ('filename','f2');
         PRAGMA writable_schema=ON;
         UPDATE sqlite_schema SET rootpage=(SELECT r.rootpage FROM roots r WHERE r.name<>sqlite_schema.name)
           WHERE name IN ('filename','f2');
         PRAGMA writable_schema=OFF;",
    )
    .await
    .unwrap();
    let mut rows = c.query("PRAGMA schema_version", ()).await.unwrap();
    let version: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
    drop(rows);
    c.execute_batch(&format!("PRAGMA schema_version={}", version + 1))
        .await
        .unwrap();
    drop(c);
    drop(db);
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    let c = db.connect().unwrap();
    c.execute_batch("DROP TABLE f2").await.unwrap();
    let mut rows = c
        .query(
            "SELECT count(*) FROM filename NOT INDEXED WHERE name='a'",
            (),
        )
        .await
        .unwrap();
    let copies: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
    assert_eq!(copies, 2);
    drop(rows);
    drop(c);
    drop(db);
    let corrupt = snapshot(&repo).await;
    let (_, message) = proof::verify_refusal(&repo, limits()).await;
    assert_eq!(
        message.lines().next(),
        Some("repository index integrity failure")
    );
    assert_eq!(snapshot(&repo).await, corrupt);
}

/// Run SQL on a repository while one index is out of the schema, so the index keeps
/// its old entries and no longer matches its table.
/// # Arguments
/// * `repo` - The repository file, with no open owner.
/// * `index` - The name of an index on the table that `sql` changes.
/// * `sql` - The statements to run.
/// # Panics
/// Panics if a statement fails.
async fn with_stale_index(repo: &std::path::Path, index: &str, sql: &str) {
    async fn bump(c: &libsql::Connection) {
        let mut rows = c.query("PRAGMA schema_version", ()).await.unwrap();
        let version: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        drop(rows);
        c.execute_batch(&format!("PRAGMA schema_version={}", version + 1))
            .await
            .unwrap();
    }
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let c = db.connect().unwrap();
    c.execute_batch(&format!(
        "CREATE TABLE saved AS SELECT * FROM sqlite_schema WHERE name='{index}';
         PRAGMA writable_schema=ON;
         DELETE FROM sqlite_schema WHERE name='{index}';
         PRAGMA writable_schema=OFF;"
    ))
    .await
    .unwrap();
    bump(&c).await;
    drop(c);
    drop(db);
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    let c = db.connect().unwrap();
    c.execute_batch(sql).await.unwrap();
    c.execute_batch(
        "PRAGMA writable_schema=ON;
         INSERT INTO sqlite_schema SELECT * FROM saved;
         PRAGMA writable_schema=OFF;",
    )
    .await
    .unwrap();
    bump(&c).await;
    drop(c);
    drop(db);
    let db = libsql::Builder::new_local(repo).build().await.unwrap();
    db.connect()
        .unwrap()
        .execute_batch("DROP TABLE saved")
        .await
        .unwrap();
}

#[tokio::test]
/// The full proof reads `private`, `unsent` and `filename` in pages of 256 rows, and
/// refuses a row past the first page. One check-in of 302 files gives each table more
/// than 256 rows, and each case puts its bad row last.
/// # Panics
/// Panics if the proof admits a case, refuses it with another message, or changes a
/// byte.
async fn the_proof_refuses_a_bad_row_past_the_first_page() {
    const DIFFERS: &str = "recording native projection differs";
    for (sql, expected) in [
        // A file artifact gives its place in `private` to a RID that no blob has, so
        // the file is private content made public, as `fossil publish` makes it.
        (
            "UPDATE private SET rid=(SELECT max(rid)+1000 FROM blob)
           WHERE rid=(SELECT max(fid) FROM mlink)",
            "was private content that Gossil wrote",
        ),
        // A RID that no blob has waits to be sent.
        (
            "INSERT INTO unsent VALUES((SELECT max(rid)+1000 FROM blob))",
            DIFFERS,
        ),
        // The last name takes an ID past a gap.
        (
            "UPDATE mlink SET fnid=1000 WHERE fnid=(SELECT max(fnid) FROM filename);
         UPDATE filename SET fnid=1000 WHERE fnid=(SELECT max(fnid) FROM filename)",
            DIFFERS,
        ),
    ] {
        let mut f = Fixture::new().await;
        let names: Vec<String> = (0..300).map(|i| format!("f{i:03}")).collect();
        for name in &names {
            std::fs::write(f.root.join(name), name.as_bytes()).unwrap();
        }
        let added: Vec<&str> = names.iter().map(String::as_str).collect();
        // The checkout of the fixture tracks at most 128 files, so this one tracks more.
        let wide = TrackingLimits {
            paths: 512,
            ..tracking()
        };
        f.view = f
            .owner
            .add_files("work", &added, &f.view, limits(), wide)
            .await
            .unwrap();
        let mut paths = vec!["a", "b"];
        paths.extend(added.iter().copied());
        let selections: Vec<_> = paths
            .iter()
            .map(|path| PathScopeSelection {
                path: (*path).into(),
                scope: PathScope::Private,
            })
            .collect();
        f.view = f
            .owner
            .select_path_scopes("work", &f.view, &selections, limits(), wide)
            .await
            .unwrap();
        let outcome = f
            .owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &f.view,
                    paths: &paths,
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"many files",
                    date: b"2026-11-20T00:00:01",
                },
                limits(),
                wide,
            )
            .await
            .unwrap();
        assert!(matches!(outcome, PrivateRecordingOutcome::Recorded { .. }));
        let Fixture {
            _temp, owner, repo, ..
        } = f;
        drop(owner);
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        let c = db.connect().unwrap();
        for table in ["private", "unsent", "filename"] {
            let mut rows = c
                .query(&format!("SELECT count(*) FROM {table}"), ())
                .await
                .unwrap();
            let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
            assert!(count > 256, "{table} has {count} rows");
        }
        c.execute_batch(sql).await.unwrap();
        drop(c);
        drop(db);
        let corrupt = snapshot(&repo).await;
        let (_, message) = proof::verify_refusal(&repo, limits()).await;
        let first = message.lines().next().unwrap_or_default();
        assert!(first.contains(expected), "{sql}: {first}");
        assert_eq!(snapshot(&repo).await, corrupt, "repaired {sql}");
    }
}

#[tokio::test]
/// The full proof refuses an older check-in whose branch tag is not the tag of the
/// newer one, as the earlier proof did.
/// # Panics
/// Panics if the proof admits the repository or refuses it with another message.
async fn the_proof_refuses_check_ins_on_two_branch_tags() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("a"), b"a longer second version").unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    let Fixture {
        _temp, owner, repo, ..
    } = f;
    drop(owner);
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    db.connect()
        .unwrap()
        .execute_batch(
            "INSERT INTO tag(tagname) VALUES('sym-other');
             UPDATE tagxref SET tagid=(SELECT tagid FROM tag WHERE tagname='sym-other')
               WHERE tagid=13 AND rid=(SELECT min(rid) FROM tagxref WHERE tagid=13)",
        )
        .await
        .unwrap();
    drop(db);
    let corrupt = snapshot(&repo).await;
    let (_, message) = proof::verify_refusal(&repo, limits()).await;
    assert_eq!(
        message.lines().next(),
        Some("recording native projection differs")
    );
    assert_eq!(snapshot(&repo).await, corrupt);
}

#[tokio::test]
/// The full proof refuses a newer check-in whose branch row names a tag that no `tag`
/// row holds. The `tag` table and the count of `tagxref` stay as replay gives them,
/// and the oldest check-in keeps the tag of the branch, so only the check that each
/// check-in names the tag of the one before refuses it.
/// # Panics
/// Panics if the proof admits the repository or refuses it with another message.
async fn the_proof_refuses_a_branch_row_that_names_no_tag() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    std::fs::write(f.root.join("a"), b"a longer second version").unwrap();
    f.changed(&["a", "b"], b"2026-11-20T00:00:02").await;
    let Fixture {
        _temp, owner, repo, ..
    } = f;
    drop(owner);
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    db.connect()
        .unwrap()
        .execute_batch(
            "UPDATE tagxref SET tagid=999
               WHERE tagid=13 AND rid=(SELECT max(rid) FROM tagxref WHERE tagid=13)",
        )
        .await
        .unwrap();
    drop(db);
    let corrupt = snapshot(&repo).await;
    let (_, message) = proof::verify_refusal(&repo, limits()).await;
    assert_eq!(
        message.lines().next(),
        Some("recording native projection differs")
    );
    assert_eq!(snapshot(&repo).await, corrupt);
}

#[tokio::test]
/// The full proof refuses a repository whose index no longer matches its table. The
/// proof reads rows through indexes that the earlier proof did not use, such as the
/// file IDs and the names of `mlink`, so a stale entry there could make a foreign
/// row look like part of the history. Each case changes a table behind a stale index.
/// # Panics
/// Panics if the proof admits a case or refuses it with another message.
async fn the_proof_refuses_an_index_that_differs_from_its_table() {
    for (index, before, sql) in [
        // A foreign name gets a first use from an `mlink` row that the index keeps.
        (
            "mlink_i2",
            "INSERT INTO filename(name) VALUES('zzz');
             CREATE TABLE kept AS SELECT rowid AS r,fnid FROM mlink
               WHERE rowid=(SELECT max(rowid) FROM mlink);
             UPDATE mlink SET fnid=(SELECT fnid FROM filename WHERE name='zzz')
               WHERE rowid=(SELECT r FROM kept)",
            "UPDATE mlink SET fnid=(SELECT fnid FROM kept) WHERE rowid=(SELECT r FROM kept);
             DROP TABLE kept",
        ),
        // A foreign file artifact keeps an `mlink` row in the index only.
        (
            "mlink_i3",
            "INSERT INTO mlink(rowid,mid,fid,pmid,pid,fnid,pfnid,mperm,isaux)
               SELECT 1000,mid,fid,pmid,pid,fnid,pfnid,mperm,isaux FROM mlink
               WHERE rowid=(SELECT max(rowid) FROM mlink)",
            "DELETE FROM mlink WHERE rowid=1000",
        ),
    ] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp, owner, repo, ..
        } = f;
        drop(owner);
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        db.connect().unwrap().execute_batch(before).await.unwrap();
        drop(db);
        with_stale_index(&repo, index, sql).await;
        let corrupt = snapshot(&repo).await;
        let (_, message) = proof::verify_refusal(&repo, limits()).await;
        assert_eq!(
            message.lines().next(),
            Some("repository index integrity failure"),
            "{index}"
        );
        assert_eq!(snapshot(&repo).await, corrupt, "repaired {index}");
    }
}

#[tokio::test]
/// Only the integrity check refuses a foreign file artifact that a stale entry of the
/// `mlink` index on `fid` names. Every other check of the proof finds the artifact
/// through that index, so without the integrity check the proof admits it.
/// # Panics
/// Panics if the proof admits the repository or refuses it with another message.
async fn only_the_integrity_check_refuses_a_foreign_file_behind_a_stale_index() {
    let mut f = Fixture::new().await;
    f.private(&["a", "b"]).await;
    f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
    let Fixture {
        _temp, owner, repo, ..
    } = f;
    drop(owner);
    let bytes = b"a foreign file that no check-in names";
    let uuid = gossil::content_hash::hex(&gossil::content_hash::sha3(bytes, 256).unwrap());
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    let c = db.connect().unwrap();
    c.execute(
        "INSERT INTO blob(rcvid,size,uuid,content) VALUES((SELECT max(rcvid) FROM blob),?1,?2,?3)",
        vec![
            Value::Integer(bytes.len() as i64),
            Value::Text(uuid),
            Value::Blob(gossil::compression::pack(bytes, -1).unwrap()),
        ],
    )
    .await
    .unwrap();
    // The `mlink` row names the foreign artifact, and every index of `mlink` holds it.
    c.execute_batch(
        "INSERT INTO private VALUES((SELECT max(rid) FROM blob));
         INSERT INTO mlink(rowid,mid,fid,pmid,pid,fnid,pfnid,mperm,isaux)
           SELECT 1000,mid,(SELECT max(rid) FROM blob),pmid,pid,fnid,pfnid,mperm,isaux
           FROM mlink WHERE rowid=(SELECT max(rowid) FROM mlink)",
    )
    .await
    .unwrap();
    drop(c);
    drop(db);
    // The row goes, but the index on `fid` keeps its entry.
    with_stale_index(&repo, "mlink_i3", "DELETE FROM mlink WHERE rowid=1000").await;
    let corrupt = snapshot(&repo).await;
    let (_, message) = proof::verify_refusal(&repo, limits()).await;
    assert_eq!(
        message.lines().next(),
        Some("repository index integrity failure")
    );
    assert_eq!(snapshot(&repo).await, corrupt);
}

#[tokio::test]
/// The full proof of a repository with no checkout also runs the integrity check. A
/// stale entry of an index of an empty table changes no row, so only that check
/// refuses it.
/// # Panics
/// Panics if the proof admits the repository or refuses it with another message.
async fn the_proof_without_a_checkout_refuses_a_stale_index() {
    let temp = tempfile::tempdir().unwrap();
    let repo = temp.path().join("repo");
    let b = limits();
    let owner = LocalOwnerRepository::initialize(
        &repo,
        InitializeOptions {
            repository_id: "0123456789abcdef0123456789abcdef01234567",
            owner_id: "owner",
            date: "2026-11-20T00:00:00",
            user: b"Owner",
            password: "secret",
            sha1: false,
            content_limits: b.content,
            parse_limits: b.parser,
        },
    )
    .await
    .unwrap();
    drop(owner);
    let db = libsql::Builder::new_local(&repo).build().await.unwrap();
    db.connect()
        .unwrap()
        .execute_batch("INSERT INTO mlink(rowid,mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(1000,1,1,0,0,1,0,0,0)")
        .await
        .unwrap();
    drop(db);
    with_stale_index(&repo, "mlink_i1", "DELETE FROM mlink WHERE rowid=1000").await;
    let corrupt = snapshot(&repo).await;
    let (_, message) = proof::verify_refusal(&repo, b).await;
    assert_eq!(
        message.lines().next(),
        Some("repository index integrity failure")
    );
    assert_eq!(snapshot(&repo).await, corrupt);
}

#[tokio::test]
/// The full proof reads the rows of each check-in by their key, and counts each table.
/// Each row that no key of a check-in reaches, each name out of the order of its first
/// use and each changed card is still refused, with the message of the earlier proof,
/// which read each table whole. When a repository has two defects, the defect of the
/// earlier phase of the proof is reported, as before.
/// # Panics
/// Panics if the proof admits a case or refuses it with another message.
async fn the_proof_by_key_refuses_rows_that_no_key_reaches() {
    let differs = "recording native projection differs";
    for (sql, expected) in [
        (
            "INSERT INTO plink(pid,cid,isprim,mtime) VALUES(1,999,0,2461363.5)",
            differs,
        ),
        (
            "INSERT INTO mlink(mid,fid,pmid,pid,fnid,pfnid,mperm,isaux) VALUES(999,0,0,0,1,0,0,0)",
            differs,
        ),
        (
            "UPDATE mlink SET fnid=(SELECT fnid FROM filename WHERE name='b') WHERE fnid=(SELECT fnid FROM filename WHERE name='a')",
            differs,
        ),
        // The IDs of the two names change places in both tables, so every row still
        // names its path, but the IDs no longer follow the first use of each name.
        (
            "UPDATE filename SET fnid=10-fnid; UPDATE filename SET fnid=fnid-7; UPDATE mlink SET fnid=10-fnid; UPDATE mlink SET fnid=fnid-7",
            differs,
        ),
        ("INSERT INTO filename(name) VALUES('c')", differs),
        (
            "INSERT INTO event(type,mtime,objid) VALUES('ci',2461363.5,999)",
            differs,
        ),
        (
            "UPDATE event SET comment=comment||'x' WHERE objid<>1",
            differs,
        ),
        ("UPDATE event SET user='other' WHERE objid<>1", differs),
        (
            "INSERT INTO tagxref(tagid,tagtype,srcid,origid,mtime,rid) VALUES(1,1,999,999,2461363.5,999)",
            differs,
        ),
        ("INSERT INTO private VALUES(999)", differs),
        // The shared root takes the place of a private row, so the count still holds.
        // A private root is no public root, so open refuses it first.
        (
            "UPDATE private SET rid=1 WHERE rid=(SELECT max(rid) FROM private)",
            "unsupported required public graph closure",
        ),
        // The tag of the private branch becomes a built-in tag.
        ("UPDATE tagxref SET tagid=11 WHERE tagid>12", differs),
        ("INSERT INTO unsent VALUES(999)", differs),
        // A failure of the replay comes before a table that differs.
        (
            "UPDATE plink SET isprim=0; UPDATE blob SET rcvid=1 WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a')",
            "recording first-use receipt mismatch",
        ),
        // A table that differs comes before a receive record that no one owns.
        (
            "UPDATE mlink SET mperm=2; INSERT INTO rcvfrom(uid,mtime) VALUES(0,julianday('now')); INSERT INTO g_receive SELECT rcvid,mtime FROM rcvfrom WHERE rcvid=(SELECT max(rcvid) FROM rcvfrom)",
            differs,
        ),
    ] {
        let mut f = Fixture::new().await;
        f.private(&["a", "b"]).await;
        f.changed(&["a", "b"], b"2026-11-20T00:00:01").await;
        let Fixture {
            _temp, owner, repo, ..
        } = f;
        drop(owner);
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        db.connect().unwrap().execute_batch(sql).await.unwrap();
        drop(db);
        let corrupt = snapshot(&repo).await;
        let (_, message) = proof::verify_refusal(&repo, limits()).await;
        assert_eq!(message.lines().next(), Some(expected), "{sql}");
        assert_eq!(snapshot(&repo).await, corrupt, "repaired {sql}");
    }
}
