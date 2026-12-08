//! Exercise revert, undo and redo on real checkouts. The tests cover the round trips,
//! the refusals, the saved state and a crash at each step of each command.
use super::*;
use crate::storage::repository::undo::undo_payload;
use crate::storage::{
    RevertAction, RevertOutcome, RevertRequest, UndoAction, UndoDirection, UndoOutcome, UndoRequest,
};

impl Fixture {
    /// Run `revert` with the given ceilings.
    async fn revert_with(
        &mut self,
        paths: &[&str],
        revision: Option<&str>,
        limits: AdmissionLimits,
    ) -> Result<RevertOutcome, StorageError> {
        let view = self.view.clone();
        let paths: Vec<String> = paths.iter().map(|p| (*p).to_owned()).collect();
        let result = self
            .owner
            .revert_checkout(
                "work",
                RevertRequest {
                    expected: &view,
                    paths: &paths,
                    revision,
                    command: "revert",
                    planned: &Default::default(),
                },
                limits,
                tracking(),
            )
            .await;
        if let Ok(outcome) = &result {
            self.view = outcome.view.clone();
        }
        result
    }

    /// Run `revert`.
    async fn revert(&mut self, paths: &[&str]) -> Result<RevertOutcome, StorageError> {
        self.revert_with(paths, None, bounds()).await
    }

    /// Run `undo` or `redo`.
    async fn swap(
        &mut self,
        direction: UndoDirection,
        dry_run: bool,
    ) -> Result<UndoOutcome, StorageError> {
        self.swap_with(direction, dry_run, bounds()).await
    }

    /// Run `undo` or `redo` with the given ceilings.
    async fn swap_with(
        &mut self,
        direction: UndoDirection,
        dry_run: bool,
        limits: AdmissionLimits,
    ) -> Result<UndoOutcome, StorageError> {
        let view = self.view.clone();
        let result = self
            .owner
            .undo_checkout(
                "work",
                UndoRequest {
                    expected: &view,
                    direction,
                    dry_run,
                    planned: &Default::default(),
                },
                limits,
                tracking(),
            )
            .await;
        if let Ok(outcome) = &result {
            self.view = outcome.view.clone();
        }
        result
    }

    /// Run `undo`.
    async fn undo(&mut self) -> Result<UndoOutcome, StorageError> {
        self.swap(UndoDirection::Undo, false).await
    }

    /// Run `redo`.
    async fn redo(&mut self) -> Result<UndoOutcome, StorageError> {
        self.swap(UndoDirection::Redo, false).await
    }

    /// Give the state of each path that status shows, without the unchanged ones.
    async fn changes(&mut self) -> Vec<(String, TrackedState)> {
        self.owner
            .checkout_changes("work", true, bounds(), tracking())
            .await
            .unwrap()
            .into_iter()
            .filter(|c| c.state != TrackedState::Unchanged)
            .map(|c| (c.path, c.state))
            .collect()
    }

    /// Give the paths with a scope row.
    async fn scoped(&mut self) -> Vec<String> {
        self.owner
            .path_scopes("work", bounds(), tracking())
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.path)
            .collect()
    }
}

/// The tree of V3 with some files replaced or added.
fn v3_with(changes: &[File<'_>]) -> Vec<File<'static>> {
    let mut files: BTreeMap<&str, (&[u8], bool)> =
        V3.iter().map(|(p, b, e)| (*p, (*b, *e))).collect();
    for (path, bytes, exe) in changes {
        files.insert(path, (bytes, *exe));
    }
    files
        .into_iter()
        .map(|(p, (b, e))| {
            (
                &*Box::leak(p.to_owned().into_boxed_str()),
                &*Box::leak(b.to_vec().into_boxed_slice()),
                e,
            )
        })
        .collect()
}

/// Fail at one named point of the writes.
fn crash_at(point: &str, path: &str) {
    let (point, path) = (point.to_owned(), path.to_owned());
    at(move |p, q| {
        if p == point && q == path {
            Err(StorageError::state("injected crash"))
        } else {
            Ok(())
        }
    });
}

/// Revert drops an edit, a removal, a missing file and an executable bit, and drops a
/// pending addition from tracking with its file kept. Undo brings each one back, the
/// edited bytes included, and redo drops them again. The proof passes at each step.
#[tokio::test]
async fn revert_undo_and_redo_round_trip() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    std::fs::remove_file(f.root.join("g")).unwrap();
    std::fs::set_permissions(f.root.join("x"), std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(f.root.join("new"), b"fresh").unwrap();
    f.view = f
        .owner
        .add_files("work", &["new"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    f.view = f
        .owner
        .remove_files("work", &["m"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    let edited = vec![
        ("a".to_owned(), TrackedState::Edited),
        ("g".to_owned(), TrackedState::Missing),
        ("m".to_owned(), TrackedState::Removed),
        ("new".to_owned(), TrackedState::Added),
        ("x".to_owned(), TrackedState::Edited),
    ];
    assert_eq!(f.changes().await, edited);
    let outcome = f.revert(&[]).await.unwrap();
    let lines: Vec<(&str, RevertAction)> = outcome
        .changes
        .iter()
        .map(|l| (l.path.as_str(), l.action))
        .collect();
    assert_eq!(
        lines,
        [
            ("a", RevertAction::Revert),
            ("g", RevertAction::Revert),
            ("m", RevertAction::Revert),
            ("new", RevertAction::Unmanage),
            ("x", RevertAction::Revert),
        ]
    );
    assert!(outcome.saved);
    f.holds(&v3_with(&[("new", b"fresh", false)]));
    assert_eq!(f.changes().await, []);
    f.verified().await;
    let undone = f.undo().await.unwrap();
    let lines: Vec<(&str, UndoAction)> = undone
        .changes
        .iter()
        .map(|l| (l.path.as_str(), l.action))
        .collect();
    assert_eq!(
        lines,
        [
            ("a", UndoAction::Swap),
            ("g", UndoAction::Delete),
            ("m", UndoAction::Swap),
            ("x", UndoAction::Swap),
        ]
    );
    assert_eq!(undone.moved, None);
    let mut back = v3_with(&[("a", b"edit", false), ("new", b"fresh", false)]);
    back.retain(|(p, _, _)| *p != "g");
    for file in &mut back {
        if file.0 == "x" {
            file.2 = false;
        }
    }
    f.holds(&back);
    assert_eq!(f.changes().await, edited);
    // A restored pending addition comes back unselected.
    assert!(!f.scoped().await.contains(&"new".to_owned()));
    f.verified().await;
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    let redone = f.redo().await.unwrap();
    assert_eq!(redone.changes.len(), 4);
    f.holds(&v3_with(&[("new", b"fresh", false)]));
    assert_eq!(f.changes().await, []);
    f.verified().await;
    assert!(
        f.redo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to redo")
    );
    // Undo again after redo brings the edit back a second time.
    f.undo().await.unwrap();
    f.holds(&back);
    f.verified().await;
}

/// Undo takes an update back, with its version, and redo moves forward again.
#[tokio::test]
async fn undo_takes_an_update_back() {
    let mut f = Fixture::new().await;
    let (v1, v3) = (f.versions[1].clone(), f.versions[3].clone());
    let outcome = f.update(&v1).await.unwrap();
    assert_eq!(outcome.undo, UndoNote::Saved);
    f.holds(V1);
    let undone = f.undo().await.unwrap();
    assert_eq!(
        undone.moved.as_ref().map(|m| m.hash.as_str()),
        Some(v3.as_str())
    );
    f.holds(V3);
    assert_eq!(f.view.combined_head.as_deref(), Some(v3.as_str()));
    f.verified().await;
    let redone = f.redo().await.unwrap();
    assert_eq!(
        redone.moved.as_ref().map(|m| m.hash.as_str()),
        Some(v1.as_str())
    );
    f.holds(V1);
    assert_eq!(f.view.combined_head.as_deref(), Some(v1.as_str()));
    assert_eq!(f.changes().await, []);
    f.verified().await;
    // An update that changes nothing saves nothing.
    let same = f.update(&v1).await.unwrap();
    assert_eq!(same.undo, UndoNote::None);
}

/// A commit and a checkout clear the saved state, as in Fossil.
#[tokio::test]
async fn a_commit_and_a_checkout_clear_the_saved_state() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    std::fs::write(f.root.join("a"), b"four").unwrap();
    let view = f.view.clone();
    let outcome = f
        .owner
        .commit_private_tracked_files(
            "work",
            PrivateRecordingRequest {
                clock: None,
                hash_every_file: false,
                expected: &view,
                paths: &["a", "d/e/f", "g", "m", "x"],
                scope: PathScope::Private,
                actor: b"User",
                comment: b"four",
                date: b"2026-11-20T00:00:05",
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap();
    let PrivateRecordingOutcome::Recorded { view, .. } = outcome else {
        panic!("no change");
    };
    f.view = view;
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    f.run(Some("tip"), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    f.verified().await;
}

/// A revert that changes nothing keeps the saved state of the revert before it, so a
/// second revert never drops the bytes that undo brings back.
#[tokio::test]
async fn a_revert_that_changes_nothing_keeps_the_saved_state() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&[]).await.unwrap();
    let again = f.revert(&[]).await.unwrap();
    assert!(again.changes.is_empty() && !again.saved);
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edit");
    f.verified().await;
}

/// A named clean file is written again and saved. A directory names the edits below
/// it, and `.` names every edit.
#[tokio::test]
async fn named_paths_select_files_and_directories() {
    let mut f = Fixture::new().await;
    let lines = f.revert(&["g"]).await.unwrap();
    assert_eq!(lines.changes.len(), 1);
    std::fs::write(f.root.join("d/e/f"), b"edit").unwrap();
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    let below = f.revert(&["d"]).await.unwrap();
    assert_eq!(below.changes.len(), 1);
    assert_eq!(below.changes[0].path, "d/e/f");
    assert_eq!(f.changes().await, [("a".to_owned(), TrackedState::Edited)]);
    let all = f.revert(&["."]).await.unwrap();
    assert_eq!(all.changes.len(), 1);
    f.holds(V3);
    let error = f.revert(&["nothing"]).await.unwrap_err();
    assert!(
        error.operation.contains("not tracked"),
        "{}",
        error.operation
    );
    f.verified().await;
}

/// `-r` writes the file of another version, which stays an edit, and refuses a
/// directory, the whole checkout and a file that the version lacks.
#[tokio::test]
async fn revert_to_another_version_leaves_an_edit() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.revert_with(&["a"], Some(&v1), bounds()).await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"one");
    assert_eq!(f.changes().await, [("a".to_owned(), TrackedState::Edited)]);
    f.verified().await;
    for paths in [&[][..], &["."][..], &["d"][..]] {
        let error = f.revert_with(paths, Some(&v1), bounds()).await.unwrap_err();
        assert!(error.operation.contains("directories"), "{paths:?}");
    }
    let error = f
        .revert_with(&["g"], Some(&v1), bounds())
        .await
        .unwrap_err();
    assert!(
        error.operation.contains("has no file"),
        "{}",
        error.operation
    );
    f.undo().await.unwrap();
    f.holds(V3);
    f.verified().await;
}

/// An edit made after a revert, of a file whose saved bytes are an edit too, makes
/// undo refuse and keep both.
#[tokio::test]
async fn undo_refuses_to_drop_an_edit_made_after_the_revert() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"first edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    std::fs::write(f.root.join("a"), b"second edit").unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(
        error.operation.contains("in no version"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"second edit");
    // Once the file holds a version again, undo brings the first edit back.
    std::fs::write(f.root.join("a"), b"three").unwrap();
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"first edit");
    f.verified().await;
}

/// Undo refuses an edit or an untracked file made after an update at a path that it
/// writes, and keeps it. Moved aside, the path takes the saved state.
#[tokio::test]
async fn undo_refuses_an_edit_made_after_an_update() {
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    std::fs::write(f.root.join("a"), b"later edit").unwrap();
    std::fs::write(f.root.join("g"), b"untracked").unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(
        error.operation.contains("in no version"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"later edit");
    assert_eq!(std::fs::read(f.root.join("g")).unwrap(), b"untracked");
    std::fs::remove_file(f.root.join("a")).unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(error.operation.contains("\"g\""), "{}", error.operation);
    std::fs::remove_file(f.root.join("g")).unwrap();
    f.undo().await.unwrap();
    f.holds(V3);
    f.verified().await;
    // Redo of an update refuses a new edit too.
    std::fs::write(f.root.join("a"), b"edit at the tip").unwrap();
    let error = f.redo().await.unwrap_err();
    assert!(
        error.operation.contains("in no version"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edit at the tip");
}

/// A named file whose edit keeps its size and time is read, written again and saved.
#[tokio::test]
async fn a_named_file_with_a_hidden_edit_is_reverted() {
    let mut f = Fixture::build(true).await;
    let path = f.root.join("a");
    let time = std::fs::metadata(&path).unwrap().modified().unwrap();
    std::fs::write(&path, b"THREE").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let outcome = f.revert(&["a"]).await.unwrap();
    assert!(outcome.saved);
    assert_eq!(std::fs::read(&path).unwrap(), b"three");
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"THREE");
    f.verified().await;
}

/// A file that changes between the read of the plan and the read for its saved row
/// stops the revert before any write.
#[tokio::test]
async fn a_file_that_changes_during_the_revert_stops_it() {
    for bytes in [b"third edit".to_vec(), vec![0u8; 200 * 1024]] {
        let mut f = Fixture::new().await;
        std::fs::write(f.root.join("a"), b"edit").unwrap();
        std::fs::write(f.root.join("g"), b"edit").unwrap();
        let a = f.root.join("a");
        let mut reads = 0;
        at(move |point, path| {
            if point == "read" && path == "g" {
                reads += 1;
                if reads == 1 {
                    std::fs::write(&a, &bytes).unwrap();
                }
            }
            Ok(())
        });
        let mut small = bounds();
        small.content.max_stored_bytes = 64 * 1024;
        let error = f.revert_with(&[], None, small).await.unwrap_err();
        clear();
        assert!(
            error.operation.contains("changed during"),
            "{}",
            error.operation
        );
        assert_eq!(std::fs::read(f.root.join("g")).unwrap(), b"edit");
        assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
    }
}

/// The dry run names the command and the paths, and changes nothing.
#[tokio::test]
async fn the_dry_run_changes_nothing() {
    let mut f = Fixture::new().await;
    let none = f.swap(UndoDirection::Undo, true).await.unwrap();
    assert_eq!(none.available, None);
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    std::fs::remove_file(f.root.join("g")).unwrap();
    f.revert(&[]).await.unwrap();
    let dry = f.swap(UndoDirection::Redo, true).await.unwrap();
    assert_eq!(dry.available, Some(UndoDirection::Undo));
    assert_eq!(dry.command, "revert");
    let lines: Vec<(&str, UndoAction)> = dry
        .changes
        .iter()
        .map(|l| (l.path.as_str(), l.action))
        .collect();
    assert_eq!(lines, [("a", UndoAction::Swap), ("g", UndoAction::Delete)]);
    f.holds(V3);
    f.verified().await;
}

/// A file larger than one row cannot be saved, so revert refuses an edit of it, and
/// an update goes on without undo.
#[tokio::test]
async fn files_larger_than_a_row_are_not_saved() {
    let mut f = Fixture::new().await;
    // Zeros compress, so the stored artifacts stay below the small row ceiling.
    let mut small = bounds();
    small.content.max_stored_bytes = 64 * 1024;
    let big = vec![0u8; 200 * 1024];
    std::fs::write(f.root.join("a"), &big).unwrap();
    let error = f.revert_with(&["a"], None, small).await.unwrap_err();
    assert!(
        error.operation.contains("move it aside first"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), big);
    let v4: Vec<File<'_>> = V3
        .iter()
        .map(|&(p, b, e)| {
            if p == "a" {
                (p, big.as_slice(), e)
            } else {
                (p, b, e)
            }
        })
        .collect();
    f.commit(V3, &v4, "2026-11-20T00:00:04").await;
    // A clean file larger than a row is written again with no saved row, beside
    // an edit that the revert saves.
    std::fs::write(f.root.join("g"), b"edit").unwrap();
    let clean = f.revert_with(&["a", "g"], None, small).await.unwrap();
    assert_eq!(clean.changes.len(), 2);
    let v1 = f.versions[1].clone();
    let view = f.view.clone();
    let outcome = f
        .owner
        .update_checkout(
            "work",
            UpdateRequest {
                expected: &view,
                version: Some(&v1),
                kind: MaterializeKind::Update,
                dry_run: false,
                command: "update",
                planned: &Default::default(),
            },
            small,
            tracking(),
        )
        .await
        .unwrap();
    f.view = outcome.view.clone();
    assert_eq!(outcome.undo, UndoNote::TooLarge("a".into()));
    f.holds(V1);
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    // An update that writes a file larger than a row says so too, because undo would
    // have to save that file before it brings the old one back.
    let tip = f.versions.last().unwrap().clone();
    let view = f.view.clone();
    let outcome = f
        .owner
        .update_checkout(
            "work",
            UpdateRequest {
                expected: &view,
                version: Some(&tip),
                kind: MaterializeKind::Update,
                dry_run: false,
                command: "update",
                planned: &Default::default(),
            },
            small,
            tracking(),
        )
        .await
        .unwrap();
    f.view = outcome.view.clone();
    assert_eq!(outcome.undo, UndoNote::TooLarge("a".into()));
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), big);
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    f.verified().await;
}

/// A crash at each step of a revert leaves the journal, and the next write finishes
/// the revert. Undo then brings the edit back. A crash while the plan reads the file
/// changes nothing.
#[tokio::test]
async fn a_crash_at_each_step_of_a_revert_keeps_the_edit() {
    for (point, path) in [
        ("read", "a"),
        ("planned", ""),
        ("install", "a"),
        ("temp", "a"),
        ("installed", "a"),
        ("installed", "m"),
        ("finish", ""),
    ] {
        let mut f = Fixture::new().await;
        std::fs::write(f.root.join("a"), b"edit").unwrap();
        std::fs::remove_file(f.root.join("m")).unwrap();
        crash_at(point, path);
        let error = f.revert(&[]).await.unwrap_err();
        clear();
        assert_eq!(error.operation, "injected crash", "{point} {path}");
        if point == "read" {
            assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
            assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edit");
            f.verified().await;
            continue;
        }
        assert!(f.finish().await.unwrap(), "{point} {path}");
        f.holds(V3);
        f.verified().await;
        f.undo().await.unwrap();
        assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edit", "{point}");
        assert!(!f.root.join("m").exists());
        f.verified().await;
    }
}

/// A crash at each step of an undo or a redo leaves the journal, and the next write
/// finishes it. The other state stays one undo or redo away.
#[tokio::test]
async fn a_crash_at_each_step_of_an_undo_or_a_redo_is_finished() {
    for direction in [UndoDirection::Undo, UndoDirection::Redo] {
        for (point, path) in [
            ("read", "a"),
            ("planned", ""),
            ("install", "a"),
            ("temp", "a"),
            ("installed", "a"),
            ("remove", "g"),
            ("finish", ""),
        ] {
            let mut f = Fixture::new().await;
            std::fs::write(f.root.join("a"), b"edit").unwrap();
            std::fs::remove_file(f.root.join("g")).unwrap();
            f.revert(&[]).await.unwrap();
            if direction == UndoDirection::Redo {
                f.undo().await.unwrap();
            }
            // Undo removes g and writes the edit of a; redo writes both back.
            let (point, path) = match (direction, point, path) {
                (UndoDirection::Redo, "remove", _) => ("installed", "g"),
                (UndoDirection::Undo, "read", _) => ("read", "a"),
                other => (other.1, other.2),
            };
            crash_at(point, path);
            let error = f.swap(direction, false).await.unwrap_err();
            clear();
            assert_eq!(
                error.operation, "injected crash",
                "{direction:?} {point} {path}"
            );
            let done = point != "read";
            if done {
                assert!(f.finish().await.unwrap(), "{direction:?} {point} {path}");
            } else {
                assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
            }
            f.verified().await;
            // After undo the edit is on disk; after redo the version is.
            let edit = (direction == UndoDirection::Undo) == done;
            let a = std::fs::read(f.root.join("a")).unwrap();
            assert_eq!(a == b"edit", edit, "{direction:?} {point} {path}");
            assert_eq!(a == b"three", !edit, "{direction:?} {point} {path}");
            assert_eq!(f.root.join("g").exists(), !edit, "{direction:?} {point}");
            let next = if edit {
                UndoDirection::Redo
            } else {
                UndoDirection::Undo
            };
            f.swap(next, false).await.unwrap();
            let a = std::fs::read(f.root.join("a")).unwrap();
            assert_eq!(a == b"edit", !edit, "{direction:?} {point} {path}");
            f.verified().await;
        }
    }
}

/// Open refuses a saved state that does not match its keys, and a key `undo_shared`
/// that is alone or names no public check-in.
#[tokio::test]
async fn open_refuses_a_saved_state_that_does_not_match_its_keys() {
    let refused = "the saved undo state does not match the checkout";
    let cases = [
        (
            "a row with no keys",
            "DELETE FROM g_vvar WHERE name LIKE 'undo_%';",
        ),
        ("a redo flag of undo", "UPDATE g_file_undo SET redoflag=1;"),
        (
            "an existing file with no bytes",
            "UPDATE g_file_undo SET content=NULL;",
        ),
        (
            "a third value",
            "UPDATE g_vvar SET value='3' WHERE name='undo_available';",
        ),
        (
            "a version that is no check-in",
            "UPDATE g_vvar SET value='999' WHERE name='undo_checkout';",
        ),
        (
            "a missing key",
            "DELETE FROM g_vvar WHERE name='undo_cmdline';",
        ),
        (
            "a saved row of another version",
            "UPDATE g_undo_vfile SET vid=vid+1;",
        ),
        (
            "a saved scope on a recorded row",
            "UPDATE g_undo_vfile SET scope='shared';",
        ),
        (
            "a saved scope of another name",
            "UPDATE g_undo_vfile SET rid=0,mrid=0,scope='public';",
        ),
        (
            "a saved scope that is no text",
            "UPDATE g_undo_vfile SET rid=0,mrid=0,scope=X'736861726564';",
        ),
        (
            "a shared head of a carried pair that is private",
            "INSERT INTO g_vvar(checkout_id,name,value) SELECT checkout_id,'undo_shared',(SELECT uuid FROM blob WHERE rid=(SELECT max(rid) FROM private)) FROM g_checkout;",
        ),
        (
            "a shared head of a carried pair that names no check-in",
            "INSERT INTO g_vvar(checkout_id,name,value) SELECT checkout_id,'undo_shared','nothing' FROM g_checkout;",
        ),
        (
            "a shared head of a carried pair with no other key",
            "DELETE FROM g_vvar WHERE name LIKE 'undo_%'; DELETE FROM g_file_undo; DELETE FROM g_undo_vfile; INSERT INTO g_vvar(checkout_id,name,value) SELECT checkout_id,'undo_shared',shared_head FROM g_checkout;",
        ),
        (
            "a shared head of a carried pair that is no text",
            "INSERT INTO g_vvar(checkout_id,name,value) SELECT checkout_id,'undo_shared',X'31' FROM g_checkout;",
        ),
    ];
    for (case, sql) in cases {
        let mut f = Fixture::new().await;
        std::fs::write(f.root.join("a"), b"edit").unwrap();
        f.revert(&["a"]).await.unwrap();
        tamper(&f.repository, sql).await;
        let error = LocalOwnerRepository::open(&f.repository, bounds())
            .await
            .err()
            .map(|e| e.operation);
        assert_eq!(error.as_deref(), Some(refused), "{case}");
    }
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    let mut owner = LocalOwnerRepository::open(&f.repository, bounds())
        .await
        .unwrap();
    owner.verify(bounds()).await.unwrap();
}

/// Undo refuses an untracked entry in the way of a path that it deletes or writes,
/// and keeps the entry.
#[tokio::test]
async fn undo_refuses_an_entry_in_the_way() {
    let mut f = Fixture::new().await;
    std::fs::remove_file(f.root.join("g")).unwrap();
    f.revert(&["g"]).await.unwrap();
    std::fs::remove_file(f.root.join("g")).unwrap();
    std::fs::create_dir(f.root.join("g")).unwrap();
    std::fs::write(f.root.join("g/inside"), b"keep").unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(
        error.operation.contains("move it aside"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("g/inside")).unwrap(), b"keep");
}

/// A revert that only drops pending additions writes no file and needs no journal.
/// Undo brings the additions back, also with no journal.
#[tokio::test]
async fn a_revert_of_additions_alone_needs_no_journal() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("new"), b"fresh").unwrap();
    f.view = f
        .owner
        .add_files("work", &["new"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    let generation = f.view.generation;
    let outcome = f.revert(&[]).await.unwrap();
    assert_eq!(outcome.changes[0].action, RevertAction::Unmanage);
    assert_eq!(f.view.generation, generation);
    assert_eq!(f.changes().await, []);
    f.verified().await;
    let undone = f.undo().await.unwrap();
    assert!(undone.changes.is_empty());
    assert_eq!(f.view.generation, generation);
    assert_eq!(f.changes().await, [("new".to_owned(), TrackedState::Added)]);
    f.verified().await;
    // -r refuses a pending addition.
    let v1 = f.versions[1].clone();
    let error = f
        .revert_with(&["new"], Some(&v1), bounds())
        .await
        .unwrap_err();
    assert!(
        error.operation.contains("pending addition"),
        "{}",
        error.operation
    );
}

/// Revert writes a removed file that is gone from disk, and refuses a file in the
/// place of its directory or a directory in the place of the file.
#[tokio::test]
async fn revert_refuses_entries_in_the_way() {
    let mut f = Fixture::new().await;
    f.view = f
        .owner
        .remove_files("work", &["g", "d/e/f"], &f.view, bounds(), tracking())
        .await
        .unwrap();
    std::fs::remove_file(f.root.join("g")).unwrap();
    std::fs::remove_dir_all(f.root.join("d/e")).unwrap();
    std::fs::write(f.root.join("d/e"), b"blocker").unwrap();
    let error = f.revert(&["d/e/f"]).await.unwrap_err();
    assert!(
        error.operation.contains("where a directory"),
        "{}",
        error.operation
    );
    std::fs::remove_file(f.root.join("d/e")).unwrap();
    std::fs::remove_file(f.root.join("a")).unwrap();
    std::fs::create_dir(f.root.join("a")).unwrap();
    let error = f.revert(&["a"]).await.unwrap_err();
    assert!(error.operation.contains("is now"), "{}", error.operation);
    std::fs::remove_dir(f.root.join("a")).unwrap();
    f.revert(&[]).await.unwrap();
    f.holds(V3);
    f.verified().await;
}

/// A file that replaces a directory, and the reverse, swap with undo and redo.
#[tokio::test]
async fn undo_trades_a_file_and_a_directory() {
    let mut f = Fixture::new().await;
    let v4: &[File<'_>] = &[
        ("a", b"three", false),
        ("d/e/f", b"deep", false),
        ("g/h", b"aitch", false),
        ("m", b"mode", true),
        ("x", b"ex", true),
    ];
    f.commit(V3, v4, "2026-11-20T00:00:04").await;
    let v3 = f.versions[3].clone();
    f.update(&v3).await.unwrap();
    f.holds(V3);
    f.undo().await.unwrap();
    f.holds(v4);
    f.verified().await;
    f.redo().await.unwrap();
    f.holds(V3);
    f.verified().await;
}

/// Undo refuses a file larger than one row, and keeps it.
#[tokio::test]
async fn undo_refuses_a_file_larger_than_a_row() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    let big = vec![0u8; 200 * 1024];
    std::fs::write(f.root.join("a"), &big).unwrap();
    let mut small = bounds();
    small.content.max_stored_bytes = 64 * 1024;
    let error = f
        .swap_with(UndoDirection::Undo, false, small)
        .await
        .unwrap_err();
    assert!(
        error.operation.contains("larger than"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), big);
}

/// A file that is gone when undo writes a saved edit comes back, and redo removes
/// it again.
#[tokio::test]
async fn undo_writes_a_saved_edit_over_a_missing_file() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    std::fs::remove_file(f.root.join("a")).unwrap();
    let undone = f.undo().await.unwrap();
    assert_eq!(undone.changes[0].action, UndoAction::New);
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"edit");
    f.verified().await;
    f.redo().await.unwrap();
    assert!(!f.root.join("a").exists());
    f.verified().await;
}

/// The finish refuses saved bytes that differ from the hash of the journal, and
/// writes nothing at that path.
#[tokio::test]
async fn the_finish_refuses_saved_bytes_of_another_hash() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    crash_at("planned", "");
    f.undo().await.unwrap_err();
    clear();
    tamper(&f.repository, "UPDATE g_file_undo SET content=X'00';").await;
    let error = f.finish().await.unwrap_err();
    assert!(
        error.operation.contains("saved bytes"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"three");
}

/// A retry after a stored plan gives that plan and changes nothing more.
#[tokio::test]
async fn a_retry_gives_the_stored_plan() {
    let mut f = Fixture::new().await;
    let view = f.view.clone();
    let done = RevertOutcome {
        changes: vec![],
        saved: true,
        view: view.clone(),
    };
    let stored = std::sync::Mutex::new(Some(done.clone()));
    let outcome = f
        .owner
        .revert_checkout(
            "work",
            RevertRequest {
                expected: &view,
                paths: &[],
                revision: None,
                command: "revert",
                planned: &stored,
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap();
    assert_eq!(outcome, done);
    let swapped = UndoOutcome {
        available: None,
        command: String::new(),
        changes: vec![],
        moved: None,
        view: view.clone(),
    };
    let stored = std::sync::Mutex::new(Some(swapped.clone()));
    let outcome = f
        .owner
        .undo_checkout(
            "work",
            UndoRequest {
                expected: &view,
                direction: UndoDirection::Undo,
                dry_run: false,
                planned: &stored,
            },
            bounds(),
            tracking(),
        )
        .await
        .unwrap();
    assert_eq!(outcome, swapped);
}

/// The reader of the undo keys refuses keys that are not all three.
#[tokio::test]
async fn the_key_reader_refuses_a_missing_key() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"edit").unwrap();
    f.revert(&["a"]).await.unwrap();
    tamper(
        &f.repository,
        "DELETE FROM g_vvar WHERE name='undo_cmdline';",
    )
    .await;
    let mut tx = f.owner.store.begin_write().await.unwrap();
    let (_, mut work, _) = super::super::super::verification::proof_ledgers(bounds()).unwrap();
    let keys = tx.undo_keys("work", 4096, &mut work).await;
    let keys = tx.record(keys);
    // The recorded refusal also refuses the commit.
    assert!(tx.commit().await.is_err());
    assert_eq!(
        keys.err().map(|e| e.operation).as_deref(),
        Some("malformed undo keys")
    );
}

/// A missing file whose directory is now a file refuses the revert before any write,
/// and keeps the saved state of the revert before it.
#[tokio::test]
async fn a_missing_file_under_a_file_refuses_and_keeps_the_saved_state() {
    let mut f = Fixture::new().await;
    std::fs::write(f.root.join("a"), b"precious").unwrap();
    f.revert(&["a"]).await.unwrap();
    std::fs::remove_dir_all(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d"), b"blocker").unwrap();
    let error = f.revert(&["d/e/f"]).await.unwrap_err();
    assert!(
        error.operation.contains("where a directory"),
        "{}",
        error.operation
    );
    assert_eq!(f.owner.unfinished_update("work").await.unwrap(), None);
    std::fs::remove_file(f.root.join("d")).unwrap();
    std::fs::create_dir_all(f.root.join("d/e")).unwrap();
    std::fs::write(f.root.join("d/e/f"), b"deep").unwrap();
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"precious");
    f.verified().await;
}

/// Undo skips a saved missing path whose directory is now a file, refuses a file in
/// the place of a directory that it writes into, and refuses a directory with other
/// entries where it writes a file.
#[tokio::test]
async fn undo_handles_entries_in_the_place_of_directories() {
    // d/e/f comes with the update; undo removes it, and d/e is now a file.
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    f.update("tip").await.unwrap();
    std::fs::remove_dir_all(f.root.join("d/e")).unwrap();
    std::fs::write(f.root.join("d/e"), b"untracked").unwrap();
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("d/e")).unwrap(), b"untracked");
    // d/b goes with the update; undo writes it, and d is now a file.
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    f.update("tip").await.unwrap();
    std::fs::remove_dir_all(f.root.join("d")).unwrap();
    std::fs::write(f.root.join("d"), b"untracked").unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(
        error.operation.contains("move it aside"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("d")).unwrap(), b"untracked");
    // g goes with an update to v1; undo writes it, and g is now a directory.
    let mut f = Fixture::new().await;
    let v1 = f.versions[1].clone();
    f.update(&v1).await.unwrap();
    std::fs::create_dir(f.root.join("g")).unwrap();
    std::fs::write(f.root.join("g/inside"), b"keep").unwrap();
    let error = f.undo().await.unwrap_err();
    assert!(
        error.operation.contains("move it aside"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join("g/inside")).unwrap(), b"keep");
}

/// Read the recorded time of a tracked path.
async fn recorded_time(repository: &Path, path: &str) -> i64 {
    let database = libsql::Builder::new_local(repository)
        .build()
        .await
        .unwrap();
    let mut rows = database
        .connect()
        .unwrap()
        .query("SELECT mtime FROM g_vfile WHERE pathname=?1", [path])
        .await
        .unwrap();
    rows.next().await.unwrap().unwrap().get(0).unwrap()
}

/// A file that a journal writes and that differs from its row gets the time 0, so
/// that status reads it even after the racy stamp moves past its time. This holds
/// after an undo of a revert and after `revert -r`, with edits of the same size.
#[tokio::test]
async fn a_written_file_that_differs_from_its_row_is_read_again() {
    let mut f = Fixture::build(true).await;
    std::fs::write(f.root.join("a"), b"THREE").unwrap();
    f.revert(&["a"]).await.unwrap();
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"THREE");
    assert_eq!(recorded_time(&f.repository, "a").await, 0);
    let later = "UPDATE g_vvar SET value=CAST(CAST(strftime('%s','now') AS INTEGER)+100 AS TEXT) WHERE name='racy-stamp';";
    tamper(&f.repository, later).await;
    let trusted = f
        .owner
        .checkout_changes("work", false, bounds(), tracking())
        .await
        .unwrap();
    assert!(
        trusted
            .iter()
            .any(|c| c.path == "a" && c.state == TrackedState::Edited)
    );
    // revert -r from v2 to v1 writes a file of the same size as that of v2.
    let mut f = Fixture::new().await;
    let (v1, v2) = (f.versions[1].clone(), f.versions[2].clone());
    f.update(&v2).await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"two");
    f.revert_with(&["a"], Some(&v1), bounds()).await.unwrap();
    assert_eq!(std::fs::read(f.root.join("a")).unwrap(), b"one");
    assert_eq!(recorded_time(&f.repository, "a").await, 0);
    tamper(&f.repository, later).await;
    let trusted = f
        .owner
        .checkout_changes("work", false, bounds(), tracking())
        .await
        .unwrap();
    assert!(
        trusted
            .iter()
            .any(|c| c.path == "a" && c.state == TrackedState::Edited)
    );
}

/// A revert of one path, an undo and a redo each store a new racy stamp. A racy
/// record of another path then gets the time 0, so that a same-size edit of the same
/// time, which the new stamp would hide, stays visible to status.
#[tokio::test]
async fn a_new_stamp_keeps_an_edit_of_a_racy_file_visible() {
    let mut f = Fixture::new().await;
    // An edit of `g` with the size and the time of its record.
    let time = recorded_time(&f.repository, "g").await;
    std::fs::write(f.root.join("g"), b"GEE").unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(time as u64);
    std::fs::File::options()
        .write(true)
        .open(f.root.join("g"))
        .unwrap()
        .set_modified(when)
        .unwrap();
    let later = "UPDATE g_vvar SET value=CAST(CAST(strftime('%s','now') AS INTEGER)+100 AS TEXT) WHERE name='racy-stamp';";
    let edited = async |f: &mut Fixture| {
        tamper(&f.repository, later).await;
        let trusted = f
            .owner
            .checkout_changes("work", false, bounds(), tracking())
            .await
            .unwrap();
        assert!(
            trusted
                .iter()
                .any(|c| c.path == "g" && c.state == TrackedState::Edited),
            "{trusted:?}"
        );
    };
    std::fs::write(f.root.join("a"), b"THREE").unwrap();
    f.revert(&["a"]).await.unwrap();
    edited(&mut f).await;
    f.undo().await.unwrap();
    edited(&mut f).await;
    f.redo().await.unwrap();
    edited(&mut f).await;
    assert_eq!(std::fs::read(f.root.join("g")).unwrap(), b"GEE");
}

/// A checkout saves no undo state, so its own call to `forget_racy_times` must clear
/// the time of the racy record of a file that it keeps. An edit of that file with the
/// same size and time then stays visible to status under the new stamp.
#[tokio::test]
async fn a_checkout_keeps_an_edit_of_a_kept_racy_file_visible() {
    let mut f = Fixture::new().await;
    let v2 = f.versions[2].clone();
    // `x` is the same in both versions, so the checkout keeps its racy record.
    let time = recorded_time(&f.repository, "x").await;
    assert_ne!(time, 0);
    f.run(Some(&v2), MaterializeKind::Checkout, false)
        .await
        .unwrap();
    std::fs::write(f.root.join("x"), b"EX").unwrap();
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(time as u64);
    std::fs::File::options()
        .write(true)
        .open(f.root.join("x"))
        .unwrap()
        .set_modified(when)
        .unwrap();
    let later = "UPDATE g_vvar SET value=CAST(CAST(strftime('%s','now') AS INTEGER)+100 AS TEXT) WHERE name='racy-stamp';";
    tamper(&f.repository, later).await;
    let trusted = f
        .owner
        .checkout_changes("work", false, bounds(), tracking())
        .await
        .unwrap();
    assert!(
        trusted
            .iter()
            .any(|c| c.path == "x" && c.state == TrackedState::Edited),
        "{trusted:?}"
    );
}

/// A saved row holds the path beside the bytes, so a long path leaves less room for
/// the file. A file that fits a row at a short path does not fit it at a long one.
/// So revert refuses an edit of it and names it, and an update goes on without undo.
#[tokio::test]
async fn a_long_path_leaves_less_room_in_a_saved_row() {
    let mut f = Fixture::new().await;
    let mut small = bounds();
    small.content.max_stored_bytes = 8 * 1024;
    let long = vec!["p".repeat(199); 5].join("/");
    // The file fits the row of `g` but not the row of the long path.
    let size = undo_payload(small.content.max_stored_bytes, "work", "g") as usize;
    assert!(undo_payload(small.content.max_stored_bytes, "work", &long) < size as u64);
    let bytes: Vec<u8> = (0..size).map(|i| (i % 7) as u8).collect();
    let v4: Vec<File<'_>> = V3
        .iter()
        .copied()
        .chain([(long.as_str(), bytes.as_slice(), false)])
        .collect();
    f.commit(V3, &v4, "2026-11-20T00:00:04").await;
    // An edit at the long path is refused, and the file stays as it is.
    let edit: Vec<u8> = (0..size).map(|i| (i % 5) as u8).collect();
    std::fs::write(f.root.join(&long), &edit).unwrap();
    let error = f
        .revert_with(&[long.as_str()], None, small)
        .await
        .unwrap_err();
    assert!(error.operation.contains(&long), "{}", error.operation);
    assert!(
        error.operation.contains("at this path"),
        "{}",
        error.operation
    );
    assert_eq!(std::fs::read(f.root.join(&long)).unwrap(), edit);
    // An edit of the same size at a short path is saved.
    std::fs::write(f.root.join("g"), &edit).unwrap();
    let saved = f.revert_with(&["g"], None, small).await.unwrap();
    assert!(saved.saved);
    f.undo().await.unwrap();
    assert_eq!(std::fs::read(f.root.join("g")).unwrap(), edit);
    std::fs::write(f.root.join(&long), &bytes).unwrap();
    std::fs::write(f.root.join("g"), b"gee").unwrap();
    // An update that removes the long path cannot save it, so it goes on without undo.
    let v3 = f.versions[3].clone();
    let view = f.view.clone();
    let outcome = f
        .owner
        .update_checkout(
            "work",
            UpdateRequest {
                expected: &view,
                version: Some(&v3),
                kind: MaterializeKind::Update,
                dry_run: false,
                command: "update",
                planned: &Default::default(),
            },
            small,
            tracking(),
        )
        .await
        .unwrap();
    f.view = outcome.view.clone();
    assert_eq!(outcome.undo, UndoNote::TooLarge(long.clone()));
    f.holds(V3);
    assert!(
        f.undo()
            .await
            .unwrap_err()
            .operation
            .contains("nothing to undo")
    );
    f.verified().await;
}

/// The room of a saved row is the row ceiling less the path, the checkout ID and a
/// margin of 1,024 bytes, and 0 when they fill the row.
#[test]
fn the_room_of_a_saved_row_is_the_ceiling_less_the_path_and_the_id() {
    assert_eq!(
        undo_payload(999_998_976, "work", "a/b"),
        999_998_976 - 1_024 - 4 - 3
    );
    assert_eq!(
        undo_payload(999_998_976, "checkout", "a/b"),
        999_998_976 - 1_024 - 8 - 3
    );
    assert_eq!(undo_payload(2_000, "w", &"p".repeat(2_000)), 0);
    assert_eq!(undo_payload(1_029, "work", "a"), 0);
    assert_eq!(undo_payload(1_030, "work", "a"), 1);
}
