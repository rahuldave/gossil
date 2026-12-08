//! Check the edits that status finds and the commit with no change at each racy case.
//!
//! An edited file whose size, time, inode and change time still match its record counts
//! as unchanged, and the next commit or update loses the edit. So each case sets the times by hand. The
//! cases are an edit of the same size, a change of the time alone, and an edit in the
//! second of the racy stamp. Other cases change the executable bit, set a time back, or
//! use `--hash`.
use super::super::edits::EDITS_READ;
use super::*;
use crate::storage::{InitializeOptions, Limits, TrackedState};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// Give finite ceilings for one fixture.
/// # Returns
/// Admission ceilings.
pub(super) fn bounds() -> AdmissionLimits {
    AdmissionLimits {
        content: Limits {
            max_stored_bytes: 1 << 20,
            max_output_bytes: 1 << 20,
            max_total_stored_bytes: 64 << 20,
            max_total_decoded_bytes: 256 << 20,
        },
        parser: crate::artifact::ParseLimits {
            input_bytes: 4 << 20,
            cards: 65536,
            owned_bytes: 16 << 20,
            entries: 8192,
        },
    }
}

/// Give finite tracking ceilings.
/// # Returns
/// Tracking ceilings.
fn tracking() -> TrackingLimits {
    TrackingLimits {
        paths: 64,
        path_bytes: 4096,
        components: 32,
        retained_bytes: 1 << 20,
        io_buffer_bytes: 1024,
    }
}

/// Set the modification time of a file.
/// # Arguments
/// * `path` - The file.
/// * `time` - The new time.
pub(super) fn set_mtime(path: &Path, time: SystemTime) {
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

/// Give the whole Unix second of a time.
/// # Arguments
/// * `time` - The time.
/// # Returns
/// The second.
fn second(time: SystemTime) -> i64 {
    time.duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

/// `Work` holds a repository with one check-in of the files `a`, `b` and `c`, each
/// written 100 seconds ago, so that no record is racy.
pub(super) struct Work {
    /// Keeps the folder of the fixture.
    pub(super) temp: tempfile::TempDir,
    /// The checkout root.
    pub(super) root: PathBuf,
    /// The open repository.
    pub(super) owner: LocalOwnerRepository,
    /// The time of the files of the first check-in.
    pub(super) old: SystemTime,
    /// The second of the date of the next check-in.
    pub(super) date: u32,
}

impl Work {
    /// Make the repository and its first check-in.
    /// # Returns
    /// The fixture.
    pub(super) async fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let old = SystemTime::now() - Duration::from_secs(100);
        for name in ["a", "b", "c"] {
            std::fs::write(root.join(name), name.repeat(4)).unwrap();
            set_mtime(&root.join(name), old);
        }
        let b = bounds();
        let mut owner = LocalOwnerRepository::initialize(
            temp.path().join("repo"),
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
            .add_files("work", &["a", "b", "c"], &view, b, tracking())
            .await
            .unwrap();
        let selections: Vec<_> = ["a", "b", "c"]
            .iter()
            .map(|path| super::super::path_scope::PathScopeSelection {
                path: (*path).into(),
                scope: PathScope::Private,
            })
            .collect();
        owner
            .select_path_scopes("work", &view, &selections, b, tracking())
            .await
            .unwrap();
        let mut work = Self {
            temp,
            root,
            owner,
            old,
            date: 1,
        };
        assert_eq!(work.commit(false).await, (true, v(&["a", "b", "c"])));
        work
    }

    /// Commit every tracked path.
    /// # Arguments
    /// * `hash` - Read every file, as `--hash`.
    /// # Returns
    /// Whether the commit recorded a check-in, and the paths whose bytes it read.
    pub(super) async fn commit(&mut self, hash: bool) -> (bool, Vec<String>) {
        let (outcome, read) = self.try_commit(hash).await;
        (
            matches!(outcome.unwrap(), PrivateRecordingOutcome::Recorded { .. }),
            read,
        )
    }

    /// Commit every tracked path, and keep a refusal.
    /// # Arguments
    /// * `hash` - Read every file, as `--hash`.
    /// # Returns
    /// The outcome of the commit, and the paths whose bytes it read.
    pub(super) async fn try_commit(
        &mut self,
        hash: bool,
    ) -> (Result<PrivateRecordingOutcome, StorageError>, Vec<String>) {
        let b = bounds();
        let view = self.owner.checkout_view("work", b).await.unwrap();
        let paths = self
            .owner
            .tracked_paths("work", b, tracking())
            .await
            .unwrap();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        let date = format!("2026-11-20T00:00:{:02}", self.date);
        self.date += 1;
        RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
        let outcome = self
            .owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    expected: &view,
                    paths: &paths,
                    scope: PathScope::Private,
                    actor: b"Owner",
                    comment: b"save",
                    date: date.as_bytes(),
                    hash_every_file: hash,
                },
                b,
                tracking(),
            )
            .await;
        let read = RECORDING_CAPTURED.with(|slot| slot.take());
        (outcome, read)
    }

    /// Classify each tracked path, as status does.
    /// # Arguments
    /// * `hash` - Read every file of the recorded size, as `--hash`.
    /// # Returns
    /// Each path with its state, and the paths whose bytes the classification read.
    async fn status(&mut self, hash: bool) -> (Vec<(String, TrackedState)>, Vec<String>) {
        EDITS_READ.with(|slot| slot.borrow_mut().clear());
        let changes = self
            .owner
            .checkout_changes("work", hash, bounds(), tracking())
            .await
            .unwrap();
        let read = EDITS_READ.with(|slot| slot.take());
        (
            changes
                .into_iter()
                .map(|change| (change.path, change.state))
                .collect(),
            read,
        )
    }

    /// Give the state of each path, in order.
    /// # Arguments
    /// * `hash` - As for [`Work::status`].
    /// # Returns
    /// The states of `a`, `b` and `c`, and the paths read.
    async fn states(&mut self, hash: bool) -> (Vec<TrackedState>, Vec<String>) {
        let (changes, read) = self.status(hash).await;
        (changes.into_iter().map(|(_, state)| state).collect(), read)
    }

    /// Read one value of the repository.
    /// # Arguments
    /// * `sql` - A query that gives one row.
    /// # Returns
    /// The values of the row, or no value for no row.
    async fn query(&mut self, sql: &str) -> Vec<Value> {
        let mut tx = self.owner.store.begin_write().await.unwrap();
        let rows = tx.query(sql).await.unwrap();
        tx.commit().await.unwrap();
        rows.into_iter().next().unwrap_or_default()
    }

    /// Give the recorded time of a path.
    /// # Arguments
    /// * `path` - The tracked path.
    /// # Returns
    /// `g_vfile.mtime` of the path.
    async fn recorded_mtime(&mut self, path: &str) -> i64 {
        let row = self
            .query(&format!(
                "SELECT mtime FROM g_vfile WHERE pathname='{path}'"
            ))
            .await;
        *row[0].as_integer().expect("an integer time")
    }

    /// Give the racy stamp row of the checkout.
    /// # Returns
    /// The value of the row, or `None` with no row.
    async fn stamp(&mut self) -> Option<i64> {
        let row = self
            .query("SELECT value FROM g_vvar WHERE name='racy-stamp'")
            .await;
        row.first()
            .map(|value| value.as_text().expect("a text stamp").parse().unwrap())
    }
}

use TrackedState::{Edited as E, Unchanged as R};

/// Own a list of paths, to compare with what a command read.
/// # Arguments
/// * `names` - The paths.
/// # Returns
/// The owned paths.
fn v(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[tokio::test]
/// Status finds each kind of edit, reads a file only when its size, time, inode and
/// change time do not settle it, and writes nothing.
/// # Panics
/// Panics if a state, a read or a stored value is wrong.
async fn status_finds_each_edit_and_writes_nothing() {
    let mut w = Work::new().await;
    // A commit stores the second at which it began, as its receipt does.
    let stamp = w.stamp().await.expect("a commit stores the racy stamp");
    assert!(stamp >= second(w.old) + 2);
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
    // An edit of the same size, with a new time: read and edited.
    std::fs::write(w.root.join("a"), b"AAAA").unwrap();
    set_mtime(&w.root.join("a"), w.old + Duration::from_secs(10));
    // A change of the time alone: read and unchanged.
    set_mtime(&w.root.join("b"), w.old + Duration::from_secs(20));
    // A change of the executable bit alone: edited without a read.
    std::fs::set_permissions(w.root.join("c"), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(w.states(false).await, (vec![E, R, E], v(&["a", "b"])));
    // Status stores no time: the touched b is read again, and the rows keep their time.
    assert_eq!(w.states(false).await.1, ["a", "b"]);
    assert_eq!(w.recorded_mtime("b").await, second(w.old));
    assert_eq!(w.stamp().await, Some(stamp));
    // An edit of another size is edited without a read.
    std::fs::write(w.root.join("a"), b"AAAAA").unwrap();
    set_mtime(&w.root.join("a"), w.old);
    assert_eq!(w.states(false).await, (vec![E, R, E], v(&["b"])));
    // An edit of the same size whose time is set back before the record: read, edited.
    std::fs::write(w.root.join("a"), b"AAAA").unwrap();
    set_mtime(&w.root.join("a"), w.old - Duration::from_secs(50));
    assert_eq!(w.states(false).await.0, [E, R, E]);
    // An edit of the same size whose time is set back to the record itself keeps both
    // facts, which is all that Fossil reads. Its change time moved, as Git reads it, so
    // status reads the file and finds the edit without --hash.
    set_mtime(&w.root.join("a"), w.old);
    assert_eq!(w.states(false).await, (vec![E, R, E], v(&["a", "b"])));
    assert_eq!(w.states(true).await, (vec![E, R, E], v(&["a", "b"])));
}

#[tokio::test]
/// A leaf that is no longer a regular file is an edit, a missing file is missing, and
/// rm and add give their own states.
/// # Panics
/// Panics if a state is wrong.
async fn status_gives_each_other_state() {
    let mut w = Work::new().await;
    std::fs::remove_file(w.root.join("a")).unwrap();
    std::fs::create_dir(w.root.join("a")).unwrap();
    std::fs::remove_file(w.root.join("b")).unwrap();
    std::os::unix::fs::symlink("c", w.root.join("b")).unwrap();
    std::fs::remove_file(w.root.join("c")).unwrap();
    assert_eq!(w.states(false).await.0, [E, E, TrackedState::Missing]);
    std::fs::remove_dir(w.root.join("a")).unwrap();
    std::fs::write(w.root.join("a"), b"aaaa").unwrap();
    std::fs::remove_file(w.root.join("b")).unwrap();
    std::fs::write(w.root.join("b"), b"bbbb").unwrap();
    std::fs::write(w.root.join("c"), b"cccc").unwrap();
    std::fs::write(w.root.join("d"), b"d").unwrap();
    let b = bounds();
    let view = w.owner.checkout_view("work", b).await.unwrap();
    let view = w
        .owner
        .remove_files("work", &["a"], &view, b, tracking())
        .await
        .unwrap();
    w.owner
        .add_files("work", &["d"], &view, b, tracking())
        .await
        .unwrap();
    assert_eq!(
        w.status(false).await.0,
        [
            ("a".to_owned(), TrackedState::Removed),
            ("b".to_owned(), R),
            ("c".to_owned(), R),
            ("d".to_owned(), TrackedState::Added),
        ]
    );
}

#[tokio::test]
/// A commit with no change after a touch stores the new times and the racy stamp, and
/// a second commit with no change reads no file. Status then reads none either.
/// # Panics
/// Panics if a commit records, reads the wrong files or stores the wrong times.
async fn a_commit_with_no_change_stores_the_time_of_a_touched_file() {
    let mut w = Work::new().await;
    let first = w.stamp().await.unwrap();
    let touched = w.old + Duration::from_secs(30);
    for name in ["a", "b"] {
        set_mtime(&w.root.join(name), touched);
    }
    assert_eq!(w.commit(false).await, (false, v(&["a", "b"])));
    assert_eq!(w.recorded_mtime("a").await, second(touched));
    assert_eq!(w.recorded_mtime("b").await, second(touched));
    assert_eq!(w.recorded_mtime("c").await, second(w.old));
    assert!(w.stamp().await.unwrap() >= first);
    // The second commit with no change reads no file, and moves no stamp.
    let stamp = w.stamp().await;
    assert_eq!(w.commit(false).await, (false, vec![]));
    assert_eq!(w.stamp().await, stamp);
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
    // With --hash, the commit reads every file and still records nothing.
    assert_eq!(w.commit(true).await, (false, v(&["a", "b", "c"])));
    // An edit of the same size after a touch is found and recorded.
    std::fs::write(w.root.join("a"), b"AAAA").unwrap();
    set_mtime(&w.root.join("a"), touched);
    assert_eq!(w.states(true).await.0, [E, R, R]);
    // The edit keeps the stored size and time, which is all that Fossil reads. Its
    // change time moved, so status finds it without --hash.
    assert_eq!(w.states(false).await, (vec![E, R, R], v(&["a"])));
    set_mtime(&w.root.join("a"), touched + Duration::from_secs(1));
    assert_eq!(w.states(false).await.0, [E, R, R]);
    assert_eq!(w.commit(false).await, (true, v(&["a"])));
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
}

#[tokio::test]
/// A commit with no change does not lose an edit of the same size that comes after it
/// read the file and before it ends. The final recheck refuses the commit, which then
/// stores no time. The edit sets a time that is not racy, so a commit that stored a time
/// without the recheck would trust the file and lose the edit.
/// # Panics
/// Panics if the commit passes, or if the next status or commit misses the edit.
async fn an_edit_during_a_commit_with_no_change_refuses_it() {
    // The control is of a read inside the transaction, so the commit prepares nothing.
    let _unprepared = Unprepared::new();
    let mut w = Work::new().await;
    let touched = w.old + Duration::from_secs(30);
    set_mtime(&w.root.join("a"), touched);
    let path = w.root.join("a");
    RECORDING_READ.with(|slot| {
        slot.set(Some(Box::new(move || {
            // A time well before the stamp, so that only the stored time can expose it.
            std::fs::write(&path, b"AAAA").unwrap();
            set_mtime(&path, touched + Duration::from_secs(5));
        })));
    });
    let (outcome, read) = w.try_commit(false).await;
    RECORDING_READ.with(|slot| slot.set(None));
    assert_eq!(read, ["a"]);
    let error = outcome.expect_err("the recheck refuses the edited file");
    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(w.recorded_mtime("a").await, second(w.old));
    assert_eq!(w.states(false).await, (vec![E, R, R], v(&["a"])));
    assert_eq!(w.commit(false).await, (true, v(&["a"])));
    assert_eq!(w.states(true).await.0, [R, R, R]);
}

#[tokio::test]
/// A commit with no change does not trust a file of the same size and time that a rename
/// puts in place after the commit read the old file and before it ends. The final
/// recheck finds the new file and refuses the commit, which stores no time, so the next
/// status finds the edit.
/// # Panics
/// Panics if the commit passes, or if the next status or commit misses the edit.
async fn a_rename_during_a_commit_with_no_change_refuses_it() {
    // The control is of a read inside the transaction, so the commit prepares nothing.
    let _unprepared = Unprepared::new();
    let mut w = Work::new().await;
    let touched = w.old + Duration::from_secs(30);
    set_mtime(&w.root.join("a"), touched);
    let fresh = w.temp.path().join("a.new");
    std::fs::write(&fresh, b"XXXX").unwrap();
    set_mtime(&fresh, touched);
    let path = w.root.join("a");
    RECORDING_READ.with(|slot| {
        slot.set(Some(Box::new(move || {
            std::fs::rename(fresh, path).unwrap()
        })));
    });
    let (outcome, read) = w.try_commit(false).await;
    RECORDING_READ.with(|slot| slot.set(None));
    assert_eq!(read, ["a"]);
    let error = outcome.expect_err("the recheck refuses the replaced file");
    assert!(error.to_string().contains("changed"), "{error}");
    assert_eq!(w.recorded_mtime("a").await, second(w.old));
    assert_eq!(w.states(false).await, (vec![E, R, R], v(&["a"])));
    assert_eq!(w.commit(false).await, (true, v(&["a"])));
    assert_eq!(std::fs::read(w.root.join("a")).unwrap(), b"XXXX");
}

#[tokio::test]
/// A commit with no change that read a file stores the second at which it began as the
/// racy stamp, so that the files whose times it stored are trusted next. A commit with
/// no change that read no file leaves the stamp as it was.
/// # Panics
/// Panics if the stamp is not written after a read, or is written without one.
async fn a_commit_with_no_change_moves_the_stamp_only_after_a_read() {
    let mut w = Work::new().await;
    let early = second(w.old) + 2;
    w.query(&format!(
        "UPDATE g_vvar SET value='{early}' WHERE name='racy-stamp'"
    ))
    .await;
    let touched = w.old + Duration::from_secs(30);
    for name in ["a", "b"] {
        set_mtime(&w.root.join(name), touched);
    }
    assert_eq!(w.commit(false).await, (false, v(&["a", "b"])));
    let stamp = w.stamp().await.unwrap();
    assert!(stamp >= second(touched) + 2, "{stamp} {}", second(touched));
    // With the old stamp, a and b would be racy and read again.
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
    // A commit that reads no file keeps a stamp that it did not write.
    let kept = second(touched) + 5;
    w.query(&format!(
        "UPDATE g_vvar SET value='{kept}' WHERE name='racy-stamp'"
    ))
    .await;
    assert_eq!(w.commit(false).await, (false, vec![]));
    assert_eq!(w.stamp().await, Some(kept));
}

#[tokio::test]
/// A working file written while diff reads it stops the diff with the path, in words
/// that speak of no commit, and the diff prints nothing for it.
/// # Panics
/// Panics if the diff passes or gives another refusal.
async fn diff_refuses_a_file_written_during_its_read() {
    let mut w = Work::new().await;
    let a = w.root.join("a");
    std::fs::write(&a, b"an edit of a").unwrap();
    let path = a.clone();
    super::super::tracking::capture::BEFORE_READ.with(|slot| {
        slot.set(Some(Box::new(move || {
            std::fs::write(&path, b"another edit").unwrap();
        })))
    });
    let request = crate::storage::DiffRequest {
        from: None,
        to: None,
        paths: &[],
        brief: false,
        verbose: false,
        context: 5,
    };
    let mut refuse = |_: &[u8]| Err(std::io::Error::other("diff printed"));
    let result = w
        .owner
        .diff_files("work", request, bounds(), tracking(), &mut refuse)
        .await;
    super::super::tracking::capture::BEFORE_READ.with(|slot| slot.set(None));
    let error = result.err().unwrap();
    assert_eq!(
        error.operation,
        "the file \"a\" changed while gossil read it; nothing was stored; run the command again"
    );
    assert!(!error.operation.contains("commit"));
    // A diff that had printed would have stopped with the error of the output.
    assert_eq!(refuse(b"x").unwrap_err().to_string(), "diff printed");
}

/// Give the refusal of a status, if it refuses.
/// # Arguments
/// * `w` - The fixture.
/// * `hash` - Read every file of the recorded size, as `--hash`.
/// # Returns
/// The words of the refusal, or `None` when status passes.
async fn refusal_of(w: &mut Work, hash: bool) -> Option<String> {
    w.owner
        .checkout_changes("work", hash, bounds(), tracking())
        .await
        .err()
        .map(|error| error.operation)
}

#[tokio::test]
/// A file that the command cannot open is judged as Fossil judges it, from its size,
/// time and mode. Status and commit go on when Fossil would not read the file, and
/// refuse it in Fossil's words when Fossil would. Root opens every file, so the test
/// runs only for another user.
/// # Panics
/// Panics if a state or a refusal differs from Fossil's.
async fn a_file_that_cannot_be_opened_is_judged_from_its_facts() {
    use super::super::tracking::capture::as_root;
    let false = as_root() else { return };
    let mut w = Work::new().await;
    let a = w.root.join("a");
    let mode = |bits| std::fs::set_permissions(&a, std::fs::Permissions::from_mode(bits)).unwrap();
    let refusal = format!("cannot open {} for reading", a.display());
    // Unchanged in size and time: Fossil would not read it, so status and commit go on,
    // though the change of mode moved its change time.
    mode(0o000);
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
    assert_eq!(w.commit(false).await, (false, vec![]));
    // The commit keeps the recorded identity of a file that it could not read, so the
    // file is read once it can be opened.
    mode(0o644);
    assert_eq!(w.states(false).await, (vec![R, R, R], v(&["a"])));
    mode(0o000);
    // The executable bit alone is an edit that needs no read.
    mode(0o100);
    assert_eq!(w.states(false).await.0, [E, R, R]);
    mode(0o000);
    // --hash reads every file, so Fossil stops at it.
    assert_eq!(refusal_of(&mut w, true).await, Some(refusal.clone()));
    // A new time with the same size makes Fossil read it.
    mode(0o644);
    set_mtime(&a, w.old - Duration::from_secs(10));
    mode(0o000);
    assert_eq!(refusal_of(&mut w, false).await, Some(refusal.clone()));
    // A new size is an edit, and Fossil's status reads each edited file.
    mode(0o644);
    std::fs::write(&a, b"a longer edit").unwrap();
    mode(0o000);
    assert_eq!(refusal_of(&mut w, false).await, Some(refusal.clone()));
    let (outcome, read) = w.try_commit(false).await;
    assert_eq!(outcome.err().map(|error| error.operation), Some(refusal));
    assert!(read.is_empty(), "{read:?}");
    mode(0o644);
    assert_eq!(w.states(false).await.0, [E, R, R]);
}

#[tokio::test]
/// A file whose time is in the second of the racy stamp, or one second before it, is
/// read at each status and commit. So an edit of the same size in that second is found,
/// though it keeps the size and the time.
/// # Panics
/// Panics if a racy file is trusted.
async fn an_edit_in_the_second_of_the_stamp_is_found() {
    let mut w = Work::new().await;
    // Touch a now, so that its time is in the second of the next commit.
    set_mtime(&w.root.join("a"), SystemTime::now());
    assert_eq!(w.commit(false).await, (false, v(&["a"])));
    let recorded = w.recorded_mtime("a").await;
    let stamp = w.stamp().await.unwrap();
    assert!(recorded + 2 > stamp, "a is racy: {recorded} {stamp}");
    // The racy file is read again by the next status and commit.
    assert_eq!(w.states(false).await, (vec![R, R, R], v(&["a"])));
    // An edit of the same size, with the time of the record: read and found.
    std::fs::write(w.root.join("a"), b"AAAA").unwrap();
    std::fs::File::options()
        .write(true)
        .open(w.root.join("a"))
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(recorded as u64))
        .unwrap();
    assert_eq!(w.states(false).await, (vec![E, R, R], v(&["a"])));
    assert_eq!(w.commit(false).await, (true, v(&["a"])));
    assert_eq!(
        std::fs::read(w.root.join("a")).unwrap(),
        b"AAAA",
        "the working file stays as it is"
    );
}

#[tokio::test]
/// Without a stamp row, the racy rule counts from the receipt of the head, and the
/// admission of open refuses a stamp that is not a whole second.
/// # Panics
/// Panics if the fallback trusts a file or a bad stamp opens.
async fn the_stamp_falls_back_to_the_receipt_and_must_be_a_second() {
    let mut w = Work::new().await;
    let repo = w.temp.path().join("repo");
    w.query("DELETE FROM g_vvar WHERE name='racy-stamp'").await;
    assert_eq!(w.stamp().await, None);
    assert_eq!(w.states(false).await, (vec![R, R, R], vec![]));
    let b = bounds();
    LocalOwnerRepository::open(&repo, b).await.unwrap();
    for bad in ["x", "01", "1.5", ""] {
        w.query(&format!(
            "INSERT OR REPLACE INTO g_vvar VALUES('work','racy-stamp','{bad}')"
        ))
        .await;
        assert_eq!(
            LocalOwnerRepository::open(&repo, b)
                .await
                .err()
                .map(|error| error.operation),
            Some("racy stamp invalid".to_owned()),
            "{bad}"
        );
        // The full proof of an open repository refuses it too.
        assert_eq!(
            w.owner.verify(b).await.err().map(|error| error.operation),
            Some("racy stamp invalid".to_owned()),
            "{bad}"
        );
    }
    w.query("UPDATE g_vvar SET value='12' WHERE name='racy-stamp'")
        .await;
    LocalOwnerRepository::open(&repo, b).await.unwrap();
    // A stamp older than the files trusts none of them.
    assert_eq!(
        w.states(false).await.1,
        ["a".to_owned(), "b".to_owned(), "c".to_owned()]
    );
    // An extra row beside the stamp is still refused, by verify and by open.
    w.query("INSERT INTO g_vvar VALUES('work','other','1')")
        .await;
    assert!(w.owner.verify(b).await.is_err());
    assert!(LocalOwnerRepository::open(&repo, b).await.is_err());
}
