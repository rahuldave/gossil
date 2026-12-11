//! Classify each tracked path of a checkout against its checkout record, to find its edits.
//!
//! The check is the one that `status` runs. Update, checkout and revert run it
//! before they write a working file.
//! The check reads the size, the whole-second time, the inode and the change time of
//! each file. It reads and hashes a file only when its size equals the record, and
//! then only when its time, inode or change time differs, when the record is racy, or
//! with `--hash`. See the module `signature`.
//!
//! The racy rule counts from the racy stamp of the checkout. The racy stamp is the second
//! at which the last command that wrote the times of `g_vfile` began. Commit, update,
//! revert, undo and redo keep it in the row `racy-stamp` of `g_vvar`. A checkout with no
//! such row counts from the receipt of its head. A checkout with neither a row nor a
//! check-in has no stamp, and trusts no record.
//!
//! ## Recommendations
//! Every command that writes `g_vfile.mtime` must also write the racy stamp, with the
//! second at which it began, through `store_racy_stamp`. A command that does not read
//! each racy file first calls `forget_racy_times`, so that the new stamp trusts no
//! record that nobody read.
use super::recorded_history::{bounded_rows, native_name};
use super::signature;
use super::tracking::{TrackingLimits, capture};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::path::Path;

/// The name of the row of `g_vvar` that holds the racy stamp of a checkout.
pub(super) const RACY_STAMP: &str = "racy-stamp";

/// The state of one tracked path against its checkout record.
///
/// A path has one state. A pending removal comes first, then a missing file, then a
/// pending addition, as in Fossil's `status_report`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackedState {
    /// The bytes and the executable bit equal the current version. Status prints `R`.
    Unchanged,
    /// The bytes or the executable bit differ from the current version, or the leaf is
    /// no longer a regular file. Status prints `E`, where Fossil prints `EDITED`.
    Edited,
    /// A pending addition, with no version yet. Status prints `A`.
    Added,
    /// A pending removal that `rm` marked. Status prints `D`.
    Removed,
    /// Nothing is at the path. Status prints `!`.
    Missing,
}

/// One tracked path and its state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedChange {
    /// The tracked path, relative to the checkout root.
    pub path: String,
    /// The state of the path.
    pub state: TrackedState,
}

/// The states of the tracked paths of a checkout, from
/// [`WriteTransaction::classify_tracked`].
pub(super) struct Classified {
    /// Each tracked path and its state, in pathname order.
    pub(super) changes: Vec<TrackedChange>,
    /// The registry ID of the compartment of each path of `changes`, in the same order,
    /// or `None` for a path of the code.
    pub(super) owners: Vec<Option<String>>,
    /// The path under the root of the first edited file that the command cannot open,
    /// which Fossil's `status` would read and refuse.
    pub(super) unreadable: Option<String>,
    /// The path under the root of the first file that the command cannot open, edited
    /// or not. A command that writes files refuses it before it writes, because it reads
    /// each file that it replaces.
    pub(super) denied: Option<String>,
}

impl Classified {
    /// Give the states for a command that writes files, such as update or revert.
    ///
    /// Such a command reads each file that it replaces, to save it for undo, so it
    /// refuses a file that it cannot open before it writes anything.
    /// # Returns
    /// Each tracked path and its state.
    /// # Errors
    /// Refuses the first file that the command cannot open, by its path under the root.
    pub(super) fn openable(self) -> Result<Vec<TrackedChange>, StorageError> {
        match self.denied {
            Some(full) => Err(capture::cannot_open(&full)),
            None => Ok(self.changes),
        }
    }
}

/// Whether a command could open a tracked file, from [`file_state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    /// The command opened the file, or did not need to.
    Yes,
    /// The system denied the open, and the facts of the file match its record, so
    /// Fossil would not read it either.
    DeniedTrusted,
    /// The system denied the open of a file that Fossil would read.
    DeniedNeeded,
}

/// The checkout record of one tracked file with a version.
struct Record<'a> {
    /// The size of the recorded version, `blob.size`.
    size: i64,
    /// The recorded time, `g_vfile.mtime`, in whole seconds.
    mtime: i64,
    /// The recorded inode and change time, `g_vfile.inode` and `g_vfile.ctime`.
    identity: Option<signature::Identity>,
    /// The recorded executable flag, `g_vfile.isexe`.
    mode: i64,
    /// The hash of the recorded version, `blob.uuid`.
    hash: &'a str,
}

impl LocalOwnerRepository {
    /// Classify each tracked path of a checkout as unchanged, edited, added, removed or
    /// missing, and change nothing.
    ///
    /// It reads one file at a time. It reads only a file whose size equals its record
    /// while its time, inode or change time does not, or whose record is racy. With `hash_every_file`, as `fossil
    /// status --hash`, it reads every file of the recorded size. A file of another size
    /// is edited without a read.
    ///
    /// It runs in one read snapshot, so under
    /// [`LocalOwnerRepository::open_read_only`] it takes no write lock and writes
    /// nothing. Unlike `fossil status`, it does not store the new time of a touched
    /// file. A commit stores that time.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `hash_every_file` - Read and hash every file whose size equals its record.
    /// * `limits` - Native content ceilings of one file and parser ceilings of one
    ///   artifact.
    /// * `tracking` - Path, descriptor and one-file working-byte ceilings.
    /// # Returns
    /// Each tracked path and its state, in pathname order.
    /// # Errors
    /// Refuses a changed owner or root, malformed rows, a symlink in place of a
    /// directory of a tracked path, a protected file, filesystem failures, a file over
    /// the ceiling of one file and exhausted work.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, TrackedState, TrackingLimits};
    /// async fn edited(owner: &mut LocalOwnerRepository, admission: AdmissionLimits,
    ///     tracking: TrackingLimits) {
    ///     for change in owner.checkout_changes("work", false, admission, tracking).await.unwrap() {
    ///         if change.state == TrackedState::Edited { println!("E {}", change.path); }
    ///     }
    /// }
    /// ```
    pub async fn checkout_changes(
        &mut self,
        checkout: &str,
        hash_every_file: bool,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<TrackedChange>, StorageError> {
        // Ceilings bound each file and row, not the whole command.
        let (content, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let largest = tracking
            .retained_bytes
            .min(u64::from(content.max_output_bytes));
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            let view = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            let classified = tx
                .classify_tracked(
                    checkout,
                    &view.registered_root,
                    hash_every_file,
                    largest,
                    tracking,
                    &mut budget,
                )
                .await?;
            // `fossil status` reads each edited file for merge conflict marks, and stops
            // at the first one that it cannot open.
            match classified.unreadable {
                Some(full) => Err(capture::cannot_open(&full)),
                None => Ok(classified.changes),
            }
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

impl WriteTransaction<'_> {
    /// Classify each tracked path of a checkout, inside the transaction of a command.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `registered_root` - The registered root of the admitted view.
    /// * `hash_every_file` - Read and hash every file whose size equals its record.
    /// * `largest` - The largest file that one read holds.
    /// * `tracking` - Path, descriptor and read-buffer ceilings.
    /// * `work` - Shared operation ledger.
    /// # Returns
    /// Each tracked path and its state, in pathname order, and the first edited file that
    /// cannot be read.
    /// # Errors
    /// As for [`LocalOwnerRepository::checkout_changes`], except an edited file that
    /// cannot be read.
    pub(super) async fn classify_tracked(
        &mut self,
        checkout: &str,
        registered_root: &Path,
        hash_every_file: bool,
        largest: u64,
        tracking: TrackingLimits,
        work: &mut Budget,
    ) -> Result<Classified, StorageError> {
        self.classify_scoped(
            checkout,
            registered_root,
            (hash_every_file, largest),
            tracking,
            work,
            &|_| true,
        )
        .await
    }

    /// Classify the tracked paths of a checkout whose compartment `keep` takes, as
    /// [`Self::classify_tracked`] classifies them all. It reads no other working file.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `registered_root` - The registered root of the admitted view.
    /// * `reads` - Whether to read and hash every file whose size equals its record, and
    ///   the largest file that one read holds.
    /// * `tracking` - Path, descriptor and read-buffer ceilings.
    /// * `work` - Shared operation ledger.
    /// * `keep` - Takes the registry ID of the compartment of a path, or `None` for the
    ///   code, and says whether to classify it.
    /// # Returns
    /// The paths that `keep` takes, as [`Self::classify_tracked`] gives them.
    /// # Errors
    /// As for [`Self::classify_tracked`].
    pub(super) async fn classify_scoped(
        &mut self,
        checkout: &str,
        registered_root: &Path,
        reads: (bool, u64),
        tracking: TrackingLimits,
        work: &mut Budget,
        keep: &dyn Fn(Option<&str>) -> bool,
    ) -> Result<Classified, StorageError> {
        let (hash_every_file, largest) = reads;
        // Each row brings the size and hash of its recorded version, as Fossil's
        // vfile_check_signature joins vfile to blob. An added path has no version.
        let rows = bounded_rows(
            self,
            "SELECT CAST(v.pathname AS BLOB),v.deleted,v.rid,v.isexe,v.mtime,b.size,b.uuid,v.inode,v.ctime,v.compartment FROM g_vfile v LEFT JOIN blob b ON b.rid=v.rid AND v.rid>0 WHERE v.checkout_id=?1 ORDER BY v.pathname",
            vec![Value::Text(checkout.into())],
            tracking.paths,
            tracking.path_bytes.saturating_add(256),
            work,
        )
        .await?;
        let stamp = self.racy_stamp(checkout, work).await?;
        let root = self
            .open_tracking_root(checkout, registered_root, work)
            .await?;
        let protected = self.tracking_protected_paths()?;
        let protected: Vec<&Path> = protected.iter().map(|p| p.as_path()).collect();
        let guard = self.tracking_guard(&root)?;
        let pass = capture::Pass::guarded(&root, &protected, &guard)?;
        let mut changes = Vec::with_capacity(rows.len());
        let mut owners = Vec::with_capacity(rows.len());
        let mut unreadable = None;
        let mut denied = None;
        for row in rows {
            // Admission has checked each row, so a refusal here means a changed database.
            let row = TrackedRow::read(&row).ok_or(StorageError::state("tracking row shape"))?;
            if !keep(row.compartment) {
                continue;
            }
            let owner = row.compartment.map(str::to_owned);
            let path = row.path;
            capture::checked_path(&path, tracking)?;
            let state = if row.deleted != 0 {
                TrackedState::Removed
            } else if !pass.present(&path, tracking)? {
                TrackedState::Missing
            } else if row.rid == 0 {
                TrackedState::Added
            } else {
                let (size, hash) = row
                    .version
                    .ok_or(StorageError::state("tracking row has no recorded version"))?;
                let record = Record {
                    size,
                    mtime: row.mtime,
                    identity: row.identity,
                    mode: row.mode,
                    hash,
                };
                let check = Check {
                    stamp,
                    hash_every_file,
                    largest,
                    tracking,
                };
                let (state, opened) = file_state(&pass, &path, &record, &check, work)?;
                if opened != Opened::Yes && denied.is_none() {
                    denied = Some(pass.full_name(&path));
                }
                if opened == Opened::DeniedNeeded && unreadable.is_none() {
                    unreadable = Some(pass.full_name(&path));
                }
                state
            };
            changes.push(TrackedChange { path, state });
            owners.push(owner);
        }
        pass.finish()?;
        Ok(Classified {
            changes,
            owners,
            unreadable,
            denied,
        })
    }

    /// Give the racy stamp of a checkout, which is the second from which a recorded time
    /// counts as racy.
    ///
    /// It is the row `racy-stamp` of `g_vvar`, which each commit, update, revert, undo
    /// and redo writes with the second at which it began. A checkout with no such row
    /// counts from the receipt of its head, which a commit wrote at the same second. A
    /// checkout at the shared root has no stamp, and each of its files with a version is
    /// read.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `work` - Shared operation ledger.
    /// # Returns
    /// The second, or `None` when the checkout has neither, so that no file is trusted.
    /// # Errors
    /// Refuses a malformed stamp, SQL failures and exhausted work.
    pub(super) async fn racy_stamp(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<Option<i64>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT value FROM g_vvar WHERE checkout_id=?1 AND name=?2",
            vec![Value::Text(checkout.into()), Value::Text(RACY_STAMP.into())],
            1,
            128,
            work,
        )
        .await?;
        if let Some(row) = rows.first() {
            return stamp_value(row).map(Some);
        }
        let rows = bounded_rows(
            self,
            "SELECT r.mtime FROM g_checkout c JOIN blob b ON b.uuid=c.head JOIN rcvfrom r ON r.rcvid=b.rcvid WHERE c.checkout_id=?1 AND EXISTS(SELECT 1 FROM plink p WHERE p.cid=b.rid)",
            vec![Value::Text(checkout.into())],
            1,
            64,
            work,
        )
        .await?;
        let julian = rows
            .first()
            .and_then(|row| row.first())
            .and_then(Value::as_real);
        Ok(julian.copied().and_then(signature::receipt_second))
    }

    /// Store the racy stamp of a checkout, which is the second at which the command that
    /// writes the times of its files began.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `second` - The Unix second at which the command began.
    /// * `work` - Shared operation ledger.
    /// # Returns
    /// Success after the row is written.
    /// # Errors
    /// Refuses SQL failures and exhausted work.
    pub(super) async fn store_racy_stamp(
        &mut self,
        checkout: &str,
        second: i64,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let count = self
            .recording_execute(
                "INSERT INTO g_vvar(checkout_id,name,value) VALUES(?1,?2,?3) ON CONFLICT(checkout_id,name) DO UPDATE SET value=excluded.value",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(RACY_STAMP.into()),
                    Value::Text(second.to_string()),
                ],
                work,
            )
            .await?;
        // An upsert of one key writes one row.
        (count == 1)
            .then_some(())
            .ok_or(StorageError::state("racy stamp not stored"))
    }

    /// Set the time 0 on each record of a checkout that is racy under its stamp.
    ///
    /// A command that stores a new stamp without reading each racy file, such as a
    /// revert of named paths, an undo or a redo, calls this first. The next status or
    /// commit then reads each such file again, so it still finds an edit that kept the
    /// size and the time of the file.
    /// A checkout with neither a stamp row nor a check-in gets the time 0 on every
    /// record.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `work` - Shared operation ledger.
    /// # Returns
    /// Success after the rows are written.
    /// # Errors
    /// Refuses a malformed stamp, SQL failures and exhausted work.
    pub(super) async fn forget_racy_times(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let stamp = self.racy_stamp(checkout, work).await?;
        // A record is trusted only when its time is at least 2 seconds before the stamp.
        self.recording_execute(
            "UPDATE g_vfile SET mtime=0 WHERE checkout_id=?1 AND mtime<>0 AND (?2 IS NULL OR mtime>?2-2)",
            vec![
                Value::Text(checkout.into()),
                stamp.map_or(Value::Null, Value::Integer),
            ],
            work,
        )
        .await?;
        Ok(())
    }
}

/// One row of `g_vfile`, with the size and hash of its recorded version.
struct TrackedRow<'a> {
    /// The tracked path.
    path: String,
    /// Not 0 when `rm` marked the path.
    deleted: i64,
    /// The RID of the recorded version, or 0 for an addition.
    rid: i64,
    /// The recorded executable bit.
    mode: i64,
    /// The recorded whole-second time.
    mtime: i64,
    /// The recorded inode and change time, or `None` when the row has none.
    identity: Option<signature::Identity>,
    /// The size and hash of the recorded version, when the row has one.
    version: Option<(i64, &'a str)>,
    /// The registry ID of the compartment of the row, or `None` for the code.
    compartment: Option<&'a str>,
}

/// Read the cell `compartment` of a tracked row.
/// # Arguments
/// * `cell` - The cell.
/// # Returns
/// `Some(None)` for the code, `Some(Some(ID))` for a compartment, and `None` for a value of
/// another type.
fn owner_cell(cell: &Value) -> Option<Option<&str>> {
    match cell {
        Value::Null => Some(None),
        Value::Text(id) => Some(Some(id.as_str())),
        _ => None,
    }
}

impl<'a> TrackedRow<'a> {
    /// Read the values of one row of the query of [`WriteTransaction::classify_tracked`].
    /// # Arguments
    /// * `row` - The path as a blob, `deleted`, `rid`, `isexe`, `mtime`, the size and
    ///   hash of the joined `blob` row, `inode`, `ctime` and `compartment`.
    /// # Returns
    /// The row, or `None` when a value has another type or the path is not UTF-8.
    fn read(row: &'a [Value]) -> Option<Self> {
        let [
            path,
            deleted,
            rid,
            mode,
            mtime,
            size,
            hash,
            inode,
            ctime,
            compartment,
        ] = <&[Value; 10]>::try_from(row).ok()?;
        let compartment = owner_cell(compartment)?;
        Some(Self {
            path: String::from_utf8(path.as_blob()?.clone()).ok()?,
            deleted: *deleted.as_integer()?,
            rid: *rid.as_integer()?,
            mode: *mode.as_integer()?,
            mtime: *mtime.as_integer()?,
            identity: signature::Identity::read(inode, ctime).ok()?,
            version: size
                .as_integer()
                .copied()
                .zip(hash.as_text().map(String::as_str)),
            compartment,
        })
    }
}

/// Read the second of a stored racy stamp.
/// # Arguments
/// * `row` - The one value of the row `racy-stamp`.
/// # Returns
/// The second.
/// # Errors
/// Refuses a value that is not the decimal text of a whole second, as `i64` spells it.
pub(super) fn stamp_value(row: &[Value]) -> Result<i64, StorageError> {
    let invalid = || StorageError::state("racy stamp invalid");
    let [Value::Text(text)] = row else {
        return Err(invalid());
    };
    let second = text.parse::<i64>().map_err(|_| invalid())?;
    if second.to_string() != *text {
        return Err(invalid());
    }
    Ok(second)
}

/// Take the row `racy-stamp` out of the `name,value` rows of `g_vvar` of a checkout,
/// after checking its value, so that admission compares the other rows as before.
/// # Arguments
/// * `vars` - The rows of the checkout, each a name and a value.
/// # Returns
/// The other rows, in their order.
/// # Errors
/// Refuses a stamp whose value is not the decimal text of a whole second.
pub(super) fn without_racy_stamp(
    mut vars: Vec<Vec<Value>>,
) -> Result<Vec<Vec<Value>>, StorageError> {
    let name = Value::Text(RACY_STAMP.into());
    if let Some(index) = vars.iter().position(|row| row.first() == Some(&name)) {
        let row = vars.remove(index);
        stamp_value(row.get(1..).unwrap_or_default())?;
    }
    Ok(vars)
}

/// The rule of one classification, which says what the command trusts and what one read
/// holds.
struct Check {
    /// The racy stamp of the checkout, or `None` when no file is trusted.
    stamp: Option<i64>,
    /// Read every file whose size equals its record.
    hash_every_file: bool,
    /// The largest file that one read holds.
    largest: u64,
    /// Path, descriptor and read-buffer ceilings.
    tracking: TrackingLimits,
}

/// Decide whether a present tracked file with a version is unchanged or edited.
///
/// A path whose last component, the leaf, is not a regular file is edited, so that update
/// and checkout refuse to write over it. A file whose executable bit or size differs is
/// edited without a read. A file whose size, time, inode and change time equal a record
/// that is not racy is unchanged without a read, unless every file is hashed. Any other file is read, and its
/// SHA3-256 name is compared with the recorded name, as commit compares it. So a file
/// whose version has a SHA1 name is edited.
///
/// The command judges a file that the system does not let it open as Fossil's
/// `vfile_check_signature` judges it, from its facts alone, with no racy rule. When
/// Fossil would read it, for a size or a time that differs from the record or for
/// `--hash`, it is edited and unreadable, and `fossil status` stops at it. Otherwise it
/// is unchanged, or edited for its executable bit alone.
/// # Arguments
/// * `pass` - The pass of the command.
/// * `path` - The tracked path.
/// * `record` - The checkout record of the path.
/// * `check` - The rule of the classification.
/// * `work` - Shared operation ledger.
/// # Returns
/// [`TrackedState::Unchanged`] or [`TrackedState::Edited`], and whether the command
/// could open the file.
/// # Errors
/// Refuses a protected file, filesystem failures, a file over `largest` and exhausted
/// work.
fn file_state(
    pass: &capture::Pass<'_>,
    path: &str,
    record: &Record<'_>,
    check: &Check,
    work: &mut Budget,
) -> Result<(TrackedState, Opened), StorageError> {
    let size = u64::try_from(record.size).ok();
    let wanted = |stat: &capture::Stat| {
        stat.mode == record.mode
            && size == Some(stat.size)
            && (check.hash_every_file
                || !signature::unchanged(
                    record.size,
                    record.mtime,
                    record.identity,
                    check.stamp,
                    signature::Signature {
                        size: stat.size,
                        mtime: stat.mtime,
                        identity: stat.identity,
                    },
                ))
    };
    let (stat, read) =
        match pass.observe_and_read(path, check.tracking, check.largest, work, wanted) {
            Ok(found) => found,
            Err(error) => {
                return if pass.regular_leaf(path)? {
                    Err(error)
                } else {
                    Ok((TrackedState::Edited, Opened::Yes))
                };
            }
        };
    // Fossil has no racy rule: it trusts a file whose size and time equal the record.
    let fossil_reads = |stat: &capture::Stat| {
        size != Some(stat.size) || check.hash_every_file || stat.mtime != record.mtime
    };
    let (bytes, opened) = match read {
        capture::Read::Denied if fossil_reads(&stat) => {
            return Ok((TrackedState::Edited, Opened::DeniedNeeded));
        }
        capture::Read::Denied => (None, Opened::DeniedTrusted),
        capture::Read::Skipped => (None, Opened::Yes),
        capture::Read::Bytes(bytes) => (Some(bytes), Opened::Yes),
    };
    if stat.mode != record.mode || size != Some(stat.size) {
        return Ok((TrackedState::Edited, opened));
    }
    let Some(bytes) = bytes else {
        return Ok((TrackedState::Unchanged, opened));
    };
    #[cfg(test)]
    EDITS_READ.with(|slot| slot.borrow_mut().push(path.to_owned()));
    // Commit compares the SHA3-256 name of the bytes with the recorded name, so status
    // does too. A version named by SHA1 is then edited for both, and the next commit
    // stores it again under its SHA3-256 name.
    let hash = native_name(&bytes, work)?;
    Ok((
        if hash == record.hash {
            TrackedState::Unchanged
        } else {
            TrackedState::Edited
        },
        Opened::Yes,
    ))
}

#[cfg(test)]
thread_local! {
    /// The path of each file whose bytes a classification read, in order.
    pub(super) static EDITS_READ: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
mod tests {
    //! Check the spelling of the stored stamp.
    use super::*;

    /// The cell `compartment` is NULL for the code or the text of an ID.
    #[test]
    fn the_owner_cell_is_null_or_text() {
        assert_eq!(owner_cell(&Value::Null), Some(None));
        assert_eq!(owner_cell(&Value::Text("id".into())), Some(Some("id")));
        assert_eq!(owner_cell(&Value::Integer(1)), None);
    }

    /// Only the canonical decimal text of an `i64` is a stamp.
    /// # Panics
    /// Panics if a noncanonical value is accepted or a canonical one refused.
    #[test]
    fn a_stamp_is_canonical_decimal_text() {
        assert_eq!(
            stamp_value(&[Value::Text("1764806400".into())]).unwrap(),
            1_764_806_400
        );
        assert_eq!(stamp_value(&[Value::Text("-5".into())]).unwrap(), -5);
        for bad in ["", "01", "+1", " 1", "1.0", "x", "99999999999999999999"] {
            assert!(stamp_value(&[Value::Text(bad.into())]).is_err(), "{bad}");
        }
        assert!(stamp_value(&[Value::Integer(1)]).is_err());
        assert!(stamp_value(&[]).is_err());
    }
}
