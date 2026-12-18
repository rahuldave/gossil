//! Read and check the branches of each private compartment, and the working files of each
//! compartment in a working copy.
//!
//! In Gossil alone, a private compartment records its working files on one private branch
//! for each code branch, `gossil-compartment/ID/NAME`, where ID is its registry ID and NAME
//! the branch of the code check-in (CBR-01 of the compartment branches amendment). Each
//! check-in C holds one code card, `T +gossil-code * HASH`, which names the code check-in
//! that it belongs to (CBR-02). The paired C of a code check-in X is the newest C that
//! names X, or else the paired C of the first parent of X (CBR-03), which [`paired_c`]
//! finds through the derived table `g_code_card`.
//!
//! Over a Git worktree a compartment keeps its one branch `gossil-compartment/ID`, which
//! every working copy there shares, and each C holds the card `T +gossil-git * OID` of the
//! Git commit of `HEAD` (CBR-09). Each C is a W, a check-in of a private branch, whose
//! parent is the shared root or another C of the compartment.
//!
//! [`paired_c`]: crate::storage::WriteTransaction::paired_c
//!
//! A working copy keeps a row of `g_vfile` for each working file of a compartment, with
//! the ID of the compartment in the column `compartment`, and the check-in C that it shows
//! in the row of `g_checkout_compartment`.
//!
//! `validate_compartment_rows` checks those rows against that C and against the claim of
//! each path. [`crate::compartment_paths::Claims::named`] gives that claim to add, commit
//! and the proof alike.
//!
//! ## Recommendations
//! Keep every rule of a compartment branch here and in `branch_facts` of
//! `recorded_history.rs`, so that a commit and the proof check the same facts.
use super::recorded_history::{RecordedCommit, RecordedFile, bounded_rows};
use super::{AdmissionLimits, ParseWork, StorageError, Value};
use crate::storage::{WriteTransaction, content::Budget, policy::Principal};
use std::collections::BTreeMap;

/// The prefix of the name of the branch of a private compartment. No command of Gossil
/// takes such a name for any other branch or tag.
pub(crate) const PREFIX: &str = "gossil-compartment/";

/// Give the name of the one branch of a compartment over a Git worktree (CBR-09).
/// # Arguments
/// * `id` - The registry ID of the compartment.
/// # Returns
/// `gossil-compartment/ID`.
pub(super) fn branch_name(id: &str) -> String {
    format!("{PREFIX}{id}")
}

/// Give the name of the branch of a compartment for one code branch, in Gossil alone
/// (CBR-01).
/// # Arguments
/// * `id` - The registry ID of the compartment.
/// * `code` - The branch of the code check-in, byte for byte.
/// # Returns
/// `gossil-compartment/ID/NAME`.
pub(super) fn code_branch_name(id: &str, code: &str) -> String {
    format!("{PREFIX}{id}/{code}")
}

/// Give the registry ID of the compartment of a branch name of a compartment.
/// # Arguments
/// * `name` - A branch name.
/// # Returns
/// The ID, 32 letters from `k` to `z`, of `gossil-compartment/ID` or
/// `gossil-compartment/ID/NAME`, or `None` for any other name.
pub(crate) fn compartment_id(name: &str) -> Option<&str> {
    let rest = name.strip_prefix(PREFIX)?;
    let (id, tail) = rest.split_at_checked(32)?;
    let id_ok = id.bytes().all(|b| (b'k'..=b'z').contains(&b));
    (id_ok && (tail.is_empty() || tail.len() > 1 && tail.starts_with('/'))).then_some(id)
}

/// How a command finds the C that each compartment of a working copy should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Targets {
    /// The proof, which reads no folder and finds none.
    None,
    /// In Gossil alone: the paired C of the head (CBR-06).
    Alone,
    /// Over a Git worktree: the tip of the one branch of the compartment (CBR-09).
    Git,
}

/// The refusal of a write in a working copy whose root gained or lost `.git` since a C
/// that it shows was written (CBR-09).
/// # Arguments
/// * `shown` - What the working copy shows of each compartment.
/// * `targets` - [`Targets::Git`] when the root holds `.git`, else [`Targets::Alone`].
/// # Returns
/// Success when the card of each shown C agrees with the root.
/// # Errors
/// Refuses with the steps for the direction of the change.
pub(super) fn refuse_git_change(
    shown: &[ShownCompartment],
    targets: Targets,
) -> Result<(), StorageError> {
    let pairs: Vec<(String, super::recording_manifest::CardKind)> = shown
        .iter()
        .filter_map(|compartment| Some((compartment.name.clone(), compartment.card?)))
        .collect();
    refuse_card_change(&pairs, targets == Targets::Git)
}

/// Refuse a write when the root of a working copy gained or lost `.git` against the card
/// kind of a C that it shows (CBR-09), as [`refuse_git_change`] does.
/// # Arguments
/// * `shown` - The name of each compartment that the working copy shows at a C, and the
///   kind of the card of that C.
/// * `git` - Whether the root holds `.git` now.
/// # Returns
/// Success when each card kind fits the root.
/// # Errors
/// Refuses the first that does not, with the steps for its direction.
pub(super) fn refuse_card_change(
    shown: &[(String, super::recording_manifest::CardKind)],
    git: bool,
) -> Result<(), StorageError> {
    use super::recording_manifest::CardKind;
    for (name, card) in shown {
        let steps = match (card, git) {
            (CardKind::Code, true) => {
                "The root of the working copy gained .git since its check-in C of the compartment {NAME} was written. Move .git aside, commit or revert each unsaved edit, put .git back, then run gos v close and gos v open"
            }
            (CardKind::Git, false) => {
                "The root of the working copy lost .git since its check-in C of the compartment {NAME} was written. Put .git back, commit or revert each unsaved edit, move .git aside again, then run gos v close and gos v open"
            }
            _ => continue,
        };
        return Err(StorageError::state(format!(
            "{}. Close refuses the last working copy of a SQLite file with history, so open another working copy first when this is the only one; an open of a folder that holds working files raises the restore guard, which gos v backup --restore-done clears; nothing was changed",
            steps.replace("{NAME}", name)
        )));
    }
    Ok(())
}

/// Say whether a name is the name of the branch of a compartment.
/// # Arguments
/// * `name` - A branch or tag name.
/// # Returns
/// True when the name begins with [`PREFIX`].
pub(crate) fn reserved(name: &str) -> bool {
    name.starts_with(PREFIX)
}

/// The folder of the captured paths in a check-in C. `gos v capture` records a file from
/// outside the working copy at `.gossil/capture/NAME/REL`. No pattern and no working file
/// can have a path whose first part is `.gossil`, so this prefix alone marks a captured
/// path.
pub(crate) const CAPTURED: &str = ".gossil/capture/";

/// Say whether a path of a check-in C is a captured path.
/// # Arguments
/// * `path` - A path of a check-in.
/// # Returns
/// True for a path below [`CAPTURED`].
pub(crate) fn captured(path: &str) -> bool {
    path.starts_with(CAPTURED)
}

/// Give the working part of a check-in C: its files less the captured paths and less
/// each working file that `gos v purge` removed.
///
/// A working copy shows the working files of a C, and never a captured path. A purged
/// working file has no bytes, so a working copy that shows the C holds no row and no
/// working file of it, and the next C of the compartment leaves the path out (the
/// section "Purge" of the compartment branches amendment). So each command that maps a
/// C to the rows of a working copy, writes its working files, or checks a working copy
/// against it reads this part only.
/// # Arguments
/// * `commit` - The check-in.
/// # Returns
/// The check-in with its captured paths and its purged working files left out.
pub(super) fn working_part(mut commit: RecordedCommit) -> RecordedCommit {
    commit
        .files
        .retain(|file| !captured(&file.path) && file.rid != 0);
    commit
}

/// The rows of `g_checkout_compartment` of one working copy, by compartment.
const SHOWN_ROWS: &str = "SELECT compartment_id,line_id,head,agentic FROM g_checkout_compartment WHERE checkout_id=?1 ORDER BY compartment_id";

/// The leaves of one branch: the hash, whether the leaf is private, and whether it is
/// closed.
const LEAVES: &str = "SELECT b.uuid,EXISTS(SELECT 1 FROM private p WHERE p.rid=b.rid),EXISTS(SELECT 1 FROM tagxref c JOIN tag t ON t.tagid=c.tagid WHERE c.rid=b.rid AND t.tagname='closed' AND c.tagtype>0) FROM leaf l JOIN blob b ON b.rid=l.rid JOIN tagxref x ON x.rid=l.rid AND x.tagid=8 AND x.tagtype>0 WHERE x.value=?1 ORDER BY b.rid";

/// The rows of the working files of the compartments of one working copy.
const OWNED_ROWS: &str = "SELECT pathname,rid,isexe,deleted,compartment FROM g_vfile WHERE checkout_id=?1 AND compartment IS NOT NULL ORDER BY pathname";

/// What one working copy shows of one private compartment.
pub(super) struct ShownCompartment {
    /// The registry ID of the compartment.
    pub(super) id: String,
    /// The name of the compartment.
    pub(super) name: String,
    /// The check-in C that the working copy shows, or `None` before it shows one.
    pub(super) shown: Option<RecordedCommit>,
    /// The C that the working copy should show: the paired C of the head in Gossil alone,
    /// or the open leaf of the one branch of the compartment over a Git worktree. `None`
    /// when there is no such C, and always for the proof, which finds no target.
    pub(super) tip: Option<String>,
    /// The kind of the code card of the C that the working copy shows.
    pub(super) card: Option<super::recording_manifest::CardKind>,
    /// The captured paths of the C that the working copy shows, which `shown` leaves
    /// out, in path order.
    pub(super) captured: Vec<RecordedFile>,
    /// The working files whose bytes `gos v purge` removed from the C that the working
    /// copy shows, which `shown` leaves out, in path order. The working copy holds no row of them.
    pub(super) purged: Vec<RecordedFile>,
}

/// Give the tree of a new C from the tree of its working files and its parent C: the
/// working files, with each captured path of the parent as it is there.
///
/// A commit records the working files of a compartment and never a captured path, and a
/// capture records captured paths and never a working file. So each new C keeps what the
/// other kind of write recorded. The caller then leaves out each path that a purge
/// removed, a captured path included.
/// # Arguments
/// * `working` - The working files of the new C.
/// * `parent` - The files of its parent C, whole.
/// # Returns
/// The tree, in path order.
pub(super) fn with_captured(
    working: &[RecordedFile],
    parent: &[RecordedFile],
) -> Vec<RecordedFile> {
    let mut tree: Vec<RecordedFile> = working
        .iter()
        .filter(|file| !captured(&file.path))
        .chain(parent.iter().filter(|file| captured(&file.path)))
        .cloned()
        .collect();
    tree.sort_by(|a, b| a.path.cmp(&b.path));
    tree
}

impl ShownCompartment {
    /// Give the whole C that the working copy shows, its captured paths and its purged
    /// working files included, for a read of its files and as the parent of a new C.
    /// # Returns
    /// The C, or `None` before the working copy shows one.
    pub(super) fn whole(&self) -> Option<RecordedCommit> {
        self.shown.as_ref().map(|commit| {
            let mut commit = commit.clone();
            commit.files.extend(self.captured.iter().cloned());
            commit.files.extend(self.purged.iter().cloned());
            commit.files.sort_by(|a, b| a.path.cmp(&b.path));
            commit
        })
    }
}

impl WriteTransaction<'_> {
    /// Check the rows of the working files of each private compartment of one working
    /// copy, and give what the working copy shows of each compartment.
    ///
    /// Each row of `g_checkout_compartment` names a native compartment and a private
    /// check-in C of its branch. Each working file of a compartment has a row whose
    /// compartment claims its path, by the one claim rule of add and commit. A row with a
    /// version names a working file of the C that the working copy shows, with its mode,
    /// and a row without one is a pending add. Each working file of that C has a row,
    /// except a working file that `gos v purge` removed, which has none (rule 5 of the
    /// proof of a purged history, as the compartment branches amendment changes it).
    ///
    /// The proof and each command that needs no target call this form, which finds none
    /// and reads no folder. [`Self::compartment_rows`] also finds the target of each
    /// compartment.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkout` - The working copy.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Each native compartment, in the order of its registry ID, with the C that the
    /// working copy shows, and no target.
    /// # Errors
    /// Refuses each row that differs from these rules, a C that the proof refuses, and
    /// the refusals of the reads.
    pub(super) async fn validate_compartment_rows(
        &mut self,
        principal: &Principal,
        checkout: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Vec<ShownCompartment>, StorageError> {
        self.compartment_rows(principal, checkout, Targets::None, limits, work, parse)
            .await
    }

    /// Check the rows of the working files of each compartment of one working copy, and
    /// find the C that each compartment should show, by the targets of the root of the
    /// working copy (CBR-06, CBR-09).
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkout` - The working copy.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// What [`Self::compartment_rows`] gives.
    /// # Errors
    /// The refusals of [`Self::checkout_targets`] and [`Self::compartment_rows`].
    pub(super) async fn targeted_rows(
        &mut self,
        principal: &Principal,
        checkout: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Vec<ShownCompartment>, StorageError> {
        let targets = self.checkout_targets(checkout, work).await?;
        self.compartment_rows(principal, checkout, targets, limits, work, parse)
            .await
    }

    /// Check the rows of the working files of each compartment of one working copy, as
    /// [`Self::validate_compartment_rows`] does, and find the C that each compartment
    /// should show: the paired C of the head in Gossil alone, or the tip of its one
    /// branch over a Git worktree.
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `checkout` - The working copy.
    /// * `targets` - How to find the target, from [`Self::checkout_targets`].
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Each native compartment, in the order of its registry ID, with the C that the
    /// working copy shows and its target.
    /// # Errors
    /// The refusals of [`Self::validate_compartment_rows`], and a branch of a compartment
    /// over a Git worktree with more than one leaf.
    pub(super) async fn compartment_rows(
        &mut self,
        principal: &Principal,
        checkout: &str,
        targets: Targets,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<Vec<ShownCompartment>, StorageError> {
        let natives = self.native_claims(work).await?;
        let claims =
            crate::compartment_paths::Claims::with_ids(&natives).map_err(StorageError::state)?;
        let width = limits.parser.input_bytes;
        let rows = bounded_rows(
            self,
            SHOWN_ROWS,
            vec![Value::Text(checkout.into())],
            natives.len().saturating_add(1),
            width,
            work,
        )
        .await?;
        let mut heads: BTreeMap<String, String> = BTreeMap::new();
        for row in &rows {
            // Admission refuses a row of a compartment that is not native and private, or
            // of a check-in that is not private.
            let (id, head) = shown_row(checkout, row)?;
            heads.insert(id.clone(), head.clone());
        }
        // The head of the working copy, whose paired C each compartment should show in
        // Gossil alone.
        let head = match targets {
            Targets::Alone => Some(
                bounded_rows(
                    self,
                    "SELECT b.rid,b.uuid FROM g_checkout c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=?1",
                    vec![Value::Text(checkout.into())],
                    1,
                    width,
                    work,
                )
                .await?,
            ),
            _ => None,
        };
        let head = match head.as_deref() {
            None => None,
            Some(rows) => Some(
                rid_and_hash(rows.first())?
                    .ok_or(StorageError::state("recording checkout head unavailable"))?,
            ),
        };
        let mut shown = Vec::new();
        for (id, name, _) in &natives {
            let tip = match (targets, &head) {
                (Targets::Alone, Some((rid, hash))) => self
                    .paired_c(id, (*rid, hash), i64::MAX, work)
                    .await?
                    .map(|(_, hash)| hash),
                (Targets::Git, _) => {
                    // Over a Git worktree the one branch of a compartment has at most one
                    // leaf, an open private C, which every working copy there shares.
                    let branch = branch_name(id);
                    let leaves = bounded_rows(
                        self,
                        LEAVES,
                        vec![Value::Text(branch.clone())],
                        2,
                        width,
                        work,
                    )
                    .await?;
                    branch_tip(&branch, name, &leaves)?
                }
                _ => None,
            };
            let mut captured = Vec::new();
            let mut purged = Vec::new();
            let mut card = None;
            let commit = match heads.get(id) {
                None => None,
                Some(head) => {
                    let rid = super::recorded_history::bounded_scalar(
                        self,
                        "SELECT rid FROM blob WHERE uuid=?1",
                        vec![Value::Text(head.clone())],
                        work,
                    )
                    .await?;
                    // Rule P7: the shown C is a C of the compartment, on any of its
                    // branches.
                    let branch = self.checkin_branch(rid, width, work).await?;
                    // A C that lost its privacy, as a stock `fossil publish` leaves it, is
                    // no C that a working copy may show.
                    let private = super::recorded_history::bounded_scalar(
                        self,
                        "SELECT EXISTS(SELECT 1 FROM private WHERE rid=?1)",
                        vec![Value::Integer(rid)],
                        work,
                    )
                    .await?;
                    if private != 1 {
                        return Err(StorageError::state(format!(
                            "the working copy {checkout} shows the check-in {head} of the compartment {name}, which is not an open private check-in"
                        )));
                    }
                    if branch.as_deref().and_then(compartment_id) != Some(id.as_str()) {
                        return Err(StorageError::state(format!(
                            "the working copy {checkout} shows the check-in {head} as one of the compartment {name}, but it is not on a branch of that compartment"
                        )));
                    }
                    card = self.code_card(rid, work).await?.map(|(_, kind, _)| kind);
                    // The working copy shows the working part of the C, and no captured
                    // path.
                    let whole = self
                        .recorded_version(principal, head, limits, work, parse)
                        .await?;
                    captured.extend(
                        whole
                            .files
                            .iter()
                            .filter(|file| self::captured(&file.path))
                            .cloned(),
                    );
                    // Rule 5 of the proof of a purged history: a working copy may show a C
                    // whose working file a purge removed, and holds no row of it.
                    purged.extend(
                        whole
                            .files
                            .iter()
                            .filter(|file| !self::captured(&file.path) && file.rid == 0)
                            .cloned(),
                    );
                    Some(working_part(whole))
                }
            };
            shown.push(ShownCompartment {
                id: id.clone(),
                name: name.clone(),
                shown: commit,
                tip,
                card,
                captured,
                purged,
            });
        }
        let owned = bounded_rows(
            self,
            OWNED_ROWS,
            vec![Value::Text(checkout.into())],
            limits.parser.entries,
            width,
            work,
        )
        .await?;
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        let mut parsed = Vec::with_capacity(owned.len());
        for row in &owned {
            parsed.push(owned_row(row)?);
        }
        let owned = parsed;
        // Admission refuses a row of a compartment that is not native and private, so
        // each row belongs to one compartment of `shown`.
        for (compartment, (path, rid, mode, deleted, _)) in shown.iter().flat_map(|compartment| {
            owned
                .iter()
                .filter(move |row| row.4 == &compartment.id)
                .map(move |row| (compartment, *row))
        }) {
            work.charge_decoded(path.len())?;
            let path = path.as_str();
            // The one claim rule of add, commit and the proof.
            let claim = claims.named(path, false).map_err(StorageError::state)?;
            if claim.and_then(|claim| claim.id) != Some(compartment.id.as_str()) {
                return Err(StorageError::state(format!(
                    "the working copy {checkout} tracks {path:?} for the compartment {}, whose path patterns do not claim it",
                    compartment.name
                )));
            }
            let file = compartment
                .shown
                .as_ref()
                .and_then(|commit| commit.files.iter().find(|file| file.path == path));
            match file {
                Some(file) if file.rid == rid && file.mode == mode => {
                    *seen.entry(compartment.id.as_str()).or_default() += 1;
                }
                None if rid == 0 && deleted == 0 => (),
                _ => {
                    return Err(StorageError::state(format!(
                        "the working copy {checkout} has a row of {path:?} that differs from the check-in of the compartment {} that it shows",
                        compartment.name
                    )));
                }
            }
        }
        for compartment in &shown {
            let files = compartment
                .shown
                .as_ref()
                .map_or(0, |commit| commit.files.len());
            if seen
                .get(compartment.id.as_str())
                .copied()
                .unwrap_or_default()
                != files
            {
                return Err(StorageError::state(format!(
                    "the working copy {checkout} lacks a row of a working file of the check-in of the compartment {} that it shows",
                    compartment.name
                )));
            }
        }
        Ok(shown)
    }

    /// Give the recorded version of each working file of a compartment that one working
    /// copy tracks, as the rows of `g_vfile` hold it. A pending add has none.
    ///
    /// The proof checks each such row against the check-in C that the working copy
    /// shows, so the versions are the files of those check-ins, less the paths that the
    /// working copy no longer tracks.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `limits` - The ceilings of one artifact and one row.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The files, in path order.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn owned_files(
        &mut self,
        checkout: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
    ) -> Result<Vec<RecordedFile>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT v.pathname,b.uuid,v.rid,v.isexe FROM g_vfile v JOIN blob b ON b.rid=v.rid WHERE v.checkout_id=?1 AND v.compartment IS NOT NULL AND v.rid>0 ORDER BY v.pathname",
            vec![Value::Text(checkout.into())],
            limits.parser.entries,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        rows.iter().map(|row| file_row(row)).collect()
    }

    /// Give the path of each working file of a compartment that one working copy
    /// tracks, a pending add or a pending removal included.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `tracking` - The path ceilings.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The paths.
    /// # Errors
    /// Refuses exhausted ceilings and SQL failures.
    pub(super) async fn owned_paths(
        &mut self,
        checkout: &str,
        tracking: super::TrackingLimits,
        work: &mut Budget,
    ) -> Result<std::collections::BTreeSet<String>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT pathname FROM g_vfile WHERE checkout_id=?1 AND compartment IS NOT NULL ORDER BY pathname",
            vec![Value::Text(checkout.into())],
            tracking.paths,
            tracking.path_bytes.saturating_add(64),
            work,
        )
        .await?;
        rows.iter().map(|row| text_cell(row)).collect()
    }

    /// Give the path of each working file of each check-in C of every branch of a
    /// compartment, less the captured paths.
    ///
    /// The branches are `gossil-compartment/ID/NAME` for each NAME and
    /// `gossil-compartment/ID`. With these paths, an edit of the patterns cannot free a path
    /// that `update` or `checkout` to an older code check-in would write again (point p, as
    /// the compartment branches amendment widens it).
    /// # Arguments
    /// * `principal` - The authenticated owner.
    /// * `id` - The registry ID of the compartment.
    /// * `limits` - The content and parser ceilings.
    /// * `work` - The operation ledger.
    /// * `parse` - The parser ledger.
    /// # Returns
    /// Each path once, in byte order, with the full hash of the newest C that holds it and
    /// the time of the purge when `gos v purge` removed its bytes there, or none before
    /// the first C of the compartment.
    /// # Errors
    /// Gives the refusals of the reads.
    pub(super) async fn branch_paths(
        &mut self,
        principal: &Principal,
        id: &str,
        limits: AdmissionLimits,
        work: &mut Budget,
        parse: &mut ParseWork,
    ) -> Result<std::collections::BTreeMap<String, (String, Option<String>)>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT b.uuid FROM tagxref x JOIN blob b ON b.rid=x.rid WHERE x.tagid=8 AND x.tagtype>0 AND (x.value=?1 OR substr(x.value,1,length(?1)+1)=?1||'/') ORDER BY b.rid",
            vec![Value::Text(branch_name(id))],
            limits.parser.entries,
            limits.parser.input_bytes,
            work,
        )
        .await?;
        let mut paths = std::collections::BTreeMap::new();
        for row in &rows {
            let hash = text_cell(row)?;
            let commit = self
                .recorded_version(principal, &hash, limits, work, parse)
                .await?;
            // A captured path is no working file, and no pattern claims it. A purged
            // working file still counts, by the rule of `purge_time` of `purge.rs`,
            // because the C still names it. The rows come in RID order, so a later C
            // takes the place of an earlier one.
            for file in commit
                .files
                .into_iter()
                .filter(|file| !captured(&file.path))
            {
                let purged = self.purge_time(&file).await?;
                paths.insert(file.path, (hash.clone(), purged));
            }
        }
        Ok(paths)
    }

    /// Say how a command finds the C that each compartment of a working copy should show:
    /// by the paired C of the head in Gossil alone, or by the tip of the one branch of a
    /// compartment when the root of the working copy holds `.git` (CBR-09).
    ///
    /// It looks up `.git` at the registered root without following a symbolic link, as
    /// `Pass::git_worktree` does, and reads no Git data.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `work` - The operation ledger.
    /// # Returns
    /// [`Targets::Git`] or [`Targets::Alone`].
    /// # Errors
    /// Refuses a working copy that is not registered, and SQL failures.
    pub(super) async fn checkout_targets(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<Targets, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT root FROM g_checkout WHERE checkout_id=?1",
            vec![Value::Text(checkout.into())],
            1,
            8192,
            work,
        )
        .await?;
        let row = rows
            .first()
            .ok_or(StorageError::state("recording checkout unavailable"))?;
        let root = text_cell(row)?;
        let git = std::path::Path::new(&root)
            .join(".git")
            .symlink_metadata()
            .is_ok();
        Ok(if git { Targets::Git } else { Targets::Alone })
    }

    /// Read the code card of a check-in from the derived table `g_code_card`.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The compartment, the kind and the value of the card, or `None` for a check-in
    /// with no row.
    /// # Errors
    /// Refuses a row of another shape and SQL failures.
    pub(super) async fn code_card(
        &mut self,
        rid: i64,
        work: &mut Budget,
    ) -> Result<Option<(String, super::recording_manifest::CardKind, String)>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT compartment_id,kind,code FROM g_code_card WHERE rid=?1",
            vec![Value::Integer(rid)],
            1,
            256,
            work,
        )
        .await?;
        rows.first().map(|row| card_row(row)).transpose()
    }

    /// Store the row of `g_code_card` of a new check-in C.
    /// # Arguments
    /// * `rid` - The RID of the C.
    /// * `id` - The registry ID of its compartment.
    /// * `card` - Its code card.
    /// * `work` - The operation ledger.
    /// # Returns
    /// Success.
    /// # Errors
    /// Refuses a second row and SQL failures.
    pub(super) async fn store_code_card(
        &mut self,
        rid: i64,
        id: &str,
        card: super::recording_manifest::CodeCard<'_>,
        work: &mut Budget,
    ) -> Result<(), StorageError> {
        self.recording_execute(
            "INSERT INTO g_code_card(rid,compartment_id,kind,code) VALUES(?1,?2,?3,?4)",
            vec![
                Value::Integer(rid),
                Value::Text(id.into()),
                Value::Text(card.kind.column().into()),
                Value::Text(card.value.into()),
            ],
            work,
        )
        .await?;
        Ok(())
    }

    /// Give the newest C of a compartment, below a RID, whose `gossil-code` card names a
    /// code check-in.
    ///
    /// All the C that name one code check-in form one chain (rule P4), each written after
    /// the one before, so the newest is the last of that chain.
    /// # Arguments
    /// * `id` - The registry ID of the compartment.
    /// * `code` - The hash of the code check-in.
    /// * `below` - Only a C whose RID is lower counts.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID and the hash of that C, or `None`.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn newest_c_naming(
        &mut self,
        id: &str,
        code: &str,
        below: i64,
        work: &mut Budget,
    ) -> Result<Option<(i64, String)>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT c.rid,b.uuid FROM g_code_card c JOIN blob b ON b.rid=c.rid WHERE c.compartment_id=?1 AND c.kind='code' AND c.code=?2 AND c.rid<?3 ORDER BY c.rid DESC LIMIT 1",
            vec![
                Value::Text(id.into()),
                Value::Text(code.into()),
                Value::Integer(below),
            ],
            1,
            256,
            work,
        )
        .await?;
        rid_and_hash(rows.first())
    }

    /// Tell whether a compartment has a check-in C with a `gossil-code` card, so that its
    /// reads go by the card (CBR-02).
    /// # Arguments
    /// * `id` - The registry ID of the compartment.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True when such a C exists.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn has_code_cards(
        &mut self,
        id: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let any = super::recorded_history::bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM g_code_card WHERE compartment_id=?1 AND kind='code')",
            vec![Value::Text(id.into())],
            work,
        )
        .await?;
        Ok(any == 1)
    }

    /// Give the compartment of each tracked working file of a compartment.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The registry ID of the compartment of each such path.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn owner_of_paths(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<std::collections::BTreeMap<String, String>, StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT pathname,compartment FROM g_vfile WHERE checkout_id=?1 AND compartment IS NOT NULL",
            vec![Value::Text(checkout.into())],
            usize::MAX,
            4096,
            work,
        )
        .await?;
        rows.iter().map(|row| path_owner(row)).collect()
    }

    /// Give the head of a working copy.
    /// # Arguments
    /// * `checkout` - The working copy.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID and the hash of the head.
    /// # Errors
    /// Refuses a head that names no artifact, and SQL failures.
    pub(super) async fn checkout_head(
        &mut self,
        checkout: &str,
        work: &mut Budget,
    ) -> Result<(i64, String), StorageError> {
        let rows = bounded_rows(
            self,
            "SELECT b.rid,b.uuid FROM g_checkout c JOIN blob b ON b.uuid=c.head WHERE c.checkout_id=?1",
            vec![Value::Text(checkout.into())],
            1,
            256,
            work,
        )
        .await?;
        rid_and_hash(rows.first())?.ok_or(StorageError::state(
            "the head of the working copy is not in the SQLite file",
        ))
    }

    /// Tell whether a check-in is an open leaf of its branch: no child on its branch, and
    /// no `closed` tag, as Fossil's `leaf` table and `fossil commit` read it.
    /// # Arguments
    /// * `rid` - The RID of the check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for an open leaf.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn is_open_leaf(
        &mut self,
        rid: i64,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let open = super::recorded_history::bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM leaf WHERE rid=?1) AND NOT EXISTS(SELECT 1 FROM tagxref WHERE rid=?1 AND tagid=9 AND tagtype>0)",
            vec![Value::Integer(rid)],
            work,
        )
        .await?;
        Ok(open == 1)
    }

    /// Tell whether a later commit of notes alone, or a capture, at a check-in can change
    /// the notes that a tag of that check-in gives (CBR-03).
    ///
    /// Such a write names the check-in in a new C only when the check-in is the open leaf
    /// of its branch, in a working copy in Gossil alone. Each other check-in keeps its
    /// paired C. A child on its branch blocks the write. A child on another branch first
    /// gets a pin C, which names the child and holds the paired C of its parent unchanged
    /// (CBR-05a). So the notes can move when a native compartment exists, any working copy
    /// of the SQLite file is in Gossil alone, and the check-in is an open leaf. A working
    /// copy over Git reads the tip of the one branch of a compartment (CBR-09). But another
    /// working copy of the same SQLite file can still be in Gossil alone, so the rule asks
    /// each registered working copy, and not only the working copy of the command.
    /// # Arguments
    /// * `rid` - The RID of the tagged check-in.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True when the notes that a tag of the check-in gives can still change.
    /// # Errors
    /// Refuses SQL failures and exhausted work.
    pub(super) async fn unfixed_notes(
        &mut self,
        rid: i64,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        let native = super::recorded_history::bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL)",
            vec![],
            work,
        )
        .await?;
        if native != 1 || !self.is_open_leaf(rid, work).await? {
            return Ok(false);
        }
        let roots = bounded_rows(
            self,
            "SELECT root FROM g_checkout ORDER BY checkout_id",
            vec![],
            usize::MAX,
            8192,
            work,
        )
        .await?;
        for row in &roots {
            // As `checkout_targets` reads it: a root with no `.git`, or a root that is
            // gone, is in Gossil alone.
            let root = text_cell(row)?;
            if std::path::Path::new(&root)
                .join(".git")
                .symlink_metadata()
                .is_err()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Give the RID of a check-in by its full hash.
    /// # Arguments
    /// * `hash` - The full hash.
    /// * `work` - The operation ledger.
    /// # Returns
    /// The RID.
    /// # Errors
    /// Refuses a hash that names no artifact, and SQL failures.
    pub(super) async fn checkin_rid(
        &mut self,
        hash: &str,
        work: &mut Budget,
    ) -> Result<i64, StorageError> {
        let rid = super::recorded_history::bounded_scalar(
            self,
            "SELECT coalesce((SELECT rid FROM blob WHERE uuid=?1),0)",
            vec![Value::Text(hash.into())],
            work,
        )
        .await?;
        found_rid(rid, hash)
    }

    /// Give the paired C of a code check-in X for one compartment (CBR-03).
    ///
    /// It is the newest C that names X, or else the paired C of the first parent of X,
    /// found by a walk of the first parents in the table `plink`. The root has no paired C
    /// unless a C names it. With `below`, only the C written before that RID count, which
    /// is rule P5 of the proof.
    /// # Arguments
    /// * `id` - The registry ID of the compartment.
    /// * `x` - The RID and the hash of the code check-in.
    /// * `below` - Only a C whose RID is lower counts.
    /// * `work` - The operation ledger, charged for each step of the walk.
    /// # Returns
    /// The RID and the hash of the paired C, or `None`.
    /// # Errors
    /// Refuses a walk longer than the check-ins of the SQLite file, and SQL failures.
    pub(super) async fn paired_c(
        &mut self,
        id: &str,
        x: (i64, &str),
        below: i64,
        work: &mut Budget,
    ) -> Result<Option<(i64, String)>, StorageError> {
        // With no C of the compartment at all, nothing is paired, and no walk is needed.
        let any = super::recorded_history::bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM g_code_card WHERE compartment_id=?1 AND kind='code' AND rid<?2)",
            vec![Value::Text(id.into()), Value::Integer(below)],
            work,
        )
        .await?;
        if any == 0 {
            return Ok(None);
        }
        let bound = super::recorded_history::bounded_scalar(
            self,
            "SELECT count(*) FROM plink",
            Vec::new(),
            work,
        )
        .await?;
        let (mut rid, mut hash) = (x.0, x.1.to_owned());
        let mut steps = 0i64;
        loop {
            steps += 1;
            super::update::ensure(
                steps <= bound.saturating_add(1),
                "the walk of the first parents of a code check-in did not reach the root",
            )?;
            if let Some(found) = self.newest_c_naming(id, &hash, below, work).await? {
                return Ok(Some(found));
            }
            let rows = bounded_rows(
                self,
                "SELECT p.pid,b.uuid FROM plink p JOIN blob b ON b.rid=p.pid WHERE p.cid=?1 AND p.isprim=1",
                vec![Value::Integer(rid)],
                1,
                256,
                work,
            )
            .await?;
            match rid_and_hash(rows.first())? {
                Some((parent, parent_hash)) => (rid, hash) = (parent, parent_hash),
                None => return Ok(None),
            }
        }
    }

    /// Say whether a native compartment of this ID exists.
    /// # Arguments
    /// * `id` - The registry ID.
    /// * `work` - The operation ledger.
    /// # Returns
    /// True for a private compartment with a declaration.
    /// # Errors
    /// Refuses SQL failures.
    pub(super) async fn native_compartment(
        &mut self,
        id: &str,
        work: &mut Budget,
    ) -> Result<bool, StorageError> {
        Ok(super::recorded_history::bounded_scalar(
            self,
            "SELECT EXISTS(SELECT 1 FROM g_compartment WHERE backend='native' AND declaration_payload IS NOT NULL AND compartment_id=?1)",
            vec![Value::Text(id.into())],
            work,
        )
        .await?
            != 0)
    }
}

/// Read one row of `g_checkout_compartment` as this build writes it: a compartment, no
/// line, the hash of the C that the working copy shows, and `agentic` 0.
/// # Arguments
/// * `checkout` - The working copy, for the refusal.
/// * `row` - The compartment, the line, the head and `agentic`.
/// # Returns
/// The compartment and the head.
/// # Errors
/// Refuses any other row.
fn shown_row<'a>(
    checkout: &str,
    row: &'a [Value],
) -> Result<(&'a String, &'a String), StorageError> {
    match row {
        [
            Value::Text(id),
            Value::Null,
            Value::Text(head),
            Value::Integer(0),
        ] => Ok((id, head)),
        _ => Err(StorageError::state(format!(
            "the working copy {checkout} has a row of g_checkout_compartment that this build does not write"
        ))),
    }
}

/// Read one row of a working file of a compartment: the path, the version, the mode,
/// the removal mark and the compartment.
/// # Arguments
/// * `row` - The row of [`OWNED_ROWS`].
/// # Returns
/// Its five values.
/// # Errors
/// Refuses a row of another shape.
fn owned_row(row: &[Value]) -> Result<(&String, i64, i64, i64, &String), StorageError> {
    match row {
        [
            Value::Text(path),
            Value::Integer(rid),
            Value::Integer(mode),
            Value::Integer(deleted),
            Value::Text(id),
        ] => Ok((path, *rid, *mode, *deleted, id)),
        _ => Err(StorageError::state("recording compartment row shape")),
    }
}

/// Read one recorded working file of a compartment: the path, the hash, the version and
/// the mode.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The file.
/// # Errors
/// Refuses a row of another shape.
fn file_row(row: &[Value]) -> Result<RecordedFile, StorageError> {
    match row {
        [
            Value::Text(path),
            Value::Text(hash),
            Value::Integer(rid),
            Value::Integer(mode),
        ] => Ok(RecordedFile {
            path: path.clone(),
            hash: hash.clone(),
            rid: *rid,
            mode: *mode,
        }),
        _ => Err(StorageError::state("recording compartment row shape")),
    }
}

/// Read an optional row of a RID and a hash.
/// # Arguments
/// * `row` - The row, if any.
/// # Returns
/// The RID and the hash, or `None`.
/// # Errors
/// Refuses a row of another shape.
pub(super) fn rid_and_hash(
    row: Option<&Vec<Value>>,
) -> Result<Option<(i64, String)>, StorageError> {
    match row.map(Vec::as_slice) {
        None => Ok(None),
        Some([Value::Integer(rid), Value::Text(hash)]) => Ok(Some((*rid, hash.clone()))),
        Some(_) => Err(StorageError::state("recording compartment row shape")),
    }
}

/// Read a row of one text value.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The text.
/// # Errors
/// Refuses a row of another shape.
pub(super) fn text_cell(row: &[Value]) -> Result<String, StorageError> {
    match row {
        [Value::Text(text)] => Ok(text.clone()),
        _ => Err(StorageError::state("recording compartment row shape")),
    }
}

/// Read one row of `g_code_card`: the compartment, the kind and the value.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The card.
/// # Errors
/// Refuses a row of another shape or kind.
fn card_row(
    row: &[Value],
) -> Result<(String, super::recording_manifest::CardKind, String), StorageError> {
    const SHAPE: &str = "recording code card shape";
    let [Value::Text(id), Value::Text(kind), Value::Text(code)] = row else {
        return Err(StorageError::state(SHAPE));
    };
    let kind =
        super::recording_manifest::CardKind::of_column(kind).ok_or(StorageError::state(SHAPE))?;
    Ok((id.clone(), kind, code.clone()))
}

/// Read one row of a shown C of a working copy for the check of CBR-09: the name of the
/// compartment, the kind of the card and the root of the working copy.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The name, the kind and the root.
/// # Errors
/// Refuses a row of another shape or kind.
pub(super) fn card_of_shown(
    row: &[Value],
) -> Result<(String, super::recording_manifest::CardKind, String), StorageError> {
    const SHAPE: &str = "recording compartment card shape";
    let [Value::Text(name), Value::Text(kind), Value::Text(root)] = row else {
        return Err(StorageError::state(SHAPE));
    };
    let kind =
        super::recording_manifest::CardKind::of_column(kind).ok_or(StorageError::state(SHAPE))?;
    Ok((name.clone(), kind, root.clone()))
}

/// Read one row of a path and the compartment that tracks it.
/// # Arguments
/// * `row` - The row.
/// # Returns
/// The path and the registry ID.
/// # Errors
/// Refuses a row of another shape.
fn path_owner(row: &[Value]) -> Result<(String, String), StorageError> {
    match row {
        [Value::Text(path), Value::Text(id)] => Ok((path.clone(), id.clone())),
        _ => Err(StorageError::state("compartment row shape")),
    }
}

/// Give the RID of a check-in, which 0 says the SQLite file lacks.
/// # Arguments
/// * `rid` - The RID, or 0.
/// * `hash` - The hash that named it.
/// # Returns
/// The RID.
/// # Errors
/// Refuses 0.
fn found_rid(rid: i64, hash: &str) -> Result<i64, StorageError> {
    if rid == 0 {
        return Err(StorageError::state(format!(
            "the check-in {hash} is not in the SQLite file"
        )));
    }
    Ok(rid)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each reader of a row takes the shape that its query gives, and refuses any other.
    #[test]
    fn row_readers_refuse_other_shapes() {
        let text = |value: &str| Value::Text(value.to_owned());
        let shown = [text("id"), Value::Null, text("hash"), Value::Integer(0)];
        assert_eq!(shown_row("w", &shown).unwrap().1, "hash");
        let agentic = [text("id"), Value::Null, text("hash"), Value::Integer(1)];
        assert!(
            shown_row("w", &agentic)
                .unwrap_err()
                .to_string()
                .contains("this build does not write")
        );
        let owned = [
            text("p"),
            Value::Integer(2),
            Value::Integer(0),
            Value::Integer(1),
            text("id"),
        ];
        assert_eq!(owned_row(&owned).unwrap().3, 1);
        assert!(owned_row(&owned[..4]).is_err());
        let file = [text("p"), text("h"), Value::Integer(3), Value::Integer(1)];
        assert_eq!(file_row(&file).unwrap().rid, 3);
        assert!(file_row(&[text("p")]).is_err());
        assert_eq!(text_cell(&[text("p")]).unwrap(), "p");
        assert!(text_cell(&[Value::Integer(1)]).is_err());
        let card = [text("id"), text("code"), text("h")];
        assert_eq!(card_row(&card).unwrap().2, "h");
        assert!(card_row(&[text("id"), text("other"), text("h")]).is_err());
        assert!(card_row(&card[..2]).is_err());
        assert_eq!(card_of_shown(&card).unwrap().2, "h");
        assert!(card_of_shown(&card[..2]).is_err());
        assert_eq!(path_owner(&[text("p"), text("id")]).unwrap().1, "id");
        assert!(path_owner(&[text("p")]).is_err());
        assert_eq!(found_rid(4, "h").unwrap(), 4);
        assert!(
            found_rid(0, "h")
                .unwrap_err()
                .to_string()
                .contains("not in the SQLite file")
        );
        let pair = vec![Value::Integer(5), text("h")];
        assert_eq!(
            rid_and_hash(Some(&pair)).unwrap(),
            Some((5, "h".to_owned()))
        );
        assert_eq!(rid_and_hash(None).unwrap(), None);
        assert!(rid_and_hash(Some(&vec![text("h")])).is_err());
    }
}

/// Give the tip of the branch of a compartment from its leaves: none before the first C,
/// or its one leaf, which is an open private check-in.
/// # Arguments
/// * `branch` - The name of the branch.
/// * `name` - The name of the compartment.
/// * `leaves` - The rows of [`LEAVES`].
/// # Returns
/// The hash of the tip, or `None`.
/// # Errors
/// Refuses a closed or public leaf, and a second leaf.
fn branch_tip(
    branch: &str,
    name: &str,
    leaves: &[Vec<Value>],
) -> Result<Option<String>, StorageError> {
    match leaves {
        [] => Ok(None),
        [row] => match row.as_slice() {
            [Value::Text(hash), Value::Integer(1), Value::Integer(0)] => Ok(Some(hash.clone())),
            _ => Err(StorageError::state(format!(
                "the branch {branch} of the compartment {name} has a leaf that is not an open private check-in"
            ))),
        },
        _ => Err(StorageError::state(format!(
            "the branch {branch} of the compartment {name} has more than one leaf"
        ))),
    }
}

#[cfg(test)]
mod tip_tests {
    use super::*;

    /// The tip is the one open private leaf. A closed or public leaf and a second leaf
    /// are refused.
    #[test]
    fn branch_tip_takes_one_open_private_leaf() {
        let leaf = |private: i64, closed: i64| {
            vec![
                Value::Text("h".into()),
                Value::Integer(private),
                Value::Integer(closed),
            ]
        };
        assert_eq!(branch_tip("b", "n", &[]).unwrap(), None);
        assert_eq!(
            branch_tip("b", "n", &[leaf(1, 0)]).unwrap().as_deref(),
            Some("h")
        );
        assert!(
            branch_tip("b", "n", &[leaf(1, 1)])
                .unwrap_err()
                .to_string()
                .contains("not an open private check-in")
        );
        assert!(branch_tip("b", "n", &[leaf(0, 0)]).is_err());
        assert!(
            branch_tip("b", "n", &[leaf(1, 0), leaf(1, 0)])
                .unwrap_err()
                .to_string()
                .contains("more than one leaf")
        );
    }
}
