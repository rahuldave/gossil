//! Record the complete tracked working tree atomically on the branch of the head.
//!
//! ## Recommendations
//! Keep one head per working copy, and qualify this source with the accepted tracking
//! base.
use super::recorded_history::{
    BranchParent, BranchTip, Parents, ProjectionInput, Reach, RecordedCommit, RecordedFile,
    bounded_rows, bounded_scalar, native_name, parse_owned_recording_budgeted, scalar_i64,
};
use super::recording_deltas::{DeltaPlan, deltify_check_in};
use super::recording_manifest::{
    BranchStart, CardKind, CodeCard, ManifestFile, ManifestParent, PrivateManifestSpec,
    PrivateParents, build_private_manifest, check_private_manifest_floor,
};
use super::signature;
use super::tracking::{TrackingLimits, capture};
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError};

mod prepare;
use crate::storage::{WriteTransaction, content::Budget};
use libsql::Value;
use std::{collections::BTreeSet, path::Path};

/// Asks the write transaction of a command that gives no date to choose its date.
///
/// The date is the clock, or one millisecond after the newest check-in or control
/// artifact of the repository, when the clock does not pass that date. The date
/// follows each date that a check-in or a control artifact must follow, and no two
/// commands dated by the clock take the same date.
/// The transaction holds the write lock, so no other command can record a later date
/// before it commits, and a command dated this way never fails the check of the order
/// of the dates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockDate {
    /// Let the date pass when the newest date is more than one day after the clock.
    /// Without it the command refuses such a repository, and names the newest date.
    pub allow_future: bool,
}

/// Choose the date of a command dated by the clock, from the newest date of the
/// repository.
/// # Arguments
/// * `clock` - The clock date of the request, or `None` for a given date.
/// * `newest` - The Julian day of the newest check-in or control artifact, or 0.
/// # Returns
/// The chosen native date, or `None` when the request gives its own date.
/// # Errors
/// Refuses a newest date more than one day after the clock without `allow_future`.
pub(super) fn clock_date(
    clock: Option<ClockDate>,
    newest: f64,
) -> Result<Option<String>, StorageError> {
    clock
        .map(|clock| {
            crate::date_option::after_newest(
                crate::date_option::clock(),
                newest,
                clock.allow_future,
            )
            .map_err(StorageError::state)
        })
        .transpose()
}

/// Request an explicit recording of the complete tree. No field grants owner authority.
pub struct PrivateRecordingRequest<'a> {
    /// All six expected checkout facts from the admitted owner.
    pub expected: &'a CheckoutView,
    /// Duplicate-free exact set of every tracked path, including new additions, and
    /// without the paths that `rm` marked. It is empty when `rm` marked every path.
    pub paths: &'a [&'a str],
    /// Nonempty decoded UTF-8 native actor without NUL.
    pub actor: &'a [u8],
    /// Decoded UTF-8 comment without NUL. A `[` is stored as written. The actor and
    /// the comment together have at most 999,998,976 bytes.
    pub comment: &'a [u8],
    /// Native date token strictly later than every manifest parent. The commit does
    /// not read it when `clock` is set.
    pub date: &'a [u8],
    /// Date the commit by the clock in its write transaction, as [`ClockDate`] says,
    /// in place of `date`. `None` keeps `date` and its refusals.
    pub clock: Option<ClockDate>,
    /// Read and hash every tracked file, as Fossil's `commit --hash` does. When it is
    /// `false`, a file whose size, modification time, inode and change time equal its
    /// checkout record is not read, unless that record is racy. See `docs/native-storage.md`.
    pub hash_every_file: bool,
}

/// Report the durable recording result. `NoChange` creates no receipt or check-in. It
/// stores only the new time of each file that it read and found unchanged, and the racy
/// stamp.
#[derive(Debug)]
pub enum PrivateRecordingOutcome {
    /// Checked unchanged bytes and modes, with the exact admitted view retained.
    NoChange {
        /// Exact admitted view, with unchanged heads and mutation counters.
        view: CheckoutView,
    },
    /// A newly committed full manifest and its refreshed owner view.
    Recorded {
        /// Refreshed admitted view after the changed transaction commits.
        view: CheckoutView,
        /// Full native identity of the newly committed manifest: an S on a shared
        /// branch, or a W on a private branch.
        native_name: String,
        /// True for a private check-in W, and false for a public check-in S.
        private: bool,
        /// The tracked paths whose content differs from the same path in the parent,
        /// in pathname order. They are the files that this check-in stored. A path that
        /// the check-in removes is not in the list. For a commit of an S they are the
        /// paths whose bytes it publishes.
        changed: Vec<String>,
        /// The check-in C of each private compartment whose working files changed, which
        /// the same transaction recorded after the code check-in.
        compartments: Vec<CompartmentCheckIn>,
        /// Each compartment whose later check-ins the commit took in first.
        taken: Vec<super::take_in::TakenIn>,
        /// Why the writes of the working files that the commit took in stopped, after
        /// the commit was recorded. The next write command finishes them.
        stopped: Option<String>,
        /// The point of the change of the commit, when the commit wrote one.
        point: Option<super::change_commit::CommittedPoint>,
        /// True when `--tag` tags the new check-in, and a later commit of notes alone or
        /// a capture there can change the notes that the tag gives, by the rule of
        /// `tag add` (CBR-03).
        unfixed_notes: bool,
    },
    /// The check-in C of each private compartment whose working files changed, when the
    /// working files of the code did not change. The head of the working copy stays.
    Compartments {
        /// Refreshed admitted view after the transaction commits.
        view: CheckoutView,
        /// Each new check-in C, in the order of the registry ID of its compartment.
        compartments: Vec<CompartmentCheckIn>,
        /// Each compartment whose later check-ins the commit took in first.
        taken: Vec<super::take_in::TakenIn>,
        /// Why the writes of the working files that the commit took in stopped, after
        /// the commit was recorded. The next write command finishes them.
        stopped: Option<String>,
        /// The point of the change of the commit, when the commit wrote one.
        point: Option<super::change_commit::CommittedPoint>,
    },
}

impl PrivateRecordingOutcome {
    /// Note how the take-in of a commit that recorded a check-in ended its writes. Only
    /// such a commit writes the journal of a take-in, so a commit with nothing to record
    /// keeps its outcome.
    /// # Arguments
    /// * `stop` - Why the writes stopped, or `None`.
    /// * `view` - The view after the writes, or `None` when the commit could not read it.
    ///   The outcome then keeps the view of the commit.
    fn note_take_in(&mut self, stop: Option<String>, view: Option<CheckoutView>) {
        match self {
            Self::Recorded {
                view: shown,
                stopped,
                ..
            }
            | Self::Compartments {
                view: shown,
                stopped,
                ..
            } => {
                *stopped = stop;
                if let Some(view) = view {
                    *shown = view;
                }
            }
            Self::NoChange { .. } => (),
        }
    }
}

/// One private check-in C on the branch `gossil-compartment/ID` of a native compartment,
/// which a commit recorded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompartmentCheckIn {
    /// The registry ID of the compartment: 32 letters from `k` to `z`.
    pub compartment: String,
    /// The name of the compartment.
    pub name: String,
    /// The full hash of the check-in C.
    pub native_name: String,
    /// The paths whose content differs from the same path in the parent C, in pathname
    /// order.
    pub changed: Vec<String>,
}

impl LocalOwnerRepository {
    /// Record every tracked file on the branch of the head of the working copy, in one
    /// checked transaction.
    ///
    /// The new check-in has the head as its one parent. A public head gives a public
    /// check-in S on its shared branch, and a private head a private check-in W on its
    /// private branch. The head must be the open leaf of its branch.
    ///
    /// The manifest leaves out each path that [`LocalOwnerRepository::remove_files`]
    /// marked, and the commit writes Fossil's removal `mlink` row for it and drops its
    /// tracked row.
    ///
    /// The commit does not read a file whose size and whole-second modification time
    /// equal its checkout record, as Fossil's `vfile_check_signature` does, unless the
    /// record is racy or [`PrivateRecordingRequest::hash_every_file`] is set. Such a
    /// file keeps the hash of the parent check-in. A file of the recorded size whose
    /// time differs is read through the same open and hashed, and keeps its version
    /// when its bytes are unchanged.
    ///
    /// A commit with no change builds a manifest with no file, to check the actor, the
    /// comment and the date. It then stores the new time of each file that it read and
    /// found unchanged. When it read a file, it also stores the racy stamp in the row
    /// `racy-stamp` of `g_vvar`. The racy stamp is the second at which the commit began.
    /// Before it ends, it checks again each file that it read.
    ///
    /// A commit that records a check-in stores the stamp too, and checks every file
    /// again before it commits.
    ///
    /// The commit stores each new version in full. Then it stores the old version of
    /// each changed file, and the parent manifest, as a Fossil delta against the new
    /// one, as `fossil commit` does. It reads each rewritten artifact back before the
    /// transaction commits.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `request` - Explicit complete set, metadata and all six expectations.
    /// * `limits` - Native content ceilings of one file and parser ceilings of one
    ///   artifact. The total content ceilings are not used.
    /// * `tracking` - Complete path, descriptor and one-file working-byte ceilings.
    /// # Returns
    /// A durable recorded result, or [`PrivateRecordingOutcome::NoChange`] with unchanged
    /// history, heads and counters.
    /// # Errors
    /// Rejects a changed owner or checkout, a head that is not the open leaf of its
    /// branch, partial sets, malformed metadata, and a tracked file that is missing
    /// from the checkout, which the refusal names. Rejects an actor and a comment of more than 999,998,976 bytes
    /// together before it opens a transaction, since one `event` row holds both.
    /// Rejects a manifest over the parser input ceiling of `limits`. When the smallest
    /// manifest that the tracked paths can give is already over it, the refusal comes
    /// before the first read; otherwise it comes after the reads, with the exact size.
    ///
    /// Also rejects corrupt history, a delta that does not read back, descriptor
    /// drift, exhausted bounds and SQL failures. Rejects the commit with `recording clock
    /// invalid` when the clock of the database gives no real day that a Unix second can
    /// hold. Each refusal changes nothing.
    /// # Examples
    /// ```no_run
    /// use gossil::storage::{AdmissionLimits, CheckoutView, LocalOwnerRepository,
    ///     PrivateRecordingOutcome, PrivateRecordingRequest, StorageError, TrackingLimits};
    /// async fn record(owner: &mut LocalOwnerRepository, view: &CheckoutView,
    ///     admission: AdmissionLimits, tracking: TrackingLimits)
    ///     -> Result<PrivateRecordingOutcome, StorageError> {
    ///     owner.commit_private_tracked_files(&view.checkout_id,
    ///         PrivateRecordingRequest { clock: None, expected: view, paths: &["notes.txt"],
    ///             actor: b"Owner", comment: b"save notes",
    ///             date: b"2026-11-20T00:00:01", hash_every_file: false },
    ///         admission, tracking).await
    /// }
    /// ```
    pub async fn commit_private_tracked_files(
        &mut self,
        checkout: &str,
        request: PrivateRecordingRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        self.record_tracked_files(
            checkout,
            request,
            CommitOptions::default(),
            limits,
            tracking,
        )
        .await
    }

    /// Commit the tracked files with the options of `fossil commit` for a new branch, a
    /// close of the branch, and a dry run.
    ///
    /// A commit with a branch starts a private branch W, as
    /// `fossil commit --private --branch` does. It follows the head of the working
    /// copy, which may be any check-in, so a fork of a branch takes a name. With
    /// [`CommitOptions::shared`] it starts a shared branch instead. Its first check-in S
    /// follows the public head of the working copy, and has the T cards of
    /// `fossil commit --branch`. With `close` the new check-in has the card
    /// `T +closed *`, so its branch is closed.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `request` - The request of the commit.
    /// * `options` - The new branch, the close and the dry run.
    /// * `limits` - The ceilings of one file, artifact and row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The outcome of the commit.
    /// # Errors
    /// The refusals of [`Self::commit_private_tracked_files`], a name that the branch
    /// name rules refuse, and the name of an open branch. It also refuses a shared
    /// branch from a private check-in, a shared branch without a name, a close of `trunk`, and a
    /// commit against a closed leaf.
    pub async fn commit_with_options(
        &mut self,
        checkout: &str,
        request: PrivateRecordingRequest<'_>,
        options: CommitOptions<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        self.record_tracked_files(checkout, request, options, limits, tracking)
            .await
    }

    /// Run a whole commit, as [`Self::commit_private_tracked_files`] does, and roll its
    /// transaction back, as Fossil's `commit --dry-run` does.
    ///
    /// The result names the check-in that the commit would record and the paths that it
    /// would store. The repository keeps every row. The dry run stores no check-in, no
    /// receipt, and not the time of a file that the commit read.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `request` - The request of the commit.
    /// * `limits` - The ceilings of one file, artifact and row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// [`PrivateRecordingOutcome::Recorded`] with the unchanged view, or
    /// [`PrivateRecordingOutcome::NoChange`].
    /// # Errors
    /// Each refusal of the commit.
    pub async fn dry_run_tracked_files(
        &mut self,
        checkout: &str,
        request: PrivateRecordingRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        let options = CommitOptions {
            dry_run: true,
            ..CommitOptions::default()
        };
        self.record_tracked_files(checkout, request, options, limits, tracking)
            .await
    }

    /// Record, or with `dry_run` build and roll back, one commit of the tracked files.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `request` - The request of the commit.
    /// * `options` - The new branch of `commit --branch`, the close of
    ///   `commit --close`, and the dry run, which rolls the transaction back at the end.
    /// * `limits` - The ceilings of one file, artifact and row.
    /// * `tracking` - The path ceilings.
    /// # Returns
    /// The outcome of the commit.
    /// # Errors
    /// The refusals of [`Self::commit_private_tracked_files`].
    #[allow(
        clippy::too_many_lines,
        reason = "one commit reads, stores and records the tracked files in one transaction"
    )]
    async fn record_tracked_files(
        &mut self,
        checkout: &str,
        request: PrivateRecordingRequest<'_>,
        options: CommitOptions<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        let CommitOptions {
            branch: new_branch,
            shared: shared_start,
            close,
            tags: wanted_tags,
            dry_run,
            compartment,
            compartments_only,
            change,
        } = options;
        if compartments_only && change.is_some() {
            return Err(StorageError::state(
                "the snapshot of change bind --head writes no point of its own",
            ));
        }
        if shared_start && new_branch.is_none() {
            return Err(StorageError::state(
                "a commit starts a shared branch only with a name; give --branch NAME",
            ));
        }
        // The tags of `commit --tag`, sorted, each once and each a name that Gossil may
        // create.
        let mut tags: Vec<String> = Vec::with_capacity(wanted_tags.len());
        for tag in wanted_tags {
            super::private_branch::new_tag_name(tag)?;
            if tags.iter().any(|known| known == tag) {
                return Err(StorageError::state(format!(
                    "the tag {tag:?} is given twice; give each --tag once"
                )));
            }
            tags.push((*tag).to_owned());
        }
        tags.sort_unstable();
        let tags = tags.as_slice();
        // Ceilings bound each file, artifact and row, not the whole command, so the cost
        // of a commit follows the count and size of the tracked files.
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        if request.actor.is_empty()
            || request.actor.contains(&0)
            || request.comment.contains(&0)
            || std::str::from_utf8(request.actor).is_err()
            || std::str::from_utf8(request.comment).is_err()
        {
            return Err(StorageError::state("unsupported recording request"));
        }
        fits_event_row(request.actor.len(), request.comment.len())?;
        if request.paths.len() > tracking.paths {
            return Err(StorageError::state(format!(
                "the checkout tracks {} files, more than the {} files that one checkout may track",
                request.paths.len(),
                tracking.paths
            )));
        }
        // Commit refuses the same files that add refuses, with the same message.
        let largest = tracking
            .retained_bytes
            .min(u64::from(limits.content.max_output_bytes));
        let mut unique = BTreeSet::new();
        for path in request.paths {
            capture::checked_path(path, tracking)?;
            work.charge_decoded(path.len().saturating_add(64))?;
            if !unique.insert(*path) {
                return Err(StorageError::state("duplicate recording path"));
            }
            work.charge_decoded(path.len())?;
        }
        // Read, hash and compress the files, and make the deltas of their old versions,
        // before the write lock. The transaction below takes each result in place of a
        // read, and its final recheck proves that the file kept the facts of that read.
        #[cfg(test)]
        let enabled = PREPARE.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let enabled = true;
        // A commit of one part reads its working files under the write lock, since the
        // preparation reads every tracked working file.
        let mut prepared = if enabled && compartment.is_none() && !compartments_only {
            self.prepare_commit(
                checkout,
                request.expected,
                request.paths,
                request.hash_every_file,
                limits,
                tracking,
            )
            .await
        } else {
            None
        };
        #[cfg(test)]
        if let Some(step) = AFTER_PREPARE.with(std::cell::Cell::take) {
            step();
        }
        loop {
            // Set when the final recheck refuses a file that the preparation read, which
            // changed after that read. The commit then runs once more without the
            // preparation, as it did before the preparation existed.
            let mut stale = false;
            // The facts of each untracked working file that a take-in adopted, when the
            // commit wrote the journal of a take-in.
            let mut journal: Option<super::update::Hints> = None;
            let mut tx = self.store.begin_write().await?;
            let result = async {
            // A commit dated by the clock takes its date under the write lock, after the
            // newest check-in and control artifact, so that no other command can take a
            // later date first, and no two dates of the clock are equal.
            let chosen = match request.clock {
                Some(_) => clock_date(request.clock, tx.latest_event_date(&mut work).await?)?,
                None => None,
            };
            let request = PrivateRecordingRequest { date: chosen.as_deref().map_or(request.date, str::as_bytes), ..request };
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx.read_checkout_view_budgeted(&self.principal, checkout, &mut work).await?;
            if &before != request.expected { return Err(StorageError::state("recording checkout changed")); }
            // Commit reads only the tip of each line and their parents, so its cost does
            // not grow with the history. It checks every fact of the tips that it builds
            // on, so it never stores a check-in whose own facts the full proof refuses.
            // It trusts the stored content of the files that it carries forward.
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            // `--compartment` limits the commit to one part, the code or one compartment (D1
            // of the compartment addressing amendment). Each other part keeps its changes.
            let scope = tx.read_scope("commit", compartment, &mut work).await?;
            // The change of `--change`, or the current change of the working copy, before
            // any write, so that a change of a Git source refuses the commit at once.
            let chosen_change = match &change {
                Some(request) => tx.commit_change(&self.principal, checkout, request, &mut work).await?,
                None => None,
            };
            // The snapshot of `bind --head` records every compartment and not the code.
            let covers = |owner: Option<&str>| scope.covers(owner) && !(compartments_only && owner.is_none());
            let code_in = covers(None);
            if !code_in && (new_branch.is_some() || close || !tags.is_empty()) {
                return Err(StorageError::state(PART_OPTIONS));
            }
            let root = tx.public_root().await?;
            let walk = tx.walk_recorded_history(&self.principal, &root, limits, &mut work, &mut parse, Reach::Parent, Some(checkout)).await?;
            let trunk_tip = walk.trunk().clone();
            let width = limits.parser.input_bytes;
            // The one head of the working copy, and its branch. The root is on `trunk`.
            let head = if before.head == walk.shared.hash {
                walk.shared.clone()
            } else if before.head == trunk_tip.hash {
                trunk_tip.clone()
            } else {
                tx.recorded_version(&self.principal, &before.head, limits, &mut work, &mut parse).await?
            };
            let head_private = head.hash != walk.shared.hash && tx.artifact_is_private(&head.hash, &mut work).await?;
            let head_branch = tx.shared_branch_name(&walk.shared, &head, width, &mut work).await?;
            if shared_start && head_private {
                return Err(StorageError::state(format!("a private check-in cannot carry a public name: the working copy is at the private check-in {}, so a shared branch from it would publish its hash. Run gos v update with a shared version, such as trunk, then commit with --branch NAME --scope shared, or commit with --branch NAME alone to start a private branch", head.hash)));
            }
            // `--close` closes the branch of the new check-in, which is never `trunk`.
            if close && new_branch.is_none() && head_branch == "trunk" {
                return Err(StorageError::state("Gossil refuses to close trunk, because trunk keeps one tip that the name trunk selects. Commit without --close"));
            }
            // A commit with --branch starts a branch at the head. A commit without it
            // follows the head on its branch, which must be the open leaf.
            // A refusal of the open leaf, `would fork` or a closed leaf, is the inner error, which
            // a commit of the compartments alone may pass. Every other refusal stands.
            let modes: Result<(Option<BranchCommit>, Option<SharedCommit>), StorageError> = async { Ok::<_, StorageError>(Ok(match new_branch {
                Some(name) if shared_start => (None, Some(tx.shared_branch_start(&self.principal, &walk, &head.hash, name, limits, &mut work, &mut parse).await?)),
                Some(name) => (Some(tx.branch_start(&self.principal, &walk, &head.hash, name, limits, &mut work, &mut parse).await?), None),
                None if head_private => {
                    let name = &head_branch;
                    let tip = tx.own_leaf(&walk, &head.hash, name, true, width, &mut work).await?;
                    if tip.hash != head.hash {
                        return Ok(Err(StorageError::state(would_fork(&head.hash, &tip, &format!("private branch {name:?}"), open_line(&tip, &walk)))));
                    }
                    if tip.closed {
                        return Ok(Err(StorageError::state(closed_leaf(&head.hash, &tip, &walk))));
                    }
                    let first = tx.branch_checkin(&self.principal, &walk, &head.hash, name, limits, &mut work, &mut parse).await?;
                    (Some(BranchCommit { name: name.clone(), first, cancel: None }), None)
                }
                None if head_branch == "trunk" => {
                    // As in Fossil, a commit at any open leaf makes no new fork, so one
                    // at the leaf of a fork of `trunk` is not refused.
                    if head.hash != trunk_tip.hash && !tx.open_public_leaf(head.rid, &mut work).await? {
                        let tip = BranchTip { rid: trunk_tip.rid, hash: trunk_tip.hash.clone(), name: String::new(), closed: false, private: false };
                        return Ok(Err(StorageError::state(would_fork(&head.hash, &tip, "branch trunk", None))));
                    }
                    (None, None)
                }
                None => {
                    let name = &head_branch;
                    let mut tip = tx.own_leaf(&walk, &head.hash, name, false, width, &mut work).await?;
                    // A commit at the open leaf of a fork of the branch makes no new fork.
                    if tip.hash != head.hash && tx.open_public_leaf(head.rid, &mut work).await? {
                        tip = BranchTip { rid: head.rid, hash: head.hash.clone(), name: name.clone(), closed: false, private: false };
                    }
                    if tip.hash != head.hash {
                        return Ok(Err(StorageError::state(would_fork(&head.hash, &tip, &format!("shared branch {name:?}"), open_line(&tip, &walk)))));
                    }
                    if tip.closed {
                        return Ok(Err(StorageError::state(closed_leaf(&head.hash, &tip, &walk))));
                    }
                    let parent = tx.branch_checkin(&self.principal, &walk, &head.hash, name, limits, &mut work, &mut parse).await?;
                    (None, Some(SharedCommit { name: name.clone(), parent, cancel: None }))
                }
            })) }.await?;
            // A commit that records only the working files of a compartment writes no code
            // check-in, so a refusal of the code branch, such as a head that is not the
            // open leaf of its branch, waits until the commit knows whether the code
            // changed. A commit with an option of the code branch refuses at once.
            let code_options = new_branch.is_some() || close || !tags.is_empty();
            let (branch_mode, shared_mode, deferred) = match modes {
                Ok((branch_mode, shared_mode)) => (branch_mode, shared_mode, None),
                Err(error) if !code_options => (None, None, Some(error)),
                Err(error) => return Err(error),
            };
            // Over a Git worktree a commit of one compartment writes no code check-in, so
            // the code branch cannot refuse it. In Gossil alone each C names the head when
            // the code does not change, so the head must be the open leaf of its branch
            // (CBR-04).
            // In Gossil alone each compartment should show the paired C of the head, and
            // over a Git worktree the tip of its one branch (CBR-06, CBR-09).
            let targets = tx.checkout_targets(checkout, &mut work).await?;
            let alone = targets == super::compartment_branch::Targets::Alone;
            let deferred = deferred.filter(|_| code_in || alone);
            let public = branch_mode.is_none();
            // The tracked rows hold the tree of the head.
            tx.validate_recorded_tracking(checkout, &head, walk.generation, walk.pending, limits, &mut work).await?;
            // A path that a compartment claims goes on no code branch, so a pending add of
            // one stops the commit.
            if code_in {
                tx.refuse_claimed_adds(checkout, &mut work).await?;
            }
            // The rows of the working files of each compartment hold the tree of the check-in
            // C of that compartment that the working copy shows, and that C is the tip of
            // the branch of the compartment. A commit of one part records, and takes in,
            // only the compartments of that part.
            let mut shown = tx.compartment_rows(&self.principal, checkout, targets, limits, &mut work, &mut parse).await?;
            super::compartment_branch::refuse_git_change(&shown, targets)?;
            // What the working copy shows of every compartment before the commit, for the
            // members of a point, the compartments that the commit does not cover included.
            let every: Vec<(String, Option<String>)> = shown.iter().map(|compartment| (compartment.id.clone(), compartment.shown.as_ref().map(|commit| commit.hash.clone()))).collect();
            // The compartments that the commit does not cover, which still hold back a
            // change of the code (CBR-06).
            let uncovered: Vec<super::compartment_branch::ShownCompartment>;
            (shown, uncovered) = shown.into_iter().partition(|compartment| covers(Some(&compartment.id)));
            // The commit of one part reads only its working files, and stores a new racy
            // stamp. So no row of another part may keep a time that the new stamp would
            // trust before a command reads its working file.
            if scope != super::compartment_read::ReadScope::Every || compartments_only {
                tx.forget_racy_times(checkout, &mut work).await?;
            }
            // The branch of the new check-in, which only its T cards of a new branch name.
            let branch = match (&branch_mode, &shared_mode) {
                (Some(commit), _) => commit.name.clone(),
                (None, Some(commit)) => commit.name.clone(),
                (None, None) => head_branch.clone(),
            };
            // A tag of `commit --tag` is neither the branch of the new check-in nor the
            // branch that its card cancels.
            let cancelled = branch_mode.as_ref().and_then(|commit| commit.cancel.clone())
                .or_else(|| shared_mode.as_ref().and_then(|commit| commit.cancel.clone()));
            if let Some(tag) = tags.iter().find(|tag| **tag == branch || Some(*tag) == cancelled.as_ref()) {
                return Err(StorageError::state(format!("the tag {tag:?} is the branch of the new check-in, or a branch that it leaves; give the tag another name")));
            }
            let shared_root = walk.shared.clone();
            // Each row brings the size of its recorded version, as Fossil's
            // vfile_check_signature joins vfile to blob. An added path has no version.
            let tracked = bounded_rows(&mut tx,
                "SELECT CAST(v.pathname AS BLOB),v.deleted,v.id,v.rid,v.isexe,v.mtime,b.size,v.inode,v.ctime,v.compartment FROM g_vfile v LEFT JOIN blob b ON b.rid=v.rid AND v.rid>0 WHERE v.checkout_id=?1 ORDER BY v.pathname",
                vec![Value::Text(checkout.into())], tracking.paths, tracking.path_bytes.saturating_add(128), &mut work).await?;
            // A path that `rm` marked stays out of the request and out of the manifest.
            let mut kept = Vec::new();
            let mut marked = Vec::new();
            let mut rows = std::collections::BTreeMap::new();
            // The compartment of each path of a compartment, and the count of the rows of
            // each compartment.
            let mut owners: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
            let mut counts: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
            let mut code_rows = 0u64;
            for row in tracked {
                let [Value::Blob(bytes), Value::Integer(deleted), Value::Integer(id), Value::Integer(rid), Value::Integer(mode), Value::Integer(mtime), size, inode, ctime, compartment] = row.as_slice() else { return Err(StorageError::state("recording tracked shape")); };
                let identity = signature::Identity::read(inode, ctime)?;
                let path = String::from_utf8(bytes.clone()).map_err(|e|StorageError::caused("recording path UTF-8",e))?;
                capture::checked_path(&path, tracking)?;
                let size = match size { Value::Integer(size) => Some(*size), _ => None };
                rows.insert(path.clone(), TrackedRow { id: *id, rid: *rid, mode: *mode, mtime: *mtime, identity, size });
                // The CHECK of the column holds a registry ID or NULL.
                if let Value::Text(id) = compartment {
                    owners.insert(path.clone(), id.clone());
                    *counts.entry(id.clone()).or_default() += 1;
                } else {
                    code_rows += 1;
                }
                if *deleted == 0 { kept.push(path); } else { marked.push(path); }
            }
            if kept.is_empty() && marked.is_empty() {
                return Err(StorageError::state("unsupported recording request"));
            }
            if kept.len() != unique.len() || kept.iter().any(|path|!unique.contains(path.as_str())) {
                return Err(StorageError::state("recording requires exact all-tracked set"));
            }
            // The commit records every tracked path of its parts, and each removal.
            let in_scope = |path: &&String| covers(owners.get(*path).map(String::as_str));
            let paths: Vec<String> = kept.iter().filter(in_scope).cloned().collect();
            let removed: Vec<String> = marked.iter().filter(in_scope).cloned().collect();
            // The one parent of the new check-in: the head, or the check-in that a new
            // branch starts from, which is the head too.
            let primary = match (&branch_mode, &shared_mode) {
                (Some(commit), _) => &commit.first,
                (None, Some(commit)) => &commit.parent,
                (None, None) => &head,
            };
            // The recorded version of each path, which a file whose bytes are unchanged
            // keeps.
            let current: std::collections::BTreeMap<&str, &RecordedFile> = primary.files.iter().map(|f|(f.path.as_str(),f)).collect();
            // The recorded version of each path of a compartment, in the check-in C that
            // the working copy shows.
            let owned_current: std::collections::BTreeMap<&str, &RecordedFile> = shown.iter().filter_map(|compartment| compartment.shown.as_ref()).flat_map(|commit| commit.files.iter()).filter(|file| owners.contains_key(&file.path)).map(|f|(f.path.as_str(),f)).collect();
            let code_paths: Vec<String> = paths.iter().filter(|path| !owners.contains_key(*path)).cloned().collect();
            let parent = manifest_parent;
            let parents = match &branch_mode {
                Some(commit) => PrivateParents::Branch {
                    first: parent(&commit.first),
                    start: commit.cancel.as_deref().map(|cancel| BranchStart { cancel: Some(cancel) }),
                    close,
                },
                None => PrivateParents::Shared {
                    parent: parent(primary),
                    start: shared_mode.as_ref().and_then(|commit| commit.cancel.as_deref()).map(|cancel| BranchStart { cancel: Some(cancel) }),
                    close,
                },
            };
            // The size of the manifest follows from the paths, so a manifest that cannot
            // fit is refused here, before the first file is read.
            if deferred.is_none() && code_in {
                check_private_manifest_floor(&PrivateManifestSpec{parents,files:&[],actor:request.actor,comment:request.comment,date:request.date,branch:&branch,tags,code:None},code_paths.iter().map(|path|(path.as_str(),current.get(path.as_str()).map(|old|old.hash.as_str()))).collect::<std::collections::BTreeMap<_,_>>().into_iter(),limits.parser.input_bytes)?;
            }
            let bindings = bounded_rows(&mut tx,"SELECT root_device,root_inode FROM g_checkout_owner WHERE checkout_id=?1",vec![Value::Text(checkout.into())],1,128,&mut work).await?;
            let [row] = bindings.as_slice() else { return Err(StorageError::state("recording root binding unavailable")); };
            let [Value::Text(device),Value::Text(inode)] = row.as_slice() else { return Err(StorageError::state("recording root binding invalid")); };
            let number = |s:&str|s.parse::<u64>().map_err(|e|StorageError::caused("recording root identity",e));
            let root = capture::open_root_budget(&before.registered_root,number(device)?,number(inode)?,&mut work)?;
            let protected = tx.tracking_protected_paths()?;
            let protected:Vec<&Path> = protected.iter().map(|p|p.as_path()).collect();
            // The guard identifies the database, its sidecars and the locator of the
            // checkout by device and inode.
            let guard = tx.tracking_guard(&root)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            // Over a Git worktree, Git holds the code (decision 9).
            let git = pass.git_worktree()?;
            // Fossil checkin.c refuses a commit while a tracked file is missing. Look at
            // every path that the commit records before the first read, and name each
            // missing one.
            let mut missing = Vec::new();
            for path in &paths {
                if !pass.present(path, tracking)? { missing.push(path.as_str()); }
            }
            if !missing.is_empty() { return Err(StorageError::state(missing_files(&missing))); }
            work.charge_decoded(paths.len().checked_mul(tracking.path_bytes.saturating_add(512)).ok_or_else(||StorageError::state("recording capture capacity overflow"))?)?;
            // Read, hash and store one file at a time, so memory follows the largest file.
            // A file whose hash is that of the same path in the parent keeps its row and
            // is not read from the repository. The first new content opens the receipt.
            let mut observed = Vec::new();
            // Whether each observation is one of the preparation, in the order of
            // `observed`.
            let mut from_preparation = Vec::new();
            let mut files = Vec::new();
            let mut receipt = None;
            let mut stored = Vec::new();
            // Each artifact that a shared commit makes public.
            let mut published = Vec::new();
            let mut plan = DeltaPlan::default();
            // The deltas of the files of each compartment, for its check-in C.
            let mut owned_plans: std::collections::BTreeMap<String, DeltaPlan> = std::collections::BTreeMap::new();
            // The paths of each compartment that its check-in C stores.
            let mut owned_stored: std::collections::BTreeMap<String, Vec<String>> = std::collections::BTreeMap::new();
            // The racy stamp is the second at which the last command that wrote the
            // checkout records began, and the guard of a racy file counts from it. Before
            // the first check-in every row is an addition, and is read.
            let stamp = tx.racy_stamp(checkout, &mut work).await?;
            // The receipt keeps the time before the first file is observed, so that a
            // later commit counts the guard of a racy file from before every read. The
            // racy stamp that this commit stores is the same second.
            // The preparation read the clock before its first observation.
            let began = match &prepared {
                Some(prepared) => prepared.began.clone(),
                None => recording_clock(&mut tx, &mut work).await?,
            };
            // SQLite's julianday('now') is a real number of a recent day, so the second
            // exists. Any other value refuses the commit before a file is observed.
            let began_second = began.as_real().copied().and_then(signature::receipt_second).ok_or(StorageError::state("recording clock invalid"))?;
            // The working files of the code come first, so that a working file of a
            // compartment with the same bytes as one of the code takes the public version,
            // and never stores a private one that the public check-in would then need. The
            // results go back to path order after the loop.
            let order: Vec<usize> = (0..paths.len()).filter(|index| !owners.contains_key(&paths[*index])).chain((0..paths.len()).filter(|index| owners.contains_key(&paths[*index]))).collect();
            for path in order.iter().map(|index| &paths[*index]) {
                // A working file of a compartment is recorded on the private branch of its
                // compartment, against the tree of the C that the working copy shows, and
                // never made public.
                let owner = owners.get(path);
                let current = if owner.is_some() { &owned_current } else { &current };
                let public = public && owner.is_none();
                // Fossil's vfile_check_signature, with Git's inode and change time: a file
                // whose size, time, inode and change time equal its record is not read. Its version and hash are those of the parent.
                // A file of the recorded size that is touched or racy, or every file with
                // --hash, is read through the same open and hashed. When its bytes are
                // unchanged it keeps its version, and the commit stores nothing for it.
                let entry = prepared.as_mut().and_then(|prepared| prepared.take(path));
                let prior = current.get(path.as_str()).zip(rows.get(path));
                if let Some((old, row)) = prior.filter(|(old, row)| row.rid == old.rid && row.rid > 0) {
                    let trusted = |stat: &capture::Stat| !request.hash_every_file && row.size.is_some_and(|size| signature::unchanged(size, row.mtime, row.identity, stamp, signature::Signature { size: stat.size, mtime: stat.mtime, identity: stat.identity }));
                    let wanted = |stat: &capture::Stat| row.size.and_then(|size| u64::try_from(size).ok()) == Some(stat.size) && !trusted(stat);
                    // A prepared file stands for the observation when the rule, with the
                    // rows of this transaction, needs no byte of it, or needs the hash that
                    // the preparation computed. Otherwise the file is observed here.
                    let looked = match &entry {
                        Some(file) if !trusted(&file.stat) && wanted(&file.stat) => file.hash.clone().map(|hash| (file.stat.clone(), Looked::Hash(hash))),
                        Some(file) => Some((file.stat.clone(), Looked::Skipped)),
                        None => None,
                    };
                    let prepared_view = looked.is_some();
                    let (stat, looked) = match looked {
                        Some(looked) => looked,
                        None => {
                            let (stat, read) = pass.observe_and_read(path, tracking, largest, &mut work, wanted).map_err(|error| capture::at_tracked(error, path))?;
                            let looked = match read {
                                capture::Read::Skipped => Looked::Skipped,
                                capture::Read::Bytes(bytes) => Looked::Hash(native_name(&bytes, &mut work)?),
                                capture::Read::Denied => Looked::Denied,
                            };
                            (stat, looked)
                        }
                    };
                    let denied = matches!(looked, Looked::Denied);
                    let same = match looked {
                        Looked::Skipped => trusted(&stat),
                        Looked::Hash(hash) => hash == old.hash,
                        // Fossil reads no file that it trusts, so it commits one that it
                        // cannot open, and refuses any other.
                        // Fossil reads neither the identity of a file nor the racy rule.
                        Looked::Denied if !request.hash_every_file && row.size.and_then(|size| u64::try_from(size).ok()) == Some(stat.size) && stat.mtime == row.mtime => true,
                        Looked::Denied => return Err(capture::cannot_open(&pass.full_name(path))),
                    };
                    if same {
                        // A file that the commit could not open was not read.
                        let read = !trusted(&stat) && !denied;
                        #[cfg(test)]
                        if read {
                            RECORDING_CAPTURED.with(|slot| slot.borrow_mut().push(path.clone()));
                            if let Some(step) = RECORDING_READ.with(|slot| slot.take()) {
                                step();
                            }
                        }
                        // A file that the commit could not read keeps the identity of its
                        // record, so that a later command reads it once it can.
                        let identity = if denied { row.identity } else { stat.identity };
                        files.push(RecordedFile { path: path.clone(), hash: old.hash.clone(), rid: old.rid, mode: stat.mode });
                        observed.push(((stat.mtime, identity), stat.observed, read));
                        #[cfg(test)]
                        if prepared_view { RECORDING_PREPARED.with(|slot| slot.borrow_mut().push(path.clone())); }
                        from_preparation.push(prepared_view);
                        continue;
                    }
                }
                // Each other file is read whole, with every check of a file that the
                // commit may store. A prepared file stands for that read when the
                // preparation read it whole and kept what this commit stores of it: its
                // envelope, or nothing when its bytes are the recorded version.
                let usable = entry.filter(|file| file.hash.as_deref().is_some_and(|hash| file.packed() || current.get(path.as_str()).is_some_and(|old| old.hash == hash)));
                let (hash, mode, facts, payload, prepared_read) = match usable {
                    Some(file) => {
                        let envelope = prepared.as_ref().map(|prepared| prepared.envelope(&file)).transpose()?.flatten();
                        let payload = envelope.map(|envelope| Payload::Packed { size: file.stat.size, envelope });
                        let capture::Stat { mtime, mode, identity, observed: seen, .. } = file.stat;
                        (file.hash.unwrap_or_default(), mode, ((mtime, identity), seen), payload, true)
                    }
                    None => {
                        let mut captured = pass.capture(path,&protected,tracking,largest,&mut work).map_err(|error| capture::at_tracked(error, path))?;
                        // Take the bytes, so that the store frees them before SQLite copies the envelope.
                        let bytes = std::mem::take(&mut captured.bytes);
                        let hash = native_name(&bytes,&mut work)?;
                        let mode = captured.mode;
                        let facts = ((captured.mtime, captured.identity()), captured.observed());
                        (hash, mode, facts, Some(Payload::Bytes(bytes.into())), false)
                    }
                };
                #[cfg(test)]
                RECORDING_CAPTURED.with(|slot| slot.borrow_mut().push(path.clone()));
                #[cfg(test)]
                if prepared_read { RECORDING_PREPARED.with(|slot| slot.borrow_mut().push(path.clone())); }
                #[cfg(test)]
                if let Some(step) = RECORDING_READ.with(|slot| slot.take()) {
                    step();
                }
                let rid = match current.get(path.as_str()) {
                    Some(old) if old.hash == hash => old.rid,
                    _ => {
                        match owner {
                            Some(id) => owned_stored.entry(id.clone()).or_default().push(path.clone()),
                            None => stored.push(path.clone()),
                        }
                        let receipt = match receipt { Some(receipt) => receipt, None => *receipt.insert(tx.recording_receipt(began.clone(), &mut work).await?) };
                        let payload = payload.ok_or(StorageError::state("recording prepared content unavailable"))?;
                        tx.recording_put_payload(&self.principal,&hash,payload,receipt,public.then_some(&mut published),limits,&mut work).await?
                    }
                };
                // Each path comes from a row of the checkout, so the row exists.
                let row = &rows[path];
                let plan = match owner {
                    Some(id) => owned_plans.entry(id.clone()).or_default(),
                    None => &mut plan,
                };
                plan.note(row.id, row.rid, current.get(path.as_str()).map(|old| old.rid), rid);
                files.push(RecordedFile { path:path.clone(), hash, rid, mode });
                let (times, seen) = facts;
                observed.push((times, seen, true));
                from_preparation.push(prepared_read);
            }
            pass.finish()?;
            // Path order again, which each later step reads.
            let mut sorted: Vec<_> = order.iter().zip(files.drain(..).zip(observed.drain(..)).zip(from_preparation.drain(..))).collect();
            sorted.sort_by_key(|(index, _)| **index);
            for (_, ((file, seen), prepared)) in sorted { files.push(file); observed.push(seen); from_preparation.push(prepared); }
            // The tree of the new check-in: every file read.
            let read_files = files.len();
            files.sort_by(|a, b| a.path.cmp(&b.path));
            // Every file, in path order, for the rows below; the code tree; and the tree
            // of each compartment.
            let all_files = files.clone();
            let mut owned_files: std::collections::BTreeMap<String, Vec<RecordedFile>> = std::collections::BTreeMap::new();
            files.retain(|file| match owners.get(&file.path) {
                Some(id) => { owned_files.entry(id.clone()).or_default().push(file.clone()); false }
                None => true,
            });
            let mut changed = code_in && (files.len()!=primary.files.len() || files.iter().zip(&primary.files).any(|(a,b)|a.path!=b.path || a.hash!=b.hash || a.mode!=b.mode));
            // The paths of each compartment that `rm` marked.
            let mut owned_marked: std::collections::BTreeMap<&str, Vec<&str>> = std::collections::BTreeMap::new();
            for path in &removed {
                if let Some(id) = owners.get(path) { owned_marked.entry(id.as_str()).or_default().push(path.as_str()); }
            }
            // All working copies share the branch of a compartment, so the commit first
            // takes in each later C that another working copy recorded (point 6 of the
            // compartment addressing amendment). It refuses only a working file that both
            // changed, and records each other change of this working copy on the tip.
            // A commit with nothing to record takes nothing in, so it skips the reads of
            // the take-in.
            let own_change = |id: &str| {
                let read = owned_files.get(id).map_or(&[][..], Vec::as_slice);
                let before = shown.iter().find(|c| c.id == id).and_then(|c| c.shown.as_ref()).map_or(&[][..], |commit| commit.files.as_slice());
                read.len()!=before.len() || read.iter().zip(before).any(|(a,b)|a.path!=b.path || a.hash!=b.hash || a.mode!=b.mode)
            };
            // A change of a code path that the notes of a held compartment hold is a
            // change of that compartment: a commit of it would record the notes on the code
            // branch (CBR-06, CBR-T26). Every compartment counts, also one that the commit
            // does not cover. An rm of the path ends the state, so only an edit or an add
            // stops.
            if alone && code_in && changed {
                let code: BTreeSet<String> = rows.keys().filter(|path| !owners.contains_key(*path)).cloned().collect();
                let mut targets = tx.behind_tips(&self.principal, &shown, limits, &mut work, &mut parse).await?;
                targets.extend(tx.behind_tips(&self.principal, &uncovered, limits, &mut work, &mut parse).await?);
                for (compartment, tip) in targets {
                    super::take_in::refuse_held_edit(compartment, &tip, &code, (&primary.files, &files))?;
                }
            }
            let behind = if changed || shown.iter().any(|c| own_change(&c.id)) {
                tx.behind_tips(&self.principal, &shown, limits, &mut work, &mut parse).await?
            } else {
                Vec::new()
            };
            let mut takes = Vec::new();
            // A compartment whose tip the working copy cannot show stays at its C, unless
            // the commit has a change of it, which plan_take_in then refuses.
            let mut held = Vec::new();
            if !behind.is_empty() {
                let code: BTreeSet<String> = rows.keys().filter(|path| !owners.contains_key(*path)).cloned().collect();
                let pass = capture::Pass::guarded(&root, &protected, &guard)?;
                for (compartment, tip) in behind {
                    if !own_change(&compartment.id) && let Some(stays) = super::take_in::held_back(compartment, &tip, &code) {
                        held.push(stays);
                        continue;
                    }
                    let read = owned_files.get(&compartment.id).map_or(&[][..], Vec::as_slice);
                    let added: BTreeSet<&str> = read.iter().filter(|file| rows.get(&file.path).is_some_and(|row| row.rid == 0)).map(|file| file.path.as_str()).collect();
                    let marked = owned_marked.get(compartment.id.as_str()).map_or(&[][..], Vec::as_slice);
                    let before = compartment.shown.as_ref().map_or(&[][..], |commit| commit.files.as_slice());
                    let states = super::take_in::read_states(before, read, &added, marked);
                    takes.push(super::take_in::plan_take_in(&pass, compartment, tip, &states, &code, "commit", tracking)?);
                }
                super::take_in::refuse_reserved(&pass, takes.iter().flat_map(|take| take.steps.iter()), &|path| format!("commit refuses: a later check-in of a compartment holds {path:?}, which is a reserved name of the repository database; nothing was changed"))?;
                pass.finish()?;
            }
            // Each compartment whose tree differs from the C that it follows: the tip of its
            // branch, in the order of the registry ID.
            let mut owned_changes = Vec::new();
            for compartment in &shown {
                let read = owned_files.remove(&compartment.id).unwrap_or_default();
                let (tree, before): (Vec<RecordedFile>, &[RecordedFile]) = match takes.iter().find(|take| take.id == compartment.id) {
                    Some(take) => (super::take_in::tree_on_tip(take, &read, owned_marked.get(compartment.id.as_str()).map_or(&[][..], Vec::as_slice)), take.tip.files.as_slice()),
                    None => (read, compartment.shown.as_ref().map_or(&[], |commit| commit.files.as_slice())),
                };
                let differs = tree.len()!=before.len() || tree.iter().zip(before).any(|(a,b)|a.path!=b.path || a.hash!=b.hash || a.mode!=b.mode);
                if differs {
                    owned_changes.push((compartment, tree));
                }
            }
            if !owned_files.is_empty() { return Err(StorageError::state("recording compartment rows differ")); }
            // Over a Git worktree a commit records only the working files of the
            // compartments, so a change of the code there stops it.
            if changed && git {
                return Err(StorageError::state(GIT_CODE));
            }
            // A refusal of the code branch stands when the code changed, and when nothing
            // else changed, as it did before compartments. In Gossil alone it stands for a
            // commit of the notes alone too, which writes a C that names the head (CBR-04).
            if let Some(error) = deferred && (changed || owned_changes.is_empty() || alone) {
                return Err(error);
            }
            // `--branch NAME` with a change of the notes alone writes a private code
            // check-in with the tree of its parent, as `fossil commit --private --branch
            // NAME --allow-empty` does, so that the notes start the new branch (CBR-05).
            // A public code check-in with no change would publish its comment, so
            // `--scope shared` refuses.
            if alone && code_in && new_branch.is_some() && !changed && !owned_changes.is_empty() {
                if shared_start {
                    return Err(StorageError::unsupported(NOTES_SHARED));
                }
                changed = true;
            }
            // --branch, --tag and --close name the check-in of the code, which a commit of
            // the compartments alone does not write.
            if code_options && !changed && !owned_changes.is_empty() {
                return Err(StorageError::state(CODE_OPTIONS));
            }
            // A new check-in is later than every check-in, so that the date order of the
            // history is the order of its receipts.
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let after = primary.julian.max(latest);
            if !changed && owned_changes.is_empty() {
                // A manifest with no file checks the actor, the comment and the date as
                // the full one does, so malformed metadata never passes. Its cost does
                // not grow with the tracked files.
                let bytes = build_private_manifest(&PrivateManifestSpec{parents,files:&[],actor:request.actor,comment:request.comment,date:request.date,branch:&branch,tags,code:None},&mut work,limits.parser.input_bytes)?;
                work.charge_decoded(bytes.len())?;
                parse_check_in(&mut tx, bytes, (shared_root.julian, after), &mut parse, &mut work).await?;
                // As Fossil's vfile_check_signature does, store the new time of each
                // file that the commit read and found unchanged, so that the next status
                // or commit does not read it again. The racy stamp then names the second
                // at which this commit began, before its first read. An edit in place after
                // the read gives the file a new time, which differs from the stored one or
                // falls within two seconds of the stamp, so the next status or commit reads
                // it. A rename into place can keep the time, so the final recheck below
                // refuses the commit when a file that it read changed in any fact.
                let mut read = false;
                let mut times = Vec::new();
                for (path,((mtime,identity),_,captured)) in paths.iter().zip(&observed) {
                    read |= *captured;
                    let row = &rows[path];
                    if !*captured || (row.mtime, row.identity) == (*mtime, *identity) { continue; }
                    let [inode, ctime] = signature::Identity::values(*identity);
                    times.push(vec![Value::Integer(*mtime),Value::Text(checkout.into()),Value::Integer(row.id),Value::Text(path.clone()),inode,ctime]);
                }
                // One prepared statement stores every time, as Fossil's does, with the
                // inode and the change time beside it.
                let counts = tx.recording_execute_each("UPDATE g_vfile SET mtime=?1,inode=?5,ctime=?6 WHERE checkout_id=?2 AND id=?3 AND pathname=?4 AND deleted=0",times,&mut work).await?;
                if counts.iter().any(|count| *count != 1) { return Err(StorageError::state("recording tracked row changed")); }
                if read {
                    tx.store_racy_stamp(checkout, began_second, &mut work).await?;
                }
                // Recheck each file whose time the commit stores, so that a file replaced
                // after its read, with the same size and time, is never trusted. A file that
                // the commit did not read keeps its row, so it needs no recheck.
                // A file that the preparation observed before the write lock is rechecked
                // too, because an edit while the commit waited for the lock would
                // otherwise stay unseen. A change sends the commit round once more, and it
                // then observes each file under the lock. So with the preparation the cost
                // follows the count of the tracked files of the commit.
                if read || from_preparation.contains(&true) {
                    let pass = capture::Pass::guarded(&root, &protected, &guard)?;
                    for ((path,(_,seen,captured)),prepared) in paths.iter().zip(&observed).zip(&from_preparation) {
                        if (*captured || *prepared) && let Err(error) = pass.recheck(path,seen) { stale |= *prepared; return Err(error); }
                    }
                    pass.finish()?;
                }
                tx.tracking_protected_paths()?;
                tx.check_recording_state(&self.principal, limits, &mut work).await?;
                return Ok(PrivateRecordingOutcome::NoChange{view:before});
            }
            // A change of mode alone stores no content, so it opens the receipt here.
            let receipt = match receipt { Some(receipt) => receipt, None => tx.recording_receipt(began, &mut work).await? };
            recording_boundary(RecordingPhase::Payloads)?;
            // The check-ins of one commit share its receipt, and the proof, like Fossil's
            // rebuild, gives the new names of one receipt their IDs in path order. So each
            // new name of every check-in of the commit gets its ID here, in path order,
            // before the first check-in adds the names of its files.
            for file in all_files.iter().filter(|file| !current.contains_key(file.path.as_str()) && !owned_current.contains_key(file.path.as_str())) {
                tx.recording_execute("INSERT OR IGNORE INTO filename(name) VALUES(?1)", vec![Value::Text(file.path.clone())], &mut work).await?;
            }
            // The code check-in comes first, then the C of each compartment, each one
            // millisecond after the newest check-in, in the order of the registry ID.
            let mut written = 0i64;
            let mut code_name = None;
            if changed {
                let commit = NewCheckIn {
                    spec: PrivateManifestSpec{parents,files:&[],actor:request.actor,comment:request.comment,date:request.date,branch:&branch,tags,code:None},
                    files: &files,
                    parents: match &branch_mode {
                        Some(commit) => Parents{root:&shared_root,primary,included:None,private:true,branch:Some(BranchParent{extra:&[],name:&commit.name,cancel:commit.cancel.as_deref(),start:commit.cancel.is_some(),origin:(0,0.0),close})},
                        None => Parents{root:&shared_root,primary,included:None,private:false,branch:shared_mode.as_ref().map(|commit| BranchParent{extra:&[],name:&commit.name,cancel:commit.cancel.as_deref(),start:commit.cancel.is_some(),origin:(0,0.0),close})},
                    },
                    after,
                    receipt,
                    ready: prepared.as_ref().map(|prepared| prepared as &dyn crate::storage::content::deltify::ReadyDeltas),
                };
                let (rid, name, _) = tx.write_check_in(&self.principal, commit, public.then_some(&mut published), std::mem::take(&mut plan), limits, &mut work, &mut parse, PHASES).await?;
                written += 1;
                code_name = Some((rid, name));
            }
            let mut compartments = Vec::new();
            // The C that the commit recorded on the tip of each compartment that it takes
            // in.
            let mut recorded_on_tip: std::collections::BTreeMap<String, (i64, String)> = std::collections::BTreeMap::new();
            // The code check-in that each new C names: the new one, or the head when the
            // code did not change (CBR-02), and the branch of that check-in, whose
            // compartment branch takes the C (CBR-01).
            let named: (i64, String) = code_name.as_ref().map_or_else(|| (head.rid, head.hash.clone()), |(rid, name)| (*rid, name.clone()));
            let named_branch = if code_name.is_some() { branch.clone() } else { head_branch.clone() };
            // Over a Git worktree each C records the Git commit of HEAD (CBR-09).
            let git_head = if !alone && !owned_changes.is_empty() { Some(git_head_oid(&before.registered_root)?) } else { None };
            for (compartment, tree) in &owned_changes {
                // In Gossil alone the C goes on the compartment branch of the code branch, and
                // over a Git worktree on the one branch of the compartment.
                let branch = if alone {
                    super::compartment_branch::code_branch_name(&compartment.id, &named_branch)
                } else {
                    super::compartment_branch::branch_name(&compartment.id)
                };
                // The C follows the paired C of the head, which the working copy shows or
                // takes in first, or the shared root when there is none.
                let take = takes.iter().find(|take| take.id == compartment.id);
                // The parent C whole: the take-in and the working copy hold its working
                // part only, and the new C keeps each captured path of it.
                let first = match (take, &compartment.shown) {
                    (Some(take), _) if take.tip.hash.is_empty() => shared_root.clone(),
                    (Some(take), _) => tx.recorded_version(&self.principal, &take.tip.hash, limits, &mut work, &mut parse).await?,
                    (None, Some(_)) => compartment.whole().ok_or(StorageError::state("recording compartment rows differ"))?,
                    (None, None) => shared_root.clone(),
                };
                // Before a C that names the head, each child of the head on another branch
                // keeps the notes that it started with (CBR-05a).
                if alone && code_name.is_none() {
                    let pin = Pin { compartment: (&compartment.id, &compartment.name), x: (head.rid, &head.hash), paired: &first, actor: request.actor, date: request.date, receipt };
                    written += tx.write_pins(&self.principal, &pin, &shared_root, written, limits, &mut work, &mut parse).await?;
                }
                // A commit records the working files and keeps each captured path of the
                // parent C. The writer of a C leaves out each path that a purge removed.
                let tree = super::compartment_branch::with_captured(tree, &first.files);
                let card = match &git_head {
                    Some(oid) => CodeCard { kind: CardKind::Git, value: oid },
                    None => CodeCard { kind: CardKind::Code, value: &named.1 },
                };
                let c = NewC { id: &compartment.id, branch: &branch, parent: &first, files: &tree, card, actor: request.actor, comment: request.comment, date: request.date, written, receipt };
                let plan = owned_plans.remove(&compartment.id).unwrap_or_default();
                let (rid, name) = tx.write_c(&self.principal, c, &shared_root, plan, limits, &mut work, &mut parse).await?;
                written += 1;
                // The rows of a compartment that the commit takes in change with the take-in,
                // below.
                if take.is_some() {
                    recorded_on_tip.insert(compartment.id.clone(), (rid, name.clone()));
                    compartments.push(CompartmentCheckIn { compartment: compartment.id.clone(), name: compartment.name.clone(), native_name: name, changed: owned_stored.remove(&compartment.id).unwrap_or_default() });
                    continue;
                }
                // Each row of the compartment has the version of its new C.
                let count = counts.get(&compartment.id).copied().unwrap_or_default();
                if tx.recording_execute("UPDATE g_vfile SET vid=?1 WHERE checkout_id=?2 AND compartment=?3",vec![Value::Integer(rid),Value::Text(checkout.into()),Value::Text(compartment.id.clone())],&mut work).await? != count { return Err(StorageError::state("recording tracked row changed")); }
                tx.recording_execute("INSERT INTO g_checkout_compartment(checkout_id,compartment_id,line_id,head,agentic) VALUES(?1,?2,NULL,?3,0) ON CONFLICT(checkout_id,compartment_id) DO UPDATE SET head=excluded.head",vec![Value::Text(checkout.into()),Value::Text(compartment.id.clone()),Value::Text(name.clone())],&mut work).await?;
                compartments.push(CompartmentCheckIn { compartment: compartment.id.clone(), name: compartment.name.clone(), native_name: name, changed: owned_stored.remove(&compartment.id).unwrap_or_default() });
            }
            let generation = i64::try_from(before.generation).ok().and_then(|n|n.checked_add(written)).ok_or_else(||StorageError::state("recording generation exhausted"))?;
            let pending = i64::try_from(before.pending_version).ok().and_then(|n|n.checked_add(written)).ok_or_else(||StorageError::state("recording pending exhausted"))?;
            // Fossil checkin.c sets vid on every row in one statement, then changes the rows
            // whose version, mode or time differ. The key of the row selects it, so
            // the cost of a commit follows the files that changed.
            if let Some((rid, _)) = &code_name {
                let count=tx.recording_execute("UPDATE g_vfile SET vid=?1 WHERE checkout_id=?2 AND compartment IS NULL",vec![Value::Integer(*rid),Value::Text(checkout.into())],&mut work).await?;
                if count != code_rows { return Err(StorageError::state("recording tracked row changed")); }
            }
            for (file,((mtime,identity),_,_)) in all_files.iter().filter(|f| paths.binary_search(&f.path).is_ok()).zip(&observed) {
                let row = rows.get(&file.path).ok_or_else(||StorageError::state("recording tracked row changed"))?;
                if (row.rid, row.mode, row.mtime, row.identity) == (file.rid, file.mode, *mtime, *identity) { continue; }
                let [inode, ctime] = signature::Identity::values(*identity);
                let count=tx.recording_execute("UPDATE g_vfile SET rid=?1,mrid=?1,isexe=?2,mtime=?3,inode=?7,ctime=?8 WHERE checkout_id=?4 AND id=?5 AND pathname=?6 AND deleted=0",vec![Value::Integer(file.rid),Value::Integer(file.mode),Value::Integer(*mtime),Value::Text(checkout.into()),Value::Integer(row.id),Value::Text(file.path.clone()),inode,ctime],&mut work).await?;
                if count!=1 { return Err(StorageError::state("recording tracked row changed")); }
            }
            debug_assert_eq!(read_files, observed.len());
            // Fossil checkin.c: DELETE FROM vfile WHERE deleted.
            for path in &removed {
                if tx.recording_execute("DELETE FROM g_vfile WHERE checkout_id=?1 AND pathname=?2 AND deleted=1",vec![Value::Text(checkout.into()),Value::Text(path.clone())],&mut work).await?!=1 { return Err(StorageError::state("recording tracked row changed")); }
            }
            // Each compartment that the commit takes in shows its tip, or the C that the
            // commit recorded on it.
            for take in &takes {
                let (vid, head) = recorded_on_tip.get(&take.id).cloned().unwrap_or_else(|| (take.tip.rid, take.tip.hash.clone()));
                tx.take_in_rows(checkout, take, vid, &head, &mut work).await?;
            }
            if !removed.is_empty() || !takes.is_empty() { tx.compact_tracking_ids(checkout).await?; }
            recording_boundary(RecordingPhase::Inventory)?;
            // The new code check-in is the one head of the working copy. A commit of the
            // compartments alone keeps the head.
            let head_name = code_name.as_ref().map_or_else(|| before.head.clone(), |(_, name)| name.clone());
            let args = vec![Value::Text(head_name),Value::Integer(generation),Value::Integer(pending),Value::Text(checkout.into()),Value::Integer(i64::try_from(before.generation).map_err(|_|StorageError::state("recording generation"))?),Value::Integer(i64::try_from(before.pending_version).map_err(|_|StorageError::state("recording pending"))?)];
            let heads = "UPDATE g_checkout SET head=?1,generation=?2,pending_version=?3 WHERE checkout_id=?4 AND generation=?5 AND pending_version=?6 AND availability='ready'";
            let count=tx.recording_execute(heads,args,&mut work).await?;
            if count!=1 { return Err(StorageError::state("recording checkout changed")); }
            recording_boundary(RecordingPhase::Heads)?;
            // The rows of `g_vvar` that Fossil reads name the code check-in of the
            // working copy, so a commit of the compartments alone keeps them.
            if let Some((rid, name)) = &code_name {
                let fingerprint=tx.recording_fingerprint(receipt,limits.parser.input_bytes,&mut work).await?;
                for (key,value) in [("checkout",Value::Integer(*rid)),("checkout-hash",Value::Text(name.clone())),("fingerprint",Value::Text(fingerprint))] {
                    if tx.recording_execute("UPDATE g_vvar SET value=?1 WHERE checkout_id=?2 AND name=?3",vec![value,Value::Text(checkout.into()),Value::Text(key.into())],&mut work).await?!=1 { return Err(StorageError::state("recording native vvar missing")); }
                }
            }
            // The racy stamp names the second at which this commit began, as its receipt
            // does. The commit read every tracked file.
            tx.store_racy_stamp(checkout, began_second, &mut work).await?;
            // Fossil's commit clears the undo stack.
            tx.reset_undo(checkout, &mut work).await?;
            // The journal writes the working files that the commit took in, after the
            // transaction, as an update does, so the next write command finishes a take-in
            // that stopped.
            let mut steps: Vec<super::update::Step> = takes.iter().flat_map(|take| take.steps.iter().cloned()).collect();
            if !steps.is_empty() {
                steps.sort_by(|a, b| a.path.cmp(&b.path));
                let head = code_name.as_ref().map_or_else(|| before.head.clone(), |(_, name)| name.clone());
                super::update::write_journal(&mut tx, checkout, &head, &head, &steps, &format!("take-in:{}", generation + 1), (generation, pending), &mut work).await?;
                journal = Some(takes.iter().flat_map(|take| take.hints.clone()).collect());
            }
            recording_boundary(RecordingPhase::Fingerprint)?;
            // The version and the point of the change, in the transaction of the check-ins
            // (COMP-T17). The point names what the working copy shows after the commit.
            let mut point = None;
            if let (Some(asked), Some((key, ticket))) = (&change, &chosen_change) {
                let after: Vec<(String, String)> = every.iter().filter_map(|(id, before)| {
                    let recorded = compartments.iter().find(|checkin| checkin.compartment == *id).map(|checkin| checkin.native_name.clone());
                    let taken = takes.iter().find(|take| take.id == *id).map(|take| take.tip.hash.clone());
                    recorded.or(taken).or_else(|| before.clone()).map(|hash| (id.clone(), hash))
                }).collect();
                let written = code_name.as_ref().map(|(_, name)| (name.as_str(), primary.hash.as_str()));
                let head = (written.is_none() && before.head != shared_root.hash).then_some(before.head.as_str());
                let user = std::str::from_utf8(request.actor).map_err(|e| StorageError::caused("recording actor UTF-8", e))?;
                let parts = super::change_commit::CommitParts { written, head, compartments: &after, user };
                point = Some(tx.write_commit_point(&self.principal, (key, ticket), asked, &parts, limits, (&mut work, &mut parse)).await?);
            }
            recording_boundary(RecordingPhase::Point)?;
            let pass = capture::Pass::guarded(&root, &protected, &guard)?;
            for ((path,(_,seen,_)),prepared) in paths.iter().zip(&observed).zip(&from_preparation) {
                if let Err(error) = pass.recheck(path,seen) { stale |= *prepared; return Err(error); }
            }
            pass.finish()?;
            tx.tracking_protected_paths()?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            recording_boundary(RecordingPhase::Poststate)?;
            // A dry run rolls back, so its view is the view before the commit.
            let view = if dry_run { request.expected.clone() } else { tx.read_checkout_view_budgeted(&self.principal,checkout,&mut work).await? };
            let mut taken: Vec<super::take_in::TakenIn> = takes.iter().map(super::take_in::TakeIn::report).collect();
            taken.extend(held);
            taken.sort_by(|a, b| a.compartment.cmp(&b.compartment));
            // The note of a tag of `--tag` follows the rule of `tag add`.
            let unfixed_notes = match &code_name {
                Some((rid, _)) if !tags.is_empty() => tx.unfixed_notes(*rid, &mut work).await?,
                _ => false,
            };
            Ok(match code_name {
                Some((_, name)) => PrivateRecordingOutcome::Recorded{view,native_name:name,private:!public,changed:stored,compartments,taken,stopped:None,point,unfixed_notes},
                None => PrivateRecordingOutcome::Compartments{view,compartments,taken,stopped:None,point},
            })
        }.await;
            let result = tx.record(result);
            let ended = if dry_run {
                tx.rollback().await
            } else {
                tx.commit().await
            };
            // The transaction rolled back, so the commit runs again, and reads each file in
            // its transaction as it did before the preparation existed.
            if stale && prepared.take().is_some() {
                continue;
            }
            ended?;
            let mut outcome = result?;
            // The commit is recorded. A stop of the writes of the take-in leaves the journal,
            // which the next write command finishes, so the outcome says why and stands.
            if let Some(hints) = journal.filter(|_| !dry_run) {
                let stop = self
                    .finish_journal(checkout, Some(&hints), limits, tracking)
                    .await
                    .err()
                    .map(|error| error.to_string());
                let view = self.read_view(checkout, limits).await;
                outcome.note_take_in(stop, view.ok());
            }
            return Ok(outcome);
        }
    }
}

/// Read the full ID of the Git commit that `HEAD` names, for the card of a C over a Git
/// worktree (CBR-09).
/// # Arguments
/// * `root` - The root of the working copy, which holds `.git`.
/// # Returns
/// The ID, in lowercase hex.
/// # Errors
/// Refuses an unborn `HEAD` with exit 78 and names `git commit`, and gives each failure of
/// the read.
pub(super) fn git_head_oid(root: &Path) -> Result<String, StorageError> {
    use crate::git_reader::{GitRepository, Head, Limits};
    let read =
        |error| StorageError::caused("commit could not read HEAD of the Git worktree", error);
    let git = GitRepository::open(root, Limits::STANDARD).map_err(read)?;
    match git.head().map_err(read)? {
        Head::Branch { tip: Some(id), .. } | Head::Detached(id) => Ok(id.to_hex()),
        Head::Branch { name, tip: None } => Err(StorageError::unusable(format!(
            "commit refuses the changes of the compartments: HEAD of the Git worktree at {} names the branch {} with no commit yet, and each check-in of a compartment over a Git worktree records the commit of HEAD. Run git commit first, then commit again; nothing was changed",
            root.display(),
            String::from_utf8_lossy(&name)
        ))),
    }
}

/// Give the cancel of the first C of a compartment branch: the branch of its parent, when
/// the parent is the root or a C on another branch, as `fossil commit --private --branch`
/// cancels it.
/// # Arguments
/// * `tx` - The transaction.
/// * `first` - The parent of the C.
/// * `root` - The shared root.
/// * `branch` - The branch of the C.
/// * `width` - The ceiling of one value.
/// * `work` - The operation ledger.
/// # Returns
/// `trunk` after the root, the branch of a parent on another branch, or `None` when the
/// C follows a C of its own branch.
/// # Errors
/// Refuses SQL failures.
pub(super) async fn c_cancel(
    tx: &mut WriteTransaction<'_>,
    first: &RecordedCommit,
    root: &RecordedCommit,
    branch: &str,
    width: usize,
    work: &mut Budget,
) -> Result<Option<String>, StorageError> {
    if first.hash == root.hash {
        return Ok(Some("trunk".to_owned()));
    }
    let parent = tx.checkin_branch(first.rid, width, work).await?;
    Ok((parent.as_deref() != Some(branch)).then(|| parent.unwrap_or_default()))
}

/// One check-in C that a command writes: a commit, a pin or a land.
pub(super) struct NewC<'a> {
    /// The registry ID of the compartment.
    pub(super) id: &'a str,
    /// The compartment branch of the C.
    pub(super) branch: &'a str,
    /// The parent C whole, or the shared root.
    pub(super) parent: &'a RecordedCommit,
    /// The tree of the C, in path order, before the purged paths are left out.
    pub(super) files: &'a [RecordedFile],
    /// The code card.
    pub(super) card: CodeCard<'a>,
    /// The actor of the command.
    pub(super) actor: &'a [u8],
    /// The comment of the C.
    pub(super) comment: &'a [u8],
    /// The date of the first check-in of the command.
    pub(super) date: &'a [u8],
    /// The count of check-ins that the command wrote before the C. With none, the C takes
    /// `date`, and otherwise one millisecond after the newest event.
    pub(super) written: i64,
    /// The receipt of the command.
    pub(super) receipt: i64,
}

impl WriteTransaction<'_> {
    /// Write one check-in C, the one writer of a C of a commit, a pin and a land.
    ///
    /// The first C of a compartment branch carries the T cards of `fossil commit --private
    /// --branch` and cancels the branch of its parent. Each writer of a C leaves out each
    /// path that a purge removed, so no new manifest names a purged artifact. The C is
    /// private, with its row of the private ledger and its row of `g_code_card`.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `c` - The C.
    /// * `root` - The shared root.
    /// * `plan` - The deltas of its files.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The RID and the hash of the C.
    /// # Errors
    /// Gives the refusals of the reads and of the write of a check-in.
    #[allow(
        clippy::too_many_arguments,
        reason = "a C takes its facts, the root, its deltas and the ledgers"
    )]
    pub(super) async fn write_c(
        &mut self,
        principal: &crate::storage::policy::Principal,
        c: NewC<'_>,
        root: &RecordedCommit,
        plan: DeltaPlan,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<(i64, String), StorageError> {
        let cancel = c_cancel(
            self,
            c.parent,
            root,
            c.branch,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let cancel = cancel.as_deref();
        let files: Vec<RecordedFile> = c
            .files
            .iter()
            .filter(|file| file.rid != 0)
            .cloned()
            .collect();
        let date = if c.written == 0 {
            String::from_utf8(c.date.to_vec())
                .map_err(super::update::because("recording date UTF-8"))?
        } else {
            crate::date_option::after_newest(0, self.latest_event_date(work).await?, true)
                .map_err(StorageError::state)?
        };
        let latest = latest_checkin(self, work).await?;
        let commit = NewCheckIn {
            spec: PrivateManifestSpec {
                parents: PrivateParents::Branch {
                    first: manifest_parent(c.parent),
                    start: cancel.map(|cancel| BranchStart {
                        cancel: Some(cancel),
                    }),
                    close: false,
                },
                files: &[],
                actor: c.actor,
                comment: c.comment,
                date: date.as_bytes(),
                branch: c.branch,
                tags: &[],
                code: Some(c.card),
            },
            files: &files,
            parents: Parents {
                root,
                primary: c.parent,
                included: None,
                private: true,
                branch: Some(BranchParent {
                    extra: &[],
                    name: c.branch,
                    cancel,
                    start: cancel.is_some(),
                    origin: (0, 0.0),
                    close: false,
                }),
            },
            after: c.parent.julian.max(latest),
            receipt: c.receipt,
            ready: None,
        };
        debug_assert_eq!(
            super::compartment_branch::compartment_id(c.branch),
            Some(c.id)
        );
        let (rid, name, _) = self
            .write_check_in(principal, commit, None, plan, limits, work, parse, PHASES)
            .await?;
        Ok((rid, name))
    }
}

/// What a writer of a C that names a code check-in X needs to pin the children of X
/// (CBR-05a).
pub(super) struct Pin<'a> {
    /// The registry ID and the name of the compartment.
    pub(super) compartment: (&'a str, &'a str),
    /// The RID and the hash of X.
    pub(super) x: (i64, &'a str),
    /// The paired C of X before the write, whole, or the shared root when X has none.
    pub(super) paired: &'a RecordedCommit,
    /// The actor of the command.
    pub(super) actor: &'a [u8],
    /// The date of the first check-in of the command.
    pub(super) date: &'a [u8],
    /// The receipt of the command.
    pub(super) receipt: i64,
}

impl WriteTransaction<'_> {
    /// Write a pin C for each child of X on another branch that no C of the compartment
    /// names, before a C that names X (CBR-05a).
    ///
    /// The pin C names the child, holds the tree of the paired C of X less each purged path,
    /// and follows that C. When X has no paired C, it follows the root and holds no F card.
    /// It goes on the compartment branch of the branch of the child. A child with no branch
    /// gives no name, so it gets no pin C. A pin C triggers no pin of its own.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `pin` - The compartment, X and its paired C, and the facts of the command.
    /// * `root` - The shared root.
    /// * `written` - The count of check-ins that the command wrote before, which decides
    ///   the date of the first pin C.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// The count of pin C written, which the generation of the working copy counts.
    /// # Errors
    /// Gives the refusals of the reads and of the write of a check-in.
    #[allow(
        clippy::too_many_arguments,
        reason = "a pin takes its facts, the root and the ledgers"
    )]
    pub(super) async fn write_pins(
        &mut self,
        principal: &crate::storage::policy::Principal,
        pin: &Pin<'_>,
        root: &RecordedCommit,
        written: i64,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
    ) -> Result<i64, StorageError> {
        let width = limits.parser.input_bytes;
        let (id, name) = pin.compartment;
        let x_branch = if pin.x.1 == root.hash {
            Some("trunk".to_owned())
        } else {
            self.checkin_branch(pin.x.0, width, work).await?
        };
        let children = bounded_rows(
            self,
            "SELECT p.cid,b.uuid FROM plink p JOIN blob b ON b.rid=p.cid WHERE p.pid=?1 AND p.isprim=1 ORDER BY p.cid",
            vec![Value::Integer(pin.x.0)],
            limits.parser.entries,
            width,
            work,
        )
        .await?;
        let mut count = 0i64;
        for row in &children {
            let (child, child_hash) = super::compartment_branch::rid_and_hash(Some(row))?
                .ok_or(StorageError::state("recording pin shape"))?;
            // A child with no branch gives no name for a pin C. A child on the branch of X,
            // a child on a reserved branch and a child that a C names take no pin.
            let named = self
                .newest_c_naming(id, &child_hash, i64::MAX, work)
                .await?
                .is_some();
            let child_branch = self.checkin_branch(child, width, work).await?;
            let Some(child_branch) = child_branch.filter(|branch| {
                !named
                    && Some(branch) != x_branch.as_ref()
                    && !super::compartment_branch::reserved(branch)
            }) else {
                continue;
            };
            let branch = super::compartment_branch::code_branch_name(id, &child_branch);
            let comment = format!("Keep the notes of {name} at the start of {child_branch}");
            let c = NewC {
                id,
                branch: &branch,
                parent: pin.paired,
                // With no paired C of X, the pin C follows the root and holds no F card.
                files: if pin.paired.hash == root.hash {
                    &[]
                } else {
                    &pin.paired.files
                },
                card: CodeCard {
                    kind: CardKind::Code,
                    value: &child_hash,
                },
                actor: pin.actor,
                comment: comment.as_bytes(),
                date: pin.date,
                written: written + count,
                receipt: pin.receipt,
            };
            self.write_c(
                principal,
                c,
                root,
                DeltaPlan::default(),
                limits,
                work,
                parse,
            )
            .await?;
            count += 1;
        }
        Ok(count)
    }

    /// Store, parse, project and deltify one check-in of a commit.
    ///
    /// The first public check-in of a branch other than `trunk` also writes the config
    /// row `gossil-branch:NAME`, through [`super::branches::record_shared_branch`].
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `commit` - The check-in.
    /// * `published` - For a public check-in, the list of the artifacts that the commit
    ///   made public, which takes its manifest.
    /// * `plan` - The deltas of its files.
    /// * `limits` - The ceilings of one artifact.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// * `phases` - The failure points after the store, the projection and the deltas.
    /// # Returns
    /// The RID, the hash and the Julian date of the check-in.
    /// # Errors
    /// Refuses a manifest that cannot be built or parsed, a date that does not follow
    /// its parents, a manifest that does not own the receipt, and the refusals of the
    /// projection and the deltas.
    #[allow(
        clippy::too_many_arguments,
        reason = "one check-in takes its plan, its class and the ledgers of the commit"
    )]
    pub(super) async fn write_check_in(
        &mut self,
        principal: &crate::storage::policy::Principal,
        commit: NewCheckIn<'_>,
        published: Option<&mut Vec<String>>,
        plan: DeltaPlan,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut super::ParseWork,
        phases: [RecordingPhase; 3],
    ) -> Result<(i64, String, f64), StorageError> {
        let [stored, projected, deltified] = phases;
        let references: Vec<_> = commit
            .files
            .iter()
            .map(|f| ManifestFile {
                path: &f.path,
                hash: &f.hash,
                mode: f.mode,
            })
            .collect();
        let bytes = build_private_manifest(
            &PrivateManifestSpec {
                files: &references,
                ..commit.spec
            },
            work,
            limits.parser.input_bytes,
        )?;
        work.charge_decoded(bytes.len())?;
        let name = native_name(&bytes, work)?;
        // Store the manifest before the parse, which then takes the bytes and holds no
        // copy, so a long comment is held at most three times at once.
        let rid = self
            .recording_put(
                principal,
                &name,
                &bytes,
                commit.receipt,
                published,
                limits,
                work,
            )
            .await?;
        let artifact = parse_check_in(
            self,
            bytes,
            (commit.parents.root.julian, commit.after),
            parse,
            work,
        )
        .await?;
        let julian = artifact
            .date()
            .ok_or(StorageError::state("recording native date unavailable"))?;
        // A manifest that was stored before keeps its old receipt.
        let inserted = bounded_scalar(
            self,
            "SELECT rcvid FROM blob WHERE rid=?1",
            vec![Value::Integer(rid)],
            work,
        )
        .await?;
        (inserted == commit.receipt)
            .then_some(())
            .ok_or(StorageError::state(
                "recording manifest must own operation receipt",
            ))?;
        // A check-in C keeps its code card in the derived table `g_code_card`, which the
        // reads of the paired C use and the full proof replays.
        if let Some(card) = commit.spec.code {
            let id = super::compartment_branch::compartment_id(commit.spec.branch).ok_or(
                StorageError::state("recording code card off a compartment branch"),
            )?;
            self.store_code_card(rid, id, card, work).await?;
        }
        recording_boundary(stored)?;
        // The first public check-in of a branch other than `trunk` makes the branch
        // shared, so the config row of the branch says so, in the same transaction.
        if let Some(branch) = commit.parents.branch
            && branch.start
            && !commit.parents.private
        {
            super::branches::record_shared_branch(self, branch.name, work).await?;
        }
        self.project_recording(
            commit.parents,
            ProjectionInput {
                rid,
                artifact,
                files: commit.files,
            },
            limits,
            work,
        )
        .await?;
        recording_boundary(projected)?;
        // As fossil commit does, store the previous version of each changed file and
        // the parent manifest as deltas of the new ones, then read each back. No public
        // artifact becomes a delta of a private one.
        deltify_check_in(
            self,
            plan,
            rid,
            commit.parents.primary.rid,
            commit.parents.included.map(|merge| merge.rid),
            commit.ready,
            work,
        )
        .await?;
        recording_boundary(deltified)?;
        Ok((rid, name, julian))
    }

    /// Insert the one local-origin receipt of a changed commit.
    ///
    /// The actor bytes do not establish a native uid.
    /// # Arguments
    /// * `began` - The time at which the commit began, from [`recording_clock`].
    /// * `work` - Borrowed operation ledger.
    /// # Returns
    /// The receive ID of the new receipt.
    /// # Errors
    /// Refuses SQL failures and the injected failure of the receipt phase.
    pub(super) async fn recording_receipt(
        &mut self,
        began: Value,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        self.recording_execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,?1,NULL,NULL)",
            vec![began],
            work,
        )
        .await?;
        self.recording_execute(super::GOSSIL_RECEIVE, vec![], work)
            .await?;
        recording_boundary(RecordingPhase::Receipt)?;
        bounded_scalar(self, "SELECT max(rcvid) FROM rcvfrom", vec![], work).await
    }

    /// Insert verified full content or reuse an unchanged admitted identity.
    /// # Arguments
    /// * `principal` - Privately authenticated owner.
    /// * `name` - Verified full SHA3 native identity.
    /// * `bytes` - Captured full payload or canonical manifest.
    /// * `receipt` - This changed operation's sole local-origin receive record.
    /// * `published` - For a shared commit, the list of the artifacts that it made
    ///   public. The content is then public. A new artifact gets no `private` row and
    ///   enters `unclustered`, and an existing private file version is published
    ///   through [`WriteTransaction::make_public`]. Its name joins the list. `None`
    ///   stores private content.
    /// * `limits` - Finite native envelope ceilings.
    /// * `work` - Borrowed whole-operation ledger.
    /// # Returns
    /// Existing unchanged RID, or the RID of the new full content.
    /// # Errors
    /// Rejects shun, unavailable existing content, conflicts, bounds or SQL errors.
    /// Refuses to publish an existing private artifact that is not a file of a
    /// check-in, such as an issue.
    #[allow(
        clippy::too_many_arguments,
        reason = "one put takes the identity, the bytes, the receipt and the class of one artifact"
    )]
    pub(super) async fn recording_put(
        &mut self,
        principal: &crate::storage::policy::Principal,
        name: &str,
        bytes: impl Into<std::borrow::Cow<'_, [u8]>>,
        receipt: i64,
        published: Option<&mut Vec<String>>,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        self.recording_put_payload(
            principal,
            name,
            Payload::Bytes(bytes.into()),
            receipt,
            published,
            limits,
            work,
        )
        .await
    }

    /// Store one artifact as [`Self::recording_put`] does, from its bytes or from the
    /// envelope that a commit made before its transaction.
    ///
    /// An envelope stands for bytes whose name the commit computed when it read them,
    /// and which it compressed with the level and the ceiling of this put. When the
    /// name is already stored, the put decodes the envelope and compares the bytes with
    /// the stored ones, as it compares full bytes.
    /// # Arguments
    /// * `principal` - Privately authenticated owner.
    /// * `name` - The full SHA3 native identity.
    /// * `payload` - The bytes, or the envelope and the size of its bytes.
    /// * `receipt` - This changed operation's sole local-origin receive record.
    /// * `published` - As for [`Self::recording_put`].
    /// * `limits` - Finite native envelope ceilings.
    /// * `work` - Borrowed whole-operation ledger.
    /// # Returns
    /// Existing unchanged RID, or the RID of the new content.
    /// # Errors
    /// The refusals of [`Self::recording_put`], and an envelope that does not decode to
    /// its size. Refuses a public artifact while the restore guard stands, before any
    /// write, through [`WriteTransaction::refuse_restore_guard`].
    #[allow(
        clippy::too_many_arguments,
        reason = "one put takes the identity, the bytes, the receipt and the class of one artifact"
    )]
    pub(super) async fn recording_put_payload(
        &mut self,
        principal: &crate::storage::policy::Principal,
        name: &str,
        payload: Payload<'_>,
        receipt: i64,
        published: Option<&mut Vec<String>>,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        // While the restore guard stands, no public artifact is stored. Each public
        // check-in, shared branch, public tag and public control artifact comes here.
        if published.is_some() {
            self.refuse_restore_guard().await?;
        }
        let size = match &payload {
            Payload::Bytes(bytes) => bytes.len() as u64,
            Payload::Packed { size, .. } => *size,
        };
        if size > u64::from(limits.content.max_output_bytes) {
            return Err(StorageError::state("recording content output limit"));
        }
        // The size is under the output ceiling, so it fits usize.
        let length = usize::try_from(size).unwrap_or(usize::MAX);
        work.charge_decoded(length)?;
        if let Payload::Bytes(bytes) = &payload {
            self.verify_content_name(name, bytes)?;
        }
        let existing = bounded_rows(
            self,
            "SELECT rid FROM blob WHERE uuid=?1",
            vec![Value::Text(name.into())],
            1,
            64,
            work,
        )
        .await?;
        if !existing.is_empty() {
            let rid = scalar_i64(&existing)?;
            let old = self
                .read_recording_content_budget(principal, name, work)
                .await?;
            let bytes = payload.into_bytes(length)?;
            require_same_content(&old, &bytes)?;
            // Free both copies before a publication reads and rewrites the stored version,
            // so that the peak of the commit holds one copy of a large file at a time.
            drop(old);
            drop(bytes);
            if let Some(published) = published
                && bounded_scalar(
                    self,
                    "SELECT count(*) FROM private WHERE rid=?1",
                    vec![Value::Integer(rid)],
                    work,
                )
                .await?
                    != 0
            {
                // Only the version of a file may become public. A shared file whose
                // bytes are those of an issue, a tag or a private manifest would publish
                // it, also when a private file of the same bytes made it a file version.
                if bounded_scalar(
                    self,
                    "SELECT EXISTS(SELECT 1 FROM mlink WHERE fid=?1) AND NOT EXISTS(SELECT 1 FROM event WHERE objid=?1) AND NOT EXISTS(SELECT 1 FROM plink WHERE cid=?1) AND NOT EXISTS(SELECT 1 FROM ticketchng WHERE tkt_rid=?1) AND NOT EXISTS(SELECT 1 FROM tagxref WHERE srcid=?1)",
                    vec![Value::Integer(rid)],
                    work,
                )
                .await?
                    == 0
                {
                    return Err(StorageError::state(format!(
                        "a shared file has the bytes of the private artifact {name}, which is not the version of a file alone but also, or only, an issue, a tag or a private check-in; Gossil does not make it public. Change the file, then commit again"
                    )));
                }
                self.make_public(rid, work).await?;
                published.push(name.to_owned());
            }
            return Ok(rid);
        }
        if bounded_scalar(
            self,
            "SELECT count(*) FROM shun WHERE uuid=?1",
            vec![Value::Text(name.into())],
            work,
        )
        .await?
            != 0
        {
            // A purge shuns each hash that it removes, and Gossil does not store it
            // again, as Fossil refuses to receive a shunned hash.
            return Err(StorageError::state(match self.purged_on(name).await? {
                Some((path, at)) => format!(
                    "recording content shunned: these bytes are the version {name} of {path}, which gos v purge removed on {at}; Gossil does not store them again. Change the working file, or remove it, then commit again"
                ),
                None => "recording content shunned".to_owned(),
            }));
        }
        work.charge_decoded(
            length
                .checked_add(8192)
                .ok_or_else(|| StorageError::state("recording compression work overflow"))?,
        )?;
        let ceiling = work.packed_output_ceiling();
        let too_large = |error: Option<crate::compression::BlobError>| {
            let message = format!(
                "the content {name} of {length} bytes does not compress into the {ceiling} bytes that one stored artifact may have"
            );
            match error {
                Some(error) => StorageError::caused(message, error),
                None => StorageError::state(message),
            }
        };
        let packed = match payload {
            Payload::Bytes(bytes) => {
                // The ceiling is the only failure that a real input meets.
                let packed = crate::compression::pack_bounded(&bytes, -1, ceiling)
                    .map_err(|e| too_large(Some(e)))?;
                // Free owned bytes before SQLite copies the envelope, so the peak holds
                // the envelope, its bound copy and the record, and not the file as well.
                drop(bytes);
                release_freed_memory(size as i64);
                packed
            }
            Payload::Packed { envelope, .. } if envelope.len() > ceiling => {
                return Err(too_large(None));
            }
            Payload::Packed { envelope, .. } => envelope,
        };
        work.charge_stored(packed.len())?;
        let size = size as i64;
        self.recording_execute(
            "INSERT INTO blob(rcvid,size,uuid,content) VALUES(?1,?2,?3,?4)",
            vec![
                Value::Integer(receipt),
                Value::Integer(size),
                Value::Text(name.into()),
                Value::Blob(packed),
            ],
            work,
        )
        .await?;
        let rid = bounded_scalar(
            self,
            "SELECT rid FROM blob WHERE uuid=?1",
            vec![Value::Text(name.into())],
            work,
        )
        .await?;
        // New public content enters `unclustered`, as `content_put` of Fossil does. New
        // private content enters `private` and the private ledger, which lists each
        // private artifact that Gossil wrote.
        if let Some(published) = published {
            published.push(name.to_owned());
            self.recording_execute(
                "INSERT INTO unclustered(rid) VALUES(?1)",
                vec![Value::Integer(rid)],
                work,
            )
            .await?;
        } else {
            self.recording_execute(
                "INSERT INTO private(rid) VALUES(?1)",
                vec![Value::Integer(rid)],
                work,
            )
            .await?;
            self.recording_execute(
                "INSERT INTO g_private_ledger(rid) VALUES(?1)",
                vec![Value::Integer(rid)],
                work,
            )
            .await?;
        }
        self.recording_execute(
            "INSERT INTO unsent(rid) VALUES(?1)",
            vec![Value::Integer(rid)],
            work,
        )
        .await?;
        Ok(rid)
    }
}

/// What a commit learned of a tracked file with a recorded version, before it decides
/// whether the bytes are unchanged.
enum Looked {
    /// No byte was needed.
    Skipped,
    /// The native name of the bytes that the commit or its preparation read.
    Hash(String),
    /// The system denied the open, so nothing was read.
    Denied,
}

/// The content that [`WriteTransaction::recording_put_payload`] stores.
pub(super) enum Payload<'a> {
    /// The full bytes, which the put checks against their name and compresses.
    Bytes(std::borrow::Cow<'a, [u8]>),
    /// The envelope that a commit made before its transaction from bytes whose name it
    /// computed, and the size of those bytes.
    Packed {
        /// The size of the bytes in the envelope.
        size: u64,
        /// The envelope, which `pack_bounded` made at level -1.
        envelope: Vec<u8>,
    },
}

impl<'a> Payload<'a> {
    /// Give the full bytes, and decode an envelope to them.
    /// # Arguments
    /// * `size` - The size of the bytes.
    /// # Returns
    /// The bytes.
    /// # Errors
    /// Refuses an envelope that does not decode to exactly `size` bytes.
    fn into_bytes(self, size: usize) -> Result<std::borrow::Cow<'a, [u8]>, StorageError> {
        match self {
            Payload::Bytes(bytes) => Ok(bytes),
            Payload::Packed { envelope, .. } => match crate::compression::unpack(&envelope, size) {
                Ok(crate::compression::Unpacked::Bytes(bytes)) if bytes.len() == size => {
                    Ok(std::borrow::Cow::Owned(bytes))
                }
                _ => Err(StorageError::state(
                    "recording prepared envelope does not decode",
                )),
            },
        }
    }
}

/// Parse the manifest of a new check-in without a copy, and check that its date
/// follows each parent and every check-in of the repository.
/// # Arguments
/// * `tx` - The transaction of the commit, which converts the date.
/// * `bytes` - The manifest, which the parsed artifact keeps.
/// * `floors` - The Julian date of the shared root, and the newest Julian date of the
///   parents and of every check-in, those of the private branches included.
/// * `parse` - Shared cumulative parser ledger.
/// * `work` - Shared total content/SQL/hash ledger.
/// # Returns
/// The parsed manifest.
/// # Errors
/// Refuses a manifest that does not parse or has no date, and a manifest whose date
/// does not follow both floors. Fails when a ledger is exhausted.
async fn parse_check_in(
    tx: &mut WriteTransaction<'_>,
    bytes: Vec<u8>,
    floors: (f64, f64),
    parse: &mut super::ParseWork,
    work: &mut Budget,
) -> Result<crate::artifact::ParsedArtifact, StorageError> {
    let artifact = parse_owned_recording_budgeted(tx, bytes, parse, work).await?;
    let julian = artifact
        .date()
        .ok_or_else(|| StorageError::state("recording native date unavailable"))?;
    if !julian.is_finite() || julian <= floors.0 {
        return Err(StorageError::state(format!(
            "recording SQL date must follow every parent; the root check-in is at {}; {}",
            julian_text(floors.0),
            crate::storage::later_date(&julian_text(floors.0))
        )));
    }
    // The second floor is the newest of the parents and of every check-in, also those
    // of the private branches, so that the dates keep the order of the receipts.
    if julian <= floors.1 {
        let newest = julian_text(floors.1);
        return Err(StorageError::state(format!(
            "the date of a new check-in must follow every check-in of the repository, private branches included; the newest is at {newest}; {}",
            crate::storage::later_date(&newest)
        )));
    }
    Ok(artifact)
}

/// Give a Julian day as the text of a date and time in UTC, to the millisecond.
/// # Arguments
/// * `julian` - The Julian day.
/// # Returns
/// The text, such as `2026-12-01 09:00:00.000`, or the number of the day when
/// it is out of range.
pub(super) fn julian_text(julian: f64) -> String {
    let millis = ((julian - 2_440_587.5) * 86_400_000.0).round() as i64;
    chrono::DateTime::from_timestamp_millis(millis).map_or_else(
        || julian.to_string(),
        |date| date.format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
    )
}

/// Name a recorded check-in as a parent of a new manifest.
/// # Arguments
/// * `commit` - The check-in.
/// # Returns
/// Its hash and date.
pub(super) fn manifest_parent(commit: &RecordedCommit) -> ManifestParent<'_> {
    ManifestParent {
        hash: &commit.hash,
        date: &commit.date,
    }
}

impl WriteTransaction<'_> {
    /// Tell whether a public check-in is an open leaf, which Fossil commits on with no
    /// new fork.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for a public leaf with no `closed` tag.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn open_public_leaf(
        &mut self,
        rid: i64,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        Ok(bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM leaf WHERE rid=?1) AND NOT EXISTS(SELECT 1 FROM private WHERE rid=?1) AND NOT EXISTS(SELECT 1 FROM tagxref WHERE rid=?1 AND tagid=9 AND tagtype>0)",
            vec![Value::Integer(rid)],
            work,
        )
        .await?
            == 1)
    }
}

/// Refuse a commit from a version that is not the tip that it must start from.
/// # Arguments
/// * `current` - The hash of the version that the working copy is at.
/// * `tip` - The leaf of the branch of the checkout.
/// * `line` - The branch of the tip, such as `branch trunk`.
/// * `open` - The open leaf of another branch of the same name, when the tip is closed
///   and one exists, so that the tip cannot be reopened.
/// # Returns
/// The refusal, which names the leaf of the line of the checkout, says when it is
/// closed, and gives the two ways out: a new branch, or an update to the tip.
pub(super) fn would_fork(current: &str, tip: &BranchTip, line: &str, open: Option<&str>) -> String {
    let tip = match (tip.closed, open) {
        (true, Some(open)) => format!(
            "the leaf of its {line} is {}, which is closed, and another leaf of that name is open at {open}, so that leaf cannot be reopened. Run gos v update {open} to commit on the open leaf",
            tip.hash
        ),
        (true, None) => format!(
            "the leaf of its {line} is {}, which is closed. Reopen it with gos v branch reopen {} before an update and a commit there",
            tip.hash, tip.hash
        ),
        (false, _) => format!("the tip of its {line} is {}", tip.hash),
    };
    format!(
        "would fork: the working copy is at {current}, and {tip}. \
         Each chain of commits needs a name: commit with --branch NAME to start a new branch here. \
         Or run gos v update to move to the tip, then commit. \
         To keep an edit made here, copy the working file aside, drop the edit with gos v revert --path PATH, \
         update, and make the edit again in the new version of the working file, \
         instead of copying your copy back, which would undo each change of the new tip. Then commit."
    )
}

/// Find the open leaf of another line of the name of a leaf, in the same scope.
/// # Arguments
/// * `tip` - The leaf.
/// * `walk` - The walk of the tips.
/// # Returns
/// The hash of the open leaf, or `None`. A branch has at most one open leaf in each
/// scope.
fn open_line<'a>(tip: &BranchTip, walk: &'a super::recorded_history::Walk) -> Option<&'a str> {
    walk.branch_tips
        .iter()
        .find(|other| {
            other.name == tip.name
                && other.private == tip.private
                && !other.closed
                && other.hash != tip.hash
        })
        .map(|other| other.hash.as_str())
}

/// Refuse a commit against a closed leaf, as Fossil does.
/// # Arguments
/// * `at` - The hash of the leaf.
/// * `tip` - The leaf, with its name and scope.
/// * `walk` - The walk of the tips, which holds each other line of the name.
/// # Returns
/// The refusal, which gives the two ways out. When another line of the name is open,
/// a reopen would be refused, so the refusal names that line. When another closed line
/// has the name, the reopen names the hash of the leaf.
fn closed_leaf(at: &str, tip: &BranchTip, walk: &super::recorded_history::Walk) -> String {
    let scope = if tip.private { "private" } else { "shared" };
    let name = &tip.name;
    let way = match open_line(tip, walk) {
        Some(open) => format!(
            "Another leaf of that name is open at {open}, so this leaf cannot be reopened. Run gos v update {open} to commit on that leaf"
        ),
        None if walk.branch_tips.iter().any(|other| {
            other.name == *name && other.private == tip.private && other.hash != tip.hash
        }) =>
        {
            format!("Reopen it with gos v branch reopen {at}")
        }
        None => format!("Reopen it with gos v branch reopen {name}"),
    };
    format!(
        "cannot commit against a closed leaf: {at} is the closed leaf of the {scope} branch {name:?}. {way}, or start a new branch with --branch NAME"
    )
}

/// The options of `fossil commit` that [`LocalOwnerRepository::commit_with_options`]
/// takes.
#[derive(Clone, Copy, Debug, Default)]
pub struct CommitOptions<'a> {
    /// The name of a new branch, for `commit --branch`. It is private, unless `shared`.
    pub branch: Option<&'a str>,
    /// Start a shared branch with `branch`, for `commit --branch NAME --scope shared`,
    /// from a public head. Without `branch` the commit refuses it.
    pub shared: bool,
    /// Close the branch of the new check-in, for `commit --close`.
    pub close: bool,
    /// The name of each tag of `commit --tag`, which the new check-in carries.
    pub tags: &'a [&'a str],
    /// Roll the transaction back at the end.
    pub dry_run: bool,
    /// The value of `commit --compartment NAME`. `main` records the code only, and the
    /// name of a compartment records that compartment only. `None` records every part.
    pub compartment: Option<&'a str>,
    /// Record the working files of every native compartment and not those of the code, for
    /// the snapshot of `gos v change bind --head`. A change of the code is left as it is, and
    /// refuses nothing. With `compartment` it records that one compartment, and it refuses the
    /// options of the code branch.
    pub compartments_only: bool,
    /// Write the native version of the check-in of the code, and a point of a change, in the
    /// same transaction, for `gos v commit`, through `write_commit_point`. `None` writes no point.
    /// A commit of the snapshot of `bind --head` refuses it.
    pub change: Option<super::change_commit::CommitChange<'a>>,
}

/// What a shared commit on a shared branch other than `trunk` builds on.
pub(super) struct SharedCommit {
    /// The name of the branch.
    pub(super) name: String,
    /// The parent of the new S.
    pub(super) parent: RecordedCommit,
    /// For the first S of a new branch, the branch that its T card cancels.
    pub(super) cancel: Option<String>,
}

/// What a commit on a private branch builds on.
pub(super) struct BranchCommit {
    /// The name of the branch.
    pub(super) name: String,
    /// The one parent of the new W.
    pub(super) first: RecordedCommit,
    /// For the first W of a new branch, the branch that its T card cancels.
    pub(super) cancel: Option<String>,
}

/// Give the date of the newest check-in of the repository.
/// # Arguments
/// * `tx` - The transaction.
/// * `work` - The operation ledger.
/// # Returns
/// The Julian date, or 0 with no check-in.
/// # Errors
/// Refuses SQL failures.
pub(super) async fn latest_checkin(
    tx: &mut WriteTransaction<'_>,
    work: &mut Budget,
) -> Result<f64, StorageError> {
    work.charge_decoded(128)?;
    let rows = tx
        .query_bound("SELECT max(mtime) FROM event WHERE type='ci'", vec![])
        .await?;
    Ok(first_date(&rows))
}

/// Read the one date of a query of `max(mtime)`.
/// # Arguments
/// * `rows` - The rows of the query.
/// # Returns
/// The date as a Julian day, or 0 when the query gave no date.
pub(super) fn first_date(rows: &[Vec<Value>]) -> f64 {
    match rows.first().map(Vec::as_slice) {
        Some([Value::Real(date)]) => *date,
        Some([Value::Integer(date)]) => *date as f64,
        _ => 0.0,
    }
}

/// The refusal of a change of the code of a working copy whose root holds `.git`.
const GIT_CODE: &str = "commit refuses the changes of the code: the root of this working copy holds .git, so Git holds the code of this working copy, and Gossil records only the working files of the compartments here (decision 9). Commit the code with git. This build cannot yet stop tracking a working file of the code here, so a commit of the compartments waits until each such working file holds the bytes that Gossil recorded";

/// The refusal of `--branch`, `--tag` or `--close` beside `--compartment NAME` of a
/// compartment, which writes no check-in of the code.
const PART_OPTIONS: &str = "commit refuses --branch, --tag and --close with --compartment NAME of a compartment: they name the check-in of the code, which a commit of one compartment does not write. Commit the code with --compartment main, or without --compartment";

/// The refusal of `commit --branch NAME --scope shared` with a change of the notes alone
/// (CBR-05), with status 69.
const NOTES_SHARED: &str = "commit refuses --branch NAME --scope shared here: only working files of the compartments changed, and a public code check-in with no change would publish its comment, which speaks of private notes. Commit with --branch NAME alone to start a private branch, or change the code too";

/// The refusal of `--branch`, `--tag` or `--close` in a commit that changes only the
/// working files of the compartments.
const CODE_OPTIONS: &str = "commit refuses --branch, --tag and --close here: they name the check-in of the code, and only working files of the compartments changed. Commit again without them";

/// `TrackedRow` holds the checkout record of one tracked path, as the commit read it.
struct TrackedRow {
    /// The key of the row within its checkout.
    id: i64,
    /// The recorded version, or 0 for an added path.
    rid: i64,
    /// The recorded executable flag.
    mode: i64,
    /// The recorded modification time, in whole seconds.
    mtime: i64,
    /// The recorded inode and change time, or `None` when the row has none.
    identity: Option<signature::Identity>,
    /// The size of the recorded version, or `None` for an added path.
    size: Option<i64>,
}

/// Read the clock of the database, as a Julian day, before a commit observes a file.
///
/// The receipt of the commit keeps this time. The guard of a racy file then counts from
/// a time no later than any read of the commit, and not from the time at which the
/// commit stores its first content.
/// # Arguments
/// * `tx` - The transaction of the commit.
/// * `work` - Borrowed operation ledger.
/// # Returns
/// The value of `julianday('now')`, or `NULL` when SQLite gives none. The commit
/// refuses a value that is not a real day with `recording clock invalid`, before it
/// observes a file.
/// # Errors
/// Refuses SQL failures and exhausted work.
pub(super) async fn recording_clock(
    tx: &mut WriteTransaction<'_>,
    work: &mut Budget,
) -> Result<Value, StorageError> {
    let rows = bounded_rows(tx, "SELECT julianday('now')", vec![], 1, 64, work).await?;
    Ok(rows.into_iter().flatten().next().unwrap_or(Value::Null))
}

/// The largest actor and comment of one commit together, in bytes: 999,998,976.
///
/// Commit stores both in one row of `event`. SQLite holds a row of at most
/// 1,000,000,000 bytes, the default `SQLITE_MAX_LENGTH` that Fossil also keeps, and
/// 1,024 bytes are kept for the other values of the row. Without this check, the
/// provider stores a longer comment as NULL, and the history no longer verifies.
/// The cause is in `libsql-sys` 0.10.0: its `bind_text` and `bind_blob` drop the
/// status of `sqlite3_bind_text` and `sqlite3_bind_blob`. SQLite refuses the value
/// with `SQLITE_TOOBIG` and leaves the parameter NULL, and the statement then runs.
pub(crate) const EVENT_ROW_BYTES: usize = 1_000_000_000 - 1024;

/// Refuse an actor and a comment that one `event` row cannot hold.
/// # Arguments
/// * `actor` - The bytes of the actor.
/// * `comment` - The bytes of the comment.
/// # Returns
/// Success when both fit in [`EVENT_ROW_BYTES`].
/// # Errors
/// Refuses a larger pair, with the size of each.
pub(super) fn fits_event_row(actor: usize, comment: usize) -> Result<(), StorageError> {
    if actor.saturating_add(comment) > EVENT_ROW_BYTES {
        return Err(StorageError::state(format!(
            "the comment of {comment} bytes and the actor of {actor} bytes are more than the {EVENT_ROW_BYTES} bytes of one event row"
        )));
    }
    Ok(())
}

#[cfg(test)]
/// Check the ceiling of one `event` row.
mod event_row {
    use super::*;

    /// An actor and a comment fit up to 999,998,976 bytes together, and one more byte is refused.
    #[test]
    /// # Panics
    /// Panics if the boundary moves or the refusal changes.
    fn the_event_row_ceiling_is_inclusive() {
        assert_eq!(EVENT_ROW_BYTES, 999_998_976);
        fits_event_row(4096, EVENT_ROW_BYTES - 4096).unwrap();
        fits_event_row(0, EVENT_ROW_BYTES).unwrap();
        assert_eq!(
            fits_event_row(4096, EVENT_ROW_BYTES - 4095)
                .unwrap_err()
                .to_string(),
            "the comment of 999994881 bytes and the actor of 4096 bytes are more than the 999998976 bytes of one event row"
        );
        assert!(fits_event_row(usize::MAX, usize::MAX).is_err());
    }
}

/// Refuse a commit while tracked files are missing, and name each one and the remedy.
/// # Arguments
/// * `missing` - The tracked paths with nothing at them, in pathname order.
/// # Returns
/// The refusal, which names each path, `gos v rm` and the restore.
fn missing_files(missing: &[&str]) -> String {
    let names = missing
        .iter()
        .map(|path| format!("{path:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    if missing.len() == 1 {
        format!(
            "the tracked file {names} is missing from the checkout; restore it, or run gos v rm to stop tracking it"
        )
    } else {
        format!(
            "the tracked files {names} are missing from the checkout; restore them, or run gos v rm to stop tracking them"
        )
    }
}

/// Preserve deduplication's byte-equality defense after both identities verify.
/// # Arguments
/// * `existing` - Complete verified existing content.
/// * `captured` - Complete verified candidate content.
/// # Returns
/// Success only for byte-for-byte equality, including empty and binary content.
/// # Errors
/// Rejects different lengths or bytes without changing identity or provenance.
fn require_same_content(existing: &[u8], captured: &[u8]) -> Result<(), StorageError> {
    if existing != captured {
        return Err(StorageError::state("conflicting recording content"));
    }
    Ok(())
}

/// Enumerate the private mutation checkpoints used by rollback instrumentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u16)]
pub(super) enum RecordingPhase {
    /// Local receive record exists.
    Receipt = 1,
    /// Full payloads are available.
    Payloads = 2,
    /// Canonical manifest is stored.
    Manifest = 4,
    /// Native links and event projections exist.
    Projections = 8,
    /// Tracked inventory references the new tree.
    Inventory = 16,
    /// Checkout heads and counters are updated.
    Heads = 32,
    /// Exact current receipt checksum is stored.
    Fingerprint = 64,
    /// The checks of each command passed again on the new state.
    Poststate = 128,
    /// The old versions are deltas of the new ones, and each reads back.
    Deltas = 256,
    /// The version and the point of the change of the commit are stored.
    Point = 512,
}

/// The phases of the check-in of a commit: stored, projected, deltified.
pub(super) const PHASES: [RecordingPhase; 3] = [
    RecordingPhase::Manifest,
    RecordingPhase::Projections,
    RecordingPhase::Deltas,
];

/// Describe one check-in that a commit writes.
pub(super) struct NewCheckIn<'a> {
    /// The parents, metadata and branch of the manifest. Its files come from `files`.
    pub(super) spec: PrivateManifestSpec<'a>,
    /// The complete tree, in path order.
    pub(super) files: &'a [RecordedFile],
    /// The parents, from the authenticated history.
    pub(super) parents: Parents<'a>,
    /// The Julian date that the check-in must follow.
    pub(super) after: f64,
    /// The receipt of the commit.
    pub(super) receipt: i64,
    /// The deltas of its files that the commit made before its transaction.
    pub(super) ready: Option<&'a dyn crate::storage::content::deltify::ReadyDeltas>,
}

/// Keep deterministic late-write failure injection private to source controls.
/// # Arguments
/// * `phase` - Exact private checkpoint after a whole native mutation phase.
/// # Returns
/// Success in production and when this phase is not selected by a unit control.
/// # Errors
/// Unit controls may inject an error that the enclosing transaction must roll back.
fn recording_boundary(phase: RecordingPhase) -> Result<(), StorageError> {
    #[cfg(test)]
    RECORDING_PHASES.with(|visited| visited.set(visited.get() | phase as u16));
    #[cfg(test)]
    if RECORDING_FAILURE.with(|selected| selected.get() == Some(phase)) {
        return Err(StorageError::state("injected recording failure"));
    }
    #[cfg(test)]
    if let Some(edit) = RECORDING_EDIT.with(|slot| slot.take()) {
        edit();
    }
    let _ = phase;
    Ok(())
}
/// The size, in bytes, from which commit returns the freed bytes of a file to the
/// system at once.
#[cfg(target_os = "macos")]
const RELEASE_BYTES: i64 = 16 << 20;

/// Return the freed bytes of a large file to the system before SQLite copies its
/// envelope. The macOS allocator keeps a freed block of up to about 128 MiB resident
/// for reuse, and the copies of SQLite are a little larger, so they cannot reuse it.
/// Without the release, a commit of a file of 100 MB peaks at about 4.1 times the
/// file, and with it at about 3.1 times. Other systems need no release.
/// # Arguments
/// * `size` - The size of the freed file.
fn release_freed_memory(size: i64) {
    #[cfg(target_os = "macos")]
    if size >= RELEASE_BYTES {
        unsafe extern "C" {
            /// Ask a malloc zone, or every zone for a null zone, to return free pages.
            fn malloc_zone_pressure_relief(
                zone: *mut libc::c_void,
                goal: libc::size_t,
            ) -> libc::size_t;
        }
        // SAFETY: a null zone asks every zone for relief, and a goal of 0 asks for as
        // much as each can give; the call frees no live allocation.
        unsafe {
            malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = size;
}

#[cfg(test)]
thread_local! {
    /// A synchronous thread-local selector; no environment or public authority.
    static RECORDING_FAILURE:std::cell::Cell<Option<RecordingPhase>>=const{std::cell::Cell::new(None)};
    /// Phases actually reached by a source unit control; no public observation API.
    static RECORDING_PHASES:std::cell::Cell<u16>=const{std::cell::Cell::new(0)};
    /// A change to working files that a source control makes at the next phase.
    static RECORDING_EDIT:std::cell::Cell<Option<Box<dyn FnOnce()>>>=const{std::cell::Cell::new(None)};
    /// A step that a source control runs after the commit reads its next file.
    static RECORDING_READ:std::cell::Cell<Option<Box<dyn FnOnce()>>>=const{std::cell::Cell::new(None)};
    /// The path of each file whose bytes the commit read, in order.
    static RECORDING_CAPTURED:std::cell::RefCell<Vec<String>>=const{std::cell::RefCell::new(Vec::new())};
    /// The path of each file that the commit took from its preparation, in order.
    static RECORDING_PREPARED:std::cell::RefCell<Vec<String>>=const{std::cell::RefCell::new(Vec::new())};
    /// Whether a commit prepares its files before its write transaction. A source
    /// control of the reads inside the transaction turns it off.
    static PREPARE:std::cell::Cell<bool>=const{std::cell::Cell::new(true)};
    /// A step that a source control runs after the preparation and before the write
    /// transaction.
    static AFTER_PREPARE:std::cell::Cell<Option<Box<dyn FnOnce()>>>=const{std::cell::Cell::new(None)};
}

/// `FailAt` makes each commit on this thread fail at one phase until it is dropped, even
/// when a test panics.
#[cfg(test)]
pub(super) struct FailAt;

#[cfg(test)]
impl FailAt {
    /// Make each commit on this thread fail at a phase.
    /// # Arguments
    /// * `phase` - The phase.
    /// # Returns
    /// The guard, which clears the phase when dropped.
    pub(super) fn new(phase: RecordingPhase) -> Self {
        RECORDING_FAILURE.with(|slot| slot.set(Some(phase)));
        Self
    }
}

#[cfg(test)]
impl Drop for FailAt {
    /// Clear the phase.
    fn drop(&mut self) {
        RECORDING_FAILURE.with(|slot| slot.set(None));
    }
}

/// `Unprepared` turns the preparation of commits off on this thread until it is
/// dropped, also when a test panics.
#[cfg(test)]
pub(super) struct Unprepared;

#[cfg(test)]
impl Unprepared {
    /// Turn the preparation off.
    /// # Returns
    /// The guard, which turns it on again when it is dropped.
    pub(super) fn new() -> Self {
        PREPARE.with(|prepare| prepare.set(false));
        Self
    }
}

#[cfg(test)]
impl Drop for Unprepared {
    fn drop(&mut self) {
        PREPARE.with(|prepare| prepare.set(true));
    }
}

#[cfg(test)]
/// Check private recording with fixtures and failure injection.
mod rollback_controls {
    use super::super::ParseWork;
    use super::*;
    use crate::storage::{InitializeOptions, Limits};

    /// Supply finite ceilings for full history and schema snapshot work.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Generous finite bounds.
    /// # Errors
    /// Cannot fail.
    fn bounds() -> AdmissionLimits {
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
    /// Supply complete finite descriptor bounds.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Finite tracking ceilings.
    /// # Errors
    /// Cannot fail.
    fn tracking() -> TrackingLimits {
        TrackingLimits {
            paths: 64,
            path_bytes: 4096,
            components: 32,
            retained_bytes: 1 << 20,
            io_buffer_bytes: 1024,
        }
    }
    /// Read every native and local table through the same retained connection.
    /// # Arguments
    /// * `owner` - Fixture owner with no outstanding transaction.
    /// # Returns
    /// Deterministically sorted complete table values.
    /// # Panics
    /// Panics if fixture provider queries fail.
    async fn snapshot(owner: &mut LocalOwnerRepository) -> Vec<(String, Vec<Vec<Value>>)> {
        let mut tx = owner.store.begin_write().await.unwrap();
        let mut names = tx
            .connection()
            .query(
                "SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name",
                (),
            )
            .await
            .unwrap();
        let mut tables = Vec::new();
        while let Some(row) = names.next().await.unwrap() {
            assert_eq!(row.column_count(), 1);
            tables.push(row.get::<String>(0).unwrap());
        }
        drop(names);
        let mut all = Vec::new();
        for name in tables {
            assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            let mut values = tx.query(&format!("SELECT * FROM {name}")).await.unwrap();
            values.sort_by_key(|row| format!("{row:?}"));
            all.push((name, values));
        }
        tx.commit().await.unwrap();
        all
    }
    /// Read all fixture tables without ending the reserved transaction.
    /// # Arguments
    /// * `tx` - Reserved native transaction containing any intentionally staged inputs.
    /// # Returns
    /// Complete sorted native and local table values.
    /// # Panics
    /// Panics on invalid fixture identifiers or provider failure.
    async fn transaction_snapshot(tx: &mut WriteTransaction<'_>) -> Vec<(String, Vec<Vec<Value>>)> {
        let names = tx
            .query("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
            .await
            .unwrap();
        let mut all = Vec::new();
        for row in names {
            assert_eq!(row.len(), 1);
            let name = row[0].as_text().expect("native table name");
            assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
            let mut values = tx.query(&format!("SELECT * FROM {name}")).await.unwrap();
            values.sort_by_key(|row| format!("{row:?}"));
            all.push((name.clone(), values));
        }
        all
    }

    /// A second check of the recording state in one write transaction runs the rule of
    /// the public artifacts again. It refuses a row that exposes a private check-in, when
    /// the transaction wrote that row after the first check.
    #[tokio::test]
    async fn a_second_check_runs_the_public_rule_again() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let b = bounds();
        let mut owner = LocalOwnerRepository::initialize(
            &temp.path().join("repo"),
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
        owner.register_checkout("work", &root, b).await.unwrap();
        let principal = crate::storage::policy::Principal {
            repository: owner.principal.repository.clone(),
            owner: owner.principal.owner.clone(),
        };
        let mut tx = owner.store.begin_write().await.unwrap();
        let mut work = Budget::new(b.content).unwrap();
        tx.check_recording_state(&principal, b, &mut work)
            .await
            .unwrap();
        // A public check-in whose parent is private, written after the first check, is
        // refused by the second, as the rule refuses it in any other write.
        let private_bytes = b"a private parent";
        let private_name =
            crate::content_hash::hex(&crate::content_hash::sha3(private_bytes, 256).unwrap());
        tx.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(900,NULL,?1,?2,?3)",
            vec![
                Value::Integer(private_bytes.len() as i64),
                Value::Text(private_name),
                Value::Blob(crate::compression::pack(private_bytes, -1).unwrap()),
            ],
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO private VALUES(900)").await.unwrap();
        let public_bytes = b"a public child";
        tx.execute_bound(
            "INSERT INTO blob(rid,rcvid,size,uuid,content) VALUES(901,NULL,?1,?2,?3)",
            vec![
                Value::Integer(public_bytes.len() as i64),
                Value::Text(crate::content_hash::hex(
                    &crate::content_hash::sha3(public_bytes, 256).unwrap(),
                )),
                Value::Blob(crate::compression::pack(public_bytes, -1).unwrap()),
            ],
        )
        .await
        .unwrap();
        tx.execute("INSERT INTO plink(pid,cid,isprim,mtime) VALUES(900,901,1,0)")
            .await
            .unwrap();
        let error = tx
            .check_recording_state(&principal, b, &mut work)
            .await
            .unwrap_err();
        assert!(error.operation.contains("names the private"), "{error}");
        tx.rollback().await.unwrap_err();
    }

    #[tokio::test]
    /// Real staged content exercises projection copy bounds, branch identity and rollback.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact entry and copy refusals, the refusal of a second parent before
    /// any write, a branch tag that takes the next free
    /// ID after tag 13, and a successful neighboring projection.
    /// # Panics
    /// Panics on an unexpected refusal, early write on budget failure or incomplete rollback.
    async fn staged_projection_bounds_and_tag_identity_roll_back_every_table() {
        for case in [
            "entry-limit",
            "copy-budget",
            "tag-identity",
            "two-parents",
            "positive",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let repo = temp.path().join("repo");
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            let b = bounds();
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
            let original = snapshot(&mut owner).await;
            // Authenticate fixture history in a completed read-only operation.
            let mut tx = owner.store.begin_write().await.unwrap();
            let mut fixture_work = Budget::new(b.content).unwrap();
            let mut fixture_parse = ParseWork::new(b.parser).unwrap();
            let history = tx
                .validate_recorded_history(
                    &owner.principal,
                    &view.head,
                    b,
                    &mut fixture_work,
                    &mut fixture_parse,
                )
                .await
                .unwrap();
            assert!(history.commits.is_empty());
            tx.rollback().await.unwrap();
            let projection_limits = if case == "entry-limit" {
                AdmissionLimits {
                    parser: crate::artifact::ParseLimits {
                        entries: 1,
                        ..b.parser
                    },
                    ..b
                }
            } else {
                b
            };
            // The private projection trial starts here. These matching ledgers are
            // borrowed through real receipt/content staging and projection without reset.
            let mut tx = owner.store.begin_write().await.unwrap();
            let mut work = Budget::new(projection_limits.content).unwrap();
            tx.recording_execute(
                "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
                vec![],
                &mut work,
            )
            .await
            .unwrap();
            let receipt =
                bounded_scalar(&mut tx, "SELECT max(rcvid) FROM rcvfrom", vec![], &mut work)
                    .await
                    .unwrap();
            let mut files = Vec::new();
            for (path, payload) in [("a", b"alpha".as_slice()), ("b", b"beta".as_slice())] {
                let hash = native_name(payload, &mut work).unwrap();
                let rid = tx
                    .recording_put(
                        &owner.principal,
                        &hash,
                        payload,
                        receipt,
                        None,
                        projection_limits,
                        &mut work,
                    )
                    .await
                    .unwrap();
                files.push(RecordedFile {
                    path: path.into(),
                    hash,
                    rid,
                    mode: 0,
                });
            }
            let references: Vec<_> = files
                .iter()
                .map(|file| ManifestFile {
                    path: &file.path,
                    hash: &file.hash,
                    mode: file.mode,
                })
                .collect();
            let bytes = build_private_manifest(
                &PrivateManifestSpec {
                    parents: PrivateParents::Branch {
                        first: ManifestParent {
                            hash: &history.shared.hash,
                            date: &history.shared.date,
                        },
                        start: Some(BranchStart {
                            cancel: Some("trunk"),
                        }),
                        close: false,
                    },
                    files: &references,
                    actor: b"Owner",
                    comment: b"projection",
                    date: b"2026-11-20T00:00:01",
                    branch: "feature",
                    tags: &[],
                    code: None,
                },
                &mut work,
                b.parser.input_bytes,
            )
            .unwrap();
            let hash = native_name(&bytes, &mut work).unwrap();
            let rid = tx
                .recording_put(
                    &owner.principal,
                    &hash,
                    &bytes,
                    receipt,
                    None,
                    projection_limits,
                    &mut work,
                )
                .await
                .unwrap();
            assert_eq!(
                tx.query_bound(
                    "SELECT rcvid FROM blob WHERE rid=?1",
                    vec![Value::Integer(rid)]
                )
                .await
                .unwrap(),
                vec![vec![Value::Integer(receipt)]]
            );
            // The commit parses the manifest before the projection, under the ceilings
            // of the CLI, so the entry ceiling of the projection does not stop the parse.
            let mut parse = ParseWork::new(b.parser).unwrap();
            let artifact = parse_owned_recording_budgeted(&mut tx, bytes, &mut parse, &mut work)
                .await
                .unwrap();
            if case == "tag-identity" {
                // Deliberately unsupported private-boundary state, never public producer output.
                tx.execute(
                    "INSERT INTO tag(tagid,tagname) VALUES(13,'unrelated-private-boundary')",
                )
                .await
                .unwrap();
            }
            let staged = transaction_snapshot(&mut tx).await;
            if case == "copy-budget" {
                // Consume the actual borrowed remaining allowance; keep the one ledger used above.
                // Per-envelope and stored ceilings stay much larger than one byte in this fixture.
                while work.packed_output_ceiling() > 1 {
                    work.charge_decoded(work.packed_output_ceiling() - 1)
                        .unwrap();
                }
                assert_eq!(work.packed_output_ceiling(), 1);
            }
            assert_eq!(files.len(), 2);
            let result = tx
                .project_recording(
                    Parents {
                        root: &history.shared,
                        primary: &history.shared,
                        // A second parent is a merge, which Gossil never writes.
                        included: (case == "two-parents").then_some(&history.shared),
                        private: true,
                        branch: Some(BranchParent {
                            name: "feature",
                            cancel: Some("trunk"),
                            start: true,
                            origin: (0, 0.0),
                            close: false,
                            extra: &[],
                        }),
                    },
                    ProjectionInput {
                        rid,
                        artifact,
                        files: &files,
                    },
                    projection_limits,
                    &mut work,
                )
                .await;
            if case == "entry-limit" {
                assert_eq!(
                    result.unwrap_err().operation,
                    "recording projection entry limit"
                );
                assert_eq!(
                    transaction_snapshot(&mut tx).await,
                    staged,
                    "projection wrote before entry preflight"
                );
            } else if case == "two-parents" {
                assert_eq!(result.unwrap_err().operation, "recording exact parents");
                assert_eq!(
                    transaction_snapshot(&mut tx).await,
                    staged,
                    "projection wrote before the check of its parents"
                );
            } else if case == "copy-budget" {
                assert_eq!(result.unwrap_err().operation, "total decoded content limit");
                assert_eq!(
                    transaction_snapshot(&mut tx).await,
                    staged,
                    "projection wrote before copy debit"
                );
            } else if case == "tag-identity" {
                // An issue may hold tag 13, so the branch tag takes the next free ID.
                // The post-state admission of the real call checks every tag row.
                result.unwrap();
                assert_eq!(
                    tx.query_bound(
                        "SELECT tagid FROM tagxref WHERE srcid=?1 AND tagtype=2 AND value IS NULL",
                        vec![Value::Integer(rid)]
                    )
                    .await
                    .unwrap(),
                    vec![vec![Value::Integer(14)]]
                );
                assert_ne!(transaction_snapshot(&mut tx).await, staged);
            } else {
                result.unwrap();
                assert_eq!(
                    tx.query_bound(
                        "SELECT pid,isprim FROM plink WHERE cid=?1",
                        vec![Value::Integer(rid)]
                    )
                    .await
                    .unwrap(),
                    vec![vec![Value::Integer(history.shared.rid), Value::Integer(1)]]
                );
                assert_eq!(
                    tx.query("SELECT name FROM filename ORDER BY name")
                        .await
                        .unwrap(),
                    vec![vec![Value::Text("a".into())], vec![Value::Text("b".into())]]
                );
                assert_eq!(
                    tx.query_bound(
                        "SELECT fid FROM mlink WHERE mid=?1 ORDER BY fnid",
                        vec![Value::Integer(rid)]
                    )
                    .await
                    .unwrap(),
                    files
                        .iter()
                        .map(|file| vec![Value::Integer(file.rid)])
                        .collect::<Vec<_>>()
                );
                assert_eq!(
                    tx.query_bound(
                        "SELECT tagid FROM tag WHERE tagname=?1",
                        vec![Value::Text("sym-feature".into())]
                    )
                    .await
                    .unwrap(),
                    vec![vec![Value::Integer(13)]]
                );
                assert_eq!(
                    tx.query_bound(
                        "SELECT count(*) FROM tagxref WHERE srcid=?1",
                        vec![Value::Integer(rid)]
                    )
                    .await
                    .unwrap(),
                    vec![vec![Value::Integer(3)]]
                );
                assert_eq!(
                    tx.query_bound(
                        "SELECT rid FROM leaf WHERE rid=?1",
                        vec![Value::Integer(rid)]
                    )
                    .await
                    .unwrap(),
                    vec![vec![Value::Integer(rid)]]
                );
            }
            tx.rollback().await.unwrap();
            assert_eq!(snapshot(&mut owner).await, original, "rollback for {case}");
            drop(owner);
            let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
            assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
            assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        }
    }

    /// Commit every tracked file of the checkout `work`: on the new private branch
    /// `feature` for `private`, and otherwise on the branch of the head.
    /// # Arguments
    /// * `owner` - The repository.
    /// * `private` - Start the private branch `feature`.
    /// * `request` - The request of the commit.
    /// # Returns
    /// The outcome of the commit.
    /// # Errors
    /// The refusals of the commit.
    async fn commit_as(
        owner: &mut LocalOwnerRepository,
        private: bool,
        request: PrivateRecordingRequest<'_>,
    ) -> Result<PrivateRecordingOutcome, StorageError> {
        let options = CommitOptions {
            branch: private.then_some("feature"),
            ..CommitOptions::default()
        };
        owner
            .commit_with_options("work", request, options, bounds(), tracking())
            .await
    }

    /// Reset injection even when an assertion unwinds.
    struct Reset;
    impl Drop for Reset {
        /// Clear the thread-local injection selector.
        /// # Arguments
        /// * `self` - Active fixture guard.
        /// # Returns
        /// Unit after clearing injection.
        /// # Errors
        /// Cannot fail.
        fn drop(&mut self) {
            RECORDING_FAILURE.with(|slot| slot.set(None));
        }
    }
    #[tokio::test]
    /// A library commit that asks for a shared branch with no name is refused before any
    /// read of the working copy, and the SQLite file keeps every byte.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after the refusal.
    /// # Panics
    /// Panics if the commit is not refused, or the SQLite file changes.
    async fn a_shared_start_needs_a_branch_name() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let b = bounds();
        let repo = temp.path().join("repo");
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
        let before = std::fs::read(&repo).unwrap();
        let request = PrivateRecordingRequest {
            clock: None,
            expected: &view,
            paths: &[],
            actor: b"Owner",
            comment: b"start",
            date: b"2026-11-20T00:00:01",
            hash_every_file: false,
        };
        let options = CommitOptions {
            shared: true,
            ..CommitOptions::default()
        };
        let error = owner
            .commit_with_options("work", request, options, b, tracking())
            .await
            .unwrap_err();
        assert_eq!(
            error.operation,
            "a commit starts a shared branch only with a name; give --branch NAME"
        );
        assert_eq!(std::fs::read(&repo).unwrap(), before);
    }

    #[tokio::test]
    /// The parse of a new check-in refuses an artifact with no date, and an artifact
    /// whose date does not follow the root. The manifest builder refuses an early date
    /// first, so only a direct call reaches these refusals.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after both refusals.
    /// # Panics
    /// Panics if either artifact parses as a check-in.
    async fn the_parse_of_a_check_in_refuses_a_missing_or_early_date() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let b = bounds();
        let mut owner = LocalOwnerRepository::initialize(
            &temp.path().join("repo"),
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
        let mut tx = owner.store.begin_write().await.unwrap();
        let mut work = Budget::new(b.content).unwrap();
        let mut parse = ParseWork::new(b.parser).unwrap();
        let mut history = tx
            .validate_recorded_history(&owner.principal, &view.head, b, &mut work, &mut parse)
            .await
            .unwrap();
        // A cluster is a valid artifact with no D card.
        let mut cluster = format!("M {}\n", history.shared.hash).into_bytes();
        let sum: String = crate::artifact_checksum::md5(&cluster)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        cluster.extend_from_slice(format!("Z {sum}\n").as_bytes());
        let refusal = parse_check_in(
            &mut tx,
            cluster,
            (history.shared.julian, history.shared.julian),
            &mut parse,
            &mut work,
        )
        .await
        .unwrap_err();
        assert!(
            refusal
                .to_string()
                .contains("recording native date unavailable")
        );
        let manifest = build_private_manifest(
            &PrivateManifestSpec {
                parents: PrivateParents::Branch {
                    first: ManifestParent {
                        hash: &history.shared.hash,
                        date: &history.shared.date,
                    },
                    start: Some(BranchStart {
                        cancel: Some("trunk"),
                    }),
                    close: false,
                },
                files: &[],
                actor: b"Owner",
                comment: b"late",
                date: b"2026-11-20T00:00:01",
                branch: "feature",
                tags: &[],
                code: None,
            },
            &mut work,
            b.parser.input_bytes,
        )
        .unwrap();
        // A root that is later than the manifest stands for a parent that the builder
        // did not see.
        history.shared.julian = f64::INFINITY;
        let refusal = parse_check_in(
            &mut tx,
            manifest,
            (history.shared.julian, history.shared.julian),
            &mut parse,
            &mut work,
        )
        .await
        .unwrap_err();
        assert!(
            refusal
                .to_string()
                .contains("recording SQL date must follow every parent")
        );
        tx.rollback().await.unwrap();
    }
    #[tokio::test]
    /// Inject after each mutation phase and require complete rollback plus reopen.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after every late-write checkpoint preserves complete prior state.
    /// # Panics
    /// Panics on any atomicity, counter or owner-proof regression.
    async fn every_recording_write_phase_rolls_back_every_table() {
        // A commit that starts a private branch and one on trunk, each at each phase.
        for (private, phase) in [true, false].into_iter().flat_map(|private| {
            [
                RecordingPhase::Receipt,
                RecordingPhase::Payloads,
                RecordingPhase::Manifest,
                RecordingPhase::Projections,
                RecordingPhase::Deltas,
                RecordingPhase::Inventory,
                RecordingPhase::Heads,
                RecordingPhase::Fingerprint,
                RecordingPhase::Poststate,
            ]
            .map(|phase| (private, phase))
        }) {
            let temp = tempfile::tempdir().unwrap();
            let repo = temp.path().join("repo");
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            std::fs::write(root.join("a"), b"payload").unwrap();
            let b = bounds();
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
                .add_files("work", &["a"], &view, b, tracking())
                .await
                .unwrap();
            let before = snapshot(&mut owner).await;
            let _reset = Reset;
            RECORDING_FAILURE.with(|slot| slot.set(Some(phase)));
            let error = commit_as(
                &mut owner,
                private,
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    actor: b"Owner",
                    comment: b"rollback",
                    date: b"2026-11-20T00:00:01",
                },
            )
            .await
            .unwrap_err();
            RECORDING_FAILURE.with(|slot| slot.set(None));
            assert_eq!(
                error.operation, "injected recording failure",
                "private {private} phase {phase:?}"
            );
            assert_eq!(
                snapshot(&mut owner).await,
                before,
                "private {private} phase {phase:?}"
            );
            drop(owner);
            let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
            assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
            assert_eq!(std::fs::read(root.join("a")).unwrap(), b"payload");
        }
    }

    #[tokio::test]
    /// A second commit that stores real deltas rolls back every table when it fails
    /// after any phase, and when the proof of a rewritten artifact refuses its bytes.
    /// Without a failure it stores the old file and the old manifest as deltas.
    /// # Panics
    /// Panics if a failed commit changes any table, if the proof accepts a broken
    /// delta, or if the clean commit stores no delta.
    async fn a_commit_with_deltas_rolls_back_at_each_phase_and_on_a_failed_proof() {
        // Both check-ins hold this comment.
        const COMMENT: &[u8] = &[b'c'; 400];
        // A private branch and trunk store the same deltas.
        for private in [true, false] {
            let temp = tempfile::tempdir().unwrap();
            let repo = temp.path().join("repo");
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            let old: Vec<u8> = (0..400)
                .flat_map(|line| format!("line {line}\n").into_bytes())
                .collect();
            std::fs::write(root.join("a"), &old).unwrap();
            let b = bounds();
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
                .add_files("work", &["a"], &view, b, tracking())
                .await
                .unwrap();
            let request = |view, date: &'static [u8]| PrivateRecordingRequest {
                clock: None,
                hash_every_file: true,
                expected: view,
                paths: &["a"],
                actor: b"Owner",
                comment: COMMENT,
                date,
            };
            commit_as(&mut owner, private, request(&view, b"2026-11-20T00:00:01"))
                .await
                .unwrap();
            let view = owner.checkout_view("work", b).await.unwrap();
            let mut new = old.clone();
            new.extend_from_slice(b"one more line\n");
            std::fs::write(root.join("a"), &new).unwrap();
            let before = snapshot(&mut owner).await;
            let _reset = Reset;
            for phase in [
                Some(RecordingPhase::Deltas),
                Some(RecordingPhase::Inventory),
                Some(RecordingPhase::Heads),
                Some(RecordingPhase::Fingerprint),
                Some(RecordingPhase::Poststate),
                None,
            ] {
                RECORDING_FAILURE.with(|slot| slot.set(phase));
                super::super::recording_deltas::TAMPER.with(|slot| slot.set(phase.is_none()));
                let error = owner
                    .commit_private_tracked_files(
                        "work",
                        request(&view, b"2026-11-20T00:00:02"),
                        b,
                        tracking(),
                    )
                    .await
                    .unwrap_err();
                RECORDING_FAILURE.with(|slot| slot.set(None));
                if phase.is_some() {
                    assert_eq!(
                        error.operation, "injected recording failure",
                        "private {private} {phase:?}"
                    );
                } else {
                    assert!(!super::super::recording_deltas::TAMPER.with(|slot| slot.get()));
                    assert_ne!(error.operation, "injected recording failure");
                }
                assert_eq!(
                    snapshot(&mut owner).await,
                    before,
                    "private {private} {phase:?}"
                );
            }
            owner
                .commit_private_tracked_files(
                    "work",
                    request(&view, b"2026-11-20T00:00:02"),
                    b,
                    tracking(),
                )
                .await
                .unwrap();
            let mut tx = owner.store.begin_write().await.unwrap();
            // The old version of "a", and the parent manifest. The long comment that
            // both manifests hold makes the delta of the parent under three quarters of
            // its size, so Fossil stores it as a delta too.
            assert_eq!(
                tx.query_bound("SELECT count(*) FROM delta", vec![])
                    .await
                    .unwrap(),
                vec![vec![Value::Integer(2)]]
            );
            tx.rollback().await.unwrap();
        }
    }

    #[tokio::test]
    /// A commit whose actor and comment do not fit one `event` row is refused before it
    /// opens a transaction, and changes no table. The provider would store such a comment
    /// as NULL.
    /// # Panics
    /// Panics if the commit accepts the request, gives another refusal or changes a table.
    async fn a_comment_over_the_event_row_is_refused_before_any_write() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("a"), b"a\n").unwrap();
        let b = bounds();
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
            .add_files("work", &["a"], &view, b, tracking())
            .await
            .unwrap();
        let before = snapshot(&mut owner).await;
        // One actor byte and EVENT_ROW_BYTES comment bytes: one byte over the row.
        let comment = vec![b'x'; EVENT_ROW_BYTES];
        let error = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a"],
                    actor: b"O",
                    comment: &comment,
                    date: b"2026-11-20T00:00:01",
                },
                b,
                tracking(),
            )
            .await
            .unwrap_err();
        drop(comment);
        assert_eq!(
            error.to_string(),
            "the comment of 999998976 bytes and the actor of 1 bytes are more than the 999998976 bytes of one event row"
        );
        assert_eq!(snapshot(&mut owner).await, before);
    }

    /// Set the modification time of a fixture file.
    /// # Arguments
    /// * `path` - The file.
    /// * `time` - The new time.
    /// # Panics
    /// Panics if the file cannot be opened or its time cannot be set.
    fn set_mtime(path: &Path, time: std::time::SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[tokio::test]
    /// A file that a commit skipped by its size and time is still proven unchanged by
    /// the final recheck. A write to it after the commit observed it, and before the
    /// commit ends, refuses the commit and leaves every table as it was. The same
    /// write with `hash_every_file` refuses too.
    /// # Panics
    /// Panics if the commit accepts the changed file or does not roll back.
    async fn a_skipped_file_changed_before_the_final_recheck_refuses_the_commit() {
        // The control is of a read inside the transaction, so the commit prepares nothing.
        let _unprepared = Unprepared::new();
        for hash_every_file in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let repo = temp.path().join("repo");
            let root = temp.path().join("root");
            std::fs::create_dir(&root).unwrap();
            let root = std::fs::canonicalize(root).unwrap();
            // The skipped file comes before the changed one, so the commit observes it
            // before it stores the change and reaches the receipt phase.
            let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
            for (name, bytes) in [("b", &b"skipped"[..]), ("z", &b"changed"[..])] {
                std::fs::write(root.join(name), bytes).unwrap();
                set_mtime(&root.join(name), old);
            }
            let b = bounds();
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
                .add_files("work", &["b", "z"], &view, b, tracking())
                .await
                .unwrap();
            let request = |view, date| PrivateRecordingRequest {
                clock: None,
                hash_every_file,
                expected: view,
                paths: &["b", "z"],
                actor: b"Owner",
                comment: b"skip",
                date,
            };
            let PrivateRecordingOutcome::Recorded { view, .. } = owner
                .commit_private_tracked_files(
                    "work",
                    request(&view, b"2026-11-20T00:00:01"),
                    b,
                    tracking(),
                )
                .await
                .unwrap()
            else {
                panic!("first commit recorded nothing");
            };
            std::fs::write(root.join("z"), b"changed again").unwrap();
            let before = snapshot(&mut owner).await;
            let skipped = root.join("b");
            RECORDING_EDIT.with(|slot| {
                slot.set(Some(Box::new(move || {
                    std::fs::write(&skipped, b"edited!").unwrap();
                    set_mtime(&skipped, old);
                })))
            });
            let error = owner
                .commit_private_tracked_files(
                    "work",
                    request(&view, b"2026-11-20T00:00:02"),
                    b,
                    tracking(),
                )
                .await
                .unwrap_err();
            RECORDING_EDIT.with(|slot| slot.set(None));
            assert_eq!(error.operation, capture::changed_after_read("b").operation);
            assert_eq!(snapshot(&mut owner).await, before);
            drop(owner);
            let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
            assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
        }
    }

    #[tokio::test]
    /// A commit refuses a root path that becomes a symlink to another tree between the
    /// reads of two of its files. The second read goes through the held root
    /// descriptor, so it still reads the registered tree, and the root check at the end
    /// of the pass refuses the commit. The commit stores nothing, and the same commit
    /// passes once the root is back.
    /// # Panics
    /// Panics if the commit accepts the swap or changes the repository.
    async fn a_root_swapped_between_two_reads_of_a_commit_is_refused() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let repo = base.join("repo");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(&outside).unwrap();
        for (name, bytes) in [("a", &b"first"[..]), ("b", &b"other"[..])] {
            std::fs::write(root.join(name), bytes).unwrap();
            std::fs::write(outside.join(name), b"outside").unwrap();
        }
        let b = bounds();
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
            .add_files("work", &["a", "b"], &view, b, tracking())
            .await
            .unwrap();
        let request = || PrivateRecordingRequest {
            clock: None,
            hash_every_file: false,
            expected: &view,
            paths: &["a", "b"],
            actor: b"Owner",
            comment: b"swap",
            date: b"2026-11-20T00:00:01",
        };
        let before = snapshot(&mut owner).await;
        RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
        let (moved, swapped, target) = (base.join("moved"), root.clone(), outside.clone());
        let (from, to) = (root.clone(), moved.clone());
        RECORDING_READ.with(|slot| {
            slot.set(Some(Box::new(move || {
                std::fs::rename(&from, &to).unwrap();
                std::os::unix::fs::symlink(&target, &swapped).unwrap();
            })))
        });
        let error = owner
            .commit_private_tracked_files("work", request(), b, tracking())
            .await
            .unwrap_err();
        RECORDING_READ.with(|slot| slot.set(None));
        // Both files were read, so the refusal comes after the last read, from the root
        // check of `Pass::finish`: its walk from `/` meets the symlink.
        assert_eq!(RECORDING_CAPTURED.with(|slot| slot.take()), ["a", "b"]);
        assert_eq!(error.operation, "checkout filesystem syscall failed");
        assert_eq!(snapshot(&mut owner).await, before);
        assert_eq!(std::fs::read(moved.join("b")).unwrap(), b"other");
        assert_eq!(std::fs::read(outside.join("b")).unwrap(), b"outside");
        std::fs::remove_file(&root).unwrap();
        std::fs::rename(&moved, &root).unwrap();
        let outcome = owner
            .commit_private_tracked_files("work", request(), b, tracking())
            .await
            .unwrap();
        assert!(matches!(
            outcome,
            PrivateRecordingOutcome::Recorded { changed, .. } if changed == ["a", "b"]
        ));
    }

    /// The folders of a repository whose database is in `dbdir`, with a checkout
    /// that tracks the private files "a" and "b".
    struct Layout {
        /// Keeps the folders until the test ends.
        _temp: tempfile::TempDir,
        /// The canonical folder of the fixture.
        base: std::path::PathBuf,
        /// The directory of the database.
        directory: std::path::PathBuf,
        /// The database.
        repo: std::path::PathBuf,
        /// The root of the checkout.
        root: std::path::PathBuf,
        /// The repository, open.
        owner: LocalOwnerRepository,
        /// The view of the checkout after the scope of "a" and "b".
        view: CheckoutView,
    }

    /// Make a repository in `dbdir` and a checkout with a locator that tracks "a" and
    /// "b" in the private scope.
    /// # Arguments
    /// * `nested` - Whether the checkout is inside the directory of the database.
    /// # Returns
    /// The layout.
    async fn guarded_layout(nested: bool) -> Layout {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let directory = base.join("dbdir");
        let repo = directory.join("repo");
        let root = if nested {
            directory.join("root")
        } else {
            base.join("root")
        };
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        for (name, bytes) in [("a", &b"first"[..]), ("b", &b"other"[..])] {
            std::fs::write(root.join(name), bytes).unwrap();
        }
        let b = bounds();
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
            .add_files("work", &["a", "b"], &view, b, tracking())
            .await
            .unwrap();
        Layout {
            _temp: temp,
            base,
            directory,
            repo,
            root,
            owner,
            view,
        }
    }

    /// Commit "a" and "b" of a layout.
    /// # Arguments
    /// * `layout` - The layout.
    /// # Returns
    /// The outcome of the commit.
    async fn commit_layout(layout: &mut Layout) -> Result<PrivateRecordingOutcome, StorageError> {
        layout
            .owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &layout.view,
                    paths: &["a", "b"],
                    actor: b"Owner",
                    comment: b"alias",
                    date: b"2026-11-20T00:00:01",
                },
                bounds(),
                tracking(),
            )
            .await
    }

    #[tokio::test]
    /// A commit refuses a tracked file that becomes an alias of a protected file, before
    /// it reads a byte of it. After the commit reads "a", a step runs, and the commit
    /// must refuse "b" and store nothing. The steps are:
    ///
    /// - "link": "b" becomes a hard link to the database.
    /// - "wal": "b" becomes a hard link to the live WAL.
    /// - "locator": "b" becomes a hard link to the locator of the checkout.
    /// - "move": "b" becomes a hard link to the database, and then the directory of
    ///   the database moves away and an empty directory takes its name. No path at the
    ///   old name holds the database, and the guard refuses the changed directory.
    /// - "gossil": the `.gossil` directory moves away, a new one with a new locator
    ///   takes its name, and "b" becomes a hard link to the new locator. The guard
    ///   refuses the changed `.gossil`.
    ///
    /// The check by path of the database and its sidecars also refuses "link" and
    /// "wal". The other steps need the guard. Each step runs in two layouts. In one,
    /// the directory of the database holds the checkout, and in the other it does not.
    /// After each refusal, the test puts every path back and makes "b" an ordinary
    /// file again, and the same commit then records both files.
    /// # Panics
    /// Panics if the commit reads "b", accepts it or changes the repository, or if the
    /// commit after the repair fails.
    async fn a_hard_link_to_the_database_is_refused_before_its_bytes_are_read() {
        // The control is of a read inside the transaction, so the commit prepares nothing.
        let _unprepared = Unprepared::new();
        use std::os::unix::fs::MetadataExt;
        let reserved = "selected repository path is reserved";
        let changed = "the repository database, its directory or the checkout locator changed during the command; nothing was stored; run the command again";
        for (step, expected) in [
            ("link", reserved),
            ("wal", reserved),
            ("locator", reserved),
            ("move", changed),
            ("gossil", changed),
        ] {
            for nested in [true, false] {
                let mut layout = guarded_layout(nested).await;
                let before = snapshot(&mut layout.owner).await;
                let moved = layout.base.join("moved");
                let (directory, alias, from, to, checkout) = (
                    layout.directory.clone(),
                    layout.root.join("b"),
                    layout.directory.clone(),
                    moved.clone(),
                    layout.root.clone(),
                );
                RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
                RECORDING_READ.with(|slot| {
                    slot.set(Some(Box::new(move || {
                        std::fs::remove_file(&alias).unwrap();
                        let source = match step {
                            "wal" => directory.join("repo-wal"),
                            "locator" => checkout.join(".gossil/checkout.json"),
                            "gossil" => {
                                let gossil = checkout.join(".gossil");
                                std::fs::rename(&gossil, checkout.join("old")).unwrap();
                                std::fs::create_dir(&gossil).unwrap();
                                std::fs::write(gossil.join("checkout.json"), b"{}").unwrap();
                                gossil.join("checkout.json")
                            }
                            _ => directory.join("repo"),
                        };
                        std::fs::hard_link(source, &alias).unwrap();
                        if step == "move" {
                            std::fs::rename(&from, &to).unwrap();
                            std::fs::create_dir(&from).unwrap();
                        }
                    })))
                });
                let error = commit_layout(&mut layout).await.unwrap_err();
                RECORDING_READ.with(|slot| slot.set(None));
                let case = format!("{step} nested={nested}");
                let captured = RECORDING_CAPTURED.with(|slot| slot.take());
                assert_eq!(captured, ["a"], "{case}");
                assert_eq!(error.operation, expected, "{case}");
                let root = &layout.root;
                if step == "move" {
                    let held = if nested {
                        moved.join("root/b")
                    } else {
                        root.join("b")
                    };
                    let (x, y) = (
                        std::fs::metadata(held).unwrap(),
                        std::fs::metadata(moved.join("repo")).unwrap(),
                    );
                    // The hard link still names the database.
                    assert_eq!((x.dev(), x.ino()), (y.dev(), y.ino()), "{case}");
                    std::fs::remove_dir(&layout.directory).unwrap();
                    std::fs::rename(&moved, &layout.directory).unwrap();
                }
                if step == "gossil" {
                    std::fs::remove_dir_all(root.join(".gossil")).unwrap();
                    std::fs::rename(root.join("old"), root.join(".gossil")).unwrap();
                }
                assert_eq!(snapshot(&mut layout.owner).await, before, "{case}");
                std::fs::remove_file(root.join("b")).unwrap();
                std::fs::write(root.join("b"), b"other").unwrap();
                let outcome = commit_layout(&mut layout).await.unwrap();
                assert!(
                    matches!(
                        outcome,
                        PrivateRecordingOutcome::Recorded { ref changed, .. } if changed == &["a", "b"]
                    ),
                    "{case}"
                );
            }
        }
    }

    #[tokio::test]
    /// A commit refuses a database directory that a new directory of the same name
    /// replaced before the command, even when the new one holds a hard link to the
    /// database. SQLite keeps its WAL and shared-memory files open in the old
    /// directory, so a lookup in the new one would miss them. The guard refuses when
    /// it opens, before the commit reads any file, and the commit stores nothing.
    /// # Panics
    /// Panics if the commit reads a file, accepts the directory or changes the
    /// repository.
    async fn a_replaced_database_directory_is_refused_before_any_read() {
        let mut layout = guarded_layout(false).await;
        let before = snapshot(&mut layout.owner).await;
        let moved = layout.base.join("moved");
        assert!(layout.directory.join("repo-wal").exists());
        std::fs::rename(&layout.directory, &moved).unwrap();
        std::fs::create_dir(&layout.directory).unwrap();
        std::fs::hard_link(moved.join("repo"), &layout.repo).unwrap();
        RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
        let error = commit_layout(&mut layout).await.unwrap_err();
        let captured = RECORDING_CAPTURED.with(|slot| slot.take());
        assert!(captured.is_empty(), "{captured:?}");
        assert_eq!(
            error.operation,
            "the repository database, its directory or the checkout locator changed during the command; nothing was stored; run the command again",
        );
        assert_eq!(snapshot(&mut layout.owner).await, before);
    }

    #[tokio::test]
    /// A commit refuses a hard link to the live WAL or shared-memory file, when the
    /// directory of the database moves away during the commit. After the commit reads
    /// "a", the directory moves away, a new directory with a hard link to the database
    /// takes its name, and "b" becomes a hard link to the sidecar in the moved
    /// directory. No path names the sidecar, so only the guard knows it. The commit
    /// refuses the changed directory before it reads "b", and stores nothing.
    /// # Panics
    /// Panics if the commit reads "b", accepts it or changes the repository.
    async fn a_hard_link_to_a_sidecar_of_a_moved_directory_is_refused() {
        // The control is of a read inside the transaction, so the commit prepares nothing.
        let _unprepared = Unprepared::new();
        for sidecar in ["repo-wal", "repo-shm"] {
            let mut layout = guarded_layout(false).await;
            let before = snapshot(&mut layout.owner).await;
            let moved = layout.base.join("moved");
            let (directory, repo, alias) = (
                layout.directory.clone(),
                layout.repo.clone(),
                layout.root.join("b"),
            );
            let target = moved.clone();
            RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
            RECORDING_READ.with(|slot| {
                slot.set(Some(Box::new(move || {
                    std::fs::rename(&directory, &target).unwrap();
                    std::fs::create_dir(&directory).unwrap();
                    std::fs::hard_link(target.join("repo"), &repo).unwrap();
                    std::fs::remove_file(&alias).unwrap();
                    std::fs::hard_link(target.join(sidecar), &alias).unwrap();
                })))
            });
            let error = commit_layout(&mut layout).await.unwrap_err();
            RECORDING_READ.with(|slot| slot.set(None));
            let captured = RECORDING_CAPTURED.with(|slot| slot.take());
            assert_eq!(captured, ["a"], "{sidecar}");
            assert_eq!(
                error.operation,
                "the repository database, its directory or the checkout locator changed during the command; nothing was stored; run the command again",
                "{sidecar}"
            );
            std::fs::remove_dir_all(&layout.directory).unwrap();
            std::fs::rename(&moved, &layout.directory).unwrap();
            assert_eq!(snapshot(&mut layout.owner).await, before, "{sidecar}");
        }
    }

    #[tokio::test]
    /// The final pass of a commit uses the guard. After the commit stores its files,
    /// "a" becomes a hard link to the locator, which no protected path names. The
    /// final pass refuses it as a protected file, and the commit stores nothing.
    /// # Panics
    /// Panics if the final pass gives another refusal or the commit changes the
    /// repository.
    async fn the_final_pass_of_a_commit_uses_the_guard() {
        let mut layout = guarded_layout(false).await;
        let before = snapshot(&mut layout.owner).await;
        let (locator, alias) = (
            layout.root.join(".gossil/checkout.json"),
            layout.root.join("a"),
        );
        RECORDING_EDIT.with(|slot| {
            slot.set(Some(Box::new(move || {
                std::fs::remove_file(&alias).unwrap();
                std::fs::hard_link(&locator, &alias).unwrap();
            })))
        });
        let error = commit_layout(&mut layout).await.unwrap_err();
        RECORDING_EDIT.with(|slot| slot.set(None));
        assert_eq!(error.operation, "selected repository path is reserved");
        assert_eq!(snapshot(&mut layout.owner).await, before);
    }

    #[tokio::test]
    /// Add refuses a named hard link to the database, to its WAL or to the locator of
    /// the checkout, and the walk of a directory leaves each out, while it adds an
    /// ordinary file. Add also works when the directory of the database has search
    /// permission and no read permission.
    /// # Panics
    /// Panics if add tracks an alias of a protected file.
    async fn add_refuses_aliases_of_the_database_and_the_locator() {
        let temp = tempfile::tempdir().unwrap();
        let base = std::fs::canonicalize(temp.path()).unwrap();
        let repo = base.join("db/repo");
        let root = base.join("root");
        std::fs::create_dir(base.join("db")).unwrap();
        std::fs::create_dir_all(root.join(".gossil")).unwrap();
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
        std::fs::write(root.join("d/ordinary"), b"ordinary").unwrap();
        let b = bounds();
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
        std::fs::hard_link(&repo, root.join("d/database")).unwrap();
        std::fs::hard_link(base.join("db/repo-wal"), root.join("d/wal")).unwrap();
        std::fs::hard_link(root.join(".gossil/checkout.json"), root.join("d/locator")).unwrap();
        for alias in ["d/database", "d/wal", "d/locator"] {
            let error = owner
                .add_files("work", &[alias], &view, b, tracking())
                .await
                .unwrap_err();
            assert_eq!(
                error.operation, "selected repository path is reserved",
                "{alias}"
            );
        }
        let outcome = owner
            .add_paths(
                "work",
                &["d"],
                &super::super::tracking::AddOptions::default(),
                &view,
                b,
                tracking(),
            )
            .await
            .unwrap();
        assert_eq!(outcome.added, ["d/ordinary"]);
        assert!(outcome.skipped.is_empty());
        // The directory of the database needs search permission and no read
        // permission, as in 0.28.0.
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(root.join("d/new"), b"new").unwrap();
        std::fs::set_permissions(base.join("db"), std::fs::Permissions::from_mode(0o300)).unwrap();
        let added = owner
            .add_files("work", &["d/new"], &outcome.view, b, tracking())
            .await;
        std::fs::set_permissions(base.join("db"), std::fs::Permissions::from_mode(0o700)).unwrap();
        added.unwrap();
    }

    #[tokio::test]
    /// Add refuses a protected directory or locator that changed during the command,
    /// and its final pass uses the guard. Each case runs one add and then checks that
    /// nothing is tracked:
    ///
    /// - "moved": after add observes its files, the directory of the database moves
    ///   away and an empty one takes its name.
    /// - "gossil": after add observes its files, a new `.gossil` with a new locator
    ///   takes the place of the old one.
    /// - "walk": before an add of a directory, the directory of the database moves
    ///   away, and a new one with a hard link to the database takes its name. The
    ///   guard refuses when it opens.
    /// - "final": after add observes its files, "c" becomes a hard link to the
    ///   locator, which no protected path names. The final pass refuses it as a
    ///   protected file.
    ///
    /// # Panics
    /// Panics if add gives another result or tracks a file.
    async fn add_refuses_a_changed_guard_and_its_final_pass_uses_it() {
        let changed = "the repository database, its directory or the checkout locator changed during the command; nothing was stored; run the command again";
        for (case, expected) in [
            ("moved", changed),
            ("gossil", changed),
            ("walk", changed),
            ("final", "selected repository path is reserved"),
        ] {
            let mut layout = guarded_layout(false).await;
            std::fs::create_dir(layout.root.join("d")).unwrap();
            std::fs::write(layout.root.join("d/c"), b"third").unwrap();
            let before = snapshot(&mut layout.owner).await;
            let (directory, root, moved) = (
                layout.directory.clone(),
                layout.root.clone(),
                layout.base.join("moved"),
            );
            if case == "walk" {
                std::fs::rename(&directory, &moved).unwrap();
                std::fs::create_dir(&directory).unwrap();
                std::fs::hard_link(moved.join("repo"), &layout.repo).unwrap();
            } else {
                let target = moved.clone();
                super::super::tracking::ADD_OBSERVED.with(|slot| {
                    slot.set(Some(Box::new(move || match case {
                        "moved" => {
                            std::fs::rename(&directory, &target).unwrap();
                            std::fs::create_dir(&directory).unwrap();
                        }
                        "gossil" => {
                            std::fs::rename(root.join(".gossil"), &target).unwrap();
                            std::fs::create_dir(root.join(".gossil")).unwrap();
                            std::fs::write(root.join(".gossil/checkout.json"), b"{}").unwrap();
                        }
                        _ => {
                            std::fs::remove_file(root.join("d/c")).unwrap();
                            std::fs::hard_link(
                                root.join(".gossil/checkout.json"),
                                root.join("d/c"),
                            )
                            .unwrap();
                        }
                    })))
                });
            }
            let view = layout.view.clone();
            let result = if case == "walk" {
                layout
                    .owner
                    .add_paths(
                        "work",
                        &["d"],
                        &super::super::tracking::AddOptions::default(),
                        &view,
                        bounds(),
                        tracking(),
                    )
                    .await
                    .map(|_| ())
            } else {
                layout
                    .owner
                    .add_files("work", &["d/c"], &view, bounds(), tracking())
                    .await
                    .map(|_| ())
            };
            super::super::tracking::ADD_OBSERVED.with(|slot| slot.set(None));
            assert_eq!(result.unwrap_err().operation, expected, "{case}");
            if matches!(case, "moved" | "walk") {
                std::fs::remove_dir_all(&layout.directory).unwrap();
                std::fs::rename(&moved, &layout.directory).unwrap();
            }
            assert_eq!(snapshot(&mut layout.owner).await, before, "{case}");
        }
    }

    #[tokio::test]
    /// If the mode of a file changes between its observation by add and the final
    /// recheck, the recheck refuses the add, and the refusal names the path. The test
    /// runs only for a user other than root, as it did when the recheck opened the file.
    /// # Panics
    /// Panics if the add passes, gives another refusal or tracks the file.
    async fn the_final_recheck_of_add_names_a_path_whose_mode_changed() {
        // SAFETY: geteuid reads the effective user of the process and cannot fail.
        let runs = usize::from(unsafe { libc::geteuid() } != 0);
        for _ in 0..runs {
            use std::os::unix::fs::PermissionsExt;
            let mut layout = guarded_layout(false).await;
            std::fs::create_dir(layout.root.join("d")).unwrap();
            std::fs::write(layout.root.join("d/c"), b"third").unwrap();
            let before = snapshot(&mut layout.owner).await;
            let file = layout.root.join("d/c");
            let shut = file.clone();
            super::super::tracking::ADD_OBSERVED.with(|slot| {
                slot.set(Some(Box::new(move || {
                    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000))
                        .unwrap();
                })))
            });
            let view = layout.view.clone();
            let result = layout
                .owner
                .add_files("work", &["d/c"], &view, bounds(), tracking())
                .await;
            super::super::tracking::ADD_OBSERVED.with(|slot| slot.set(None));
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
            // The change of mode changes the facts of the file, so the recheck
            // refuses it before any open.
            assert_eq!(
                result.unwrap_err().operation,
                capture::changed_after_read("d/c").operation
            );
            assert_eq!(snapshot(&mut layout.owner).await, before);
        }
    }

    #[tokio::test]
    /// The guard of a racy file counts from the start of the commit, and not from its
    /// first stored content. Here the commit reads "a" and then, more than two seconds
    /// later, stores "b". The next commit still finds a same-size edit of "a" that keeps
    /// its time, as a write in the second of the read would.
    /// # Panics
    /// Panics if a commit records nothing or changes other paths than the test expects,
    /// or if the third commit trusts "a" and records no change to it.
    async fn the_racy_guard_counts_from_the_start_of_the_commit() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
        for (name, bytes) in [("a", &b"first"[..]), ("b", &b"other"[..])] {
            std::fs::write(root.join(name), bytes).unwrap();
            set_mtime(&root.join(name), old);
        }
        let b = bounds();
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
            .add_files("work", &["a", "b"], &view, b, tracking())
            .await
            .unwrap();
        let request = |view, date| PrivateRecordingRequest {
            clock: None,
            hash_every_file: false,
            expected: view,
            paths: &["a", "b"],
            actor: b"Owner",
            comment: b"racy",
            date,
        };
        // Each commit must record a check-in that changes exactly these paths.
        let changed = |outcome: PrivateRecordingOutcome, paths: &[&str]| matches!(outcome, PrivateRecordingOutcome::Recorded { changed, .. } if changed == paths);
        let first = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:01"),
                b,
                tracking(),
            )
            .await
            .unwrap();
        assert!(changed(first, &["a", "b"]));
        let view = owner.checkout_view("work", b).await.unwrap();
        // "a" gets a new time, so the commit reads it, and then waits more than two
        // seconds. "b" has new content, so the commit writes its receipt after the wait.
        let now = std::time::SystemTime::now();
        set_mtime(&root.join("a"), now);
        std::fs::write(root.join("b"), b"later").unwrap();
        RECORDING_READ.with(|slot| {
            slot.set(Some(Box::new(|| {
                std::thread::sleep(std::time::Duration::from_millis(2_100))
            })))
        });
        let second = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:02"),
                b,
                tracking(),
            )
            .await;
        RECORDING_READ.with(|slot| slot.set(None));
        assert!(changed(second.unwrap(), &["b"]));
        let view = owner.checkout_view("work", b).await.unwrap();
        std::fs::write(root.join("a"), b"edits").unwrap();
        set_mtime(&root.join("a"), now);
        let third = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:03"),
                b,
                tracking(),
            )
            .await
            .unwrap();
        assert!(changed(third, &["a"]));
        drop(owner);
        LocalOwnerRepository::open(&repo, b).await.unwrap();
    }

    #[tokio::test]
    /// The test checks the skip rule row by row. A commit that skips "a" and "b" and reads
    /// "c" keeps their checkout rows, and writes the new version and time of "c". In a
    /// commit that records a check-in, the final recheck still refuses an edit of a
    /// skipped file during the commit. A path that `rm` marked and `add`
    /// tracked again keeps its row, so the next commit skips it too.
    /// # Panics
    /// Panics if a row or a read differs from the rule.
    async fn the_skip_rule_keeps_rows_and_rechecks_a_skipped_file() {
        // The control is of a read inside the transaction, so the commit prepares nothing.
        let _unprepared = Unprepared::new();
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(100);
        let seconds = |time: std::time::SystemTime| {
            time.duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64
        };
        for name in ["a", "b", "c"] {
            std::fs::write(root.join(name), name.repeat(4)).unwrap();
            set_mtime(&root.join(name), old);
        }
        let b = bounds();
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
            .add_files("work", &["a", "b", "c"], &view, b, tracking())
            .await
            .unwrap();
        let request = |view, date| PrivateRecordingRequest {
            clock: None,
            hash_every_file: false,
            expected: view,
            paths: &["a", "b", "c"],
            actor: b"Owner",
            comment: b"skip",
            date,
        };
        owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:01"),
                b,
                tracking(),
            )
            .await
            .unwrap();
        let view = owner.checkout_view("work", b).await.unwrap();
        /// Read the version, content and time of each checkout row, in path order.
        async fn rows(owner: &mut LocalOwnerRepository) -> Vec<Vec<Value>> {
            let mut tx = owner.store.begin_write().await.unwrap();
            let rows = tx
                .query("SELECT pathname,vid,rid,mrid,mtime FROM g_vfile ORDER BY pathname")
                .await
                .unwrap();
            tx.commit().await.unwrap();
            rows
        }
        let first = rows(&mut owner).await;
        // "c" changes size; "a" and "b" keep their size and time.
        let later = old + std::time::Duration::from_secs(10);
        std::fs::write(root.join("c"), b"cccc and more").unwrap();
        set_mtime(&root.join("c"), later);
        RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
        let outcome = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:02"),
                b,
                tracking(),
            )
            .await
            .unwrap();
        assert!(
            matches!(&outcome, PrivateRecordingOutcome::Recorded { changed, .. } if changed == &["c"])
        );
        let view = owner.checkout_view("work", b).await.unwrap();
        assert_eq!(RECORDING_CAPTURED.with(|slot| slot.take()), ["c"]);
        let second = rows(&mut owner).await;
        let head = second[0][1].clone();
        assert!(matches!(head, Value::Integer(_)));
        assert_ne!(head, first[0][1]);
        for (index, path) in ["a", "b"].iter().enumerate() {
            // Only the version of the checkout moves; rid, mrid and time stay.
            let mut expected = first[index].clone();
            expected[1] = head.clone();
            assert_eq!(second[index], expected, "{path}");
        }
        let new_rid = second[2][2].clone();
        assert_ne!(new_rid, first[2][2]);
        assert_eq!(second[2][3], new_rid);
        assert_eq!(second[2][4], Value::Integer(seconds(later)));
        // "b" is read for its new time and leaves no change, and "c" changes. The edit
        // of the skipped "a" after "a" was looked at still refuses the commit, because a
        // commit that records a check-in checks each file again before it commits.
        set_mtime(&root.join("b"), later);
        std::fs::write(root.join("c"), b"cccc and more!").unwrap();
        let skipped = root.join("a");
        RECORDING_READ.with(|slot| {
            slot.set(Some(Box::new(move || {
                std::fs::write(&skipped, b"AAAA").unwrap();
                set_mtime(&skipped, old);
            })))
        });
        let before = snapshot(&mut owner).await;
        let error = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:03"),
                b,
                tracking(),
            )
            .await
            .unwrap_err();
        RECORDING_READ.with(|slot| slot.set(None));
        assert_eq!(error.operation, capture::changed_after_read("a").operation);
        assert_eq!(snapshot(&mut owner).await, before);
        std::fs::write(root.join("c"), b"cccc and more").unwrap();
        set_mtime(&root.join("c"), later);
        // A path that rm marked and add tracked again keeps its row and its rule.
        std::fs::write(root.join("a"), b"aaaa").unwrap();
        set_mtime(&root.join("a"), old);
        set_mtime(&root.join("b"), old);
        let view = owner
            .remove_files("work", &["a"], &view, b, tracking())
            .await
            .unwrap();
        let view = owner
            .add_files("work", &["a"], &view, b, tracking())
            .await
            .unwrap();
        assert_eq!(rows(&mut owner).await, second);
        RECORDING_CAPTURED.with(|slot| slot.borrow_mut().clear());
        let outcome = owner
            .commit_private_tracked_files(
                "work",
                request(&view, b"2026-11-20T00:00:04"),
                b,
                tracking(),
            )
            .await
            .unwrap();
        assert!(matches!(outcome, PrivateRecordingOutcome::NoChange { .. }));
        // The writes moved the change time of each file, so the commit reads them,
        // finds no change and stores their new identity.
        assert_eq!(RECORDING_CAPTURED.with(|slot| slot.take()), ["a", "b", "c"]);
        drop(owner);
        LocalOwnerRepository::open(&repo, b).await.unwrap();
    }

    #[tokio::test]
    /// Compression respects already consumed cumulative stored allowance before allocation.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after the borrowed one-byte packed capacity refuses a new envelope.
    /// # Panics
    /// Panics on fresh per-blob budgets, wrong failure phase or native mutation.
    async fn compression_uses_remaining_cumulative_capacity_before_pack() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let b = bounds();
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
        let mut tx = owner.store.begin_write().await.unwrap();
        tx.execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
        )
        .await
        .unwrap();
        let before = tx
            .query("SELECT rid,rcvid,size,uuid,content FROM blob ORDER BY rid")
            .await
            .unwrap();
        let mut limits = b;
        limits.content.max_total_stored_bytes = 16;
        let mut work = Budget::new(limits.content).unwrap();
        work.charge_stored(15).unwrap();
        assert_eq!(work.packed_output_ceiling(), 1);
        let bytes = b"a newly captured opaque payload";
        let name = native_name(bytes, &mut work).unwrap();
        let error = tx
            .recording_put(&owner.principal, &name, bytes, 2, None, limits, &mut work)
            .await
            .unwrap_err();
        assert_eq!(
            error.operation,
            format!(
                "the content {name} of 31 bytes does not compress into the 1 bytes that one stored artifact may have"
            )
        );
        assert_eq!(
            tx.query("SELECT rid,rcvid,size,uuid,content FROM blob ORDER BY rid")
                .await
                .unwrap(),
            before
        );
        assert_eq!(
            tx.query("SELECT count(*) FROM private UNION ALL SELECT count(*) FROM unsent")
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)], vec![Value::Integer(0)]]
        );
        // An envelope that a commit made before its transaction meets the same ceiling.
        let error = tx
            .recording_put_payload(
                &owner.principal,
                &name,
                Payload::Packed {
                    size: bytes.len() as u64,
                    envelope: crate::compression::pack(bytes, -1).unwrap(),
                },
                2,
                None,
                limits,
                &mut work,
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.operation,
            format!(
                "the content {name} of 31 bytes does not compress into the 1 bytes that one stored artifact may have"
            )
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// An envelope for a name that the repository holds is decoded and compared with the
    /// stored bytes. An envelope that does not decode to its size is refused, and the
    /// put stores nothing.
    /// # Panics
    /// Panics if the put accepts the envelope or changes a row.
    async fn an_envelope_for_a_held_name_must_decode() {
        let temp = tempfile::tempdir().unwrap();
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
        let mut tx = owner.store.begin_write().await.unwrap();
        tx.execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
        )
        .await
        .unwrap();
        let mut work = Budget::new(b.content).unwrap();
        let bytes = b"bytes that the repository holds already";
        let name = native_name(bytes, &mut work).unwrap();
        let rid = tx
            .recording_put(&owner.principal, &name, bytes, 2, None, b, &mut work)
            .await
            .unwrap();
        let envelope = crate::compression::pack(bytes, -1).unwrap();
        let held = tx
            .recording_put_payload(
                &owner.principal,
                &name,
                Payload::Packed {
                    size: bytes.len() as u64,
                    envelope: envelope.clone(),
                },
                2,
                None,
                b,
                &mut work,
            )
            .await
            .unwrap();
        assert_eq!(held, rid);
        let error = tx
            .recording_put_payload(
                &owner.principal,
                &name,
                Payload::Packed {
                    size: bytes.len() as u64 + 1,
                    envelope,
                },
                2,
                None,
                b,
                &mut work,
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.operation,
            "recording prepared envelope does not decode"
        );
        tx.rollback().await.unwrap();
    }

    #[tokio::test]
    /// A shared commit stores new content as public, in `unclustered` and not in
    /// `private`, and publishes an existing private file version, which joins the list
    /// of published artifacts. It refuses to publish a private artifact that is not
    /// the version of a file, such as an issue, and leaves it private.
    /// # Panics
    /// Panics if the content is stored with the wrong class or the issue is published.
    async fn a_shared_put_publishes_file_versions_only() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let b = bounds();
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
        let mut tx = owner.store.begin_write().await.unwrap();
        tx.execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
        )
        .await
        .unwrap();
        let mut work = Budget::new(b.content).unwrap();
        let class = |rid: i64| {
            format!(
                "SELECT (SELECT count(*) FROM private WHERE rid={rid}),(SELECT count(*) FROM unclustered WHERE rid={rid}),(SELECT count(*) FROM unsent WHERE rid={rid})"
            )
        };
        let mut published = Vec::new();
        // New content is public.
        let fresh = b"new public content";
        let fresh_name = native_name(fresh, &mut work).unwrap();
        let rid = tx
            .recording_put(
                &owner.principal,
                &fresh_name,
                fresh,
                2,
                Some(&mut published),
                b,
                &mut work,
            )
            .await
            .unwrap();
        assert_eq!(
            tx.query(&class(rid)).await.unwrap(),
            vec![vec![
                Value::Integer(0),
                Value::Integer(1),
                Value::Integer(1)
            ]]
        );
        // A private file version is published.
        let file = b"a private file version";
        let file_name = native_name(file, &mut work).unwrap();
        let file_rid = tx
            .recording_put(&owner.principal, &file_name, file, 2, None, b, &mut work)
            .await
            .unwrap();
        tx.execute_bound(
            "INSERT INTO mlink(mid,fid,pmid,pid,fnid,mperm,isaux) VALUES(1,?1,0,0,1,0,0)",
            vec![Value::Integer(file_rid)],
        )
        .await
        .unwrap();
        assert_eq!(
            tx.recording_put(
                &owner.principal,
                &file_name,
                file,
                2,
                Some(&mut published),
                b,
                &mut work
            )
            .await
            .unwrap(),
            file_rid
        );
        assert_eq!(
            tx.query(&class(file_rid)).await.unwrap(),
            vec![vec![
                Value::Integer(0),
                Value::Integer(1),
                Value::Integer(1)
            ]]
        );
        // A public artifact that is stored again is not published twice.
        tx.recording_put(
            &owner.principal,
            &file_name,
            file,
            2,
            Some(&mut published),
            b,
            &mut work,
        )
        .await
        .unwrap();
        assert_eq!(published, [fresh_name, file_name]);
        // A private artifact that is no file version stays private.
        let issue = b"a private issue";
        let issue_name = native_name(issue, &mut work).unwrap();
        let issue_rid = tx
            .recording_put(&owner.principal, &issue_name, issue, 2, None, b, &mut work)
            .await
            .unwrap();
        let refused = tx
            .recording_put(
                &owner.principal,
                &issue_name,
                issue,
                2,
                Some(&mut published),
                b,
                &mut work,
            )
            .await
            .unwrap_err();
        assert!(
            refused.operation.contains(&format!(
                "the private artifact {issue_name}, which is not the version of a file alone"
            )),
            "{}",
            refused.operation
        );
        assert_eq!(
            tx.query(&class(issue_rid)).await.unwrap(),
            vec![vec![
                Value::Integer(1),
                Value::Integer(0),
                Value::Integer(1)
            ]]
        );
        // A private file of the bytes of an issue, a check-in or a tag makes the artifact
        // a file version too. It still stays private.
        tx.execute_bound(
            "INSERT INTO mlink(mid,fid,pmid,pid,fnid,mperm,isaux) VALUES(1,?1,0,0,2,0,0)",
            vec![Value::Integer(issue_rid)],
        )
        .await
        .unwrap();
        for (table, sql, undo) in [
            (
                "ticketchng",
                "INSERT INTO ticketchng(tkt_rid) VALUES(?1)",
                "DELETE FROM ticketchng WHERE tkt_rid=?1",
            ),
            (
                "event",
                "INSERT INTO event(type,mtime,objid) VALUES('ci',0,?1)",
                "DELETE FROM event WHERE objid=?1",
            ),
            (
                "plink",
                "INSERT INTO plink(pid,cid,isprim,mtime) VALUES(1,?1,1,0)",
                "DELETE FROM plink WHERE cid=?1",
            ),
            (
                "tagxref",
                "INSERT INTO tagxref(tagid,tagtype,srcid,origid,mtime,rid) VALUES(1,1,?1,?1,0,1)",
                "DELETE FROM tagxref WHERE srcid=?1",
            ),
        ] {
            tx.execute_bound(sql, vec![Value::Integer(issue_rid)])
                .await
                .unwrap();
            let refused = tx
                .recording_put(
                    &owner.principal,
                    &issue_name,
                    issue,
                    2,
                    Some(&mut published),
                    b,
                    &mut work,
                )
                .await
                .unwrap_err();
            assert!(
                refused
                    .operation
                    .contains("which is not the version of a file alone"),
                "{table}: {}",
                refused.operation
            );
            assert_eq!(
                tx.query(&class(issue_rid)).await.unwrap(),
                vec![vec![
                    Value::Integer(1),
                    Value::Integer(0),
                    Value::Integer(1)
                ]],
                "{table}"
            );
            tx.execute_bound(undo, vec![Value::Integer(issue_rid)])
                .await
                .unwrap();
        }
        assert_eq!(published.len(), 2);
        tx.rollback().await.unwrap();
    }

    #[test]
    /// The post-hash deduplication policy still requires exact complete byte equality.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after empty, binary, prefix and differing-byte controls.
    /// # Panics
    /// Panics if different content could inherit an existing identity or receipt.
    fn deduplication_requires_complete_byte_equality() {
        for bytes in [b"".as_slice(), b"a\0\xff"] {
            require_same_content(bytes, bytes).unwrap();
        }
        for (old, new) in [
            (b"a".as_slice(), b"ab".as_slice()),
            (b"ab".as_slice(), b"a".as_slice()),
            (b"a\0".as_slice(), b"a\xff".as_slice()),
        ] {
            assert_eq!(
                require_same_content(old, new).unwrap_err().operation,
                "conflicting recording content"
            );
        }
    }

    #[tokio::test]
    /// Real insertion bounds and shun policy refuse before creating any native rows.
    /// # Arguments
    /// No arguments.
    /// # Returns
    /// Unit after exact output limit, shun and remaining compression-work controls.
    /// # Panics
    /// Panics on wrong refusal, replacement budgets or failed all-table rollback.
    async fn content_insertion_bounds_and_shun_are_atomic() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let b = bounds();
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
        let before = snapshot(&mut owner).await;
        let mut tx = owner.store.begin_write().await.unwrap();
        tx.execute(
            "INSERT INTO rcvfrom(uid,mtime,nonce,ipaddr) VALUES(0,julianday('now'),NULL,NULL)",
        )
        .await
        .unwrap();
        let bytes = b"bounded opaque content";
        let name = native_name(bytes, &mut Budget::new(b.content).unwrap()).unwrap();
        let low = AdmissionLimits {
            content: Limits {
                max_output_bytes: bytes.len() as u32 - 1,
                ..b.content
            },
            ..b
        };
        assert_eq!(
            tx.recording_put(
                &owner.principal,
                &name,
                bytes,
                2,
                None,
                low,
                &mut Budget::new(low.content).unwrap()
            )
            .await
            .unwrap_err()
            .operation,
            "recording content output limit"
        );
        tx.execute_bound(
            "INSERT INTO shun(uuid) VALUES(?1)",
            vec![Value::Text(name.clone())],
        )
        .await
        .unwrap();
        assert_eq!(
            tx.recording_put(
                &owner.principal,
                &name,
                bytes,
                2,
                None,
                b,
                &mut Budget::new(b.content).unwrap()
            )
            .await
            .unwrap_err()
            .operation,
            "recording content shunned"
        );
        tx.execute_bound(
            "DELETE FROM shun WHERE uuid=?1",
            vec![Value::Text(name.clone())],
        )
        .await
        .unwrap();
        // Measure only the two actual fixed read helpers on a separate trial ledger.
        // A predebit then gives the real insertion exactly that lookup allowance,
        // proving failure at compression's distinct bytes+8192 charge.
        // With equal stored and decoded ceilings and no stored debits, the
        // packed ceiling exposes precisely the remaining decoded allowance.
        let measured = Limits {
            max_total_decoded_bytes: 1 << 20,
            ..b.content
        };
        let mut lookup = Budget::new(measured).unwrap();
        lookup.charge_decoded(bytes.len()).unwrap();
        bounded_rows(
            &mut tx,
            "SELECT rid FROM blob WHERE uuid=?1",
            vec![Value::Text(name.clone())],
            1,
            64,
            &mut lookup,
        )
        .await
        .unwrap();
        bounded_rows(
            &mut tx,
            "SELECT count(*) FROM shun WHERE uuid=?1",
            vec![Value::Text(name.clone())],
            1,
            64,
            &mut lookup,
        )
        .await
        .unwrap();
        let remaining = lookup.packed_output_ceiling();
        let mut short = Budget::new(measured).unwrap();
        short.charge_decoded(remaining).unwrap();
        assert_eq!(
            tx.recording_put(&owner.principal, &name, bytes, 2, None, b, &mut short)
                .await
                .unwrap_err()
                .operation,
            "total decoded content limit"
        );
        assert_eq!(
            tx.query("SELECT count(*) FROM blob WHERE rid<>1")
                .await
                .unwrap(),
            vec![vec![Value::Integer(0)]]
        );
        let rid = tx
            .recording_put(
                &owner.principal,
                &name,
                bytes,
                2,
                None,
                b,
                &mut Budget::new(b.content).unwrap(),
            )
            .await
            .unwrap();
        assert!(rid > 1);
        assert_eq!(
            tx.recording_put(
                &owner.principal,
                &name,
                bytes,
                2,
                None,
                b,
                &mut Budget::new(b.content).unwrap()
            )
            .await
            .unwrap(),
            rid
        );
        tx.rollback().await.unwrap();
        assert_eq!(snapshot(&mut owner).await, before);
        drop(owner);
        drop(LocalOwnerRepository::open(&repo, b).await.unwrap());
    }

    /// Attempt a changed commit from an exact closed fixture image.
    /// # Arguments
    /// * `repo` - Disposable fixture database whose closed bytes may be restored.
    /// * `image` - Exact tracked/private baseline database bytes.
    /// * `view` - Baseline all-six expected view.
    /// * `limits` - One distinct candidate cumulative ceiling on the commit call.
    /// # Returns
    /// Success flag, actual reached phase mask and every resulting table value.
    /// # Panics
    /// Panics on setup/provider failure, unexpected NoChange or reopened baseline drift.
    async fn budget_trial(
        repo: &std::path::Path,
        image: &[u8],
        view: &CheckoutView,
        limits: AdmissionLimits,
    ) -> (bool, u16, Vec<(String, Vec<Vec<Value>>)>) {
        std::fs::write(repo, image).unwrap();
        let mut owner = LocalOwnerRepository::open(repo, bounds()).await.unwrap();
        assert_eq!(owner.checkout_view("work", bounds()).await.unwrap(), *view);
        RECORDING_PHASES.with(|phases| phases.set(0));
        let result = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: view,
                    paths: &["a", "b"],
                    actor: b"Owner",
                    // Longer than the comment of the parent, so that the new manifest is
                    // the largest artifact that the commit parses.
                    comment: b"bounded commit text",
                    date: b"2026-11-20T00:00:02",
                },
                limits,
                tracking(),
            )
            .await;
        if let Ok(outcome) = &result {
            assert!(matches!(outcome, PrivateRecordingOutcome::Recorded { .. }));
        }
        let phases = RECORDING_PHASES.with(|visited| visited.get());
        let values = snapshot(&mut owner).await;
        (result.is_ok(), phases, values)
    }

    #[tokio::test]
    /// The whole-command totals no longer bind a commit, and the parser ceiling of one
    /// artifact still refuses atomically after the first native write.
    /// # Panics
    /// Panics if a commit fails under totals of one byte, if the parser input ceiling
    /// one byte below the smallest that passes does not refuse, or if a refused commit
    /// changes any table.
    async fn totals_do_not_bind_and_the_artifact_ceiling_refuses_late() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let root = temp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        std::fs::write(root.join("a"), b"payload").unwrap();
        std::fs::write(root.join("b"), b"\0\xff first").unwrap();
        let b = bounds();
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
            .add_files("work", &["a", "b"], &view, b, tracking())
            .await
            .unwrap();
        let outcome = owner
            .commit_private_tracked_files(
                "work",
                PrivateRecordingRequest {
                    clock: None,
                    hash_every_file: false,
                    expected: &view,
                    paths: &["a", "b"],
                    actor: b"Owner",
                    comment: b"history prefix",
                    date: b"2026-11-20T00:00:01",
                },
                b,
                tracking(),
            )
            .await
            .unwrap();
        let view = owner.checkout_view("work", b).await.unwrap();
        assert!(
            matches!(outcome, PrivateRecordingOutcome::Recorded { view: actual, .. } if actual == view)
        );
        let before = snapshot(&mut owner).await;
        drop(owner);
        let image = std::fs::read(&repo).unwrap();
        std::fs::write(root.join("a"), b"changed payload").unwrap();
        std::fs::write(root.join("b"), b"\0\xfe second").unwrap();
        // The executable flag adds 2 bytes that only the read of the file gives. So the
        // ceiling one byte below the smallest that passes still fits the floor that
        // commit checks before its reads, and the build after the reads refuses it.
        std::fs::set_permissions(
            root.join("a"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        // Totals of one byte would refuse the first read; they are not used.
        let mut tiny = b;
        tiny.content.max_total_stored_bytes = 1;
        tiny.content.max_total_decoded_bytes = 1;
        let (success, phases, _) = budget_trial(&repo, &image, &view, tiny).await;
        assert!(success);
        assert_eq!(phases, 1023);
        // Find the smallest parser input ceiling that admits every artifact.
        let set = |amount: usize| {
            let mut candidate = b;
            candidate.parser.input_bytes = amount;
            candidate
        };
        let (mut low, mut high) = (1, b.parser.input_bytes);
        while low < high {
            let middle = low + (high - low) / 2;
            let (success, _, values) = budget_trial(&repo, &image, &view, set(middle)).await;
            if success {
                high = middle;
            } else {
                assert_eq!(values, before);
                low = middle + 1;
            }
        }
        let (success, _, _) = budget_trial(&repo, &image, &view, set(low)).await;
        assert!(success);
        let (success, phases, values) = budget_trial(&repo, &image, &view, set(low - 1)).await;
        assert!(!success);
        // The new manifest is parsed after its files are stored, so the refusal
        // tests the rollback of written rows.
        assert!(
            phases & 1 != 0,
            "refused before the first native write: {phases}"
        );
        assert_eq!(values, before);
        std::fs::write(&repo, &image).unwrap();
        let mut reopened = LocalOwnerRepository::open(&repo, b).await.unwrap();
        assert_eq!(reopened.checkout_view("work", b).await.unwrap(), view);
        assert_eq!(snapshot(&mut reopened).await, before);
    }
}

#[cfg(test)]
/// Check the edits that status finds and the commit with no change at each racy case.
mod edit_checks;
#[cfg(test)]
/// Check that a prepared commit stores what an unprepared one stores.
mod prepare_checks;

#[cfg(test)]
mod julian_text_tests {
    //! Check the text of a Julian day in the date refusal.
    use super::julian_text;

    /// A Julian day gives its UTC time, and a day out of range gives its number.
    #[test]
    fn a_julian_day_gives_its_time() {
        assert_eq!(julian_text(2_440_587.5), "1970-01-01 00:00:00.000");
        assert_eq!(julian_text(f64::MAX), f64::MAX.to_string());
    }
}

#[cfg(test)]
mod take_in_state_tests {
    use super::*;

    /// Only a commit that recorded a check-in notes the end of its take-in.
    #[test]
    fn only_a_recorded_commit_notes_its_take_in() {
        let view = CheckoutView {
            repository_id: "r".into(),
            checkout_id: "c".into(),
            registered_root: std::path::PathBuf::from("/x"),
            head: "h".into(),
            generation: 0,
            pending_version: 0,
        };
        let mut none = PrivateRecordingOutcome::NoChange { view: view.clone() };
        none.note_take_in(Some("stop".into()), None);
        assert!(matches!(&none, PrivateRecordingOutcome::NoChange { view: kept } if *kept == view));
        let mut some = PrivateRecordingOutcome::Compartments {
            view: view.clone(),
            compartments: Vec::new(),
            taken: Vec::new(),
            stopped: None,
            point: None,
        };
        some.note_take_in(Some("stop".into()), None);
        assert!(
            matches!(&some, PrivateRecordingOutcome::Compartments { stopped: Some(_), view: kept, .. } if *kept == view)
        );
        let mut fresh = view.clone();
        fresh.generation = 1;
        some.note_take_in(None, Some(fresh.clone()));
        assert!(
            matches!(&some, PrivateRecordingOutcome::Compartments { stopped: None, view: kept, .. } if *kept == fresh)
        );
    }
}
