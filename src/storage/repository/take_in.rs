//! Take the target C of each compartment into a working copy.
//!
//! The target of a compartment is the C that the working copy should show. In Gossil alone
//! it is the paired C of the head, the newest C whose code card names the head or else the
//! paired C of its first parent (slice 1 of the compartment branches amendment). Over a Git
//! worktree it is the tip of the one branch of the compartment, which all working copies
//! share. When another working copy records a later C, this working copy still shows an
//! older one, or none. A commit, a plain `update` and the first update of `open` bring each
//! such compartment to its target.
//!
//! Each of them writes each working file that differs between the C that the working copy
//! shows and the target. They write through the journal of the update engine, so the next
//! write command finishes a take-in that stopped in the middle.
//!
//! Until merge exists, the take-in refuses two edits of one working file, a working file
//! that this working copy changed and that the later check-ins changed too. It also refuses
//! an untracked working file in the way, a reserved name of the SQLite file, and a change of
//! a held compartment. Every other edit of the working copy stays as it is, and a commit
//! records it on the tip.
//!
//! ## Recommendations
//! Keep the plan of a take-in in
//! [`plan_take_in`](crate::storage::repository::take_in::plan_take_in) and its rows in
//! [`WriteTransaction::take_in_rows`](crate::storage::WriteTransaction::take_in_rows), so
//! that commit, update and open write the same state, which `validate_compartment_rows` then proves.
use super::compartment_branch::ShownCompartment;
use super::recorded_history::{RecordedCommit, RecordedFile};
use super::tracking::{TrackingLimits, capture};
use super::update::{FileChange, Hints, Step, build_plan, check_target_paths, ensure};
use super::{AdmissionLimits, ParseWork, StorageError, TrackedChange, TrackedState, Value};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use std::collections::{BTreeMap, BTreeSet};

/// What a command took in, or would take in, of one compartment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenIn {
    /// The registry ID of the compartment.
    pub compartment: String,
    /// The name of the compartment.
    pub name: String,
    /// The check-in C that the working copy showed, or `None` before its first.
    pub from: Option<String>,
    /// The target C of the compartment, which the working copy shows after.
    pub to: String,
    /// Each working file that the take-in writes or removes, in path order.
    pub changes: Vec<FileChange>,
    /// Why the working copy keeps the compartment at the C that it shows, when it does
    /// not take the tip in. Then `changes` is empty.
    pub held: Option<String>,
}

/// The plan of the take-in of one compartment.
pub(super) struct TakeIn {
    /// The registry ID of the compartment.
    pub(super) id: String,
    /// The name of the compartment.
    pub(super) name: String,
    /// The files of the C that the working copy shows, empty before its first.
    pub(super) shown: Vec<RecordedFile>,
    /// The hash of that C, or `None`.
    pub(super) shown_hash: Option<String>,
    /// The target C. It is the paired C of the head in Gossil alone, or the tip of the
    /// branch over a Git worktree.
    pub(super) tip: RecordedCommit,
    /// The journal rows.
    pub(super) steps: Vec<Step>,
    /// Each path of both trees that differs, with its action.
    pub(super) changes: Vec<FileChange>,
    /// The facts of each untracked working file that the plan adopted.
    pub(super) hints: Hints,
}

impl TakeIn {
    /// Give the public report of the take-in.
    /// # Returns
    /// The compartment, both check-ins and the changed paths.
    pub(super) fn report(&self) -> TakenIn {
        TakenIn {
            compartment: self.id.clone(),
            name: self.name.clone(),
            from: self.shown_hash.clone(),
            to: self.tip.hash.clone(),
            changes: self.changes.clone(),
            held: None,
        }
    }

    /// Say whether a path is one that the take-in writes or removes.
    /// # Arguments
    /// * `path` - The path.
    /// # Returns
    /// True when the C that the working copy shows and the tip differ at the path.
    pub(super) fn changes_path(&self, path: &str) -> bool {
        differs(&self.shown, &self.tip.files, path)
    }
}

/// Say whether two trees differ at one path, by presence, hash or mode.
/// # Arguments
/// * `before` - The first tree.
/// * `after` - The second tree.
/// * `path` - The path.
/// # Returns
/// True when they differ there.
fn differs(before: &[RecordedFile], after: &[RecordedFile], path: &str) -> bool {
    let find = |files: &[RecordedFile]| {
        files
            .iter()
            .find(|file| file.path == path)
            .map(|file| (file.hash.clone(), file.mode))
    };
    find(before) != find(after)
}

/// The refusal of two edits of one working file, which a take-in cannot join until
/// Gossil can merge.
/// # Arguments
/// * `command` - The command that refuses, such as `commit`.
/// * `name` - The name of the compartment.
/// * `tip` - The hash of the target C of the compartment.
/// * `edits` - One line for each working file, as the update engine names it.
/// # Returns
/// The refusal.
pub(super) fn two_edits(command: &str, name: &str, tip: &str, edits: &[String]) -> String {
    format!(
        "{command} refuses: another working copy recorded the check-in {tip} of the compartment {name}, which changes these working files, and this working copy changed them too:\n{}\nUntil Gossil can merge two edits of one working file, copy each of them out of the working copy, run gos v revert --path PATH for each one, delete each that revert leaves as an untracked working file, run gos v update, or gos v commit when the working copy has other changes, then make each edit again. Nothing was changed.",
        edits.join("\n")
    )
}

/// Say why a working copy keeps a compartment at the C that it shows, and does not take
/// its tip in.
///
/// A path that a check-in of the code records stays code (decision 4), so a tip that
/// holds a path that the working copy tracks as code stays out. So does a tip with a
/// working file that `gos v purge` removed. Such a compartment does not block the
/// command. The working copy keeps its C, and a commit of the code goes on.
/// # Arguments
/// * `compartment` - What the working copy shows of the compartment.
/// * `tip` - The C that the compartment should show, its target.
/// * `code` - Each path that the working copy tracks as code, before and after the
///   command.
/// # Returns
/// The report of the compartment that stays, with the reason, or `None` when the working
/// copy can take the tip in.
pub(super) fn held_back(
    compartment: &ShownCompartment,
    tip: &RecordedCommit,
    code: &BTreeSet<String>,
) -> Option<TakenIn> {
    let reason = if let Some(file) = tip.files.iter().find(|file| file.rid == 0) {
        format!(
            "its check-in {} holds {:?}, which gos v purge removed, so no working copy can show it",
            tip.hash, file.path
        )
    } else {
        let (file, path) = tip
            .files
            .iter()
            .find_map(|file| code_clash(&file.path, code).map(|path| (file, path)))?;
        if path == file.path {
            format!(
                "its check-in {} holds {:?}, which this working copy tracks as code",
                tip.hash, file.path
            )
        } else {
            format!(
                "its check-in {} holds {:?}, and this working copy tracks {path:?} as code",
                tip.hash, file.path
            )
        }
    };
    Some(TakenIn {
        compartment: compartment.id.clone(),
        name: compartment.name.clone(),
        from: compartment.shown.as_ref().map(|commit| commit.hash.clone()),
        to: tip.hash.clone(),
        changes: Vec::new(),
        held: Some(reason),
    })
}

/// Refuse a commit that changes a code path that the target of a held compartment holds.
/// A commit of such a path would record notes on the code branch (CBR-06, CBR-T26). An rm
/// of the path ends the state, so only an edit or an add is refused.
/// # Arguments
/// * `compartment` - What the working copy shows of the compartment.
/// * `tip` - The C that the compartment should show.
/// * `code` - The paths that the working copy tracks as code.
/// * `trees` - The code tree of the head, and the code tree that the commit records.
/// # Returns
/// Success when the compartment is not held, or the commit changes no such path.
/// # Errors
/// Names the path, the C of the compartment and the reason it is held.
pub(super) fn refuse_held_edit(
    compartment: &ShownCompartment,
    tip: &RecordedCommit,
    code: &BTreeSet<String>,
    trees: (&[RecordedFile], &[RecordedFile]),
) -> Result<(), StorageError> {
    let Some(stays) = held_back(compartment, tip, code) else {
        return Ok(());
    };
    let before: BTreeMap<&str, &RecordedFile> = trees
        .0
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let after: BTreeMap<&str, &RecordedFile> = trees
        .1
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let edited = |path: &String| match (before.get(path.as_str()), after.get(path.as_str())) {
        (Some(old), Some(new)) => old.hash != new.hash || old.mode != new.mode,
        (old, new) => old.is_none() && new.is_some(),
    };
    let Some(path) = tip
        .files
        .iter()
        .filter_map(|file| code_clash(&file.path, code))
        .find(edited)
    else {
        return Ok(());
    };
    Err(StorageError::state(format!(
        "commit refuses the change of {path:?}: the compartment {} stays at {}, because {}. A commit of the change would record notes on the code branch. Run gos v revert --path {path:?} to drop the change, or gos v rm --path {path:?} and commit to end the state, which keeps the working file, then delete or move the working file before gos v update takes the notes in; nothing was changed",
        compartment.name,
        stays.from.as_deref().unwrap_or("no check-in"),
        stays.held.as_deref().unwrap_or_default()
    )))
}

/// Refuse a step that writes a working file at a reserved name of the repository
/// database, before any write. The writer refuses such a name too, but only after the
/// plan, and a refusal there would block the command.
/// # Arguments
/// * `pass` - The pass over the working copy.
/// * `steps` - The steps of the command.
/// * `refusal` - The refusal for a path.
/// # Returns
/// Success.
/// # Errors
/// Gives the refusal, and failed system calls.
pub(super) fn refuse_reserved<'a>(
    pass: &capture::Pass<'_>,
    steps: impl IntoIterator<Item = &'a Step>,
    refusal: &dyn Fn(&str) -> String,
) -> Result<(), StorageError> {
    for step in steps {
        if matches!(step.after, super::update::State::Regular(..))
            && pass.protects_path(&step.path)?
        {
            return Err(StorageError::state(refusal(&step.path)));
        }
    }
    Ok(())
}

/// Find a path of the code that clashes with a path of a compartment: the same path, a
/// path below it, or a folder of it.
/// # Arguments
/// * `path` - The path of the compartment.
/// * `code` - Each path that the working copy tracks as code.
/// # Returns
/// The path of the code, or `None`.
pub(super) fn code_clash(path: &str, code: &BTreeSet<String>) -> Option<String> {
    if code.contains(path) {
        return Some(path.to_owned());
    }
    // Each path below `path/` sorts at or after it.
    let folder = format!("{path}/");
    if let Some(below) = code
        .range::<str, _>((
            std::ops::Bound::Included(folder.as_str()),
            std::ops::Bound::Unbounded,
        ))
        .next()
        .filter(|below| below.starts_with(&folder))
    {
        return Some(below.clone());
    }
    path.match_indices('/')
        .map(|(at, _)| &path[..at])
        .find(|above| code.contains(*above))
        .map(str::to_owned)
}

/// Plan the take-in of one compartment: the working files that differ between the C
/// that the working copy shows and its target C.
///
/// It refuses an edit of a working file that the take-in changes, a path of the tip that
/// the working copy holds as code, a working file that `gos v purge` removed, and an
/// untracked entry in the way. Each refusal comes before any write.
/// # Arguments
/// * `pass` - The pass over the working copy.
/// * `compartment` - What the working copy shows of the compartment.
/// * `tip` - The target C, the paired C of the head in Gossil alone, or the tip of the
///   branch over a Git worktree.
/// * `states` - The state of each tracked path, by status's rule.
/// * `code` - Each path that the working copy holds as code, before and after the
///   command.
/// * `command` - The command, for the refusals.
/// * `tracking` - The path ceilings.
/// # Returns
/// The plan.
/// # Errors
/// Gives the refusals above and failed system calls.
pub(super) fn plan_take_in(
    pass: &capture::Pass<'_>,
    compartment: &ShownCompartment,
    tip: RecordedCommit,
    states: &[TrackedChange],
    code: &BTreeSet<String>,
    command: &str,
    tracking: TrackingLimits,
) -> Result<TakeIn, StorageError> {
    let hash = tip.hash.clone();
    let refusal = |edits: &[String]| two_edits(command, &compartment.name, &hash, edits);
    plan_move(
        pass,
        compartment,
        tip,
        (states, code),
        command,
        tracking,
        &refusal,
    )
}

/// Plan the move of one compartment from the C that the working copy shows to another C
/// of its branch.
///
/// The other C is the target C for a take-in, or the C that
/// `update --compartment NAME VERSION` names.
///
/// It refuses an edit of a working file that the move changes, with `refusal`, and the
/// other refusals of [`plan_take_in`]. Each refusal comes before any write.
/// # Arguments
/// * `pass` - The pass over the working copy.
/// * `compartment` - What the working copy shows of the compartment.
/// * `target` - The C that the working copy shows after the move.
/// * `known` - The state of each tracked path, by status's rule, and each path that the
///   working copy holds as code, before and after the command.
/// * `command` - The command, for the refusals.
/// * `tracking` - The path ceilings.
/// * `refusal` - The refusal of the edits, built from one line of text for each edit.
/// # Returns
/// The plan.
/// # Errors
/// Gives the refusals above and failed system calls.
pub(super) fn plan_move(
    pass: &capture::Pass<'_>,
    compartment: &ShownCompartment,
    target: RecordedCommit,
    known: (&[TrackedChange], &BTreeSet<String>),
    command: &str,
    tracking: TrackingLimits,
    refusal: &dyn Fn(&[String]) -> String,
) -> Result<TakeIn, StorageError> {
    let (states, code) = known;
    let name = compartment.name.as_str();
    if let Some(held) = held_back(compartment, &target, code) {
        return Err(StorageError::state(format!(
            "{command} refuses the changes of the compartment {name}: {}; nothing was changed",
            held.held.unwrap_or_default()
        )));
    }
    check_target_paths(&target, tracking, super::update::FOLDS_CASE)?;
    let shown: Vec<RecordedFile> = compartment
        .shown
        .as_ref()
        .map_or_else(Vec::new, |commit| commit.files.clone());
    // Only an edit of a working file that the move changes stops it. A pending add of a
    // path that the target adds is such an edit too.
    let wanted: Vec<TrackedChange> = states
        .iter()
        .filter(|change| differs(&shown, &target.files, &change.path))
        .cloned()
        .collect();
    let plan = build_plan(pass, &shown, &target.files, &wanted, tracking, refusal)?;
    let changes = plan
        .changes
        .into_iter()
        .filter(|change| differs(&shown, &target.files, &change.path))
        .collect();
    Ok(TakeIn {
        id: compartment.id.clone(),
        name: compartment.name.clone(),
        shown_hash: compartment.shown.as_ref().map(|commit| commit.hash.clone()),
        shown,
        tip: target,
        steps: plan.steps,
        changes,
        hints: plan.hints,
    })
}

/// Give the state of each working file of one compartment, from the files that a commit
/// read: an edit where the bytes or the mode differ from the C that the working copy
/// shows, a pending add, or a pending removal.
/// # Arguments
/// * `shown` - The files of the C that the working copy shows.
/// * `read` - The files that the commit read, each kept path of the compartment.
/// * `added` - The kept paths with no version yet.
/// * `marked` - The paths that `rm` marked.
/// # Returns
/// The states, in path order.
pub(super) fn read_states(
    shown: &[RecordedFile],
    read: &[RecordedFile],
    added: &BTreeSet<&str>,
    marked: &[&str],
) -> Vec<TrackedChange> {
    let before: BTreeMap<&str, &RecordedFile> = shown
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let mut states: Vec<TrackedChange> = read
        .iter()
        .map(|file| {
            let state = if added.contains(file.path.as_str()) {
                TrackedState::Added
            } else {
                match before.get(file.path.as_str()) {
                    Some(old) if old.hash == file.hash && old.mode == file.mode => {
                        TrackedState::Unchanged
                    }
                    _ => TrackedState::Edited,
                }
            };
            TrackedChange {
                path: file.path.clone(),
                state,
            }
        })
        .chain(marked.iter().map(|path| TrackedChange {
            path: (*path).to_owned(),
            state: TrackedState::Removed,
        }))
        .collect();
    states.sort_by(|a, b| a.path.cmp(&b.path));
    states
}

/// Give the tree of a C that a commit records on the tip after a take-in: the tip, less
/// each path that `rm` marked, with each working file that this working copy changed.
/// # Arguments
/// * `take` - The take-in.
/// * `read` - The files that the commit read, each kept path of the compartment.
/// * `marked` - The paths of the compartment that `rm` marked.
/// # Returns
/// The tree, in path order.
pub(super) fn tree_on_tip(
    take: &TakeIn,
    read: &[RecordedFile],
    marked: &[&str],
) -> Vec<RecordedFile> {
    let mut tree: BTreeMap<String, RecordedFile> = take
        .tip
        .files
        .iter()
        .filter(|file| !marked.contains(&file.path.as_str()))
        .map(|file| (file.path.clone(), file.clone()))
        .collect();
    // A working file that the take-in changes holds the bytes of the C that the working
    // copy shows, since the plan refuses an edit of it, so the tip keeps its version.
    for file in read.iter().filter(|file| !take.changes_path(&file.path)) {
        tree.insert(file.path.clone(), file.clone());
    }
    tree.into_values().collect()
}

/// Give the empty target of a move to a version with no paired C, with no hash and no file.
/// # Returns
/// The target, whose empty hash [`WriteTransaction::take_in_rows`] reads as no C.
pub(super) fn no_check_in() -> RecordedCommit {
    RecordedCommit {
        rid: 0,
        hash: String::new(),
        date: Vec::new(),
        julian: 0.0,
        receipt: 0,
        files: Vec::new(),
        parents: Vec::new(),
    }
}

impl WriteTransaction<'_> {
    /// Read the tip of each compartment whose branch is ahead of the C that the working
    /// copy shows, with its working part only.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `shown` - What the working copy shows of each compartment.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Each such compartment, in the order of its registry ID, with its tip.
    /// # Errors
    /// Refuses a tip that the proof refuses, and the refusals of the reads.
    pub(super) async fn behind_tips<'a>(
        &mut self,
        principal: &Principal,
        shown: &'a [ShownCompartment],
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Vec<(&'a ShownCompartment, RecordedCommit)>, StorageError> {
        let mut behind = Vec::new();
        for compartment in shown {
            let Some(tip) = &compartment.tip else {
                // A working copy that shows a C while the head has no paired C moves to no
                // C: the move removes the working files of the compartment (CBR-06).
                if compartment.shown.is_some() {
                    behind.push((compartment, no_check_in()));
                }
                continue;
            };
            if compartment.shown.as_ref().map(|commit| &commit.hash) == Some(tip) {
                continue;
            }
            // A take-in writes the working part of the tip, and never a captured path.
            let commit = super::compartment_branch::working_part(
                self.recorded_version(principal, tip, limits, work, parse)
                    .await?,
            );
            behind.push((compartment, commit));
        }
        Ok(behind)
    }

    /// Write the rows of the working files of a take-in, and move the working copy to `head`.
    ///
    /// Each working file of the tip that differs from the C that the working copy showed
    /// gets the version of the tip and the time 0. Each working file that the tip drops
    /// loses its row, and the working copy then shows `head`.
    ///
    /// The journal writes the working files after the transaction, and stores the time of
    /// each.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `take` - The take-in.
    /// * `vid` - The RID of the C that each row of the compartment names: the tip, or a C
    ///   that the same commit recorded on it.
    /// * `head` - The hash of that C.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success. The IDs of the rows may then have a gap, which the caller closes.
    /// # Errors
    /// Refuses rows that differ from the plan, and SQL failures.
    pub(super) async fn take_in_rows(
        &mut self,
        checkout: &str,
        take: &TakeIn,
        vid: i64,
        head: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        const CHANGED: &str = "take-in tracked row changed";
        let before: BTreeMap<&str, &RecordedFile> = take
            .shown
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();
        let after: BTreeMap<&str, &RecordedFile> = take
            .tip
            .files
            .iter()
            .map(|file| (file.path.as_str(), file))
            .collect();
        let paths: BTreeSet<&str> = before.keys().chain(after.keys()).copied().collect();
        let id = || Value::Text(checkout.into());
        for path in paths {
            match (before.get(path), after.get(path)) {
                (old, Some(new)) => {
                    if old.is_some_and(|old| old.hash == new.hash && old.mode == new.mode) {
                        continue;
                    }
                    let count = self
                        .recording_execute(
                            "UPDATE g_vfile SET rid=?1,mrid=?1,isexe=?2,mtime=0,inode=NULL,ctime=NULL WHERE checkout_id=?3 AND pathname=?4 AND compartment=?5 AND deleted=0 AND rid>0",
                            vec![Value::Integer(new.rid), Value::Integer(new.mode), id(), Value::Text(path.into()), Value::Text(take.id.clone())],
                            work,
                        )
                        .await?;
                    ensure(count == u64::from(old.is_some()), CHANGED)?;
                    if old.is_none() {
                        self.recording_execute(
                            "INSERT INTO g_vfile(checkout_id,id,vid,chnged,deleted,isexe,islink,rid,mrid,mtime,pathname,origname,mhash,inode,ctime,compartment) VALUES(?1,(SELECT coalesce(max(id),0)+1 FROM g_vfile WHERE checkout_id=?1),?2,0,0,?3,0,?4,?4,0,?5,NULL,NULL,NULL,NULL,?6)",
                            vec![id(), Value::Integer(vid), Value::Integer(new.mode), Value::Integer(new.rid), Value::Text(path.into()), Value::Text(take.id.clone())],
                            work,
                        )
                        .await?;
                    }
                }
                // A path of the shown C that the tip removes.
                (_, None) => {
                    let count = self
                        .recording_execute(
                            "DELETE FROM g_vfile WHERE checkout_id=?1 AND pathname=?2 AND compartment=?3 AND deleted=0 AND rid>0",
                            vec![id(), Value::Text(path.into()), Value::Text(take.id.clone())],
                            work,
                        )
                        .await?;
                    ensure(count == 1, CHANGED)?;
                }
            }
        }
        // A move to no C deletes the row of the compartment, and keeps the version of
        // each pending add.
        if head.is_empty() {
            self.recording_execute(
                "DELETE FROM g_checkout_compartment WHERE checkout_id=?1 AND compartment_id=?2",
                vec![id(), Value::Text(take.id.clone())],
                work,
            )
            .await?;
            return Ok(());
        }
        self.recording_execute(
            "UPDATE g_vfile SET vid=?1 WHERE checkout_id=?2 AND compartment=?3",
            vec![Value::Integer(vid), id(), Value::Text(take.id.clone())],
            work,
        )
        .await?;
        self.recording_execute(
            "INSERT INTO g_checkout_compartment(checkout_id,compartment_id,line_id,head,agentic) VALUES(?1,?2,NULL,?3,0) ON CONFLICT(checkout_id,compartment_id) DO UPDATE SET head=excluded.head",
            vec![id(), Value::Text(take.id.clone()), Value::Text(head.into())],
            work,
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file of a tree.
    fn file(path: &str, hash: &str) -> RecordedFile {
        RecordedFile {
            path: path.into(),
            hash: hash.into(),
            rid: 1,
            mode: 0,
        }
    }

    /// A tip with a purged working file, a path of the code or a path in a folder of the
    /// code stays out, with its reason. Any other tip is taken in.
    #[test]
    fn held_back_names_the_reason_of_each_tip_that_stays_out() {
        let commit = |files: Vec<RecordedFile>| RecordedCommit {
            rid: 7,
            hash: "t".repeat(64),
            date: Vec::new(),
            julian: 0.0,
            receipt: 0,
            files,
            parents: Vec::new(),
        };
        let compartment = ShownCompartment {
            id: "k".repeat(32),
            name: "agent".into(),
            shown: Some(commit(Vec::new())),
            tip: None,
            captured: Vec::new(),
            card: None,
        };
        let code: BTreeSet<String> = ["docs".to_owned()].into();
        let mut purged = file("p", "1");
        purged.rid = 0;
        let reason = |files| {
            held_back(&compartment, &commit(files), &code).map(|held| {
                assert_eq!(held.from.as_deref(), Some("t".repeat(64).as_str()));
                held.held.unwrap()
            })
        };
        assert!(
            reason(vec![purged]).unwrap().ends_with(
                "holds \"p\", which gos v purge removed, so no working copy can show it"
            )
        );
        assert!(
            reason(vec![file("docs", "1")])
                .unwrap()
                .ends_with("holds \"docs\", which this working copy tracks as code")
        );
        assert!(
            reason(vec![file("docs/x", "1")])
                .unwrap()
                .ends_with("holds \"docs/x\", and this working copy tracks \"docs\" as code")
        );
        assert_eq!(reason(vec![file("doc", "1")]), None);
    }

    /// A commit that edits or adds a code path that the target of a held compartment holds
    /// is refused, by the path. An rm, an unchanged path and a compartment that is not held
    /// pass.
    #[test]
    fn a_commit_may_not_change_a_code_path_that_held_notes_hold() {
        let commit = |files: Vec<RecordedFile>| RecordedCommit {
            rid: 7,
            hash: "t".repeat(64),
            date: Vec::new(),
            julian: 0.0,
            receipt: 0,
            files,
            parents: Vec::new(),
        };
        let compartment = ShownCompartment {
            id: "k".repeat(32),
            name: "notes".into(),
            shown: None,
            tip: None,
            captured: Vec::new(),
            card: None,
        };
        let code: BTreeSet<String> = ["n/p.md".to_owned()].into();
        let tip = commit(vec![file("n/p.md", "1")]);
        let old = [file("n/p.md", "2")];
        let refuse =
            |after: &[RecordedFile]| refuse_held_edit(&compartment, &tip, &code, (&old, after));
        let error = refuse(&[file("n/p.md", "3")]).unwrap_err().to_string();
        assert!(
            error.contains("commit refuses the change of \"n/p.md\": the compartment notes stays at no check-in"),
            "{error}"
        );
        assert!(refuse(&old).is_ok());
        assert!(refuse(&[]).is_ok());
        assert!(refuse_held_edit(&compartment, &tip, &code, (&[], &old)).is_err());
        let free: BTreeSet<String> = BTreeSet::new();
        assert!(
            refuse_held_edit(&compartment, &tip, &free, (&old, &[file("n/p.md", "3")])).is_ok()
        );
    }

    /// A path of the code clashes with the same path, a path below it and a folder of it,
    /// and with no other path.
    #[test]
    fn a_path_of_the_code_clashes_with_its_folders_and_the_paths_below_it() {
        let code: BTreeSet<String> = ["docs", "notes!x", "notes/a/b.md", "z"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(code_clash("docs", &code).as_deref(), Some("docs"));
        assert_eq!(code_clash("docs/x.md", &code).as_deref(), Some("docs"));
        assert_eq!(code_clash("notes", &code).as_deref(), Some("notes/a/b.md"));
        assert_eq!(
            code_clash("notes/a", &code).as_deref(),
            Some("notes/a/b.md")
        );
        assert_eq!(
            code_clash("notes/a/b.md/c", &code).as_deref(),
            Some("notes/a/b.md")
        );
        for free in ["doc", "docsx", "notes/b", "note", "y/z", "zz"] {
            assert_eq!(code_clash(free, &code), None, "{free}");
        }
    }

    /// The states of a commit read name each edit, add and removal against the C that the
    /// working copy shows.
    #[test]
    fn read_states_name_each_change() {
        let shown = [file("a", "1"), file("b", "2"), file("c", "3")];
        let read = [file("a", "1"), file("b", "9"), file("n", "4")];
        let added = BTreeSet::from(["n"]);
        let states = read_states(&shown, &read, &added, &["c"]);
        let got: Vec<(&str, TrackedState)> = states
            .iter()
            .map(|change| (change.path.as_str(), change.state))
            .collect();
        assert_eq!(
            got,
            [
                ("a", TrackedState::Unchanged),
                ("b", TrackedState::Edited),
                ("c", TrackedState::Removed),
                ("n", TrackedState::Added),
            ]
        );
    }

    /// Two trees differ at a path by its presence, its hash or its mode.
    #[test]
    fn trees_differ_by_presence_hash_or_mode() {
        let a = [file("x", "1")];
        let mut moded = file("x", "1");
        moded.mode = 1;
        assert!(!differs(&a, &a, "x"));
        assert!(differs(&a, &[file("x", "2")], "x"));
        assert!(differs(&a, &[moded], "x"));
        assert!(differs(&a, &[], "x"));
        assert!(!differs(&a, &a, "y"));
    }

    /// The refusal names the command, the compartment, the tip and each working file, and
    /// the way out.
    #[test]
    fn two_edits_names_the_way_out() {
        let text = two_edits("commit", "agent", "abc", &["  EDITED   a".into()]);
        assert!(text.starts_with("commit refuses: another working copy recorded the check-in abc of the compartment agent"));
        assert!(text.contains("\n  EDITED   a\n"));
        assert!(text.ends_with("Nothing was changed."));
    }
}
