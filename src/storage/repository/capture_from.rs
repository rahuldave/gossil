//! Record a file or a folder from outside the working copy in a check-in C of a
//! compartment, for `gos v capture --from PATH --as NAME`.
//!
//! A capture stores each regular file of `PATH` at `.gossil/capture/NAME/REL` in a new C
//! of the compartment, on top of its tip. In Gossil alone the new C names the head, and the
//! tip is the paired C of the head. As a commit does, the capture first writes a pin C for
//! each child of the head on another branch, and counts each C in the generation
//! (CBR-05a). Over a Git worktree the tip is the newest C of `gossil-compartment/ID`.
//!
//! No pattern and no working file can have a path whose first part is `.gossil`, so a
//! captured path is never the path of a working file. The C keeps every other path of the
//! tip, the working files and the other captures, as they are, less each path that a purge
//! removed. A file of an earlier capture of NAME that `PATH` no longer holds keeps its last
//! version. A file whose bytes and mode equal its version in the tip stores nothing, so a
//! capture that changes nothing records no C and exits 1. The old version of a changed file
//! becomes a delta of the new one, as in a commit, so a transcript that grows stores a
//! small delta.
//!
//! A capture writes no working file. When the working part of the tip, its files outside
//! `.gossil/capture/`, is the working part of the C that the working copy shows, the
//! working copy moves to the new C. Otherwise it keeps its C, and the next commit or
//! update takes the tip in.
//!
//! ## Recommendations
//! Keep each rule of which files a capture reads in [`super::tracking::capture::outside`].
use super::compartment_branch::{CAPTURED, branch_name};
use super::compartment_read::ReadScope;
use super::recorded_history::{
    BranchParent, Parents, RecordedFile, bounded_rows, bounded_scalar, native_name,
};
use super::recording::{
    NewCheckIn, PHASES, Payload, clock_date, fits_event_row, latest_checkin, manifest_parent,
    recording_clock,
};
use super::recording_deltas::DeltaPlan;
use super::recording_manifest::{
    BranchStart, CardKind, CodeCard, PrivateManifestSpec, PrivateParents,
};
use super::tracking::{
    TrackingLimits, capture,
    capture::outside::{Fence, SkippedEntry, Source},
};
use super::{AdmissionLimits, LocalOwnerRepository, StorageError};
use crate::storage::ClockDate;
use libsql::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// The longest NAME of a capture, in bytes, as for the name of a compartment.
const NAME_BYTES: usize = 255;

/// Ask for one capture.
pub struct CaptureRequest<'a> {
    /// `PATH`, a file or a folder outside every working copy of the repository.
    pub from: &'a Path,
    /// `NAME`, one part of a path. The captured paths are `.gossil/capture/NAME/REL`.
    pub name: &'a str,
    /// The compartment, or `None` when exactly one can take the capture.
    pub compartment: Option<&'a str>,
    /// Nonempty decoded UTF-8 native actor without NUL.
    pub actor: &'a [u8],
    /// Decoded UTF-8 comment without NUL.
    pub comment: &'a [u8],
    /// Native date token, which the capture does not read when `clock` is set.
    pub date: &'a [u8],
    /// Date the capture by the clock in its write transaction, as a commit does.
    pub clock: Option<ClockDate>,
}

/// The result of a capture.
#[derive(Debug)]
pub enum CaptureOutcome {
    /// Every file of `PATH` equals its version in the tip, so nothing was recorded.
    NoChange {
        /// The name of the compartment.
        compartment: String,
        /// Each entry that the capture skipped, in byte order of its path.
        skipped: Vec<SkippedEntry>,
    },
    /// A new C on the branch of the compartment.
    Recorded {
        /// The name of the compartment.
        compartment: String,
        /// The full hash of the new C.
        native_name: String,
        /// Each captured path whose bytes or mode the C changed, in path order.
        changed: Vec<String>,
        /// The count of the files of `PATH` that the C keeps unchanged.
        unchanged: usize,
        /// Each entry that the capture skipped, in byte order of its path.
        skipped: Vec<SkippedEntry>,
        /// True when the working copy moved to the new C. When false, it keeps the C
        /// that it shows, which is behind the tip.
        moved: bool,
    },
}

/// Check that `NAME` of a capture is one part of a path, which a check-in can hold.
/// # Arguments
/// * `name` - The name.
/// # Returns
/// Success for a valid name.
/// # Errors
/// Refuses an empty name, `.` and `..`, a name with `/`, `\` or NUL, a name over 255
/// bytes, and `.gossil` in any letter case.
pub fn check_capture_name(name: &str) -> Result<(), StorageError> {
    let refused = |why: &str| {
        StorageError::state(format!(
            "capture --as {name:?}: {why}; the name is one part of a path, such as claude-session"
        ))
    };
    if name.is_empty() {
        return Err(refused("the name is empty"));
    }
    if name == "." || name == ".." {
        return Err(refused("the name may not be . or .."));
    }
    if name.contains(['/', '\\', '\0']) {
        return Err(refused("the name may not hold /, \\ or NUL"));
    }
    if name.len() > NAME_BYTES {
        return Err(refused("the name has more than 255 bytes"));
    }
    if name.eq_ignore_ascii_case(".gossil") {
        return Err(refused("the name may not be .gossil"));
    }
    Ok(())
}

/// The refusal of a capture with no `--compartment` and no compartment.
const NO_COMPARTMENT: &str = "capture refuses: the repository has no compartment that can take a capture; make one with gos v compartment new NAME, or gos i init, which makes the compartment agent";

impl LocalOwnerRepository {
    /// Record a file or a folder from outside the working copy in a new C of a
    /// compartment, as the module documentation says.
    /// # Arguments
    /// * `checkout` - Exact owned registration identity.
    /// * `request` - The capture.
    /// * `limits` - The ceilings of one file, artifact and row.
    /// * `tracking` - The path ceilings, which bound the files of one capture.
    /// # Returns
    /// The outcome.
    /// # Errors
    /// Refuses the name, the compartment and each refusal of the source, which names the
    /// path. Also refuses bytes that `gos v purge` removed, a date that does not follow the
    /// newest check-in, and each refusal of the admission of a write.
    #[allow(
        clippy::too_many_lines,
        reason = "one capture checks, reads and records in one transaction"
    )]
    pub async fn capture_from(
        &mut self,
        checkout: &str,
        request: CaptureRequest<'_>,
        limits: AdmissionLimits,
        tracking: TrackingLimits,
    ) -> Result<CaptureOutcome, StorageError> {
        check_capture_name(request.name)?;
        let valid = !request.actor.is_empty()
            && !request.actor.contains(&0)
            && !request.comment.contains(&0)
            && std::str::from_utf8(request.actor).is_ok()
            && std::str::from_utf8(request.comment).is_ok();
        let unsupported = StorageError::state("unsupported recording request");
        valid.then_some(()).ok_or(unsupported)?;
        fits_event_row(request.actor.len(), request.comment.len())?;
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let largest = tracking
            .retained_bytes
            .min(u64::from(limits.content.max_output_bytes));
        let name = request.name;
        let mut tx = self.store.begin_write().await?;
        let result = async {
            let chosen = match request.clock {
                Some(_) => clock_date(request.clock, tx.latest_event_date(&mut work).await?)?,
                None => None,
            };
            let date = chosen.as_deref().map_or(request.date, str::as_bytes);
            tx.check_admission_budgeted(&self.principal, &mut work).await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            let before = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            // The compartment: the one named, or the only one.
            let id = match request.compartment {
                Some(given) => match tx.read_scope("capture", Some(given), &mut work).await? {
                    ReadScope::One { id, .. } => id,
                    _ => {
                        return Err(StorageError::state(
                            "capture --compartment main: the code takes no capture; give the name of a compartment that gos v compartment list prints",
                        ));
                    }
                },
                None => {
                    let natives = tx.native_claims(&mut work).await?;
                    match natives.as_slice() {
                        [] => return Err(StorageError::state(NO_COMPARTMENT)),
                        [(id, _, _)] => id.clone(),
                        many => {
                            let mut names: Vec<&str> =
                                many.iter().map(|(_, name, _)| name.as_str()).collect();
                            names.sort_unstable();
                            return Err(StorageError::state(format!(
                                "capture refuses: the compartments {} can each take the capture; give one with --compartment NAME",
                                names.join(", ")
                            )));
                        }
                    }
                }
            };
            let targets = tx.checkout_targets(checkout, &mut work).await?;
            let shown = tx
                .compartment_rows(&self.principal, checkout, targets, limits, &mut work, &mut parse)
                .await?;
            super::compartment_branch::refuse_git_change(&shown, targets)?;
            let compartment = shown
                .into_iter()
                .find(|compartment| compartment.id == id)
                .ok_or(StorageError::state("capture compartment unavailable"))?;
            let root = tx.public_root().await?;
            let (shared_root, _) = tx
                .read_shared_root(&self.principal, &root, &mut work, &mut parse)
                .await?;
            // In Gossil alone the new C names the head, which must be the open leaf of its
            // branch (CBR-04), and goes on the compartment branch of that branch. Over a
            // Git worktree it names the commit of HEAD, on the one branch of the
            // compartment (CBR-09).
            let alone = tx.checkout_targets(checkout, &mut work).await?
                == super::compartment_branch::Targets::Alone;
            let (head_rid, head_hash) = tx.checkout_head(checkout, &mut work).await?;
            let width = limits.parser.input_bytes;
            let (branch, git_head) = if alone {
                let head_branch = if head_hash == shared_root.hash {
                    "trunk".to_owned()
                } else {
                    tx.checkin_branch(head_rid, width, &mut work).await?.unwrap_or_default()
                };
                if head_branch.is_empty() || !tx.is_open_leaf(head_rid, &mut work).await? {
                    return Err(StorageError::state(format!(
                        "capture refuses: the working copy is at {head_hash}, which is not the open leaf of a branch, and a capture names the check-in of the code that the working copy is at. Run gos v branch new NAME current to start a branch here, then gos v update NAME, and capture again; nothing was recorded"
                    )));
                }
                (super::compartment_branch::code_branch_name(&compartment.id, &head_branch), None)
            } else {
                (branch_name(&compartment.id), Some(super::recording::git_head_oid(&before.registered_root)?))
            };
            // The new C follows the paired C of the head, or the shared root before the
            // first.
            let parent = match &compartment.tip {
                Some(tip) => {
                    tx.recorded_version(&self.principal, tip, limits, &mut work, &mut parse)
                        .await?
                }
                None => shared_root.clone(),
            };
            let cancel = super::recording::c_cancel(&mut tx, &parent, &shared_root, &branch, width, &mut work).await?;
            let cancel = cancel.as_deref();
            let base: &[RecordedFile] = if parent.hash == shared_root.hash { &[] } else { &parent.files };
            // A name that differs from an earlier name only in letter case would hold two
            // folders that a folder of a system that folds case cannot tell apart.
            if let Some(other) = base
                .iter()
                .filter_map(|file| file.path.strip_prefix(CAPTURED))
                .filter_map(|rest| rest.split('/').next())
                .find(|other| *other != name && other.eq_ignore_ascii_case(name))
            {
                return Err(StorageError::state(format!(
                    "capture --as {name:?}: the compartment {} holds the capture {other:?}, which differs only in letter case; give --as {other:?} or another name",
                    compartment.name
                )));
            }
            let fence = fence(&mut tx, &mut work).await?;
            let source = {
                let work = &mut work;
                Source::open(request.from, &fence, tracking, &mut |bytes| {
                    work.charge_decoded(bytes.saturating_add(64))
                })?
            };
            let began = recording_clock(&mut tx, &mut work).await?;
            let mut tree: BTreeMap<String, RecordedFile> = base
                .iter()
                .map(|file| (file.path.clone(), file.clone()))
                .collect();
            for file in &source.files {
                let path = format!("{CAPTURED}{name}/{}", file.rel);
                if let Some(other) = folder_clash(&tree, &path) {
                    return Err(StorageError::state(format!(
                        "capture refuses: {} would be both a file and a folder, because the compartment {} holds {other}; give --as another name; nothing was recorded",
                        file.rel, compartment.name
                    )));
                }
            }
            let mut receipt = None;
            let mut plan = DeltaPlan::default();
            let mut changed = Vec::new();
            let mut unchanged = 0usize;
            for file in &source.files {
                let path = format!("{CAPTURED}{name}/{}", file.rel);
                capture::checked_name(&path, tracking)
                    .map_err(|_| StorageError::state(format!("capture refuses: {} cannot be a path of a check-in; nothing was recorded", file.rel)))?;
                let (bytes, mode) = source.read(file, largest)?;
                let hash = native_name(&bytes, &mut work)?;
                let old = tree.get(&path);
                // A version that a purge removed stays removed, also when its mode changed.
                if old.is_some_and(|old| old.hash == hash && (old.mode == mode || old.rid == 0)) {
                    unchanged += 1;
                    continue;
                }
                let rid = match old {
                    // A change of the mode alone keeps the version.
                    Some(old) if old.hash == hash => old.rid,
                    _ => {
                        if bounded_scalar(
                            &mut tx,
                            "SELECT count(*) FROM shun WHERE uuid=?1",
                            vec![Value::Text(hash.clone())],
                            &mut work,
                        )
                        .await?
                            != 0
                        {
                            return Err(StorageError::state(format!(
                                "capture refuses: {} holds the bytes {hash}, which gos v purge removed, and Gossil does not store them again; nothing was recorded",
                                file.rel
                            )));
                        }
                        let receipt = match receipt {
                            Some(receipt) => receipt,
                            None => *receipt.insert(tx.recording_receipt(began.clone(), &mut work).await?),
                        };
                        tx.recording_put_payload(
                            &self.principal,
                            &hash,
                            Payload::Bytes(bytes.into()),
                            receipt,
                            None,
                            limits,
                            &mut work,
                        )
                        .await?
                    }
                };
                // The old version becomes a delta of the new one, as in a commit. A
                // version that a purge removed has no bytes.
                plan.note(0, 0, old.map(|old| old.rid).filter(|rid| *rid > 0), rid);
                changed.push(path.clone());
                tree.insert(path.clone(), RecordedFile { path, hash, rid, mode });
            }
            if changed.is_empty() {
                return Ok(CaptureOutcome::NoChange {
                    compartment: compartment.name.clone(),
                    skipped: source.skipped,
                });
            }
            let receipt = match receipt {
                Some(receipt) => receipt,
                None => tx.recording_receipt(began, &mut work).await?,
            };
            // The proof gives the new names of one receipt their IDs in path order.
            for path in changed.iter().filter(|path| !base.iter().any(|file| &file.path == *path)) {
                tx.recording_execute(
                    "INSERT OR IGNORE INTO filename(name) VALUES(?1)",
                    vec![Value::Text(path.clone())],
                    &mut work,
                )
                .await?;
            }
            // The walk bounds the source, and the kept paths of the tip count too.
            let full = StorageError::state(format!(
                "capture refuses: the compartment would hold more than the {} paths of one check-in; nothing was recorded",
                tracking.paths
            ));
            (tree.len() <= tracking.paths).then_some(()).ok_or(full)?;
            // Each writer of a C leaves out each path that a purge removed.
            let files: Vec<RecordedFile> = tree.into_values().filter(|file| file.rid != 0).collect();
            // Before a C that names the head, each child of the head on another branch
            // keeps the notes that it started with (CBR-05a).
            let mut written = 0;
            if alone {
                let pin = super::recording::Pin {
                    compartment: (&compartment.id, &compartment.name),
                    x: (head_rid, &head_hash),
                    paired: &parent,
                    actor: request.actor,
                    date,
                    receipt,
                };
                written = tx.write_pins(&self.principal, &pin, &shared_root, 0, limits, &mut work, &mut parse).await?;
            }
            let later;
            let date = if written == 0 {
                date
            } else {
                later = crate::date_option::after_newest(0, tx.latest_event_date(&mut work).await?, true)
                    .map_err(StorageError::state)?;
                later.as_bytes()
            };
            let card = match &git_head {
                Some(oid) => CodeCard { kind: CardKind::Git, value: oid },
                None => CodeCard { kind: CardKind::Code, value: &head_hash },
            };
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let spec = PrivateManifestSpec {
                parents: PrivateParents::Branch {
                    first: manifest_parent(&parent),
                    start: cancel.map(|cancel| BranchStart { cancel: Some(cancel) }),
                    close: false,
                },
                files: &[],
                actor: request.actor,
                comment: request.comment,
                date,
                branch: &branch,
                tags: &[],
                code: Some(card),
            };
            let commit = NewCheckIn {
                spec,
                files: &files,
                parents: Parents {
                    root: &shared_root,
                    primary: &parent,
                    included: None,
                    private: true,
                    branch: Some(BranchParent {
                        extra: &[],
                        name: &branch,
                        cancel,
                        start: cancel.is_some(),
                        origin: (0, 0.0),
                        close: false,
                    }),
                },
                after: parent.julian.max(latest),
                receipt,
                ready: None,
            };
            let (rid, native, _) = tx
                .write_check_in(&self.principal, commit, None, plan, limits, &mut work, &mut parse, PHASES)
                .await?;
            // The working copy moves to the new C only when that writes no working file:
            // the working part of the tip is the working part of the C that it shows. A
            // working file that a purge removed is in neither working part.
            let tip_work: Vec<&RecordedFile> = base
                .iter()
                .filter(|file| !super::compartment_branch::captured(&file.path) && file.rid != 0)
                .collect();
            let shown_work: Vec<&RecordedFile> = compartment
                .shown
                .as_ref()
                .map(|commit| commit.files.iter().collect())
                .unwrap_or_default();
            let moved = tip_work.len() == shown_work.len()
                && tip_work
                    .iter()
                    .zip(&shown_work)
                    .all(|(a, b)| a.path == b.path && a.hash == b.hash && a.mode == b.mode && a.rid == b.rid);
            if moved {
                let args = |rid: i64| {
                    vec![
                        Value::Integer(rid),
                        Value::Text(checkout.into()),
                        Value::Text(compartment.id.clone()),
                    ]
                };
                tx.recording_execute(
                    "UPDATE g_vfile SET vid=?1 WHERE checkout_id=?2 AND compartment=?3",
                    args(rid),
                    &mut work,
                )
                .await?;
                // A saved undo state that shows this compartment at the C of the working
                // copy shows the new C, whose working files are the same. A saved state
                // that shows it at another C keeps that C.
                tx.recording_execute(
                    "UPDATE g_undo_vfile SET vid=?1 WHERE checkout_id=?2 AND compartment=?3 AND NOT EXISTS(SELECT 1 FROM g_vvar u WHERE u.checkout_id=?2 AND u.name='undo_compartments' AND instr(' '||u.value,' '||?3||':')>0)",
                    args(rid),
                    &mut work,
                )
                .await?;
                tx.recording_execute(
                    "INSERT INTO g_checkout_compartment(checkout_id,compartment_id,line_id,head,agentic) VALUES(?1,?2,NULL,?3,0) ON CONFLICT(checkout_id,compartment_id) DO UPDATE SET head=excluded.head",
                    vec![
                        Value::Text(checkout.into()),
                        Value::Text(compartment.id.clone()),
                        Value::Text(native.clone()),
                    ],
                    &mut work,
                )
                .await?;
            }
            // Each private check-in counts in the generation of a working copy, which
            // bounds the walk of the history.
            let old = |value: u64| {
                i64::try_from(value).map_err(|_| StorageError::state("recording generation"))
            };
            let (generation, pending) = (old(before.generation)?, old(before.pending_version)?);
            // The C of the capture and each pin C count, as in a commit (CBR-05a). The
            // pending version stays above the generation, also for a working copy that
            // tracked nothing before, whose counters are both 0.
            let steps = written.checked_add(1).ok_or(StorageError::state("recording generation exhausted"))?;
            let next = generation.checked_add(steps).ok_or(StorageError::state("recording generation exhausted"))?;
            let next_pending = pending.checked_add(steps).ok_or(StorageError::state("recording pending exhausted"))?.max(next + 1);
            let count = tx
                .recording_execute(
                    "UPDATE g_checkout SET generation=?1,pending_version=?2 WHERE checkout_id=?3 AND generation=?4 AND pending_version=?5 AND availability='ready'",
                    vec![
                        Value::Integer(next),
                        Value::Integer(next_pending),
                        Value::Text(checkout.into()),
                        Value::Integer(generation),
                        Value::Integer(pending),
                    ],
                    &mut work,
                )
                .await?;
            let raced = StorageError::state("recording checkout changed");
            (count == 1).then_some(()).ok_or(raced)?;
            tx.tracking_protected_paths()?;
            tx.check_recording_state(&self.principal, limits, &mut work).await?;
            Ok(CaptureOutcome::Recorded {
                compartment: compartment.name.clone(),
                native_name: native,
                changed,
                unchanged,
                skipped: source.skipped,
                moved,
            })
        }
        .await;
        let result = tx.record(result);
        match &result {
            Ok(CaptureOutcome::Recorded { .. }) => tx.commit().await?,
            _ => tx.rollback().await?,
        }
        result
    }
}

/// Read what a capture must not read: the root of each working copy of the repository,
/// with its device and inode, and the device and inode of the SQLite file and of each
/// sidecar that exists. [`Fence::add_root`] puts the device and inode of each root in
/// `root_identities` or in `moved_identities`.
/// # Arguments
/// * `tx` - The transaction of the capture.
/// * `work` - The operation ledger.
/// # Returns
/// The fence.
/// # Errors
/// Refuses a row of a working copy that does not decode, and SQL failures.
pub(super) async fn fence(
    tx: &mut crate::storage::WriteTransaction<'_>,
    work: &mut crate::storage::content::Budget,
) -> Result<Fence, StorageError> {
    use std::os::unix::fs::MetadataExt;
    let rows = bounded_rows(
        tx,
        "SELECT CAST(c.root AS BLOB),CAST(o.root_device AS BLOB),CAST(o.root_inode AS BLOB) FROM g_checkout c JOIN g_checkout_owner o ON o.checkout_id=c.checkout_id ORDER BY c.checkout_id",
        vec![],
        4096,
        8192,
        work,
    )
    .await?;
    let mut fence = Fence {
        roots: Vec::new(),
        root_identities: Vec::new(),
        moved_identities: Vec::new(),
        protected: Vec::new(),
    };
    for row in rows {
        let invalid = StorageError::state("capture working copy row invalid");
        let (root, device, inode) = root_row(&row).ok_or(invalid)?;
        fence.add_root(root, (device, inode));
    }
    for path in tx.tracking_protected_paths()? {
        if let Ok(meta) = std::fs::metadata(&path) {
            fence.protected.push((meta.dev(), meta.ino()));
        }
    }
    Ok(fence)
}

/// Read one row of a working copy: its root, and the device and inode of the root.
/// # Arguments
/// * `row` - The three values, each a text that the row holds as bytes.
/// # Returns
/// The root and its identity, or `None` for a row that does not decode.
fn root_row(row: &[Value]) -> Option<(std::path::PathBuf, u64, u64)> {
    let text = |value: &Value| match value {
        Value::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
        _ => None,
    };
    let number = |value: &Value| text(value)?.parse::<u64>().ok();
    match row {
        [root, device, inode] => Some((text(root)?.into(), number(device)?, number(inode)?)),
        _ => None,
    }
}

/// Find a path of a tree that would make `path` both a file and a folder: a path that
/// names a folder above `path`, or a path below `path`.
/// # Arguments
/// * `tree` - The paths of the new check-in so far.
/// * `path` - The path of a file to add.
/// # Returns
/// The first such path, or `None`.
fn folder_clash<'a>(tree: &'a BTreeMap<String, RecordedFile>, path: &str) -> Option<&'a str> {
    let above = path
        .match_indices('/')
        .find_map(|(at, _)| tree.get_key_value(&path[..at]).map(|(key, _)| key.as_str()));
    above.or_else(|| {
        let folder = format!("{path}/");
        tree.range(folder.clone()..)
            .next()
            .map(|(key, _)| key.as_str())
            .filter(|key| key.starts_with(&folder))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of a working copy decodes only as three texts, of which the last two are
    /// numbers.
    #[test]
    fn a_working_copy_row_decodes_or_is_refused() {
        let blob = |text: &str| Value::Blob(text.as_bytes().to_vec());
        assert_eq!(
            root_row(&[blob("/w"), blob("7"), blob("9")]),
            Some(("/w".into(), 7, 9))
        );
        for bad in [
            vec![blob("/w"), blob("7")],
            vec![Value::Text("/w".into()), blob("7"), blob("9")],
            vec![Value::Blob(vec![0xff]), blob("7"), blob("9")],
            vec![blob("/w"), blob("x"), blob("9")],
            vec![blob("/w"), blob("7"), blob("-1")],
        ] {
            assert_eq!(root_row(&bad), None, "{bad:?}");
        }
    }

    /// A path may not be a file where the tree holds a folder, or the reverse.
    #[test]
    fn a_path_cannot_be_both_a_file_and_a_folder() {
        let file = |path: &str| RecordedFile {
            path: path.to_owned(),
            hash: String::new(),
            rid: 0,
            mode: 0,
        };
        let tree: BTreeMap<String, RecordedFile> = [".gossil/capture/x/f", ".gossil/capture/y/d/g"]
            .into_iter()
            .map(|path| (path.to_owned(), file(path)))
            .collect();
        assert_eq!(
            folder_clash(&tree, ".gossil/capture/x/f/g"),
            Some(".gossil/capture/x/f")
        );
        assert_eq!(
            folder_clash(&tree, ".gossil/capture/y/d"),
            Some(".gossil/capture/y/d/g")
        );
        assert_eq!(folder_clash(&tree, ".gossil/capture/x/f"), None);
        assert_eq!(folder_clash(&tree, ".gossil/capture/x/fg"), None);
        assert_eq!(folder_clash(&tree, ".gossil/capture/y/d.txt"), None);
    }

    /// NAME is one part of a path that a check-in can hold.
    #[test]
    fn a_name_is_one_part_of_a_path() {
        for good in ["claude-session", "a.b", "Ünïcode", &"x".repeat(255)] {
            assert!(check_capture_name(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "a\0b",
            ".gossil",
            ".GOSSIL",
            &"x".repeat(256),
        ] {
            assert!(check_capture_name(bad).is_err(), "{bad:?}");
        }
    }
}
