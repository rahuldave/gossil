//! Check the removal of tracked files through the library, as `gos v rm` uses it.
//!
//! A removal marks a recorded path with `deleted=1`, as `fossil rm` does, and the
//! next commit leaves the path out of the manifest and drops its row. An added path
//! that was never committed loses its row at once. Each test checks the rows, the
//! manifest, a fresh open and the full proof of `gos v verify`.
use gossil::artifact::ParseLimits;
use gossil::storage::{
    AdmissionLimits, CheckoutView, InitializeOptions, Limits, LocalOwnerRepository, PathScope,
    PathScopeSelection, PrivateRecordingOutcome, PrivateRecordingRequest, StorageError,
    TrackingLimits,
};
use libsql::Value;
use std::path::{Path, PathBuf};

/// Give finite admission ceilings that every fixture fits.
/// # Returns
/// The content and parser ceilings of the tests.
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

/// Give finite path and file ceilings, with a largest file of `retained` bytes.
/// # Arguments
/// * `retained` - The largest file that one capture reads.
/// # Returns
/// The tracking ceilings of the tests.
fn tracking_with(retained: u64) -> TrackingLimits {
    TrackingLimits {
        paths: 128,
        path_bytes: 4096,
        components: 32,
        retained_bytes: retained,
        io_buffer_bytes: 1024,
    }
}

/// Give the tracking ceilings of most tests.
/// # Returns
/// The tracking ceilings, with a largest file of 4 MiB.
fn tracking() -> TrackingLimits {
    tracking_with(4 << 20)
}

/// Hold a repository, its checkout root and an open owner.
struct Fixture {
    /// Keeps the folder of the fixture until the test ends.
    _temp: tempfile::TempDir,
    /// The repository file.
    repo: PathBuf,
    /// The canonical checkout root.
    root: PathBuf,
    /// The open owner of the repository.
    owner: LocalOwnerRepository,
    /// The view that the last write returned.
    view: CheckoutView,
}

impl Fixture {
    /// Make a repository and a checkout that tracks `a`, `b` and `d/c`, all private.
    /// # Returns
    /// The fixture, before its first commit.
    /// # Panics
    /// Panics if a setup step fails.
    async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir_all(root.join("d")).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("a"), b"a1").unwrap();
        std::fs::write(root.join("b"), b"b1").unwrap();
        std::fs::write(root.join("d/c"), b"c1").unwrap();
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
        let mut fixture = Self {
            _temp: temp,
            repo,
            root,
            owner,
            view,
        };
        fixture.add(&["a", "b", "d/c"]).await.unwrap();
        fixture.private(&["a", "b", "d/c"]).await;
        fixture
    }

    /// Track paths, and keep the new view.
    /// # Arguments
    /// * `paths` - The paths to track.
    /// # Returns
    /// Success, or the refusal of add.
    /// # Errors
    /// Propagates the refusal of add.
    async fn add(&mut self, paths: &[&str]) -> Result<(), StorageError> {
        self.view = self
            .owner
            .add_files("work", paths, &self.view, limits(), tracking())
            .await?;
        Ok(())
    }

    /// Stop tracking paths, and keep the new view.
    /// # Arguments
    /// * `paths` - The paths to remove.
    /// # Returns
    /// Success, or the refusal of rm.
    /// # Errors
    /// Propagates the refusal of rm.
    async fn remove(&mut self, paths: &[&str]) -> Result<(), StorageError> {
        self.view = self
            .owner
            .remove_files("work", paths, &self.view, limits(), tracking())
            .await?;
        Ok(())
    }

    /// Choose the private scope of paths, and keep the new view.
    /// # Arguments
    /// * `paths` - The paths to choose.
    /// # Panics
    /// Panics if the choice is refused.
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

    /// Commit the tracked paths that rm did not mark, as the CLI does.
    /// # Arguments
    /// * `second` - The second of the date, after 2026-11-20T00:00:00.
    /// * `tracking` - The tracking ceilings of the commit.
    /// # Returns
    /// The outcome of the commit, or its refusal.
    /// # Errors
    /// Propagates the refusal of commit.
    async fn commit_with(
        &mut self,
        second: u32,
        tracking: TrackingLimits,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        let all = self.owner.tracked_paths("work", limits(), tracking).await?;
        let removed = self.owner.removed_paths("work", limits(), tracking).await?;
        let paths: Vec<&str> = all
            .iter()
            .filter(|path| !removed.contains(path))
            .map(String::as_str)
            .collect();
        let date = format!("2026-11-20T00:00:{second:02}");
        let outcome = self
            .owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &self.view,
                    paths: &paths,
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"commit",
                    date: date.as_bytes(),
                },
                limits(),
                tracking,
            )
            .await?;
        if let PrivateRecordingOutcome::Recorded { view, .. } = &outcome {
            self.view = view.clone();
        }
        Ok(outcome)
    }

    /// Commit with the usual ceilings, and require a new check-in.
    /// # Arguments
    /// * `second` - The second of the date.
    /// # Returns
    /// The hash of the new check-in.
    /// # Panics
    /// Panics if the commit is refused or changes nothing.
    async fn commit(&mut self, second: u32) -> String {
        match self.commit_with(second, tracking()).await.unwrap() {
            PrivateRecordingOutcome::Recorded { native_name, .. } => native_name,
            PrivateRecordingOutcome::NoChange { .. } => panic!("expected a check-in"),
        }
    }

    /// Close the owner, check a fresh open and the full proof, and open the owner again.
    /// # Panics
    /// Panics if a fresh open or the full proof refuses the repository.
    async fn reopen_and_verify(&mut self) {
        let mut fresh = LocalOwnerRepository::open(&self.repo, limits())
            .await
            .unwrap();
        fresh.verify(limits()).await.unwrap();
        self.owner = fresh;
    }
}

/// Read rows of the fixture repository through a separate connection.
/// # Arguments
/// * `path` - The repository file.
/// * `sql` - A SELECT of the test.
/// # Returns
/// Every row, with its native values.
/// # Panics
/// Panics if the query fails.
async fn rows(path: &Path, sql: &str) -> Vec<Vec<Value>> {
    let db = libsql::Builder::new_local(path).build().await.unwrap();
    let conn = db.connect().unwrap();
    let mut result = conn.query(sql, ()).await.unwrap();
    let mut all = Vec::new();
    while let Some(row) = result.next().await.unwrap() {
        all.push(
            (0..row.column_count())
                .map(|i| row.get_value(i).unwrap())
                .collect(),
        );
    }
    all
}

/// Give the tracked rows as `(id, path, deleted, rid>0)`, in ID order.
/// # Arguments
/// * `path` - The repository file.
/// # Returns
/// One tuple for each row of `g_vfile`.
async fn vfile(path: &Path) -> Vec<(i64, String, i64, bool)> {
    rows(
        path,
        "SELECT id,pathname,deleted,rid>0 FROM g_vfile ORDER BY id",
    )
    .await
    .into_iter()
    .map(|row| match row.as_slice() {
        [
            Value::Integer(id),
            Value::Text(name),
            Value::Integer(deleted),
            Value::Integer(recorded),
        ] => (*id, name.clone(), *deleted, *recorded != 0),
        other => panic!("{other:?}"),
    })
    .collect()
}

/// Give the paths that the manifest of a check-in names, in order.
/// # Arguments
/// * `owner` - The open owner of the repository.
/// * `hash` - The hash of the check-in.
/// # Returns
/// The path of each F card.
async fn manifest_paths(owner: &mut LocalOwnerRepository, hash: &str) -> Vec<String> {
    let bytes = owner.read_content(hash, limits().content).await.unwrap();
    String::from_utf8(bytes)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("F "))
        .map(|card| card.split(' ').next().unwrap().to_owned())
        .collect()
}

#[tokio::test]
/// A removal of one recorded file keeps the file on disk, marks its row, and the
/// next commit leaves the path out of the manifest, drops its row and scope, and
/// writes the one removal row of `mlink` that Fossil writes.
/// # Panics
/// Panics if a step differs.
async fn remove_one_recorded_file() {
    let mut f = Fixture::new().await;
    let first = f.commit(1).await;
    let pending = f.view.pending_version;
    f.remove(&["b"]).await.unwrap();
    assert_eq!(f.view.pending_version, pending + 1);
    assert_eq!(std::fs::read(f.root.join("b")).unwrap(), b"b1");
    assert_eq!(
        vfile(&f.repo).await,
        [
            (1, "a".into(), 0, true),
            (2, "b".into(), 1, true),
            (3, "d/c".into(), 0, true)
        ]
    );
    assert_eq!(
        f.owner
            .removed_paths("work", limits(), tracking())
            .await
            .unwrap(),
        ["b"]
    );
    // A fresh open and the full proof admit the marked row before the commit.
    f.reopen_and_verify().await;
    let second = f.commit(2).await;
    assert_eq!(
        manifest_paths(&mut f.owner, &first).await,
        ["a", "b", "d/c"]
    );
    assert_eq!(manifest_paths(&mut f.owner, &second).await, ["a", "d/c"]);
    assert_eq!(
        vfile(&f.repo).await,
        [(1, "a".into(), 0, true), (2, "d/c".into(), 0, true)]
    );
    assert_eq!(
        rows(&f.repo, "SELECT path FROM g_path_scope ORDER BY path").await,
        [
            vec![Value::Text("a".into())],
            vec![Value::Text("d/c".into())]
        ]
    );
    // fid=0, the parent's rid of b as pid, and mperm=0.
    let removal = rows(
        &f.repo,
        &format!(
            "SELECT l.fid,l.pid=(SELECT rid FROM blob WHERE uuid=(SELECT uuid FROM blob WHERE rid=l.pid)),l.mperm,l.isaux,l.pmid=(SELECT rid FROM blob WHERE uuid='{first}') FROM mlink l JOIN filename n ON n.fnid=l.fnid WHERE n.name='b' AND l.mid=(SELECT rid FROM blob WHERE uuid='{second}')"
        ),
    )
    .await;
    assert_eq!(
        removal,
        [vec![
            Value::Integer(0),
            Value::Integer(1),
            Value::Integer(0),
            Value::Integer(0),
            Value::Integer(1)
        ]]
    );
    assert_eq!(std::fs::read(f.root.join("b")).unwrap(), b"b1");
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A commit whose only change is a removal records a check-in, and does not say
/// that nothing changed.
/// # Panics
/// Panics if the commit gives no check-in.
async fn commit_with_only_a_removal() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    assert!(matches!(
        f.commit_with(2, tracking()).await.unwrap(),
        PrivateRecordingOutcome::NoChange { .. }
    ));
    f.remove(&["d/c"]).await.unwrap();
    match f.commit_with(2, tracking()).await.unwrap() {
        PrivateRecordingOutcome::Recorded { changed, .. } => assert!(changed.is_empty()),
        PrivateRecordingOutcome::NoChange { .. } => panic!("a removal is a change"),
    }
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A removal of an added path that was never committed drops its row and its scope
/// at once, and numbers the other rows again from 1. When the last row goes before
/// the first commit, the pending version returns to 0.
/// # Panics
/// Panics if a row, a scope or the pending version differs.
async fn remove_an_added_path_that_was_never_committed() {
    let mut f = Fixture::new().await;
    f.remove(&["a"]).await.unwrap();
    assert_eq!(
        vfile(&f.repo).await,
        [(1, "b".into(), 0, false), (2, "d/c".into(), 0, false)]
    );
    assert_eq!(
        rows(&f.repo, "SELECT path FROM g_path_scope ORDER BY path").await,
        [
            vec![Value::Text("b".into())],
            vec![Value::Text("d/c".into())]
        ]
    );
    assert!(f.view.pending_version > 0);
    f.reopen_and_verify().await;
    f.remove(&["b", "d/c"]).await.unwrap();
    assert!(vfile(&f.repo).await.is_empty());
    assert_eq!(f.view.pending_version, 0);
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"a1");
    f.reopen_and_verify().await;
    // The checkout is as it was before the first add, so the paths can come back.
    f.add(&["a"]).await.unwrap();
    f.private(&["a"]).await;
    let one = f.commit(1).await;
    assert_eq!(manifest_paths(&mut f.owner, &one).await, ["a"]);
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A path that is removed and added again before the commit stays tracked with its
/// scope, and the commit changes nothing. After a commit that removed it, an add
/// tracks the path again with no scope, and the next commit records it again.
/// # Panics
/// Panics if a row, a scope or a manifest differs.
async fn remove_and_add_the_same_path() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    f.remove(&["a"]).await.unwrap();
    let marked = f.view.pending_version;
    f.add(&["a"]).await.unwrap();
    assert_eq!(f.view.pending_version, marked + 1);
    assert!(vfile(&f.repo).await.iter().all(|row| row.2 == 0));
    assert!(matches!(
        f.commit_with(2, tracking()).await.unwrap(),
        PrivateRecordingOutcome::NoChange { .. }
    ));
    f.reopen_and_verify().await;
    f.remove(&["a"]).await.unwrap();
    f.commit(2).await;
    f.add(&["a"]).await.unwrap();
    assert_eq!(
        vfile(&f.repo).await,
        [
            (1, "b".into(), 0, true),
            (2, "d/c".into(), 0, true),
            (3, "a".into(), 0, false)
        ]
    );
    assert!(
        f.owner
            .path_scopes("work", limits(), tracking())
            .await
            .unwrap()
            .iter()
            .all(|scope| scope.path != "a")
    );
    f.reopen_and_verify().await;
    f.private(&["a"]).await;
    let back = f.commit(3).await;
    assert_eq!(manifest_paths(&mut f.owner, &back).await, ["a", "b", "d/c"]);
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A tracked file that is missing from disk shows in `missing_paths`, and a commit
/// refuses with its name and `gos v rm` and changes no row. After a removal, the
/// commit passes.
/// # Panics
/// Panics if the missing file is not named or the commit passes.
async fn missing_tracked_file_at_commit() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    std::fs::remove_file(f.root.join("d/c")).unwrap();
    std::fs::remove_dir(f.root.join("d")).unwrap();
    std::fs::remove_file(f.root.join("b")).unwrap();
    assert_eq!(
        f.owner
            .missing_paths("work", limits(), tracking())
            .await
            .unwrap(),
        ["b", "d/c"]
    );
    let before = vfile(&f.repo).await;
    let error = f
        .commit_with(2, tracking())
        .await
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        error,
        "the tracked files \"b\", \"d/c\" are missing from the checkout; restore them, or run gos v rm to stop tracking them"
    );
    assert_eq!(vfile(&f.repo).await, before);
    f.remove(&["b"]).await.unwrap();
    // A removed path is not missing, because the commit does not read it.
    assert_eq!(
        f.owner
            .missing_paths("work", limits(), tracking())
            .await
            .unwrap(),
        ["d/c"]
    );
    let error = f
        .commit_with(2, tracking())
        .await
        .err()
        .unwrap()
        .to_string();
    assert_eq!(
        error,
        "the tracked file \"d/c\" is missing from the checkout; restore it, or run gos v rm to stop tracking it"
    );
    // A removal of a missing file works, as `fossil rm` of a deleted file does.
    f.remove(&["d/c"]).await.unwrap();
    let second = f.commit(2).await;
    assert_eq!(manifest_paths(&mut f.owner, &second).await, ["a"]);
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A file that grew over the ceiling of one file blocks every commit until rm
/// stops tracking it. The commit then passes and the file stays on disk.
/// # Panics
/// Panics if the large file does not block the commit, or rm does not clear it.
async fn remove_a_file_over_the_ceiling() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    let small = tracking_with(16);
    std::fs::write(f.root.join("b"), vec![b'x'; 17]).unwrap();
    let error = f.commit_with(2, small).await.err().unwrap().to_string();
    assert!(error.contains("more than the 16 bytes"), "{error}");
    f.remove(&["b"]).await.unwrap();
    assert!(matches!(
        f.commit_with(2, small).await.unwrap(),
        PrivateRecordingOutcome::Recorded { .. }
    ));
    assert_eq!(std::fs::read(f.root.join("b")).unwrap().len(), 17);
    f.reopen_and_verify().await;
}

#[tokio::test]
/// A commit that removes every tracked file writes a manifest with no file, as Fossil
/// does, and the checkout then tracks nothing. A later add starts again.
/// # Panics
/// Panics if the empty check-in is refused or does not verify.
async fn remove_every_file() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    f.remove(&["a", "b", "d/c"]).await.unwrap();
    let empty = f.commit(2).await;
    assert!(manifest_paths(&mut f.owner, &empty).await.is_empty());
    assert!(vfile(&f.repo).await.is_empty());
    f.reopen_and_verify().await;
    // A checkout that tracks nothing has nothing to commit.
    assert_eq!(
        f.commit_with(3, tracking())
            .await
            .err()
            .unwrap()
            .to_string(),
        "unsupported private recording request"
    );
    f.add(&["b"]).await.unwrap();
    f.private(&["b"]).await;
    let back = f.commit(3).await;
    assert_eq!(manifest_paths(&mut f.owner, &back).await, ["b"]);
    f.reopen_and_verify().await;
}

#[tokio::test]
/// rm refuses an untracked path, a repeated path and an empty batch, and changes no
/// row. A path that is already marked is a checked no-op.
/// # Panics
/// Panics if a refusal passes or changes a row.
async fn remove_refusals_change_nothing() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    let before = vfile(&f.repo).await;
    let view = f.view.clone();
    for (paths, message) in [
        (
            &["a", "nope"][..],
            "cannot remove \"nope\": it is not tracked",
        ),
        (&["A"][..], "cannot remove \"A\": it is not tracked"),
        (&["a", "a"][..], "duplicate tracking path"),
        (&[][..], "tracking batch count limit"),
        (&["../a"][..], "invalid tracking path"),
    ] {
        assert_eq!(f.remove(paths).await.err().unwrap().to_string(), message);
        assert_eq!(vfile(&f.repo).await, before);
        assert_eq!(f.view, view);
    }
    let mut stale = f.view.clone();
    stale.pending_version += 1;
    assert_eq!(
        f.owner
            .remove_files("work", &["a"], &stale, limits(), tracking())
            .await
            .err()
            .unwrap()
            .to_string(),
        "tracking checkout changed"
    );
    let few = TrackingLimits {
        paths: 1,
        ..tracking()
    };
    assert_eq!(
        f.owner
            .remove_files("work", &["a", "b"], &f.view, limits(), few)
            .await
            .err()
            .unwrap()
            .to_string(),
        "rm names 2 paths, more than the 1 paths that one command may name"
    );
    f.remove(&["a"]).await.unwrap();
    let marked = f.view.clone();
    f.remove(&["a"]).await.unwrap();
    assert_eq!(f.view, marked);
}

#[tokio::test]
/// The full proof refuses a marked row that no check-in names and a marked row whose
/// content differs from the check-in.
/// # Panics
/// Panics if the full proof admits a forged removal.
async fn verify_refuses_forged_removals() {
    for (sql, message) in [
        (
            "UPDATE g_vfile SET deleted=1,rid=0,mrid=0 WHERE pathname='b'",
            "recording tracked/manifest mismatch",
        ),
        (
            "UPDATE g_vfile SET deleted=2 WHERE pathname='b'",
            "recording unsupported tracked state",
        ),
        (
            "INSERT INTO g_vfile SELECT checkout_id,4,vid,0,1,0,0,0,0,mtime,'e',NULL,NULL,NULL,NULL FROM g_vfile WHERE pathname='b'",
            "recording tracked/manifest mismatch",
        ),
    ] {
        let mut f = Fixture::new().await;
        f.commit(1).await;
        f.remove(&["a"]).await.unwrap();
        let repo = f.repo.clone();
        drop(f.owner);
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        db.connect().unwrap().execute(sql, ()).await.unwrap();
        drop(db);
        let mut owner = LocalOwnerRepository::open(&repo, limits()).await.unwrap();
        let error = owner.verify(limits()).await.err().unwrap().to_string();
        assert_eq!(error, message, "{sql}");
    }
}

#[tokio::test]
/// The full proof refuses a check-in that removed a file when its removal `mlink` row
/// is gone or changed, and a pending removal whose checkout version is below the
/// least that the removal gives.
/// # Panics
/// Panics if the full proof admits either change.
async fn verify_refuses_changed_removal_rows_and_counters() {
    for (committed, sql, message) in [
        (
            true,
            "DELETE FROM mlink WHERE fid=0",
            "recording native projection differs",
        ),
        (
            true,
            "UPDATE mlink SET pid=0 WHERE fid=0",
            "recording native projection differs",
        ),
        (
            false,
            "UPDATE g_checkout SET pending_version=pending_version-1",
            "recording pending counter unreachable",
        ),
    ] {
        let mut f = Fixture::new().await;
        f.commit(1).await;
        f.remove(&["a"]).await.unwrap();
        if committed {
            f.commit(2).await;
            assert_eq!(
                rows(&f.repo, "SELECT count(*) FROM mlink WHERE fid=0").await,
                [[Value::Integer(1)]]
            );
        } else {
            // The pending removal alone lifts the least version by one, so one less
            // would pass without it.
            assert_eq!(
                rows(&f.repo, "SELECT pending_version-generation FROM g_checkout").await,
                [[Value::Integer(3)]]
            );
        }
        let repo = f.repo.clone();
        drop(f.owner);
        let db = libsql::Builder::new_local(&repo).build().await.unwrap();
        db.connect().unwrap().execute(sql, ()).await.unwrap();
        drop(db);
        let error = match LocalOwnerRepository::open(&repo, limits()).await {
            Ok(mut owner) => owner.verify(limits()).await.err().unwrap().to_string(),
            Err(error) => error.to_string(),
        };
        assert_eq!(error, message, "{sql}");
    }
}

#[tokio::test]
/// A directory that cannot be read or searched stops the missing-file probe with an
/// error, and does not report its files as missing.
/// # Panics
/// Panics if the probe passes or calls a hidden file missing.
async fn unreadable_directory_is_an_error_not_missing() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new().await;
    f.commit(1).await;
    let dir = f.root.join("d");
    // 0o000 refuses the open of d; 0o400 opens d but refuses the lookup of d/c.
    for mode in [0o000, 0o400] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).unwrap();
        // Root reads and searches a directory whatever its mode, so the case cannot
        // arise there.
        if std::fs::metadata(dir.join("c")).is_ok() {
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            continue;
        }
        let result = f.owner.missing_paths("work", limits(), tracking()).await;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            result.err().unwrap().to_string(),
            "checkout filesystem syscall failed",
            "{mode:o}"
        );
    }
}

#[tokio::test]
/// A file in place of a directory of a tracked path makes the path missing, as in
/// Fossil. A symlink in place of that directory is an error, because the file may still
/// be on disk, and commit must not steer the user to stop tracking it.
/// # Panics
/// Panics if either case is classed wrongly.
async fn file_or_symlink_in_place_of_a_directory() {
    let mut f = Fixture::new().await;
    f.commit(1).await;
    let moved = f.root.parent().unwrap().join("moved");
    std::fs::rename(f.root.join("d"), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, f.root.join("d")).unwrap();
    assert_eq!(
        f.owner
            .missing_paths("work", limits(), tracking())
            .await
            .err()
            .unwrap()
            .to_string(),
        "\"d\" is a symlink, and gossil follows no symlink to a folder, so it cannot look at \"d/c\""
    );
    let error = f
        .commit_with(2, tracking())
        .await
        .err()
        .unwrap()
        .to_string();
    assert!(!error.contains("missing"), "{error}");
    std::fs::remove_file(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d"), b"a file").unwrap();
    assert_eq!(
        f.owner
            .missing_paths("work", limits(), tracking())
            .await
            .unwrap(),
        ["d/c"]
    );
    assert_eq!(
        f.commit_with(2, tracking())
            .await
            .err()
            .unwrap()
            .to_string(),
        "the tracked file \"d/c\" is missing from the checkout; restore it, or run gos v rm to stop tracking it"
    );
}

#[tokio::test]
/// A walk of a directory leaves a path that rm marked still marked, and puts it
/// neither in `added` nor in `skipped`. An add that names the path tracks it
/// again, and puts it in `added`.
/// # Panics
/// Panics if a walk restores the path, or the named add leaves it out of `added`.
async fn a_named_add_lists_a_path_that_rm_marked() {
    use gossil::storage::AddOptions;
    let mut f = Fixture::new().await;
    f.commit(1).await;
    f.remove(&["d/c"]).await.unwrap();
    let walked = f
        .owner
        .add_paths(
            "work",
            &["d"],
            &AddOptions::default(),
            &f.view,
            limits(),
            tracking(),
        )
        .await
        .unwrap();
    assert!(walked.added.is_empty(), "{:?}", walked.added);
    assert!(walked.skipped.is_empty(), "{:?}", walked.skipped);
    assert_eq!(walked.view, f.view);
    let removed = f
        .owner
        .removed_paths("work", limits(), tracking())
        .await
        .unwrap();
    assert_eq!(removed, ["d/c"]);
    let named = f
        .owner
        .add_paths(
            "work",
            &["d/c"],
            &AddOptions::default(),
            &f.view,
            limits(),
            tracking(),
        )
        .await
        .unwrap();
    assert_eq!(named.added, ["d/c"]);
    assert_eq!(named.view.pending_version, f.view.pending_version + 1);
    f.view = named.view;
    let removed = f
        .owner
        .removed_paths("work", limits(), tracking())
        .await
        .unwrap();
    assert!(removed.is_empty(), "{removed:?}");
    f.reopen_and_verify().await;
}
