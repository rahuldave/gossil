//! Exercise the update engine on real checkouts. The tests cover round trips,
//! refusals, races and a crash at each step of the writes.
use super::*;
use crate::artifact::ParseLimits;
use crate::storage::{
    CommitOptions, InitializeOptions, Limits, PrivateRecordingOutcome, PrivateRecordingRequest,
};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Give generous finite ceilings.
fn bounds() -> AdmissionLimits {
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

/// Give the path ceilings of the fixtures.
fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 64,
        path_bytes: 4096,
        components: 16,
        retained_bytes: 1 << 20,
        io_buffer_bytes: 1024,
    }
}

/// One file of a version, with its path, bytes and executable bit.
type File<'a> = (&'a str, &'a [u8], bool);

/// A repository with a registered checkout and three versions.
struct Fixture {
    /// Holds the repository and the checkout.
    _temp: tempfile::TempDir,
    /// The repository path.
    repository: PathBuf,
    /// The checkout root.
    root: PathBuf,
    /// The owner.
    owner: LocalOwnerRepository,
    /// The current view.
    view: CheckoutView,
    /// The hashes of the shared root, then of each version, oldest first.
    versions: Vec<String>,
    /// Whether each commit first gives its files an old time, so that later commands
    /// trust their size and time.
    aged: bool,
}

/// The first version.
const V1: &[File<'_>] = &[
    ("a", b"one", false),
    ("d/b", b"bee", false),
    ("m", b"mode", false),
    ("x", b"ex", true),
];
/// The second version, in which `d/b` goes, `c` and `d/e/f` come, and `m` becomes
/// executable.
const V2: &[File<'_>] = &[
    ("a", b"two", false),
    ("c", b"sea", false),
    ("d/e/f", b"deep", false),
    ("m", b"mode", true),
    ("x", b"ex", true),
];
/// The third version, in which `c` goes and `g` comes.
const V3: &[File<'_>] = &[
    ("a", b"three", false),
    ("d/e/f", b"deep", false),
    ("g", b"gee", false),
    ("m", b"mode", true),
    ("x", b"ex", true),
];

/// Write the files of a version into a folder.
fn write_files(root: &Path, files: &[File<'_>]) {
    for (path, bytes, exe) in files {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, bytes).unwrap();
        let mode = if *exe { 0o755 } else { 0o644 };
        std::fs::set_permissions(&full, std::fs::Permissions::from_mode(mode)).unwrap();
    }
}

/// The files of a tree, each with its bytes and its mode or executable bit.
type Files = BTreeMap<String, (Vec<u8>, bool)>;

/// Read the tree of a folder, without `.gossil`, as each file with its bytes and
/// executable bit, and each directory.
fn tree(root: &Path) -> (Files, BTreeSet<String>) {
    let mut files = BTreeMap::new();
    let mut directories = BTreeSet::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if prefix.is_empty() && name == ".gossil" {
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                let link = std::fs::read_link(entry.path()).unwrap();
                files.insert(path, (link.into_os_string().into_encoded_bytes(), false));
            } else if kind.is_dir() {
                directories.insert(path.clone());
                stack.push((entry.path(), path));
            } else {
                let metadata = entry.metadata().unwrap();
                files.insert(
                    path,
                    (
                        std::fs::read(entry.path()).unwrap(),
                        metadata.permissions().mode() & 0o111 != 0,
                    ),
                );
            }
        }
    }
    (files, directories)
}

/// Give the tree that a version must leave.
fn expected(files: &[File<'_>]) -> BTreeMap<String, (Vec<u8>, bool)> {
    files
        .iter()
        .map(|(path, bytes, exe)| ((*path).to_owned(), (bytes.to_vec(), *exe)))
        .collect()
}

impl Fixture {
    /// Build the repository and commit the three versions.
    async fn new() -> Self {
        Self::build(false).await
    }

    /// Build the repository and commit the three versions, with files of an old time
    /// when `aged` is set.
    async fn build(aged: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let repository = temp.path().join("repo");
        let mut owner = LocalOwnerRepository::initialize(
            &repository,
            InitializeOptions {
                repository_id: "0123456789abcdef0123456789abcdef01234567",
                owner_id: "owner",
                date: "2026-11-20T00:00:00",
                user: b"Root",
                password: "secret",
                sha1: false,
                content_limits: bounds().content,
                parse_limits: bounds().parser,
            },
        )
        .await
        .unwrap();
        let view = owner
            .register_checkout("work", &root, bounds())
            .await
            .unwrap();
        let mut fixture = Self {
            versions: vec![view.head.clone()],
            _temp: temp,
            repository,
            root,
            owner,
            view,
            aged,
        };
        let mut previous: &[File<'_>] = &[];
        for (index, files) in [V1, V2, V3].into_iter().enumerate() {
            fixture
                .commit(previous, files, &format!("2026-11-20T00:00:0{}", index + 1))
                .await;
            previous = files;
        }
        fixture
    }

    /// Commit a version over the previous one.
    async fn commit(&mut self, previous: &[File<'_>], files: &[File<'_>], date: &str) {
        let (limits, tracking) = (bounds(), tracking());
        let old: BTreeSet<&str> = previous.iter().map(|f| f.0).collect();
        let new: BTreeSet<&str> = files.iter().map(|f| f.0).collect();
        let gone: Vec<&str> = old.difference(&new).copied().collect();
        for path in &gone {
            std::fs::remove_file(self.root.join(path)).unwrap();
            let mut dir = Path::new(path).parent();
            while let Some(above) = dir.filter(|d| !d.as_os_str().is_empty()) {
                if std::fs::remove_dir(self.root.join(above)).is_err() {
                    break;
                }
                dir = above.parent();
            }
        }
        write_files(&self.root, files);
        if self.aged {
            let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
            for (path, _, _) in files {
                let file = std::fs::File::options()
                    .write(true)
                    .open(self.root.join(path))
                    .unwrap();
                file.set_modified(old).unwrap();
            }
        }
        if !gone.is_empty() {
            self.view = self
                .owner
                .remove_files("work", &gone, &self.view, limits, tracking)
                .await
                .unwrap();
        }
        let added: Vec<&str> = new.difference(&old).copied().collect();
        if !added.is_empty() {
            self.view = self
                .owner
                .add_files("work", &added, &self.view, limits, tracking)
                .await
                .unwrap();
        }
        let paths: Vec<&str> = new.iter().copied().collect();
        // The first commit starts the private branch `work`, and each later commit
        // follows it.
        let options = CommitOptions {
            branch: (self.versions.len() == 1).then_some("work"),
            ..CommitOptions::default()
        };
        let outcome = self
            .owner
            .commit_with_options(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &self.view,
                    paths: &paths,
                    actor: b"User",
                    comment: b"save",
                    date: date.as_bytes(),
                },
                options,
                limits,
                tracking,
            )
            .await
            .unwrap();
        let PrivateRecordingOutcome::Recorded {
            view, native_name, ..
        } = outcome
        else {
            panic!("no change");
        };
        self.view = view;
        self.versions.push(native_name);
    }

    /// Run an update or a checkout.
    async fn run(
        &mut self,
        version: Option<&str>,
        kind: MaterializeKind,
        dry_run: bool,
    ) -> Result<UpdateOutcome, StorageError> {
        let view = self.view.clone();
        let result = self
            .owner
            .update_checkout(
                "work",
                UpdateRequest {
                    compartment: None,
                    expected: &view,
                    version,
                    kind,
                    dry_run,
                    command: "update",
                    planned: &Default::default(),
                },
                bounds(),
                tracking(),
            )
            .await;
        if let Ok(outcome) = &result {
            self.view = outcome.view.clone();
        }
        result
    }

    /// Update to a version.
    async fn update(&mut self, version: &str) -> Result<UpdateOutcome, StorageError> {
        self.run(Some(version), MaterializeKind::Update, false)
            .await
    }

    /// Finish an interrupted update and read the view again.
    async fn finish(&mut self) -> Result<bool, StorageError> {
        let finished = self.owner.finish_update("work", bounds(), tracking()).await;
        self.view = self.owner.read_view("work", bounds()).await.unwrap();
        finished
    }

    /// Prove the repository and check its state.
    async fn verified(&mut self) {
        self.owner.verify(bounds()).await.unwrap();
        assert_eq!(self.owner.unfinished_update("work").await.unwrap(), None);
    }

    /// Check that the tree is that of a version, and that no temporary file is left.
    fn holds(&self, files: &[File<'_>]) {
        let (found, directories) = tree(&self.root);
        assert_eq!(found, expected(files));
        let wanted: BTreeSet<String> = files
            .iter()
            .flat_map(|(path, _, _)| {
                let mut above = Vec::new();
                let mut rest = *path;
                while let Some((dir, _)) = rest.rsplit_once('/') {
                    above.push(dir.to_owned());
                    rest = dir;
                }
                above
            })
            .collect();
        assert_eq!(directories, wanted);
    }
}

/// Run a test step at a named point of the writes.
fn at(step: impl FnMut(&str, &str) -> Result<(), StorageError> + 'static) {
    write::HOOK.with(|slot| *slot.borrow_mut() = Some(Box::new(step)));
}

/// Clear the test step.
fn clear() {
    write::HOOK.with(|slot| *slot.borrow_mut() = None);
}

/// Moves forward and backward give exact trees, and a move to the root writes its
/// empty tree. Each empty directory goes, and the proof passes at each step.
#[tokio::test]
async fn updates_move_between_versions_and_keep_the_proof() {
    let mut f = Fixture::new().await;
    f.holds(V3);
    let v1 = f.versions[1].clone();
    let outcome = f.update(&v1[..8]).await.unwrap();
    f.holds(V1);
    f.verified().await;
    assert_eq!(f.view.head, v1);
    assert_eq!(f.view.generation, 4);
    let lines: Vec<(&str, &str)> = outcome
        .changes
        .iter()
        .map(|c| (c.action.word(), c.path.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("UPDATE", "a"),
            ("ADD", "d/b"),
            ("REMOVE", "d/e/f"),
            ("REMOVE", "g"),
            ("UNCHANGED", "m"),
            ("UNCHANGED", "x")
        ]
    );
    assert_eq!(outcome.modified, 4);
    // A commit from an older version would fork the branch.
    std::fs::write(f.root.join("a"), b"fork").unwrap();
    let view = f.view.clone();
    let fork = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["a", "d/b", "m", "x"],
                actor: b"User",
                comment: b"fork",
                date: b"2026-11-20T00:00:09",
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap_err();
    assert!(
        fork.operation.starts_with("would fork"),
        "{}",
        fork.operation
    );
    std::fs::write(f.root.join("a"), b"one").unwrap();
    // next, then the root, then back, then the leaf of the branch.
    f.update("next").await.unwrap();
    f.holds(V2);
    // The root holds no file, so an update to it removes every working file.
    let root = f.versions[0].clone();
    let outcome = f.update(&root).await.unwrap();
    assert!(outcome.wrote);
    f.holds(&[]);
    f.verified().await;
    assert_eq!(f.view.head, root);
    let v2 = f.versions[2].clone();
    f.update(&v2).await.unwrap();
    f.holds(V2);
    assert_eq!(f.view.head, v2);
    let outcome = f.run(None, MaterializeKind::Update, false).await.unwrap();
    f.holds(V3);
    f.verified().await;
    assert!(outcome.changes.iter().any(|c| c.action == FileAction::Add));
    // At the tip, update changes nothing and says so.
    let outcome = f.update("tip").await.unwrap();
    assert!(!outcome.wrote && outcome.modified == 0);
    // A missing file is not an edit, and update writes it again.
    std::fs::remove_file(f.root.join("d/e/f")).unwrap();
    std::fs::remove_dir(f.root.join("d/e")).unwrap();
    let outcome = f.update("current").await.unwrap();
    assert_eq!(outcome.modified, 1);
    f.holds(V3);
    f.verified().await;
    // A dry run changes nothing.
    let before = f.view.clone();
    let outcome = f
        .run(Some(&v1), MaterializeKind::Update, true)
        .await
        .unwrap();
    assert!(!outcome.wrote && outcome.modified == 4);
    assert_eq!(f.view, before);
    f.holds(V3);
    // A checkout lists the tree, and at the same version does nothing.
    let outcome = f
        .run(Some(&v1), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    assert_eq!(outcome.tree, ["a", "d/b", "m", "x"]);
    f.holds(V1);
    let outcome = f
        .run(Some(&v1), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    assert!(!outcome.wrote);
    // The next commit after a return to the tip records normally.
    f.update("tip").await.unwrap();
    f.commit(V3, V1, "2026-11-20T00:00:09").await;
    f.holds(V1);
    f.verified().await;
}

/// An edit, a changed executable bit and a pending addition each refuse the move,
/// with the path, before any write.
#[tokio::test]
async fn edits_refuse_the_move_before_any_write() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    std::fs::write(f.root.join("a"), b"edited!").unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(
        error.operation.contains("EDITED   a"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edited!");
    // The same size in the same second needs the hash, which finds it.
    std::fs::write(f.root.join("a"), b"THREE").unwrap();
    assert!(
        f.update(&v1)
            .await
            .unwrap_err()
            .operation
            .contains("EDITED   a")
    );
    std::fs::write(f.root.join("a"), b"three").unwrap();
    std::fs::set_permissions(f.root.join("x"), std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        f.update(&v1)
            .await
            .unwrap_err()
            .operation
            .contains("EDITED   x")
    );
    std::fs::set_permissions(f.root.join("x"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(f.root.join("new"), b"n").unwrap();
    f.view = f
        .owner
        .add_files("work", &["new"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    assert!(
        f.update(&v1)
            .await
            .unwrap_err()
            .operation
            .contains("ADDED    new")
    );
    let new: &[File<'_>] = &[("new", b"n", false)];
    f.holds(&[V3, new].concat());
    f.verified().await;
}

/// An untracked entry in the way refuses the move, and an identical file is adopted.
#[tokio::test]
async fn untracked_entries_in_the_way_refuse_and_identical_files_are_adopted() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    std::fs::create_dir_all(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d/b"), b"mine").unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(
        error.operation.contains("d/b (an untracked file)"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d/b")).unwrap(), b"mine");
    std::fs::write(f.root.join("d/b"), b"bee").unwrap();
    f.update(&v1).await.unwrap();
    f.holds(V1);
    f.verified().await;
    // A file where the version needs a directory is in the way too.
    let v2 = f.versions[2].clone();
    std::fs::remove_dir_all(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d"), b"file").unwrap();
    // d/b is missing now, so it is not an edit, and d is untracked.
    let error = f.update(&v2).await.unwrap_err();
    assert!(
        error.operation.contains("  d (a file)"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d")).unwrap(), b"file");
}

/// A version that holds a reserved path is refused before any write.
#[tokio::test]
async fn reserved_paths_and_database_links_are_refused() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    // A tracked file that is a hard link to the database is never read or replaced.
    std::fs::remove_file(f.root.join("a")).unwrap();
    std::fs::hard_link(&f.repository, f.root.join("a")).unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(error.operation.contains("reserved"), "{}", error.operation);
    std::fs::remove_file(f.root.join("a")).unwrap();
    // So is an untracked one in the way of a new file.
    std::fs::create_dir_all(f.root.join("d")).unwrap();
    std::fs::hard_link(&f.repository, f.root.join("d/b")).unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(error.operation.contains("reserved"), "{}", error.operation);
    std::fs::remove_file(f.root.join("d/b")).unwrap();
    f.verified().await;
    f.update(&v1).await.unwrap();
    f.holds(V1);
    f.verified().await;
}

/// An untracked file that the plan adopts, and that changes before the update writes
/// it, stops the move at that file and keeps the edit, whether the size changes or not.
#[tokio::test]
async fn an_adopted_file_that_changes_after_the_plan_is_kept() {
    for edit in [&b"BEE"[..], b"bee and more"] {
        let mut f = Fixture::new().await;
        let v1 = f.versions[1].clone();
        std::fs::create_dir_all(f.root.join("d")).unwrap();
        std::fs::write(f.root.join("d/b"), b"bee").unwrap();
        let root = f.root.clone();
        at(move |point, _| {
            if point == "planned" {
                std::fs::write(root.join("d/b"), edit).unwrap();
            }
            Ok(())
        });
        let error = f.update(&v1).await.unwrap_err();
        clear();
        assert!(
            error.operation.contains("stopped at \"d/b\"")
                && error.operation.contains("holds bytes of neither version"),
            "{}",
            error.operation
        );
        assert_eq!(std::fs::read(f.root.join("d/b")).unwrap(), edit);
        assert_eq!(
            f.owner.unfinished_update("work").await.unwrap().as_deref(),
            Some("blocked")
        );
    }
}

/// After a failure that follows the stored plan, a retry of `prev` names the planned
/// version. The retry finishes at that version and never moves twice.
#[tokio::test]
async fn a_retry_after_the_plan_names_the_planned_version() {
    let mut f = Fixture::new().await;
    let tip = f.versions[f.versions.len() - 1].clone();
    let prev = f.versions[f.versions.len() - 2].clone();
    let planned = std::sync::Mutex::new(None);
    at(|point, _| {
        if point == "planned" {
            Err(StorageError::state("database is locked"))
        } else {
            Ok(())
        }
    });
    let view = f.view.clone();
    let error = f
        .owner
        .update_checkout(
            "work",
            UpdateRequest {
                compartment: None,
                expected: &view,
                version: Some("prev"),
                kind: MaterializeKind::Update,
                dry_run: false,
                command: "update",
                planned: &planned,
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap_err();
    clear();
    assert_eq!(error.operation, "database is locked");
    assert_eq!(planned.lock().unwrap().as_deref(), Some(prev.as_str()));
    assert!(f.finish().await.unwrap());
    let again = planned.lock().unwrap().clone().unwrap();
    let outcome = f.update(&again).await.unwrap();
    assert_eq!(outcome.to.hash, prev);
    assert_eq!(f.view.head, prev);
    assert_ne!(prev, tip);
    f.verified().await;
}

/// A crash at each step of the writes leaves the journal, and the next write
/// finishes the update.
#[tokio::test]
async fn a_crash_at_each_step_is_finished_by_recovery() {
    for (point, path) in [
        ("planned", ""),
        ("remove", "d/e/f"),
        ("remove", "g"),
        ("install", "a"),
        ("temp", "a"),
        ("temp", "d/b"),
        ("installed", "a"),
        ("installed", "d/b"),
        ("finish", ""),
    ] {
        let mut f = Fixture::new().await;
        let v1 = f.versions[1].clone();
        let (point_owned, path_owned) = (point.to_owned(), path.to_owned());
        at(move |p, q| {
            if p == point_owned && q == path_owned {
                Err(StorageError::state("injected crash"))
            } else {
                Ok(())
            }
        });
        let error = f.update(&v1).await.unwrap_err();
        clear();
        assert_eq!(error.operation, "injected crash", "{point} {path}");
        assert_eq!(
            f.owner.unfinished_update("work").await.unwrap().as_deref(),
            Some("pending"),
            "{point} {path}"
        );
        // A write is refused until the update is finished.
        let view = f.owner.read_view("work", bounds()).await.unwrap();
        let refused = f
            .owner
            .add_files("work", &["zz"], &view, bounds(), tracking())
            .await
            .unwrap_err();
        assert!(
            refused.operation.contains("did not finish"),
            "{}",
            refused.operation
        );
        assert!(f.finish().await.unwrap(), "{point} {path}");
        f.holds(V1);
        f.verified().await;
        assert_eq!(f.view.head, v1);
        assert!(!f.finish().await.unwrap());
    }
}

/// An edit made between the check and the write blocks the update at that path,
/// and keeps the edit. Moving the edit aside lets the next write finish.
#[tokio::test]
async fn an_edit_after_the_check_blocks_and_keeps_the_edit() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    let root = f.root.clone();
    at(move |point, _| {
        if point == "planned" {
            std::fs::write(root.join("a"), b"late edit").unwrap();
        }
        Ok(())
    });
    let error = f.update(&v1).await.unwrap_err();
    clear();
    assert!(
        error.operation.contains("stopped at \"a\""),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"late edit");
    assert_eq!(
        f.owner.unfinished_update("work").await.unwrap().as_deref(),
        Some("blocked")
    );
    // Recovery stays blocked while the edit is there.
    assert!(f.finish().await.is_err());
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"late edit");
    std::fs::rename(f.root.join("a"), f._temp.path().join("saved")).unwrap();
    assert!(f.finish().await.unwrap());
    f.holds(V1);
    f.verified().await;
    assert_eq!(
        std::fs::read(f._temp.path().join("saved")).unwrap(),
        b"late edit"
    );
}

/// An untracked file created where the update adds a file is never replaced.
#[tokio::test]
async fn an_untracked_file_created_during_the_command_is_kept() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    let root = f.root.clone();
    at(move |point, path| {
        if point == "install" && path == "d/b" {
            std::fs::write(root.join("d/b"), b"raced in").unwrap();
        }
        Ok(())
    });
    let error = f.update(&v1).await.unwrap_err();
    clear();
    assert!(error.operation.contains("appeared"), "{}", error.operation);
    assert_eq!(std::fs::read(f.root.join("d/b")).unwrap(), b"raced in");
    assert!(
        tree(&f.root)
            .0
            .keys()
            .all(|path| !path.contains(".gossil-tmp-"))
    );
    std::fs::remove_file(f.root.join("d/b")).unwrap();
    assert!(f.finish().await.unwrap());
    f.holds(V1);
    f.verified().await;
}

/// A directory swapped for a symlink during the command is never written through.
#[tokio::test]
async fn a_directory_swapped_for_a_symlink_is_never_written_through() {
    let mut f = Fixture::new().await;
    let v2 = f.versions[2].clone();
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    let outside = tempfile::tempdir().unwrap();
    let (root, target) = (f.root.clone(), outside.path().to_path_buf());
    // The update to v2 writes d/e/f. Swap d for a symlink just before the write.
    at(move |point, path| {
        if point == "temp" && path == "d/e/f" {
            std::fs::rename(root.join("d"), root.join("d-moved")).unwrap();
            std::os::unix::fs::symlink(&target, root.join("d")).unwrap();
        }
        Ok(())
    });
    let error = f.update(&v2).await.unwrap_err();
    clear();
    assert!(!error.operation.is_empty());
    assert!(std::fs::read_dir(outside.path()).unwrap().next().is_none());
    assert!(!f.root.join("d-moved/e/f").exists());
    assert!(
        tree(&f.root)
            .0
            .keys()
            .all(|path| !path.contains(".gossil-tmp-"))
    );
    std::fs::remove_file(f.root.join("d")).unwrap();
    std::fs::rename(f.root.join("d-moved"), f.root.join("d")).unwrap();
    assert!(f.finish().await.unwrap());
    f.holds(V2);
    f.verified().await;
}

/// A file of the version where a directory with only removed files stands, and
/// the reverse, are both written.
#[tokio::test]
async fn a_file_and_a_directory_can_trade_places() {
    let mut f = Fixture::new().await;
    // v4 puts a file at d, where v3 has the directory d/e/f.
    let v4: &[File<'_>] = &[
        ("a", b"three", false),
        ("d", b"now a file", false),
        ("g", b"gee", false),
        ("m", b"mode", true),
        ("x", b"ex", true),
    ];
    f.commit(V3, v4, "2026-11-20T00:00:04").await;
    f.holds(v4);
    let v3 = f.versions[3].clone();
    f.update(&v3).await.unwrap();
    f.holds(V3);
    f.verified().await;
    f.update("tip").await.unwrap();
    f.holds(v4);
    f.verified().await;
    // An untracked file in the directory keeps it, and refuses the move.
    f.update(&v3).await.unwrap();
    std::fs::write(f.root.join("d/e/mine"), b"m").unwrap();
    let error = f.update("tip").await.unwrap_err();
    assert!(
        error
            .operation
            .contains("d (a directory with untracked entries)"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d/e/mine")).unwrap(), b"m");
}

/// A leftover temporary file that is not a prefix of the content blocks recovery.
#[tokio::test]
async fn an_unknown_temporary_file_blocks_recovery() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    at(|point, path| {
        if point == "planned" && path.is_empty() {
            Err(StorageError::state("injected crash"))
        } else {
            Ok(())
        }
    });
    f.update(&v1).await.unwrap_err();
    clear();
    let operation = format!("update:4:{v1}");
    let name = temp_name(&operation, "a").unwrap();
    let stray = f.root.join(name.to_str().unwrap());
    std::fs::write(&stray, b"not the content").unwrap();
    let error = f.finish().await.unwrap_err();
    assert!(
        error.operation.contains("unknown file"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(&stray).unwrap(), b"not the content");
    std::fs::write(&stray, b"o").unwrap();
    assert!(f.finish().await.unwrap());
    f.holds(V1);
    f.verified().await;
}

/// Run SQL on the repository through a second connection, as a tamper would.
async fn tamper(repository: &Path, sql: &str) {
    let database = libsql::Builder::new_local(repository)
        .build()
        .await
        .unwrap();
    database
        .connect()
        .unwrap()
        .execute_batch(&format!("PRAGMA foreign_keys=OFF;{sql}"))
        .await
        .unwrap();
}

/// Open refuses a journal that does not match the state of the checkout, so a stale or
/// forged journal never drives a write. A matching journal opens.
#[tokio::test]
async fn open_refuses_a_journal_that_does_not_match_the_checkout() {
    const RECOVERING: &str = "UPDATE g_checkout SET availability='recovering';";
    const JOURNAL: &str = "INSERT INTO g_journal SELECT checkout_id,'t',generation-1,pending_version-1,pending_version,generation,head,head,'pending' FROM g_checkout;";
    let refused = "the journal of an unfinished update does not match the checkout";
    let cases = [
        ("a journal on a ready checkout", JOURNAL.to_owned()),
        (
            "a recovering checkout with no journal",
            RECOVERING.to_owned(),
        ),
        (
            "a blocked checkout with no journal",
            "UPDATE g_checkout SET availability='blocked';".to_owned(),
        ),
        (
            "a journal of another generation",
            format!(
                "{RECOVERING}INSERT INTO g_journal SELECT checkout_id,'t',generation-2,pending_version-1,pending_version,generation-1,head,head,'pending' FROM g_checkout;"
            ),
        ),
        (
            "a journal of another pending version",
            format!(
                "{RECOVERING}INSERT INTO g_journal SELECT checkout_id,'t',generation-1,pending_version,pending_version+1,generation,head,head,'pending' FROM g_checkout;"
            ),
        ),
        (
            "a journal of another head",
            format!(
                "{RECOVERING}INSERT INTO g_journal SELECT checkout_id,'t',generation-1,pending_version-1,pending_version,generation,head,'0','pending' FROM g_checkout;"
            ),
        ),
        (
            "a blocked checkout with a pending journal",
            format!("UPDATE g_checkout SET availability='blocked';{JOURNAL}"),
        ),
    ];
    // A file row of a checkout that is not registered is refused by the check of the
    // rows of each checkout.
    let f = Fixture::new().await;
    tamper(
        &f.repository,
        &format!(
            "{RECOVERING}{JOURNAL}INSERT INTO g_journal_file VALUES('other','a',NULL,NULL,NULL,NULL,'pending','absent','absent');"
        ),
    )
    .await;
    let error = LocalOwnerRepository::open(&f.repository, bounds())
        .await
        .err()
        .map(|e| e.operation);
    assert_eq!(
        error.as_deref(),
        Some("checkout rows name no registered checkout")
    );
    f.holds(V3);
    for (case, sql) in cases {
        let f = Fixture::new().await;
        tamper(&f.repository, &sql).await;
        let error = LocalOwnerRepository::open(&f.repository, bounds())
            .await
            .err()
            .map(|e| e.operation);
        assert_eq!(error.as_deref(), Some(refused), "{case}");
        f.holds(V3);
    }
    // The control: a journal that names the state of the checkout opens, and the
    // next write finishes it.
    let f = Fixture::new().await;
    tamper(&f.repository, &format!("{RECOVERING}{JOURNAL}")).await;
    let mut owner = LocalOwnerRepository::open(&f.repository, bounds())
        .await
        .unwrap();
    assert_eq!(
        owner.unfinished_update("work").await.unwrap().as_deref(),
        Some("pending")
    );
    assert!(
        owner
            .finish_update("work", bounds(), tracking())
            .await
            .unwrap()
    );
    owner.verify(bounds()).await.unwrap();
    f.holds(V3);
}

/// After a crash, commit and rm each refuse until the update finishes, and change
/// nothing.
#[tokio::test]
async fn writes_wait_for_an_unfinished_update() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    at(|point, _| {
        if point == "planned" {
            Err(StorageError::state("injected crash"))
        } else {
            Ok(())
        }
    });
    f.update(&v1).await.unwrap_err();
    clear();
    let view = f.owner.read_view("work", bounds()).await.unwrap();
    let (limits, tracking) = (bounds(), tracking());
    let commit = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["a", "d/b", "m", "x"],
                actor: b"User",
                comment: b"x",
                date: b"2026-11-20T00:00:09",
            },
            limits,
            tracking,
        )
        .await
        .unwrap_err();
    let rm = f
        .owner
        .remove_files("work", &["a"], &view, limits, tracking)
        .await
        .unwrap_err();
    for error in [commit, rm] {
        assert!(
            error.operation.contains("did not finish"),
            "{}",
            error.operation
        );
    }
    // The crash came before any file write, and the refusals wrote nothing.
    f.holds(V3);
    assert_eq!(f.owner.read_view("work", bounds()).await.unwrap(), view);
    assert!(f.finish().await.unwrap());
    f.holds(V1);
    f.verified().await;
}

/// A version that holds a symlink is refused as unsupported, which the CLI maps to
/// exit 69, before any file is read or written.
#[tokio::test]
async fn a_symlink_in_a_version_is_unsupported() {
    let mut f = Fixture::new().await;
    let hash = "0".repeat(64);
    let body = format!("C link\nD 2026-11-20T00:00:09.000\nF a {hash} l\nU User\n");
    let checksum = crate::content_hash::hex(&crate::artifact_checksum::md5(body.as_bytes()));
    let manifest = format!("{body}Z {checksum}\n").into_bytes();
    let (_, mut work, _) = super::super::verification::proof_ledgers(bounds()).unwrap();
    let mut tx = f.owner.store.begin_write().await.unwrap();
    let artifact =
        crate::artifact::parse_artifact(&manifest, bounds().parser, &super::super::OwnerDates(&tx))
            .await
            .unwrap();
    let error = tx
        .manifest_files(0, &artifact, bounds(), &mut work)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert!(crate::storage::unsupported(&error), "{error}");
    assert!(
        error.operation.contains("symlink \"a\""),
        "{}",
        error.operation
    );
    f.holds(V3);
    f.verified().await;
}

/// Only the manifest of a private check-in of a compartment may hold a captured path.
/// The read refuses one in the manifest of RID 1 of the fixture as an invalid tracking
/// path, as it did before captures.
#[tokio::test]
async fn a_captured_path_outside_a_compartment_check_in_is_refused() {
    let mut f = Fixture::new().await;
    let hash = "0".repeat(64);
    let body = format!("C x\nD 2026-11-20T00:00:09.000\nF .gossil/capture/s/f {hash}\nU User\n");
    let checksum = crate::content_hash::hex(&crate::artifact_checksum::md5(body.as_bytes()));
    let manifest = format!("{body}Z {checksum}\n").into_bytes();
    let (_, mut work, _) = super::super::verification::proof_ledgers(bounds()).unwrap();
    let mut tx = f.owner.store.begin_write().await.unwrap();
    let artifact =
        crate::artifact::parse_artifact(&manifest, bounds().parser, &super::super::OwnerDates(&tx))
            .await
            .unwrap();
    let error = tx
        .manifest_files(1, &artifact, bounds(), &mut work)
        .await
        .unwrap_err();
    tx.rollback().await.unwrap();
    assert_eq!(error.operation, "invalid tracking path");
    f.holds(V3);
    f.verified().await;
}

/// `checkout` to the current version writes nothing, a missing file included, as
/// Fossil's checkout does. `update` to the current version writes it again.
#[tokio::test]
async fn checkout_to_the_current_version_writes_no_missing_file() {
    let mut f = Fixture::new().await;
    let tip = f.versions[3].clone();
    std::fs::remove_file(f.root.join("g")).unwrap();
    let outcome = f
        .run(Some(&tip), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    assert!(!outcome.wrote);
    assert!(!f.root.join("g").exists());
    let outcome = f
        .run(Some(&tip), MaterializeKind::Update, false)
        .await
        .unwrap();
    assert!(outcome.wrote && outcome.modified == 1);
    f.holds(V3);
    f.verified().await;
}

/// An empty untracked directory inside a directory that the version replaces with a
/// file is in the way, and the refusal comes before any write.
#[tokio::test]
async fn an_empty_untracked_directory_in_the_way_is_refused_before_any_write() {
    let mut f = Fixture::new().await;
    let v4: &[File<'_>] = &[
        ("a", b"three", false),
        ("d", b"now a file", false),
        ("g", b"gee", false),
        ("m", b"mode", true),
        ("x", b"ex", true),
    ];
    f.commit(V3, v4, "2026-11-20T00:00:04").await;
    let v3 = f.versions[3].clone();
    f.update(&v3).await.unwrap();
    std::fs::create_dir(f.root.join("d/empty")).unwrap();
    let error = f.update("tip").await.unwrap_err();
    assert!(
        error
            .operation
            .contains("d (a directory with untracked entries)"),
        "{}",
        error.operation
    );
    assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
    assert_eq!(std::fs::read(f.root.join("d/e/f")).unwrap(), b"deep");
    assert!(f.root.join("d/empty").is_dir());
    std::fs::remove_dir(f.root.join("d/empty")).unwrap();
    f.update("tip").await.unwrap();
    f.holds(v4);
    f.verified().await;
}

/// A changed executable bit made after the plan, in the window of a crash, is an
/// edit. Recovery stops at the path and keeps the bit and the bytes.
#[tokio::test]
async fn recovery_keeps_an_executable_bit_changed_after_the_plan() {
    for (path, version) in [("a", 1), ("g", 1)] {
        let mut f = Fixture::new().await;
        let target = f.versions[version].clone();
        at(|point, _| {
            if point == "planned" {
                Err(StorageError::state("injected crash"))
            } else {
                Ok(())
            }
        });
        f.update(&target).await.unwrap_err();
        clear();
        // a is replaced and g is removed by the move to the first version.
        std::fs::set_permissions(f.root.join(path), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        let error = f.finish().await.unwrap_err();
        assert!(
            error.operation.contains(&format!("stopped at {path:?}")),
            "{}",
            error.operation
        );
        let mode = std::fs::metadata(f.root.join(path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0o111, "{path}");
        let bytes = V3.iter().find(|file| file.0 == path).unwrap().1;
        assert_eq!(std::fs::read(f.root.join(path)).unwrap(), bytes);
        // Putting the bit back lets the update finish.
        std::fs::set_permissions(f.root.join(path), std::fs::Permissions::from_mode(0o644))
            .unwrap();
        assert!(f.finish().await.unwrap());
        f.holds(V1);
        f.verified().await;
    }
}

/// An empty untracked directory where the version adds a file is in the way, and
/// stays.
#[tokio::test]
async fn an_empty_untracked_directory_where_a_file_goes_is_refused() {
    let mut f = Fixture::new().await;
    let (v1, v2) = (f.versions[1].clone(), f.versions[2].clone());
    f.update(&v1).await.unwrap();
    std::fs::create_dir(f.root.join("c")).unwrap();
    let error = f.update(&v2).await.unwrap_err();
    assert!(
        error.operation.contains("  c (a directory)"),
        "{}",
        error.operation
    );
    assert!(f.root.join("c").is_dir());
    assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
    std::fs::remove_dir(f.root.join("c")).unwrap();
    f.holds(V1);
    f.update(&v2).await.unwrap();
    f.holds(V2);
    f.verified().await;
}

/// After an update to an older version or to the shared root, the timeline still
/// lists every check-in from the tip, with the shared root last.
#[tokio::test]
async fn the_timeline_starts_at_the_tip_after_an_update() {
    let mut f = Fixture::new().await;
    let tip_first: Vec<String> = f.versions.iter().rev().cloned().collect();
    for target in [f.versions[1].clone(), f.versions[0].clone()] {
        f.update(&target).await.unwrap();
        let listed: Vec<String> = f
            .owner
            .recorded_timeline("work", bounds())
            .await
            .unwrap()
            .into_iter()
            .map(|checkin| checkin.hash)
            .collect();
        assert_eq!(listed, tip_first, "{target}");
    }
    // The root stays the leaf of trunk, because the private branch leaves it, so a
    // commit at the root records a public check-in on trunk.
    std::fs::write(f.root.join("n"), b"new").unwrap();
    f.view = f
        .owner
        .add_files("work", &["n"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    let view = f.view.clone();
    let outcome = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["n"],
                actor: b"User",
                comment: b"trunk",
                date: b"2026-11-20T00:00:09",
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap();
    let PrivateRecordingOutcome::Recorded { private, .. } = outcome else {
        panic!("no change");
    };
    assert!(!private);
    f.verified().await;
}

/// With the repository inside the checkout, a version that holds a file at the name
/// of a sidecar of the database is refused, and the database and its sidecars stay.
#[tokio::test]
async fn a_version_never_writes_a_sidecar_of_a_database_in_the_checkout() {
    for sidecar in ["sub/repo-journal", "sub/repo-wal"] {
        let mut f = Fixture::new().await;
        let v4: &[File<'_>] = &[V3, &[(sidecar, b"not a sidecar", false)]].concat();
        f.commit(V3, v4, "2026-11-20T00:00:04").await;
        let (v3, tip) = (f.versions[3].clone(), f.versions[4].clone());
        f.update(&v3).await.unwrap();
        f.holds(V3);
        // Move the closed repository into the checkout, at sub/repo.
        let Fixture {
            _temp: temp,
            repository,
            root,
            owner,
            ..
        } = f;
        drop(owner);
        std::fs::create_dir(root.join("sub")).unwrap();
        let inside = root.join("sub/repo");
        std::fs::rename(&repository, &inside).unwrap();
        for suffix in ["-wal", "-shm", "-journal"] {
            let old = PathBuf::from(format!("{}{suffix}", repository.display()));
            if old.exists() {
                std::fs::rename(&old, format!("{}{suffix}", inside.display())).unwrap();
            }
        }
        let mut owner = LocalOwnerRepository::open(&inside, bounds()).await.unwrap();
        let view = owner.read_view("work", bounds()).await.unwrap();
        let database = std::fs::read(&inside).unwrap();
        let sidecars: Vec<_> = std::fs::read_dir(root.join("sub"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        let error = owner
            .update_checkout(
                "work",
                UpdateRequest {
                    compartment: None,
                    expected: &view,
                    version: Some(&tip),
                    kind: MaterializeKind::Update,
                    dry_run: false,
                    command: "update",
                    planned: &Default::default(),
                },
                bounds(),
                tracking(),
            )
            .await
            .unwrap_err();
        assert!(
            error.operation.contains("reserved"),
            "{sidecar}: {}",
            error.operation
        );
        assert_eq!(
            owner.unfinished_update("work").await.unwrap(),
            None,
            "{sidecar}"
        );
        assert_eq!(std::fs::read(&inside).unwrap(), database);
        let after: Vec<_> = std::fs::read_dir(root.join("sub"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(after, sidecars, "{sidecar}");
        owner.verify(bounds()).await.unwrap();
        drop(temp);
    }
}

/// The readers of rows refuse each wrong shape with the message that they are given.
#[test]
fn row_readers_refuse_wrong_shapes() {
    let message = |error: StorageError| error.operation;
    assert!(ensure(true, "no").is_ok());
    assert_eq!(message(ensure(false, "no").unwrap_err()), "no");
    let utf8 = String::from_utf8(vec![0xff]).unwrap_err();
    assert_eq!(message(because("cause")(utf8)), "cause");
    let text = Value::Text("t".into());
    assert_eq!(text_value(&text, "m").unwrap(), "t");
    assert_eq!(blob_value(&Value::Blob(b"b".to_vec()), "m").unwrap(), b"b");
    assert_eq!(message(blob_value(&text, "m").unwrap_err()), "m");
    assert_eq!(text_value(&Value::Blob(b"b".to_vec()), "m").unwrap(), "b");
    assert_eq!(
        message(text_value(&Value::Blob(vec![0xff]), "m").unwrap_err()),
        "m"
    );
    assert_eq!(
        message(text_value(&Value::Integer(1), "m").unwrap_err()),
        "m"
    );
    assert_eq!(integer_value(&Value::Integer(4), "m").unwrap(), 4);
    assert_eq!(message(integer_value(&Value::Null, "m").unwrap_err()), "m");
    let row = vec![Value::Integer(1), Value::Null];
    assert!(columns::<2>(&row, "m").is_ok());
    assert_eq!(message(columns::<3>(&row, "m").unwrap_err()), "m");
    let rows = vec![row.clone(), row];
    assert!(at_most_one(&rows[..0], "m").unwrap().is_none());
    assert!(at_most_one(&rows[..1], "m").unwrap().is_some());
    assert_eq!(message(at_most_one(&rows, "m").unwrap_err()), "m");
    assert_eq!(message(exactly_one(&rows[..0], "m").unwrap_err()), "m");
    let null = Value::Null;
    assert_eq!(
        message(State::read(&Value::Text("regular".into()), &null, &null).unwrap_err()),
        JOURNAL_ROW
    );
    let mode = crate::storage::repository::recorded_history::file_mode;
    assert_eq!(mode(None, "p").unwrap(), 0);
    assert_eq!(mode(Some(b"x"), "p").unwrap(), 1);
    assert!(message(mode(Some(b"l"), "p").unwrap_err()).contains("symlink"));
    // Fossil writes `w` for a plain file whose F card also names a prior name.
    assert_eq!(mode(Some(b"w"), "p").unwrap(), 0);
    assert_eq!(
        message(mode(Some(b"q"), "p").unwrap_err()),
        "recording file mode"
    );
}

/// A version over the ceiling of paths, with a reserved path, or with two paths that
/// differ only in case on a file system that ignores case, is refused.
#[test]
fn target_paths_are_checked() {
    let version = |paths: &[&str]| RecordedCommit {
        rid: 1,
        hash: "h".into(),
        date: Vec::new(),
        julian: 0.0,
        receipt: 1,
        parents: Vec::new(),
        files: paths
            .iter()
            .map(|path| RecordedFile {
                path: (*path).into(),
                hash: "h".into(),
                rid: 1,
                mode: 0,
            })
            .collect(),
    };
    let limits = TrackingLimits {
        paths: 2,
        ..tracking()
    };
    assert!(check_target_paths(&version(&["a", "B"]), limits, false).is_ok());
    let error = |paths: &[&str], folds| {
        check_target_paths(&version(paths), limits, folds)
            .unwrap_err()
            .operation
    };
    assert!(error(&["a", "b", "c"], false).contains("more than the 2 files"));
    assert!(error(&["_FOSSIL_"], false).contains("reserved path"));
    assert!(error(&["a", "A"], true).contains("differs only in case"));
}

/// A view that is not the current one, a pending removal, and a file that became a
/// directory are refused before any write.
#[tokio::test]
async fn stale_views_removals_and_directories_refuse_the_move() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    let current = f.view.clone();
    f.view.generation += 1;
    let error = f.update(&v1).await.unwrap_err();
    assert_eq!(error.operation, "update checkout changed");
    f.view = current;
    std::fs::remove_file(f.root.join("a")).unwrap();
    std::fs::create_dir(f.root.join("a")).unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(
        error.operation.contains("EDITED   a (now a directory)"),
        "{}",
        error.operation
    );
    std::fs::remove_dir(f.root.join("a")).unwrap();
    let view = f.view.clone();
    f.view = f
        .owner
        .remove_files("work", &["g"], &view, bounds(), tracking())
        .await
        .unwrap();
    let error = f.update(&v1).await.unwrap_err();
    assert!(
        error.operation.contains("DELETED  g"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("g")).unwrap(), b"gee");
    assert!(!f.root.join("a").exists());
}

/// A file in place of the directory of a missing file, and a symlink where the
/// version adds a file, are in the way.
#[tokio::test]
async fn a_file_over_a_directory_and_a_symlink_are_in_the_way() {
    let mut f = Fixture::new().await;
    let v2 = f.versions[2].clone();
    std::fs::remove_dir_all(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d"), b"mine").unwrap();
    std::os::unix::fs::symlink("elsewhere", f.root.join("c")).unwrap();
    let error = f.update(&v2).await.unwrap_err();
    assert!(
        error.operation.contains("  d (a file)"),
        "{}",
        error.operation
    );
    assert!(
        error.operation.contains("  c (a symlink)"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d")).unwrap(), b"mine");
}

/// Files whose size and time match the record are trusted without a read, and the
/// move still gives the exact tree. The move stores the second at which it began as
/// the racy stamp, so the next status reads each file that the move wrote, and trusts
/// each file that it kept.
#[tokio::test]
async fn files_of_an_old_time_are_trusted_and_written_files_are_racy() {
    use crate::storage::repository::edits::EDITS_READ;
    let mut f = Fixture::build(true).await;
    let v1 = f.versions[1].clone();
    EDITS_READ.with(|read| read.borrow_mut().clear());
    f.update(&v1).await.unwrap();
    f.holds(V1);
    f.verified().await;
    EDITS_READ.with(|read| read.borrow_mut().clear());
    let states = f
        .owner
        .checkout_changes("work", false, bounds(), tracking())
        .await
        .unwrap();
    assert!(states.iter().all(|c| c.state == TrackedState::Unchanged));
    let read = EDITS_READ.with(|read| read.borrow().clone());
    // `a` and `d/b` were written. `m` changed only its bit, which keeps its time, and
    // `x` was kept, so neither is read.
    assert_eq!(read, ["a", "d/b"]);
}

/// A file that changes or goes away between the check and its removal is kept or
/// passed over.
#[tokio::test]
async fn a_file_that_changes_before_its_removal_is_kept() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    let root = f.root.clone();
    at(move |point, path| {
        if point == "remove" && path == "g" {
            std::fs::write(root.join("g"), b"gee and more").unwrap();
        }
        Ok(())
    });
    let error = f.update(&v1).await.unwrap_err();
    clear();
    assert!(
        error.operation.contains("stopped at \"g\""),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("g")).unwrap(), b"gee and more");
    std::fs::remove_file(f.root.join("g")).unwrap();
    assert!(f.finish().await.unwrap());
    f.holds(V1);
    // A file that goes away just before its removal is passed over.
    f.update("tip").await.unwrap();
    let root = f.root.clone();
    at(move |point, path| {
        if point == "remove" && path == "g" {
            std::fs::remove_file(root.join("g")).unwrap();
        }
        Ok(())
    });
    let result = f.update(&v1).await;
    clear();
    result.unwrap();
    f.holds(V1);
    f.verified().await;
}

/// An untracked entry that appears in a directory that the move replaces by a file
/// keeps the directory, and stops the move there.
#[tokio::test]
async fn an_entry_in_a_directory_that_goes_stops_the_move() {
    let mut f = Fixture::new().await;
    let v4: &[File<'_>] = &[
        ("a", b"three", false),
        ("d", b"now a file", false),
        ("g", b"gee", false),
        ("m", b"mode", true),
        ("x", b"ex", true),
    ];
    f.commit(V3, v4, "2026-11-20T00:00:04").await;
    let v3 = f.versions[3].clone();
    f.update(&v3).await.unwrap();
    let root = f.root.clone();
    at(move |point, path| {
        if point == "remove" && path == "d/e/f" {
            std::fs::write(root.join("d/e/mine"), b"m").unwrap();
        }
        Ok(())
    });
    let error = f.update("tip").await.unwrap_err();
    clear();
    assert!(
        error.operation.contains("stopped at \"d\"") && error.operation.contains("untracked entry"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d/e/mine")).unwrap(), b"m");
}

/// A file that changes between the check of its bytes and the change of its mode
/// stops the move, and keeps the change.
#[tokio::test]
async fn a_file_that_changes_before_its_mode_change_is_kept() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    let root = f.root.clone();
    at(move |point, path| {
        if point == "mode" && path == "m" {
            std::fs::write(root.join("m"), b"edited").unwrap();
        }
        Ok(())
    });
    let error = f.update(&v1).await.unwrap_err();
    clear();
    assert!(
        error.operation.contains("stopped at \"m\""),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("m")).unwrap(), b"edited");
}

/// After a crash, recovery stops at each path that the user changed in a way that
/// neither version explains, names it and keeps it.
#[tokio::test]
async fn recovery_stops_at_each_kind_of_change() {
    type Change = fn(&Path);
    // The path where recovery stops, the change, the reason and the entry that the
    // change made.
    let cases: [(&str, Change, &str, &str); 5] = [
        (
            "g",
            |root| {
                std::fs::remove_file(root.join("g")).unwrap();
                std::fs::create_dir(root.join("g")).unwrap();
            },
            "the path is now a directory",
            "g",
        ),
        (
            "a",
            |root| {
                std::fs::remove_file(root.join("a")).unwrap();
                std::fs::create_dir(root.join("a")).unwrap();
            },
            "the path is a directory",
            "a",
        ),
        (
            "d/b",
            |root| {
                std::fs::remove_dir_all(root.join("d")).unwrap();
                std::fs::write(root.join("d"), b"mine").unwrap();
            },
            "\"d\" is not a directory",
            "d",
        ),
        (
            "d/b",
            |root| std::fs::write(root.join("d/b"), b"untracked").unwrap(),
            "holds bytes of neither version",
            "d/b",
        ),
        (
            "a",
            |root| {
                std::fs::write(root.join("a"), b"one").unwrap();
                std::fs::set_permissions(root.join("a"), std::fs::Permissions::from_mode(0o755))
                    .unwrap();
            },
            "its executable bit was changed",
            "a",
        ),
    ];
    for (path, change, reason, kept) in cases {
        let mut f = Fixture::new().await;
        let v1 = f.versions[1].clone();
        at(|point, _| {
            if point == "planned" {
                Err(StorageError::state("injected crash"))
            } else {
                Ok(())
            }
        });
        let crashed = f.update(&v1).await.unwrap_err();
        clear();
        assert_eq!(crashed.operation, "injected crash");
        change(&f.root);
        let entry = |root: &Path| {
            let (files, directories) = tree(root);
            (files.get(kept).cloned(), directories.contains(kept))
        };
        let before = entry(&f.root);
        let error = f.finish().await.unwrap_err();
        assert!(
            error.operation.contains(&format!("stopped at {path:?}"))
                && error.operation.contains(reason),
            "{reason}: {}",
            error.operation
        );
        assert_eq!(entry(&f.root), before, "{reason}");
        assert_eq!(
            f.owner.unfinished_update("work").await.unwrap().as_deref(),
            Some("blocked")
        );
    }
}

/// A pending addition whose file is gone still refuses the move, and keeps its row.
#[tokio::test]
async fn a_missing_pending_addition_refuses_the_move() {
    {
        let mut f = Fixture::new().await;
        let v1 = f.versions[1].clone();
        std::fs::write(f.root.join("n"), b"new").unwrap();
        let view = f.view.clone();
        f.view = f
            .owner
            .add_files("work", &["n"], &view, bounds(), tracking())
            .await
            .unwrap();
        std::fs::remove_file(f.root.join("n")).unwrap();
        let error = f.update(&v1).await.unwrap_err();
        assert!(
            error.operation.contains("ADDED    n"),
            "{}",
            error.operation
        );
        f.holds(V3);
        let states = f
            .owner
            .checkout_changes("work", false, bounds(), tracking())
            .await
            .unwrap();
        assert!(
            states
                .iter()
                .any(|c| c.path == "n" && c.state == TrackedState::Missing)
        );
    }
}

/// An update that puts a directory where a file was is finished by recovery after a
/// crash at each later step, and the directory that it made is no conflict.
#[tokio::test]
async fn recovery_finishes_a_file_that_became_a_directory() {
    for (point, path) in [("installed", "d/e/f"), ("finish", "")] {
        let mut f = Fixture::new().await;
        let v4: &[File<'_>] = &[
            ("a", b"three", false),
            ("d", b"now a file", false),
            ("g", b"gee", false),
            ("m", b"mode", true),
            ("x", b"ex", true),
        ];
        f.commit(V3, v4, "2026-11-20T00:00:04").await;
        let v3 = f.versions[3].clone();
        at(move |p, q| {
            if p == point && q == path {
                Err(StorageError::state("injected crash"))
            } else {
                Ok(())
            }
        });
        let crashed = f.update(&v3).await.unwrap_err();
        clear();
        assert_eq!(crashed.operation, "injected crash", "{point}");
        assert!(f.finish().await.unwrap(), "{point}");
        f.holds(V3);
        f.verified().await;
    }
}

/// A directory that is moved out of the checkout, and replaced by a symlink, just
/// before a change of an executable bit, is never written through.
#[tokio::test]
async fn a_mode_change_never_follows_a_moved_directory() {
    let mut f = Fixture::new().await;
    let v4: &[File<'_>] = &[
        ("a", b"three", false),
        ("d/e/f", b"deep", true),
        ("g", b"gee", false),
        ("m", b"mode", true),
        ("x", b"ex", true),
    ];
    f.commit(V3, v4, "2026-11-20T00:00:04").await;
    let v3 = f.versions[3].clone();
    let (root, outside) = (f.root.clone(), f._temp.path().join("moved"));
    let moved = outside.clone();
    at(move |point, path| {
        if point == "mode" && path == "d/e/f" {
            std::fs::rename(root.join("d"), &moved).unwrap();
            std::os::unix::fs::symlink(&moved, root.join("d")).unwrap();
        }
        Ok(())
    });
    let result = f.update(&v3).await;
    clear();
    assert!(result.is_err(), "{result:?}");
    let mode = std::fs::metadata(outside.join("e/f"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "the moved file kept its bit");
}

/// A working copy whose head is not a check-in of the history is refused when the
/// SQLite file opens, since admission requires the head to be the root or a check-in,
/// and nothing is written.
#[tokio::test]
async fn a_head_that_is_no_checkin_is_refused() {
    let f = Fixture::new().await;
    // The checkout and its native keys both name the hash of a file, which is no
    // check-in of the history.
    tamper(
        &f.repository,
        "CREATE TEMP TABLE off AS SELECT rid,uuid FROM blob WHERE rid=(SELECT rid FROM g_vfile WHERE pathname='a');\
         UPDATE g_checkout SET head=(SELECT uuid FROM off);\
         UPDATE g_vvar SET value=(SELECT CAST(rid AS TEXT) FROM off) WHERE name='checkout';\
         UPDATE g_vvar SET value=(SELECT uuid FROM off) WHERE name='checkout-hash';",
    )
    .await;
    let refused = |error: StorageError| error.operation;
    let opened = LocalOwnerRepository::open(&f.repository, bounds()).await;
    let message = match opened {
        Err(error) => refused(error),
        Ok(mut owner) => {
            let verify = refused(owner.verify(bounds()).await.unwrap_err());
            let view = owner.read_view("work", bounds()).await.unwrap();
            let update = owner
                .update_checkout(
                    "work",
                    UpdateRequest {
                        compartment: None,
                        expected: &view,
                        version: Some("tip"),
                        kind: MaterializeKind::Update,
                        dry_run: false,
                        command: "update",
                        planned: &Default::default(),
                    },
                    bounds(),
                    tracking(),
                )
                .await
                .unwrap_err();
            assert_eq!(refused(update), verify);
            verify
        }
    };
    assert_eq!(message, "unsupported recording checkout state");
    f.holds(V3);
}

/// `update current` moves to the leaf of the branch, as an update with no version does, and
/// `checkout current` stays and writes nothing.
#[tokio::test]
async fn current_means_the_tip_for_update_and_here_for_checkout() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    f.holds(V1);
    let stayed = f
        .run(Some("current"), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    assert!(!stayed.wrote);
    f.holds(V1);
    assert_eq!(f.view.head, v1);
    f.update("current").await.unwrap();
    f.holds(V3);
    assert_eq!(f.view.head, f.versions[3]);
}

/// The tests of revert, undo and redo, which share the fixture of the update.
#[path = "storage_undo.rs"]
mod undo;

/// The transaction of a fork reads DIR again by its descriptor. A folder that holds an
/// entry other than `.gossil`, which the CLI refuses first, refuses there too, and the
/// fork writes nothing.
#[tokio::test]
async fn a_fork_into_a_folder_with_an_entry_refuses_in_its_transaction() {
    let mut f = Fixture::new().await;
    let dir = f.root.parent().unwrap().join("forked");
    std::fs::create_dir_all(dir.join(".gossil")).unwrap();
    std::fs::write(dir.join("late"), b"x").unwrap();
    let error = f
        .owner
        .fork_checkout(
            "work",
            crate::storage::ForkRequest {
                expected: &f.view,
                version: None,
                name: "forked",
                checkout_id: "forked",
                id_given: false,
                root: &dir,
                shared: false,
                actor: b"User",
                date: b"2026-11-20T00:00:09",
                clock: None,
                tracking: tracking(),
            },
            bounds(),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("the folder holds \"late\""), "{error}");
    let database = libsql::Builder::new_local(&f.repository)
        .build()
        .await
        .unwrap();
    let mut rows = database
        .connect()
        .unwrap()
        .query("SELECT group_concat(checkout_id) FROM g_checkout", ())
        .await
        .unwrap();
    let ids: String = rows.next().await.unwrap().unwrap().get(0).unwrap();
    assert_eq!(ids, "work");
}
