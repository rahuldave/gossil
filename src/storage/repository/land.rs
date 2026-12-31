//! Land a private branch on `trunk`, for `gos v land BRANCH`.
//!
//! A land writes the tree of the tip of a private branch into one new public check-in L
//! on `trunk`, in one write transaction. L has the tip of `trunk` as its one parent and
//! names no private check-in, so it is the check-in that `gos v commit` would write at
//! the tip of `trunk` with the working files of that tree. The history of the branch
//! stays private. Each working file that L adds or changes on `trunk` becomes public
//! through the put of a commit, which makes a private version of a working file public and
//! deletes its row of the private ledger.
//!
//! This build lands the code only. When the notes of a native compartment at the tip of
//! the branch are not the notes at the tip of `trunk`, a land would need a check-in C of
//! that compartment, so it refuses with status 69. No working copy moves.
//!
//! A land refuses each top-level name of the tree of the branch that the tip of `trunk`
//! does not hold. The rule is that of the walk of `gos v add .` on `trunk`, so a land makes
//! public no name that the walk holds back (owner decision of 2026-12-31).
//!
//! The design is the section "Land" of `compartment-branches-amendment.md` of the
//! specification, with the calls of its section "Calls of the developer for slice 5, the
//! land of the code".
//!
//! ## Recommendations
//! Keep each refusal inside the transaction, before the first put, and keep the writer of
//! L the one writer of a public check-in.
use super::compartment_branch::text_cell;
use super::recorded_history::{Parents, Reach, RecordedCommit, RecordedFile, bounded_rows};
use super::recording::{NewCheckIn, PHASES, latest_checkin, manifest_parent};
use super::recording_deltas::DeltaPlan;
use super::recording_manifest::{PrivateManifestSpec, PrivateParents};
use super::update::ensure;
use super::{AdmissionLimits, CheckoutView, LocalOwnerRepository, StorageError};
use crate::storage::WriteTransaction;
use crate::storage::content::Budget;
use libsql::Value;

/// One request of `gos v land`.
#[derive(Clone, Copy, Debug)]
pub struct LandRequest<'a> {
    /// The view of the working copy where the land runs, which the command read before.
    pub expected: &'a CheckoutView,
    /// The name of the private branch.
    pub branch: &'a str,
    /// The user of L.
    pub actor: &'a [u8],
    /// The comment of L.
    pub comment: &'a [u8],
    /// Its native date token. The command does not read it when `clock` is set.
    pub date: &'a [u8],
    /// Date L by the clock in the write transaction, as [`super::ClockDate`] says, in
    /// place of `date`. `None` keeps `date`.
    pub clock: Option<super::ClockDate>,
    /// Roll the transaction back at the end.
    pub dry_run: bool,
}

/// What `gos v land` wrote, or what a dry run would write.
#[derive(Clone, Debug)]
pub struct LandOutcome {
    /// The full hash of L.
    pub hash: String,
    /// The full hash of the tip of the branch, whose tree L holds.
    pub tip: String,
    /// The full hash of the tip of `trunk` before the land, the one parent of L.
    pub parent: String,
    /// The paths that L adds or changes on `trunk`, in path order. These are the working
    /// files whose bytes the land makes public, as the `PUBLISH` lines of a commit name
    /// them.
    pub published: Vec<String>,
}

/// The refusal of a land over a Git worktree.
const GIT_LAND: &str = "land refuses here: the root of this working copy holds .git, so Git holds the code of this working copy, and Gossil records no code here (decision 9). Run gos v land in a working copy with no .git at its root; nothing was changed";

/// The first parent of the first check-in of the chain of commits of a branch tip, which
/// is the check-in where the branch starts.
const START: &str = "SELECT b.uuid FROM tagxref x JOIN plink p ON p.cid=x.origid AND p.isprim=1 JOIN blob b ON b.rid=p.pid WHERE x.rid=?1 AND x.tagid=8 AND x.tagtype>0";

/// The ID and the name of each native compartment, in the order of the ID.
const NATIVE: &str = "SELECT compartment_id,name FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL ORDER BY compartment_id";

/// Find the tip of the private branch that a land takes.
/// # Arguments
/// * `walk` - The walk of the tips.
/// * `name` - The name of the branch.
/// # Returns
/// The tip of its open chain of commits.
/// # Errors
/// Refuses `trunk`, the name of a branch of a compartment, a name that no branch
/// holds, a shared branch (as unsupported) and a branch with no open leaf.
fn land_tip<'w>(
    walk: &'w super::recorded_history::Walk,
    name: &str,
) -> Result<&'w super::recorded_history::BranchTip, StorageError> {
    if name == "trunk" {
        return Err(StorageError::state(
            "land refuses trunk: land copies the tree of a private branch onto trunk. Give the name of a private branch; nothing was changed",
        ));
    }
    if super::compartment_branch::reserved(name) {
        return Err(StorageError::state(format!(
            "land refuses {name:?}: it is a branch of a compartment, which holds notes and never lands on trunk. Give the name of a private branch of the code; nothing was changed"
        )));
    }
    let tips: Vec<&super::recorded_history::BranchTip> = walk
        .branch_tips
        .iter()
        .filter(|tip| tip.name == name)
        .collect();
    if tips.is_empty() {
        return Err(StorageError::state(format!(
            "land refuses {name:?}: no branch has that name. Run gos v branch list -a to see the branches; nothing was changed"
        )));
    }
    if tips.iter().any(|tip| !tip.private) {
        return Err(StorageError::unsupported(format!(
            "land refuses {name:?}: it is a shared branch, whose check-ins are public already, and land copies only a private branch. This build has no merge of a shared branch into trunk; nothing was changed"
        )));
    }
    tips.into_iter().find(|tip| !tip.closed).ok_or_else(|| {
        StorageError::state(format!(
            "land refuses {name:?}: the branch is closed. Run gos v branch reopen {name} first if its work should land; nothing was changed"
        ))
    })
}
/// Refuse a land whose tree holds a new top-level name, by the rule of add on `trunk`.
///
/// The walk of `.` of `gos v add` on `trunk` holds back each new top-level folder and
/// working file, by [`super::tracking::held_top`], so a land must not make such a name
/// public. The tracked folders are those of the tip of `trunk`, because a land has no row
/// of a working copy on `trunk`. Add takes every new working file of a first import, so a
/// land onto a tip of `trunk` that holds no working file goes on.
/// # Arguments
/// * `name` - The name of the branch.
/// * `trunk` - The working files of the tip of `trunk`.
/// * `added` - The paths of the tree that the tip of `trunk` does not hold.
/// * `work` - The operation ledger.
/// # Returns
/// Success when the tip of `trunk` holds each top-level name of the added paths.
/// # Errors
/// Refuses with each new top-level name, and the walk that shares it.
fn refuse_new_tops(
    name: &str,
    trunk: &[RecordedFile],
    added: &[&str],
    work: &mut Budget,
) -> Result<(), StorageError> {
    if trunk.is_empty() {
        return Ok(());
    }
    let folders: std::collections::BTreeSet<&str> = trunk
        .iter()
        .filter_map(|file| super::tracking::top_folder(&file.path))
        .collect();
    let mut held = std::collections::BTreeMap::new();
    for path in added {
        work.charge_decoded(path.len())?;
        if let Some((top, folder)) = super::tracking::held_top(path, &folders) {
            held.insert(top, folder);
        }
    }
    if held.is_empty() {
        return Ok(());
    }
    let words: Vec<String> = held
        .iter()
        .map(|(top, folder)| {
            let kind = if *folder { "folder" } else { "working file" };
            format!("the new top-level {kind} {top:?}")
        })
        .collect();
    // The names go into a command that the user may paste, so each is quoted for a POSIX
    // shell, as the held-back line of add quotes it.
    let adds: String = held
        .keys()
        .map(|top| format!(" --path {}", crate::vcs_tracking::shell_quote(top)))
        .collect();
    Err(StorageError::state(format!(
        "land refuses {name:?}: its tip holds {}, which the tip of trunk does not hold. The walk of gos v add on trunk holds such a name back, so a land may not make it public. To share it, land the branch without it and then add it on trunk: on the branch run gos v rm --path PATH for each working file of the name and gos v commit -m COMMENT, which keep the working files, then gos v land {} -m COMMENT, unless the name was the only change of the branch; then run gos v update trunk, gos v add{adds} at the root of the working copy, and gos v commit -m COMMENT. To keep it private, leave it out of the land in the same way; nothing was changed",
        join_words(&words),
        crate::vcs_tracking::shell_quote(name)
    )))
}

/// Join phrases as a list in English: `a`, `a and b`, or `a, b and c`.
/// # Arguments
/// * `words` - The phrases, at least one.
/// # Returns
/// The list.
fn join_words(words: &[String]) -> String {
    match words.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => words.concat(),
    }
}

impl WriteTransaction<'_> {
    /// Refuse a land whose tree holds a working file that `gos v purge` removed, by the
    /// rule of a purged working file, since L would name bytes that no SQLite file holds.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `tip` - The tip of the branch.
    /// # Returns
    /// Success when the SQLite file holds each working file of the tree.
    /// # Errors
    /// Refuses the first purged working file by its path, and SQL failures.
    async fn refuse_purged_land(
        &mut self,
        name: &str,
        tip: &RecordedCommit,
    ) -> Result<(), StorageError> {
        for file in &tip.files {
            if let Some(at) = self.purge_time(file).await? {
                return Err(StorageError::state(format!(
                    "land refuses {name:?}: the tip {} names {}, and a public check-in may not name bytes that a purge removed. Remove the path on the branch with gos v rm and commit, then land again; nothing was changed",
                    tip.hash,
                    super::purge::purged_line(&file.path, &at)
                )));
            }
        }
        Ok(())
    }

    /// Refuse a land of a branch that does not start at the tip of `trunk` (open question
    /// c of the compartment addressing amendment).
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `tip` - The RID of the tip of the branch.
    /// * `trunk` - The tip of `trunk`, or the shared root before the first check-in of
    ///   `trunk`.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when the first parent of the first check-in of the branch is the tip of
    /// `trunk`.
    /// # Errors
    /// Refuses another start, with the start and the tip, and SQL failures.
    async fn refuse_moved_trunk(
        &mut self,
        name: &str,
        tip: i64,
        trunk: &str,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let rows = bounded_rows(self, START, vec![Value::Integer(tip)], 1, 256, work).await?;
        let start = text_cell(rows.concat().as_slice())?;
        if start != trunk {
            return Err(StorageError::state(format!(
                "land refuses {name:?}: the branch starts at {start}, and the tip of trunk is {trunk}. Land takes a branch that starts at the tip of trunk, so that L drops no change of trunk, and this build has no merge. Run gos v update trunk, start a new branch there with gos v commit --branch NEW, bring the changes of {name} into it, and land that branch; nothing was changed"
            )));
        }
        Ok(())
    }

    /// Refuse a land that would need a check-in C of a compartment, which this build does
    /// not write.
    ///
    /// The land needs one when, for some native compartment, the paired C of the tip of
    /// the branch is not the paired C of the tip of `trunk` (CBR-03). When they are the
    /// same for every compartment, L takes that C through its first parent, so no note
    /// moves and none is lost.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `tip` - The RID and the hash of the tip of the branch.
    /// * `trunk` - The RID and the hash of the tip of `trunk`.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when each compartment has one paired C at both tips, or none at either.
    /// # Errors
    /// Refuses the first compartment whose paired C differs, as unsupported, and SQL
    /// failures.
    async fn refuse_land_notes(
        &mut self,
        name: &str,
        tip: (i64, &str),
        trunk: (i64, &str),
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        let compartments = bounded_rows(self, NATIVE, Vec::new(), usize::MAX, 1024, work).await?;
        for row in &compartments {
            // Each row holds the ID and the name, as text.
            let (head, rest) = row.split_at(row.len().min(1));
            let id = &text_cell(head)?;
            let compartment = text_cell(rest)?;
            let at_tip = self.paired_c(id, tip, i64::MAX, work).await?;
            let at_trunk = self.paired_c(id, trunk, i64::MAX, work).await?;
            if at_tip != at_trunk {
                let shown = |paired: &Option<(i64, String)>| {
                    paired
                        .as_ref()
                        .map_or("no check-in".to_owned(), |(_, hash)| hash.clone())
                };
                return Err(StorageError::unsupported(format!(
                    "land refuses {name:?}: the notes of the compartment {compartment} at the tip of the branch, at {}, are not its notes at the tip of trunk, at {}, and this build does not yet land the notes of a compartment. It lands the code only when every compartment has the same notes at both tips; nothing was changed",
                    shown(&at_tip),
                    shown(&at_trunk)
                )));
            }
        }
        Ok(())
    }

    /// Refuse a path that L adds to `trunk` and that a pattern of a compartment claims,
    /// by the rule of add, as a commit refuses a pending add of such a path.
    /// # Arguments
    /// * `name` - The name of the branch.
    /// * `added` - The paths of the tree that the tip of `trunk` does not hold.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success when no pattern claims an added path.
    /// # Errors
    /// Refuses the first claimed path by its name, and SQL failures.
    async fn refuse_claimed_land(
        &mut self,
        name: &str,
        added: &[&str],
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        if added.is_empty() {
            return Ok(());
        }
        let claims = self.path_claims(work).await?;
        for path in added {
            work.charge_decoded(path.len())?;
            if let Some(claim) = claims.named(path, false).map_err(StorageError::state)? {
                return Err(StorageError::state(format!(
                    "land refuses {name:?}: its tip holds {path:?} as code, which trunk does not hold, and {}. A land would make it public on trunk. Run gos v rm --path {path:?} on the branch and commit, then land again; nothing was changed",
                    super::path_roles::owner_words(claim)
                )));
            }
        }
        Ok(())
    }
}

impl LocalOwnerRepository {
    /// Land the tree of the tip of a private branch on `trunk`, as one new public
    /// check-in L.
    ///
    /// L holds the tree of the tip of the branch, has the tip of `trunk` as its one
    /// parent, and carries the user, the comment and the date of the request. It is
    /// written through the writer of a commit on `trunk`, so its bytes are those of
    /// `fossil commit` at the tip of `trunk` with that tree. Each working file that L adds
    /// or changes on `trunk` becomes public through the put of a commit, which refuses
    /// bytes that are not the version of a working file alone. The check-ins of the
    /// branch stay private.
    ///
    /// No working copy moves. The command adds 1 to the generation and to the pending
    /// version of the working copy where it runs, as `branch new` does, and keeps its
    /// head and its rows.
    /// # Arguments
    /// * `checkout` - The admitted working copy.
    /// * `request` - The branch, the user, the comment, the date and the dry run.
    /// * `limits` - The ceilings of one artifact and one row.
    /// # Returns
    /// L, the tip of the branch, the old tip of `trunk` and the paths that L publishes.
    /// # Errors
    /// Each refusal comes before any write, in this order. It refuses a working copy over
    /// a Git worktree, and the restore guard. It refuses `trunk`, a branch of a
    /// compartment, an unknown name, a shared branch (as unsupported) and a closed branch.
    /// It refuses a tree with a purged working file, and a branch that does not start at
    /// the tip of `trunk`.
    ///
    /// It then refuses notes that would need a check-in C (as unsupported), and an added
    /// path that a compartment claims. It refuses a new top-level name that the tip of
    /// `trunk` does not hold, and a tree equal to the tree of the tip of `trunk`. It also refuses a date that does not follow every
    /// check-in, and gives the refusals of the put, of the write and of the proof of the
    /// working copy.
    pub async fn land_branch(
        &mut self,
        checkout: &str,
        request: LandRequest<'_>,
        limits: AdmissionLimits,
    ) -> Result<LandOutcome, StorageError> {
        let (content, mut work, mut parse) = super::verification::proof_ledgers(limits)?;
        let limits = AdmissionLimits {
            content,
            parser: limits.parser,
        };
        let mut tx = self.store.begin_write().await?;
        let result = async {
            tx.check_admission_budgeted(&self.principal, &mut work)
                .await?;
            tx.require_native_checkout().await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            let before = tx
                .read_checkout_view_budgeted(&self.principal, checkout, &mut work)
                .await?;
            ensure(&before == request.expected, "land checkout changed")?;
            tx.require_recording_empty_tables().await?;
            tx.require_ready_checkout(checkout).await?;
            ensure(
                tx.checkout_targets(checkout, &mut work).await?
                    == super::compartment_branch::Targets::Alone,
                GIT_LAND,
            )?;
            // L is public, so the guard refuses it. The put refuses it too; this names it
            // before the reads.
            tx.refuse_restore_guard().await?;
            let root = tx.public_root().await?;
            let walk = tx
                .walk_recorded_history(
                    &self.principal,
                    &root,
                    limits,
                    &mut work,
                    &mut parse,
                    Reach::Parent,
                    Some(checkout),
                )
                .await?;
            let trunk = walk.trunk().clone();
            let found = land_tip(&walk, request.branch)?.clone();
            let tip = tx
                .recorded_version(&self.principal, &found.hash, limits, &mut work, &mut parse)
                .await?;
            tx.refuse_purged_land(request.branch, &tip).await?;
            tx.refuse_moved_trunk(request.branch, tip.rid, &trunk.hash, &mut work)
                .await?;
            tx.refuse_land_notes(
                request.branch,
                (tip.rid, &tip.hash),
                (trunk.rid, &trunk.hash),
                &mut work,
            )
            .await?;
            let old: std::collections::BTreeMap<&str, &RecordedFile> = trunk
                .files
                .iter()
                .map(|file| (file.path.as_str(), file))
                .collect();
            let added: Vec<&str> = tip
                .files
                .iter()
                .filter(|file| !old.contains_key(file.path.as_str()))
                .map(|file| file.path.as_str())
                .collect();
            tx.refuse_claimed_land(request.branch, &added, &mut work)
                .await?;
            refuse_new_tops(request.branch, &trunk.files, &added, &mut work)?;
            // As a commit with nothing to record, a land that changes no file of trunk
            // records nothing.
            let same = tip.files.len() == trunk.files.len()
                && tip.files.iter().zip(&trunk.files).all(|(a, b)| {
                    a.path == b.path && a.hash == b.hash && a.mode == b.mode
                });
            if same {
                return Err(StorageError::state(format!(
                    "No changes: the tip of {:?} holds the tree of the tip of trunk, so the land records nothing",
                    request.branch
                )));
            }
            let chosen = match request.clock {
                Some(_) => {
                    super::recording::clock_date(request.clock, tx.latest_event_date(&mut work).await?)?
                }
                None => None,
            };
            let date = chosen.as_deref().map_or(request.date, str::as_bytes);
            let began = super::recording::recording_clock(&mut tx, &mut work).await?;
            let receipt = tx.recording_receipt(began, &mut work).await?;
            // Each file that L adds or changes on trunk becomes public, one at a time, as
            // the put of a commit on trunk publishes a stored private version.
            let mut publish = Vec::new();
            let mut names = Vec::new();
            for file in &tip.files {
                if old.get(file.path.as_str()).is_some_and(|known| known.hash == file.hash) {
                    continue;
                }
                let bytes = tx
                    .read_recording_content_budget(&self.principal, &file.hash, &mut work)
                    .await?;
                tx.recording_put(
                    &self.principal,
                    &file.hash,
                    bytes,
                    receipt,
                    Some(&mut names),
                    limits,
                    &mut work,
                )
                .await?;
                publish.push(file.path.clone());
            }
            let latest = latest_checkin(&mut tx, &mut work).await?;
            let commit = NewCheckIn {
                spec: PrivateManifestSpec {
                    parents: PrivateParents::Shared {
                        parent: manifest_parent(&trunk),
                        start: None,
                        close: false,
                    },
                    files: &[],
                    actor: request.actor,
                    comment: request.comment,
                    date,
                    branch: "trunk",
                    tags: &[],
                    code: None,
                },
                files: &tip.files,
                parents: Parents {
                    root: &walk.shared,
                    primary: &trunk,
                    included: None,
                    private: false,
                    branch: None,
                },
                after: trunk.julian.max(latest),
                receipt,
                ready: None,
            };
            let (_, hash, _) = tx
                .write_check_in(
                    &self.principal,
                    commit,
                    Some(&mut names),
                    DeltaPlan::default(),
                    limits,
                    &mut work,
                    &mut parse,
                    PHASES,
                )
                .await?;
            tx.advance_branch_counters(checkout, &before, &mut work)
                .await?;
            tx.check_recording_state(&self.principal, limits, &mut work)
                .await?;
            Ok(LandOutcome {
                hash,
                tip: tip.hash.clone(),
                parent: trunk.hash.clone(),
                published: publish,
            })
        }
        .await;
        let result = tx.record(result);
        if request.dry_run {
            tx.rollback().await?;
        } else {
            tx.commit().await?;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::join_words;

    #[test]
    fn a_list_of_phrases_joins_as_in_english() {
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(join_words(&words(&["a"])), "a");
        assert_eq!(join_words(&words(&["a", "b"])), "a and b");
        assert_eq!(join_words(&words(&["a", "b", "c"])), "a, b and c");
    }
}
