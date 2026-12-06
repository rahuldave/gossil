//! Native Fossil-style pending additions on the existing checkout substrate.
//!
//! Additions use the currently selected native check-in, including private history.
//! Recording checks every tracked pathname, including edits made without another add.
//! It reads each file whose size or time differs from its checkout record.
//! Newly enrolled paths remain explicitly unselected. Absent `g_path_scope` rows convey
//! no shared/private classification. Recording and sync must require an explicit
//! persisted scope decision before treating these additions as commit-ready.
//!
//! ## Recommendations
//! Keep additions as native `g_vfile` rows with zero content RIDs. Next, qualify
//! reopen and atomic batch failure through the shared checkout admission path.
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, Principal, StorageError, Value};
use crate::storage::WriteTransaction;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
/// Capture bounded regular files through stable descriptor observations.
pub(super) mod capture;

/// Finite ceilings for a complete explicit tracking operation.
#[derive(Clone, Copy, Debug)]
pub struct TrackingLimits {
    /// Complete tracked inventory and requested batch ceiling.
    pub paths: usize,
    /// Maximum bytes per exact relative pathname.
    pub path_bytes: usize,
    /// Maximum number of explicit components per path.
    pub components: usize,
    /// Largest working file that one capture reads. A command captures one file at a
    /// time, and the final recheck reads no byte again.
    pub retained_bytes: u64,
    /// Maximum bytes in one descriptor read buffer.
    pub io_buffer_bytes: usize,
}

/// The path that names the root of the checkout in an add, as `fossil add .` does
/// at the root.
pub const CHECKOUT_ROOT: &str = ".";

/// The options of one add, as `fossil add` names them.
///
/// They change only the walk of a directory. A file that the add names is tracked
/// whatever they say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddOptions {
    /// Walk names that begin with `.`, as `--dotfiles` does. The walk also does so
    /// when the setting `dotfiles` of the repository is on.
    pub dotfiles: bool,
    /// Patterns in place of the setting `ignore-glob`, as `--ignore` gives them.
    /// `None` uses the setting.
    pub ignore: Option<String>,
    /// Patterns in place of the setting `clean-glob`, as `--clean` gives them.
    /// `None` uses the setting.
    pub clean: Option<String>,
}

/// An entry that the walk of a directory left out, with the reason to tell the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedPath {
    /// The path of the entry, relative to the root. A name that is not UTF-8 shows
    /// each invalid byte as U+FFFD.
    pub path: String,
    /// Why the walk left it out, such as `it is a symlink`.
    pub reason: &'static str,
}

/// What one add did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddOutcome {
    /// The checkout view after the add.
    pub view: CheckoutView,
    /// The paths that the add began to track, or tracked again after `rm`, in path
    /// order.
    pub added: Vec<String>,
    /// The entries that a walk left out with a reason to tell, in path order, each
    /// once, even when two named directories overlap.
    pub skipped: Vec<SkippedPath>,
}

/// A native addition awaiting its first recording commit.
/// Its bytes remain live on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAdd {
    /// Exact tracked relative pathname.
    pub path: String,
    /// Native executable flag observed when the path was first enrolled.
    pub executable: bool,
}

/// One tracked row as `rm`, `add`, status and commit read it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TrackedRow {
    /// Exact tracked relative pathname.
    pub(super) path: String,
    /// Whether the path is in the current check-in, so its row names stored content.
    pub(super) recorded: bool,
    /// Whether `rm` marked the path, so the next commit leaves it out.
    pub(super) removed: bool,
}

#[cfg(test)]
thread_local! {
    /// A step that a source control runs after add observes its files and before its
    /// final pass.
    pub(super) static ADD_OBSERVED: std::cell::Cell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::Cell::new(None) };
}

impl LocalOwnerRepository {
    /// Persist an explicit batch without changing working bytes or creating a check-in.
    ///
    /// It is [`LocalOwnerRepository::add_paths`] with the default [`AddOptions`], and
    /// returns only the new view.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, TrackingLimits};
    /// async fn enroll(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits) -> Result<CheckoutView, StorageError> {
    ///     owner.add_files(&view.checkout_id, &["notes/plan.md"], view, admission, tracking).await
    /// }
    /// ```
    /// # Arguments
    /// * `checkout` - Exact registered native checkout identity.
    /// * `paths` - Existing regular files or directories, relative to its registered
    ///   root, or `.` for the root.
    /// * `wanted` - Expected complete checkout snapshot from this owner.
    /// * `limits` - Complete native admission bounds.
    /// * `tracking` - Complete inventory, filesystem and capture bounds.
    /// # Returns
    /// The updated checkout view after the single transaction commits.
    /// # Errors
    /// As for [`LocalOwnerRepository::add_paths`].
    pub async fn add_files(
        &mut self,
        checkout: &str,
        paths: &[&str],
        wanted: &CheckoutView,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<CheckoutView, StorageError> {
        let options = AddOptions::default();
        self.add_paths(checkout, paths, &options, wanted, limits, tracking)
            .await
            .map(|outcome| outcome.view)
    }

    /// Track files, and every file under a directory, as `fossil add` does, without
    /// changing working bytes or creating a check-in.
    ///
    /// A path that names a regular file is tracked as named, even when it begins with
    /// `.` or an ignore pattern matches it, as `fossil add --force` does. Add refuses
    /// a named file whose name is a name of Fossil's checkout database, such as
    /// `d/_FOSSIL_`, `x.fslckout-wal` or `.fos` at the root. Fossil's manifest
    /// drops such a name, and Fossil's add also skips `.fos` at the root.
    ///
    /// A path that names a directory, or `.` for the root, is walked as
    /// `fossil add DIR` walks it, even when the name of the directory is a name of
    /// Fossil's checkout database. Add reads the settings of the walk only when a
    /// path names a directory. The CLI guide
    /// gives the rules of the walk. The walk skips a path that is already tracked,
    /// including one that `rm` marked, as Fossil does.
    ///
    /// Repeated calls retain earlier paths. A batch of only tracked paths is a
    /// checked no-op. It keeps the native rows and the pending version, even after
    /// edits to working files. A batch with new paths advances the pending version
    /// once.
    /// An add that names a path that [`LocalOwnerRepository::remove_files`] marked
    /// clears the mark, so the path is tracked again with its scope. That also
    /// advances the pending version once.
    ///
    /// Add reads no byte of a file. It looks at the size of each file, and refuses a
    /// file over the file ceiling, so it never tracks a file that commit refuses
    /// for its size.
    ///
    /// As `fossil add` does, the new checkout rows of one batch take the order of
    /// their paths, whatever the order of `paths`.
    /// Add creates no frozen staging snapshot and selects no shared or private scope.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AddOptions, AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, TrackingLimits};
    /// async fn enroll(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits) -> Result<Vec<String>, StorageError> {
    ///     let options = AddOptions { dotfiles: true, ..AddOptions::default() };
    ///     let outcome = owner.add_paths(&view.checkout_id, &["notes"], &options, view, admission, tracking).await?;
    ///     Ok(outcome.added)
    /// }
    /// ```
    /// # Arguments
    /// * `checkout` - Exact registered native checkout identity.
    /// * `paths` - Existing regular files or directories, relative to its registered
    ///   root, or `.` for the root.
    /// * `options` - The dot-file rule and the patterns of a walk.
    /// * `wanted` - Expected complete checkout snapshot from this owner.
    /// * `limits` - Complete native admission bounds.
    /// * `tracking` - Complete inventory, filesystem and capture bounds.
    /// # Returns
    /// The updated view, the paths that the add tracked, and the entries that a walk
    /// skipped with a reason.
    /// # Errors
    /// Refuses stale views, unsupported state, invalid paths and nonregular named
    /// files. Refuses a path that aliases, by letter case or as a directory, another
    /// new path or a path that stays tracked. A path that `rm` marked may be aliased,
    /// as in Fossil, but may not be added again beside its alias.
    ///
    /// Refuses a named file whose last name is a name of the Fossil checkout database,
    /// the named file `.fos` at the root, and a file over the file ceiling. Refuses a
    /// named `.gossil` directory, and a named path in one, at any depth and in any
    /// letter case. The refusal names the path for an alias, and for a failed
    /// filesystem call in the walk, in the read of the facts of a file or in their
    /// final recheck. Refuses changed descriptors, exhausted bounds and SQL failures,
    /// and invalid patterns when a path names a directory. Each refusal is atomic.
    pub async fn add_paths(
        &mut self,
        checkout: &str,
        paths: &[&str],
        options: &AddOptions,
        wanted: &CheckoutView,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<AddOutcome, StorageError> {
        if paths.is_empty() {
            return Err(StorageError::state("tracking batch count limit"));
        }
        if paths.len() > tracking.paths {
            return Err(StorageError::state(format!(
                "add names {} paths, more than the {} paths that one command may name",
                paths.len(),
                tracking.paths
            )));
        }
        // Add tracks no file that commit would refuse for its size. Commit can still
        // refuse a file whose compressed envelope is over `max_stored_bytes`.
        let largest = tracking
            .retained_bytes
            .min(u64::from(limits.content.max_output_bytes));
        // Ceilings bound each file and row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut unique = BTreeSet::new();
        let mut folded = BTreeSet::new();
        for path in paths {
            budget.charge_decoded(
                path.len()
                    .checked_add(128)
                    .ok_or_else(|| StorageError::state("tracking input work overflow"))?,
            )?;
            if *path != CHECKOUT_ROOT {
                capture::checked_path(path, tracking)?;
            }
            // A repeated path and two spellings that differ only in ASCII case are refused.
            if !unique.insert(*path) || !folded.insert(path.to_ascii_lowercase()) {
                return Err(StorageError::state("duplicate or aliased tracking path"));
            }
        }
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            // A table that must stay empty, such as a pending remove, changes what this write means.
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal,checkout,&mut budget).await?;
            if &before != wanted { return Err(StorageError::state("tracking checkout changed")); }
            let root = tx.open_tracking_root(checkout, &before.registered_root, &mut budget).await?;
            // This private hook must use the store's retained native provider identity.
            let protected = tx.tracking_protected_paths()?;
            let protected: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
            // The guard identifies the database, its sidecars and the locator of the
            // checkout by device and inode.
            let guard = tx.tracking_guard(&root)?;
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            let existing = tx.read_tracking_rows(checkout,tracking).await?;
            let known: BTreeSet<&str> = existing.iter().map(|entry|entry.path.as_str()).collect();
            let removed: BTreeSet<&str> = existing.iter().filter(|entry|entry.removed).map(|entry|entry.path.as_str()).collect();
            // A path that `rm` marked leaves at the next commit, so a new path may alias
            // it, as in Fossil. Only the paths that stay tracked count.
            let tracked_folded: BTreeSet<String> = existing.iter().filter(|entry|!entry.removed).map(|entry|entry.path.to_ascii_lowercase()).collect();
            // The settings of the walk are read only when a path names a directory, so
            // an add of named files reads no setting.
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // One lookup of each named path; a failed lookup counts as a file.
            let directories: Vec<bool> = paths.iter().map(|path| *path == CHECKOUT_ROOT || matches!(pass.is_directory(path), Ok(true))).collect();
            let rules = if directories.contains(&true) { Some(tx.walk_rules(options, tracking).await?) } else { None };
            // Fossil add.c add_cmd: each named file goes into sfile, and vfile_scan adds
            // each file below a named directory that vfile does not hold yet.
            let mut named = BTreeSet::new();
            let mut found = Vec::new();
            for (path, directory) in paths.iter().zip(directories) {
                if gossil_directory(path, directory) {
                    // A walk never enters a `.gossil` directory, which holds the locator
                    // of a checkout, and a named path does not enter one either.
                    return Err(StorageError::state(format!(
                        "the path {path:?} is a .gossil directory or is in one, which holds the locator of a checkout"
                    )));
                }
                if let (true, Some(rules)) = (*path == CHECKOUT_ROOT, &rules) {
                    pass.walk("", rules, tracking, &mut budget, &mut found)?;
                // A path that is not a directory, or whose lookup fails, is a named file,
                // and its observation below gives the refusal.
                } else if let (true, Some(rules)) = (directory, &rules) {
                    pass.walk(path, rules, tracking, &mut budget, &mut found)?;
                } else if crate::artifact::reserved(path.as_bytes())
                    // At the root, Fossil also reserves the legacy name `.fos` and its
                    // journals, which its add never adds.
                    || (!path.contains('/') && capture::fossil_reserved(path.as_bytes(), true))
                {
                    // A manifest drops the F card of such a name, as Fossil's parser does,
                    // so a commit of it would record a noncanonical manifest. Fossil's add
                    // never adds it, even with --force.
                    return Err(StorageError::state(format!(
                        "the path {path:?} has a name that Fossil reserves for its checkout database"
                    )));
                } else {
                    named.insert((*path).to_owned());
                }
            }
            let mut skipped = Vec::new();
            let mut chosen = named.clone();
            for entry in found {
                match entry {
                    capture::Found::File(path) => {
                        if !known.contains(path.as_str()) {
                            chosen.insert(path);
                        }
                    }
                    capture::Found::Skipped(path, reason, exact) => skipped.push((SkippedPath { path, reason }, exact)),
                }
            }
            // The order of a directory depends on the filesystem, so give the path order.
            skipped.sort_by(|left, right| (&left.0.path, &left.1).cmp(&(&right.0.path, &right.1)));
            // Two named directories can overlap, as `.` and `d` do, so one entry can be
            // found twice; it is reported once. The exact path tells apart two names
            // that are not UTF-8 and so look the same.
            skipped.dedup_by(|left, right| left.1 == right.1);
            let skipped: Vec<SkippedPath> = skipped.into_iter().map(|(entry, _)| entry).collect();
            // No new path, named or found by a walk, and no path that rm marked and this
            // add tracks again, may alias a path that stays tracked or another such path,
            // by case or as a directory of it. The check comes before any file is observed.
            let mut folded = tracked_folded;
            for path in chosen.iter().filter(|path| !known.contains(path.as_str()) || removed.contains(path.as_str())) {
                let lower = path.to_ascii_lowercase();
                if folded_alias(&folded, &lower) {
                    return Err(StorageError::state(format!("aliased tracked path {path:?}")));
                }
                folded.insert(lower);
            }
            let total = existing.len().checked_add(chosen.iter().filter(|path|!known.contains(path.as_str())).count()).ok_or_else(||StorageError::state("tracking inventory overflow"))?;
            if total>tracking.paths { return Err(StorageError::state(format!("the checkout would track {total} files, more than the {} files that one checkout may track", tracking.paths))); }
            budget.charge_decoded(chosen.len().checked_mul(std::mem::size_of::<(String,capture::Stat)>()).ok_or_else(||StorageError::state("tracking capture work overflow"))?)?;
            let mut observed = Vec::new();
            observed.try_reserve_exact(chosen.len()).map_err(|e|StorageError::caused("tracking capture allocation",e))?;
            // Add reads no byte, as `fossil add` does; it keeps the facts of each file
            // for the final recheck. A set gives the paths in order, as Fossil's
            // add_files_in_sfile inserts them ORDER BY pathname, and commit later
            // visits the rows by id.
            for path in chosen {
                let stat = pass.observe(&path, tracking, &mut budget).map_err(|error| capture::at_path(error, &path))?;
                if stat.size > largest {
                    return Err(StorageError::state(format!(
                        "the file {path:?} has {} bytes, more than the {largest} bytes that one file may have",
                        stat.size
                    )));
                }
                observed.push((path, stat));
            }
            pass.finish()?;
            #[cfg(test)]
            if let Some(step) = ADD_OBSERVED.with(|slot| slot.take()) {
                step();
            }
            let rid = tx.query_bound("SELECT rid FROM blob WHERE uuid=?1",vec![Value::Text(before.combined_head.as_ref().unwrap_or(&before.shared_head).clone())]).await?;
            let [row] = rid.as_slice() else {return Err(StorageError::state("tracking head unavailable"));};
            let [Value::Integer(rid)] = row.as_slice() else {return Err(StorageError::state("tracking head invalid"));};
            let mut restored = 0usize;
            let mut added = Vec::new();
            for (path, stat) in &observed {
                let path = path.as_str();
                // Fossil add.c add_one_file: an add of a path that rm marked keeps its row
                // and clears `deleted`, so the path is tracked again. A walk never gets
                // here with such a path, because vfile_scan skips every tracked path.
                if removed.contains(path) {
                    budget.charge_decoded(path.len().checked_add(checkout.len()).and_then(|n|n.checked_add(256)).ok_or_else(||StorageError::state("tracking SQL work overflow"))?)?;
                    require_one_row(tx.execute_bound("UPDATE g_vfile SET deleted=0 WHERE checkout_id=?1 AND pathname=?2 AND deleted<>0",vec![Value::Text(checkout.into()),Value::Text(path.into())]).await?)?;
                    restored += 1;
                    added.push(path.to_owned());
                    continue;
                }
                if known.contains(path) { continue; }
                budget.charge_decoded(path.len().checked_add(checkout.len()).and_then(|n|n.checked_add(512)).ok_or_else(||StorageError::state("tracking SQL work overflow"))?)?;
                // Fossil add.c add_one_file: vid=current checkout, rid=mrid=0,
                // chnged=deleted=islink=0. No content or event row is produced.
                let [inode, ctime] = super::signature::Identity::values(stat.identity);
                tx.execute_bound("INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime) SELECT ?1,coalesce(max(id),0)+1,?2,0,0,?3,0,0,0,?4,?5,NULL,NULL,?6,?7 FROM g_vfile WHERE checkout_id=?1",vec![Value::Text(checkout.into()),Value::Integer(*rid),Value::Integer(stat.mode),Value::Integer(stat.mtime),Value::Text(path.into()),inode,ctime]).await?;
                added.push(path.to_owned());
            }
            if total > existing.len() || restored > 0 {
            let pending = before.pending_version.checked_add(1).ok_or_else(||StorageError::state("tracking pending counter exhausted"))?;
            require_pending_update(tx.execute_bound("UPDATE g_checkout SET pending_version=?1 WHERE checkout_id=?2 AND generation=?3 AND pending_version=?4 AND availability='ready'",vec![Value::Integer(i64::try_from(pending).map_err(|_|StorageError::state("tracking pending counter exhausted"))?),Value::Text(checkout.into()),Value::Integer(i64::try_from(before.generation).map_err(|_|StorageError::state("tracking generation exhausted"))?),Value::Integer(i64::try_from(before.pending_version).map_err(|_|StorageError::state("tracking pending counter exhausted"))?)]).await?)?;
            }
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            for (path,stat) in &observed { pass.recheck(path,&stat.observed).map_err(|error| capture::at_path(error, path))?; }
            pass.finish()?;
            // Observe the retained provider again after all descriptor rechecks.
            // Its namespace/suffix vector is immutable; observe refuses any drift.
            tx.tracking_protected_paths()?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            let view = tx.read_checkout_view_budgeted(&self.principal,checkout,&mut budget).await?;
            Ok(AddOutcome { view, added, skipped })
        }.await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Stop tracking files, as `fossil rm` and `fossil forget` do, and leave each file on disk.
    ///
    /// A recorded path keeps its row with `deleted=1` until the next commit, which
    /// leaves it out of the manifest and then drops the row. A path that was added and
    /// never committed loses its row and its scope at once, as in Fossil. A path that is
    /// already marked is a checked no-op.
    ///
    /// If one path is not tracked, the method refuses the whole batch, as `git rm`
    /// does. Fossil skips such a path silently. A batch that changes a
    /// row advances the pending version once. When the last row goes before the first
    /// commit, the pending version returns to 0, the value of a checkout that tracks
    /// nothing, because the state is then the same as before the first add.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, TrackingLimits};
    /// async fn untrack(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits) -> Result<CheckoutView, StorageError> {
    ///     owner.remove_files(&view.checkout_id, &["notes/old.md"], view, admission, tracking).await
    /// }
    /// ```
    /// # Arguments
    /// * `checkout` - Exact registered native checkout identity.
    /// * `paths` - Exact tracked paths, relative to the registered root.
    /// * `wanted` - Expected complete checkout snapshot from this owner.
    /// * `limits` - Complete native admission bounds.
    /// * `tracking` - Complete inventory and pathname bounds.
    /// # Returns
    /// The updated checkout view after the single transaction commits.
    /// # Errors
    /// Refuses stale views, unsupported state, invalid or repeated paths, an untracked
    /// path, exhausted bounds and SQL failures atomically.
    pub async fn remove_files(
        &mut self,
        checkout: &str,
        paths: &[&str],
        wanted: &CheckoutView,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<CheckoutView, StorageError> {
        if paths.is_empty() {
            return Err(StorageError::state("tracking batch count limit"));
        }
        if paths.len() > tracking.paths {
            return Err(StorageError::state(format!(
                "rm names {} paths, more than the {} paths that one command may name",
                paths.len(),
                tracking.paths
            )));
        }
        // Ceilings bound each file and row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut unique = BTreeSet::new();
        for path in paths {
            // A path never has usize::MAX bytes; the ceiling then refuses the charge.
            budget.charge_decoded(path.len().saturating_add(128))?;
            capture::checked_path(path, tracking)?;
            if !unique.insert(*path) {
                return Err(StorageError::state("duplicate tracking path"));
            }
        }
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget).await?;
            if &before != wanted {
                return Err(StorageError::state("tracking checkout changed"));
            }
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            let rows = tx.read_tracking_rows(checkout, tracking).await?;
            let by_path: std::collections::BTreeMap<&str, &TrackedRow> =
                rows.iter().map(|row| (row.path.as_str(), row)).collect();
            // Check the whole batch before the first write.
            for path in paths {
                if !by_path.contains_key(path) {
                    return Err(StorageError::state(format!(
                        "cannot remove {path:?}: it is not tracked"
                    )));
                }
            }
            let (mut changed, mut dropped) = (false, false);
            for path in paths {
                let row = by_path[path];
                if row.removed {
                    continue;
                }
                budget.charge_decoded(path.len().checked_add(checkout.len()).and_then(|n| n.checked_add(512)).ok_or_else(|| StorageError::state("tracking SQL work overflow"))?)?;
                let args = || vec![Value::Text(checkout.into()), Value::Text((*path).into())];
                if row.recorded {
                    // Fossil add.c delete_cmd: UPDATE vfile SET deleted=1.
                    require_one_row(tx.execute_bound("UPDATE g_vfile SET deleted=1 WHERE checkout_id=?1 AND pathname=?2 AND deleted=0 AND rid<>0", args()).await?)?;
                } else {
                    // Fossil add.c delete_cmd: DELETE FROM vfile WHERE rid=0 AND deleted.
                    require_one_row(tx.execute_bound("DELETE FROM g_vfile WHERE checkout_id=?1 AND pathname=?2 AND deleted=0 AND rid=0", args()).await?)?;
                    tx.execute_bound("DELETE FROM g_path_scope WHERE checkout_id=?1 AND path=?2", args()).await?;
                    dropped = true;
                }
                changed = true;
            }
            if dropped {
                tx.compact_tracking_ids(checkout).await?;
            }
            if changed {
                let empty = tx.query_bound("SELECT NOT EXISTS(SELECT 1 FROM g_vfile WHERE checkout_id=?1)", vec![Value::Text(checkout.into())]).await? == vec![vec![Value::Integer(1)]];
                let pending = if before.generation == 0 && empty {
                    0
                } else {
                    before.pending_version.checked_add(1).ok_or_else(|| StorageError::state("tracking pending counter exhausted"))?
                };
                require_pending_update(tx.execute_bound("UPDATE g_checkout SET pending_version=?1 WHERE checkout_id=?2 AND generation=?3 AND pending_version=?4 AND availability='ready'", vec![Value::Integer(i64::try_from(pending).map_err(|_| StorageError::state("tracking pending counter exhausted"))?), Value::Text(checkout.into()), Value::Integer(i64::try_from(before.generation).map_err(|_| StorageError::state("tracking generation exhausted"))?), Value::Integer(i64::try_from(before.pending_version).map_err(|_| StorageError::state("tracking pending counter exhausted"))?)]).await?)?;
            }
            tx.check_recording_state(&self.principal, limits, &mut budget).await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List the tracked paths that `rm` marked and the next commit leaves out.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Native admission ceilings of one artifact and one row.
    /// * `tracking` - Complete inventory and pathname ceilings.
    /// # Returns
    /// The marked paths in exact pathname order.
    /// # Errors
    /// Refuses a changed owner, malformed rows and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn inspect(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     for path in owner.removed_paths("work", limits, tracking).await.unwrap() { println!("D {path}"); }
    /// }
    /// ```
    pub async fn removed_paths(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<String>, StorageError> {
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            let rows = tx.read_tracking_rows(checkout, tracking).await?;
            Ok(rows
                .into_iter()
                .filter(|row| row.removed)
                .map(|row| row.path)
                .collect())
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List the tracked paths with nothing at them in the checkout, as Fossil's status
    /// marks MISSING.
    ///
    /// It looks at each path that `rm` did not mark, without following a symlink, and
    /// reads no byte. A commit refuses while one of these paths stays missing.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Native admission ceilings of one artifact and one row.
    /// * `tracking` - Complete inventory and pathname ceilings.
    /// # Returns
    /// The missing paths in exact pathname order.
    /// # Errors
    /// Refuses a changed owner or root, malformed rows, a symlink in place of a directory
    /// of a tracked path, filesystem failures other than an absent path, and exhausted
    /// work. A regular file in place of a directory of the path counts as missing.
    /// # Examples
    /// ```no_run
    /// async fn inspect(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     for path in owner.missing_paths("work", limits, tracking).await.unwrap() { println!("! {path}"); }
    /// }
    /// ```
    pub async fn missing_paths(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<String>, StorageError> {
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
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
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            let rows = tx.read_tracking_rows(checkout, tracking).await?;
            let root = tx
                .open_tracking_root(checkout, &view.registered_root, &mut budget)
                .await?;
            let mut missing = Vec::new();
            for row in rows.into_iter().filter(|row| !row.removed) {
                if !capture::present(&root, &row.path, tracking)? {
                    missing.push(row.path);
                }
            }
            Ok(missing)
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Read explicit durable scope choices without assigning absent paths a scope.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Native admission ceilings of one artifact and one row.
    /// * `tracking` - Complete inventory and pathname ceilings.
    /// # Returns
    /// Explicit choices only; absent rows remain unselected.
    /// # Errors
    /// Refuses a changed owner, malformed state and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn inspect(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let explicit = owner.path_scopes("work", limits, tracking).await.unwrap();
    ///     for choice in explicit { println!("{}: {:?}", choice.path, choice.scope); }
    /// }
    /// ```
    pub async fn path_scopes(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<super::path_scope::PathScopeSelection>, StorageError> {
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            tx.read_path_scopes_budgeted(checkout, tracking, &mut budget)
                .await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List every admitted tracked path, including recorded files and pending additions.
    ///
    /// It also lists the recorded paths that [`LocalOwnerRepository::remove_files`]
    /// marked, until the next commit drops them.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Native admission ceilings of one artifact and one row.
    /// * `tracking` - Complete inventory and pathname ceilings.
    /// # Returns
    /// Canonical tracked paths in exact pathname order, without inferred scopes.
    /// # Errors
    /// Refuses a changed owner, malformed history, invalid inventory and exhausted work.
    /// # Examples
    /// ```no_run
    /// async fn inspect(owner: &mut gossil::storage::LocalOwnerRepository,
    ///     limits: gossil::storage::AdmissionLimits, tracking: gossil::storage::TrackingLimits) {
    ///     let all = owner.tracked_paths("work", limits, tracking).await.unwrap();
    ///     for path in all { println!("{path}"); }
    /// }
    /// ```
    pub async fn tracked_paths(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<String>, StorageError> {
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            tx.read_scope_tracked_paths(checkout, tracking, &mut budget)
                .await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// List the complete bounded native pending-add inventory in pathname order.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, LocalOwnerRepository, PendingAdd, StorageError, TrackingLimits};
    /// async fn inventory(owner: &mut LocalOwnerRepository, checkout: &str,
    ///     admission: AdmissionLimits, tracking: TrackingLimits) -> Result<Vec<PendingAdd>, StorageError> {
    ///     owner.pending_adds(checkout, admission, tracking).await
    /// }
    /// ```
    /// # Arguments
    /// * `checkout` - Exact admitted registration identity.
    /// * `limits` - Complete native repository admission bounds.
    /// * `tracking` - Inventory and pathname ceilings.
    /// # Returns
    /// Native additions; the executable flag describes initial enrollment.
    /// # Errors
    /// Refuses a changed owner, unsupported native rows and exhausted bounds.
    pub async fn pending_adds(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<Vec<PendingAdd>, StorageError> {
        // Ceilings bound each row, not the whole command.
        let (_, mut budget, _) = super::verification::proof_ledgers(limits)?;
        let mut tx = self.store.begin_read().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut budget)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut budget)
                .await?;
            tx.read_checkout_view_budgeted(&self.principal, checkout, &mut budget)
                .await?;
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            tx.read_pending_adds(checkout, tracking).await
        }
        .await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }
}

impl WriteTransaction<'_> {
    /// Charge complete inventory ownership before the all-tracked or pending reader.
    /// # Arguments
    /// * `checkout` - Exact admitted identity.
    /// * `budget` - Shared operation ledger.
    /// # Returns
    /// Success after charging both provider rows and decoded entries.
    /// # Errors
    /// Refuses invalid scalar counts, overflow and exhausted work.
    async fn charge_tracking_inventory(
        &mut self,
        checkout: &str,
        budget: &mut crate::storage::content::Budget,
    ) -> Result<(), StorageError> {
        budget.charge_decoded(
            checkout
                .len()
                .checked_add(256)
                .ok_or_else(|| StorageError::state("tracking work overflow"))?,
        )?;
        let rows = self.query_bound("SELECT count(*),coalesce(sum(length(CAST(pathname AS BLOB))),0) FROM g_vfile WHERE checkout_id=?1", vec![Value::Text(checkout.into())]).await?;
        charge_tracking_rows(&rows, budget)
    }

    /// Build the rules of a directory walk from the options of an add and the
    /// settings of the repository, as `fossil add` does.
    ///
    /// An option in place of a pattern list wins over its setting. The settings are the
    /// rows `ignore-glob`, `clean-glob` and `dotfiles` of the table `config`. Fossil
    /// also reads a versioned setting file and the global settings. Gossil has neither.
    /// # Arguments
    /// * `options` - The options of the add.
    /// * `tracking` - The path ceiling, which bounds each path that a pattern matches.
    /// # Returns
    /// The dot-file rule and the parsed patterns.
    /// # Errors
    /// Refuses a list over 1 MiB or of more than 65,536 patterns, and SQL failures.
    async fn walk_rules(
        &mut self,
        options: &AddOptions,
        tracking: TrackingLimits,
    ) -> Result<capture::WalkRules, StorageError> {
        let ignore = match &options.ignore {
            Some(list) => Some(list.as_bytes().to_vec()),
            None => self.setting("ignore-glob").await?,
        };
        let clean = match &options.clean {
            Some(list) => Some(list.as_bytes().to_vec()),
            None => self.setting("clean-glob").await?,
        };
        let dotfiles = options.dotfiles
            || self
                .setting("dotfiles")
                .await?
                .is_some_and(|value| truth(&value));
        let limits = crate::glob::Limits {
            list_bytes: 1 << 20,
            // A directory is matched with a final `/`.
            candidate_bytes: tracking.path_bytes.saturating_add(1),
            patterns: 65_536,
            expression_bytes: 16 << 20,
        };
        let glob = |list: Option<Vec<u8>>| {
            crate::glob::glob_create(list.as_deref(), limits)
                .map_err(|e| StorageError::caused("add ignore pattern", e))
        };
        Ok(capture::WalkRules {
            dotfiles,
            ignore: glob(ignore)?,
            clean: glob(clean)?,
        })
    }

    /// Read one setting of the repository, as Fossil's `db_get` reads the table `config`.
    /// # Arguments
    /// * `name` - The name of the setting.
    /// # Returns
    /// The bytes of its value, or `None` when the row is absent or its value is NULL.
    /// # Errors
    /// Refuses SQL failures and a value over the ceiling of one row.
    async fn setting(&mut self, name: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let rows = self
            .query_bound(
                "SELECT CAST(value AS BLOB) FROM config WHERE name=?1 AND value IS NOT NULL",
                vec![Value::Text(name.into())],
            )
            .await?;
        // The cast gives a blob for each value that is not NULL, and the name is the key.
        if let Some([Value::Blob(bytes)]) = rows.first().map(Vec::as_slice) {
            return Ok(Some(bytes.clone()));
        }
        Ok(None)
    }

    /// Obtain protected names from the retained resolved store namespace only.
    /// The private accessor rechecks both selected identity and observed namespace;
    /// these are cooperative observations, not atomic SQLite-handle binding.
    /// # Returns
    /// Retained resolved database and SQLite sidecar pathnames after namespace observation.
    /// # Errors
    /// Refuses an absent disk identity or a changed or unreadable provider namespace.
    pub(super) fn tracking_protected_paths(&self) -> Result<Vec<PathBuf>, StorageError> {
        self.tracking_identity()?.protected_paths()
    }

    /// Give the retained identity of the database of the store.
    /// # Returns
    /// The identity that the store kept when it opened the database.
    /// # Errors
    /// Refuses a store with no database file.
    fn tracking_identity(&self) -> Result<&crate::storage::FileIdentity, StorageError> {
        self.store
            .identity
            .as_ref()
            .ok_or_else(|| StorageError::state("tracking requires disk provider"))
    }

    /// Build the guard that identifies the repository's own files by device and inode.
    ///
    /// The database identity is the one that the store kept when it opened the
    /// database. The guard also holds the directory of the database and the `.gossil`
    /// directory of the checkout, and refuses the command when any of them changes.
    /// # Arguments
    /// * `root` - Retained registered root of the checkout.
    /// # Returns
    /// The guard for the passes of one command.
    /// # Errors
    /// Refuses an absent disk identity, a changed provider namespace, a changed
    /// protected directory or file, and filesystem failures.
    pub(super) fn tracking_guard(
        &self,
        root: &capture::OpenedRoot,
    ) -> Result<capture::Guard, StorageError> {
        let (database, identity, directory) = self.tracking_identity()?.provider()?;
        capture::Guard::new(database, identity, directory, root)
    }

    /// Open the registered root of a checkout through its stored device and inode.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `root` - The registered root of the admitted view.
    /// * `budget` - Shared operation ledger.
    /// # Returns
    /// The retained root descriptor.
    /// # Errors
    /// Refuses a missing or malformed binding, a changed root and exhausted work.
    pub(super) async fn open_tracking_root(
        &mut self,
        checkout: &str,
        root: &Path,
        budget: &mut crate::storage::content::Budget,
    ) -> Result<capture::OpenedRoot, StorageError> {
        let bindings = self
            .query_bound(
                "SELECT root_device,root_inode FROM g_checkout_owner WHERE checkout_id=?1",
                vec![Value::Text(checkout.into())],
            )
            .await?;
        let [row] = bindings.as_slice() else {
            return Err(StorageError::state("tracking owner binding unavailable"));
        };
        let [Value::Text(device), Value::Text(inode)] = row.as_slice() else {
            return Err(StorageError::state("tracking owner binding invalid"));
        };
        let number = |value: &str| {
            value
                .parse::<u64>()
                .map_err(|e| StorageError::caused("tracking root identity invalid", e))
        };
        capture::open_root_budget(root, number(device)?, number(inode)?, budget)
    }

    /// Number the rows of a checkout again from 1, in their old order, after a row goes.
    ///
    /// Admission requires the IDs of a checkout to run from 1 without a gap. The IDs
    /// are local to the checkout, and no manifest or other table names them. The first
    /// update makes every ID negative, so the second never meets an ID that it has not
    /// moved yet.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// # Returns
    /// Success after both updates.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn compact_tracking_ids(
        &mut self,
        checkout: &str,
    ) -> Result<(), StorageError> {
        self.execute_bound(
            "UPDATE g_vfile SET id=-id WHERE checkout_id=?1",
            vec![Value::Text(checkout.into())],
        )
        .await?;
        self.execute_bound(
            "UPDATE g_vfile SET id=r.n FROM (SELECT id AS old,row_number() OVER (ORDER BY id DESC) AS n FROM g_vfile WHERE checkout_id=?1) AS r WHERE g_vfile.checkout_id=?1 AND g_vfile.id=r.old",
            vec![Value::Text(checkout.into())],
        )
        .await?;
        Ok(())
    }

    /// Read each tracked row of a checkout with its content and removal state.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Finite path and inventory bounds.
    /// # Returns
    /// Validated rows in exact pathname order.
    /// # Errors
    /// Refuses malformed rows, invalid paths, provider and allocation failures.
    pub(super) async fn read_tracking_rows(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
    ) -> Result<Vec<TrackedRow>, StorageError> {
        self.preflight_tracking_inventory(checkout, limits).await?;
        let rows = self
            .query_bound(
                "SELECT CAST(pathname AS BLOB),isexe,rid,deleted FROM g_vfile WHERE checkout_id=?1 ORDER BY pathname",
                vec![Value::Text(checkout.into())],
            )
            .await?;
        rows.iter().map(|row| tracked_row(row, limits)).collect()
    }

    /// Decode a complete native inventory only after scalar and retained-text preflight.
    /// # Arguments
    /// * `checkout` - Exact registered checkout whose complete inventory is decoded.
    /// * `limits` - Finite inventory count, pathname and component bounds.
    /// # Returns
    /// Validated native pending additions ordered by exact pathname.
    /// # Errors
    /// Refuses invalid limits, SQL failures, malformed row types, invalid UTF-8, invalid paths and allocation or inventory bounds.
    async fn read_pending_adds(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
    ) -> Result<Vec<PendingAdd>, StorageError> {
        self.read_tracking_inventory(checkout, limits, true).await
    }

    /// Check the limits, the types and the sizes of a tracked inventory before a reader
    /// retains its paths.
    /// # Arguments
    /// * `checkout` - Exact registered checkout.
    /// * `limits` - Finite inventory count, pathname and component bounds.
    /// # Returns
    /// Success when every row fits the bounds.
    /// # Errors
    /// Refuses zero limits, malformed path and mode types, oversized text and SQL failures.
    async fn preflight_tracking_inventory(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
    ) -> Result<(), StorageError> {
        if limits.paths == 0
            || limits.path_bytes == 0
            || limits.components == 0
            || limits.io_buffer_bytes == 0
        {
            return Err(StorageError::state("tracking limits must be nonzero"));
        }
        // Bound and type-check persisted bytes before provider-owned materialization.
        // Native TEXT conversion can stop at NUL; BLOB conversion retains exact byte length.
        if self.query_bound("SELECT EXISTS(SELECT 1 FROM g_vfile WHERE checkout_id=?1 AND (typeof(pathname)<>'text' OR typeof(isexe)<>'integer' OR isexe NOT IN(0,1)))", vec![Value::Text(checkout.into())]).await? != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state("tracking inventory invalid"));
        }
        let counts=self.query_bound("SELECT count(*),coalesce(max(length(CAST(pathname AS BLOB))),0),coalesce(sum(length(CAST(pathname AS BLOB))),0) FROM g_vfile WHERE checkout_id=?1",vec![Value::Text(checkout.into())]).await?;
        if !matches!(counts.as_slice(),[row] if matches!(row.as_slice(),[Value::Integer(n),Value::Integer(max),Value::Integer(sum)] if *n>=0 && *n as u64<=limits.paths as u64 && *max>=0 && *max as u64<=limits.path_bytes as u64 && *sum>=0 && *sum as u64 <= (limits.paths as u64).saturating_mul(limits.path_bytes as u64)))
        {
            return Err(StorageError::state("tracking inventory text limit"));
        }
        Ok(())
    }

    /// Read all tracked paths for add membership or only native pending additions.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Finite path and inventory bounds.
    /// * `pending_only` - Select zero-RID additions when true.
    /// # Returns
    /// Validated selected paths in canonical order.
    /// # Errors
    /// Refuses malformed rows, invalid paths, provider and allocation failures.
    async fn read_tracking_inventory(
        &mut self,
        checkout: &str,
        limits: TrackingLimits,
        pending_only: bool,
    ) -> Result<Vec<PendingAdd>, StorageError> {
        self.preflight_tracking_inventory(checkout, limits).await?;
        let rows = self
            .query_bound(
                "SELECT CAST(pathname AS BLOB),isexe FROM g_vfile WHERE checkout_id=?1 AND (?2=0 OR (rid=0 AND mrid=0)) ORDER BY pathname",
                vec![Value::Text(checkout.into()), Value::Integer(i64::from(pending_only))],
            )
            .await?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(rows.len())
            .map_err(|e| StorageError::caused("tracking inventory allocation", e))?;
        for row in rows {
            result.push(pending_add_from_row(&row, limits)?);
        }
        Ok(result)
    }

    /// Admit exactly this producer's initial-root native additions on every reopen.
    /// Existing complete checkout admission retains root, owner and native key checks.
    /// # Arguments
    /// * `_principal` - Admitted owner context; unused here because the caller validates authority.
    /// * `checkout` - Exact registered identity required in every native tracking row.
    /// * `rid` - Actual initial root RID required as each row's vid.
    /// * `pending` - Persisted pending version checked against inventory emptiness.
    /// * `limits` - Admission bounds used to constrain the complete stored inventory.
    /// # Returns
    /// Success when all rows, counters, contiguous IDs and nonaliasing paths match this producer.
    /// # Errors
    /// Refuses SQL failures, unsupported native row shapes, invalid inventory, counters or row identities, aliases and exhausted bounds.
    pub(super) async fn validate_added_files(
        &mut self,
        _principal: &Principal,
        checkout: &str,
        rid: i64,
        pending: i64,
        limits: AdmissionLimits,
    ) -> Result<(), StorageError> {
        let bounds = TrackingLimits {
            paths: limits.parser.entries,
            path_bytes: limits.parser.input_bytes,
            components: limits.parser.entries,
            retained_bytes: limits.content.max_total_decoded_bytes,
            io_buffer_bytes: 4096,
        };
        let invalid=self.query_bound("SELECT EXISTS(SELECT 1 FROM g_vfile WHERE typeof(checkout_id)<>'text' OR checkout_id IS NOT ?1 OR typeof(id)<>'integer' OR id<=0 OR typeof(vid)<>'integer' OR vid<>?2 OR typeof(chnged)<>'integer' OR chnged<>0 OR typeof(deleted)<>'integer' OR deleted<>0 OR typeof(isexe)<>'integer' OR isexe NOT IN(0,1) OR typeof(islink)<>'integer' OR islink<>0 OR typeof(rid)<>'integer' OR rid<>0 OR typeof(mrid)<>'integer' OR mrid<>0 OR typeof(mtime)<>'integer' OR typeof(pathname)<>'text' OR origname IS NOT NULL OR mhash IS NOT NULL OR typeof(inode) NOT IN('integer','null') OR typeof(ctime) NOT IN('integer','null') OR (inode IS NULL)<>(ctime IS NULL))",vec![Value::Text(checkout.into()),Value::Integer(rid)]).await?;
        if invalid != vec![vec![Value::Integer(0)]] {
            return Err(StorageError::state("unsupported native tracked state"));
        }
        let entries = self.read_pending_adds(checkout, bounds).await?;
        if pending < 0
            || (entries.is_empty() && pending != 0)
            || (!entries.is_empty() && pending == 0)
        {
            return Err(StorageError::state("tracking pending version invalid"));
        }
        let ids=self.query_bound("SELECT count(*),coalesce(min(id),1),coalesce(max(id),0) FROM g_vfile WHERE checkout_id=?1",vec![Value::Text(checkout.into())]).await?;
        if !matches!(ids.as_slice(),[row] if matches!(row.as_slice(),[Value::Integer(count),Value::Integer(min),Value::Integer(max)] if *min==1 && *max==*count))
        {
            return Err(StorageError::state(
                "unsupported native tracking row identities",
            ));
        }
        let mut names = BTreeSet::new();
        for entry in entries {
            let name = entry.path.to_ascii_lowercase();
            if folded_alias(&names, &name) {
                return Err(StorageError::state("aliased native tracked path"));
            }
            names.insert(name);
        }
        Ok(())
    }
}

/// Say whether a named path of add is a `.gossil` directory or lies in one.
///
/// A `.gossil` directory holds the locator of a checkout. Any name of the path
/// other than the last counts, in any letter case. The last name counts only when
/// the path names a directory, so a file named `.gossil` can be tracked.
/// # Arguments
/// * `path` - The named path, relative to the root.
/// * `directory` - Whether the path names a directory.
/// # Returns
/// Whether add must refuse the path.
fn gossil_directory(path: &str, directory: bool) -> bool {
    let mut names = path.split('/').rev();
    let last = names
        .next()
        .is_some_and(|name| directory && name.eq_ignore_ascii_case(".gossil"));
    last || names.any(|name| name.eq_ignore_ascii_case(".gossil"))
}

/// Find a path that aliases one already seen, in time that grows with its components.
///
/// Two paths alias when their ASCII-folded spellings are equal, or when one is a
/// directory of the other.
/// # Arguments
/// * `names` - The folded paths seen so far.
/// * `folded` - The folded path to check.
/// # Returns
/// Whether `folded` equals a seen path, is a directory of one, or lies below one.
pub(super) fn folded_alias(names: &BTreeSet<String>, folded: &str) -> bool {
    let below = format!("{folded}/");
    names.contains(folded)
        || names
            .range(below.clone()..)
            .next()
            .is_some_and(|next| next.starts_with(&below))
        || folded
            .match_indices('/')
            .any(|(end, _)| names.contains(&folded[..end]))
}

/// Read a boolean setting as Fossil's `is_truth` does.
///
/// `on`, `yes` and `true`, in any case, are true. Any other value is true when its
/// leading integer, as C's `atoi` reads it, is not zero.
/// # Arguments
/// * `value` - The bytes of the setting.
/// # Returns
/// Whether the setting is on.
fn truth(value: &[u8]) -> bool {
    if ["on", "yes", "true"]
        .iter()
        .any(|word| value.eq_ignore_ascii_case(word.as_bytes()))
    {
        return true;
    }
    // atoi skips leading white space, takes one sign, then the digits.
    let rest = value.trim_ascii_start();
    let rest = rest
        .strip_prefix(b"-")
        .or_else(|| rest.strip_prefix(b"+"))
        .unwrap_or(rest);
    rest.iter()
        .take_while(|byte| byte.is_ascii_digit())
        .any(|byte| *byte != b'0')
}

/// Decode and charge the complete tracking inventory before retaining its paths.
/// # Arguments
/// * `rows` - Fixed aggregate query result for the selected checkout.
/// * `budget` - Original borrowed operation ledger.
/// # Returns
/// Success after charging provider and decoded inventory ownership.
/// # Errors
/// Refuses missing/malformed scalars, negative values, overflow and exhausted work.
fn charge_tracking_rows(
    rows: &[Vec<Value>],
    budget: &mut crate::storage::content::Budget,
) -> Result<(), StorageError> {
    let [row] = rows else {
        return Err(StorageError::state("tracking work sizing unavailable"));
    };
    let [Value::Integer(count), Value::Integer(bytes)] = row.as_slice() else {
        return Err(StorageError::state("tracking work sizing invalid"));
    };
    let count =
        usize::try_from(*count).map_err(|_| StorageError::state("tracking work size overflow"))?;
    let bytes =
        usize::try_from(*bytes).map_err(|_| StorageError::state("tracking work size overflow"))?;
    let charge = bytes
        .checked_mul(2)
        .and_then(|n| n.checked_add(count.checked_mul(512)?))
        .and_then(|n| n.checked_add(8192))
        .ok_or_else(|| StorageError::state("tracking work overflow"))?;
    budget.charge_decoded(charge)
}

/// Require that one statement changed exactly one tracked row.
/// # Arguments
/// * `changed` - Provider-reported affected row count.
/// # Returns
/// Success for exactly one changed row.
/// # Errors
/// Refuses zero or several rows, which means another writer changed the checkout.
fn require_one_row(changed: u64) -> Result<(), StorageError> {
    if changed != 1 {
        return Err(StorageError::state("tracking checkout changed"));
    }
    Ok(())
}

/// Require one guarded checkout counter update.
/// # Arguments
/// * `changed` - Provider-reported affected row count.
/// # Returns
/// Success for exactly one updated checkout.
/// # Errors
/// Refuses zero or ambiguous updates without refreshing authority.
fn require_pending_update(changed: u64) -> Result<(), StorageError> {
    if changed != 1 {
        return Err(StorageError::state("tracking checkout changed"));
    }
    Ok(())
}

/// Decode one exact tracked row: its path, mode, RID and removal mark.
/// # Arguments
/// * `row` - The path as a BLOB, `isexe`, `rid` and `deleted`.
/// * `limits` - Finite path bounds.
/// # Returns
/// The path, and whether it is recorded and marked removed.
/// # Errors
/// Refuses another shape, a negative RID, a mark other than 0 or 1, a marked row that
/// was never recorded, and an invalid path or mode.
fn tracked_row(row: &[Value], limits: TrackingLimits) -> Result<TrackedRow, StorageError> {
    let [path, mode, Value::Integer(rid), Value::Integer(removed)] = row else {
        return Err(StorageError::state("tracking inventory invalid"));
    };
    // `fossil rm` marks only a recorded row, and deletes the row of a pending addition.
    if *rid < 0 || !matches!(removed, 0 | 1) || (*removed == 1 && *rid == 0) {
        return Err(StorageError::state("tracking inventory invalid"));
    }
    let entry = pending_add_from_row(&[path.clone(), mode.clone()], limits)?;
    Ok(TrackedRow {
        path: entry.path,
        recorded: *rid != 0,
        removed: *removed == 1,
    })
}

/// Decode one bounded exact raw pathname/provider mode result.
/// # Arguments
/// * `row` - Provider-owned row after complete scalar/text preflight.
/// * `limits` - Complete pathname and component ceilings.
/// # Returns
/// Owned validated pending-add facts.
/// # Errors
/// Refuses malformed types/shapes, invalid UTF-8, invalid paths and unsupported modes.
fn pending_add_from_row(row: &[Value], limits: TrackingLimits) -> Result<PendingAdd, StorageError> {
    let [Value::Blob(bytes), Value::Integer(mode)] = row else {
        return Err(StorageError::state("tracking inventory invalid"));
    };
    let path = std::str::from_utf8(bytes)
        .map_err(|error| StorageError::caused("tracking pathname is not UTF-8", error))?;
    capture::checked_path(path, limits)?;
    if !matches!(mode, 0 | 1) {
        return Err(StorageError::state("tracking mode invalid"));
    }
    Ok(PendingAdd {
        path: path.to_owned(),
        executable: *mode == 1,
    })
}

/// Apply the exact capture path policy to persisted scope membership.
/// # Arguments
/// * `path` - Canonical relative pathname.
/// * `limits` - Finite path and component bounds.
/// # Returns
/// Success for a supported path spelling.
/// # Errors
/// Refuses invalid limits, reserved paths and unsupported aliases.
pub(super) fn checked_scope_path(path: &str, limits: TrackingLimits) -> Result<(), StorageError> {
    capture::checked_path(path, limits)
}

#[cfg(test)]
mod boundary_controls {
    //! Check exact pending-row decoding and finite inventory admission.
    use super::*;
    /// Return finite descriptor and pathname bounds for direct provider controls.
    fn limits() -> TrackingLimits {
        TrackingLimits {
            paths: 4,
            path_bytes: 64,
            components: 4,
            retained_bytes: 64,
            io_buffer_bytes: 8,
        }
    }
    /// The alias check finds an equal path, a directory of a seen path and a path
    /// below one, and passes neighbours that only share a prefix.
    #[test]
    fn folded_alias_finds_equal_directory_and_below() {
        let names: BTreeSet<String> = ["a/b", "c"].map(String::from).into();
        for alias in ["a/b", "a", "c/d", "c/d/e"] {
            assert!(folded_alias(&names, alias), "{alias}");
        }
        for other in ["a.b", "a/bc", "a/c", "ab", "cd", "b"] {
            assert!(!folded_alias(&names, other), "{other}");
        }
    }
    /// A named `.gossil` directory, and a path in one, count in any letter case; a
    /// file named `.gossil` does not.
    #[test]
    fn a_named_gossil_directory_counts_at_any_depth() {
        for (path, directory) in [
            ("d/.gossil", true),
            ("d/.GoSsIl", true),
            ("d/.gossil/checkout.json", false),
            ("e/.Gossil/x/y", true),
            (".gossil/x", false),
        ] {
            assert!(gossil_directory(path, directory), "{path}");
        }
        for (path, directory) in [
            ("d/.gossil", false),
            ("d/gossil", true),
            ("d/.gossilx/y", false),
            (".", true),
        ] {
            assert!(!gossil_directory(path, directory), "{path}");
        }
    }
    /// A boolean setting reads as Fossil's `is_truth` reads it.
    #[test]
    fn truth_follows_fossil_is_truth() {
        for value in ["on", "YES", "True", "1", " 2", "-3", "+4x", "007"] {
            assert!(truth(value.as_bytes()), "{value}");
        }
        for value in ["off", "no", "false", "0", "", "x1", "- 1", "00", "onx"] {
            assert!(!truth(value.as_bytes()), "{value}");
        }
    }
    /// The admission of pending additions refuses a row that aliases another by case
    /// or as a directory of it.
    /// # Panics
    /// Panics if fixture setup fails or an aliased row passes.
    #[tokio::test]
    async fn added_files_admission_refuses_aliased_rows() {
        use crate::storage::{InitializeOptions, Limits};
        for alias in ["FIRST", "first/child"] {
            let temp = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(temp.path()).unwrap();
            let root = base.join("root");
            std::fs::create_dir(&root).unwrap();
            std::fs::write(root.join("first"), b"1").unwrap();
            let bounds = AdmissionLimits {
                content: Limits {
                    max_stored_bytes: 1 << 20,
                    max_output_bytes: 1 << 20,
                    max_total_stored_bytes: 64 << 20,
                    max_total_decoded_bytes: 64 << 20,
                },
                parser: crate::artifact::ParseLimits {
                    input_bytes: 1 << 20,
                    cards: 4096,
                    owned_bytes: 8 << 20,
                    entries: 4096,
                },
            };
            let mut owner = LocalOwnerRepository::initialize(
                &base.join("repo"),
                InitializeOptions {
                    repository_id: "0123456789abcdef0123456789abcdef01234567",
                    owner_id: "owner",
                    date: "2026-11-20T00:00:00",
                    user: b"Owner",
                    password: "secret",
                    sha1: false,
                    content_limits: bounds.content,
                    parse_limits: bounds.parser,
                },
            )
            .await
            .unwrap();
            let view = owner
                .register_checkout("work", &root, bounds)
                .await
                .unwrap();
            let view = owner
                .add_files("work", &["first"], &view, bounds, limits())
                .await
                .unwrap();
            let principal = &owner.principal;
            let mut tx = owner.store.begin_write().await.unwrap();
            tx.execute(&format!("INSERT INTO g_vfile SELECT checkout_id,2,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,'{alias}',origname,mhash,inode,ctime FROM g_vfile"))
                .await
                .unwrap();
            let pending = i64::try_from(view.pending_version).unwrap();
            assert_eq!(
                tx.validate_added_files(principal, "work", 1, pending, bounds)
                    .await
                    .unwrap_err()
                    .operation,
                "aliased native tracked path"
            );
            tx.rollback().await.unwrap();
        }
    }
    /// Decode tracked rows exactly, and refuse a forged removal mark, a negative RID and
    /// another shape.
    /// # Panics
    /// Panics if a decoder accepts a malformed row or decodes a valid one wrongly.
    #[test]
    fn tracked_rows_and_single_updates_are_exact() {
        let row = |rid, deleted| {
            vec![
                Value::Blob(b"a".to_vec()),
                Value::Integer(0),
                Value::Integer(rid),
                Value::Integer(deleted),
            ]
        };
        let decoded = |rid, deleted| {
            let row = tracked_row(&row(rid, deleted), limits()).unwrap();
            (row.path, row.recorded, row.removed)
        };
        assert_eq!(decoded(0, 0), ("a".into(), false, false));
        assert_eq!(decoded(5, 0), ("a".into(), true, false));
        assert_eq!(decoded(5, 1), ("a".into(), true, true));
        for bad in [row(-1, 0), row(0, 1), row(5, 2), row(5, -1), vec![]] {
            assert_eq!(
                tracked_row(&bad, limits()).unwrap_err().operation,
                "tracking inventory invalid"
            );
        }
        assert!(require_one_row(1).is_ok());
        for count in [0, 2] {
            assert_eq!(
                require_one_row(count).unwrap_err().operation,
                "tracking checkout changed"
            );
        }
    }
    /// Refuse a missing or malformed owner binding before opening a root.
    /// # Panics
    /// Panics if fixture SQL fails or a bad binding opens a root.
    #[tokio::test]
    async fn tracking_root_refuses_bad_owner_bindings() {
        use crate::storage::{Limits, LocalStore};
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        // A store in memory has no database file to protect, so tracking refuses it.
        assert_eq!(
            tx.tracking_protected_paths().unwrap_err().operation,
            "tracking requires disk provider"
        );
        tx.execute("CREATE TABLE g_checkout_owner(checkout_id TEXT,root_device,root_inode)")
            .await
            .unwrap();
        let mut work = crate::storage::content::Budget::new(Limits {
            max_stored_bytes: 16,
            max_output_bytes: 16,
            max_total_stored_bytes: 16,
            max_total_decoded_bytes: 8192,
        })
        .unwrap();
        for (insert, expected) in [
            (None, "tracking owner binding unavailable"),
            (Some("1,2"), "tracking owner binding invalid"),
            (Some("'x','2'"), "tracking root identity invalid"),
            (Some("'1','x'"), "tracking root identity invalid"),
        ] {
            tx.execute("DELETE FROM g_checkout_owner").await.unwrap();
            if let Some(values) = insert {
                tx.execute(&format!(
                    "INSERT INTO g_checkout_owner VALUES('work',{values})"
                ))
                .await
                .unwrap();
            }
            assert_eq!(
                tx.open_tracking_root("work", Path::new("/"), &mut work)
                    .await
                    .err()
                    .unwrap()
                    .operation,
                expected
            );
        }
        tx.rollback().await.unwrap();
    }
    /// Refuse ambiguous update counts and malformed pending-row shapes or modes.
    /// # Panics
    /// Panics if a decoder accepts malformed input or returns the wrong error.
    #[test]
    fn pending_provider_decoders_are_exact() {
        assert!(require_pending_update(1).is_ok());
        for count in [0, 2] {
            assert_eq!(
                require_pending_update(count).unwrap_err().operation,
                "tracking checkout changed"
            );
        }
        for row in [vec![], vec![Value::Text("path".into()), Value::Integer(0)]] {
            assert_eq!(
                pending_add_from_row(&row, limits()).unwrap_err().operation,
                "tracking inventory invalid"
            );
        }
        assert_eq!(
            pending_add_from_row(
                &[Value::Blob(b"path".to_vec()), Value::Integer(2)],
                limits()
            )
            .unwrap_err()
            .operation,
            "tracking mode invalid"
        );
    }
    /// Refuse zero inventory bounds and invalid stored scalar types before decoding.
    /// # Panics
    /// Panics if fixture SQL fails or the reader accepts invalid limits or scalars.
    #[tokio::test]
    async fn private_reader_refuses_zero_limits_and_invalid_scalars() {
        let mut store = crate::storage::LocalStore::open_inner(Path::new(":memory:"), false)
            .await
            .unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let mut zero = limits();
        zero.paths = 0;
        assert_eq!(
            tx.read_pending_adds("work", zero)
                .await
                .unwrap_err()
                .operation,
            "tracking limits must be nonzero"
        );
        tx.execute("CREATE TABLE g_vfile(checkout_id TEXT,pathname TEXT,isexe INTEGER)")
            .await
            .unwrap();
        tx.execute("INSERT INTO g_vfile VALUES('work',NULL,0)")
            .await
            .unwrap();
        assert_eq!(
            tx.read_pending_adds("work", limits())
                .await
                .unwrap_err()
                .operation,
            "tracking inventory invalid"
        );
        tx.rollback().await.unwrap();
    }
    /// Inventory work remains cumulative, and malformed aggregates never become allocations.
    #[tokio::test]
    async fn tracking_inventory_charge_refuses_bad_shape_and_early_exhaustion() {
        use crate::storage::content::Budget;
        use crate::storage::{Limits, LocalStore};
        let limits = Limits {
            max_stored_bytes: 16,
            max_output_bytes: 16,
            max_total_stored_bytes: 16,
            max_total_decoded_bytes: 8192,
        };
        for rows in [vec![], vec![vec![], vec![]]] {
            assert_eq!(
                charge_tracking_rows(&rows, &mut Budget::new(limits).unwrap())
                    .unwrap_err()
                    .operation,
                "tracking work sizing unavailable"
            );
        }
        assert_eq!(
            charge_tracking_rows(
                &[vec![Value::Null, Value::Integer(0)]],
                &mut Budget::new(limits).unwrap()
            )
            .unwrap_err()
            .operation,
            "tracking work sizing invalid"
        );
        for (count, bytes, expected) in [
            (-1, 0, "tracking work size overflow"),
            (0, -1, "tracking work size overflow"),
            (i64::MAX, i64::MAX, "tracking work overflow"),
        ] {
            assert_eq!(
                charge_tracking_rows(
                    &[vec![Value::Integer(count), Value::Integer(bytes)]],
                    &mut Budget::new(limits).unwrap()
                )
                .unwrap_err()
                .operation,
                expected
            );
        }
        let empty = vec![vec![Value::Integer(0), Value::Integer(0)]];
        let mut exact = Budget::new(limits).unwrap();
        charge_tracking_rows(&empty, &mut exact).unwrap();
        assert_eq!(
            charge_tracking_rows(&empty, &mut exact)
                .unwrap_err()
                .operation,
            "total decoded content limit"
        );
        let mut store = LocalStore::open_inner(":memory:", false).await.unwrap();
        let mut tx = store.begin_write().await.unwrap();
        let mut work = Budget::new(Limits {
            max_total_decoded_bytes: 259,
            ..limits
        })
        .unwrap();
        assert_eq!(
            tx.charge_tracking_inventory("work", &mut work)
                .await
                .unwrap_err()
                .operation,
            "total decoded content limit"
        );
        tx.rollback().await.unwrap();
    }
}
