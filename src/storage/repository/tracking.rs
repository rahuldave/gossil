//! Native Fossil-style pending additions on the existing checkout substrate.
//!
//! Additions use the head of the working copy, a public or a private check-in. A path
//! that a native compartment claims is tracked for that compartment, in the column
//! `compartment` of its row.
//! Recording checks every tracked pathname, including edits made without another add.
//! It reads each file whose size or time differs from its checkout record. An add
//! writes no scope. A commit records every tracked file on the branch of the head.
//!
//! ## Recommendations
//! Keep additions as native `g_vfile` rows with zero content RIDs. Next, qualify
//! reopen and atomic batch failure through the shared checkout admission path.
use super::restore_guard::{UnclaimedFile, UnclaimedKind, WorkingCopyFiles};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError, Value};
use crate::storage::WriteTransaction;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

/// The RID of the check-in of one compartment that one working copy shows, from the
/// row of `g_checkout_compartment`, as each row of a working file of that compartment
/// holds it in `vid`.
pub(super) const SHOWN_RID: &str = "SELECT coalesce((SELECT b.rid FROM g_checkout_compartment c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=?1 AND c.compartment_id=?2),0)";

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
    /// Track only the new working files that a native compartment claims, for the
    /// snapshot of `gos v change bind --head`. The add then ignores the named paths. It
    /// walks the top folder that each pattern of a native compartment names, takes the path
    /// of a pattern with no `/` and no wildcard, and walks the root for each other
    /// pattern. It leaves out each other path and every path below `.git`. Over a Git
    /// worktree it refuses no path.
    pub compartments_only: bool,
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

/// A new top-level folder or working file that `add .` held back on a shared branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldPath {
    /// The name at the root of the working copy, such as `scratch` or `notes.txt`.
    pub name: String,
    /// Whether the name is a folder, with new working files below it.
    pub folder: bool,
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
    /// The branch of the head of the working copy, `trunk` for the root.
    pub branch: String,
    /// The new top-level folders and working files that the walk of `.` held back on a
    /// shared branch, in name order, each once.
    pub held: Vec<HeldPath>,
    /// The new entries that a walk left out because a compartment claims them, in path
    /// order, each once.
    pub claimed: Vec<ClaimedPath>,
}

/// A new entry that a walk left out because a compartment claims it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedPath {
    /// The path of the entry, relative to the root. A name that is not UTF-8 shows each
    /// invalid byte as U+FFFD.
    pub path: String,
    /// The compartment, or `None` for a default agent pattern that no compartment holds.
    pub compartment: Option<String>,
    /// The pattern that claims the path.
    pub pattern: String,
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

/// Give the top-level folder of a path, or `None` for a working file at the root.
/// # Arguments
/// * `path` - A path from the root, such as `src/a.rs`.
/// # Returns
/// The first part of the path, such as `src`, when the path has a folder.
pub(super) fn top_folder(path: &str) -> Option<&str> {
    path.split_once('/').map(|(top, _)| top)
}

/// Find the top-level name that holds back a new path on a shared branch, by the one rule
/// that the walk of `.` of [`LocalOwnerRepository::add_paths`] and `gos v land` share.
///
/// A path that the branch does not track yet is held back unless it lies below a
/// top-level folder that the branch tracks. So each new working file at the root is held
/// back, and so is each new top-level folder. Names compare byte for byte, with no case
/// folding. The caller makes one exception, a first import, where the head holds no
/// working file. A first import takes every new working file.
/// # Arguments
/// * `path` - A path from the root that the branch does not track.
/// * `folders` - The top-level folders that the branch tracks, by [`top_folder`].
/// # Returns
/// The top-level name that holds the path back, and whether it is a folder, or `None`
/// when a tracked folder holds the path.
pub(super) fn held_top<'p>(path: &'p str, folders: &BTreeSet<&str>) -> Option<(&'p str, bool)> {
    match top_folder(path) {
        Some(top) if folders.contains(top) => None,
        Some(top) => Some((top, true)),
        None => Some((path, false)),
    }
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
    /// drops such a name, and Fossil's add also skips `.fos` at the root. Add also
    /// refuses a named file whose last name is that of a copy that `gos v backup`
    /// makes, such as `REPO.before-restore-TIME`, and a walk skips each such file,
    /// because each holds all private data.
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
    /// once. An add that names a path that [`LocalOwnerRepository::remove_files`]
    /// marked clears the mark, so the path is tracked again. That also advances the
    /// pending version once.
    ///
    /// Add reads no byte of a file. It looks at the size of each file, and refuses a
    /// file over the file ceiling, so it never tracks a file that commit refuses
    /// for its size.
    ///
    /// As `fossil add` does, the new checkout rows of one batch take the order of
    /// their paths, whatever the order of `paths`.
    /// Add creates no frozen staging snapshot, and writes no scope.
    ///
    /// Three rules of compartments with path patterns hold:
    ///
    /// - A path that a compartment claims, by
    ///   [`crate::compartment_paths::Claims`], goes on no code branch. Add tracks a path
    ///   that a private compartment claims for that compartment, in the column
    ///   `compartment` of its row, and a commit records it on the branch of the
    ///   compartment. A walk skips each new path that only a default pattern claims, and
    ///   reports it in [`AddOutcome::claimed`]. Add refuses such a named path, or one
    ///   whose folder it claims, unless it is a tracked working file. A tracked path
    ///   stays tracked when a later pattern claims it (decision 4).
    /// - On a shared branch, the walk of `.` adds new working files only below the
    ///   top-level folders that the working copy tracks. It gives each new top-level
    ///   folder or working file in [`AddOutcome::held`]. The tracked folders are those
    ///   of the head check-in and of every row. When the head holds no working file and
    ///   `rm` marks no row, the walk takes every new working file, as a first import.
    ///   Pending adds do not end the first import. On a private branch, the walk of `.`
    ///   adds every new working file, as `fossil add .` does.
    /// - When the root of the working copy holds `.git`, a folder or a file, Git holds
    ///   the code, and Gossil tracks only the paths of the private compartments there
    ///   (decision 9). Add refuses each other path there.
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
    /// the named file `.fos` at the root, a named copy of the repository that
    /// `gos v backup` made, and a file over the file ceiling. Refuses a
    /// named `.gossil` directory, and a named path in one, at any depth and in any
    /// letter case. The refusal names the path for an alias, and for a failed
    /// filesystem call in the walk, in the read of the facts of a file or in their
    /// final recheck. Refuses changed descriptors, exhausted bounds and SQL failures,
    /// invalid patterns when a path names a directory, and a compartment whose patterns
    /// cannot be read. Refuses a named new path that a compartment claims, and every path
    /// when the root holds `.git`. Each refusal is atomic.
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
                return Err(StorageError::state(format!(
                    "duplicate or aliased tracking path {path:?}: the command names it twice, or names another path that differs from it only in letter case"
                )));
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
            let tracked_folded: std::collections::BTreeMap<String, String> = existing.iter().filter(|entry|!entry.removed).map(|entry|(entry.path.to_ascii_lowercase(), entry.path.clone())).collect();
            // The settings of the walk are read only when a path names a directory, so
            // an add of named files reads no setting.
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // The paths that the compartments claim go on no code branch. A compartment
            // whose patterns cannot be read stops the add.
            let claims = tx.path_claims(&mut budget).await?;
            // The snapshot of `bind --head` names the root, and walks the folders that the
            // patterns of the native compartments name.
            let starts = if options.compartments_only {
                snapshot_starts(&claims, &pass)
            } else {
                Vec::new()
            };
            let paths: Vec<&str> = if options.compartments_only { starts.iter().map(String::as_str).collect() } else { paths.to_vec() };
            let paths = paths.as_slice();
            // Over a Git worktree, Git holds the code, and Gossil tracks only the paths of
            // the native compartments (decision 9). So add refuses, before any write, each
            // named path that no native compartment claims. The snapshot leaves each such
            // path out instead.
            if pass.git_worktree()? && !options.compartments_only {
                for path in paths {
                    let folder = *path != CHECKOUT_ROOT && matches!(pass.is_directory(path), Ok(true));
                    let native = *path != CHECKOUT_ROOT && claims.named(path, folder).map_err(StorageError::state)?.is_some_and(|claim| claim.id.is_some());
                    if !native {
                        let rest: Vec<&str> = std::iter::once(*path).chain(paths.iter().copied().filter(|other| other != path)).collect();
                        return Err(StorageError::state(git_refusal(&rest, folder, &claims)?));
                    }
                }
            }
            // The head names the branch of the working copy, and whether it is shared.
            let head = tx.query_bound("SELECT b.rid,EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid),CAST(coalesce((SELECT x.value FROM tagxref x JOIN tag t ON t.tagid=x.tagid WHERE x.rid=b.rid AND t.tagname='branch' AND x.tagtype>0),'trunk') AS BLOB) FROM blob b WHERE b.uuid=?1",vec![Value::Text(before.head.clone())]).await?;
            let [row] = head.as_slice() else {return Err(StorageError::state("tracking head unavailable"));};
            let [Value::Integer(rid), Value::Integer(private), Value::Blob(branch)] = row.as_slice() else {return Err(StorageError::state("tracking head invalid"));};
            let rid = *rid;
            let branch = String::from_utf8_lossy(branch).into_owned();
            // On a shared branch, the walk of `.` adds new working
            // files only below the top-level folders that the working copy tracks: those
            // of the head check-in and those of every row. The first import, which adds
            // every new working file, needs a head that holds no working file and no row
            // that `rm` marked. Pending adds do not end it. So a pending removal of every
            // tracked working file still holds back each new top-level name. The add reads
            // the head only for a walk of `.`.
            let mut head_folders = BTreeSet::new();
            let mut first = false;
            if *private == 0 && paths.contains(&CHECKOUT_ROOT) && !options.compartments_only {
                let mut parse = super::ParseWork::new(limits.parser)?;
                let (_, _, bytes) = tx.recorded_content(&self.principal, &before.head, &mut budget).await?;
                let manifest = super::recorded_history::parse_owned_recording_budgeted(&mut tx, bytes, &mut parse, &mut budget).await?;
                for file in manifest.files() {
                    if let Some(top) = top_folder(std::str::from_utf8(&file.name().bytes).map_err(|_| StorageError::state("tracking head path UTF-8"))?) {
                        head_folders.insert(top.to_owned());
                    }
                }
                first = manifest.files().is_empty() && removed.is_empty();
            }
            let limited = *private == 0 && !first;
            let mut folders: BTreeSet<&str> = existing.iter().filter_map(|entry| top_folder(&entry.path)).collect();
            folders.extend(head_folders.iter().map(String::as_str));
            // One lookup of each named path; a failed lookup counts as a file.
            let directories: Vec<bool> = paths.iter().map(|path| *path == CHECKOUT_ROOT || matches!(pass.is_directory(path), Ok(true))).collect();
            let rules = if directories.contains(&true) { Some(tx.walk_rules(options, tracking, Some(&claims)).await?) } else { None };
            // Fossil add.c add_cmd: each named file goes into sfile, and vfile_scan adds
            // each file below a named directory that vfile does not hold yet.
            let mut named = BTreeSet::new();
            let mut found = Vec::new();
            let mut from_root = Vec::new();
            for (path, directory) in paths.iter().zip(directories) {
                if gossil_directory(path, directory) {
                    // A walk never enters a `.gossil` directory, which holds the locator
                    // of a checkout, and a named path does not enter one either.
                    return Err(StorageError::state(format!(
                        "the path {path:?} is a .gossil directory or is in one, which holds the locator of a checkout"
                    )));
                }
                // A tracked path stays tracked when a later pattern claims it, and its add
                // changes nothing (decision 4). A path that a native compartment claims is
                // tracked for that compartment.
                if *path != CHECKOUT_ROOT && !known.contains(path) && !options.compartments_only
                    && let Some(claim) = claims.named(path, directory).map_err(StorageError::state)?
                    && claim.id.is_none()
                {
                    return Err(StorageError::state(claimed_refusal(path, claim)));
                }
                if let (true, Some(rules)) = (*path == CHECKOUT_ROOT, &rules) {
                    pass.walk("", rules, tracking, &mut budget, &mut from_root)?;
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
                } else if capture::backup_copy(path.rsplit('/').next().unwrap_or(path).as_bytes()) {
                    return Err(StorageError::state(format!(
                        "the path {path:?} names a copy of the repository that gos v backup made, which holds all private data; move it out of the checkout"
                    )));
                } else {
                    named.insert((*path).to_owned());
                }
            }
            let mut skipped = Vec::new();
            let mut chosen = named.clone();
            let mut held = std::collections::BTreeMap::new();
            let mut claimed = Vec::new();
            // The walks of named directories come first, so a path that one of them or a
            // named file takes is never held back by the walk of `.`.
            for (entry, root_walk) in found.into_iter().map(|entry| (entry, false)).chain(from_root.into_iter().map(|entry| (entry, true))) {
                match entry {
                    capture::Found::File(path) => {
                        if known.contains(path.as_str()) || chosen.contains(&path) {
                            continue;
                        }
                        // A working file of a compartment goes on the branch of its
                        // compartment, so the rule of the shared branch does not hold it.
                        let owned = claims.named(&path, false).map_err(StorageError::state)?.is_some_and(|claim| claim.id.is_some());
                        // The snapshot takes only the working files of the compartments, and
                        // never a path below `.git`.
                        if options.compartments_only && (!owned || below_git(&path)) {
                            continue;
                        }
                        if root_walk && limited && !owned
                            && let Some((top, folder)) = held_top(&path, &folders)
                        {
                            held.insert(top.to_owned(), folder);
                            continue;
                        }
                        chosen.insert(path);
                    }
                    capture::Found::Skipped(path, reason, exact) => skipped.push((SkippedPath { path, reason }, exact)),
                    // A tracked working file that a pattern claims stays tracked, and the
                    // walk says nothing of it.
                    capture::Found::Claimed(path, exact, folder, compartment, pattern) => {
                        if folder || !known.contains(path.as_str()) {
                            claimed.push((ClaimedPath { path, compartment, pattern }, exact));
                        }
                    }
                }
            }
            let held: Vec<HeldPath> = held.into_iter().map(|(name, folder)| HeldPath { name, folder }).collect();
            // The order of a directory depends on the filesystem, so give the path order.
            skipped.sort_by(|left, right| (&left.0.path, &left.1).cmp(&(&right.0.path, &right.1)));
            // Two named directories can overlap, as `.` and `d` do, so one entry can be
            // found twice; it is reported once. The exact path tells apart two names
            // that are not UTF-8 and so look the same.
            skipped.dedup_by(|left, right| left.1 == right.1);
            let skipped: Vec<SkippedPath> = skipped.into_iter().map(|(entry, _)| entry).collect();
            claimed.sort_by(|left, right| (&left.0.path, &left.1).cmp(&(&right.0.path, &right.1)));
            claimed.dedup_by(|left, right| left.1 == right.1);
            let claimed: Vec<ClaimedPath> = claimed.into_iter().map(|(entry, _)| entry).collect();
            // No new path, named or found by a walk, and no path that rm marked and this
            // add tracks again, may alias a path that stays tracked or another such path,
            // by case or as a directory of it. The check comes before any file is observed.
            let mut folded = tracked_folded;
            for path in chosen.iter().filter(|path| !known.contains(path.as_str()) || removed.contains(path.as_str())) {
                let lower = path.to_ascii_lowercase();
                if let Some(other) = alias_of(&folded, &lower) {
                    return Err(StorageError::state(aliased(path, other)));
                }
                folded.insert(lower, path.clone());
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
                // chnged=deleted=islink=0. No content or event row is produced. A path
                // that a native compartment claims gets the ID of that compartment, and
                // the version of the check-in of that compartment that the working copy
                // shows, or 0 before its first.
                let [inode, ctime] = super::signature::Identity::values(stat.identity);
                let compartment = claims.named(path, false).map_err(StorageError::state)?.and_then(|claim| claim.id).map(str::to_owned);
                let vid = match &compartment {
                    None => Value::Integer(rid),
                    Some(id) => Value::Integer(super::recorded_history::scalar_i64(&tx.query_bound(SHOWN_RID, vec![Value::Text(checkout.into()), Value::Text(id.clone())]).await?)?),
                };
                let compartment = compartment.map_or(Value::Null, Value::Text);
                tx.execute_bound("INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) SELECT ?1,coalesce(max(id),0)+1,?2,0,0,?3,0,0,0,?4,?5,NULL,NULL,?6,?7,?8 FROM g_vfile WHERE checkout_id=?1",vec![Value::Text(checkout.into()),vid,Value::Integer(stat.mode),Value::Integer(stat.mtime),Value::Text(path.into()),inode,ctime,compartment]).await?;
                added.push(path.to_owned());
            }
            if total > existing.len() || restored > 0 {
            // An add advances the pending version once. A first check-in needs that step
            // before it.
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
            Ok(AddOutcome { view, added, skipped, branch, held, claimed })
        }.await;
        let result = tx.record(result);
        tx.commit().await?;
        result
    }

    /// Stop tracking files, as `fossil rm` and `fossil forget` do, and leave each file on disk.
    ///
    /// A recorded path keeps its row with `deleted=1` until the next commit, which
    /// leaves it out of the manifest and then drops the row. A path that was added and
    /// never committed loses its row at once, as in Fossil. A path that is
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

    /// List every admitted tracked path, including recorded files and pending additions.
    ///
    /// It also lists the recorded paths that [`LocalOwnerRepository::remove_files`]
    /// marked, until the next commit drops them.
    /// # Arguments
    /// * `checkout` - Exact admitted checkout identity.
    /// * `limits` - Native admission ceilings of one artifact and one row.
    /// * `tracking` - Complete inventory and pathname ceilings.
    /// # Returns
    /// Canonical tracked paths in exact pathname order.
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
            tx.charge_tracking_inventory(checkout, &mut budget).await?;
            let rows = tx.read_tracking_rows(checkout, tracking).await?;
            Ok(rows.into_iter().map(|row| row.path).collect())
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
    /// Walk the root of one working copy, as `gos v add .` walks it with `--dotfiles`,
    /// and give each regular working file that no pattern claims and that the working
    /// copy does not track as recorded code, for the check of a restore.
    ///
    /// A working file that the walk finds and that no pattern claims is listed when it has
    /// no row or a pending add of the code. A row of the code that `gos v rm` marked is
    /// listed, claimed or not, because an add would clear the mark and keep the row of the
    /// code. A row of a compartment and a live recorded row of the code are left out. The
    /// walk reads no byte of a working file.
    /// # Arguments
    /// * `checkout` - Exact registered checkout.
    /// * `root` - Its registered root folder.
    /// * `tracking` - The path ceilings.
    /// * `budget` - Shared operation ledger.
    /// # Returns
    /// The working files to check, [`WorkingCopyFiles::GitWorktree`] when the root holds
    /// `.git`, or [`WorkingCopyFiles::Unreachable`] with the reason when the folder
    /// cannot be opened or walked.
    /// # Errors
    /// Refuses a compartment whose patterns cannot be read, a setting that cannot be read,
    /// and SQL failures.
    pub(super) async fn unclaimed_working_files(
        &mut self,
        checkout: &str,
        root: &Path,
        tracking: TrackingLimits,
        budget: &mut crate::storage::content::Budget,
    ) -> Result<WorkingCopyFiles, StorageError> {
        let claims = self.path_claims(budget).await?;
        let options = AddOptions {
            dotfiles: true,
            ..AddOptions::default()
        };
        let rules = self.walk_rules(&options, tracking, Some(&claims)).await?;
        let rows = self
            .query_bound(
                "SELECT CAST(pathname AS BLOB),rid,deleted,compartment IS NOT NULL FROM g_vfile WHERE checkout_id=?1",
                vec![Value::Text(checkout.into())],
            )
            .await?;
        let mut tracked = std::collections::BTreeMap::new();
        // Admission checks the types of `g_vfile`, so each column has its type here.
        for row in &rows {
            let integer = |index: usize| {
                row.get(index)
                    .and_then(Value::as_integer)
                    .copied()
                    .unwrap_or_default()
            };
            let path = row.first().and_then(Value::as_blob).map_or(&[][..], |b| b);
            let kind = match (integer(3) != 0, integer(2) != 0, integer(1) == 0) {
                (true, _, _) => None,
                (false, true, _) => Some(UnclaimedKind::Removed),
                (false, false, true) => Some(UnclaimedKind::PendingAdd),
                (false, false, false) => None,
            };
            tracked.insert(String::from_utf8_lossy(path).into_owned(), kind);
        }
        let opened = match self.open_tracking_root(checkout, root, budget).await {
            Ok(opened) => opened,
            Err(error) => return Ok(WorkingCopyFiles::Unreachable(error.to_string())),
        };
        let protected = self.tracking_protected_paths()?;
        let protected: Vec<&Path> = protected.iter().map(PathBuf::as_path).collect();
        let guard = self.tracking_guard(&opened)?;
        let pass = capture::Pass::guarded(&opened, &protected, &guard)?;
        let walked = pass.git_worktree().and_then(|git| {
            if git {
                return Ok(None);
            }
            let mut found = Vec::new();
            pass.walk("", &rules, tracking, budget, &mut found)?;
            Ok(Some(found))
        });
        let found = match walked {
            Ok(Some(found)) => found,
            Ok(None) => return Ok(WorkingCopyFiles::GitWorktree),
            Err(error) => return Ok(WorkingCopyFiles::Unreachable(error.to_string())),
        };
        // The walk gives a working file that a native compartment claims as a file, since
        // add tracks it for that compartment, so the claims leave it out here.
        let mut files = Vec::new();
        for entry in found {
            let capture::Found::File(path) = entry else {
                continue;
            };
            let kind = match tracked.get(&path) {
                None => UnclaimedKind::Untracked,
                Some(Some(UnclaimedKind::PendingAdd)) => UnclaimedKind::PendingAdd,
                _ => continue,
            };
            if claims
                .named(&path, false)
                .map_err(StorageError::state)?
                .is_none()
            {
                files.push(UnclaimedFile { path, kind });
            }
        }
        // A row of the code that rm marked is listed, claimed or not, when its working file
        // is there: an add clears the mark and keeps the row of the code, because a tracked
        // path stays tracked (decision 4).
        for (path, kind) in &tracked {
            if *kind == Some(UnclaimedKind::Removed)
                && matches!(pass.is_file_or_directory(path), Ok(true))
            {
                files.push(UnclaimedFile {
                    path: path.clone(),
                    kind: UnclaimedKind::Removed,
                });
            }
        }
        files.sort_by(|left, right| left.path.cmp(&right.path));
        files.dedup();
        Ok(WorkingCopyFiles::Files(files))
    }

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
    /// The rules also hold the claims of the compartments, which keep their paths out of
    /// the walk.
    /// # Arguments
    /// * `options` - The options of the add.
    /// * `tracking` - The path ceiling, which bounds each path that a pattern matches.
    /// * `claims` - The paths that the compartments claim, or `None` for rules that
    ///   claim no path.
    /// # Returns
    /// The dot-file rule and the parsed patterns.
    /// # Errors
    /// Refuses a list over 1 MiB or of more than 65,536 patterns, and SQL failures.
    pub(super) async fn walk_rules<'a>(
        &mut self,
        options: &AddOptions,
        tracking: TrackingLimits,
        claims: Option<&'a crate::compartment_paths::Claims>,
    ) -> Result<capture::WalkRules<'a>, StorageError> {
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
            claims,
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

    /// Give the path of the database of the store, as SQLite opened it.
    /// # Returns
    /// The resolved path of the database.
    /// # Errors
    /// Refuses a store with no database file, and a file whose identity changed.
    pub(super) fn tracking_database(&self) -> Result<PathBuf, StorageError> {
        Ok(self.tracking_identity()?.provider()?.0.to_path_buf())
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

/// Find the path that a new path aliases, as [`folded_alias`] says.
/// # Arguments
/// * `names` - The folded paths seen so far, each with its spelling.
/// * `folded` - The folded path to check.
/// # Returns
/// The spelling of a seen path that `folded` equals, is a directory of, or lies below.
fn alias_of<'a>(
    names: &'a std::collections::BTreeMap<String, String>,
    folded: &str,
) -> Option<&'a str> {
    let below = format!("{folded}/");
    names
        .get(folded)
        .or_else(|| {
            names
                .range(below.clone()..)
                .next()
                .filter(|(next, _)| next.starts_with(&below))
                .map(|(_, path)| path)
        })
        .or_else(|| {
            folded
                .match_indices('/')
                .find_map(|(end, _)| names.get(&folded[..end]))
        })
        .map(String::as_str)
}

/// Refuse a new path that aliases another.
/// # Arguments
/// * `path` - The new path.
/// * `other` - The path that it aliases.
/// # Returns
/// The refusal, which names both paths and the ways out.
fn aliased(path: &str, other: &str) -> String {
    format!(
        "aliased tracked path {path:?}: it differs from {other:?} only in letter case, or one names a directory of the other, and a checkout on macOS or Windows holds one file for both. Add tracks neither: rename one of them, or leave one out with --ignore"
    )
}

/// Refuse a named new path that a compartment claims.
/// # Arguments
/// * `path` - The named path.
/// * `claim` - The pattern that claims it, or one of its folders.
/// # Returns
/// The refusal, which names the path, the compartment and its pattern, and what to do.
fn claimed_refusal(path: &str, claim: crate::compartment_paths::Claim<'_>) -> String {
    format!(
        "add refuses {path:?}: {}. {}",
        super::path_roles::owner_words(claim),
        super::path_roles::next_words(claim)
    )
}

/// Give the folders that the snapshot of `bind --head` walks.
///
/// A pattern of a native compartment whose first part holds no wildcard and is followed by
/// `/` names that top folder, such as `.agents` for `.agents/*`. A pattern with no `/` and no
/// wildcard names its own path, such as `.notes.md`. Each other pattern needs the walk of
/// the root, which skips names that begin with `.`, as `add .` does. A name that differs
/// from the pattern only in letter case is not walked, and `.git` never is.
/// # Arguments
/// * `claims` - The claims of the compartments.
/// * `pass` - The pass of the add, which holds the root.
/// # Returns
/// Each folder that exists as a folder, each path of a pattern that exists as a regular
/// file or a folder, and `.` for the root, each once and in order.
fn snapshot_starts(
    claims: &crate::compartment_paths::Claims,
    pass: &capture::Pass<'_>,
) -> Vec<String> {
    let mut starts = BTreeSet::new();
    for pattern in claims.native_patterns() {
        let wild = |part: &str| part.is_empty() || part.contains(['*', '?', '[', '\\']);
        let (start, folder) = match pattern.split_once('/') {
            Some((top, _)) if !wild(top) => (top, true),
            None if !wild(pattern) => (pattern, false),
            _ => (CHECKOUT_ROOT, true),
        };
        let found = if folder {
            pass.is_directory(start)
        } else {
            pass.is_file_or_directory(start)
        };
        if start == CHECKOUT_ROOT || (!below_git(start) && matches!(found, Ok(true))) {
            starts.insert(start.to_owned());
        }
    }
    starts.into_iter().collect()
}

/// Say whether a path is `.git` or below it, in any letter case.
/// # Arguments
/// * `path` - A path from the root of the working copy.
/// # Returns
/// True for `.git` and each path below it.
fn below_git(path: &str) -> bool {
    path.split('/')
        .next()
        .is_some_and(|top| top.eq_ignore_ascii_case(".git"))
}

/// Refuse an add in a working copy whose root holds `.git`.
///
/// Git holds the code there, and Gossil tracks only the paths of the compartments
/// (decision 9), which wait for the branch of a compartment.
/// # Arguments
/// * `paths` - The named paths, at least one.
/// * `folder` - Whether the first path names a folder.
/// * `claims` - The paths that the compartments claim.
/// # Returns
/// The refusal of the first path, which says which of the two it is, and how many other
/// paths the add named.
/// # Errors
/// Refuses a path over 1 MiB.
fn git_refusal(
    paths: &[&str],
    folder: bool,
    claims: &crate::compartment_paths::Claims,
) -> Result<String, StorageError> {
    let first = paths.first().copied().unwrap_or(CHECKOUT_ROOT);
    let others = match paths.len().saturating_sub(1) {
        0 => String::new(),
        1 => " and 1 other path".to_owned(),
        more => format!(" and {more} other paths"),
    };
    let claim = if first == CHECKOUT_ROOT {
        None
    } else {
        claims.named(first, folder).map_err(StorageError::state)?
    };
    Ok(match claim {
        Some(claim) => format!(
            "add refuses {first:?}{others}: the root of this working copy holds .git, so Gossil tracks only the paths of the compartments here, and {}. {}",
            super::path_roles::owner_words(claim),
            super::path_roles::next_words(claim)
        ),
        None => format!(
            "add refuses {first:?}{others}: the root of this working copy holds .git, so Git holds the code of this working copy; commit it with git. Gossil tracks only the paths of the private compartments here, and records them on the private branch of each compartment"
        ),
    })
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
        let spelled: std::collections::BTreeMap<String, String> = [("a/b", "A/b"), ("c", "C")]
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .into();
        for (alias, other) in [("a/b", "A/b"), ("a", "A/b"), ("c/d", "C"), ("c/d/e", "C")] {
            assert!(folded_alias(&names, alias), "{alias}");
            assert_eq!(alias_of(&spelled, alias), Some(other), "{alias}");
        }
        for other in ["a.b", "a/bc", "a/c", "ab", "cd", "b"] {
            assert!(!folded_alias(&names, other), "{other}");
            assert_eq!(alias_of(&spelled, other), None, "{other}");
        }
        let message = aliased("case.txt", "Case.txt");
        assert!(
            message.contains("\"case.txt\"") && message.contains("\"Case.txt\""),
            "{message}"
        );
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
