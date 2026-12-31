//! Drop edits with `revert`, and take back the last revert or update with `undo` and
//! `redo`.
//!
//! Before `revert` or `update` changes a file, it saves the old bytes and the old
//! executable bit in `g_file_undo`, and the old rows of `g_vfile` in `g_undo_vfile`.
//! The keys `undo_available`, `undo_checkout` and `undo_cmdline` of `g_vvar` say which
//! of undo or redo is available, the version to go back to and the command line, as in
//! Fossil. `undo` swaps the checkout back to the saved state, and `redo` swaps it
//! forward again. Gossil keeps one level, as Fossil does. A commit and a checkout clear
//! the saved state, as Fossil's `undo_reset` does.
//!
//! Each command stores its plan through the journal of the update engine, so a crash
//! leaves the old or the new state for the next write command to finish. The journal
//! writes the bytes of a version from the repository. It writes bytes that the
//! repository lacks, such as an edit that a revert dropped, from the saved row of the
//! path.
//!
//! A swap keeps one saved row for each path. During a swap, the row must hold the bytes
//! that the swap writes until they are on disk, and the bytes that it replaces after
//! that. So a swap refuses a path where both are bytes that the repository lacks. The
//! repository lacks both only when a file changed after the revert that saved an edit
//! of it. Fossil keeps the newer edit for redo then. Gossil refuses, and the person
//! moves the file aside first.
//!
//! ## Recommendations
//! Save the old state of every path in the transaction that stores the plan, before the
//! first write to the file.
use super::compartment_read::ReadScope;
use super::recorded_history::{
    RecordedCommit, RecordedFile, bounded_rows, bounded_scalar, native_name,
};
use super::tracking::capture::write::{LeafKind, OnDisk};
use super::tracking::{TrackingLimits, capture};
use super::update::{
    Hints, Line, State, Step, VersionStamp, at_most_one, columns, ensure, exactly_one,
    integer_value, stamp, text_value, write_journal,
};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, TrackedState};
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// The key of `g_vvar` that is 1 when undo is available and 2 when redo is.
const AVAILABLE: &str = "undo_available";
/// The key of `g_vvar` that names the RID of the version of the saved state.
const VERSION: &str = "undo_checkout";
/// The key of `g_vvar` that holds the command line that the saved state takes back.
const COMMAND: &str = "undo_cmdline";
/// The key of `g_vvar` that names the check-in C that the saved state shows of each
/// compartment that an update moved.
///
/// It holds each compartment that the saved state shows at another check-in, with the C
/// that it shows there. Only an update that takes a compartment to its tip writes it. Its
/// value is one `ID:HASH` for each such compartment, in the order of the ID, with one
/// space between. An empty HASH marks a compartment that the saved state shows no
/// check-in of.
const SHOWN: &str = "undo_compartments";
/// Save the tracked rows of the checkout as the saved state of undo, as Fossil's
/// `undo_save` of `vfile` does.
const SAVE_ROWS: &str = "INSERT INTO g_undo_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT v.checkout_id,v.id,v.vid,v.chnged,v.deleted,v.isexe,v.islink,v.rid,v.mrid,v.mtime,v.pathname,v.origname,v.mhash,v.inode,v.ctime,v.compartment FROM g_vfile v WHERE v.checkout_id=?1";

/// What `update` says about undo after a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UndoNote {
    /// Undo takes the move back, and no file changed, so nothing is said.
    None,
    /// Undo takes the move back. Fossil prints that `undo` is available.
    Saved,
    /// No undo is saved, because a file that the move replaces or writes is larger
    /// than the room that `undo_payload` gives at its path. Undo saves the file that
    /// it replaces, so it could not take back a move that writes such a file. The
    /// field holds that path.
    TooLarge(String),
}

/// One request of `revert`.
pub struct RevertRequest<'a> {
    /// The checkout view that the caller admitted.
    pub expected: &'a CheckoutView,
    /// The named paths, or none for every edit. A path names a tracked file, a
    /// directory of tracked files, or `.` for the whole checkout.
    pub paths: &'a [String],
    /// `-r VERSION`: write the files of this version, and leave them as edits.
    pub revision: Option<&'a str>,
    /// The value of `--compartment NAME`. `main` reverts the working files of the code
    /// only, and the name of a compartment reverts those of that compartment only. `None`
    /// reverts every part.
    pub compartment: Option<&'a str>,
    /// The command line after the group name, which `undo -n` prints.
    pub command: &'a str,
    /// Holds the outcome once the plan is stored, so that a retry after a locked
    /// database prints it and does not revert again.
    pub planned: &'a Mutex<Option<RevertOutcome>>,
}

/// What `revert` does to one path, with the word that Fossil prints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevertAction {
    /// `REVERT`: the file gets the bytes and mode of the version again.
    Revert,
    /// `UNMANAGE`: a pending addition loses its row, and its file stays.
    Unmanage,
    /// `KEPT`: a revert of the whole working copy to a version leaves a tracked file
    /// that the version of its part lacks, or whose bytes `gos v purge` removed from it,
    /// as it is (CBR-06).
    Kept,
}

impl RevertAction {
    /// Give the word that Fossil prints.
    /// # Returns
    /// `REVERT` or `UNMANAGE`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Revert => "REVERT",
            Self::Unmanage => "UNMANAGE",
            Self::Kept => "KEPT",
        }
    }
}

/// One line of `revert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertLine {
    /// The path.
    pub path: String,
    /// What the revert does to it.
    pub action: RevertAction,
    /// The words `PATH: purged on DATE` that a `KEPT` line prints in the place of the
    /// path, when `gos v purge` removed the bytes of the path from the version, or `None`.
    pub purged: Option<String>,
}

/// The result of `revert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertOutcome {
    /// Each path, in path order.
    pub changes: Vec<RevertLine>,
    /// Whether the revert saved a state that `undo` takes back.
    pub saved: bool,
    /// The checkout after the command.
    pub view: CheckoutView,
}

/// `undo` or `redo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoDirection {
    /// Take back the last revert or update.
    Undo,
    /// Take back the last undo.
    Redo,
}

impl UndoDirection {
    /// Give the value of `undo_available` that the direction needs.
    /// # Returns
    /// 1 for undo and 2 for redo.
    fn available(self) -> i64 {
        match self {
            Self::Undo => 1,
            Self::Redo => 2,
        }
    }

    /// Give the name of the command.
    /// # Returns
    /// `undo` or `redo`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Undo => "undo",
            Self::Redo => "redo",
        }
    }
}

/// One request of `undo` or `redo`.
pub struct UndoRequest<'a> {
    /// The checkout view that the caller admitted.
    pub expected: &'a CheckoutView,
    /// Undo or redo.
    pub direction: UndoDirection,
    /// `-n`/`--dry-run`: say what is available, and change nothing.
    pub dry_run: bool,
    /// The value of `--compartment NAME`, where `main` names the code. The command takes
    /// the saved state back only when it changes that part alone, and swaps only the
    /// tracked rows of that part. `None` swaps the whole saved state.
    pub compartment: Option<&'a str>,
    /// Holds the outcome once the plan is stored, so that a retry after a locked
    /// database prints it and does not swap again.
    pub planned: &'a Mutex<Option<UndoOutcome>>,
}

/// What `undo` or `redo` does to one path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UndoAction {
    /// The path holds a file before and after. Fossil prints `UNDO` or `REDO`, and a
    /// dry run prints `UPDATE`.
    Swap,
    /// The path holds a file only after. Fossil prints `NEW`, and a dry run `UPDATE`.
    New,
    /// The path holds no file after. Fossil prints `DELETE`.
    Delete,
}

/// One line of `undo` or `redo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoLine {
    /// The path.
    pub path: String,
    /// What the swap does to it.
    pub action: UndoAction,
}

/// The result of `undo` or `redo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoOutcome {
    /// Which of undo or redo was available before the command, or `None`.
    pub available: Option<UndoDirection>,
    /// The command line that the saved state takes back.
    pub command: String,
    /// Each saved path, in path order.
    pub changes: Vec<UndoLine>,
    /// The version that the checkout moved to, when the swap moved it.
    pub moved: Option<VersionStamp>,
    /// The checkout after the command.
    pub view: CheckoutView,
}

/// The saved keys of the undo state.
pub(super) struct Keys {
    /// 1 when undo is available, 2 when redo is.
    available: i64,
    /// The RID of the version to swap to.
    version: i64,
    /// The command line.
    command: String,
}

/// Where the saved bytes of a reverted path come from.
enum Saved {
    /// The bytes of the file, which the revert reads again for the row.
    Bytes,
    /// No file is at the path.
    Absent,
    /// No row, because the file equals the version and is larger than the room that
    /// `undo_payload` gives.
    Nothing,
}

/// Take the undo keys out of the `name,value` rows of `g_vvar` of a checkout, so that
/// admission compares the native keys as before. [`WriteTransaction::check_undo_state`]
/// checks them.
/// # Arguments
/// * `vars` - The rows of the checkout, each a name and a value.
/// # Returns
/// The other rows, in their order.
pub(super) fn without_undo_keys(vars: Vec<Vec<Value>>) -> Vec<Vec<Value>> {
    vars.into_iter()
        .filter(|row| {
            !matches!(row.first(), Some(Value::Text(name)) if [AVAILABLE, VERSION, COMMAND, SHOWN].contains(&name.as_str()))
        })
        .collect()
}

/// Say what a revert does with the named paths.
/// # Arguments
/// * `states` - Each tracked path and its state, in path order.
/// * `named` - The named paths, or none for every edit.
/// * `revision` - Whether `-r` names a version.
/// # Returns
/// The selected paths and their states, in path order.
/// # Errors
/// Refuses a path that is not tracked and holds no tracked file, and a directory or
/// the whole checkout with `-r`, as Fossil does.
fn choose<'a>(
    states: &'a [super::TrackedChange],
    named: &[String],
    revision: bool,
) -> Result<Vec<&'a super::TrackedChange>, StorageError> {
    const WHOLE: &str =
        "directories or the entire tree can only be reverted back to current version";
    let changed = |change: &&super::TrackedChange| change.state != TrackedState::Unchanged;
    if named.is_empty() {
        if revision {
            return Err(StorageError::state(WHOLE));
        }
        return Ok(states.iter().filter(changed).collect());
    }
    let mut chosen = BTreeSet::new();
    for name in named {
        if name == "." {
            if revision {
                return Err(StorageError::state(WHOLE));
            }
            chosen.extend(states.iter().filter(changed).map(|c| c.path.as_str()));
        } else if states.iter().any(|change| change.path == *name) {
            chosen.insert(name.as_str());
        } else {
            let prefix = format!("{name}/");
            let below: Vec<&super::TrackedChange> = states
                .iter()
                .filter(|change| change.path.starts_with(&prefix))
                .collect();
            if below.is_empty() {
                return Err(StorageError::state(format!(
                    "cannot revert {name:?}: it is not tracked, and no tracked file is below it; nothing was changed"
                )));
            }
            if revision {
                return Err(StorageError::state(WHOLE));
            }
            chosen.extend(below.into_iter().filter(changed).map(|c| c.path.as_str()));
        }
    }
    Ok(states
        .iter()
        .filter(|change| chosen.contains(change.path.as_str()))
        .collect())
}

/// Give the state of a regular file that a revert or a swap must save, by its bytes.
/// # Arguments
/// * `bytes` - The bytes.
/// * `mode` - The executable flag.
/// * `work` - The operation ledger.
/// # Returns
/// The state.
/// # Errors
/// Refuses exhausted work.
fn regular(bytes: &[u8], mode: i64, work: &mut Budget) -> Result<State, StorageError> {
    Ok(State::Regular(native_name(bytes, work)?, mode))
}

impl LocalOwnerRepository {
    /// Drop the edits of a checkout, or of the named paths, and save the old bytes so
    /// that [`Self::undo_checkout`] can bring them back.
    ///
    /// An edited or missing file gets the bytes and mode of the current version again,
    /// and a pending removal is restored. Each prints `REVERT`. A pending addition loses
    /// its row, and its file stays. It prints `UNMANAGE`. With `revision`, the named files
    /// get the bytes and mode of that version, and stay edits. A revert that changes no
    /// file and no row keeps the saved state of the command before it, so a revert run
    /// twice never drops the bytes that the first one saved.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The expected view, the paths, the version and the command line.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// Each path with its action, and the checkout after the revert.
    /// # Errors
    /// Refuses an unfinished earlier command, a changed checkout and a path that is not
    /// tracked. Refuses `point:PREFIX`, an unknown version, and a version without a named
    /// file. Refuses a named file whose bytes `gos v purge` removed from the version, with
    /// `PATH: purged on DATE`. Refuses an entry that is not a regular file where a file
    /// goes, and an edited file larger than the room that `undo_payload` gives at its
    /// path. A path that holds bytes of
    /// neither state during the writes stops the revert, and so do failed system calls
    /// and SQL.
    pub async fn revert_checkout(
        &mut self,
        checkout: &str,
        request: RevertRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<RevertOutcome, StorageError> {
        // A retry after a stored plan gives that plan, which the open has finished.
        if let Some(done) = planned(request.planned) {
            return Ok(done);
        }
        // Revert takes no point, in Gossil alone and over a Git worktree, and refuses it
        // before its transaction (owner decision of 2026-12-21).
        if let Some(name) = request.revision {
            super::version_name::takes_no_point(name)?;
        }
        for path in request.paths {
            if path != "." {
                capture::checked_path(path, tracking)?;
            }
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let largest = limits.content.max_stored_bytes;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            ensure(&before == request.expected, "revert checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, checkout, limits, &mut work, &mut parse).await?;
            let current = &line.version(&mut tx, &self.principal, line.current, limits, &mut work, &mut parse).await?;
            tx.validate_recorded_tracking(checkout, current, line.walk.generation, line.walk.pending, limits, &mut work).await?;
            // In Gossil alone `revert -r V` writes the code of V and the paired C of V into
            // the working files of each part, by the code card (CBR-06).
            let alone = tx.checkout_targets(checkout, &mut work).await?
                == super::compartment_branch::Targets::Alone;
            let read_limit = tracking.retained_bytes.min(u64::from(limits.content.max_output_bytes));
            // `--compartment` limits the revert to the working files of one part (D1 of the
            // compartment addressing amendment), and the revert reads no other.
            let scope = tx.read_scope("revert", request.compartment, &mut work).await?;
            if !alone && let (Some(_), super::compartment_read::ReadScope::One { name, .. }) = (request.revision, &scope) {
                return Err(StorageError::state(format!("revert -r takes a version of the code, and a working file of the compartment {name} goes back only to the check-in that the working copy shows of it. Run gos v revert --compartment {name} without -r, or give --compartment main; nothing was changed")));
            }
            let files = |version: &RecordedCommit| -> BTreeMap<String, RecordedFile> {
                version.files.iter().map(|file| (file.path.clone(), file.clone())).collect()
            };
            // The part of each tracked working file of a compartment.
            let owners = tx.owner_of_paths(checkout, &mut work).await?;
            // Each tracked working file of a compartment in the parts of `-r`, a working
            // file that a purge removed included, which the target leaves out.
            let mut whole_parts = BTreeMap::new();
            let target: Option<BTreeMap<String, RecordedFile>> = match request.revision {
                Some(name) if alone => {
                    let shown = tx.targeted_rows(&self.principal, checkout, limits, &mut work, &mut parse).await?;
                    let mut read = super::compartment_read::ReadWork { principal: &self.principal, limits, work: &mut work, parse: &mut parse };
                    let version = super::compartment_read::read_version(&mut tx, &line, name, &mut read).await?;
                    let mut map = BTreeMap::new();
                    if scope.covers(None) && let Some(code) = super::compartment_read::part_at(&mut tx, &line, None, Some(&version), &mut read, super::compartment_read::AtHead::Shown).await? {
                        map.extend(files(&code).into_iter().filter(|(path, _)| !owners.contains_key(path)));
                    }
                    for part in shown.iter().filter(|part| scope.covers(Some(&part.id))) {
                        if let Some(commit) = super::compartment_read::part_at(&mut tx, &line, Some(part), Some(&version), &mut read, super::compartment_read::AtHead::Shown).await? {
                            whole_parts.extend(files(&commit).into_iter().filter(|(path, _)| owners.get(path) == Some(&part.id)));
                            let commit = super::compartment_branch::working_part(commit);
                            map.extend(files(&commit).into_iter().filter(|(path, _)| owners.get(path) == Some(&part.id)));
                        }
                    }
                    Some(map)
                }
                Some(name) => {
                    let index = line.select(&mut tx, Some(name), limits.parser.input_bytes, &mut work).await?;
                    Some(files(&line.version(&mut tx, &self.principal, index, limits, &mut work, &mut parse).await?))
                }
                None => None,
            };
            let states = tx.classify_scoped(checkout, &before.registered_root, (false, read_limit), tracking, &mut work, &|owner| scope.covers(owner)).await?.openable()?;
            if let Some(refusal) = tx.outside_scope(checkout, &scope, &states, request.paths, &mut work).await? {
                return Err(StorageError::state(refusal));
            }
            // In Gossil alone `revert -r V` with no path takes every tracked working file of
            // the parts that it covers, and keeps each that the version of its part lacks:
            // the code goes to V and each compartment to the paired C of V (answer 14 of
            // the compartment branches amendment). Over a Git worktree Fossil's rule stands:
            // a whole revert goes back only to the current version.
            let whole = alone && request.revision.is_some() && request.paths.is_empty();
            let chosen = if whole {
                states.iter().collect()
            } else {
                choose(&states, request.paths, request.revision.is_some())?
            };
            // A working file of a compartment goes back to the version that its row
            // holds, of the check-in C of its compartment that the working copy shows.
            let mut current_files = files(current);
            current_files.extend(tx.owned_files(checkout, limits, &mut work).await?.into_iter().map(|file| (file.path.clone(), file)));
            let target_files = target.unwrap_or_else(|| current_files.clone());
            // Read each named file before any write, so that a revert that changes no
            // file and no row keeps the saved state of the command before it.
            let root = tx.open_tracking_root(checkout, &before.registered_root, &mut work).await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            let mut changes = Vec::new();
            let mut plans = Vec::new();
            let mut changed = false;
            // The paths that a revert of the whole working copy keeps.
            let mut kept = BTreeSet::new();
            for change in &chosen {
                let path = change.path.as_str();
                if !current_files.contains_key(path) {
                    if whole {
                        changes.push(RevertLine { path: path.to_owned(), action: RevertAction::Kept, purged: None });
                        plans.push(None);
                        kept.insert(path.to_owned());
                        continue;
                    }
                    if request.revision.is_some() {
                        return Err(StorageError::state(format!("cannot revert {path:?} to another version: it is a pending addition; nothing was changed")));
                    }
                    changes.push(RevertLine { path: path.to_owned(), action: RevertAction::Unmanage, purged: None });
                    plans.push(None);
                    changed = true;
                    continue;
                }
                // By the rule of a purged working file (`purge_time` of `purge.rs`), a
                // revert writes no byte of it, of the code or of a compartment. A revert of
                // the whole working copy keeps the path, and a revert of the path names the
                // purge, as `cat` does.
                if let Some(file) = target_files.get(path).or_else(|| whole_parts.get(path))
                    && let Some(at) = tx.purge_time(file).await?
                {
                    if whole {
                        changes.push(RevertLine { path: path.to_owned(), action: RevertAction::Kept, purged: Some(super::purge::purged_line(path, &at)) });
                        plans.push(None);
                        kept.insert(path.to_owned());
                        continue;
                    }
                    return Err(StorageError::state(format!("{}; nothing was changed", super::purge::purged_line(path, &at))));
                }
                let Some(new) = target_files.get(path) else {
                    if whole {
                        changes.push(RevertLine { path: path.to_owned(), action: RevertAction::Kept, purged: None });
                        plans.push(None);
                        kept.insert(path.to_owned());
                        continue;
                    }
                    return Err(StorageError::state(format!(
                        "the version {} has no file {path:?}; nothing was changed",
                        request.revision.unwrap_or_default()
                    )));
                };
                let after = State::Regular(new.hash.clone(), new.mode);
                // Each path is located, a missing one included, so that a file in the
                // place of a directory refuses before any write.
                let (before_state, saved) = match pass.locate(path)? {
                        OnDisk::Absent => (State::Absent, Saved::Absent),
                        OnDisk::Blocked { at, kind } => {
                            return Err(StorageError::state(format!("{at:?} is {}, where a directory of {path:?} must be; move it aside, then run revert again; nothing was changed", kind.noun())));
                        }
                        OnDisk::Leaf { kind: LeafKind::File, .. } => {
                            let parent = pass.parent_for_write(path, false)?.map_err(|at| StorageError::state(format!("the directory {at:?} changed during the command; nothing was changed; run the command again")))?;
                            match pass.read_leaf(&parent, path, undo_payload(largest, checkout, path))? {
                                Ok((bytes, seen)) => {
                                    let hash = native_name(&bytes, &mut work)?;
                                    let mode = seen.executable();
                                    (State::Regular(hash, mode), Saved::Bytes)
                                }
                                Err(size) => {
                                    // A file too large to save may be dropped only when it
                                    // already holds the bytes of the version.
                                    let (hash, seen) = pass.hash_leaf(&parent, path)?;
                                    if State::Regular(hash, seen.executable()) != after {
                                        return Err(StorageError::state(format!("{path:?} has {size} bytes, more than the {} bytes that undo can save at this path, and its bytes exist only on disk; move it aside first; nothing was changed", undo_payload(largest, checkout, path))));
                                    }
                                    (after.clone(), Saved::Nothing)
                                }
                            }
                        }
                        OnDisk::Leaf { kind, .. } => {
                            return Err(StorageError::state(format!("{path:?} is now {}; move it aside, then run revert again; nothing was changed", kind.noun())));
                        }
                };
                changed |= change.state == TrackedState::Removed || before_state != after;
                changes.push(RevertLine { path: path.to_owned(), action: RevertAction::Revert, purged: None });
                plans.push(Some((before_state, saved, after)));
            }
            if !changed {
                pass.finish()?;
                return Ok(Err(RevertOutcome { changes, saved: false, view: before }));
            }
            // The racy stamp is the second at which the revert began, as for an update.
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let began = began.as_real().copied().and_then(super::signature::receipt_second).ok_or(StorageError::state("recording clock invalid"))?;
            tx.begin_undo(checkout, current.rid, request.command, &mut work).await?;
            let mut steps = Vec::new();
            let mut hints = Hints::new();
            let mut dropped = false;
            for (change, plan) in chosen.iter().zip(plans) {
                let path = change.path.as_str();
                let id = || vec![Value::Text(checkout.into()), Value::Text(path.into())];
                if kept.contains(path) {
                    continue;
                }
                let Some((before_state, saved, after)) = plan else {
                    // Fossil's revert: DELETE FROM vfile. The file stays on disk.
                    let count = tx.recording_execute("DELETE FROM g_vfile WHERE checkout_id=?1 AND pathname=?2 AND rid=0", id(), &mut work).await?;
                    ensure(count == 1, "revert tracked row changed")?;
                    dropped = true;
                    continue;
                };
                match saved {
                    Saved::Bytes => {
                        // Read the file again for its saved row; it must hold the bytes
                        // that the plan read.
                        let moved = format!("{path:?} changed during the command; nothing was changed; run the command again");
                        let parent = pass.parent_for_write(path, false)?.map_err(|_| StorageError::state(moved.clone()))?;
                        let (bytes, seen) = pass.read_leaf(&parent, path, undo_payload(largest, checkout, path))?.map_err(|_| StorageError::state(moved.clone()))?;
                        let hash = native_name(&bytes, &mut work)?;
                        let mode = seen.executable();
                        ensure(State::Regular(hash.clone(), mode) == before_state, &moved)?;
                        hints.insert(path.to_owned(), (seen, hash));
                        tx.save_undo_row("revert", checkout, path, Some((bytes, mode)), &mut work).await?;
                    }
                    Saved::Absent => tx.save_undo_row("revert", checkout, path, None, &mut work).await?,
                    Saved::Nothing => (),
                }
                if change.state == TrackedState::Removed {
                    let count = tx.recording_execute("UPDATE g_vfile SET deleted=0 WHERE checkout_id=?1 AND pathname=?2 AND deleted=1", id(), &mut work).await?;
                    ensure(count == 1, "revert tracked row changed")?;
                }
                if before_state != after {
                    steps.push(Step { path: path.to_owned(), before: before_state, after });
                }
            }
            pass.finish()?;
            if dropped {
                tx.compact_tracking_ids(checkout).await?;
            }
            let (generation, pending) = counters(&before)?;
            let (generation, pending) = if steps.is_empty() {
                (generation, tx.advance_pending(checkout, &before, &mut work).await?)
            } else {
                let operation = format!("revert:{}", generation + 1);
                write_journal(&mut tx, checkout, &before.head, &current.hash, &steps, &operation, (generation, pending), &mut work).await?;
                tx.store_racy_stamp(checkout, began, &mut work).await?;
                (generation + 1, pending + 1)
            };
            tx.validate_recorded_tracking(checkout, current, generation, pending, limits, &mut work).await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let view = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            Ok(Ok((RevertOutcome { changes, saved: true, view }, !steps.is_empty(), hints)))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        let (mut outcome, journal, hints) = match result? {
            Err(outcome) => return Ok(outcome),
            Ok(planned) => planned,
        };
        *request
            .planned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(outcome.clone());
        if journal {
            super::tracking::capture::write::hook("planned", "")?;
            self.finish_journal(checkout, Some(&hints), limits, tracking)
                .await?;
            outcome.view = self.read_view(checkout, limits).await?;
        }
        Ok(outcome)
    }

    /// Take back the last revert or update, or the last undo, by a swap of the saved
    /// state and the state of the checkout.
    ///
    /// For each saved path, the swap saves what is on disk and writes what was saved.
    /// It swaps the tracked rows and the version of the checkout too. A dry run says
    /// which of undo or redo is available and which paths it changes, and changes
    /// nothing.
    /// # Arguments
    /// * `checkout` - The admitted checkout.
    /// * `request` - The expected view, the direction and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// Each saved path with its action, the new version when it moved, and the checkout
    /// after the swap.
    /// # Errors
    /// Refuses an unfinished earlier command, a changed checkout, and nothing to undo
    /// or redo. Refuses a path that holds bytes in no version, an entry that is not a
    /// regular file where a file goes, and a file larger than the room that
    /// `undo_payload` gives at its path. A path that holds bytes of neither state
    /// during the writes stops the swap, and so do failed system calls and SQL.
    pub async fn undo_checkout(
        &mut self,
        checkout: &str,
        request: UndoRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<UndoOutcome, StorageError> {
        // A retry after a stored plan gives that plan, which the open has finished.
        if let Some(done) = planned(request.planned) {
            return Ok(done);
        }
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let largest = limits.content.max_stored_bytes;
        let width = limits.parser.input_bytes;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            ensure(&before == request.expected, "undo checkout changed")?;
            let keys = tx.undo_keys(checkout, width, &mut work).await?;
            let rows = tx.undo_rows(checkout, tracking, &mut work).await?;
            // `--compartment` takes the saved state back only when it changes that part
            // alone (point k of the compartment addressing amendment). The saved state has
            // one direction, so it cannot be taken back in part.
            let scope = tx.read_scope(request.direction.name(), request.compartment, &mut work).await?;
            if let Some(keys) = &keys && scope != ReadScope::Every {
                let parts = tx.saved_parts(checkout, keys, tracking, width, &mut work).await?;
                tx.refuse_other_parts(request.direction, &keys.command, &scope, parts, &mut work).await?;
            }
            if request.dry_run {
                // Fossil's dry run names whichever of undo or redo is available.
                let available = keys.as_ref().map(|keys| if keys.available == 2 { UndoDirection::Redo } else { UndoDirection::Undo });
                let changes = rows.iter().map(|(path, exists, _)| UndoLine { path: path.clone(), action: if *exists { UndoAction::Swap } else { UndoAction::Delete } }).collect();
                let command = keys.map(|keys| keys.command).unwrap_or_default();
                return Ok(Err(UndoOutcome { available, command, changes, moved: None, view: before }));
            }
            let keys = match keys {
                Some(keys) if keys.available == request.direction.available() => keys,
                _ => return Err(StorageError::state(format!("nothing to {}", request.direction.name()))),
            };
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let line = Line::read(&mut tx, &self.principal, checkout, limits, &mut work, &mut parse).await?;
            let current = line.version(&mut tx, &self.principal, line.current, limits, &mut work, &mut parse).await?;
            tx.validate_recorded_tracking(checkout, &current, line.walk.generation, line.walk.pending, limits, &mut work).await?;
            let index = line.versions.iter().position(|version| version.rid == keys.version).ok_or(StorageError::state("the saved undo state names a version that is not a check-in of the history"))?;
            let target = line.version(&mut tx, &self.principal, index, limits, &mut work, &mut parse).await?;
            let moved = target.hash != current.hash;
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let began = began.as_real().copied().and_then(super::signature::receipt_second).ok_or(StorageError::state("recording clock invalid"))?;
            let redo_of_revert = request.direction == UndoDirection::Redo && keys.command.starts_with("revert");
            // The state that the swap writes at each path is the saved one.
            let mut afters = Vec::with_capacity(rows.len());
            for (path, exists, mode) in &rows {
                capture::checked_path(path, tracking)?;
                afters.push(if *exists {
                    let bytes = tx.saved_content(checkout, path, &mut work).await?;
                    regular(&bytes, *mode, &mut work)?
                } else {
                    State::Absent
                });
            }
            let root = tx.open_tracking_root(checkout, &before.registered_root, &mut work).await?;
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&std::path::Path> = protected.iter().map(|p| p.as_path()).collect();
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // The files that the swap removes, so that a directory that holds only them
            // gives way to a file.
            let mut gone = BTreeSet::new();
            for ((path, _, _), after) in rows.iter().zip(&afters) {
                if *after == State::Absent && matches!(pass.locate(path)?, OnDisk::Leaf { kind: LeafKind::File, .. }) {
                    gone.insert(path.clone());
                }
            }
            let mut steps = Vec::new();
            let mut hints = Hints::new();
            let mut changes = Vec::new();
            for ((path, _, _), after) in rows.iter().zip(afters) {
                let in_the_way = |at: &str, kind: LeafKind| StorageError::state(format!("{at:?} is {}, where {} writes {path:?}; move it aside, then run {} again; nothing was changed", kind.noun(), request.direction.name(), request.direction.name()));
                let mut bytes = None;
                let before_state = match pass.locate(path)? {
                    OnDisk::Absent => State::Absent,
                    OnDisk::Blocked { at, kind } if kind == LeafKind::File && gone.contains(&at) => State::Absent,
                    OnDisk::Blocked { .. } if after == State::Absent => State::Absent,
                    OnDisk::Blocked { at, kind } => return Err(in_the_way(&at, kind)),
                    OnDisk::Leaf { kind: LeafKind::File, .. } => {
                        let parent = pass.parent_for_write(path, false)?.map_err(|at| StorageError::state(format!("the directory {at:?} changed during the command; nothing was changed; run the command again")))?;
                        let payload = undo_payload(largest, checkout, path);
                        let Ok((read, seen)) = pass.read_leaf(&parent, path, payload)? else {
                            return Err(StorageError::state(format!("{path:?} is larger than the {payload} bytes that {} can save at this path; move it aside, then run {} again; nothing was changed", request.direction.name(), request.direction.name())));
                        };
                        let hash = native_name(&read, &mut work)?;
                        let mode = seen.executable();
                        hints.insert(path.clone(), (seen, hash.clone()));
                        bytes = Some(read);
                        State::Regular(hash, mode)
                    }
                    OnDisk::Leaf { kind: LeafKind::Directory, .. } if after != State::Absent => {
                        let prefix = format!("{path}/");
                        let below: BTreeSet<String> = gone.iter().filter(|p| p.starts_with(&prefix)).cloned().collect();
                        if below.is_empty() || !pass.holds_only(path, &below, tracking.components)? {
                            return Err(in_the_way(path, LeafKind::Directory));
                        }
                        State::Directory
                    }
                    OnDisk::Leaf { kind, .. } => return Err(in_the_way(path, kind)),
                };
                changes.push(UndoLine {
                    path: path.clone(),
                    action: match (&after, &before_state) {
                        (State::Absent, _) => UndoAction::Delete,
                        (_, State::Regular(..)) => UndoAction::Swap,
                        _ => UndoAction::New,
                    },
                });
                if before_state == after {
                    continue;
                }
                // The row takes the state that the swap replaces, now. Only when the
                // swap writes bytes that the repository lacks does the row keep them
                // until they are on disk; the finish of the swap then fills it. Those
                // bytes and the replaced ones cannot both be missing from the repository.
                let id = || vec![Value::Text(checkout.into()), Value::Text(path.clone())];
                let pending = match &after {
                    State::Regular(written, _) => tx.repository_size(written, &mut work).await?.is_none(),
                    State::Absent | State::Directory => false,
                };
                // Bytes that are in no version, such as an edit or an untracked file made
                // after the command, would live only in the saved row, which the next
                // command clears. So the swap refuses them. Only a redo of a revert drops
                // edits again, as the revert did, and saves them for undo.
                if let State::Regular(hash, _) = &before_state
                    && tx.repository_size(hash, &mut work).await?.is_none()
                    && (pending || !redo_of_revert)
                {
                    return Err(StorageError::state(format!("{path:?} holds bytes that are in no version, such as an edit made after the command that {name} takes back; move it aside, then run {name} again; nothing was changed", name = request.direction.name())));
                }
                let content = match &before_state {
                    State::Regular(..) if pending => None,
                    State::Regular(..) => Some(Value::Blob(bytes.take().unwrap_or_default())),
                    State::Absent | State::Directory if pending => None,
                    State::Absent | State::Directory => Some(Value::Null),
                };
                let (exists, mode) = match &before_state {
                    State::Regular(_, mode) => (1, *mode),
                    State::Absent | State::Directory => (0, 0),
                };
                let mut args = id();
                args.extend([Value::Integer(exists), Value::Integer(mode)]);
                match content {
                    Some(content) => {
                        // The swap saves the working bytes for the other direction, and
                        // must not save bytes that `gos v purge` removed.
                        if let Value::Blob(bytes) = &content {
                            tx.refuse_purged_bytes(request.direction.name(), path, bytes).await?;
                        }
                        args.push(content);
                        tx.recording_execute("UPDATE g_file_undo SET existsflag=?3,isExe=?4,content=?5 WHERE checkout_id=?1 AND pathname=?2", args, &mut work).await?;
                    }
                    None => {
                        tx.recording_execute("UPDATE g_file_undo SET existsflag=?3,isExe=?4 WHERE checkout_id=?1 AND pathname=?2", args, &mut work).await?;
                    }
                }
                steps.push(Step { path: path.clone(), before: before_state, after });
            }
            pass.finish()?;
            let id = || vec![Value::Text(checkout.into())];
            // The swap stores a new stamp, so no row may keep a racy time.
            tx.forget_racy_times(checkout, &mut work).await?;
            // Fossil's undo_all swaps vfile and undo_vfile. The rows of the checkout go
            // to the saved table with negative IDs first, since the saved table has no key.
            match &scope {
                ReadScope::Every => {
                    for sql in [
                        "UPDATE g_file_undo SET redoflag=NOT redoflag WHERE checkout_id=?1",
                        "INSERT INTO g_undo_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT v.checkout_id,-v.id,v.vid,v.chnged,v.deleted,v.isexe,v.islink,v.rid,v.mrid,v.mtime,v.pathname,v.origname,v.mhash,v.inode,v.ctime,v.compartment FROM g_vfile v WHERE v.checkout_id=?1",
                        "DELETE FROM g_vfile WHERE checkout_id=?1",
                        "INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment FROM g_undo_vfile WHERE checkout_id=?1 AND id>0",
                        "DELETE FROM g_undo_vfile WHERE checkout_id=?1 AND id>0",
                        "UPDATE g_undo_vfile SET id=-id WHERE checkout_id=?1",
                    ] {
                        tx.recording_execute(sql, id(), &mut work).await?;
                    }
                }
                part => tx.swap_part(checkout, part, &mut work).await?,
            }
            // Each compartment that the saved state shows at another C goes back to it, and
            // the saved state takes the C that the working copy shows now.
            tx.swap_shown_heads(checkout, width, &mut work).await?;
            tx.set_undo_keys(checkout, 3 - keys.available, current.rid, &mut work).await?;
            if moved {
                tx.set_checkout_version(checkout, &target, width, &mut work).await?;
            }
            let (generation, pending) = counters(&before)?;
            let (generation, pending) = if steps.is_empty() && !moved {
                (generation, tx.advance_pending(checkout, &before, &mut work).await?)
            } else {
                let operation = format!("{}:{}", request.direction.name(), generation + 1);
                write_journal(&mut tx, checkout, &before.head, &target.hash, &steps, &operation, (generation, pending), &mut work).await?;
                tx.store_racy_stamp(checkout, began, &mut work).await?;
                (generation + 1, pending + 1)
            };
            tx.validate_recorded_tracking(checkout, &target, generation, pending, limits, &mut work).await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let moved = if moved { Some(stamp(&mut tx, &target, &mut work).await?) } else { None };
            let journal = generation != i64::try_from(before.generation).map_err(super::update::because("undo generation"))?;
            let view = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            Ok(Ok((UndoOutcome { available: Some(request.direction), command: keys.command, changes, moved, view }, journal, hints)))
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        let (mut outcome, journal, hints) = match result? {
            Err(outcome) => return Ok(outcome),
            Ok(planned) => planned,
        };
        *request
            .planned
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(outcome.clone());
        if journal {
            super::tracking::capture::write::hook("planned", "")?;
            self.finish_journal(checkout, Some(&hints), limits, tracking)
                .await?;
            outcome.view = self.read_view(checkout, limits).await?;
        }
        Ok(outcome)
    }
}

/// Give the outcome of a stored plan, if any, even after a poisoned lock.
/// # Arguments
/// * `slot` - The outcome of the stored plan.
/// # Returns
/// A copy of the outcome.
fn planned<T: Clone>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Give the generation and the pending version of a view as SQL integers.
/// # Arguments
/// * `view` - The view.
/// # Returns
/// The two counters.
/// # Errors
/// Refuses a counter beyond the range of SQL.
fn counters(view: &CheckoutView) -> Result<(i64, i64), StorageError> {
    Ok((
        i64::try_from(view.generation).map_err(super::update::because("undo generation"))?,
        i64::try_from(view.pending_version)
            .map_err(super::update::because("undo pending version"))?,
    ))
}

impl LocalOwnerRepository {
    /// Say whether a working copy holds a saved state of `undo` or `redo`.
    ///
    /// A commit clears that state, as Fossil's does. The snapshot of `gos v change bind
    /// --head` runs at each `git commit`, so it reads this first and records no check-in
    /// while the state is saved.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// Whether the key `undo_available` of the working copy exists.
    /// # Errors
    /// Gives each refusal of the admission and each SQL failure.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, StorageError};
    /// async fn saved(owner: &mut LocalOwnerRepository, limits: AdmissionLimits)
    ///     -> Result<bool, StorageError> {
    ///     owner.undo_saved("work", limits).await
    /// }
    /// ```
    pub async fn undo_saved(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
    ) -> Result<bool, StorageError> {
        let mut budget = Budget::new(limits.content)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            let rows = tx
                .query_bound(
                    "SELECT 1 FROM g_vvar WHERE checkout_id=?1 AND name='undo_available'",
                    vec![Value::Text(checkout.into())],
                )
                .await?;
            Ok(!rows.is_empty())
        }
        .await;
        let result = tx.record(result);
        tx.rollback().await?;
        result
    }
}

impl WriteTransaction<'_> {
    /// Clear the saved state of undo and redo, as Fossil's `undo_reset` does.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn reset_undo(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        for sql in [
            "DELETE FROM g_file_undo WHERE checkout_id=?1",
            "DELETE FROM g_undo_vfile WHERE checkout_id=?1",
            "DELETE FROM g_vvar WHERE checkout_id=?1 AND name IN('undo_available','undo_checkout','undo_cmdline','undo_compartments')",
        ] {
            self.recording_execute(sql, vec![Value::Text(checkout.into())], work)
                .await?;
        }
        Ok(())
    }

    /// Begin a new saved state, as Fossil's `undo_begin` does.
    ///
    /// It clears the old state, sets the time 0 on each racy record of `g_vfile` through
    /// `forget_racy_times`, saves the tracked rows and sets the keys. So no saved row
    /// keeps a time that a later stamp would trust.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `version` - The RID of the version that the checkout is at.
    /// * `command` - The command line.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn begin_undo(
        &mut self,
        checkout: &str,
        version: i64,
        command: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        self.reset_undo(checkout, work).await?;
        // The saved rows keep no racy time, since a later stamp would trust them.
        self.forget_racy_times(checkout, work).await?;
        self.recording_execute(SAVE_ROWS, vec![Value::Text(checkout.into())], work)
            .await?;
        self.recording_execute(
            "INSERT INTO g_vvar(checkout_id,name,value) VALUES(?1,'undo_cmdline',?2)",
            vec![Value::Text(checkout.into()), Value::Text(command.into())],
            work,
        )
        .await?;
        for name in [AVAILABLE, VERSION] {
            self.recording_execute(
                "INSERT INTO g_vvar(checkout_id,name,value) VALUES(?1,?2,0)",
                vec![Value::Text(checkout.into()), Value::Text(name.into())],
                work,
            )
            .await?;
        }
        self.set_undo_keys(checkout, 1, version, work).await
    }

    /// Set which of undo or redo is available, and the version to swap to.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `available` - 1 for undo, 2 for redo.
    /// * `version` - The RID of the version to swap to.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses missing keys and SQL failures.
    async fn set_undo_keys(
        &mut self,
        checkout: &str,
        available: i64,
        version: i64,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        for (name, value) in [(AVAILABLE, available), (VERSION, version)] {
            let count = self
                .recording_execute(
                    "UPDATE g_vvar SET value=?3 WHERE checkout_id=?1 AND name=?2",
                    vec![
                        Value::Text(checkout.into()),
                        Value::Text(name.into()),
                        Value::Integer(value),
                    ],
                    work,
                )
                .await?;
            ensure(count == 1, "undo keys missing")?;
        }
        Ok(())
    }

    /// Save the state of one path before a command changes it.
    /// # Arguments
    /// * `command` - The name of the command, for the refusal of purged bytes.
    /// * `checkout` - The checkout.
    /// * `path` - The path.
    /// * `file` - The bytes and executable flag of the file, or `None` when no file is
    ///   at the path.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses bytes that `gos v purge` removed, and SQL failures.
    pub(super) async fn save_undo_row(
        &mut self,
        command: &str,
        checkout: &str,
        path: &str,
        file: Option<(Vec<u8>, i64)>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        // An update saves bytes of the SQLite file, which never hold purged bytes; the
        // check keeps the one rule of the saved rows for each writer.
        if let Some((bytes, _)) = &file {
            self.refuse_purged_bytes(command, path, bytes).await?;
        }
        let (exists, mode, content) = match file {
            Some((bytes, mode)) => (1, mode, Value::Blob(bytes)),
            None => (0, 0, Value::Null),
        };
        self.recording_execute(
            "INSERT INTO g_file_undo(checkout_id,pathname,redoflag,existsflag,isExe,isLink,content) VALUES(?1,?2,0,?3,?4,0,?5)",
            vec![
                Value::Text(checkout.into()),
                Value::Text(path.into()),
                Value::Integer(exists),
                Value::Integer(mode),
                content,
            ],
            work,
        )
        .await?;
        Ok(())
    }

    /// Save the state that an update replaces, so that undo can take the update back.
    ///
    /// The paths that the update changes hold files of the current version, or
    /// nothing, so the saved bytes come from the repository. When one such file, or
    /// one file that the update writes, is larger than the room that `undo_payload`
    /// gives at its path, the update goes on without undo. Undo would have to save the
    /// written file before it brings the old one back, and it refuses a file that
    /// large.
    /// # Arguments
    /// * `principal` - The owner, for the reads of content.
    /// * `checkout` - The checkout.
    /// * `version` - The RID of the version that the checkout is at.
    /// * `command` - The command line.
    /// * `saves` - Each path that the update changes, with its state before and after.
    /// * `heads` - Each compartment that the update takes to its tip, with the C that
    ///   the working copy shows before, or `None`.
    /// * `largest` - The most bytes of one row, of which `undo_payload` gives the
    ///   part left for a file.
    /// * `work` - The operation ledger.
    /// # Returns
    /// What the update says about undo.
    /// # Errors
    /// Refuses SQL failures.
    #[allow(
        clippy::too_many_arguments,
        reason = "the saved state needs the owner, the checkout, the version, the command and the paths"
    )]
    pub(super) async fn save_update_undo(
        &mut self,
        principal: &crate::storage::policy::Principal,
        checkout: &str,
        version: i64,
        command: &str,
        saves: &[(&str, &State, &State)],
        heads: &[(String, Option<String>)],
        largest: u64,
        work: &mut Budget,
    ) -> Result<UndoNote, StorageError> {
        for (path, before, after) in saves {
            for state in [before, after] {
                if let State::Regular(hash, _) = state
                    && self
                        .repository_size(hash, work)
                        .await?
                        .is_none_or(|size| size > undo_payload(largest, checkout, path))
                {
                    self.reset_undo(checkout, work).await?;
                    return Ok(UndoNote::TooLarge((*path).to_owned()));
                }
            }
        }
        self.begin_undo(checkout, version, command, work).await?;
        if !heads.is_empty() {
            self.recording_execute(
                "INSERT INTO g_vvar(checkout_id,name,value) VALUES(?1,?2,?3)",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(SHOWN.into()),
                    Value::Text(encode_heads(heads)),
                ],
                work,
            )
            .await?;
        }
        for (path, state, _) in saves {
            let file = match state {
                State::Regular(hash, mode) => Some((
                    self.read_recording_content_budget(principal, hash, work)
                        .await?,
                    *mode,
                )),
                State::Absent | State::Directory => None,
            };
            self.save_undo_row("update", checkout, path, file, work)
                .await?;
        }
        Ok(UndoNote::Saved)
    }

    /// Give the size of an artifact that the repository holds in full or as a delta.
    /// # Arguments
    /// * `hash` - The native name.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The size, or `None` when the repository lacks the bytes.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn repository_size(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<Option<u64>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT size FROM blob WHERE uuid=?1 AND size>=0",
            vec![Value::Text(hash.into())],
            1,
            64,
            work,
        )
        .await?;
        let Some(row) = at_most_one(&rows, "repository size")? else {
            return Ok(None);
        };
        let [size] = columns(row, "repository size")?;
        Ok(Some(
            u64::try_from(integer_value(size, "repository size")?)
                .map_err(super::update::because("repository size"))?,
        ))
    }

    /// Give the bytes that a journal writes at a path, from the repository when the
    /// repository holds them, and otherwise from the saved row of the path.
    /// # Arguments
    /// * `principal` - The owner, for the reads of content.
    /// * `checkout` - The checkout.
    /// * `path` - The path.
    /// * `hash` - The native name of the bytes.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The bytes.
    /// # Errors
    /// Refuses saved bytes of another name, a missing row and SQL failures.
    pub(super) async fn step_content(
        &mut self,
        principal: &crate::storage::policy::Principal,
        checkout: &str,
        path: &str,
        hash: &str,
        work: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        if self.repository_size(hash, work).await?.is_some() {
            return self
                .read_recording_content_budget(principal, hash, work)
                .await;
        }
        let bytes = self.saved_content(checkout, path, work).await?;
        ensure(
            native_name(&bytes, work)? == hash,
            "the saved bytes of a path differ from the bytes that the journal writes",
        )?;
        Ok(bytes)
    }

    /// Read the saved bytes of a path.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `path` - The path.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The bytes.
    /// # Errors
    /// Refuses a missing row or bytes, and SQL failures.
    async fn saved_content(
        &mut self,
        checkout: &str,
        path: &str,
        work: &mut Budget,
    ) -> Result<Vec<u8>, StorageError> {
        const SAVED: &str = "saved undo bytes missing";
        let args = vec![Value::Text(checkout.into()), Value::Text(path.into())];
        work.charge_decoded(path.len().saturating_add(128))?;
        let rows = self
            .query_bound(
                "SELECT content FROM g_file_undo WHERE checkout_id=?1 AND pathname=?2 AND typeof(content)='blob'",
                args,
            )
            .await?;
        let [content] = columns(exactly_one(&rows, SAVED)?, SAVED)?;
        let bytes = super::update::blob_value(content, SAVED)?;
        work.charge_decoded(bytes.len())?;
        Ok(bytes)
    }

    /// Give each saved path, whether a file was there, and its executable flag.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `tracking` - The path ceilings.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The rows in path order.
    /// # Errors
    /// Refuses malformed rows and SQL failures.
    async fn undo_rows(
        &mut self,
        checkout: &str,
        tracking: TrackingLimits,
        work: &mut Budget,
    ) -> Result<Vec<(String, bool, i64)>, StorageError> {
        const ROW: &str = "malformed saved undo row";
        let rows = bounded_rows(
            self,
            "SELECT CAST(pathname AS BLOB),existsflag,isExe FROM g_file_undo WHERE checkout_id=?1 ORDER BY pathname",
            vec![Value::Text(checkout.into())],
            tracking.paths.max(1),
            tracking.path_bytes.saturating_add(128),
            work,
        )
        .await?;
        rows.iter()
            .map(|row| {
                let [path, exists, mode] = columns(row, ROW)?;
                Ok((
                    text_value(path, ROW)?,
                    integer_value(exists, ROW)? == 1,
                    integer_value(mode, ROW)?,
                ))
            })
            .collect()
    }

    /// Read the undo keys of a checkout.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The keys, or `None` when no state is saved.
    /// # Errors
    /// Refuses malformed keys and SQL failures.
    pub(super) async fn undo_keys(
        &mut self,
        checkout: &str,
        width: usize,
        work: &mut Budget,
    ) -> Result<Option<Keys>, StorageError> {
        const KEYS: &str = "malformed undo keys";
        let rows = bounded_rows(
            self,
            "SELECT value FROM g_vvar WHERE checkout_id=?1 AND name IN('undo_available','undo_checkout','undo_cmdline') ORDER BY name",
            vec![Value::Text(checkout.into())],
            3,
            width,
            work,
        )
        .await?;
        match rows.as_slice() {
            [] => Ok(None),
            [available, version, command] => {
                let number = |row: &[Value]| -> Result<i64, StorageError> {
                    let [value] = columns(row, KEYS)?;
                    text_value(value, KEYS)?
                        .parse()
                        .map_err(super::update::because(KEYS))
                };
                let [command] = columns(command, KEYS)?;
                Ok(Some(Keys {
                    available: number(available)?,
                    version: number(version)?,
                    command: text_value(command, KEYS)?,
                }))
            }
            _ => Err(StorageError::state(KEYS)),
        }
    }

    /// Finish a swap, so that each saved row holds the state that the swap replaced.
    ///
    /// Each saved row that held the bytes that the swap wrote takes the bytes that the
    /// swap replaced, from the repository, or nothing when no file was there.
    /// # Arguments
    /// * `principal` - The owner, for the reads of content.
    /// * `checkout` - The checkout.
    /// * `steps` - The journal rows of the swap.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn finish_swap(
        &mut self,
        principal: &crate::storage::policy::Principal,
        checkout: &str,
        steps: &[Step],
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        for step in steps {
            // Only a row that held the written bytes still holds them; each other row
            // took the replaced bytes in the plan.
            let State::Regular(written, _) = &step.after else {
                continue;
            };
            if self.repository_size(written, work).await?.is_some() {
                continue;
            }
            let content = match &step.before {
                State::Regular(hash, _) => Value::Blob(
                    self.read_recording_content_budget(principal, hash, work)
                        .await?,
                ),
                State::Absent | State::Directory => Value::Null,
            };
            self.recording_execute(
                "UPDATE g_file_undo SET content=?3 WHERE checkout_id=?1 AND pathname=?2",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(step.path.clone()),
                    content,
                ],
                work,
            )
            .await?;
        }
        Ok(())
    }

    /// Add 1 to the pending version of a command that writes no file, as `rm` does.
    /// Before the first check-in, a checkout that tracks nothing has version 0.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `before` - The checkout before the command.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The new pending version.
    /// # Errors
    /// Refuses a checkout that changed and SQL failures.
    async fn advance_pending(
        &mut self,
        checkout: &str,
        before: &CheckoutView,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        let (generation, pending) = counters(before)?;
        let empty = bounded_rows(
            self,
            "SELECT NOT EXISTS(SELECT 1 FROM g_vfile WHERE checkout_id=?1)",
            vec![Value::Text(checkout.into())],
            1,
            64,
            work,
        )
        .await?
            == vec![vec![Value::Integer(1)]];
        let next = if generation == 0 && empty {
            0
        } else {
            (pending + 1).max(1)
        };
        let count = self
            .recording_execute(
                "UPDATE g_checkout SET pending_version=?1 WHERE checkout_id=?2 AND generation=?3 AND pending_version=?4 AND availability='ready'",
                vec![
                    Value::Integer(next),
                    Value::Text(checkout.into()),
                    Value::Integer(generation),
                    Value::Integer(pending),
                ],
                work,
            )
            .await?;
        ensure(count == 1, "undo checkout changed")?;
        Ok(next)
    }

    /// Check the saved state of undo against its keys, with no read of saved bytes.
    ///
    /// With no keys, no row is saved. With the three keys, `undo_available` is 1 or 2,
    /// `undo_checkout` names a check-in, and each saved row has the shape that undo
    /// writes. The rows of `g_undo_vfile` name that check-in. Undo checks them against
    /// its manifest before it swaps them in.
    /// # Arguments
    /// * `checkout` - The sole checkout.
    /// * `width` - The ceiling of one value.
    /// * `budget` - The operation ledger.
    /// # Returns
    /// Success when the saved state matches its keys.
    /// # Errors
    /// Refuses another shape and SQL failures.
    pub(super) async fn check_undo_state(
        &mut self,
        checkout: &str,
        width: usize,
        budget: &mut Budget,
    ) -> Result<(), StorageError> {
        const STATE: &str = "the saved undo state does not match the checkout";
        let keys = bounded_rows(
            self,
            "SELECT name,value FROM g_vvar WHERE checkout_id=?1 AND name IN('undo_available','undo_checkout','undo_cmdline','undo_compartments') ORDER BY name",
            vec![Value::Text(checkout.into())],
            4,
            width,
            budget,
        )
        .await?;
        let names: Vec<&Value> = keys.iter().filter_map(|row| row.first()).collect();
        let named = |list: &[&str]| {
            names.len() == list.len()
                && names
                    .iter()
                    .zip(list)
                    .all(|(name, key)| matches!(name, Value::Text(name) if name == key))
        };
        ensure(
            names.is_empty()
                || named(&[AVAILABLE, VERSION, COMMAND])
                || named(&[AVAILABLE, VERSION, COMMAND, SHOWN]),
            STATE,
        )?;
        let values: Vec<&Value> = keys.iter().filter_map(|row| row.get(1)).collect();
        let mut heads = Vec::new();
        let (bad, args) = match values.as_slice() {
            [] => (
                "SELECT EXISTS(SELECT 1 FROM g_file_undo WHERE checkout_id=?1) OR EXISTS(SELECT 1 FROM g_undo_vfile WHERE checkout_id=?1)",
                vec![Value::Text(checkout.into())],
            ),
            [
                Value::Text(available),
                Value::Text(version),
                Value::Text(_),
                rest @ ..,
            ] if (available == "1" || available == "2")
                && version
                    .parse::<i64>()
                    .is_ok_and(|rid| rid > 0 && rid.to_string() == *version) =>
            {
                // The names above allow at most one more value, the key of the
                // compartments.
                heads = match rest.first() {
                    None => Vec::new(),
                    Some(token) => decode_heads(&text_value(token, STATE)?)
                        .ok_or(StorageError::state(STATE))?,
                };
                // A saved row of a compartment that the saved state shows at another C
                // names that C, which the checks below prove. Each other saved row of a
                // compartment names the C that the working copy shows.
                let named = format!(
                    "[{}]",
                    heads
                        .iter()
                        .map(|(id, _)| format!("\"{id}\""))
                        .collect::<Vec<_>>()
                        .join(",")
                );
                (
                    "SELECT EXISTS(SELECT 1 FROM g_file_undo WHERE checkout_id=?1 AND (typeof(pathname)<>'text' OR typeof(redoflag)<>'integer' OR redoflag<>(SELECT CAST(value AS INTEGER)-1 FROM g_vvar WHERE checkout_id=?1 AND name='undo_available') OR typeof(existsflag)<>'integer' OR existsflag NOT IN(0,1) OR typeof(isExe)<>'integer' OR isExe NOT IN(0,1) OR typeof(isLink)<>'integer' OR isLink<>0 OR typeof(content) NOT IN('null','blob') OR (existsflag=1 AND typeof(content)<>'blob'))) OR EXISTS(SELECT 1 FROM g_undo_vfile WHERE checkout_id=?1 AND (typeof(id)<>'integer' OR id<=0 OR typeof(vid)<>'integer' OR (compartment IS NULL AND vid<>(SELECT CAST(value AS INTEGER) FROM g_vvar WHERE checkout_id=?1 AND name='undo_checkout')) OR (compartment IS NOT NULL AND compartment NOT IN(SELECT value FROM json_each(?2)) AND vid<>coalesce((SELECT b.rid FROM g_checkout_compartment c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=?1 AND c.compartment_id=g_undo_vfile.compartment),0)) OR typeof(chnged)<>'integer' OR chnged<>0 OR typeof(deleted)<>'integer' OR deleted NOT IN(0,1) OR typeof(isexe)<>'integer' OR isexe NOT IN(0,1) OR typeof(islink)<>'integer' OR islink<>0 OR typeof(rid)<>'integer' OR rid<0 OR typeof(mrid)<>'integer' OR mrid<>rid OR typeof(mtime)<>'integer' OR typeof(pathname)<>'text' OR origname IS NOT NULL OR mhash IS NOT NULL OR typeof(inode) NOT IN('integer','null') OR typeof(ctime) NOT IN('integer','null') OR (inode IS NULL)<>(ctime IS NULL))) OR NOT EXISTS(SELECT 1 FROM event WHERE type='ci' AND objid=(SELECT CAST(value AS INTEGER) FROM g_vvar WHERE checkout_id=?1 AND name='undo_checkout'))",
                    vec![Value::Text(checkout.into()), Value::Text(named)],
                )
            }
            _ => return Err(StorageError::state(STATE)),
        };
        let found = bounded_rows(self, bad, args, 1, 64, budget).await?;
        ensure(found == vec![vec![Value::Integer(0)]], STATE)?;
        for (id, hash) in &heads {
            ensure(self.native_compartment(id, budget).await?, STATE)?;
            let rid = match hash {
                None => 0,
                Some(hash) => {
                    let rid = bounded_scalar(
                        self,
                        "SELECT coalesce((SELECT b.rid FROM blob b JOIN private p ON p.rid=b.rid WHERE b.uuid=?1 AND EXISTS(SELECT 1 FROM tagxref x WHERE x.rid=b.rid AND x.tagid=8 AND x.tagtype>0 AND (x.value=?2 OR substr(x.value,1,length(?2)+1)=?2||'/'))),0)",
                        vec![
                            Value::Text(hash.clone()),
                            Value::Text(super::compartment_branch::branch_name(id)),
                        ],
                        budget,
                    )
                    .await?;
                    ensure(rid > 0, STATE)?;
                    rid
                }
            };
            let other = bounded_scalar(
                self,
                "SELECT EXISTS(SELECT 1 FROM g_undo_vfile WHERE checkout_id=?1 AND compartment=?2 AND vid<>?3)",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(id.clone()),
                    Value::Integer(rid),
                ],
                budget,
            )
            .await?;
            ensure(other == 0, STATE)?;
        }
        Ok(())
    }

    /// Give each part where a saved state differs from the working copy.
    ///
    /// These parts are:
    /// - the part of each saved working file
    /// - the part of each saved row that no tracked row equals
    /// - the part of each tracked row whose path a saved row of another part holds
    /// - each compartment that the saved state shows at another C
    /// - the code, when the saved state is at another version.
    ///
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `keys` - The keys of the saved state.
    /// * `tracking` - The path ceilings.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The registry ID of each compartment, and `None` for the code.
    /// # Errors
    /// Refuses a malformed key and SQL failures.
    async fn saved_parts(
        &mut self,
        checkout: &str,
        keys: &Keys,
        tracking: TrackingLimits,
        width: usize,
        work: &mut Budget,
    ) -> Result<BTreeSet<Option<String>>, StorageError> {
        const PART: &str = "saved part shape";
        // The parts come from the saved state: each saved working file, each saved row
        // that no tracked row equals, each saved C and the saved version. A row that a
        // later add made in another part is no part of it, and the swap of one part keeps
        // it. A row equals its saved row when it names the same version, with the same
        // flags, in the same part; its time and identity may differ. A path that moved to
        // another part counts in both parts, since the swap of one part would give it two
        // rows.
        const SQL: &str = "SELECT DISTINCT CAST(coalesce(part,'') AS BLOB) FROM (\
             SELECT u.compartment AS part FROM g_file_undo f JOIN g_undo_vfile u ON u.checkout_id=f.checkout_id AND u.pathname=f.pathname WHERE f.checkout_id=?1 \
             UNION ALL SELECT v.compartment FROM g_file_undo f JOIN g_vfile v ON v.checkout_id=f.checkout_id AND v.pathname=f.pathname WHERE f.checkout_id=?1 \
             UNION ALL SELECT NULL FROM g_file_undo f WHERE f.checkout_id=?1 AND NOT EXISTS(SELECT 1 FROM g_undo_vfile u WHERE u.checkout_id=f.checkout_id AND u.pathname=f.pathname) AND NOT EXISTS(SELECT 1 FROM g_vfile v WHERE v.checkout_id=f.checkout_id AND v.pathname=f.pathname) \
             UNION ALL SELECT r.compartment FROM g_undo_vfile r WHERE r.checkout_id=?1 AND NOT EXISTS(SELECT 1 FROM g_vfile o WHERE o.checkout_id=r.checkout_id AND o.pathname=r.pathname AND o.rid=r.rid AND o.deleted=r.deleted AND o.isexe=r.isexe AND o.vid=r.vid AND o.compartment IS r.compartment) \
             UNION ALL SELECT o.compartment FROM g_undo_vfile r JOIN g_vfile o ON o.checkout_id=r.checkout_id AND o.pathname=r.pathname WHERE r.checkout_id=?1 AND o.compartment IS NOT r.compartment \
             UNION ALL SELECT NULL WHERE ?2<>(SELECT CAST(value AS INTEGER) FROM g_vvar WHERE checkout_id=?1 AND name='checkout'))";
        let rows = bounded_rows(
            self,
            SQL,
            vec![Value::Text(checkout.into()), Value::Integer(keys.version)],
            tracking.paths.max(1),
            width,
            work,
        )
        .await?;
        let mut parts = BTreeSet::new();
        for row in &rows {
            let [part] = columns(row, PART)?;
            let part = text_value(part, PART)?;
            parts.insert((!part.is_empty()).then_some(part));
        }
        let shown = bounded_rows(
            self,
            "SELECT value FROM g_vvar WHERE checkout_id=?1 AND name=?2",
            vec![Value::Text(checkout.into()), Value::Text(SHOWN.into())],
            1,
            width,
            work,
        )
        .await?;
        if let Some(row) = at_most_one(&shown, PART)? {
            let [value] = columns(row, PART)?;
            let heads = decode_heads(&text_value(value, PART)?).ok_or(StorageError::state(PART))?;
            parts.extend(heads.into_iter().map(|(id, _)| Some(id)));
        }
        Ok(parts)
    }

    /// Refuse to take back a saved state that changes a part that `--compartment` leaves
    /// out.
    /// # Arguments
    /// * `direction` - Undo or redo.
    /// * `command` - The command line that the saved state takes back.
    /// * `scope` - The part that `--compartment` names.
    /// * `parts` - Each part that the saved state changes.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the scope covers each part.
    /// # Errors
    /// Refuses each other saved state, and names its parts.
    async fn refuse_other_parts(
        &mut self,
        direction: UndoDirection,
        command: &str,
        scope: &ReadScope,
        parts: BTreeSet<Option<String>>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let outside: Vec<Option<String>> = parts
            .into_iter()
            .filter(|part| !scope.covers(part.as_deref()))
            .collect();
        if outside.is_empty() {
            return Ok(());
        }
        let mut names = Vec::with_capacity(outside.len());
        for part in &outside {
            names.push(match part {
                None => "main".to_owned(),
                Some(id) => self.compartment_name_of(id, work).await?,
            });
        }
        let part = match scope {
            ReadScope::Every | ReadScope::Code => "main",
            ReadScope::One { name, .. } => name.as_str(),
        };
        let name = direction.name();
        Err(StorageError::state(format!(
            "{name} --compartment {part} refuses: the saved state of gos v {command} differs from the working copy in {}, which --compartment {part} leaves out, and {name} takes a saved state back whole. Run gos v {name} without --compartment to take all of it back; nothing was changed",
            names.join(", ")
        )))
    }

    /// Give the name of a compartment, or its registry ID when the registry names none.
    /// # Arguments
    /// * `id` - The registry ID.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The name.
    /// # Errors
    /// Refuses SQL failures.
    async fn compartment_name_of(
        &mut self,
        id: &str,
        work: &mut Budget,
    ) -> Result<String, StorageError> {
        const NAME: &str = "compartment name shape";
        let rows = bounded_rows(
            self,
            "SELECT CAST(coalesce((SELECT name FROM g_compartment WHERE compartment_id=?1 AND name IS NOT NULL ORDER BY scope_key LIMIT 1),?1) AS BLOB)",
            vec![Value::Text(id.into())],
            1,
            4096,
            work,
        )
        .await?;
        let row = exactly_one(&rows, NAME)?;
        let [name] = columns(row, NAME)?;
        text_value(name, NAME)
    }

    /// Swap the tracked rows of one part with its saved rows, and keep the rows of each
    /// other part.
    ///
    /// The saved table then holds every row of the working copy before the swap, so a
    /// later undo or redo of the whole saved state takes the swap back exactly.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `part` - The code or one compartment.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses SQL failures.
    async fn swap_part(
        &mut self,
        checkout: &str,
        part: &ReadScope,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let owner = match part {
            ReadScope::One { id, .. } => Value::Text(id.clone()),
            ReadScope::Every | ReadScope::Code => Value::Null,
        };
        // The saved rows of the part take numbers after every tracked row, and the
        // numbers close up after the swap.
        let offset = bounded_scalar(
            self,
            "SELECT coalesce(max(id),0) FROM g_vfile WHERE checkout_id=?1",
            vec![Value::Text(checkout.into())],
            work,
        )
        .await?;
        for sql in [
            "UPDATE g_file_undo SET redoflag=NOT redoflag WHERE checkout_id=?1",
            "INSERT INTO g_undo_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT v.checkout_id,-v.id,v.vid,v.chnged,v.deleted,v.isexe,v.islink,v.rid,v.mrid,v.mtime,v.pathname,v.origname,v.mhash,v.inode,v.ctime,v.compartment FROM g_vfile v WHERE v.checkout_id=?1",
            "DELETE FROM g_vfile WHERE checkout_id=?1 AND compartment IS ?2",
            "INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT checkout_id,id+?3,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment FROM g_undo_vfile WHERE checkout_id=?1 AND id>0 AND compartment IS ?2",
            "DELETE FROM g_undo_vfile WHERE checkout_id=?1 AND id>0",
            "UPDATE g_undo_vfile SET id=-id WHERE checkout_id=?1",
        ] {
            self.recording_execute(
                sql,
                vec![
                    Value::Text(checkout.into()),
                    owner.clone(),
                    Value::Integer(offset),
                ],
                work,
            )
            .await?;
        }
        self.compact_tracking_ids(checkout).await
    }

    /// Swap the C that the working copy shows of each compartment that the saved state
    /// names, with the C that the saved state names.
    /// # Arguments
    /// * `checkout` - The checkout.
    /// * `width` - The ceiling of one value.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success. A saved state with no such compartment changes nothing.
    /// # Errors
    /// Refuses a malformed key and SQL failures.
    async fn swap_shown_heads(
        &mut self,
        checkout: &str,
        width: usize,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        const KEY: &str = "malformed undo key of the compartments";
        let rows = bounded_rows(
            self,
            "SELECT value FROM g_vvar WHERE checkout_id=?1 AND name=?2",
            vec![Value::Text(checkout.into()), Value::Text(SHOWN.into())],
            1,
            width,
            work,
        )
        .await?;
        let Some(row) = at_most_one(&rows, KEY)? else {
            return Ok(());
        };
        let [value] = columns(row, KEY)?;
        let saved = decode_heads(&text_value(value, KEY)?).ok_or(StorageError::state(KEY))?;
        let mut now = Vec::with_capacity(saved.len());
        for (id, hash) in saved {
            let shown = bounded_rows(
                self,
                "SELECT head FROM g_checkout_compartment WHERE checkout_id=?1 AND compartment_id=?2",
                vec![Value::Text(checkout.into()), Value::Text(id.clone())],
                1,
                width,
                work,
            )
            .await?;
            let shown = match at_most_one(&shown, KEY)? {
                Some(row) => {
                    let [head] = columns(row, KEY)?;
                    Some(text_value(head, KEY)?)
                }
                None => None,
            };
            match &hash {
                Some(hash) => {
                    self.recording_execute(
                        "INSERT INTO g_checkout_compartment(checkout_id,compartment_id,line_id,head,agentic) VALUES(?1,?2,NULL,?3,0) ON CONFLICT(checkout_id,compartment_id) DO UPDATE SET head=excluded.head",
                        vec![Value::Text(checkout.into()), Value::Text(id.clone()), Value::Text(hash.clone())],
                        work,
                    )
                    .await?;
                }
                None => {
                    self.recording_execute(
                        "DELETE FROM g_checkout_compartment WHERE checkout_id=?1 AND compartment_id=?2",
                        vec![Value::Text(checkout.into()), Value::Text(id.clone())],
                        work,
                    )
                    .await?;
                }
            }
            now.push((id, shown));
        }
        let count = self
            .recording_execute(
                "UPDATE g_vvar SET value=?3 WHERE checkout_id=?1 AND name=?2",
                vec![
                    Value::Text(checkout.into()),
                    Value::Text(SHOWN.into()),
                    Value::Text(encode_heads(&now)),
                ],
                work,
            )
            .await?;
        ensure(count == 1, KEY)
    }
}

/// Give the value of the key [`SHOWN`].
/// # Arguments
/// * `heads` - Each compartment, in the order of its ID, with the C that the saved state
///   shows, or `None`.
/// # Returns
/// The value.
fn encode_heads(heads: &[(String, Option<String>)]) -> String {
    heads
        .iter()
        .map(|(id, hash)| format!("{id}:{}", hash.as_deref().unwrap_or_default()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Read the value of the key [`SHOWN`], as [`encode_heads`] writes it.
/// # Arguments
/// * `value` - The value.
/// # Returns
/// Each compartment with its C, or `None` for any other value: an ID that is not 32
/// letters from `k` to `z`, a hash that is not 40 or 64 digits of lowercase hex, IDs out
/// of order or twice, and an empty list.
fn decode_heads(value: &str) -> Option<Vec<(String, Option<String>)>> {
    let mut heads: Vec<(String, Option<String>)> = Vec::new();
    for entry in value.split(' ') {
        let (id, hash) = entry.split_once(':')?;
        let id_ok = id.len() == 32 && id.bytes().all(|byte| (b'k'..=b'z').contains(&byte));
        let hash_ok = hash.is_empty()
            || ((hash.len() == 40 || hash.len() == 64)
                && hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        if !id_ok || !hash_ok || heads.last().is_some_and(|(last, _)| last.as_str() >= id) {
            return None;
        }
        heads.push((id.to_owned(), (!hash.is_empty()).then(|| hash.to_owned())));
    }
    Some(heads)
}

/// The margin of a saved row for its other columns and its record header.
const ROW_MARGIN: u64 = 1024;

/// Give the most bytes of a file that one row of `g_file_undo` can save at a path.
///
/// SQLite counts every column of a row against its length limit, so the row ceiling
/// less the path, the checkout ID and a margin is left for the file. Revert, undo,
/// redo and update all check a file against this one number.
/// # Arguments
/// * `largest` - The most bytes of one row.
/// * `checkout` - The checkout ID that the row holds.
/// * `path` - The path that the row holds.
/// # Returns
/// The most bytes of the file, or 0 when the path and the ID fill the row.
pub(super) fn undo_payload(largest: u64, checkout: &str, path: &str) -> u64 {
    let other = (checkout.len() as u64).saturating_add(path.len() as u64);
    largest.saturating_sub(ROW_MARGIN.saturating_add(other))
}

#[cfg(test)]
mod heads_tests {
    use super::*;

    /// The key holds each compartment once, in the order of its ID, and reads back as it
    /// was written. Any other value is refused.
    #[test]
    fn the_key_of_the_compartments_reads_back_and_refuses_other_values() {
        let a = "k".repeat(32);
        let b = "z".repeat(32);
        let hash = "0123456789abcdef0123456789abcdef01234567".to_owned();
        let heads = vec![(a.clone(), Some(hash.clone())), (b.clone(), None)];
        let value = encode_heads(&heads);
        assert_eq!(value, format!("{a}:{hash} {b}:"));
        assert_eq!(decode_heads(&value), Some(heads));
        for bad in [
            String::new(),
            format!("{b}: {a}:"),
            format!("{a}: {a}:"),
            a.clone(),
            format!("{a}:ABC"),
            format!("{}:", "j".repeat(32)),
            format!("{a}:{}", &hash[..39]),
            format!("{a}:  {b}:"),
        ] {
            assert_eq!(decode_heads(&bad), None, "{bad}");
        }
    }
}
